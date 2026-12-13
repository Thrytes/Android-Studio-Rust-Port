//! Create build types in an Android Gradle build script (parity item RS-511).
//!
//! A build type is a top-level entry of the `buildTypes { }` block. Adding one
//! by hand means finding the block's closing brace, checking that the name is
//! free, and deriving the new type from an existing one - all easy to get wrong
//! once the script has nested blocks. This module does it with a brace-aware
//! scanner, then names the Gradle assemble task and variant list the new type
//! produces.
//!
//! Everything is std-only and self-contained so the module can be compiled and
//! tested on its own (`rustc --test src/buildtype.rs`).

/// Capitalize the first character, keeping the rest unchanged.
fn capitalize(name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => first.to_uppercase().chain(chars).collect(),
    }
}

/// Identifier bytes understood by the Gradle DSL scanner.
fn is_ident_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Skip a `//` comment, stopping at the newline that ends it.
fn skip_line_comment(bytes: &[u8], start: usize) -> usize {
    let mut index = start + 2;
    while index < bytes.len() && bytes[index] != b'\n' {
        index += 1;
    }
    index
}

/// Skip a `/* ... */` comment, including newlines inside it.
fn skip_block_comment(bytes: &[u8], start: usize) -> usize {
    let mut index = start + 2;
    while index + 1 < bytes.len() {
        if bytes[index] == b'*' && bytes[index + 1] == b'/' {
            return index + 2;
        }
        index += 1;
    }
    bytes.len()
}

/// Skip a quoted string, honouring backslash escapes and triple quotes.
///
/// Triple quotes are Kotlin/Groovy raw strings: they span lines and contain
/// unescaped quotes, so braces inside them must not count as block braces.
fn skip_quoted(bytes: &[u8], start: usize) -> usize {
    let quote = bytes[start];
    let triple = bytes.get(start + 1) == Some(&quote) && bytes.get(start + 2) == Some(&quote);
    if triple {
        let mut index = start + 3;
        while index + 2 < bytes.len() {
            if bytes[index] == quote && bytes[index + 1] == quote && bytes[index + 2] == quote {
                return index + 3;
            }
            index += 1;
        }
        return bytes.len();
    }

    let mut index = start + 1;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index += 2,
            byte if byte == quote => return index + 1,
            _ => index += 1,
        }
    }
    bytes.len()
}

/// Byte range inside the first `name { ... }` block.
///
/// Returns `(open + 1, close)` so callers get the block contents without the
/// braces. Strings and comments are skipped, so a `buildTypes` mention in a
/// comment or a `{` inside a string cannot select or close the wrong block.
fn block_range(text: &str, name: &str) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    let first = *name.as_bytes().first()?;
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'/' if bytes.get(index + 1) == Some(&b'/') => index = skip_line_comment(bytes, index),
            b'/' if bytes.get(index + 1) == Some(&b'*') => index = skip_block_comment(bytes, index),
            b'"' | b'\'' => index = skip_quoted(bytes, index),
            byte if byte == first && text[index..].starts_with(name) => {
                let before_ok = index == 0 || !is_ident_char(bytes[index - 1]);
                let after = index + name.len();
                let after_ok = after >= bytes.len() || !is_ident_char(bytes[after]);
                if before_ok && after_ok {
                    let mut cursor = after;
                    while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                        cursor += 1;
                    }
                    if bytes.get(cursor) == Some(&b'{') {
                        return matching_brace(bytes, cursor);
                    }
                }
                index += name.len();
            }
            _ => index += 1,
        }
    }
    None
}

/// Contents of the brace pair starting at `open`, as `(open + 1, close)`.
fn matching_brace(bytes: &[u8], open: usize) -> Option<(usize, usize)> {
    let mut depth = 0usize;
    let mut index = open;
    while index < bytes.len() {
        match bytes[index] {
            b'/' if bytes.get(index + 1) == Some(&b'/') => index = skip_line_comment(bytes, index),
            b'/' if bytes.get(index + 1) == Some(&b'*') => index = skip_block_comment(bytes, index),
            b'"' | b'\'' => index = skip_quoted(bytes, index),
            b'{' => {
                depth += 1;
                index += 1;
            }
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some((open + 1, index));
                }
                index += 1;
            }
            _ => index += 1,
        }
    }
    None
}

/// Quoted first argument of a call starting at `start`, e.g. `("staging")`.
fn call_argument(text: &str, start: usize) -> Option<String> {
    let bytes = text.as_bytes();
    let mut index = start;
    while index < bytes.len() && bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    if bytes.get(index) != Some(&b'(') {
        return None;
    }
    index += 1;
    while index < bytes.len() && bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    let quote = *bytes.get(index)?;
    if quote != b'"' && quote != b'\'' {
        return None;
    }
    index += 1;
    let start_name = index;
    while index < bytes.len() && bytes[index] != quote {
        index += 1;
    }
    if index >= bytes.len() {
        return None;
    }
    Some(text[start_name..index].to_string())
}

/// Build type names declared at the top level of a `buildTypes` block.
///
/// Both `staging { }` and `create("staging") { }` count. Deeper identifiers are
/// properties of an entry, not entries themselves, so depth is tracked.
fn block_entries(text: &str) -> Vec<String> {
    let Some((start, end)) = block_range(text, "buildTypes") else {
        return Vec::new();
    };
    let block = &text[start..end];
    let bytes = block.as_bytes();
    let mut entries = Vec::new();
    let mut depth = 0usize;
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'/' if bytes.get(index + 1) == Some(&b'/') => index = skip_line_comment(bytes, index),
            b'/' if bytes.get(index + 1) == Some(&b'*') => index = skip_block_comment(bytes, index),
            b'"' | b'\'' => index = skip_quoted(bytes, index),
            b'{' => {
                depth += 1;
                index += 1;
            }
            b'}' => {
                depth = depth.saturating_sub(1);
                index += 1;
            }
            byte if depth == 0 && (byte.is_ascii_alphabetic() || byte == b'_') => {
                let start = index;
                while index < bytes.len() && is_ident_char(bytes[index]) {
                    index += 1;
                }
                let word = &block[start..index];
                if word == "create" {
                    if let Some(name) = call_argument(block, index) {
                        entries.push(name);
                    }
                } else {
                    // A top-level `name {` opens a build type entry.
                    let mut cursor = index;
                    while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                        cursor += 1;
                    }
                    if bytes.get(cursor) == Some(&b'{') {
                        entries.push(word.to_string());
                    }
                }
            }
            _ => index += 1,
        }
    }
    entries
}

/// Every `create("...")` argument in `text`, ignoring comments.
fn create_names(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut names = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'/' if bytes.get(index + 1) == Some(&b'/') => index = skip_line_comment(bytes, index),
            b'/' if bytes.get(index + 1) == Some(&b'*') => index = skip_block_comment(bytes, index),
            b'"' | b'\'' => index = skip_quoted(bytes, index),
            byte if byte.is_ascii_alphabetic() || byte == b'_' => {
                let start = index;
                while index < bytes.len() && is_ident_char(bytes[index]) {
                    index += 1;
                }
                if &text[start..index] == "create" {
                    if let Some(name) = call_argument(text, index) {
                        names.push(name);
                    }
                }
            }
            _ => index += 1,
        }
    }
    names
}

/// Leading whitespace of the line containing `offset`.
fn line_indent_at(text: &str, offset: usize) -> &str {
    let start = text[..offset].rfind('\n').map_or(0, |index| index + 1);
    let line = &text[start..offset];
    &line[..line.len() - line.trim_start().len()]
}

/// Indentation for a new entry inside the block at `open..close`.
///
/// An existing entry wins so tabs or a non-default indent width survive; an
/// empty block falls back to one level deeper than its closing brace.
fn entry_indent(text: &str, open: usize, close: usize) -> String {
    let closing = line_indent_at(text, close);
    let close_line_start = text[..close].rfind('\n').map_or(0, |index| index + 1);
    let closing_alone = text[close_line_start..close].trim().is_empty();
    if closing_alone {
        for line in text[open..close].lines() {
            if line.trim().is_empty() {
                continue;
            }
            let indent = &line[..line.len() - line.trim_start().len()];
            if indent.len() > closing.len() && indent.starts_with(closing) {
                return indent.to_string();
            }
            break;
        }
    }
    format!("{closing}    ")
}

/// Insert whole `entry` lines just above the closing brace at `close`.
fn insert_before_close(text: &str, close: usize, entry: &str, newline: &str) -> String {
    let line_start = text[..close].rfind('\n').map_or(0, |index| index + 1);
    if text[line_start..close].trim().is_empty() {
        // The closing brace owns its line, so the entry goes above that line.
        format!("{}{}{}", &text[..line_start], entry, &text[line_start..])
    } else {
        // Inline closing brace: break the line so the new block stays readable.
        format!(
            "{}{}{}{}",
            text[..close].trim_end(),
            newline,
            entry,
            &text[close..]
        )
    }
}

/// True when `name` is already a build type.
///
/// A `name {` entry counts only inside `buildTypes`; `create("name")` counts
/// anywhere because it is an explicit declaration of the type.
pub fn exists(text: &str, name: &str) -> bool {
    block_entries(text).iter().any(|entry| entry == name)
        || create_names(text).iter().any(|declared| declared == name)
}

/// Add `name`, derived from `from`, to the `buildTypes` block.
///
/// Returns the rewritten script, or `None` when there is no `buildTypes`
/// block, the base type is not declared, or `name` already exists.
pub fn create(text: &str, name: &str, from: &str) -> Option<String> {
    let (start, close) = block_range(text, "buildTypes")?;
    if exists(text, name) || !exists(text, from) {
        return None;
    }

    // Keep the file's line-ending style so a Windows checkout does not turn
    // into a mixed-ending diff after one edit.
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let indent = entry_indent(text, start, close);
    let entry = format!(
        "{indent}create(\"{name}\") {{{newline}{indent}    initWith(getByName(\"{from}\")){newline}{indent}}}{newline}"
    );
    Some(insert_before_close(text, close, &entry, newline))
}

/// Gradle task path that assembles `variant` for `module`, e.g.
/// `:app:assembleStaging`.
pub fn task(module: &str, variant: &str) -> String {
    // Gradle paths are colon-separated and always start with exactly one colon.
    let module = module.trim().trim_matches(':');
    let variant = capitalize(variant.trim());
    if module.is_empty() {
        format!(":assemble{variant}")
    } else {
        format!(":{module}:assemble{variant}")
    }
}

/// Variant names for every flavor/build type pair, sorted.
///
/// Android concatenates the flavor as written with the capitalized build type,
/// which is why `demo` + `debug` becomes `demoDebug`.
pub fn variants(flavors: &[String], build_types: &[String]) -> Vec<String> {
    let mut result = Vec::with_capacity(flavors.len() * build_types.len());
    for flavor in flavors {
        for build_type in build_types {
            result.push(format!("{flavor}{}", capitalize(build_type)));
        }
    }
    result.sort();
    result
}

/// One-line header such as `2 build type(s): debug, release`.
pub fn summary(text: &str) -> String {
    let mut names = block_entries(text);
    names.sort();
    names.dedup();
    if names.is_empty() {
        return "0 build type(s):".to_string();
    }
    format!("{} build type(s): {}", names.len(), names.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUILD_SCRIPT: &str = concat!(
        "android {\n",
        "    buildTypes {\n",
        "        debug {\n",
        "            isMinifyEnabled = false\n",
        "        }\n",
        "        release {\n",
        "            isMinifyEnabled = false\n",
        "        }\n",
        "    }\n",
        "}\n",
    );

    #[test]
    fn exists_reads_build_type_entries() {
        assert!(exists(BUILD_SCRIPT, "debug"));
        assert!(exists(BUILD_SCRIPT, "release"));
        assert!(!exists(BUILD_SCRIPT, "staging"));

        // A block with the same name outside buildTypes is not a build type.
        let signing = "android {\n    signingConfigs {\n        staging {\n        }\n    }\n}\n";
        assert!(!exists(signing, "staging"));

        // create("...") declares one as well.
        let created = "android {\n    buildTypes {\n        create(\"staging\") {\n        }\n    }\n}\n";
        assert!(exists(created, "staging"));
    }

    #[test]
    fn create_inserts_before_the_block_closing_brace() {
        let result = create(BUILD_SCRIPT, "staging", "debug").unwrap();
        let expected = concat!(
            "android {\n",
            "    buildTypes {\n",
            "        debug {\n",
            "            isMinifyEnabled = false\n",
            "        }\n",
            "        release {\n",
            "            isMinifyEnabled = false\n",
            "        }\n",
            "        create(\"staging\") {\n",
            "            initWith(getByName(\"debug\"))\n",
            "        }\n",
            "    }\n",
            "}\n",
        );
        assert_eq!(result, expected);
    }

    #[test]
    fn create_returns_none_when_the_base_type_is_missing() {
        assert_eq!(create(BUILD_SCRIPT, "staging", "qa"), None);
    }

    #[test]
    fn create_returns_none_when_the_name_already_exists() {
        assert_eq!(create(BUILD_SCRIPT, "debug", "release"), None);
    }

    #[test]
    fn create_returns_none_without_a_build_types_block() {
        assert_eq!(create("android {\n}\n", "staging", "debug"), None);
    }

    #[test]
    fn task_names_the_assemble_task() {
        assert_eq!(task("app", "staging"), ":app:assembleStaging");
        assert_eq!(task(":app", "debug"), ":app:assembleDebug");
        assert_eq!(task("feature:ui", "Staging"), ":feature:ui:assembleStaging");
    }

    #[test]
    fn variants_lists_the_cartesian_product_sorted() {
        let flavors = ["demo".to_string(), "full".to_string()];
        let build_types = ["release".to_string(), "debug".to_string()];
        assert_eq!(
            variants(&flavors, &build_types),
            ["demoDebug", "demoRelease", "fullDebug", "fullRelease"]
        );
    }

    #[test]
    fn summary_counts_build_types() {
        assert_eq!(summary(BUILD_SCRIPT), "2 build type(s): debug, release");

        let created = "buildTypes {\n    create(\"staging\") {\n    }\n    debug {\n    }\n}\n";
        assert_eq!(summary(created), "2 build type(s): debug, staging");
    }

    #[test]
    fn empty_input_has_no_build_types() {
        assert!(!exists("", "debug"));
        assert_eq!(create("", "staging", "debug"), None);
        assert_eq!(summary(""), "0 build type(s):");
        assert!(variants(&[], &[]).is_empty());
        assert_eq!(task("", "staging"), ":assembleStaging");
    }
}
