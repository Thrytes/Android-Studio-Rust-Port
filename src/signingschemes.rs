//! APK signature scheme selection and inspection (RS-332).
//!
//! An APK can carry several independent signatures, and each one is only
//! checked by a range of Android versions:
//!
//! | Scheme | Where it lives | Verified from |
//! |---|---|---|
//! | v1 (JAR signing) | `META-INF/*.SF` plus `META-INF/*.RSA`/`*.DSA`/`*.EC` | Android 1.0 (API 1) |
//! | v2 | APK Signing Block, id `0x7109871a` | Android 7.0 (API 24) |
//! | v3 | APK Signing Block, id `0xf05368c0` | Android 9 (API 28) |
//! | v3.1 | APK Signing Block, id `0x1b93ad61` | Android 13 (API 33) |
//! | v4 | a separate `.idsig` file next to the APK | Android 11 (API 30) |
//!
//! v3 adds key rotation and v3.1 targets one rotated key at a platform
//! version, so `apksigner` derives both instead of the user ticking them. The
//! "Signature Versions" checkboxes in the Generate Signed APK/Bundle wizard
//! only offer v1-v4, which is what [`SchemeSelection`] models.
//!
//! The v2+ signatures are packed into the APK Signing Block, which sits
//! between the ZIP entries and the central directory:
//!
//! ```text
//! offset 0              uint64  size of the block (the footer value)
//! offset 8              pairs:
//!                         uint64  length of this pair (id + value)
//!                         uint32  id
//!                         bytes   value (length - 4 bytes)
//! ...
//! offset size + 8 - 24  uint64  size of the block (same as offset 0)
//! offset size + 8 - 16  16      "APK Sig Block 42"
//! offset size + 8       start of the ZIP central directory
//! ```
//!
//! [`parse_signing_block`] locates that block through the ZIP
//! end-of-central-directory record. Every byte access is bounds checked, so
//! truncated or hostile input becomes an error message, never a panic.
//!
//! Everything is `std` only so the module compiles and tests on its own:
//! `rustc --edition 2021 --test src/signingschemes.rs`.

/// The 16-byte marker that ends the APK Signing Block.
pub const APK_SIG_BLOCK_MAGIC: [u8; 16] = *b"APK Sig Block 42";

/// Block id of the v2 signature (APK Signature Scheme v2).
pub const V2_BLOCK_ID: u32 = 0x7109_871a;

/// Block id of the v3 signature (supports key rotation).
pub const V3_BLOCK_ID: u32 = 0xf053_68c0;

/// Block id of the v3.1 signature (rotation targeting).
pub const V31_BLOCK_ID: u32 = 0x1b93_ad61;

/// Smallest 64-bit value a ZIP or signing-block field can hold.
const U64_LEN: usize = 8;

/// Smallest 32-bit value a ZIP or signing-block field can hold.
const U32_LEN: usize = 4;

/// Length of the fixed end-of-central-directory record, without its comment.
const EOCD_MIN_LEN: usize = 22;

/// Offset of the central-directory offset inside the EOCD record.
const EOCD_CD_OFFSET_FIELD: usize = 16;

/// Offset of the comment length inside the EOCD record.
const EOCD_COMMENT_LEN_FIELD: usize = 20;

/// EOCD signature `PK\x05\x06` read as a little-endian `u32`.
const EOCD_SIGNATURE: u32 = 0x0605_4b50;

/// Value the central-directory offset takes when the real offset is in the
/// ZIP64 record instead.
const ZIP64_SENTINEL: u32 = 0xffff_ffff;

/// A ZIP comment is at most this many bytes, bounding the EOCD search.
const MAX_ZIP_COMMENT: usize = 0xffff;

/// One signature scheme an APK can carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SigningScheme {
    /// JAR signing: `META-INF/MANIFEST.MF`, `*.SF` and a block file.
    V1,
    /// APK Signature Scheme v2, verified since Android 7.0.
    V2,
    /// APK Signature Scheme v3, adds key rotation (Android 9).
    V3,
    /// APK Signature Scheme v3.1, rotation targeting (Android 13).
    V31,
    /// APK Signature Scheme v4, stored in a separate `.idsig` file.
    V4,
}

impl SigningScheme {
    /// Every scheme, in the order Android tooling reports them.
    pub const ALL: [SigningScheme; 5] = [
        SigningScheme::V1,
        SigningScheme::V2,
        SigningScheme::V3,
        SigningScheme::V31,
        SigningScheme::V4,
    ];

    /// Short name, matching the checkbox labels in the wizard.
    pub fn label(self) -> &'static str {
        match self {
            SigningScheme::V1 => "v1",
            SigningScheme::V2 => "v2",
            SigningScheme::V3 => "v3",
            SigningScheme::V31 => "v3.1",
            SigningScheme::V4 => "v4",
        }
    }

    /// One-line description of what the scheme is and who checks it.
    pub fn detail(self) -> &'static str {
        match self {
            SigningScheme::V1 => "JAR signing (Android 1.0+)",
            SigningScheme::V2 => "APK Signature Scheme v2 (Android 7.0+)",
            SigningScheme::V3 => "v3 with key rotation (Android 9+)",
            SigningScheme::V31 => "v3.1 rotation targeting (Android 13+)",
            SigningScheme::V4 => "v4 incremental install (Android 11+)",
        }
    }

    /// First Android API level that verifies this scheme.
    ///
    /// Older devices simply ignore a signature they do not know, which is why
    /// a low `minSdk` still needs v1.
    pub fn min_api(self) -> u32 {
        match self {
            SigningScheme::V1 => 1,
            SigningScheme::V2 => 24,
            SigningScheme::V3 => 28,
            SigningScheme::V31 => 33,
            SigningScheme::V4 => 30,
        }
    }

    /// APK Signing Block id, when the scheme is stored there.
    ///
    /// v1 lives in `META-INF` entries and v4 in the separate `.idsig` file, so
    /// both return `None`.
    pub fn block_id(self) -> Option<u32> {
        match self {
            SigningScheme::V2 => Some(V2_BLOCK_ID),
            SigningScheme::V3 => Some(V3_BLOCK_ID),
            SigningScheme::V31 => Some(V31_BLOCK_ID),
            SigningScheme::V1 | SigningScheme::V4 => None,
        }
    }

    /// Map an APK Signing Block id back to its scheme.
    pub fn from_block_id(id: u32) -> Option<SigningScheme> {
        match id {
            V2_BLOCK_ID => Some(SigningScheme::V2),
            V3_BLOCK_ID => Some(SigningScheme::V3),
            V31_BLOCK_ID => Some(SigningScheme::V31),
            _ => None,
        }
    }
}

/// The four scheme checkboxes of the signing wizard.
///
/// v3.1 is derived by `apksigner` and is deliberately not a field; use
/// [`detect`] when the question is what an existing APK carries.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SchemeSelection {
    pub v1: bool,
    pub v2: bool,
    pub v3: bool,
    pub v4: bool,
}

impl SchemeSelection {
    /// No scheme selected; an APK signed like this verifies nowhere.
    pub fn none() -> SchemeSelection {
        SchemeSelection::default()
    }

    /// All four wizard schemes selected.
    pub fn all() -> SchemeSelection {
        SchemeSelection {
            v1: true,
            v2: true,
            v3: true,
            v4: true,
        }
    }

    /// The sensible default for an app with this `min_sdk`.
    ///
    /// v2 is always on. v1 is kept only while devices below API 24 exist,
    /// because that is the last API level without v2 verification. v3 is
    /// added only when a key rotation is planned; v4 stays off because it
    /// produces a second file that must be deployed alongside the APK.
    pub fn recommended(min_sdk: u32, key_rotation: bool) -> SchemeSelection {
        SchemeSelection {
            v1: min_sdk < SigningScheme::V2.min_api(),
            v2: true,
            v3: key_rotation,
            v4: false,
        }
    }

    /// Whether `scheme` is selected. v3.1 is never selectable.
    pub fn enabled(self, scheme: SigningScheme) -> bool {
        match scheme {
            SigningScheme::V1 => self.v1,
            SigningScheme::V2 => self.v2,
            SigningScheme::V3 => self.v3,
            SigningScheme::V4 => self.v4,
            SigningScheme::V31 => false,
        }
    }

    /// Select or clear one scheme. v3.1 is ignored because it is derived.
    pub fn set(&mut self, scheme: SigningScheme, enabled: bool) {
        match scheme {
            SigningScheme::V1 => self.v1 = enabled,
            SigningScheme::V2 => self.v2 = enabled,
            SigningScheme::V3 => self.v3 = enabled,
            SigningScheme::V4 => self.v4 = enabled,
            SigningScheme::V31 => {}
        }
    }

    /// True when no scheme is selected.
    pub fn is_empty(self) -> bool {
        !self.v1 && !self.v2 && !self.v3 && !self.v4
    }

    /// Labels of the selected schemes, in v1..v4 order.
    pub fn labels(self) -> Vec<&'static str> {
        let mut labels = Vec::new();
        for scheme in [
            SigningScheme::V1,
            SigningScheme::V2,
            SigningScheme::V3,
            SigningScheme::V4,
        ] {
            if self.enabled(scheme) {
                labels.push(scheme.label());
            }
        }
        labels
    }

    /// Comma-separated labels, or `none` for an empty selection.
    pub fn summary(self) -> String {
        let labels = self.labels();
        if labels.is_empty() {
            return "none".to_string();
        }
        labels.join(", ")
    }
}

/// How bad a signing configuration problem is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    /// The configuration cannot produce a usable APK.
    Error,
    /// The APK works, but something is missing or unnecessary.
    Warning,
}

impl Severity {
    /// Lower-case word used in the report.
    pub fn label(self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
        }
    }
}

/// One problem found in a scheme selection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchemeIssue {
    pub severity: Severity,
    /// Scheme the issue is about, when it concerns one.
    pub scheme: Option<SigningScheme>,
    /// What is wrong and what happens on a device.
    pub message: String,
}

impl SchemeIssue {
    /// Build an error for `scheme`.
    fn error(scheme: Option<SigningScheme>, message: impl Into<String>) -> SchemeIssue {
        SchemeIssue {
            severity: Severity::Error,
            scheme,
            message: message.into(),
        }
    }

    /// Build a warning for `scheme`.
    fn warning(scheme: Option<SigningScheme>, message: impl Into<String>) -> SchemeIssue {
        SchemeIssue {
            severity: Severity::Warning,
            scheme,
            message: message.into(),
        }
    }
}

/// Check a scheme selection against the app's minimum SDK.
///
/// The rules follow what the platform verifies: a device only trusts schemes
/// it knows, v3 and v4 are carried inside the v2 signing block, and v1 stops
/// mattering at API 24. The returned list is in a stable order - v1 coverage,
/// v2 dependency, then warnings - so the UI can show it unchanged.
pub fn validate(selection: SchemeSelection, min_sdk: u32) -> Vec<SchemeIssue> {
    let mut issues = Vec::new();
    if selection.is_empty() {
        issues.push(SchemeIssue::error(
            None,
            "no signature scheme is selected; the APK cannot be signed",
        ));
        return issues;
    }

    let v2_api = SigningScheme::V2.min_api();
    if min_sdk < v2_api && !selection.v1 {
        issues.push(SchemeIssue::error(
            Some(SigningScheme::V1),
            format!(
                "minSdk {min_sdk} is below API {v2_api}: those devices only verify v1 signatures"
            ),
        ));
    }
    if (selection.v3 || selection.v4) && !selection.v2 {
        let scheme = if selection.v3 {
            SigningScheme::V3
        } else {
            SigningScheme::V4
        };
        issues.push(SchemeIssue::error(
            Some(scheme),
            "v3 and v4 signatures live inside the v2 signing block; enable v2 as well",
        ));
    }
    if min_sdk >= v2_api && !selection.v2 && !selection.v3 {
        issues.push(SchemeIssue::warning(
            Some(SigningScheme::V2),
            "without v2/v3, devices at API 24+ fall back to slower v1 verification",
        ));
    }
    if min_sdk >= v2_api && selection.v1 {
        issues.push(SchemeIssue::warning(
            Some(SigningScheme::V1),
            "v1 is only needed for devices below API 24",
        ));
    }
    if selection.v4 {
        issues.push(SchemeIssue::warning(
            Some(SigningScheme::V4),
            "v4 is written to a separate .idsig file; install both files together",
        ));
    }
    issues
}

/// Human-readable report: the selection, then each issue.
///
/// First line is `schemes: <summary>`; every following line is
/// `<severity>: <message>`.
pub fn describe(selection: SchemeSelection, min_sdk: u32) -> Vec<String> {
    let mut lines = vec![format!("schemes: {}", selection.summary())];
    for issue in validate(selection, min_sdk) {
        lines.push(format!("{}: {}", issue.severity.label(), issue.message));
    }
    lines
}

/// `apksigner` arguments that reproduce `selection`.
///
/// All four switches are always emitted, `true` or `false`, so a stale
/// default can never re-enable a scheme the user turned off.
pub fn apksigner_flags(selection: SchemeSelection) -> Vec<String> {
    let mut flags = Vec::new();
    for scheme in [
        SigningScheme::V1,
        SigningScheme::V2,
        SigningScheme::V3,
        SigningScheme::V4,
    ] {
        flags.push(format!("--{}-signing-enabled", scheme.label()));
        flags.push(selection.enabled(scheme).to_string());
    }
    flags
}

/// Whether the APK's entry names contain a v1 (JAR) signature.
///
/// A v1 signature needs two things under `META-INF/`: a signature file
/// (`*.SF`) and the PKCS#7 block file that matches it (`*.RSA`, `*.DSA` or
/// `*.EC`). Names are compared case-insensitively, and only files directly
/// under `META-INF/` count - a nested `META-INF/services/FOO.SF` is not a
/// signature.
pub fn detect_v1(entry_names: &[&str]) -> bool {
    let mut has_signature_file = false;
    let mut has_block_file = false;
    for name in entry_names {
        let upper = name.to_ascii_uppercase();
        let Some(rest) = upper.strip_prefix("META-INF/") else {
            continue;
        };
        if rest.contains('/') {
            continue;
        }
        if rest.ends_with(".SF") {
            has_signature_file = true;
        }
        if rest.ends_with(".RSA") || rest.ends_with(".DSA") || rest.ends_with(".EC") {
            has_block_file = true;
        }
    }
    has_signature_file && has_block_file
}

/// One id-value pair of the APK Signing Block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SigningBlockPair {
    /// Pair id, for example [`V2_BLOCK_ID`].
    pub id: u32,
    /// Bytes of the value that follows the id.
    pub length: usize,
}

/// Parsed APK Signing Block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SigningBlock {
    /// The size field stored at both ends of the block.
    pub size: u64,
    /// Id-value pairs in file order; duplicate ids are kept.
    pub pairs: Vec<SigningBlockPair>,
}

impl SigningBlock {
    /// Every pair id in file order.
    pub fn ids(&self) -> Vec<u32> {
        self.pairs.iter().map(|pair| pair.id).collect()
    }

    /// Whether any pair has this id.
    pub fn contains(&self, id: u32) -> bool {
        self.pairs.iter().any(|pair| pair.id == id)
    }

    /// Known schemes in the order their pairs appear, without duplicates.
    pub fn schemes(&self) -> Vec<SigningScheme> {
        let mut schemes = Vec::new();
        for pair in &self.pairs {
            if let Some(scheme) = SigningScheme::from_block_id(pair.id) {
                if !schemes.contains(&scheme) {
                    schemes.push(scheme);
                }
            }
        }
        schemes
    }
}

/// Read a little-endian `u16`, or `None` when `at` is out of bounds.
fn read_u16(bytes: &[u8], at: usize) -> Option<u16> {
    let end = at.checked_add(2)?;
    let slice = bytes.get(at..end)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

/// Read a little-endian `u32`, or `None` when `at` is out of bounds.
fn read_u32(bytes: &[u8], at: usize) -> Option<u32> {
    let end = at.checked_add(U32_LEN)?;
    let slice = bytes.get(at..end)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

/// Read a little-endian `u64`, or `None` when `at` is out of bounds.
fn read_u64(bytes: &[u8], at: usize) -> Option<u64> {
    let end = at.checked_add(U64_LEN)?;
    let slice = bytes.get(at..end)?;
    let mut array = [0u8; 8];
    array.copy_from_slice(slice);
    Some(u64::from_le_bytes(array))
}

/// Offset of the ZIP central directory, from the end-of-central-directory
/// record.
///
/// The record is searched from the end of the file because it is the last
/// structure a ZIP writer emits, optionally followed by a comment of up to
/// 64 KB. When several `PK\x05\x06` byte sequences exist in the data, the one
/// whose comment length reaches the end of the file wins.
pub fn central_directory_offset(apk: &[u8]) -> Result<u32, String> {
    let eocd = find_eocd(apk)
        .ok_or_else(|| "not a ZIP/APK: no end-of-central-directory record".to_string())?;
    let offset = read_u32(apk, eocd + EOCD_CD_OFFSET_FIELD)
        .ok_or_else(|| "truncated end-of-central-directory record".to_string())?;
    if offset == ZIP64_SENTINEL {
        return Err(
            "ZIP64 APK: the real central-directory offset is in the ZIP64 record".to_string(),
        );
    }
    Ok(offset)
}

/// Position of the EOCD record, preferring one whose comment ends the file.
fn find_eocd(apk: &[u8]) -> Option<usize> {
    if apk.len() < EOCD_MIN_LEN {
        return None;
    }
    // Only the last 64 KB + 22 bytes can hold an EOCD with its comment.
    let earliest = apk.len().saturating_sub(EOCD_MIN_LEN + MAX_ZIP_COMMENT);
    let last_start = apk.len() - EOCD_MIN_LEN;
    let mut fallback = None;
    for at in (earliest..=last_start).rev() {
        if read_u32(apk, at) != Some(EOCD_SIGNATURE) {
            continue;
        }
        let comment = read_u16(apk, at + EOCD_COMMENT_LEN_FIELD).unwrap_or(0) as usize;
        let end = at + EOCD_MIN_LEN + comment;
        if end == apk.len() {
            return Some(at);
        }
        if fallback.is_none() && end <= apk.len() {
            fallback = Some(at);
        }
    }
    fallback
}

/// Parse the APK Signing Block, when the APK has one.
///
/// Returns `Ok(None)` for a well-formed ZIP without the block (an unsigned
/// APK). Returns `Err` when the ZIP end record is missing or the block is
/// present but malformed - a bad block must not be reported as "unsigned",
/// because that would hide a broken signature.
pub fn parse_signing_block(apk: &[u8]) -> Result<Option<SigningBlock>, String> {
    let central_directory = central_directory_offset(apk)? as usize;
    if central_directory > apk.len() {
        return Err(format!(
            "central directory offset {central_directory} is past the end of the file"
        ));
    }
    // The smallest block is the two size fields plus the magic.
    let minimum_block = U64_LEN + U64_LEN + APK_SIG_BLOCK_MAGIC.len();
    if central_directory < minimum_block {
        return Ok(None);
    }

    let magic_at = central_directory - APK_SIG_BLOCK_MAGIC.len();
    if apk.get(magic_at..central_directory) != Some(&APK_SIG_BLOCK_MAGIC[..]) {
        return Ok(None);
    }

    let footer_at = magic_at - U64_LEN;
    let footer =
        read_u64(apk, footer_at).ok_or_else(|| "truncated APK signing block footer".to_string())?;
    let total = footer
        .checked_add(U64_LEN as u64)
        .ok_or_else(|| "APK signing block size overflows".to_string())?;
    let total = usize::try_from(total)
        .map_err(|_| "APK signing block is larger than this platform can address".to_string())?;
    let start = central_directory
        .checked_sub(total)
        .ok_or_else(|| "APK signing block starts before the file".to_string())?;

    let header =
        read_u64(apk, start).ok_or_else(|| "truncated APK signing block header".to_string())?;
    if header != footer {
        return Err(format!(
            "APK signing block sizes disagree: header {header}, footer {footer}"
        ));
    }

    let mut pairs = Vec::new();
    let mut at = start + U64_LEN;
    // The footer size field is the end of the pair region.
    let end = footer_at;
    while at < end {
        if at + U64_LEN > end {
            return Err("truncated APK signing block pair length".to_string());
        }
        let length = read_u64(apk, at)
            .ok_or_else(|| "truncated APK signing block pair length".to_string())?;
        if length < U32_LEN as u64 {
            return Err("APK signing block pair is shorter than its id".to_string());
        }
        let length = usize::try_from(length)
            .map_err(|_| "APK signing block pair is too large".to_string())?;
        let id_at = at + U64_LEN;
        let id =
            read_u32(apk, id_at).ok_or_else(|| "truncated APK signing block pair id".to_string())?;
        let value_end = id_at
            .checked_add(length)
            .ok_or_else(|| "APK signing block pair overflows".to_string())?;
        if value_end > end {
            return Err("APK signing block pair runs past the block".to_string());
        }
        pairs.push(SigningBlockPair {
            id,
            length: length - U32_LEN,
        });
        at = value_end;
    }

    Ok(Some(SigningBlock { size: footer, pairs }))
}

/// Schemes an existing APK carries, v1 first.
///
/// `entry_names` are the ZIP entry names (the APK analyzer already lists
/// them); they are needed because the v1 signature is plain `META-INF` files,
/// not part of the signing block. v4 is never reported: it is stored in the
/// `.idsig` file next to the APK, not inside it.
pub fn detect(apk: &[u8], entry_names: &[&str]) -> Result<Vec<SigningScheme>, String> {
    let block = parse_signing_block(apk)?;
    let mut schemes = Vec::new();
    if detect_v1(entry_names) {
        schemes.push(SigningScheme::V1);
    }
    if let Some(block) = block {
        for scheme in block.schemes() {
            if !schemes.contains(&scheme) {
                schemes.push(scheme);
            }
        }
    }
    Ok(schemes)
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- fixtures -------------------------------------------------------

    /// One id-value pair exactly as it appears inside the block.
    fn pair(id: u32, value: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let length = (U32_LEN + value.len()) as u64;
        out.extend_from_slice(&length.to_le_bytes());
        out.extend_from_slice(&id.to_le_bytes());
        out.extend_from_slice(value);
        out
    }

    /// A complete signing block around the given encoded pairs.
    fn signing_block(pairs: &[Vec<u8>]) -> Vec<u8> {
        let mut body = Vec::new();
        for pair in pairs {
            body.extend_from_slice(pair);
        }
        let size = (body.len() + U64_LEN + APK_SIG_BLOCK_MAGIC.len()) as u64;
        raw_block(size, &body, size)
    }

    /// A signing block with caller-chosen header and footer sizes.
    fn raw_block(header: u64, body: &[u8], footer: u64) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&header.to_le_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(&footer.to_le_bytes());
        out.extend_from_slice(&APK_SIG_BLOCK_MAGIC);
        out
    }

    /// An end-of-central-directory record.
    fn eocd(central_directory: u32, comment: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&EOCD_SIGNATURE.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // this disk
        out.extend_from_slice(&0u16.to_le_bytes()); // central directory disk
        out.extend_from_slice(&1u16.to_le_bytes()); // entries on this disk
        out.extend_from_slice(&1u16.to_le_bytes()); // entries total
        out.extend_from_slice(&0u32.to_le_bytes()); // central directory size
        out.extend_from_slice(&central_directory.to_le_bytes());
        out.extend_from_slice(&(comment.len() as u16).to_le_bytes());
        out.extend_from_slice(comment);
        out
    }

    /// Entries, then an optional signing block, then the central directory
    /// and its end record.
    fn apk_with(block: Option<&[u8]>) -> Vec<u8> {
        let mut out = b"PK\x03\x04 local file header and payload".to_vec();
        if let Some(block) = block {
            out.extend_from_slice(block);
        }
        let central_directory = out.len() as u32;
        out.extend_from_slice(b"PK\x01\x02 central directory");
        out.extend_from_slice(&eocd(central_directory, b""));
        out
    }

    /// A block carrying v2, v3 and one unknown pair.
    fn sample_block() -> Vec<u8> {
        signing_block(&[
            pair(V2_BLOCK_ID, b"v2 signature payload"),
            pair(V3_BLOCK_ID, b"v3 signature payload"),
            pair(0x1234_5678, b"stamp"),
        ])
    }

    // ---- scheme metadata ------------------------------------------------

    #[test]
    fn every_scheme_has_a_label_detail_and_api_level() {
        for scheme in SigningScheme::ALL {
            assert!(!scheme.label().is_empty());
            assert!(!scheme.detail().is_empty());
            assert!(scheme.min_api() >= 1);
        }
        assert_eq!(SigningScheme::V1.min_api(), 1);
        assert_eq!(SigningScheme::V2.min_api(), 24);
        assert_eq!(SigningScheme::V3.min_api(), 28);
        assert_eq!(SigningScheme::V31.min_api(), 33);
        assert_eq!(SigningScheme::V4.min_api(), 30);
    }

    #[test]
    fn block_ids_map_to_their_schemes() {
        assert_eq!(
            SigningScheme::from_block_id(V2_BLOCK_ID),
            Some(SigningScheme::V2)
        );
        assert_eq!(
            SigningScheme::from_block_id(V3_BLOCK_ID),
            Some(SigningScheme::V3)
        );
        assert_eq!(
            SigningScheme::from_block_id(V31_BLOCK_ID),
            Some(SigningScheme::V31)
        );
        assert_eq!(SigningScheme::from_block_id(0x1234_5678), None);
        assert_eq!(SigningScheme::from_block_id(0), None);
    }

    #[test]
    fn only_block_schemes_have_ids() {
        assert_eq!(SigningScheme::V1.block_id(), None);
        assert_eq!(SigningScheme::V4.block_id(), None);
        for scheme in [SigningScheme::V2, SigningScheme::V3, SigningScheme::V31] {
            assert_eq!(SigningScheme::from_block_id(scheme.block_id().unwrap()), Some(scheme));
        }
    }

    // ---- selection model ------------------------------------------------

    #[test]
    fn recommended_keeps_v1_below_api_24() {
        let selection = SchemeSelection::recommended(21, false);
        assert!(selection.v1);
        assert!(selection.v2);
        assert!(!selection.v3);
        assert!(!selection.v4);
    }

    #[test]
    fn recommended_drops_v1_from_api_24() {
        assert!(!SchemeSelection::recommended(24, false).v1);
        assert!(!SchemeSelection::recommended(34, false).v1);
    }

    #[test]
    fn recommended_adds_v3_only_for_key_rotation() {
        assert!(!SchemeSelection::recommended(33, false).v3);
        assert!(SchemeSelection::recommended(21, true).v3);
    }

    #[test]
    fn set_toggles_the_four_wizard_schemes() {
        let mut selection = SchemeSelection::none();
        for scheme in [
            SigningScheme::V1,
            SigningScheme::V2,
            SigningScheme::V3,
            SigningScheme::V4,
        ] {
            selection.set(scheme, true);
            assert!(selection.enabled(scheme));
        }
        assert_eq!(selection, SchemeSelection::all());
        selection.set(SigningScheme::V2, false);
        assert!(!selection.enabled(SigningScheme::V2));
    }

    #[test]
    fn v31_is_derived_and_not_selectable() {
        let mut selection = SchemeSelection::none();
        selection.set(SigningScheme::V31, true);
        assert!(!selection.enabled(SigningScheme::V31));
        assert!(selection.is_empty());
    }

    #[test]
    fn summary_lists_enabled_schemes_in_order() {
        let selection = SchemeSelection {
            v1: true,
            v2: true,
            v3: false,
            v4: true,
        };
        assert_eq!(selection.summary(), "v1, v2, v4");
        assert_eq!(SchemeSelection::none().summary(), "none");
        assert_eq!(SchemeSelection::all().summary(), "v1, v2, v3, v4");
        assert_eq!(SchemeSelection::none().labels(), Vec::<&str>::new());
    }

    // ---- validation -----------------------------------------------------

    #[test]
    fn validate_rejects_an_empty_selection() {
        let issues = validate(SchemeSelection::none(), 21);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].severity, Severity::Error);
        assert_eq!(issues[0].scheme, None);
    }

    #[test]
    fn validate_requires_v1_below_api_24() {
        let selection = SchemeSelection {
            v1: false,
            v2: true,
            v3: false,
            v4: false,
        };
        let issues = validate(selection, 21);
        assert!(issues
            .iter()
            .any(|issue| issue.severity == Severity::Error
                && issue.scheme == Some(SigningScheme::V1)));
    }

    #[test]
    fn validate_accepts_the_recommended_selection() {
        assert!(validate(SchemeSelection::recommended(21, false), 21).is_empty());
        assert!(validate(SchemeSelection::recommended(24, false), 24).is_empty());
        assert!(validate(SchemeSelection::recommended(34, true), 34).is_empty());
    }

    #[test]
    fn validate_requires_v2_for_v3() {
        let selection = SchemeSelection {
            v1: false,
            v2: false,
            v3: true,
            v4: false,
        };
        let issues = validate(selection, 28);
        assert!(issues
            .iter()
            .any(|issue| issue.severity == Severity::Error
                && issue.scheme == Some(SigningScheme::V3)));
    }

    #[test]
    fn validate_requires_v2_for_v4() {
        let selection = SchemeSelection {
            v1: false,
            v2: false,
            v3: false,
            v4: true,
        };
        let issues = validate(selection, 30);
        assert!(issues
            .iter()
            .any(|issue| issue.severity == Severity::Error
                && issue.scheme == Some(SigningScheme::V4)));
    }

    #[test]
    fn validate_warns_when_modern_devices_fall_back_to_v1() {
        let selection = SchemeSelection {
            v1: true,
            v2: false,
            v3: false,
            v4: false,
        };
        let issues = validate(selection, 28);
        assert!(issues
            .iter()
            .any(|issue| issue.severity == Severity::Warning
                && issue.scheme == Some(SigningScheme::V2)));
    }

    #[test]
    fn validate_warns_that_v1_is_not_needed_from_api_24() {
        let selection = SchemeSelection {
            v1: true,
            v2: true,
            v3: false,
            v4: false,
        };
        let issues = validate(selection, 24);
        assert!(issues
            .iter()
            .any(|issue| issue.severity == Severity::Warning
                && issue.scheme == Some(SigningScheme::V1)));
    }

    #[test]
    fn validate_warns_about_the_separate_v4_file() {
        let selection = SchemeSelection {
            v1: false,
            v2: true,
            v3: false,
            v4: true,
        };
        let issues = validate(selection, 30);
        assert!(issues
            .iter()
            .any(|issue| issue.scheme == Some(SigningScheme::V4)));
    }

    #[test]
    fn describe_summarises_then_lists_issues() {
        let lines = describe(SchemeSelection::none(), 21);
        assert_eq!(lines[0], "schemes: none");
        assert!(lines[1].starts_with("error: "));

        let clean = describe(SchemeSelection::recommended(24, false), 24);
        assert_eq!(clean, vec!["schemes: v2".to_string()]);
    }

    // ---- apksigner arguments --------------------------------------------

    #[test]
    fn apksigner_flags_cover_every_wizard_scheme() {
        let flags = apksigner_flags(SchemeSelection::all());
        assert_eq!(
            flags,
            vec![
                "--v1-signing-enabled",
                "true",
                "--v2-signing-enabled",
                "true",
                "--v3-signing-enabled",
                "true",
                "--v4-signing-enabled",
                "true",
            ]
        );
    }

    #[test]
    fn apksigner_flags_disable_unchecked_schemes() {
        let flags = apksigner_flags(SchemeSelection::recommended(21, false));
        assert!(flags
            .windows(2)
            .any(|pair| pair[0] == "--v1-signing-enabled" && pair[1] == "true"));
        assert!(flags
            .windows(2)
            .any(|pair| pair[0] == "--v3-signing-enabled" && pair[1] == "false"));
    }

    // ---- v1 detection ---------------------------------------------------

    #[test]
    fn v1_needs_both_the_signature_file_and_the_block_file() {
        assert!(detect_v1(&["META-INF/CERT.SF", "META-INF/CERT.RSA"]));
        assert!(!detect_v1(&["META-INF/CERT.SF"]));
        assert!(!detect_v1(&["META-INF/CERT.RSA"]));
    }

    #[test]
    fn v1_accepts_any_block_file_extension() {
        assert!(detect_v1(&["META-INF/KEY.SF", "META-INF/KEY.DSA"]));
        assert!(detect_v1(&["META-INF/KEY.SF", "META-INF/KEY.EC"]));
    }

    #[test]
    fn v1_ignores_nested_and_unrelated_entries() {
        assert!(!detect_v1(&[
            "META-INF/services/CERT.SF",
            "META-INF/services/CERT.RSA"
        ]));
        assert!(!detect_v1(&["assets/CERT.SF", "assets/CERT.RSA"]));
        assert!(!detect_v1(&[]));
    }

    #[test]
    fn v1_is_case_insensitive() {
        assert!(detect_v1(&["meta-inf/cert.sf", "meta-inf/cert.rsa"]));
    }

    // ---- signing block parser ------------------------------------------

    #[test]
    fn parses_the_signing_block_pairs_in_order() {
        let apk = apk_with(Some(&sample_block()));
        let block = parse_signing_block(&apk)
            .expect("parser succeeds")
            .expect("signing block");
        assert_eq!(block.ids(), vec![V2_BLOCK_ID, V3_BLOCK_ID, 0x1234_5678]);
        assert_eq!(block.pairs[0].length, b"v2 signature payload".len());
        assert!(block.contains(V2_BLOCK_ID));
        assert!(!block.contains(7));
        assert_eq!(
            block.schemes(),
            vec![SigningScheme::V2, SigningScheme::V3]
        );
    }

    #[test]
    fn schemes_follow_the_block_order_without_duplicates() {
        let apk = apk_with(Some(&signing_block(&[
            pair(V31_BLOCK_ID, b"x"),
            pair(V2_BLOCK_ID, b"x"),
            pair(V2_BLOCK_ID, b"again"),
            pair(V3_BLOCK_ID, b"x"),
        ])));
        let block = parse_signing_block(&apk).unwrap().unwrap();
        assert_eq!(
            block.schemes(),
            vec![SigningScheme::V31, SigningScheme::V2, SigningScheme::V3]
        );
    }

    #[test]
    fn an_empty_signing_block_has_no_pairs() {
        let apk = apk_with(Some(&signing_block(&[])));
        let block = parse_signing_block(&apk).unwrap().unwrap();
        assert!(block.pairs.is_empty());
        assert!(block.schemes().is_empty());
    }

    #[test]
    fn a_pair_with_no_value_is_kept() {
        let apk = apk_with(Some(&signing_block(&[pair(0x1234_5678, b"")])));
        let block = parse_signing_block(&apk).unwrap().unwrap();
        assert_eq!(block.pairs[0].length, 0);
    }

    #[test]
    fn a_zip_without_a_signing_block_is_unsigned() {
        let apk = apk_with(None);
        assert_eq!(parse_signing_block(&apk), Ok(None));
    }

    #[test]
    fn the_last_plausible_eocd_wins() {
        let mut apk = b"PK\x05\x06 fake record inside the entry data".to_vec();
        let central_directory = apk.len() as u32;
        apk.extend_from_slice(&eocd(central_directory, b""));
        assert_eq!(
            central_directory_offset(&apk).unwrap(),
            central_directory
        );
    }

    #[test]
    fn eocd_may_be_followed_by_a_comment() {
        let mut apk = b"PK\x01\x02 central directory".to_vec();
        let central_directory = apk.len() as u32;
        apk.extend_from_slice(&eocd(central_directory, b"build comment"));
        assert_eq!(
            central_directory_offset(&apk).unwrap(),
            central_directory
        );
    }

    #[test]
    fn missing_eocd_is_an_error() {
        assert!(parse_signing_block(b"PK\x03\x04 no end record").is_err());
    }

    #[test]
    fn zip64_central_directory_is_rejected() {
        let apk = eocd(0xffff_ffff, b"");
        assert!(parse_signing_block(&apk).is_err());
    }

    #[test]
    fn central_directory_past_the_file_is_rejected() {
        let apk = eocd(9_999, b"");
        assert!(parse_signing_block(&apk).is_err());
    }

    #[test]
    fn size_fields_must_agree() {
        let body = pair(V2_BLOCK_ID, b"x");
        let size = (body.len() + U64_LEN + APK_SIG_BLOCK_MAGIC.len()) as u64;
        let apk = apk_with(Some(&raw_block(size + 1, &body, size)));
        assert!(parse_signing_block(&apk).is_err());
    }

    #[test]
    fn a_block_larger_than_the_file_is_rejected() {
        let apk = apk_with(Some(&raw_block(1_000, &[], 1_000)));
        assert!(parse_signing_block(&apk).is_err());
    }

    #[test]
    fn a_pair_shorter_than_its_id_is_rejected() {
        let body = 2u64.to_le_bytes();
        let size = (body.len() + U64_LEN + APK_SIG_BLOCK_MAGIC.len()) as u64;
        let apk = apk_with(Some(&raw_block(size, &body, size)));
        assert!(parse_signing_block(&apk).is_err());
    }

    #[test]
    fn a_pair_running_past_the_block_is_rejected() {
        let mut body = Vec::new();
        body.extend_from_slice(&100u64.to_le_bytes()); // claims 100 bytes
        body.extend_from_slice(&V2_BLOCK_ID.to_le_bytes());
        let size = (body.len() + U64_LEN + APK_SIG_BLOCK_MAGIC.len()) as u64;
        let apk = apk_with(Some(&raw_block(size, &body, size)));
        assert!(parse_signing_block(&apk).is_err());
    }

    #[test]
    fn a_truncated_pair_length_is_rejected() {
        // Three stray bytes sit in the pair region: too few for a length.
        let body = [1u8, 2, 3];
        let size = (body.len() + U64_LEN + APK_SIG_BLOCK_MAGIC.len()) as u64;
        let apk = apk_with(Some(&raw_block(size, &body, size)));
        assert!(parse_signing_block(&apk).is_err());
    }

    // ---- detection ------------------------------------------------------

    #[test]
    fn detect_combines_jar_and_block_signatures() {
        let apk = apk_with(Some(&sample_block()));
        let schemes = detect(
            &apk,
            &[
                "META-INF/MANIFEST.MF",
                "META-INF/CERT.SF",
                "META-INF/CERT.RSA",
            ],
        )
        .unwrap();
        assert_eq!(
            schemes,
            vec![SigningScheme::V1, SigningScheme::V2, SigningScheme::V3]
        );
    }

    #[test]
    fn detect_reports_v31_but_never_v4() {
        let apk = apk_with(Some(&signing_block(&[pair(V31_BLOCK_ID, b"x")])));
        let schemes = detect(&apk, &[]).unwrap();
        assert_eq!(schemes, vec![SigningScheme::V31]);
    }

    #[test]
    fn detect_on_an_unsigned_apk_is_empty() {
        assert!(detect(&apk_with(None), &[]).unwrap().is_empty());
    }

    // ---- malformed input never panics ----------------------------------

    #[test]
    fn every_prefix_of_a_valid_apk_is_handled() {
        let apk = apk_with(Some(&sample_block()));
        for end in 0..=apk.len() {
            let _ = parse_signing_block(&apk[..end]);
            let _ = detect(&apk[..end], &["META-INF/CERT.SF", "META-INF/CERT.RSA"]);
        }
    }

    #[test]
    fn arbitrary_bytes_never_panic() {
        let mut bytes = Vec::new();
        for value in 0u16..=255 {
            bytes.push(value as u8);
        }
        // A byte pattern that starts like an EOCD record but is not one.
        bytes.extend_from_slice(&[0x50, 0x4b, 0x05, 0x06, 0xff, 0xff]);
        let _ = parse_signing_block(&bytes);
        let _ = detect(&bytes, &[]);
        let _ = central_directory_offset(&bytes);
    }
}
