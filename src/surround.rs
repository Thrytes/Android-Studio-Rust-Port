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
}
