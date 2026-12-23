//! URL handling for the HTTP client panel and APK share links.
//!
//! The editor only needs one URL shape - `scheme://host[:port]/path?query` -
//! so this is a small, deliberately strict parser instead of a full RFC 3986
//! implementation. Parsing never panics: malformed text returns `None`. The
//! percent helpers work on bytes, so invalid escapes are kept literally and
//! invalid UTF-8 becomes a replacement character instead of aborting.

/// A parsed URL.
///
/// The path always starts with `/`, and an absent port stays `None` instead of
/// being filled with the scheme's default.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Url {
    pub scheme: String,
    pub host: String,
    pub port: Option<u16>,
    pub path: String,
    pub query: Vec<(String, String)>,
}

/// Parse `scheme://host[:port]/path?k=v&k2=v2`.
///
/// The scheme is lowercased; the host is kept verbatim because it may be a
/// bracketed IPv6 literal. An empty path becomes `/`, a query pair without
/// `=` gets an empty value, and a port that is not a valid `u16` rejects the
/// whole URL rather than being silently dropped.
pub fn parse(text: &str) -> Option<Url> {
    let text = text.trim();
    let (scheme, rest) = text.split_once("://")?;
    if !is_scheme(scheme) {
        return None;
    }

    // Split the query first: it may itself contain `/`, which must not be
    // mistaken for the start of the path.
    let (before_query, query) = match rest.split_once('?') {
        Some((head, query)) => (head, parse_query(query)),
        None => (rest, Vec::new()),
    };

    // Everything before the first `/` is the authority; the rest is the path.
    let (authority, path) = match before_query.split_once('/') {
        Some((authority, path)) => (authority, format!("/{path}")),
        None => (before_query, "/".to_string()),
    };

    let (host, port) = split_host_port(authority)?;
    if host.is_empty() {
        return None;
    }

    Some(Url {
        scheme: scheme.to_ascii_lowercase(),
        host,
        port,
        path,
        query,
    })
}

/// Render a URL back to text: the inverse of [`parse`].
///
/// The port appears only when `Some`, and the query is joined with `&` as
/// `key=value` pairs. A path without a leading `/` gets one so the result is
/// always parseable again.
pub fn build(url: &Url) -> String {
    let mut text = String::new();
    text.push_str(&url.scheme);
    text.push_str("://");
    text.push_str(&url.host);
    if let Some(port) = url.port {
        text.push(':');
        text.push_str(&port.to_string());
    }
    if !url.path.starts_with('/') {
        text.push('/');
    }
    text.push_str(&url.path);
    if !url.query.is_empty() {
        text.push('?');
        for (index, (key, value)) in url.query.iter().enumerate() {
            if index > 0 {
                text.push('&');
            }
            text.push_str(key);
            text.push('=');
            text.push_str(value);
        }
    }
    text
}

/// Decode `%XX` escapes as UTF-8 (lossy).
///
/// `+` stays `+`: this is plain percent decoding, not form encoding. Escapes
/// that are incomplete or not hex are kept literally, and a decoded byte
/// sequence that is not valid UTF-8 becomes U+FFFD rather than a panic.
pub fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let (Some(high), Some(low)) =
                (hex_value(bytes[index + 1]), hex_value(bytes[index + 2]))
            {
                out.push((high << 4) | low);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Percent-encode every byte except ASCII alphanumerics and `-_.~`.
///
/// This is the unreserved set from RFC 3986, so the result is safe as one URL
/// component. Non-ASCII text is encoded byte by byte from its UTF-8 form.
pub fn percent_encode(text: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push('%');
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 0x0f) as usize] as char);
        }
    }
    out
}

/// A scheme is a non-empty run of ASCII letters, digits, `+`, `-` or `.`.
fn is_scheme(scheme: &str) -> bool {
    !scheme.is_empty()
        && scheme
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.'))
}

/// Split `host[:port]`, keeping an IPv6 literal bracketed.
///
/// Bracketed hosts are tolerated as text: everything up to `]` is the host and
/// an optional `:port` may follow. Unbracketed authorities with more than one
/// colon are rejected as malformed instead of being guessed at.
fn split_host_port(authority: &str) -> Option<(String, Option<u16>)> {
    if let Some(rest) = authority.strip_prefix('[') {
        let close = rest.find(']')?;
        let host = format!("[{}]", &rest[..close]);
        let after = &rest[close + 1..];
        if after.is_empty() {
            return Some((host, None));
        }
        let port = parse_port(after.strip_prefix(':')?)?;
        return Some((host, Some(port)));
    }

    match authority.split_once(':') {
        Some((host, port)) => {
            if host.is_empty() {
                return None;
            }
            Some((host.to_string(), Some(parse_port(port)?)))
        }
        None => Some((authority.to_string(), None)),
    }
}

/// Parse a decimal port. Empty, non-numeric or out-of-range text is invalid.
fn parse_port(text: &str) -> Option<u16> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// Split a query string into pairs.
///
/// Empty segments (`a=1&&b=2`) are skipped, and a pair without `=` keeps an
/// empty value.
fn parse_query(query: &str) -> Vec<(String, String)> {
    query
        .split('&')
        .filter(|part| !part.is_empty())
        .map(|part| match part.split_once('=') {
            Some((key, value)) => (key.to_string(), value.to_string()),
            None => (part.to_string(), String::new()),
        })
        .collect()
}

/// The value of one hex digit, or `None` for anything else.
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

    #[test]
    fn parses_simple_url() {
        let url = parse("https://example.com/path").unwrap();
        assert_eq!(url.scheme, "https");
        assert_eq!(url.host, "example.com");
        assert_eq!(url.port, None);
        assert_eq!(url.path, "/path");
        assert!(url.query.is_empty());
    }

    #[test]
    fn lowercases_scheme_but_not_host() {
        let url = parse("HTTP://Example.COM/Path").unwrap();
        assert_eq!(url.scheme, "http");
        assert_eq!(url.host, "Example.COM");
        assert_eq!(url.path, "/Path");
    }

    #[test]
    fn parses_port() {
        let url = parse("http://localhost:8080/api").unwrap();
        assert_eq!(url.host, "localhost");
        assert_eq!(url.port, Some(8080));
        assert_eq!(url.path, "/api");
    }

    #[test]
    fn parses_query_pairs() {
        let url = parse("https://example.com/search?q=rust&lang=en&flag&eq=a=b").unwrap();
        assert_eq!(
            url.query,
            vec![
                ("q".to_string(), "rust".to_string()),
                ("lang".to_string(), "en".to_string()),
                ("flag".to_string(), String::new()),
                ("eq".to_string(), "a=b".to_string()),
            ]
        );
    }

    #[test]
    fn missing_path_becomes_root() {
        assert_eq!(parse("http://example.com").unwrap().path, "/");
        assert_eq!(parse("http://example.com?x=1").unwrap().path, "/");
        assert_eq!(parse("http://example.com/").unwrap().path, "/");
    }

    #[test]
    fn invalid_port_is_rejected() {
        assert!(parse("http://example.com:99999/").is_none());
        assert!(parse("http://example.com:abc/").is_none());
        assert!(parse("http://example.com:/").is_none());
        assert!(parse("http://example.com:1:2/").is_none());
    }

    #[test]
    fn build_parse_round_trip() {
        for text in [
            "https://example.com:8443/a/b?x=1&y=two",
            "http://example.com/",
            "http://example.com/path?flag=",
        ] {
            let url = parse(text).unwrap();
            assert_eq!(build(&url), text);
            assert_eq!(parse(&build(&url)), Some(url));
        }
    }

    #[test]
    fn decode_encode_round_trip() {
        for text in ["hello world", "a+b=c", "100%", "日本語", "café/&?"] {
            assert_eq!(percent_decode(&percent_encode(text)), text, "{text:?}");
        }
        assert_eq!(percent_decode("a%20b%2Bc+d"), "a b+c+d");
        assert_eq!(percent_encode("a b+c"), "a%20b%2Bc");
    }

    #[test]
    fn decodes_unicode_and_keeps_invalid_escapes() {
        assert_eq!(percent_decode("%E2%9C%93"), "✓");
        assert_eq!(percent_decode("%zz%4"), "%zz%4");
        // Invalid UTF-8 is replaced, never panics.
        assert_eq!(percent_decode("%FF"), "\u{FFFD}");
    }

    #[test]
    fn handles_unicode_path_and_query() {
        let url = parse("https://example.com/日本?q=✓").unwrap();
        assert_eq!(url.path, "/日本");
        assert_eq!(url.query, vec![("q".to_string(), "✓".to_string())]);
        assert_eq!(build(&url), "https://example.com/日本?q=✓");
    }

    #[test]
    fn tolerates_bracketed_ipv6_host() {
        let url = parse("http://[::1]:8080/x").unwrap();
        assert_eq!(url.host, "[::1]");
        assert_eq!(url.port, Some(8080));
        assert_eq!(build(&url), "http://[::1]:8080/x");

        let url = parse("http://[::1]/x").unwrap();
        assert_eq!(url.host, "[::1]");
        assert_eq!(url.port, None);
    }

    #[test]
    fn rejects_text_without_scheme_or_host() {
        assert!(parse("example.com/path").is_none());
        assert!(parse("http://").is_none());
        assert!(parse("://example.com").is_none());
        assert!(parse("http:///path").is_none());
    }
}
