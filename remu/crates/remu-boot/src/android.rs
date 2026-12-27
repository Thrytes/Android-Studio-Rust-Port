//! Android boot image parsing (boot image header v0-v4 and vendor_boot v3/v4).
//!
//! # Supported formats
//!
//! | Image | Magic | Header versions |
//! |---|---|---|
//! | `boot.img` / `recovery.img` | `ANDROID!` | 0, 1, 2, 3, 4 |
//! | `vendor_boot.img` | `VNDRBOOT` | 3, 4 |
//!
//! Any other magic or header version is rejected with [`Error::InvalidConfig`]
//! naming the format and the offending version.
//!
//! # Layout
//!
//! ## Boot image v0-v2 (page aligned)
//!
//! The header struct occupies exactly one `page_size` page. Sections follow one
//! per page-aligned run: kernel, ramdisk, second stage, recovery DTBO/ACPIO
//! (v1+), DTB (v2). `recovery_dtbo_offset` is an absolute byte offset stored in
//! the header; it must be page aligned and must not overlap the header, kernel,
//! ramdisk or second stage. For the DTB, [`BootImage::dtb`] follows the recovery
//! DTBO section when one is present and the second stage otherwise, mirroring
//! `unpack_bootimg.py`.
//!
//! ## Boot image v3-v4 (fixed 4096-byte pages)
//!
//! The header struct is 1580 (v3) or 1584 (v4) bytes but lives in a fixed
//! 4096-byte header page; kernel, ramdisk and the v4 boot signature are each
//! padded to 4096 bytes. `header_size` is validated (at least the struct size,
//! at most 4096) but section offsets do not depend on it: they start at the
//! fixed 4096-byte page boundary, exactly like AOSP's `mkbootimg.py` and
//! `unpack_bootimg.py`. These versions carry no page-size field, so
//! [`BootImage::page_size`] reports the format-fixed 4096.
//!
//! ## vendor_boot v3-v4 (page aligned)
//!
//! The header struct (2112 bytes for v3, 2128 for v4) is written first and
//! padded to `page_size`; note that with `page_size` 2048 the header spans two
//! pages. The vendor ramdisk, the DTB, the v4 vendor ramdisk table and the v4
//! bootconfig follow, each starting on a fresh page. The vendor ramdisk table
//! is fully validated (entry count/size, table bounds and every fragment range)
//! and exposed through [`VendorBootImage::ramdisk_fragments`].
//!
//! # Validation
//!
//! Every input is untrusted, so parsing never panics: successful parses
//! allocate nothing and return borrowed slices of the input.
//!
//! - `page_size` must be a power of two and at least 512 bytes. AOSP's
//!   `mkbootimg` only emits 2048, 4096, 8192 or 16384, but the format itself
//!   allows any power-of-two page of 512 bytes or more.
//! - Every offset/size pair is combined with checked arithmetic and must land
//!   inside the input; kernel, ramdisk, second stage, recovery DTBO, DTB,
//!   signature, vendor ramdisk, vendor ramdisk table, bootconfig and every
//!   table fragment are bounds checked individually.
//! - `cmdline`, `extra_cmdline` and vendor ramdisk names are NUL-terminated
//!   fields: the prefix before the first NUL (or the whole field when there is
//!   no NUL) must be valid UTF-8. Invalid UTF-8 is a structured error, never a
//!   lossy replacement.
//! - Zero-sized sections are accepted, and bytes after the last section are
//!   ignored (bootloaders commonly append signatures or padding).
//!
//! # Interface
//!
//! ```ignore
//! pub struct BootImage<'a> { /* borrowed kernel/ramdisk/dtb slices */ }
//! impl<'a> BootImage<'a> {
//!     pub fn parse(image: &'a [u8]) -> Result<Self>;
//!     pub fn header_version(&self) -> u32;
//!     pub fn page_size(&self) -> u32;
//!     pub fn kernel(&self) -> &'a [u8];
//!     pub fn ramdisk(&self) -> &'a [u8];
//!     pub fn second(&self) -> &'a [u8];
//!     pub fn dtb(&self) -> Option<&'a [u8]>;
//!     pub fn recovery_dtbo(&self) -> Option<&'a [u8]>;
//!     pub fn signature(&self) -> Option<&'a [u8]>;
//!     pub fn cmdline(&self) -> &'a str;
//!     pub fn extra_cmdline(&self) -> &'a str;
//!     pub fn os_version(&self) -> u32;
//! }
//!
//! pub struct VendorBootImage<'a> { ... }
//! impl<'a> VendorBootImage<'a> {
//!     pub fn parse(image: &'a [u8]) -> Result<Self>;
//!     pub fn header_version(&self) -> u32;
//!     pub fn page_size(&self) -> u32;
//!     pub fn vendor_ramdisk(&self) -> &'a [u8];
//!     pub fn dtb(&self) -> Option<&'a [u8]>;
//!     pub fn cmdline(&self) -> &'a str;
//!     pub fn bootconfig(&self) -> Option<&'a [u8]>;
//!     pub fn ramdisk_fragments(&self) -> RamdiskFragments<'a>;
//! }
//! ```

use core::fmt;

use remu_core::error::{Error, Result};

/// Magic shared by all Android boot images (`boot.img`, `recovery.img`).
const BOOT_MAGIC: &[u8; 8] = b"ANDROID!";
/// Magic of Android vendor boot images (`vendor_boot.img`).
const VENDOR_BOOT_MAGIC: &[u8; 8] = b"VNDRBOOT";

/// Size of `boot_img_hdr_v0` (legacy header without the v1/v2 extensions).
const BOOT_HEADER_V0_SIZE: usize = 1632;
/// Size of `boot_img_hdr_v1`.
const BOOT_HEADER_V1_SIZE: usize = 1648;
/// Size of `boot_img_hdr_v2`.
const BOOT_HEADER_V2_SIZE: usize = 1660;
/// Size of `boot_img_hdr_v3` (the struct, not its 4096-byte header page).
const BOOT_HEADER_V3_SIZE: usize = 1580;
/// Size of `boot_img_hdr_v4`.
const BOOT_HEADER_V4_SIZE: usize = 1584;
/// Fixed page size used by boot image v3/v4.
const BOOT_V3_PAGE_SIZE: usize = 4096;
/// Size of `vendor_boot_img_hdr_v3`.
const VENDOR_BOOT_HEADER_V3_SIZE: usize = 2112;
/// Size of `vendor_boot_img_hdr_v4`.
const VENDOR_BOOT_HEADER_V4_SIZE: usize = 2128;
/// Size of `vendor_ramdisk_table_entry_v4`.
const VENDOR_RAMDISK_TABLE_ENTRY_V4_SIZE: usize = 108;
/// Smallest page size accepted (the format floor; AOSP emits 2048+).
const MIN_PAGE_SIZE: u32 = 512;

// Boot header common/legacy field offsets.
const BOOT_HEADER_VERSION_OFFSET: usize = 40;
const LEGACY_KERNEL_SIZE_OFFSET: usize = 8;
const LEGACY_RAMDISK_SIZE_OFFSET: usize = 16;
const LEGACY_SECOND_SIZE_OFFSET: usize = 24;
const LEGACY_PAGE_SIZE_OFFSET: usize = 36;
const LEGACY_OS_VERSION_OFFSET: usize = 44;
const LEGACY_CMDLINE_OFFSET: usize = 64;
const LEGACY_CMDLINE_SIZE: usize = 512;
const LEGACY_EXTRA_CMDLINE_OFFSET: usize = 576;
const LEGACY_EXTRA_CMDLINE_SIZE: usize = 1024;
const LEGACY_RECOVERY_DTBO_SIZE_OFFSET: usize = 1632;
const LEGACY_RECOVERY_DTBO_OFFSET_OFFSET: usize = 1636;
const LEGACY_DTB_SIZE_OFFSET: usize = 1648;

// Boot header v3/v4 field offsets.
const MODERN_KERNEL_SIZE_OFFSET: usize = 8;
const MODERN_RAMDISK_SIZE_OFFSET: usize = 12;
const MODERN_OS_VERSION_OFFSET: usize = 16;
const MODERN_HEADER_SIZE_OFFSET: usize = 20;
const MODERN_CMDLINE_OFFSET: usize = 44;
const MODERN_CMDLINE_SIZE: usize = 1536;
const MODERN_SIGNATURE_SIZE_OFFSET: usize = 1580;

// vendor_boot field offsets.
const VENDOR_HEADER_VERSION_OFFSET: usize = 8;
const VENDOR_PAGE_SIZE_OFFSET: usize = 12;
const VENDOR_RAMDISK_SIZE_OFFSET: usize = 24;
const VENDOR_CMDLINE_OFFSET: usize = 28;
const VENDOR_CMDLINE_SIZE: usize = 2048;
const VENDOR_HEADER_SIZE_OFFSET: usize = 2096;
const VENDOR_DTB_SIZE_OFFSET: usize = 2100;
const VENDOR_V4_TABLE_SIZE_OFFSET: usize = 2112;
const VENDOR_V4_TABLE_ENTRY_NUM_OFFSET: usize = 2116;
const VENDOR_V4_TABLE_ENTRY_SIZE_OFFSET: usize = 2120;
const VENDOR_V4_BOOTCONFIG_SIZE_OFFSET: usize = 2124;

// vendor ramdisk table entry offsets.
const TABLE_ENTRY_RAMDISK_SIZE_OFFSET: usize = 0;
const TABLE_ENTRY_RAMDISK_OFFSET_OFFSET: usize = 4;
const TABLE_ENTRY_RAMDISK_TYPE_OFFSET: usize = 8;
const TABLE_ENTRY_NAME_OFFSET: usize = 12;
const TABLE_ENTRY_NAME_SIZE: usize = 32;

/// Builds the structured error used throughout this module.
fn invalid(what: &str, message: impl fmt::Display) -> Error {
    Error::InvalidConfig(format!("Android {what}: {message}"))
}

/// Validates a `page_size` field and returns it as a `usize`.
///
/// The format allows any power-of-two page of at least 512 bytes; AOSP's
/// `mkbootimg` emits 2048, 4096, 8192 or 16384.
fn validate_page_size(page: u32, what: &str) -> Result<usize> {
    if page == 0 {
        return Err(invalid(what, "page_size is zero"));
    }
    if !page.is_power_of_two() {
        return Err(invalid(
            what,
            format!("page_size {page} is not a power of two"),
        ));
    }
    if page < MIN_PAGE_SIZE {
        return Err(invalid(
            what,
            format!("page_size {page} is smaller than the {MIN_PAGE_SIZE}-byte minimum"),
        ));
    }
    usize::try_from(page).map_err(|_| {
        invalid(
            what,
            format!("page_size {page} does not fit in a host usize"),
        )
    })
}

/// Reads a little-endian `u32` from an untrusted field, without panicking.
fn le_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let end = offset.checked_add(4)?;
    let field = bytes.get(offset..end)?;
    Some(u32::from_le_bytes(<[u8; 4]>::try_from(field).ok()?))
}

/// Bounds-checked view over one image plus its format name for error messages.
struct Header<'a> {
    data: &'a [u8],
    what: &'static str,
}

impl<'a> Header<'a> {
    fn new(data: &'a [u8], what: &'static str) -> Self {
        Self { data, what }
    }

    fn err(&self, message: impl fmt::Display) -> Error {
        invalid(self.what, message)
    }

    /// Reads a little-endian `u32` at `offset`.
    fn u32(&self, offset: usize, field: &str) -> Result<u32> {
        let bytes = self.bytes(offset, 4, field)?;
        let field_bytes = <[u8; 4]>::try_from(bytes)
            .map_err(|_| self.err(format!("{field} is not a 4-byte field")))?;
        Ok(u32::from_le_bytes(field_bytes))
    }

    /// Reads a little-endian `u64` at `offset`.
    fn u64(&self, offset: usize, field: &str) -> Result<u64> {
        let bytes = self.bytes(offset, 8, field)?;
        let field_bytes = <[u8; 8]>::try_from(bytes)
            .map_err(|_| self.err(format!("{field} is not an 8-byte field")))?;
        Ok(u64::from_le_bytes(field_bytes))
    }

    /// Returns `data[offset..offset + size]`, rejecting overflow and truncation.
    fn bytes(&self, offset: usize, size: usize, field: &str) -> Result<&'a [u8]> {
        let end = offset.checked_add(size).ok_or_else(|| {
            self.err(format!(
                "{field} offset {offset:#x} plus size {size:#x} overflows"
            ))
        })?;
        self.data.get(offset..end).ok_or_else(|| {
            self.err(format!(
                "{field} (offset {offset:#x}, size {size:#x}) extends beyond the {}-byte image",
                self.data.len()
            ))
        })
    }

    /// Reads a `u32`-sized section at `offset` and returns it with its end.
    fn section(&self, offset: usize, size: u32, field: &str) -> Result<(&'a [u8], usize)> {
        let size = usize::try_from(size)
            .map_err(|_| self.err(format!("{field} size {size} does not fit in a host usize")))?;
        let end = offset.checked_add(size).ok_or_else(|| {
            self.err(format!(
                "{field} offset {offset:#x} plus size {size:#x} overflows"
            ))
        })?;
        let slice = self.bytes(offset, size, field)?;
        Ok((slice, end))
    }

    /// Returns the NUL-terminated, UTF-8 prefix of a fixed-size string field.
    fn cstr(&self, offset: usize, size: usize, field: &str) -> Result<&'a str> {
        let bytes = self.bytes(offset, size, field)?;
        self.cstr_field(bytes, field)
    }

    /// Validates a fixed-size string field: UTF-8 prefix up to the first NUL.
    fn cstr_field(&self, field_bytes: &'a [u8], field: &str) -> Result<&'a str> {
        let end = field_bytes
            .iter()
            .position(|&byte| byte == 0)
            .unwrap_or(field_bytes.len());
        let prefix = field_bytes
            .get(..end)
            .ok_or_else(|| self.err(format!("{field} prefix is out of bounds")))?;
        core::str::from_utf8(prefix)
            .map_err(|error| self.err(format!("{field} is not valid UTF-8: {error}")))
    }

    /// Rounds `value` up to the next multiple of the power-of-two `page`.
    fn align(&self, value: usize, page: usize) -> Result<usize> {
        let mask = page
            .checked_sub(1)
            .ok_or_else(|| self.err("page_size is zero"))?;
        value
            .checked_add(mask)
            .map(|aligned| aligned & !mask)
            .ok_or_else(|| {
                self.err(format!(
                    "aligning offset {value:#x} to {page} bytes overflows"
                ))
            })
    }
}

/// A parsed Android boot image (`boot.img` / `recovery.img`), header v0-v4.
///
/// All sections borrow from the input; parsing performs no copies and no
/// allocations. See the [module documentation](self) for the supported layouts
/// and validation rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BootImage<'a> {
    header_version: u32,
    page_size: u32,
    kernel: &'a [u8],
    ramdisk: &'a [u8],
    second: &'a [u8],
    dtb: Option<&'a [u8]>,
    recovery_dtbo: Option<&'a [u8]>,
    signature: Option<&'a [u8]>,
    cmdline: &'a str,
    extra_cmdline: &'a str,
    os_version: u32,
}

impl<'a> BootImage<'a> {
    /// Parses a boot image, dispatching on the header version stored at offset 40.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidConfig`] when the magic is wrong, the header
    /// version is unsupported, a size or offset is out of bounds or overflows,
    /// `page_size` is invalid, or the command line is not valid UTF-8.
    pub fn parse(image: &'a [u8]) -> Result<Self> {
        let header = Header::new(image, "boot image");
        let magic = image
            .get(..BOOT_MAGIC.len())
            .ok_or_else(|| header.err("image is shorter than the 8-byte magic"))?;
        if magic != &BOOT_MAGIC[..] {
            return Err(header.err(format!("bad magic {magic:02x?}, expected \"ANDROID!\"")));
        }
        let header_version = header.u32(BOOT_HEADER_VERSION_OFFSET, "header_version")?;
        match header_version {
            0..=2 => Self::parse_legacy(&header, header_version),
            3 | 4 => Self::parse_modern(&header, header_version),
            other => Err(header.err(format!(
                "unsupported header version {other} (supported: 0 through 4)"
            ))),
        }
    }

    /// Parses a page-aligned v0/v1/v2 boot image.
    fn parse_legacy(header: &Header<'a>, header_version: u32) -> Result<Self> {
        let page_u32 = header.u32(LEGACY_PAGE_SIZE_OFFSET, "page_size")?;
        let page = validate_page_size(page_u32, header.what)?;
        let header_struct_size = match header_version {
            0 => BOOT_HEADER_V0_SIZE,
            1 => BOOT_HEADER_V1_SIZE,
            _ => BOOT_HEADER_V2_SIZE,
        };
        if page < header_struct_size {
            return Err(header.err(format!(
                "page_size {page} is smaller than the {header_struct_size}-byte v{header_version} header"
            )));
        }
        if header.data.len() < page {
            return Err(header.err(format!(
                "image is {} bytes, shorter than the {page}-byte header page",
                header.data.len()
            )));
        }

        let os_version = header.u32(LEGACY_OS_VERSION_OFFSET, "os_version")?;
        let cmdline = header.cstr(LEGACY_CMDLINE_OFFSET, LEGACY_CMDLINE_SIZE, "cmdline")?;
        let extra_cmdline = header.cstr(
            LEGACY_EXTRA_CMDLINE_OFFSET,
            LEGACY_EXTRA_CMDLINE_SIZE,
            "extra_cmdline",
        )?;

        let kernel_size = header.u32(LEGACY_KERNEL_SIZE_OFFSET, "kernel_size")?;
        let ramdisk_size = header.u32(LEGACY_RAMDISK_SIZE_OFFSET, "ramdisk_size")?;
        let second_size = header.u32(LEGACY_SECOND_SIZE_OFFSET, "second_size")?;

        let (kernel, kernel_end) = header.section(page, kernel_size, "kernel")?;
        let ramdisk_offset = header.align(kernel_end, page)?;
        let (ramdisk, ramdisk_end) = header.section(ramdisk_offset, ramdisk_size, "ramdisk")?;
        let second_offset = header.align(ramdisk_end, page)?;
        let (second, second_end) = header.section(second_offset, second_size, "second")?;
        let second_padded_end = header.align(second_end, page)?;

        let mut cursor = second_padded_end;
        let mut recovery_dtbo = None;
        if header_version >= 1 {
            let size = header.u32(LEGACY_RECOVERY_DTBO_SIZE_OFFSET, "recovery_dtbo_size")?;
            if size > 0 {
                let raw_offset =
                    header.u64(LEGACY_RECOVERY_DTBO_OFFSET_OFFSET, "recovery_dtbo_offset")?;
                let offset = usize::try_from(raw_offset).map_err(|_| {
                    header.err(format!(
                        "recovery_dtbo_offset {raw_offset:#x} does not fit in a host usize"
                    ))
                })?;
                if offset < second_padded_end {
                    return Err(header.err(format!(
                        "recovery_dtbo_offset {offset:#x} overlaps the header, kernel, ramdisk or second stage (which end at {second_padded_end:#x})"
                    )));
                }
                if offset % page != 0 {
                    return Err(header.err(format!(
                        "recovery_dtbo_offset {offset:#x} is not {page}-byte aligned"
                    )));
                }
                let (slice, end) = header.section(offset, size, "recovery_dtbo")?;
                recovery_dtbo = Some(slice);
                cursor = cursor.max(end);
            }
        }

        let mut dtb = None;
        if header_version >= 2 {
            let size = header.u32(LEGACY_DTB_SIZE_OFFSET, "dtb_size")?;
            if size > 0 {
                let dtb_offset = header.align(cursor, page)?;
                let (slice, _) = header.section(dtb_offset, size, "dtb")?;
                dtb = Some(slice);
            }
        }

        Ok(Self {
            header_version,
            page_size: page_u32,
            kernel,
            ramdisk,
            second,
            dtb,
            recovery_dtbo,
            signature: None,
            cmdline,
            extra_cmdline,
            os_version,
        })
    }

    /// Parses a v3/v4 boot image (fixed 4096-byte page size).
    fn parse_modern(header: &Header<'a>, header_version: u32) -> Result<Self> {
        let page = BOOT_V3_PAGE_SIZE;
        let header_struct_size = if header_version == 3 {
            BOOT_HEADER_V3_SIZE
        } else {
            BOOT_HEADER_V4_SIZE
        };
        let kernel_size = header.u32(MODERN_KERNEL_SIZE_OFFSET, "kernel_size")?;
        let ramdisk_size = header.u32(MODERN_RAMDISK_SIZE_OFFSET, "ramdisk_size")?;
        let os_version = header.u32(MODERN_OS_VERSION_OFFSET, "os_version")?;

        let raw_header_size = header.u32(MODERN_HEADER_SIZE_OFFSET, "header_size")?;
        let header_size = usize::try_from(raw_header_size).map_err(|_| {
            header.err(format!(
                "header_size {raw_header_size} does not fit in a host usize"
            ))
        })?;
        if header_size < header_struct_size {
            return Err(header.err(format!(
                "header_size {header_size} is smaller than the {header_struct_size}-byte v{header_version} header"
            )));
        }
        if header_size > page {
            return Err(header.err(format!(
                "header_size {header_size} exceeds the {page}-byte v3/v4 header page"
            )));
        }
        if header.data.len() < header_size {
            return Err(header.err(format!(
                "image is {} bytes, shorter than header_size {header_size}",
                header.data.len()
            )));
        }

        let cmdline = header.cstr(MODERN_CMDLINE_OFFSET, MODERN_CMDLINE_SIZE, "cmdline")?;

        let (kernel, kernel_end) = header.section(page, kernel_size, "kernel")?;
        let ramdisk_offset = header.align(kernel_end, page)?;
        let (ramdisk, ramdisk_end) = header.section(ramdisk_offset, ramdisk_size, "ramdisk")?;

        let mut signature = None;
        if header_version >= 4 {
            let size = header.u32(MODERN_SIGNATURE_SIZE_OFFSET, "signature_size")?;
            if size > 0 {
                let signature_offset = header.align(ramdisk_end, page)?;
                let (slice, _) = header.section(signature_offset, size, "boot signature")?;
                signature = Some(slice);
            }
        }

        Ok(Self {
            header_version,
            page_size: page as u32,
            kernel,
            ramdisk,
            second: &[],
            dtb: None,
            recovery_dtbo: None,
            signature,
            cmdline,
            extra_cmdline: "",
            os_version,
        })
    }

    /// Header version stored in the image (0 through 4).
    pub fn header_version(&self) -> u32 {
        self.header_version
    }

    /// Effective page size.
    ///
    /// For header v0-v2 this is the validated `page_size` field; for v3/v4,
    /// which have no such field, it is the 4096 bytes fixed by the format.
    pub fn page_size(&self) -> u32 {
        self.page_size
    }

    /// Primary kernel image (borrowed).
    pub fn kernel(&self) -> &'a [u8] {
        self.kernel
    }

    /// Generic ramdisk (borrowed).
    pub fn ramdisk(&self) -> &'a [u8] {
        self.ramdisk
    }

    /// Second stage bootloader; empty for v3/v4 (the format has no such field).
    pub fn second(&self) -> &'a [u8] {
        self.second
    }

    /// Device tree blob.
    ///
    /// Only boot image v2 carries one; for v3/v4 the DTB lives in
    /// `vendor_boot.img` (see [`VendorBootImage::dtb`]). `None` when absent.
    pub fn dtb(&self) -> Option<&'a [u8]> {
        self.dtb
    }

    /// Recovery DTBO/ACPIO carried by v1/v2 images; `None` when absent.
    pub fn recovery_dtbo(&self) -> Option<&'a [u8]> {
        self.recovery_dtbo
    }

    /// Boot signature carried by v4 images; `None` when absent or empty.
    pub fn signature(&self) -> Option<&'a [u8]> {
        self.signature
    }

    /// Primary kernel command line: the UTF-8 prefix before the first NUL.
    pub fn cmdline(&self) -> &'a str {
        self.cmdline
    }

    /// Supplemental command line of v0-v2 headers (AOSP appends it to
    /// [`Self::cmdline`]); empty for v3/v4.
    pub fn extra_cmdline(&self) -> &'a str {
        self.extra_cmdline
    }

    /// Raw packed OS version and patch level (`A.B.C` / `Y-M-D` bit fields).
    pub fn os_version(&self) -> u32 {
        self.os_version
    }
}

/// A parsed Android vendor boot image (`vendor_boot.img`), header v3-v4.
///
/// All sections borrow from the input. See the
/// [module documentation](self) for the layout and validation rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VendorBootImage<'a> {
    header_version: u32,
    page_size: u32,
    vendor_ramdisk: &'a [u8],
    dtb: Option<&'a [u8]>,
    cmdline: &'a str,
    bootconfig: Option<&'a [u8]>,
    ramdisk_table: &'a [u8],
    ramdisk_entry_num: u32,
    ramdisk_entry_size: u32,
}

impl<'a> VendorBootImage<'a> {
    /// Parses a vendor boot image (header v3 or v4).
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidConfig`] for a bad magic, an unsupported header
    /// version, an invalid `page_size`, an out-of-bounds or overflowing
    /// section/table/fragment, or an invalid UTF-8 command line or ramdisk name.
    pub fn parse(image: &'a [u8]) -> Result<Self> {
        let header = Header::new(image, "vendor_boot image");
        let magic = image
            .get(..VENDOR_BOOT_MAGIC.len())
            .ok_or_else(|| header.err("image is shorter than the 8-byte magic"))?;
        if magic != &VENDOR_BOOT_MAGIC[..] {
            return Err(header.err(format!("bad magic {magic:02x?}, expected \"VNDRBOOT\"")));
        }

        let header_version = header.u32(VENDOR_HEADER_VERSION_OFFSET, "header_version")?;
        let header_struct_size = match header_version {
            3 => VENDOR_BOOT_HEADER_V3_SIZE,
            4 => VENDOR_BOOT_HEADER_V4_SIZE,
            other => {
                return Err(header.err(format!(
                    "unsupported header version {other} (supported: 3 and 4)"
                )))
            }
        };

        let page_u32 = header.u32(VENDOR_PAGE_SIZE_OFFSET, "page_size")?;
        let page = validate_page_size(page_u32, header.what)?;

        if header.data.len() < header_struct_size {
            return Err(header.err(format!(
                "image is {} bytes, shorter than the {header_struct_size}-byte v{header_version} header",
                header.data.len()
            )));
        }

        let raw_header_size = header.u32(VENDOR_HEADER_SIZE_OFFSET, "header_size")?;
        let header_size = usize::try_from(raw_header_size).map_err(|_| {
            header.err(format!(
                "header_size {raw_header_size} does not fit in a host usize"
            ))
        })?;
        if header_size < header_struct_size {
            return Err(header.err(format!(
                "header_size {header_size} is smaller than the {header_struct_size}-byte v{header_version} header"
            )));
        }

        let cmdline = header.cstr(VENDOR_CMDLINE_OFFSET, VENDOR_CMDLINE_SIZE, "cmdline")?;
        let vendor_ramdisk_size = header.u32(VENDOR_RAMDISK_SIZE_OFFSET, "vendor_ramdisk_size")?;
        let dtb_size = header.u32(VENDOR_DTB_SIZE_OFFSET, "dtb_size")?;

        let ramdisk_offset = header.align(header_size, page)?;
        let (vendor_ramdisk, ramdisk_end) =
            header.section(ramdisk_offset, vendor_ramdisk_size, "vendor_ramdisk")?;
        let dtb_offset = header.align(ramdisk_end, page)?;
        let (dtb_slice, dtb_end) = header.section(dtb_offset, dtb_size, "dtb")?;
        let dtb = if dtb_size > 0 { Some(dtb_slice) } else { None };

        let mut ramdisk_table: &'a [u8] = &[];
        let mut ramdisk_entry_num = 0;
        let mut ramdisk_entry_size = 0;
        let mut bootconfig = None;
        if header_version >= 4 {
            let table_size =
                header.u32(VENDOR_V4_TABLE_SIZE_OFFSET, "vendor_ramdisk_table_size")?;
            ramdisk_entry_num = header.u32(
                VENDOR_V4_TABLE_ENTRY_NUM_OFFSET,
                "vendor_ramdisk_table_entry_num",
            )?;
            ramdisk_entry_size = header.u32(
                VENDOR_V4_TABLE_ENTRY_SIZE_OFFSET,
                "vendor_ramdisk_table_entry_size",
            )?;
            let bootconfig_size =
                header.u32(VENDOR_V4_BOOTCONFIG_SIZE_OFFSET, "bootconfig_size")?;

            let table_offset = header.align(dtb_end, page)?;
            let (table, table_end) =
                header.section(table_offset, table_size, "vendor ramdisk table")?;
            ramdisk_table = table;
            validate_ramdisk_table(
                &header,
                table,
                ramdisk_entry_num,
                ramdisk_entry_size,
                vendor_ramdisk.len(),
            )?;

            let bootconfig_offset = header.align(table_end, page)?;
            let (bootconfig_slice, _) =
                header.section(bootconfig_offset, bootconfig_size, "bootconfig")?;
            if bootconfig_size > 0 {
                bootconfig = Some(bootconfig_slice);
            }
        }

        Ok(Self {
            header_version,
            page_size: page_u32,
            vendor_ramdisk,
            dtb,
            cmdline,
            bootconfig,
            ramdisk_table,
            ramdisk_entry_num,
            ramdisk_entry_size,
        })
    }

    /// Header version stored in the image (3 or 4).
    pub fn header_version(&self) -> u32 {
        self.header_version
    }

    /// Page size from the header (validated power of two, at least 512).
    pub fn page_size(&self) -> u32 {
        self.page_size
    }

    /// Vendor ramdisk section (all fragments concatenated, borrowed).
    pub fn vendor_ramdisk(&self) -> &'a [u8] {
        self.vendor_ramdisk
    }

    /// Device tree blob; `None` when the image carries none.
    pub fn dtb(&self) -> Option<&'a [u8]> {
        self.dtb
    }

    /// Kernel command line: the UTF-8 prefix before the first NUL.
    pub fn cmdline(&self) -> &'a str {
        self.cmdline
    }

    /// Bootconfig section (v4 only); `None` when absent or empty.
    pub fn bootconfig(&self) -> Option<&'a [u8]> {
        self.bootconfig
    }

    /// Iterates over the v4 vendor ramdisk table entries.
    ///
    /// Each item describes one fragment of [`Self::vendor_ramdisk`] with its
    /// type and name. The iterator is empty for v3 images and for v4 images
    /// without table entries.
    pub fn ramdisk_fragments(&self) -> RamdiskFragments<'a> {
        RamdiskFragments {
            table: self.ramdisk_table,
            vendor_ramdisk: self.vendor_ramdisk,
            entry_size: usize::try_from(self.ramdisk_entry_size).unwrap_or(0),
            remaining: self.ramdisk_entry_num,
        }
    }
}

/// One entry of the v4 vendor ramdisk table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VendorRamdiskFragment<'a> {
    ramdisk_type: u32,
    name: &'a str,
    data: &'a [u8],
}

impl<'a> VendorRamdiskFragment<'a> {
    /// Ramdisk type tag (`0` none, `1` platform, `2` recovery, `3` dlkm).
    pub fn ramdisk_type(&self) -> u32 {
        self.ramdisk_type
    }

    /// NUL-terminated ramdisk name from the table entry.
    pub fn name(&self) -> &'a str {
        self.name
    }

    /// The fragment's bytes inside the vendor ramdisk section.
    pub fn data(&self) -> &'a [u8] {
        self.data
    }
}

/// Iterator over the entries of a v4 vendor ramdisk table.
///
/// Created by [`VendorBootImage::ramdisk_fragments`]. Entries were validated
/// during parsing; the iterator itself is panic-free even on hostile input.
#[derive(Debug, Clone)]
pub struct RamdiskFragments<'a> {
    table: &'a [u8],
    vendor_ramdisk: &'a [u8],
    entry_size: usize,
    remaining: u32,
}

impl<'a> Iterator for RamdiskFragments<'a> {
    type Item = VendorRamdiskFragment<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.remaining == 0 {
            return None;
        }
        self.remaining -= 1;

        let entry = self.table.get(..self.entry_size)?;
        self.table = self.table.get(self.entry_size..)?;

        let ramdisk_size = le_u32(entry, TABLE_ENTRY_RAMDISK_SIZE_OFFSET)?;
        let ramdisk_offset = le_u32(entry, TABLE_ENTRY_RAMDISK_OFFSET_OFFSET)?;
        let ramdisk_type = le_u32(entry, TABLE_ENTRY_RAMDISK_TYPE_OFFSET)?;
        let name_field =
            entry.get(TABLE_ENTRY_NAME_OFFSET..TABLE_ENTRY_NAME_OFFSET + TABLE_ENTRY_NAME_SIZE)?;
        let name_end = name_field
            .iter()
            .position(|&byte| byte == 0)
            .unwrap_or(name_field.len());
        let name = core::str::from_utf8(name_field.get(..name_end)?).ok()?;

        let offset = usize::try_from(ramdisk_offset).ok()?;
        let size = usize::try_from(ramdisk_size).ok()?;
        let data = self.vendor_ramdisk.get(offset..offset.checked_add(size)?)?;

        Some(VendorRamdiskFragment {
            ramdisk_type,
            name,
            data,
        })
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let remaining = usize::try_from(self.remaining).unwrap_or(usize::MAX);
        (remaining, Some(remaining))
    }
}

/// Validates every entry of a v4 vendor ramdisk table.
fn validate_ramdisk_table(
    header: &Header<'_>,
    table: &[u8],
    entry_num: u32,
    entry_size: u32,
    vendor_ramdisk_len: usize,
) -> Result<()> {
    if entry_num == 0 {
        return Ok(());
    }
    let entry_size = usize::try_from(entry_size).map_err(|_| {
        header.err(format!(
            "vendor ramdisk table entry size {entry_size} does not fit in a host usize"
        ))
    })?;
    if entry_size < VENDOR_RAMDISK_TABLE_ENTRY_V4_SIZE {
        return Err(header.err(format!(
            "vendor ramdisk table entry size {entry_size} is smaller than the {VENDOR_RAMDISK_TABLE_ENTRY_V4_SIZE}-byte v4 entry"
        )));
    }
    let required = u64::from(entry_num)
        .checked_mul(entry_size as u64)
        .ok_or_else(|| header.err("vendor ramdisk table entry count times entry size overflows"))?;
    if required > table.len() as u64 {
        return Err(header.err(format!(
            "vendor ramdisk table is {} bytes but {entry_num} entries of {entry_size} bytes need {required}",
            table.len()
        )));
    }

    for index in 0..entry_num {
        let index = usize::try_from(index)
            .map_err(|_| header.err("vendor ramdisk table index does not fit in a host usize"))?;
        let start = index
            .checked_mul(entry_size)
            .ok_or_else(|| header.err("vendor ramdisk table entry offset overflows"))?;
        let end = start
            .checked_add(entry_size)
            .ok_or_else(|| header.err("vendor ramdisk table entry end overflows"))?;
        let entry = table.get(start..end).ok_or_else(|| {
            header.err(format!(
                "vendor ramdisk table entry {index} is outside the table"
            ))
        })?;

        let ramdisk_size = le_u32(entry, TABLE_ENTRY_RAMDISK_SIZE_OFFSET).ok_or_else(|| {
            header.err(format!(
                "vendor ramdisk table entry {index} has no size field"
            ))
        })?;
        let ramdisk_offset = le_u32(entry, TABLE_ENTRY_RAMDISK_OFFSET_OFFSET).ok_or_else(|| {
            header.err(format!(
                "vendor ramdisk table entry {index} has no offset field"
            ))
        })?;
        let offset = usize::try_from(ramdisk_offset).map_err(|_| {
            header.err(format!(
                "vendor ramdisk fragment {index} offset {ramdisk_offset} does not fit in a host usize"
            ))
        })?;
        let size = usize::try_from(ramdisk_size).map_err(|_| {
            header.err(format!(
                "vendor ramdisk fragment {index} size {ramdisk_size} does not fit in a host usize"
            ))
        })?;
        let fragment_end = offset.checked_add(size).ok_or_else(|| {
            header.err(format!(
                "vendor ramdisk fragment {index} offset {offset:#x} plus size {size:#x} overflows"
            ))
        })?;
        if fragment_end > vendor_ramdisk_len {
            return Err(header.err(format!(
                "vendor ramdisk fragment {index} (offset {offset:#x}, size {size:#x}) extends beyond the {vendor_ramdisk_len}-byte vendor ramdisk"
            )));
        }

        let name_field = entry
            .get(TABLE_ENTRY_NAME_OFFSET..TABLE_ENTRY_NAME_OFFSET + TABLE_ENTRY_NAME_SIZE)
            .ok_or_else(|| {
                header.err(format!(
                    "vendor ramdisk table entry {index} has no name field"
                ))
            })?;
        header.cstr_field(name_field, "vendor ramdisk name")?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: usize = 2048;

    fn put_u32(image: &mut [u8], offset: usize, value: u32) {
        image[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn put_u64(image: &mut [u8], offset: usize, value: u64) {
        image[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }

    fn put_str(image: &mut [u8], offset: usize, value: &str) {
        let end = offset + value.len();
        image[offset..end].copy_from_slice(value.as_bytes());
    }

    fn pad_to(image: &mut Vec<u8>, page: usize) {
        let remainder = image.len() % page;
        if remainder != 0 {
            image.resize(image.len() + page - remainder, 0);
        }
    }

    fn append(image: &mut Vec<u8>, data: &[u8], page: usize) {
        image.extend_from_slice(data);
        pad_to(image, page);
    }

    fn round_up(value: usize, page: usize) -> usize {
        value.div_ceil(page) * page
    }

    /// Returns the error message, panicking if parsing succeeded.
    fn expect_error<T>(result: Result<T>) -> String {
        match result {
            Ok(_) => panic!("expected an error, but parsing succeeded"),
            Err(error) => error.to_string(),
        }
    }

    struct Legacy {
        version: u32,
        page: usize,
        kernel: Vec<u8>,
        ramdisk: Vec<u8>,
        second: Vec<u8>,
        recovery: Vec<u8>,
        dtb: Vec<u8>,
        cmdline: String,
        extra_cmdline: String,
        os_version: u32,
    }

    impl Legacy {
        fn image(version: u32) -> Self {
            Self {
                version,
                page: PAGE,
                kernel: b"kernel".to_vec(),
                ramdisk: b"ramdisk".to_vec(),
                second: Vec::new(),
                recovery: Vec::new(),
                dtb: Vec::new(),
                cmdline: "console=ttyMSM0".to_owned(),
                extra_cmdline: String::new(),
                os_version: 0x0abc_def0,
            }
        }

        fn build(&self) -> Vec<u8> {
            let page = self.page;
            let mut image = vec![0u8; page];
            image[..8].copy_from_slice(BOOT_MAGIC);
            put_u32(&mut image, 8, self.kernel.len() as u32);
            put_u32(&mut image, 16, self.ramdisk.len() as u32);
            put_u32(&mut image, 24, self.second.len() as u32);
            put_u32(&mut image, 36, page as u32);
            put_u32(&mut image, 40, self.version);
            put_u32(&mut image, 44, self.os_version);
            put_str(&mut image, 64, &self.cmdline);
            put_str(&mut image, 576, &self.extra_cmdline);
            append(&mut image, &self.kernel, page);
            append(&mut image, &self.ramdisk, page);
            append(&mut image, &self.second, page);
            if self.version >= 1 {
                let recovery_offset = image.len();
                if !self.recovery.is_empty() {
                    put_u32(&mut image, 1632, self.recovery.len() as u32);
                    put_u64(&mut image, 1636, recovery_offset as u64);
                }
                put_u32(
                    &mut image,
                    1644,
                    if self.version == 1 { 1648 } else { 1660 },
                );
            }
            if self.version >= 2 {
                put_u32(&mut image, 1648, self.dtb.len() as u32);
            }
            append(&mut image, &self.recovery, page);
            append(&mut image, &self.dtb, page);
            image
        }
    }

    struct Modern {
        version: u32,
        kernel: Vec<u8>,
        ramdisk: Vec<u8>,
        signature: Vec<u8>,
        header_size: Option<u32>,
        cmdline: String,
        os_version: u32,
    }

    impl Modern {
        fn image(version: u32) -> Self {
            Self {
                version,
                kernel: b"kernel".to_vec(),
                ramdisk: b"ramdisk".to_vec(),
                signature: Vec::new(),
                header_size: None,
                cmdline: "console=ttyS0".to_owned(),
                os_version: 0x1111_2222,
            }
        }

        fn build(&self) -> Vec<u8> {
            let page = BOOT_V3_PAGE_SIZE;
            let mut image = vec![0u8; page];
            image[..8].copy_from_slice(BOOT_MAGIC);
            put_u32(&mut image, 8, self.kernel.len() as u32);
            put_u32(&mut image, 12, self.ramdisk.len() as u32);
            put_u32(&mut image, 16, self.os_version);
            put_u32(
                &mut image,
                20,
                self.header_size
                    .unwrap_or(if self.version == 3 { 1580 } else { 1584 }),
            );
            put_u32(&mut image, 40, self.version);
            put_str(&mut image, 44, &self.cmdline);
            if self.version >= 4 {
                put_u32(&mut image, 1580, self.signature.len() as u32);
            }
            append(&mut image, &self.kernel, page);
            append(&mut image, &self.ramdisk, page);
            append(&mut image, &self.signature, page);
            image
        }
    }

    struct Vendor {
        version: u32,
        page: usize,
        vendor_ramdisk: Vec<u8>,
        dtb: Vec<u8>,
        cmdline: String,
        fragments: Vec<(u32, String, Vec<u8>)>,
        bootconfig: Vec<u8>,
    }

    impl Vendor {
        fn image(version: u32) -> Self {
            Self {
                version,
                page: PAGE,
                vendor_ramdisk: b"vendor-ramdisk".to_vec(),
                dtb: b"dtb".to_vec(),
                cmdline: "androidboot.hardware=remu".to_owned(),
                fragments: Vec::new(),
                bootconfig: Vec::new(),
            }
        }

        fn build(&self) -> Vec<u8> {
            let page = self.page;
            let fixed = if self.version >= 4 { 2128 } else { 2112 };
            let mut image = vec![0u8; fixed];
            image[..8].copy_from_slice(VENDOR_BOOT_MAGIC);
            put_u32(&mut image, 8, self.version);
            put_u32(&mut image, 12, page as u32);
            put_u32(&mut image, 24, self.vendor_ramdisk.len() as u32);
            put_str(&mut image, 28, &self.cmdline);
            put_u32(&mut image, 2096, fixed as u32);
            put_u32(&mut image, 2100, self.dtb.len() as u32);
            if self.version >= 4 {
                let entry_size = VENDOR_RAMDISK_TABLE_ENTRY_V4_SIZE;
                put_u32(&mut image, 2112, (self.fragments.len() * entry_size) as u32);
                put_u32(&mut image, 2116, self.fragments.len() as u32);
                put_u32(&mut image, 2120, entry_size as u32);
                put_u32(&mut image, 2124, self.bootconfig.len() as u32);
            }
            pad_to(&mut image, page);
            append(&mut image, &self.vendor_ramdisk, page);
            append(&mut image, &self.dtb, page);
            if self.version >= 4 {
                let mut table = Vec::new();
                let mut offset = 0u32;
                for (ramdisk_type, name, data) in &self.fragments {
                    table.extend_from_slice(&(data.len() as u32).to_le_bytes());
                    table.extend_from_slice(&offset.to_le_bytes());
                    table.extend_from_slice(&ramdisk_type.to_le_bytes());
                    let mut name_field = [0u8; TABLE_ENTRY_NAME_SIZE];
                    name_field[..name.len()].copy_from_slice(name.as_bytes());
                    table.extend_from_slice(&name_field);
                    table.extend_from_slice(&[0u8; 64]);
                    offset += data.len() as u32;
                }
                append(&mut image, &table, page);
                append(&mut image, &self.bootconfig, page);
            }
            image
        }
    }

    #[test]
    fn boot_v0_parses_sections() {
        let mut image = Legacy::image(0);
        image.second = b"second".to_vec();
        image.extra_cmdline = "extra=1".to_owned();
        let bytes = image.build();

        let boot = BootImage::parse(&bytes).expect("v0 image must parse");
        assert_eq!(boot.header_version(), 0);
        assert_eq!(boot.page_size(), 2048);
        assert_eq!(boot.kernel(), &b"kernel"[..]);
        assert_eq!(boot.ramdisk(), &b"ramdisk"[..]);
        assert_eq!(boot.second(), &b"second"[..]);
        assert_eq!(boot.cmdline(), "console=ttyMSM0");
        assert_eq!(boot.extra_cmdline(), "extra=1");
        assert_eq!(boot.os_version(), 0x0abc_def0);
        assert!(boot.dtb().is_none());
        assert!(boot.recovery_dtbo().is_none());
        assert!(boot.signature().is_none());
    }

    #[test]
    fn boot_v1_parses_recovery_dtbo() {
        let mut image = Legacy::image(1);
        image.recovery = b"recovery-dtbo".to_vec();
        let bytes = image.build();

        let boot = BootImage::parse(&bytes).expect("v1 image must parse");
        assert_eq!(boot.header_version(), 1);
        assert_eq!(boot.recovery_dtbo(), Some(&b"recovery-dtbo"[..]));
        assert!(boot.dtb().is_none());
    }

    #[test]
    fn boot_v2_parses_dtb_after_recovery_dtbo() {
        let mut image = Legacy::image(2);
        image.recovery = b"recovery-dtbo".to_vec();
        image.dtb = b"device-tree".to_vec();
        let bytes = image.build();

        let boot = BootImage::parse(&bytes).expect("v2 image must parse");
        assert_eq!(boot.header_version(), 2);
        assert_eq!(boot.recovery_dtbo(), Some(&b"recovery-dtbo"[..]));
        assert_eq!(boot.dtb(), Some(&b"device-tree"[..]));
    }

    #[test]
    fn boot_v2_parses_dtb_without_recovery_dtbo() {
        let mut image = Legacy::image(2);
        image.dtb = b"device-tree".to_vec();
        let bytes = image.build();

        let boot = BootImage::parse(&bytes).expect("v2 image must parse");
        assert!(boot.recovery_dtbo().is_none());
        assert_eq!(boot.dtb(), Some(&b"device-tree"[..]));
    }

    #[test]
    fn boot_v0_page_size_4096() {
        let mut image = Legacy::image(0);
        image.page = 4096;
        let bytes = image.build();

        let boot = BootImage::parse(&bytes).expect("v0 image must parse");
        assert_eq!(boot.page_size(), 4096);
        assert_eq!(boot.kernel(), &b"kernel"[..]);
        assert_eq!(boot.ramdisk(), &b"ramdisk"[..]);
    }

    #[test]
    fn boot_zero_sized_sections_are_accepted() {
        let mut image = Legacy::image(0);
        image.kernel.clear();
        image.ramdisk.clear();
        let bytes = image.build();

        let boot = BootImage::parse(&bytes).expect("empty sections must parse");
        assert!(boot.kernel().is_empty());
        assert!(boot.ramdisk().is_empty());
        assert!(boot.second().is_empty());
    }

    #[test]
    fn boot_cmdline_stops_at_nul() {
        let mut image = Legacy::image(0);
        image.cmdline = "abc".to_owned();
        let bytes = image.build();

        let boot = BootImage::parse(&bytes).expect("image must parse");
        assert_eq!(boot.cmdline(), "abc");
    }

    #[test]
    fn boot_cmdline_without_nul_uses_whole_field() {
        let mut image = Legacy::image(0);
        image.cmdline = "a".repeat(LEGACY_CMDLINE_SIZE);
        let bytes = image.build();

        let boot = BootImage::parse(&bytes).expect("image must parse");
        assert_eq!(boot.cmdline().len(), LEGACY_CMDLINE_SIZE);
        assert!(boot.cmdline().bytes().all(|byte| byte == b'a'));
    }

    #[test]
    fn boot_cmdline_invalid_utf8_is_rejected() {
        let bytes = Legacy::image(0).build();
        let mut corrupted = bytes;
        corrupted[LEGACY_CMDLINE_OFFSET] = 0xff;

        let message = expect_error(BootImage::parse(&corrupted));
        assert!(message.contains("cmdline"), "{message}");
    }

    #[test]
    fn boot_bad_magic_is_rejected() {
        let mut bytes = Legacy::image(0).build();
        bytes[0] = b'X';

        let message = expect_error(BootImage::parse(&bytes));
        assert!(message.contains("bad magic"), "{message}");
    }

    #[test]
    fn boot_short_magic_is_rejected() {
        let message = expect_error(BootImage::parse(b"ANDROID"));
        assert!(message.contains("magic"), "{message}");
    }

    #[test]
    fn boot_truncated_header_is_rejected() {
        let mut bytes = b"ANDROID!".to_vec();
        bytes.resize(20, 0);

        let message = expect_error(BootImage::parse(&bytes));
        assert!(message.contains("header_version"), "{message}");
    }

    #[test]
    fn boot_truncated_header_page_is_rejected() {
        let mut bytes = Legacy::image(0).build();
        bytes.truncate(PAGE - 1);

        let message = expect_error(BootImage::parse(&bytes));
        assert!(message.contains("shorter than"), "{message}");
    }

    #[test]
    fn boot_page_size_zero_is_rejected() {
        let mut bytes = Legacy::image(0).build();
        put_u32(&mut bytes, 36, 0);

        let message = expect_error(BootImage::parse(&bytes));
        assert!(message.contains("page_size is zero"), "{message}");
    }

    #[test]
    fn boot_page_size_not_power_of_two_is_rejected() {
        let mut bytes = Legacy::image(0).build();
        put_u32(&mut bytes, 36, 3000);

        let message = expect_error(BootImage::parse(&bytes));
        assert!(message.contains("not a power of two"), "{message}");
    }

    #[test]
    fn boot_page_size_below_minimum_is_rejected() {
        let mut bytes = Legacy::image(0).build();
        put_u32(&mut bytes, 36, 256);

        let message = expect_error(BootImage::parse(&bytes));
        assert!(message.contains("minimum"), "{message}");
    }

    #[test]
    fn boot_page_size_too_small_for_header_is_rejected() {
        let mut bytes = Legacy::image(0).build();
        put_u32(&mut bytes, 36, 1024);

        let message = expect_error(BootImage::parse(&bytes));
        assert!(message.contains("smaller than"), "{message}");
    }

    #[test]
    fn boot_unsupported_header_version_is_rejected() {
        let mut bytes = Legacy::image(0).build();
        put_u32(&mut bytes, 40, 5);

        let message = expect_error(BootImage::parse(&bytes));
        assert!(
            message.contains("unsupported header version 5"),
            "{message}"
        );
    }

    #[test]
    fn boot_kernel_beyond_image_is_rejected() {
        let mut bytes = Legacy::image(0).build();
        put_u32(&mut bytes, 8, u32::MAX);

        let message = expect_error(BootImage::parse(&bytes));
        assert!(message.contains("kernel"), "{message}");
    }

    #[test]
    fn boot_ramdisk_beyond_image_is_rejected() {
        let mut bytes = Legacy::image(0).build();
        put_u32(&mut bytes, 16, u32::MAX);

        let message = expect_error(BootImage::parse(&bytes));
        assert!(message.contains("ramdisk"), "{message}");
    }

    #[test]
    fn boot_second_beyond_image_is_rejected() {
        let mut bytes = Legacy::image(0).build();
        put_u32(&mut bytes, 24, u32::MAX);

        let message = expect_error(BootImage::parse(&bytes));
        assert!(message.contains("second"), "{message}");
    }

    #[test]
    fn boot_recovery_dtbo_beyond_image_is_rejected() {
        let mut image = Legacy::image(1);
        image.recovery = b"recovery-dtbo".to_vec();
        let mut bytes = image.build();
        put_u32(&mut bytes, 1632, 100_000);

        let message = expect_error(BootImage::parse(&bytes));
        assert!(message.contains("recovery_dtbo"), "{message}");
    }

    #[test]
    fn boot_recovery_dtbo_offset_overflow_is_rejected() {
        let mut image = Legacy::image(1);
        image.recovery = b"recovery-dtbo".to_vec();
        let mut bytes = image.build();
        let unaligned_max = usize::MAX & !(PAGE - 1);
        put_u64(&mut bytes, 1636, unaligned_max as u64);
        put_u32(&mut bytes, 1632, 4096);

        let message = expect_error(BootImage::parse(&bytes));
        assert!(message.contains("recovery_dtbo"), "{message}");
    }

    #[test]
    fn boot_recovery_dtbo_unaligned_offset_is_rejected() {
        let mut image = Legacy::image(1);
        image.recovery = b"recovery-dtbo".to_vec();
        let mut bytes = image.build();
        let valid_offset = round_up(PAGE + 3 * PAGE, PAGE);
        put_u64(&mut bytes, 1636, (valid_offset + 1) as u64);

        let message = expect_error(BootImage::parse(&bytes));
        assert!(message.contains("aligned"), "{message}");
    }

    #[test]
    fn boot_dtb_beyond_image_is_rejected() {
        let mut image = Legacy::image(2);
        image.dtb = b"device-tree".to_vec();
        let mut bytes = image.build();
        put_u32(&mut bytes, 1648, u32::MAX);

        let message = expect_error(BootImage::parse(&bytes));
        assert!(message.contains("dtb"), "{message}");
    }

    #[test]
    fn boot_v3_parses() {
        let bytes = Modern::image(3).build();

        let boot = BootImage::parse(&bytes).expect("v3 image must parse");
        assert_eq!(boot.header_version(), 3);
        assert_eq!(boot.page_size(), 4096);
        assert_eq!(boot.kernel(), &b"kernel"[..]);
        assert_eq!(boot.ramdisk(), &b"ramdisk"[..]);
        assert_eq!(boot.cmdline(), "console=ttyS0");
        assert_eq!(boot.os_version(), 0x1111_2222);
        assert!(boot.second().is_empty());
        assert!(boot.dtb().is_none());
        assert!(boot.recovery_dtbo().is_none());
        assert!(boot.signature().is_none());
    }

    #[test]
    fn boot_v3_larger_header_size_is_accepted() {
        let mut image = Modern::image(3);
        image.header_size = Some(2000);
        let bytes = image.build();

        let boot = BootImage::parse(&bytes).expect("v3 image must parse");
        assert_eq!(boot.kernel(), &b"kernel"[..]);
    }

    #[test]
    fn boot_v4_parses_signature() {
        let mut image = Modern::image(4);
        image.signature = b"boot-signature".to_vec();
        let bytes = image.build();

        let boot = BootImage::parse(&bytes).expect("v4 image must parse");
        assert_eq!(boot.header_version(), 4);
        assert_eq!(boot.signature(), Some(&b"boot-signature"[..]));
    }

    #[test]
    fn boot_v4_zero_signature_is_none() {
        let bytes = Modern::image(4).build();

        let boot = BootImage::parse(&bytes).expect("v4 image must parse");
        assert!(boot.signature().is_none());
    }

    #[test]
    fn boot_v3_header_size_too_small_is_rejected() {
        let mut bytes = Modern::image(3).build();
        put_u32(&mut bytes, 20, 1579);

        let message = expect_error(BootImage::parse(&bytes));
        assert!(message.contains("header_size"), "{message}");
    }

    #[test]
    fn boot_v3_header_size_beyond_header_page_is_rejected() {
        let mut bytes = Modern::image(3).build();
        put_u32(&mut bytes, 20, 4097);

        let message = expect_error(BootImage::parse(&bytes));
        assert!(message.contains("header_size"), "{message}");
    }

    #[test]
    fn boot_v3_truncated_image_is_rejected() {
        let mut bytes = Modern::image(3).build();
        bytes.truncate(1000);

        let message = expect_error(BootImage::parse(&bytes));
        assert!(message.contains("header_size"), "{message}");
    }

    #[test]
    fn boot_v3_kernel_beyond_image_is_rejected() {
        let mut bytes = Modern::image(3).build();
        put_u32(&mut bytes, 8, u32::MAX);

        let message = expect_error(BootImage::parse(&bytes));
        assert!(message.contains("kernel"), "{message}");
    }

    #[test]
    fn boot_v4_signature_beyond_image_is_rejected() {
        let mut image = Modern::image(4);
        image.signature = b"boot-signature".to_vec();
        let mut bytes = image.build();
        put_u32(&mut bytes, 1580, u32::MAX);

        let message = expect_error(BootImage::parse(&bytes));
        assert!(message.contains("signature"), "{message}");
    }

    #[test]
    fn boot_parser_rejects_vendor_magic() {
        let bytes = Vendor::image(3).build();

        let message = expect_error(BootImage::parse(&bytes));
        assert!(message.contains("bad magic"), "{message}");
    }

    #[test]
    fn vendor_boot_v3_parses_with_two_page_header() {
        let bytes = Vendor::image(3).build();

        let vendor = VendorBootImage::parse(&bytes).expect("vendor_boot v3 must parse");
        assert_eq!(vendor.header_version(), 3);
        assert_eq!(vendor.page_size(), 2048);
        assert_eq!(vendor.vendor_ramdisk(), &b"vendor-ramdisk"[..]);
        assert_eq!(vendor.dtb(), Some(&b"dtb"[..]));
        assert_eq!(vendor.cmdline(), "androidboot.hardware=remu");
        assert!(vendor.bootconfig().is_none());
        assert_eq!(vendor.ramdisk_fragments().count(), 0);
    }

    #[test]
    fn vendor_boot_v3_page_4096() {
        let mut image = Vendor::image(3);
        image.page = 4096;
        let bytes = image.build();

        let vendor = VendorBootImage::parse(&bytes).expect("vendor_boot v3 must parse");
        assert_eq!(vendor.page_size(), 4096);
        assert_eq!(vendor.vendor_ramdisk(), &b"vendor-ramdisk"[..]);
        assert_eq!(vendor.dtb(), Some(&b"dtb"[..]));
    }

    #[test]
    fn vendor_boot_v4_parses_table_and_bootconfig() {
        let mut image = Vendor::image(4);
        image.fragments = vec![
            (1, "platform".to_owned(), b"fragment-0".to_vec()),
            (3, "dlkm".to_owned(), b"fragment-1".to_vec()),
        ];
        image.vendor_ramdisk = b"fragment-0fragment-1".to_vec();
        image.bootconfig = b"foo=bar\n".to_vec();
        let bytes = image.build();

        let vendor = VendorBootImage::parse(&bytes).expect("vendor_boot v4 must parse");
        assert_eq!(vendor.header_version(), 4);
        assert_eq!(vendor.vendor_ramdisk(), &b"fragment-0fragment-1"[..]);
        assert_eq!(vendor.bootconfig(), Some(&b"foo=bar\n"[..]));

        let fragments: Vec<_> = vendor.ramdisk_fragments().collect();
        assert_eq!(fragments.len(), 2);
        assert_eq!(fragments[0].ramdisk_type(), 1);
        assert_eq!(fragments[0].name(), "platform");
        assert_eq!(fragments[0].data(), &b"fragment-0"[..]);
        assert_eq!(fragments[1].ramdisk_type(), 3);
        assert_eq!(fragments[1].name(), "dlkm");
        assert_eq!(fragments[1].data(), &b"fragment-1"[..]);
    }

    #[test]
    fn vendor_boot_v4_empty_table() {
        let mut image = Vendor::image(4);
        image.bootconfig = b"cfg".to_vec();
        let bytes = image.build();

        let vendor = VendorBootImage::parse(&bytes).expect("vendor_boot v4 must parse");
        assert_eq!(vendor.ramdisk_fragments().count(), 0);
        assert_eq!(vendor.bootconfig(), Some(&b"cfg"[..]));
    }

    #[test]
    fn vendor_boot_bad_magic_is_rejected() {
        let mut bytes = Vendor::image(3).build();
        bytes[0] = b'X';

        let message = expect_error(VendorBootImage::parse(&bytes));
        assert!(message.contains("bad magic"), "{message}");
    }

    #[test]
    fn vendor_boot_unsupported_version_is_rejected() {
        let mut bytes = Vendor::image(3).build();
        put_u32(&mut bytes, 8, 2);

        let message = expect_error(VendorBootImage::parse(&bytes));
        assert!(
            message.contains("unsupported header version 2"),
            "{message}"
        );
    }

    #[test]
    fn vendor_boot_truncated_header_is_rejected() {
        let message = expect_error(VendorBootImage::parse(b"VNDRBOOT"));
        assert!(message.contains("header_version"), "{message}");
    }

    #[test]
    fn vendor_boot_header_size_too_small_is_rejected() {
        let mut bytes = Vendor::image(3).build();
        put_u32(&mut bytes, 2096, 2111);

        let message = expect_error(VendorBootImage::parse(&bytes));
        assert!(message.contains("header_size"), "{message}");
    }

    #[test]
    fn vendor_boot_dtb_beyond_image_is_rejected() {
        let mut bytes = Vendor::image(3).build();
        put_u32(&mut bytes, 2100, u32::MAX);

        let message = expect_error(VendorBootImage::parse(&bytes));
        assert!(message.contains("dtb"), "{message}");
    }

    #[test]
    fn vendor_boot_page_size_zero_is_rejected() {
        let mut bytes = Vendor::image(3).build();
        put_u32(&mut bytes, 12, 0);

        let message = expect_error(VendorBootImage::parse(&bytes));
        assert!(message.contains("page_size is zero"), "{message}");
    }

    #[test]
    fn vendor_boot_table_entry_beyond_ramdisk_is_rejected() {
        let mut image = Vendor::image(4);
        image.fragments = vec![(1, "platform".to_owned(), b"frag".to_vec())];
        image.vendor_ramdisk = b"frag".to_vec();
        let mut bytes = image.build();
        let table_offset = round_up(2128, PAGE) + round_up(4, PAGE) + round_up(3, PAGE);
        put_u32(&mut bytes, table_offset, 1000);

        let message = expect_error(VendorBootImage::parse(&bytes));
        assert!(message.contains("vendor ramdisk fragment"), "{message}");
    }

    #[test]
    fn vendor_boot_table_too_small_is_rejected() {
        let mut image = Vendor::image(4);
        image.fragments = vec![
            (1, "platform".to_owned(), b"fragment-0".to_vec()),
            (3, "dlkm".to_owned(), b"fragment-1".to_vec()),
        ];
        let mut bytes = image.build();
        put_u32(&mut bytes, 2112, 108);

        let message = expect_error(VendorBootImage::parse(&bytes));
        assert!(message.contains("vendor ramdisk table"), "{message}");
    }

    #[test]
    fn vendor_boot_table_entry_size_too_small_is_rejected() {
        let mut image = Vendor::image(4);
        image.fragments = vec![(1, "platform".to_owned(), b"frag".to_vec())];
        let mut bytes = image.build();
        put_u32(&mut bytes, 2120, 100);

        let message = expect_error(VendorBootImage::parse(&bytes));
        assert!(message.contains("entry size 100"), "{message}");
    }
}
