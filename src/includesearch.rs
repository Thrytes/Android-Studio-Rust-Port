//! Compiler include search order for a translation unit.
//!
//! A native target can be given several include roots on its command line
//! (`-I dir`, `-Iinc`, `-isystem inc`). When two headers share a name, the
//! preprocessor picks the first root in that order that has the file, so this
//! module keeps the order intact end to end: parse the flags, build the search
//! order for quoted or angled includes, and resolve the header against an
//! existence check supplied by the caller.
//!
//! The file system is never touched here: `resolve` takes the existence check,
//! so the same logic works against a real disk, a virtual file system or a
//! test fixture. Everything is std-only and no item references the rest of the
//! crate, so the module compiles on its own with `rustc --test`.

/// Rewrites Windows separators so paths look the same on every host.
fn forward_slashes(path: &str) -> String {
    path.replace('\\', "/")
}

/// Pushes `candidate` unless an identical directory is already present.
///
/// The preprocessor stops at the first match, so a repeated root later in the
/// command line can never win; dropping it keeps the search order honest.
fn push_unique(out: &mut Vec<String>, candidate: String) {
    if !candidate.is_empty() && !out.iter().any(|existing| *existing == candidate) {
        out.push(candidate);
    }
}

/// Joins a search root and a header with a single forward slash.
fn join_dir(dir: &str, header: &str) -> String {
    let dir = dir.trim_end_matches(['/', '\\']);
    if dir.is_empty() {
        header.to_string()
    } else {
        format!("{dir}/{header}")
    }
}

/// Include directories from a compiler command line, in search order.
///
/// Accepts the separate form (`-I dir`, `-isystem inc`) and the fused form
/// (`-Iinc`). Directories use forward slashes and duplicates keep the first
/// occurrence, because that is the one the preprocessor would reach first.
pub fn parse_paths(text: &str) -> Vec<String> {
    let mut paths: Vec<String> = Vec::new();
    let mut tokens = text.split_whitespace();
    while let Some(token) = tokens.next() {
        let dir = if token == "-I" || token == "-isystem" {
            // Separate form: the directory is its own token. A dangling flag
            // is ignored rather than treated as a directory.
            let Some(dir) = tokens.next() else { continue };
            dir
        } else if let Some(dir) = token.strip_prefix("-I") {
            // Fused form `-Iinc`.
            dir
        } else {
            continue;
        };
        push_unique(&mut paths, forward_slashes(dir));
    }
    paths
}

/// Directories the preprocessor searches for `header`, in order.
///
/// A quoted include (`"foo.h"`) is looked up next to the including file
/// first; an angled include (`<foo.h>`) only ever searches the configured
/// paths.
pub fn order(paths: &[String], current_dir: &str, quoted: bool) -> Vec<String> {
    let mut order: Vec<String> = Vec::new();
    if quoted {
        order.push(forward_slashes(current_dir));
    }
    order.extend(paths.iter().cloned());
    order
}

/// First candidate directory that contains `header`.
///
/// `existing` receives the joined `dir/header` path, so callers can resolve
/// against a real disk, an editor buffer set or a test fixture. The directory
/// is returned rather than the joined path: the caller already knows the
/// header and wants to show which root won.
pub fn resolve(
    candidates: &[String],
    header: &str,
    existing: impl Fn(&str) -> bool,
) -> Option<String> {
    candidates
        .iter()
        .find(|dir| existing(&join_dir(dir.as_str(), header)))
        .cloned()
}

/// Which directory wins when both lists could provide `header`.
///
/// List a is searched before list b, so its first directory wins; b decides
/// only when a has no roots at all. Existence is not re-checked here because
/// the caller's premise is that both lists can provide the header.
pub fn winner(paths_a: &[String], paths_b: &[String], header: &str) -> Option<String> {
    resolve(paths_a, header, |_| true).or_else(|| resolve(paths_b, header, |_| true))
}

/// One-line summary of the configured roots.
pub fn summary(paths: &[String]) -> String {
    if paths.is_empty() {
        // No dangling `: ` when a target has no include directories.
        return "0 include dir(s)".to_string();
    }
    format!("{} include dir(s): {}", paths.len(), paths.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn parses_both_include_flag_forms() {
        assert_eq!(
            parse_paths("-I inc -Ilib -isystem third_party/include"),
            dirs(&["inc", "lib", "third_party/include"])
        );
    }

    #[test]
    fn parses_isystem_with_windows_separators() {
        assert_eq!(
            parse_paths("-isystem C:\\ndk\\sysroot\\usr\\include"),
            dirs(&["C:/ndk/sysroot/usr/include"])
        );
    }

    #[test]
    fn dedupes_repeated_dirs_keeping_first() {
        assert_eq!(
            parse_paths("-Iinc -isystem inc -I inc -Ilib"),
            dirs(&["inc", "lib"])
        );
    }

    #[test]
    fn quoted_order_searches_current_dir_first() {
        assert_eq!(
            order(&dirs(&["inc", "lib"]), "src/main/cpp", true),
            dirs(&["src/main/cpp", "inc", "lib"])
        );
    }

    #[test]
    fn angled_order_skips_current_dir() {
        assert_eq!(
            order(&dirs(&["inc", "lib"]), "src/main/cpp", false),
            dirs(&["inc", "lib"])
        );
    }

    #[test]
    fn resolve_picks_first_existing_candidate() {
        let candidates = dirs(&["generated", "third_party", "app"]);
        let resolved = resolve(&candidates, "foo.h", |path| {
            path == "third_party/foo.h" || path == "app/foo.h"
        });
        assert_eq!(resolved.as_deref(), Some("third_party"));
    }

    #[test]
    fn resolve_returns_none_when_nothing_exists() {
        let candidates = dirs(&["generated", "third_party"]);
        assert_eq!(resolve(&candidates, "missing.h", |_| false), None);
    }

    #[test]
    fn winner_prefers_list_a() {
        assert_eq!(
            winner(&dirs(&["a/include"]), &dirs(&["b/include"]), "foo.h").as_deref(),
            Some("a/include")
        );
    }

    #[test]
    fn winner_falls_back_to_list_b() {
        assert_eq!(
            winner(&[], &dirs(&["b/include"]), "foo.h").as_deref(),
            Some("b/include")
        );
    }

    #[test]
    fn summary_lists_dirs_in_order() {
        assert_eq!(
            summary(&dirs(&["inc", "lib", "src"])),
            "3 include dir(s): inc, lib, src"
        );
    }

    #[test]
    fn empty_inputs_stay_empty() {
        assert_eq!(parse_paths(""), Vec::<String>::new());
        assert_eq!(order(&[], "", false), Vec::<String>::new());
        assert_eq!(resolve(&[], "foo.h", |_| true), None);
        assert_eq!(winner(&[], &[], "foo.h"), None);
        assert_eq!(summary(&[]), "0 include dir(s)");
    }
}
