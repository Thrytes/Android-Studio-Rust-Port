//! HTTP header inspection for the network inspector.
//!
//! The network panel shows the raw request and response headers of the
//! selected event, so this module parses an HTTP header block into ordered
//! name/value pairs and offers the small queries the panel needs: lookup,
//! content type, a binary-body hint, one-line summary and a diff between two
//! header sets. Parsing never panics; malformed lines are skipped.

/// One header line, kept in wire order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    pub name: String,
    pub value: String,
}

/// Parse a raw HTTP header block.
///
/// The optional first line is a status line (`HTTP/1.1 200 OK`) or a request
/// line (`GET /path HTTP/1.1`); it is dropped because it has no `:` and no
/// headers have been seen yet. Continuation lines starting with a space or tab
/// are folded into the previous value separated by one space, and the first
/// blank line ends the header section (the body is not inspected).
pub fn parse(text: &str) -> Vec<Header> {
    let mut headers: Vec<Header> = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            break;
        }
        // Folded header: append to the previous value.
        if line.starts_with(' ') || line.starts_with('\t') {
            if let Some(last) = headers.last_mut() {
                let continuation = line.trim();
                if !continuation.is_empty() {
                    if !last.value.is_empty() {
                        last.value.push(' ');
                    }
                    last.value.push_str(continuation);
                }
            }
            continue;
        }
        let Some((name, value)) = line.split_once(':') else {
            // Start line (or garbage) before any header: ignore it.
            continue;
        };
        let name = name.trim();
        if name.is_empty() {
            continue;
        }
        headers.push(Header {
            name: name.to_string(),
            value: value.trim().to_string(),
        });
    }
    headers
}

/// First value for `name`, compared case-insensitively.
///
/// Header names are case-insensitive per RFC 7230, so `Content-Type` and
/// `content-type` are the same header.
pub fn get<'a>(headers: &'a [Header], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|header| header.name.eq_ignore_ascii_case(name))
        .map(|header| header.value.as_str())
}

/// Every value for `name`, in wire order (e.g. repeated `Set-Cookie`).
pub fn get_all<'a>(headers: &'a [Header], name: &str) -> Vec<&'a str> {
    headers
        .iter()
        .filter(|header| header.name.eq_ignore_ascii_case(name))
        .map(|header| header.value.as_str())
        .collect()
}

/// One captured request/response pair.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Event {
    pub request: Vec<Header>,
    pub response: Vec<Header>,
}

/// Parse a capture made of a request block and a response block.
///
/// Blocks are separated by a blank line; the first becomes the request and
/// the second the response. Extra blocks are ignored, and a capture with one
/// block leaves the response empty rather than guessing.
pub fn parse_event(text: &str) -> Event {
    let mut blocks: Vec<Vec<Header>> = Vec::new();
    let mut current = String::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            if !current.is_empty() {
                blocks.push(parse(&current));
                current.clear();
            }
        } else {
            current.push_str(line);
            current.push('\n');
        }
    }
    if !current.is_empty() {
        blocks.push(parse(&current));
    }
    let mut blocks = blocks.into_iter();
    Event {
        request: blocks.next().unwrap_or_default(),
        response: blocks.next().unwrap_or_default(),
    }
}

/// Whether a header value must not be shown verbatim.
pub fn is_sensitive(name: &str) -> bool {
    [
        "authorization",
        "proxy-authorization",
        "cookie",
        "set-cookie",
        "x-api-key",
    ]
    .iter()
    .any(|sensitive| name.eq_ignore_ascii_case(sensitive))
}

/// Copy of `headers` with sensitive values masked.
///
/// The name and position are kept, so the panel still shows that the header
/// was present without leaking a token or session cookie.
pub fn redact(headers: &[Header]) -> Vec<Header> {
    headers
        .iter()
        .map(|header| Header {
            name: header.name.clone(),
            value: if is_sensitive(&header.name) {
                "***".to_string()
            } else {
                header.value.clone()
            },
        })
        .collect()
}

/// The mime type of the `Content-Type` header, lowercased and without
/// parameters such as `; charset=utf-8`.
pub fn content_type(headers: &[Header]) -> Option<String> {
    let value = get(headers, "content-type")?;
    // Only the mime before the first `;` matters; parameters are dropped.
    let mime = value
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if mime.is_empty() {
        None
    } else {
        Some(mime)
    }
}

/// Whether the content type denotes a binary body the inspector should not
/// render as text.
pub fn is_binary(headers: &[Header]) -> bool {
    let Some(mime) = content_type(headers) else {
        return false;
    };
    mime.starts_with("image/")
        || mime.starts_with("audio/")
        || mime.starts_with("video/")
        || mime == "application/octet-stream"
        || mime == "application/zip"
}

/// One-line description for the header table: `12 header(s), content-type text/html`.
///
/// The content-type part is omitted when the header is absent.
pub fn summary(headers: &[Header]) -> String {
    let mut text = format!("{} header(s)", headers.len());
    if let Some(mime) = content_type(headers) {
        text.push_str(", content-type ");
        text.push_str(&mime);
    }
    text
}

/// Lines describing how `b` differs from `a`, sorted by header name:
/// `+ name: value` (added), `- name: value` (removed) or
/// `~ name: old -> new` (changed).
///
/// Names are compared case-insensitively and only the first occurrence of a
/// repeated header participates, which is enough for the inspector's
/// side-by-side view.
pub fn diff(a: &[Header], b: &[Header]) -> Vec<String> {
    // Collect each distinct name once, preserving its spelling.
    let mut names: Vec<String> = Vec::new();
    for header in a.iter().chain(b.iter()) {
        if !names
            .iter()
            .any(|name| name.eq_ignore_ascii_case(&header.name))
        {
            names.push(header.name.clone());
        }
    }
    // The output is specified as sorted by name, not by the +/- marker.
    names.sort_by_key(|left| left.to_ascii_lowercase());

    let mut lines = Vec::new();
    for name in names {
        match (get(a, &name), get(b, &name)) {
            (Some(old), Some(new)) if old != new => {
                lines.push(format!("~ {name}: {old} -> {new}"));
            }
            (Some(_), Some(_)) => {}
            (Some(old), None) => lines.push(format!("- {name}: {old}")),
            (None, Some(new)) => lines.push(format!("+ {name}: {new}")),
            (None, None) => {}
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_two_headers() {
        let headers = parse("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nServer: test\r\n\r\n");
        assert_eq!(
            headers,
            vec![
                Header {
                    name: "Content-Type".to_string(),
                    value: "text/html".to_string(),
                },
                Header {
                    name: "Server".to_string(),
                    value: "test".to_string(),
                },
            ]
        );
    }

    #[test]
    fn folds_continuation_lines() {
        let headers = parse("X-Long: first\r\n  second\r\n\tthird\r\nX-Next: value");
        assert_eq!(headers[0].value, "first second third");
        assert_eq!(headers[1].value, "value");
        assert_eq!(headers.len(), 2);
    }

    #[test]
    fn blank_line_stops_parsing() {
        let headers = parse("A: 1\r\n\r\nB: 2\r\n");
        assert_eq!(headers.len(), 1);
        assert_eq!(headers[0].name, "A");
    }

    #[test]
    fn get_is_case_insensitive_and_missing_is_none() {
        let headers = parse("Content-Type: text/plain\r\nX-Test: one\r\nX-Test: two");
        assert_eq!(get(&headers, "content-type"), Some("text/plain"));
        assert_eq!(get(&headers, "CONTENT-TYPE"), Some("text/plain"));
        assert_eq!(get(&headers, "X-Test"), Some("one"));
        assert_eq!(get(&headers, "X-Missing"), None);
    }

    #[test]
    fn content_type_drops_charset_parameter() {
        let headers = parse("Content-Type: Text/HTML; charset=UTF-8");
        assert_eq!(content_type(&headers), Some("text/html".to_string()));
        assert_eq!(content_type(&[]), None);
    }

    #[test]
    fn detects_binary_content() {
        for mime in [
            "image/png",
            "audio/mpeg",
            "video/mp4",
            "application/octet-stream",
            "application/zip",
        ] {
            let headers = parse(&format!("Content-Type: {mime}"));
            assert!(is_binary(&headers), "{mime}");
        }
        for mime in ["text/html", "application/json", "application/xml"] {
            let headers = parse(&format!("Content-Type: {mime}"));
            assert!(!is_binary(&headers), "{mime}");
        }
        assert!(!is_binary(&[]));
    }

    #[test]
    fn summarizes_headers() {
        let headers = parse("Content-Type: text/html; charset=utf-8\r\nServer: x");
        assert_eq!(summary(&headers), "2 header(s), content-type text/html");
        let headers = parse("Server: x");
        assert_eq!(summary(&headers), "1 header(s)");
    }

    #[test]
    fn diffs_added_removed_and_changed() {
        let a = parse("A: 1\r\nB: 2\r\nC: old");
        let b = parse("A: 1\r\nB: 3\r\nD: 4");
        assert_eq!(
            diff(&a, &b),
            vec![
                "~ B: 2 -> 3".to_string(),
                "- C: old".to_string(),
                "+ D: 4".to_string(),
            ]
        );
    }

    #[test]
    fn empty_input_yields_nothing() {
        assert!(parse("").is_empty());
        assert!(parse("\r\n").is_empty());
        assert_eq!(get(&[], "any"), None);
        assert_eq!(content_type(&[]), None);
        assert!(!is_binary(&[]));
        assert_eq!(summary(&[]), "0 header(s)");
        assert!(diff(&[], &[]).is_empty());
        assert_eq!(parse_event(""), Event::default());
        assert!(get_all(&[], "any").is_empty());
        assert!(redact(&[]).is_empty());
    }

    #[test]
    fn parses_request_and_response_blocks() {
        let event = parse_event(
            "GET /api HTTP/1.1\r\nAccept: */*\r\n\r\nHTTP/1.1 200 OK\r\nContent-Type: text/html\r\n",
        );
        assert_eq!(event.request.len(), 1);
        assert_eq!(event.request[0].name, "Accept");
        assert_eq!(event.response.len(), 1);
        assert_eq!(event.response[0].value, "text/html");

        // One block only: the response stays empty instead of repeating it.
        let event = parse_event("A: 1\n");
        assert_eq!(event.request.len(), 1);
        assert!(event.response.is_empty());
    }

    #[test]
    fn get_all_keeps_repeated_headers() {
        let headers = parse("Set-Cookie: a=1\r\nSet-Cookie: b=2\r\nX-Other: x");
        assert_eq!(get_all(&headers, "set-cookie"), vec!["a=1", "b=2"]);
        assert!(get_all(&headers, "missing").is_empty());
    }

    #[test]
    fn sensitive_values_are_redacted() {
        let headers = parse(
            "Authorization: Bearer secret\r\nCookie: session=1\r\nX-Api-Key: k\r\nAccept: */*",
        );
        let safe = redact(&headers);
        assert_eq!(safe[0].value, "***");
        assert_eq!(safe[1].value, "***");
        assert_eq!(safe[2].value, "***");
        assert_eq!(safe[3].value, "*/*");
        // Names and order are kept.
        assert_eq!(safe[0].name, "Authorization");
        assert_eq!(safe.len(), 4);
    }
}
