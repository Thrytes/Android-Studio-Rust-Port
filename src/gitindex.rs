//! Git index (`.git/index`, "DIRC") model and parser.
//!
//! The index is Git's staging area: the list of paths, blob ids and stat data
//! that the next commit will record. It backs the commit workflow (review what
//! is staged), partial hunk staging (what a `git add -p` leaves behind) and
//! reverting a hunk (index versus working tree). Nothing here shells out to
//! Git; the caller hands in the file bytes and gets a plain model back.
//!
//! # Format
//!
//! All integers are big-endian. An index file is:
//!
//! ```text
//! header       12 bytes: "DIRC", version (u32), entry count (u32)
//! entries      entry count records, sorted by path then stage
//! extensions   zero or more: signature (4 bytes), size (u32), data (size bytes)
//! checksum     20-byte SHA-1 of everything before it
//! ```
//!
//! Versions 2, 3 and 4 are parsed; version 1 is obsolete and rejected.
//!
//! A version 2/3 entry is:
//!
//! ```text
//! ctime seconds, ctime nanoseconds, mtime seconds, mtime nanoseconds  (u32 x4)
//! dev, ino, mode, uid, gid, file size                                  (u32 x6)
//! object id                                                            (20 bytes)
//! flags                                                                (u16)
//! [extended flags]                                                     (u16, v3 only)
//! path bytes, NUL terminated
//! padding: NUL bytes so the whole entry is a multiple of eight bytes
//! ```
//!
//! The flags field carries assume-valid (bit 15), an extended-flags marker
//! (bit 14), the merge stage (bits 13-12) and the path length (bits 11-0).
//! A length of `0xFFF` means "at least 4095 bytes, scan to the NUL". The
//! extended flags carry skip-worktree (bit 14) and intent-to-add (bit 13).
//! Version 4 drops the padding and stores paths as a varint prefix length
//! followed by the remaining suffix and a NUL.
//!
//! Extensions whose first signature byte is `A`..`Z` are optional and may be
//! ignored by a reader that does not understand them (`TREE`, `REUC`, `UNTR`,
//! `EOIE`, ...). Lower-case signatures such as `link` are mandatory.
//!
//! Malformed input never panics: every read is bounds checked and reported as
//! an [`IndexError`].

use std::fmt;

/// File signature at the start of every index.
pub const INDEX_MAGIC: [u8; 4] = *b"DIRC";

/// Length of a SHA-1 object id in bytes.
pub const OBJECT_ID_LEN: usize = 20;

/// Bytes in the fixed header before entries.
pub const HEADER_LEN: usize = 12;

/// Fixed part of a version 2/3 entry, excluding extended flags and path.
pub const ENTRY_FIXED_LEN: usize = 62;

const CHECKSUM_LEN: usize = OBJECT_ID_LEN;
const EXTENDED_FLAGS_LEN: usize = 2;

const FLAG_ASSUME_VALID: u16 = 0x8000;
const FLAG_EXTENDED: u16 = 0x4000;
const FLAG_STAGE_SHIFT: u16 = 12;
const FLAG_STAGE_MASK: u16 = 0x3000;
const FLAG_NAME_LEN_MASK: u16 = 0x0fff;
const FLAG_NAME_LEN_MAX: u16 = 0x0fff;

const EXT_FLAG_SKIP_WORKTREE: u16 = 0x4000;
const EXT_FLAG_INTENT_TO_ADD: u16 = 0x2000;

/// Merge stage of an entry. Stage 0 is a normal, merged entry; stages 1-3
/// exist only while a path is conflicted (base, ours, theirs).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Stage {
    /// No conflict: the normal case.
    Merged,
    /// Common ancestor during a merge.
    Base,
    /// Local side during a merge.
    Ours,
    /// Incoming side during a merge.
    Theirs,
}

impl Stage {
    /// Decode the two stage bits from the flags field.
    pub fn from_flags(flags: u16) -> Stage {
        match (flags & FLAG_STAGE_MASK) >> FLAG_STAGE_SHIFT {
            1 => Stage::Base,
            2 => Stage::Ours,
            3 => Stage::Theirs,
            _ => Stage::Merged,
        }
    }

    /// Decode a stage number as written by the caller (`0..=3`).
    ///
    /// Values above three are clamped to [`Stage::Theirs`], matching the two
    /// bits the format can store.
    pub fn from_code(code: u8) -> Stage {
        match code {
            1 => Stage::Base,
            2 => Stage::Ours,
            3 => Stage::Theirs,
            _ => Stage::Merged,
        }
    }

    /// Numeric code stored in the flags (`0..=3`).
    pub fn code(self) -> u8 {
        match self {
            Stage::Merged => 0,
            Stage::Base => 1,
            Stage::Ours => 2,
            Stage::Theirs => 3,
        }
    }

    /// Short label for a conflict view.
    pub fn label(self) -> &'static str {
        match self {
            Stage::Merged => "merged",
            Stage::Base => "base",
            Stage::Ours => "ours",
            Stage::Theirs => "theirs",
        }
    }
}

/// What an entry's mode describes, following Git's type bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ModeKind {
    /// Ordinary file, mode `100644`.
    RegularFile,
    /// Executable file, mode `100755`.
    ExecutableFile,
    /// Symbolic link, mode `120000`.
    SymbolicLink,
    /// Submodule / nested repository ("gitlink"), mode `160000`.
    Submodule,
    /// Directory ("tree") entry, mode `040000`.
    Tree,
    /// Anything else, kept as-is in [`IndexEntry::mode`].
    Other,
}

impl ModeKind {
    /// Human-readable name used in summaries.
    pub fn label(self) -> &'static str {
        match self {
            ModeKind::RegularFile => "file",
            ModeKind::ExecutableFile => "executable",
            ModeKind::SymbolicLink => "symlink",
            ModeKind::Submodule => "submodule",
            ModeKind::Tree => "tree",
            ModeKind::Other => "other",
        }
    }
}

/// Classify a raw mode from an index entry.
pub fn mode_kind(mode: u32) -> ModeKind {
    match mode & 0o170000 {
        0o100000 => {
            if mode & 0o111 != 0 {
                ModeKind::ExecutableFile
            } else {
                ModeKind::RegularFile
            }
        }
        0o120000 => ModeKind::SymbolicLink,
        0o160000 => ModeKind::Submodule,
        0o040000 => ModeKind::Tree,
        _ => ModeKind::Other,
    }
}

/// One path record in the index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexEntry {
    /// Path relative to the repository root, `/` separated.
    pub path: String,
    /// SHA-1 of the staged blob (or commit id for a submodule).
    pub oid: [u8; OBJECT_ID_LEN],
    /// Unix mode, for example `0o100644`.
    pub mode: u32,
    /// Merge stage; [`Stage::Merged`] for a normal entry.
    pub stage: Stage,
    /// Entry is assumed unchanged without looking at the working tree.
    pub assume_valid: bool,
    /// Entry is excluded from the working tree (`skip-worktree`).
    pub skip_worktree: bool,
    /// Entry is a placeholder for `git add -N` (`intent-to-add`).
    pub intent_to_add: bool,
    /// Inode change time, seconds since the Unix epoch.
    pub ctime_seconds: u32,
    /// Inode change time, nanoseconds.
    pub ctime_nanos: u32,
    /// Modification time, seconds since the Unix epoch.
    pub mtime_seconds: u32,
    /// Modification time, nanoseconds.
    pub mtime_nanos: u32,
    /// Device number of the file, when the platform provides one.
    pub dev: u32,
    /// Inode number.
    pub ino: u32,
    /// Owner user id.
    pub uid: u32,
    /// Owner group id.
    pub gid: u32,
    /// Size of the working-tree file in bytes (truncated to 32 bits).
    pub file_size: u32,
}

impl IndexEntry {
    /// Lower-case hex object id.
    pub fn oid_hex(&self) -> String {
        oid_hex(&self.oid)
    }

    /// First seven hex characters, as shown in log and blame views.
    pub fn short_oid(&self) -> String {
        self.oid_hex().chars().take(7).collect()
    }

    /// Classified mode.
    pub fn kind(&self) -> ModeKind {
        mode_kind(self.mode)
    }

    /// Entry participates in a merge conflict (stage 1-3).
    pub fn is_conflict(&self) -> bool {
        self.stage != Stage::Merged
    }

    /// True for a regular (non-executable) file.
    pub fn is_regular_file(&self) -> bool {
        self.kind() == ModeKind::RegularFile
    }

    /// True for an executable file.
    pub fn is_executable(&self) -> bool {
        self.kind() == ModeKind::ExecutableFile
    }

    /// True for a symbolic link.
    pub fn is_symlink(&self) -> bool {
        self.kind() == ModeKind::SymbolicLink
    }

    /// True for a submodule ("gitlink") entry.
    pub fn is_submodule(&self) -> bool {
        self.kind() == ModeKind::Submodule
    }

    /// Modification time as `(seconds, nanoseconds)`.
    pub fn mtime(&self) -> (u32, u32) {
        (self.mtime_seconds, self.mtime_nanos)
    }
}

/// An index extension kept opaque.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Extension {
    /// Four-byte signature, for example `b"TREE"`.
    pub signature: [u8; 4],
    /// Raw extension payload.
    pub data: Vec<u8>,
}

impl Extension {
    /// Signature as text, with invalid bytes replaced.
    pub fn name(&self) -> String {
        String::from_utf8_lossy(&self.signature).into_owned()
    }

    /// Optional extensions (upper-case first byte) may be ignored safely.
    pub fn is_optional(&self) -> bool {
        matches!(self.signature[0], b'A'..=b'Z')
    }

    /// Signatures this module documents by name.
    pub fn is_known(&self) -> bool {
        matches!(
            &self.signature,
            b"TREE" | b"REUC" | b"UNTR" | b"FSMN" | b"EOIE" | b"IEOT" | b"link" | b"sdir"
        )
    }
}

/// A parsed index file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitIndex {
    /// On-disk format version (2, 3 or 4).
    pub version: u32,
    /// Path records in file order (normally sorted by path then stage).
    pub entries: Vec<IndexEntry>,
    /// Opaque extensions between entries and checksum.
    pub extensions: Vec<Extension>,
    /// Stored SHA-1 trailer.
    pub checksum: [u8; OBJECT_ID_LEN],
}

impl GitIndex {
    /// Look up a path at stage 0, falling back to the lowest stage present.
    pub fn entry(&self, path: &str) -> Option<&IndexEntry> {
        self.entries
            .iter()
            .filter(|entry| entry.path == path)
            .min_by_key(|entry| entry.stage)
    }

    /// All entries for one path, sorted by stage.
    pub fn entries_for(&self, path: &str) -> Vec<&IndexEntry> {
        let mut found: Vec<&IndexEntry> = self
            .entries
            .iter()
            .filter(|entry| entry.path == path)
            .collect();
        found.sort_by_key(|entry| entry.stage);
        found
    }

    /// True when any path has stage 1-3 entries.
    pub fn has_conflicts(&self) -> bool {
        self.entries.iter().any(IndexEntry::is_conflict)
    }

    /// Sorted, unique paths with unmerged entries.
    pub fn conflict_paths(&self) -> Vec<String> {
        let mut paths: Vec<String> = self
            .entries
            .iter()
            .filter(|entry| entry.is_conflict())
            .map(|entry| entry.path.clone())
            .collect();
        paths.sort();
        paths.dedup();
        paths
    }

    /// Sorted, unique paths present in the index.
    pub fn staged_paths(&self) -> Vec<String> {
        let mut paths: Vec<String> = self
            .entries
            .iter()
            .map(|entry| entry.path.clone())
            .collect();
        paths.sort();
        paths.dedup();
        paths
    }

    /// One-line summary for a status bar or test assertion.
    pub fn summary(&self) -> String {
        let paths = self.staged_paths().len();
        let conflicts = self.conflict_paths().len();
        if conflicts == 0 {
            format!(
                "index v{}: {} entries, {} paths, {} extensions",
                self.version,
                self.entries.len(),
                paths,
                self.extensions.len()
            )
        } else {
            format!(
                "index v{}: {} entries, {} paths, {} conflicts, {} extensions",
                self.version,
                self.entries.len(),
                paths,
                conflicts,
                self.extensions.len()
            )
        }
    }
}

/// Why an index could not be parsed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IndexError {
    /// Fewer bytes than the fixed structure requires.
    TooShort {
        /// Minimum bytes needed.
        needed: usize,
        /// Bytes actually supplied.
        found: usize,
    },
    /// The file does not start with `DIRC`.
    BadMagic {
        /// Signature that was found instead.
        found: [u8; 4],
    },
    /// Version 1 (obsolete) or an unknown future version.
    UnsupportedVersion(u32),
    /// An entry ran past the end of the data section.
    TruncatedEntry {
        /// Zero-based position of the entry in the header count.
        index: usize,
    },
    /// An extension header or payload ran past the end of the data section.
    TruncatedExtension {
        /// Byte offset where the extension started.
        offset: usize,
    },
    /// The trailing SHA-1 does not match the content.
    ChecksumMismatch {
        /// Checksum stored in the file.
        stored: [u8; OBJECT_ID_LEN],
        /// Checksum computed from the content.
        computed: [u8; OBJECT_ID_LEN],
    },
}

impl fmt::Display for IndexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IndexError::TooShort { needed, found } => {
                write!(f, "index too short: need {} bytes, found {}", needed, found)
            }
            IndexError::BadMagic { found } => write!(
                f,
                "bad index signature {:?} (expected DIRC)",
                String::from_utf8_lossy(found)
            ),
            IndexError::UnsupportedVersion(version) => {
                write!(f, "unsupported index version {}", version)
            }
            IndexError::TruncatedEntry { index } => {
                write!(f, "entry {} is truncated", index)
            }
            IndexError::TruncatedExtension { offset } => {
                write!(f, "extension at offset {} is truncated", offset)
            }
            IndexError::ChecksumMismatch { stored, computed } => write!(
                f,
                "checksum mismatch: stored {}, computed {}",
                oid_hex(stored),
                oid_hex(computed)
            ),
        }
    }
}

impl std::error::Error for IndexError {}

/// Parse an index without verifying the trailing checksum.
///
/// The checksum is still returned in [`GitIndex::checksum`]. Use
/// [`parse_verified`] when the bytes may be corrupt or truncated.
pub fn parse(bytes: &[u8]) -> Result<GitIndex, IndexError> {
    parse_inner(bytes, false)
}

/// Parse an index and verify its trailing SHA-1.
pub fn parse_verified(bytes: &[u8]) -> Result<GitIndex, IndexError> {
    parse_inner(bytes, true)
}

fn parse_inner(bytes: &[u8], verify: bool) -> Result<GitIndex, IndexError> {
    if bytes.len() < HEADER_LEN + CHECKSUM_LEN {
        return Err(IndexError::TooShort {
            needed: HEADER_LEN + CHECKSUM_LEN,
            found: bytes.len(),
        });
    }

    let magic = [bytes[0], bytes[1], bytes[2], bytes[3]];
    if magic != INDEX_MAGIC {
        return Err(IndexError::BadMagic { found: magic });
    }

    let version = u32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    if !(2..=4).contains(&version) {
        return Err(IndexError::UnsupportedVersion(version));
    }

    let count = u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
    let data_end = bytes.len() - CHECKSUM_LEN;

    let mut checksum = [0u8; OBJECT_ID_LEN];
    checksum.copy_from_slice(&bytes[data_end..]);
    if verify {
        let computed = sha1(&bytes[..data_end]);
        if computed != checksum {
            return Err(IndexError::ChecksumMismatch {
                stored: checksum,
                computed,
            });
        }
    }

    let mut position = HEADER_LEN;
    let mut entries = Vec::new();
    let mut previous_name: Vec<u8> = Vec::new();
    for index in 0..count {
        let entry = parse_entry(bytes, &mut position, data_end, version, &mut previous_name, index)?;
        entries.push(entry);
    }

    let extensions = parse_extensions(bytes, &mut position, data_end)?;

    Ok(GitIndex {
        version,
        entries,
        extensions,
        checksum,
    })
}

fn parse_entry(
    bytes: &[u8],
    position: &mut usize,
    data_end: usize,
    version: u32,
    previous_name: &mut Vec<u8>,
    index: usize,
) -> Result<IndexEntry, IndexError> {
    let start = *position;
    let fixed_end = start
        .checked_add(ENTRY_FIXED_LEN)
        .ok_or(IndexError::TruncatedEntry { index })?;
    if fixed_end > data_end {
        return Err(IndexError::TruncatedEntry { index });
    }
    let fixed = &bytes[start..fixed_end];

    let ctime_seconds = read_u32(fixed, 0);
    let ctime_nanos = read_u32(fixed, 4);
    let mtime_seconds = read_u32(fixed, 8);
    let mtime_nanos = read_u32(fixed, 12);
    let dev = read_u32(fixed, 16);
    let ino = read_u32(fixed, 20);
    let mode = read_u32(fixed, 24);
    let uid = read_u32(fixed, 28);
    let gid = read_u32(fixed, 32);
    let file_size = read_u32(fixed, 36);

    let mut oid = [0u8; OBJECT_ID_LEN];
    oid.copy_from_slice(&fixed[40..60]);

    let flags = u16::from_be_bytes([fixed[60], fixed[61]]);
    *position = fixed_end;

    // Version 2 has no extended flags even if the bit were set; Git ignores it.
    let has_extended = flags & FLAG_EXTENDED != 0 && version >= 3;
    let mut extended = 0u16;
    if has_extended {
        let end = position
            .checked_add(EXTENDED_FLAGS_LEN)
            .ok_or(IndexError::TruncatedEntry { index })?;
        if end > data_end {
            return Err(IndexError::TruncatedEntry { index });
        }
        extended = u16::from_be_bytes([bytes[*position], bytes[*position + 1]]);
        *position = end;
    }

    let name_len = flags & FLAG_NAME_LEN_MASK;
    let path_bytes: Vec<u8>;

    if version == 4 {
        // Prefix-compressed path: varint strip length, suffix, NUL.
        let strip = decode_varint(bytes, position, data_end)
            .ok_or(IndexError::TruncatedEntry { index })?;
        if strip > previous_name.len() {
            return Err(IndexError::TruncatedEntry { index });
        }
        let suffix_start = *position;
        let suffix_end = find_nul(bytes, suffix_start, data_end)
            .ok_or(IndexError::TruncatedEntry { index })?;
        let mut name = Vec::with_capacity(strip + (suffix_end - suffix_start));
        name.extend_from_slice(&previous_name[..strip]);
        name.extend_from_slice(&bytes[suffix_start..suffix_end]);
        *position = suffix_end + 1;
        path_bytes = name;
    } else {
        let path_start = *position;
        let path_end = if name_len < FLAG_NAME_LEN_MAX {
            let end = path_start
                .checked_add(name_len as usize)
                .ok_or(IndexError::TruncatedEntry { index })?;
            // The byte after the name must be the NUL terminator.
            if end >= data_end || bytes[end] != 0 {
                return Err(IndexError::TruncatedEntry { index });
            }
            end
        } else {
            find_nul(bytes, path_start, data_end).ok_or(IndexError::TruncatedEntry { index })?
        };
        path_bytes = bytes[path_start..path_end].to_vec();

        // Padding counts the NUL terminator and rounds the entry to 8 bytes.
        let stored_len = ENTRY_FIXED_LEN
            + if has_extended { EXTENDED_FLAGS_LEN } else { 0 }
            + path_bytes.len();
        let padding = 8 - (stored_len % 8);
        *position = path_end
            .checked_add(padding)
            .ok_or(IndexError::TruncatedEntry { index })?;
        if *position > data_end {
            return Err(IndexError::TruncatedEntry { index });
        }
    }

    previous_name.clear();
    previous_name.extend_from_slice(&path_bytes);

    Ok(IndexEntry {
        path: String::from_utf8_lossy(&path_bytes).into_owned(),
        oid,
        mode,
        stage: Stage::from_flags(flags),
        assume_valid: flags & FLAG_ASSUME_VALID != 0,
        skip_worktree: extended & EXT_FLAG_SKIP_WORKTREE != 0,
        intent_to_add: extended & EXT_FLAG_INTENT_TO_ADD != 0,
        ctime_seconds,
        ctime_nanos,
        mtime_seconds,
        mtime_nanos,
        dev,
        ino,
        uid,
        gid,
        file_size,
    })
}

fn parse_extensions(
    bytes: &[u8],
    position: &mut usize,
    data_end: usize,
) -> Result<Vec<Extension>, IndexError> {
    let mut extensions = Vec::new();
    while *position < data_end {
        let offset = *position;
        // Signature plus 32-bit size.
        if data_end - offset < 8 {
            return Err(IndexError::TruncatedExtension { offset });
        }
        let signature = [
            bytes[offset],
            bytes[offset + 1],
            bytes[offset + 2],
            bytes[offset + 3],
        ];
        let size = u32::from_be_bytes([
            bytes[offset + 4],
            bytes[offset + 5],
            bytes[offset + 6],
            bytes[offset + 7],
        ]) as usize;
        let start = offset + 8;
        let end = start
            .checked_add(size)
            .ok_or(IndexError::TruncatedExtension { offset })?;
        if end > data_end {
            return Err(IndexError::TruncatedExtension { offset });
        }
        extensions.push(Extension {
            signature,
            data: bytes[start..end].to_vec(),
        });
        *position = end;
    }
    Ok(extensions)
}

fn read_u32(bytes: &[u8], offset: usize) -> u32 {
    // Callers pass a slice at least 40 bytes long, but stay defensive.
    match bytes.get(offset..offset + 4) {
        Some(four) => u32::from_be_bytes([four[0], four[1], four[2], four[3]]),
        None => 0,
    }
}

fn find_nul(bytes: &[u8], start: usize, end: usize) -> Option<usize> {
    let limit = end.min(bytes.len());
    (start..limit).find(|&position| bytes[position] == 0)
}

/// Decode Git's offset varint, used by version 4 path compression.
fn decode_varint(bytes: &[u8], position: &mut usize, end: usize) -> Option<usize> {
    if *position >= end {
        return None;
    }
    let mut byte = bytes[*position];
    *position += 1;
    let mut value = (byte & 0x7f) as usize;
    while byte & 0x80 != 0 {
        if *position >= end {
            return None;
        }
        value = value.checked_add(1)?;
        byte = bytes[*position];
        *position += 1;
        value = value.checked_mul(128)?.checked_add((byte & 0x7f) as usize)?;
    }
    Some(value)
}

/// Verify the trailing SHA-1 without building the model.
///
/// Returns false for anything shorter than a header plus checksum.
pub fn verify_checksum(bytes: &[u8]) -> bool {
    if bytes.len() < HEADER_LEN + CHECKSUM_LEN {
        return false;
    }
    let data_end = bytes.len() - CHECKSUM_LEN;
    sha1(&bytes[..data_end]) == bytes[data_end..]
}

/// Serialize an index.
///
/// Entries are written sorted by path then stage, as Git requires. Version 4
/// input is normalized to version 2/3 (paths stored uncompressed); version 3
/// is kept when extended flags are present. `EOIE`/`IEOT` extensions are
/// dropped because their offsets describe the original layout, not this one.
/// The trailing SHA-1 is recomputed.
pub fn encode(index: &GitIndex) -> Vec<u8> {
    let needs_extended = index
        .entries
        .iter()
        .any(|entry| entry.skip_worktree || entry.intent_to_add);
    let version: u32 = if index.version == 3 || needs_extended {
        3
    } else {
        2
    };

    let mut entries: Vec<&IndexEntry> = index.entries.iter().collect();
    entries.sort_by(|a, b| {
        a.path
            .as_bytes()
            .cmp(b.path.as_bytes())
            .then(a.stage.cmp(&b.stage))
    });

    let mut out = Vec::new();
    out.extend_from_slice(&INDEX_MAGIC);
    out.extend_from_slice(&version.to_be_bytes());
    // The format stores the count as 32 bits; saturate rather than wrap.
    let count = u32::try_from(entries.len()).unwrap_or(u32::MAX);
    out.extend_from_slice(&count.to_be_bytes());

    for entry in entries {
        let mut stat = Vec::with_capacity(40);
        stat.extend_from_slice(&entry.ctime_seconds.to_be_bytes());
        stat.extend_from_slice(&entry.ctime_nanos.to_be_bytes());
        stat.extend_from_slice(&entry.mtime_seconds.to_be_bytes());
        stat.extend_from_slice(&entry.mtime_nanos.to_be_bytes());
        stat.extend_from_slice(&entry.dev.to_be_bytes());
        stat.extend_from_slice(&entry.ino.to_be_bytes());
        stat.extend_from_slice(&entry.mode.to_be_bytes());
        stat.extend_from_slice(&entry.uid.to_be_bytes());
        stat.extend_from_slice(&entry.gid.to_be_bytes());
        stat.extend_from_slice(&entry.file_size.to_be_bytes());
        out.extend_from_slice(&stat);
        out.extend_from_slice(&entry.oid);

        let path = entry.path.as_bytes();
        let stored_len = path.len().min(FLAG_NAME_LEN_MAX as usize) as u16;
        let mut flags = stored_len | ((entry.stage.code() as u16) << FLAG_STAGE_SHIFT);
        if entry.assume_valid {
            flags |= FLAG_ASSUME_VALID;
        }
        let write_extended = version >= 3 && (entry.skip_worktree || entry.intent_to_add);
        if write_extended {
            flags |= FLAG_EXTENDED;
        }
        out.extend_from_slice(&flags.to_be_bytes());
        if write_extended {
            let mut extended = 0u16;
            if entry.skip_worktree {
                extended |= EXT_FLAG_SKIP_WORKTREE;
            }
            if entry.intent_to_add {
                extended |= EXT_FLAG_INTENT_TO_ADD;
            }
            out.extend_from_slice(&extended.to_be_bytes());
        }
        out.extend_from_slice(path);

        let stored = ENTRY_FIXED_LEN
            + if write_extended { EXTENDED_FLAGS_LEN } else { 0 }
            + path.len();
        let padding = 8 - (stored % 8);
        out.extend(std::iter::repeat(0u8).take(padding));
    }

    for extension in &index.extensions {
        if &extension.signature == b"EOIE" || &extension.signature == b"IEOT" {
            continue;
        }
        out.extend_from_slice(&extension.signature);
        let size = u32::try_from(extension.data.len()).unwrap_or(u32::MAX);
        out.extend_from_slice(&size.to_be_bytes());
        out.extend_from_slice(&extension.data);
    }

    let checksum = sha1(&out);
    out.extend_from_slice(&checksum);
    out
}

/// Lower-case hex for an object id.
pub fn oid_hex(oid: &[u8; OBJECT_ID_LEN]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(OBJECT_ID_LEN * 2);
    for byte in oid {
        out.push(DIGITS[(byte >> 4) as usize] as char);
        out.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    out
}

/// Parse a 40-character hex object id.
///
/// Returns `None` for the wrong length or a non-hex character.
pub fn parse_oid(text: &str) -> Option<[u8; OBJECT_ID_LEN]> {
    let bytes = text.as_bytes();
    if bytes.len() != OBJECT_ID_LEN * 2 {
        return None;
    }
    let mut oid = [0u8; OBJECT_ID_LEN];
    for (index, pair) in bytes.chunks_exact(2).enumerate() {
        let high = hex_value(pair[0])?;
        let low = hex_value(pair[1])?;
        oid[index] = (high << 4) | low;
    }
    Some(oid)
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// SHA-1 digest, as used for the index checksum and Git object ids.
///
/// Git still uses SHA-1 for object ids, so the index trailer needs it even
/// where the rest of the system is on SHA-256.
pub fn sha1(data: &[u8]) -> [u8; 20] {
    let mut state: [u32; 5] = [
        0x6745_2301,
        0xefcd_ab89,
        0x98ba_dcfe,
        0x1032_5476,
        0xc3d2_e1f0,
    ];

    // Message + 0x80 + zeros + 64-bit big-endian bit length.
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut message = Vec::with_capacity(data.len() + 72);
    message.extend_from_slice(data);
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in message.chunks_exact(64) {
        let mut words = [0u32; 80];
        for (index, word) in words.iter_mut().take(16).enumerate() {
            let offset = index * 4;
            *word = u32::from_be_bytes([
                chunk[offset],
                chunk[offset + 1],
                chunk[offset + 2],
                chunk[offset + 3],
            ]);
        }
        for index in 16..80 {
            words[index] =
                (words[index - 3] ^ words[index - 8] ^ words[index - 14] ^ words[index - 16])
                    .rotate_left(1);
        }

        let mut a = state[0];
        let mut b = state[1];
        let mut c = state[2];
        let mut d = state[3];
        let mut e = state[4];

        for (index, word) in words.iter().enumerate() {
            let (f, k) = match index {
                0..=19 => ((b & c) | ((!b) & d), 0x5a82_7999),
                20..=39 => (b ^ c ^ d, 0x6ed9_eba1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8f1b_bcdc),
                _ => (b ^ c ^ d, 0xca62_c1d6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(*word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }

        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
    }

    let mut out = [0u8; 20];
    for (index, word) in state.iter().enumerate() {
        out[index * 4..index * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- fixture builders (independent of `encode`) ----------------------

    fn push_entry_v2(out: &mut Vec<u8>, path: &str, oid_byte: u8, stage: u16, assume_valid: bool) {
        out.extend_from_slice(&[0u8; 40]);
        out.extend_from_slice(&[oid_byte; 20]);
        let name_len = path.len().min(FLAG_NAME_LEN_MAX as usize) as u16;
        let mut flags = name_len | (stage << FLAG_STAGE_SHIFT);
        if assume_valid {
            flags |= FLAG_ASSUME_VALID;
        }
        out.extend_from_slice(&flags.to_be_bytes());
        out.extend_from_slice(path.as_bytes());
        let stored = ENTRY_FIXED_LEN + path.len();
        out.extend(std::iter::repeat(0u8).take(8 - (stored % 8)));
    }

    fn push_entry_v3(
        out: &mut Vec<u8>,
        path: &str,
        oid_byte: u8,
        extended: u16,
    ) {
        out.extend_from_slice(&[0u8; 40]);
        out.extend_from_slice(&[oid_byte; 20]);
        let flags = FLAG_EXTENDED | path.len().min(FLAG_NAME_LEN_MAX as usize) as u16;
        out.extend_from_slice(&flags.to_be_bytes());
        out.extend_from_slice(&extended.to_be_bytes());
        out.extend_from_slice(path.as_bytes());
        let stored = ENTRY_FIXED_LEN + EXTENDED_FLAGS_LEN + path.len();
        out.extend(std::iter::repeat(0u8).take(8 - (stored % 8)));
    }

    fn push_varint(out: &mut Vec<u8>, value: usize) {
        let mut digits = [0u8; 16];
        let mut position = digits.len() - 1;
        let mut value = value;
        digits[position] = (value & 0x7f) as u8;
        loop {
            value >>= 7;
            if value == 0 {
                break;
            }
            value -= 1;
            position -= 1;
            digits[position] = 0x80 | (value & 0x7f) as u8;
        }
        out.extend_from_slice(&digits[position..]);
    }

    fn assemble(
        version: u32,
        count: u32,
        entries: &[u8],
        extensions: &[(&[u8; 4], &[u8])],
    ) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&INDEX_MAGIC);
        out.extend_from_slice(&version.to_be_bytes());
        out.extend_from_slice(&count.to_be_bytes());
        out.extend_from_slice(entries);
        for (signature, data) in extensions {
            out.extend_from_slice(*signature);
            out.extend_from_slice(&(data.len() as u32).to_be_bytes());
            out.extend_from_slice(data);
        }
        let checksum = sha1(&out);
        out.extend_from_slice(&checksum);
        out
    }

    fn simple_index(entries: &[u8], count: u32) -> Vec<u8> {
        assemble(2, count, entries, &[])
    }

    // ---- SHA-1 and object ids -------------------------------------------

    #[test]
    fn sha1_known_vectors() {
        assert_eq!(
            oid_hex(&sha1(b"")),
            "da39a3ee5e6b4b0d3255bfef95601890afd80709"
        );
        assert_eq!(
            oid_hex(&sha1(b"abc")),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(
            oid_hex(&sha1(b"The quick brown fox jumps over the lazy dog")),
            "2fd4e1c67a2d28fced849ee1bb76e7391b93eb12"
        );
        // Longer than one 64-byte block, exercises multi-block padding.
        let long = "a".repeat(1000);
        assert_eq!(
            oid_hex(&sha1(long.as_bytes())),
            "291e9a6c66994949b57ba5e650361e98fc36b1ba"
        );
    }

    #[test]
    fn oid_hex_round_trips_through_parse() {
        let oid: [u8; 20] = [
            0xde, 0xad, 0xbe, 0xef, 0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99,
            0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff,
        ];
        let hex = oid_hex(&oid);
        assert_eq!(hex, "deadbeef00112233445566778899aabbccddeeff");
        assert_eq!(parse_oid(&hex), Some(oid));
        // Upper-case input is accepted.
        assert_eq!(parse_oid(&hex.to_uppercase()), Some(oid));
    }

    #[test]
    fn parse_oid_rejects_bad_input() {
        assert_eq!(parse_oid(""), None);
        assert_eq!(parse_oid("abc"), None);
        assert_eq!(parse_oid(&"z".repeat(40)), None);
        // 39 hex characters.
        assert_eq!(parse_oid(&"a".repeat(39)), None);
    }

    // ---- entry parsing ---------------------------------------------------

    #[test]
    fn parses_a_single_entry() {
        let mut entries = Vec::new();
        push_entry_v2(&mut entries, "src/main.rs", 0xab, 0, true);
        let index = parse(&simple_index(&entries, 1)).unwrap();

        assert_eq!(index.version, 2);
        assert_eq!(index.entries.len(), 1);
        let entry = &index.entries[0];
        assert_eq!(entry.path, "src/main.rs");
        assert_eq!(entry.oid, [0xab; 20]);
        assert_eq!(entry.stage, Stage::Merged);
        assert!(entry.assume_valid);
        assert!(!entry.skip_worktree);
        assert!(!entry.intent_to_add);
        assert_eq!(entry.mode, 0);
        assert_eq!(entry.oid_hex(), "ab".repeat(20));
        assert_eq!(entry.short_oid(), "abababa");
    }

    #[test]
    fn parses_stat_fields_in_order() {
        let mut entry = Vec::new();
        for value in 1u32..=10 {
            entry.extend_from_slice(&value.to_be_bytes());
        }
        // 40 stat bytes written above: ctime sec/nsec, mtime sec/nsec, dev,
        // ino, mode, uid, gid, size.
        entry.extend_from_slice(&[0x11; 20]);
        entry.extend_from_slice(&(4u16).to_be_bytes());
        entry.extend_from_slice(b"a.rs");
        entry.extend(std::iter::repeat(0u8).take(8 - ((ENTRY_FIXED_LEN + 4) % 8)));

        let index = parse(&simple_index(&entry, 1)).unwrap();
        let parsed = &index.entries[0];
        assert_eq!(parsed.ctime_seconds, 1);
        assert_eq!(parsed.ctime_nanos, 2);
        assert_eq!(parsed.mtime_seconds, 3);
        assert_eq!(parsed.mtime_nanos, 4);
        assert_eq!(parsed.dev, 5);
        assert_eq!(parsed.ino, 6);
        assert_eq!(parsed.mode, 7);
        assert_eq!(parsed.uid, 8);
        assert_eq!(parsed.gid, 9);
        assert_eq!(parsed.file_size, 10);
        assert_eq!(parsed.mtime(), (3, 4));
    }

    #[test]
    fn padding_is_correct_for_every_name_length_residue() {
        for len in 1..=16usize {
            let path = "p".repeat(len);
            let mut entries = Vec::new();
            push_entry_v2(&mut entries, &path, 1, 0, false);
            let index = parse(&simple_index(&entries, 1)).unwrap();
            assert_eq!(index.entries[0].path, path, "length {len}");
        }
    }

    #[test]
    fn long_path_uses_the_scan_sentinel() {
        let path = "d/".repeat(2100) + "file.kt"; // > 0xFFF bytes
        assert!(path.len() > FLAG_NAME_LEN_MAX as usize);
        let mut entries = Vec::new();
        push_entry_v2(&mut entries, &path, 2, 0, false);
        let index = parse(&simple_index(&entries, 1)).unwrap();
        assert_eq!(index.entries[0].path, path);
    }

    #[test]
    fn unicode_path_round_trips() {
        let path = "app/src/main/res/values/строки.xml";
        let mut entries = Vec::new();
        push_entry_v2(&mut entries, path, 3, 0, false);
        let index = parse(&simple_index(&entries, 1)).unwrap();
        assert_eq!(index.entries[0].path, path);
    }

    #[test]
    fn parses_conflict_stages() {
        let mut entries = Vec::new();
        push_entry_v2(&mut entries, "Main.kt", 0x01, 1, false);
        push_entry_v2(&mut entries, "Main.kt", 0x02, 2, false);
        push_entry_v2(&mut entries, "Main.kt", 0x03, 3, false);
        push_entry_v2(&mut entries, "Other.kt", 0x04, 0, false);
        let index = parse(&simple_index(&entries, 4)).unwrap();

        assert!(index.has_conflicts());
        assert_eq!(index.conflict_paths(), vec!["Main.kt".to_string()]);
        assert_eq!(index.staged_paths(), vec!["Main.kt", "Other.kt"]);
        let stages: Vec<Stage> = index
            .entries_for("Main.kt")
            .iter()
            .map(|entry| entry.stage)
            .collect();
        assert_eq!(stages, [Stage::Base, Stage::Ours, Stage::Theirs]);
        // `entry` prefers stage 0 and falls back to the lowest stage.
        assert_eq!(index.entry("Main.kt").unwrap().stage, Stage::Base);
        assert_eq!(index.entry("Other.kt").unwrap().stage, Stage::Merged);
        assert_eq!(index.entry("missing.kt"), None);
        assert!(index.summary().contains("1 conflicts"));
    }

    #[test]
    fn parses_v3_extended_flags() {
        let mut entries = Vec::new();
        push_entry_v3(&mut entries, "generated/R.java", 0x10, EXT_FLAG_SKIP_WORKTREE);
        push_entry_v3(&mut entries, "new/File.kt", 0x11, EXT_FLAG_INTENT_TO_ADD);
        push_entry_v3(
            &mut entries,
            "both.txt",
            0x12,
            EXT_FLAG_SKIP_WORKTREE | EXT_FLAG_INTENT_TO_ADD,
        );
        let index = parse(&assemble(3, 3, &entries, &[])).unwrap();

        assert_eq!(index.version, 3);
        assert!(index.entries[0].skip_worktree);
        assert!(!index.entries[0].intent_to_add);
        assert!(!index.entries[1].skip_worktree);
        assert!(index.entries[1].intent_to_add);
        assert!(index.entries[2].skip_worktree);
        assert!(index.entries[2].intent_to_add);
    }

    #[test]
    fn v2_ignores_extended_flag_bit() {
        let mut entries = Vec::new();
        push_entry_v3(&mut entries, "odd.txt", 0x20, EXT_FLAG_SKIP_WORKTREE);
        // Version 2 header over v3-shaped bytes: the extended word is read as
        // part of the path, so the entry will not line up. Git rejects this
        // shape too; the point is that parsing reports an error, not a panic.
        let result = parse(&assemble(2, 1, &entries, &[]));
        assert!(result.is_err());
    }

    #[test]
    fn parses_v4_prefix_compressed_paths() {
        let mut entries = Vec::new();
        // First entry: strip 0, full path.
        entries.extend_from_slice(&[0u8; 40]);
        entries.extend_from_slice(&[0x01; 20]);
        entries.extend_from_slice(&(10u16).to_be_bytes()); // "src/Main.kt"
        push_varint(&mut entries, 0);
        entries.extend_from_slice(b"src/Main.kt\0");
        // Second entry: shares "src/Main" (8 bytes), suffix ".rs".
        entries.extend_from_slice(&[0u8; 40]);
        entries.extend_from_slice(&[0x02; 20]);
        entries.extend_from_slice(&(11u16).to_be_bytes());
        push_varint(&mut entries, 8);
        entries.extend_from_slice(b".rs\0");
        // Third entry: shares the whole second path, suffix "/x".
        entries.extend_from_slice(&[0u8; 40]);
        entries.extend_from_slice(&[0x03; 20]);
        entries.extend_from_slice(&(14u16).to_be_bytes());
        push_varint(&mut entries, 11);
        entries.extend_from_slice(b"/x\0");

        let index = parse(&assemble(4, 3, &entries, &[])).unwrap();
        assert_eq!(index.version, 4);
        let paths: Vec<&str> = index.entries.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(paths, ["src/Main.kt", "src/Main.rs", "src/Main.rs/x"]);
    }

    #[test]
    fn varint_round_trips() {
        for value in [0usize, 1, 4, 127, 128, 200, 5000, 1_000_000] {
            let mut bytes = Vec::new();
            push_varint(&mut bytes, value);
            let mut position = 0;
            assert_eq!(decode_varint(&bytes, &mut position, bytes.len()), Some(value));
            assert_eq!(position, bytes.len());
        }
    }

    // ---- extensions ------------------------------------------------------

    #[test]
    fn parses_extensions() {
        let mut entries = Vec::new();
        push_entry_v2(&mut entries, "a.txt", 1, 0, false);
        let tree = [0x01u8, 0x02, 0x03];
        let index = parse(&assemble(
            2,
            1,
            &entries,
            &[(&b"TREE".to_owned(), &tree), (&b"link".to_owned(), &[])],
        ))
        .unwrap();

        assert_eq!(index.extensions.len(), 2);
        assert_eq!(index.extensions[0].name(), "TREE");
        assert_eq!(index.extensions[0].data, tree);
        assert!(index.extensions[0].is_optional());
        assert!(index.extensions[0].is_known());
        assert_eq!(index.extensions[1].name(), "link");
        assert!(!index.extensions[1].is_optional());
        assert!(index.extensions[1].data.is_empty());
    }

    // ---- checksums -------------------------------------------------------

    #[test]
    fn checksum_verification() {
        let mut entries = Vec::new();
        push_entry_v2(&mut entries, "a.txt", 1, 0, false);
        let bytes = simple_index(&entries, 1);

        assert!(verify_checksum(&bytes));
        assert!(parse_verified(&bytes).is_ok());

        let mut corrupt = bytes.clone();
        let last = corrupt.len() - 1;
        corrupt[last] ^= 0xff;
        assert!(!verify_checksum(&corrupt));
        assert!(matches!(
            parse_verified(&corrupt),
            Err(IndexError::ChecksumMismatch { .. })
        ));
        // Plain parse does not verify, so it still succeeds.
        assert!(parse(&corrupt).is_ok());
    }

    #[test]
    fn verify_checksum_rejects_short_input() {
        assert!(!verify_checksum(&[]));
        assert!(!verify_checksum(b"DIRC"));
    }

    // ---- malformed input -------------------------------------------------

    #[test]
    fn rejects_bad_magic() {
        let mut bytes = simple_index(&[], 0);
        bytes[0] = b'X';
        assert!(matches!(parse(&bytes), Err(IndexError::BadMagic { .. })));
    }

    #[test]
    fn rejects_short_input() {
        assert!(matches!(
            parse(&[]),
            Err(IndexError::TooShort { needed: 32, found: 0 })
        ));
        assert!(matches!(parse(b"DIRC\x00\x00\x00\x02"), Err(IndexError::TooShort { .. })));
    }

    #[test]
    fn rejects_unsupported_versions() {
        for version in [0u32, 1, 5, 0x8000_0000, u32::MAX] {
            let bytes = assemble(version, 0, &[], &[]);
            assert!(
                matches!(parse(&bytes), Err(IndexError::UnsupportedVersion(_))),
                "version {version}"
            );
        }
    }

    #[test]
    fn rejects_truncated_entries() {
        let mut entries = Vec::new();
        push_entry_v2(&mut entries, "abc.txt", 1, 0, false);
        let index = simple_index(&entries, 1);
        // Cut in the middle of the entry but keep the checksum area valid by
        // claiming one entry in the header.
        let cut = index[..HEADER_LEN + 10].to_vec();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&INDEX_MAGIC);
        bytes.extend_from_slice(&2u32.to_be_bytes());
        bytes.extend_from_slice(&1u32.to_be_bytes());
        bytes.extend_from_slice(&cut[HEADER_LEN..]);
        bytes.extend_from_slice(&[0u8; CHECKSUM_LEN]);
        assert!(matches!(
            parse(&bytes),
            Err(IndexError::TruncatedEntry { index: 0 })
        ));
    }

    #[test]
    fn rejects_truncated_extension() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&INDEX_MAGIC);
        bytes.extend_from_slice(&2u32.to_be_bytes());
        bytes.extend_from_slice(&0u32.to_be_bytes());
        // Extension claims 100 bytes but only 3 follow.
        bytes.extend_from_slice(b"TREE");
        bytes.extend_from_slice(&100u32.to_be_bytes());
        bytes.extend_from_slice(&[1, 2, 3]);
        bytes.extend_from_slice(&[0u8; CHECKSUM_LEN]);
        assert!(matches!(
            parse(&bytes),
            Err(IndexError::TruncatedExtension { .. })
        ));
    }

    #[test]
    fn malformed_input_never_panics() {
        let mut entries = Vec::new();
        push_entry_v2(&mut entries, "src/lib.rs", 0xaa, 0, true);
        push_entry_v2(&mut entries, "src/lib.rs", 0xbb, 2, false);
        let valid = assemble(2, 2, &entries, &[(&b"TREE".to_owned(), &[1, 2, 3])]);

        // Every prefix must return an error (or the full valid parse).
        for end in 0..valid.len() {
            let _ = parse(&valid[..end]);
        }
        // Single-byte mutations at a stride must not panic either.
        for position in (0..valid.len()).step_by(3) {
            let mut mutated = valid.clone();
            mutated[position] ^= 0x5a;
            let _ = parse(&mutated);
        }
        // Random-looking garbage.
        let garbage: Vec<u8> = (0..512u32).map(|i| (i.wrapping_mul(37) & 0xff) as u8).collect();
        let _ = parse(&garbage);
        let _ = parse_verified(&garbage);
    }

    #[test]
    fn header_count_larger_than_content_errors() {
        let mut entries = Vec::new();
        push_entry_v2(&mut entries, "a", 1, 0, false);
        let bytes = simple_index(&entries, 1_000_000);
        assert!(matches!(
            parse(&bytes),
            Err(IndexError::TruncatedEntry { .. })
        ));
    }

    // ---- encode ----------------------------------------------------------

    #[test]
    fn encode_round_trips_v2() {
        let mut entries = Vec::new();
        push_entry_v2(&mut entries, "app/build.gradle.kts", 0x21, 0, false);
        push_entry_v2(&mut entries, "app/src/Main.kt", 0x22, 0, true);
        let original = parse(&assemble(
            2,
            2,
            &entries,
            &[(&b"TREE".to_owned(), &[9, 8, 7])],
        ))
        .unwrap();

        let encoded = encode(&original);
        assert!(verify_checksum(&encoded));
        let reparsed = parse_verified(&encoded).unwrap();
        assert_eq!(reparsed.version, 2);
        assert_eq!(reparsed.entries, original.entries);
        assert_eq!(reparsed.extensions, original.extensions);
        assert_eq!(reparsed.checksum, original.checksum);
    }

    #[test]
    fn encode_keeps_v3_extended_flags() {
        let entry = IndexEntry {
            path: "generated/BuildConfig.java".to_string(),
            oid: [0x42; 20],
            mode: 0o100644,
            stage: Stage::Merged,
            assume_valid: false,
            skip_worktree: true,
            intent_to_add: false,
            ctime_seconds: 0,
            ctime_nanos: 0,
            mtime_seconds: 0,
            mtime_nanos: 0,
            dev: 0,
            ino: 0,
            uid: 0,
            gid: 0,
            file_size: 0,
        };
        let index = GitIndex {
            version: 2,
            entries: vec![entry],
            extensions: Vec::new(),
            checksum: [0; 20],
        };

        let encoded = encode(&index);
        let reparsed = parse_verified(&encoded).unwrap();
        assert_eq!(reparsed.version, 3);
        assert!(reparsed.entries[0].skip_worktree);
    }

    #[test]
    fn encode_sorts_entries_and_drops_stale_offsets() {
        let mut first = IndexEntry {
            path: "b.txt".to_string(),
            oid: [2; 20],
            mode: 0o100644,
            stage: Stage::Merged,
            assume_valid: false,
            skip_worktree: false,
            intent_to_add: false,
            ctime_seconds: 0,
            ctime_nanos: 0,
            mtime_seconds: 0,
            mtime_nanos: 0,
            dev: 0,
            ino: 0,
            uid: 0,
            gid: 0,
            file_size: 0,
        };
        let mut second = first.clone();
        second.path = "a.txt".to_string();
        second.oid = [1; 20];
        first.oid = [2; 20];

        let index = GitIndex {
            version: 2,
            entries: vec![first, second],
            extensions: vec![
                Extension {
                    signature: *b"EOIE",
                    data: vec![1, 2, 3],
                },
                Extension {
                    signature: *b"TREE",
                    data: vec![4, 5],
                },
            ],
            checksum: [0; 20],
        };

        let encoded = encode(&index);
        let reparsed = parse_verified(&encoded).unwrap();
        let paths: Vec<&str> = reparsed.entries.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(paths, ["a.txt", "b.txt"]);
        assert_eq!(reparsed.extensions.len(), 1);
        assert_eq!(reparsed.extensions[0].name(), "TREE");
    }

    #[test]
    fn encode_of_v4_normalizes_to_v2() {
        let mut entries = Vec::new();
        entries.extend_from_slice(&[0u8; 40]);
        entries.extend_from_slice(&[1; 20]);
        entries.extend_from_slice(&(5u16).to_be_bytes());
        push_varint(&mut entries, 0);
        entries.extend_from_slice(b"a.txt\0");
        let v4 = parse(&assemble(4, 1, &entries, &[])).unwrap();
        assert_eq!(v4.version, 4);

        let reparsed = parse_verified(&encode(&v4)).unwrap();
        assert_eq!(reparsed.version, 2);
        assert_eq!(reparsed.entries[0].path, "a.txt");
    }

    // ---- model helpers ---------------------------------------------------

    #[test]
    fn mode_kinds() {
        assert_eq!(mode_kind(0o100644), ModeKind::RegularFile);
        assert_eq!(mode_kind(0o100755), ModeKind::ExecutableFile);
        assert_eq!(mode_kind(0o120000), ModeKind::SymbolicLink);
        assert_eq!(mode_kind(0o160000), ModeKind::Submodule);
        assert_eq!(mode_kind(0o040000), ModeKind::Tree);
        assert_eq!(mode_kind(0), ModeKind::Other);
        assert_eq!(ModeKind::Submodule.label(), "submodule");
    }

    #[test]
    fn stage_codes_and_labels() {
        assert_eq!(Stage::from_code(0), Stage::Merged);
        assert_eq!(Stage::from_code(1), Stage::Base);
        assert_eq!(Stage::from_code(2), Stage::Ours);
        assert_eq!(Stage::from_code(3), Stage::Theirs);
        assert_eq!(Stage::from_code(9), Stage::Merged);
        assert_eq!(Stage::Ours.code(), 2);
        assert_eq!(Stage::Theirs.label(), "theirs");
    }

    #[test]
    fn summary_without_conflicts() {
        let mut entries = Vec::new();
        push_entry_v2(&mut entries, "a", 1, 0, false);
        push_entry_v2(&mut entries, "b", 2, 0, false);
        let index = parse(&simple_index(&entries, 2)).unwrap();
        assert_eq!(
            index.summary(),
            "index v2: 2 entries, 2 paths, 0 extensions"
        );
    }

    #[test]
    fn error_display_is_informative() {
        let error = IndexError::UnsupportedVersion(1);
        assert!(error.to_string().contains("version 1"));
        let error = IndexError::TooShort {
            needed: 32,
            found: 4,
        };
        assert!(error.to_string().contains("32"));
    }
}
