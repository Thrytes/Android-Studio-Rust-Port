//! Inspecting an HTTP response body: MIME type, text or binary, pretty views.
//!
//! The HTTP client shows whatever a server sent back. This module answers the
//! questions the viewer asks of a response: which MIME type the headers claim,
//! whether the payload is text at all, and how to render a preview without
//! dumping a whole binary file into the editor. It is pure string processing -
//! nothing here performs a request.

/// One response payload: its declared MIME type and its body text.
///
/// Binary bodies are still carried as a `String`; the viewer treats them as
/// bytes and shows a size placeholder instead of the content.
pub struct Payload {
    pub mime: String,
    pub body: String,
}

/// The MIME type a header block declares, or the opaque default.
///
/// Only the `Content-Type` header matters, and only its value before any
/// `; charset=...` parameter: the parameter describes the encoding, not the
/// payload type. Header matching is case-insensitive because HTTP header
/// names are.
pub fn mime_of(headers_text: &str) -> String {
    for line in headers_text.lines() {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        if !name.trim().eq_ignore_ascii_case("content-type") {
            continue;
        }
        let value = essence(value);
        if !value.is_empty() {
            return value.to_ascii_lowercase();
        }
    }
    "application/octet-stream".to_string()
}

/// Whether `mime` describes text the viewer can show directly.
///
/// `text/*` is text by definition; the structured `+json`/`+xml` suffixes are
/// text too, and the form and JavaScript types are text even though their
/// top-level type is `application`.
pub fn is_text(mime: &str) -> bool {
    let mime = essence(mime).to_ascii_lowercase();
    mime.starts_with("text/")
        || matches!(
            mime.as_str(),
            "application/json"
                | "application/xml"
                | "application/x-www-form-urlencoded"
                | "application/javascript"
        )
        || mime.ends_with("+json")
        || mime.ends_with("+xml")
}

/// Re-indent a JSON document, or `None` when it is not roughly JSON.
///
/// This is a scanner, not a parser: braces and brackets outside strings drive
/// the indentation, so strings keep their exact content (escaped quotes
/// included) and malformed JSON is still shown readably. The only shape check
/// is the first non-space character - a document that starts with `{` or `[`
/// is worth indenting, anything else is not JSON at all.
pub fn pretty_json(body: &str) -> Option<String> {
    let trimmed = body.trim();
    match trimmed.chars().next() {
        Some('{') | Some('[') => {}
        _ => return None,
    }

    let mut out = String::with_capacity(trimmed.len() + trimmed.len() / 4);
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;

    for character in trimmed.chars() {
        if in_string {
            out.push(character);
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == '"' {
                in_string = false;
            }
            continue;
        }

        match character {
            '"' => {
                in_string = true;
                out.push(character);
            }
            '{' | '[' => {
                depth += 1;
                out.push(character);
                out.push('\n');
                push_indent(&mut out, depth);
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                // The indentation written after an opener is only wanted when
                // something actually follows it; an empty `{}` or `[]` should
                // stay on one line.
                while out.ends_with([' ', '\n']) {
                    out.pop();
                }
                let opener = if character == '}' { '{' } else { '[' };
                if !out.ends_with(opener) {
                    out.push('\n');
                    push_indent(&mut out, depth);
                }
                out.push(character);
            }
            ',' => {
                out.push(',');
                out.push('\n');
                push_indent(&mut out, depth);
            }
            ':' => out.push_str(": "),
            // Whitespace outside strings is the old layout; the new one is
            // generated. Whitespace inside strings was already preserved above.
            whitespace if whitespace.is_whitespace() => {}
            other => out.push(other),
        }
    }

    Some(out)
}

/// Render a payload for the body viewer.
///
/// Binary payloads never render their content - only the byte count and MIME
/// type - because the editor cannot show arbitrary bytes. Text payloads render
/// raw unless they are JSON and the caller asked for the pretty view.
pub fn render(payload: &Payload, pretty: bool) -> String {
    if !is_text(&payload.mime) {
        let mime = essence(&payload.mime);
        let mime = if mime.is_empty() {
            "application/octet-stream"
        } else {
            mime
        };
        return format!("<{} bytes of {}>", payload.body.len(), mime);
    }

    if pretty && is_json(&payload.mime) {
        if let Some(formatted) = pretty_json(&payload.body) {
            return formatted;
        }
    }

    payload.body.clone()
}

/// A character-limited preview of the body, with a note about what was cut.
///
/// The limit counts characters, not bytes, so a multi-byte string is never cut
/// in the middle of a code point. The note counts the remaining bytes because
/// that is what the payload actually costs.
pub fn preview(payload: &Payload, limit: usize) -> String {
    if payload.body.chars().count() <= limit {
        return payload.body.clone();
    }
    let kept: String = payload.body.chars().take(limit).collect();
    let remaining = payload.body.len() - kept.len();
    format!("{kept}… ({remaining} more byte(s))")
}

/// A short human-readable byte count.
pub fn human_size(bytes: usize) -> String {
    const KB: usize = 1024;
    const MB: usize = 1024 * 1024;
    if bytes < KB {
        format!("{bytes} B")
    } else if bytes < MB {
        format!("{:.1} KB", bytes as f64 / KB as f64)
    } else {
        format!("{:.1} MB", bytes as f64 / MB as f64)
    }
}

/// Hex bytes for a binary body, capped with a remainder note.
///
/// Two-digit uppercase pairs separated by one space, so a byte above 127 is
/// unambiguous. `limit` counts bytes, not characters.
pub fn hex_preview(body: &str, limit: usize) -> String {
    let bytes = body.as_bytes();
    let shown: Vec<String> = bytes
        .iter()
        .take(limit)
        .map(|byte| format!("{byte:02X}"))
        .collect();
    let mut text = shown.join(" ");
    if bytes.len() > limit {
        text.push_str(&format!(" … {} more byte(s)", bytes.len() - limit));
    }
    text
}

/// What the body viewer shows for one payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BodyView {
    /// MIME type without parameters, lowercased.
    pub mime: String,
    /// Rendered text: pretty/raw text, or hex for a binary body.
    pub text: String,
    /// True when the payload is not text.
    pub binary: bool,
    /// Size of the whole body in bytes.
    pub total_bytes: usize,
}

/// Prepare one payload for the viewer: MIME, text or hex, and its size.
///
/// Text is rendered (JSON pretty when asked) and then cut to `limit`
/// characters; binary is always shown as a capped hex preview, never as text.
pub fn view(payload: &Payload, pretty: bool, limit: usize) -> BodyView {
    let binary = !is_text(&payload.mime);
    let mime = essence(&payload.mime).to_ascii_lowercase();
    let text = if binary {
        hex_preview(&payload.body, limit)
    } else {
        let rendered = render(payload, pretty);
        let cut = Payload {
            mime: payload.mime.clone(),
            body: rendered,
        };
        preview(&cut, limit)
    };
    BodyView {
        mime,
        text,
        binary,
        total_bytes: payload.body.len(),
    }
}

/// Decode an `application/x-www-form-urlencoded` body into key/value pairs.
///
/// `+` means a space and `%XX` is a hex-escaped byte; escapes are decoded as
/// bytes and then interpreted as UTF-8 so non-ASCII values survive. A pair
/// without `=` is a key with an empty value, and empty pairs are dropped.
pub fn decode_form(body: &str) -> Vec<(String, String)> {
    body.split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            (decode_component(key), decode_component(value))
        })
        .collect()
}

/// The MIME type without parameters, trimmed.
fn essence(mime: &str) -> &str {
    mime.split(';').next().unwrap_or(mime).trim()
}

/// Whether the MIME type is JSON, including the `+json` structured suffix.
fn is_json(mime: &str) -> bool {
    let mime = essence(mime).to_ascii_lowercase();
    mime == "application/json" || mime.ends_with("+json")
}

/// Two spaces per nesting level.
fn push_indent(out: &mut String, depth: usize) {
    for _ in 0..depth {
        out.push_str("  ");
    }
}

/// One percent-encoded form component, decoded as UTF-8.
fn decode_component(text: &str) -> String {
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

    fn payload_with(mime: &str, body: &str) -> Payload {
        Payload {
            mime: mime.to_string(),
            body: body.to_string(),
        }
    }

    #[test]
    fn mime_of_reads_content_type_before_charset() {
        let headers = "HTTP/1.1 200 OK\r\nContent-Type: Application/JSON; charset=utf-8\r\n";
        assert_eq!(mime_of(headers), "application/json");
    }

    #[test]
    fn mime_of_defaults_to_octet_stream() {
        assert_eq!(mime_of(""), "application/octet-stream");
        assert_eq!(
            mime_of("Accept: */*\nX-Token: abc"),
            "application/octet-stream"
        );
    }

    #[test]
    fn is_text_recognizes_each_text_kind() {
        assert!(is_text("text/plain"));
        assert!(is_text("text/html; charset=utf-8"));
        assert!(is_text("application/json"));
        assert!(is_text("application/vnd.api+json"));
        assert!(is_text("application/xml"));
        assert!(is_text("application/atom+xml"));
        assert!(is_text("application/x-www-form-urlencoded"));
        assert!(is_text("application/javascript"));
        assert!(!is_text("image/png"));
        assert!(!is_text("application/zip"));
        assert!(!is_text("application/octet-stream"));
    }

    #[test]
    fn pretty_json_reindents_by_brackets() {
        let body = r#"{"a":[1,2],"b":{"c":true,"d":"x,y}"}}"#;
        let expected = "{\n  \"a\": [\n    1,\n    2\n  ],\n  \"b\": {\n    \"c\": true,\n    \"d\": \"x,y}\"\n  }\n}";
        assert_eq!(pretty_json(body).as_deref(), Some(expected));
        // Empty containers stay on one line.
        assert_eq!(pretty_json("{}").as_deref(), Some("{}"));
        assert_eq!(pretty_json("[ ]").as_deref(), Some("[]"));
    }

    #[test]
    fn pretty_json_returns_none_for_non_json() {
        assert_eq!(pretty_json("hello"), None);
        assert_eq!(pretty_json("\"quoted\""), None);
        assert_eq!(pretty_json(""), None);
    }

    #[test]
    fn render_pretty_prints_json() {
        let payload = payload_with("application/json; charset=utf-8", r#"{"a":1}"#);
        assert_eq!(render(&payload, true), "{\n  \"a\": 1\n}");
        // Without the pretty flag the body is untouched.
        assert_eq!(render(&payload, false), r#"{"a":1}"#);
        // A JSON MIME type with a non-JSON body falls back to raw.
        let payload = payload_with("application/json", "not json");
        assert_eq!(render(&payload, true), "not json");
    }

    #[test]
    fn render_binary_shows_size_placeholder() {
        let payload = payload_with("image/png", "abcde");
        assert_eq!(render(&payload, true), "<5 bytes of image/png>");
        let payload = payload_with("application/octet-stream; charset=binary", "1234567890");
        assert_eq!(
            render(&payload, false),
            "<10 bytes of application/octet-stream>"
        );
    }

    #[test]
    fn preview_truncates_at_the_limit() {
        let payload = payload_with("text/plain", "hello world");
        assert_eq!(preview(&payload, 5), "hello… (6 more byte(s))");
        assert_eq!(preview(&payload, 0), "… (11 more byte(s))");
    }

    #[test]
    fn preview_keeps_short_bodies_whole() {
        let payload = payload_with("text/plain", "short");
        assert_eq!(preview(&payload, 100), "short");
        assert_eq!(preview(&payload, 5), "short");
    }

    #[test]
    fn human_size_switches_units() {
        assert_eq!(human_size(0), "0 B");
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(1024), "1.0 KB");
        assert_eq!(human_size(1536), "1.5 KB");
        assert_eq!(human_size(2 * 1024 * 1024), "2.0 MB");
    }

    #[test]
    fn decode_form_decodes_plus_and_percent_escapes() {
        let pairs = decode_form("a=1&b=hello+world&c=%2F");
        assert_eq!(
            pairs,
            vec![
                ("a".to_string(), "1".to_string()),
                ("b".to_string(), "hello world".to_string()),
                ("c".to_string(), "/".to_string()),
            ]
        );
        // A bare key has an empty value, empty pairs are dropped, and escapes
        // are decoded as UTF-8.
        assert_eq!(
            decode_form("flag&name=%E2%9C%93&&bad=%ZZ"),
            vec![
                ("flag".to_string(), String::new()),
                ("name".to_string(), "✓".to_string()),
                ("bad".to_string(), "%ZZ".to_string()),
            ]
        );
    }

    #[test]
    fn hex_preview_caps_and_counts_the_rest() {
        let body = "\u{0}\u{01}\u{ff}";
        assert_eq!(hex_preview(body, 10), "00 01 C3 BF");
        assert_eq!(hex_preview(body, 2), "00 01 … 2 more byte(s)");
        assert_eq!(hex_preview("", 5), "");
    }

    #[test]
    fn view_prepares_text_for_the_panel() {
        let payload = payload_with("application/json; charset=utf-8", r#"{"a":1}"#);
        let shown = view(&payload, true, 100);
        assert_eq!(shown.mime, "application/json");
        assert!(!shown.binary);
        assert_eq!(shown.text, "{\n  \"a\": 1\n}");
        assert_eq!(shown.total_bytes, 7);

        // A limit cuts the rendered text and keeps its note.
        let short = view(&payload, false, 3);
        assert_eq!(short.text, "{\"a… (4 more byte(s))");
    }

    #[test]
    fn view_never_shows_binary_as_text() {
        let payload = payload_with("image/png", "\u{89}PNG");
        let shown = view(&payload, true, 2);
        assert!(shown.binary);
        assert_eq!(shown.mime, "image/png");
        // U+0089 is two UTF-8 bytes (C2 89), then PNG.
        assert_eq!(shown.text, "C2 89 … 3 more byte(s)");
        assert_eq!(shown.total_bytes, 5);
    }
}
