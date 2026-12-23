//! Navigation arguments for a destination.
//!
//! Navigation graphs declare typed arguments on a destination, and the
//! runtime delivers them as a bundle of raw strings. This module owns both
//! sides of that contract: parsing `<argument>` declarations, parsing bundle
//! text, coercing each value to its declared type, and describing what a
//! destination expects. Keeping the rules in one place means the graph editor
//! and the deploy path cannot disagree about them.

/// One declared navigation argument.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Argument {
    pub name: String,
    pub ty: String,
    pub default: Option<String>,
    pub nullable: bool,
}

/// Parse one `<argument .../>` declaration.
///
/// Returns `None` when the tag has no name or no `app:argType`: such an
/// argument cannot be delivered or type-checked, so callers should skip it.
/// A trailing `?` on the type (or `app:nullable="true"`) marks the argument
/// nullable. `android:defaultValue="@null"` means "no default" rather than the
/// literal string `@null`.
pub fn parse_argument(text: &str) -> Option<Argument> {
    let pairs = scan_pairs(text);
    let name = attribute(&pairs, "android:name")?.to_string();
    let declared = attribute(&pairs, "app:argType")?;

    // Android expresses nullability either in the type (`string[]?`) or as a
    // separate attribute; normalize both into one flag and keep the bare type.
    let (ty, mut nullable) = match declared.strip_suffix('?') {
        Some(base) => (base.to_string(), true),
        None => (declared.to_string(), false),
    };
    if attribute(&pairs, "app:nullable") == Some("true") {
        nullable = true;
    }

    let default = match attribute(&pairs, "android:defaultValue") {
        Some("@null") | None => None,
        Some(value) => Some(value.to_string()),
    };

    Some(Argument {
        name,
        ty,
        default,
        nullable,
    })
}

/// Parse bundle text such as `id=42 title="Hi there" flag=true`.
///
/// Quotes group values that contain spaces; the quotes themselves are
/// delimiters and are not part of the value.
pub fn parse_bundle(text: &str) -> Vec<(String, String)> {
    scan_pairs(text)
}

/// Coerce one raw bundle value to the argument's declared type.
///
/// `integer` and `long` share `i64` because the nav bundle stores both as
/// 64-bit. Strings pass through untouched, so quotes the caller typed stay
/// part of the value, matching what Android delivers. Arrays arrive comma
/// separated; every element is kept, trimmed, in order.
pub fn typed_value(argument: &Argument, raw: &str) -> Result<String, String> {
    match argument.ty.as_str() {
        "integer" | "long" => raw
            .trim()
            .parse::<i64>()
            .map(|value| value.to_string())
            .map_err(|_| invalid_value(argument, raw)),
        "boolean" => match raw.trim() {
            "true" | "false" => Ok(raw.trim().to_string()),
            _ => Err(invalid_value(argument, raw)),
        },
        "string" => Ok(raw.to_string()),
        ty if ty.ends_with("[]") => {
            let items: Vec<&str> = raw.split(',').map(str::trim).collect();
            Ok(items.join(", "))
        }
        // References and other custom types are opaque to this layer.
        _ => Ok(raw.to_string()),
    }
}

/// Deliver a bundle to a destination's arguments.
///
/// Values come from the bundle first, then the declared default, then `null`
/// for nullable arguments. A required argument (no default, not nullable)
/// that is missing, or any value that fails its type, is an error. Bundle keys
/// that no argument declares are ignored: extras may be shared across
/// destinations. The result follows argument order, not bundle order.
pub fn deliver(
    args: &[Argument],
    bundle: &[(String, String)],
) -> Result<Vec<(String, String)>, String> {
    let mut delivered = Vec::with_capacity(args.len());

    for argument in args {
        let raw = bundle
            .iter()
            .find(|(name, _)| name == &argument.name)
            .map(|(_, value)| value.as_str());

        let value = match raw {
            Some(raw) => typed_value(argument, raw)?,
            None => match &argument.default {
                Some(default) => typed_value(argument, default)?,
                None if argument.nullable => "null".to_string(),
                None => {
                    return Err(format!("missing required argument '{}'", argument.name));
                }
            },
        };

        delivered.push((argument.name.clone(), value));
    }

    Ok(delivered)
}

/// Render the `adb am start` style argument list for a destination.
///
/// Each line is `destination:name type value`, with `?` standing in for an
/// argument that has no default so the caller can see it must be supplied.
pub fn safe_args(destination: &str, args: &[Argument]) -> Vec<String> {
    args.iter()
        .map(|argument| {
            let value = argument.default.as_deref().unwrap_or("?");
            format!(
                "{}:{} {} {}",
                destination, argument.name, argument.ty, value
            )
        })
        .collect()
}

/// One-line description such as `3 argument(s): 1 integer, 1 string`.
///
/// Types are counted in first-seen order so the line mirrors declaration order.
pub fn summary(args: &[Argument]) -> String {
    let mut counts: Vec<(&str, usize)> = Vec::new();
    for argument in args {
        match counts
            .iter_mut()
            .find(|(ty, _)| *ty == argument.ty.as_str())
        {
            Some((_, count)) => *count += 1,
            None => counts.push((argument.ty.as_str(), 1)),
        }
    }

    let types = counts
        .iter()
        .map(|(ty, count)| format!("{} {}", count, ty))
        .collect::<Vec<_>>()
        .join(", ");

    if types.is_empty() {
        format!("{} argument(s):", args.len())
    } else {
        format!("{} argument(s): {}", args.len(), types)
    }
}

/// Parse `name=value` pairs, quoted or bare, from XML attributes or bundle text.
fn scan_pairs(text: &str) -> Vec<(String, String)> {
    let bytes = text.as_bytes();
    let mut pairs = Vec::new();
    let mut cursor = 0;

    while cursor < bytes.len() {
        if !is_name_start(bytes[cursor]) {
            cursor += 1;
            continue;
        }

        let name_start = cursor;
        while cursor < bytes.len() && is_name_char(bytes[cursor]) {
            cursor += 1;
        }
        let name = &text[name_start..cursor];

        // Both XML attributes and user-typed bundles allow spaces around '='.
        let mut equals = cursor;
        while equals < bytes.len() && bytes[equals].is_ascii_whitespace() {
            equals += 1;
        }
        if equals >= bytes.len() || bytes[equals] != b'=' {
            // A bare word (the tag name, for example): resume after it.
            continue;
        }

        let mut value_start = equals + 1;
        while value_start < bytes.len() && bytes[value_start].is_ascii_whitespace() {
            value_start += 1;
        }
        if value_start >= bytes.len() {
            break;
        }

        if bytes[value_start] == b'"' || bytes[value_start] == b'\'' {
            let quote = bytes[value_start];
            let start = value_start + 1;
            let mut end = start;
            while end < bytes.len() && bytes[end] != quote {
                end += 1;
            }
            pairs.push((name.to_string(), text[start..end].to_string()));
            // An unterminated quote consumes the rest of the text.
            cursor = if end < bytes.len() { end + 1 } else { end };
        } else {
            let start = value_start;
            let mut end = start;
            while end < bytes.len() && !bytes[end].is_ascii_whitespace() {
                end += 1;
            }
            pairs.push((name.to_string(), text[start..end].to_string()));
            cursor = end;
        }
    }

    pairs
}

/// First value for `key`; duplicate attributes follow XML's first-wins rule.
fn attribute<'a>(pairs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    pairs
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value.as_str())
}

fn is_name_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_'
}

fn is_name_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b':' | b'-' | b'_' | b'.')
}

fn invalid_value(argument: &Argument, raw: &str) -> String {
    format!(
        "argument '{}': '{}' is not a valid {}",
        argument.name, raw, argument.ty
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arg(name: &str, ty: &str, default: Option<&str>, nullable: bool) -> Argument {
        Argument {
            name: name.to_string(),
            ty: ty.to_string(),
            default: default.map(str::to_string),
            nullable,
        }
    }

    #[test]
    fn parses_integer_argument_with_default() {
        let parsed = parse_argument(
            r#"<argument android:name="id" app:argType="integer" android:defaultValue="0"/>"#,
        )
        .expect("declaration should parse");
        assert_eq!(parsed.name, "id");
        assert_eq!(parsed.ty, "integer");
        assert_eq!(parsed.default.as_deref(), Some("0"));
        assert!(!parsed.nullable);
    }

    #[test]
    fn parses_nullable_string_array_type() {
        let parsed = parse_argument(r#"<argument android:name="tags" app:argType="string[]?"/>"#)
            .expect("declaration should parse");
        assert_eq!(parsed.ty, "string[]");
        assert!(parsed.nullable);
        assert_eq!(parsed.default, None);
    }

    #[test]
    fn parses_nullable_attribute_flag() {
        let parsed = parse_argument(
            r#"<argument android:name="title" app:argType="string" app:nullable="true"/>"#,
        )
        .expect("declaration should parse");
        assert_eq!(parsed.ty, "string");
        assert!(parsed.nullable);
    }

    #[test]
    fn null_default_clears_the_default() {
        let parsed = parse_argument(
            r#"<argument android:name="id" app:argType="integer" android:defaultValue="@null"/>"#,
        )
        .expect("declaration should parse");
        assert_eq!(parsed.default, None);
    }

    #[test]
    fn parses_quoted_bundle_values() {
        let bundle = parse_bundle(r#"id=42 title="Hi there" flag=true"#);
        assert_eq!(
            bundle,
            vec![
                ("id".to_string(), "42".to_string()),
                ("title".to_string(), "Hi there".to_string()),
                ("flag".to_string(), "true".to_string()),
            ]
        );
    }

    #[test]
    fn types_integer_values() {
        let id = arg("id", "integer", None, false);
        assert_eq!(typed_value(&id, "42"), Ok("42".to_string()));
        assert!(typed_value(&id, "forty-two").is_err());
    }

    #[test]
    fn types_boolean_values() {
        let flag = arg("flag", "boolean", None, false);
        assert_eq!(typed_value(&flag, "true"), Ok("true".to_string()));
        assert!(typed_value(&flag, "yes").is_err());
    }

    #[test]
    fn delivers_typed_values_in_argument_order() {
        let args = [
            arg("id", "integer", Some("0"), false),
            arg("title", "string", None, true),
        ];
        let bundle = vec![
            ("title".to_string(), "Hello".to_string()),
            ("id".to_string(), "7".to_string()),
        ];
        assert_eq!(
            deliver(&args, &bundle),
            Ok(vec![
                ("id".to_string(), "7".to_string()),
                ("title".to_string(), "Hello".to_string()),
            ])
        );
    }

    #[test]
    fn deliver_uses_defaults_and_null_for_missing_values() {
        let args = [
            arg("id", "integer", Some("0"), false),
            arg("subtitle", "string", None, true),
        ];
        assert_eq!(
            deliver(&args, &[]),
            Ok(vec![
                ("id".to_string(), "0".to_string()),
                ("subtitle".to_string(), "null".to_string()),
            ])
        );
    }

    #[test]
    fn deliver_rejects_missing_required_argument() {
        let args = [arg("id", "integer", None, false)];
        let error = deliver(&args, &[]).expect_err("required argument is missing");
        assert!(error.contains("id"), "unexpected error: {error}");
    }

    #[test]
    fn deliver_rejects_bad_type() {
        let args = [arg("id", "integer", None, false)];
        let bundle = vec![("id".to_string(), "not-a-number".to_string())];
        assert!(deliver(&args, &bundle).is_err());
    }

    #[test]
    fn renders_safe_args_for_a_destination() {
        let args = [
            arg("id", "integer", Some("0"), false),
            arg("title", "string", None, false),
        ];
        assert_eq!(
            safe_args("detail", &args),
            vec![
                "detail:id integer 0".to_string(),
                "detail:title string ?".to_string(),
            ]
        );
    }

    #[test]
    fn summarizes_argument_types() {
        let args = [
            arg("id", "integer", None, false),
            arg("title", "string", None, false),
            arg("flag", "boolean", None, false),
        ];
        assert_eq!(
            summary(&args),
            "3 argument(s): 1 integer, 1 string, 1 boolean"
        );
    }
}
