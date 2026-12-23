//! Android API levels: numeric level, public version name and preview codename.
//!
//! The table starts at API 21 (Lollipop 5.0), the oldest platform this IDE's
//! tooling supports. A `Level` only carries a codename while the platform is a
//! preview; once the version ships, the public version name is enough and
//! `code_name` is `None`.

/// One Android platform release.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Level {
    /// Numeric API level, e.g. 35.
    pub api: u32,
    /// Public version name, e.g. "15" or "12L".
    pub version: &'static str,
    /// Preview codename, e.g. "Cinnamon Bun"; `None` for released versions.
    pub code_name: Option<&'static str>,
}

/// Supported releases, oldest first. Kept as a plain static array so
/// `levels()` can hand out a `'static` slice without allocating.
static LEVELS: [Level; 17] = [
    Level {
        api: 21,
        version: "5.0",
        code_name: None,
    },
    Level {
        api: 22,
        version: "5.1",
        code_name: None,
    },
    Level {
        api: 23,
        version: "6.0",
        code_name: None,
    },
    Level {
        api: 24,
        version: "7.0",
        code_name: None,
    },
    Level {
        api: 25,
        version: "7.1",
        code_name: None,
    },
    Level {
        api: 26,
        version: "8.0",
        code_name: None,
    },
    Level {
        api: 27,
        version: "8.1",
        code_name: None,
    },
    Level {
        api: 28,
        version: "9",
        code_name: None,
    },
    Level {
        api: 29,
        version: "10",
        code_name: None,
    },
    Level {
        api: 30,
        version: "11",
        code_name: None,
    },
    Level {
        api: 31,
        version: "12",
        code_name: None,
    },
    Level {
        api: 32,
        version: "12L",
        code_name: None,
    },
    Level {
        api: 33,
        version: "13",
        code_name: None,
    },
    Level {
        api: 34,
        version: "14",
        code_name: None,
    },
    Level {
        api: 35,
        version: "15",
        code_name: None,
    },
    Level {
        api: 36,
        version: "16",
        code_name: None,
    },
    // API 37 is not final yet, so it keeps its preview codename.
    Level {
        api: 37,
        version: "17",
        code_name: Some("Cinnamon Bun"),
    },
];

/// All supported releases, oldest first.
pub fn levels() -> &'static [Level] {
    &LEVELS
}

/// Public version name for `api`, or `"API <n>"` when the level is unknown.
pub fn version_name(api: u32) -> &'static str {
    match level(api) {
        Some(level) => level.version,
        // The signature promises `'static` text, so the formatted fallback has
        // to own memory for the rest of the process. Unknown levels are rare
        // (diagnostics, tests) and each leak is only a few bytes.
        None => Box::leak(format!("API {api}").into_boxed_str()),
    }
}

/// API level for a version string such as `"9"`, `"Android 9"` or `"5.0"`.
///
/// Matching is exact after trimming and dropping an optional `Android`
/// prefix; a bare major like `"5"` stays unknown because 5.0 and 5.1 would
/// both match it.
pub fn api_for_version(version: &str) -> Option<u32> {
    let version = strip_android_prefix(version.trim());
    LEVELS
        .iter()
        .find(|level| level.version.eq_ignore_ascii_case(version))
        .map(|level| level.api)
}

fn level(api: u32) -> Option<&'static Level> {
    LEVELS.iter().find(|level| level.api == api)
}

/// Drop a leading `Android` word, case-insensitively, keeping the rest intact.
fn strip_android_prefix(text: &str) -> &str {
    // Slice by byte length only when the prefix is valid UTF-8, so non-ASCII
    // input can never panic on a char boundary.
    match text.get(..7) {
        Some(prefix) if prefix.eq_ignore_ascii_case("Android") => text[7..].trim(),
        _ => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn table_has_unique_api_levels() {
        let mut seen = HashSet::new();
        for level in levels() {
            assert!(seen.insert(level.api), "duplicate API {}", level.api);
        }
    }

    #[test]
    fn table_covers_supported_range() {
        assert_eq!(levels().first().map(|level| level.api), Some(21));
        assert_eq!(levels().last().map(|level| level.api), Some(37));
    }

    #[test]
    fn looks_up_known_versions() {
        assert_eq!(api_for_version("9"), Some(28));
        assert_eq!(api_for_version("14"), Some(34));
        assert_eq!(api_for_version("15"), Some(35));
        assert_eq!(api_for_version("5.0"), Some(21));
        assert_eq!(api_for_version("12L"), Some(32));
    }

    #[test]
    fn accepts_android_prefix_and_whitespace() {
        assert_eq!(api_for_version("Android 9"), Some(28));
        assert_eq!(api_for_version("android 9"), Some(28));
        assert_eq!(api_for_version("  Android 5.0  "), Some(21));
        assert_eq!(api_for_version("Android 14"), Some(34));
    }

    #[test]
    fn rejects_unknown_versions() {
        for version in ["", "Android", "4.4", "5", "99", "not a version"] {
            assert_eq!(api_for_version(version), None, "{version:?}");
        }
    }

    #[test]
    fn names_known_and_unknown_levels() {
        assert_eq!(version_name(21), "5.0");
        assert_eq!(version_name(28), "9");
        assert_eq!(version_name(36), "16");
        assert_eq!(version_name(99), "API 99");
    }

    #[test]
    fn preview_level_keeps_codename() {
        let preview = levels()
            .iter()
            .find(|level| level.api == 37)
            .expect("API 37 present");
        assert_eq!(preview.code_name, Some("Cinnamon Bun"));
        assert_eq!(preview.version, "17");
        // Released levels carry no codename.
        assert!(levels()
            .iter()
            .filter(|level| level.api <= 36)
            .all(|level| level.code_name.is_none()));
    }
}
