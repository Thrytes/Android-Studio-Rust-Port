//! Digital Asset Links document builder (RS-371).
//!
//! Android proves that an app may open links on a site by fetching
//! `https://<domain>/.well-known/assetlinks.json`. This module writes that
//! document from the application id and the SHA-256 signing fingerprints, and
//! reads it back so a broken association can be diagnosed locally.
//!
//! Everything is `std` only so the module compiles and tests on its own:
//! `rustc --edition 2021 --test src/assetlinks.rs`.

/// One `package_name` + certificate fingerprint pair read from a statement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Statement {
    pub package: String,
    pub fingerprint: String,
}

/// Canonicalize a SHA-256 certificate digest.
///
/// `apksigner` and `keytool` print the digest with colons, but users paste it
/// with spaces or without separators too. Asset Links compares the string
/// literally, so every input is reduced to the canonical uppercase
/// colon-separated form before it is written out.
pub fn normalize_fingerprint(cert_hex: &str) -> Option<String> {
    let digits: Vec<char> = cert_hex
        .chars()
        .filter(|c| *c != ':' && !c.is_whitespace())
        .collect();
    // A SHA-256 digest is exactly 32 bytes, i.e. 64 hex digits.
    if digits.len() != 64 || !digits.iter().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = String::with_capacity(64 + 31);
    for (index, pair) in digits.chunks(2).enumerate() {
        if index > 0 {
            out.push(':');
        }
        out.push(pair[0].to_ascii_uppercase());
        out.push(pair[1].to_ascii_uppercase());
    }
    Some(out)
}

/// Render a one-line `assetlinks.json` array for an Android app.
///
/// Every fingerprint becomes one entry of `sha256_cert_fingerprints`; callers
/// normally pass the upload key and the Play App Signing key so both builds
/// verify. The document stays on a single line because it is served as-is and
/// pasted into terminals and reports.
pub fn generate(package: &str, fingerprints: &[String]) -> String {
    let mut out = String::from(
        "[{\"relation\":[\"delegate_permission/common.handle_all_urls\"],\"target\":{",
    );
    out.push_str("\"namespace\":\"android_app\",");
    out.push_str(&format!("\"package_name\":\"{}\",", escape_json(package)));
    out.push_str("\"sha256_cert_fingerprints\":[");
    for (index, fingerprint) in fingerprints.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push('"');
        out.push_str(&escape_json(fingerprint));
        out.push('"');
    }
    out.push_str("]}}]");
    out
}

/// Read every `package_name` + fingerprint pair from a document.
///
/// A statement may list several fingerprints; each one becomes its own
/// `Statement` so callers can compare them one by one. Invalid JSON yields an
/// empty list: this is a diagnostic reader, not a validator.
pub fn parse(json: &str) -> Vec<Statement> {
    let Ok(document) = parse_json(json) else {
        return Vec::new();
    };
    let Some(statements) = document.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for statement in statements {
        let Some(target) = statement.get("target") else {
            continue;
        };
        let Some(package) = target.get("package_name").and_then(Json::as_str) else {
            continue;
        };
        let Some(fingerprints) = target
            .get("sha256_cert_fingerprints")
            .and_then(Json::as_array)
        else {
            continue;
        };
        for fingerprint in fingerprints {
            if let Some(fingerprint) = fingerprint.as_str() {
                out.push(Statement {
                    package: package.to_string(),
                    fingerprint: fingerprint.to_string(),
                });
            }
        }
    }
    out
}

/// Check that a document is a usable Android Asset Links statement list.
///
/// The keys are checked explicitly instead of only testing that the text
/// contains them: a document with valid brackets but a misspelled
/// `package_name` would silently fail on a device. An empty array is rejected
/// because it proves nothing about any app.
pub fn validate(json: &str) -> Result<(), String> {
    let document = parse_json(json)?;
    let statements = document
        .as_array()
        .ok_or_else(|| "assetlinks document must be a JSON array".to_string())?;
    if statements.is_empty() {
        return Err("assetlinks document has no statements".to_string());
    }
    for (index, statement) in statements.iter().enumerate() {
        let relation = statement
            .get("relation")
            .and_then(Json::as_array)
            .ok_or_else(|| format!("statement {index}: missing relation"))?;
        // Only this relation lets an app handle all of the site's URLs.
        if !relation
            .iter()
            .filter_map(Json::as_str)
            .any(|value| value == "delegate_permission/common.handle_all_urls")
        {
            return Err(format!(
                "statement {index}: relation must include delegate_permission/common.handle_all_urls"
            ));
        }
        let target = statement
            .get("target")
            .ok_or_else(|| format!("statement {index}: missing target"))?;
        let namespace = target
            .get("namespace")
            .and_then(Json::as_str)
            .ok_or_else(|| format!("statement {index}: missing namespace"))?;
        if namespace != "android_app" {
            return Err(format!(
                "statement {index}: unsupported namespace {namespace}"
            ));
        }
        target
            .get("package_name")
            .and_then(Json::as_str)
            .ok_or_else(|| format!("statement {index}: missing package_name"))?;
        let fingerprints = target
            .get("sha256_cert_fingerprints")
            .and_then(Json::as_array)
            .ok_or_else(|| format!("statement {index}: missing sha256_cert_fingerprints"))?;
        if fingerprints.is_empty() || fingerprints.iter().any(|value| value.as_str().is_none()) {
            return Err(format!(
                "statement {index}: sha256_cert_fingerprints must be a non-empty string array"
            ));
        }
    }
    Ok(())
}

/// Well-known URL where the document must be served.
pub fn serve_path(domain: &str) -> String {
    // Users paste domains as URLs; a trailing slash would double the path slash.
    let domain = domain.trim().trim_end_matches('/');
    format!("https://{domain}/.well-known/assetlinks.json")
}

/// One-line overview of a parsed document, e.g. `2 statement(s) for com.app`.
pub fn summary(statements: &[Statement]) -> String {
    if statements.is_empty() {
        return "0 statement(s)".to_string();
    }
    // Keep first-seen order: it mirrors the document and stays stable in logs.
    let mut packages: Vec<&str> = Vec::new();
    for statement in statements {
        if !packages.iter().any(|package| *package == statement.package) {
            packages.push(&statement.package);
        }
    }
    format!(
        "{} statement(s) for {}",
        statements.len(),
        packages.join(", ")
    )
}

/// Escape one JSON string body.
///
/// Package names and fingerprints are normally plain, but a package name is
/// user input: an unescaped quote would silently produce invalid JSON.
fn escape_json(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            // Remaining control characters must be escaped to stay valid JSON.
            c if c < '\u{20}' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// Minimal JSON tree, enough to inspect assetlinks documents.
#[derive(Debug, Clone, PartialEq)]
enum Json {
    Null,
    Bool(bool),
    Number,
    Str(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    /// Look up an object member; the first match wins like most JSON readers.
    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(entries) => entries
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value),
            _ => None,
        }
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(value) => Some(value),
            _ => None,
        }
    }

    fn as_array(&self) -> Option<&[Json]> {
        match self {
            Json::Array(items) => Some(items),
            _ => None,
        }
    }
}

/// Parse a document into a [`Json`] tree.
fn parse_json(input: &str) -> Result<Json, String> {
    JsonParser::new(input).parse_document()
}

/// Recursive-descent JSON reader over the document's characters.
///
/// The document is tiny (a handful of statements), so collecting the
/// characters up front keeps the cursor logic simple and avoids byte/UTF-8
/// boundary mistakes inside strings.
struct JsonParser {
    chars: Vec<char>,
    pos: usize,
}

impl JsonParser {
    fn new(input: &str) -> Self {
        Self {
            chars: input.chars().collect(),
            pos: 0,
        }
    }

    fn parse_document(&mut self) -> Result<Json, String> {
        let value = self.parse_value()?;
        self.skip_ws();
        if self.pos != self.chars.len() {
            return Err(format!("trailing characters at {}", self.pos));
        }
        Ok(value)
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek();
        if c.is_some() {
            self.pos += 1;
        }
        c
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t' | '\n' | '\r')) {
            self.pos += 1;
        }
    }

    fn parse_value(&mut self) -> Result<Json, String> {
        self.skip_ws();
        match self.peek() {
            Some('{') => self.parse_object(),
            Some('[') => self.parse_array(),
            Some('"') => self.parse_string().map(Json::Str),
            Some('t') => {
                self.expect_literal("true")?;
                Ok(Json::Bool(true))
            }
            Some('f') => {
                self.expect_literal("false")?;
                Ok(Json::Bool(false))
            }
            Some('n') => {
                self.expect_literal("null")?;
                Ok(Json::Null)
            }
            Some(c) if c == '-' || c.is_ascii_digit() => self.parse_number(),
            Some(c) => Err(format!("unexpected character '{c}' at {}", self.pos)),
            None => Err("unexpected end of input".to_string()),
        }
    }

    fn expect_literal(&mut self, literal: &str) -> Result<(), String> {
        for expected in literal.chars() {
            if self.bump() != Some(expected) {
                return Err(format!("expected '{literal}' at {}", self.pos));
            }
        }
        Ok(())
    }

    fn parse_object(&mut self) -> Result<Json, String> {
        self.bump(); // '{'
        let mut entries = Vec::new();
        self.skip_ws();
        if self.peek() == Some('}') {
            self.bump();
            return Ok(Json::Object(entries));
        }
        loop {
            self.skip_ws();
            let key = self.parse_string()?;
            self.skip_ws();
            if self.bump() != Some(':') {
                return Err(format!("expected ':' at {}", self.pos));
            }
            let value = self.parse_value()?;
            entries.push((key, value));
            self.skip_ws();
            match self.bump() {
                Some(',') => continue,
                Some('}') => return Ok(Json::Object(entries)),
                _ => return Err(format!("expected ',' or '}}' at {}", self.pos)),
            }
        }
    }

    fn parse_array(&mut self) -> Result<Json, String> {
        self.bump(); // '['
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(']') {
            self.bump();
            return Ok(Json::Array(items));
        }
        loop {
            items.push(self.parse_value()?);
            self.skip_ws();
            match self.bump() {
                Some(',') => continue,
                Some(']') => return Ok(Json::Array(items)),
                _ => return Err(format!("expected ',' or ']' at {}", self.pos)),
            }
        }
    }

    fn parse_string(&mut self) -> Result<String, String> {
        if self.bump() != Some('"') {
            return Err(format!("expected string at {}", self.pos));
        }
        let mut out = String::new();
        loop {
            match self.bump() {
                Some('"') => return Ok(out),
                Some('\\') => out.push(self.parse_escape()?),
                Some(c) => out.push(c),
                None => return Err("unterminated string".to_string()),
            }
        }
    }

    fn parse_escape(&mut self) -> Result<char, String> {
        match self.bump() {
            Some('"') => Ok('"'),
            Some('\\') => Ok('\\'),
            Some('/') => Ok('/'),
            Some('b') => Ok('\u{08}'),
            Some('f') => Ok('\u{0c}'),
            Some('n') => Ok('\n'),
            Some('r') => Ok('\r'),
            Some('t') => Ok('\t'),
            Some('u') => {
                let first = self.parse_hex4()?;
                // A high surrogate only means something with its low pair.
                if (0xD800..0xDC00).contains(&first) {
                    if self.bump() != Some('\\') || self.bump() != Some('u') {
                        return Err("unpaired surrogate".to_string());
                    }
                    let second = self.parse_hex4()?;
                    if !(0xDC00..0xE000).contains(&second) {
                        return Err("invalid surrogate pair".to_string());
                    }
                    let code = 0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00);
                    return char::from_u32(code)
                        .ok_or_else(|| "invalid unicode escape".to_string());
                }
                char::from_u32(first).ok_or_else(|| "invalid unicode escape".to_string())
            }
            Some(c) => Err(format!("invalid escape '\\{c}'")),
            None => Err("unterminated escape".to_string()),
        }
    }

    fn parse_hex4(&mut self) -> Result<u32, String> {
        let mut value = 0u32;
        for _ in 0..4 {
            let digit = self
                .bump()
                .and_then(|c| c.to_digit(16))
                .ok_or_else(|| "invalid \\u escape".to_string())?;
            value = value * 16 + digit;
        }
        Ok(value)
    }

    fn parse_number(&mut self) -> Result<Json, String> {
        let start = self.pos;
        while let Some(c) = self.peek() {
            if c.is_ascii_digit() || matches!(c, '-' | '+' | '.' | 'e' | 'E') {
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.pos == start {
            return Err(format!("invalid number at {start}"));
        }
        Ok(Json::Number)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Canonical SHA-256 digest used across the tests.
    const FINGERPRINT: &str = "01:23:45:67:89:AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89:AB:CD:EF:01:23:45:67:89:AB:CD:EF";

    fn raw_fingerprint() -> String {
        FINGERPRINT.replace(':', "")
    }

    #[test]
    fn normalize_accepts_separators_and_uppercases() {
        let messy = "01 23 45 67 89 ab cd ef 01:23:45:67:89:ab:cd:ef 01 23 45 67 89 AB CD EF 01:23:45:67:89:AB:CD:EF";
        assert_eq!(normalize_fingerprint(messy).as_deref(), Some(FINGERPRINT));
    }

    #[test]
    fn normalize_rejects_bad_input() {
        assert_eq!(normalize_fingerprint(""), None);
        // 63 hex digits is one short of a SHA-256 digest.
        assert_eq!(normalize_fingerprint(&raw_fingerprint()[..63]), None);
        // 64 characters, but not all of them are hex.
        let mut invalid = raw_fingerprint();
        invalid.replace_range(..1, "z");
        assert_eq!(normalize_fingerprint(&invalid), None);
    }

    #[test]
    fn generate_contains_required_fields() {
        let json = generate("com.example.app", &[FINGERPRINT.to_string()]);
        assert_eq!(json.lines().count(), 1);
        assert!(json.starts_with('[') && json.ends_with(']'));
        assert!(json.contains("\"relation\":[\"delegate_permission/common.handle_all_urls\"]"));
        assert!(json.contains("\"namespace\":\"android_app\""));
        assert!(json.contains("\"package_name\":\"com.example.app\""));
        assert!(json.contains("\"sha256_cert_fingerprints\":["));
        assert!(json.contains(&format!("\"{FINGERPRINT}\"")));
    }

    #[test]
    fn parse_roundtrips_generated_document() {
        let other = "AA:BB:CC:DD:EE:FF:00:11:22:33:44:55:66:77:88:99:AA:BB:CC:DD:EE:FF:00:11:22:33:44:55:66:77:88:99";
        let json = generate(
            "com.example.app",
            &[FINGERPRINT.to_string(), other.to_string()],
        );
        assert_eq!(
            parse(&json),
            vec![
                Statement {
                    package: "com.example.app".to_string(),
                    fingerprint: FINGERPRINT.to_string(),
                },
                Statement {
                    package: "com.example.app".to_string(),
                    fingerprint: other.to_string(),
                },
            ]
        );
        assert!(parse("not json").is_empty());
    }

    #[test]
    fn validate_accepts_generated_document() {
        let json = generate("com.example.app", &[FINGERPRINT.to_string()]);
        assert_eq!(validate(&json), Ok(()));
    }

    #[test]
    fn validate_rejects_missing_key_and_unbalanced_brackets() {
        let json = generate("com.example.app", &[FINGERPRINT.to_string()]);
        let missing_package = json.replace("\"package_name\":\"com.example.app\",", "");
        assert!(validate(&missing_package).is_err());
        // One closing brace short.
        assert!(validate("[{\"target\":{}]").is_err());
        assert!(validate("[]").is_err());
    }

    #[test]
    fn serve_path_builds_well_known_url() {
        assert_eq!(
            serve_path("example.com"),
            "https://example.com/.well-known/assetlinks.json"
        );
        assert_eq!(
            serve_path(" example.com/ "),
            "https://example.com/.well-known/assetlinks.json"
        );
    }

    #[test]
    fn summary_counts_statements_and_lists_packages() {
        let statements = vec![
            Statement {
                package: "com.app".to_string(),
                fingerprint: FINGERPRINT.to_string(),
            },
            Statement {
                package: "com.other".to_string(),
                fingerprint: FINGERPRINT.to_string(),
            },
        ];
        assert_eq!(
            summary(&statements),
            "2 statement(s) for com.app, com.other"
        );
    }

    #[test]
    fn empty_documents_stay_empty() {
        assert!(parse("[]").is_empty());
        assert_eq!(summary(&[]), "0 statement(s)");
        // No fingerprint means no usable association, even though the JSON is fine.
        let json = generate("com.example.app", &[]);
        assert!(json.contains("\"sha256_cert_fingerprints\":[]"));
        assert!(validate(&json).is_err());
    }
}
