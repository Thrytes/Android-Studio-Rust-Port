//! Inspecting an HTTP request payload: the form fields a client submitted.
//!
//! The request inspector shows the body that went out with a request. For a
//! form submission the interesting part is the field list: which keys were
//! sent, decoded from `application/x-www-form-urlencoded` text, and what they
//! looked like before secret values are hidden. Everything here is pure string
//! processing - nothing performs a request.

/// Parse the submitted fields out of a request dump or a bare body.
///
/// A dump line looks like `POST /login body: user=alice&pass=secret`; the body
/// starts after the `body:` marker. A bare body line is accepted unchanged.
/// Fields come back sorted by key so two submissions compare equal regardless
/// of the order the client happened to use.
pub fn parse_form(text: &str) -> Vec<(String, String)> {
    let mut parsed = fields(request_body(text));
    parsed.sort_by(|left, right| left.0.cmp(&right.0));
    parsed
}

/// Decode an `application/x-www-form-urlencoded` body into key/value pairs.
///
/// `+` means a space and `%XX` is a hex-escaped byte; escapes are decoded as
/// bytes and read back as UTF-8, so non-ASCII values survive. A pair without
/// `=` is a key with an empty value. Empty pairs are kept: they were part of
/// the submitted body and the inspector shows the body as sent.
pub fn fields(body: &str) -> Vec<(String, String)> {
    if body.is_empty() {
        // `"".split('&')` yields one empty pair; there is no field in no body.
        return Vec::new();
    }
    body.split('&')
        .map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            (decode(key), decode(value))
        })
        .collect()
}

/// Re-encode fields as `application/x-www-form-urlencoded` text.
///
/// Spaces become `+` and every byte outside the unreserved set is
/// percent-escaped from its UTF-8 form. A pair with neither key nor value
/// carries no data and is skipped, so the output stays canonical.
pub fn encode(fields: &[(String, String)]) -> String {
    let mut out = String::new();
    for (key, value) in fields {
        if key.is_empty() && value.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push('&');
        }
        encode_component(key, &mut out);
        out.push('=');
        encode_component(value, &mut out);
    }
    out
}

/// Whether decode -> encode -> decode returns the same fields.
///
/// This is the inspector's consistency check. A body that does not survive
/// the trip - for example one with empty `&&` pairs, which the canonical
/// encoder omits - is flagged instead of being silently normalized.
pub fn roundtrip(body: &str) -> bool {
    let decoded = fields(body);
    fields(&encode(&decoded)) == decoded
}

/// Replace the values of sensitive keys with `***`.
///
/// Matching is exact and case-sensitive; `sensitive` holds the key names the
/// caller treats as secret (`pass`, `token`, ...). Every other field is
/// returned unchanged and in its original order.
pub fn redact(fields: &[(String, String)], sensitive: &[String]) -> Vec<(String, String)> {
    fields
        .iter()
        .map(|(key, value)| {
            let value = if sensitive.contains(key) {
                "***"
            } else {
                value.as_str()
            };
            (key.clone(), value.to_string())
        })
        .collect()
}

/// One-line report: the field count and the keys, sorted.
///
/// Values are never included - the summary may be logged somewhere a secret
/// must not appear.
pub fn summary(fields: &[(String, String)]) -> String {
    let mut keys: Vec<&str> = fields.iter().map(|(key, _)| key.as_str()).collect();
    keys.sort_unstable();
    format!("{} field(s): {}", fields.len(), keys.join(", "))
}

/// The body part of a request dump, or the whole text when there is none.
fn request_body(text: &str) -> &str {
    let trimmed = text.trim();
    // Lowercasing only ASCII keeps byte offsets valid for slicing.
    let lowered = trimmed.to_ascii_lowercase();
    if let Some(index) = lowered.find("body:") {
        let prefix = &trimmed[..index];
        // A bare body can contain the same text inside a value; only a
        // request line (no `=` or `&` before the marker) has a body marker.
        if !prefix.contains('=') && !prefix.contains('&') {
            return trimmed[index + "body:".len()..].trim();
        }
    }
    trimmed
}

/// The submitted form fields of a raw HTTP request dump.
///
/// Headers end at the first blank line; the body after it is decoded as
/// `application/x-www-form-urlencoded`. A request whose content type is
/// something else (JSON, multipart) is refused because its bytes are not form
/// fields. Text without a blank line is treated as a bare body, which keeps the
/// inspector useful for a pasted payload.
pub fn submitted_fields(request: &str) -> Result<Vec<(String, String)>, String> {
    let mut headers: Vec<&str> = Vec::new();
    let mut body: Vec<&str> = Vec::new();
    let mut in_body = false;
    for line in request.lines() {
        if in_body {
            body.push(line);
        } else if line.trim().is_empty() {
            in_body = true;
        } else {
            headers.push(line);
        }
    }
    if !in_body {
        return Ok(parse_form(request));
    }
    let content_type = headers.iter().find_map(|line| {
        let lowered = line.to_ascii_lowercase();
        lowered
            .strip_prefix("content-type:")
            .map(|value| value.trim().to_string())
    });
    if let Some(kind) = content_type {
        if !kind.starts_with("application/x-www-form-urlencoded") {
            return Err(format!("unsupported content type '{kind}'"));
        }
    }
    let mut parsed = fields(&body.join("\n"));
    parsed.sort_by(|left, right| left.0.cmp(&right.0));
    Ok(parsed)
}

/// One percent-encoded component, decoded as UTF-8.
fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => {
                out.push(b' ');
                index += 1;
            }
            // `%` needs two following hex digits; a lone or malformed escape
            // is kept literally rather than dropping the user's text.
            b'%' if index + 2 < bytes.len() => {
                match (hex_value(bytes[index + 1]), hex_value(bytes[index + 2])) {
                    (Some(high), Some(low)) => {
                        out.push(high * 16 + low);
                        index += 3;
                    }
                    _ => {
                        out.push(b'%');
                        index += 1;
                    }
                }
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Append one component with `+` for spaces and `%XX` for everything else.
fn encode_component(text: &str, out: &mut String) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    for byte in text.bytes() {
        match byte {
            b' ' => out.push('+'),
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => {
                out.push('%');
                out.push(HEX[(byte >> 4) as usize] as char);
                out.push(HEX[(byte & 0x0f) as usize] as char);
            }
        }
    }
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(key: &str, value: &str) -> (String, String) {
        (key.to_string(), value.to_string())
    }

    fn pairs(items: &[(&str, &str)]) -> Vec<(String, String)> {
        items.iter().map(|(key, value)| pair(key, value)).collect()
    }

    #[test]
    fn parse_bare_body_sorts_by_key() {
        assert_eq!(
            parse_form("user=alice&pass=secret"),
            pairs(&[("pass", "secret"), ("user", "alice")])
        );
    }

    #[test]
    fn parse_request_line_extracts_body() {
        assert_eq!(
            parse_form("POST /login body: user=alice&pass=secret"),
            pairs(&[("pass", "secret"), ("user", "alice")])
        );
    }

    #[test]
    fn parse_empty_is_no_fields() {
        assert_eq!(parse_form(""), Vec::new());
        assert_eq!(parse_form("   "), Vec::new());
    }

    #[test]
    fn fields_decode_plus_and_percent() {
        assert_eq!(
            fields("a=1&b=hello+world&c=%2F&name=caf%C3%A9"),
            pairs(&[
                ("a", "1"),
                ("b", "hello world"),
                ("c", "/"),
                ("name", "café"),
            ])
        );
        // A bare key has an empty value; a malformed escape stays literal.
        assert_eq!(
            fields("flag&bad=%zz"),
            pairs(&[("flag", ""), ("bad", "%zz")])
        );
    }

    #[test]
    fn encode_uses_plus_for_spaces() {
        assert_eq!(
            encode(&pairs(&[("user", "alice"), ("pass", "secret")])),
            "user=alice&pass=secret"
        );
        assert_eq!(
            encode(&pairs(&[("q", "hello world"), ("sym", "&=+")])),
            "q=hello+world&sym=%26%3D%2B"
        );
    }

    #[test]
    fn roundtrip_true_for_stable_bodies() {
        assert!(roundtrip("user=alice&pass=secret"));
        assert!(roundtrip("a=%2F&b=hello+world&name=caf%C3%A9"));
        assert!(roundtrip(""));
    }

    #[test]
    fn roundtrip_false_when_fields_do_not_survive() {
        // The empty pair between the two fields is dropped by the canonical
        // encoder, so the second decode is not the first.
        assert!(!roundtrip("a=1&&b=2"));
        assert!(!roundtrip("="));
    }

    #[test]
    fn redact_masks_sensitive_values() {
        let submitted = pairs(&[("user", "alice"), ("pass", "secret"), ("token", "abc")]);
        let sensitive = vec!["pass".to_string(), "token".to_string()];
        assert_eq!(
            redact(&submitted, &sensitive),
            pairs(&[("user", "alice"), ("pass", "***"), ("token", "***")])
        );
        // Keys are compared exactly: `Pass` is not `pass`.
        assert_eq!(
            redact(&pairs(&[("Pass", "secret")]), &sensitive),
            pairs(&[("Pass", "secret")])
        );
    }

    #[test]
    fn summary_lists_sorted_keys() {
        assert_eq!(
            summary(&pairs(&[("user", "alice"), ("pass", "secret")])),
            "2 field(s): pass, user"
        );
    }

    #[test]
    fn submitted_fields_reads_a_raw_request() {
        let request = "POST /login HTTP/1.1\r\nHost: example.com\r\n\
Content-Type: application/x-www-form-urlencoded\r\n\r\nuser=alice&pass=secret";
        assert_eq!(
            submitted_fields(request),
            Ok(pairs(&[("pass", "secret"), ("user", "alice")]))
        );
    }

    #[test]
    fn submitted_fields_refuses_a_non_form_body() {
        let request =
            "POST /api body\r\nContent-Type: application/json\r\n\r\n{\"user\":\"alice\"}";
        assert_eq!(
            submitted_fields(request),
            Err("unsupported content type 'application/json'".to_string())
        );
    }

    #[test]
    fn submitted_fields_accepts_a_bare_body() {
        assert_eq!(
            submitted_fields("user=alice&pass=secret"),
            Ok(pairs(&[("pass", "secret"), ("user", "alice")]))
        );
    }

    #[test]
    fn empty_inputs() {
        assert_eq!(fields(""), Vec::new());
        assert_eq!(encode(&[]), "");
        assert_eq!(redact(&[], &[]), Vec::new());
        assert_eq!(summary(&[]), "0 field(s): ");
    }
}
