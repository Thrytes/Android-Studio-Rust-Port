//! EditorConfig support: parse `.editorconfig` files and resolve the
//! formatting settings that apply to one source file.
//!
//! Configs nest (a project root file plus per-module files), so they are
//! combined by appending sections: EditorConfig resolves properties top to
//! bottom and the last matching section wins. Matching follows the spec: `*`
//! stays inside one path segment, `**` crosses `/`, `?` is one character,
//! `{a,b}` lists alternatives and `[abc]` is a character class. A pattern
//! without `/` is matched against the file name only, so `[*.kt]` applies to
//! Kotlin files at any depth.

/// One parsed `.editorconfig` file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EditorConfig {
    /// Whether this file declared `root = true`.
    pub root: bool,
    /// Section pattern and its key/value pairs, in file order.
    pub sections: Vec<(String, Vec<(String, String)>)>,
}

/// Parse `.editorconfig` text.
///
/// Keys are lowercased because EditorConfig property names are
/// case-insensitive. `#` (and `;`) comment lines are skipped entirely.
/// `root` is only a directive at the top of the file; inside a section it is
/// just an ordinary property and is kept there.
pub fn parse(text: &str) -> EditorConfig {
    let mut config = EditorConfig::default();
    // Section the following keys belong to; `None` means we are still at the
    // top-level preamble, where only `root` is meaningful.
    let mut current: Option<usize> = None;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let pattern = line[1..line.len() - 1].trim().to_string();
            config.sections.push((pattern, Vec::new()));
            current = Some(config.sections.len() - 1);
            continue;
        }
        let (key, value) = match line.split_once('=') {
            Some(pair) => pair,
            None => continue,
        };
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim().to_string();
        match current {
            None => {
                if key == "root" {
                    config.root = value.eq_ignore_ascii_case("true");
                }
            }
            Some(index) => config.sections[index].1.push((key, value)),
        }
    }
    config
}

/// Match one EditorConfig section pattern against a project-relative path.
///
/// Backslashes in the path are normalized to `/` so Windows callers do not
/// need to convert first.
pub fn glob_match(pattern: &str, path: &str) -> bool {
    let path = normalize_path(path);
    let name = path.rsplit('/').next().unwrap_or(path.as_str());
    // The spec anchors a pattern that contains a separator to the config's
    // directory; a bare file-name pattern applies at any depth.
    let target = if pattern.contains('/') {
        path.as_str()
    } else {
        name
    };
    // Braces are alternatives, so expand them into plain patterns first and
    // let one matcher handle `*`, `**`, `?` and classes.
    expand_braces(pattern)
        .iter()
        .any(|expanded| match_tokens(expanded, target))
}

/// Resolve one property for `path`, or `None` when no section sets it.
pub fn setting_for(config: &EditorConfig, path: &str, key: &str) -> Option<String> {
    let key = key.to_ascii_lowercase();
    // Last matching section wins, so walk backwards and take the first hit.
    for (pattern, pairs) in config.sections.iter().rev() {
        if !glob_match(pattern, path) {
            continue;
        }
        // Duplicate keys inside one section: the last one written wins too.
        if let Some((_, value)) = pairs.iter().rev().find(|(k, _)| *k == key) {
            return Some(value.clone());
        }
    }
    None
}

/// The `(indent_style, indent_size)` pair for `path`, when both are usable.
///
/// A style without a size, a missing property, or a non-numeric size such as
/// `indent_size = tab` cannot be applied, so they all yield `None`.
pub fn indent_for(config: &EditorConfig, path: &str) -> Option<(String, usize)> {
    let style = setting_for(config, path, "indent_style")?;
    let size = setting_for(config, path, "indent_size")?;
    let size = size.trim().parse().ok()?;
    Some((style.trim().to_ascii_lowercase(), size))
}

/// Combine a parent config with a child config.
///
/// The child's sections are appended after the parent's so they win during
/// resolution. The result is rooted if either file declared it: a non-root
/// child must not un-root a parent that already said it is the top.
pub fn merge(parent: &EditorConfig, child: &EditorConfig) -> EditorConfig {
    let mut sections = parent.sections.clone();
    sections.extend(child.sections.iter().cloned());
    EditorConfig {
        root: parent.root || child.root,
        sections,
    }
}

/// One-line description, e.g. `3 section(s), root`.
pub fn summary(config: &EditorConfig) -> String {
    let count = config.sections.len();
    if config.root {
        format!("{count} section(s), root")
    } else {
        format!("{count} section(s)")
    }
}

/// Forward slashes and no leading `./`, matching the spec's path form.
fn normalize_path(path: &str) -> String {
    let path = path.replace('\\', "/");
    let mut trimmed = path.as_str();
    while let Some(rest) = trimmed.strip_prefix("./") {
        trimmed = rest;
    }
    trimmed.to_string()
}

/// Expand `{a,b}` groups into the list of brace-free patterns.
///
/// Recursive because groups can nest; a class like `[{]` is left alone since
/// its braces are literal members, not alternatives.
fn expand_braces(pattern: &str) -> Vec<String> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut open = None;
    let mut in_class = false;
    for (i, &c) in chars.iter().enumerate() {
        match c {
            '[' if !in_class => in_class = true,
            ']' if in_class => in_class = false,
            '{' if !in_class => {
                open = Some(i);
                break;
            }
            _ => {}
        }
    }
    let start = match open {
        Some(start) => start,
        // No group left: this is a plain pattern.
        None => return vec![pattern.to_string()],
    };
    // Find the matching close brace, counting nested groups.
    let mut depth = 0usize;
    let mut close = None;
    let mut in_class = false;
    for (i, ch) in chars.iter().enumerate().skip(start) {
        match *ch {
            '[' if !in_class => in_class = true,
            ']' if in_class => in_class = false,
            '{' if !in_class => depth += 1,
            '}' if !in_class => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    close = Some(i);
                    break;
                }
            }
            _ => {}
        }
    }
    let end = match close {
        Some(end) => end,
        // Unbalanced brace: treat the text literally.
        None => return vec![pattern.to_string()],
    };
    let prefix: String = chars[..start].iter().collect();
    let suffix: String = chars[end + 1..].iter().collect();
    let body: String = chars[start + 1..end].iter().collect();
    let mut expanded = Vec::new();
    for alternative in split_alternatives(&body) {
        let combined = format!("{prefix}{alternative}{suffix}");
        expanded.extend(expand_braces(&combined));
    }
    expanded
}

/// Split a brace body on top-level commas, ignoring nested groups/classes.
fn split_alternatives(body: &str) -> Vec<String> {
    let chars: Vec<char> = body.chars().collect();
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut in_class = false;
    let mut start = 0usize;
    for (i, &c) in chars.iter().enumerate() {
        match c {
            '[' if !in_class => in_class = true,
            ']' if in_class => in_class = false,
            '{' if !in_class => depth += 1,
            '}' if !in_class => depth = depth.saturating_sub(1),
            ',' if !in_class && depth == 0 => {
                parts.push(chars[start..i].iter().collect());
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(chars[start..].iter().collect());
    parts
}

/// One unit of a brace-free glob pattern.
enum Token {
    /// `*`: any run of characters inside one path segment.
    Star,
    /// `**`: any run of characters, separators included.
    DeepStar,
    /// `?`: exactly one character inside a segment.
    Any,
    /// `[abc]`, `[a-z]` or `[!abc]`.
    Class {
        negated: bool,
        ranges: Vec<(char, char)>,
    },
    Literal(char),
}

/// Match a brace-free pattern against one path.
fn match_tokens(pattern: &str, text: &str) -> bool {
    let tokens = tokenize(pattern);
    let text: Vec<char> = text.chars().collect();
    // dp[j] is "the tokens consumed so far match the first j text chars".
    // A row per token keeps many-star patterns linear instead of exponential
    // backtracking.
    let mut dp = vec![false; text.len() + 1];
    dp[0] = true;
    for token in &tokens {
        let mut next = vec![false; text.len() + 1];
        match token {
            Token::Star | Token::DeepStar => {
                let deep = matches!(token, Token::DeepStar);
                let mut reachable = false;
                for j in 0..=text.len() {
                    if dp[j] {
                        reachable = true;
                    }
                    next[j] = reachable;
                    // A single star may not swallow a separator; `**` may.
                    if !deep && j < text.len() && text[j] == '/' {
                        reachable = false;
                    }
                }
            }
            Token::Any => {
                for j in 0..text.len() {
                    if dp[j] && text[j] != '/' {
                        next[j + 1] = true;
                    }
                }
            }
            Token::Class { negated, ranges } => {
                for j in 0..text.len() {
                    if dp[j] && class_matches(*negated, ranges, text[j]) {
                        next[j + 1] = true;
                    }
                }
            }
            Token::Literal(c) => {
                for j in 0..text.len() {
                    if dp[j] && text[j] == *c {
                        next[j + 1] = true;
                    }
                }
            }
        }
        dp = next;
    }
    dp[text.len()]
}

/// Split a brace-free pattern into tokens.
fn tokenize(pattern: &str) -> Vec<Token> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '*' => {
                // A run of stars is one token; two or more mean `**`.
                let mut count = 0;
                while i < chars.len() && chars[i] == '*' {
                    count += 1;
                    i += 1;
                }
                tokens.push(if count >= 2 {
                    Token::DeepStar
                } else {
                    Token::Star
                });
            }
            '?' => {
                tokens.push(Token::Any);
                i += 1;
            }
            '[' => {
                // A `]` right after `[` or `[!` is a literal member, not the
                // closing bracket.
                let mut j = i + 1;
                let negated = j < chars.len() && (chars[j] == '!' || chars[j] == '^');
                if negated {
                    j += 1;
                }
                let mut ranges = Vec::new();
                let mut first = true;
                let mut closed = false;
                while j < chars.len() {
                    if chars[j] == ']' && !first {
                        closed = true;
                        break;
                    }
                    first = false;
                    let lo = chars[j];
                    // `a-z` is a range; a trailing `-` before `]` is literal.
                    if j + 2 < chars.len() && chars[j + 1] == '-' && chars[j + 2] != ']' {
                        ranges.push((lo, chars[j + 2]));
                        j += 3;
                    } else {
                        ranges.push((lo, lo));
                        j += 1;
                    }
                }
                if closed {
                    tokens.push(Token::Class { negated, ranges });
                    i = j + 1;
                } else {
                    // No closing bracket: `[` is an ordinary character.
                    tokens.push(Token::Literal('['));
                    i += 1;
                }
            }
            c => {
                tokens.push(Token::Literal(c));
                i += 1;
            }
        }
    }
    tokens
}

/// Whether `c` is in the class, honoring `[!...]` negation.
fn class_matches(negated: bool, ranges: &[(char, char)], c: char) -> bool {
    let inside = ranges.iter().any(|&(lo, hi)| lo <= c && c <= hi);
    inside != negated
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_reads_root_and_sections() {
        let config = parse("root = true\n\n[*.kt]\nindent_size = 4\n");
        assert!(config.root);
        assert_eq!(config.sections.len(), 1);
        assert_eq!(config.sections[0].0, "*.kt");
        assert_eq!(
            config.sections[0].1,
            vec![("indent_size".to_string(), "4".to_string())]
        );
    }

    #[test]
    fn comments_are_skipped() {
        let config = parse("# top\n; also a comment\n[*.java]\n# inside\nindent_style = space\n");
        assert_eq!(config.sections.len(), 1);
        assert_eq!(config.sections[0].1.len(), 1);
        assert_eq!(config.sections[0].1[0].0, "indent_style");
    }

    #[test]
    fn keys_are_lowercased() {
        let config = parse("[*.kt]\nIndent_Size = 2\n");
        assert_eq!(
            config.sections[0].1[0],
            ("indent_size".to_string(), "2".to_string())
        );
    }

    #[test]
    fn star_stays_inside_a_segment() {
        assert!(glob_match("*.kt", "Main.kt"));
        assert!(glob_match("*.kt", "src/ui/Main.kt"), "no slash: any depth");
        assert!(glob_match("src/*.kt", "src/Main.kt"));
        assert!(!glob_match("src/*.kt", "src/ui/Main.kt"), "one level only");
        assert!(glob_match("Main?.kt", "Main1.kt"));
        assert!(!glob_match("Main?.kt", "Main12.kt"));
    }

    #[test]
    fn double_star_crosses_segments() {
        assert!(glob_match("src/**/*.kt", "src/ui/deep/Main.kt"));
        assert!(glob_match("**/generated/**", "app/generated/kotlin/Foo.kt"));
        assert!(
            !glob_match("src/**/*.kt", "test/ui/Main.kt"),
            "anchored at src"
        );
    }

    #[test]
    fn braces_are_alternatives() {
        assert!(glob_match("*.{kt,java}", "Main.kt"));
        assert!(glob_match("*.{kt,java}", "Main.java"));
        assert!(!glob_match("*.{kt,java}", "Main.xml"));
        assert!(glob_match("src/{main,test}/**", "src/test/Foo.kt"));
    }

    #[test]
    fn class_matches_one_listed_character() {
        assert!(glob_match("Main[12].kt", "Main1.kt"));
        assert!(glob_match("Main[12].kt", "Main2.kt"));
        assert!(!glob_match("Main[12].kt", "Main3.kt"));
        assert!(glob_match("[a-c].txt", "b.txt"));
        assert!(!glob_match("[!a-c].txt", "b.txt"));
        assert!(glob_match("[!a-c].txt", "z.txt"));
    }

    #[test]
    fn later_matching_section_wins() {
        let config = parse("[*]\nindent_size = 2\n[*.kt]\nindent_size = 4\n");
        assert_eq!(
            setting_for(&config, "src/Main.kt", "indent_size").as_deref(),
            Some("4")
        );
        assert_eq!(
            setting_for(&config, "src/Main.java", "indent_size").as_deref(),
            Some("2")
        );
    }

    #[test]
    fn no_match_is_none() {
        let config = parse("[*.kt]\nindent_size = 4\n");
        assert_eq!(setting_for(&config, "Main.java", "indent_size"), None);
        assert_eq!(setting_for(&config, "Main.kt", "missing_key"), None);
    }

    #[test]
    fn indent_needs_style_and_size() {
        let config = parse("[*.kt]\nindent_style = space\nindent_size = 4\n");
        assert_eq!(
            indent_for(&config, "Main.kt"),
            Some(("space".to_string(), 4))
        );

        let style_only = parse("[*.kt]\nindent_style = space\n");
        assert_eq!(indent_for(&style_only, "Main.kt"), None);

        // `indent_size = tab` is legal EditorConfig but not a number of
        // columns, so it cannot be returned in the `usize` slot.
        let tab = parse("[*.kt]\nindent_style = tab\nindent_size = tab\n");
        assert_eq!(indent_for(&tab, "Main.kt"), None);
    }

    #[test]
    fn merge_puts_child_sections_last() {
        let parent = parse("root = true\n[*]\nindent_size = 2\n");
        let child = parse("[*.kt]\nindent_size = 4\n");
        let merged = merge(&parent, &child);
        assert!(merged.root, "a non-root child keeps the parent root");
        assert_eq!(merged.sections.len(), 2);
        assert_eq!(merged.sections[1].0, "*.kt");
        assert_eq!(
            setting_for(&merged, "Main.kt", "indent_size").as_deref(),
            Some("4")
        );
        assert_eq!(
            setting_for(&merged, "Main.java", "indent_size").as_deref(),
            Some("2")
        );

        let rooted_child = parse("root = true\n[*.kt]\n");
        assert!(merge(&EditorConfig::default(), &rooted_child).root);
    }

    #[test]
    fn summary_counts_sections() {
        let config = parse("root = true\n[*.kt]\n[*.java]\n");
        assert_eq!(summary(&config), "2 section(s), root");
        let plain = parse("[*.kt]\n");
        assert_eq!(summary(&plain), "1 section(s)");
    }
}
