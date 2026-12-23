//! Read-only bridge to a running IDE session's unsaved state.
//!
//! The running session writes one snapshot file into a session directory.
//! Readers (the headless MCP server) present the token they were given and the
//! project root they want; the snapshot is only handed back when the token
//! matches, its heartbeat is fresh and the requested root is inside the
//! recorded project. Everything else is a typed [`Denial`].
//!
//! The token is a local capability, not a cryptographic secret: the file is
//! protected by the user profile's ACL, and the token only prevents another
//! local tool from picking the snapshot up by accident.
//!
//! std only, so the file can be compiled and tested on its own:
//! `rustc --edition 2021 --test src\sessionbridge.rs`.

use std::fs;
use std::path::Path;

/// Identity of the session that wrote a snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionInfo {
    /// Process id of the IDE session.
    pub pid: u32,
    /// Capability token, stored in memory by the session.
    pub token: String,
    /// Absolute project root, forward slashes.
    pub project_root: String,
    /// When the snapshot was written, milliseconds since the UNIX epoch.
    pub heartbeat_ms: u64,
}

/// One snapshot: session identity plus the open documents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub info: SessionInfo,
    /// `(path, text)` for every open document.
    pub documents: Vec<(String, String)>,
}

/// Why a snapshot was not handed back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Denial {
    /// No snapshot file in the directory.
    Missing,
    /// The presented token does not match the session's.
    WrongToken,
    /// The heartbeat is older than the allowed age.
    Stale,
    /// The requested root is not inside the recorded project root.
    OutsideRoot,
}

impl std::fmt::Display for Denial {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Denial::Missing => write!(f, "no session snapshot in that directory"),
            Denial::WrongToken => write!(f, "the session token does not match"),
            Denial::Stale => write!(f, "the session snapshot is stale"),
            Denial::OutsideRoot => {
                write!(
                    f,
                    "the requested path is outside the session's project root"
                )
            }
        }
    }
}

impl std::error::Error for Denial {}

/// File name of the snapshot inside the session directory.
const SNAPSHOT_FILE: &str = "session.json";

/// Write `info` and `documents` atomically into `dir`.
pub fn write_snapshot(
    dir: &Path,
    info: &SessionInfo,
    documents: &[(String, String)],
) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    let mut json = String::new();
    json.push_str("{\n");
    json.push_str(&format!("  \"pid\": {},\n", info.pid));
    json.push_str(&format!("  \"token\": {},\n", quote(&info.token)));
    json.push_str(&format!(
        "  \"projectRoot\": {},\n",
        quote(&info.project_root)
    ));
    json.push_str(&format!("  \"heartbeatMs\": {},\n", info.heartbeat_ms));
    json.push_str("  \"documents\": [");
    for (index, (path, text)) in documents.iter().enumerate() {
        if index > 0 {
            json.push(',');
        }
        json.push_str(&format!(
            "\n    {{\"path\": {}, \"text\": {}}}",
            quote(path),
            quote(text)
        ));
    }
    if !documents.is_empty() {
        json.push('\n');
        json.push_str("  ");
    }
    json.push_str("]\n}\n");
    let target = dir.join(SNAPSHOT_FILE);
    let temp = dir.join(format!("{SNAPSHOT_FILE}.tmp"));
    fs::write(&temp, json).map_err(|error| format!("{}: {error}", temp.display()))?;
    fs::rename(&temp, &target).map_err(|error| format!("{}: {error}", target.display()))
}

/// Read the snapshot when the token, age and root all check out.
///
/// `requested_root` may be the project root or any directory inside it.
pub fn read_snapshot(
    dir: &Path,
    token: &str,
    requested_root: &str,
    now_ms: u64,
    max_age_ms: u64,
) -> Result<Snapshot, Denial> {
    let text = fs::read_to_string(dir.join(SNAPSHOT_FILE)).map_err(|_| Denial::Missing)?;
    let pid = number(&text, "pid").unwrap_or(0) as u32;
    let recorded_token = string(&text, "token").ok_or(Denial::Missing)?;
    let project_root = string(&text, "projectRoot").ok_or(Denial::Missing)?;
    let heartbeat_ms = number(&text, "heartbeatMs").ok_or(Denial::Missing)?;

    if recorded_token != token {
        return Err(Denial::WrongToken);
    }
    // A clock that moved backwards is treated as stale, not fresh.
    if heartbeat_ms > now_ms || now_ms.saturating_sub(heartbeat_ms) > max_age_ms {
        return Err(Denial::Stale);
    }
    let project = normalize(&project_root);
    let requested = normalize(requested_root);
    if !requested.is_empty()
        && requested != project
        && !requested.starts_with(&format!("{project}/"))
    {
        return Err(Denial::OutsideRoot);
    }

    Ok(Snapshot {
        info: SessionInfo {
            pid,
            token: recorded_token,
            project_root,
            heartbeat_ms,
        },
        documents: documents(&text),
    })
}

/// Forward slashes, no trailing slash, lowercased for path comparison.
fn normalize(path: &str) -> String {
    path.trim()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_ascii_lowercase()
}

/// JSON string literal with the two characters that can appear in paths.
fn quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

/// Decode one JSON string starting at `start` (which must be `"`).
fn read_string(text: &str, start: usize) -> Option<(String, usize)> {
    let mut chars = text[start..].char_indices();
    if chars.next()?.1 != '"' {
        return None;
    }
    let mut out = String::new();
    while let Some((offset, ch)) = chars.next() {
        match ch {
            '"' => return Some((out, start + offset + 1)),
            '\\' => match chars.next()?.1 {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                other => out.push(other),
            },
            other => out.push(other),
        }
    }
    None
}

/// First string value for `key` in the canonical snapshot text.
fn string(text: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let from = text.find(&needle)? + needle.len();
    let colon = text[from..].find(':')? + from + 1;
    let start = text[colon..].find('"')? + colon;
    read_string(text, start).map(|(value, _)| value)
}

/// First number value for `key`.
fn number(text: &str, key: &str) -> Option<u64> {
    let needle = format!("\"{key}\"");
    let from = text.find(&needle)? + needle.len();
    let colon = text[from..].find(':')? + from + 1;
    let rest = text[colon..].trim_start();
    let digits: String = rest.chars().take_while(|ch| ch.is_ascii_digit()).collect();
    digits.parse().ok()
}

/// Every `{"path": ..., "text": ...}` entry of the documents array.
fn documents(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let Some(start) = text.find("\"documents\"") else {
        return out;
    };
    let Some(open) = text[start..].find('[').map(|index| start + index) else {
        return out;
    };
    let bytes = text.as_bytes();
    let mut index = open + 1;
    while let Some(entry) = text[index..].find('{') {
        let start = index + entry;
        // Match the object's brace while skipping strings: document text can
        // contain braces, quotes and escaped characters of its own.
        let mut depth = 0i32;
        let mut in_string = false;
        let mut escaped = false;
        let mut end = None;
        for (offset, byte) in bytes[start..].iter().enumerate() {
            if in_string {
                if escaped {
                    escaped = false;
                } else if *byte == b'\\' {
                    escaped = true;
                } else if *byte == b'"' {
                    in_string = false;
                }
                continue;
            }
            match byte {
                b'"' => in_string = true,
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(start + offset);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(end) = end else {
            break;
        };
        let object = &text[start..=end];
        if let (Some(path), Some(value)) = (string(object, "path"), string(object, "text")) {
            out.push((path, value));
        }
        index = end + 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn temp_dir(label: &str) -> PathBuf {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "rstudio-session-{}-{}-{label}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn info(token: &str, heartbeat_ms: u64) -> SessionInfo {
        SessionInfo {
            pid: 1234,
            token: token.to_string(),
            project_root: "D:/work/app".to_string(),
            heartbeat_ms,
        }
    }

    #[test]
    fn snapshot_round_trips_unsaved_documents() {
        let dir = temp_dir("roundtrip");
        let documents = vec![
            (
                "D:/work/app/A.kt".to_string(),
                "class A { /* unsaved */ }".to_string(),
            ),
            ("D:/work/app/B.kt".to_string(), "line1\nline2".to_string()),
        ];
        write_snapshot(&dir, &info("secret", 1000), &documents).unwrap();
        let snapshot = read_snapshot(&dir, "secret", "D:/work/app", 1010, 100).unwrap();
        assert_eq!(snapshot.info.pid, 1234);
        assert_eq!(snapshot.documents, documents);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn wrong_token_is_denied() {
        let dir = temp_dir("token");
        write_snapshot(&dir, &info("secret", 1000), &[]).unwrap();
        assert_eq!(
            read_snapshot(&dir, "other", "D:/work/app", 1000, 100),
            Err(Denial::WrongToken)
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn stale_heartbeat_is_denied() {
        let dir = temp_dir("stale");
        write_snapshot(&dir, &info("secret", 1000), &[]).unwrap();
        assert_eq!(
            read_snapshot(&dir, "secret", "D:/work/app", 2000, 100),
            Err(Denial::Stale)
        );
        // A heartbeat from the future is stale too, not trusted.
        assert_eq!(
            read_snapshot(&dir, "secret", "D:/work/app", 500, 100),
            Err(Denial::Stale)
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn outside_root_is_denied() {
        let dir = temp_dir("outside");
        write_snapshot(&dir, &info("secret", 1000), &[]).unwrap();
        assert_eq!(
            read_snapshot(&dir, "secret", "D:/other", 1000, 100),
            Err(Denial::OutsideRoot)
        );
        // A sibling whose name merely starts with the root is outside too.
        assert_eq!(
            read_snapshot(&dir, "secret", "D:/work/app-other", 1000, 100),
            Err(Denial::OutsideRoot)
        );
        // A subdirectory is inside.
        assert!(read_snapshot(&dir, "secret", "D:/work/app/app", 1000, 100).is_ok());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_snapshot_is_denied() {
        let dir = temp_dir("missing");
        assert_eq!(
            read_snapshot(&dir, "secret", "D:/work/app", 0, 100),
            Err(Denial::Missing)
        );
    }
}
