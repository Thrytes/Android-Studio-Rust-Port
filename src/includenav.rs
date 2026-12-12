//! Navigate to a header through the include path.
//!
//! A native target can see headers from several roots: the directory of the
//! including file (for quoted includes) and every directory configured on the
//! include path. This module parses an `#include` line, expands it into the
//! candidate paths in the order the preprocessor would search them, and picks
//! the first candidate that exists.
//!
//! The file system is never touched here: `resolve` takes an existence check
//! so the same logic works against a real disk, a virtual file system or a
//! test fixture.

/// Splits an `#include` line into `(header, quoted)`.
///
/// Quoted headers (`"foo.h"`) report `true`, angled headers (`<vector>`)
/// report `false`. Leading whitespace, whitespace around `#`, `include` and
/// the header, and trailing comments are tolerated. `None` is returned for
/// lines that are not includes (including commented-out ones).
pub fn parse_include(line: &str) -> Option<(String, bool)> {
    let rest = line.trim_start();
    let rest = rest.strip_prefix('#')?.trim_start();
    let rest = rest.strip_prefix("include")?;
    // `#include"foo.h"` is accepted by real preprocessors, so whitespace
    // after the keyword is optional here too.
    let rest = rest.trim_start();
    if let Some(rest) = rest.strip_prefix('"') {
        let end = rest.find('"')?;
        Some((rest[..end].to_string(), true))
    } else if let Some(rest) = rest.strip_prefix('<') {
        let end = rest.find('>')?;
        Some((rest[..end].to_string(), false))
    } else {
        None
    }
}

/// Pushes `candidate` unless an identical path is already present.
///
/// The same root can appear twice on a target's include path; the navigation
/// picker should still show one entry per real path.
fn push_unique(out: &mut Vec<String>, candidate: String) {
    if !out.iter().any(|existing| *existing == candidate) {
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

/// Splits an optional `"..."` / `<...>` wrapper off a request.
///
/// A bare request is treated as quoted: that is the permissive search order
/// (current directory first), and it is what `parse_include` hands back for
/// quoted includes. Callers that kept the original token can pass it through
/// unchanged.
fn split_request(request: &str) -> (&str, bool) {
    if let Some(rest) = request.strip_prefix('<') {
        (rest.strip_suffix('>').unwrap_or(rest), false)
    } else if let Some(rest) = request.strip_prefix('"') {
        (rest.strip_suffix('"').unwrap_or(rest), true)
    } else {
        (request, true)
    }
}

/// Candidate paths for `request`, in preprocessor search order.
///
/// Quoted headers try `current_dir` first and then every include directory;
/// angled headers only try the include directories. Paths are joined with
/// forward slashes, duplicates are dropped, and the original order is kept.
pub fn candidates(request: &str, current_dir: &str, include_dirs: &[String]) -> Vec<String> {
    let (header, quoted) = split_request(request);
    let mut out = Vec::new();
    if quoted {
        push_unique(&mut out, join_dir(current_dir, header));
    }
    for dir in include_dirs {
        push_unique(&mut out, join_dir(dir, header));
    }
    out
}

/// First candidate for `request` that `exists` accepts.
pub fn resolve(
    request: &str,
    current_dir: &str,
    include_dirs: &[String],
    exists: impl Fn(&str) -> bool,
) -> Option<String> {
    candidates(request, current_dir, include_dirs)
        .into_iter()
        .find(|candidate| exists(candidate))
}

/// What the editor should open for a resolution result.
pub fn open_target(resolved: Option<&str>) -> String {
    match resolved {
        Some(path) => path.to_string(),
        None => "header not found in the include path".to_string(),
    }
}

/// One-line status for a resolution: `foo.h -> path` or `foo.h -> unresolved`.
pub fn summary(request: &str, resolved: Option<&str>) -> String {
    match resolved {
        Some(path) => format!("{request} -> {path}"),
        None => format!("{request} -> unresolved"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn parses_quoted_include() {
        assert_eq!(
            parse_include("#include \"foo.h\""),
            Some(("foo.h".to_string(), true))
        );
    }

    #[test]
    fn parses_angled_include() {
        assert_eq!(
            parse_include("#include <vector>"),
            Some(("vector".to_string(), false))
        );
    }

    #[test]
    fn ignores_comment_after_include() {
        assert_eq!(
            parse_include("#include \"foo.h\" // project header"),
            Some(("foo.h".to_string(), true))
        );
        assert_eq!(
            parse_include("#include <cstdint> /* standard */"),
            Some(("cstdint".to_string(), false))
        );
    }

    #[test]
    fn tolerates_whitespace() {
        assert_eq!(
            parse_include("   #   include   <vector>   "),
            Some(("vector".to_string(), false))
        );
        assert_eq!(
            parse_include("\t#include\t\"foo.h\""),
            Some(("foo.h".to_string(), true))
        );
    }

    #[test]
    fn rejects_non_include_lines() {
        assert_eq!(parse_include("// #include \"foo.h\""), None);
        assert_eq!(parse_include("int value = 1;"), None);
        assert_eq!(parse_include("#include"), None);
        assert_eq!(parse_include("#include foo.h"), None);
    }

    #[test]
    fn candidates_put_current_dir_first_for_quoted() {
        let include_dirs = dirs(&["third_party/include", "app/src/main/cpp"]);
        assert_eq!(
            candidates("\"foo.h\"", "app/src/main/cpp", &include_dirs),
            dirs(&[
                "app/src/main/cpp/foo.h",
                "third_party/include/foo.h",
            ])
        );
    }

    #[test]
    fn candidates_skip_current_dir_for_angled() {
        let include_dirs = dirs(&["ndk/sysroot/usr/include"]);
        assert_eq!(
            candidates("<vector>", "app/src/main/cpp", &include_dirs),
            dirs(&["ndk/sysroot/usr/include/vector"])
        );
    }

    #[test]
    fn candidates_dedupe_repeated_roots() {
        let include_dirs = dirs(&["app/src/main/cpp", "app/src/main/cpp", "third_party"]);
        assert_eq!(
            candidates("\"foo.h\"", "app/src/main/cpp", &include_dirs),
            dirs(&["app/src/main/cpp/foo.h", "third_party/foo.h"])
        );
    }

    #[test]
    fn resolve_finds_first_existing_candidate() {
        let include_dirs = dirs(&["generated", "third_party"]);
        let resolved = resolve("\"foo.h\"", "app/src/main/cpp", &include_dirs, |path| {
            path == "generated/foo.h" || path == "third_party/foo.h"
        });
        assert_eq!(resolved.as_deref(), Some("generated/foo.h"));
    }

    #[test]
    fn resolve_returns_none_when_nothing_exists() {
        let include_dirs = dirs(&["third_party"]);
        assert_eq!(
            resolve("\"missing.h\"", "app/src/main/cpp", &include_dirs, |_| false),
            None
        );
    }

    #[test]
    fn open_target_uses_resolved_path_or_message() {
        assert_eq!(
            open_target(Some("app/src/main/cpp/foo.h")),
            "app/src/main/cpp/foo.h"
        );
        assert_eq!(
            open_target(None),
            "header not found in the include path"
        );
    }

    #[test]
    fn summary_reports_path_or_unresolved() {
        assert_eq!(
            summary("foo.h", Some("app/src/main/cpp/foo.h")),
            "foo.h -> app/src/main/cpp/foo.h"
        );
        assert_eq!(summary("foo.h", None), "foo.h -> unresolved");
    }
}
