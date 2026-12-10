//! Insert Live Template (Ctrl+J).
//!
//! A template is static text with `$NAME$` slots. Expansion stays independent
//! of the editor: it returns the final text plus a character offset for the
//! caret, so the UI can apply one edit and place the cursor without parsing the
//! body again. Bodies are arbitrary editor text, so scanning works on chars and
//! an incomplete `$...` sequence is kept verbatim instead of being sliced away.

/// One entry of the Insert Live Template popup.
pub struct Template {
    /// Short name typed in the popup.
    pub abbrev: &'static str,
    /// One-line explanation shown beside the abbreviation.
    pub description: &'static str,
    /// Text inserted into the editor, with `$NAME$` slots and `\n` breaks.
    pub body: &'static str,
}

static TEMPLATES: &[Template] = &[
    Template {
        abbrev: "sout",
        description: "Print a line to standard output",
        body: "System.out.println($END$);",
    },
    Template {
        abbrev: "logd",
        description: "Log a debug message",
        body: "Log.d(\"$TAG$\", \"$MESSAGE$\");",
    },
    Template {
        abbrev: "toast",
        description: "Show a short toast",
        body: "Toast.makeText($CONTEXT$, \"$MESSAGE$\", Toast.LENGTH_SHORT).show();",
    },
    Template {
        abbrev: "ifn",
        description: "If null",
        body: "if ($NAME$ == null) {\n    $END$\n}",
    },
    Template {
        abbrev: "fori",
        description: "Indexed for loop",
        body: "for ($INDEX$ in $COLLECTION$.indices) {\n    $END$\n}",
    },
    Template {
        abbrev: "fun",
        description: "Function",
        body: "fun $NAME$($PARAMS$) {\n    $END$\n}",
    },
    Template {
        abbrev: "val",
        description: "Read-only value",
        body: "val $NAME$: $TYPE$ = $VALUE$",
    },
    Template {
        abbrev: "cls",
        description: "Class",
        body: "class $NAME$ {\n    $END$\n}",
    },
    Template {
        abbrev: "todo",
        description: "TODO comment",
        body: "// TODO: $END$",
    },
    Template {
        abbrev: "tryc",
        description: "Try / catch",
        body: "try {\n    $END$\n} catch ($EXCEPTION$: $TYPE$) {\n    $EXCEPTION$.printStackTrace()\n}",
    },
    Template {
        abbrev: "ifelse",
        description: "If / else",
        body: "if ($CONDITION$) {\n    $END$\n} else {\n}",
    },
    Template {
        abbrev: "main",
        description: "Main function",
        body: "fun main() {\n    $END$\n}",
    },
];

/// Built-in templates in popup order.
pub fn templates() -> &'static [Template] {
    TEMPLATES
}

/// Templates whose abbreviation starts with `prefix`, ignoring ASCII case.
///
/// An empty prefix is the popup's initial state and returns every template.
pub fn matching(prefix: &str) -> Vec<&'static Template> {
    if prefix.is_empty() {
        return templates().iter().collect();
    }
    let prefix = prefix.to_ascii_lowercase();
    templates()
        .iter()
        .filter(|template| template.abbrev.to_ascii_lowercase().starts_with(&prefix))
        .collect()
}

/// Expand a template body and return it with the final caret offset.
///
/// `indent` is added after every newline that starts a non-empty line. The
/// first line is not indented because the editor already places the expansion
/// at the cursor's indentation. The offset counts chars, not bytes, matching
/// the editor's cursor model.
pub fn expand(body: &str, indent: &str) -> (String, usize) {
    let chars: Vec<char> = body.chars().collect();
    let mut out = String::with_capacity(body.len());
    let mut caret = None;
    let mut offset = 0;
    // The first line is already at the editor's indentation.
    let mut line_start = false;
    let mut index = 0;

    while index < chars.len() {
        if chars[index] == '$' {
            if let Some((name, next)) = placeholder(&chars, index) {
                if name == "0" || name == "END" {
                    // Both spellings are the final caret; keep the last one so
                    // a template with more than one marker still has one answer.
                    caret = Some(offset);
                } else {
                    push_text(&mut out, &mut offset, &mut line_start, indent, &name);
                }
                index = next;
                continue;
            }
        }

        let mut buffer = [0; 4];
        let text = chars[index].encode_utf8(&mut buffer);
        push_text(&mut out, &mut offset, &mut line_start, indent, text);
        index += 1;
    }

    (out, caret.unwrap_or(offset))
}

/// Read `$NAME$` at `start`, returning the name and the index after the close.
///
/// A newline ends the search: a `$` on one line must not swallow the rest of a
/// template when its partner is missing. Empty and unclosed forms return
/// `None`, which makes the caller copy the dollar sign literally.
fn placeholder(chars: &[char], start: usize) -> Option<(String, usize)> {
    let mut end = start + 1;
    while end < chars.len() && chars[end] != '$' && chars[end] != '\n' {
        end += 1;
    }
    if end == start + 1 || end >= chars.len() || chars[end] != '$' {
        return None;
    }
    let name = chars.iter().skip(start + 1).take(end - start - 1).collect();
    Some((name, end + 1))
}

/// Append `text`, adding `indent` at the start of every non-empty continuation
/// line and keeping `offset` in character units.
fn push_text(
    out: &mut String,
    offset: &mut usize,
    line_start: &mut bool,
    indent: &str,
    text: &str,
) {
    for ch in text.chars() {
        if ch == '\n' {
            out.push(ch);
            *offset += 1;
            *line_start = true;
        } else {
            if *line_start {
                out.push_str(indent);
                *offset += indent.chars().count();
                *line_start = false;
            }
            out.push(ch);
            *offset += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_table_is_not_empty() {
        assert!(templates().len() >= 10);
        assert!(templates()
            .iter()
            .all(|template| !template.abbrev.is_empty()
                && !template.description.is_empty()
                && !template.body.is_empty()));
    }

    #[test]
    fn matching_ignores_ascii_case() {
        let lower: Vec<_> = matching("so").iter().map(|t| t.abbrev).collect();
        let upper: Vec<_> = matching("SO").iter().map(|t| t.abbrev).collect();
        assert_eq!(lower, upper);
        assert!(lower.contains(&"sout"));
    }

    #[test]
    fn empty_prefix_matches_every_template() {
        assert_eq!(matching("").len(), templates().len());
    }

    #[test]
    fn placeholders_are_stripped() {
        let (text, _) = expand("val $NAME$ = $VALUE$", "");
        assert_eq!(text, "val NAME = VALUE");
    }

    #[test]
    fn multiline_body_is_indented() {
        let (text, _) = expand("a\nb\n\nc", "  ");
        assert_eq!(text, "a\n  b\n\n  c");
    }

    #[test]
    fn caret_is_at_the_end_without_a_marker() {
        let (text, caret) = expand("abc", "");
        assert_eq!(text, "abc");
        assert_eq!(caret, 3);
    }

    #[test]
    fn caret_replaces_the_zero_marker() {
        let (text, caret) = expand("ab$0$cd", "");
        assert_eq!(text, "abcd");
        assert_eq!(caret, 2);
    }

    #[test]
    fn caret_counts_chars_not_bytes() {
        let (text, caret) = expand("é$0$x", "");
        assert_eq!(text, "éx");
        assert_eq!(caret, 1);
    }

    #[test]
    fn unknown_placeholders_are_kept() {
        let (text, caret) = expand("cost $5", "");
        assert_eq!(text, "cost $5");
        assert_eq!(caret, 7);
    }
}
