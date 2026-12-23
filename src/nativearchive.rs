//! Native debug symbol archive inspection.
//!
//! Release builds ship stripped native libraries while their unstripped
//! counterparts are archived separately. Both sides are keyed by a build ID,
//! so a library can only be symbolicated by the archive entry whose build ID
//! matches exactly. This module parses both listings and pairs them.

/// A native library together with the build ID recorded for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Library {
    pub name: String,
    pub build_id: String,
}

/// Reduce the many spellings of a build ID to the bare lowercase value.
///
/// `readelf` prints `Build ID: 0xabc`, `file` prints `BuildID[sha1]=abc` and
/// archive manifests use `build-id=abc`; the payload is the same ID, so all
/// of them must compare equal.
fn normalize_build_id(raw: &str) -> String {
    // Everything after the last `=` drops key prefixes such as `build-id=`.
    let value = raw.rsplit('=').next().unwrap_or(raw);
    // Trailing annotations (`abc123 (not stripped)`) are not part of the ID.
    let value = value.split_whitespace().next().unwrap_or("");
    // `0x` is a display convention, not part of the identifier.
    let value = value
        .strip_prefix("0x")
        .or_else(|| value.strip_prefix("0X"))
        .unwrap_or(value);
    value.to_ascii_lowercase()
}

/// The library path on a line, if the line names a shared object.
///
/// `readelf -n` prefixes the path with `File:`, and only shared objects have
/// a symbol archive entry, so other note text is ignored.
fn library_name(line: &str) -> Option<&str> {
    let line = line.strip_prefix("File:").map(str::trim).unwrap_or(line);
    if line.ends_with(".so") {
        Some(line)
    } else {
        None
    }
}

/// Record `name` with `build_id`, keeping one entry per library name.
fn record_library(libraries: &mut Vec<Library>, name: &str, build_id: String) {
    // A name identifies a single binary; a later line for it corrects the
    // build ID instead of adding a duplicate.
    if let Some(existing) = libraries
        .iter_mut()
        .find(|entry| entry.name.as_str() == name)
    {
        if !build_id.is_empty() {
            existing.build_id = build_id;
        }
    } else {
        libraries.push(Library {
            name: name.to_string(),
            build_id,
        });
    }
}

/// Parse a library listing such as `readelf` output or an archive manifest.
///
/// Accepts `lib/libfoo.so build-id=abc123` lines and `Build ID: abc123`
/// lines, the latter paired with the nearest library name around them.
/// Entries are sorted by name; a library without any recorded ID keeps an
/// empty `build_id` so callers can still report it as unsymbolicated.
pub fn parse_libraries(text: &str) -> Vec<Library> {
    let mut libraries: Vec<Library> = Vec::new();
    let mut pending_id: Option<String> = None;

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }

        if let Some((name, id)) = line.split_once("build-id=") {
            let name = name.trim();
            let id = normalize_build_id(id);
            if !name.is_empty() && !id.is_empty() {
                record_library(&mut libraries, name, id);
            }
        } else if let Some(id) = line.strip_prefix("Build ID:") {
            let id = normalize_build_id(id);
            if id.is_empty() {
                continue;
            }
            // The ID belongs to the library printed just above it; when the
            // listing puts the ID first it belongs to the next one.
            match libraries.last_mut() {
                Some(last) => last.build_id = id,
                None => pending_id = Some(id),
            }
        } else if let Some(name) = library_name(line) {
            record_library(&mut libraries, name, pending_id.take().unwrap_or_default());
        }
    }

    libraries.sort_by(|a, b| a.name.cmp(&b.name));
    libraries
}

/// Parse a symbol archive listing such as
/// `symbols/arm64-v8a/libfoo.so abc123`.
///
/// The path may contain spaces, so the ID is split off at the last
/// whitespace. Entries are returned as `(path, build_id)` sorted by path.
pub fn parse_symbol_files(text: &str) -> Vec<(String, String)> {
    let mut symbols: Vec<(String, String)> = Vec::new();

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        // Everything before the final whitespace run is the path; the rest
        // is the build ID.
        let Some((path, id)) = line.rsplit_once(|c: char| c.is_whitespace()) else {
            continue;
        };
        let path = path.trim();
        let id = normalize_build_id(id);
        if !path.is_empty() && !id.is_empty() {
            symbols.push((path.to_string(), id));
        }
    }

    symbols.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    // Duplicate archive entries add nothing and would make matching ambiguous.
    symbols.dedup();
    symbols
}

/// The archive path whose build ID matches, if any.
fn symbol_for<'a>(symbols: &'a [(String, String)], build_id: &str) -> Option<&'a str> {
    // An empty ID means the library listing never recorded one, and must not
    // match an unrelated entry.
    if build_id.is_empty() {
        return None;
    }
    symbols
        .iter()
        .find(|(_, id)| id.as_str() == build_id)
        .map(|(path, _)| path.as_str())
}

/// Find the release symbol file for `library` by matching build IDs.
pub fn match_symbol(
    libraries: &[Library],
    symbols: &[(String, String)],
    library: &str,
) -> Option<String> {
    let build_id = libraries
        .iter()
        .find(|entry| entry.name.as_str() == library)?
        .build_id
        .as_str();
    symbol_for(symbols, build_id).map(str::to_string)
}

/// Library names that have no symbol archive entry with their build ID.
pub fn missing(libraries: &[Library], symbols: &[(String, String)]) -> Vec<String> {
    let mut names: Vec<String> = libraries
        .iter()
        .filter(|library| symbol_for(symbols, &library.build_id).is_none())
        .map(|library| library.name.clone())
        .collect();
    names.sort();
    names
}

/// One-line status, e.g. `3 librar(ies), 2 matched, 1 missing`.
pub fn summary(libraries: &[Library], symbols: &[(String, String)]) -> String {
    let missing = missing(libraries, symbols);
    // Every library is either matched or missing, so the difference is exact.
    let matched = libraries.len() - missing.len();
    format!(
        "{} librar(ies), {} matched, {} missing",
        libraries.len(),
        matched,
        missing.len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn library(name: &str, build_id: &str) -> Library {
        Library {
            name: name.to_string(),
            build_id: build_id.to_string(),
        }
    }

    fn symbol(path: &str, build_id: &str) -> (String, String) {
        (path.to_string(), build_id.to_string())
    }

    #[test]
    fn parses_library_lines_sorted_by_name() {
        let text = "\
lib/arm64-v8a/libfoo.so build-id=aaa
lib/arm64-v8a/libbar.so build-id=bbb
";
        assert_eq!(
            parse_libraries(text),
            vec![
                library("lib/arm64-v8a/libbar.so", "bbb"),
                library("lib/arm64-v8a/libfoo.so", "aaa"),
            ]
        );
    }

    #[test]
    fn pairs_build_id_lines_with_nearest_library() {
        let text = "\
File: lib/arm64-v8a/libfoo.so
  Build ID: 0xAAA

File: lib/armeabi-v7a/libbar.so
  Build ID: bbb
";
        assert_eq!(
            parse_libraries(text),
            vec![
                library("lib/arm64-v8a/libfoo.so", "aaa"),
                library("lib/armeabi-v7a/libbar.so", "bbb"),
            ]
        );
    }

    #[test]
    fn parses_symbol_files_sorted_by_path() {
        let text = "\
symbols/arm64-v8a/libfoo.so aaa
symbols/arm64-v8a/libbar.so bbb
";
        assert_eq!(
            parse_symbol_files(text),
            vec![
                symbol("symbols/arm64-v8a/libbar.so", "bbb"),
                symbol("symbols/arm64-v8a/libfoo.so", "aaa"),
            ]
        );
    }

    #[test]
    fn matches_symbol_by_build_id() {
        let libraries = vec![library("lib/arm64-v8a/libfoo.so", "aaa")];
        let symbols = vec![symbol("symbols/arm64-v8a/libfoo.so", "aaa")];
        assert_eq!(
            match_symbol(&libraries, &symbols, "lib/arm64-v8a/libfoo.so"),
            Some("symbols/arm64-v8a/libfoo.so".to_string())
        );
    }

    #[test]
    fn match_none_without_matching_build_id_or_library() {
        let libraries = vec![library("libfoo.so", "aaa")];
        let symbols = vec![symbol("symbols/libfoo.so", "bbb")];
        assert_eq!(match_symbol(&libraries, &symbols, "libfoo.so"), None);
        assert_eq!(match_symbol(&libraries, &symbols, "libmissing.so"), None);
    }

    #[test]
    fn missing_lists_unmatched_libraries_sorted() {
        let libraries = vec![
            library("libfoo.so", "aaa"),
            library("libbaz.so", "ccc"),
            library("libbar.so", "bbb"),
        ];
        let symbols = vec![symbol("symbols/libfoo.so", "aaa")];
        assert_eq!(
            missing(&libraries, &symbols),
            vec!["libbar.so".to_string(), "libbaz.so".to_string()]
        );
    }

    #[test]
    fn summary_counts_matched_and_missing() {
        let libraries = vec![
            library("libfoo.so", "aaa"),
            library("libbar.so", "bbb"),
            library("libbaz.so", "ccc"),
        ];
        let symbols = vec![
            symbol("symbols/libfoo.so", "aaa"),
            symbol("symbols/libbaz.so", "ccc"),
        ];
        assert_eq!(
            summary(&libraries, &symbols),
            "3 librar(ies), 2 matched, 1 missing"
        );
    }

    #[test]
    fn empty_inputs_yield_nothing() {
        assert!(parse_libraries("").is_empty());
        assert!(parse_symbol_files("").is_empty());
        assert_eq!(match_symbol(&[], &[], "libfoo.so"), None);
        assert!(missing(&[], &[]).is_empty());
        assert_eq!(summary(&[], &[]), "0 librar(ies), 0 matched, 0 missing");
    }
}
