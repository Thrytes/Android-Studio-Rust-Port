//! GUID Partition Table parsing for Android disk images.
//!
//! Android system images from the SDK are shipped as whole disks with a
//! protective MBR and a GPT: `system.img` carries a `vbmeta` and a `super`
//! partition, `vendor.img` a `vendor` partition, and the metadata image a
//! `metadata` partition. First-stage Android init discovers them through the
//! `/dev/block/by-name/<partition>` symlinks that ueventd creates from these
//! GPT names, so the names here are part of the compatibility contract.
//!
//! Every field is validated: the header and entry-array CRC32 checksums are
//! verified, the entry array must lie inside the image, and names are decoded
//! from UTF-16LE as untrusted input.

use std::fmt;

use remu_core::{Error, Result};

use crate::DiskImage;

/// Backend identifier used in structured [`Error::Backend`] values.
const BACKEND: &str = "storage";

/// GPT header signature (`"EFI PART"`).
const GPT_SIGNATURE: &[u8; 8] = b"EFI PART";
/// Offset of the signature within the second 512-byte sector.
const HEADER_SIGNATURE_OFFSET: u64 = 512;
/// Minimum header size defined by the UEFI specification.
const MIN_HEADER_SIZE: u32 = 92;
/// Maximum number of bytes of partition entries accepted (a typical table is
/// 16 KiB; this bound keeps a hostile header from forcing a huge allocation).
const MAX_ENTRY_BYTES: u64 = 4 * 1024 * 1024;

/// A 128-bit GUID in GPT on-disk byte order.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Guid(pub [u8; 16]);

impl Guid {
    /// The all-zero GUID, used for unused partition entries.
    pub const NIL: Guid = Guid([0; 16]);
}

impl fmt::Debug for Guid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl fmt::Display for Guid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The first three fields are little-endian on disk, the rest big-endian.
        let d = &self.0;
        write!(
            f,
            "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
            u32::from_le_bytes([d[0], d[1], d[2], d[3]]),
            u16::from_le_bytes([d[4], d[5]]),
            u16::from_le_bytes([d[6], d[7]]),
            d[8],
            d[9],
            d[10],
            d[11],
            d[12],
            d[13],
            d[14],
            d[15]
        )
    }
}

/// One GPT partition entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GptPartition {
    /// Index in the entry array (0-based).
    pub index: u32,
    /// Partition type GUID.
    pub type_guid: Guid,
    /// Unique partition GUID.
    pub unique_guid: Guid,
    /// First sector (inclusive).
    pub first_lba: u64,
    /// Last sector (inclusive).
    pub last_lba: u64,
    /// Attributes field.
    pub attributes: u64,
    /// UTF-16LE name from the entry, NUL-trimmed.
    pub name: String,
}

impl GptPartition {
    /// Byte offset of the partition in the disk image.
    pub fn byte_offset(&self, sector_size: u64) -> u64 {
        self.first_lba * sector_size
    }

    /// Size of the partition in bytes.
    pub fn byte_len(&self, sector_size: u64) -> u64 {
        (self.last_lba + 1 - self.first_lba) * sector_size
    }
}

/// A parsed GUID partition table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gpt {
    /// Sector size used to interpret the LBAs.
    pub sector_size: u64,
    /// Disk GUID from the header.
    pub disk_guid: Guid,
    /// Partition entries with a non-zero type GUID, in table order.
    pub partitions: Vec<GptPartition>,
}

impl Gpt {
    /// Parses the GPT of a disk image.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Backend`] when the image has no valid GPT: missing
    /// signature, bad header or entry checksums, inconsistent sizes, entries
    /// outside the image, or host I/O failures.
    pub fn parse(image: &dyn DiskImage, sector_size: u64) -> Result<Gpt> {
        if sector_size < 512 {
            return Err(backend_error(format!(
                "sector size {sector_size} is too small for a GPT"
            )));
        }
        let mut header = [0u8; 92];
        image.read_at(HEADER_SIGNATURE_OFFSET, &mut header)?;
        if &header[0..8] != GPT_SIGNATURE {
            return Err(backend_error("GPT header signature is missing"));
        }
        let header_size = u32::from_le_bytes([header[12], header[13], header[14], header[15]]);
        if !(MIN_HEADER_SIZE..=sector_size as u32).contains(&header_size) {
            return Err(backend_error(format!(
                "GPT header size {header_size} is out of range"
            )));
        }
        let mut full_header = vec![0u8; header_size as usize];
        image.read_at(HEADER_SIGNATURE_OFFSET, &mut full_header)?;
        let stored_crc = u32::from_le_bytes([header[16], header[17], header[18], header[19]]);
        let mut crc_input = full_header.clone();
        crc_input[16..20].fill(0);
        if crc32(&crc_input) != stored_crc {
            return Err(backend_error("GPT header checksum mismatch"));
        }
        let disk_guid = Guid(full_header[56..72].try_into().unwrap_or([0; 16]));
        let entry_lba = u64::from_le_bytes(full_header[72..80].try_into().unwrap_or([0; 8]));
        let entry_count = u32::from_le_bytes(full_header[80..84].try_into().unwrap_or([0; 4]));
        let entry_size = u32::from_le_bytes(full_header[84..88].try_into().unwrap_or([0; 4]));
        let stored_entries_crc =
            u32::from_le_bytes(full_header[88..92].try_into().unwrap_or([0; 4]));

        if entry_size < 128 || entry_size % 8 != 0 {
            return Err(backend_error(format!(
                "GPT partition entry size {entry_size} is invalid"
            )));
        }
        let entry_bytes = u64::from(entry_count) * u64::from(entry_size);
        if entry_bytes > MAX_ENTRY_BYTES {
            return Err(backend_error(format!(
                "GPT partition entry array of {entry_bytes} bytes is too large"
            )));
        }
        let entry_offset = entry_lba * sector_size;
        let entry_end = entry_offset
            .checked_add(entry_bytes)
            .ok_or_else(|| backend_error("GPT entry array overflows the address space"))?;
        if entry_end > image.size() {
            return Err(backend_error(format!(
                "GPT entry array at {entry_offset} (+{entry_bytes}) exceeds the image size {}",
                image.size()
            )));
        }
        let mut entries = vec![0u8; entry_bytes as usize];
        image.read_at(entry_offset, &mut entries)?;
        if crc32(&entries) != stored_entries_crc {
            return Err(backend_error("GPT partition entry array checksum mismatch"));
        }

        let mut partitions = Vec::new();
        for index in 0..entry_count {
            let start = index as usize * entry_size as usize;
            let entry = &entries[start..start + entry_size as usize];
            let type_guid = Guid(entry[0..16].try_into().unwrap_or([0; 16]));
            if type_guid == Guid::NIL {
                continue;
            }
            let unique_guid = Guid(entry[16..32].try_into().unwrap_or([0; 16]));
            let first_lba = u64::from_le_bytes(entry[32..40].try_into().unwrap_or([0; 8]));
            let last_lba = u64::from_le_bytes(entry[40..48].try_into().unwrap_or([0; 8]));
            let attributes = u64::from_le_bytes(entry[48..56].try_into().unwrap_or([0; 8]));
            if last_lba < first_lba {
                return Err(backend_error(format!(
                    "GPT partition {index} has last LBA {last_lba} before first LBA {first_lba}"
                )));
            }
            if (last_lba + 1)
                .checked_mul(sector_size)
                .is_none_or(|end| end > image.size() + sector_size)
            {
                return Err(backend_error(format!(
                    "GPT partition {index} extends beyond the image"
                )));
            }
            let mut units = Vec::with_capacity(36);
            for pair in entry[56..128].as_chunks::<2>().0 {
                units.push(u16::from_le_bytes(*pair));
            }
            if let Some(nul) = units.iter().position(|&unit| unit == 0) {
                units.truncate(nul);
            }
            partitions.push(GptPartition {
                index,
                type_guid,
                unique_guid,
                first_lba,
                last_lba,
                attributes,
                name: String::from_utf16_lossy(&units),
            });
        }
        Ok(Gpt {
            sector_size,
            disk_guid,
            partitions,
        })
    }

    /// Finds a partition by name.
    pub fn find(&self, name: &str) -> Option<&GptPartition> {
        self.partitions.iter().find(|part| part.name == name)
    }
}

/// CRC32 (IEEE 802.3, reflected, polynomial 0xEDB88320) as used by GPT.
pub(crate) fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    !crc
}

/// Builds an [`Error::Backend`] tagged as the storage backend.
fn backend_error(details: impl Into<String>) -> Error {
    Error::Backend {
        backend: BACKEND,
        details: details.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use remu_core::Error;

    /// In-memory disk image for tests.
    struct MemDisk(Vec<u8>);

    impl DiskImage for MemDisk {
        fn size(&self) -> u64 {
            self.0.len() as u64
        }

        fn read_at(&self, offset: u64, buffer: &mut [u8]) -> Result<()> {
            let start = offset as usize;
            let bytes = self
                .0
                .get(start..start + buffer.len())
                .ok_or_else(|| Error::Backend {
                    backend: "storage",
                    details: "read out of bounds".to_owned(),
                })?;
            buffer.copy_from_slice(bytes);
            Ok(())
        }

        fn write_at(&mut self, _offset: u64, _buffer: &[u8]) -> Result<()> {
            Err(Error::InvalidState("read-only test image".to_owned()))
        }

        fn flush(&mut self) -> Result<()> {
            Ok(())
        }

        fn is_read_only(&self) -> bool {
            true
        }
    }

    /// Builds a GPT disk image with the given (name, first_lba, blocks) tuples.
    fn build_gpt(partitions: &[(&str, u64, u64)]) -> MemDisk {
        const SECTOR: usize = 512;
        let entries_size = 128 * 128;
        let disk_sectors = 64 + (partitions.iter().map(|p| p.2).max().unwrap_or(0)) * 8 + 64;
        let mut disk = vec![0u8; disk_sectors as usize * SECTOR];
        // Protective MBR.
        disk[450] = 0xee;
        disk[454..458].copy_from_slice(&1u32.to_le_bytes());
        disk[458..462].copy_from_slice(&1u32.to_le_bytes());
        disk[510] = 0x55;
        disk[511] = 0xaa;
        // Entries at LBA 2.
        let mut entries = vec![0u8; entries_size];
        for (index, (name, first, blocks)) in partitions.iter().enumerate() {
            let entry = &mut entries[index * 128..(index + 1) * 128];
            entry[0..16].copy_from_slice(&[0x11; 16]);
            entry[16..32].copy_from_slice(&[index as u8 + 1; 16]);
            entry[32..40].copy_from_slice(&first.to_le_bytes());
            entry[40..48].copy_from_slice(&(first + blocks - 1).to_le_bytes());
            entry[48..56].copy_from_slice(&0x8000_0000_0000_0000u64.to_le_bytes());
            for (i, unit) in name.encode_utf16().enumerate() {
                entry[56 + i * 2..58 + i * 2].copy_from_slice(&unit.to_le_bytes());
            }
        }
        disk[1024..1024 + entries_size].copy_from_slice(&entries);
        // Header at LBA 1.
        let header = &mut disk[SECTOR..2 * SECTOR];
        header[0..8].copy_from_slice(GPT_SIGNATURE);
        header[8..12].copy_from_slice(&0x0001_0000u32.to_le_bytes());
        header[12..16].copy_from_slice(&92u32.to_le_bytes());
        header[24..32].copy_from_slice(&1u64.to_le_bytes());
        header[32..40].copy_from_slice(&(disk_sectors - 1).to_le_bytes());
        header[40..48].copy_from_slice(&34u64.to_le_bytes());
        header[48..56].copy_from_slice(&(disk_sectors - 34).to_le_bytes());
        header[56..72].copy_from_slice(&[0x42; 16]);
        header[72..80].copy_from_slice(&2u64.to_le_bytes());
        header[80..84].copy_from_slice(&128u32.to_le_bytes());
        header[84..88].copy_from_slice(&128u32.to_le_bytes());
        header[88..92].copy_from_slice(&crc32(&entries).to_le_bytes());
        let mut crc_input = header[..92].to_vec();
        crc_input[16..20].fill(0);
        let crc = crc32(&crc_input);
        header[16..20].copy_from_slice(&crc.to_le_bytes());
        MemDisk(disk)
    }

    #[test]
    fn parses_named_partitions() {
        let disk = build_gpt(&[("vbmeta", 2048, 2048), ("super", 4096, 16384)]);
        let gpt = Gpt::parse(&disk, 512).expect("parse");
        assert_eq!(gpt.partitions.len(), 2);
        assert_eq!(gpt.disk_guid, Guid([0x42; 16]));
        let vbmeta = gpt.find("vbmeta").expect("vbmeta");
        assert_eq!(vbmeta.first_lba, 2048);
        assert_eq!(vbmeta.last_lba, 4095);
        assert_eq!(vbmeta.byte_offset(512), 2048 * 512);
        assert_eq!(vbmeta.byte_len(512), 2048 * 512);
        assert_eq!(vbmeta.attributes, 0x8000_0000_0000_0000);
        let super_part = gpt.find("super").expect("super");
        assert_eq!(super_part.first_lba, 4096);
        assert_eq!(super_part.index, 1);
        assert!(gpt.find("missing").is_none());
    }

    #[test]
    fn guid_display_is_mixed_endian() {
        let guid = Guid([
            0x78, 0x56, 0x34, 0x12, 0xbc, 0x9a, 0xf0, 0xde, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66,
            0x77, 0x88,
        ]);
        assert_eq!(guid.to_string(), "12345678-9abc-def0-1122-334455667788");
    }

    #[test]
    fn name_stops_at_first_nul() {
        let disk = build_gpt(&[("system", 64, 8)]);
        let gpt = Gpt::parse(&disk, 512).expect("parse");
        assert_eq!(gpt.partitions[0].name, "system");
    }

    #[test]
    fn missing_signature_is_rejected() {
        let mut disk = build_gpt(&[("system", 64, 8)]);
        disk.0[512] = 0;
        expect_backend_error(Gpt::parse(&disk, 512).unwrap_err());
    }

    #[test]
    fn corrupt_header_crc_is_rejected() {
        let mut disk = build_gpt(&[("system", 64, 8)]);
        disk.0[512 + 24] ^= 0xff;
        expect_backend_error(Gpt::parse(&disk, 512).unwrap_err());
    }

    #[test]
    fn corrupt_entry_crc_is_rejected() {
        let mut disk = build_gpt(&[("system", 64, 8)]);
        disk.0[1024 + 56] ^= 0xff;
        expect_backend_error(Gpt::parse(&disk, 512).unwrap_err());
    }

    #[test]
    fn entry_array_beyond_image_is_rejected() {
        let mut disk = build_gpt(&[("system", 64, 8)]);
        // Point the entry array far beyond the image.
        disk.0[512 + 72..512 + 80].copy_from_slice(&1_000_000u64.to_le_bytes());
        let mut crc_input = disk.0[512..512 + 92].to_vec();
        crc_input[16..20].fill(0);
        let crc = crc32(&crc_input);
        disk.0[512 + 16..512 + 20].copy_from_slice(&crc.to_le_bytes());
        expect_backend_error(Gpt::parse(&disk, 512).unwrap_err());
    }

    #[test]
    fn invalid_entry_size_is_rejected() {
        let mut disk = build_gpt(&[("system", 64, 8)]);
        disk.0[512 + 84..512 + 88].copy_from_slice(&64u32.to_le_bytes());
        let mut crc_input = disk.0[512..512 + 92].to_vec();
        crc_input[16..20].fill(0);
        let crc = crc32(&crc_input);
        disk.0[512 + 16..512 + 20].copy_from_slice(&crc.to_le_bytes());
        expect_backend_error(Gpt::parse(&disk, 512).unwrap_err());
    }

    #[test]
    fn crc32_matches_known_vector() {
        // Standard check value for "123456789".
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
    }

    fn expect_backend_error(error: Error) {
        match error {
            Error::Backend { backend, details } => {
                assert_eq!(backend, "storage");
                assert!(!details.is_empty());
            }
            other => panic!("expected a storage backend error, got {other:?}"),
        }
    }
}
