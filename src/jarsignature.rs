//! JAR/v1 APK signature inspection: the `META-INF` manifest, signature file
//! and X.509 signer certificate.
//!
//! An APK can be signed with four schemes (see `signingschemes.rs`), and v1 is
//! the JAR signing scheme every device since Android 1.0 understands. It ships
//! three kinds of files inside `META-INF/`:
//!
//! | File | Content |
//! |---|---|
//! | `MANIFEST.MF` | one section per APK entry: `Name:` plus a `<alg>-Digest:` for its bytes |
//! | `<SIGNER>.SF` | digest of the whole manifest, of the main attributes, and of each manifest section |
//! | `<SIGNER>.RSA` / `.DSA` / `.EC` | PKCS#7 `SignedData` DER holding the signer certificate |
//!
//! # Manifest format
//!
//! Manifest and signature files are RFC 822-style: `Name: value` lines grouped
//! into sections separated by blank lines, the first section being the main
//! attributes. Values wrap at 72 bytes and continue on the next line, which
//! starts with exactly one space. Names are case-insensitive, so `SHA-256-Digest`
//! and `sha-256-digest` are the same attribute. This module keeps the original
//! spelling but looks up case-insensitively.
//!
//! # Signature block format
//!
//! The `.RSA`/`.DSA`/`.EC` file is a DER-encoded PKCS#7 `ContentInfo`:
//!
//! ```text
//! ContentInfo ::= SEQUENCE { contentType OID, content [0] EXPLICIT ANY }
//! SignedData  ::= SEQUENCE {
//!     version INTEGER,
//!     digestAlgorithms SET OF AlgorithmIdentifier,
//!     contentInfo SEQUENCE,
//!     certificates [0] IMPLICIT SET OF Certificate OPTIONAL,
//!     crls [1] IMPLICIT SET OF ... OPTIONAL,
//!     signerInfos SET OF SignerInfo }
//! ```
//!
//! Each certificate is an X.509 `Certificate` (RFC 5280):
//! `SEQUENCE { tbsCertificate, signatureAlgorithm, signatureValue }`, where
//! `tbsCertificate` carries the version, serial number, issuer, validity,
//! subject and subject public key. Only DER (definite lengths) is accepted,
//! because that is what apksigner and jarsigner emit.
//!
//! Every byte access is bounds checked: truncated or hostile input becomes a
//! [`CertError`], never a panic. Everything is `std` only so the module
//! compiles and tests on its own:
//! `rustc --edition 2021 --test src/jarsignature.rs`.

use std::collections::HashSet;
use std::fmt;

/// Path of the JAR manifest inside an APK.
pub const MANIFEST_PATH: &str = "META-INF/MANIFEST.MF";

/// Prefix of the JAR signature files inside an APK.
pub const META_INF_PREFIX: &str = "META-INF/";

const TAG_INTEGER: u8 = 0x02;
const TAG_BIT_STRING: u8 = 0x03;
const TAG_OCTET_STRING: u8 = 0x04;
const TAG_OID: u8 = 0x06;
const TAG_UTC_TIME: u8 = 0x17;
const TAG_GENERALIZED_TIME: u8 = 0x18;
const TAG_SEQUENCE: u8 = 0x30;
const TAG_SET: u8 = 0x31;
const TAG_CONTEXT_0: u8 = 0xA0;
const TAG_CONTEXT_1: u8 = 0xA1;

// ---------------------------------------------------------------------------
// Manifest and signature-file text
// ---------------------------------------------------------------------------

/// One `Name: value` line of a manifest or signature file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attribute {
    /// Attribute name exactly as written.
    pub name: String,
    /// Fully unfolded value (continuation lines already joined).
    pub value: String,
}

/// Ordered attributes of one manifest section.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Attributes {
    entries: Vec<Attribute>,
}

impl Attributes {
    /// All attributes, in file order.
    pub fn entries(&self) -> &[Attribute] {
        &self.entries
    }

    /// Number of attributes.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the section has no attributes.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Value of one attribute, matched case-insensitively.
    ///
    /// The first match wins when a section repeats an attribute name.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.entries
            .iter()
            .find(|attribute| attribute.name.eq_ignore_ascii_case(name))
            .map(|attribute| attribute.value.as_str())
    }

    /// Every digest attribute in the section, in file order.
    ///
    /// A digest attribute is one whose name ends in `-Digest`,
    /// `-Digest-Manifest` or `-Digest-Manifest-Main-Attributes`; the part
    /// before the suffix is the algorithm (`SHA-256`, `SHA1`, ...).
    pub fn digests(&self) -> Vec<Digest> {
        self.entries
            .iter()
            .filter_map(|attribute| {
                let (algorithm, kind) = digest_attribute(&attribute.name)?;
                Some(Digest {
                    algorithm: algorithm.to_string(),
                    value: attribute.value.clone(),
                    kind,
                })
            })
            .collect()
    }
}

/// What a digest attribute covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DigestKind {
    /// `-Digest`: the bytes of one APK entry.
    Entry,
    /// `-Digest-Manifest`: the whole `MANIFEST.MF`.
    Manifest,
    /// `-Digest-Manifest-Main-Attributes`: the main section of `MANIFEST.MF`.
    ManifestMain,
}

/// One parsed digest attribute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Digest {
    /// Algorithm as written, e.g. `SHA-256`.
    pub algorithm: String,
    /// Base64 digest value, left undecoded.
    pub value: String,
    /// What the digest covers.
    pub kind: DigestKind,
}

impl Digest {
    /// Whether the algorithm is considered broken for signing.
    ///
    /// MD5 and SHA-1 are; SHA-256 and newer are not.
    pub fn is_weak(&self) -> bool {
        is_weak_digest_algorithm(&self.algorithm)
    }
}

/// Whether a digest algorithm name (`SHA-1`, `SHA1`, `MD5`, ...) is weak.
pub fn is_weak_digest_algorithm(algorithm: &str) -> bool {
    let normalized: String = algorithm
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_uppercase();
    matches!(normalized.as_str(), "MD5" | "SHA" | "SHA1")
}

/// One `Name:` section of a manifest, with its digests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestEntry {
    /// Entry path the section signs.
    pub name: String,
    /// All attributes of the section, `Name` included.
    pub attributes: Attributes,
}

/// A parsed `MANIFEST.MF`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Manifest {
    /// Main section attributes (`Manifest-Version`, `Created-By`, ...).
    pub main: Attributes,
    /// One section per signed entry, in file order.
    pub entries: Vec<ManifestEntry>,
    /// Sections after the first that had no usable `Name:` attribute.
    pub malformed_sections: usize,
}

impl Manifest {
    /// Look one entry up by exact path (ZIP names are case-sensitive).
    pub fn entry(&self, name: &str) -> Option<&ManifestEntry> {
        self.entries.iter().find(|entry| entry.name == name)
    }

    /// Names of every signed entry, in file order.
    pub fn names(&self) -> Vec<&str> {
        self.entries.iter().map(|entry| entry.name.as_str()).collect()
    }
}

/// Parse a `MANIFEST.MF` body.
///
/// Never fails: lines without a colon are ignored, sections without a `Name:`
/// are counted in [`Manifest::malformed_sections`], and invalid text is the
/// caller's problem to decode first (use `String::from_utf8_lossy`).
pub fn parse_manifest(text: &str) -> Manifest {
    let sections = split_sections(text);
    let mut manifest = Manifest::default();
    for (index, section) in sections.into_iter().enumerate() {
        if index == 0 {
            manifest.main = section;
            continue;
        }
        match section.get("Name") {
            Some(name) if !name.is_empty() => manifest.entries.push(ManifestEntry {
                name: name.to_string(),
                attributes: section,
            }),
            _ => manifest.malformed_sections += 1,
        }
    }
    manifest
}

/// One `Name:` section of a signature file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignatureSection {
    /// Entry path the section covers.
    pub name: String,
    /// Digests declared for that manifest section.
    pub digests: Vec<Digest>,
}

/// A parsed `<SIGNER>.SF` signature file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SignatureFile {
    /// `Signature-Version`, when present.
    pub version: Option<String>,
    /// `Created-By`, when present.
    pub created_by: Option<String>,
    /// Digests of the whole manifest (`*-Digest-Manifest`).
    pub manifest_digests: Vec<Digest>,
    /// Digests of the manifest's main section (`*-Digest-Manifest-Main-Attributes`).
    pub main_attributes_digests: Vec<Digest>,
    /// Per-entry sections, in file order.
    pub sections: Vec<SignatureSection>,
}

impl SignatureFile {
    /// Every algorithm this file declares a digest with.
    pub fn algorithms(&self) -> Vec<&str> {
        let mut algorithms: Vec<&str> = Vec::new();
        for digest in self
            .manifest_digests
            .iter()
            .chain(&self.main_attributes_digests)
            .chain(self.sections.iter().flat_map(|section| &section.digests))
        {
            if !algorithms.contains(&digest.algorithm.as_str()) {
                algorithms.push(&digest.algorithm);
            }
        }
        algorithms
    }
}

/// Parse a `<SIGNER>.SF` signature file.
pub fn parse_signature_file(text: &str) -> SignatureFile {
    let sections = split_sections(text);
    let mut file = SignatureFile::default();
    if let Some(main) = sections.first() {
        file.version = main.get("Signature-Version").map(str::to_string);
        file.created_by = main.get("Created-By").map(str::to_string);
        for digest in main.digests() {
            match digest.kind {
                DigestKind::Manifest => file.manifest_digests.push(digest),
                DigestKind::ManifestMain => file.main_attributes_digests.push(digest),
                // A per-entry digest in the main section signs nothing.
                DigestKind::Entry => {}
            }
        }
    }
    for section in sections.iter().skip(1) {
        if let Some(name) = section.get("Name") {
            let digests = section
                .digests()
                .into_iter()
                .filter(|digest| digest.kind == DigestKind::Entry)
                .collect();
            file.sections.push(SignatureSection {
                name: name.to_string(),
                digests,
            });
        }
    }
    file
}

/// Split manifest text into sections, unfolding continuation lines.
///
/// A line starting with one space appends to the previous attribute value; a
/// blank line closes the section. Empty sections are dropped.
fn split_sections(text: &str) -> Vec<Attributes> {
    let mut sections = Vec::new();
    let mut current = Attributes::default();
    let mut continued: Option<usize> = None;
    for line in text.lines() {
        if line.is_empty() {
            if !current.entries.is_empty() {
                sections.push(std::mem::take(&mut current));
            }
            continued = None;
            continue;
        }
        if let Some(rest) = line.strip_prefix(' ') {
            if let Some(index) = continued {
                current.entries[index].value.push_str(rest);
            }
            continue;
        }
        let Some((name, value)) = line.split_once(':') else {
            continued = None;
            continue;
        };
        let name = name.trim();
        if name.is_empty() {
            continued = None;
            continue;
        }
        current.entries.push(Attribute {
            name: name.to_string(),
            value: value.trim().to_string(),
        });
        continued = Some(current.entries.len() - 1);
    }
    if !current.entries.is_empty() {
        sections.push(current);
    }
    sections
}

/// Algorithm and coverage of a digest attribute name, if it is one.
fn digest_attribute(name: &str) -> Option<(&str, DigestKind)> {
    let lower = name.to_ascii_lowercase();
    // Longest suffix first: `...-Digest-Manifest` is a prefix of nothing, but
    // `-Digest-Manifest` is contained in `-Digest-Manifest-Main-Attributes`.
    let (suffix, kind) = if lower.ends_with("-digest-manifest-main-attributes") {
        ("-digest-manifest-main-attributes", DigestKind::ManifestMain)
    } else if lower.ends_with("-digest-manifest") {
        ("-digest-manifest", DigestKind::Manifest)
    } else if lower.ends_with("-digest") {
        ("-digest", DigestKind::Entry)
    } else {
        return None;
    };
    // Lowercasing ASCII keeps the byte length, so the prefix offset is valid
    // in the original name.
    let algorithm = &name[..name.len() - suffix.len()];
    if algorithm.is_empty() {
        None
    } else {
        Some((algorithm, kind))
    }
}

// ---------------------------------------------------------------------------
// DER and X.509
// ---------------------------------------------------------------------------

/// One DER tag-length-value element.
struct Tlv<'a> {
    tag: u8,
    value: &'a [u8],
    raw: &'a [u8],
    start: usize,
}

/// Bounds-checked DER reader.
struct Der<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Der<'a> {
    fn new(bytes: &'a [u8]) -> Der<'a> {
        Der { bytes, pos: 0 }
    }

    fn is_empty(&self) -> bool {
        self.pos >= self.bytes.len()
    }

    fn peek_tag(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    /// Read one TLV. Only single-byte tags and definite lengths are accepted.
    fn tlv(&mut self) -> Result<Tlv<'a>, CertError> {
        let bytes = self.bytes;
        let start = self.pos;
        let tag = *bytes
            .get(start)
            .ok_or(CertError::Truncated { offset: start })?;
        if tag & 0x1F == 0x1F {
            return Err(CertError::UnsupportedTag { offset: start, tag });
        }
        let length_byte = *bytes
            .get(start + 1)
            .ok_or(CertError::Truncated { offset: start })?;
        let (length, header) = if length_byte < 0x80 {
            (length_byte as usize, 2)
        } else if length_byte == 0x80 {
            return Err(CertError::IndefiniteLength { offset: start });
        } else {
            let count = (length_byte & 0x7F) as usize;
            if count == 0 || count > 4 {
                return Err(CertError::LengthOverflow { offset: start });
            }
            let mut length: u64 = 0;
            for index in 0..count {
                let byte = *bytes
                    .get(start + 2 + index)
                    .ok_or(CertError::Truncated { offset: start })?;
                length = (length << 8) | byte as u64;
            }
            let length = usize::try_from(length)
                .map_err(|_| CertError::LengthOverflow { offset: start })?;
            (length, 2 + count)
        };
        let value_start = start + header;
        let end = value_start
            .checked_add(length)
            .ok_or(CertError::LengthOverflow { offset: start })?;
        let value = bytes
            .get(value_start..end)
            .ok_or(CertError::Truncated { offset: start })?;
        self.pos = end;
        Ok(Tlv {
            tag,
            value,
            raw: &bytes[start..end],
            start,
        })
    }

    /// Read one TLV and require an exact tag.
    fn expect(&mut self, tag: u8) -> Result<&'a [u8], CertError> {
        let tlv = self.tlv()?;
        if tlv.tag == tag {
            Ok(tlv.value)
        } else {
            Err(CertError::UnexpectedTag {
                offset: tlv.start,
                expected: tag,
                found: tlv.tag,
            })
        }
    }

    /// Read a SEQUENCE and return a reader over its body.
    fn sequence(&mut self) -> Result<Der<'a>, CertError> {
        Ok(Der::new(self.expect(TAG_SEQUENCE)?))
    }

    /// Read a SET and return a reader over its body.
    fn set(&mut self) -> Result<Der<'a>, CertError> {
        Ok(Der::new(self.expect(TAG_SET)?))
    }

    /// Read an OBJECT IDENTIFIER and decode it to dotted form.
    fn read_oid(&mut self) -> Result<String, CertError> {
        let tlv = self.tlv()?;
        if tlv.tag != TAG_OID {
            return Err(CertError::UnexpectedTag {
                offset: tlv.start,
                expected: TAG_OID,
                found: tlv.tag,
            });
        }
        decode_oid(tlv.value, tlv.start)
    }

    /// Read an INTEGER as its raw two's-complement bytes.
    fn read_integer(&mut self) -> Result<&'a [u8], CertError> {
        self.expect(TAG_INTEGER)
    }

    /// Read a UTCTime or GeneralizedTime value.
    fn read_time(&mut self) -> Result<CertificateTime, CertError> {
        let tlv = self.tlv()?;
        let utc = match tlv.tag {
            TAG_UTC_TIME => true,
            TAG_GENERALIZED_TIME => false,
            other => {
                return Err(CertError::UnexpectedTag {
                    offset: tlv.start,
                    expected: TAG_UTC_TIME,
                    found: other,
                })
            }
        };
        let raw = std::str::from_utf8(tlv.value)
            .map_err(|_| CertError::BadTime { offset: tlv.start })?;
        Ok(CertificateTime::parse(raw, utc))
    }
}

/// Decode DER OID content octets to `1.2.840.113549...`.
fn decode_oid(value: &[u8], offset: usize) -> Result<String, CertError> {
    if value.is_empty() {
        return Err(CertError::BadOid { offset });
    }
    let mut arcs: Vec<u64> = Vec::new();
    let mut current: u64 = 0;
    let mut first = true;
    let mut pending = false;
    for &byte in value {
        if current > (u64::MAX >> 7) {
            return Err(CertError::BadOid { offset });
        }
        current = (current << 7) | (byte & 0x7F) as u64;
        pending = byte & 0x80 != 0;
        if !pending {
            if first {
                let (arc0, arc1) = if current < 40 {
                    (0, current)
                } else if current < 80 {
                    (1, current - 40)
                } else {
                    (2, current - 80)
                };
                arcs.push(arc0);
                arcs.push(arc1);
                first = false;
            } else {
                arcs.push(current);
            }
            current = 0;
        }
    }
    // A final byte with the continuation bit set is an unfinished arc.
    if pending || first {
        return Err(CertError::BadOid { offset });
    }
    Ok(arcs
        .iter()
        .map(u64::to_string)
        .collect::<Vec<_>>()
        .join("."))
}

/// One algorithm `OID` with an optional human name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlgorithmIdentifier {
    /// Dotted OID, e.g. `1.2.840.113549.1.1.11`.
    pub oid: String,
    /// Known name, e.g. `SHA-256 with RSA`.
    pub name: Option<&'static str>,
}

impl AlgorithmIdentifier {
    /// Human name when known, otherwise the OID.
    pub fn label(&self) -> &str {
        self.name.unwrap_or(&self.oid)
    }
}

/// Name of a well-known algorithm or attribute OID.
pub fn algorithm_name(oid: &str) -> Option<&'static str> {
    Some(match oid {
        // Public key algorithms.
        "1.2.840.113549.1.1.1" => "RSA",
        "1.2.840.10045.2.1" => "EC",
        "1.3.101.112" => "Ed25519",
        "1.3.101.113" => "Ed448",
        // Signature algorithms.
        "1.2.840.113549.1.1.4" => "MD5 with RSA",
        "1.2.840.113549.1.1.5" => "SHA-1 with RSA",
        "1.2.840.113549.1.1.11" => "SHA-256 with RSA",
        "1.2.840.113549.1.1.12" => "SHA-384 with RSA",
        "1.2.840.113549.1.1.13" => "SHA-512 with RSA",
        "1.2.840.10045.4.3.2" => "ECDSA with SHA-256",
        "1.2.840.10045.4.3.3" => "ECDSA with SHA-384",
        "1.2.840.10045.4.3.4" => "ECDSA with SHA-512",
        // Digest algorithms.
        "1.2.840.113549.2.5" => "MD5",
        "1.3.14.3.2.26" => "SHA-1",
        "2.16.840.1.101.3.4.2.1" => "SHA-256",
        "2.16.840.1.101.3.4.2.2" => "SHA-384",
        "2.16.840.1.101.3.4.2.3" => "SHA-512",
        // PKCS#7 content types.
        "1.2.840.113549.1.7.1" => "PKCS#7 data",
        "1.2.840.113549.1.7.2" => "PKCS#7 signedData",
        _ => return None,
    })
}

/// Short label of a well-known X.500 attribute OID (`CN`, `O`, ...).
fn attribute_label(oid: &str) -> Option<&'static str> {
    Some(match oid {
        "2.5.4.3" => "CN",
        "2.5.4.4" => "SN",
        "2.5.4.5" => "serialNumber",
        "2.5.4.6" => "C",
        "2.5.4.7" => "L",
        "2.5.4.8" => "ST",
        "2.5.4.9" => "street",
        "2.5.4.10" => "O",
        "2.5.4.11" => "OU",
        "2.5.4.42" => "GN",
        "1.2.840.113549.1.9.1" => "EMAILADDRESS",
        "0.9.2342.19200300.100.1.25" => "DC",
        _ => return None,
    })
}

/// One attribute of a distinguished name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameAttribute {
    /// Dotted OID.
    pub oid: String,
    /// Short label when the OID is well known.
    pub label: Option<&'static str>,
    /// Decoded string value.
    pub value: String,
}

impl NameAttribute {
    /// Label to print: the short name when known, otherwise the OID.
    pub fn display_label(&self) -> &str {
        self.label.unwrap_or(&self.oid)
    }
}

/// An X.500 distinguished name (issuer or subject).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DistinguishedName {
    /// Attributes in DER order (least specific RDN first).
    pub attributes: Vec<NameAttribute>,
}

impl DistinguishedName {
    /// First value of a well-known attribute, e.g. `get("CN")`.
    pub fn get(&self, label: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|attribute| attribute.label == Some(label))
            .map(|attribute| attribute.value.as_str())
    }

    /// `CN=..., O=..., C=...` in RFC 4514 order (most specific first).
    pub fn display(&self) -> String {
        self.attributes
            .iter()
            .rev()
            .map(|attribute| {
                format!(
                    "{}={}",
                    attribute.display_label(),
                    escape_dn_value(&attribute.value)
                )
            })
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// Escape one DN value per RFC 4514.
fn escape_dn_value(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.char_indices().peekable();
    while let Some((index, ch)) = chars.next() {
        let last = chars.peek().is_none();
        let special = matches!(ch, ',' | '+' | '=' | '\\' | '<' | '>' | ';' | '"')
            || (index == 0 && (ch == ' ' || ch == '#'))
            || (last && ch == ' ');
        if special {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

/// A certificate validity instant.
///
/// `raw` is always kept; the broken-down fields are filled only when the value
/// matched the RFC 5280 forms `YYMMDDHHMM[SS]Z` (UTCTime) or
/// `YYYYMMDDHHMM[SS]Z` (GeneralizedTime). Offsets other than `Z` are not
/// interpreted, so such values stay unparsed instead of being silently wrong.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CertificateTime {
    /// Text exactly as encoded.
    pub raw: String,
    /// True for UTCTime, false for GeneralizedTime.
    pub utc: bool,
    /// Full year (UTCTime is windowed: 50-99 -> 19xx, 00-49 -> 20xx).
    pub year: i32,
    /// Month, 1-12.
    pub month: u32,
    /// Day of month, 1-31.
    pub day: u32,
    /// Hour, 0-23.
    pub hour: u32,
    /// Minute, 0-59.
    pub minute: u32,
    /// Second, 0-60.
    pub second: u32,
    parsed: bool,
}

impl CertificateTime {
    fn parse(raw: &str, utc: bool) -> CertificateTime {
        let mut time = CertificateTime {
            raw: raw.to_string(),
            utc,
            year: 0,
            month: 0,
            day: 0,
            hour: 0,
            minute: 0,
            second: 0,
            parsed: false,
        };
        let Some(body) = raw.strip_suffix('Z') else {
            return time;
        };
        let whole = match body.split_once('.') {
            Some((whole, fraction)) => {
                if utc || fraction.is_empty() || !fraction.bytes().all(|b| b.is_ascii_digit()) {
                    return time;
                }
                whole
            }
            None => body,
        };
        if !whole.bytes().all(|b| b.is_ascii_digit()) {
            return time;
        }
        let length = whole.len();
        let plausible = if utc {
            length == 10 || length == 12
        } else {
            length == 10 || length == 12 || length == 14
        };
        if !plausible {
            return time;
        }
        let field = |start: usize, len: usize| -> u32 {
            whole[start..start + len].parse::<u32>().unwrap_or(0)
        };
        let (year, month, day, hour, minute, second) = if utc {
            let short_year = field(0, 2);
            let year = if short_year >= 50 {
                1900 + short_year as i32
            } else {
                2000 + short_year as i32
            };
            (
                year,
                field(2, 2),
                field(4, 2),
                field(6, 2),
                field(8, 2),
                if length >= 12 { field(10, 2) } else { 0 },
            )
        } else {
            (
                field(0, 4) as i32,
                field(4, 2),
                field(6, 2),
                field(8, 2),
                if length >= 12 { field(10, 2) } else { 0 },
                if length >= 14 { field(12, 2) } else { 0 },
            )
        };
        if !(1..=12).contains(&month)
            || !(1..=31).contains(&day)
            || hour > 23
            || minute > 59
            || second > 60
        {
            return time;
        }
        time.year = year;
        time.month = month;
        time.day = day;
        time.hour = hour;
        time.minute = minute;
        time.second = second;
        time.parsed = true;
        time
    }

    /// Whether the broken-down fields could be filled.
    pub fn parsed(&self) -> bool {
        self.parsed
    }

    /// Milliseconds since the Unix epoch, or `None` when unparsed.
    ///
    /// A leap second (60) is clamped to 59 so the value stays monotonic.
    pub fn epoch_millis(&self) -> Option<i64> {
        if !self.parsed {
            return None;
        }
        let days = days_from_civil(self.year as i64, self.month, self.day);
        let seconds = days * 86_400
            + self.hour as i64 * 3_600
            + self.minute as i64 * 60
            + self.second.min(59) as i64;
        Some(seconds * 1000)
    }
}

impl fmt::Display for CertificateTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.parsed {
            write!(
                f,
                "{:04}-{:02}-{:02} {:02}:{:02}:{:02} UTC",
                self.year, self.month, self.day, self.hour, self.minute, self.second
            )
        } else {
            f.write_str(&self.raw)
        }
    }
}

/// Days since 1970-01-01 for a civil date (Howard Hinnant's algorithm).
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month_prime = (month as i64 + 9) % 12;
    let day_of_year = (153 * month_prime + 2) / 5 + day as i64 - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// Validity window of a certificate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Validity {
    /// `notBefore`.
    pub not_before: CertificateTime,
    /// `notAfter`.
    pub not_after: CertificateTime,
}

/// An X.509 certificate with the fields the signing UI shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Certificate {
    /// Certificate version: 1, 2 or 3.
    pub version: u8,
    /// Serial number as uppercase hex.
    pub serial: String,
    /// Algorithm the CA used for this certificate's signature.
    pub signature_algorithm: AlgorithmIdentifier,
    /// Who issued the certificate.
    pub issuer: DistinguishedName,
    /// When it is valid.
    pub validity: Validity,
    /// Who the certificate belongs to.
    pub subject: DistinguishedName,
    /// Algorithm of the public key.
    pub public_key_algorithm: AlgorithmIdentifier,
    /// Size of the subject public key in bits.
    pub public_key_bits: usize,
}

impl Certificate {
    /// Whether `notAfter` has passed at the given Unix time in milliseconds.
    ///
    /// An unparseable `notAfter` is never treated as expired.
    pub fn is_expired_at(&self, epoch_ms: i64) -> bool {
        self.validity
            .not_after
            .epoch_millis()
            .is_some_and(|end| epoch_ms > end)
    }

    /// One-line description for the signature details pane.
    pub fn summary(&self) -> String {
        format!(
            "v{} {} - issued by {}, valid {} to {}",
            self.version,
            self.subject.display(),
            self.issuer.display(),
            self.validity.not_before,
            self.validity.not_after
        )
    }
}

/// Parse a DER X.509 certificate.
pub fn parse_certificate(der: &[u8]) -> Result<Certificate, CertError> {
    let mut outer = Der::new(der);
    let mut certificate = outer.sequence()?;
    let mut tbs = certificate.sequence()?;
    let version = if tbs.peek_tag() == Some(TAG_CONTEXT_0) {
        let inner = tbs.expect(TAG_CONTEXT_0)?;
        let mut version_der = Der::new(inner);
        let value = version_der.read_integer()?;
        // Only v1..v3 exist; anything larger is clamped rather than trusted.
        (integer_u64(value).unwrap_or(0).min(2) as u8) + 1
    } else {
        1
    };
    let serial = hex_upper(tbs.read_integer()?);
    let signature_algorithm = parse_algorithm(&mut tbs)?;
    let issuer = parse_name(&mut tbs)?;
    let validity = parse_validity(&mut tbs)?;
    let subject = parse_name(&mut tbs)?;
    let (public_key_algorithm, public_key_bits) = parse_subject_public_key_info(&mut tbs)?;
    Ok(Certificate {
        version,
        serial,
        signature_algorithm,
        issuer,
        validity,
        subject,
        public_key_algorithm,
        public_key_bits,
    })
}

/// Read one `AlgorithmIdentifier` (OID plus ignored parameters).
fn parse_algorithm(der: &mut Der<'_>) -> Result<AlgorithmIdentifier, CertError> {
    let mut sequence = der.sequence()?;
    let oid = sequence.read_oid()?;
    Ok(AlgorithmIdentifier {
        name: algorithm_name(&oid),
        oid,
    })
}

/// Read an X.500 `Name` (a SEQUENCE of RDNs).
fn parse_name(der: &mut Der<'_>) -> Result<DistinguishedName, CertError> {
    let mut sequence = der.sequence()?;
    let mut attributes = Vec::new();
    while !sequence.is_empty() {
        let mut set = sequence.set()?;
        while !set.is_empty() {
            let mut pair = set.sequence()?;
            let oid = pair.read_oid()?;
            let value = read_directory_string(&mut pair)?;
            attributes.push(NameAttribute {
                label: attribute_label(&oid),
                oid,
                value,
            });
        }
    }
    Ok(DistinguishedName { attributes })
}

/// Read one string value of an `AttributeTypeAndValue`.
fn read_directory_string(der: &mut Der<'_>) -> Result<String, CertError> {
    let tlv = der.tlv()?;
    Ok(decode_directory_string(tlv.tag, tlv.value))
}

/// Decode the string types X.509 names use.
fn decode_directory_string(tag: u8, value: &[u8]) -> String {
    match tag {
        // BMPString: UTF-16BE code units.
        0x1E => {
            let units: Vec<u16> = value
                .chunks_exact(2)
                .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
                .collect();
            String::from_utf16_lossy(&units)
        }
        // UniversalString: UTF-32BE code points.
        0x1C => {
            let mut out = String::new();
            for chunk in value.chunks_exact(4) {
                let code = u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                out.push(char::from_u32(code).unwrap_or('\u{FFFD}'));
            }
            out
        }
        // TeletexString: treated as Latin-1, the common approximation.
        0x14 => value.iter().map(|&byte| byte as char).collect(),
        // UTF8String, PrintableString, IA5String and anything else: lossy UTF-8.
        _ => String::from_utf8_lossy(value).into_owned(),
    }
}

/// Read `Validity ::= SEQUENCE { notBefore Time, notAfter Time }`.
fn parse_validity(der: &mut Der<'_>) -> Result<Validity, CertError> {
    let mut sequence = der.sequence()?;
    let not_before = sequence.read_time()?;
    let not_after = sequence.read_time()?;
    Ok(Validity {
        not_before,
        not_after,
    })
}

/// Read `SubjectPublicKeyInfo ::= SEQUENCE { algorithm, subjectPublicKey BIT STRING }`.
fn parse_subject_public_key_info(
    der: &mut Der<'_>,
) -> Result<(AlgorithmIdentifier, usize), CertError> {
    let mut sequence = der.sequence()?;
    let algorithm = parse_algorithm(&mut sequence)?;
    let bits = sequence.expect(TAG_BIT_STRING)?;
    let key_bits = match bits.split_first() {
        // Clamp instead of subtracting: hostile DER can declare unused bits
        // without any key byte, and that must not underflow.
        Some((unused, body)) => (body.len() * 8).saturating_sub((*unused as usize).min(7)),
        None => 0,
    };
    Ok((algorithm, key_bits))
}

/// Uppercase hex of a byte string.
fn hex_upper(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02X}")).collect()
}

/// Interpret INTEGER bytes as a `u64`, `None` on overflow.
fn integer_u64(bytes: &[u8]) -> Option<u64> {
    let mut value: u64 = 0;
    for &byte in bytes {
        if value > (u64::MAX >> 8) {
            return None;
        }
        value = (value << 8) | byte as u64;
    }
    Some(value)
}

// ---------------------------------------------------------------------------
// PKCS#7 SignedData
// ---------------------------------------------------------------------------

/// The parts of a PKCS#7 `SignedData` block a v1 signature carries.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SignedData {
    /// Outer content type OID, normally `1.2.840.113549.1.7.2` (signedData).
    pub content_type: String,
    /// Content type of the signed payload, normally data.
    pub encapsulated_content_type: Option<String>,
    /// Digest algorithms the signers may use.
    pub digest_algorithms: Vec<AlgorithmIdentifier>,
    /// Certificates embedded in the block, in encoding order.
    pub certificates: Vec<Certificate>,
    /// Embedded certificate structures that could not be parsed.
    pub skipped_certificates: usize,
    /// Digest algorithm of each `SignerInfo`.
    pub signer_digest_algorithms: Vec<AlgorithmIdentifier>,
    /// Signature algorithm of each `SignerInfo`.
    pub signer_signature_algorithms: Vec<AlgorithmIdentifier>,
}

/// Parse a PKCS#7 `ContentInfo` wrapping `SignedData` (a `.RSA`/`.DSA`/`.EC` file).
pub fn parse_pkcs7(der: &[u8]) -> Result<SignedData, CertError> {
    let mut outer = Der::new(der);
    let mut content_info = outer.sequence()?;
    let content_type = content_info.read_oid()?;
    let content = content_info.expect(TAG_CONTEXT_0)?;
    let mut signed_der = Der::new(content);
    let mut signed_data = signed_der.sequence()?;

    let _version = signed_data.read_integer()?;
    let digest_set = signed_data.set()?;
    let mut digest_algorithms = Vec::new();
    let mut digest_der = digest_set;
    while !digest_der.is_empty() {
        digest_algorithms.push(parse_algorithm(&mut digest_der)?);
    }
    let mut encapsulated = signed_data.sequence()?;
    let encapsulated_content_type = if encapsulated.is_empty() {
        None
    } else {
        Some(encapsulated.read_oid()?)
    };

    let mut signed = SignedData {
        content_type,
        encapsulated_content_type,
        digest_algorithms,
        ..SignedData::default()
    };
    while !signed_data.is_empty() {
        let tlv = signed_data.tlv()?;
        match tlv.tag {
            TAG_CONTEXT_0 => {
                // certificates [0] IMPLICIT SET OF Certificate
                let mut certificates = Der::new(tlv.value);
                while !certificates.is_empty() {
                    let element = certificates.tlv()?;
                    if element.tag != TAG_SEQUENCE {
                        continue;
                    }
                    match parse_certificate(element.raw) {
                        Ok(certificate) => signed.certificates.push(certificate),
                        Err(_) => signed.skipped_certificates += 1,
                    }
                }
            }
            TAG_CONTEXT_1 => {
                // crls [1] IMPLICIT: not needed for signature display.
            }
            TAG_SET => {
                let mut signers = Der::new(tlv.value);
                while !signers.is_empty() {
                    parse_signer_info(
                        &mut signers,
                        &mut signed.signer_digest_algorithms,
                        &mut signed.signer_signature_algorithms,
                    )?;
                }
            }
            _ => {}
        }
    }
    Ok(signed)
}

/// Read one `SignerInfo`, collecting its two algorithms.
fn parse_signer_info(
    der: &mut Der<'_>,
    digest_algorithms: &mut Vec<AlgorithmIdentifier>,
    signature_algorithms: &mut Vec<AlgorithmIdentifier>,
) -> Result<(), CertError> {
    let mut signer = der.sequence()?;
    let _version = signer.read_integer()?;
    // sid is either issuerAndSerialNumber SEQUENCE or [0] subjectKeyIdentifier.
    if signer.peek_tag() == Some(TAG_CONTEXT_0) {
        let _ = signer.tlv()?;
    } else {
        let _ = signer.sequence()?;
    }
    digest_algorithms.push(parse_algorithm(&mut signer)?);
    // authenticatedAttributes [0] OPTIONAL
    if signer.peek_tag() == Some(TAG_CONTEXT_0) {
        let _ = signer.tlv()?;
    }
    signature_algorithms.push(parse_algorithm(&mut signer)?);
    let _encrypted_digest = signer.expect(TAG_OCTET_STRING)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Whole-APK v1 report
// ---------------------------------------------------------------------------

/// One signer of the v1 signature: its `.SF` and block file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SignerReport {
    /// Path of the `.SF` file.
    pub sf_name: String,
    /// Path of the matching `.RSA`/`.DSA`/`.EC` block, when present.
    pub block_name: Option<String>,
    /// Certificates embedded in the block.
    pub certificates: Vec<Certificate>,
    /// Per-entry sections declared in the `.SF`.
    pub section_count: usize,
    /// `.SF` sections naming an entry the manifest does not sign.
    pub missing_from_manifest: Vec<String>,
}

/// Result of inspecting the `META-INF` signature files of an APK.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct V1Report {
    /// Whether `META-INF/MANIFEST.MF` exists.
    pub manifest_present: bool,
    /// Number of sections in the manifest.
    pub manifest_entries: usize,
    /// Number of non-directory entries outside `META-INF/`.
    pub content_entries: usize,
    /// APK entries the manifest does not cover (unsigned).
    pub unsigned_entries: Vec<String>,
    /// Manifest entries whose file is not in the APK.
    pub missing_from_apk: Vec<String>,
    /// One report per `.SF` signer.
    pub signers: Vec<SignerReport>,
    /// Every digest algorithm seen, sorted and deduplicated.
    pub digest_algorithms: Vec<String>,
    /// Human-readable problems, in discovery order.
    pub problems: Vec<String>,
}

impl V1Report {
    /// Whether the APK carries a manifest and at least one signer with a block.
    pub fn is_signed(&self) -> bool {
        self.manifest_present
            && self
                .signers
                .iter()
                .any(|signer| signer.block_name.is_some())
    }

    /// Whether every content entry is covered by the manifest.
    pub fn is_complete(&self) -> bool {
        self.manifest_present && !self.signers.is_empty() && self.unsigned_entries.is_empty()
    }

    /// One-line summary for a status bar.
    pub fn summary(&self) -> String {
        format!(
            "v1 signature: {} signer(s), {} signed entr{}, {} unsigned, {} problem(s)",
            self.signers.len(),
            self.manifest_entries,
            if self.manifest_entries == 1 { "y" } else { "ies" },
            self.unsigned_entries.len(),
            self.problems.len()
        )
    }
}

/// Inspect the `META-INF` files of an APK from its entry list.
///
/// `entries` is `(path, bytes)` in ZIP order, as produced by the central
/// directory reader; ZIP handling stays in `apkentries`/`entryextract`. Paths
/// under `META-INF/` are matched case-insensitively (as Android's v1 verifier
/// effectively does), everything else exactly.
pub fn inspect_v1(entries: &[(&str, &[u8])]) -> V1Report {
    let mut report = V1Report::default();

    let manifest = match find_entry(entries, MANIFEST_PATH) {
        Some(bytes) => {
            report.manifest_present = true;
            parse_manifest(&String::from_utf8_lossy(bytes))
        }
        None => {
            report
                .problems
                .push(format!("{MANIFEST_PATH} is missing"));
            Manifest::default()
        }
    };
    report.manifest_entries = manifest.entries.len();

    let manifest_names: HashSet<&str> =
        manifest.entries.iter().map(|entry| entry.name.as_str()).collect();
    let zip_names: HashSet<&str> = entries.iter().map(|(path, _)| *path).collect();

    // Content entries: files outside META-INF/ (directories end with '/').
    let content: Vec<&str> = entries
        .iter()
        .map(|(path, _)| *path)
        .filter(|path| !path.ends_with('/') && !is_meta_inf(path))
        .collect();
    report.content_entries = content.len();
    for path in &content {
        if !manifest_names.contains(path) {
            report.unsigned_entries.push((*path).to_string());
        }
    }
    for name in &manifest_names {
        if !zip_names.contains(name) {
            report.missing_from_apk.push((*name).to_string());
        }
    }

    let mut algorithms: Vec<String> = Vec::new();
    for digest in manifest.main.digests() {
        push_algorithm(&mut algorithms, &digest.algorithm);
    }
    for entry in &manifest.entries {
        for digest in entry.attributes.digests() {
            push_algorithm(&mut algorithms, &digest.algorithm);
        }
    }

    // Signature files are direct children of META-INF/ with a .SF extension.
    let mut sf_files: Vec<(&str, &[u8])> = entries
        .iter()
        .filter(|(path, _)| {
            is_direct_meta_inf_child(path) && has_extension(path, "SF")
        })
        .map(|(path, bytes)| (*path, *bytes))
        .collect();
    sf_files.sort_by(|left, right| left.0.cmp(right.0));
    if sf_files.is_empty() && report.manifest_present {
        report
            .problems
            .push("no META-INF/*.SF signature file".to_string());
    }

    for (sf_path, sf_bytes) in sf_files {
        let signature = parse_signature_file(&String::from_utf8_lossy(sf_bytes));
        for digest in signature
            .manifest_digests
            .iter()
            .chain(&signature.main_attributes_digests)
            .chain(signature.sections.iter().flat_map(|section| &section.digests))
        {
            push_algorithm(&mut algorithms, &digest.algorithm);
        }
        let sf_names: HashSet<&str> = signature
            .sections
            .iter()
            .map(|section| section.name.as_str())
            .collect();
        let missing_from_manifest: Vec<String> = sf_names
            .iter()
            .filter(|name| !manifest_names.contains(**name))
            .map(|name| (*name).to_string())
            .collect();
        let uncovered: usize = manifest
            .entries
            .iter()
            .filter(|entry| !sf_names.contains(entry.name.as_str()))
            .count();

        let mut signer = SignerReport {
            sf_name: sf_path.to_string(),
            section_count: signature.sections.len(),
            missing_from_manifest,
            ..SignerReport::default()
        };
        if signature.manifest_digests.is_empty() {
            report.problems.push(format!(
                "{sf_path}: no *-Digest-Manifest attribute"
            ));
        }
        if uncovered > 0 {
            report.problems.push(format!(
                "{sf_path}: {uncovered} manifest entr{} not signed by this file",
                if uncovered == 1 { "y is" } else { "ies are" }
            ));
        }

        let stem = root_stem(sf_path);
        let block = ["RSA", "DSA", "EC"].iter().find_map(|extension| {
            let wanted = format!("META-INF/{stem}.{extension}");
            entries
                .iter()
                .find(|(path, _)| path.eq_ignore_ascii_case(&wanted))
                .map(|(path, bytes)| (*path, *bytes))
        });
        match block {
            Some((block_path, block_bytes)) => {
                signer.block_name = Some(block_path.to_string());
                match parse_pkcs7(block_bytes) {
                    Ok(signed) => signer.certificates = signed.certificates,
                    Err(error) => report.problems.push(format!(
                        "{block_path}: cannot parse PKCS#7 signature block: {error}"
                    )),
                }
            }
            None => report.problems.push(format!(
                "{sf_path}: no matching .RSA/.DSA/.EC signature block"
            )),
        }
        report.signers.push(signer);
    }

    for algorithm in &algorithms {
        if is_weak_digest_algorithm(algorithm) {
            report
                .problems
                .push(format!("{algorithm} is a weak digest algorithm"));
        }
    }
    algorithms.sort();
    algorithms.dedup();
    report.digest_algorithms = algorithms;
    report
}

/// Append an algorithm name once, keeping first-seen order.
fn push_algorithm(algorithms: &mut Vec<String>, algorithm: &str) {
    if !algorithms.iter().any(|known| known == algorithm) {
        algorithms.push(algorithm.to_string());
    }
}

/// Find one entry by (case-insensitive) META-INF path.
fn find_entry<'a>(entries: &[(&'a str, &'a [u8])], name: &str) -> Option<&'a [u8]> {
    entries
        .iter()
        .find(|(path, _)| path.eq_ignore_ascii_case(name))
        .map(|(_, bytes)| *bytes)
}

/// Whether a path lives under `META-INF/`.
fn is_meta_inf(path: &str) -> bool {
    path.get(..META_INF_PREFIX.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(META_INF_PREFIX))
}

/// Whether a path is a direct file child of `META-INF/`.
fn is_direct_meta_inf_child(path: &str) -> bool {
    if !is_meta_inf(path) {
        return false;
    }
    let rest = &path[META_INF_PREFIX.len()..];
    !rest.is_empty() && !rest.contains('/') && !rest.contains('\\') && !rest.ends_with('/')
}

/// File extension, ASCII case-insensitive comparison.
fn has_extension(path: &str, extension: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, found)| found.eq_ignore_ascii_case(extension))
}

/// File name stem without its extension (`META-INF/CERT.SF` -> `CERT`).
fn root_stem(path: &str) -> &str {
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
    file.rsplit_once('.').map_or(file, |(stem, _)| stem)
}

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// Why a certificate or PKCS#7 block could not be parsed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CertError {
    /// A read ran past the end of the input.
    Truncated {
        /// Byte offset where the element starts.
        offset: usize,
    },
    /// High-tag-number form is not used by X.509 and is not supported.
    UnsupportedTag {
        /// Byte offset of the tag.
        offset: usize,
        /// The tag byte.
        tag: u8,
    },
    /// BER indefinite length is not DER.
    IndefiniteLength {
        /// Byte offset of the length.
        offset: usize,
    },
    /// A length does not fit this platform or exceeds the input.
    LengthOverflow {
        /// Byte offset of the length.
        offset: usize,
    },
    /// The tag at this position was not the one the grammar requires.
    UnexpectedTag {
        /// Byte offset of the tag.
        offset: usize,
        /// Tag the grammar expects.
        expected: u8,
        /// Tag actually found.
        found: u8,
    },
    /// An OBJECT IDENTIFIER is empty or unfinished.
    BadOid {
        /// Byte offset of the OID.
        offset: usize,
    },
    /// A time value is not valid ASCII or not an accepted form.
    BadTime {
        /// Byte offset of the time.
        offset: usize,
    },
}

impl fmt::Display for CertError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CertError::Truncated { offset } => {
                write!(f, "truncated DER at byte {offset}")
            }
            CertError::UnsupportedTag { offset, tag } => {
                write!(f, "unsupported DER tag 0x{tag:02X} at byte {offset}")
            }
            CertError::IndefiniteLength { offset } => {
                write!(f, "indefinite length at byte {offset} is not DER")
            }
            CertError::LengthOverflow { offset } => {
                write!(f, "DER length at byte {offset} does not fit the input")
            }
            CertError::UnexpectedTag {
                offset,
                expected,
                found,
            } => write!(
                f,
                "expected DER tag 0x{expected:02X} at byte {offset}, found 0x{found:02X}"
            ),
            CertError::BadOid { offset } => {
                write!(f, "malformed OBJECT IDENTIFIER at byte {offset}")
            }
            CertError::BadTime { offset } => {
                write!(f, "malformed time value at byte {offset}")
            }
        }
    }
}

impl std::error::Error for CertError {}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    // ---- DER encoding helpers -------------------------------------------

    fn tlv(tag: u8, value: &[u8]) -> Vec<u8> {
        let mut out = vec![tag];
        let length = value.len();
        if length < 0x80 {
            out.push(length as u8);
        } else if length <= 0xFF {
            out.push(0x81);
            out.push(length as u8);
        } else if length <= 0xFFFF {
            out.push(0x82);
            out.push((length >> 8) as u8);
            out.push(length as u8);
        } else {
            out.push(0x83);
            out.push((length >> 16) as u8);
            out.push((length >> 8) as u8);
            out.push(length as u8);
        }
        out.extend_from_slice(value);
        out
    }

    fn concat(parts: &[&[u8]]) -> Vec<u8> {
        let mut out = Vec::new();
        for part in parts {
            out.extend_from_slice(part);
        }
        out
    }

    fn seq(parts: &[&[u8]]) -> Vec<u8> {
        tlv(TAG_SEQUENCE, &concat(parts))
    }

    fn set(parts: &[&[u8]]) -> Vec<u8> {
        tlv(TAG_SET, &concat(parts))
    }

    fn int(bytes: &[u8]) -> Vec<u8> {
        tlv(TAG_INTEGER, bytes)
    }

    fn oid(bytes: &[u8]) -> Vec<u8> {
        tlv(TAG_OID, bytes)
    }

    fn null() -> Vec<u8> {
        vec![0x05, 0x00]
    }

    fn utf8(value: &str) -> Vec<u8> {
        tlv(0x0C, value.as_bytes())
    }

    fn printable(value: &str) -> Vec<u8> {
        tlv(0x13, value.as_bytes())
    }

    fn bitstring(bytes: &[u8]) -> Vec<u8> {
        tlv(TAG_BIT_STRING, bytes)
    }

    fn octet(bytes: &[u8]) -> Vec<u8> {
        tlv(TAG_OCTET_STRING, bytes)
    }

    fn utctime(value: &str) -> Vec<u8> {
        tlv(TAG_UTC_TIME, value.as_bytes())
    }

    fn gentime(value: &str) -> Vec<u8> {
        tlv(TAG_GENERALIZED_TIME, value.as_bytes())
    }

    fn alg(oid_bytes: &[u8]) -> Vec<u8> {
        seq(&[&oid(oid_bytes), &null()])
    }

    fn rdn(oid_bytes: &[u8], value: &[u8]) -> Vec<u8> {
        set(&[&seq(&[&oid(oid_bytes), value])])
    }

    fn name(rdns: &[Vec<u8>]) -> Vec<u8> {
        let refs: Vec<&[u8]> = rdns.iter().map(|rdn| rdn.as_slice()).collect();
        seq(&refs)
    }

    // OID content octets.
    const CN: &[u8] = &[0x55, 0x04, 0x03];
    const O: &[u8] = &[0x55, 0x04, 0x0A];
    const C: &[u8] = &[0x55, 0x04, 0x06];
    const RSA: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x01];
    const SHA256_RSA: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x0B];
    const SHA256: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01];
    const SIGNED_DATA: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x07, 0x02];
    const PKCS7_DATA: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x07, 0x01];

    /// Build a certificate; `version` is the raw v3 value (2) or `None` for v1.
    fn certificate(
        subject_value: &[u8],
        not_before: &[u8],
        not_after: &[u8],
        version: Option<u8>,
    ) -> Vec<u8> {
        let issuer = name(&[
            rdn(C, &printable("US")),
            rdn(O, &utf8("Android")),
            rdn(CN, &utf8("Android Debug")),
        ]);
        let subject = name(&[rdn(CN, subject_value)]);
        let validity = seq(&[not_before, not_after]);
        let spki = seq(&[&alg(RSA), &bitstring(&[0, 0x30, 0x82, 0x01, 0x0A, 0x00])]);
        let mut parts: Vec<Vec<u8>> = Vec::new();
        if let Some(value) = version {
            parts.push(tlv(0xA0, &int(&[value])));
        }
        parts.push(int(&[0x12, 0x34, 0x56, 0x78]));
        parts.push(alg(SHA256_RSA));
        parts.push(issuer);
        parts.push(validity);
        parts.push(subject);
        parts.push(spki);
        let refs: Vec<&[u8]> = parts.iter().map(|part| part.as_slice()).collect();
        let tbs = seq(&refs);
        seq(&[&tbs, &alg(SHA256_RSA), &bitstring(&[0, 0xAA, 0xBB])])
    }

    fn sample_certificate() -> Vec<u8> {
        // 2053 does not fit UTCTime's 1950-2049 window, so it uses
        // GeneralizedTime, exactly like a real 30-year debug certificate.
        certificate(
            &utf8("Android Debug"),
            &utctime("230101000000Z"),
            &gentime("20530101000000Z"),
            Some(2),
        )
    }

    /// Wrap a certificate in a PKCS#7 SignedData block.
    fn pkcs7(certificate: &[u8]) -> Vec<u8> {
        let issuer_and_serial = seq(&[&name(&[rdn(CN, &utf8("signer"))]), &int(&[1])]);
        let signer_info = seq(&[
            &int(&[1]),
            &issuer_and_serial,
            &alg(SHA256),
            &alg(SHA256_RSA),
            &octet(&[0xDE, 0xAD, 0xBE, 0xEF]),
        ]);
        let signed_data = seq(&[
            &int(&[1]),
            &set(&[&alg(SHA256)]),
            &seq(&[&oid(PKCS7_DATA)]),
            &tlv(0xA0, certificate),
            &set(&[&signer_info]),
        ]);
        seq(&[&oid(SIGNED_DATA), &tlv(0xA0, &signed_data)])
    }

    const SAMPLE_MANIFEST: &str = "Manifest-Version: 1.0\r\n\
        Created-By: 1.0 (Android)\r\n\
        \r\n\
        Name: classes.dex\r\n\
        SHA-256-Digest: Y2xhc3Nlcw==\r\n\
        \r\n\
        Name: res/layout/main.xml\r\n\
        SHA-256-Digest: bWFpbg==\r\n\
        \r\n";

    const SAMPLE_SF: &str = "Signature-Version: 1.0\r\n\
        Created-By: 1.0 (Android SignApk)\r\n\
        SHA-256-Digest-Manifest: d2hvbGU=\r\n\
        SHA-256-Digest-Manifest-Main-Attributes: bWFpbg==\r\n\
        \r\n\
        Name: classes.dex\r\n\
        SHA-256-Digest: eHl6\r\n\
        \r\n\
        Name: res/layout/main.xml\r\n\
        SHA-256-Digest: YWJj\r\n\
        \r\n";

    // ---- manifest parsing ---------------------------------------------

    #[test]
    fn manifest_parses_main_section_and_entries() {
        let manifest = parse_manifest(SAMPLE_MANIFEST);
        assert_eq!(manifest.main.get("Manifest-Version"), Some("1.0"));
        assert_eq!(manifest.main.get("Created-By"), Some("1.0 (Android)"));
        assert_eq!(manifest.names(), vec!["classes.dex", "res/layout/main.xml"]);
        assert_eq!(manifest.malformed_sections, 0);
        let entry = manifest.entry("classes.dex").unwrap();
        assert_eq!(entry.attributes.get("SHA-256-Digest"), Some("Y2xhc3Nlcw=="));
        assert!(manifest.entry("missing").is_none());
    }

    #[test]
    fn attribute_lookup_is_case_insensitive() {
        let manifest = parse_manifest("Manifest-Version: 1.0\n\nName: a.txt\nsha1-DIGEST: x\n");
        assert_eq!(manifest.main.get("manifest-version"), Some("1.0"));
        let entry = manifest.entry("a.txt").unwrap();
        assert_eq!(entry.attributes.get("Sha1-Digest"), Some("x"));
    }

    #[test]
    fn continuation_lines_are_unfolded() {
        let text = "Manifest-Version: 1.0\nLong-Attribute: abc\n def\n ghi\n\nName: a\n";
        let manifest = parse_manifest(text);
        assert_eq!(manifest.main.get("Long-Attribute"), Some("abcdefghi"));
    }

    #[test]
    fn lone_carriage_returns_are_stripped() {
        let manifest = parse_manifest("Manifest-Version: 1.0\r\n\r\nName: x\r\n");
        assert_eq!(manifest.main.get("Manifest-Version"), Some("1.0"));
        assert_eq!(manifest.names(), vec!["x"]);
    }

    #[test]
    fn lines_without_a_colon_are_ignored() {
        let manifest = parse_manifest("garbage line\nManifest-Version: 1.0\n\nName: a\n");
        assert_eq!(manifest.main.get("Manifest-Version"), Some("1.0"));
        assert_eq!(manifest.names(), vec!["a"]);
    }

    #[test]
    fn values_keep_embedded_colons() {
        let manifest = parse_manifest("Created-By: 1.0 (x: y)\n");
        assert_eq!(manifest.main.get("Created-By"), Some("1.0 (x: y)"));
    }

    #[test]
    fn sections_without_a_name_are_counted_malformed() {
        let manifest = parse_manifest("Manifest-Version: 1.0\n\nDigest: abc\n\nName: ok\n");
        assert_eq!(manifest.malformed_sections, 1);
        assert_eq!(manifest.names(), vec!["ok"]);
    }

    #[test]
    fn empty_manifest_is_empty() {
        let manifest = parse_manifest("");
        assert!(manifest.main.is_empty());
        assert!(manifest.entries.is_empty());
        assert_eq!(manifest.malformed_sections, 0);
    }

    #[test]
    fn duplicate_entry_names_are_kept_in_order() {
        let manifest = parse_manifest(
            "Manifest-Version: 1.0\n\nName: a\nSHA-256-Digest: 1\n\nName: a\nSHA-256-Digest: 2\n",
        );
        assert_eq!(manifest.entries.len(), 2);
        assert_eq!(manifest.entry("a").unwrap().attributes.get("SHA-256-Digest"), Some("1"));
    }

    #[test]
    fn manifest_digests_name_algorithm_and_kind() {
        let manifest = parse_manifest(
            "Manifest-Version: 1.0\n\nName: a\nSHA-256-Digest: one\nSHA1-Digest: two\n",
        );
        let digests = manifest.entry("a").unwrap().attributes.digests();
        assert_eq!(digests.len(), 2);
        assert_eq!(digests[0].algorithm, "SHA-256");
        assert_eq!(digests[0].kind, DigestKind::Entry);
        assert!(!digests[0].is_weak());
        assert_eq!(digests[1].algorithm, "SHA1");
        assert!(digests[1].is_weak());
    }

    #[test]
    fn digest_suffixes_are_distinguished() {
        let attributes = split_sections(
            "SHA-256-Digest-Manifest-Main-Attributes: a\nSHA-256-Digest-Manifest: b\nSHA-256-Digest: c\n",
        )
        .remove(0);
        let digests = attributes.digests();
        assert_eq!(digests.len(), 3);
        assert_eq!(digests[0].kind, DigestKind::ManifestMain);
        assert_eq!(digests[1].kind, DigestKind::Manifest);
        assert_eq!(digests[2].kind, DigestKind::Entry);
        assert!(digests.iter().all(|digest| digest.algorithm == "SHA-256"));
    }

    #[test]
    fn weak_algorithms_are_normalized() {
        for weak in ["SHA1", "SHA-1", "sha1", "MD5", "md5"] {
            assert!(is_weak_digest_algorithm(weak), "{weak} should be weak");
        }
        for strong in ["SHA-256", "SHA-512", "SHA-384", "SHA3-256"] {
            assert!(!is_weak_digest_algorithm(strong), "{strong} should be strong");
        }
    }

    // ---- signature file parsing ---------------------------------------

    #[test]
    fn signature_file_parses_header_and_sections() {
        let file = parse_signature_file(SAMPLE_SF);
        assert_eq!(file.version.as_deref(), Some("1.0"));
        assert_eq!(file.created_by.as_deref(), Some("1.0 (Android SignApk)"));
        assert_eq!(file.manifest_digests.len(), 1);
        assert_eq!(file.manifest_digests[0].value, "d2hvbGU=");
        assert_eq!(file.manifest_digests[0].kind, DigestKind::Manifest);
        assert_eq!(file.main_attributes_digests.len(), 1);
        assert_eq!(file.main_attributes_digests[0].kind, DigestKind::ManifestMain);
        assert_eq!(file.sections.len(), 2);
        assert_eq!(file.sections[0].name, "classes.dex");
        assert_eq!(file.sections[0].digests[0].kind, DigestKind::Entry);
        assert_eq!(file.algorithms(), vec!["SHA-256"]);
    }

    #[test]
    fn signature_file_without_header_is_empty() {
        let file = parse_signature_file("");
        assert_eq!(file, SignatureFile::default());
        assert!(file.algorithms().is_empty());
    }

    #[test]
    fn signature_file_ignores_nameless_sections() {
        let file = parse_signature_file("Signature-Version: 1.0\n\nSHA-256-Digest: x\n");
        assert!(file.sections.is_empty());
    }

    // ---- OIDs and names -------------------------------------------------

    #[test]
    fn oids_decode_multi_byte_arcs() {
        let encoded = oid(SHA256_RSA);
        let mut der = Der::new(&encoded);
        assert_eq!(der.read_oid().unwrap(), "1.2.840.113549.1.1.11");
        let encoded = oid(&[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01]);
        let mut der = Der::new(&encoded);
        assert_eq!(der.read_oid().unwrap(), "2.16.840.1.101.3.4.2.1");
        // First arc encoding: 0.x, 1.x and 2.x.
        let encoded = oid(&[0x27]);
        let mut der = Der::new(&encoded);
        assert_eq!(der.read_oid().unwrap(), "0.39");
        let encoded = oid(&[0x4F]);
        let mut der = Der::new(&encoded);
        assert_eq!(der.read_oid().unwrap(), "1.39");
        let encoded = oid(&[0x81, 0x00]);
        let mut der = Der::new(&encoded);
        assert_eq!(der.read_oid().unwrap(), "2.48");
    }

    #[test]
    fn malformed_oids_are_errors() {
        let encoded = oid(&[]);
        let mut der = Der::new(&encoded);
        assert!(der.read_oid().is_err());
        // Continuation bit on the last byte: an unfinished arc.
        let encoded = oid(&[0x2A, 0x86]);
        let mut der = Der::new(&encoded);
        assert!(der.read_oid().is_err());
        // Wrong tag.
        let encoded = int(&[1]);
        let mut der = Der::new(&encoded);
        assert!(der.read_oid().is_err());
    }

    #[test]
    fn distinguished_name_displays_most_specific_first() {
        let dn = DistinguishedName {
            attributes: vec![
                NameAttribute {
                    oid: "2.5.4.6".to_string(),
                    label: Some("C"),
                    value: "US".to_string(),
                },
                NameAttribute {
                    oid: "2.5.4.10".to_string(),
                    label: Some("O"),
                    value: "Android".to_string(),
                },
                NameAttribute {
                    oid: "2.5.4.3".to_string(),
                    label: Some("CN"),
                    value: "Debug, Key".to_string(),
                },
            ],
        };
        assert_eq!(dn.display(), "CN=Debug\\, Key, O=Android, C=US");
        assert_eq!(dn.get("C"), Some("US"));
        assert_eq!(dn.get("OU"), None);
    }

    #[test]
    fn unknown_name_attribute_prints_its_oid() {
        let dn = DistinguishedName {
            attributes: vec![NameAttribute {
                oid: "1.2.3.4".to_string(),
                label: None,
                value: "x".to_string(),
            }],
        };
        assert_eq!(dn.attributes[0].display_label(), "1.2.3.4");
        assert_eq!(dn.display(), "1.2.3.4=x");
    }

    // ---- certificate parsing -------------------------------------------

    #[test]
    fn parses_a_v3_certificate() {
        let certificate = parse_certificate(&sample_certificate()).unwrap();
        assert_eq!(certificate.version, 3);
        assert_eq!(certificate.serial, "12345678");
        assert_eq!(certificate.subject.get("CN"), Some("Android Debug"));
        assert_eq!(certificate.issuer.get("CN"), Some("Android Debug"));
        assert_eq!(certificate.issuer.get("O"), Some("Android"));
        assert_eq!(certificate.issuer.get("C"), Some("US"));
        assert_eq!(
            certificate.signature_algorithm.oid,
            "1.2.840.113549.1.1.11"
        );
        assert_eq!(certificate.signature_algorithm.label(), "SHA-256 with RSA");
        assert_eq!(certificate.public_key_algorithm.label(), "RSA");
        assert_eq!(certificate.public_key_bits, 5 * 8);
        assert_eq!(certificate.validity.not_before.year, 2023);
        assert_eq!(certificate.validity.not_after.year, 2053);
    }

    #[test]
    fn missing_version_tag_means_version_one() {
        let der = certificate(
            &utf8("Legacy"),
            &utctime("990101000000Z"),
            &utctime("000101000000Z"),
            None,
        );
        let certificate = parse_certificate(&der).unwrap();
        assert_eq!(certificate.version, 1);
        // UTCTime is windowed: 99 -> 1999, 00 -> 2000.
        assert_eq!(certificate.validity.not_before.year, 1999);
        assert_eq!(certificate.validity.not_after.year, 2000);
    }

    #[test]
    fn bmp_string_subject_decodes_utf16() {
        // "AB" as UTF-16BE.
        let bmp = tlv(0x1E, &[0x00, 0x41, 0x00, 0x42]);
        let der = certificate(&bmp, &utctime("230101000000Z"), &utctime("240101000000Z"), Some(2));
        let certificate = parse_certificate(&der).unwrap();
        assert_eq!(certificate.subject.get("CN"), Some("AB"));
    }

    #[test]
    fn long_form_lengths_are_read() {
        let long = "x".repeat(200);
        let der = certificate(
            &utf8(&long),
            &utctime("230101000000Z"),
            &utctime("240101000000Z"),
            Some(2),
        );
        let certificate = parse_certificate(&der).unwrap();
        assert_eq!(certificate.subject.get("CN"), Some(long.as_str()));
    }

    #[test]
    fn generalized_time_is_parsed() {
        let der = certificate(
            &utf8("Future"),
            &gentime("20500101000000Z"),
            &gentime("20510101000000Z"),
            Some(2),
        );
        let certificate = parse_certificate(&der).unwrap();
        assert!(certificate.validity.not_before.utc == false);
        assert_eq!(certificate.validity.not_before.year, 2050);
        assert_eq!(
            certificate.validity.not_before.epoch_millis(),
            Some(2_524_608_000_000)
        );
    }

    #[test]
    fn time_epoch_millis_matches_known_values() {
        let time = CertificateTime::parse("240101000000Z", true);
        assert_eq!(time.epoch_millis(), Some(1_704_067_200_000));
        assert_eq!(time.to_string(), "2024-01-01 00:00:00 UTC");
        let before_epoch = CertificateTime::parse("691231235959Z", true);
        assert_eq!(before_epoch.year, 1969);
        let leap = CertificateTime::parse("20000229000000Z", false);
        assert_eq!(leap.epoch_millis(), Some(951_782_400_000));
    }

    #[test]
    fn unparsed_time_keeps_raw_text() {
        let time = CertificateTime::parse("not-a-time", true);
        assert!(!time.parsed());
        assert_eq!(time.epoch_millis(), None);
        assert_eq!(time.to_string(), "not-a-time");
        // Offset forms are not silently treated as UTC.
        assert!(!CertificateTime::parse("2301010000+0100", true).parsed());
        // Out-of-range fields are rejected.
        assert!(!CertificateTime::parse("231301000000Z", true).parsed());
    }

    #[test]
    fn expiry_compares_against_not_after() {
        let certificate = parse_certificate(&sample_certificate()).unwrap();
        let end = certificate.validity.not_after.epoch_millis().unwrap();
        assert!(!certificate.is_expired_at(end));
        assert!(certificate.is_expired_at(end + 1));
        let unparsed = Certificate {
            validity: Validity {
                not_before: CertificateTime::parse("x", true),
                not_after: CertificateTime::parse("y", true),
            },
            ..certificate
        };
        assert!(!unparsed.is_expired_at(i64::MAX));
    }

    #[test]
    fn certificate_summary_names_subject_and_issuer() {
        let certificate = parse_certificate(&sample_certificate()).unwrap();
        let summary = certificate.summary();
        assert!(summary.starts_with("v3 CN=Android Debug"));
        assert!(summary.contains("issued by CN=Android Debug, O=Android, C=US"));
        assert!(summary.contains("2053-01-01 00:00:00 UTC"));
    }

    #[test]
    fn bit_string_with_unused_bits_and_no_body_does_not_underflow() {
        // A hostile SPKI can declare unused bits without any key byte; the
        // bit count must clamp to zero instead of underflowing usize.
        let spki = seq(&[&alg(RSA), &bitstring(&[0x05])]);
        let mut der = Der::new(&spki);
        let (algorithm, bits) = parse_subject_public_key_info(&mut der).unwrap();
        assert_eq!(algorithm.label(), "RSA");
        assert_eq!(bits, 0);

        // The normal case still subtracts the unused bits.
        let spki = seq(&[&alg(RSA), &bitstring(&[0x01, 0xFF])]);
        let mut der = Der::new(&spki);
        let (_, bits) = parse_subject_public_key_info(&mut der).unwrap();
        assert_eq!(bits, 7);
    }

    #[test]
    fn wrong_outer_tag_is_reported() {
        let error = parse_certificate(&int(&[1])).unwrap_err();
        assert!(matches!(error, CertError::UnexpectedTag { .. }));
        assert!(error.to_string().contains("expected DER tag 0x30"));
    }

    #[test]
    fn truncated_certificate_is_an_error() {
        assert!(matches!(
            parse_certificate(&[]),
            Err(CertError::Truncated { .. })
        ));
        let der = sample_certificate();
        // Cut inside the outer SEQUENCE value.
        assert!(parse_certificate(&der[..der.len() - 4]).is_err());
        // Only the outer TLV is complete, the inner SEQUENCE is not.
        let half = seq(&[&int(&[1])]);
        assert!(parse_certificate(&half).is_err());
    }

    #[test]
    fn indefinite_length_is_rejected() {
        let der = [0x30, 0x80, 0x02, 0x01, 0x01];
        // The error points at the start of the element with the bad length.
        assert_eq!(
            parse_certificate(&der),
            Err(CertError::IndefiniteLength { offset: 0 })
        );
    }

    #[test]
    fn oversized_length_is_rejected() {
        let der = [0x30, 0x84, 0xFF, 0xFF, 0xFF, 0xFF];
        assert!(matches!(
            parse_certificate(&der),
            Err(CertError::LengthOverflow { .. }) | Err(CertError::Truncated { .. })
        ));
    }

    #[test]
    fn high_tag_number_is_rejected() {
        let der = [0x1F, 0x01, 0x00];
        assert!(matches!(
            parse_certificate(&der),
            Err(CertError::UnsupportedTag { .. })
        ));
    }

    #[test]
    fn every_prefix_of_a_certificate_is_handled() {
        let der = sample_certificate();
        for length in 0..=der.len() {
            let _ = parse_certificate(&der[..length]);
        }
    }

    #[test]
    fn random_bytes_never_panic() {
        // Deterministic LCG keeps the test reproducible without a rand crate.
        let mut state: u64 = 0x0123_4567_89AB_CDEF;
        for length in 0..96usize {
            let mut bytes = Vec::with_capacity(length);
            for _ in 0..length {
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1);
                bytes.push((state >> 33) as u8);
            }
            let _ = parse_certificate(&bytes);
            let _ = parse_pkcs7(&bytes);
            let text = String::from_utf8_lossy(&bytes);
            let _ = parse_manifest(&text);
            let _ = parse_signature_file(&text);
        }
    }

    // ---- PKCS#7 ---------------------------------------------------------

    #[test]
    fn pkcs7_extracts_certificates_and_algorithms() {
        let der = pkcs7(&sample_certificate());
        let signed = parse_pkcs7(&der).unwrap();
        assert_eq!(signed.content_type, "1.2.840.113549.1.7.2");
        assert_eq!(
            signed.encapsulated_content_type.as_deref(),
            Some("1.2.840.113549.1.7.1")
        );
        assert_eq!(signed.certificates.len(), 1);
        assert_eq!(signed.skipped_certificates, 0);
        assert_eq!(
            signed.certificates[0].subject.get("CN"),
            Some("Android Debug")
        );
        assert_eq!(signed.digest_algorithms.len(), 1);
        assert_eq!(signed.digest_algorithms[0].label(), "SHA-256");
        assert_eq!(signed.signer_digest_algorithms.len(), 1);
        assert_eq!(signed.signer_signature_algorithms[0].label(), "SHA-256 with RSA");
    }

    #[test]
    fn pkcs7_certificate_matches_direct_parse() {
        let certificate = sample_certificate();
        let direct = parse_certificate(&certificate).unwrap();
        let signed = parse_pkcs7(&pkcs7(&certificate)).unwrap();
        assert_eq!(signed.certificates[0], direct);
    }

    #[test]
    fn pkcs7_skips_malformed_certificates() {
        let der = seq(&[
            &oid(SIGNED_DATA),
            &tlv(
                0xA0,
                &seq(&[
                    &int(&[1]),
                    &set(&[]),
                    &seq(&[&oid(PKCS7_DATA)]),
                    &tlv(0xA0, &concat(&[&seq(&[&int(&[1])]), &sample_certificate()])),
                    &set(&[]),
                ]),
            ),
        ]);
        let signed = parse_pkcs7(&der).unwrap();
        assert_eq!(signed.certificates.len(), 1);
        assert_eq!(signed.skipped_certificates, 1);
    }

    #[test]
    fn pkcs7_truncated_block_is_an_error_not_a_panic() {
        let der = pkcs7(&sample_certificate());
        for length in 0..der.len() {
            let _ = parse_pkcs7(&der[..length]);
        }
        assert!(parse_pkcs7(&der[..8]).is_err());
    }

    #[test]
    fn pkcs7_without_signed_data_content_is_an_error() {
        let der = seq(&[&oid(PKCS7_DATA), &tlv(0xA0, &octet(&[1, 2, 3]))]);
        assert!(parse_pkcs7(&der).is_err());
    }

    // ---- whole-APK v1 report --------------------------------------------

    fn full_signing_entries<'a>(
        manifest: &'a [u8],
        sf: &'a [u8],
        block: &'a [u8],
    ) -> Vec<(&'a str, &'a [u8])> {
        vec![
            ("META-INF/MANIFEST.MF", manifest),
            ("META-INF/CERT.SF", sf),
            ("META-INF/CERT.RSA", block),
            ("classes.dex", b"dex\n035\0"),
        ]
    }

    /// Manifest with exactly one signed entry.
    const ONE_ENTRY_MANIFEST: &str =
        "Manifest-Version: 1.0\r\n\r\nName: classes.dex\r\nSHA-256-Digest: eA==\r\n\r\n";

    /// Signature file covering that one entry.
    const ONE_ENTRY_SF: &str = "Signature-Version: 1.0\r\n\
        SHA-256-Digest-Manifest: bWFu\r\n\
        \r\n\
        Name: classes.dex\r\n\
        SHA-256-Digest: c2ln\r\n\
        \r\n";

    #[test]
    fn complete_signature_reports_no_problems() {
        let block = pkcs7(&sample_certificate());
        let entries = full_signing_entries(
            ONE_ENTRY_MANIFEST.as_bytes(),
            ONE_ENTRY_SF.as_bytes(),
            &block,
        );
        let report = inspect_v1(&entries);
        assert!(report.manifest_present);
        assert_eq!(report.manifest_entries, 1);
        assert_eq!(report.content_entries, 1);
        assert!(report.unsigned_entries.is_empty());
        assert!(report.missing_from_apk.is_empty());
        assert_eq!(report.signers.len(), 1);
        assert_eq!(report.signers[0].sf_name, "META-INF/CERT.SF");
        assert_eq!(
            report.signers[0].block_name.as_deref(),
            Some("META-INF/CERT.RSA")
        );
        assert_eq!(report.signers[0].certificates.len(), 1);
        assert_eq!(report.signers[0].section_count, 1);
        assert!(report.problems.is_empty(), "{:?}", report.problems);
        assert!(report.is_signed());
        assert!(report.is_complete());
        assert_eq!(report.digest_algorithms, vec!["SHA-256"]);
        assert_eq!(
            report.summary(),
            "v1 signature: 1 signer(s), 1 signed entry, 0 unsigned, 0 problem(s)"
        );
    }

    #[test]
    fn unsigned_apk_entry_is_listed() {
        let block = pkcs7(&sample_certificate());
        let mut entries = full_signing_entries(
            ONE_ENTRY_MANIFEST.as_bytes(),
            ONE_ENTRY_SF.as_bytes(),
            &block,
        );
        entries.push(("assets/extra.bin", b"x"));
        entries.push(("res/", b""));
        let report = inspect_v1(&entries);
        assert_eq!(report.content_entries, 2);
        assert_eq!(report.unsigned_entries, vec!["assets/extra.bin"]);
        assert!(!report.is_complete());
    }

    #[test]
    fn manifest_entry_missing_from_apk_is_listed() {
        let block = pkcs7(&sample_certificate());
        let entries = vec![
            ("META-INF/MANIFEST.MF", SAMPLE_MANIFEST.as_bytes()),
            ("META-INF/CERT.SF", SAMPLE_SF.as_bytes()),
            ("META-INF/CERT.RSA", block.as_slice()),
            ("classes.dex", b"x"),
        ];
        let report = inspect_v1(&entries);
        assert_eq!(report.missing_from_apk, vec!["res/layout/main.xml"]);
    }

    #[test]
    fn sf_section_missing_from_manifest_is_listed() {
        let sf = "Signature-Version: 1.0\r\nSHA-256-Digest-Manifest: bWFu\r\n\r\n\
            Name: classes.dex\r\nSHA-256-Digest: c2ln\r\n\r\n\
            Name: ghost.class\r\nSHA-256-Digest: Z2g=\r\n\r\n";
        let block = pkcs7(&sample_certificate());
        let entries = full_signing_entries(ONE_ENTRY_MANIFEST.as_bytes(), sf.as_bytes(), &block);
        let report = inspect_v1(&entries);
        assert_eq!(
            report.signers[0].missing_from_manifest,
            vec!["ghost.class"]
        );
    }

    #[test]
    fn manifest_entry_not_signed_by_sf_is_a_problem() {
        let block = pkcs7(&sample_certificate());
        let sf = "Signature-Version: 1.0\r\nSHA-256-Digest-Manifest: bWFu\r\n\r\n";
        let entries = full_signing_entries(ONE_ENTRY_MANIFEST.as_bytes(), sf.as_bytes(), &block);
        let report = inspect_v1(&entries);
        assert!(report
            .problems
            .iter()
            .any(|problem| problem.contains("not signed by this file")));
    }

    #[test]
    fn missing_manifest_is_reported() {
        let report = inspect_v1(&[("classes.dex", b"x")]);
        assert!(!report.manifest_present);
        assert!(report
            .problems
            .iter()
            .any(|problem| problem.contains("MANIFEST.MF is missing")));
        assert!(!report.is_signed());
        assert!(!report.is_complete());
    }

    #[test]
    fn missing_block_file_is_reported() {
        let entries = vec![
            ("META-INF/MANIFEST.MF", ONE_ENTRY_MANIFEST.as_bytes()),
            ("META-INF/CERT.SF", ONE_ENTRY_SF.as_bytes()),
            ("classes.dex", b"x"),
        ];
        let report = inspect_v1(&entries);
        assert_eq!(report.signers.len(), 1);
        assert_eq!(report.signers[0].block_name, None);
        assert!(report
            .problems
            .iter()
            .any(|problem| problem.contains("no matching .RSA/.DSA/.EC")));
        assert!(!report.is_signed());
    }

    #[test]
    fn malformed_block_der_is_a_problem_not_a_panic() {
        let entries = full_signing_entries(
            ONE_ENTRY_MANIFEST.as_bytes(),
            ONE_ENTRY_SF.as_bytes(),
            b"\x30\x82\xFF\xFF garbage",
        );
        let report = inspect_v1(&entries);
        assert!(report
            .problems
            .iter()
            .any(|problem| problem.contains("cannot parse PKCS#7")));
        assert!(report.signers[0].certificates.is_empty());
    }

    #[test]
    fn sf_without_manifest_digest_is_reported() {
        let block = pkcs7(&sample_certificate());
        let sf = "Signature-Version: 1.0\r\n\r\nName: classes.dex\r\nSHA-256-Digest: c2ln\r\n";
        let entries = full_signing_entries(ONE_ENTRY_MANIFEST.as_bytes(), sf.as_bytes(), &block);
        let report = inspect_v1(&entries);
        assert!(report
            .problems
            .iter()
            .any(|problem| problem.contains("no *-Digest-Manifest")));
    }

    #[test]
    fn weak_digest_algorithm_is_reported() {
        let block = pkcs7(&sample_certificate());
        let manifest = "Manifest-Version: 1.0\r\n\r\nName: classes.dex\r\nSHA1-Digest: eA==\r\n\r\n";
        let sf = "Signature-Version: 1.0\r\nSHA1-Digest-Manifest: bWFu\r\n\r\n\
            Name: classes.dex\r\nSHA1-Digest: c2ln\r\n\r\n";
        let entries = full_signing_entries(manifest.as_bytes(), sf.as_bytes(), &block);
        let report = inspect_v1(&entries);
        assert!(report
            .problems
            .iter()
            .any(|problem| problem.contains("weak digest algorithm")));
        assert_eq!(report.digest_algorithms, vec!["SHA1"]);
    }

    #[test]
    fn nested_meta_inf_files_are_not_signers() {
        let block = pkcs7(&sample_certificate());
        let entries = vec![
            ("META-INF/MANIFEST.MF", ONE_ENTRY_MANIFEST.as_bytes()),
            ("META-INF/services/CERT.SF", ONE_ENTRY_SF.as_bytes()),
            ("META-INF/CERT.RSA", block.as_slice()),
            ("classes.dex", b"x"),
        ];
        let report = inspect_v1(&entries);
        assert!(report.signers.is_empty());
        assert!(report
            .problems
            .iter()
            .any(|problem| problem.contains("no META-INF/*.SF")));
    }

    #[test]
    fn meta_inf_matching_is_case_insensitive() {
        let block = pkcs7(&sample_certificate());
        let entries = vec![
            ("meta-inf/manifest.mf", ONE_ENTRY_MANIFEST.as_bytes()),
            ("meta-inf/cert.sf", ONE_ENTRY_SF.as_bytes()),
            ("meta-inf/cert.rsa", block.as_slice()),
            ("classes.dex", b"x"),
        ];
        let report = inspect_v1(&entries);
        assert!(report.manifest_present);
        assert_eq!(report.signers.len(), 1);
        assert!(report.signers[0].block_name.is_some());
    }

    #[test]
    fn multiple_signers_are_listed_in_path_order() {
        let block = pkcs7(&sample_certificate());
        let entries = vec![
            ("META-INF/MANIFEST.MF", ONE_ENTRY_MANIFEST.as_bytes()),
            ("META-INF/ZETA.SF", ONE_ENTRY_SF.as_bytes()),
            ("META-INF/ZETA.RSA", block.as_slice()),
            ("META-INF/ALPHA.SF", ONE_ENTRY_SF.as_bytes()),
            ("META-INF/ALPHA.EC", block.as_slice()),
            ("classes.dex", b"x"),
        ];
        let report = inspect_v1(&entries);
        assert_eq!(report.signers.len(), 2);
        assert_eq!(report.signers[0].sf_name, "META-INF/ALPHA.SF");
        assert_eq!(report.signers[1].sf_name, "META-INF/ZETA.SF");
        assert!(report.signers[0].block_name.as_deref() == Some("META-INF/ALPHA.EC"));
    }

    #[test]
    fn empty_entry_list_is_handled() {
        let report = inspect_v1(&[]);
        assert!(!report.manifest_present);
        assert_eq!(report.signers.len(), 0);
        assert!(!report.is_signed());
        assert!(!report.problems.is_empty());
    }

    #[test]
    fn every_prefix_of_a_signing_entry_set_is_handled() {
        let block = pkcs7(&sample_certificate());
        let entries = full_signing_entries(
            SAMPLE_MANIFEST.as_bytes(),
            SAMPLE_SF.as_bytes(),
            &block,
        );
        for count in 0..=entries.len() {
            let _ = inspect_v1(&entries[..count]);
        }
        // Byte-level truncation of the block file.
        for length in 0..block.len() {
            let truncated = vec![
                ("META-INF/MANIFEST.MF", ONE_ENTRY_MANIFEST.as_bytes()),
                ("META-INF/CERT.SF", ONE_ENTRY_SF.as_bytes()),
                ("META-INF/CERT.RSA", &block[..length]),
                ("classes.dex", b"x"),
            ];
            let _ = inspect_v1(&truncated);
        }
    }

    #[test]
    fn errors_render_readably() {
        assert!(CertError::Truncated { offset: 3 }
            .to_string()
            .contains("byte 3"));
        assert!(CertError::IndefiniteLength { offset: 1 }
            .to_string()
            .contains("indefinite"));
    }
}
