//! Force return from method (catalog item RS-609).
//!
//! A debugger can replace a method's return value so the caller keeps running
//! as if the method had produced it. This module models that operation as
//! plain text: parse a `method -> value` request, render the runtime command,
//! classify the replacement value, and check what the caller observed.
//!
//! This module is deliberately self-contained (it has no `crate::` references),
//! so `rustc --test src/forcereturn.rs` can compile it as its own crate root.

/// A request to force `method` to return `value` (`None` means null).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReturnRequest {
    pub method: String,
    pub value: Option<String>,
}

/// Parses `com.app.Main.compute -> 42` into a request.
///
/// The arrow separates the method from the replacement value. A missing,
/// empty, or literal `null` value means the method should return null.
pub fn parse(text: &str) -> ReturnRequest {
    let (method, value) = match text.split_once("->") {
        Some((method, value)) => (method, Some(value)),
        None => (text, None),
    };
    let value = value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        // `-> null` is the same request as supplying no value at all.
        .filter(|value| *value != "null")
        // Quoted strings keep their quotes: the quotes carry the value's type.
        .map(str::to_string);
    ReturnRequest {
        method: method.trim().to_string(),
        value,
    }
}

/// Renders the runtime command for `request`.
pub fn command(request: &ReturnRequest) -> String {
    match &request.value {
        Some(value) => format!("force return {} {}", request.method, value),
        None => format!("force return {}", request.method),
    }
}

/// Classifies a replacement value as the runtime would type it.
pub fn typed(value: &str) -> &'static str {
    let value = value.trim();
    if value.is_empty() || value == "null" {
        return "null";
    }
    if value == "true" || value == "false" {
        return "boolean";
    }
    // Quotes are part of the literal, so a quoted value stays a string even
    // when its contents look numeric.
    if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
        return "string";
    }
    if value.parse::<i64>().is_ok() {
        return "int";
    }
    "unknown"
}

/// Whether the caller observed the value the request supplied.
///
/// A null request is satisfied by an empty observation or the literal `null`;
/// a supplied value must match exactly after trimming.
pub fn caller_receives(request: &ReturnRequest, observed: &str) -> bool {
    let observed = observed.trim();
    match &request.value {
        Some(value) => observed == value.trim(),
        None => observed.is_empty() || observed == "null",
    }
}

/// One-line description of the request: `method <= value (type)`.
pub fn summary(request: &ReturnRequest) -> String {
    match &request.value {
        Some(value) => format!("{} <= {} ({})", request.method, value, typed(value)),
        None => format!("{} <= null (null)", request.method),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_request(method: &str, value: Option<&str>) -> ReturnRequest {
        ReturnRequest {
            method: method.to_string(),
            value: value.map(str::to_string),
        }
    }

    #[test]
    fn parses_int_value() {
        let parsed = parse("com.app.Main.compute -> 42");
        assert_eq!(parsed, make_request("com.app.Main.compute", Some("42")));
    }

    #[test]
    fn parses_null_value() {
        let parsed = parse("com.app.Main.compute -> null");
        assert_eq!(parsed, make_request("com.app.Main.compute", None));
    }

    #[test]
    fn parses_quoted_string_value() {
        let parsed = parse("com.app.Main.name -> \"hi\"");
        assert_eq!(parsed, make_request("com.app.Main.name", Some("\"hi\"")));
    }

    #[test]
    fn empty_text_is_an_empty_null_request() {
        assert_eq!(parse(""), make_request("", None));
        assert_eq!(parse("   "), make_request("", None));
    }

    #[test]
    fn commands_int_value() {
        let request = parse("com.app.Main.compute -> 42");
        assert_eq!(command(&request), "force return com.app.Main.compute 42");
    }

    #[test]
    fn commands_null_value_without_payload() {
        let request = parse("com.app.Main.compute -> null");
        assert_eq!(command(&request), "force return com.app.Main.compute");
    }

    #[test]
    fn types_int_values() {
        assert_eq!(typed("42"), "int");
        assert_eq!(typed("-7"), "int");
    }

    #[test]
    fn types_boolean_values() {
        assert_eq!(typed("true"), "boolean");
        assert_eq!(typed("false"), "boolean");
    }

    #[test]
    fn types_string_values() {
        assert_eq!(typed("\"hi\""), "string");
        // Quotes decide the type even when the contents look numeric.
        assert_eq!(typed("\"42\""), "string");
    }

    #[test]
    fn types_null_values() {
        assert_eq!(typed("null"), "null");
        assert_eq!(typed(""), "null");
    }

    #[test]
    fn types_unknown_values() {
        assert_eq!(typed("com.app.Main"), "unknown");
    }

    #[test]
    fn caller_receives_supplied_value() {
        let request = parse("com.app.Main.compute -> 42");
        assert!(caller_receives(&request, "42"));
        assert!(!caller_receives(&request, "43"));
    }

    #[test]
    fn caller_receives_null_as_null_or_empty() {
        let request = parse("com.app.Main.compute -> null");
        assert!(caller_receives(&request, "null"));
        assert!(caller_receives(&request, ""));
        assert!(!caller_receives(&request, "0"));
    }

    #[test]
    fn summarizes_request() {
        let request = parse("com.app.Main.compute -> 42");
        assert_eq!(summary(&request), "com.app.Main.compute <= 42 (int)");

        let request = parse("com.app.Main.compute -> null");
        assert_eq!(summary(&request), "com.app.Main.compute <= null (null)");
    }
}
