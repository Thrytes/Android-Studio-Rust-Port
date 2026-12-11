//! Composite build import: find `includeBuild` entries in settings text.
//!
//! A composite build is declared only in `settings.gradle(.kts)`, and an
//! included build's Gradle name is not always its directory name: a block may
//! set `name = "..."`, and paths may be relative, absolute or Windows style.
//! Resolving a module path such as `:shared:core` back to the `shared` build
//! needs that path/name mapping, so scanning and joining live here, testable
//! without running Gradle.

/// One `includeBuild` declaration and the 1-based line it starts on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncludedBuild {
    /// Path as written, with separators normalized to `/`.
    pub path: String,
    /// Explicit block `name`, or the last path segment.
    pub name: String,
    pub line: usize,
}

/// Collect every literal `includeBuild("...")` in settings text.
///
/// Calls whose argument is a variable or an expression are skipped: their
/// value is only known while Gradle configures the build. Comments are
/// stripped first, so a commented-out include never becomes a build, and line
/// numbers still address the original text because newlines are preserved.
pub fn parse_settings(text: &str) -> Vec<IncludedBuild> {
    let cleaned = strip_comments(text);
    let mut builds = Vec::new();
    let mut index = 0;
    while let Some(found) = cleaned[index..].find("includeBuild") {
        let start = index + found;
        index = start + "includeBuild".len();
        // `myincludeBuild` is a different identifier, not the Gradle call.
        if cleaned[..start].chars().next_back().map_or(false, is_ident) {
            continue;
        }
        let Some((path, after)) = parse_call(&cleaned, index) else {
            continue;
        };
        let name = block_name(&cleaned, after).unwrap_or_else(|| last_segment(&path));
        builds.push(IncludedBuild {
            path,
            name,
            line: cleaned[..start].matches('\n').count() + 1,
        });
        index = after;
    }
    builds
}

/// Join an included path to its settings directory and resolve `.`/`..`.
///
/// Both separators are accepted because settings written on Windows keep
/// backslashes. An absolute include is not joined at all - it already names a
/// directory outside the project. The result uses `/` and, except for a
/// filesystem root, has no trailing slash.
pub fn normalize_path(base: &str, included: &str) -> String {
    let included = slash(included);
    let joined = if has_root(&included) {
        included
    } else {
        format!("{}/{}", slash(base), included)
    };

    let absolute = joined.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for part in joined.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                let last = parts.last().copied();
                let at_root = last.map_or(absolute, |part| part.ends_with(':'));
                if at_root {
                    // `..` cannot climb above a drive or the filesystem root.
                    continue;
                }
                if last == Some("..") {
                    // Keep unresolved parents instead of cancelling two out.
                    parts.push("..");
                } else if last.is_some() {
                    parts.pop();
                } else {
                    parts.push("..");
                }
            }
            other => parts.push(other),
        }
    }

    let body = parts.join("/");
    if absolute {
        format!("/{body}")
    } else if body.is_empty() {
        // An empty join means the current directory, never an empty path.
        ".".to_string()
    } else {
        body
    }
}

/// Included build that owns the first segment of a Gradle module path.
///
/// `:shared:core` is a module of the `shared` composite build, so only the
/// first segment is compared; `:app` is not included and yields `None`.
pub fn resolve_module<'a>(
    builds: &'a [IncludedBuild],
    module: &str,
) -> Option<&'a IncludedBuild> {
    let first = module.split(':').find(|segment| !segment.is_empty())?;
    builds.iter().find(|build| build.name == first)
}

/// One `name  <-  path` line per included build.
///
/// The arrow reads as "is imported from", matching how the import dialog
/// presents composite builds; an empty list formats as an empty string.
pub fn import_summary(builds: &[IncludedBuild]) -> String {
    builds
        .iter()
        .map(|build| format!("{}  <-  {}", build.name, build.path))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Identifier character, used for word boundaries around Gradle keywords.
fn is_ident(current: char) -> bool {
    current.is_alphanumeric() || current == '_'
}

/// Forward slashes only; Gradle accepts both separators on Windows.
fn slash(path: &str) -> String {
    path.replace('\\', "/")
}

/// True for `/x` and `C:/x`, the forms that must not be joined under a base.
fn has_root(path: &str) -> bool {
    path.starts_with('/')
        || matches!(path.as_bytes(), [drive, b':', ..] if drive.is_ascii_alphabetic())
}

/// Remove `//` and `/* ... */` comments, preserving strings and newlines.
///
/// Newlines are copied through even inside block comments so every offset in
/// the result still maps to the same line in the original settings text.
fn strip_comments(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    let mut quote: Option<char> = None;
    let mut block = false;

    while index < chars.len() {
        let current = chars[index];
        let next = chars.get(index + 1).copied();

        if let Some(delimiter) = quote {
            out.push(current);
            if current == '\\' {
                // An escaped quote does not end the string.
                if let Some(escaped) = next {
                    out.push(escaped);
                    index += 2;
                    continue;
                }
            } else if current == delimiter {
                quote = None;
            }
            index += 1;
            continue;
        }

        if block {
            if current == '*' && next == Some('/') {
                out.push_str("  ");
                block = false;
                index += 2;
            } else {
                // Keep the line structure of a multi-line comment.
                out.push(if current == '\n' { '\n' } else { ' ' });
                index += 1;
            }
            continue;
        }

        if current == '"' || current == '\'' {
            quote = Some(current);
            out.push(current);
        } else if current == '/' && next == Some('/') {
            while index < chars.len() && chars[index] != '\n' {
                out.push(' ');
                index += 1;
            }
            continue;
        } else if current == '/' && next == Some('*') {
            out.push_str("  ");
            block = true;
            index += 2;
            continue;
        } else {
            out.push(current);
        }
        index += 1;
    }
    out
}

/// Parse `("path")` after the `includeBuild` keyword.
///
/// Returns the normalized path and the byte index after the closing `)`.
/// Anything that is not a plain string literal - a variable, a `file(...)`
/// expression - is rejected because its value is unknown statically.
fn parse_call(text: &str, start: usize) -> Option<(String, usize)> {
    let mut index = skip_whitespace(text, start);
    if !text[index..].starts_with('(') {
        return None;
    }
    index = skip_whitespace(text, index + 1);
    let (path, after) = read_string(text, index)?;
    index = skip_whitespace(text, after);
    if !text[index..].starts_with(')') {
        return None;
    }
    Some((slash(&path), index + 1))
}

/// Read a quoted string starting at `start`.
///
/// Returns the unescaped value and the byte index after the closing quote.
/// Backslashes stay meaningful for paths: `\\` becomes one separator and an
/// unknown escape such as `\s` keeps both characters, so a Windows path
/// survives either spelling.
fn read_string(text: &str, start: usize) -> Option<(String, usize)> {
    let quote = text[start..].chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let mut value = String::new();
    let mut chars = text[start + 1..].char_indices();
    while let Some((offset, current)) = chars.next() {
        if current == '\\' {
            match chars.next() {
                Some((_, '\\')) => value.push('\\'),
                Some((_, escaped @ ('"' | '\''))) => value.push(escaped),
                Some((_, other)) => {
                    value.push('\\');
                    value.push(other);
                }
                None => value.push('\\'),
            }
            continue;
        }
        if current == quote {
            let end = start + 1 + offset + current.len_utf8();
            return Some((value, end));
        }
        value.push(current);
    }
    None
}

/// Final directory name of a path, used as the default build name.
fn last_segment(path: &str) -> String {
    path.split('/')
        .filter(|segment| !segment.is_empty() && *segment != ".")
        .next_back()
        .unwrap_or(path)
        .to_string()
}

/// Explicit `name = "..."` from the block that follows an include, if any.
///
/// The block is matched by braces, not by lines, because Gradle settings are
/// usually spread over several lines and may nest other blocks.
fn block_name(text: &str, start: usize) -> Option<String> {
    let open = skip_whitespace(text, start);
    if !text[open..].starts_with('{') {
        return None;
    }
    let close = matching_brace(text, open)?;
    find_name_assignment(&text[open + 1..close])
}

/// Byte index of the `}` closing the `{` at `open`, skipping string contents.
fn matching_brace(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0;
    let mut index = open;
    while index < text.len() {
        let current = text[index..].chars().next()?;
        if current == '"' || current == '\'' {
            let (_, after) = read_string(text, index)?;
            index = after;
            continue;
        }
        match current {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
        index += current.len_utf8();
    }
    None
}

/// First `name "..."` / `name = "..."` setting in a block body.
fn find_name_assignment(block: &str) -> Option<String> {
    let mut index = 0;
    while index < block.len() {
        let current = block[index..].chars().next()?;
        if current == '"' || current == '\'' {
            // The word `name` inside a string is data, not a setting.
            let Some((_, after)) = read_string(block, index) else {
                break;
            };
            index = after;
            continue;
        }
        if block[index..].starts_with("name") && is_name_boundary(block, index) {
            let mut cursor = skip_whitespace(block, index + "name".len());
            if block[cursor..].starts_with('=') {
                cursor = skip_whitespace(block, cursor + 1);
            }
            if let Some((value, _)) = read_string(block, cursor) {
                return Some(value);
            }
        }
        index += current.len_utf8();
    }
    None
}

/// `name` as a standalone setting key, not `namespace` or `project.name`.
fn is_name_boundary(text: &str, start: usize) -> bool {
    let before = text[..start].chars().next_back();
    let after = text[start + "name".len()..].chars().next();
    let starts_setting = before.map_or(true, |c| c.is_whitespace() || c == '{' || c == ';');
    starts_setting && !after.map_or(false, is_ident)
}

/// Byte index of the first non-whitespace character at or after `start`.
fn skip_whitespace(text: &str, mut start: usize) -> usize {
    while let Some(current) = text[start..].chars().next() {
        if !current.is_whitespace() {
            break;
        }
        start += current.len_utf8();
    }
    start
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_two_include_build_lines() {
        let text = "includeBuild(\"../shared\")\nincludeBuild(\"tools/plugin\")\n";
        let builds = parse_settings(text);
        assert_eq!(builds.len(), 2);
        assert_eq!(builds[0].path, "../shared");
        assert_eq!(builds[0].name, "shared");
        assert_eq!(builds[0].line, 1);
        assert_eq!(builds[1].path, "tools/plugin");
        assert_eq!(builds[1].name, "plugin");
        assert_eq!(builds[1].line, 2);
    }

    #[test]
    fn block_name_overrides_last_segment() {
        let text = "includeBuild(\"shared\") {\n    name = \"shared-lib\"\n}\n";
        let builds = parse_settings(text);
        assert_eq!(builds.len(), 1);
        assert_eq!(builds[0].path, "shared");
        assert_eq!(builds[0].name, "shared-lib");
        assert_eq!(builds[0].line, 1);
    }

    #[test]
    fn variable_argument_is_skipped() {
        let text = "includeBuild(extraBuild)\nincludeBuild(\"real\")\n";
        let builds = parse_settings(text);
        assert_eq!(builds.len(), 1);
        assert_eq!(builds[0].path, "real");
        assert_eq!(builds[0].line, 2);
    }

    #[test]
    fn normalize_resolves_dot_and_dot_dot() {
        assert_eq!(normalize_path("app", "../shared"), "shared");
        assert_eq!(normalize_path("app/sub", "./../../lib/./core/"), "lib/core");
        assert_eq!(normalize_path("app", "lib"), "app/lib");
        assert_eq!(normalize_path("app", "/opt/shared"), "/opt/shared");
    }

    #[test]
    fn resolve_module_maps_first_segment() {
        let builds = parse_settings("includeBuild(\"shared\")\nincludeBuild(\"feature\")\n");
        assert_eq!(resolve_module(&builds, ":shared:core").unwrap().name, "shared");
        assert_eq!(resolve_module(&builds, ":feature").unwrap().name, "feature");
    }

    #[test]
    fn resolve_module_without_match_returns_none() {
        let builds = parse_settings("includeBuild(\"shared\")\n");
        assert!(resolve_module(&builds, ":app").is_none());
        assert!(resolve_module(&builds, ":").is_none());
    }

    #[test]
    fn summary_uses_name_arrow_path() {
        let builds = vec![
            IncludedBuild {
                path: "../shared".to_string(),
                name: "shared".to_string(),
                line: 1,
            },
            IncludedBuild {
                path: "lib".to_string(),
                name: "lib-lib".to_string(),
                line: 2,
            },
        ];
        assert_eq!(
            import_summary(&builds),
            "shared  <-  ../shared\nlib-lib  <-  lib"
        );
        assert_eq!(import_summary(&[]), "");
    }

    #[test]
    fn comments_are_ignored() {
        let text = concat!(
            "// includeBuild(\"commented\")\n",
            "/* includeBuild(\"blocked\")\n",
            "   includeBuild(\"still-blocked\") */\n",
            "includeBuild(\"kept\") // trailing\n",
        );
        let builds = parse_settings(text);
        assert_eq!(builds.len(), 1);
        assert_eq!(builds[0].path, "kept");
        assert_eq!(builds[0].line, 4);
    }

    #[test]
    fn windows_backslashes_become_forward_slashes() {
        let text = "includeBuild(\"..\\\\shared\")\r\nincludeBuild('tools\\plugin')\r\n";
        let builds = parse_settings(text);
        assert_eq!(builds.len(), 2);
        assert_eq!(builds[0].path, "../shared");
        assert_eq!(builds[0].name, "shared");
        assert_eq!(builds[1].path, "tools/plugin");
        assert_eq!(builds[1].name, "plugin");
        assert_eq!(builds[1].line, 2);
    }
}
