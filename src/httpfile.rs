//! Android Studio HTTP client request files (`.http` / `.rest`).
//!
//! The HTTP Client editor executes requests, but the file itself is plain text:
//! requests separated by `###` lines, each starting with `METHOD URL`, then
//! `Name: value` headers, a blank line, and an optional body. This module only
//! parses that text; it never opens a connection. Every request keeps the
//! 1-based line its request line starts on so an editor can map it back to the
//! file without re-parsing.

/// One parsed request and the 1-based line its request line starts on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
    pub line: usize,
}

/// Methods the HTTP Client offers. Anything else is a malformed line, not a
/// request, so a stray word in the file cannot start a bogus request.
const METHODS: [&str; 7] = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];

/// Parse an HTTP request file into its requests.
///
/// Malformed lines are skipped instead of aborting: an editor must still show
/// and edit a file that the runner would reject.
pub fn parse(text: &str) -> Vec<HttpRequest> {
    let lines = natural_lines(text);
    let mut requests = Vec::new();
    let mut current: Option<HttpRequest> = None;
    let mut body: Vec<&str> = Vec::new();
    let mut in_body = false;

    for (index, line) in lines.iter().enumerate() {
        let line = *line;

        // A separator always ends the request being collected, wherever it is.
        if is_separator(line) {
            finish(current.take(), &mut body, &mut requests);
            in_body = false;
            continue;
        }

        if current.is_none() {
            // Outside a request only a request line matters; comments, blank
            // lines and malformed text are skipped so one typo does not stop
            // the rest of the file from being parsed.
            current = parse_request_line(line, index + 1);
            in_body = false;
            continue;
        }

        if in_body {
            // Bodies are kept simple: a request-like line starts the next
            // request, so `###` is the only reliable end for a body that
            // itself contains request-like text.
            if let Some(request) = parse_request_line(line, index + 1) {
                finish(current.take(), &mut body, &mut requests);
                current = Some(request);
                in_body = false;
            } else {
                body.push(line);
            }
            continue;
        }

        if is_blank(line) {
            // The blank line ends the header block; everything after it is body.
            in_body = true;
            continue;
        }

        if is_comment(line) {
            continue;
        }

        if let Some((name, value)) = parse_header(line) {
            if let Some(request) = current.as_mut() {
                request.headers.push((name, value));
            }
            continue;
        }

        if let Some(request) = parse_request_line(line, index + 1) {
            finish(current.take(), &mut body, &mut requests);
            current = Some(request);
            continue;
        }

        // A non-header line before the blank separator is a body written
        // without one; keep it rather than dropping the user's payload.
        in_body = true;
        body.push(line);
    }

    finish(current.take(), &mut body, &mut requests);
    requests
}

/// Close the request in progress, attaching the collected body lines.
fn finish(request: Option<HttpRequest>, body: &mut Vec<&str>, requests: &mut Vec<HttpRequest>) {
    if let Some(mut request) = request {
        let text = body.join("\n");
        let trimmed = text.trim_end();
        if !trimmed.is_empty() {
            request.body = Some(trimmed.to_string());
        }
        requests.push(request);
    }
    body.clear();
}

/// `###` lines separate requests; text after the marker is only a name.
fn is_separator(line: &str) -> bool {
    line.trim_start().starts_with("###")
}

/// A single `#` starts a comment; `###` is handled as a separator first.
fn is_comment(line: &str) -> bool {
    line.trim_start().starts_with('#')
}

fn is_blank(line: &str) -> bool {
    line.trim().is_empty()
}

fn parse_request_line(line: &str, line_number: usize) -> Option<HttpRequest> {
    let mut parts = line.split_whitespace();
    let method = parts.next()?.to_ascii_uppercase();
    let url = parts.next()?;
    if !METHODS.contains(&method.as_str()) {
        return None;
    }
    // An HTTP version after the URL is tolerated and dropped: the editor may
    // write it for compatibility, but it does not change the request.
    Some(HttpRequest {
        method,
        url: url.to_string(),
        headers: Vec::new(),
        body: None,
        line: line_number,
    })
}

fn parse_header(line: &str) -> Option<(String, String)> {
    let (name, value) = line.split_once(':')?;
    let name = name.trim();
    // Header names are tokens. Rejecting spaces and braces keeps a JSON body
    // line such as `{"name": "Ada"}` from becoming a header when the blank
    // separator line is missing.
    if name.is_empty() || !name.chars().all(is_header_name_char) {
        return None;
    }
    Some((name.to_string(), value.trim().to_string()))
}

fn is_header_name_char(character: char) -> bool {
    character.is_ascii_alphanumeric() || matches!(character, '-' | '_')
}

/// Split on `\n`, `\r\n` or a lone `\r`, keeping 1-based line positions.
fn natural_lines(text: &str) -> Vec<&str> {
    let bytes = text.as_bytes();
    let mut lines = Vec::new();
    let mut start = 0;
    let mut index = 0;

    while index < bytes.len() {
        match bytes[index] {
            b'\n' => {
                lines.push(&text[start..index]);
                index += 1;
                start = index;
            }
            b'\r' => {
                lines.push(&text[start..index]);
                index += 1;
                if index < bytes.len() && bytes[index] == b'\n' {
                    index += 1;
                }
                start = index;
            }
            _ => index += 1,
        }
    }

    if start < bytes.len() {
        lines.push(&text[start..]);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(name: &str, value: &str) -> (String, String) {
        (name.to_string(), value.to_string())
    }

    #[test]
    fn parses_two_requests_with_headers_and_bodies() {
        let text = "GET https://example.com/users HTTP/1.1\n\
                    Accept: application/json\n\
                    \n\
                    ###\n\
                    POST https://example.com/users\n\
                    Content-Type: application/json\n\
                    \n\
                    {\"name\": \"Ada\"}\n";
        let requests = parse(text);
        assert_eq!(requests.len(), 2);

        assert_eq!(requests[0].method, "GET");
        assert_eq!(requests[0].url, "https://example.com/users");
        assert_eq!(
            requests[0].headers,
            vec![header("Accept", "application/json")]
        );
        assert_eq!(requests[0].body, None);
        assert_eq!(requests[0].line, 1);

        assert_eq!(requests[1].method, "POST");
        assert_eq!(
            requests[1].headers,
            vec![header("Content-Type", "application/json")]
        );
        assert_eq!(requests[1].body.as_deref(), Some("{\"name\": \"Ada\"}"));
        assert_eq!(requests[1].line, 5);
    }

    #[test]
    fn comment_lines_are_ignored() {
        let text = "# leading comment\n\
                    GET /one\n\
                    # header comment\n\
                    X-Token: abc\n\
                    \n\
                    body\n\
                    ### named request\n\
                    # after the marker\n\
                    POST /two\n";
        let requests = parse(text);
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].headers, vec![header("X-Token", "abc")]);
        assert_eq!(requests[0].body.as_deref(), Some("body"));
        assert_eq!(requests[1].method, "POST");
        assert_eq!(requests[1].line, 9);
    }

    #[test]
    fn methods_are_case_insensitive_and_normalized() {
        let requests = parse("get /a\npost /b\nPaTcH /c\ndelete /d\nhead /e\noptions /f\nput /g\n");
        let methods: Vec<&str> = requests
            .iter()
            .map(|request| request.method.as_str())
            .collect();
        assert_eq!(
            methods,
            vec!["GET", "POST", "PATCH", "DELETE", "HEAD", "OPTIONS", "PUT"]
        );
    }

    #[test]
    fn request_without_body_has_none() {
        let requests = parse("GET /plain\n\n###\nGET /empty\nAccept: */*\n");
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].body, None);
        assert_eq!(requests[1].body, None);
        assert_eq!(requests[1].headers, vec![header("Accept", "*/*")]);
    }

    #[test]
    fn malformed_lines_are_ignored() {
        let text = "this is not a request\n\
                    GET\n\
                    CONNECT /tunnel\n\
                    GET /ok\n";
        let requests = parse(text);
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].method, "GET");
        assert_eq!(requests[0].url, "/ok");
        assert_eq!(requests[0].line, 4);
    }

    #[test]
    fn body_keeps_blank_lines_and_stops_at_separator() {
        let text = "POST /echo\n\
                    \n\
                    first\n\
                    \n\
                    second\n\
                    ###\n\
                    GET /after\n";
        let requests = parse(text);
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].body.as_deref(), Some("first\n\nsecond"));
        assert_eq!(requests[1].url, "/after");
    }

    #[test]
    fn crlf_and_trailing_whitespace_are_handled() {
        let requests = parse("GET /a\r\nX: 1  \r\n\r\nbody  \r\n");
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].headers, vec![header("X", "1")]);
        assert_eq!(requests[0].body.as_deref(), Some("body"));
    }
}
