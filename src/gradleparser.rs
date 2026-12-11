//! Reads Android settings out of `build.gradle` / `build.gradle.kts` text.
//!
//! Running Gradle just to learn `namespace` or `minSdk` is slow and often
//! impossible (no JDK, offline, broken build). The settings we care about are
//! literal assignments, so a small line scanner is enough: it understands the
//! Kotlin DSL (`minSdk = 24`) and Groovy DSL (`minSdk 24`, `namespace "x"`)
//! forms, drops comments, and keeps the 1-based line of every assignment so an
//! editor can jump back to it. `android_block` narrows the result to the
//! `android { ... }` block by counting braces outside strings and comments.

/// One `key = value` setting and the 1-based line it was read from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assignment {
    pub key: String,
    pub value: String,
    pub line: usize,
}

/// Collect every assignment in `text`, including ones outside `android`.
///
/// Both DSLs are line oriented in practice, so comments are stripped per line
/// (block comments and triple-quoted strings carry state across lines) and each
/// remaining line is parsed as one statement. Strings are returned without
/// their surrounding quotes.
pub fn assignments(text: &str) -> Vec<Assignment> {
    let mut state = ScanState::default();
    let mut result = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        let cleaned = state.clean_line(raw);
        if let Some(assignment) = parse_assignment_line(&cleaned, index + 1) {
            result.push(assignment);
        }
    }
    result
}

/// Collect assignments that sit inside an `android { ... }` block.
///
/// Braces are counted outside strings and comments, so a `}` in a namespace or
/// in a comment cannot end the block early. Multiple android blocks are all
/// included; line numbers stay relative to the original `text`.
pub fn android_block(text: &str) -> Vec<Assignment> {
    let mut result = Vec::new();
    for (start, end) in android_ranges(text) {
        // The slice starts after `{`, which may be mid-line. Count the lines
        // before it so reported line numbers still address the whole file.
        let line_offset = text[..start].matches('\n').count();
        for mut assignment in assignments(&text[start..end]) {
            assignment.line += line_offset;
            result.push(assignment);
        }
    }
    result
}

/// First assignment with exactly `key`, in file order.
pub fn value<'a>(assignments: &'a [Assignment], key: &str) -> Option<&'a str> {
    assignments
        .iter()
        .find(|assignment| assignment.key == key)
        .map(|assignment| assignment.value.as_str())
}

/// Cross-line state of the comment/string scanner.
#[derive(Default)]
struct ScanState {
    block_comment: bool,
    triple: Option<char>,
}

impl ScanState {
    /// Remove comments from one line while keeping string contents intact.
    fn clean_line(&mut self, line: &str) -> String {
        let chars: Vec<char> = line.chars().collect();
        let mut out = String::new();
        let mut index = 0;

        while index < chars.len() {
            let current = chars[index];

            if let Some(quote) = self.triple {
                out.push(current);
                if current == quote
                    && chars.get(index + 1) == Some(&quote)
                    && chars.get(index + 2) == Some(&quote)
                {
                    out.push(quote);
                    out.push(quote);
                    index += 3;
                    self.triple = None;
                } else {
                    index += 1;
                }
                continue;
            }

            if self.block_comment {
                if current == '*' && chars.get(index + 1) == Some(&'/') {
                    self.block_comment = false;
                    index += 2;
                } else {
                    index += 1;
                }
                continue;
            }

            if current == '/' && chars.get(index + 1) == Some(&'/') {
                break;
            }
            if current == '#' {
                break;
            }
            if current == '/' && chars.get(index + 1) == Some(&'*') {
                self.block_comment = true;
                // A space keeps `min/* x */Sdk` from turning into `minSdk`.
                out.push(' ');
                index += 2;
                continue;
            }

            if current == '"' || current == '\'' {
                if chars.get(index + 1) == Some(&current)
                    && chars.get(index + 2) == Some(&current)
                {
                    out.push(current);
                    out.push(current);
                    out.push(current);
                    self.triple = Some(current);
                    index += 3;
                    continue;
                }
                out.push(current);
                index += 1;
                while index < chars.len() {
                    let inner = chars[index];
                    out.push(inner);
                    index += 1;
                    if inner == '\\' {
                        if index < chars.len() {
                            out.push(chars[index]);
                            index += 1;
                        }
                        continue;
                    }
                    if inner == current {
                        break;
                    }
                }
                continue;
            }

            out.push(current);
            index += 1;
        }

        out
    }
}

/// Parse one comment-free line as `key = value`, `key value` or a declaration.
fn parse_assignment_line(mut line: &str, number: usize) -> Option<Assignment> {
    loop {
        let trimmed = line.trim();
        let (_, first) = trimmed.char_indices().next()?;
        if !(first.is_alphabetic() || first == '_') {
            return None;
        }

        let mut end = first.len_utf8();
        for (index, character) in trimmed.char_indices().skip(1) {
            if character.is_alphanumeric() || character == '_' || character == '.' {
                end = index + character.len_utf8();
            } else {
                break;
            }
        }

        let key = &trimmed[..end];
        let rest = trimmed[end..].trim_start();

        // `val minSdk = 24` declares the same setting as `minSdk = 24`.
        if matches!(key, "val" | "var" | "def") {
            line = rest;
            continue;
        }

        if let Some(after_equals) = rest.strip_prefix('=') {
            let value = parse_value(after_equals)?;
            return Some(Assignment {
                key: key.to_string(),
                value,
                line: number,
            });
        }

        // Groovy call form. Only a literal-looking value is accepted, so
        // `defaultConfig {` and `if (x)` are not mistaken for assignments.
        let starts_literal = rest
            .chars()
            .next()
            .map(|character| {
                character == '"' || character == '\'' || character.is_ascii_digit()
            })
            .unwrap_or(false);
        if starts_literal {
            let value = parse_value(rest)?;
            return Some(Assignment {
                key: key.to_string(),
                value,
                line: number,
            });
        }

        return None;
    }
}

/// Read the value part of an assignment, unquoting string literals.
fn parse_value(rest: &str) -> Option<String> {
    let rest = rest.trim();
    let first = rest.chars().next()?;

    if first == '"' || first == '\'' {
        return Some(unquote(rest, first));
    }

    let token = rest
        .split_whitespace()
        .next()?
        .trim_end_matches(|character| matches!(character, ';' | ',' | ')'));
    if token.is_empty() {
        None
    } else {
        Some(token.to_string())
    }
}

/// Strip the surrounding quotes of a (possibly triple-quoted) string.
///
/// Escapes are kept as written: the caller wants the setting text, not a
/// second interpretation of Gradle's string escaping rules.
fn unquote(text: &str, quote: char) -> String {
    let mut triple = String::new();
    for _ in 0..3 {
        triple.push(quote);
    }

    if text.starts_with(&triple) {
        let inner = &text[triple.len()..];
        return match inner.find(&triple) {
            Some(end) => inner[..end].to_string(),
            None => inner.trim_end_matches(quote).to_string(),
        };
    }

    let inner = &text[quote.len_utf8()..];
    let mut out = String::new();
    let mut escaped = false;
    for character in inner.chars() {
        if escaped {
            out.push('\\');
            out.push(character);
            escaped = false;
        } else if character == '\\' {
            escaped = true;
        } else if character == quote {
            break;
        } else {
            out.push(character);
        }
    }
    if escaped {
        out.push('\\');
    }
    out
}

/// Byte ranges of the contents of every `android { ... }` block.
fn android_ranges(text: &str) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    // One entry per open android block: (brace depth at open, content start).
    let mut open: Vec<(usize, usize)> = Vec::new();
    let mut depth = 0usize;
    let mut last_word = String::new();
    let mut word = String::new();

    let mut block_comment = false;
    let mut line_comment = false;
    let mut quote: Option<char> = None;
    let mut triple = false;
    let mut escaped = false;

    let mut chars = text.char_indices().peekable();
    while let Some((index, current)) = chars.next() {
        if line_comment {
            if current == '\n' {
                line_comment = false;
            }
            continue;
        }
        if block_comment {
            if current == '*' && chars.peek().map(|&(_, next)| next) == Some('/') {
                chars.next();
                block_comment = false;
            }
            continue;
        }
        if let Some(quote_char) = quote {
            if triple {
                if current == quote_char {
                    let mut lookahead = chars.clone();
                    if lookahead.next().map(|(_, next)| next) == Some(quote_char)
                        && lookahead.next().map(|(_, next)| next) == Some(quote_char)
                    {
                        chars.next();
                        chars.next();
                        quote = None;
                        triple = false;
                    }
                }
            } else if escaped {
                escaped = false;
            } else if current == '\\' {
                escaped = true;
            } else if current == quote_char {
                quote = None;
            }
            continue;
        }

        if current == '/' {
            match chars.peek().map(|&(_, next)| next) {
                Some('/') => {
                    chars.next();
                    line_comment = true;
                    continue;
                }
                Some('*') => {
                    chars.next();
                    block_comment = true;
                    continue;
                }
                _ => {}
            }
        }
        if current == '#' {
            line_comment = true;
            continue;
        }
        if current == '"' || current == '\'' {
            quote = Some(current);
            escaped = false;
            let mut lookahead = chars.clone();
            triple = lookahead.next().map(|(_, next)| next) == Some(current)
                && lookahead.next().map(|(_, next)| next) == Some(current);
            if triple {
                chars.next();
                chars.next();
            }
            continue;
        }

        if current.is_alphanumeric() || current == '_' {
            word.push(current);
            continue;
        }
        if !word.is_empty() {
            last_word = std::mem::take(&mut word);
        }

        match current {
            '{' => {
                depth += 1;
                if last_word == "android" {
                    open.push((depth, index + 1));
                }
                last_word.clear();
            }
            '}' => {
                if let Some(&(opened_at, start)) = open.last() {
                    if opened_at == depth {
                        ranges.push((start, index));
                        open.pop();
                    }
                }
                depth = depth.saturating_sub(1);
            }
            _ => {}
        }
    }

    ranges
}

#[cfg(test)]
mod tests {
    use super::*;

    const KOTLIN: &str = r#"
android {
    namespace = "com.example.app"
    compileSdk = 34

    defaultConfig {
        applicationId = "com.example.app"
        minSdk = 24
        targetSdk = 34
        versionCode = 1
        versionName = "1.0"
    }
}
"#;

    const GROOVY: &str = r#"
android {
    namespace "com.example.groovy"
    compileSdk 34

    defaultConfig {
        minSdk 21
        targetSdk 34
        versionCode 2
        versionName '2.0'
    }
}
"#;

    #[test]
    fn reads_kotlin_dsl_assignments() {
        let parsed = assignments(KOTLIN);
        assert_eq!(value(&parsed, "namespace"), Some("com.example.app"));
        assert_eq!(value(&parsed, "minSdk"), Some("24"));
        assert_eq!(value(&parsed, "versionName"), Some("1.0"));
        // `android {` and `defaultConfig {` open blocks; they are not settings.
        assert!(parsed.iter().all(|item| item.key != "android"));
        assert!(parsed.iter().all(|item| item.key != "defaultConfig"));
    }

    #[test]
    fn reads_groovy_assignments() {
        let parsed = assignments(GROOVY);
        assert_eq!(value(&parsed, "namespace"), Some("com.example.groovy"));
        assert_eq!(value(&parsed, "minSdk"), Some("21"));
        assert_eq!(value(&parsed, "versionName"), Some("2.0"));
    }

    #[test]
    fn android_block_ignores_other_blocks() {
        let text = r#"
buildscript {
    ext {
        minSdk = 99
    }
}
android {
    defaultConfig {
        minSdk = 24
    }
    buildTypes {
        release {
            minifyEnabled = false
        }
    }
}
dependencies {
    implementation "androidx.core:core-ktx:1.12.0"
}
"#;
        let parsed = android_block(text);
        assert_eq!(value(&parsed, "minSdk"), Some("24"));
        assert_eq!(value(&parsed, "minifyEnabled"), Some("false"));
        assert_eq!(value(&parsed, "implementation"), None);
    }

    #[test]
    fn braces_inside_strings_and_comments_do_not_close_the_block() {
        let text = r#"
android {
    namespace = "com.example.{app}"
    defaultConfig {
        // a comment with } and {
        minSdk = 24
    }
    /* another } comment */
}
other {
    minSdk = 99
}
"#;
        let parsed = android_block(text);
        assert_eq!(value(&parsed, "namespace"), Some("com.example.{app}"));
        assert_eq!(value(&parsed, "minSdk"), Some("24"));
    }

    #[test]
    fn skips_line_and_block_comments() {
        let text = r#"
// namespace = "line comment"
# minSdk = 99
/* targetSdk = 99
   still a comment */
android {
    namespace = "com.example" // trailing comment
    minSdk = 24
}
"#;
        let all = assignments(text);
        assert_eq!(value(&all, "namespace"), Some("com.example"));
        assert_eq!(value(&all, "minSdk"), Some("24"));
        assert_eq!(value(&all, "targetSdk"), None);

        let android = android_block(text);
        assert_eq!(value(&android, "namespace"), Some("com.example"));
        assert_eq!(value(&android, "minSdk"), Some("24"));
    }

    #[test]
    fn value_returns_the_first_match() {
        let parsed = assignments("minSdk = 24\nminSdk = 30\nnamespace = \"x\"");
        assert_eq!(value(&parsed, "minSdk"), Some("24"));
        assert_eq!(value(&parsed, "namespace"), Some("x"));
        assert_eq!(value(&parsed, "targetSdk"), None);
    }

    #[test]
    fn keeps_one_based_line_numbers() {
        let parsed = assignments("// header\nminSdk = 24\n");
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].line, 2);

        let android = android_block("\n\nandroid {\n    minSdk = 24\n}\n");
        assert_eq!(value(&android, "minSdk"), Some("24"));
        assert_eq!(android[0].line, 4);
    }

    #[test]
    fn no_android_block_yields_nothing() {
        let text = "plugins {\n    id \"com.android.application\"\n}\n";
        assert!(android_block(text).is_empty());
        // The generic parser still sees assignments outside android.
        assert_eq!(value(&assignments(text), "id"), Some("com.android.application"));
    }
}
