//! Symbol directories for native frame resolution.
//!
//! When a native library ships stripped, the matching debug symbols live in a
//! user-provided directory. The resolver tries `<dir>/<symbol>` first and then
//! `<dir>/symbols/<symbol>`, which is the layout of an extracted symbol
//! archive. Paths are normalized so the same directory added twice with
//! different separators is stored once.
//!
//! Only the standard library is used, so the module compiles standalone.

/// Parse a directory list, one path per line.
///
/// Blank lines and `#` comments are ignored; `;` also separates paths because
/// it is the Windows path-list separator. Surrounding quotes are stripped.
pub fn parse_paths(text: &str) -> Vec<String> {
    let mut paths = Vec::new();

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        // A drive letter is never followed by `;`, so splitting is safe.
        for part in line.split(';') {
            let part = part.trim().trim_matches('"').trim();
            if !part.is_empty() {
                paths.push(part.to_string());
            }
        }
    }

    paths
}

/// Normalize a directory: forward slashes, no trailing separator, no quotes.
fn normalize(path: &str) -> String {
    let trimmed = path.trim().trim_matches('"').trim();
    let mut normalized = trimmed.replace('\\', "/");
    while normalized.ends_with('/') && normalized.len() > 1 {
        normalized.pop();
    }
    // Keep a drive root usable: `C:/` must not collapse to `C:`.
    if normalized.ends_with(':') {
        normalized.push('/');
    }
    normalized
}

/// Append `path` unless an equivalent directory is already present.
///
/// All entries are normalized and compared case-insensitively, because
/// Windows paths are case-insensitive; the first spelling is kept.
pub fn add(paths: &[String], path: &str) -> Vec<String> {
    let mut merged: Vec<String> = Vec::with_capacity(paths.len() + 1);

    for candidate in paths
        .iter()
        .map(|existing| normalize(existing))
        .chain(std::iter::once(normalize(path)))
    {
        if candidate.is_empty() {
            continue;
        }
        if merged
            .iter()
            .any(|kept| kept.eq_ignore_ascii_case(&candidate))
        {
            continue;
        }
        merged.push(candidate);
    }

    merged
}

/// Join a directory and a relative entry without doubling the separator.
fn join(base: &str, rest: &str) -> String {
    if base.ends_with('/') {
        format!("{base}{rest}")
    } else {
        format!("{base}/{rest}")
    }
}

/// Find `symbol` in the first directory that has it.
///
/// Each directory is probed as `<dir>/<symbol>` and `<dir>/symbols/<symbol>`;
/// `exists` decides whether a candidate is a real file. Directories are tried
/// in order, so the user's ordering is the priority.
pub fn resolve(symbol: &str, dirs: &[String], exists: impl Fn(&str) -> bool) -> Option<String> {
    let symbol = symbol.trim().trim_start_matches('/');
    if symbol.is_empty() {
        return None;
    }

    for dir in dirs {
        let base = normalize(dir);
        if base.is_empty() {
            continue;
        }
        // Direct layout first, then the `symbols/` subdirectory of an
        // extracted archive.
        for candidate in [
            join(&base, symbol),
            join(&base, &format!("symbols/{symbol}")),
        ] {
            if exists(&candidate) {
                return Some(candidate);
            }
        }
    }

    None
}

/// Header line: how many directories are configured.
pub fn summary(dirs: &[String]) -> String {
    format!("{} symbol dir(s)", dirs.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs(list: &[&str]) -> Vec<String> {
        list.iter().map(|dir| dir.to_string()).collect()
    }

    #[test]
    fn parses_lines_comments_and_quotes() {
        let paths = parse_paths("\"C:\\symbols\"\n# comment\n\nD:\\debug;E:\\more\n");

        assert_eq!(
            paths,
            vec![
                "C:\\symbols".to_string(),
                "D:\\debug".to_string(),
                "E:\\more".to_string()
            ]
        );
    }

    #[test]
    fn add_normalizes_and_dedupes() {
        let paths = add(&[], "C:\\symbols\\");

        assert_eq!(paths, vec!["C:/symbols".to_string()]);
        // Same directory with another separator and case is not added twice.
        assert_eq!(add(&paths, "c:/SYMBOLS"), paths);
        assert_eq!(add(&paths, "C:\\symbols"), paths);
    }

    #[test]
    fn add_appends_new_directory() {
        let paths = add(&dirs(&["C:/symbols"]), "D:\\debug");

        assert_eq!(
            paths,
            vec!["C:/symbols".to_string(), "D:/debug".to_string()]
        );
    }

    #[test]
    fn add_ignores_empty_path() {
        let paths = dirs(&["C:/symbols"]);

        assert_eq!(add(&paths, "  "), paths);
    }

    #[test]
    fn resolve_finds_direct_symbol() {
        let found = resolve("libfoo.so", &dirs(&["C:\\symbols"]), |path| {
            path == "C:/symbols/libfoo.so"
        });

        assert_eq!(found, Some("C:/symbols/libfoo.so".to_string()));
    }

    #[test]
    fn resolve_falls_back_to_symbols_subdirectory() {
        let found = resolve("libfoo.so", &dirs(&["C:/symbols"]), |path| {
            path == "C:/symbols/symbols/libfoo.so"
        });

        assert_eq!(found, Some("C:/symbols/symbols/libfoo.so".to_string()));
    }

    #[test]
    fn resolve_prefers_first_directory() {
        let found = resolve("libfoo.so", &dirs(&["C:/first", "C:/second"]), |path| {
            path.ends_with("libfoo.so")
        });

        assert_eq!(found, Some("C:/first/libfoo.so".to_string()));
    }

    #[test]
    fn resolve_reports_missing_symbol() {
        assert_eq!(
            resolve("libbar.so", &dirs(&["C:/symbols"]), |_| false),
            None
        );
        assert_eq!(resolve("", &dirs(&["C:/symbols"]), |_| true), None);
        assert_eq!(resolve("libfoo.so", &[], |_| true), None);
    }

    #[test]
    fn summary_counts_directories() {
        assert_eq!(summary(&dirs(&["a", "b"])), "2 symbol dir(s)");
        assert_eq!(summary(&[]), "0 symbol dir(s)");
    }
}
