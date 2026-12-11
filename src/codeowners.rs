//! `CODEOWNERS` parsing and gitignore-style path matching.
//!
//! The IDE can show who owns a file and warn before editing a vendored or
//! generated tree. The syntax is a handful of lines, so `std` alone is enough:
//! [`parse`] keeps rules in file order and [`owners_for`] evaluates them from
//! the bottom because the last matching rule wins, exactly like git.

/// One non-comment `CODEOWNERS` line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    /// The pattern as written, including any leading or trailing `/`.
    pub pattern: String,
    /// Owners in file order: `@user`, `@org/team` or an email address.
    pub owners: Vec<String>,
    /// 1-based line number in the source file, for diagnostics.
    pub line: usize,
}

/// Parse `CODEOWNERS` text into rules.
///
/// Blank lines and `#` comments are dropped. Everything after the first
/// whitespace-separated token is an owner; a token starting with `#` ends the
/// owner list so trailing comments are tolerated. Patterns with no owner are
/// skipped rather than kept as rules that would silently clear ownership.
pub fn parse(text: &str) -> Vec<Rule> {
    let mut rules = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut fields = line.split_whitespace();
        let Some(pattern) = fields.next() else {
            continue;
        };
        let owners: Vec<String> = fields
            .take_while(|field| !field.starts_with('#'))
            .map(str::to_owned)
            .collect();
        if owners.is_empty() {
            continue;
        }
        rules.push(Rule {
            pattern: pattern.to_owned(),
            owners,
            line: index + 1,
        });
    }
    rules
}

/// Owners of `path`, from the last rule that matches it.
///
/// Later rules override earlier ones, so the slice is scanned backwards and
/// the first hit wins. An empty result means no rule matched.
pub fn owners_for<'a>(rules: &'a [Rule], path: &str) -> Vec<&'a str> {
    for rule in rules.iter().rev() {
        if matches(&rule.pattern, path) {
            return rule.owners.iter().map(String::as_str).collect();
        }
    }
    Vec::new()
}

/// Test one `CODEOWNERS` pattern against a project-relative path.
///
/// This follows gitignore's shape rules:
/// - a pattern without `/` matches a name at any depth;
/// - a leading `/` (or an inner slash) anchors it to the root;
/// - a trailing `/` matches the directory itself and everything below it;
/// - `*` and `?` stop at `/`, while a whole `**` segment spans zero or more
///   path segments.
pub fn matches(pattern: &str, path: &str) -> bool {
    let pattern = pattern.trim();
    let path = split_path(path);
    if pattern.is_empty() || path.is_empty() {
        return false;
    }

    let dir_only = pattern.ends_with('/');
    let pattern = pattern.trim_end_matches('/');
    let anchored_by_slash = pattern.starts_with('/');
    let pattern = pattern.trim_start_matches('/');
    let segments: Vec<&str> = pattern
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect();
    if segments.is_empty() {
        return false;
    }

    // A slash anywhere but the end anchors the pattern to the root; without
    // one it names a file or directory at any depth.
    let anchored = anchored_by_slash || segments.len() > 1;

    if anchored {
        if dir_only {
            // A directory pattern owns every prefix of the path, up to and
            // including the directory itself.
            (1..=path.len()).any(|len| match_segments(&segments, &path[..len]))
        } else {
            match_segments(&segments, &path)
        }
    } else {
        // One name segment: compare it with each component of the path.
        let name = segments[0];
        path.iter().any(|segment| glob_segment(name, segment))
    }
}

/// Split a path on `/` or `\`, dropping empty and `.` components.
fn split_path(path: &str) -> Vec<&str> {
    path.split(['/', '\\'])
        .filter(|segment| !segment.is_empty() && *segment != ".")
        .collect()
}

/// Match pattern segments against path segments; a whole `**` spans any
/// number of path segments, including none.
fn match_segments(pattern: &[&str], path: &[&str]) -> bool {
    let Some((first, rest)) = pattern.split_first() else {
        return path.is_empty();
    };

    if *first == "**" {
        // `dir/**` covers everything inside `dir`, not `dir` itself.
        if rest.is_empty() {
            return !path.is_empty();
        }
        // Zero segments: `**/name` also matches a top-level `name`.
        if match_segments(rest, path) {
            return true;
        }
        // One or more: keep `**` and consume one path segment.
        return !path.is_empty() && match_segments(pattern, &path[1..]);
    }

    match path.split_first() {
        Some((segment, rest_path)) => {
            glob_segment(first, segment) && match_segments(rest, rest_path)
        }
        None => false,
    }
}

/// Glob one path segment: `*` matches any run, `?` one character, everything
/// else is literal. Segments never contain `/`, so no separator handling here.
fn glob_segment(pattern: &str, name: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let name: Vec<char> = name.chars().collect();
    let (mut p, mut n) = (0, 0);
    // Last `*` seen and the name index it is matching, so a failed literal
    // backtracks to the star instead of recursing.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_path_matches_exactly() {
        assert!(matches("src/main.rs", "src/main.rs"));
        assert!(!matches("src/main.rs", "src/lib.rs"));
    }

    #[test]
    fn wildcard_extension_matches_at_any_depth() {
        assert!(matches("*.kt", "Main.kt"));
        assert!(matches("*.kt", "app/src/Main.kt"));
        assert!(!matches("*.kt", "app/src/Main.java"));
        // `*` stops at `/`; only `**` crosses directories.
        assert!(matches("src/*.kt", "src/Main.kt"));
        assert!(!matches("src/*.kt", "src/ui/Main.kt"));
    }

    #[test]
    fn leading_slash_anchors_to_root() {
        assert!(matches("/README.md", "README.md"));
        assert!(!matches("/README.md", "docs/README.md"));
        assert!(matches("/docs", "docs"));
        assert!(!matches("/docs", "app/docs"));
    }

    #[test]
    fn trailing_slash_matches_directory_and_children() {
        assert!(matches("docs/", "docs"));
        assert!(matches("docs/", "docs/readme.md"));
        // No slash before the trailing one: the name matches at any depth.
        assert!(matches("docs/", "app/docs/readme.md"));
        assert!(matches("/build/", "build/output/app.apk"));
        assert!(!matches("/build/", "app/build/output.apk"));
        assert!(!matches("docs/", "docs.txt"));
    }

    #[test]
    fn double_star_spans_directories() {
        assert!(matches("**/*.kt", "Main.kt"));
        assert!(matches("**/*.kt", "app/src/Main.kt"));
        assert!(matches("src/**", "src/a/b.rs"));
        assert!(matches("src/**/test.rs", "src/test.rs"));
        assert!(matches("src/**/test.rs", "src/a/b/test.rs"));
        assert!(!matches("src/**", "src"));
    }

    #[test]
    fn last_matching_rule_wins() {
        let rules = parse("*.kt @default\napp/** @app\napp/src/Main.kt @main\n");
        assert_eq!(owners_for(&rules, "app/src/Main.kt"), vec!["@main"]);
        assert_eq!(owners_for(&rules, "app/src/Other.kt"), vec!["@app"]);
        assert_eq!(owners_for(&rules, "lib/Other.kt"), vec!["@default"]);
    }

    #[test]
    fn comments_and_blank_lines_are_skipped() {
        let rules = parse("# top comment\n\n   # indented comment\n*.rs @rust\n");
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].pattern, "*.rs");
        assert_eq!(rules[0].owners, vec!["@rust"]);
        assert_eq!(rules[0].line, 4);
    }

    #[test]
    fn no_match_yields_no_owners() {
        let rules = parse("*.rs @rust\n");
        assert!(owners_for(&rules, "README.md").is_empty());
        assert!(owners_for(&[], "anything.kt").is_empty());
        assert!(!matches("*.rs", "README.md"));
    }
}
