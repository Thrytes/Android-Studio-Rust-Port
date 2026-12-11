//! Minimal TOML reader for Gradle version catalogs.
//!
//! `gradle/libs.versions.toml` only uses section headers, key/value pairs,
//! quoted strings, arrays and comments. A full TOML crate would be a large
//! dependency for that, so this module parses the small subset a catalog needs
//! and skips lines it does not understand. Entries keep their section and
//! starting line so an editor can map a value back to the file.

/// One parsed `key = value` pair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Key exactly as written; dotted keys such as `foo.bar` stay one key.
    pub key: String,
    /// Value text: unquoted and unescaped for strings, raw for arrays.
    pub value: String,
    /// Section header the entry appeared under; empty before the first header.
    pub section: String,
    /// 1-based line where the entry starts.
    pub line: usize,
}

/// Parsed document, entries in file order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Document {
    pub entries: Vec<Entry>,
}

/// Parse the TOML subset used by version catalogs.
///
/// Malformed lines are skipped instead of aborting: an editor must still be
/// able to show and navigate a file that a build tool would reject.
pub fn parse(text: &str) -> Document {
    let lines: Vec<&str> = text.lines().collect();
    let mut entries = Vec::new();
    let mut current_section = String::new();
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
            // A malformed header is ignored but does not reset the section:
            // following keys still belong to the last good header.
            if let Some(name) = section_name(content) {
                current_section = name;
            }
            index += 1;
            continue;
        }

        let Some(equals) = content.find('=') else {
            index += 1;
            continue;
        };
        let key = content[..equals].trim();
        if key.is_empty() {
            index += 1;
            continue;
        }

        let mut raw_value = content[equals + 1..].trim().to_string();

        // Arrays may span lines. Join until the brackets balance so the array
        // stays one entry; the raw text is kept because callers display or
        // re-edit it rather than needing the elements.
        if raw_value.starts_with('[') {
            while bracket_depth(&raw_value) > 0 && index + 1 < lines.len() {
                index += 1;
                let continuation = strip_comment(lines[index]);
                let continuation = continuation.trim();
                if !continuation.is_empty() {
                    raw_value.push(' ');
                    raw_value.push_str(continuation);
                }
            }
        }

        if let Some(value) = parse_value(&raw_value) {
            entries.push(Entry {
                key: key.to_string(),
                value,
                section: current_section.clone(),
                line: line_number,
            });
        }
        index += 1;
    }

    Document { entries }
}

/// Look up a value by `section.key` or by bare key.
///
/// A bare key returns the first match in file order, which is what a catalog
/// lookup wants when the same alias also appears in another section.
pub fn get<'a>(doc: &'a Document, key: &str) -> Option<&'a str> {
    if let Some((section_name, entry_key)) = key.split_once('.') {
        // A real section wins over a dotted key at the root, so
        // `versions.agp` cannot be shadowed by a key literally named that.
        if let Some(entry) = doc
            .entries
            .iter()
            .find(|entry| entry.section == section_name && entry.key == entry_key)
        {
            return Some(entry.value.as_str());
        }
    }
    // Dotted keys are stored whole, so fall back to an exact key match.
    doc.entries
        .iter()
        .find(|entry| entry.key == key)
        .map(|entry| entry.value.as_str())
}

/// All entries under `[name]`, in file order.
pub fn section<'a>(doc: &'a Document, name: &str) -> Vec<&'a Entry> {
    doc.entries
        .iter()
        .filter(|entry| entry.section == name)
        .collect()
}

/// `(alias, version)` pairs from `[versions]`.
pub fn versions(doc: &Document) -> Vec<(String, String)> {
    section(doc, "versions")
        .into_iter()
        .map(|entry| (entry.key.clone(), entry.value.clone()))
        .collect()
}

/// Cut a line at the first `#` that is not inside a double-quoted string.
fn strip_comment(line: &str) -> &str {
    let mut in_quote = false;
    let mut escaped = false;

    for (offset, character) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match character {
            '\\' if in_quote => escaped = true,
            '"' => in_quote = !in_quote,
            '#' if !in_quote => return &line[..offset],
            _ => {}
        }
    }
    line
}

/// Name inside `[section]` or `[[section]]`, without the brackets.
fn section_name(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if !trimmed.starts_with('[') || !trimmed.ends_with(']') {
        return None;
    }

    // Array-of-tables headers are not used by catalogs, but stripping both
    // bracket pairs keeps the name sensible if one appears.
    let inner = if trimmed.starts_with("[[") && trimmed.ends_with("]]") {
        &trimmed[2..trimmed.len() - 2]
    } else {
        &trimmed[1..trimmed.len() - 1]
    };
    let name = inner.trim();
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

/// Net `[` minus `]` count, ignoring brackets inside quoted strings.
fn bracket_depth(text: &str) -> i32 {
    let mut depth = 0;
    let mut in_quote = false;
    let mut escaped = false;

    for character in text.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        match character {
            '\\' if in_quote => escaped = true,
            '"' => in_quote = !in_quote,
            '[' if !in_quote => depth += 1,
            ']' if !in_quote => depth -= 1,
            _ => {}
        }
    }
    depth
}

/// Turn raw value text into the stored value, or `None` for malformed input.
fn parse_value(raw: &str) -> Option<String> {
    let value = raw.trim();
    if value.is_empty() {
        return None;
    }
    if value.starts_with('"') {
        return parse_quoted(value);
    }
    Some(value.to_string())
}

/// Decode a double-quoted string, unescaping only `\"` and `\\`.
fn parse_quoted(value: &str) -> Option<String> {
    let mut out = String::new();
    let mut escaped = false;
    let mut closing = None;

    // Skip the opening quote; the rest is content until an unescaped quote.
    for (offset, character) in value.char_indices().skip(1) {
        if escaped {
            match character {
                '"' | '\\' => out.push(character),
                // Other escapes are left as written so the user can still
                // see and fix them; this reader is not a TOML validator.
                other => {
                    out.push('\\');
                    out.push(other);
                }
            }
            escaped = false;
            continue;
        }
        match character {
            '\\' => escaped = true,
            '"' => {
                closing = Some(offset);
                break;
            }
            other => out.push(other),
        }
    }

    let closing = closing?;
    // Text after the closing quote means this was not a plain string.
    if value[closing + 1..].trim().is_empty() {
        Some(out)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sections_and_lines_are_tracked() {
        let doc = parse("# header\n[versions] # deps\na = \"1\"\n\n[libraries]\nb = \"2\"\n");
        assert_eq!(doc.entries.len(), 2);
        assert_eq!(doc.entries[0].section, "versions");
        assert_eq!(doc.entries[0].line, 3);
        assert_eq!(doc.entries[1].section, "libraries");
        assert_eq!(doc.entries[1].line, 6);
    }

    #[test]
    fn comments_outside_quotes_are_ignored() {
        let doc = parse("# top\nkey = \"a # b\" # trailing\nbare = 1 # gone\n");
        assert_eq!(get(&doc, "key"), Some("a # b"));
        assert_eq!(get(&doc, "bare"), Some("1"));
    }

    #[test]
    fn quoted_values_are_unescaped() {
        let doc = parse("a = \"one\\\"two\\\\three\"\nb = \"line\\nbreak\"\n");
        assert_eq!(get(&doc, "a"), Some("one\"two\\three"));
        assert_eq!(
            get(&doc, "b"),
            Some("line\\nbreak"),
            "unknown escapes stay literal"
        );
    }

    #[test]
    fn empty_quoted_value_is_kept() {
        let doc = parse("a = \"\"\nb =\n");
        assert_eq!(doc.entries.len(), 1);
        assert_eq!(get(&doc, "a"), Some(""));
    }

    #[test]
    fn bare_values_are_kept_raw() {
        let doc = parse(
            "minSdk = 24\nenabled = true\ntable = { module = \"x:y\", version.ref = \"v\" }\n",
        );
        assert_eq!(get(&doc, "minSdk"), Some("24"));
        assert_eq!(get(&doc, "enabled"), Some("true"));
        assert_eq!(
            get(&doc, "table"),
            Some("{ module = \"x:y\", version.ref = \"v\" }")
        );
    }

    #[test]
    fn single_line_arrays_are_raw_text() {
        let doc = parse("list = [\"a\", \"b\"] # trailing\n");
        assert_eq!(get(&doc, "list"), Some("[\"a\", \"b\"]"));
    }

    #[test]
    fn multi_line_arrays_are_joined() {
        let text = "androidx = [\n  \"a\",\n  \"b\", # note\n]\nnext = 1\n";
        let doc = parse(text);
        assert_eq!(get(&doc, "androidx"), Some("[ \"a\", \"b\", ]"));
        assert_eq!(get(&doc, "next"), Some("1"));
        assert_eq!(doc.entries[0].line, 1);
    }

    #[test]
    fn brackets_inside_strings_do_not_end_an_array() {
        let doc = parse("list = [\n  \"a]b\",\n]\nnext = 1\n");
        assert_eq!(get(&doc, "list"), Some("[ \"a]b\", ]"));
        assert_eq!(get(&doc, "next"), Some("1"));
    }

    #[test]
    fn dotted_keys_stay_one_key() {
        let doc = parse("[versions]\nfoo.bar = 1\n");
        assert_eq!(get(&doc, "foo.bar"), Some("1"));
        assert_eq!(get(&doc, "versions.foo.bar"), Some("1"));
    }

    #[test]
    fn get_finds_section_key_or_first_bare_match() {
        let doc = parse("[versions]\nagp = \"8\"\n[libraries]\nagp = \"other\"\n");
        assert_eq!(get(&doc, "versions.agp"), Some("8"));
        assert_eq!(get(&doc, "libraries.agp"), Some("other"));
        assert_eq!(get(&doc, "agp"), Some("8"), "bare key uses the first match");
        assert_eq!(get(&doc, "missing"), None);
    }

    #[test]
    fn section_returns_entries_in_order() {
        let doc = parse("[libraries]\na = 1\nb = 2\n[plugins]\nc = 3\n");
        let libraries = section(&doc, "libraries");
        assert_eq!(libraries.len(), 2);
        assert_eq!(libraries[0].key, "a");
        assert_eq!(libraries[1].key, "b");

        let plugins = section(&doc, "plugins");
        assert_eq!(plugins.len(), 1);
        assert_eq!(plugins[0].key, "c");
        assert!(section(&doc, "missing").is_empty());
    }

    #[test]
    fn versions_lists_the_versions_section() {
        let doc = parse(
            "[versions]\nagp = \"8.7.0\"\nkotlin = \"2.0.21\"\n[libraries]\nagp = \"other\"\n",
        );
        assert_eq!(
            versions(&doc),
            vec![
                ("agp".to_string(), "8.7.0".to_string()),
                ("kotlin".to_string(), "2.0.21".to_string()),
            ]
        );
    }

    #[test]
    fn malformed_lines_are_skipped() {
        let text = "not an assignment\n= 5\nkey =\nbroken = \"unterminated\n[a section\nfine = 1\n";
        let doc = parse(text);
        assert_eq!(doc.entries.len(), 1);
        assert_eq!(get(&doc, "fine"), Some("1"));
    }
}
