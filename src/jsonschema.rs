//! JSON schema assistance: property completion and simple validation.
//!
//! The editor only needs a small subset of JSON Schema: the `properties`
//! object (for completion) and the `required` array (for hints). A full schema
//! crate would be a heavy dependency for that, so this module scans the text
//! with a tiny tokenizer and reads just those constructs. Documents are paired
//! `(property, value)` lists, which keeps validation independent from how the
//! JSON editor stores its text.

/// One lexical item that matters for the schema subset.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Token {
    /// Decoded string content, without the surrounding quotes.
    Str(String),
    /// Structural character: `{`, `}`, `[`, `]`, `:` or `,`.
    Punct(char),
}

/// Property names and their declared types from `"properties"`.
///
/// Nested property objects are allowed; only the first `"type"` at the
/// property's own level is used. The result is sorted by property name.
pub fn parse_schema(text: &str) -> Vec<(String, String)> {
    let tokens = tokenize(text);
    let mut schema = Vec::new();
    let mut index = 0;

    while index < tokens.len() {
        if as_str(&tokens, index) == Some("properties")
            && is_punct(&tokens, index + 1, ':')
            && is_punct(&tokens, index + 2, '{')
        {
            index = parse_properties(&tokens, index + 2, &mut schema);
            continue;
        }
        index += 1;
    }

    schema.sort();
    schema
}

/// Names listed in every `"required": [...]` array, sorted and deduplicated.
pub fn required_fields(text: &str) -> Vec<String> {
    let tokens = tokenize(text);
    let mut fields = Vec::new();
    let mut index = 0;

    while index < tokens.len() {
        if as_str(&tokens, index) == Some("required")
            && is_punct(&tokens, index + 1, ':')
            && is_punct(&tokens, index + 2, '[')
        {
            let mut cursor = index + 3;
            let mut depth = 0usize;
            while let Some(token) = tokens.get(cursor) {
                match token {
                    // Nested arrays are not part of the subset, but skipping
                    // them keeps a malformed schema from swallowing entries.
                    Token::Punct('[') => depth += 1,
                    Token::Punct(']') if depth == 0 => {
                        cursor += 1;
                        break;
                    }
                    Token::Punct(']') => depth = depth.saturating_sub(1),
                    Token::Str(value) if depth == 0 => fields.push(value.clone()),
                    _ => {}
                }
                cursor += 1;
            }
            index = cursor;
            continue;
        }
        index += 1;
    }

    fields.sort();
    fields.dedup();
    fields
}

/// Property names that start with `prefix`, ignoring case, sorted.
pub fn completions(schema: &[(String, String)], prefix: &str) -> Vec<String> {
    let prefix = prefix.to_lowercase();
    let mut names: Vec<String> = schema
        .iter()
        .filter(|(name, _)| name.to_lowercase().starts_with(&prefix))
        .map(|(name, _)| name.clone())
        .collect();
    names.sort();
    names
}

/// Check one textual value against a schema type.
///
/// Values arrive as the editor sees them, so surrounding whitespace is
/// ignored. Strings accept anything (one pair of quotes is trimmed first);
/// arrays and objects are recognized by their opening bracket only, because
/// this helper validates a type name, not the full JSON grammar.
pub fn validate_value(ty: &str, value: &str) -> bool {
    let value = value.trim();
    match ty {
        "string" => true,
        "integer" => value.parse::<i64>().is_ok(),
        "number" => value.parse::<f64>().is_ok(),
        "boolean" => matches!(value, "true" | "false"),
        "array" => value.starts_with('['),
        "object" => value.starts_with('{'),
        "null" => value == "null",
        // An unknown type cannot be satisfied; report it rather than passing.
        _ => false,
    }
}

/// Validate a document's `(property, value)` pairs against the schema.
///
/// Returns one message per unknown property or wrong type, ordered by
/// property name so the editor can show a stable list.
pub fn validate(schema: &[(String, String)], document: &[(String, String)]) -> Vec<String> {
    let mut errors: Vec<(String, String)> = Vec::new();

    for (name, value) in document {
        match schema.iter().find(|(property, _)| property == name) {
            None => errors.push((name.clone(), format!("unknown property {name}"))),
            Some((_, ty)) => {
                if !validate_value(ty, value) {
                    errors.push((
                        name.clone(),
                        format!("{name}: expected {ty}, got \"{}\"", unquote(value)),
                    ));
                }
            }
        }
    }

    errors.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    errors.into_iter().map(|(_, message)| message).collect()
}

/// One-line description such as `3 property(ies): age integer, name string`.
pub fn summary(schema: &[(String, String)]) -> String {
    let mut properties: Vec<&(String, String)> = schema.iter().collect();
    properties.sort_by(|a, b| a.0.cmp(&b.0));
    let listed: Vec<String> = properties
        .iter()
        .map(|(name, ty)| format!("{name} {ty}"))
        .collect();
    format!("{} property(ies): {}", schema.len(), listed.join(", "))
        .trim_end()
        .to_string()
}

/// Split the text into strings and structural punctuation.
fn tokenize(text: &str) -> Vec<Token> {
    let bytes = text.as_bytes();
    let mut tokens = Vec::new();
    let mut index = 0;

    while index < bytes.len() {
        match bytes[index] {
            b'"' => {
                let (value, next) = scan_string(text, index);
                tokens.push(Token::Str(value));
                index = next;
            }
            b'{' | b'}' | b'[' | b']' | b':' | b',' => {
                tokens.push(Token::Punct(bytes[index] as char));
                index += 1;
            }
            _ => index += 1,
        }
    }

    tokens
}

/// Decode one quoted string starting at `start`; returns it and the index
/// just past the closing quote. An unterminated string consumes the rest.
fn scan_string(text: &str, start: usize) -> (String, usize) {
    let mut value = String::new();
    let mut escaped = false;

    for (offset, character) in text[start + 1..].char_indices() {
        if escaped {
            match character {
                'n' => value.push('\n'),
                't' => value.push('\t'),
                'r' => value.push('\r'),
                other => value.push(other),
            }
            escaped = false;
            continue;
        }
        match character {
            '\\' => escaped = true,
            '"' => return (value, start + 1 + offset + 1),
            other => value.push(other),
        }
    }

    (value, text.len())
}

/// Read the entries of a `"properties": { ... }` object, returning the index
/// just past its closing brace.
fn parse_properties(tokens: &[Token], open: usize, out: &mut Vec<(String, String)>) -> usize {
    let mut index = open + 1;

    loop {
        match tokens.get(index) {
            None => return index,
            Some(Token::Punct('}')) => return index + 1,
            Some(Token::Str(name)) => {
                if is_punct(tokens, index + 1, ':') && is_punct(tokens, index + 2, '{') {
                    let (ty, next) = parse_type_object(tokens, index + 2);
                    if let Some(ty) = ty {
                        out.push((name.clone(), ty));
                    }
                    index = next;
                    if is_punct(tokens, index, ',') {
                        index += 1;
                    }
                    continue;
                }
                index += 1;
            }
            Some(_) => index += 1,
        }
    }
}

/// Find `"type": "..."` at the top level of one property object.
///
/// Braces and brackets are tracked so a nested object or array cannot supply
/// the type by accident.
fn parse_type_object(tokens: &[Token], open: usize) -> (Option<String>, usize) {
    let mut ty = None;
    let mut depth = 0usize;
    let mut index = open + 1;

    while let Some(token) = tokens.get(index) {
        match token {
            Token::Punct('{') | Token::Punct('[') => depth += 1,
            Token::Punct('}') if depth == 0 => return (ty, index + 1),
            Token::Punct('}') | Token::Punct(']') => depth = depth.saturating_sub(1),
            Token::Str(key) if depth == 0 && key == "type" => {
                if is_punct(tokens, index + 1, ':') {
                    if let Some(value) = as_str(tokens, index + 2) {
                        ty = Some(value.to_string());
                        index += 3;
                        continue;
                    }
                }
            }
            _ => {}
        }
        index += 1;
    }

    (ty, index)
}

fn as_str(tokens: &[Token], index: usize) -> Option<&str> {
    match tokens.get(index) {
        Some(Token::Str(value)) => Some(value.as_str()),
        _ => None,
    }
}

fn is_punct(tokens: &[Token], index: usize, punct: char) -> bool {
    matches!(tokens.get(index), Some(Token::Punct(found)) if *found == punct)
}

/// Strip one pair of surrounding double quotes for display.
fn unquote(value: &str) -> &str {
    let value = value.trim();
    if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
        &value[1..value.len() - 1]
    } else {
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCHEMA: &str = r#"{
        "type": "object",
        "properties": {
            "name": { "type": "string" },
            "age": { "type": "integer" }
        },
        "required": ["name"]
    }"#;

    #[test]
    fn parses_two_properties_sorted() {
        assert_eq!(
            parse_schema(SCHEMA),
            vec![
                ("age".to_string(), "integer".to_string()),
                ("name".to_string(), "string".to_string()),
            ]
        );
    }

    #[test]
    fn empty_properties_yield_nothing() {
        assert!(parse_schema(r#"{"properties": {}}"#).is_empty());
        assert!(parse_schema("{}").is_empty());
        assert!(parse_schema("").is_empty());
    }

    #[test]
    fn required_fields_are_sorted() {
        assert_eq!(
            required_fields(r#"{"required": ["b", "a"]}"#),
            vec!["a".to_string(), "b".to_string()]
        );
        assert!(required_fields("{}").is_empty());
    }

    #[test]
    fn completions_filter_by_prefix_and_list_all() {
        let schema = parse_schema(SCHEMA);
        assert_eq!(completions(&schema, "A"), vec!["age".to_string()]);
        assert_eq!(
            completions(&schema, ""),
            vec!["age".to_string(), "name".to_string()]
        );
        assert!(completions(&schema, "zzz").is_empty());
    }

    #[test]
    fn validate_value_accepts_each_type() {
        assert!(validate_value("string", "\"hello\""));
        assert!(validate_value("integer", "-42"));
        assert!(validate_value("number", "3.14"));
        assert!(validate_value("boolean", "true"));
        assert!(validate_value("array", "[1, 2]"));
        assert!(validate_value("object", r#"{"a": 1}"#));
        assert!(validate_value("null", "null"));
    }

    #[test]
    fn validate_value_rejects_bad_values() {
        assert!(!validate_value("integer", "abc"));
        assert!(!validate_value("number", "abc"));
        assert!(!validate_value("boolean", "yes"));
        assert!(!validate_value("array", "1"));
        assert!(!validate_value("object", "[]"));
        assert!(!validate_value("null", "nil"));
        assert!(!validate_value("missing", "anything"));
    }

    #[test]
    fn validate_reports_unknown_and_wrong_type() {
        let schema = parse_schema(SCHEMA);
        let errors = validate(
            &schema,
            &[
                ("zzz".to_string(), "1".to_string()),
                ("age".to_string(), "abc".to_string()),
            ],
        );
        assert_eq!(
            errors,
            vec![
                "age: expected integer, got \"abc\"".to_string(),
                "unknown property zzz".to_string(),
            ]
        );
    }

    #[test]
    fn validate_accepts_a_matching_document() {
        let schema = parse_schema(SCHEMA);
        let document = [
            ("name".to_string(), "\"Rust Studio\"".to_string()),
            ("age".to_string(), "7".to_string()),
        ];
        assert!(validate(&schema, &document).is_empty());
        assert!(validate(&schema, &[]).is_empty());
    }

    #[test]
    fn summary_lists_properties_sorted() {
        let schema = vec![
            ("name".to_string(), "string".to_string()),
            ("tags".to_string(), "array".to_string()),
            ("age".to_string(), "integer".to_string()),
        ];
        assert_eq!(
            summary(&schema),
            "3 property(ies): age integer, name string, tags array"
        );
        assert_eq!(summary(&[]), "0 property(ies):");
    }
}
