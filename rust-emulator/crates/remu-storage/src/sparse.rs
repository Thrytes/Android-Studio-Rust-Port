//! Android sparse image backend.
//!
//! Android ships large partition images in the *sparse* format defined by
//! `system/core/libsparse`: a 28-byte file header followed by chunks that are
//! either raw data, a repeated 4-byte fill pattern, or "don't care" (holes).
//! The format is a compact encoding of a much larger flat image, so it is
//! decoded lazily: only the chunk table is read at open time, and data blocks
//! are read from the host file on demand.
//!
//! The backend is read-only: sparse images are an import/distribution format,
//! not something the guest writes back. Writes are rejected with
//! [`remu_core::Error::InvalidState`]. All header fields are treated as
//! untrusted input and validated before use.

use std::fs::File;
use std::path::Path;

use remu_core::{Error, Result};

use crate::fileio::read_exact_at;
use crate::DiskImage;

/// Backend identifier used in structured [`Error::Backend`] values.
const BACKEND: &str = "storage";

/// Magic number at the start of an Android sparse image (`0xed26ff3a`).
pub const SPARSE_MAGIC: u32 = 0xed26_ff3a;

/// Size of the fixed part of the sparse file header.
const FILE_HEADER_SIZE: usize = 28;
/// Size of the fixed part of a sparse chunk header.
const CHUNK_HEADER_SIZE: usize = 12;

const CHUNK_TYPE_RAW: u16 = 0xcac1;
const CHUNK_TYPE_FILL: u16 = 0xcac2;
const CHUNK_TYPE_DONT_CARE: u16 = 0xcac3;
const CHUNK_TYPE_CRC32: u16 = 0xcac4;

/// Header of an Android sparse image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SparseHeader {
    /// Format major version (1 for the current format).
    pub major_version: u16,
    /// Format minor version.
    pub minor_version: u16,
    /// Size of the file header in bytes (at least 28).
    pub file_header_size: u16,
    /// Size of each chunk header in bytes (at least 12).
    pub chunk_header_size: u16,
    /// Output block size in bytes (a multiple of 4).
    pub block_size: u32,
    /// Number of blocks in the expanded image.
    pub total_blocks: u32,
    /// Number of chunks in the file.
    pub total_chunks: u32,
    /// CRC32 of the expanded image (0 when not provided).
    pub image_checksum: u32,
}

impl SparseHeader {
    /// Expanded image size in bytes.
    pub fn expanded_size(&self) -> u64 {
        u64::from(self.block_size) * u64::from(self.total_blocks)
    }
}

#[derive(Debug)]
enum ChunkKind {
    /// Verbatim data stored at `file_offset`.
    Raw { file_offset: u64 },
    /// A 4-byte pattern repeated over the whole chunk.
    Fill { pattern: [u8; 4] },
    /// A hole; reads return zeros.
    DontCare,
}

#[derive(Debug)]
struct Chunk {
    /// Start of the chunk in the expanded image.
    offset: u64,
    /// Length of the chunk in the expanded image.
    len: u64,
    kind: ChunkKind,
}

/// A read-only [`DiskImage`] view of an Android sparse image.
#[derive(Debug)]
pub struct SparseImage {
    file: File,
    size: u64,
    header: SparseHeader,
    chunks: Vec<Chunk>,
}

impl SparseImage {
    /// Opens an Android sparse image.
    ///
    /// The header and the chunk table are parsed and validated eagerly; data
    /// is read on demand. The file is opened read-only.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Backend`] when the file cannot be opened or is not a
    /// well-formed sparse image (bad magic, unsupported version, truncated or
    /// inconsistent chunk table, ...).
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let file = File::open(path).map_err(|error| {
            backend_error(format!(
                "failed to open sparse image `{}`: {error}",
                path.display()
            ))
        })?;
        let file_len = file
            .metadata()
            .map_err(|error| {
                backend_error(format!(
                    "failed to read metadata of `{}`: {error}",
                    path.display()
                ))
            })?
            .len();
        Self::from_file(file, file_len)
    }

    fn from_file(file: File, file_len: u64) -> Result<Self> {
        let mut raw_header = [0u8; FILE_HEADER_SIZE];
        read_exact_at(&file, 0, &mut raw_header)
            .map_err(|error| backend_error(format!("sparse image header is truncated: {error}")))?;
        let header = parse_header(&raw_header)?;

        // The chunk table starts after the (possibly larger) file header.
        let mut position = u64::from(header.file_header_size);
        let block_size = u64::from(header.block_size);
        let mut chunks = Vec::new();
        let mut expanded = 0u64;
        for index in 0..header.total_chunks {
            if position.checked_add(u64::from(header.chunk_header_size)) > Some(file_len) {
                return Err(backend_error(format!(
                    "chunk {index} header extends beyond the end of the image"
                )));
            }
            let mut chunk_header = [0u8; CHUNK_HEADER_SIZE];
            read_exact_at(&file, position, &mut chunk_header).map_err(|error| {
                backend_error(format!("failed to read chunk {index} header: {error}"))
            })?;
            let chunk_type = u16::from_le_bytes([chunk_header[0], chunk_header[1]]);
            let chunk_blocks = u32::from_le_bytes([
                chunk_header[4],
                chunk_header[5],
                chunk_header[6],
                chunk_header[7],
            ]);
            let total_size = u32::from_le_bytes([
                chunk_header[8],
                chunk_header[9],
                chunk_header[10],
                chunk_header[11],
            ]);
            let payload_offset = position + u64::from(header.chunk_header_size);
            let payload_size = u64::from(total_size)
                .checked_sub(u64::from(header.chunk_header_size))
                .ok_or_else(|| {
                    backend_error(format!(
                        "chunk {index} total size {total_size} is smaller than the chunk header"
                    ))
                })?;
            if payload_offset
                .checked_add(payload_size)
                .is_none_or(|end| end > file_len)
            {
                return Err(backend_error(format!(
                    "chunk {index} payload extends beyond the end of the image"
                )));
            }
            let chunk_len = u64::from(chunk_blocks) * block_size;
            let kind = match chunk_type {
                CHUNK_TYPE_RAW => {
                    if payload_size != chunk_len {
                        return Err(backend_error(format!(
                            "raw chunk {index} carries {payload_size} bytes for {chunk_blocks} blocks"
                        )));
                    }
                    ChunkKind::Raw {
                        file_offset: payload_offset,
                    }
                }
                CHUNK_TYPE_FILL => {
                    if payload_size != 4 {
                        return Err(backend_error(format!(
                            "fill chunk {index} carries {payload_size} bytes instead of a 4-byte pattern"
                        )));
                    }
                    let mut pattern = [0u8; 4];
                    read_exact_at(&file, payload_offset, &mut pattern).map_err(|error| {
                        backend_error(format!(
                            "failed to read fill pattern of chunk {index}: {error}"
                        ))
                    })?;
                    ChunkKind::Fill { pattern }
                }
                CHUNK_TYPE_DONT_CARE => {
                    if payload_size != 0 {
                        return Err(backend_error(format!(
                            "don't-care chunk {index} carries {payload_size} bytes"
                        )));
                    }
                    ChunkKind::DontCare
                }
                CHUNK_TYPE_CRC32 => {
                    if chunk_blocks != 0 || payload_size != 4 {
                        return Err(backend_error(format!(
                            "crc32 chunk {index} must have no blocks and a 4-byte payload"
                        )));
                    }
                    position = payload_offset + payload_size;
                    continue;
                }
                other => {
                    return Err(backend_error(format!(
                        "chunk {index} has unknown type {other:#06x}"
                    )));
                }
            };
            expanded = expanded.checked_add(chunk_len).ok_or_else(|| {
                backend_error(format!("chunk {index} overflows the expanded image size"))
            })?;
            if expanded > header.expanded_size() {
                return Err(backend_error(format!(
                    "chunk {index} overflows the declared image size {}",
                    header.expanded_size()
                )));
            }
            chunks.push(Chunk {
                offset: expanded - chunk_len,
                len: chunk_len,
                kind,
            });
            position = payload_offset + payload_size;
        }
        if expanded != header.expanded_size() {
            return Err(backend_error(format!(
                "chunks cover {expanded} bytes but the header declares {}",
                header.expanded_size()
            )));
        }
        Ok(Self {
            file,
            size: header.expanded_size(),
            header,
            chunks,
        })
    }

    /// The parsed sparse header.
    pub fn header(&self) -> SparseHeader {
        self.header
    }
}

fn parse_header(raw: &[u8; FILE_HEADER_SIZE]) -> Result<SparseHeader> {
    let magic = u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]);
    if magic != SPARSE_MAGIC {
        return Err(backend_error(format!(
            "not an Android sparse image: magic {magic:#010x}"
        )));
    }
    let header = SparseHeader {
        major_version: u16::from_le_bytes([raw[4], raw[5]]),
        minor_version: u16::from_le_bytes([raw[6], raw[7]]),
        file_header_size: u16::from_le_bytes([raw[8], raw[9]]),
        chunk_header_size: u16::from_le_bytes([raw[10], raw[11]]),
        block_size: u32::from_le_bytes([raw[12], raw[13], raw[14], raw[15]]),
        total_blocks: u32::from_le_bytes([raw[16], raw[17], raw[18], raw[19]]),
        total_chunks: u32::from_le_bytes([raw[20], raw[21], raw[22], raw[23]]),
        image_checksum: u32::from_le_bytes([raw[24], raw[25], raw[26], raw[27]]),
    };
    if header.major_version > 1 {
        return Err(backend_error(format!(
            "unsupported sparse format version {}.{}",
            header.major_version, header.minor_version
        )));
    }
    if usize::from(header.file_header_size) < FILE_HEADER_SIZE
        || usize::from(header.chunk_header_size) < CHUNK_HEADER_SIZE
    {
        return Err(backend_error(format!(
            "sparse header sizes {} / {} are too small",
            header.file_header_size, header.chunk_header_size
        )));
    }
    if header.block_size == 0 || !header.block_size.is_multiple_of(4) {
        return Err(backend_error(format!(
            "sparse block size {} is not a positive multiple of 4",
            header.block_size
        )));
    }
    Ok(header)
}

impl DiskImage for SparseImage {
    fn size(&self) -> u64 {
        self.size
    }

    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> Result<()> {
        if buffer.is_empty() {
            return Ok(());
        }
        let end = offset
            .checked_add(u64::try_from(buffer.len()).unwrap_or(u64::MAX))
            .ok_or_else(|| {
                backend_error(format!(
                    "access at offset {offset} (+{} bytes) overflows the address space",
                    buffer.len()
                ))
            })?;
        if end > self.size {
            return Err(backend_error(format!(
                "access at offset {offset} (+{} bytes) exceeds image size {}",
                buffer.len(),
                self.size
            )));
        }
        // First chunk that ends after `offset`.
        let mut index = self
            .chunks
            .partition_point(|chunk| chunk.offset + chunk.len <= offset);
        let mut filled = 0usize;
        while filled < buffer.len() {
            let chunk = self.chunks.get(index).ok_or_else(|| {
                backend_error(format!("no chunk covers offset {}", offset + filled as u64))
            })?;
            let chunk_end = chunk.offset + chunk.len;
            let copy_start = (offset + filled as u64).max(chunk.offset);
            let copy_end = end.min(chunk_end);
            let copy_len = usize::try_from(copy_end - copy_start)
                .map_err(|_| backend_error("chunk range does not fit in memory"))?;
            let within = copy_start - chunk.offset;
            let target = &mut buffer[filled..filled + copy_len];
            match &chunk.kind {
                ChunkKind::Raw { file_offset } => {
                    read_exact_at(&self.file, file_offset + within, target).map_err(|error| {
                        backend_error(format!(
                            "read at offset {copy_start} from the sparse image failed: {error}"
                        ))
                    })?;
                }
                ChunkKind::Fill { pattern } => {
                    for (index, byte) in target.iter_mut().enumerate() {
                        *byte = pattern[(within as usize + index) % 4];
                    }
                }
                ChunkKind::DontCare => target.fill(0),
            }
            filled += copy_len;
            index += 1;
        }
        Ok(())
    }

    fn write_at(&mut self, _offset: u64, _buffer: &[u8]) -> Result<()> {
        Err(Error::InvalidState(
            "cannot write to a read-only Android sparse image".to_owned(),
        ))
    }

    fn flush(&mut self) -> Result<()> {
        Ok(())
    }

    fn is_read_only(&self) -> bool {
        true
    }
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
    use std::io::Write as _;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_ID: AtomicU64 = AtomicU64::new(0);

    struct TempImage {
        path: PathBuf,
    }

    impl TempImage {
        fn new(label: &str) -> Self {
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "remu-storage-sparse-{label}-{}-{id}.img",
                std::process::id()
            ));
            let _ = std::fs::remove_file(&path);
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempImage {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.path);
        }
    }

    /// One chunk of a synthetic sparse image.
    enum TestChunk {
        Raw(Vec<u8>),
        Fill([u8; 4], u32),
        DontCare(u32),
        Crc32(u32),
    }

    /// Writes a sparse image with `block_size`-sized blocks and returns the
    /// expanded content the reader must produce.
    fn write_sparse(
        path: &Path,
        block_size: u32,
        chunks: &[TestChunk],
        declared_blocks: Option<u32>,
        magic: u32,
        major: u16,
    ) -> Vec<u8> {
        let mut expanded = Vec::new();
        let mut file = std::fs::File::create(path).expect("create sparse image");
        let total_chunks = chunks.len() as u32;
        let total_blocks = declared_blocks.unwrap_or_else(|| {
            chunks
                .iter()
                .map(|chunk| match chunk {
                    TestChunk::Raw(data) => data.len() as u32 / block_size,
                    TestChunk::Fill(_, blocks) | TestChunk::DontCare(blocks) => *blocks,
                    TestChunk::Crc32(_) => 0,
                })
                .sum()
        });
        let mut header = Vec::new();
        header.extend_from_slice(&magic.to_le_bytes());
        header.extend_from_slice(&major.to_le_bytes());
        header.extend_from_slice(&0u16.to_le_bytes());
        header.extend_from_slice(&28u16.to_le_bytes());
        header.extend_from_slice(&12u16.to_le_bytes());
        header.extend_from_slice(&block_size.to_le_bytes());
        header.extend_from_slice(&total_blocks.to_le_bytes());
        header.extend_from_slice(&total_chunks.to_le_bytes());
        header.extend_from_slice(&0u32.to_le_bytes());
        file.write_all(&header).expect("header");

        for chunk in chunks {
            let (kind, blocks, payload): (u16, u32, Vec<u8>) = match chunk {
                TestChunk::Raw(data) => {
                    (CHUNK_TYPE_RAW, data.len() as u32 / block_size, data.clone())
                }
                TestChunk::Fill(pattern, blocks) => (CHUNK_TYPE_FILL, *blocks, pattern.to_vec()),
                TestChunk::DontCare(blocks) => (CHUNK_TYPE_DONT_CARE, *blocks, Vec::new()),
                TestChunk::Crc32(value) => (CHUNK_TYPE_CRC32, 0, value.to_le_bytes().to_vec()),
            };
            let mut chunk_header = Vec::new();
            chunk_header.extend_from_slice(&kind.to_le_bytes());
            chunk_header.extend_from_slice(&0u16.to_le_bytes());
            chunk_header.extend_from_slice(&blocks.to_le_bytes());
            chunk_header.extend_from_slice(&((12 + payload.len()) as u32).to_le_bytes());
            file.write_all(&chunk_header).expect("chunk header");
            file.write_all(&payload).expect("chunk payload");
            match chunk {
                TestChunk::Raw(data) => expanded.extend_from_slice(data),
                TestChunk::Fill(pattern, blocks) => {
                    let filled: Vec<u8> = pattern
                        .iter()
                        .copied()
                        .cycle()
                        .take((blocks * block_size) as usize)
                        .collect();
                    expanded.extend_from_slice(&filled);
                }
                TestChunk::DontCare(blocks) => {
                    expanded.extend(std::iter::repeat_n(0u8, (blocks * block_size) as usize));
                }
                TestChunk::Crc32(_) => {}
            }
        }
        expanded
    }

    fn pattern(len: usize, seed: u8) -> Vec<u8> {
        (0..len)
            .map(|index| seed.wrapping_add(index as u8))
            .collect()
    }

    #[test]
    fn mixed_chunks_expand_correctly() {
        let temp = TempImage::new("mixed");
        let raw_a = pattern(4096, 0x10);
        let raw_b = pattern(4096, 0x80);
        let expected = write_sparse(
            temp.path(),
            4096,
            &[
                TestChunk::Raw(raw_a.clone()),
                TestChunk::Fill([0xaa, 0xbb, 0xcc, 0xdd], 2),
                TestChunk::DontCare(1),
                TestChunk::Raw(raw_b.clone()),
            ],
            None,
            SPARSE_MAGIC,
            1,
        );
        let image = SparseImage::open(temp.path()).expect("open");
        assert_eq!(image.size(), expected.len() as u64);
        assert_eq!(image.header().block_size, 4096);
        assert!(image.is_read_only());
        let mut readback = vec![0u8; expected.len()];
        image.read_at(0, &mut readback).expect("full read");
        assert_eq!(readback, expected);
    }

    #[test]
    fn reads_across_chunk_boundaries() {
        let temp = TempImage::new("boundary");
        let raw = pattern(4096, 0x01);
        let expected = write_sparse(
            temp.path(),
            4096,
            &[
                TestChunk::Raw(raw.clone()),
                TestChunk::Fill([1, 2, 3, 4], 1),
                TestChunk::DontCare(1),
            ],
            None,
            SPARSE_MAGIC,
            1,
        );
        let image = SparseImage::open(temp.path()).expect("open");
        // Straddle raw -> fill.
        let mut span = vec![0u8; 16];
        image.read_at(4088, &mut span).expect("read");
        assert_eq!(&span, &expected[4088..4104]);
        // Straddle fill -> hole.
        image.read_at(8190, &mut span).expect("read");
        assert_eq!(&span, &expected[8190..8206]);
        // Odd offset inside the fill chunk.
        let mut odd = vec![0u8; 7];
        image.read_at(4097, &mut odd).expect("read");
        assert_eq!(&odd, &expected[4097..4104]);
    }

    #[test]
    fn crc32_chunk_is_accepted_and_skipped() {
        let temp = TempImage::new("crc");
        let expected = write_sparse(
            temp.path(),
            512,
            &[
                TestChunk::Raw(pattern(512, 0x40)),
                TestChunk::Crc32(0xdead_beef),
            ],
            None,
            SPARSE_MAGIC,
            1,
        );
        let image = SparseImage::open(temp.path()).expect("open");
        assert_eq!(image.size(), 512);
        let mut readback = vec![0u8; 512];
        image.read_at(0, &mut readback).expect("read");
        assert_eq!(readback, expected);
    }

    #[test]
    fn writes_are_rejected() {
        let temp = TempImage::new("writes");
        write_sparse(
            temp.path(),
            512,
            &[TestChunk::Raw(vec![7; 512])],
            None,
            SPARSE_MAGIC,
            1,
        );
        let mut image = SparseImage::open(temp.path()).expect("open");
        match image.write_at(0, &[1]).unwrap_err() {
            Error::InvalidState(_) => {}
            other => panic!("expected InvalidState, got {other:?}"),
        }
        // Even an empty write is still a write request.
        assert!(image.write_at(0, &[]).is_err());
        image.flush().expect("flush is a no-op");
    }

    #[test]
    fn out_of_bounds_reads_are_rejected() {
        let temp = TempImage::new("bounds");
        write_sparse(
            temp.path(),
            512,
            &[TestChunk::Raw(vec![7; 1024])],
            None,
            SPARSE_MAGIC,
            1,
        );
        let image = SparseImage::open(temp.path()).expect("open");
        let mut buffer = [0u8; 4];
        expect_backend_error(image.read_at(1024, &mut buffer).unwrap_err());
        expect_backend_error(image.read_at(1021, &mut buffer).unwrap_err());
        expect_backend_error(image.read_at(u64::MAX, &mut buffer).unwrap_err());
        image.read_at(1020, &mut buffer).expect("last bytes");
        image.read_at(0, &mut []).expect("empty read");
        image.read_at(1024, &mut []).expect("empty read at end");
    }

    #[test]
    fn bad_magic_is_rejected() {
        let temp = TempImage::new("magic");
        write_sparse(temp.path(), 512, &[], Some(0), 0x1234_5678, 1);
        expect_backend_error(SparseImage::open(temp.path()).unwrap_err());
    }

    #[test]
    fn unsupported_major_version_is_rejected() {
        let temp = TempImage::new("version");
        write_sparse(temp.path(), 512, &[], Some(0), SPARSE_MAGIC, 2);
        expect_backend_error(SparseImage::open(temp.path()).unwrap_err());
    }

    #[test]
    fn zero_block_size_is_rejected() {
        let temp = TempImage::new("blocksize");
        write_sparse(temp.path(), 0, &[], Some(0), SPARSE_MAGIC, 1);
        expect_backend_error(SparseImage::open(temp.path()).unwrap_err());
    }

    #[test]
    fn truncated_chunk_payload_is_rejected() {
        let temp = TempImage::new("truncated");
        write_sparse(
            temp.path(),
            512,
            &[TestChunk::Raw(vec![7; 512])],
            None,
            SPARSE_MAGIC,
            1,
        );
        // Cut the payload short.
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(temp.path())
            .expect("open");
        file.set_len(28 + 12 + 100).expect("truncate");
        expect_backend_error(SparseImage::open(temp.path()).unwrap_err());
    }

    #[test]
    fn chunk_overrunning_declared_size_is_rejected() {
        let temp = TempImage::new("overrun");
        write_sparse(
            temp.path(),
            512,
            &[TestChunk::Raw(vec![7; 1024])],
            Some(1),
            SPARSE_MAGIC,
            1,
        );
        expect_backend_error(SparseImage::open(temp.path()).unwrap_err());
    }

    #[test]
    fn chunks_not_covering_the_declared_size_are_rejected() {
        let temp = TempImage::new("underrun");
        write_sparse(
            temp.path(),
            512,
            &[TestChunk::Raw(vec![7; 512])],
            Some(2),
            SPARSE_MAGIC,
            1,
        );
        expect_backend_error(SparseImage::open(temp.path()).unwrap_err());
    }

    #[test]
    fn unknown_chunk_type_is_rejected() {
        let temp = TempImage::new("unknown");
        let mut file = std::fs::File::create(temp.path()).expect("create");
        let mut header = Vec::new();
        header.extend_from_slice(&SPARSE_MAGIC.to_le_bytes());
        header.extend_from_slice(&1u16.to_le_bytes());
        header.extend_from_slice(&0u16.to_le_bytes());
        header.extend_from_slice(&28u16.to_le_bytes());
        header.extend_from_slice(&12u16.to_le_bytes());
        header.extend_from_slice(&512u32.to_le_bytes());
        header.extend_from_slice(&1u32.to_le_bytes());
        header.extend_from_slice(&1u32.to_le_bytes());
        header.extend_from_slice(&0u32.to_le_bytes());
        file.write_all(&header).expect("header");
        file.write_all(&0x1234u16.to_le_bytes()).expect("type");
        file.write_all(&0u16.to_le_bytes()).expect("reserved");
        file.write_all(&1u32.to_le_bytes()).expect("blocks");
        file.write_all(&(12u32 + 512).to_le_bytes()).expect("size");
        file.write_all(&[0u8; 512]).expect("payload");
        expect_backend_error(SparseImage::open(temp.path()).unwrap_err());
    }

    #[test]
    fn raw_chunk_with_wrong_payload_size_is_rejected() {
        let temp = TempImage::new("rawsize");
        let mut file = std::fs::File::create(temp.path()).expect("create");
        let mut header = Vec::new();
        header.extend_from_slice(&SPARSE_MAGIC.to_le_bytes());
        header.extend_from_slice(&1u16.to_le_bytes());
        header.extend_from_slice(&0u16.to_le_bytes());
        header.extend_from_slice(&28u16.to_le_bytes());
        header.extend_from_slice(&12u16.to_le_bytes());
        header.extend_from_slice(&512u32.to_le_bytes());
        header.extend_from_slice(&1u32.to_le_bytes());
        header.extend_from_slice(&1u32.to_le_bytes());
        header.extend_from_slice(&0u32.to_le_bytes());
        file.write_all(&header).expect("header");
        file.write_all(&CHUNK_TYPE_RAW.to_le_bytes()).expect("type");
        file.write_all(&0u16.to_le_bytes()).expect("reserved");
        file.write_all(&1u32.to_le_bytes()).expect("blocks");
        file.write_all(&(12u32 + 128).to_le_bytes()).expect("size");
        file.write_all(&[0u8; 128]).expect("payload");
        expect_backend_error(SparseImage::open(temp.path()).unwrap_err());
    }

    #[test]
    fn open_missing_file_reports_backend_error() {
        let temp = TempImage::new("missing");
        expect_backend_error(SparseImage::open(temp.path()).unwrap_err());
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
