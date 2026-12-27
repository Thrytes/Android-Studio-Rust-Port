//! Linux/Android bootconfig parsing, validation, and initrd trailer handling.
//!
//! Follows `Documentation/admin-guide/bootconfig.rst` and `lib/bootconfig.c` in
//! Linux 6.12:
//!
//! * Trailer layout appended to the end of the initrd:
//!   `[data (4-byte aligned, NUL-terminated)][size: u32 LE][csum: u32 LE]["#BOOTCONFIG\n"]`.
//! * `size` is the byte length of `data` including NUL alignment padding
//!   (`0 < size <= 32 KiB`, `size % 4 == 0`).
//! * `csum` is the 32-bit wrapping byte sum over `data[0..size]`.
//! * Kernel activates bootconfig when the `bootconfig` parameter is present on
//!   the command line (unless `CONFIG_BOOT_CONFIG_FORCE=y`).
//!
//! All input is treated as untrusted: magic, alignment, size bounds, checksum,
//! UTF-8, key syntax, duplicate keys, and cmdline conflicts are validated.

use std::collections::BTreeMap;

use remu_core::error::{Error, Result};

use crate::android::VendorBootImage;

/// 12-byte magic terminating a Linux bootconfig trailer.
pub const BOOTCONFIG_MAGIC: &[u8; 12] = b"#BOOTCONFIG\n";
/// Total size of the trailer fields (`size` + `csum` + `magic`).
pub const BOOTCONFIG_TRAILER_LEN: usize = 4 + 4 + BOOTCONFIG_MAGIC.len();
/// Required alignment of the bootconfig payload size (bytes).
pub const BOOTCONFIG_ALIGN: usize = 4;
/// Maximum bootconfig data size enforced by Linux (`XBC_DATA_MAX`).
pub const MAX_BOOTCONFIG_SIZE: usize = 32 * 1024;
/// Kernel command-line token enabling bootconfig loading.
pub const BOOTCONFIG_CMDLINE_FLAG: &str = "bootconfig";

/// Validated set of key-value bootconfig parameters.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BootConfig {
    entries: BTreeMap<String, String>,
}

impl BootConfig {
    /// Creates an empty bootconfig set.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns `true` when there are no entries.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Number of key-value entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns the value for `key`, if present.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries.get(key).map(String::as_str)
    }

    /// Iterates over `(key, value)` pairs in sorted order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.entries
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
    }

    /// Inserts a validated `key = value` entry, rejecting duplicates/conflicts.
    pub fn insert(&mut self, key: impl Into<String>, value: impl Into<String>) -> Result<()> {
        let key = key.into();
        let value = value.into();
        validate_key(&key)?;
        validate_value(&key, &value)?;
        if let Some(existing) = self.entries.get(&key) {
            return Err(Error::invalid_config(format!(
                "duplicate bootconfig key `{key}` (existing `{existing}`, new `{value}`)"
            )));
        }
        self.entries.insert(key, value);
        self.check_encoded_size()?;
        Ok(())
    }

    /// Parses bootconfig text (`key = value` lines; comments with `#`).
    ///
    /// Accepts both bare values and double-quoted strings with `\"`/`\\`
    /// escapes. Rejects invalid keys, embedded NULs, duplicate keys, and data
    /// exceeding [`MAX_BOOTCONFIG_SIZE`].
    pub fn parse(text: &str) -> Result<Self> {
        if text.len() > MAX_BOOTCONFIG_SIZE {
            return Err(Error::invalid_config(format!(
                "bootconfig is {} bytes, exceeds limit {MAX_BOOTCONFIG_SIZE}",
                text.len()
            )));
        }
        if text.contains('\0') {
            return Err(Error::invalid_config(
                "bootconfig text contains an embedded NUL byte",
            ));
        }
        let mut config = Self::new();
        for (line_no, raw_line) in text.lines().enumerate() {
            let line = strip_comment(raw_line).trim();
            if line.is_empty() {
                continue;
            }
            let (key, raw_value) = line.split_once('=').ok_or_else(|| {
                Error::invalid_config(format!(
                    "bootconfig line {}: expected `key = value`, got `{line}`",
                    line_no + 1
                ))
            })?;
            let key = key.trim();
            let value = parse_value(raw_value.trim(), line_no + 1)?;
            config.insert(key, value)?;
        }
        Ok(config)
    }

    /// Extracts and validates the bootconfig section from a parsed
    /// `vendor_boot` v4 image.
    ///
    /// Reuses [`VendorBootImage::bootconfig`]; returns `Ok(None)` when the
    /// image has no bootconfig section (v3 or empty v4).
    pub fn from_vendor_boot(image: &VendorBootImage<'_>) -> Result<Option<Self>> {
        let Some(raw) = image.bootconfig() else {
            return Ok(None);
        };
        let text = core::str::from_utf8(raw).map_err(|_| {
            Error::invalid_config("vendor_boot bootconfig section is not valid UTF-8")
        })?;
        // Android vendor_boot may NUL-pad the tail of its bootconfig section.
        let trimmed = text.trim_end_matches('\0');
        Ok(Some(Self::parse(trimmed)?))
    }

    /// Rejects conflicts or duplicates between `androidboot.*` entries in this
    /// bootconfig and `androidboot.*` parameters on the kernel command line.
    pub fn check_cmdline_conflicts(&self, cmdline: &str) -> Result<()> {
        for token in cmdline.split_whitespace() {
            if let Some((key, value)) = token.split_once('=') {
                if let Some(bc_value) = self.entries.get(key) {
                    if bc_value != value {
                        return Err(Error::invalid_config(format!(
                            "conflicting boot property `{key}`: bootconfig=`{bc_value}`, cmdline=`{value}`"
                        )));
                    }
                    return Err(Error::invalid_config(format!(
                        "duplicate boot property `{key}` in both bootconfig and cmdline"
                    )));
                }
            }
        }
        Ok(())
    }

    /// Serializes entries in canonical `key = "value"\n` bootconfig syntax.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        for (key, value) in &self.entries {
            out.push_str(key);
            out.push_str(" = \"");
            for ch in value.chars() {
                match ch {
                    '\\' => out.push_str("\\\\"),
                    '"' => out.push_str("\\\""),
                    other => out.push(other),
                }
            }
            out.push_str("\"\n");
        }
        out
    }

    /// Encodes the padded bootconfig payload plus its 20-byte Linux trailer.
    pub fn encode_trailer(&self) -> Result<Vec<u8>> {
        if self.entries.is_empty() {
            return Err(Error::invalid_config("bootconfig is empty"));
        }
        let text = self.to_text();
        let raw_len = text.len();
        // Match Linux tools/bootconfig: NUL-terminate and align up to 4 bytes.
        let padded_len = (raw_len + 1)
            .checked_next_multiple_of(BOOTCONFIG_ALIGN)
            .ok_or_else(|| Error::invalid_config("bootconfig padded size overflow"))?;
        if padded_len == 0 || padded_len > MAX_BOOTCONFIG_SIZE {
            return Err(Error::invalid_config(format!(
                "encoded bootconfig size {padded_len} exceeds limit {MAX_BOOTCONFIG_SIZE}"
            )));
        }
        let mut out = Vec::with_capacity(padded_len + BOOTCONFIG_TRAILER_LEN);
        out.extend_from_slice(text.as_bytes());
        out.resize(padded_len, 0);
        let csum = checksum(&out[..padded_len]);
        out.extend_from_slice(&(padded_len as u32).to_le_bytes());
        out.extend_from_slice(&csum.to_le_bytes());
        out.extend_from_slice(BOOTCONFIG_MAGIC);
        Ok(out)
    }

    /// Encodes the bootconfig trailer for `initrd` without copying the initrd.
    ///
    /// Rejects initrds that already carry a bootconfig trailer to prevent
    /// accidental double-wrapping. Boot paths that write the initrd directly
    /// into guest memory can write `initrd` and this trailer as two adjacent
    /// regions instead of allocating a second full-size initrd image.
    pub fn encode_initrd_trailer(&self, initrd: &[u8]) -> Result<Vec<u8>> {
        if initrd.len() >= BOOTCONFIG_MAGIC.len()
            && initrd[initrd.len() - BOOTCONFIG_MAGIC.len()..] == *BOOTCONFIG_MAGIC
        {
            return Err(Error::invalid_config(
                "initrd already ends with a bootconfig trailer",
            ));
        }
        self.encode_trailer()
    }

    /// Returns a new initrd image with this bootconfig and trailer appended.
    ///
    /// Rejects initrds that already carry a bootconfig trailer to prevent
    /// accidental double-wrapping.
    pub fn append_to_initrd(&self, initrd: &[u8]) -> Result<Vec<u8>> {
        let trailer = self.encode_initrd_trailer(initrd)?;
        let mut out = Vec::with_capacity(initrd.len() + trailer.len());
        out.extend_from_slice(initrd);
        out.extend_from_slice(&trailer);
        Ok(out)
    }

    fn check_encoded_size(&self) -> Result<()> {
        let len = self.to_text().len();
        let padded = (len + 1)
            .checked_next_multiple_of(BOOTCONFIG_ALIGN)
            .ok_or_else(|| Error::invalid_config("bootconfig size overflow"))?;
        if padded > MAX_BOOTCONFIG_SIZE {
            return Err(Error::invalid_config(format!(
                "bootconfig encoded size {padded} exceeds limit {MAX_BOOTCONFIG_SIZE}"
            )));
        }
        Ok(())
    }
}

/// Validates and strips a Linux bootconfig trailer from an initrd buffer.
///
/// Returns `(stripped_initrd, Some(config))` when a valid trailer is present,
/// `(initrd, None)` when no `#BOOTCONFIG\n` magic is present, or an error when
/// the magic is present but the trailer or payload is malformed.
pub fn strip_from_initrd(bytes: &[u8]) -> Result<(&[u8], Option<BootConfig>)> {
    if bytes.len() < BOOTCONFIG_MAGIC.len() {
        return Ok((bytes, None));
    }
    if bytes[bytes.len() - BOOTCONFIG_MAGIC.len()..] != *BOOTCONFIG_MAGIC {
        return Ok((bytes, None));
    }
    if bytes.len() < BOOTCONFIG_TRAILER_LEN {
        return Err(Error::invalid_config("bootconfig trailer is truncated"));
    }
    let trailer_start = bytes.len() - BOOTCONFIG_TRAILER_LEN;
    let size = u32::from_le_bytes([
        bytes[trailer_start],
        bytes[trailer_start + 1],
        bytes[trailer_start + 2],
        bytes[trailer_start + 3],
    ]) as usize;
    let expected_csum = u32::from_le_bytes([
        bytes[trailer_start + 4],
        bytes[trailer_start + 5],
        bytes[trailer_start + 6],
        bytes[trailer_start + 7],
    ]);
    if size == 0 || size > MAX_BOOTCONFIG_SIZE {
        return Err(Error::invalid_config(format!(
            "bootconfig size {size} is out of bounds (1..={MAX_BOOTCONFIG_SIZE})"
        )));
    }
    if !size.is_multiple_of(BOOTCONFIG_ALIGN) {
        return Err(Error::invalid_config(format!(
            "bootconfig size {size} is not {BOOTCONFIG_ALIGN}-byte aligned"
        )));
    }
    let total_trailer = size
        .checked_add(BOOTCONFIG_TRAILER_LEN)
        .ok_or_else(|| Error::invalid_config("bootconfig trailer size overflow"))?;
    if total_trailer > bytes.len() {
        return Err(Error::invalid_config(format!(
            "bootconfig declares {total_trailer} bytes, initrd has {}",
            bytes.len()
        )));
    }
    let data_start = bytes.len() - total_trailer;
    let payload = &bytes[data_start..trailer_start];
    let actual_csum = checksum(payload);
    if actual_csum != expected_csum {
        return Err(Error::invalid_config(format!(
            "bootconfig checksum mismatch: expected {expected_csum:#010x}, got {actual_csum:#010x}"
        )));
    }
    if payload.last() != Some(&0) {
        return Err(Error::invalid_config(
            "bootconfig payload is not NUL-terminated",
        ));
    }
    let text = core::str::from_utf8(payload.split(|&b| b == 0).next().unwrap_or(&[]))
        .map_err(|_| Error::invalid_config("bootconfig payload is not valid UTF-8"))?;
    let trailing = &payload[text.len()..];
    if trailing.iter().any(|&b| b != 0) {
        return Err(Error::invalid_config(
            "bootconfig payload contains non-zero bytes after NUL terminator",
        ));
    }
    let config = BootConfig::parse(text)?;
    Ok((&bytes[..data_start], Some(config)))
}

/// Ensures the kernel command line contains the standalone `bootconfig` flag.
pub fn ensure_cmdline_flag(cmdline: &str) -> String {
    if cmdline
        .split_whitespace()
        .any(|token| token == BOOTCONFIG_CMDLINE_FLAG)
    {
        cmdline.to_owned()
    } else if cmdline.is_empty() {
        BOOTCONFIG_CMDLINE_FLAG.to_owned()
    } else {
        format!("{cmdline} {BOOTCONFIG_CMDLINE_FLAG}")
    }
}

/// Computes the 32-bit wrapping byte-sum checksum used by Linux bootconfig.
pub fn checksum(bytes: &[u8]) -> u32 {
    bytes
        .iter()
        .fold(0u32, |acc, &byte| acc.wrapping_add(u32::from(byte)))
}

fn validate_key(key: &str) -> Result<()> {
    if key.is_empty() {
        return Err(Error::invalid_config("bootconfig key must not be empty"));
    }
    if key.starts_with('.') || key.ends_with('.') || key.contains("..") {
        return Err(Error::invalid_config(format!(
            "bootconfig key `{key}` has invalid dot placement"
        )));
    }
    if !key
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return Err(Error::invalid_config(format!(
            "bootconfig key `{key}` contains invalid characters"
        )));
    }
    Ok(())
}

fn validate_value(key: &str, value: &str) -> Result<()> {
    if value.contains('\0') || value.contains('\n') || value.contains('\r') {
        return Err(Error::invalid_config(format!(
            "bootconfig value for `{key}` contains a control character"
        )));
    }
    Ok(())
}

fn strip_comment(line: &str) -> &str {
    let mut in_quotes = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_quotes => escaped = true,
            '"' => in_quotes = !in_quotes,
            '#' if !in_quotes => return &line[..idx],
            _ => {}
        }
    }
    line
}

fn parse_value(raw: &str, line_no: usize) -> Result<String> {
    if let Some(rest) = raw.strip_prefix('"') {
        let mut out = String::new();
        let mut escaped = false;
        let mut closed = false;
        for ch in rest.chars() {
            if escaped {
                match ch {
                    '\\' => out.push('\\'),
                    '"' => out.push('"'),
                    other => {
                        return Err(Error::invalid_config(format!(
                            "bootconfig line {line_no}: unsupported escape `\\{other}`"
                        )));
                    }
                }
                escaped = false;
                continue;
            }
            match ch {
                '\\' => escaped = true,
                '"' => {
                    closed = true;
                    break;
                }
                other => out.push(other),
            }
        }
        if !closed {
            return Err(Error::invalid_config(format!(
                "bootconfig line {line_no}: unterminated quoted string"
            )));
        }
        // Reject trailing junk after the closing quote.
        let expected = format!("\"{}\"", out.replace('\\', "\\\\").replace('"', "\\\""));
        if raw != expected {
            return Err(Error::invalid_config(format!(
                "bootconfig line {line_no}: unexpected trailing characters after quoted value"
            )));
        }
        Ok(out)
    } else if raw.contains('"') {
        Err(Error::invalid_config(format!(
            "bootconfig line {line_no}: unexpected quote in bare value `{raw}`"
        )))
    } else {
        Ok(raw.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_append_and_strip_initrd() {
        let initrd = b"070701fake-cpio-payload";
        let mut config = BootConfig::new();
        config.insert("androidboot.hardware", "cuttlefish").unwrap();
        config.insert("androidboot.hardware.egl", "angle").unwrap();
        config
            .insert("androidboot.note", "value with \"quotes\" and \\slash")
            .unwrap();

        let wrapped = config.append_to_initrd(initrd).unwrap();
        assert!(wrapped.ends_with(BOOTCONFIG_MAGIC));
        let trailer_start = wrapped.len() - BOOTCONFIG_TRAILER_LEN;
        let size = u32::from_le_bytes(
            wrapped[trailer_start..trailer_start + 4]
                .try_into()
                .unwrap(),
        ) as usize;
        assert_eq!(size % BOOTCONFIG_ALIGN, 0);
        assert!(size > 0 && size <= MAX_BOOTCONFIG_SIZE);

        let (stripped, parsed) = strip_from_initrd(&wrapped).unwrap();
        assert_eq!(stripped, initrd);
        assert_eq!(parsed.unwrap(), config);
    }

    #[test]
    fn encoded_trailer_equals_appended_suffix() {
        let initrd = b"070701fake-cpio-payload";
        let mut config = BootConfig::new();
        config.insert("androidboot.hardware", "cuttlefish").unwrap();
        config.insert("androidboot.note", "two words").unwrap();

        let appended = config.append_to_initrd(initrd).unwrap();
        let trailer = config.encode_initrd_trailer(initrd).unwrap();
        assert_eq!(&appended[initrd.len()..], &trailer[..]);
        assert!(config.encode_initrd_trailer(&appended).is_err());
    }

    #[test]
    fn rejects_duplicate_and_conflicting_properties() {
        let mut config = BootConfig::new();
        config.insert("androidboot.hardware", "ranchu").unwrap();
        assert!(config.insert("androidboot.hardware", "cuttlefish").is_err());
        assert!(BootConfig::parse("a.b = 1\na.b = 2\n").is_err());
        assert!(config
            .check_cmdline_conflicts("console=ttyS0 androidboot.hardware=cuttlefish")
            .is_err());
        assert!(config
            .check_cmdline_conflicts("console=ttyS0 androidboot.hardware=ranchu")
            .is_err());
        assert!(config
            .check_cmdline_conflicts("console=ttyS0 androidboot.serialno=1234")
            .is_ok());
    }

    #[test]
    fn rejects_malformed_trailers_and_boundaries() {
        // Plain initrd without magic passes through untouched.
        assert_eq!(strip_from_initrd(b"plain").unwrap(), (&b"plain"[..], None));

        // Truncated magic-only buffer.
        assert!(strip_from_initrd(BOOTCONFIG_MAGIC).is_err());

        // Bad checksum.
        let mut config = BootConfig::new();
        config.insert("k", "v").unwrap();
        let mut bad_csum = config.append_to_initrd(b"rd").unwrap();
        let csum_idx = bad_csum.len() - BOOTCONFIG_MAGIC.len() - 4;
        bad_csum[csum_idx] ^= 1;
        assert!(strip_from_initrd(&bad_csum).is_err());

        // Unaligned size.
        let mut unaligned = Vec::new();
        let payload = b"k=v\n\0";
        unaligned.extend_from_slice(payload);
        unaligned.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        unaligned.extend_from_slice(&checksum(payload).to_le_bytes());
        unaligned.extend_from_slice(BOOTCONFIG_MAGIC);
        assert!(strip_from_initrd(&unaligned).is_err());

        // Zero size.
        let mut zero_size = Vec::new();
        zero_size.extend_from_slice(&0u32.to_le_bytes());
        zero_size.extend_from_slice(&0u32.to_le_bytes());
        zero_size.extend_from_slice(BOOTCONFIG_MAGIC);
        assert!(strip_from_initrd(&zero_size).is_err());

        // Size larger than buffer.
        let mut huge = Vec::new();
        huge.extend_from_slice(&128u32.to_le_bytes());
        huge.extend_from_slice(&0u32.to_le_bytes());
        huge.extend_from_slice(BOOTCONFIG_MAGIC);
        assert!(strip_from_initrd(&huge).is_err());

        // Double-append is refused.
        let once = config.append_to_initrd(b"rd").unwrap();
        assert!(config.append_to_initrd(&once).is_err());

        // Missing NUL terminator.
        let payload = b"k=v\n";
        let mut no_nul = Vec::new();
        no_nul.extend_from_slice(payload);
        no_nul.extend_from_slice(&4u32.to_le_bytes());
        no_nul.extend_from_slice(&checksum(payload).to_le_bytes());
        no_nul.extend_from_slice(BOOTCONFIG_MAGIC);
        assert!(strip_from_initrd(&no_nul).is_err());

        // Oversized config (> MAX_BOOTCONFIG_SIZE).
        let big_val = "x".repeat(MAX_BOOTCONFIG_SIZE);
        let mut big = BootConfig::new();
        assert!(big.insert("androidboot.big", big_val).is_err());
        assert!(BootConfig::parse(&"a".repeat(MAX_BOOTCONFIG_SIZE + 1)).is_err());
    }

    #[test]
    fn parses_comments_bare_and_quoted_values() {
        let parsed = BootConfig::parse(
            "# leading comment\n\
             androidboot.hardware = cuttlefish # inline comment\n\
             androidboot.label = \"a # b\"\n\
             androidboot.bare = 196609\n",
        )
        .unwrap();
        assert_eq!(parsed.get("androidboot.hardware"), Some("cuttlefish"));
        assert_eq!(parsed.get("androidboot.label"), Some("a # b"));
        assert_eq!(parsed.get("androidboot.bare"), Some("196609"));
        assert!(BootConfig::parse("bad..key = 1").is_err());
        assert!(BootConfig::parse(".leading = 1").is_err());
        assert!(BootConfig::parse("bad key = 1").is_err());
        assert!(BootConfig::parse("k = \"unterminated").is_err());
        assert!(BootConfig::parse("k = \"ok\" junk").is_err());
    }

    #[test]
    fn extracts_bootconfig_from_vendor_boot_v4() {
        // Minimal valid vendor_boot v4 image with a bootconfig section.
        let page = 4096usize;
        let bc_text = b"androidboot.hardware = remu\nandroidboot.egl = angle\n\0";
        let mut img = vec![0u8; page * 2];
        img[0..8].copy_from_slice(b"VNDRBOOT");
        img[8..12].copy_from_slice(&4u32.to_le_bytes()); // version 4
        img[12..16].copy_from_slice(&(page as u32).to_le_bytes()); // page_size
        img[2096..2100].copy_from_slice(&2128u32.to_le_bytes()); // header_size
        img[2124..2128].copy_from_slice(&(bc_text.len() as u32).to_le_bytes()); // bootconfig_size
        img[page..page + bc_text.len()].copy_from_slice(bc_text);

        let vendor = VendorBootImage::parse(&img).unwrap();
        let bc = BootConfig::from_vendor_boot(&vendor).unwrap().unwrap();
        assert_eq!(bc.get("androidboot.hardware"), Some("remu"));
        assert_eq!(bc.get("androidboot.egl"), Some("angle"));
    }

    #[test]
    fn cmdline_flag_helper_is_idempotent() {
        assert_eq!(ensure_cmdline_flag(""), "bootconfig");
        assert_eq!(
            ensure_cmdline_flag("console=ttyS0"),
            "console=ttyS0 bootconfig"
        );
        assert_eq!(
            ensure_cmdline_flag("console=ttyS0 bootconfig"),
            "console=ttyS0 bootconfig"
        );
    }
}
