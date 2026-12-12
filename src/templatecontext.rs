//! Template expansion contexts.
//!
//! A live template can be restricted to the places where it makes sense: a
//! TODO template belongs in a comment, while a statement template belongs in
//! executable code. This module classifies the editor context at a character
//! offset, parses `name = abbreviation [contexts]` declarations, and filters
//! the templates that may expand there.
//!
//! Offsets are character offsets, not byte offsets, because the editor cursor
//! is measured in characters and documents routinely contain non-ASCII text.

/// Every context the editor can report, in the order used for a declaration
/// without an explicit context list.
const ALL_CONTEXTS: &[&str] = &["code", "comment", "string"];

/// A user-defined template and the contexts where it may expand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Template {
    /// Template name, taken from the left side of `name = abbreviation`.
    pub name: String,
    /// Short trigger typed in the editor, taken from the right side.
    pub abbreviation: String,
    /// Contexts where the template is offered; empty means nowhere.
    pub contexts: Vec<String>,
}

/// Context at `offset`: `"comment"`, `"string"`, or `"code"`.
///
/// A span is scanned as a unit, so `//` inside a string is not a comment and a
/// quote inside a comment does not start a string. Block comments nest, which
/// matches Kotlin source.
pub fn context_of(text: &str, offset: usize) -> &'static str {
    let chars: Vec<char> = text.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        if chars[index] == '/' && chars.get(index + 1) == Some(&'/') {
            let end = line_comment_end(&chars, index);
            // A line comment runs to the newline, so the caret just before it
            // is still in the comment.
            if offset >= index && offset <= end {
                return "comment";
            }
            index = end;
        } else if chars[index] == '/' && chars.get(index + 1) == Some(&'*') {
            let end = block_comment_end(&chars, index);
            if offset >= index && offset < end {
                return "comment";
            }
            index = end;
        } else if chars[index] == '"' {
            let end = string_end(&chars, index);
            if offset >= index && offset < end {
                return "string";
            }
            index = end;
        } else {
            index += 1;
        }
    }
    "code"
}

/// Parse template declarations.
///
/// Each non-empty line has the form `name = abbreviation [contexts]`. The
/// bracket list is optional and defaults to every context. Later declarations
/// with the same name are discarded, and the result is sorted by name so the
/// popup order does not depend on declaration order.
pub fn parse(text: &str) -> Vec<Template> {
    let mut templates = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Some((name, declaration)) = line.split_once('=') else {
            continue;
        };
        let name = name.trim();
        let (abbreviation, contexts) = split_contexts(declaration.trim());
        if name.is_empty() || abbreviation.is_empty() {
            continue;
        }
        templates.push(Template {
            name: name.to_string(),
            abbreviation: abbreviation.to_string(),
            contexts,
        });
    }
    // Sorting first makes dedupe keep the first declaration of each name.
    templates.sort_by(|left, right| left.name.cmp(&right.name));
    templates.dedup_by(|left, right| left.name == right.name);
    templates
}

/// Whether `template` is offered in `context`.
pub fn offered(template: &Template, context: &str) -> bool {
    template.contexts.iter().any(|known| known == context)
}

/// Templates offered at `offset` in `text`, preserving the input order.
pub fn applicable<'a>(
    templates: &'a [Template],
    text: &str,
    offset: usize,
) -> Vec<&'a Template> {
    let context = context_of(text, offset);
    templates
        .iter()
        .filter(|template| offered(template, context))
        .collect()
}

/// Short human-readable description of a template list.
///
/// A template is restricted when it is not offered in every context the
/// editor can report. An empty context list counts as restricted because the
/// template can never expand.
pub fn summary(templates: &[Template]) -> String {
    let restricted = templates
        .iter()
        .filter(|template| {
            !ALL_CONTEXTS
                .iter()
                .all(|context| offered(template, context))
        })
        .count();
    format!(
        "{} template(s): {} context-restricted",
        templates.len(),
        restricted
    )
}

/// Split the right side of a declaration into abbreviation and contexts.
fn split_contexts(declaration: &str) -> (&str, Vec<String>) {
    if declaration.ends_with(']') {
        if let Some((abbreviation, list)) = declaration.rsplit_once('[') {
            let contexts = list[..list.len() - 1]
                .split(',')
                .map(str::trim)
                .filter(|context| !context.is_empty())
                .map(str::to_string)
                .collect();
            return (abbreviation.trim(), contexts);
        }
    }
    (
        declaration,
        ALL_CONTEXTS
            .iter()
            .map(|context| (*context).to_string())
            .collect(),
    )
}

/// End of the line comment starting at `start`, excluding its newline.
fn line_comment_end(chars: &[char], start: usize) -> usize {
    let mut end = start + 2;
    while end < chars.len() && chars[end] != '\n' {
        end += 1;
    }
    end
}

/// End of the block comment starting at `start`, after its matching `*/`.
///
/// Kotlin allows nested block comments, so the scan tracks depth. An unclosed
/// comment runs to the end of the text.
fn block_comment_end(chars: &[char], start: usize) -> usize {
    let mut depth = 1usize;
    let mut index = start + 2;
    while index < chars.len() {
        if chars[index] == '/' && chars.get(index + 1) == Some(&'*') {
            depth += 1;
            index += 2;
        } else if chars[index] == '*' && chars.get(index + 1) == Some(&'/') {
            depth -= 1;
            index += 2;
            if depth == 0 {
                return index;
            }
        } else {
            index += 1;
        }
    }
    chars.len()
}

/// End of the string literal starting at `start`, after its closing quote.
///
/// A backslash escapes the next character, so an escaped quote does not end
/// the literal. An unclosed literal runs to the end of the text.
fn string_end(chars: &[char], start: usize) -> usize {
    let mut index = start + 1;
    let mut escaped = false;
    while index < chars.len() {
        let ch = chars[index];
        index += 1;
        if escaped {
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == '"' {
            return index;
        }
    }
    chars.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn template(name: &str, contexts: &[&str]) -> Template {
        Template {
            name: name.to_string(),
            abbreviation: name.to_string(),
            contexts: contexts.iter().map(|context| context.to_string()).collect(),
        }
    }

    #[test]
    fn context_of_code() {
        assert_eq!(context_of("val x = 1", 4), "code");
    }

    #[test]
    fn context_of_line_comment() {
        let text = "val x = 1 // note";
        assert_eq!(context_of(text, 14), "comment");
    }

    #[test]
    fn context_of_block_comment() {
        let text = "val /* note */ x";
        assert_eq!(context_of(text, 8), "comment");
    }

    #[test]
    fn context_of_string() {
        let text = "val s = \"hi\"";
        assert_eq!(context_of(text, 10), "string");
    }

    #[test]
    fn context_of_string_with_escaped_quote() {
        let text = "val s = \"a\\\"b\"";
        assert_eq!(context_of(text, 11), "string");
        assert_eq!(context_of(text, 12), "string");
    }

    #[test]
    fn parse_with_contexts() {
        let templates = parse("todo = TODO: $x$ [comment,code]");
        assert_eq!(templates.len(), 1);
        assert_eq!(templates[0].name, "todo");
        assert_eq!(templates[0].abbreviation, "TODO: $x$");
        assert_eq!(templates[0].contexts, vec!["comment", "code"]);
    }

    #[test]
    fn parse_default_all() {
        let templates = parse("todo = TODO: $x$");
        assert_eq!(templates[0].contexts, vec!["code", "comment", "string"]);
    }

    #[test]
    fn parse_dedupes_by_name_and_sorts() {
        let templates = parse("zeta = z\nbeta = b\nalpha = a\nbeta = again");
        let names: Vec<&str> = templates
            .iter()
            .map(|template| template.name.as_str())
            .collect();
        assert_eq!(names, vec!["alpha", "beta", "zeta"]);
        // The first declaration of a duplicated name wins.
        assert_eq!(templates[1].abbreviation, "b");
    }

    #[test]
    fn offered_true_and_false() {
        let comment_only = template("todo", &["comment"]);
        assert!(offered(&comment_only, "comment"));
        assert!(!offered(&comment_only, "code"));
    }

    #[test]
    fn applicable_in_comment() {
        let templates = vec![
            template("any", &["code", "comment", "string"]),
            template("comment-only", &["comment"]),
            template("code-only", &["code"]),
        ];
        let names: Vec<&str> = applicable(&templates, "// note", 3)
            .iter()
            .map(|template| template.name.as_str())
            .collect();
        assert_eq!(names, vec!["any", "comment-only"]);
    }

    #[test]
    fn applicable_in_code_excludes_comment_only() {
        let templates = vec![
            template("any", &["code", "comment", "string"]),
            template("comment-only", &["comment"]),
            template("code-only", &["code"]),
        ];
        let names: Vec<&str> = applicable(&templates, "val x = 1", 4)
            .iter()
            .map(|template| template.name.as_str())
            .collect();
        assert_eq!(names, vec!["any", "code-only"]);
    }

    #[test]
    fn summary_counts_restricted_templates() {
        let templates = vec![
            template("all", &["code", "comment", "string"]),
            template("comment", &["comment"]),
            template("string", &["string"]),
        ];
        assert_eq!(summary(&templates), "3 template(s): 2 context-restricted");
    }

    #[test]
    fn empty_inputs() {
        assert_eq!(context_of("", 0), "code");
        assert!(parse("").is_empty());
        assert!(applicable(&[], "", 0).is_empty());
        assert_eq!(summary(&[]), "0 template(s): 0 context-restricted");
    }
}
