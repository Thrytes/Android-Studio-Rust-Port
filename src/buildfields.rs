//! Typed Gradle `buildConfigField` entries.
//!
//! The build editor lets a user declare constants such as `API_URL` and then
//! reference them from Kotlin as `BuildConfig.API_URL`. This module owns the
//! text side of that: it reads existing declarations from either the Kotlin
//! DSL or Groovy build scripts, re-emits them, builds the reference, and
//! checks a declaration before it is written back.
//!
//! It is deliberately standalone: only `std` is used, so the file also
//! compiles as its own crate root, and nothing here may panic on user input -
//! malformed declarations are skipped or reported as errors.

/// One typed constant, e.g. `String API_URL = "https://x"`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildField {
    pub name: String,
    pub ty: String,
    pub value: String,
}

/// Type names Gradle accepts for generated BuildConfig fields.
const TYPES: [&str; 6] = ["String", "int", "boolean", "long", "float", "double"];

/// The DSL call whose arguments we understand in both script flavours.
const CALL: &str = "buildConfigField";

/// Collect every `buildConfigField` declaration in `text`, sorted by name.
///
/// Both `buildConfigField("String", "API_URL", "\"https://x\"")` and
/// `buildConfigField 'int', 'TIMEOUT', '30'` are accepted. Declarations with
/// fewer than three string arguments are skipped rather than guessed at.
pub fn parse(text: &str) -> Vec<BuildField> {
    let mut fields = Vec::new();
    let mut rest = text;
    while let Some(index) = rest.find(CALL) {
        rest = &rest[index + CALL.len()..];
        // Bound each call by the next one so a malformed declaration cannot
        // steal the arguments of its neighbour.
        let end = rest.find(CALL).unwrap_or(rest.len());
        if let Some(field) = parse_arguments(&rest[..end]) {
            fields.push(field);
        }
        rest = &rest[end..];
    }
    // Sorted so the editor list and summaries are stable regardless of the
    // order declarations happen to appear in the build script.
    fields.sort_by(|left, right| left.name.cmp(&right.name));
    fields
}

/// Render a field as a Kotlin DSL line.
pub fn generate(field: &BuildField) -> String {
    format!(
        "buildConfigField(\"{}\", \"{}\", \"{}\")",
        escape(&field.ty),
        escape(&field.name),
        escape(&field.value)
    )
}

/// The Kotlin expression that reads the generated constant.
pub fn reference(field: &BuildField) -> String {
    format!("BuildConfig.{}", field.name)
}

/// Check a declaration before it is written into a build script.
pub fn validate(field: &BuildField) -> Result<(), String> {
    if !TYPES.contains(&field.ty.as_str()) {
        return Err(format!(
            "unsupported type '{}': expected one of {}",
            field.ty,
            TYPES.join(", ")
        ));
    }
    if !is_upper_snake(&field.name) {
        return Err(format!(
            "invalid name '{}': expected UPPER_SNAKE, e.g. API_URL",
            field.name
        ));
    }
    if field.value.is_empty() {
        return Err(format!("field '{}' has an empty value", field.name));
    }
    Ok(())
}

/// Insert `line` after the 0-based `index` line, keeping the line endings.
fn insert_after_line(text: &str, index: usize, line: &str) -> String {
    let mut out = String::with_capacity(text.len() + line.len() + 2);
    for (current, raw) in text.split_inclusive('\n').enumerate() {
        out.push_str(raw);
        if current != index {
            continue;
        }
        if raw.ends_with("\r\n") {
            out.push_str(line);
            out.push_str("\r\n");
        } else if raw.ends_with('\n') {
            out.push_str(line);
            out.push('\n');
        } else {
            // Last line had no newline: keep the old text and add one.
            out.push('\n');
            out.push_str(line);
        }
    }
    out
}

/// Add one validated declaration to a build script.
///
/// The line goes after the last existing `buildConfigField` so the list stays
/// together, or right after the `defaultConfig {` opening line when there is
/// none. The file's indentation and line endings are reused. A field already
/// declared by name is refused instead of duplicated.
pub fn add(text: &str, field: &BuildField) -> Result<String, String> {
    validate(field)?;
    if parse(text)
        .iter()
        .any(|existing| existing.name == field.name)
    {
        return Err(format!("field '{}' is already declared", field.name));
    }
    let declaration = generate(field);

    if let Some((index, line)) = text
        .lines()
        .enumerate()
        .filter(|(_, line)| line.contains(CALL))
        .last()
    {
        let indent = &line[..line.len() - line.trim_start().len()];
        return Ok(insert_after_line(
            text,
            index,
            &format!("{indent}{declaration}"),
        ));
    }

    if let Some((index, line)) = text
        .lines()
        .enumerate()
        .find(|(_, line)| line.trim_start().starts_with("defaultConfig") && line.contains('{'))
    {
        let indent = format!("{}    ", &line[..line.len() - line.trim_start().len()]);
        return Ok(insert_after_line(
            text,
            index,
            &format!("{indent}{declaration}"),
        ));
    }

    Err("no defaultConfig { } block or existing buildConfigField to extend".to_string())
}

/// A previewed field addition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// Build script with the declaration added.
    pub text: String,
    /// Kotlin expression that reads the constant.
    pub reference: String,
    /// `summary` of the fields in `text`.
    pub summary: String,
}

/// Preview adding `field` and the reference it enables.
pub fn plan(text: &str, field: &BuildField) -> Result<Plan, String> {
    let text = add(text, field)?;
    Ok(Plan {
        reference: reference(field),
        summary: summary(&parse(&text)),
        text,
    })
}

/// One-line description of the field list, e.g.
/// `2 field(s): API_URL String, TIMEOUT int`.
pub fn summary(fields: &[BuildField]) -> String {
    // The empty case drops the colon so the line does not end in a separator.
    if fields.is_empty() {
        return "0 field(s)".to_string();
    }
    let listed: Vec<String> = fields
        .iter()
        .map(|field| format!("{} {}", field.name, field.ty))
        .collect();
    format!("{} field(s): {}", fields.len(), listed.join(", "))
}

/// True for identifiers like `API_URL` or `VERSION2`.
fn is_upper_snake(name: &str) -> bool {
    let mut chars = name.chars();
    // BuildConfig names are Java identifiers, so they must start with a
    // letter; we additionally require uppercase to keep the style uniform.
    matches!(chars.next(), Some(first) if first.is_ascii_uppercase())
        && chars.all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_')
}

/// Escape text for a double-quoted Kotlin string literal.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            other => out.push(other),
        }
    }
    out
}

/// Read the first three string literals of a call as type, name and value.
fn parse_arguments(text: &str) -> Option<BuildField> {
    let mut rest = text;
    let mut literals = Vec::with_capacity(3);
    while literals.len() < 3 {
        let (literal, tail) = next_literal(rest)?;
        literals.push(literal);
        rest = tail;
    }
    let mut literals = literals.into_iter();
    Some(BuildField {
        ty: literals.next()?,
        name: literals.next()?,
        value: literals.next()?,
    })
}

/// Find and read the next single- or double-quoted literal in `text`.
fn next_literal(text: &str) -> Option<(String, &str)> {
    let index = text.find(['"', '\''])?;
    read_quoted(&text[index..])
}

/// Read one quoted literal, returning its unescaped content and the tail.
///
/// `text` must start with the opening quote. Standard escapes are decoded;
/// anything else keeps the escaped character, which is good enough for build
/// constants (a `\u` escape is preserved as text rather than mis-decoded).
fn read_quoted(text: &str) -> Option<(String, &str)> {
    let quote = text.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let mut value = String::new();
    let mut escaped = false;
    for (index, ch) in text.char_indices().skip(1) {
        if escaped {
            value.push(match ch {
                'n' => '\n',
                't' => '\t',
                'r' => '\r',
                other => other,
            });
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == quote {
            // Slice at the closing quote's byte index plus its width so
            // multi-byte content before it is never split.
            return Some((value, &text[index + ch.len_utf8()..]));
        } else {
            value.push(ch);
        }
    }
    // Unterminated literal: the declaration is malformed, so give up.
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(name: &str, ty: &str, value: &str) -> BuildField {
        BuildField {
            name: name.to_string(),
            ty: ty.to_string(),
            value: value.to_string(),
        }
    }

    #[test]
    fn parse_kts_two_fields_sorted() {
        let text = r#"
            buildConfigField("int", "TIMEOUT", "30")
            buildConfigField("String", "API_URL", "\"https://x\"")
        "#;
        let fields = parse(text);
        assert_eq!(
            fields,
            vec![
                field("API_URL", "String", "\"https://x\""),
                field("TIMEOUT", "int", "30"),
            ]
        );
    }

    #[test]
    fn parse_groovy() {
        let fields = parse("buildConfigField 'int', 'TIMEOUT', '30'");
        assert_eq!(fields, vec![field("TIMEOUT", "int", "30")]);
    }

    #[test]
    fn generate_line() {
        let line = generate(&field("API_URL", "String", "\"https://x\""));
        assert_eq!(
            line,
            r#"buildConfigField("String", "API_URL", "\"https://x\"")"#
        );
        // Parsing what we generate must give the same field back.
        assert_eq!(
            parse(&line),
            vec![field("API_URL", "String", "\"https://x\"")]
        );
    }

    #[test]
    fn reference_expression() {
        assert_eq!(
            reference(&field("API_URL", "String", "x")),
            "BuildConfig.API_URL"
        );
    }

    #[test]
    fn validate_ok() {
        assert_eq!(
            validate(&field("API_URL", "String", "\"https://x\"")),
            Ok(())
        );
        assert_eq!(validate(&field("TIMEOUT", "int", "30")), Ok(()));
        assert_eq!(validate(&field("DEBUG", "boolean", "true")), Ok(()));
    }

    #[test]
    fn validate_bad_type() {
        let error = validate(&field("API_URL", "string", "x")).unwrap_err();
        assert!(error.contains("unsupported type"), "{error}");
    }

    #[test]
    fn validate_bad_name() {
        for name in ["apiUrl", "API-URL", "1_API", ""] {
            let error = validate(&field(name, "String", "x")).unwrap_err();
            assert!(error.contains("invalid name"), "{name}: {error}");
        }
    }

    #[test]
    fn summary_lists_name_and_type() {
        let fields = vec![
            field("API_URL", "String", "x"),
            field("TIMEOUT", "int", "30"),
        ];
        assert_eq!(summary(&fields), "2 field(s): API_URL String, TIMEOUT int");
    }

    #[test]
    fn empty_input() {
        assert!(parse("").is_empty());
        assert!(parse("android { defaultConfig { } }").is_empty());
        assert_eq!(summary(&[]), "0 field(s)");
    }

    #[test]
    fn add_extends_the_existing_declaration_list() {
        let text = "android {\n    defaultConfig {\n        buildConfigField(\"int\", \"TIMEOUT\", \"30\")\n    }\n}\n";
        let updated = add(text, &field("API_URL", "String", "\"https://x\"")).unwrap();
        assert!(updated.contains(
            "        buildConfigField(\"int\", \"TIMEOUT\", \"30\")\n        buildConfigField(\"String\", \"API_URL\", \"\\\"https://x\\\"\")\n"
        ));
        assert_eq!(parse(&updated).len(), 2);
    }

    #[test]
    fn add_uses_default_config_when_no_field_exists() {
        let text = "android {\n    defaultConfig {\n        minSdk = 24\n    }\n}\n";
        let updated = add(text, &field("DEBUG", "boolean", "true")).unwrap();
        assert!(updated.contains(
            "    defaultConfig {\n        buildConfigField(\"boolean\", \"DEBUG\", \"true\")\n        minSdk = 24\n"
        ));
    }

    #[test]
    fn add_keeps_crlf_and_a_missing_final_newline() {
        let text = "android {\r\n    defaultConfig {\r\n    }\r\n}";
        let updated = add(text, &field("FLAG", "boolean", "false")).unwrap();
        assert!(updated.contains(
            "    defaultConfig {\r\n        buildConfigField(\"boolean\", \"FLAG\", \"false\")\r\n"
        ));
    }

    #[test]
    fn add_refuses_duplicates_bad_fields_and_a_missing_block() {
        let text = "android {\n    defaultConfig {\n        buildConfigField(\"int\", \"TIMEOUT\", \"30\")\n    }\n}\n";
        assert!(add(text, &field("TIMEOUT", "int", "60")).is_err());
        assert!(add(text, &field("bad", "int", "1")).is_err());
        assert!(add(text, &field("X", "Date", "1")).is_err());
        assert!(add("android {\n}\n", &field("X", "int", "1")).is_err());
    }

    #[test]
    fn plan_returns_the_text_reference_and_summary() {
        let text = "android {\n    defaultConfig {\n    }\n}\n";
        let preview = plan(text, &field("API_URL", "String", "\"x\"")).unwrap();
        assert_eq!(preview.reference, "BuildConfig.API_URL");
        assert_eq!(preview.summary, "1 field(s): API_URL String");
        assert!(preview.text.contains("buildConfigField"));
        assert!(plan("android {\n}\n", &field("X", "int", "1")).is_err());
    }
}
