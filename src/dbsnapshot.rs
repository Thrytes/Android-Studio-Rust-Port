//! Database Inspector snapshots and SQL classification.
//!
//! The inspector pulls a database off a device by copying the database file
//! together with its `-wal` and `-shm` companions: a committed row can still
//! live in the write-ahead log, so copying only `notes.db` would silently
//! lose recent data. [`plan`] describes that copy, and [`snapshot_dir`]
//! picks a local directory for it without ever letting a device-supplied
//! selection escape the snapshot root.
//!
//! The inspector also decides whether a statement typed in its query console
//! is safe to run against a read-only connection. [`classify`] does that with
//! a small SQL scanner instead of a full parser: it strips comments, ignores
//! keywords and semicolons inside string literals, and treats anything it
//! does not positively recognise as a read as a write.
//!
//! The module is self-contained (std only) so it can be compiled and tested
//! on its own.

use std::path::{Path, PathBuf};

/// Remote database files the inspector should pull for a snapshot.
///
/// [`files`](SnapshotPlan::files) holds plain file names, not full paths;
/// they are relative to [`remote_dir`](SnapshotPlan::remote_dir) on the
/// device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotPlan {
    pub remote_dir: String,
    pub database: String,
    pub files: Vec<String>,
}

/// Splits a device database path into its directory and file names.
///
/// `/data/data/<pkg>/databases/notes.db` becomes the directory
/// `/data/data/<pkg>/databases` and the files `notes.db`, `notes.db-wal`
/// and `notes.db-shm`. All three are copied because SQLite may keep
/// committed rows in the WAL until a checkpoint.
pub fn plan(database_path: &str) -> SnapshotPlan {
    // Trailing slashes would otherwise turn the last directory into the
    // "database name"; an empty name means there is nothing to copy.
    let trimmed = database_path.trim_end_matches('/');
    let (remote_dir, database) = if database_path.ends_with('/') {
        (trimmed, "")
    } else {
        match trimmed.rfind('/') {
            Some(idx) => (&trimmed[..idx], &trimmed[idx + 1..]),
            None => ("", trimmed),
        }
    };
    let files = if database.is_empty() {
        Vec::new()
    } else {
        vec![
            database.to_owned(),
            format!("{database}-wal"),
            format!("{database}-shm"),
        ]
    };
    SnapshotPlan {
        remote_dir: remote_dir.to_owned(),
        database: database.to_owned(),
        files,
    }
}

/// Builds the local directory that receives one snapshot.
///
/// `selection` comes from the UI or the device and is untrusted, so it is
/// reduced to a single plain path component before being joined to `base`;
/// the timestamp keeps successive snapshots of the same selection apart.
pub fn snapshot_dir(base: &Path, selection: &str, stamp: u64) -> PathBuf {
    let candidate = base.join(format!("{}-{}", sanitize_selection(selection), stamp));
    // Defence in depth: sanitising already yields one plain component, but
    // never hand back a path outside base even if that ever regresses.
    if candidate.starts_with(base) {
        candidate
    } else {
        base.join(format!("snapshot-{stamp}"))
    }
}

/// Reduces an untrusted selection to one safe path component.
///
/// Path separators, drive colons and every other special character become
/// `_`, and runs of dots collapse to one, so the result can never be `.`,
/// `..` or contain a separator. A selection with nothing usable left gets a
/// fixed name instead of an empty component.
fn sanitize_selection(selection: &str) -> String {
    let mut out = String::with_capacity(selection.len());
    for ch in selection.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            out.push(ch);
        } else if ch == '.' {
            // Consecutive dots could spell ".." once the stamp is stripped
            // by a tool; one dot is always just part of a file name.
            if !out.ends_with('.') {
                out.push('.');
            }
        } else {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches('.');
    if trimmed.is_empty() {
        "selection".to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// Magic at the start of every WAL header; bit 0 is the checksum byte order.
const WAL_MAGIC: u32 = 0x377f_0682;

/// Apply the committed frames of a SQLite write-ahead log to a database image.
///
/// A committed row can still live only in `-wal`, so reading the database file
/// alone loses recent data. The header and each frame are validated (magic,
/// page size, salt, rolling checksum) and only frames up to the last commit
/// record are applied; a torn tail from a killed writer is ignored exactly as
/// SQLite readers ignore it. An empty WAL returns the database unchanged, and
/// `Err` (malformed header) tells the caller to fall back to the plain file.
pub fn apply_wal(database: &[u8], wal: &[u8]) -> Result<Vec<u8>, String> {
    if wal.is_empty() {
        return Ok(database.to_vec());
    }
    if wal.len() < 32 {
        return Err("truncated WAL header".to_string());
    }
    let magic = u32::from_be_bytes([wal[0], wal[1], wal[2], wal[3]]);
    if magic & 0xffff_fffe != WAL_MAGIC {
        return Err("not a SQLite WAL".to_string());
    }
    // The magic records whether the writer checksummed little- or big-endian.
    let big_endian = magic & 1 == 1;
    let page_size = u32::from_be_bytes([wal[8], wal[9], wal[10], wal[11]]) as usize;
    if !(512..=65_536).contains(&page_size) || !page_size.is_power_of_two() {
        return Err(format!("invalid WAL page size {page_size}"));
    }
    let salt = (&wal[16..20], &wal[20..24]);
    let mut check = (0u32, 0u32);
    check = wal_checksum(big_endian, check, &wal[..24]);
    let stored = (
        read_word(&wal[24..28], big_endian),
        read_word(&wal[28..32], big_endian),
    );
    if check != stored {
        return Err("bad WAL header checksum".to_string());
    }

    let mut image = database.to_vec();
    let committed = image.len();
    let mut size = committed;
    let mut pending: Vec<(usize, &[u8])> = Vec::new();
    let frame_size = 24 + page_size;

    let mut offset = 32;
    while offset + frame_size <= wal.len() {
        let frame = &wal[offset..offset + frame_size];
        let page = u32::from_be_bytes([frame[0], frame[1], frame[2], frame[3]]) as usize;
        let db_pages = u32::from_be_bytes([frame[4], frame[5], frame[6], frame[7]]) as usize;
        // A different salt means a new WAL generation starts here; the rest
        // of this file is stale.
        if frame[8..12] != *salt.0 || frame[12..16] != *salt.1 || page == 0 {
            break;
        }
        check = wal_checksum(big_endian, check, &frame[..8]);
        check = wal_checksum(big_endian, check, &frame[24..]);
        let stored = (
            read_word(&frame[16..20], big_endian),
            read_word(&frame[20..24], big_endian),
        );
        if check != stored {
            break;
        }
        pending.push((page, &frame[24..]));
        if db_pages != 0 {
            // Commit: everything since the previous commit is durable and the
            // database is exactly `db_pages` long after this frame.
            size = db_pages * page_size;
            image.resize(size, 0);
            for (page, data) in pending.drain(..) {
                if page <= db_pages {
                    let start = (page - 1) * page_size;
                    image[start..start + page_size].copy_from_slice(data);
                }
            }
        }
        offset += frame_size;
    }

    // No commit record: the WAL holds an unfinished transaction only.
    image.truncate(size);
    Ok(image)
}

fn read_word(bytes: &[u8], big_endian: bool) -> u32 {
    let word = [bytes[0], bytes[1], bytes[2], bytes[3]];
    if big_endian {
        u32::from_be_bytes(word)
    } else {
        u32::from_le_bytes(word)
    }
}

/// Rolling SQLite WAL checksum over whole 8-byte words.
fn wal_checksum(big_endian: bool, start: (u32, u32), bytes: &[u8]) -> (u32, u32) {
    let (mut s0, mut s1) = start;
    for chunk in bytes.as_chunks::<8>().0 {
        let x0 = read_word(&chunk[..4], big_endian);
        let x1 = read_word(&chunk[4..], big_endian);
        s0 = s0.wrapping_add(x0).wrapping_add(s1);
        s1 = s1.wrapping_add(x1).wrapping_add(s0);
    }
    (s0, s1)
}

/// What a snippet of SQL does, as far as the inspector needs to know.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatementKind {
    /// One statement that only reads.
    Read,
    /// One statement that may change the database.
    Write,
    /// More than one statement; the console must not send it as a unit.
    Multiple,
    /// Nothing but whitespace and comments.
    Empty,
}

/// Classifies `sql` by scanning it, not by trusting its first word alone.
///
/// Comments are skipped, string literals are opaque, and any second
/// statement makes the whole input [`StatementKind::Multiple`] - a console
/// that only looked at the first keyword would happily run
/// `SELECT 1; DROP TABLE notes`.
pub fn classify(sql: &str) -> StatementKind {
    let mut first = None;
    let mut count = 0usize;
    for statement in split_statements(sql) {
        if let Some(kind) = classify_statement(statement) {
            count += 1;
            if first.is_none() {
                first = Some(kind);
            }
        }
    }
    match count {
        0 => StatementKind::Empty,
        1 => first.unwrap_or(StatementKind::Empty),
        _ => StatementKind::Multiple,
    }
}

/// True when `sql` is a single read or nothing at all.
///
/// Writes, multiple statements and anything unrecognised are not safe to
/// run on a read-only connection.
pub fn is_read_only(sql: &str) -> bool {
    matches!(classify(sql), StatementKind::Read | StatementKind::Empty)
}

/// Classifies one statement, or returns `None` when it is empty.
fn classify_statement(statement: &str) -> Option<StatementKind> {
    let bytes = statement.as_bytes();
    let start = skip_trivia(bytes, 0);
    if start >= bytes.len() {
        return None;
    }
    let mut end = start;
    while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
        end += 1;
    }
    if end == start {
        // A literal or punctuation where a keyword should be: do not guess
        // that it is harmless.
        return Some(StatementKind::Write);
    }
    let keyword = statement[start..end].to_ascii_uppercase();
    let rest = &statement[end..];
    Some(match keyword.as_str() {
        "SELECT" | "EXPLAIN" | "WITH" | "VALUES" => StatementKind::Read,
        "INSERT" | "UPDATE" | "DELETE" | "REPLACE" | "CREATE" | "DROP" | "ALTER" | "ATTACH"
        | "DETACH" | "VACUUM" | "REINDEX" => StatementKind::Write,
        "PRAGMA" => classify_pragma(rest),
        // BEGIN, COMMIT, unknown extensions: assume they can write.
        _ => StatementKind::Write,
    })
}

/// Classifies a `PRAGMA` by name, with `journal_mode` as the special case.
///
/// Most pragmas can change settings, so only an explicit allow-list counts
/// as a read. `journal_mode` is both: reading it is harmless, but
/// `journal_mode = WAL` rewrites the database header.
fn classify_pragma(rest: &str) -> StatementKind {
    let bytes = rest.as_bytes();
    let start = skip_trivia(bytes, 0);
    let mut end = start;
    while end < bytes.len()
        && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_' || bytes[end] == b'.')
    {
        end += 1;
    }
    let name = rest[start..end].to_ascii_lowercase();
    // Schema-qualified forms such as `main.table_info` keep the pragma name
    // as their last segment.
    let pragma = name.rsplit('.').next().unwrap_or("");
    let has_value = has_equals_outside_literals(bytes, end);
    let read_only = matches!(
        pragma,
        "table_info"
            | "table_xinfo"
            | "index_list"
            | "index_info"
            | "foreign_key_list"
            | "database_list"
            | "compile_options"
    ) || (pragma == "journal_mode" && !has_value);
    if read_only {
        StatementKind::Read
    } else {
        StatementKind::Write
    }
}

/// Splits `sql` on semicolons that are outside literals and comments.
fn split_statements(sql: &str) -> Vec<&str> {
    let bytes = sql.as_bytes();
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\'' | b'"' | b'`' => i = skip_quoted(bytes, i, bytes[i]),
            b'[' => i = skip_bracket(bytes, i),
            b'-' if i + 1 < bytes.len() && bytes[i + 1] == b'-' => {
                i = skip_line_comment(bytes, i);
            }
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'*' => {
                i = skip_block_comment(bytes, i);
            }
            b';' => {
                parts.push(&sql[start..i]);
                i += 1;
                start = i;
            }
            _ => i += 1,
        }
    }
    parts.push(&sql[start..]);
    parts
}

/// Skips whitespace and comments, returning the index of the first token.
fn skip_trivia(bytes: &[u8], mut i: usize) -> usize {
    loop {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i + 1 < bytes.len() && bytes[i] == b'-' && bytes[i + 1] == b'-' {
            i = skip_line_comment(bytes, i);
            continue;
        }
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            i = skip_block_comment(bytes, i);
            continue;
        }
        return i;
    }
}

/// Skips a quoted literal or identifier starting at `i`.
///
/// SQL escapes a quote by doubling it (`'it''s'`), so a quote followed by
/// another quote stays inside the literal. An unterminated literal runs to
/// the end of the input; the classifier then treats the remainder as part
/// of the same statement.
fn skip_quoted(bytes: &[u8], mut i: usize, quote: u8) -> usize {
    i += 1;
    while i < bytes.len() {
        if bytes[i] == quote {
            if i + 1 < bytes.len() && bytes[i + 1] == quote {
                i += 2;
                continue;
            }
            return i + 1;
        }
        i += 1;
    }
    bytes.len()
}

/// Skips a `[bracketed identifier]`; SQLite has no escape inside it.
fn skip_bracket(bytes: &[u8], i: usize) -> usize {
    let mut j = i + 1;
    while j < bytes.len() && bytes[j] != b']' {
        j += 1;
    }
    if j < bytes.len() {
        j + 1
    } else {
        j
    }
}

/// Skips `-- ...` up to (not including) the newline.
fn skip_line_comment(bytes: &[u8], i: usize) -> usize {
    let mut j = i + 2;
    while j < bytes.len() && bytes[j] != b'\n' {
        j += 1;
    }
    j
}

/// Skips `/* ... */`, or to the end when the comment is unterminated.
fn skip_block_comment(bytes: &[u8], i: usize) -> usize {
    let mut j = i + 2;
    while j + 1 < bytes.len() && !(bytes[j] == b'*' && bytes[j + 1] == b'/') {
        j += 1;
    }
    (j + 2).min(bytes.len())
}

/// Finds `=` after `i`, ignoring literals and comments.
fn has_equals_outside_literals(bytes: &[u8], mut i: usize) -> bool {
    while i < bytes.len() {
        match bytes[i] {
            b'=' => return true,
            b'\'' | b'"' | b'`' => i = skip_quoted(bytes, i, bytes[i]),
            b'[' => i = skip_bracket(bytes, i),
            b'-' if i + 1 < bytes.len() && bytes[i + 1] == b'-' => {
                i = skip_line_comment(bytes, i);
            }
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'*' => {
                i = skip_block_comment(bytes, i);
            }
            _ => i += 1,
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_splits_a_nested_device_path() {
        let plan = plan("/data/data/com.example.notes/databases/notes.db");
        assert_eq!(plan.remote_dir, "/data/data/com.example.notes/databases");
        assert_eq!(plan.database, "notes.db");
        // The WAL and SHM files travel with the database: a committed row
        // can still live in the WAL.
        assert_eq!(plan.files, vec!["notes.db", "notes.db-wal", "notes.db-shm"]);
    }

    #[test]
    fn plan_handles_a_bare_name() {
        let plan = plan("notes.db");
        assert_eq!(plan.remote_dir, "");
        assert_eq!(plan.database, "notes.db");
        assert_eq!(plan.files.len(), 3);
    }

    #[test]
    fn plan_of_a_directory_has_nothing_to_copy() {
        let plan = plan("/data/data/pkg/databases/");
        assert_eq!(plan.remote_dir, "/data/data/pkg/databases");
        assert_eq!(plan.database, "");
        assert!(plan.files.is_empty());
    }

    #[test]
    fn snapshot_dir_keeps_a_normal_selection() {
        let base = Path::new("snapshots");
        assert_eq!(snapshot_dir(base, "notes.db", 7), base.join("notes.db-7"));
    }

    #[test]
    fn snapshot_dir_cannot_escape_base() {
        let base = Path::new("snapshots");
        let dir = snapshot_dir(base, "../../evil", 42);
        assert!(dir.starts_with(base));
        assert!(!dir
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir)));
        // The dangerous dots are gone rather than hidden in a component.
        assert!(!dir.to_string_lossy().contains(".."));
    }

    #[test]
    fn snapshot_dir_never_names_a_parent() {
        let base = Path::new("snapshots");
        for selection in ["", ".", "..", "...", "/", "\\", "C:\\evil", "CON"] {
            let dir = snapshot_dir(base, selection, 1);
            assert!(dir.starts_with(base), "{selection}");
            assert_ne!(dir, base, "{selection}");
            let name = dir.file_name().unwrap().to_string_lossy();
            assert_ne!(name, ".", "{selection}");
            assert_ne!(name, "..", "{selection}");
        }
    }

    #[test]
    fn every_statement_kind_is_recognised() {
        assert_eq!(classify("SELECT * FROM notes"), StatementKind::Read);
        assert_eq!(
            classify("INSERT INTO notes VALUES (1)"),
            StatementKind::Write
        );
        assert_eq!(
            classify("SELECT 1; DROP TABLE notes"),
            StatementKind::Multiple
        );
        assert_eq!(classify(""), StatementKind::Empty);
    }

    #[test]
    fn whitespace_and_comments_only_is_empty() {
        assert_eq!(classify("   \n\t "), StatementKind::Empty);
        assert_eq!(classify("-- nothing here\n"), StatementKind::Empty);
        assert_eq!(classify("/* nothing here */"), StatementKind::Empty);
        assert_eq!(classify(";-- one more\n;"), StatementKind::Empty);
    }

    #[test]
    fn a_second_statement_makes_it_multiple() {
        for sql in [
            "SELECT 1; DROP TABLE notes",
            "DROP TABLE notes; SELECT 1",
            "SELECT 1; SELECT 2;",
            "SELECT 1;;INSERT INTO notes VALUES (1)",
        ] {
            assert_eq!(classify(sql), StatementKind::Multiple, "{sql}");
        }
    }

    #[test]
    fn semicolons_inside_strings_do_not_split() {
        assert_eq!(
            classify("SELECT '; DROP TABLE notes' FROM notes"),
            StatementKind::Read
        );
        assert_eq!(
            classify("INSERT INTO notes VALUES ('a;b'), (\"c;d\")"),
            StatementKind::Write
        );
        // Doubled quotes keep the literal open: 'it''s; fine'.
        assert_eq!(classify("SELECT 'it''s; fine'"), StatementKind::Read);
        // Bracket identifiers too.
        assert_eq!(classify("SELECT [a;b] FROM notes"), StatementKind::Read);
    }

    #[test]
    fn keywords_inside_strings_are_not_statements() {
        assert_eq!(
            classify("SELECT 'DROP TABLE notes' FROM notes"),
            StatementKind::Read
        );
        assert_eq!(
            classify("SELECT 1 -- ; DROP TABLE notes"),
            StatementKind::Read
        );
        assert_eq!(
            classify("SELECT 1 /* ; DROP TABLE notes */"),
            StatementKind::Read
        );
    }

    #[test]
    fn leading_comments_do_not_hide_the_keyword() {
        assert_eq!(classify("-- note\nSELECT 1"), StatementKind::Read);
        assert_eq!(
            classify("/* note */ DELETE FROM notes"),
            StatementKind::Write
        );
    }

    #[test]
    fn pragmas_are_read_only_only_when_known() {
        for sql in [
            "PRAGMA table_info(notes)",
            "PRAGMA table_xinfo(notes)",
            "PRAGMA index_list(notes)",
            "PRAGMA index_info(idx)",
            "PRAGMA foreign_key_list(notes)",
            "PRAGMA database_list",
            "PRAGMA compile_options",
            "PRAGMA journal_mode",
            "PRAGMA main.table_info(notes)",
        ] {
            assert_eq!(classify(sql), StatementKind::Read, "{sql}");
        }
        for sql in [
            "PRAGMA journal_mode=WAL",
            "PRAGMA journal_mode = WAL",
            "PRAGMA cache_size = 100",
            "PRAGMA user_version = 1",
            "PRAGMA wal_checkpoint",
        ] {
            assert_eq!(classify(sql), StatementKind::Write, "{sql}");
        }
    }

    #[test]
    fn journal_mode_with_a_value_is_a_write_even_after_a_comment() {
        assert_eq!(
            classify("PRAGMA journal_mode /* keep this */ = WAL"),
            StatementKind::Write
        );
        assert_eq!(
            classify("PRAGMA journal_mode -- no value\n"),
            StatementKind::Read
        );
        // An equals sign inside a literal is still the pragma's value.
        assert_eq!(
            classify("PRAGMA journal_mode = 'WAL'"),
            StatementKind::Write
        );
    }

    #[test]
    fn read_only_covers_reads_and_nothing_else() {
        assert!(is_read_only("SELECT 1"));
        assert!(is_read_only("PRAGMA table_info(notes)"));
        assert!(is_read_only("  -- just a comment"));
        assert!(!is_read_only("DELETE FROM notes"));
        assert!(!is_read_only("PRAGMA journal_mode=WAL"));
        assert!(!is_read_only("SELECT 1; DROP TABLE notes"));
    }

    #[test]
    fn unknown_or_malformed_input_is_never_mistaken_for_a_read() {
        // Conservative default: what we do not recognise may write.
        assert_eq!(classify("BEGIN"), StatementKind::Write);
        assert_eq!(classify("123"), StatementKind::Write);
        assert_eq!(classify("日本語"), StatementKind::Write);
        // Unterminated literals and comments must not panic.
        assert_eq!(classify("SELECT 'unterminated"), StatementKind::Read);
        assert_eq!(classify("/* unterminated"), StatementKind::Empty);
        assert_eq!(
            classify("SELECT 'héllo; still a string'"),
            StatementKind::Read
        );
    }

    /// Build a WAL with a correct header and frame checksums.
    fn wal(page_size: usize, salt: (u32, u32), frames: &[(u32, u32, Vec<u8>)]) -> Vec<u8> {
        let mut header = Vec::new();
        header.extend_from_slice(&0x377f_0682u32.to_be_bytes());
        header.extend_from_slice(&3_007_000u32.to_be_bytes());
        header.extend_from_slice(&(page_size as u32).to_be_bytes());
        header.extend_from_slice(&1u32.to_be_bytes());
        header.extend_from_slice(&salt.0.to_be_bytes());
        header.extend_from_slice(&salt.1.to_be_bytes());
        let mut check = wal_checksum(false, (0, 0), &header);
        header.extend_from_slice(&check.0.to_le_bytes());
        header.extend_from_slice(&check.1.to_le_bytes());

        let mut out = header;
        for (page, db_pages, data) in frames {
            let mut frame = Vec::new();
            frame.extend_from_slice(&page.to_be_bytes());
            frame.extend_from_slice(&db_pages.to_be_bytes());
            frame.extend_from_slice(&salt.0.to_be_bytes());
            frame.extend_from_slice(&salt.1.to_be_bytes());
            check = wal_checksum(false, check, &frame[..8]);
            check = wal_checksum(false, check, data);
            frame.extend_from_slice(&check.0.to_le_bytes());
            frame.extend_from_slice(&check.1.to_le_bytes());
            frame.extend_from_slice(data);
            out.extend_from_slice(&frame);
        }
        out
    }

    fn page(byte: u8, size: usize) -> Vec<u8> {
        vec![byte; size]
    }

    #[test]
    fn committed_wal_frames_are_applied() {
        let size = 512;
        let database: Vec<u8> = [page(b'a', size), page(b'b', size)].concat();
        // Page 2 is updated first; the commit frame ends the transaction and
        // also replaces page 1. Both frames belong to the same transaction.
        let wal = wal(
            size,
            (7, 9),
            &[(2, 0, page(b'B', size)), (1, 2, page(b'A', size))],
        );
        let image = apply_wal(&database, &wal).unwrap();
        assert_eq!(image.len(), size * 2);
        assert_eq!(&image[..size], page(b'A', size).as_slice());
        assert_eq!(&image[size..], page(b'B', size).as_slice());
    }

    #[test]
    fn uncommitted_frames_are_ignored() {
        let size = 512;
        let database: Vec<u8> = [page(b'a', size), page(b'b', size)].concat();
        let wal = wal(
            size,
            (1, 2),
            &[(1, 2, page(b'A', size)), (1, 0, page(b'Z', size))],
        );
        let image = apply_wal(&database, &wal).unwrap();
        assert_eq!(&image[..size], page(b'A', size).as_slice());
        // The unfinished second transaction did not overwrite it.
        assert_eq!(&image[size..], page(b'b', size).as_slice());
    }

    #[test]
    fn torn_or_foreign_wal_falls_back_to_the_database() {
        let size = 512;
        let database = page(b'a', size);

        // A frame whose checksum no longer matches is dropped.
        let mut torn = wal(size, (1, 2), &[(1, 1, page(b'A', size))]);
        let last = torn.len() - 1;
        torn[last] ^= 0xff;
        assert_eq!(apply_wal(&database, &torn).unwrap(), database);

        // An empty WAL changes nothing.
        assert_eq!(apply_wal(&database, &[]).unwrap(), database);

        // A malformed header is an error, so the caller keeps the plain file.
        assert!(apply_wal(&database, b"not a wal").is_err());
        assert!(apply_wal(&database, &[0u8; 32]).is_err());
    }
}
