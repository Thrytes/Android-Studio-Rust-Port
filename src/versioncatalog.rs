//! Version catalog navigation for Gradle builds.
//!
//! A build script refers to catalog entries through accessors such as
//! `libs.foo.bar`, while `gradle/libs.versions.toml` declares the alias as
//! `foo-bar`. This module parses that catalog, finds accessor references in
//! build text and resolves a reference back to its entry so an editor can jump
//! to the declaration. Lines are 1-based and every offset is a character
//! offset.

/// One `alias = value` entry from a version catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Alias exactly as written, with dashes kept (`foo-bar`).
    pub alias: String,
    /// One of `versions`, `libraries`, `plugins` or `bundles`.
    pub section: String,
    /// Raw right-hand side, including quotes or an inline table.
    pub value: String,
    /// 1-based line where the entry starts.
    pub line: usize,
}

/// Parse the version-catalog subset used by `libs.versions.toml`.
///
/// Unknown sections and malformed lines are skipped: an editor must still be
/// able to navigate a catalog that a build tool would reject.
pub fn parse(text: &str) -> Vec<Entry> {
    let lines: Vec<&str> = text.lines().collect();
    let mut entries = Vec::new();
    let mut section: Option<String> = None;
    let mut index = 0;

    while index < lines.len() {
        let line_number = index + 1;
        let content = strip_comment(lines[index]);
        let content = content.trim();

        if content.is_empty() {
            index += 1;
            continue;
        }

        if content.starts_with('[') {
            // A malformed header is ignored, but a well-formed unknown section
            // ends the current one so its keys are not attributed to a catalog
            // section by accident.
            if let Some(name) = section_name(content) {
                section = if is_catalog_section(name) {
                    Some(name.to_string())
                } else {
                    None
                };
            }
            index += 1;
            continue;
        }

        let Some(current_section) = section.as_deref() else {
            index += 1;
            continue;
        };
        let Some(equals) = find_unquoted(content, '=') else {
            index += 1;
            continue;
        };

        let alias = unquote(content[..equals].trim()).to_string();
        let mut value = content[equals + 1..].trim().to_string();
        if alias.is_empty() || value.is_empty() {
            index += 1;
            continue;
        }

        // Inline tables and arrays may wrap onto later lines. Join them so one
        // catalog entry stays one `Entry`; `line` still points at its first
        // line, which is where navigation should land.
        if matches!(value.chars().next(), Some('{') | Some('[')) {
            while value_depth(&value) > 0 && index + 1 < lines.len() {
                index += 1;
                let continuation = strip_comment(lines[index]).trim();
                if !continuation.is_empty() {
                    value.push(' ');
                    value.push_str(continuation);
                }
            }
        }

        entries.push(Entry {
            alias,
            section: current_section.to_string(),
            value,
            line: line_number,
        });
        index += 1;
    }

    entries
}

/// Turn a catalog alias into the accessor used from a build script.
pub fn accessor(alias: &str) -> String {
    format!("libs.{}", alias.replace('-', "."))
}

/// Resolve a `libs.` reference to its catalog entry.
///
/// Dotted references are tried from the longest alias down, so
/// `libs.foo.bar` prefers alias `foo-bar` over `foo`. A dashed reference is an
/// exact alias lookup.
pub fn resolve<'a>(entries: &'a [Entry], reference: &str) -> Option<&'a Entry> {
    let rest = reference.strip_prefix("libs.")?;
    if rest.is_empty() {
        return None;
    }

    if rest.contains('.') {
        let segments: Vec<&str> = rest.split('.').collect();
        for count in (1..=segments.len()).rev() {
            let alias = segments[..count].join("-");
            if let Some(entry) = entries.iter().find(|entry| entry.alias == alias) {
                return Some(entry);
            }
        }
        None
    } else {
        entries.iter().find(|entry| entry.alias == rest)
    }
}

/// `libs.` references in Gradle text, with their start character offsets.
pub fn references(text: &str) -> Vec<(usize, String)> {
    let chars: Vec<char> = text.chars().collect();
    let mut found = Vec::new();
    let mut index = 0;

    while index < chars.len() {
        if starts_with_libs(&chars, index) && reference_boundary(&chars, index) {
            let start = index;
            index += 5;
            let segment_start = index;

            while index < chars.len() && is_reference_char(chars[index]) {
                index += 1;
            }

            // A trailing dot is punctuation, not another segment.
            let mut end = index;
            while end > segment_start && chars[end - 1] == '.' {
                end -= 1;
            }

            // `libs.` alone is not a reference, and a leading dot does not
            // start a segment.
            if end > segment_start && is_identifier_char(chars[segment_start]) {
                found.push((start, chars[start..end].iter().collect()));
            }
        } else {
            index += 1;
        }
    }

    found
}

/// Resolve the reference under `offset` to `(accessor, catalog line)`.
pub fn go_to(text: &str, offset: usize, entries: &[Entry]) -> Option<(String, usize)> {
    let (_, reference) = references(text).into_iter().find(|(start, reference)| {
        let end = start + reference.chars().count();
        *start <= offset && offset <= end
    })?;
    let entry = resolve(entries, &reference)?;
    Some((accessor(&entry.alias), entry.line))
}

/// `(group, artifact)` from a library entry, if it declares a module.
///
/// Accepts a plain `"group:artifact:version"` coordinate and inline tables
/// using either `module` or `group` plus `name`.
pub fn module(entry: &Entry) -> Option<(String, String)> {
    let value = entry.value.trim();

    if value.starts_with('{') {
        let inner = value.strip_prefix('{')?.strip_suffix('}')?;
        let mut module_value = None;
        let mut group_value = None;
        let mut name_value = None;

        for field in split_top_level(inner, ',') {
            let Some(equals) = find_unquoted(field, '=') else {
                continue;
            };
            let key = unquote(field[..equals].trim());
            let raw = field[equals + 1..].trim();
            match key {
                "module" => module_value = Some(unquote(raw).to_string()),
                "group" => group_value = Some(unquote(raw).to_string()),
                "name" => name_value = Some(unquote(raw).to_string()),
                _ => {}
            }
        }

        if let Some(module) = module_value {
            return split_coordinate(&module);
        }
        return match (group_value, name_value) {
            (Some(group), Some(name)) if !group.is_empty() && !name.is_empty() => {
                Some((group, name))
            }
            _ => None,
        };
    }

    split_coordinate(unquote(value))
}

/// Split a `group:artifact[:version]` coordinate.
fn split_coordinate(value: &str) -> Option<(String, String)> {
    let mut parts = value.split(':');
    let group = parts.next()?.trim();
    let artifact = parts.next()?.trim();
    if group.is_empty() || artifact.is_empty() {
        None
    } else {
        Some((group.to_string(), artifact.to_string()))
    }
}

/// Cut a line at the first `#` outside a quoted string.
fn strip_comment(line: &str) -> &str {
    let mut quote = None;
    let mut escaped = false;

    for (offset, character) in line.char_indices() {
        if let Some(current) = quote {
            if escaped {
                escaped = false;
            } else if current == '"' && character == '\\' {
                escaped = true;
            } else if character == current {
                quote = None;
            }
            continue;
        }

        match character {
            '"' | '\'' => quote = Some(character),
            '#' => return &line[..offset],
            _ => {}
        }
    }
    line
}

/// Name inside a `[section]` header.
fn section_name(line: &str) -> Option<&str> {
    let line = line.trim();
    if !line.starts_with('[') {
        return None;
    }
    let close = line.find(']')?;
    let name = line[1..close].trim();
    if name.is_empty() || name.starts_with('[') {
        None
    } else {
        Some(name)
    }
}

/// Sections that can produce catalog entries.
fn is_catalog_section(name: &str) -> bool {
    matches!(name, "versions" | "libraries" | "plugins" | "bundles")
}

/// Find `needle` outside quoted strings.
fn find_unquoted(text: &str, needle: char) -> Option<usize> {
    let mut quote = None;
    let mut escaped = false;

    for (index, character) in text.char_indices() {
        if let Some(current) = quote {
            if escaped {
                escaped = false;
            } else if current == '"' && character == '\\' {
                escaped = true;
            } else if character == current {
                quote = None;
            }
            continue;
        }

        match character {
            '"' | '\'' => quote = Some(character),
            _ if character == needle => return Some(index),
            _ => {}
        }
    }
    None
}

/// Remove one matching pair of quotes, if present.
fn unquote(text: &str) -> &str {
    let text = text.trim();
    let mut chars = text.chars();
    let (Some(first), Some(last)) = (chars.next(), chars.next_back()) else {
        return text;
    };
    if first == last && (first == '"' || first == '\'') && text.len() >= 2 {
        &text[first.len_utf8()..text.len() - last.len_utf8()]
    } else {
        text
    }
}

/// Net `{`/`[` depth, ignoring brackets inside quoted strings.
fn value_depth(text: &str) -> i32 {
    let mut depth = 0;
    let mut quote = None;
    let mut escaped = false;

    for character in text.chars() {
        if let Some(current) = quote {
            if escaped {
                escaped = false;
            } else if current == '"' && character == '\\' {
                escaped = true;
            } else if character == current {
                quote = None;
            }
            continue;
        }

        match character {
            '"' | '\'' => quote = Some(character),
            '{' | '[' => depth += 1,
            '}' | ']' => depth -= 1,
            _ => {}
        }
    }
    depth
}

/// Split on a separator at the top level of an inline table.
fn split_top_level(text: &str, separator: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut quote = None;
    let mut escaped = false;
    let mut depth = 0;

    for (index, character) in text.char_indices() {
        if let Some(current) = quote {
            if escaped {
                escaped = false;
            } else if current == '"' && character == '\\' {
                escaped = true;
            } else if character == current {
                quote = None;
            }
            continue;
        }

        match character {
            '"' | '\'' => quote = Some(character),
            '{' | '[' | '(' => depth += 1,
            '}' | ']' | ')' => depth -= 1,
            _ if character == separator && depth == 0 => {
                parts.push(&text[start..index]);
                start = index + character.len_utf8();
            }
            _ => {}
        }
    }

    parts.push(&text[start..]);
    parts
}

/// True when the `libs.` prefix starts at `index`.
fn starts_with_libs(chars: &[char], index: usize) -> bool {
    chars[index..]
        .iter()
        .copied()
        .take(5)
        .eq("libs.".chars())
}

/// Avoid treating `libs.` inside a larger qualified name as a reference.
fn reference_boundary(chars: &[char], index: usize) -> bool {
    if index == 0 {
        return true;
    }
    let previous = chars[index - 1];
    !is_identifier_char(previous) && previous != '.'
}

/// Characters that can appear in a catalog accessor segment.
fn is_identifier_char(character: char) -> bool {
    // Catalog aliases use dashes, so a dashed accessor stays one reference.
    character.is_alphanumeric() || character == '_' || character == '-'
}

/// Characters that continue a `libs.` reference.
fn is_reference_char(character: char) -> bool {
    is_identifier_char(character) || character == '.'
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(alias: &str, section: &str, value: &str, line: usize) -> Entry {
        Entry {
            alias: alias.to_string(),
            section: section.to_string(),
            value: value.to_string(),
            line,
        }
    }

    #[test]
    fn parses_all_catalog_sections_and_comments() {
        let text = r#"
# a catalog comment
[versions]
agp = "8.1.0" # toolchain
kotlin = "1.9.22"
[libraries]
androidx-core = { module = "androidx.core:core-ktx", version.ref = "androidx-core" } # ui
foo-bar = "com.example:foo:1.0"
"quoted-alias" = "1.0"
[plugins]
android-application = { id = "com.android.application", version.ref = "agp" }
[bundles]
compose = ["androidx-core", "foo-bar"]
[metadata]
format-version = "1"
"#;

        let entries = parse(text);
        assert_eq!(entries.len(), 7);
        assert_eq!(
            entries[0],
            Entry {
                alias: "agp".into(),
                section: "versions".into(),
                value: "\"8.1.0\"".into(),
                line: 4,
            }
        );
        assert_eq!(
            entries[2].value,
            "{ module = \"androidx.core:core-ktx\", version.ref = \"androidx-core\" }"
        );
        assert_eq!(entries[4].alias, "quoted-alias");
        assert_eq!(entries[5].section, "plugins");
        assert_eq!(entries[6].section, "bundles");
        assert_eq!(entries[6].value, "[\"androidx-core\", \"foo-bar\"]");
        assert!(entries.iter().all(|entry| entry.alias != "format-version"));
    }

    #[test]
    fn comment_marker_inside_a_string_is_not_a_comment() {
        let entries = parse("[versions]\nurl = \"https://x/#fragment\" # real comment\n");
        assert_eq!(entries[0].value, "\"https://x/#fragment\"");
    }

    #[test]
    fn accessor_turns_dashes_into_dots() {
        assert_eq!(accessor("foo-bar"), "libs.foo.bar");
        assert_eq!(accessor("foo"), "libs.foo");
    }

    #[test]
    fn resolve_prefers_the_longest_alias() {
        let entries = vec![
            entry("foo", "versions", "\"1.0\"", 2),
            entry("foo-bar", "libraries", "\"a:b:1.0\"", 7),
        ];

        assert_eq!(
            resolve(&entries, "libs.foo.bar").map(|entry| entry.alias.as_str()),
            Some("foo-bar")
        );
        assert_eq!(
            resolve(&entries, "libs.foo-bar").map(|entry| entry.alias.as_str()),
            Some("foo-bar")
        );
        assert_eq!(
            resolve(&entries, "libs.foo").map(|entry| entry.alias.as_str()),
            Some("foo")
        );
        assert!(resolve(&entries, "libs.unknown").is_none());
        assert!(resolve(&entries, "foo.bar").is_none());
    }

    #[test]
    fn references_report_character_offsets() {
        // é is one character but two bytes, so this catches byte offsets.
        let text = "é libs.foo.bar, libs.baz) libs.";
        assert_eq!(
            references(text),
            vec![
                (2, "libs.foo.bar".to_string()),
                (16, "libs.baz".to_string()),
            ]
        );
        assert_eq!(
            references("libs.foo-bar"),
            vec![(0, "libs.foo-bar".to_string())]
        );
    }

    #[test]
    fn go_to_resolves_the_reference_under_the_offset() {
        let entries = parse("[libraries]\nfoo-bar = \"com.example:foo:1.0\"\n");
        let text = "dependencies {\n    implementation(libs.foo.bar)\n}";
        let offset = text[..text.find("libs.foo.bar").unwrap()]
            .chars()
            .count()
            + 5;

        assert_eq!(
            go_to(text, offset, &entries),
            Some(("libs.foo.bar".to_string(), 2))
        );
        assert_eq!(go_to(text, 0, &entries), None);

        let dashed = "implementation(libs.foo-bar)";
        let dashed_offset = dashed[..dashed.find("libs.foo-bar").unwrap()]
            .chars()
            .count();
        assert_eq!(
            go_to(dashed, dashed_offset, &entries),
            Some(("libs.foo.bar".to_string(), 2))
        );
    }

    #[test]
    fn module_reads_coordinates_and_inline_tables() {
        let string_entry = entry("foo", "libraries", "\"com.example:foo:1.2.3\"", 2);
        assert_eq!(
            module(&string_entry),
            Some(("com.example".to_string(), "foo".to_string()))
        );

        let table_entry = entry(
            "bar",
            "libraries",
            "{ module = \"com.example:bar\", version.ref = \"v\" }",
            3,
        );
        assert_eq!(
            module(&table_entry),
            Some(("com.example".to_string(), "bar".to_string()))
        );

        let group_entry = entry(
            "baz",
            "libraries",
            "{ group = \"com.example\", name = \"baz\", version = \"1.0\" }",
            4,
        );
        assert_eq!(
            module(&group_entry),
            Some(("com.example".to_string(), "baz".to_string()))
        );

        assert_eq!(module(&entry("x", "versions", "\"1.0\"", 5)), None);
    }

    #[test]
    fn multiline_inline_table_stays_one_entry() {
        let entries = parse(
            "[libraries]\nfoo = { module = \"a:b\",\n  version.ref = \"x\" }\nbar = \"c:d:1\"\n",
        );
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].line, 2);
        assert_eq!(
            entries[0].value,
            "{ module = \"a:b\", version.ref = \"x\" }"
        );
        assert_eq!(entries[1].line, 4);
    }
}
