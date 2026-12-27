//! x86-64 Linux boot protocol: bzImage parsing, boot parameters and e820.
//!
//! # Interface contract
//!
//! ```ignore
//! pub struct BzImage<'a> { /* borrowed view of the image */ }
//! impl<'a> BzImage<'a> {
//!     pub fn parse(image: &'a [u8]) -> Result<Self>;
//!     pub fn setup_sects(&self) -> u8;
//!     pub fn setup_header(&self) -> &'a [u8];          // bytes mirrored at zero-page 0x1F1
//!     pub fn protected_mode_payload(&self) -> &'a [u8]; // loaded at 0x100000
//!     pub fn kernel_version(&self) -> &'a str;
//!     pub fn loadflags(&self) -> u8;
//!     pub fn code32_start(&self) -> u32;
//!     pub fn kernel_alignment(&self) -> u32;
//!     pub fn relocatable_kernel(&self) -> bool;
//!     pub fn init_size(&self) -> u32;
//!     pub fn cmdline_max_size(&self) -> u32;
//!     pub fn xloadflags(&self) -> u16;
//! }
//!
//! pub struct E820Map { /* sorted, non-overlapping entries */ }
//! impl E820Map {
//!     pub fn new() -> Self;
//!     pub fn add(&mut self, address: u64, size: u64, kind: E820Type) -> Result<()>;
//!     pub fn finalize(&mut self) -> Result<()>;         // sort + validate + merge adjacent
//!     pub fn entries(&self) -> &[E820Entry];
//! }
//! ```
//!
//! Validation requirements: `HdrS` magic at 0x202, `0xAA55` boot flag at 0x1FE,
//! protocol version >= 2.02 (32-bit entry point available), setup size sane
//! (>= 1 boot sector, within the image), payload non-empty, and no arithmetic
//! overflow on any offset. Errors are structured and name the offending field.
//!
//! # Layout notes
//!
//! Offsets follow `Documentation/arch/x86/boot.rst` in the Linux kernel. The
//! protected-mode payload starts at `(setup_sects + 1) * 512`, where a stored
//! `setup_sects` of zero means 4. The `kernel_version` field stores the version
//! string's file offset minus `0x200`; a stored value of zero means the string
//! is not provided.

use remu_core::error::{Error, Result};

/// File offset of the setup header (`hdr` in the kernel's `header.S`).
const SETUP_HEADER_START: usize = 0x1F1;
/// File offset just past the setup header, including the protocol 2.15 fields.
const SETUP_HEADER_END: usize = 0x270;
/// File offset of the legacy boot sector's `0xAA55` signature.
const BOOT_FLAG_OFFSET: usize = 0x1FE;
/// File offset of the `HdrS` header magic.
const HEADER_MAGIC_OFFSET: usize = 0x202;
/// File offset of the boot protocol version.
const PROTOCOL_VERSION_OFFSET: usize = 0x206;
/// File offset of the pointer to the kernel version string, less `0x200`.
const KERNEL_VERSION_OFFSET: usize = 0x20E;
/// File offset of `loadflags`.
const LOADFLAGS_OFFSET: usize = 0x211;
/// File offset of the 32-bit entry point.
const CODE32_START_OFFSET: usize = 0x214;
/// File offset of the required kernel alignment.
const KERNEL_ALIGNMENT_OFFSET: usize = 0x230;
/// File offset of the `relocatable_kernel` byte.
const RELOCATABLE_KERNEL_OFFSET: usize = 0x234;
/// File offset of `xloadflags`.
const XLOADFLAGS_OFFSET: usize = 0x236;
/// File offset of the maximum command line size.
const CMDLINE_SIZE_OFFSET: usize = 0x238;
/// File offset of `init_size`.
const INIT_SIZE_OFFSET: usize = 0x260;

/// Size of one boot protocol sector.
const SECTOR_SIZE: usize = 512;
/// Offset of the setup code after the one boot sector; added to `kernel_version`.
const SETUP_CODE_OFFSET: usize = 0x200;
/// Stored `setup_sects` value that means four sectors (pre-2.00 compatibility).
const DEFAULT_SETUP_SECTS: u8 = 4;
/// Legacy boot signature at [`BOOT_FLAG_OFFSET`].
const BOOT_FLAG: u16 = 0xAA55;
/// Header magic at [`HEADER_MAGIC_OFFSET`].
const HEADER_MAGIC: &[u8; 4] = b"HdrS";
/// Minimum supported boot protocol version (2.02, the 32-bit entry point).
const MIN_PROTOCOL_VERSION: u16 = 0x0202;
/// Maximum number of e820 entries accepted (the boot protocol's zero-page limit).
const E820_MAX_ENTRIES: usize = 128;

/// Error for a field that does not fit in the image.
fn truncated(field: &str, offset: usize, len: usize, image_len: usize) -> Error {
    Error::invalid_config(format!(
        "bzImage: field `{field}` at offset {offset:#x} needs {len} bytes, image has {image_len}"
    ))
}

/// Reads a little-endian `u8` at `offset`.
fn read_u8(image: &[u8], offset: usize, field: &str) -> Result<u8> {
    image
        .get(offset)
        .copied()
        .ok_or_else(|| truncated(field, offset, 1, image.len()))
}

/// Reads a little-endian `u16` at `offset`.
fn read_u16(image: &[u8], offset: usize, field: &str) -> Result<u16> {
    let end = offset
        .checked_add(2)
        .ok_or_else(|| truncated(field, offset, 2, image.len()))?;
    let bytes = image
        .get(offset..end)
        .ok_or_else(|| truncated(field, offset, 2, image.len()))?;
    let raw: [u8; 2] = bytes
        .try_into()
        .map_err(|_| truncated(field, offset, 2, image.len()))?;
    Ok(u16::from_le_bytes(raw))
}

/// Reads a little-endian `u32` at `offset`.
fn read_u32(image: &[u8], offset: usize, field: &str) -> Result<u32> {
    let end = offset
        .checked_add(4)
        .ok_or_else(|| truncated(field, offset, 4, image.len()))?;
    let bytes = image
        .get(offset..end)
        .ok_or_else(|| truncated(field, offset, 4, image.len()))?;
    let raw: [u8; 4] = bytes
        .try_into()
        .map_err(|_| truncated(field, offset, 4, image.len()))?;
    Ok(u32::from_le_bytes(raw))
}

/// A parsed x86 bzImage.
///
/// The struct borrows the image; it never copies the payload.
#[derive(Clone, Copy, Debug)]
pub struct BzImage<'a> {
    setup_sects: u8,
    setup_header: &'a [u8],
    payload: &'a [u8],
    kernel_version: &'a str,
    loadflags: u8,
    code32_start: u32,
    kernel_alignment: u32,
    relocatable_kernel: bool,
    init_size: u32,
    cmdline_max_size: u32,
    xloadflags: u16,
}

impl<'a> BzImage<'a> {
    /// Parses a bzImage.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidConfig`] if the image is shorter than the setup
    /// header, is missing the `HdrS` magic or `0xAA55` boot flag, uses a boot
    /// protocol older than 2.02, has a setup size beyond the image, has an
    /// empty protected-mode payload, or has a malformed `kernel_version`
    /// pointer or string.
    pub fn parse(image: &'a [u8]) -> Result<Self> {
        if image.len() < SETUP_HEADER_END {
            return Err(Error::invalid_config(format!(
                "bzImage: image is {} bytes, need at least {SETUP_HEADER_END:#x} for the setup header",
                image.len()
            )));
        }

        let boot_flag = read_u16(image, BOOT_FLAG_OFFSET, "boot_flag")?;
        if boot_flag != BOOT_FLAG {
            return Err(Error::invalid_config(format!(
                "bzImage: boot_flag is {boot_flag:#06x}, expected {BOOT_FLAG:#06x}"
            )));
        }

        let magic = image
            .get(HEADER_MAGIC_OFFSET..HEADER_MAGIC_OFFSET + HEADER_MAGIC.len())
            .ok_or_else(|| {
                truncated(
                    "header",
                    HEADER_MAGIC_OFFSET,
                    HEADER_MAGIC.len(),
                    image.len(),
                )
            })?;
        if magic != HEADER_MAGIC.as_slice() {
            return Err(Error::invalid_config(
                "bzImage: header magic is not `HdrS`".to_owned(),
            ));
        }

        let protocol = read_u16(image, PROTOCOL_VERSION_OFFSET, "version")?;
        if protocol < MIN_PROTOCOL_VERSION {
            return Err(Error::invalid_config(format!(
                "bzImage: boot protocol {protocol:#06x} is older than the required {MIN_PROTOCOL_VERSION:#06x} (32-bit entry point)"
            )));
        }

        let stored_setup_sects = read_u8(image, SETUP_HEADER_START, "setup_sects")?;
        let setup_sects = if stored_setup_sects == 0 {
            DEFAULT_SETUP_SECTS
        } else {
            stored_setup_sects
        };
        let setup_size = (usize::from(setup_sects) + 1)
            .checked_mul(SECTOR_SIZE)
            .ok_or_else(|| {
                Error::invalid_config(format!(
                    "bzImage: setup_sects {setup_sects} overflows the setup size"
                ))
            })?;

        let payload = image.get(setup_size..).ok_or_else(|| {
            Error::invalid_config(format!(
                "bzImage: setup size {setup_size:#x} (setup_sects {setup_sects}) exceeds image size {:#x}",
                image.len()
            ))
        })?;
        if payload.is_empty() {
            return Err(Error::invalid_config(format!(
                "bzImage: protected-mode payload is empty (image is {:#x} bytes, setup is {setup_size:#x})",
                image.len()
            )));
        }

        let setup_header = image
            .get(SETUP_HEADER_START..SETUP_HEADER_END)
            .ok_or_else(|| {
                truncated(
                    "setup_header",
                    SETUP_HEADER_START,
                    SETUP_HEADER_END - SETUP_HEADER_START,
                    image.len(),
                )
            })?;

        Ok(Self {
            setup_sects,
            setup_header,
            payload,
            kernel_version: Self::parse_kernel_version(image, setup_size)?,
            loadflags: read_u8(image, LOADFLAGS_OFFSET, "loadflags")?,
            code32_start: read_u32(image, CODE32_START_OFFSET, "code32_start")?,
            kernel_alignment: read_u32(image, KERNEL_ALIGNMENT_OFFSET, "kernel_alignment")?,
            relocatable_kernel: read_u8(image, RELOCATABLE_KERNEL_OFFSET, "relocatable_kernel")?
                != 0,
            init_size: read_u32(image, INIT_SIZE_OFFSET, "init_size")?,
            cmdline_max_size: read_u32(image, CMDLINE_SIZE_OFFSET, "cmdline_size")?,
            xloadflags: read_u16(image, XLOADFLAGS_OFFSET, "xloadflags")?,
        })
    }

    /// Resolves the `kernel_version` pointer to a string inside the setup code.
    ///
    /// The header stores the string's file offset minus [`SETUP_CODE_OFFSET`];
    /// zero means the string is absent.
    fn parse_kernel_version(image: &'a [u8], setup_size: usize) -> Result<&'a str> {
        let pointer = read_u16(image, KERNEL_VERSION_OFFSET, "kernel_version")?;
        if pointer == 0 {
            return Ok("");
        }
        let start = usize::from(pointer)
            .checked_add(SETUP_CODE_OFFSET)
            .ok_or_else(|| {
                Error::invalid_config(format!(
                    "bzImage: kernel_version {pointer:#06x} overflows a file offset"
                ))
            })?;
        if start >= setup_size {
            return Err(Error::invalid_config(format!(
                "bzImage: kernel_version {pointer:#06x} points to {start:#x}, outside the setup portion ending at {setup_size:#x}"
            )));
        }
        let tail = image.get(start..setup_size).ok_or_else(|| {
            Error::invalid_config(format!(
                "bzImage: kernel_version range {start:#x}..{setup_size:#x} is outside the image"
            ))
        })?;
        let length = tail.iter().position(|byte| *byte == 0).ok_or_else(|| {
            Error::invalid_config(format!(
                "bzImage: kernel_version string at {start:#x} is not NUL-terminated inside the setup portion"
            ))
        })?;
        core::str::from_utf8(&tail[..length]).map_err(|error| {
            Error::invalid_config(format!(
                "bzImage: kernel_version string is not valid UTF-8: {error}"
            ))
        })
    }

    /// The number of 512-byte setup sectors.
    ///
    /// The protocol's `0 means 4` default is already applied; the raw header
    /// byte is available at [`setup_header`](Self::setup_header)`[0]`.
    pub fn setup_sects(&self) -> u8 {
        self.setup_sects
    }

    /// The raw setup header, mirrored at zero-page offset `0x1F1` (`0x7F` bytes).
    pub fn setup_header(&self) -> &'a [u8] {
        self.setup_header
    }

    /// The protected-mode kernel payload, loaded at `0x100000`.
    pub fn protected_mode_payload(&self) -> &'a [u8] {
        self.payload
    }

    /// The human-readable kernel version, or `""` when the header has none.
    pub fn kernel_version(&self) -> &'a str {
        self.kernel_version
    }

    /// Boot protocol option flags (`loadflags`).
    pub fn loadflags(&self) -> u8 {
        self.loadflags
    }

    /// The 32-bit entry point address (`code32_start`).
    pub fn code32_start(&self) -> u32 {
        self.code32_start
    }

    /// The alignment unit required by the kernel.
    pub fn kernel_alignment(&self) -> u32 {
        self.kernel_alignment
    }

    /// Whether the protected-mode kernel may be relocated.
    pub fn relocatable_kernel(&self) -> bool {
        self.relocatable_kernel
    }

    /// Linear memory required during kernel initialization.
    pub fn init_size(&self) -> u32 {
        self.init_size
    }

    /// The maximum kernel command line size, excluding the terminating NUL.
    pub fn cmdline_max_size(&self) -> u32 {
        self.cmdline_max_size
    }

    /// Extended load flags (`xloadflags`), such as the 64-bit entry point bit.
    pub fn xloadflags(&self) -> u16 {
        self.xloadflags
    }
}

/// Kind of an e820 memory range, matching the firmware ABI values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum E820Type {
    /// Conventional usable RAM (`1`).
    Usable = 1,
    /// Reserved memory (`2`).
    Reserved = 2,
    /// ACPI reclaimable memory (`3`).
    AcpiReclaimable = 3,
    /// ACPI NVS memory (`4`).
    AcpiNvs = 4,
    /// Memory reported as unusable or bad (`5`).
    Unusable = 5,
}

impl E820Type {
    /// The value used in the e820 firmware table.
    pub fn as_u32(self) -> u32 {
        self as u32
    }
}

/// One e820 memory range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct E820Entry {
    /// First physical address of the range.
    pub address: u64,
    /// Length of the range in bytes.
    pub size: u64,
    /// Kind of the range.
    pub kind: E820Type,
}

impl E820Entry {
    /// One past the last address of the range.
    ///
    /// Entries produced by [`E820Map::add`] never overflow. For a
    /// hand-constructed entry whose `address + size` exceeds `u64::MAX` this
    /// saturates at `u64::MAX`.
    pub fn end_address(&self) -> u64 {
        self.address.saturating_add(self.size)
    }
}

/// A collection of e820 memory ranges.
///
/// Ranges are appended with [`add`](Self::add) and become sorted,
/// non-overlapping and merged by [`finalize`](Self::finalize).
#[derive(Debug, Default)]
pub struct E820Map {
    entries: Vec<E820Entry>,
    finalized: bool,
}

impl E820Map {
    /// Creates an empty map.
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends one range.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidConfig`] if `size` is zero, if
    /// `address + size` overflows `u64`, or if the map already holds 128
    /// entries; returns [`Error::InvalidState`] after [`finalize`](Self::finalize).
    pub fn add(&mut self, address: u64, size: u64, kind: E820Type) -> Result<()> {
        if self.finalized {
            return Err(Error::InvalidState(
                "e820 map is finalized and cannot accept new entries".to_owned(),
            ));
        }
        if size == 0 {
            return Err(Error::invalid_config(format!(
                "e820 entry at {address:#x}: size must be nonzero"
            )));
        }
        address.checked_add(size).ok_or_else(|| {
            Error::invalid_config(format!(
                "e820 entry at {address:#x}: address + size {size:#x} overflows u64"
            ))
        })?;
        if self.entries.len() >= E820_MAX_ENTRIES {
            return Err(Error::invalid_config(format!(
                "e820 map cannot hold more than {E820_MAX_ENTRIES} entries"
            )));
        }
        self.entries.push(E820Entry {
            address,
            size,
            kind,
        });
        Ok(())
    }

    /// Sorts the ranges by address, rejects overlaps and merges adjacent
    /// ranges of the same [`E820Type`].
    ///
    /// The map is left unchanged when an error is returned. Calling this
    /// again on a finalized map is allowed and changes nothing.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidConfig`] if two ranges overlap or if a range
    /// or a merged range overflows `u64`.
    pub fn finalize(&mut self) -> Result<()> {
        let mut sorted = self.entries.clone();
        sorted.sort_unstable_by_key(|entry| entry.address);

        let mut merged: Vec<E820Entry> = Vec::with_capacity(sorted.len());
        for entry in sorted {
            let end = entry.address.checked_add(entry.size).ok_or_else(|| {
                Error::invalid_config(format!(
                    "e820 entry at {:#x}: address + size {:#x} overflows u64",
                    entry.address, entry.size
                ))
            })?;
            if let Some(previous) = merged.last_mut() {
                let previous_end =
                    previous.address.checked_add(previous.size).ok_or_else(|| {
                        Error::invalid_config(format!(
                            "e820 entry at {:#x}: address + size {:#x} overflows u64",
                            previous.address, previous.size
                        ))
                    })?;
                if previous_end > entry.address {
                    return Err(Error::invalid_config(format!(
                        "e820 entries overlap: [{:#x}, {previous_end:#x}) and [{:#x}, {end:#x})",
                        previous.address, entry.address
                    )));
                }
                if previous_end == entry.address && previous.kind == entry.kind {
                    previous.size = previous.size.checked_add(entry.size).ok_or_else(|| {
                        Error::invalid_config(
                            "e820 merged entry: address + size overflows u64".to_owned(),
                        )
                    })?;
                    continue;
                }
            }
            merged.push(entry);
        }

        self.entries = merged;
        self.finalized = true;
        Ok(())
    }

    /// The recorded ranges.
    ///
    /// Before [`finalize`](Self::finalize) this is the insertion-ordered raw
    /// list and may contain overlaps; only afterwards is it sorted,
    /// non-overlapping and merged.
    pub fn entries(&self) -> &[E820Entry] {
        &self.entries
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Setup sectors used by the synthetic image: `0xA00` bytes of setup code.
    const TEST_SETUP_SECTS: u8 = 4;
    /// Total real-mode size including the boot sector.
    const TEST_SETUP_SIZE: usize = (TEST_SETUP_SECTS as usize + 1) * 512;
    /// Stored `kernel_version` pointer (file offset minus `0x200`).
    const TEST_KERNEL_VERSION_POINTER: u16 = 0x300;
    /// Kernel version string written into the synthetic image.
    const TEST_KERNEL_VERSION: &str = "6.1.0-remu";
    /// Total size of the synthetic image.
    const TEST_IMAGE_SIZE: usize = 0x1200;

    fn write_u8(image: &mut [u8], offset: usize, value: u8) {
        image[offset] = value;
    }

    fn write_u16(image: &mut [u8], offset: usize, value: u16) {
        image[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
    }

    fn write_u32(image: &mut [u8], offset: usize, value: u32) {
        image[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }

    /// Builds a structurally valid bzImage with distinct values in every
    /// header field this module exposes.
    fn synthetic_image() -> Vec<u8> {
        let mut image = vec![0u8; TEST_IMAGE_SIZE];
        write_u8(&mut image, 0x1F1, TEST_SETUP_SECTS);
        write_u16(&mut image, 0x1FE, 0xAA55);
        image[0x202..0x206].copy_from_slice(b"HdrS");
        write_u16(&mut image, 0x206, 0x020F);
        write_u16(&mut image, 0x20E, TEST_KERNEL_VERSION_POINTER);
        let version_start = usize::from(TEST_KERNEL_VERSION_POINTER) + 0x200;
        image[version_start..version_start + TEST_KERNEL_VERSION.len()]
            .copy_from_slice(TEST_KERNEL_VERSION.as_bytes());
        write_u8(&mut image, 0x211, 0x81);
        write_u32(&mut image, 0x214, 0x0010_0000);
        write_u32(&mut image, 0x230, 0x0020_0000);
        write_u8(&mut image, 0x234, 1);
        write_u16(&mut image, 0x236, 0x0003);
        write_u32(&mut image, 0x238, 2047);
        write_u32(&mut image, 0x260, 0x0040_0000);
        image[TEST_SETUP_SIZE] = 0x7F;
        image
    }

    fn parse_error(image: &[u8]) -> String {
        match BzImage::parse(image) {
            Ok(_) => panic!("expected the image to be rejected"),
            Err(error) => error.to_string(),
        }
    }

    fn e820_error(result: Result<()>) -> String {
        match result {
            Ok(()) => panic!("expected the operation to fail"),
            Err(error) => error.to_string(),
        }
    }

    #[test]
    fn parses_valid_image() {
        let image = synthetic_image();
        let bz = BzImage::parse(&image).expect("valid image should parse");

        assert_eq!(bz.setup_sects(), TEST_SETUP_SECTS);
        assert_eq!(bz.setup_header(), &image[0x1F1..0x270]);
        assert_eq!(bz.setup_header().len(), 0x7F);
        assert_eq!(bz.protected_mode_payload(), &image[TEST_SETUP_SIZE..]);
        assert_eq!(bz.protected_mode_payload()[0], 0x7F);
        assert_eq!(bz.kernel_version(), TEST_KERNEL_VERSION);
        assert_eq!(bz.loadflags(), 0x81);
        assert_eq!(bz.code32_start(), 0x0010_0000);
        assert_eq!(bz.kernel_alignment(), 0x0020_0000);
        assert!(bz.relocatable_kernel());
        assert_eq!(bz.init_size(), 0x0040_0000);
        assert_eq!(bz.cmdline_max_size(), 2047);
        assert_eq!(bz.xloadflags(), 0x0003);
    }

    #[test]
    fn setup_sects_zero_means_four() {
        let mut image = synthetic_image();
        write_u8(&mut image, 0x1F1, 0);
        let bz = BzImage::parse(&image).expect("setup_sects 0 is valid");

        assert_eq!(bz.setup_sects(), 4);
        assert_eq!(
            bz.protected_mode_payload().len(),
            TEST_IMAGE_SIZE - TEST_SETUP_SIZE
        );
        assert_eq!(bz.protected_mode_payload()[0], 0x7F);
    }

    #[test]
    fn accepts_minimum_protocol_version() {
        let mut image = synthetic_image();
        write_u16(&mut image, 0x206, 0x0202);
        assert!(BzImage::parse(&image).is_ok());
    }

    #[test]
    fn rejects_bad_magic() {
        let mut image = synthetic_image();
        image[0x202] = b'X';
        let error = parse_error(&image);
        assert!(error.contains("HdrS"), "unexpected error: {error}");
    }

    #[test]
    fn rejects_bad_boot_flag() {
        let mut image = synthetic_image();
        write_u16(&mut image, 0x1FE, 0x0000);
        let error = parse_error(&image);
        assert!(error.contains("boot_flag"), "unexpected error: {error}");
    }

    #[test]
    fn rejects_truncated_setup_header() {
        let image = vec![0u8; 0x26F];
        let error = parse_error(&image);
        assert!(error.contains("setup header"), "unexpected error: {error}");
    }

    #[test]
    fn rejects_setup_size_beyond_image() {
        let mut image = synthetic_image();
        write_u8(&mut image, 0x1F1, 16);
        let error = parse_error(&image);
        assert!(error.contains("setup size"), "unexpected error: {error}");
        assert!(error.contains("setup_sects"), "unexpected error: {error}");
    }

    #[test]
    fn rejects_old_protocol_version() {
        let mut image = synthetic_image();
        write_u16(&mut image, 0x206, 0x0201);
        let error = parse_error(&image);
        assert!(error.contains("protocol"), "unexpected error: {error}");
        assert!(error.contains("0x0201"), "unexpected error: {error}");
    }

    #[test]
    fn rejects_empty_payload() {
        let mut image = synthetic_image();
        image.truncate(TEST_SETUP_SIZE);
        let error = parse_error(&image);
        assert!(error.contains("payload"), "unexpected error: {error}");
    }

    #[test]
    fn kernel_version_is_empty_when_unset() {
        let mut image = synthetic_image();
        write_u16(&mut image, 0x20E, 0);
        let bz = BzImage::parse(&image).expect("zero kernel_version is valid");
        assert_eq!(bz.kernel_version(), "");
    }

    #[test]
    fn rejects_kernel_version_outside_setup() {
        let mut image = synthetic_image();
        write_u16(&mut image, 0x20E, 0x0900);
        let error = parse_error(&image);
        assert!(
            error.contains("kernel_version"),
            "unexpected error: {error}"
        );
    }

    #[test]
    fn rejects_unterminated_kernel_version() {
        let mut image = synthetic_image();
        write_u16(&mut image, 0x20E, 0x07FF);
        image[0x9FF] = b'A';
        let error = parse_error(&image);
        assert!(error.contains("NUL"), "unexpected error: {error}");
    }

    #[test]
    fn rejects_invalid_utf8_kernel_version() {
        let mut image = synthetic_image();
        let version_start = usize::from(TEST_KERNEL_VERSION_POINTER) + 0x200;
        image[version_start] = 0xFF;
        let error = parse_error(&image);
        assert!(error.contains("UTF-8"), "unexpected error: {error}");
    }

    #[test]
    fn e820_add_preserves_insertion_order_before_finalize() {
        let mut map = E820Map::new();
        map.add(0x2000, 0x1000, E820Type::Reserved).expect("add");
        map.add(0x0000, 0x1000, E820Type::Usable).expect("add");

        assert_eq!(map.entries().len(), 2);
        assert_eq!(map.entries()[0].address, 0x2000);
        assert_eq!(map.entries()[1].address, 0x0000);
    }

    #[test]
    fn e820_finalize_sorts_and_merges_adjacent() {
        let mut map = E820Map::new();
        map.add(0x3000, 0x1000, E820Type::Usable).expect("add");
        map.add(0x1000, 0x1000, E820Type::Usable).expect("add");
        map.add(0x2000, 0x1000, E820Type::Usable).expect("add");
        map.add(0x0000, 0x1000, E820Type::Reserved).expect("add");
        map.finalize().expect("finalize");

        assert_eq!(
            map.entries(),
            &[
                E820Entry {
                    address: 0x0000,
                    size: 0x1000,
                    kind: E820Type::Reserved,
                },
                E820Entry {
                    address: 0x1000,
                    size: 0x3000,
                    kind: E820Type::Usable,
                },
            ]
        );
    }

    #[test]
    fn e820_finalize_keeps_adjacent_different_types_separate() {
        let mut map = E820Map::new();
        map.add(0x0000, 0x1000, E820Type::Usable).expect("add");
        map.add(0x1000, 0x1000, E820Type::Reserved).expect("add");
        map.finalize().expect("finalize");

        assert_eq!(map.entries().len(), 2);
        assert_eq!(map.entries()[0].kind, E820Type::Usable);
        assert_eq!(map.entries()[1].kind, E820Type::Reserved);
    }

    #[test]
    fn e820_finalize_rejects_overlap() {
        let mut map = E820Map::new();
        map.add(0x1000, 0x2000, E820Type::Usable).expect("add");
        map.add(0x2000, 0x1000, E820Type::Reserved).expect("add");
        let error = e820_error(map.finalize());
        assert!(error.contains("overlap"), "unexpected error: {error}");
    }

    #[test]
    fn e820_finalize_rejects_duplicate_range() {
        let mut map = E820Map::new();
        map.add(0x1000, 0x1000, E820Type::Usable).expect("add");
        map.add(0x1000, 0x1000, E820Type::Usable).expect("add");
        let error = e820_error(map.finalize());
        assert!(error.contains("overlap"), "unexpected error: {error}");
    }

    #[test]
    fn e820_add_rejects_address_overflow() {
        let mut map = E820Map::new();
        let error = e820_error(map.add(u64::MAX - 1, 2, E820Type::Usable));
        assert!(error.contains("overflow"), "unexpected error: {error}");
        assert!(map.entries().is_empty());
    }

    #[test]
    fn e820_add_rejects_zero_size() {
        let mut map = E820Map::new();
        let error = e820_error(map.add(0x1000, 0, E820Type::Usable));
        assert!(error.contains("size"), "unexpected error: {error}");
        assert!(map.entries().is_empty());
    }

    #[test]
    fn e820_rejects_more_than_max_entries() {
        let mut map = E820Map::new();
        for index in 0..E820_MAX_ENTRIES {
            map.add(index as u64 * 0x2000, 0x1000, E820Type::Usable)
                .expect("add");
        }
        let error = e820_error(map.add(0x100_000, 0x1000, E820Type::Usable));
        assert!(error.contains("128"), "unexpected error: {error}");
        assert_eq!(map.entries().len(), E820_MAX_ENTRIES);
    }

    #[test]
    fn e820_add_after_finalize_is_rejected() {
        let mut map = E820Map::new();
        map.add(0x0000, 0x1000, E820Type::Usable).expect("add");
        map.finalize().expect("finalize");
        let error = e820_error(map.add(0x1000, 0x1000, E820Type::Usable));
        assert!(error.contains("finalized"), "unexpected error: {error}");
    }

    #[test]
    fn e820_finalize_is_stable() {
        let mut map = E820Map::new();
        map.add(0x1000, 0x1000, E820Type::Usable).expect("add");
        map.add(0x0000, 0x1000, E820Type::Usable).expect("add");
        map.finalize().expect("finalize");
        let after_first = map.entries().to_vec();
        map.finalize().expect("finalize again");
        assert_eq!(map.entries(), after_first.as_slice());
        assert_eq!(map.entries().len(), 1);
    }

    #[test]
    fn e820_finalize_empty_map() {
        let mut map = E820Map::new();
        map.finalize().expect("finalize");
        assert!(map.entries().is_empty());
    }

    #[test]
    fn e820_type_discriminants() {
        assert_eq!(E820Type::Usable.as_u32(), 1);
        assert_eq!(E820Type::Reserved.as_u32(), 2);
        assert_eq!(E820Type::AcpiReclaimable.as_u32(), 3);
        assert_eq!(E820Type::AcpiNvs.as_u32(), 4);
        assert_eq!(E820Type::Unusable.as_u32(), 5);
    }

    #[test]
    fn e820_end_address() {
        let entry = E820Entry {
            address: 0x1000,
            size: 0x234,
            kind: E820Type::Reserved,
        };
        assert_eq!(entry.end_address(), 0x1234);

        let overflowing = E820Entry {
            address: u64::MAX,
            size: 2,
            kind: E820Type::Unusable,
        };
        assert_eq!(overflowing.end_address(), u64::MAX);
    }
}
