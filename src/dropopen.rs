//! Drag-and-drop opening for editor groups.
//!
//! Windows Explorer hands a drop over as `file:///` URIs or plain paths, one
//! per line. This module turns that text into clean paths, decodes percent
//! escapes and decides what opens. Dropping files never changes the project
//! root: a dropped file may live anywhere on disk and still opens in the
//! current editor group.

/// Turn drop text into paths: one entry per line, `file:///` URIs converted,
/// plain paths kept, backslashes normalized, duplicates removed in order.
pub fn parse_drop(text: &str) -> Vec<String> {
    let mut paths = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        // Explorer sends file URIs; anything else is already a path.
        let path = file_uri_to_path(line).unwrap_or_else(|| line.to_string());
        let path = path.replace('\\', "/");
        // Why: dropping the same file twice must not open two identical tabs.
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
    paths
}

/// Convert a `file:` URI to a filesystem path.
///
/// `file:///C:/a%20b/Main.kt` becomes `C:/a b/Main.kt`,
/// `file:///home/x` stays `/home/x`. Non-file schemes return `None`.
pub fn file_uri_to_path(uri: &str) -> Option<String> {
    let (scheme, rest) = uri.split_once(':')?;
    // Why: only file: names a local path; http:, content: and friends do not.
    if !scheme.eq_ignore_ascii_case("file") {
        return None;
    }
    let path = if let Some(after) = rest.strip_prefix("//") {
        if after.starts_with('/') {
            // Empty authority: file:///C:/x leaves "/C:/x".
            after.to_string()
        } else {
            // A non-empty authority is a share: file://server/share.
            format!("//{after}")
        }
    } else {
        rest.to_string()
    };
    let decoded = percent_decode(&path);
    Some(strip_drive_slash(&decoded))
}

/// Decode `%XX` escapes as UTF-8; invalid escapes are kept literally.
pub fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let (Some(high), Some(low)) =
                (hex_value(bytes[index + 1]), hex_value(bytes[index + 2]))
            {
                out.push(high << 4 | low);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    // Why lossy: an escape may spell only part of a UTF-8 sequence, and a
    // broken drop should still open what it can instead of panicking.
    String::from_utf8_lossy(&out).into_owned()
}

/// Split dropped paths into what opens and what is rejected.
///
/// Opened keeps everything, including files outside `project_root`; only
/// blank entries are rejected. The project root is never changed by a drop.
pub fn open_plan(dropped: &[String], project_root: &str) -> (Vec<String>, Vec<String>) {
    // Why: a drop opens tabs in the current editor group; it never retargets
    // the project, even when every dropped file lives outside the root. So the
    // root is only observed here, and nothing is rejected for being outside.
    debug_assert!(keeps_root(project_root));
    let mut opened = Vec::new();
    let mut rejected = Vec::new();
    for path in dropped {
        // A blank entry is not a file; everything else opens.
        if path.trim().is_empty() {
            rejected.push(path.clone());
        } else {
            opened.push(path.clone());
        }
    }
    (opened, rejected)
}

/// Whether opening dropped files leaves the project root alone.
///
/// Always true: a drop adds editor tabs only, so the root stays whatever the
/// user opened no matter where the dropped files live.
pub fn keeps_root(project_root: &str) -> bool {
    let _ = project_root;
    true
}

/// Human-readable result line, for example `2 file(s) opened`.
pub fn summary(opened: &[String]) -> String {
    format!("{} file(s) opened", opened.len())
}

/// Value of one hex digit, or `None` when `byte` is not hex.
fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Drop the leading slash in front of a Windows drive (`/C:/x` -> `C:/x`).
fn strip_drive_slash(path: &str) -> String {
    let bytes = path.as_bytes();
    if bytes.len() >= 3 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() && bytes[2] == b':' {
        path[1..].to_string()
    } else {
        path.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_two_plain_paths() {
        let paths = parse_drop("C:/a/Main.kt\nD:/b/Util.kt");
        assert_eq!(paths, vec!["C:/a/Main.kt", "D:/b/Util.kt"]);
    }

    #[test]
    fn parse_file_uri() {
        let paths = parse_drop("file:///C:/a%20b/Main.kt");
        assert_eq!(paths, vec!["C:/a b/Main.kt"]);
    }

    #[test]
    fn parse_dedupes_in_order() {
        let paths = parse_drop("C:/a/Main.kt\nC:/b/Util.kt\nC:/a/Main.kt");
        assert_eq!(paths, vec!["C:/a/Main.kt", "C:/b/Util.kt"]);
    }

    #[test]
    fn parse_normalizes_backslashes() {
        let paths = parse_drop("C:\\a\\Main.kt");
        assert_eq!(paths, vec!["C:/a/Main.kt"]);
    }

    #[test]
    fn uri_decodes_spaces() {
        assert_eq!(
            file_uri_to_path("file:///C:/a%20b/Main.kt").as_deref(),
            Some("C:/a b/Main.kt")
        );
        assert_eq!(
            file_uri_to_path("file:///home/x").as_deref(),
            Some("/home/x")
        );
    }

    #[test]
    fn non_file_scheme_is_none() {
        assert_eq!(file_uri_to_path("https://example.com/x"), None);
        assert_eq!(file_uri_to_path("C:/a/Main.kt"), None);
    }

    #[test]
    fn percent_decode_utf8() {
        assert_eq!(percent_decode("a%20b%2Fc"), "a b/c");
        assert_eq!(percent_decode("caf%C3%A9"), "café");
        assert_eq!(percent_decode("100%"), "100%");
    }

    #[test]
    fn open_plan_opens_both_files() {
        let dropped = vec!["C:/outside/A.kt".to_string(), "D:/else/B.kt".to_string()];
        let (opened, rejected) = open_plan(&dropped, "C:/project");
        assert_eq!(opened, dropped);
        assert!(rejected.is_empty());
    }

    #[test]
    fn open_plan_rejects_blank() {
        let dropped = vec![" ".to_string(), "C:/a/Main.kt".to_string()];
        let (opened, rejected) = open_plan(&dropped, "C:/project");
        assert_eq!(opened, vec!["C:/a/Main.kt"]);
        assert_eq!(rejected, vec![" "]);
    }

    #[test]
    fn root_is_kept() {
        assert!(keeps_root("C:/project"));
        assert!(keeps_root(""));
    }

    #[test]
    fn summary_counts_files() {
        let opened = vec!["a".to_string(), "b".to_string()];
        assert_eq!(summary(&opened), "2 file(s) opened");
    }

    #[test]
    fn empty_drop_opens_nothing() {
        assert!(parse_drop("").is_empty());
        let (opened, rejected) = open_plan(&[], "C:/project");
        assert!(opened.is_empty());
        assert!(rejected.is_empty());
        assert_eq!(summary(&[]), "0 file(s) opened");
    }
}
