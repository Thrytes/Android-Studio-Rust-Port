//! Raw disk image backed by a host file.
//!
//! The file is opened with the standard library only; the image is never
//! loaded into memory as a whole. Reads and writes use positional I/O so the
//! same file handle can serve requests without a seek cursor race.
//!
//! Sparse files: on NTFS (and most Unix filesystems) a raw image written
//! sparsely is stored sparsely by the host filesystem automatically; the
//! backend does not preallocate or zero-fill.

use std::fs::{File, OpenOptions};
use std::path::Path;

use remu_core::{Error, Result};

use crate::fileio::{read_exact_at, write_all_at};
use crate::DiskImage;

/// Backend identifier used in structured [`Error::Backend`] values.
const BACKEND: &str = "storage";

/// A flat disk image stored verbatim in a host file.
///
/// Every access is bounds-checked against the image size captured when the
/// image was opened: a request whose `offset + length` exceeds the image (or
/// overflows `u64`) is rejected before any host I/O happens. Zero-length
/// accesses are no-ops and always succeed. The image is never mapped or
/// buffered in memory by this backend; each call transfers at most the
/// caller's buffer.
#[derive(Debug)]
pub struct RawDiskImage {
    file: File,
    size: u64,
    read_only: bool,
}

impl RawDiskImage {
    /// Opens an existing image; `read_only` opens it for reading only.
    ///
    /// The image size is taken from the file metadata at open time.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Backend`] when the file cannot be opened (missing
    /// path, permission denied, ...) or its metadata cannot be read.
    pub fn open(path: impl AsRef<Path>, read_only: bool) -> Result<Self> {
        Self::open_impl(path.as_ref(), read_only, false)
    }

    /// VM writable images require exclusive ownership, immutable images share reads.
    pub fn open_for_vm(path: impl AsRef<Path>, read_only: bool) -> Result<Self> {
        Self::open_impl(path.as_ref(), read_only, true)
    }

    fn open_impl(path: &Path, read_only: bool, _vm: bool) -> Result<Self> {
        let mut options = OpenOptions::new();
        #[cfg(windows)]
        if _vm {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(u32::from(read_only));
        }
        let file = options
            .read(true)
            .write(!read_only)
            .open(path)
            .map_err(|error| {
                backend_error(format!(
                    "failed to open image `{}`: {error}",
                    path.display()
                ))
            })?;
        let size = file
            .metadata()
            .map_err(|error| {
                backend_error(format!(
                    "failed to read metadata of image `{}`: {error}",
                    path.display()
                ))
            })?
            .len();
        Ok(Self {
            file,
            size,
            read_only,
        })
    }

    /// Creates (or truncates) an image of `size` bytes.
    ///
    /// The file is only given a logical length; nothing is preallocated or
    /// zero-filled, so the host filesystem stores unwritten ranges as holes
    /// (sparse) on filesystems that support that.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Backend`] when the file cannot be created or resized.
    pub fn create(path: impl AsRef<Path>, size: u64) -> Result<Self> {
        let path = path.as_ref();
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(path)
            .map_err(|error| {
                backend_error(format!(
                    "failed to create image `{}`: {error}",
                    path.display()
                ))
            })?;
        file.set_len(size).map_err(|error| {
            backend_error(format!(
                "failed to size image `{}` to {size} bytes: {error}",
                path.display()
            ))
        })?;
        Ok(Self {
            file,
            size,
            read_only: false,
        })
    }

    /// Validates that `offset .. offset + len` lies inside the image.
    fn check_range(&self, offset: u64, len: usize) -> Result<()> {
        let len = u64::try_from(len).map_err(|_| {
            backend_error(format!("buffer length {len} does not fit in a u64 offset"))
        })?;
        let end = offset.checked_add(len).ok_or_else(|| {
            backend_error(format!(
                "access at offset {offset} (+{len} bytes) overflows the address space"
            ))
        })?;
        if end > self.size {
            return Err(backend_error(format!(
                "access at offset {offset} (+{len} bytes) exceeds image size {}",
                self.size
            )));
        }
        Ok(())
    }
}

impl DiskImage for RawDiskImage {
    fn size(&self) -> u64 {
        self.size
    }

    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> Result<()> {
        if buffer.is_empty() {
            return Ok(());
        }
        self.check_range(offset, buffer.len())?;
        let len = buffer.len();
        read_exact_at(&self.file, offset, buffer).map_err(|error| {
            backend_error(format!(
                "read of {len} bytes at offset {offset} failed: {error}"
            ))
        })
    }

    fn write_at(&mut self, offset: u64, buffer: &[u8]) -> Result<()> {
        if self.read_only {
            return Err(Error::InvalidState(
                "cannot write to a read-only disk image".to_owned(),
            ));
        }
        if buffer.is_empty() {
            return Ok(());
        }
        self.check_range(offset, buffer.len())?;
        let len = buffer.len();
        write_all_at(&self.file, offset, buffer).map_err(|error| {
            backend_error(format!(
                "write of {len} bytes at offset {offset} failed: {error}"
            ))
        })
    }

    fn flush(&mut self) -> Result<()> {
        if self.read_only {
            return Ok(());
        }
        self.file
            .sync_data()
            .map_err(|error| backend_error(format!("flush failed: {error}")))
    }

    fn is_read_only(&self) -> bool {
        self.read_only
    }
}

/// Builds a [`Error::Backend`] tagged as the storage backend.
fn backend_error(details: impl Into<String>) -> Error {
    Error::Backend {
        backend: BACKEND,
        details: details.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DiskImage;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_ID: AtomicU64 = AtomicU64::new(0);

    /// Unique temporary image path, removed when the guard is dropped.
    struct TempImage {
        path: PathBuf,
    }

    impl TempImage {
        fn new(label: &str) -> Self {
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "remu-storage-raw-{label}-{}-{id}.img",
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

    fn expect_backend_error(error: remu_core::Error) {
        match error {
            remu_core::Error::Backend { backend, details } => {
                assert_eq!(backend, "storage");
                assert!(!details.is_empty(), "backend error without details");
            }
            other => panic!("expected a storage backend error, got {other:?}"),
        }
    }

    fn expect_invalid_state(error: remu_core::Error) {
        match error {
            remu_core::Error::InvalidState(_) => {}
            other => panic!("expected an invalid-state error, got {other:?}"),
        }
    }

    fn pattern(len: usize, seed: u8) -> Vec<u8> {
        (0..len)
            .map(|index| seed.wrapping_add(index as u8))
            .collect()
    }

    #[test]
    fn open_missing_file_reports_backend_error() {
        let temp = TempImage::new("missing");
        expect_backend_error(RawDiskImage::open(temp.path(), false).unwrap_err());
        expect_backend_error(RawDiskImage::open(temp.path(), true).unwrap_err());
    }

    #[test]
    fn create_sets_size_and_is_writable() {
        let temp = TempImage::new("create");
        let image = RawDiskImage::create(temp.path(), 4096).expect("create image");
        assert_eq!(image.size(), 4096);
        assert!(!image.is_read_only());
        assert_eq!(
            std::fs::metadata(temp.path()).expect("metadata").len(),
            4096
        );
    }

    #[test]
    fn write_then_read_round_trips() {
        let temp = TempImage::new("roundtrip");
        let mut image = RawDiskImage::create(temp.path(), 8192).expect("create");
        let data = pattern(512, 0x40);
        image.write_at(1234, &data).expect("write");

        let mut readback = vec![0u8; data.len()];
        image.read_at(1234, &mut readback).expect("read");
        assert_eq!(readback, data);

        // Bytes just before the written range are still zero.
        let mut before = [0xffu8; 10];
        image.read_at(1224, &mut before).expect("read before");
        assert_eq!(before, [0u8; 10]);
    }

    #[test]
    fn data_persists_across_reopen() {
        let temp = TempImage::new("persist");
        let data = pattern(300, 0x10);
        {
            let mut image = RawDiskImage::create(temp.path(), 1024).expect("create");
            image.write_at(700, &data).expect("write");
            image.flush().expect("flush");
        }

        let image = RawDiskImage::open(temp.path(), true).expect("reopen");
        assert_eq!(image.size(), 1024);
        assert!(image.is_read_only());
        let mut readback = vec![0u8; data.len()];
        image.read_at(700, &mut readback).expect("read");
        assert_eq!(readback, data);
    }

    #[test]
    fn read_only_open_rejects_writes() {
        let temp = TempImage::new("readonly");
        {
            let mut image = RawDiskImage::create(temp.path(), 512).expect("create");
            image.write_at(0, b"keep").expect("write");
        }

        let mut image = RawDiskImage::open(temp.path(), true).expect("open read-only");
        assert!(image.is_read_only());
        expect_invalid_state(image.write_at(0, b"nope").unwrap_err());
        // Even an empty write is still a write request.
        expect_invalid_state(image.write_at(0, &[]).unwrap_err());
        // Flushing a read-only image is a successful no-op.
        image.flush().expect("flush read-only");

        // The rejected write left the data intact.
        let mut readback = [0u8; 4];
        image.read_at(0, &mut readback).expect("read");
        assert_eq!(&readback, b"keep");
    }

    #[test]
    fn open_existing_image_for_writing() {
        let temp = TempImage::new("open-rw");
        {
            let mut image = RawDiskImage::create(temp.path(), 256).expect("create");
            image.write_at(0, b"seed").expect("seed write");
        }

        let mut image = RawDiskImage::open(temp.path(), false).expect("open");
        assert!(!image.is_read_only());
        image.write_at(0, b"grown").expect("overwrite");
        let mut readback = [0u8; 5];
        image.read_at(0, &mut readback).expect("read");
        assert_eq!(&readback, b"grown");
    }

    #[test]
    fn out_of_bounds_accesses_are_rejected() {
        let temp = TempImage::new("bounds");
        let mut image = RawDiskImage::create(temp.path(), 1024).expect("create");

        let mut buffer = [0u8; 1];
        expect_backend_error(image.read_at(1024, &mut buffer).unwrap_err());
        expect_backend_error(image.read_at(1023, &mut [0u8; 2]).unwrap_err());
        expect_backend_error(image.write_at(1024, &[1]).unwrap_err());
        expect_backend_error(image.write_at(0, &[0u8; 1025]).unwrap_err());

        // Exactly the last byte is still in bounds.
        image.write_at(1023, &[7]).expect("last byte");
        image.read_at(1023, &mut buffer).expect("last byte read");
        assert_eq!(buffer, [7]);
    }

    #[test]
    fn offset_plus_length_overflow_is_rejected() {
        let temp = TempImage::new("overflow");
        let mut image = RawDiskImage::create(temp.path(), 4096).expect("create");

        let mut buffer = [0u8; 8];
        expect_backend_error(image.read_at(u64::MAX, &mut buffer).unwrap_err());
        expect_backend_error(image.write_at(u64::MAX - 3, &[0u8; 8]).unwrap_err());
        // No overflow, but far past the end.
        expect_backend_error(image.write_at(u64::MAX - 8, &[0u8; 8]).unwrap_err());
    }

    #[test]
    fn zero_length_accesses_succeed() {
        let temp = TempImage::new("zero");
        let mut image = RawDiskImage::create(temp.path(), 64).expect("create");

        image.read_at(0, &mut []).expect("empty read at start");
        image.read_at(64, &mut []).expect("empty read at end");
        image.read_at(10_000, &mut []).expect("empty read past end");
        image.write_at(0, &[]).expect("empty write at start");
        image
            .write_at(u64::MAX, &[])
            .expect("empty write at max offset");
    }

    #[test]
    fn zero_size_image_allows_no_data() {
        let temp = TempImage::new("empty");
        let mut image = RawDiskImage::create(temp.path(), 0).expect("create");

        assert_eq!(image.size(), 0);
        image.read_at(0, &mut []).expect("empty read");
        expect_backend_error(image.read_at(0, &mut [0u8; 1]).unwrap_err());
        expect_backend_error(image.write_at(0, &[1]).unwrap_err());
    }

    #[test]
    fn flush_writes_data_to_the_file() {
        let temp = TempImage::new("flush");
        let mut image = RawDiskImage::create(temp.path(), 128).expect("create");
        image.write_at(64, b"flushed").expect("write");
        image.flush().expect("flush");

        let mut readback = [0u8; 7];
        image.read_at(64, &mut readback).expect("read");
        assert_eq!(&readback, b"flushed");
    }

    #[test]
    fn partial_sector_writes_at_large_offsets() {
        const SIZE: u64 = 4 * 1024 * 1024 + 7;
        let temp = TempImage::new("large");
        let mut image = RawDiskImage::create(temp.path(), SIZE).expect("create");

        // A 3-byte tail write ending exactly at the end of the image.
        image
            .write_at(SIZE - 3, &[0xaa, 0xbb, 0xcc])
            .expect("tail write");
        // An unaligned write in the middle of a sector.
        image
            .write_at(1024 * 1024 + 13, b"unaligned")
            .expect("middle write");

        let mut tail = [0u8; 3];
        image.read_at(SIZE - 3, &mut tail).expect("tail read");
        assert_eq!(tail, [0xaa, 0xbb, 0xcc]);

        let mut middle = [0u8; 9];
        image
            .read_at(1024 * 1024 + 13, &mut middle)
            .expect("middle read");
        assert_eq!(&middle, b"unaligned");

        // Untouched regions read back as zeros (sparse holes).
        let mut hole = [0xffu8; 32];
        image
            .read_at(3 * 1024 * 1024, &mut hole)
            .expect("hole read");
        assert_eq!(hole, [0u8; 32]);
        assert_eq!(
            std::fs::metadata(temp.path()).expect("metadata").len(),
            SIZE
        );
    }

    #[test]
    fn independent_handles_share_the_same_image() {
        let temp = TempImage::new("handles");
        {
            RawDiskImage::create(temp.path(), 4096).expect("create");
        }

        let mut first = RawDiskImage::open(temp.path(), false).expect("first");
        let mut second = RawDiskImage::open(temp.path(), false).expect("second");

        first.write_at(100, b"from first").expect("first write");
        let mut readback = [0u8; 10];
        second.read_at(100, &mut readback).expect("second read");
        assert_eq!(&readback, b"from first");

        second.write_at(200, b"from second").expect("second write");
        let mut readback = [0u8; 11];
        first.read_at(200, &mut readback).expect("first read");
        assert_eq!(&readback, b"from second");
    }

    #[test]
    fn create_truncates_an_existing_image() {
        let temp = TempImage::new("truncate");
        {
            let mut image = RawDiskImage::create(temp.path(), 8192).expect("first create");
            image.write_at(0, b"old contents").expect("write");
        }

        let image = RawDiskImage::create(temp.path(), 128).expect("second create");
        assert_eq!(image.size(), 128);
        let mut readback = [0xeeu8; 16];
        image.read_at(0, &mut readback).expect("read");
        assert_eq!(readback, [0u8; 16]);
    }

    #[test]
    fn externally_truncated_file_reports_backend_error() {
        let temp = TempImage::new("shrunk");
        {
            let mut image = RawDiskImage::create(temp.path(), 4096).expect("create");
            image.write_at(0, b"data").expect("write");
        }

        let image = RawDiskImage::open(temp.path(), true).expect("open");
        assert_eq!(image.size(), 4096);

        // Shrink the file behind the open handle's back.
        std::fs::OpenOptions::new()
            .write(true)
            .open(temp.path())
            .expect("external handle")
            .set_len(2)
            .expect("shrink");

        let mut readback = [0u8; 16];
        expect_backend_error(image.read_at(100, &mut readback).unwrap_err());
    }
}
