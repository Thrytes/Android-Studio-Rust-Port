//! Surround With templates (Ctrl+Alt+T).
//!
//! The editor speaks character offsets, so `apply` takes character indices and
//! converts them to byte boundaries before slicing. A stale selection that is
//! reversed or past the end of the document clamps instead of panicking, so the
//! command is always safe to run.
//!
//! The try/catch template does not use its literal suffix: catch clauses are
//! derived from the selected statements (explicit throw/throws declarations and
//! well-known calls) so the wrapper catches the applicable exception type.

/// One entry of the Surround With menu.
pub struct SurroundTemplate {
    /// Menu label shown to the user.
    pub label: &'static str,
    /// Text inserted before the selection.
    pub prefix: &'static str,
    /// Text inserted after the selection.
    pub suffix: &'static str,
    /// Whether the selection moves onto its own indented line(s).
    pub block: bool,
}

static TEMPLATES: &[SurroundTemplate] = &[
    SurroundTemplate {
        label: "if",
        prefix: "if () {",
        suffix: "}",
        block: true,
    },
    SurroundTemplate {
        label: "try / catch",
        prefix: "try {",
        suffix: "} catch (e) {\n    throw e;\n}",
        block: true,
    },
    SurroundTemplate {
        label: "braces",
        prefix: "{",
        suffix: "}",
        block: true,
    },
    SurroundTemplate {
        label: "block comment",
        prefix: "/*",
        suffix: "*/",
        block: false,
    },
    SurroundTemplate {
        label: "line comment",
        prefix: "// ",
        suffix: "",
        block: false,
    },
];

/// Built-in templates, mirroring the common Android Studio entries.
pub fn templates() -> &'static [SurroundTemplate] {
    TEMPLATES
}

/// Common checked exceptions for well-known Java, Kotlin and Android calls.
///
/// This is a best-effort fallback for callers without language-server type
/// information. Entries match a whole call name, so `parseInt` also matches
/// `Integer.parseInt` but not `myParseInt`. Callers that know the real declared
/// types should pass their own table to [`apply_with_table`].
const STANDARD_THROWS: &[(&str, &[&str])] = &[
    ("parseInt", &["NumberFormatException"]),
    ("parseLong", &["NumberFormatException"]),
    ("parseDouble", &["NumberFormatException"]),
    ("parseFloat", &["NumberFormatException"]),
    ("toInt", &["NumberFormatException"]),
    ("toLong", &["NumberFormatException"]),
    ("toDouble", &["NumberFormatException"]),
    ("toFloat", &["NumberFormatException"]),
    ("readText", &["IOException"]),
    ("writeText", &["IOException"]),
    ("readBytes", &["IOException"]),
    ("writeBytes", &["IOException"]),
    ("readLines", &["IOException"]),
    ("readLine", &["IOException"]),
    ("Thread.sleep", &["InterruptedException"]),
    ("Class.forName", &["ClassNotFoundException"]),
    ("FileInputStream", &["FileNotFoundException"]),
    ("FileOutputStream", &["FileNotFoundException"]),
    ("FileReader", &["FileNotFoundException"]),
    ("FileWriter", &["IOException"]),
    ("openFileInput", &["FileNotFoundException"]),
    ("openFileOutput", &["FileNotFoundException"]),
    ("openConnection", &["IOException"]),
    ("Socket", &["IOException", "UnknownHostException"]),
    ("URL", &["MalformedURLException"]),
    ("getJSONObject", &["JSONException"]),
    ("getJSONArray", &["JSONException"]),
    ("MediaPlayer.create", &["IOException"]),
    ("setDataSource", &["IOException"]),
];

/// Wrap `start..end` (character offsets) in `template`.
///
/// `indent` is the indentation added inside block templates; callers normally
/// pass the base indentation plus one indent unit.
///
/// The try/catch template derives its catch clauses from the selection; the
/// other templates use their literal prefix and suffix.
pub fn apply(
    text: &str,
    start: usize,
    end: usize,
    template: &SurroundTemplate,
    indent: &str,
) -> String {
    apply_with_table(text, start, end, template, indent, &[])
}

/// Like [`apply`], but uses `table` as extra call-to-exception information.
///
/// `table` maps a call name (with or without a trailing `()`) to the exception
/// types that call can throw, normally from a language server. It only affects
/// the try/catch template, where it is merged with the types derived from the
/// selection itself.
pub fn apply_with_table(
    text: &str,
    start: usize,
    end: usize,
    template: &SurroundTemplate,
    indent: &str,
    table: &[(String, Vec<String>)],
) -> String {
    let (start_byte, end_byte) = clamped_bytes(text, start, end);
    let selection = &text[start_byte..end_byte];
    let replacement = if is_try_catch(template) {
        try_catch_replacement(text, start_byte, selection, indent, table)
    } else if template.block {
        block_wrap(text, start_byte, selection, template, indent)
    } else {
        // Inline templates (comments) simply hug the selection.
        format!("{}{}{}", template.prefix, selection, template.suffix)
    };
    splice(text, start_byte, end_byte, &replacement)
}

/// Whether `template` is the built-in try/catch entry.
fn is_try_catch(template: &SurroundTemplate) -> bool {
    template.label == "try / catch"
}

/// Byte range for a character range, clamped and ordered.
fn clamped_bytes(text: &str, start: usize, end: usize) -> (usize, usize) {
    let (start, end) = clamp_range(start, end, text.chars().count());
    (byte_index(text, start), byte_index(text, end))
}

/// Replace `start_byte..end_byte` in `text` with `replacement`.
fn splice(text: &str, start_byte: usize, end_byte: usize, replacement: &str) -> String {
    let mut out = String::with_capacity(text.len() + replacement.len());
    out.push_str(&text[..start_byte]);
    out.push_str(replacement);
    out.push_str(&text[end_byte..]);
    out
}

/// Clamp a character range to `len` and order it low..high.
fn clamp_range(start: usize, end: usize, len: usize) -> (usize, usize) {
    let start = start.min(len);
    let end = end.min(len);
    if start <= end {
        (start, end)
    } else {
        (end, start)
    }
}

/// Byte index of a character offset, clamped to the end of `text`.
fn byte_index(text: &str, char_offset: usize) -> usize {
    text.char_indices()
        .nth(char_offset)
        .map_or(text.len(), |(byte, _)| byte)
}

/// Leading whitespace of the line that contains `byte`.
fn line_indent(text: &str, byte: usize) -> &str {
    let line_start = text[..byte].rfind('\n').map_or(0, |newline| newline + 1);
    let line = &text[line_start..];
    let trimmed = line.trim_start_matches([' ', '\t']);
    &line[..line.len() - trimmed.len()]
}

/// Block replacement: prefix line, indented selection lines, suffix line.
fn block_wrap(
    text: &str,
    start_byte: usize,
    selection: &str,
    template: &SurroundTemplate,
    indent: &str,
) -> String {
    let base_indent = line_indent(text, start_byte);
    let body = if selection.is_empty() {
        indent.to_string()
    } else {
        selection
            .split('\n')
            .map(|line| format!("{indent}{line}"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    format!(
        "{}\n{}\n{}{}",
        template.prefix, body, base_indent, template.suffix
    )
}

/// Exception types declared for the calls that appear in `selection`.
///
/// `table` maps a call name (with or without a trailing `()`) to the exception
/// types that call can throw. The result is sorted and deduplicated so the
/// generated catch clauses are stable.
pub fn thrown_types(selection: &str, table: &[(String, Vec<String>)]) -> Vec<String> {
    let mut types: Vec<String> = table
        .iter()
        .filter(|(call, _)| calls(selection, call))
        .flat_map(|(_, declared)| declared.iter().cloned())
        .collect();
    types.sort();
    types.dedup();
    types
}

/// Whether `selection` contains a call to `name`: the identifier is followed
/// by `(` and is not the tail of a longer identifier. Text inside string,
/// character literals and comments is ignored.
fn calls(selection: &str, name: &str) -> bool {
    let name = name.trim().trim_end_matches("()");
    if name.is_empty() {
        return false;
    }
    let masked = masked_text(selection);
    let selection = masked.as_str();
    let mut from = 0;
    while let Some(offset) = selection[from..].find(name) {
        let start = from + offset;
        let end = start + name.len();
        let before_ok = selection[..start]
            .chars()
            .next_back()
            .is_none_or(|c| !(c.is_alphanumeric() || c == '_' || c == '$'));
        let after_ok = selection[end..].trim_start().starts_with('(');
        if before_ok && after_ok {
            return true;
        }
        from = end;
    }
    false
}

/// Exception types derived from `selection` itself: explicit declarations and
/// well-known calls. Sorted and deduplicated.
fn derived_types(selection: &str) -> Vec<String> {
    let mut types = standard_types(selection);
    types.extend(explicit_types(selection));
    types.sort();
    types.dedup();
    types
}

/// Exception types for calls in `selection` that appear in [`STANDARD_THROWS`].
fn standard_types(selection: &str) -> Vec<String> {
    let mut types = Vec::new();
    for (call, declared) in STANDARD_THROWS {
        if calls(selection, call) {
            types.extend(declared.iter().map(|name| (*name).to_string()));
        }
    }
    types
}

/// Exception types named by `throw`, `throws` and `@Throws(...)` in
/// `selection`. This is a textual best effort, not type resolution.
fn explicit_types(selection: &str) -> Vec<String> {
    let masked = masked_text(selection);
    let mut types = Vec::new();
    for (line, masked_line) in selection.lines().zip(masked.lines()) {
        if let Some(at) = after_word_at(masked_line, "throws") {
            let rest = &line[at..];
            let list = rest.split('{').next().unwrap_or(rest);
            push_type_list(&mut types, list);
        }
        if let Some(at) = after_word_at(masked_line, "@Throws") {
            let rest = line[at..].trim_start();
            let rest = rest.strip_prefix('(').unwrap_or(rest);
            let list = rest.split(')').next().unwrap_or(rest);
            push_type_list(&mut types, list);
        }
        for at in word_tail_offsets(masked_line, "throw") {
            let tail = line[at..].trim_start();
            let tail = tail.strip_prefix("new ").unwrap_or(tail);
            let name = identifier_at(tail);
            if looks_like_type(name) {
                types.push(name.to_string());
            }
        }
    }
    types
}

/// Byte offset just after the first standalone `word` in `line`.
fn after_word_at(line: &str, word: &str) -> Option<usize> {
    word_tail_offsets(line, word).into_iter().next()
}

/// Byte offsets just after every standalone occurrence of `word` in `line`.
fn word_tail_offsets(line: &str, word: &str) -> Vec<usize> {
    let mut tails = Vec::new();
    let mut from = 0;
    while let Some(offset) = line[from..].find(word) {
        let start = from + offset;
        let end = start + word.len();
        let before_ok = line[..start]
            .chars()
            .next_back()
            .is_none_or(|c| !is_ident(c));
        let after_ok = line[end..].chars().next().is_none_or(|c| !is_ident(c));
        if before_ok && after_ok {
            tails.push(end);
        }
        from = end;
    }
    tails
}

/// `text` with string and character literal contents and comments replaced by
/// spaces (line breaks and `${...}` template code kept), so keyword and call
/// scans cannot match inside them. Byte length is preserved.
fn masked_text(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut masked = bytes.to_vec();
    let mut index = 0;
    while index < bytes.len() {
        let (end, is_string) = match bytes[index] {
            b'"' => (string_end(bytes, index), true),
            b'\'' => (char_end(bytes, index), false),
            b'/' if bytes.get(index + 1) == Some(&b'/') => {
                let mut end = index + 2;
                while end < bytes.len() && bytes[end] != b'\n' {
                    end += 1;
                }
                (end, false)
            }
            b'/' if bytes.get(index + 1) == Some(&b'*') => {
                let mut depth = 1;
                let mut end = index + 2;
                while end + 1 < bytes.len() && depth > 0 {
                    if bytes[end] == b'/' && bytes[end + 1] == b'*' {
                        depth += 1;
                        end += 2;
                    } else if bytes[end] == b'*' && bytes[end + 1] == b'/' {
                        depth -= 1;
                        end += 2;
                    } else {
                        end += 1;
                    }
                }
                (end.min(bytes.len()), false)
            }
            _ => {
                index += 1;
                continue;
            }
        };
        for byte in &mut masked[index..end] {
            if *byte != b'\n' && *byte != b'\r' {
                *byte = b' ';
            }
        }
        if is_string {
            unmask_templates(bytes, &mut masked, index, end);
        }
        index = end;
    }
    String::from_utf8(masked).unwrap_or_else(|_| text.to_string())
}

/// Restore Kotlin `${...}` template expressions inside the string range
/// `start..end` that [`masked_text`] just blanked.
fn unmask_templates(bytes: &[u8], masked: &mut [u8], start: usize, end: usize) {
    let mut index = start;
    while index + 1 < end {
        if bytes[index] == b'$' && bytes[index + 1] == b'{' {
            let mut depth = 1;
            let mut close = index + 2;
            while close < end && depth > 0 {
                match bytes[close] {
                    b'{' => depth += 1,
                    b'}' => depth -= 1,
                    _ => {}
                }
                close += 1;
            }
            let stop = if depth == 0 { close - 1 } else { end };
            masked[index + 2..stop].copy_from_slice(&bytes[index + 2..stop]);
            index = close;
        } else {
            index += 1;
        }
    }
}

/// Byte index just past the string literal starting at `start`.
fn string_end(bytes: &[u8], start: usize) -> usize {
    if bytes.get(start + 1) == Some(&b'"') && bytes.get(start + 2) == Some(&b'"') {
        let mut end = start + 3;
        while end + 2 < bytes.len() {
            if bytes[end] == b'"' && bytes[end + 1] == b'"' && bytes[end + 2] == b'"' {
                return end + 3;
            }
            end += 1;
        }
        return bytes.len();
    }
    let mut end = start + 1;
    while end < bytes.len() {
        match bytes[end] {
            b'\\' => end += 2,
            b'"' => return end + 1,
            _ => end += 1,
        }
    }
    bytes.len()
}

/// Byte index just past the character literal starting at `start`.
fn char_end(bytes: &[u8], start: usize) -> usize {
    let mut end = start + 1;
    while end < bytes.len() {
        match bytes[end] {
            b'\\' => end += 2,
            b'\'' => return end + 1,
            b'\n' => return end,
            _ => end += 1,
        }
    }
    bytes.len()
}

/// Leading identifier (including dots and `$`) of `text`.
fn identifier_at(text: &str) -> &str {
    let end = text
        .find(|c: char| !is_ident(c) && c != '.')
        .unwrap_or(text.len());
    &text[..end]
}

/// Split a comma separated type list and keep the type-like names. Commas
/// inside generic arguments (`Map<String, IOException>`) do not split.
fn push_type_list(into: &mut Vec<String>, list: &str) {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut depth = 0usize;
    for ch in list.chars() {
        match ch {
            '<' => {
                depth += 1;
                current.push(ch);
            }
            '>' => {
                depth = depth.saturating_sub(1);
                current.push(ch);
            }
            ',' if depth == 0 => parts.push(std::mem::take(&mut current)),
            _ => current.push(ch),
        }
    }
    parts.push(current);
    for part in parts {
        let name = part
            .split_whitespace()
            .next()
            .unwrap_or("")
            .trim_end_matches("::class")
            .split('<')
            .next()
            .unwrap_or("");
        if looks_like_type(name) {
            into.push(name.to_string());
        }
    }
}

/// Whether `name` looks like an exception type: a capitalized identifier,
/// optionally package-qualified (`java.io.IOException`).
fn looks_like_type(name: &str) -> bool {
    let simple = name.rsplit('.').next().unwrap_or(name);
    !simple.is_empty()
        && simple.chars().next().is_some_and(|c| c.is_uppercase())
        && name.chars().all(|c| is_ident(c) || c == '.')
}

/// Identifier character.
fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// Wrap `selection` in `try` with one `catch` per exception type.
///
/// When no exception type is known the block falls back to a generic
/// `catch (e: Exception)` so the result always compiles.
pub fn try_catch(selection: &str, exceptions: &[String], indent: &str) -> String {
    typed_wrap(selection, exceptions, indent, "")
}

/// Wrap `start..end` (character offsets) in a `try` block whose catch clauses
/// are derived from the calls in the selection via `table` and from the
/// selection's own throw declarations.
pub fn apply_typed(
    text: &str,
    start: usize,
    end: usize,
    table: &[(String, Vec<String>)],
    indent: &str,
) -> String {
    let (start_byte, end_byte) = clamped_bytes(text, start, end);
    let selection = &text[start_byte..end_byte];
    let replacement = try_catch_replacement(text, start_byte, selection, indent, table);
    splice(text, start_byte, end_byte, &replacement)
}

/// Render the try/catch replacement for `selection`.
fn try_catch_replacement(
    text: &str,
    start_byte: usize,
    selection: &str,
    indent: &str,
    table: &[(String, Vec<String>)],
) -> String {
    let mut exceptions = thrown_types(selection, table);
    exceptions.extend(derived_types(selection));
    exceptions.sort();
    exceptions.dedup();
    let base_indent = line_indent(text, start_byte);
    typed_wrap(selection, &exceptions, indent, base_indent)
}

/// Shared try/catch renderer. `base_indent` prefixes the closing braces so the
/// block lines up with the statement it replaces.
fn typed_wrap(selection: &str, exceptions: &[String], indent: &str, base_indent: &str) -> String {
    let body = if selection.is_empty() {
        indent.to_string()
    } else {
        selection
            .split('\n')
            .map(|line| format!("{indent}{line}"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let mut types: Vec<&str> = Vec::new();
    for exception in exceptions {
        let exception = exception.trim();
        if exception.is_empty() {
            continue;
        }
        // One catch per exception class: `IOException` and
        // `java.io.IOException` are the same catch target.
        match types
            .iter()
            .position(|existing| simple_name(existing) == simple_name(exception))
        {
            Some(index) => {
                if exception.len() > types[index].len() {
                    types[index] = exception;
                }
            }
            None => types.push(exception),
        }
    }
    if types.is_empty() {
        types.push("Exception");
    }
    // Most specific first: a catch after one for its supertype is unreachable.
    types.sort_by(|a, b| compare_types(a, b));
    let mut out = format!("try {{\n{body}");
    for exception in types {
        out.push_str(&format!(
            "\n{base_indent}}} catch (e: {exception}) {{\n{indent}throw e"
        ));
    }
    out.push_str(&format!("\n{base_indent}}}"));
    out
}

/// Known supertypes of the exceptions this module can derive, nearest first.
const EXCEPTION_SUPERTYPES: &[(&str, &[&str])] = &[
    (
        "NumberFormatException",
        &[
            "IllegalArgumentException",
            "RuntimeException",
            "Exception",
            "Throwable",
        ],
    ),
    (
        "IllegalArgumentException",
        &["RuntimeException", "Exception", "Throwable"],
    ),
    (
        "IllegalStateException",
        &["RuntimeException", "Exception", "Throwable"],
    ),
    (
        "FileNotFoundException",
        &["IOException", "Exception", "Throwable"],
    ),
    (
        "MalformedURLException",
        &["IOException", "Exception", "Throwable"],
    ),
    (
        "UnknownHostException",
        &["IOException", "Exception", "Throwable"],
    ),
    (
        "SocketException",
        &["IOException", "Exception", "Throwable"],
    ),
    (
        "ClassNotFoundException",
        &["ReflectiveOperationException", "Exception", "Throwable"],
    ),
    ("ReflectiveOperationException", &["Exception", "Throwable"]),
    ("InterruptedException", &["Exception", "Throwable"]),
    ("JSONException", &["Exception", "Throwable"]),
    ("IOException", &["Exception", "Throwable"]),
    ("SQLException", &["Exception", "Throwable"]),
    ("RuntimeException", &["Exception", "Throwable"]),
    ("Exception", &["Throwable"]),
];

/// Last segment of a possibly package-qualified name.
fn simple_name(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name)
}

/// Whether `sub` is a strict subtype of `sup` according to
/// [`EXCEPTION_SUPERTYPES`].
fn is_subtype(sub: &str, sup: &str) -> bool {
    let sup = simple_name(sup);
    let mut current = simple_name(sub);
    loop {
        let Some((_, parents)) = EXCEPTION_SUPERTYPES
            .iter()
            .find(|(name, _)| *name == current)
        else {
            return false;
        };
        if parents.iter().any(|parent| simple_name(parent) == sup) {
            return true;
        }
        match parents.first() {
            Some(parent) => current = parent,
            None => return false,
        }
    }
}

/// Order catch clauses so a subtype always precedes its supertype, then by
/// generic-root rank, then by name for stability.
fn compare_types(a: &str, b: &str) -> std::cmp::Ordering {
    if simple_name(a) == simple_name(b) {
        return std::cmp::Ordering::Equal;
    }
    if is_subtype(a, b) {
        return std::cmp::Ordering::Less;
    }
    if is_subtype(b, a) {
        return std::cmp::Ordering::Greater;
    }
    root_rank(a).cmp(&root_rank(b)).then_with(|| a.cmp(b))
}

/// Sort rank for catch clauses: generic roots go after specific types.
fn root_rank(name: &str) -> u8 {
    match name {
        "Throwable" | "Exception" | "RuntimeException" => 1,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn template(label: &str) -> &'static SurroundTemplate {
        templates()
            .iter()
            .find(|template| template.label == label)
            .expect("template should exist")
    }

    #[test]
    fn templates_cover_the_expected_menu_entries() {
        for label in [
            "if",
            "try / catch",
            "braces",
            "block comment",
            "line comment",
        ] {
            assert!(templates().iter().any(|template| template.label == label));
        }
    }

    #[test]
    fn inline_template_wraps_the_selection() {
        let out = apply("let x = 1;", 8, 9, template("block comment"), "    ");
        assert_eq!(out, "let x = /*1*/;");
    }

    #[test]
    fn block_wrap_of_one_line_keeps_base_indent() {
        let out = apply("    let x = 1;", 4, 14, template("if"), "        ");
        assert_eq!(out, "    if () {\n        let x = 1;\n    }");
    }

    #[test]
    fn block_wrap_of_multiple_lines_indents_each_line() {
        let out = apply("a();\nb();", 0, 9, template("braces"), "    ");
        assert_eq!(out, "{\n    a();\n    b();\n}");
    }

    #[test]
    fn empty_selection_leaves_room_for_the_body() {
        let out = apply("", 0, 0, template("if"), "    ");
        assert_eq!(out, "if () {\n    \n}");
    }

    #[test]
    fn reversed_range_is_swapped() {
        let out = apply("abc", 3, 1, template("block comment"), "");
        assert_eq!(out, "a/*bc*/");
    }

    #[test]
    fn range_past_end_is_clamped() {
        let out = apply("abc", 1, 99, template("block comment"), "");
        assert_eq!(out, "a/*bc*/");
    }

    #[test]
    fn unicode_selection_uses_character_offsets() {
        let out = apply("héllo wörld", 1, 4, template("block comment"), "");
        assert_eq!(out, "h/*éll*/o wörld");
    }

    fn table(entries: &[(&str, &[&str])]) -> Vec<(String, Vec<String>)> {
        entries
            .iter()
            .map(|(call, types)| {
                (
                    call.to_string(),
                    types.iter().map(|ty| ty.to_string()).collect(),
                )
            })
            .collect()
    }

    #[test]
    fn thrown_types_maps_calls_to_declared_exceptions() {
        let table = table(&[
            ("readText", &["IOException"]),
            ("parseInt", &["NumberFormatException", "IOException"]),
        ]);
        let types = thrown_types(
            "val n = Integer.parseInt(s)\nval t = file.readText()",
            &table,
        );
        assert_eq!(types, vec!["IOException", "NumberFormatException"]);
    }

    #[test]
    fn thrown_types_ignores_declarations_and_longer_names() {
        let table = table(&[("readText", &["IOException"])]);
        assert!(thrown_types("val readText = 1", &table).is_empty());
        assert!(thrown_types("myreadText()", &table).is_empty());
    }

    #[test]
    fn thrown_types_dedupes_repeated_exceptions() {
        let table = table(&[("a", &["IOException"]), ("b", &["IOException"])]);
        assert_eq!(thrown_types("a(); b()", &table), vec!["IOException"]);
    }

    #[test]
    fn try_catch_emits_one_catch_per_type() {
        let out = try_catch(
            "doWork()",
            &["IOException".to_string(), "Exception".to_string()],
            "    ",
        );
        assert_eq!(
            out,
            "try {\n    doWork()\n} catch (e: IOException) {\n    throw e\n} catch (e: Exception) {\n    throw e\n}"
        );
    }

    #[test]
    fn try_catch_falls_back_to_generic_exception() {
        let out = try_catch("doWork()", &[], "    ");
        assert_eq!(
            out,
            "try {\n    doWork()\n} catch (e: Exception) {\n    throw e\n}"
        );
    }

    #[test]
    fn apply_typed_wraps_with_derived_types() {
        let table = table(&[("readText", &["IOException"])]);
        let out = apply_typed("    readText()", 4, 14, &table, "        ");
        assert_eq!(
            out,
            "    try {\n        readText()\n    } catch (e: IOException) {\n        throw e\n    }"
        );
    }

    #[test]
    fn apply_typed_unknown_call_uses_generic_catch() {
        let out = apply_typed("unknown()", 0, 9, &table(&[]), "    ");
        assert_eq!(
            out,
            "try {\n    unknown()\n} catch (e: Exception) {\n    throw e\n}"
        );
    }

    #[test]
    fn apply_typed_clamps_reversed_ranges() {
        let out = apply_typed("abc", 3, 1, &table(&[]), "    ");
        assert_eq!(
            out,
            "atry {\n    bc\n} catch (e: Exception) {\n    throw e\n}"
        );
    }

    #[test]
    fn try_catch_template_derives_the_type_from_a_known_call() {
        let text = "    Integer.parseInt(s)";
        let end = text.chars().count();
        let out = apply(text, 4, end, template("try / catch"), "        ");
        assert_eq!(
            out,
            "    try {\n        Integer.parseInt(s)\n    } catch (e: NumberFormatException) {\n        throw e\n    }"
        );
        assert!(!out.contains("catch (e) {"));
    }

    #[test]
    fn try_catch_template_derives_from_an_explicit_throw() {
        let text = "throw new IllegalStateException(\"x\")";
        let end = text.chars().count();
        let out = apply(text, 0, end, template("try / catch"), "    ");
        assert!(out.contains("catch (e: IllegalStateException)"), "{out}");
    }

    #[test]
    fn try_catch_template_derives_from_a_kotlin_throw() {
        let text = "throw IOException(\"x\")";
        let end = text.chars().count();
        let out = apply(text, 0, end, template("try / catch"), "    ");
        assert!(out.contains("catch (e: IOException)"), "{out}");
    }

    #[test]
    fn try_catch_template_derives_from_a_throws_clause() {
        let text = "void load() throws IOException, SQLException {\n    work()\n}";
        let end = text.chars().count();
        let out = apply(text, 0, end, template("try / catch"), "    ");
        assert!(out.contains("catch (e: IOException)"), "{out}");
        assert!(out.contains("catch (e: SQLException)"), "{out}");
    }

    #[test]
    fn try_catch_template_derives_from_kotlin_throws_annotation() {
        let text = "@Throws(IOException::class, SQLException::class)\nfun load() {}";
        let end = text.chars().count();
        let out = apply(text, 0, end, template("try / catch"), "    ");
        assert!(out.contains("catch (e: IOException)"), "{out}");
        assert!(out.contains("catch (e: SQLException)"), "{out}");
    }

    #[test]
    fn apply_with_table_merges_caller_and_derived_types() {
        let table = table(&[("customCall", &["CustomException"])]);
        let text = "customCall(); Integer.parseInt(s)";
        let end = text.chars().count();
        let out = apply_with_table(text, 0, end, template("try / catch"), "    ", &table);
        assert!(out.contains("catch (e: CustomException)"), "{out}");
        assert!(out.contains("catch (e: NumberFormatException)"), "{out}");
    }

    #[test]
    fn try_catch_template_dedupes_standard_and_caller_types() {
        let table = table(&[("readText", &["IOException"])]);
        let out = apply_with_table("readText()", 0, 10, template("try / catch"), "    ", &table);
        assert_eq!(out.matches("catch (").count(), 1, "{out}");
    }

    #[test]
    fn try_catch_template_sorts_specific_types_before_roots() {
        let text = "throw new Exception(); Integer.parseInt(s)";
        let end = text.chars().count();
        let out = apply(text, 0, end, template("try / catch"), "    ");
        assert!(
            out.find("catch (e: NumberFormatException)").unwrap()
                < out.find("catch (e: Exception)").unwrap(),
            "{out}"
        );
    }

    #[test]
    fn try_catch_template_falls_back_to_generic_exception() {
        let out = apply("unknown()", 0, 9, template("try / catch"), "    ");
        assert_eq!(
            out,
            "try {\n    unknown()\n} catch (e: Exception) {\n    throw e\n}"
        );
    }

    #[test]
    fn table_does_not_change_non_try_templates() {
        let table = table(&[("a", &["Boom"])]);
        let out = apply_with_table("a();", 0, 4, template("braces"), "    ", &table);
        assert_eq!(out, "{\n    a();\n}");
    }

    #[test]
    fn try_catch_template_clamps_reversed_ranges() {
        let text = "Integer.parseInt(s)";
        let out = apply(
            text,
            text.chars().count(),
            0,
            template("try / catch"),
            "    ",
        );
        assert!(out.starts_with("try {\n    Integer.parseInt(s)"), "{out}");
    }

    #[test]
    fn lowercase_throw_target_is_not_a_type() {
        let out = apply("throw e", 0, 7, template("try / catch"), "    ");
        assert_eq!(out.matches("catch (").count(), 1, "{out}");
        assert!(out.contains("catch (e: Exception)"), "{out}");
        assert!(!out.contains("catch (e: e)"), "{out}");
    }

    #[test]
    fn standard_calls_are_sorted_in_the_catch_list() {
        let text = "readText(); Integer.parseInt(s)";
        let end = text.chars().count();
        let out = apply(text, 0, end, template("try / catch"), "    ");
        assert!(
            out.find("catch (e: IOException)").unwrap()
                < out.find("catch (e: NumberFormatException)").unwrap(),
            "{out}"
        );
    }

    #[test]
    fn catch_clauses_order_subtypes_before_supertypes() {
        // MalformedURLException extends IOException: the reverse order does
        // not compile because the later catch would be unreachable.
        let types = vec![
            "IOException".to_string(),
            "MalformedURLException".to_string(),
            "Exception".to_string(),
        ];
        let out = try_catch("work()", &types, "    ");
        assert!(
            out.find("catch (e: MalformedURLException)").unwrap()
                < out.find("catch (e: IOException)").unwrap(),
            "{out}"
        );
        assert!(
            out.find("catch (e: IOException)").unwrap() < out.find("catch (e: Exception)").unwrap(),
            "{out}"
        );

        // RuntimeException is itself a subtype of Exception.
        let out = try_catch(
            "work()",
            &["Exception".to_string(), "RuntimeException".to_string()],
            "    ",
        );
        assert!(
            out.find("catch (e: RuntimeException)").unwrap()
                < out.find("catch (e: Exception)").unwrap(),
            "{out}"
        );
    }

    #[test]
    fn derived_related_types_are_ordered_for_compilation() {
        let text = "url.openConnection(); URL(u)";
        let end = text.chars().count();
        let out = apply_typed(text, 0, end, &table(&[]), "    ");
        assert!(
            out.find("catch (e: MalformedURLException)").unwrap()
                < out.find("catch (e: IOException)").unwrap(),
            "{out}"
        );
    }

    #[test]
    fn qualified_throw_names_derive_and_dedupe_the_type() {
        let text = "throw new java.io.IOException(); file.readText()";
        let end = text.chars().count();
        let out = apply(text, 0, end, template("try / catch"), "    ");
        assert!(out.contains("catch (e: java.io.IOException)"), "{out}");
        assert_eq!(out.matches("catch (").count(), 1, "{out}");
    }

    #[test]
    fn throw_text_inside_a_string_or_comment_is_ignored() {
        let text = "val s = \"throw IOException\"";
        let end = text.chars().count();
        let out = apply(text, 0, end, template("try / catch"), "    ");
        assert!(out.contains("catch (e: Exception)"), "{out}");

        let text = "work() // throw IOException";
        let end = text.chars().count();
        let out = apply(text, 0, end, template("try / catch"), "    ");
        assert!(out.contains("catch (e: Exception)"), "{out}");
        assert!(!out.contains("catch (e: IOException)"), "{out}");

        // Code inside a `${...}` template still counts.
        let text = "val s = \"${Integer.parseInt(v)}\"";
        let end = text.chars().count();
        let out = apply(text, 0, end, template("try / catch"), "    ");
        assert!(out.contains("catch (e: NumberFormatException)"), "{out}");
    }

    #[test]
    fn call_names_inside_strings_do_not_derive_types() {
        let table = table(&[("readText", &["IOException"])]);
        assert!(thrown_types("val s = \"readText()\"", &table).is_empty());
        assert_eq!(
            thrown_types("val s = \"${readText()}\"", &table),
            vec!["IOException"]
        );
    }
}
