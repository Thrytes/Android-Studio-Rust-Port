//! Debugger object renderers.
//!
//! A renderer gives a debugger class (for example a custom container) a logical
//! display: a template such as `Container {size}` plus the field names it
//! shows. The raw fields stay next to the rendered display, so the underlying
//! values remain reachable even when the display hides them.

/// One configured object renderer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Renderer {
    pub class: String,
    pub display: String,
    pub fields: Vec<String>,
}

/// Parse renderer configuration lines.
///
/// Each line has the shape
/// `com.app.Container -> "Container {size}": size, items`:
/// the class, the quoted display template, then the fields the display uses.
/// Malformed lines are skipped instead of failing the whole configuration.
pub fn parse(text: &str) -> Vec<Renderer> {
    let mut renderers: Vec<Renderer> = text.lines().filter_map(parse_line).collect();
    // Stable sort keeps configuration order for duplicate classes.
    renderers.sort_by(|a, b| a.class.cmp(&b.class));
    renderers
}

fn parse_line(line: &str) -> Option<Renderer> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }
    let (class, rest) = line.split_once("->")?;
    let class = class.trim();
    if class.is_empty() {
        return None;
    }
    let rest = rest.trim();
    let (display, fields) = match rest.strip_prefix('"') {
        Some(quoted) => {
            let end = quoted.find('"')?;
            let remainder = quoted[end + 1..].trim_start();
            (quoted[..end].to_string(), remainder.strip_prefix(':')?)
        }
        None => {
            // Tolerate an unquoted template: split at the last colon so a
            // display may itself contain one.
            let (display, fields) = rest.rsplit_once(':')?;
            (display.trim().to_string(), fields)
        }
    };
    Some(Renderer {
        class: class.to_string(),
        display,
        fields: split_fields(fields),
    })
}

/// Comma-separated field list, empty entries dropped.
fn split_fields(text: &str) -> Vec<String> {
    text.split(',')
        .map(str::trim)
        .filter(|field| !field.is_empty())
        .map(str::to_string)
        .collect()
}

/// Render `renderer.display`, substituting `{field}` from `raw`.
///
/// A placeholder with no matching raw field becomes `?`, so a stale display
/// configuration stays visible instead of silently dropping text.
pub fn render(renderer: &Renderer, raw: &[(String, String)]) -> String {
    let mut out = String::new();
    let mut rest = renderer.display.as_str();
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after.find('}') {
            Some(close) => {
                match raw_access(raw, &after[..close]) {
                    Some(value) => out.push_str(value),
                    None => out.push('?'),
                }
                rest = &after[close + 1..];
            }
            None => {
                // Unclosed brace: keep the remaining text literal.
                out.push_str(&rest[open..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// Field names requested by the display configuration.
pub fn raw_fields(renderer: &Renderer) -> &[String] {
    &renderer.fields
}

/// Look up a raw field value by name.
pub fn raw_access<'a>(raw: &'a [(String, String)], field: &str) -> Option<&'a str> {
    raw.iter()
        .find(|(name, _)| name == field)
        .map(|(_, value)| value.as_str())
}

/// The renderer configured for `class`, if any.
pub fn matching<'a>(renderers: &'a [Renderer], class: &str) -> Option<&'a Renderer> {
    renderers.iter().find(|renderer| renderer.class == class)
}

/// One-line count for the renderer list, e.g.
/// `2 renderer(s): com.app.A, com.app.B`.
pub fn summary(renderers: &[Renderer]) -> String {
    if renderers.is_empty() {
        // No trailing colon when there is nothing to list.
        return "0 renderer(s)".to_string();
    }
    let classes: Vec<&str> = renderers
        .iter()
        .map(|renderer| renderer.class.as_str())
        .collect();
    format!("{} renderer(s): {}", renderers.len(), classes.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONFIG: &str = "com.app.Container -> \"Container {size}\": size, items";

    fn raw() -> Vec<(String, String)> {
        vec![
            ("size".to_string(), "3".to_string()),
            ("items".to_string(), "[a, b]".to_string()),
        ]
    }

    #[test]
    fn parses_one_renderer() {
        let renderers = parse(CONFIG);
        assert_eq!(renderers.len(), 1);
        assert_eq!(renderers[0].class, "com.app.Container");
        assert_eq!(renderers[0].display, "Container {size}");
        assert_eq!(renderers[0].fields, vec!["size", "items"]);
        assert_eq!(raw_fields(&renderers[0]), &["size", "items"]);
    }

    #[test]
    fn parse_sorts_by_class() {
        let text = "com.app.Z -> \"Z {x}\": x\ncom.app.A -> \"A {y}\": y";
        let renderers = parse(text);
        let classes: Vec<&str> = renderers
            .iter()
            .map(|renderer| renderer.class.as_str())
            .collect();
        assert_eq!(classes, vec!["com.app.A", "com.app.Z"]);
    }

    #[test]
    fn render_replaces_fields() {
        let renderer = Renderer {
            class: "com.app.Container".to_string(),
            display: "Container {size}: {items} ({size})".to_string(),
            fields: vec!["size".to_string(), "items".to_string()],
        };
        assert_eq!(render(&renderer, &raw()), "Container 3: [a, b] (3)");
    }

    #[test]
    fn render_missing_field_is_question_mark() {
        let renderer = Renderer {
            class: "com.app.Container".to_string(),
            display: "Container {size} {missing}".to_string(),
            fields: vec!["size".to_string(), "missing".to_string()],
        };
        assert_eq!(render(&renderer, &raw()), "Container 3 ?");
    }

    #[test]
    fn raw_access_finds_and_misses() {
        assert_eq!(raw_access(&raw(), "items"), Some("[a, b]"));
        assert_eq!(raw_access(&raw(), "missing"), None);
    }

    #[test]
    fn matching_finds_class_and_misses() {
        let renderers = parse(CONFIG);
        assert_eq!(
            matching(&renderers, "com.app.Container").map(|renderer| renderer.class.as_str()),
            Some("com.app.Container")
        );
        assert!(matching(&renderers, "com.app.Other").is_none());
    }

    #[test]
    fn summary_lists_classes() {
        let renderers = parse("com.app.B -> \"B {x}\": x\ncom.app.A -> \"A {y}\": y");
        assert_eq!(summary(&renderers), "2 renderer(s): com.app.A, com.app.B");
    }

    #[test]
    fn empty_input_has_no_renderers() {
        let renderers = parse("");
        assert!(renderers.is_empty());
        assert_eq!(summary(&renderers), "0 renderer(s)");
    }
}
