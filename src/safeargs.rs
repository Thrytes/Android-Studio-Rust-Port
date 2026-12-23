//! Safe Args generated API support.
//!
//! The Safe Args Gradle plugin turns each navigation `<action>` into a Kotlin
//! factory: `fun actionHomeToDetail(id: Int, title: String): NavDirections`
//! inside `HomeFragmentDirections`. Tooling that wants to jump from such a
//! factory to the action and argument declarations it came from has to read
//! that generated text back. This module does exactly that: parse the factory
//! signatures into [`Directions`], convert a method name to the navigation id,
//! and render the matching `<action>` / `<argument>` XML.
//!
//! Parsing is text based and never panics. Anything unrecognized is skipped
//! rather than guessed, because a wrong jump target is worse than no target.

/// One generated Directions entry: an action method and its arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Directions {
    pub class: String,
    /// Directions method name, for example `actionHomeToDetail`.
    pub action: String,
    /// Declared parameters as `(name, kotlin type)`, in source order.
    pub arguments: Vec<(String, String)>,
}

/// Parse every `fun action...(...)` factory in generated Directions text.
///
/// The class name comes from the surrounding `class X` declaration. Results
/// are sorted by action so callers get a stable catalog regardless of source
/// order. Text without any factory yields an empty list.
pub fn parse_directions(text: &str) -> Vec<Directions> {
    let class = class_name(text);
    let mut directions = Vec::new();
    let mut cursor = 0;

    // Walk factory by factory. The cursor always lands on a char boundary:
    // every offset below comes from `find` or from ASCII keyword lengths.
    while let Some(found) = text[cursor..].find("fun ") {
        let after_fun = cursor + found + "fun ".len();
        let rest = &text[after_fun..];
        let Some(open) = rest.find('(') else {
            break;
        };
        let action = rest[..open].trim().to_string();
        let after_open = &rest[open + 1..];
        let Some(close) = matching_paren(after_open) else {
            break;
        };
        let arguments = parse_parameters(&after_open[..close]);
        directions.push(Directions {
            class: class.clone(),
            action,
            arguments,
        });
        cursor = after_fun + open + 1 + close + 1;
    }

    directions.sort_by(|left, right| left.action.cmp(&right.action));
    directions
}

/// Convert a Directions method name to its navigation id.
///
/// `actionHomeToDetail` becomes `home_to_detail`: the `action` prefix is
/// dropped and the remaining camelCase is snake_cased. A method without the
/// prefix, or with nothing after it, is not an action and returns `None`.
pub fn action_id(method: &str) -> Option<String> {
    let rest = method.strip_prefix("action")?;
    if rest.is_empty() {
        return None;
    }
    Some(snake_case(rest))
}

/// Render the navigation `<action>` declaration for a Directions entry.
///
/// The id is the action id with the conventional `action_` prefix, and the
/// destination is that id's last segment (`home_to_detail` -> `detail`).
pub fn nav_xml_action(directions: &Directions) -> String {
    let id = action_id_or_method(&directions.action);
    let destination = id.rsplit('_').next().unwrap_or(id.as_str());
    format!(r#"<action android:id="@+id/action_{id}" app:destination="@id/{destination}"/>"#)
}

/// Render one `<argument>` declaration per Directions argument.
pub fn args_xml(directions: &Directions) -> Vec<String> {
    directions
        .arguments
        .iter()
        .map(|(name, ty)| {
            format!(
                r#"<argument android:name="{name}" app:argType="{}"/>"#,
                arg_type(ty)
            )
        })
        .collect()
}

/// Find the Directions entry generated for `method`.
pub fn resolve<'a>(directions: &'a [Directions], method: &str) -> Option<&'a Directions> {
    directions.iter().find(|entry| entry.action == method)
}

/// One-line catalog description such as
/// `2 direction(s): home_to_detail (2 argument(s)), home_to_profile (4 argument(s))`.
pub fn summary(directions: &[Directions]) -> String {
    let described: Vec<String> = directions
        .iter()
        .map(|entry| {
            format!(
                "{} ({} argument(s))",
                action_id_or_method(&entry.action),
                entry.arguments.len()
            )
        })
        .collect();

    if described.is_empty() {
        format!("{} direction(s):", directions.len())
    } else {
        format!(
            "{} direction(s): {}",
            directions.len(),
            described.join(", ")
        )
    }
}

/// Class name after the first `class` keyword, or empty when there is none.
fn class_name(text: &str) -> String {
    let Some(found) = text.find("class ") else {
        return String::new();
    };
    let rest = &text[found + "class ".len()..];
    rest.split(|c: char| c.is_whitespace() || matches!(c, '(' | '{' | ':' | '<'))
        .next()
        .unwrap_or("")
        .to_string()
}

/// Index of the `)` that closes an already-open parameter list.
///
/// Default values may contain calls (`id: Int = compute(1)`), so nesting is
/// counted instead of taking the first `)`.
fn matching_paren(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (index, c) in text.char_indices() {
        match c {
            '(' => depth += 1,
            ')' if depth == 0 => return Some(index),
            ')' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// Parse a Kotlin parameter list into `(name, type)` pairs.
fn parse_parameters(text: &str) -> Vec<(String, String)> {
    split_top_level(text, ',')
        .into_iter()
        .filter_map(parse_parameter)
        .collect()
}

/// Parse one `name: Type = default` parameter.
///
/// Modifiers such as `vararg` are dropped; only the last word before the colon
/// is the parameter name. A default value is not part of the declared type.
fn parse_parameter(parameter: &str) -> Option<(String, String)> {
    let colon = top_level_index(parameter, ':')?;
    let name = parameter[..colon].split_whitespace().last()?;
    if name.is_empty() {
        return None;
    }

    let declared = &parameter[colon + 1..];
    let declared = match top_level_index(declared, '=') {
        Some(equals) => &declared[..equals],
        None => declared,
    };
    let ty = declared.trim();
    if ty.is_empty() {
        return None;
    }

    Some((name.to_string(), ty.to_string()))
}

/// Split on `separator`, ignoring separators inside `<>`, `()`, `[]` or `{}`.
fn split_top_level(text: &str, separator: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0;

    for (index, c) in text.char_indices() {
        match c {
            '<' | '(' | '[' | '{' => depth += 1,
            '>' | ')' | ']' | '}' => depth = depth.saturating_sub(1),
            c if c == separator && depth == 0 => {
                parts.push(&text[start..index]);
                start = index + c.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);
    parts
}

/// First `needle` outside brackets. `::` is a reference operator, not a split.
fn top_level_index(text: &str, needle: char) -> Option<usize> {
    let mut depth = 0usize;
    let mut previous = None;

    for (index, c) in text.char_indices() {
        match c {
            '<' | '(' | '[' | '{' => depth += 1,
            '>' | ')' | ']' | '}' => depth = depth.saturating_sub(1),
            c if c == needle && depth == 0 => {
                let double_colon =
                    needle == ':' && (previous == Some(':') || text[index + 1..].starts_with(':'));
                if !double_colon {
                    return Some(index);
                }
            }
            _ => {}
        }
        previous = Some(c);
    }
    None
}

/// camelCase/acronym run to snake_case: `HomeToDetail` -> `home_to_detail`.
fn snake_case(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len() + 4);

    for (index, c) in chars.iter().copied().enumerate() {
        if c.is_uppercase() && !out.is_empty() {
            let previous = chars[index - 1];
            let next = chars.get(index + 1).copied();
            // A word starts after lower/digit, or at the last capital of an
            // acronym so `HTTPServer` splits as `HTTP` | `Server`.
            let boundary = previous.is_lowercase()
                || previous.is_numeric()
                || (previous.is_uppercase() && next.is_some_and(|n| n.is_lowercase()));
            if boundary {
                out.push('_');
            }
        }
        out.extend(c.to_lowercase());
    }
    out
}

/// Navigation id for a method, falling back to the whole name when it has no
/// `action` prefix. XML rendering still needs an id, and a readable fallback
/// beats an empty attribute.
fn action_id_or_method(method: &str) -> String {
    action_id(method).unwrap_or_else(|| snake_case(method))
}

/// Android `app:argType` for a Kotlin type.
///
/// Nullability (`String?`) has no XML equivalent and is dropped. Unknown types
/// fall back to their lowercased name: without the fully qualified class there
/// is no faithful `reference` value to emit, so the name stays recognizable.
fn arg_type(kotlin: &str) -> String {
    let base = kotlin.trim().trim_end_matches('?');
    match base {
        "Int" => "integer".to_string(),
        "String" => "string".to_string(),
        "Boolean" => "boolean".to_string(),
        "Long" => "long".to_string(),
        "Float" => "float".to_string(),
        "Double" => "double".to_string(),
        other => other.to_lowercase(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
class HomeFragmentDirections private constructor() {
    companion object {
        fun actionHomeToDetail(id: Int, title: String): NavDirections =
            NavDirections(R.id.action_home_to_detail, bundleOf("id" to id, "title" to title))

        fun actionHomeToProfile(score: Float, ratio: Double, enabled: Boolean, stamp: Long): NavDirections =
            NavDirections(R.id.action_home_to_profile, bundleOf())
    }
}
"#;

    #[test]
    fn parses_two_directions_in_action_order() {
        let parsed = parse_directions(SAMPLE);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].class, "HomeFragmentDirections");
        assert_eq!(parsed[0].action, "actionHomeToDetail");
        assert_eq!(
            parsed[0].arguments,
            vec![
                ("id".to_string(), "Int".to_string()),
                ("title".to_string(), "String".to_string()),
            ]
        );
        assert_eq!(parsed[1].action, "actionHomeToProfile");
        assert_eq!(parsed[1].arguments.len(), 4);
    }

    #[test]
    fn maps_kotlin_types_to_arg_types() {
        let parsed = parse_directions(SAMPLE);
        let types: Vec<String> = parsed[1]
            .arguments
            .iter()
            .map(|(_, ty)| arg_type(ty))
            .collect();
        assert_eq!(types, vec!["float", "double", "boolean", "long"]);
    }

    #[test]
    fn keeps_nullable_types_but_drops_defaults() {
        let text = "class DetailFragmentDirections { companion object { \
                    fun actionDetailToEdit(id: Int = 0, note: String? = null): NavDirections } }";
        let parsed = parse_directions(text);
        assert_eq!(
            parsed[0].arguments,
            vec![
                ("id".to_string(), "Int".to_string()),
                ("note".to_string(), "String?".to_string()),
            ]
        );
    }

    #[test]
    fn converts_action_methods_to_ids() {
        assert_eq!(
            action_id("actionHomeToDetail"),
            Some("home_to_detail".to_string())
        );
        assert_eq!(
            action_id("actionHTTPServer"),
            Some("http_server".to_string())
        );
        assert_eq!(
            action_id("actionDetail2Edit"),
            Some("detail2_edit".to_string())
        );
    }

    #[test]
    fn rejects_methods_without_action_prefix() {
        assert_eq!(action_id("navigateHome"), None);
        assert_eq!(action_id("action"), None);
    }

    #[test]
    fn renders_nav_action_xml() {
        let parsed = parse_directions(SAMPLE);
        assert_eq!(
            nav_xml_action(&parsed[0]),
            r#"<action android:id="@+id/action_home_to_detail" app:destination="@id/detail"/>"#
        );
    }

    #[test]
    fn renders_args_xml() {
        let parsed = parse_directions(SAMPLE);
        assert_eq!(
            args_xml(&parsed[0]),
            vec![
                r#"<argument android:name="id" app:argType="integer"/>"#,
                r#"<argument android:name="title" app:argType="string"/>"#,
            ]
        );
    }

    #[test]
    fn resolves_found_and_missing_methods() {
        let parsed = parse_directions(SAMPLE);
        assert_eq!(
            resolve(&parsed, "actionHomeToProfile").map(|entry| entry.arguments.len()),
            Some(4)
        );
        assert!(resolve(&parsed, "actionMissing").is_none());
    }

    #[test]
    fn summarizes_directions() {
        let parsed = parse_directions(SAMPLE);
        assert_eq!(
            summary(&parsed),
            "2 direction(s): home_to_detail (2 argument(s)), home_to_profile (4 argument(s))"
        );
    }

    #[test]
    fn empty_text_has_no_directions() {
        assert!(parse_directions("").is_empty());
        assert_eq!(summary(&[]), "0 direction(s):");
    }
}
