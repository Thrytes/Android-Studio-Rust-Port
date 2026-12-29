//! Positional file I/O helpers shared by the disk backends.

use std::fs::File;
use std::io;

/// Reads exactly `buffer.len()` bytes at `offset`, retrying short reads.
pub(crate) fn read_exact_at(file: &File, mut offset: u64, mut buffer: &mut [u8]) -> io::Result<()> {
    while !buffer.is_empty() {
        let read = positional_read(file, buffer, offset)?;
        if read == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "file ended before the requested range",
            ));
        }
        // `read <= buffer.len()`; the caller bounds-checks the range against
        // the image size, so the running offset cannot overflow.
        offset += read as u64;
        buffer = &mut buffer[read..];
    }
    Ok(())
}

/// Writes all of `buffer` at `offset`, retrying short writes.
pub(crate) fn write_all_at(file: &File, mut offset: u64, mut buffer: &[u8]) -> io::Result<()> {
    while !buffer.is_empty() {
        let written = positional_write(file, buffer, offset)?;
        if written == 0 {
            return Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "no progress while writing the requested range",
            ));
        }
        // See `read_exact_at`.
        offset += written as u64;
        buffer = &buffer[written..];
    }
    Ok(())
}

#[cfg(windows)]
fn positional_read(file: &File, buffer: &mut [u8], offset: u64) -> io::Result<usize> {
    use std::os::windows::fs::FileExt;
    file.seek_read(buffer, offset)
}

#[cfg(windows)]
fn positional_write(file: &File, buffer: &[u8], offset: u64) -> io::Result<usize> {
    use std::os::windows::fs::FileExt;
    file.seek_write(buffer, offset)
}

#[cfg(unix)]
fn positional_read(file: &File, buffer: &mut [u8], offset: u64) -> io::Result<usize> {
    use std::os::unix::fs::FileExt;
    file.read_at(buffer, offset)
}

#[cfg(unix)]
fn positional_write(file: &File, buffer: &[u8], offset: u64) -> io::Result<usize> {
    use std::os::unix::fs::FileExt;
    file.write_at(buffer, offset)
}

// Fallback for platforms without positional I/O: a private clone of the
// handle keeps the shared file cursor out of the caller's way.
#[cfg(not(any(windows, unix)))]
fn positional_read(file: &File, buffer: &mut [u8], offset: u64) -> io::Result<usize> {
    use std::io::{Read, Seek, SeekFrom};
    let mut clone = file.try_clone()?;
    clone.seek(SeekFrom::Start(offset))?;
    clone.read(buffer)
}

#[cfg(not(any(windows, unix)))]
fn positional_write(file: &File, buffer: &[u8], offset: u64) -> io::Result<usize> {
    use std::io::{Seek, SeekFrom, Write};
    let mut clone = file.try_clone()?;
    clone.seek(SeekFrom::Start(offset))?;
    clone.write(buffer)
}
