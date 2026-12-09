//! Device File Explorer support: parsing `adb shell ls -la` output and
//! manipulating device paths.
//!
//! Device paths are always POSIX-style (`/sdcard/Download`) regardless of the
//! host OS, so they are handled as plain strings instead of `std::path::Path`,
//! which would treat `/` differently on Windows.

/// One entry of a device directory listing.
#[derive(Clone, Debug)]
pub struct DeviceFile {
    pub name: String,
    pub directory: bool,
    pub size: u64,
    pub permissions: String,
}

/// Parse `adb shell ls -la` output into entries.
///
/// Lines that are not regular entries (`total ...`, `.`, `..`) or that do not
/// match the common Android format are skipped rather than reported as errors:
/// `ls` output is untrusted text from the device and one odd line should not
/// hide the rest of the directory.
pub fn parse_ls(output: &str) -> Vec<DeviceFile> {
    output.lines().filter_map(parse_line).collect()
}

/// Parse one `ls -la` line, or `None` when it is not an entry.
fn parse_line(line: &str) -> Option<DeviceFile> {
    // adb shell output can carry CRLF; the CR belongs to the line ending.
    let line = line.trim_end_matches('\r').trim();
    if line.is_empty() || line.starts_with("total ") {
        return None;
    }

    let mut fields = line.split_whitespace();
    let permissions = fields.next()?;
    if !is_permissions(permissions) {
        return None;
    }
    let _links = fields.next()?;
    let _owner = fields.next()?;
    let _group = fields.next()?;
    let size = fields.next()?.parse::<u64>().ok()?;
    let date = fields.next()?;
    let time = fields.next()?;
    // Requiring a date and a time rejects error messages and other chatter that
    // happen to start with a permission-like token.
    if !looks_like_date(date) || !looks_like_time(time) {
        return None;
    }

    // Names may contain spaces, so everything left is the name.
    let rest: Vec<&str> = fields.collect();
    if rest.is_empty() {
        return None;
    }
    let full_name = rest.join(" ");

    // A symlink is shown as `name -> target`; the explorer only needs the name.
    let name = if permissions.starts_with('l') {
        match full_name.find(" -> ") {
            Some(index) => full_name[..index].to_string(),
            None => full_name,
        }
    } else {
        full_name
    };
    if name == "." || name == ".." {
        return None;
    }

    Some(DeviceFile {
        name,
        directory: permissions.starts_with('d'),
        size,
        permissions: permissions.to_string(),
    })
}

/// Whether `token` looks like the 10-character mode string from `ls -la`.
fn is_permissions(token: &str) -> bool {
    let mut chars = token.chars();
    match chars.next() {
        Some(kind) if matches!(kind, '-' | 'd' | 'l' | 'b' | 'c' | 'p' | 's') => {}
        _ => return false,
    }
    token.len() == 10
        && chars.all(|c| matches!(c, 'r' | 'w' | 'x' | 's' | 'S' | 't' | 'T' | '-'))
}

/// Whether `token` looks like `YYYY-MM-DD`.
fn looks_like_date(token: &str) -> bool {
    let parts: Vec<&str> = token.split('-').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
}

/// Whether `token` looks like `HH:MM`.
fn looks_like_time(token: &str) -> bool {
    match token.split_once(':') {
        Some((hour, minute)) => {
            !hour.is_empty()
                && !minute.is_empty()
                && hour.bytes().all(|b| b.is_ascii_digit())
                && minute.bytes().all(|b| b.is_ascii_digit())
        }
        None => false,
    }
}

/// Parent of a device path: `/sdcard/Download` -> `/sdcard`, `/` stays `/`.
pub fn parent_path(path: &str) -> String {
    let path = path.trim_end_matches('/');
    if path.is_empty() {
        return "/".to_string();
    }
    match path.rfind('/') {
        // `/sdcard` and any single-segment path hang off the root.
        Some(0) | None => "/".to_string(),
        Some(index) => path[..index].to_string(),
    }
}

/// Join `name` onto `base`: `/` + `sdcard` -> `/sdcard`.
///
/// `name` may contain several segments; `..` pops one segment and never goes
/// above the root.
pub fn join_path(base: &str, name: &str) -> String {
    let mut segments: Vec<&str> = base
        .split('/')
        .filter(|segment| !segment.is_empty() && *segment != ".")
        .collect();

    for part in name.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                segments.pop();
            }
            other => segments.push(other),
        }
    }

    let mut path = String::from("/");
    path.push_str(&segments.join("/"));
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_files_directories_and_symlinks() {
        let output = "\
-rw-rw---- 1 u0_a123 media_rw 12345 2025-01-01 12:00 file.txt
drwxrwx--x 2 root sdcard_rw 4096 2025-01-01 12:00 Download
lrwxrwxrwx 1 root root 8 2025-01-01 12:00 link -> target
";
        let entries = parse_ls(output);
        assert_eq!(entries.len(), 3);

        assert_eq!(entries[0].name, "file.txt");
        assert!(!entries[0].directory);
        assert_eq!(entries[0].size, 12345);
        assert_eq!(entries[0].permissions, "-rw-rw----");

        assert_eq!(entries[1].name, "Download");
        assert!(entries[1].directory);
        assert_eq!(entries[1].size, 4096);

        // Symlink keeps only the name, not the target.
        assert_eq!(entries[2].name, "link");
        assert!(!entries[2].directory);
    }

    #[test]
    fn keeps_spaces_in_names() {
        let output = "-rw-rw---- 1 u0_a123 media_rw 5 2025-01-01 12:00 My File.txt\n";
        let entries = parse_ls(output);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "My File.txt");
    }

    #[test]
    fn skips_total_dot_and_dotdot() {
        let output = "\
total 8
drwxrwx--x 2 root sdcard_rw 4096 2025-01-01 12:00 .
drwxrwx--x 2 root sdcard_rw 4096 2025-01-01 12:00 ..
-rw-rw---- 1 u0_a123 media_rw 12 2025-01-01 12:00 keep.txt
";
        let entries = parse_ls(output);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "keep.txt");
    }

    #[test]
    fn skips_malformed_lines() {
        let output = "\
not an ls line
-rw-rw---- 1 u0_a123 media_rw notanumber 2025-01-01 12:00 bad.txt
-rw-rw---- 1 u0_a123 media_rw 5 not-a-date 12:00 bad.txt
-rw-rw---- 1 u0_a123 media_rw 5 2025-01-01 12:00
";
        assert!(parse_ls(output).is_empty());
    }

    #[test]
    fn tolerates_crlf() {
        let output = "-rw-rw---- 1 u0_a123 media_rw 7 2025-01-01 12:00 crlf.txt\r\n";
        let entries = parse_ls(output);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "crlf.txt");
    }

    #[test]
    fn parent_path_cases() {
        assert_eq!(parent_path("/sdcard/Download"), "/sdcard");
        assert_eq!(parent_path("/sdcard"), "/");
        assert_eq!(parent_path("/"), "/");
        assert_eq!(parent_path(""), "/");
        assert_eq!(parent_path("/sdcard/Download/"), "/sdcard");
        assert_eq!(parent_path("/data/local/tmp"), "/data/local");
    }

    #[test]
    fn join_path_cases() {
        assert_eq!(join_path("/", "sdcard"), "/sdcard");
        assert_eq!(join_path("/sdcard", "Download"), "/sdcard/Download");
        assert_eq!(join_path("/sdcard/", "Download"), "/sdcard/Download");
        assert_eq!(join_path("/sdcard/Download", ".."), "/sdcard");
        assert_eq!(join_path("/sdcard", ".."), "/");
        assert_eq!(join_path("/", ".."), "/");
        assert_eq!(join_path("/sdcard", "../.."), "/");
        assert_eq!(join_path("/sdcard", "."), "/sdcard");
        assert_eq!(join_path("/sdcard", "sub/../file.txt"), "/sdcard/file.txt");
    }
}
