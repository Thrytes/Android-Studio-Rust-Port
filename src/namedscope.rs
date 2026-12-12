//! Custom named scopes: a reusable include/exclude filter for project tools.
//!
//! A scope is the small text block a user writes once and then hands to any
//! tool that walks project files, for example Find in Files or a lint run.
//! Patterns use the same glob language as Find in Files: `*` stays inside one
//! path segment, `**` crosses segments, and `?` matches one character. Keeping
//! this module on `std` alone means it also compiles as its own crate root for
//! focused tests, without pulling in the rest of the IDE.

/// A named set of include and exclude globs, sorted and deduplicated.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scope {
    pub name: String,
    pub include: Vec<String>,
    pub exclude: Vec<String>,
}

/// Parse the line-oriented scope format:
///
/// ```text
/// name = production
/// include = src/main/**/*.kt
/// exclude = build/**
/// ```
///
/// Blank lines and `#` comments are skipped. Unknown keys are ignored so a
/// newer scope file can still be read by an older tool. Repeated patterns
/// collapse to one entry and both lists are sorted, which makes scopes
/// comparable and keeps [`merge`] deterministic.
pub fn parse(text: &str) -> Scope {
    let mut scope = Scope {
        name: String::from("unnamed"),
        include: Vec::new(),
        exclude: Vec::new(),
    };
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        // An empty value is a half-typed line, not a pattern that should match
        // the empty path.
        if value.is_empty() {
            continue;
        }
        match key {
            "name" => scope.name = value.to_string(),
            "include" => scope.include.push(value.to_string()),
            "exclude" => scope.exclude.push(value.to_string()),
            _ => {}
        }
    }
    dedupe_sorted(&mut scope.include);
    dedupe_sorted(&mut scope.exclude);
    scope
}

/// Whether `path` belongs to `scope`.
///
/// Excludes always win, so `include = src/**` plus `exclude = build/**` cannot
/// accidentally pick up generated sources. With no include patterns nothing
/// matches: a scope is an explicit production set, not an open filter.
pub fn matches(scope: &Scope, path: &str) -> bool {
    if scope
        .exclude
        .iter()
        .any(|pattern| glob_match(pattern, path))
    {
        return false;
    }
    scope
        .include
        .iter()
        .any(|pattern| glob_match(pattern, path))
}

/// Match one glob against one path.
///
/// `*` matches within a segment, `**` matches any number of whole segments,
/// and `?` matches exactly one character. Both sides are normalized first so
/// Windows paths and user-written patterns behave the same.
pub fn glob_match(pattern: &str, path: &str) -> bool {
    let pattern = normalize(pattern);
    let path = normalize(path);
    let pattern: Vec<&str> = pattern
        .split('/')
        .filter(|part| !part.is_empty())
        .collect();
    let path: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    match_segments(&pattern, &path)
}

/// Match segment lists; `**` is the only segment that can consume a variable
/// number of path segments.
fn match_segments(pattern: &[&str], path: &[&str]) -> bool {
    let Some(first) = pattern.first() else {
        return path.is_empty();
    };
    if *first == "**" {
        // Try every split: zero segments (`**/x` also matches `x`) through all
        // of them (`dir/**` covers everything below `dir`).
        (0..=path.len()).any(|used| match_segments(&pattern[1..], &path[used..]))
    } else {
        match path.first() {
            Some(segment) => {
                glob_segment(first, segment) && match_segments(&pattern[1..], &path[1..])
            }
            None => false,
        }
    }
}

/// Glob one path segment: `*` matches any run, `?` one character, everything
/// else is literal.
fn glob_segment(pattern: &str, name: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let name: Vec<char> = name.chars().collect();
    let (mut p, mut n) = (0, 0);
    // Last `*` seen and the name index it is currently matching, so a failed
    // literal backtracks to the star instead of recursing.
    let mut star: Option<usize> = None;
    let mut star_match = 0;

    while n < name.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == name[n]) {
            p += 1;
            n += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some(p);
            star_match = n;
            p += 1;
        } else if let Some(star_p) = star {
            p = star_p + 1;
            star_match += 1;
            n = star_match;
        } else {
            return false;
        }
    }

    while p < pattern.len() && pattern[p] == '*' {
        p += 1;
    }
    p == pattern.len()
}

/// Keep the files that belong to `scope`, preserving the caller's order.
///
/// Order matters to tools that show a result list, so this deliberately does
/// not sort; the scope only decides membership.
pub fn apply<'a>(scope: &'a Scope, files: &'a [String]) -> Vec<&'a String> {
    files
        .iter()
        .filter(|file| matches(scope, file.as_str()))
        .collect()
}

/// Combine two scopes into one named `a+b`.
///
/// Includes and excludes are unioned, not intersected: reusing a scope in a
/// second tool should never narrow the files the first tool already covered.
/// The result is sorted and deduplicated like [`parse`] output.
pub fn merge(a: &Scope, b: &Scope) -> Scope {
    let mut include = a.include.clone();
    include.extend(b.include.iter().cloned());
    dedupe_sorted(&mut include);

    let mut exclude = a.exclude.clone();
    exclude.extend(b.exclude.iter().cloned());
    dedupe_sorted(&mut exclude);

    Scope {
        name: format!("{}+{}", a.name, b.name),
        include,
        exclude,
    }
}

/// A one-line hint that the same scope can be handed to another tool.
pub fn reuse_note(scope: &Scope) -> String {
    format!("{} can be shared by any tool that takes a scope", scope.name)
}

/// Compact description for a status line or tool tip.
pub fn summary(scope: &Scope) -> String {
    format!(
        "{}: {} include(s), {} exclude(s)",
        scope.name,
        scope.include.len(),
        scope.exclude.len()
    )
}

/// Sort and drop duplicates so equal scopes have equal lists.
fn dedupe_sorted(items: &mut Vec<String>) {
    items.sort();
    items.dedup();
}

/// Forward slashes, no `./` prefix, and no repeated or trailing separators.
fn normalize(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    let mut last_was_slash = false;
    for ch in path.chars() {
        let ch = if ch == '\\' { '/' } else { ch };
        if ch == '/' {
            if last_was_slash {
                continue;
            }
            last_was_slash = true;
        } else {
            last_was_slash = false;
        }
        out.push(ch);
    }

    let mut trimmed = out.as_str();
    while let Some(rest) = trimmed.strip_prefix("./") {
        trimmed = rest;
    }
    if trimmed.len() > 1 {
        trimmed = trimmed.trim_end_matches('/');
    }
    trimmed.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRODUCTION: &str = "\
# Production Kotlin, without generated code.
name = production
include = src/main/**/*.kt
include = src/main/**/*.kt
exclude = build/**
";

    #[test]
    fn parse_reads_name_include_and_exclude() {
        let scope = parse(PRODUCTION);
        assert_eq!(scope.name, "production");
        assert_eq!(scope.include, vec!["src/main/**/*.kt"]);
        assert_eq!(scope.exclude, vec!["build/**"]);
    }

    #[test]
    fn parse_sorts_and_deduplicates_patterns() {
        let scope = parse("include = b/**\ninclude = a/**\ninclude = b/**\n");
        assert_eq!(scope.include, vec!["a/**", "b/**"]);
        assert!(scope.exclude.is_empty());
    }

    #[test]
    fn matches_any_include_pattern() {
        let scope = parse(PRODUCTION);
        assert!(matches(&scope, "src/main/kotlin/com/example/Main.kt"));
        assert!(!matches(
            &scope,
            "src/test/kotlin/com/example/MainTest.kt"
        ));
    }

    #[test]
    fn excluded_patterns_win_over_includes() {
        let scope = parse("include = src/**\nexclude = src/generated/**\n");
        assert!(matches(&scope, "src/main/Main.kt"));
        assert!(!matches(&scope, "src/generated/Main.kt"));
    }

    #[test]
    fn glob_double_star_crosses_segments() {
        assert!(glob_match("src/**/*.kt", "src/Main.kt"));
        assert!(glob_match("src/**/*.kt", "src/main/kotlin/Main.kt"));
        assert!(!glob_match("src/**/*.kt", "src/main/kotlin/Main.java"));
        assert!(glob_match("**/Main.kt", "Main.kt"));
        assert!(glob_match("src/**", "src/a/b/Main.kt"));
    }

    #[test]
    fn glob_star_stays_inside_one_segment() {
        assert!(glob_match("src/*.kt", "src/Main.kt"));
        assert!(!glob_match("src/*.kt", "src/main/Main.kt"));
        assert!(glob_match("Main?.kt", "Main1.kt"));
        assert!(!glob_match("Main?.kt", "Main12.kt"));
    }

    #[test]
    fn windows_separators_and_dot_prefix_normalize() {
        let scope = parse("include = src/**\n");
        assert!(matches(&scope, "src\\main\\Main.kt"));
        assert!(matches(&scope, "./src/main/Main.kt"));
    }

    #[test]
    fn apply_keeps_input_order() {
        let scope = parse("include = **/*.kt\n");
        let files = vec![
            String::from("z/Z.kt"),
            String::from("README.md"),
            String::from("a/A.kt"),
        ];
        let kept = apply(&scope, &files);
        assert_eq!(kept, vec![&files[0], &files[2]]);
    }

    #[test]
    fn merge_unions_patterns_and_names_both_scopes() {
        let a = parse("name = production\ninclude = src/**\nexclude = build/**\n");
        let b = parse("name = tests\ninclude = test/**\ninclude = src/**\nexclude = out/**\n");
        let merged = merge(&a, &b);
        assert_eq!(merged.name, "production+tests");
        assert_eq!(merged.include, vec!["src/**", "test/**"]);
        assert_eq!(merged.exclude, vec!["build/**", "out/**"]);
    }

    #[test]
    fn reuse_note_names_the_scope() {
        let scope = parse("name = production\n");
        assert_eq!(
            reuse_note(&scope),
            "production can be shared by any tool that takes a scope"
        );
    }

    #[test]
    fn summary_counts_patterns() {
        let scope = parse(
            "name = production\ninclude = src/**\ninclude = test/**\nexclude = build/**\n",
        );
        assert_eq!(summary(&scope), "production: 2 include(s), 1 exclude(s)");
    }

    #[test]
    fn empty_text_is_an_empty_scope() {
        let scope = parse("");
        assert_eq!(scope.name, "unnamed");
        assert!(scope.include.is_empty());
        assert!(scope.exclude.is_empty());
        assert!(!matches(&scope, "src/Main.kt"));

        let files = vec![String::from("src/Main.kt")];
        assert!(apply(&scope, &files).is_empty());
        assert_eq!(summary(&scope), "unnamed: 0 include(s), 0 exclude(s)");
    }
}
