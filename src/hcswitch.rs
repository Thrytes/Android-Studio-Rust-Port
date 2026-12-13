//! Switch between a C/C++ header and its implementation counterpart.
//!
//! The editor action keeps the directory and stem, swaps the extension, and
//! prefers the first candidate the project actually contains. Everything is
//! std-only string work, so the module also compiles on its own with
//! `rustc --test`.

/// Header extensions understood by the switch action.
const HEADER_EXTENSIONS: [&str; 3] = ["h", "hpp", "hh"];
/// Implementation extensions, in the order the IDE tries them for a header.
const SOURCE_EXTENSIONS: [&str; 4] = ["cpp", "cc", "cxx", "c"];
/// Headers tried for an implementation, in preference order.
const SOURCE_HEADERS: [&str; 2] = ["h", "hpp"];
/// Extensions with a canonical lowercase spelling.
const KNOWN_EXTENSIONS: [&str; 7] = ["h", "hpp", "hh", "cpp", "cc", "cxx", "c"];

/// Candidate counterparts of `path`, in preference order.
///
/// A header maps to every implementation extension; an implementation maps to
/// the headers it could declare. The directory and stem are kept exactly as
/// supplied, and an unknown or missing extension yields no candidates.
pub fn counterpart(path: &str) -> Vec<String> {
    let (directory, name) = split_name(path);
    let Some((stem, _)) = name.rsplit_once('.') else {
        return Vec::new();
    };
    let extension = extension(path);
    let targets: &[&str] = if HEADER_EXTENSIONS.contains(&extension) {
        &SOURCE_EXTENSIONS
    } else if SOURCE_EXTENSIONS.contains(&extension) {
        &SOURCE_HEADERS
    } else {
        return Vec::new();
    };
    targets
        .iter()
        .map(|target| format!("{directory}{stem}.{target}"))
        .collect()
}

/// First candidate of `path` present in `existing`.
///
/// Matching is case-insensitive and treats `\` and `/` alike, because the same
/// project can arrive from a Windows checkout or a Gradle-style path. The
/// returned string is the candidate built from `path`, not the spelling stored
/// in `existing`, so the caller gets one canonical answer.
pub fn resolve(path: &str, existing: &[String]) -> Option<String> {
    counterpart(path)
        .into_iter()
        .find(|candidate| existing.iter().any(|file| same_path(file, candidate)))
}

/// Resolved counterpart of `path`, or `path` itself when none exists.
pub fn toggle(path: &str, existing: &[String]) -> String {
    resolve(path, existing).unwrap_or_else(|| path.to_string())
}

/// Extension of `path` without the dot, or `""` when there is none.
///
/// The C/C++ extensions this module handles are returned in canonical
/// lowercase, so `Main.CPP` and `Main.cpp` agree. Because the result borrows
/// from `path`, an unknown extension is returned as written.
pub fn extension(path: &str) -> &str {
    let (_, name) = split_name(path);
    let Some((_, extension)) = name.rsplit_once('.') else {
        return "";
    };
    KNOWN_EXTENSIONS
        .iter()
        .copied()
        .find(|known| extension.eq_ignore_ascii_case(known))
        .unwrap_or(extension)
}

/// One-line status for the switch action, e.g. `Main.cpp: 2 counterpart(s)`.
pub fn summary(path: &str) -> String {
    let (_, name) = split_name(path);
    format!("{name}: {} counterpart(s)", counterpart(path).len())
}

/// Split `path` into the directory (including its separator) and file name.
fn split_name(path: &str) -> (&str, &str) {
    match path.rfind(|character| character == '/' || character == '\\') {
        Some(index) => path.split_at(index + 1),
        None => ("", path),
    }
}

/// Compare two paths the way the Windows filesystem would for this action.
fn same_path(left: &str, right: &str) -> bool {
    left.chars()
        .map(fold_path_char)
        .eq(right.chars().map(fold_path_char))
}

/// Fold one path character: both separators become `/`, ASCII case ignored.
fn fold_path_char(character: char) -> char {
    match character {
        '\\' => '/',
        other => other.to_ascii_lowercase(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(paths: &[&str]) -> Vec<String> {
        paths.iter().map(|path| (*path).to_string()).collect()
    }

    #[test]
    fn header_has_source_counterparts() {
        assert_eq!(
            counterpart("include/Main.h"),
            names(&[
                "include/Main.cpp",
                "include/Main.cc",
                "include/Main.cxx",
                "include/Main.c",
            ])
        );
        assert_eq!(counterpart("Main.hpp").len(), 4);
        assert_eq!(counterpart("Main.hh").len(), 4);
    }

    #[test]
    fn source_has_header_counterparts() {
        assert_eq!(
            counterpart("src/Main.cpp"),
            names(&["src/Main.h", "src/Main.hpp"])
        );
        assert_eq!(counterpart("Main.cc"), names(&["Main.h", "Main.hpp"]));
        assert_eq!(counterpart("Main.c"), names(&["Main.h", "Main.hpp"]));
    }

    #[test]
    fn unknown_extension_has_no_counterparts() {
        assert!(counterpart("README.md").is_empty());
        assert!(counterpart("Main").is_empty());
        assert!(counterpart("").is_empty());
    }

    #[test]
    fn resolves_first_candidate() {
        let existing = names(&["Main.hpp", "Main.h"]);
        assert_eq!(resolve("Main.cpp", &existing), Some("Main.h".to_string()));
    }

    #[test]
    fn resolves_nothing_when_no_candidate_exists() {
        assert_eq!(resolve("Main.cpp", &names(&["Other.h"])), None);
        assert_eq!(resolve("README.md", &names(&["README.md"])), None);
    }

    #[test]
    fn toggle_opens_found_counterpart() {
        assert_eq!(
            toggle("src/Main.cpp", &names(&["src/Main.hpp"])),
            "src/Main.hpp"
        );
    }

    #[test]
    fn toggle_keeps_original_when_none_exists() {
        assert_eq!(toggle("src/Main.cpp", &[]), "src/Main.cpp");
    }

    #[test]
    fn extension_is_case_insensitive() {
        assert_eq!(extension("Main.CPP"), "cpp");
        assert_eq!(extension("Main.Hpp"), "hpp");
        assert_eq!(extension("Main"), "");
    }

    #[test]
    fn summary_counts_counterparts() {
        assert_eq!(summary("Main.cpp"), "Main.cpp: 2 counterpart(s)");
        assert_eq!(summary("Main.h"), "Main.h: 4 counterpart(s)");
        assert_eq!(summary("README.md"), "README.md: 0 counterpart(s)");
    }

    #[test]
    fn windows_separators_are_kept_and_matched() {
        assert_eq!(
            counterpart(r"src\native\Main.h"),
            names(&[
                r"src\native\Main.cpp",
                r"src\native\Main.cc",
                r"src\native\Main.cxx",
                r"src\native\Main.c",
            ])
        );
        assert_eq!(
            resolve(r"SRC\Main.cpp", &names(&["src/Main.H"])),
            Some(r"SRC\Main.h".to_string())
        );
    }
}
