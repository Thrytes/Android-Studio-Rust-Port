//! Versioned, checksum-validated snapshot header and metadata format (Phase 10H).
//!
//! Provides explicit, bounds-checked serialization for emulator snapshots without
//! external dependencies or unvalidated raw memory dumps. Incompatible, truncated,
//! or corrupted headers are rejected safely before any restore begins.

use crate::{error::Error, Result};

/// Fixed magic header identifying a REMU snapshot file.
pub const SNAPSHOT_MAGIC: &[u8; 8] = b"REMUSNP1";
/// Current snapshot format version.
pub const SNAPSHOT_VERSION: u32 = 1;
/// Hard ceiling on serialized header string lengths (prevents DoS allocations).
pub const MAX_FIELD_LEN: usize = 256;
/// Hard ceiling on guest RAM size accepted in a snapshot header (64 GiB).
pub const MAX_SNAPSHOT_RAM_BYTES: u64 = 64 * 1024 * 1024 * 1024;

/// Validated metadata header describing one emulator snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnapshotHeader {
    /// Snapshot format version (`SNAPSHOT_VERSION`).
    pub version: u32,
    /// Configured vCPU count (1, 2, or 4).
    pub vcpus: u32,
    /// Configured guest RAM in bytes (page-aligned).
    pub ram_bytes: u64,
    /// Whether the snapshot captured sparse (ballooned) RAM metadata.
    pub sparse_ram: bool,
    /// Whether accelerated renderer (`gfxstream`) state was active.
    pub gpu_accelerated: bool,
    /// Instance identifier.
    pub instance_id: String,
    /// Guest kernel SHA-256 hex identity.
    pub kernel_sha256: String,
    /// Payload byte length following the header.
    pub payload_bytes: u64,
    /// FNV-1a 64-bit integrity checksum over the payload bytes.
    pub payload_checksum: u64,
}

impl SnapshotHeader {
    /// Computes a deterministic 64-bit FNV-1a checksum over `data`.
    pub fn checksum(data: &[u8]) -> u64 {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for &byte in data {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
        hash
    }

    /// Validates invariants before writing or restoring a snapshot.
    pub fn validate(&self) -> Result<()> {
        if self.version != SNAPSHOT_VERSION {
            return Err(Error::invalid_config(format!(
                "unsupported snapshot version {} (expected {SNAPSHOT_VERSION})",
                self.version
            )));
        }
        if !matches!(self.vcpus, 1 | 2 | 4) {
            return Err(Error::invalid_config(format!(
                "unsupported snapshot vcpu count {}",
                self.vcpus
            )));
        }
        if self.ram_bytes == 0
            || self.ram_bytes > MAX_SNAPSHOT_RAM_BYTES
            || !self.ram_bytes.is_multiple_of(4096)
        {
            return Err(Error::invalid_config("invalid snapshot ram_bytes"));
        }
        if self.instance_id.is_empty()
            || self.instance_id.len() > 32
            || !self
                .instance_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(Error::invalid_config("invalid snapshot instance_id"));
        }
        if self.kernel_sha256.len() != 64
            || !self.kernel_sha256.bytes().all(|b| b.is_ascii_hexdigit())
            || self.payload_bytes > MAX_SNAPSHOT_RAM_BYTES
            || self.sparse_ram
        {
            return Err(Error::invalid_config("invalid snapshot kernel_sha256"));
        }
        if self.gpu_accelerated {
            return Err(Error::invalid_config(
                "accelerated gfxstream snapshots are not yet supported",
            ));
        }
        Ok(())
    }

    /// Verifies compatibility against a target VM configuration before restore.
    pub fn check_compatible(
        &self,
        expected_vcpus: u32,
        expected_ram_bytes: u64,
        expected_kernel_sha256: &str,
    ) -> Result<()> {
        self.validate()?;
        if self.vcpus != expected_vcpus {
            return Err(Error::invalid_config("snapshot vCPU count mismatch"));
        }
        if self.ram_bytes != expected_ram_bytes {
            return Err(Error::invalid_config("snapshot RAM size mismatch"));
        }
        if self.kernel_sha256 != expected_kernel_sha256 {
            return Err(Error::invalid_config("snapshot kernel identity mismatch"));
        }
        Ok(())
    }

    /// Encodes the header into a length-bounded binary frame.
    pub fn encode(&self) -> Result<Vec<u8>> {
        self.validate()?;
        let mut out = Vec::with_capacity(128);
        out.extend_from_slice(SNAPSHOT_MAGIC);
        out.extend_from_slice(&self.version.to_le_bytes());
        out.extend_from_slice(&self.vcpus.to_le_bytes());
        out.extend_from_slice(&self.ram_bytes.to_le_bytes());
        out.push(u8::from(self.sparse_ram));
        out.push(u8::from(self.gpu_accelerated));
        out.extend_from_slice(&self.payload_bytes.to_le_bytes());
        out.extend_from_slice(&self.payload_checksum.to_le_bytes());
        write_str(&mut out, &self.instance_id);
        write_str(&mut out, &self.kernel_sha256);
        let hdr_crc = Self::checksum(&out);
        out.extend_from_slice(&hdr_crc.to_le_bytes());
        Ok(out)
    }

    /// Decodes and validates a snapshot header from `bytes`.
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > 570 || bytes.len() < 8 + 4 + 4 + 8 + 2 + 8 + 8 + 4 + 4 + 8 {
            return Err(Error::invalid_config("snapshot header truncated"));
        }
        if &bytes[..8] != SNAPSHOT_MAGIC {
            return Err(Error::invalid_config("invalid snapshot magic"));
        }
        let body_len = bytes.len() - 8;
        let expected_crc = u64::from_le_bytes(
            bytes[body_len..]
                .try_into()
                .map_err(|_| Error::invalid_config("truncated header checksum"))?,
        );
        if Self::checksum(&bytes[..body_len]) != expected_crc {
            return Err(Error::invalid_config("snapshot header checksum mismatch"));
        }
        let body = &bytes[..body_len];
        let mut off = 8usize;
        let version = read_u32(body, &mut off)?;
        let vcpus = read_u32(body, &mut off)?;
        let ram_bytes = read_u64(body, &mut off)?;
        let sparse_ram = read_u8(body, &mut off)? != 0;
        let gpu_accelerated = read_u8(body, &mut off)? != 0;
        let payload_bytes = read_u64(body, &mut off)?;
        let payload_checksum = read_u64(body, &mut off)?;
        let instance_id = read_str(body, &mut off)?;
        let kernel_sha256 = read_str(body, &mut off)?;
        if off != body.len() || body[24] > 1 || body[25] > 1 {
            return Err(Error::invalid_config("noncanonical snapshot header"));
        }
        let header = Self {
            version,
            vcpus,
            ram_bytes,
            sparse_ram,
            gpu_accelerated,
            instance_id,
            kernel_sha256,
            payload_bytes,
            payload_checksum,
        };
        header.validate()?;
        Ok(header)
    }
}

fn write_str(out: &mut Vec<u8>, s: &str) {
    let len = s.len() as u32;
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(s.as_bytes());
}

fn read_u8(buf: &[u8], off: &mut usize) -> Result<u8> {
    let b = *buf
        .get(*off)
        .ok_or_else(|| Error::invalid_config("snapshot header truncated"))?;
    *off += 1;
    Ok(b)
}

fn read_u32(buf: &[u8], off: &mut usize) -> Result<u32> {
    let end = off
        .checked_add(4)
        .ok_or_else(|| Error::invalid_config("snapshot offset overflow"))?;
    let s = buf
        .get(*off..end)
        .ok_or_else(|| Error::invalid_config("snapshot header truncated"))?;
    *off = end;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn read_u64(buf: &[u8], off: &mut usize) -> Result<u64> {
    let end = off
        .checked_add(8)
        .ok_or_else(|| Error::invalid_config("snapshot offset overflow"))?;
    let s = buf
        .get(*off..end)
        .ok_or_else(|| Error::invalid_config("snapshot header truncated"))?;
    *off = end;
    Ok(u64::from_le_bytes([
        s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7],
    ]))
}

fn read_str(buf: &[u8], off: &mut usize) -> Result<String> {
    let len = read_u32(buf, off)? as usize;
    if len > MAX_FIELD_LEN {
        return Err(Error::invalid_config(
            "snapshot string exceeds maximum length",
        ));
    }
    let end = off
        .checked_add(len)
        .ok_or_else(|| Error::invalid_config("snapshot string overflow"))?;
    let s = buf
        .get(*off..end)
        .ok_or_else(|| Error::invalid_config("snapshot string truncated"))?;
    *off = end;
    std::str::from_utf8(s)
        .map(str::to_owned)
        .map_err(|_| Error::invalid_config("snapshot string is not valid UTF-8"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> SnapshotHeader {
        SnapshotHeader {
            version: SNAPSHOT_VERSION,
            vcpus: 1,
            ram_bytes: 2048 * 1024 * 1024,
            sparse_ram: false,
            gpu_accelerated: false,
            instance_id: "default".to_owned(),
            kernel_sha256: "8fc142139a834d2c8fc142139a834d2c8fc142139a834d2c8fc142139a834d2c"
                .to_owned(),
            payload_bytes: 16,
            payload_checksum: SnapshotHeader::checksum(&[1u8; 16]),
        }
    }

    #[test]
    fn snapshot_header_roundtrips_and_validates_compatibility() {
        let hdr = sample();
        let raw = hdr.encode().unwrap();
        let decoded = SnapshotHeader::decode(&raw).unwrap();
        assert_eq!(decoded, hdr);
        assert!(decoded
            .check_compatible(
                1,
                2048 * 1024 * 1024,
                "8fc142139a834d2c8fc142139a834d2c8fc142139a834d2c8fc142139a834d2c"
            )
            .is_ok());
        assert!(decoded
            .check_compatible(
                2,
                2048 * 1024 * 1024,
                "8fc142139a834d2c8fc142139a834d2c8fc142139a834d2c8fc142139a834d2c"
            )
            .is_err());
        assert!(decoded
            .check_compatible(
                1,
                1536 * 1024 * 1024,
                "8fc142139a834d2c8fc142139a834d2c8fc142139a834d2c8fc142139a834d2c"
            )
            .is_err());
        assert!(decoded
            .check_compatible(1, 2048 * 1024 * 1024, "different")
            .is_err());
    }

    #[test]
    fn rejects_noncanonical_and_oversize_headers() {
        let bytes = sample().encode().unwrap();
        for end in 0..bytes.len() {
            assert!(SnapshotHeader::decode(&bytes[..end]).is_err());
        }
        for offset in [24, 25, bytes.len() - 8] {
            let mut bad = bytes[..bytes.len() - 8].to_vec();
            if offset == bad.len() {
                bad.push(0);
            } else {
                bad[offset] = 2;
            }
            bad.extend_from_slice(&SnapshotHeader::checksum(&bad).to_le_bytes());
            assert!(SnapshotHeader::decode(&bad).is_err());
        }
        let mut header = sample();
        header.payload_bytes = u64::MAX;
        assert!(header.encode().is_err());
        assert!(SnapshotHeader::decode(&[0; 571]).is_err());
    }

    #[test]
    fn rejects_corrupted_truncated_and_accelerated_snapshots() {
        let hdr = sample();
        let mut raw = hdr.encode().unwrap();
        assert!(SnapshotHeader::decode(&raw[..10]).is_err());
        raw[10] ^= 0xFF;
        assert!(SnapshotHeader::decode(&raw).is_err());

        let mut accel = sample();
        accel.gpu_accelerated = true;
        assert!(accel.encode().is_err());
    }
}
