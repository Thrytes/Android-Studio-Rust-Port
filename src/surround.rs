//! Surround With templates (Ctrl+Alt+T).
//!
//! The editor speaks character offsets, so `apply` takes character indices and
//! converts them to byte boundaries before slicing. A stale selection that is
//! reversed or past the end of the document clamps instead of panicking, so the
//! command is always safe to run.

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

/// Wrap `start..end` (character offsets) in `template`.
///
/// `indent` is the indentation added inside block templates; callers normally
/// pass the base indentation plus one indent unit.
pub fn apply(
    text: &str,
    start: usize,
    end: usize,
    template: &SurroundTemplate,
    indent: &str,
) -> String {
    let (start, end) = clamp_range(start, end, text.chars().count());
    let start_byte = byte_index(text, start);
    let end_byte = byte_index(text, end);
    let selection = &text[start_byte..end_byte];
    let replacement = if template.block {
        block_wrap(text, start_byte, selection, template, indent)
    } else {
        // Inline templates (comments) simply hug the selection.
        format!("{}{}{}", template.prefix, selection, template.suffix)
    };
    let mut out = String::with_capacity(text.len() + replacement.len());
    out.push_str(&text[..start_byte]);
    out.push_str(&replacement);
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
    let trimmed = line.trim_start_matches(|c| c == ' ' || c == '\t');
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
/// by `(` and is not the tail of a longer identifier.
fn calls(selection: &str, name: &str) -> bool {
    let name = name.trim().trim_end_matches("()");
    if name.is_empty() {
        return false;
    }
    let mut from = 0;
    while let Some(offset) = selection[from..].find(name) {
        let start = from + offset;
        let end = start + name.len();
        let before_ok = selection[..start]
            .chars()
            .next_back()
            .map_or(true, |c| !(c.is_alphanumeric() || c == '_' || c == '$'));
        let after_ok = selection[end..].trim_start().starts_with('(');
        if before_ok && after_ok {
            return true;
        }
        from = end;
    }
    false
}

/// Wrap `selection` in `try` with one `catch` per exception type.
///
/// When no exception type is known the block falls back to a generic
/// `catch (e: Exception)` so the result always compiles.
pub fn try_catch(selection: &str, exceptions: &[String], indent: &str) -> String {
    typed_wrap(selection, exceptions, indent, "")
}

/// Wrap `start..end` (character offsets) in a `try` block whose catch clauses
/// are derived from the calls in the selection via `table`.
pub fn apply_typed(
    text: &str,
    start: usize,
    end: usize,
    table: &[(String, Vec<String>)],
    indent: &str,
) -> String {
    let (start, end) = clamp_range(start, end, text.chars().count());
    let start_byte = byte_index(text, start);
    let end_byte = byte_index(text, end);
    let selection = &text[start_byte..end_byte];
    let exceptions = thrown_types(selection, table);
    let base_indent = line_indent(text, start_byte);
    let replacement = typed_wrap(selection, &exceptions, indent, base_indent);
    let mut out = String::with_capacity(text.len() + replacement.len());
    out.push_str(&text[..start_byte]);
    out.push_str(&replacement);
    out.push_str(&text[end_byte..]);
    out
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
        if !exception.is_empty() && !types.contains(&exception) {
            types.push(exception);
        }
    }
    if types.is_empty() {
        types.push("Exception");
    }
    let mut out = format!("try {{\n{body}");
    for exception in types {
        out.push_str(&format!(
            "\n{base_indent}}} catch (e: {exception}) {{\n{indent}throw e"
        ));
    }
    out.push_str(&format!("\n{base_indent}}}"));
    out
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
        for label in ["if", "try / catch", "braces", "block comment", "line comment"] {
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
        let types = thrown_types("val n = Integer.parseInt(s)\nval t = file.readText()", &table);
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
}
