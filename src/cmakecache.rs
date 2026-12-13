//! CMake cache editor: read `CMakeCache.txt`, change one option, and predict
//! the compiler command the next configure step will use.
//!
//! The cache is a flat `KEY:TYPE=VALUE` file that CMake rewrites on every
//! configure run. Only the entries matter here: `//` help text and `#` headers
//! are documentation, and the type is a GUI hint that is preserved when a
//! value is edited. Reconfiguring is `cmake <build dir>`; the resulting
//! compiler invocation is whatever `CMAKE_CXX_COMPILER` now says.

/// One `KEY:TYPE=VALUE` cache entry.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CacheEntry {
    pub key: String,
    pub ty: String,
    pub value: String,
}

/// Parse `CMakeCache.txt` text into entries sorted by key.
///
/// Only complete `KEY:TYPE=VALUE` lines are kept; blank lines, `//` help text
/// and `#` headers are skipped. Values may contain `=` (compiler flags often
/// do), so each line is split at the first `=` only.
pub fn parse(text: &str) -> Vec<CacheEntry> {
    // Windows editors may leave a BOM; CMake itself writes plain UTF-8.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut entries = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("//") || line.starts_with('#') {
            continue;
        }
        // `KEY:TYPE=VALUE`: everything after the first `=` is the value, so a
        // flag such as `-DFOO=bar` survives intact.
        let Some((left, value)) = line.split_once('=') else {
            continue;
        };
        let Some((key, ty)) = left.split_once(':') else {
            continue;
        };
        if key.is_empty() {
            continue;
        }
        entries.push(CacheEntry {
            key: key.to_string(),
            ty: ty.to_string(),
            value: value.to_string(),
        });
    }
    entries.sort_by(|left, right| left.key.cmp(&right.key));
    entries
}

/// Return `entries` with `key` set to `value`, sorted by key.
///
/// Editing an existing option keeps its type, since CMake uses the type to
/// validate the value. A new option starts as `UNINITIALIZED`, the same type
/// CMake gives a `-DKEY=VALUE` entry before the project initializes it.
pub fn set(entries: &[CacheEntry], key: &str, value: &str) -> Vec<CacheEntry> {
    let ty = entries
        .iter()
        .find(|entry| entry.key == key)
        .map(|entry| entry.ty.clone())
        .unwrap_or_else(|| "UNINITIALIZED".to_string());
    let mut updated: Vec<CacheEntry> = entries
        .iter()
        .filter(|entry| entry.key != key)
        .cloned()
        .collect();
    updated.push(CacheEntry {
        key: key.to_string(),
        ty,
        value: value.to_string(),
    });
    updated.sort_by(|left, right| left.key.cmp(&right.key));
    updated
}

/// Value stored for `key`, or `None` when the cache has no such entry.
pub fn get<'a>(entries: &'a [CacheEntry], key: &str) -> Option<&'a str> {
    entries
        .iter()
        .find(|entry| entry.key == key)
        .map(|entry| entry.value.as_str())
}

/// Command that re-runs CMake in `build_dir` and rewrites the cache.
pub fn reconfigure_command(build_dir: &str) -> String {
    format!("cmake {build_dir}")
}

/// C++ compiler command CMake will use, from `CMAKE_CXX_COMPILER`.
///
/// An empty value counts as absent: it means no compiler was detected, so
/// there is no invocation to run.
pub fn compiler_invocation(entries: &[CacheEntry]) -> Option<String> {
    get(entries, "CMAKE_CXX_COMPILER")
        .filter(|value| !value.trim().is_empty())
        .map(str::to_string)
}

/// One-line count per cache type, e.g. `3 cache entr(ies): 2 string, 1 filepath`.
///
/// Types are lowercased and ordered by count (most common first), then by
/// name, so two caches with the same entries always print the same line.
/// An empty cache is just `0 cache entr(ies)`.
pub fn summary(entries: &[CacheEntry]) -> String {
    let mut out = format!("{} cache entr(ies)", entries.len());
    let mut counts: Vec<(String, usize)> = Vec::new();
    for entry in entries {
        let ty = entry.ty.to_ascii_lowercase();
        match counts.iter_mut().find(|(name, _)| *name == ty) {
            Some((_, count)) => *count += 1,
            None => counts.push((ty, 1)),
        }
    }
    counts.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(&right.0)));
    if !counts.is_empty() {
        let parts: Vec<String> = counts
            .iter()
            .map(|(ty, count)| format!("{count} {ty}"))
            .collect();
        out.push_str(": ");
        out.push_str(&parts.join(", "));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(key: &str, ty: &str, value: &str) -> CacheEntry {
        CacheEntry {
            key: key.to_string(),
            ty: ty.to_string(),
            value: value.to_string(),
        }
    }

    #[test]
    fn parse_two_sorted() {
        let entries = parse(
            "CMAKE_CXX_COMPILER:FILEPATH=C:/sdk/clang++.exe\nBUILD_TESTING:BOOL=ON\n",
        );
        assert_eq!(
            entries,
            [
                entry("BUILD_TESTING", "BOOL", "ON"),
                entry("CMAKE_CXX_COMPILER", "FILEPATH", "C:/sdk/clang++.exe"),
            ]
        );
    }

    #[test]
    fn parse_skips_comments() {
        let entries = parse(
            r#"# This is the CMakeCache file.
//Path to a program.
//No help, variable specified on the command line.

CMAKE_BUILD_TYPE:STRING=Debug
"#,
        );
        assert_eq!(entries, [entry("CMAKE_BUILD_TYPE", "STRING", "Debug")]);
    }

    #[test]
    fn get_found_and_missing() {
        let entries = parse("A:STRING=1\nB:FILEPATH=C:/x\n");
        assert_eq!(get(&entries, "B"), Some("C:/x"));
        assert_eq!(get(&entries, "missing"), None);
    }

    #[test]
    fn set_replaces_and_keeps_type() {
        let entries = parse("CMAKE_CXX_COMPILER:FILEPATH=C:/old.exe\nOTHER:STRING=1\n");
        let updated = set(&entries, "CMAKE_CXX_COMPILER", "C:/new.exe");
        assert_eq!(updated.len(), 2);
        assert_eq!(get(&updated, "CMAKE_CXX_COMPILER"), Some("C:/new.exe"));
        assert_eq!(
            updated
                .iter()
                .find(|entry| entry.key == "CMAKE_CXX_COMPILER")
                .map(|entry| entry.ty.as_str()),
            Some("FILEPATH")
        );
    }

    #[test]
    fn set_appends_new_key() {
        let entries = parse("B:STRING=2\n");
        let updated = set(&entries, "A", "1");
        assert_eq!(
            updated
                .iter()
                .map(|entry| entry.key.as_str())
                .collect::<Vec<_>>(),
            ["A", "B"]
        );
        assert_eq!(get(&updated, "A"), Some("1"));
    }

    #[test]
    fn reconfigure_uses_build_dir() {
        assert_eq!(reconfigure_command("build"), "cmake build");
        assert_eq!(reconfigure_command("out/debug"), "cmake out/debug");
    }

    #[test]
    fn compiler_invocation_and_none() {
        let entries = parse(
            "CMAKE_CXX_COMPILER:FILEPATH=C:/sdk/clang++.exe\n\
             CMAKE_C_COMPILER:FILEPATH=C:/sdk/clang.exe\n",
        );
        assert_eq!(
            compiler_invocation(&entries),
            Some("C:/sdk/clang++.exe".to_string())
        );
        let c_only = parse("CMAKE_C_COMPILER:FILEPATH=C:/sdk/clang.exe\n");
        assert_eq!(compiler_invocation(&c_only), None);
        assert_eq!(compiler_invocation(&[]), None);
    }

    #[test]
    fn summary_counts_types() {
        let entries = parse(
            "A:STRING=1\nB:STRING=2\nCMAKE_CXX_COMPILER:FILEPATH=C:/sdk/clang++.exe\n",
        );
        assert_eq!(summary(&entries), "3 cache entr(ies): 2 string, 1 filepath");
    }

    #[test]
    fn empty_cache() {
        let entries = parse("");
        assert!(entries.is_empty());
        assert_eq!(get(&entries, "ANY"), None);
        assert_eq!(compiler_invocation(&entries), None);
        assert_eq!(summary(&entries), "0 cache entr(ies)");
    }
}
