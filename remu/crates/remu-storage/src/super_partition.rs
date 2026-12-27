//! Android "super" partition metadata (dynamic partitions, liblp).
//!
//! Android's `super` partition is a container for logical partitions
//! (`system`, `vendor`, `product`, ...). Its layout is described by liblp
//! metadata: a geometry record, a metadata header with four table
//! descriptors, and the partition / extent / group / block-device tables.
//!
//! The on-disk structures are versioned. This parser reads the modern
//! Android 13+ layout (metadata header version 10 with SHA-256 checksums, as
//! shipped in Android 17 SDK images) and the legacy layout (CRC32 checksums,
//! descriptors at a different offset). Everything is treated as untrusted:
//! magic values, versions, sizes and table ranges are validated with checked
//! arithmetic before any data is used.

use remu_core::{Error, Result};

use crate::gpt::crc32;
use crate::sha256::sha256;
use crate::DiskImage;

/// Backend identifier used in structured [`Error::Backend`] values.
const BACKEND: &str = "storage";

/// Offset of the primary geometry record inside the super partition.
pub const GEOMETRY_OFFSET: u64 = 4096;
/// Magic of the geometry record (`LpMetadataGeometry`).
pub const GEOMETRY_MAGIC: u32 = 0x616c_4467;
/// Magic of the metadata header (`LpMetadataHeader`).
pub const METADATA_MAGIC: u32 = 0x414c_5030;
/// liblp metadata major version understood by this parser.
pub const METADATA_MAJOR_VERSION: u16 = 10;
/// Size of one geometry record.
const GEOMETRY_SIZE: u64 = 4096;
/// Offset of the first metadata slot: reserved bytes + two geometry copies.
const METADATA_START: u64 = GEOMETRY_OFFSET + 2 * GEOMETRY_SIZE;

/// Geometry of the metadata area.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SuperGeometry {
    /// Maximum size of one metadata slot in bytes.
    pub metadata_max_size: u32,
    /// Number of metadata slots (A/B updates; Android uses 2).
    pub metadata_slot_count: u32,
    /// Alignment of logical partitions.
    pub logical_block_size: u32,
}

/// Target type of a logical extent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExtentTarget {
    /// Maps a range of the super partition.
    Linear,
    /// Reads as zeros.
    Zero,
}

/// One extent of a logical partition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SuperExtent {
    /// Length in 512-byte sectors.
    pub num_sectors: u64,
    /// What the extent maps to.
    pub target: ExtentTarget,
    /// Start sector in the super partition (linear extents).
    pub target_data: u64,
    /// Index of the block device the extent lives on.
    pub target_source: u32,
}

/// One logical partition inside super.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SuperPartition {
    /// Partition name (`system`, `vendor`, ...).
    pub name: String,
    /// Attribute flags from the metadata.
    pub attributes: u32,
    /// Index of the group this partition belongs to.
    pub group_index: u32,
    /// Extents, in order.
    pub extents: Vec<SuperExtent>,
}

impl SuperPartition {
    /// Total size of the partition in bytes.
    pub fn byte_len(&self) -> u64 {
        self.extents
            .iter()
            .map(|extent| extent.num_sectors)
            .sum::<u64>()
            * 512
    }
}

/// One partition group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SuperGroup {
    /// Group name (`default`, `emulator_dynamic_partitions`, ...).
    pub name: String,
    /// Group flags.
    pub flags: u32,
    /// Maximum size of the group in bytes (0 = unlimited).
    pub maximum_size: u64,
}

/// One block device backing super.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SuperBlockDevice {
    /// Partition name on the host disk (empty for the default device).
    pub name: String,
    /// First logical sector of the device.
    pub first_logical_sector: u64,
    /// Alignment of the device in bytes.
    pub alignment: u32,
    /// Alignment offset.
    pub alignment_offset: u32,
    /// Size in bytes (0 = whole partition).
    pub size: u64,
}

/// Parsed liblp metadata of a super partition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SuperMetadata {
    /// Metadata header version (major, minor).
    pub header_version: (u16, u16),
    /// Geometry of the metadata area.
    pub geometry: SuperGeometry,
    /// Logical partitions.
    pub partitions: Vec<SuperPartition>,
    /// Partition groups.
    pub groups: Vec<SuperGroup>,
    /// Block devices backing the logical partitions.
    pub block_devices: Vec<SuperBlockDevice>,
}

/// Which checksum scheme a metadata structure uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ChecksumKind {
    Sha256,
    Crc32,
}

/// Table descriptor from the metadata header.
#[derive(Clone, Copy, Debug)]
struct TableDescriptor {
    offset: u32,
    num_entries: u32,
    entry_size: u32,
}

impl SuperMetadata {
    /// Parses the metadata of an image whose offset 0 is the super partition.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Backend`] when the geometry or metadata is missing,
    /// malformed, fails its checksum, or describes extents outside the image.
    pub fn parse(image: &dyn DiskImage) -> Result<Self> {
        let geometry = parse_geometry(image)?;

        // Metadata slot 0 (the primary slot).
        let metadata_offset = METADATA_START;
        if metadata_offset
            .checked_add(u64::from(geometry.metadata_max_size))
            .is_none_or(|end| end > image.size())
        {
            return Err(backend_error(
                "super metadata does not fit inside the image".to_owned(),
            ));
        }
        let mut prefix = [0u8; 12];
        image.read_at(metadata_offset, &mut prefix)?;
        let magic = u32::from_le_bytes(prefix[0..4].try_into().unwrap_or([0; 4]));
        if magic != METADATA_MAGIC {
            return Err(backend_error(format!(
                "super metadata header magic {magic:#010x} is invalid"
            )));
        }
        let major = u16::from_le_bytes([prefix[4], prefix[5]]);
        let minor = u16::from_le_bytes([prefix[6], prefix[7]]);
        if major != METADATA_MAJOR_VERSION {
            return Err(backend_error(format!(
                "unsupported liblp metadata version {major}.{minor}"
            )));
        }
        let header_size = u32::from_le_bytes(prefix[8..12].try_into().unwrap_or([0; 4]));
        if header_size < 80 || header_size > geometry.metadata_max_size {
            return Err(backend_error(format!(
                "liblp header size {header_size} is out of range"
            )));
        }
        let mut header = vec![0u8; header_size as usize];
        image.read_at(metadata_offset, &mut header)?;

        let (checksum, tables_size, tables_checksum, descriptor_base) =
            detect_header_layout(&header)?;
        if tables_size > geometry.metadata_max_size - header_size {
            return Err(backend_error(format!(
                "liblp tables of {tables_size} bytes exceed the metadata slot"
            )));
        }
        let mut tables = vec![0u8; tables_size as usize];
        image.read_at(metadata_offset + u64::from(header_size), &mut tables)?;
        match checksum {
            ChecksumKind::Sha256 => {
                if sha256(&tables) != tables_checksum {
                    return Err(backend_error("liblp tables checksum mismatch".to_owned()));
                }
            }
            ChecksumKind::Crc32 => {
                let stored = u32::from_le_bytes(tables_checksum[0..4].try_into().unwrap_or([0; 4]));
                if crc32(&tables) != stored {
                    return Err(backend_error("liblp tables checksum mismatch".to_owned()));
                }
            }
        }

        let mut descriptors = [TableDescriptor {
            offset: 0,
            num_entries: 0,
            entry_size: 0,
        }; 4];
        for (index, descriptor) in descriptors.iter_mut().enumerate() {
            let at = descriptor_base + index * 12;
            let raw = &header[at..at + 12];
            descriptor.offset = u32::from_le_bytes(raw[0..4].try_into().unwrap_or([0; 4]));
            descriptor.num_entries = u32::from_le_bytes(raw[4..8].try_into().unwrap_or([0; 4]));
            descriptor.entry_size = u32::from_le_bytes(raw[8..12].try_into().unwrap_or([0; 4]));
            let table_end = u64::from(descriptor.offset)
                + u64::from(descriptor.num_entries) * u64::from(descriptor.entry_size);
            if table_end > u64::from(tables_size) {
                return Err(backend_error(format!(
                    "liblp table {index} extends beyond the tables area"
                )));
            }
        }
        let minimum_sizes = [52u32, 20, 48, 60];
        for (index, minimum) in minimum_sizes.iter().enumerate() {
            if descriptors[index].num_entries > 0 && descriptors[index].entry_size < *minimum {
                return Err(backend_error(format!(
                    "liblp table {index} entry size {} is too small",
                    descriptors[index].entry_size
                )));
            }
        }

        let (partitions_desc, extents_desc, groups_desc, devices_desc) = (
            descriptors[0],
            descriptors[1],
            descriptors[2],
            descriptors[3],
        );

        let mut groups = Vec::with_capacity(groups_desc.num_entries as usize);
        for index in 0..groups_desc.num_entries {
            let entry = table_entry(&tables, groups_desc, index);
            groups.push(SuperGroup {
                name: entry_name(&entry[0..36]),
                flags: u32::from_le_bytes(entry[36..40].try_into().unwrap_or([0; 4])),
                maximum_size: u64::from_le_bytes(entry[40..48].try_into().unwrap_or([0; 8])),
            });
        }

        let mut block_devices = Vec::with_capacity(devices_desc.num_entries as usize);
        for index in 0..devices_desc.num_entries {
            let entry = table_entry(&tables, devices_desc, index);
            block_devices.push(SuperBlockDevice {
                name: entry_name(&entry[0..36]),
                first_logical_sector: u64::from_le_bytes(
                    entry[36..44].try_into().unwrap_or([0; 8]),
                ),
                alignment: u32::from_le_bytes(entry[44..48].try_into().unwrap_or([0; 4])),
                alignment_offset: u32::from_le_bytes(entry[48..52].try_into().unwrap_or([0; 4])),
                size: u64::from_le_bytes(entry[52..60].try_into().unwrap_or([0; 8])),
            });
        }

        let mut extents = Vec::with_capacity(extents_desc.num_entries as usize);
        for index in 0..extents_desc.num_entries {
            let entry = table_entry(&tables, extents_desc, index);
            let num_sectors = u64::from_le_bytes(entry[0..8].try_into().unwrap_or([0; 8]));
            let target_type = u32::from_le_bytes(entry[8..12].try_into().unwrap_or([0; 4]));
            let target = match target_type {
                0 => ExtentTarget::Linear,
                1 => ExtentTarget::Zero,
                other => {
                    return Err(backend_error(format!(
                        "extent {index} has unknown target type {other}"
                    )));
                }
            };
            let target_data = u64::from(u32::from_le_bytes(
                entry[12..16].try_into().unwrap_or([0; 4]),
            ));
            let target_source = u32::from_le_bytes(entry[16..20].try_into().unwrap_or([0; 4]));
            if target == ExtentTarget::Linear {
                let end = target_data
                    .checked_add(num_sectors)
                    .and_then(|sectors| sectors.checked_mul(512))
                    .ok_or_else(|| {
                        backend_error("extent overflows the address space".to_owned())
                    })?;
                if end > image.size() {
                    return Err(backend_error(format!(
                        "extent {index} ends at {end} beyond the super partition size {}",
                        image.size()
                    )));
                }
            }
            extents.push(SuperExtent {
                num_sectors,
                target,
                target_data,
                target_source,
            });
        }

        let mut partitions = Vec::with_capacity(partitions_desc.num_entries as usize);
        for index in 0..partitions_desc.num_entries {
            let entry = table_entry(&tables, partitions_desc, index);
            let name = entry_name(&entry[0..36]);
            let attributes = u32::from_le_bytes(entry[36..40].try_into().unwrap_or([0; 4]));
            let first_extent = u32::from_le_bytes(entry[40..44].try_into().unwrap_or([0; 4]));
            let num_extents = u32::from_le_bytes(entry[44..48].try_into().unwrap_or([0; 4]));
            let group_index = u32::from_le_bytes(entry[48..52].try_into().unwrap_or([0; 4]));
            if group_index >= groups.len() as u32 {
                return Err(backend_error(format!(
                    "partition {index} references missing group {group_index}"
                )));
            }
            let extent_end = u64::from(first_extent) + u64::from(num_extents);
            if extent_end > extents.len() as u64 {
                return Err(backend_error(format!(
                    "partition {index} references extents beyond the extent table"
                )));
            }
            partitions.push(SuperPartition {
                name,
                attributes,
                group_index,
                extents: extents[first_extent as usize..extent_end as usize].to_vec(),
            });
        }

        Ok(SuperMetadata {
            header_version: (major, minor),
            geometry,
            partitions,
            groups,
            block_devices,
        })
    }

    /// Finds a logical partition by name.
    pub fn partition(&self, name: &str) -> Option<&SuperPartition> {
        self.partitions.iter().find(|part| part.name == name)
    }
}

/// Reads and validates the geometry record.
fn parse_geometry(image: &dyn DiskImage) -> Result<SuperGeometry> {
    let mut raw = [0u8; 52];
    image.read_at(GEOMETRY_OFFSET, &mut raw)?;
    let magic = u32::from_le_bytes(raw[0..4].try_into().unwrap_or([0; 4]));
    if magic != GEOMETRY_MAGIC {
        return Err(backend_error(format!(
            "super geometry magic {magic:#010x} is invalid"
        )));
    }
    let struct_size = u32::from_le_bytes(raw[4..8].try_into().unwrap_or([0; 4]));
    let (metadata_max_size, metadata_slot_count, logical_block_size) = if struct_size >= 52 {
        let mut copy = raw;
        copy[8..40].fill(0);
        if sha256(&copy) != raw[8..40] {
            return Err(backend_error("super geometry checksum mismatch".to_owned()));
        }
        (
            u32::from_le_bytes(raw[40..44].try_into().unwrap_or([0; 4])),
            u32::from_le_bytes(raw[44..48].try_into().unwrap_or([0; 4])),
            u32::from_le_bytes(raw[48..52].try_into().unwrap_or([0; 4])),
        )
    } else if struct_size >= 24 {
        let stored = u32::from_le_bytes(raw[8..12].try_into().unwrap_or([0; 4]));
        let mut copy = raw[..struct_size as usize].to_vec();
        copy[8..12].fill(0);
        if crc32(&copy) != stored {
            return Err(backend_error("super geometry checksum mismatch".to_owned()));
        }
        (
            u32::from_le_bytes(raw[12..16].try_into().unwrap_or([0; 4])),
            u32::from_le_bytes(raw[16..20].try_into().unwrap_or([0; 4])),
            u32::from_le_bytes(raw[20..24].try_into().unwrap_or([0; 4])),
        )
    } else {
        return Err(backend_error(format!(
            "super geometry struct size {struct_size} is too small"
        )));
    };
    if metadata_max_size == 0
        || metadata_max_size % 512 != 0
        || metadata_max_size > 16 * 1024 * 1024
    {
        return Err(backend_error(format!(
            "super metadata max size {metadata_max_size} is invalid"
        )));
    }
    if !(1..=3).contains(&metadata_slot_count) {
        return Err(backend_error(format!(
            "super metadata slot count {metadata_slot_count} is invalid"
        )));
    }
    if logical_block_size < 512 || logical_block_size % 512 != 0 {
        return Err(backend_error(format!(
            "super logical block size {logical_block_size} is invalid"
        )));
    }
    Ok(SuperGeometry {
        metadata_max_size,
        metadata_slot_count,
        logical_block_size,
    })
}

/// Validates the metadata header and returns its checksum scheme, table size,
/// table checksum and the offset of the first table descriptor.
fn detect_header_layout(header: &[u8]) -> Result<(ChecksumKind, u32, [u8; 32], usize)> {
    if header.len() >= 128 {
        let mut copy = header.to_vec();
        copy[12..44].fill(0);
        if sha256(&copy) == header[12..44] {
            let tables_size = u32::from_le_bytes(header[44..48].try_into().unwrap_or([0; 4]));
            let mut checksum = [0u8; 32];
            checksum.copy_from_slice(&header[48..80]);
            return Ok((ChecksumKind::Sha256, tables_size, checksum, 80));
        }
    }
    if header.len() >= 80 {
        let stored = u32::from_le_bytes(header[12..16].try_into().unwrap_or([0; 4]));
        let mut copy = header.to_vec();
        copy[12..16].fill(0);
        if crc32(&copy) == stored {
            let tables_size = u32::from_le_bytes(header[16..20].try_into().unwrap_or([0; 4]));
            let mut checksum = [0u8; 32];
            checksum[0..4].copy_from_slice(&header[20..24]);
            return Ok((ChecksumKind::Crc32, tables_size, checksum, 24));
        }
    }
    Err(backend_error(
        "liblp metadata header checksum mismatch".to_owned(),
    ))
}

/// Returns one entry of a table.
fn table_entry(tables: &[u8], descriptor: TableDescriptor, index: u32) -> &[u8] {
    let start = descriptor.offset as usize + index as usize * descriptor.entry_size as usize;
    &tables[start..start + descriptor.entry_size as usize]
}

/// Decodes a fixed-size NUL-padded UTF-8 name field.
fn entry_name(field: &[u8]) -> String {
    let end = field
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(field.len());
    String::from_utf8_lossy(&field[..end]).into_owned()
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

    #[derive(Clone, Copy)]
    enum Layout {
        Modern,
        Legacy,
    }

    struct TestPartition {
        name: &'static str,
        target_data: u64,
        num_sectors: u64,
    }

    /// Builds a super image with one group per partition plus `default`.
    fn build_super(partitions: &[TestPartition], layout: Layout) -> MemDisk {
        const SLOT_SIZE: usize = 65536;
        const IMAGE_SIZE: usize = 4 * 1024 * 1024;
        let mut disk = vec![0u8; IMAGE_SIZE];

        // Geometry.
        let mut geometry = [0u8; 52];
        geometry[0..4].copy_from_slice(&GEOMETRY_MAGIC.to_le_bytes());
        match layout {
            Layout::Modern => {
                geometry[4..8].copy_from_slice(&52u32.to_le_bytes());
                geometry[40..44].copy_from_slice(&(SLOT_SIZE as u32).to_le_bytes());
                geometry[44..48].copy_from_slice(&2u32.to_le_bytes());
                geometry[48..52].copy_from_slice(&4096u32.to_le_bytes());
                let digest = sha256(&geometry);
                geometry[8..40].copy_from_slice(&digest);
            }
            Layout::Legacy => {
                geometry[4..8].copy_from_slice(&24u32.to_le_bytes());
                geometry[12..16].copy_from_slice(&(SLOT_SIZE as u32).to_le_bytes());
                geometry[16..20].copy_from_slice(&2u32.to_le_bytes());
                geometry[20..24].copy_from_slice(&4096u32.to_le_bytes());
                let crc = crc32(&geometry[..24]);
                geometry[8..12].copy_from_slice(&crc.to_le_bytes());
            }
        }
        disk[4096..4096 + 52].copy_from_slice(&geometry);

        // Tables: groups, block devices, extents, partitions.
        let mut tables = Vec::new();
        // 2 groups: default, main.
        for name in ["default", "main"] {
            let mut entry = [0u8; 48];
            entry[..name.len()].copy_from_slice(name.as_bytes());
            entry[40..48].copy_from_slice(&1024u64.to_le_bytes());
            tables.extend_from_slice(&entry);
        }
        let groups_size = tables.len();
        // 1 block device.
        let mut device = [0u8; 64];
        device[36..44].copy_from_slice(&0u64.to_le_bytes());
        device[44..48].copy_from_slice(&4096u32.to_le_bytes());
        device[52..60].copy_from_slice(&(IMAGE_SIZE as u64).to_le_bytes());
        tables.extend_from_slice(&device);
        let devices_size = tables.len();
        // Extents.
        for part in partitions {
            let mut entry = [0u8; 24];
            entry[0..8].copy_from_slice(&part.num_sectors.to_le_bytes());
            entry[8..12].copy_from_slice(&0u32.to_le_bytes());
            entry[12..16].copy_from_slice(&(part.target_data as u32).to_le_bytes());
            tables.extend_from_slice(&entry);
        }
        let extents_size = tables.len();
        // Partitions.
        for (index, part) in partitions.iter().enumerate() {
            let mut entry = [0u8; 52];
            entry[..part.name.len()].copy_from_slice(part.name.as_bytes());
            entry[36..40].copy_from_slice(&1u32.to_le_bytes());
            entry[40..44].copy_from_slice(&(index as u32).to_le_bytes());
            entry[44..48].copy_from_slice(&1u32.to_le_bytes());
            entry[48..52].copy_from_slice(&1u32.to_le_bytes());
            tables.extend_from_slice(&entry);
        }

        // Header.
        let mut header = vec![0u8; 128];
        header[0..4].copy_from_slice(&METADATA_MAGIC.to_le_bytes());
        header[4..6].copy_from_slice(&10u16.to_le_bytes());
        header[8..12].copy_from_slice(&128u32.to_le_bytes());
        let partitions_offset = extents_size as u32;
        let descriptors = [
            (partitions_offset, partitions.len() as u32, 52u32),
            (devices_size as u32, partitions.len() as u32, 24),
            (0, 2, 48),
            (groups_size as u32, 1, 64),
        ];
        let descriptor_base = match layout {
            Layout::Modern => 80,
            Layout::Legacy => 24,
        };
        for (index, (offset, num, size)) in descriptors.iter().enumerate() {
            let at = descriptor_base + index * 12;
            header[at..at + 4].copy_from_slice(&offset.to_le_bytes());
            header[at + 4..at + 8].copy_from_slice(&num.to_le_bytes());
            header[at + 8..at + 12].copy_from_slice(&size.to_le_bytes());
        }
        let _ = (devices_size, extents_size);
        match layout {
            Layout::Modern => {
                header[44..48].copy_from_slice(&(tables.len() as u32).to_le_bytes());
                let tables_digest = sha256(&tables);
                header[48..80].copy_from_slice(&tables_digest);
                let header_digest = sha256(&header);
                header[12..44].copy_from_slice(&header_digest);
            }
            Layout::Legacy => {
                header[16..20].copy_from_slice(&(tables.len() as u32).to_le_bytes());
                header[20..24].copy_from_slice(&crc32(&tables).to_le_bytes());
                let crc = crc32(&header);
                header[12..16].copy_from_slice(&crc.to_le_bytes());
            }
        }
        let slot = METADATA_START as usize;
        disk[slot..slot + 128].copy_from_slice(&header);
        disk[slot + 128..slot + 128 + tables.len()].copy_from_slice(&tables);
        MemDisk(disk)
    }

    fn sample_partitions() -> Vec<TestPartition> {
        vec![
            TestPartition {
                name: "system",
                target_data: 2048,
                num_sectors: 2048,
            },
            TestPartition {
                name: "vendor",
                target_data: 4096,
                num_sectors: 2048,
            },
        ]
    }

    #[test]
    fn parses_modern_metadata() {
        let disk = build_super(&sample_partitions(), Layout::Modern);
        let metadata = SuperMetadata::parse(&disk).expect("parse");
        assert_eq!(metadata.header_version, (10, 0));
        assert_eq!(
            metadata.geometry,
            SuperGeometry {
                metadata_max_size: 65536,
                metadata_slot_count: 2,
                logical_block_size: 4096,
            }
        );
        assert_eq!(metadata.groups.len(), 2);
        assert_eq!(metadata.groups[1].name, "main");
        assert_eq!(metadata.groups[1].maximum_size, 1024);
        assert_eq!(metadata.block_devices.len(), 1);
        let system = metadata.partition("system").expect("system");
        assert_eq!(system.attributes, 1);
        assert_eq!(system.group_index, 1);
        assert_eq!(system.byte_len(), 2048 * 512);
        assert_eq!(system.extents[0].target, ExtentTarget::Linear);
        assert_eq!(system.extents[0].target_data, 2048);
        let vendor = metadata.partition("vendor").expect("vendor");
        assert_eq!(vendor.extents[0].target_data, 4096);
    }

    #[test]
    fn parses_legacy_metadata() {
        let disk = build_super(&sample_partitions(), Layout::Legacy);
        let metadata = SuperMetadata::parse(&disk).expect("parse");
        assert_eq!(metadata.partitions.len(), 2);
        assert_eq!(
            metadata.partition("vendor").expect("vendor").byte_len(),
            2048 * 512
        );
    }

    #[test]
    fn bad_geometry_magic_is_rejected() {
        let mut disk = build_super(&sample_partitions(), Layout::Modern);
        disk.0[4096] ^= 0xff;
        expect_backend_error(SuperMetadata::parse(&disk).unwrap_err());
    }

    #[test]
    fn bad_geometry_checksum_is_rejected() {
        let mut disk = build_super(&sample_partitions(), Layout::Modern);
        disk.0[4100] ^= 0x01; // struct_size field, checksum no longer matches
        expect_backend_error(SuperMetadata::parse(&disk).unwrap_err());
    }

    #[test]
    fn bad_header_checksum_is_rejected() {
        let mut disk = build_super(&sample_partitions(), Layout::Modern);
        let slot = METADATA_START as usize;
        disk.0[slot + 90] ^= 0xff;
        expect_backend_error(SuperMetadata::parse(&disk).unwrap_err());
    }

    #[test]
    fn bad_tables_checksum_is_rejected() {
        let mut disk = build_super(&sample_partitions(), Layout::Modern);
        let slot = METADATA_START as usize;
        disk.0[slot + 140] ^= 0xff;
        expect_backend_error(SuperMetadata::parse(&disk).unwrap_err());
    }

    #[test]
    fn bad_metadata_magic_is_rejected() {
        let mut disk = build_super(&sample_partitions(), Layout::Modern);
        let slot = METADATA_START as usize;
        disk.0[slot] ^= 0xff;
        expect_backend_error(SuperMetadata::parse(&disk).unwrap_err());
    }

    #[test]
    fn unsupported_version_is_rejected() {
        let mut disk = build_super(&sample_partitions(), Layout::Modern);
        let slot = METADATA_START as usize;
        disk.0[slot + 4] = 11;
        expect_backend_error(SuperMetadata::parse(&disk).unwrap_err());
    }

    #[test]
    fn extent_beyond_image_is_rejected() {
        let partitions = [TestPartition {
            name: "system",
            target_data: 8000,
            num_sectors: u64::MAX / 512,
        }];
        let disk = build_super(&partitions, Layout::Modern);
        expect_backend_error(SuperMetadata::parse(&disk).unwrap_err());
    }

    #[test]
    fn missing_geometry_is_rejected() {
        let disk = MemDisk(vec![0u8; 8192]);
        expect_backend_error(SuperMetadata::parse(&disk).unwrap_err());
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
