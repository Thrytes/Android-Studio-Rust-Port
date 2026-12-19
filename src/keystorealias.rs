//! Signing-alias listing for the signing wizard (catalog RS-331).
//!
//! "Select signing alias" lists the aliases inside the keystore the user
//! picked, before any password is typed. A Java keystore is a binary file, so
//! this module reads its entry table directly and returns one
//! [`KeyStoreEntry`] per alias. It also parses `keytool -list` text for the
//! cases where only console output is available (for example a PKCS12 store,
//! whose DER envelope this module deliberately does not decode).
//!
//! # JKS / JCEKS layout
//!
//! Every integer is big-endian:
//!
//! ```text
//! u32    magic        0xFEEDFEED
//! u32    version      1 = JKS, 2 = JCEKS
//! u32    entry count
//! entry* entries
//! u8[20] SHA-1 digest of (password as UTF-16BE, "Mighty Aphrodite", bytes so far)
//! ```
//!
//! Each entry starts with:
//!
//! ```text
//! u32    tag        1 = private key, 2 = trusted certificate
//! u16    alias byte length, then that many bytes of modified UTF-8
//! u64    creation time, milliseconds since the Unix epoch
//! ```
//!
//! A private-key entry then stores `u32 key length` plus the encrypted key, a
//! `u32 chain length` and that many certificates (`u16 type length` plus the
//! type, `u32 certificate length` plus the bytes). A trusted-certificate entry
//! stores one certificate in the same shape. JCEKS secret-key entries (tag 3)
//! are not understood and are reported as [`KeyStoreError::UnknownEntryTag`].
//!
//! The trailing digest is not checked: listing aliases needs no password, and
//! `std` has no SHA-1. Declared lengths are only ever used to slice the input,
//! never to allocate, so a corrupt or hostile file cannot exhaust memory, and
//! every read is bounds checked: malformed input returns an error and never
//! panics.
//!
//! # Modified UTF-8
//!
//! Java's `DataInput.readUTF` differs from UTF-8 in two ways: NUL is written
//! as `C0 80`, and characters outside the BMP are written as two encoded
//! UTF-16 surrogates. [`parse_keystore`] decodes both. Invalid bytes become
//! U+FFFD instead of failing, because an alias is display text, not a
//! security decision.
//!
//! Everything is std only and free of crate references: this file is also
//! verified standalone as its own crate root.

use std::fmt;

/// Magic number at the start of a JKS or JCEKS file.
pub const JKS_MAGIC: u32 = 0xFEED_FEED;

/// Upper bound on the declared entry count.
///
/// A real keystore holds a handful of entries. The cap keeps a corrupt count
/// from reserving memory for millions of entries before the first read fails.
const MAX_ENTRIES: u32 = 100_000;

/// Which Java keystore format the file declares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoreFormat {
    /// Version 1, the classic `JKS` format Android signing configs use.
    Jks,
    /// Version 2, `JCEKS` (the "Java Cryptography Extension" key store).
    Jceks,
}

impl StoreFormat {
    /// The name `keytool` prints for this format.
    pub fn name(self) -> &'static str {
        match self {
            StoreFormat::Jks => "JKS",
            StoreFormat::Jceks => "JCEKS",
        }
    }
}

/// What one alias in the keystore holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    /// A private key with its certificate chain, the kind used to sign.
    PrivateKey,
    /// A single trusted certificate, with no private key.
    TrustedCertificate,
}

impl EntryKind {
    /// The entry name as `keytool -list` prints it.
    pub fn keytool_name(self) -> &'static str {
        match self {
            EntryKind::PrivateKey => "PrivateKeyEntry",
            EntryKind::TrustedCertificate => "trustedCertEntry",
        }
    }
}

/// One alias found in a keystore, without its key material.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyStoreEntry {
    /// Alias as stored, decoded from modified UTF-8.
    pub alias: String,
    /// Private key or trusted certificate.
    pub kind: EntryKind,
    /// Creation time, milliseconds since the Unix epoch.
    pub timestamp_ms: i64,
    /// Certificates in the chain (one for a trusted certificate).
    pub chain_len: usize,
}

impl KeyStoreEntry {
    /// One-line description for the alias picker.
    pub fn label(&self) -> String {
        format!(
            "{} - {}, {} certificate(s), {}",
            self.alias,
            self.kind.keytool_name(),
            self.chain_len,
            format_utc_timestamp(self.timestamp_ms)
        )
    }
}

/// Every alias of one keystore, in file order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AliasListing {
    /// Format declared by the file header.
    pub format: StoreFormat,
    /// One entry per alias.
    pub entries: Vec<KeyStoreEntry>,
}

impl AliasListing {
    /// The aliases alone, in file order.
    pub fn aliases(&self) -> Vec<&str> {
        self.entries.iter().map(|entry| entry.alias.as_str()).collect()
    }

    /// Look one alias up by exact name.
    pub fn find(&self, alias: &str) -> Option<&KeyStoreEntry> {
        self.entries.iter().find(|entry| entry.alias == alias)
    }

    /// Aliases that can sign an APK (private-key entries only).
    pub fn private_key_aliases(&self) -> Vec<&str> {
        self.entries
            .iter()
            .filter(|entry| entry.kind == EntryKind::PrivateKey)
            .map(|entry| entry.alias.as_str())
            .collect()
    }

    /// Short description of the store for a status line.
    pub fn summary(&self) -> String {
        let private = self
            .entries
            .iter()
            .filter(|entry| entry.kind == EntryKind::PrivateKey)
            .count();
        format!(
            "{} keystore: {} entries ({} private key, {} trusted certificate)",
            self.format.name(),
            self.entries.len(),
            private,
            self.entries.len() - private
        )
    }
}

/// Why a keystore could not be listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyStoreError {
    /// The file is zero bytes long.
    Empty,
    /// The first four bytes are not [`JKS_MAGIC`].
    BadMagic(u32),
    /// Neither JKS (1) nor JCEKS (2).
    UnsupportedVersion(u32),
    /// The declared entry count is implausible.
    TooManyEntries(u32),
    /// An entry tag other than 1 (private key) or 2 (trusted certificate).
    UnknownEntryTag(u32),
    /// A read ran past the end of the file at this byte offset.
    Truncated { offset: usize },
}

impl fmt::Display for KeyStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeyStoreError::Empty => write!(f, "empty keystore file"),
            KeyStoreError::BadMagic(found) => write!(
                f,
                "not a Java keystore: magic 0x{found:08X}, expected 0x{JKS_MAGIC:08X}"
            ),
            KeyStoreError::UnsupportedVersion(version) => write!(
                f,
                "unsupported keystore version {version} (expected 1 for JKS or 2 for JCEKS)"
            ),
            KeyStoreError::TooManyEntries(count) => {
                write!(f, "implausible keystore entry count {count}")
            }
            KeyStoreError::UnknownEntryTag(tag) => write!(
                f,
                "unknown keystore entry tag {tag} (only private key and trusted certificate entries are supported)"
            ),
            KeyStoreError::Truncated { offset } => {
                write!(f, "truncated keystore at byte {offset}")
            }
        }
    }
}

impl std::error::Error for KeyStoreError {}

/// One alias from `keytool -list` output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyToolAlias {
    /// Alias as printed, commas included.
    pub alias: String,
    /// Private key or trusted certificate.
    pub kind: EntryKind,
}

/// Does this look like a JKS/JCEKS file (magic only, no full validation)?
pub fn is_keystore(bytes: &[u8]) -> bool {
    bytes.starts_with(&JKS_MAGIC.to_be_bytes())
}

/// Read the alias table of a JKS or JCEKS keystore.
///
/// The trailing integrity digest is not verified, so a file whose digest does
/// not match the password still lists its aliases. Key and certificate bodies
/// are skipped by their declared length, which is always checked against the
/// remaining input first.
pub fn parse_keystore(bytes: &[u8]) -> Result<AliasListing, KeyStoreError> {
    if bytes.is_empty() {
        return Err(KeyStoreError::Empty);
    }
    let mut reader = Reader::new(bytes);
    let magic = reader.u32()?;
    if magic != JKS_MAGIC {
        return Err(KeyStoreError::BadMagic(magic));
    }
    let version = reader.u32()?;
    let format = match version {
        1 => StoreFormat::Jks,
        2 => StoreFormat::Jceks,
        other => return Err(KeyStoreError::UnsupportedVersion(other)),
    };
    let count = reader.u32()?;
    if count > MAX_ENTRIES {
        return Err(KeyStoreError::TooManyEntries(count));
    }
    let mut entries = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let tag = reader.u32()?;
        let alias = reader.utf()?;
        let timestamp_ms = reader.u64()? as i64;
        match tag {
            1 => {
                // Encrypted private key: length-prefixed and opaque.
                reader.blob_u32()?;
                let chain = reader.u32()?;
                // Each certificate needs at least a 2-byte type length and a
                // 4-byte body length. Rejecting an impossible chain up front
                // turns a corrupt count into an error instead of a long loop.
                if chain as usize > reader.remaining() / 6 {
                    return Err(KeyStoreError::Truncated {
                        offset: reader.pos,
                    });
                }
                for _ in 0..chain {
                    reader.utf_bytes()?;
                    reader.blob_u32()?;
                }
                entries.push(KeyStoreEntry {
                    alias,
                    kind: EntryKind::PrivateKey,
                    timestamp_ms,
                    chain_len: chain as usize,
                });
            }
            2 => {
                reader.utf_bytes()?;
                reader.blob_u32()?;
                entries.push(KeyStoreEntry {
                    alias,
                    kind: EntryKind::TrustedCertificate,
                    timestamp_ms,
                    chain_len: 1,
                });
            }
            other => return Err(KeyStoreError::UnknownEntryTag(other)),
        }
    }
    Ok(AliasListing { format, entries })
}

/// Read aliases from `keytool -list` output.
///
/// Entry lines look like `alias, Dec 15, 2026, PrivateKeyEntry,` and are the
/// only lines kept. The parser splits from the right, so an alias containing
/// commas still comes out whole. Header, fingerprint and warning lines
/// (including the JKS "proprietary format" warning) are ignored.
pub fn parse_keytool_list(text: &str) -> Vec<KeyToolAlias> {
    let mut aliases = Vec::new();
    for line in text.lines() {
        let Some(body) = line.trim_end().strip_suffix(',') else {
            continue;
        };
        let Some((rest, kind_text)) = body.rsplit_once(", ") else {
            continue;
        };
        let kind = match kind_text.trim() {
            "PrivateKeyEntry" => EntryKind::PrivateKey,
            "trustedCertEntry" | "TrustedCertEntry" => EntryKind::TrustedCertificate,
            _ => continue,
        };
        // The date is "Mon dd, yyyy"; drop the year, then the month and day.
        let Some((rest, year)) = rest.rsplit_once(", ") else {
            continue;
        };
        if year.len() != 4 || !year.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Some((alias, _month_day)) = rest.rsplit_once(", ") else {
            continue;
        };
        let alias = alias.trim();
        if alias.is_empty() {
            continue;
        }
        aliases.push(KeyToolAlias {
            alias: alias.to_string(),
            kind,
        });
    }
    aliases
}

/// Format Unix milliseconds as `YYYY-MM-DD HH:MM:SS.mmm UTC`.
///
/// Pure civil-calendar arithmetic: no locale, no time zone database. Negative
/// values (before 1970) are handled with floor division.
pub fn format_utc_timestamp(ms: i64) -> String {
    let seconds = ms.div_euclid(1000);
    let millis = ms.rem_euclid(1000);
    let days = seconds.div_euclid(86_400);
    let second_of_day = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let hour = second_of_day / 3_600;
    let minute = (second_of_day % 3_600) / 60;
    let second = second_of_day % 60;
    format!(
        "{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}.{millis:03} UTC"
    )
}

/// Days since 1970-01-01 to a civil `(year, month, day)`.
///
/// Howard Hinnant's `civil_from_days`, valid for the whole `i64` range.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let mp = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (if month <= 2 { year + 1 } else { year }, month as u32, day as u32)
}

/// Decode Java's modified UTF-8 into display text.
///
/// `C0 80` is NUL, surrogate pairs are combined into one character, and any
/// malformed sequence becomes U+FFFD while decoding continues.
fn decode_modified_utf8(bytes: &[u8]) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b < 0x80 {
            out.push(b as char);
            i += 1;
        } else if b & 0xE0 == 0xC0 {
            match bytes.get(i + 1) {
                Some(&b2) if b2 & 0xC0 == 0x80 => {
                    let code = ((b as u32 & 0x1F) << 6) | (b2 as u32 & 0x3F);
                    out.push(char::from_u32(code).unwrap_or('\u{FFFD}'));
                    i += 2;
                }
                _ => {
                    out.push('\u{FFFD}');
                    i += 1;
                }
            }
        } else if b & 0xF0 == 0xE0 {
            match (bytes.get(i + 1), bytes.get(i + 2)) {
                (Some(&b2), Some(&b3)) if b2 & 0xC0 == 0x80 && b3 & 0xC0 == 0x80 => {
                    let unit = ((b as u32 & 0x0F) << 12)
                        | ((b2 as u32 & 0x3F) << 6)
                        | (b3 as u32 & 0x3F);
                    if (0xD800..0xDC00).contains(&unit) {
                        // High surrogate: a low surrogate may follow.
                        if let (Some(&b4), Some(&b5), Some(&b6)) =
                            (bytes.get(i + 3), bytes.get(i + 4), bytes.get(i + 5))
                        {
                            if b4 == 0xED && (0xB0..=0xBF).contains(&b5) && b6 & 0xC0 == 0x80 {
                                let low = ((b4 as u32 & 0x0F) << 12)
                                    | ((b5 as u32 & 0x3F) << 6)
                                    | (b6 as u32 & 0x3F);
                                let code = 0x1_0000 + ((unit - 0xD800) << 10) + (low - 0xDC00);
                                out.push(char::from_u32(code).unwrap_or('\u{FFFD}'));
                                i += 6;
                                continue;
                            }
                        }
                        out.push('\u{FFFD}');
                        i += 3;
                    } else if (0xDC00..0xE000).contains(&unit) {
                        // Lone low surrogate.
                        out.push('\u{FFFD}');
                        i += 3;
                    } else {
                        out.push(char::from_u32(unit).unwrap_or('\u{FFFD}'));
                        i += 3;
                    }
                }
                _ => {
                    out.push('\u{FFFD}');
                    i += 1;
                }
            }
        } else {
            out.push('\u{FFFD}');
            i += 1;
        }
    }
    out
}

/// Bounds-checked big-endian reader over the keystore bytes.
struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Reader { bytes, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.bytes.len() - self.pos
    }

    fn take(&mut self, len: usize) -> Result<&'a [u8], KeyStoreError> {
        let truncated = KeyStoreError::Truncated { offset: self.pos };
        let end = self.pos.checked_add(len).ok_or(truncated)?;
        let slice = self.bytes.get(self.pos..end).ok_or(truncated)?;
        self.pos = end;
        Ok(slice)
    }

    fn u16(&mut self) -> Result<u16, KeyStoreError> {
        let bytes = self.take(2)?;
        Ok(u16::from_be_bytes([bytes[0], bytes[1]]))
    }

    fn u32(&mut self) -> Result<u32, KeyStoreError> {
        let bytes = self.take(4)?;
        Ok(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn u64(&mut self) -> Result<u64, KeyStoreError> {
        let bytes = self.take(8)?;
        Ok(u64::from_be_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ]))
    }

    /// A Java `readUTF` payload: `u16` byte length then modified UTF-8.
    fn utf_bytes(&mut self) -> Result<&'a [u8], KeyStoreError> {
        let len = self.u16()? as usize;
        self.take(len)
    }

    fn utf(&mut self) -> Result<String, KeyStoreError> {
        Ok(decode_modified_utf8(self.utf_bytes()?))
    }

    /// A `u32` length followed by that many opaque bytes.
    fn blob_u32(&mut self) -> Result<&'a [u8], KeyStoreError> {
        let len = self.u32()? as usize;
        self.take(len)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- synthetic keystore builders -------------------------------------

    fn push_u16(out: &mut Vec<u8>, value: u16) {
        out.extend_from_slice(&value.to_be_bytes());
    }

    fn push_u32(out: &mut Vec<u8>, value: u32) {
        out.extend_from_slice(&value.to_be_bytes());
    }

    fn push_u64(out: &mut Vec<u8>, value: u64) {
        out.extend_from_slice(&value.to_be_bytes());
    }

    fn push_utf(out: &mut Vec<u8>, bytes: &[u8]) {
        push_u16(out, bytes.len() as u16);
        out.extend_from_slice(bytes);
    }

    fn keystore(version: u32, entries: &[Vec<u8>]) -> Vec<u8> {
        let mut out = Vec::new();
        push_u32(&mut out, JKS_MAGIC);
        push_u32(&mut out, version);
        push_u32(&mut out, entries.len() as u32);
        for entry in entries {
            out.extend_from_slice(entry);
        }
        // Integrity digest: deliberately ignored by the parser.
        out.extend_from_slice(&[0u8; 20]);
        out
    }

    fn private_entry(alias: &[u8], timestamp: u64, chain: &[&[u8]]) -> Vec<u8> {
        let mut out = Vec::new();
        push_u32(&mut out, 1);
        push_utf(&mut out, alias);
        push_u64(&mut out, timestamp);
        push_u32(&mut out, 4);
        out.extend_from_slice(&[9, 8, 7, 6]); // encrypted key
        push_u32(&mut out, chain.len() as u32);
        for cert in chain {
            push_utf(&mut out, b"X.509");
            push_u32(&mut out, cert.len() as u32);
            out.extend_from_slice(cert);
        }
        out
    }

    fn trusted_entry(alias: &[u8], timestamp: u64, cert: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        push_u32(&mut out, 2);
        push_utf(&mut out, alias);
        push_u64(&mut out, timestamp);
        push_utf(&mut out, b"X.509");
        push_u32(&mut out, cert.len() as u32);
        out.extend_from_slice(cert);
        out
    }

    fn sample_store() -> Vec<u8> {
        keystore(
            1,
            &[
                private_entry(b"release", 1_704_067_200_000, &[b"leaf", b"ca"]),
                trusted_entry(b"debug", 0, b"debug-cert"),
            ],
        )
    }

    // ---- binary keystore ------------------------------------------------

    #[test]
    fn lists_aliases_and_entry_details() {
        let listing = parse_keystore(&sample_store()).unwrap();
        assert_eq!(listing.format, StoreFormat::Jks);
        assert_eq!(listing.aliases(), vec!["release", "debug"]);
        assert_eq!(listing.private_key_aliases(), vec!["release"]);
        let release = listing.find("release").unwrap();
        assert_eq!(release.kind, EntryKind::PrivateKey);
        assert_eq!(release.chain_len, 2);
        assert_eq!(release.timestamp_ms, 1_704_067_200_000);
        let debug = listing.find("debug").unwrap();
        assert_eq!(debug.kind, EntryKind::TrustedCertificate);
        assert_eq!(debug.chain_len, 1);
        assert!(listing.find("missing").is_none());
        assert_eq!(
            listing.summary(),
            "JKS keystore: 2 entries (1 private key, 1 trusted certificate)"
        );
    }

    #[test]
    fn version_two_is_jceks() {
        let listing = parse_keystore(&keystore(2, &[trusted_entry(b"ca", 5, b"x")])).unwrap();
        assert_eq!(listing.format, StoreFormat::Jceks);
        assert_eq!(listing.format.name(), "JCEKS");
        assert_eq!(listing.aliases(), vec!["ca"]);
    }

    #[test]
    fn trailing_digest_is_optional() {
        // The parser stops after the declared entries, so a file cut just
        // after the last entry (no digest) still lists.
        let full = sample_store();
        let without_digest = &full[..full.len() - 20];
        assert!(parse_keystore(without_digest).is_ok());
        // ...and the digest itself alone is not treated as another entry.
        assert_eq!(parse_keystore(&full).unwrap().entries.len(), 2);
    }

    #[test]
    fn modified_utf8_alias_decodes_nul_and_supplementary() {
        // "a" + NUL (C0 80) + "b" + U+1F600 as a surrogate pair (ED A0 BD ED B8 80).
        let alias = b"a\xC0\x80b\xED\xA0\xBD\xED\xB8\x80";
        let listing = parse_keystore(&keystore(1, &[trusted_entry(alias, 0, b"c")])).unwrap();
        assert_eq!(listing.aliases(), vec!["a\u{0}b\u{1F600}"]);
    }

    #[test]
    fn invalid_utf8_becomes_replacement_characters() {
        let alias = [b'o', b'k', 0xFF, 0x80, 0xE0];
        let listing = parse_keystore(&keystore(1, &[trusted_entry(&alias, 0, b"c")])).unwrap();
        assert_eq!(listing.aliases(), vec!["ok\u{FFFD}\u{FFFD}\u{FFFD}"]);
    }

    #[test]
    fn empty_input_is_an_error() {
        assert_eq!(parse_keystore(&[]), Err(KeyStoreError::Empty));
        assert!(!is_keystore(&[]));
    }

    #[test]
    fn bad_magic_is_reported() {
        assert_eq!(
            parse_keystore(&[0x50, 0x4B, 0x03, 0x04]),
            Err(KeyStoreError::BadMagic(0x504B_0304))
        );
        assert!(!is_keystore(b"PK\x03\x04"));
        assert!(is_keystore(&sample_store()));
    }

    #[test]
    fn unsupported_version_is_reported() {
        let mut store = sample_store();
        store[7] = 3; // version field, big-endian
        assert_eq!(
            parse_keystore(&store),
            Err(KeyStoreError::UnsupportedVersion(3))
        );
    }

    #[test]
    fn truncated_header_is_an_error() {
        let store = sample_store();
        for len in 1..12 {
            assert!(
                parse_keystore(&store[..len]).is_err(),
                "prefix of {len} bytes must not parse"
            );
        }
    }

    #[test]
    fn truncated_entry_is_an_error() {
        let store = sample_store();
        let entry_end = store.len() - 20; // digest starts after the last entry
        for len in 12..entry_end {
            assert!(
                parse_keystore(&store[..len]).is_err(),
                "prefix of {len} bytes must not parse"
            );
        }
        // Once every entry is present the digest is optional.
        for len in entry_end..=store.len() {
            assert!(
                parse_keystore(&store[..len]).is_ok(),
                "prefix of {len} bytes should parse"
            );
        }
    }

    #[test]
    fn huge_entry_count_is_rejected_without_allocating() {
        let mut store = Vec::new();
        push_u32(&mut store, JKS_MAGIC);
        push_u32(&mut store, 1);
        push_u32(&mut store, u32::MAX);
        assert_eq!(
            parse_keystore(&store),
            Err(KeyStoreError::TooManyEntries(u32::MAX))
        );
    }

    #[test]
    fn unknown_entry_tag_is_reported() {
        let mut entry = Vec::new();
        push_u32(&mut entry, 3); // JCEKS secret key
        push_utf(&mut entry, b"secret");
        push_u64(&mut entry, 0);
        push_u32(&mut entry, 2);
        entry.extend_from_slice(&[1, 2]);
        assert_eq!(
            parse_keystore(&keystore(2, &[entry])),
            Err(KeyStoreError::UnknownEntryTag(3))
        );
    }

    #[test]
    fn huge_key_blob_length_cannot_exhaust_memory() {
        let mut entry = Vec::new();
        push_u32(&mut entry, 1);
        push_utf(&mut entry, b"k");
        push_u64(&mut entry, 0);
        push_u32(&mut entry, u32::MAX); // key length, far past the file
        let result = parse_keystore(&keystore(1, &[entry]));
        assert!(matches!(result, Err(KeyStoreError::Truncated { .. })));
    }

    #[test]
    fn huge_chain_count_cannot_loop() {
        let mut entry = Vec::new();
        push_u32(&mut entry, 1);
        push_utf(&mut entry, b"k");
        push_u64(&mut entry, 0);
        push_u32(&mut entry, 0); // empty key
        push_u32(&mut entry, u32::MAX); // chain length
        let result = parse_keystore(&keystore(1, &[entry]));
        assert!(matches!(result, Err(KeyStoreError::Truncated { .. })));
    }

    #[test]
    fn alias_length_past_end_is_truncated() {
        let mut store = Vec::new();
        push_u32(&mut store, JKS_MAGIC);
        push_u32(&mut store, 1);
        push_u32(&mut store, 1);
        push_u32(&mut store, 1); // tag
        push_u16(&mut store, 0xFFFF); // alias length, no bytes follow
        assert!(matches!(
            parse_keystore(&store),
            Err(KeyStoreError::Truncated { .. })
        ));
    }

    #[test]
    fn every_prefix_is_handled_without_panic() {
        let store = sample_store();
        for len in 0..=store.len() {
            let _ = parse_keystore(&store[..len]);
        }
    }

    #[test]
    fn random_bytes_never_panic() {
        // Deterministic LCG, so the test is reproducible without a rand crate.
        let mut state: u64 = 0x1234_5678_9ABC_DEF0;
        for len in 0..64usize {
            let mut bytes = Vec::with_capacity(len);
            for _ in 0..len {
                state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                bytes.push((state >> 33) as u8);
            }
            let _ = parse_keystore(&bytes);
            let _ = parse_keytool_list(&String::from_utf8_lossy(&bytes));
        }
    }

    // ---- keytool text ----------------------------------------------------

    #[test]
    fn keytool_list_reads_aliases() {
        let text = "Keystore type: JKS\n\
                    Keystore provider: SUN\n\
                    \n\
                    Your keystore contains 2 entries\n\
                    \n\
                    androiddebugkey, Dec 15, 2026, PrivateKeyEntry, \n\
                    Certificate fingerprint (SHA-256): 29:11:22\n\
                    \n\
                    upload, Dec 15, 2026, trustedCertEntry, \n\
                    Certificate fingerprint (SHA-256): AB:CD\n";
        assert_eq!(
            parse_keytool_list(text),
            vec![
                KeyToolAlias {
                    alias: "androiddebugkey".to_string(),
                    kind: EntryKind::PrivateKey,
                },
                KeyToolAlias {
                    alias: "upload".to_string(),
                    kind: EntryKind::TrustedCertificate,
                },
            ]
        );
    }

    #[test]
    fn keytool_list_keeps_commas_inside_an_alias() {
        let text = "my, weird alias, Dec 15, 2026, PrivateKeyEntry,\n";
        let aliases = parse_keytool_list(text);
        assert_eq!(aliases.len(), 1);
        assert_eq!(aliases[0].alias, "my, weird alias");
        assert_eq!(aliases[0].kind, EntryKind::PrivateKey);
    }

    #[test]
    fn keytool_list_ignores_noise_and_unknown_entry_types() {
        let text = "Warning: The JKS keystore uses a proprietary format. It is recommended to migrate.\n\
                    Your keystore contains 1 entry\n\
                    secret, Dec 15, 2026, SecretKeyEntry,\n\
                    broken, Dec 15, 2026, PrivateKeyEntry\n";
        assert!(parse_keytool_list(text).is_empty());
    }

    // ---- presentation helpers -------------------------------------------

    #[test]
    fn timestamp_formats_the_epoch() {
        assert_eq!(format_utc_timestamp(0), "1970-01-01 00:00:00.000 UTC");
        assert_eq!(format_utc_timestamp(999), "1970-01-01 00:00:00.999 UTC");
        // Just before the epoch, to exercise floor division.
        assert_eq!(format_utc_timestamp(-1), "1969-12-31 23:59:59.999 UTC");
    }

    #[test]
    fn timestamp_formats_a_leap_day() {
        // 2000-02-29T00:00:00Z = 11016 days after the epoch.
        let ms = 11_016i64 * 86_400_000;
        assert_eq!(format_utc_timestamp(ms), "2000-02-29 00:00:00.000 UTC");
    }

    #[test]
    fn timestamp_formats_a_known_modern_value() {
        // 2024-01-01T00:00:00Z.
        assert_eq!(
            format_utc_timestamp(1_704_067_200_000),
            "2024-01-01 00:00:00.000 UTC"
        );
    }

    #[test]
    fn entry_label_names_alias_kind_and_time() {
        let entry = KeyStoreEntry {
            alias: "release".to_string(),
            kind: EntryKind::PrivateKey,
            timestamp_ms: 1_704_067_200_000,
            chain_len: 2,
        };
        assert_eq!(
            entry.label(),
            "release - PrivateKeyEntry, 2 certificate(s), 2024-01-01 00:00:00.000 UTC"
        );
    }

    #[test]
    fn errors_render_readably() {
        assert_eq!(KeyStoreError::Empty.to_string(), "empty keystore file");
        assert!(KeyStoreError::BadMagic(1)
            .to_string()
            .contains("0x00000001"));
        assert!(KeyStoreError::Truncated { offset: 7 }
            .to_string()
            .contains("byte 7"));
    }
}
