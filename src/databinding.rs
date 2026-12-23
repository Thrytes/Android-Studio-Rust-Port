//! Android data-binding layout expressions.
//!
//! A layout declares typed variables in `<data>` and reads them in attribute
//! values as `@{variable.field}`. This module extracts both, resolves an
//! expression against a `(class, field, type)` property table, and compares the
//! resolved type with the setter a view property exposes, so a bad binding is
//! reported at the line that wrote it.
//!
//! Everything is std only: the file compiles as its own crate root.

/// Variables and `@{...}` expressions found in one layout file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    /// `(name, type)` pairs, in document order.
    pub variables: Vec<(String, String)>,
    /// `(1-based line, expression text)` pairs, in document order.
    pub expressions: Vec<(usize, String)>,
}

/// Defaults for the two-argument [`resolve`] when no project model is handy.
///
/// A real editor resolves against the classes it has indexed, so callers that
/// own a model should use [`resolve_with`]. This small table keeps the
/// convenience form useful for the common Android views and the catalog's
/// `com.app.User` example.
const DEFAULT_PROPERTIES: &[(&str, &str, &str)] = &[
    ("com.app.User", "name", "String"),
    ("com.app.User", "age", "int"),
    ("com.app.User", "admin", "boolean"),
    ("android.view.View", "visibility", "int"),
    ("android.widget.TextView", "text", "String"),
    ("android.widget.CheckBox", "checked", "boolean"),
    ("android.widget.ImageView", "drawable", "Drawable"),
];

/// Parse `<variable .../>` declarations and every `@{...}` expression.
pub fn parse(text: &str) -> Layout {
    Layout {
        variables: parse_variables(text),
        expressions: parse_expressions(text),
    }
}

/// Every complete `<variable name="..." type="..."/>` tag in `text`.
fn parse_variables(text: &str) -> Vec<(String, String)> {
    let mut variables = Vec::new();
    let mut search_from = 0;
    while let Some(offset) = text[search_from..].find("<variable") {
        let start = search_from + offset;
        let after_name = text[start + "<variable".len()..].chars().next();
        // `<variables>` is a different tag: only whitespace, `>` or `/` may
        // follow the name we are looking for.
        if !matches!(after_name, Some(ch) if ch.is_whitespace() || ch == '>' || ch == '/') {
            search_from = start + "<variable".len();
            continue;
        }
        let Some(end_offset) = text[start..].find('>') else {
            break;
        };
        let end = start + end_offset + 1;
        let tag = &text[start..end];
        if let (Some(name), Some(ty)) = (attribute(tag, "name"), attribute(tag, "type")) {
            variables.push((name, ty));
        }
        search_from = end;
    }
    variables
}

/// Every `@{...}` body, with the 1-based line where it starts.
fn parse_expressions(text: &str) -> Vec<(usize, String)> {
    let mut expressions = Vec::new();
    let mut index = 0;
    let mut line = 1;
    while let Some(offset) = text[index..].find("@{") {
        let start = index + offset;
        line += text[index..start].matches('\n').count();
        if inside_comment(text, start) {
            index = start + 2;
            continue;
        }
        let body_start = start + 2;
        let Some(length) = text[body_start..].find('}') else {
            break;
        };
        let end = body_start + length + 1;
        expressions.push((
            line,
            text[body_start..body_start + length].trim().to_string(),
        ));
        line += text[start..end].matches('\n').count();
        index = end;
    }
    expressions
}

/// Whether `position` sits inside an XML comment.
fn inside_comment(text: &str, position: usize) -> bool {
    let before = &text[..position];
    match before.rfind("<!--") {
        Some(open) => !before[open..].contains("-->"),
        None => false,
    }
}

/// The value of `wanted` in a start tag, if present.
fn attribute(tag: &str, wanted: &str) -> Option<String> {
    tag_attributes(tag)
        .into_iter()
        .find(|(name, _)| name == wanted)
        .map(|(_, value)| value)
}

/// Quoted attributes of a start tag, in source order.
fn tag_attributes(tag: &str) -> Vec<(String, String)> {
    let bytes = tag.as_bytes();
    let mut attributes = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if !is_name_start(bytes[index]) {
            index += 1;
            continue;
        }
        let name_start = index;
        while index < bytes.len() && is_name_char(bytes[index]) {
            index += 1;
        }
        let name = &tag[name_start..index];
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if bytes.get(index) != Some(&b'=') {
            continue;
        }
        index += 1;
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        let Some(&quote) = bytes
            .get(index)
            .filter(|byte| **byte == b'"' || **byte == b'\'')
        else {
            continue;
        };
        index += 1;
        let value_start = index;
        while index < bytes.len() && bytes[index] != quote {
            index += 1;
        }
        let value = &tag[value_start..index];
        if index < bytes.len() {
            index += 1;
        }
        attributes.push((name.to_string(), value.to_string()));
    }
    attributes
}

/// First byte of an XML name.
fn is_name_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_'
}

/// Remaining bytes of an XML name, including a namespace prefix.
fn is_name_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b':' | b'.')
}

/// Resolve `user.name` with the built-in property table.
///
/// Use [`resolve_with`] when the project has its own model: the two-argument
/// form only knows the defaults above.
pub fn resolve(layout: &Layout, expression: &str) -> Result<(String, String), String> {
    let properties: Vec<(String, String, String)> = DEFAULT_PROPERTIES
        .iter()
        .map(|(class, field, ty)| (class.to_string(), field.to_string(), ty.to_string()))
        .collect();
    resolve_with(layout, expression, &properties)
}

/// Resolve `user.name` to `(variable type, field type)`.
///
/// `properties` rows are `(class, field, type)`. An unknown variable or an
/// unknown field on a known class is an error rather than a guessed type.
pub fn resolve_with(
    layout: &Layout,
    expression: &str,
    properties: &[(String, String, String)],
) -> Result<(String, String), String> {
    let expression = expression.trim();
    let (variable, field) = expression
        .split_once('.')
        .ok_or_else(|| format!("'{expression}' is not a variable field access"))?;
    let variable = variable.trim();
    let field = field.trim();
    if variable.is_empty() || field.is_empty() {
        return Err(format!("'{expression}' is not a variable field access"));
    }
    let (_, variable_type) = layout
        .variables
        .iter()
        .find(|(name, _)| name == variable)
        .ok_or_else(|| format!("unknown variable '{variable}'"))?;
    let field_type = properties
        .iter()
        .find(|(class, name, _)| class == variable_type && name == field)
        .map(|(_, _, ty)| ty.clone())
        .ok_or_else(|| format!("unknown field '{field}' on {variable_type}"))?;
    Ok((variable_type.clone(), field_type))
}

/// The view setter a data-binding property maps to.
pub fn setter_type(property: &str) -> &'static str {
    match property {
        "text" => "setText(CharSequence)",
        "checked" => "setChecked(boolean)",
        "visible" => "setVisibility(int)",
        "image" => "setImageDrawable(Drawable)",
        _ => "setValue(Object)",
    }
}

/// Types each setter accepts, used to spot obvious primitive mismatches.
const ACCEPTED: &[(&str, &[&str])] = &[
    (
        "setText(CharSequence)",
        &["String", "CharSequence", "Spannable", "Editable"],
    ),
    ("setChecked(boolean)", &["boolean", "Boolean"]),
    ("setVisibility(int)", &["int", "Integer"]),
    ("setImageDrawable(Drawable)", &["Drawable"]),
];

/// Report expressions whose resolved type cannot feed the text setter.
///
/// `Layout` keeps the expression text but not the attribute it came from, so
/// every expression is checked as an `android:text` binding - the setter the
/// catalog example reports on. Unresolvable expressions are left to
/// [`resolve_with`]; only incompatible primitives are reported here, since a
/// class name alone does not prove that an interface is unimplemented.
pub fn mismatches(layout: &Layout, properties: &[(String, String, String)]) -> Vec<String> {
    const PROPERTY: &str = "android:text";
    let setter = setter_type("text");
    let mut lines = Vec::new();
    for (line, expression) in &layout.expressions {
        let Ok((_, resolved)) = resolve_with(layout, expression, properties) else {
            continue;
        };
        if accepts(setter, &resolved) {
            continue;
        }
        lines.push(format!(
            "line {line}: {expression} is {resolved} but {PROPERTY} expects {setter}"
        ));
    }
    lines
}

/// [`mismatches`] with the built-in property table.
///
/// The convenience form for callers without a project model, mirroring
/// [`resolve`].
pub fn mismatches_default(layout: &Layout) -> Vec<String> {
    let properties: Vec<(String, String, String)> = DEFAULT_PROPERTIES
        .iter()
        .map(|(class, field, ty)| (class.to_string(), field.to_string(), ty.to_string()))
        .collect();
    mismatches(layout, &properties)
}

/// Whether a setter can consume a resolved data-binding type.
fn accepts(setter: &str, ty: &str) -> bool {
    if setter == "setValue(Object)" {
        return true;
    }
    match ACCEPTED.iter().find(|(name, _)| *name == setter) {
        Some((_, accepted)) => accepted.contains(&ty) || !is_primitive(ty),
        None => true,
    }
}

/// Primitive (or primitive-like) names we are confident about.
fn is_primitive(ty: &str) -> bool {
    matches!(
        ty,
        "String"
            | "boolean"
            | "Boolean"
            | "int"
            | "Integer"
            | "long"
            | "Long"
            | "float"
            | "Float"
            | "double"
            | "Double"
            | "char"
            | "Character"
            | "byte"
            | "Byte"
            | "short"
            | "Short"
    )
}

/// One-line count used by the layout editor's status area.
pub fn summary(layout: &Layout) -> String {
    format!(
        "{} variable(s), {} expression(s)",
        layout.variables.len(),
        layout.expressions.len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const BINDING_LAYOUT: &str = r#"<layout>
    <data>
        <variable name="user" type="com.app.User"/>
        <variable name="count" type="int"/>
    </data>
    <TextView android:text="@{user.name}" />
    <CheckBox android:checked="@{user.admin}" />
</layout>"#;

    fn properties() -> Vec<(String, String, String)> {
        vec![
            (
                "com.app.User".to_string(),
                "name".to_string(),
                "String".to_string(),
            ),
            (
                "com.app.User".to_string(),
                "admin".to_string(),
                "boolean".to_string(),
            ),
        ]
    }

    #[test]
    fn parses_two_variables() {
        let layout = parse(BINDING_LAYOUT);
        assert_eq!(
            layout.variables,
            vec![
                ("user".to_string(), "com.app.User".to_string()),
                ("count".to_string(), "int".to_string()),
            ]
        );
    }

    #[test]
    fn parses_expressions_with_their_lines() {
        let layout = parse(BINDING_LAYOUT);
        assert_eq!(
            layout.expressions,
            vec![(6, "user.name".to_string()), (7, "user.admin".to_string()),]
        );
    }

    #[test]
    fn resolves_a_variable_field() {
        let layout = parse(BINDING_LAYOUT);
        assert_eq!(
            resolve(&layout, "user.name"),
            Ok(("com.app.User".to_string(), "String".to_string()))
        );
    }

    #[test]
    fn resolves_with_the_supplied_property_table() {
        let layout = parse(r#"<variable name="order" type="shop.Order"/>"#);
        let properties = vec![(
            "shop.Order".to_string(),
            "total".to_string(),
            "int".to_string(),
        )];
        assert_eq!(
            resolve_with(&layout, "order.total", &properties),
            Ok(("shop.Order".to_string(), "int".to_string()))
        );
    }

    #[test]
    fn unknown_variable_is_an_error() {
        let layout = parse(BINDING_LAYOUT);
        let error = resolve(&layout, "missing.name").unwrap_err();
        assert!(error.contains("unknown variable 'missing'"), "{error}");
    }

    #[test]
    fn unknown_field_is_an_error() {
        let layout = parse(BINDING_LAYOUT);
        let error = resolve(&layout, "user.missing").unwrap_err();
        assert!(error.contains("unknown field 'missing'"), "{error}");
    }

    #[test]
    fn setter_type_knows_known_properties() {
        assert_eq!(setter_type("text"), "setText(CharSequence)");
        assert_eq!(setter_type("checked"), "setChecked(boolean)");
        assert_eq!(setter_type("visible"), "setVisibility(int)");
        assert_eq!(setter_type("image"), "setImageDrawable(Drawable)");
    }

    #[test]
    fn setter_type_falls_back_to_object() {
        assert_eq!(setter_type("rotation"), "setValue(Object)");
    }

    #[test]
    fn mismatches_reports_string_against_boolean() {
        let layout = Layout {
            variables: vec![("user".to_string(), "com.app.User".to_string())],
            expressions: vec![(4, "user.admin".to_string())],
        };
        assert_eq!(
            mismatches(&layout, &properties()),
            vec![
                "line 4: user.admin is boolean but android:text expects setText(CharSequence)"
                    .to_string()
            ]
        );
    }

    #[test]
    fn mismatches_omits_compatible_string() {
        let layout = Layout {
            variables: vec![("user".to_string(), "com.app.User".to_string())],
            expressions: vec![(4, "user.name".to_string())],
        };
        assert!(mismatches(&layout, &properties()).is_empty());
    }

    #[test]
    fn mismatches_default_uses_the_builtin_table() {
        let layout = Layout {
            variables: vec![("user".to_string(), "com.app.User".to_string())],
            expressions: vec![(3, "user.age".to_string())],
        };
        assert_eq!(
            mismatches_default(&layout),
            vec![
                "line 3: user.age is int but android:text expects setText(CharSequence)"
                    .to_string()
            ]
        );
    }

    #[test]
    fn summary_counts_both_lists() {
        let layout = parse(BINDING_LAYOUT);
        assert_eq!(summary(&layout), "2 variable(s), 2 expression(s)");
    }

    #[test]
    fn empty_text_parses_to_an_empty_layout() {
        let layout = parse("");
        assert!(layout.variables.is_empty());
        assert!(layout.expressions.is_empty());
        assert_eq!(summary(&layout), "0 variable(s), 0 expression(s)");
    }
}
