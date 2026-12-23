//! `.gitignore` matching for project scans.
//!
//! Tree and search walks should skip exactly what git skips, and the syntax is
//! small enough to implement on `std` alone instead of adding a glob crate.
//! Rules are compiled once by [`parse`] and evaluated per path by
//! [`is_ignored`]; the last matching rule wins so `!rule` can re-include.

/// One compiled `.gitignore` line.
#[derive(Debug, Clone)]
struct Rule {
    /// Pattern split on `/`; a segment equal to `**` spans whole segments.
    segments: Vec<String>,
    /// `!` prefix: a match re-includes the path.
    negated: bool,
    /// Trailing `/`: matches directories only (and everything under them).
    dir_only: bool,
    /// Leading `/` or an inner slash: matches from the root, not at any depth.
    anchored: bool,
}

/// Compiled set of `.gitignore` rules, evaluated in order.
#[derive(Debug, Clone, Default)]
pub struct IgnoreRules {
    rules: Vec<Rule>,
}

/// Compile `.gitignore` text into rules for [`is_ignored`].
///
/// Blank lines and `#` comments are dropped; `!` negates, a trailing `/`
/// restricts a rule to directories, a leading `/` anchors it to the root, and
/// `\#`/`\!` escape a literal leading `#`/`!`.
pub fn parse(lines: &str) -> IgnoreRules {
    let mut rules = Vec::new();
    for line in lines.lines() {
        if let Some(rule) = parse_line(line) {
            rules.push(rule);
        }
    }
    IgnoreRules { rules }
}

/// Parse one line; `None` for blanks and comments.
fn parse_line(raw: &str) -> Option<Rule> {
    if raw.trim().is_empty() {
        return None;
    }

    let mut line = raw;
    let mut negated = false;
    if line.starts_with("\\#") || line.starts_with("\\!") {
        // Escaped first character: keep the character, drop the backslash.
        line = &line[1..];
    } else if line.starts_with('#') {
        return None;
    } else if let Some(rest) = line.strip_prefix('!') {
        negated = true;
        line = rest;
    }

    let dir_only = line.ends_with('/');
    let line = line.trim_end_matches('/');
    let anchored_by_slash = line.starts_with('/');
    let line = line.trim_start_matches('/');

    let segments: Vec<String> = line
        .split('/')
        .filter(|segment| !segment.is_empty())
        .map(str::to_owned)
        .collect();
    if segments.is_empty() {
        return None;
    }

    // A slash anywhere but the end anchors the pattern to the root; without
    // one git matches the name at any depth.
    let anchored = anchored_by_slash || segments.len() > 1;
    Some(Rule {
        segments,
        negated,
        dir_only,
        anchored,
    })
}

/// Test one forward-slash path against the rules.
///
/// The last matching rule wins, so a later `!rule` can re-include a path. A
/// rule matching a parent directory also matches everything below it.
pub fn is_ignored(rules: &IgnoreRules, relative_path: &str, is_dir: bool) -> bool {
    let path: Vec<&str> = relative_path
        .split('/')
        .filter(|segment| !segment.is_empty() && *segment != ".")
        .collect();
    if path.is_empty() {
        return false;
    }

    let mut ignored = false;
    for rule in &rules.rules {
        if rule_matches(rule, &path, is_dir) {
            ignored = !rule.negated;
        }
    }
    ignored
}

/// Does `rule` match the path itself or one of its parent directories?
fn rule_matches(rule: &Rule, path: &[&str], is_dir: bool) -> bool {
    for len in 1..=path.len() {
        // Any prefix shorter than the full path is a directory.
        let prefix_is_dir = len < path.len() || is_dir;
        if rule.dir_only && !prefix_is_dir {
            continue;
        }
        let prefix = &path[..len];
        let hit = if rule.anchored {
            match_segments(&rule.segments, prefix)
        } else {
            // No slash: the pattern matches a name at any depth, so only the
            // last component of the prefix matters.
            match rule.segments.first() {
                Some(segment) => glob_segment(segment, prefix[len - 1]),
                None => false,
            }
        };
        if hit {
            return true;
        }
    }
    false
}

/// Match pattern segments against path segments, `**` spanning zero or more
/// whole segments.
fn match_segments(pattern: &[String], path: &[&str]) -> bool {
    let Some(first) = pattern.first() else {
        return path.is_empty();
    };

    if first.as_str() == "**" {
        // `dir/**` matches everything inside `dir`, not `dir` itself.
        if pattern.len() == 1 {
            return !path.is_empty();
        }
        // Zero segments: `**/name` also matches a top-level `name`.
        if match_segments(&pattern[1..], path) {
            return true;
        }
        // One or more: keep `**` and consume one path segment.
        return !path.is_empty() && match_segments(pattern, &path[1..]);
    }

    match path.first() {
        Some(segment) => glob_segment(first, segment) && match_segments(&pattern[1..], &path[1..]),
        None => false,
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Shorthand: parse `text` and test one path.
    fn ignored(text: &str, path: &str, is_dir: bool) -> bool {
        is_ignored(&parse(text), path, is_dir)
    }

    #[test]
    fn simple_pattern() {
        assert!(ignored("*.log\n", "app.log", false));
        assert!(ignored("*.log\n", "deep/nested/app.log", false));
        assert!(ignored("file?.txt\n", "file1.txt", false));
        assert!(!ignored("*.log\n", "app.txt", false));
    }

    #[test]
    fn nested_match() {
        // No slash in the pattern: it matches the name at any depth.
        assert!(ignored("target\n", "target", true));
        assert!(ignored("target\n", "crates/app/target", true));
        assert!(ignored(
            "target\n",
            "crates/app/target/debug/out.bin",
            false
        ));
        assert!(!ignored("target\n", "crates/app/targets", true));
    }

    #[test]
    fn anchored_pattern() {
        assert!(ignored("/build\n", "build", true));
        assert!(ignored("/build\n", "build/out.txt", false));
        assert!(!ignored("/build\n", "src/build", true));
        // An inner slash anchors as well.
        assert!(ignored("doc/frotz\n", "doc/frotz/notes.txt", false));
        assert!(!ignored("doc/frotz\n", "a/doc/frotz/notes.txt", false));
    }

    #[test]
    fn directory_only_pattern_and_child_file() {
        assert!(ignored("out/\n", "out", true));
        assert!(ignored("out/\n", "a/out", true));
        // A plain file named `out` is not matched by `out/`.
        assert!(!ignored("out/\n", "out", false));
        assert!(ignored("out/\n", "out/deep/file.txt", false));
        assert!(!ignored("out/\n", "src/outfile.txt", false));
    }

    #[test]
    fn negation() {
        assert!(ignored("*.log\n!keep.log\n", "other.log", false));
        assert!(!ignored("*.log\n!keep.log\n", "keep.log", false));
        assert!(!ignored("*.log\n!logs/keep.log\n", "logs/keep.log", false));
    }

    #[test]
    fn last_match_wins() {
        assert!(ignored("!build/\nbuild/\n", "build", true));
        assert!(!ignored("build/\n!build/\n", "build", true));
    }

    #[test]
    fn globstar() {
        assert!(ignored("**/build\n", "build", true));
        assert!(ignored("**/build\n", "a/b/build", true));
        assert!(ignored("**/build\n", "a/build/out.txt", false));
        assert!(!ignored("**/build\n", "a/builder", true));
        // A trailing `**` covers the contents, not the directory itself.
        assert!(ignored("logs/**\n", "logs/a/b.txt", false));
        assert!(!ignored("logs/**\n", "logs", true));
    }

    #[test]
    fn escaped_hash() {
        // Unescaped `#` starts a comment.
        assert!(!ignored("#file\n", "#file", false));
        // Escaped `#` (and `!`) are literal names.
        assert!(ignored("\\#file\n", "#file", false));
        assert!(ignored("\\!file\n", "!file", false));
    }
}
