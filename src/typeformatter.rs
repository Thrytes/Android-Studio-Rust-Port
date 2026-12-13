//! LLDB type formatters for native collections.
//!
//! A debugger formatter teaches LLDB how to show a C++ type: a summary
//! template such as `size=${var.size}` plus a list of fields to expand as
//! children. This module parses the `type summary add` commands that ship in
//! fixtures, applies a formatter to raw field/value pairs, and rebuilds the
//! command for display.
//!
//! Standalone by design: it uses only `std` and no crate-level helpers, so it
//! can be compiled as its own crate root (`rustc --test src/typeformatter.rs`).

/// One parsed `type summary add` formatter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Formatter {
    pub ty: String,
    pub summary: String,
    /// Field names to show, in the order configured on the command line.
    pub children: Vec<String>,
}

/// Parse `type summary add` lines into formatters, sorted by type.
///
/// Accepts both `--children` and its `-c` shorthand, and both `-s` and
/// `--summary` for the template. Lines that are not summary commands (blank
/// lines, comments) are ignored.
pub fn parse(text: &str) -> Vec<Formatter> {
    let mut formatters: Vec<Formatter> = text
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                // Blank lines and comments are fixture layout, not commands.
                return None;
            }
            parse_line(line)
        })
        .collect();
    // Sorted so two fixtures that list the same formatters in different order
    // produce identical output.
    formatters.sort_by(|a, b| a.ty.cmp(&b.ty));
    formatters
}

/// Apply a formatter to raw `(field, value)` pairs.
///
/// Returns the expanded summary and the logical children lines. A placeholder
/// whose field is absent expands to `?` rather than failing, matching how LLDB
/// degrades when a member cannot be read.
pub fn apply(formatter: &Formatter, raw: &[(String, String)]) -> (String, Vec<String>) {
    (
        expand(&formatter.summary, raw),
        logical_children(raw, &formatter.children),
    )
}

/// `field = value` lines for each requested field that the raw data carries.
pub fn logical_children(raw: &[(String, String)], fields: &[String]) -> Vec<String> {
    fields
        .iter()
        .filter_map(|field| {
            lookup(raw, field).map(|value| format!("{field} = {value}"))
        })
        .collect()
}

/// Rebuild the `type summary add` command for a formatter.
pub fn add_command(formatter: &Formatter) -> String {
    let mut command = format!(
        "type summary add -s \"{}\" {}",
        escape(&formatter.summary),
        formatter.ty
    );
    if !formatter.children.is_empty() {
        command.push_str(" --children ");
        command.push_str(&formatter.children.join(", "));
    }
    command
}

/// One-line inventory such as `2 formatter(s): com.app.Container, com.app.Item`.
pub fn summary(formatters: &[Formatter]) -> String {
    let mut text = format!("{} formatter(s)", formatters.len());
    if !formatters.is_empty() {
        let types: Vec<&str> = formatters.iter().map(|f| f.ty.as_str()).collect();
        text.push_str(": ");
        text.push_str(&types.join(", "));
    }
    text
}

/// Parse a single non-empty command line into a formatter.
fn parse_line(line: &str) -> Option<Formatter> {
    let tokens = tokenize(line);
    if tokens.len() < 3 || tokens[0] != "type" || tokens[1] != "summary" || tokens[2] != "add" {
        return None;
    }

    let mut ty = String::new();
    let mut summary = String::new();
    let mut children = Vec::new();

    let mut index = 3;
    while index < tokens.len() {
        match tokens[index].as_str() {
            "-s" | "--summary" => {
                index += 1;
                if let Some(template) = tokens.get(index) {
                    summary = template.clone();
                }
            }
            "--children" | "-c" => {
                // Children are a comma list; they may arrive as one quoted
                // token or as several bare tokens.
                index += 1;
                while index < tokens.len() && !tokens[index].starts_with('-') {
                    push_children(&mut children, &tokens[index]);
                    index += 1;
                }
                // Re-examine the token that ended the list: it may be another
                // option we understand.
                continue;
            }
            token if token.starts_with("--children=") => {
                push_children(&mut children, &token["--children=".len()..]);
            }
            token if token.starts_with('-') => {
                // Unknown option: ignore it rather than misreading it as a type.
            }
            token => {
                if ty.is_empty() {
                    ty = token.to_string();
                }
            }
        }
        index += 1;
    }

    if ty.is_empty() {
        return None;
    }
    Some(Formatter {
        ty,
        summary,
        children,
    })
}

/// Split a comma-separated child list into field names.
fn push_children(children: &mut Vec<String>, text: &str) {
    for field in text.split(',') {
        let field = field.trim();
        if !field.is_empty() {
            children.push(field.to_string());
        }
    }
}

/// Replace every `${var.field}` placeholder in `template`.
fn expand(template: &str, raw: &[(String, String)]) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some(start) = rest.find("${var.") {
        out.push_str(&rest[..start]);
        let after = &rest[start + "${var.".len()..];
        match after.find('}') {
            Some(end) => {
                out.push_str(lookup(raw, &after[..end]).unwrap_or("?"));
                rest = &after[end + 1..];
            }
            None => {
                // Unterminated placeholder: keep the text as written so a
                // malformed fixture is visible instead of silently dropped.
                out.push_str(&rest[start..]);
                return out;
            }
        }
    }
    out.push_str(rest);
    out
}

/// First value stored under `field`.
fn lookup<'a>(raw: &'a [(String, String)], field: &str) -> Option<&'a str> {
    raw.iter()
        .find(|(name, _)| name == field)
        .map(|(_, value)| value.as_str())
}

/// Quote a summary so a shell-style command line round-trips.
fn escape(summary: &str) -> String {
    summary.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Split a command line on whitespace while honouring single and double quotes.
fn tokenize(line: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;

    for ch in line.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        match quote {
            Some(q) => {
                if ch == '\\' && q == '"' {
                    escaped = true;
                } else if ch == q {
                    quote = None;
                } else {
                    current.push(ch);
                }
            }
            None => {
                if ch == '"' || ch == '\'' {
                    quote = Some(ch);
                } else if ch.is_whitespace() {
                    if !current.is_empty() {
                        tokens.push(std::mem::take(&mut current));
                    }
                } else {
                    current.push(ch);
                }
            }
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw() -> Vec<(String, String)> {
        vec![
            ("size".to_string(), "3".to_string()),
            ("items".to_string(), "7".to_string()),
        ]
    }

    fn container() -> Formatter {
        Formatter {
            ty: "com.app.Container".to_string(),
            summary: "size=${var.size}".to_string(),
            children: vec!["size".to_string(), "items".to_string()],
        }
    }

    #[test]
    fn parses_one_formatter() {
        let parsed = parse(
            "type summary add -s \"size=${var.size}\" com.app.Container --children size, items\n",
        );
        assert_eq!(parsed, vec![container()]);
    }

    #[test]
    fn parses_two_sorted_by_type() {
        let parsed = parse(
            "type summary add -s \"count=${var.count}\" com.app.Item --children count\n\
             type summary add -s \"size=${var.size}\" com.app.Container --children size, items\n",
        );
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].ty, "com.app.Container");
        assert_eq!(parsed[1].ty, "com.app.Item");
    }

    #[test]
    fn parses_children_with_c_shorthand() {
        let parsed = parse(
            "type summary add -s \"size=${var.size}\" com.app.Container -c \"size, items\"\n",
        );
        assert_eq!(parsed[0].children, vec!["size", "items"]);
    }

    #[test]
    fn apply_substitutes_summary() {
        let (text, children) = apply(&container(), &raw());
        assert_eq!(text, "size=3");
        assert_eq!(children, vec!["size = 3", "items = 7"]);
    }

    #[test]
    fn apply_marks_missing_field() {
        let (text, children) = apply(&container(), &[]);
        assert_eq!(text, "size=?");
        assert!(children.is_empty());
    }

    #[test]
    fn logical_children_follow_requested_order() {
        let fields = vec![
            "items".to_string(),
            "size".to_string(),
            "missing".to_string(),
        ];
        assert_eq!(
            logical_children(&raw(), &fields),
            vec!["items = 7", "size = 3"]
        );
    }

    #[test]
    fn rebuilds_add_command() {
        assert_eq!(
            add_command(&container()),
            "type summary add -s \"size=${var.size}\" com.app.Container --children size, items"
        );
    }

    #[test]
    fn summarizes_formatters() {
        let formatters = vec![
            container(),
            Formatter {
                ty: "com.app.Item".to_string(),
                summary: "count=${var.count}".to_string(),
                children: vec!["count".to_string()],
            },
        ];
        assert_eq!(
            summary(&formatters),
            "2 formatter(s): com.app.Container, com.app.Item"
        );
    }

    #[test]
    fn handles_empty_text() {
        assert!(parse("").is_empty());
        assert_eq!(summary(&[]), "0 formatter(s)");
    }
}
