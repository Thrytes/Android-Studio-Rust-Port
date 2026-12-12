//! Navigation deep links: associate a URI pattern with a destination.
//!
//! A navigation graph declares deep links as `<deepLink app:uri="..."/>`
//! children of a destination (`fragment`, `dialog` or `activity`). This module
//! reads those declarations back out, matches an incoming URI against a
//! pattern (capturing path and query parameters), and emits the XML line an
//! editor would insert. The scan walks tags directly instead of pulling in an
//! XML dependency and stays tolerant of a half-typed graph file.

/// One deep link a destination claims to handle.
///
/// `uri_pattern` is copied verbatim from `app:uri`; `destination` is the
/// enclosing `android:id` without its `@+id/` resource prefix.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeepLink {
    pub uri_pattern: String,
    pub destination: String,
}

/// Collect the deep links declared by `xml`.
///
/// A link counts only when it sits inside a destination element with an id.
/// The result is sorted by destination and URI so callers get a stable order
/// regardless of how the graph file happens to be arranged, and exact
/// duplicates (common after merging source sets) are collapsed.
pub fn parse(xml: &str) -> Vec<DeepLink> {
    let mut links = Vec::new();
    // Destinations that are still open, innermost last. Only the three
    // element kinds that can own a deep link are tracked.
    let mut open: Vec<(&str, String)> = Vec::new();
    let mut pos = 0;

    while pos < xml.len() {
        let Some(offset) = xml[pos..].find('<') else {
            break;
        };
        pos += offset;
        let rest = &xml[pos..];

        // Comments and declarations may contain `>` or even tag-like text, so
        // consume the whole construct before looking for the next element.
        if rest.starts_with("<!--") {
            let Some(end) = rest.find("-->") else { break };
            pos += end + 3;
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            let Some(end) = rest.find("]]>") else { break };
            pos += end + 3;
            continue;
        }
        if rest.starts_with("<?") {
            let Some(end) = rest.find("?>") else { break };
            pos += end + 2;
            continue;
        }
        if rest.starts_with("<!") {
            let Some(end) = tag_end(rest) else { break };
            pos += end;
            continue;
        }

        let Some(end) = tag_end(rest) else { break };
        let raw = &rest[..end];
        pos += end;

        if let Some(closing) = raw.strip_prefix("</") {
            let name = closing.trim_end_matches('>').trim();
            // Pop the named element and anything nested inside it; a
            // mismatched tag in a half-typed graph must not discard the
            // destination that encloses it.
            if let Some(index) = open.iter().rposition(|(element, _)| *element == name) {
                open.truncate(index);
            }
            continue;
        }

        let body = raw.trim_start_matches('<').trim_end_matches('>');
        let self_closing = body.trim_end().ends_with('/');
        let body = body.trim_end().trim_end_matches('/');
        let element = tag_name(body);
        let attrs = attributes(body);

        match element {
            "fragment" | "dialog" | "activity" => {
                // `<fragment ... />` has no children, so it must not leak its
                // id into deep links declared later.
                if !self_closing {
                    let destination = destination_name(
                        attr_value(&attrs, "android:id").unwrap_or_default(),
                    );
                    open.push((element, destination));
                }
            }
            "deepLink" => {
                let Some(uri) = attr_value(&attrs, "app:uri") else {
                    continue;
                };
                if uri.is_empty() {
                    continue;
                }
                // The nearest enclosing destination owns the link; a link
                // outside any destination has nothing to resolve to.
                if let Some((_, destination)) =
                    open.iter().rev().find(|(_, destination)| !destination.is_empty())
                {
                    links.push(DeepLink {
                        uri_pattern: uri.to_string(),
                        destination: destination.clone(),
                    });
                }
            }
            _ => {}
        }
    }

    links.sort_by(|a, b| {
        a.destination
            .cmp(&b.destination)
            .then_with(|| a.uri_pattern.cmp(&b.uri_pattern))
    });
    links.dedup();
    links
}

/// Match `uri` against a navigation `pattern`.
///
/// Scheme and host must agree (case-insensitively, as URI schemes and hosts
/// are). Path segments are compared one by one: `{name}` captures the whole
/// segment, `.*` is a wildcard, and everything else must be equal. Query
/// parameters named in the pattern must be present in the URI and their
/// values matched the same way; extra URI parameters are allowed because a
/// running app often appends tracking parameters. Returns the captured
/// `(name, value)` pairs in pattern order, or `None` when the URI does not fit.
pub fn match_pattern(pattern: &str, uri: &str) -> Option<Vec<(String, String)>> {
    let (pattern_scheme, pattern_rest) = pattern.split_once("://")?;
    let (uri_scheme, uri_rest) = uri.split_once("://")?;
    if !pattern_scheme.eq_ignore_ascii_case(uri_scheme) {
        return None;
    }

    // Fragments never participate in deep-link routing.
    let pattern_rest = pattern_rest.split('#').next().unwrap_or(pattern_rest);
    let uri_rest = uri_rest.split('#').next().unwrap_or(uri_rest);

    let (pattern_host, pattern_tail) = split_authority(pattern_rest);
    let (uri_host, uri_tail) = split_authority(uri_rest);
    if !pattern_host.eq_ignore_ascii_case(uri_host) {
        return None;
    }

    let (pattern_path, pattern_query) = split_path_query(pattern_tail);
    let (uri_path, uri_query) = split_path_query(uri_tail);

    let mut params = Vec::new();
    if !match_path(pattern_path, uri_path, &mut params) {
        return None;
    }
    if !match_query(pattern_query, uri_query, &mut params) {
        return None;
    }
    Some(params)
}

/// Names of the `{...}` placeholders in `pattern`, in order of first
/// appearance.
pub fn placeholders(pattern: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let mut rest = pattern;
    while let Some(start) = rest.find('{') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('}') else { break };
        let name = after[..end].trim();
        if !name.is_empty() && !names.iter().any(|known| known == name) {
            names.push(name.to_string());
        }
        rest = &after[end + 1..];
    }
    names
}

/// The `<deepLink>` element that associates `pattern` with `destination`.
///
/// The line is indented for pasting inside a destination element. `destination`
/// is not part of the emitted attributes, but it is kept in the signature so
/// callers can pair the line with the screen it targets.
pub fn to_xml(destination: &str, pattern: &str) -> String {
    let _ = destination;
    format!(
        "    <deepLink android:id=\"@+id/deepLink\" app:uri=\"{}\"/>",
        escape_attr(pattern)
    )
}

/// Resolve `uri` to the first link that matches, returning its destination and
/// captured parameters.
pub fn resolve<'a>(
    links: &'a [DeepLink],
    uri: &str,
) -> Option<(&'a str, Vec<(String, String)>)> {
    links.iter().find_map(|link| {
        match_pattern(&link.uri_pattern, uri)
            .map(|params| (link.destination.as_str(), params))
    })
}

/// One-line overview of the parsed links, e.g.
/// `2 deep link(s): detail, home`.
///
/// Destinations are sorted and deduplicated so the line is stable regardless
/// of graph order; the count still reflects every link.
pub fn summary(links: &[DeepLink]) -> String {
    let mut destinations: Vec<&str> =
        links.iter().map(|link| link.destination.as_str()).collect();
    destinations.sort_unstable();
    destinations.dedup();
    if destinations.is_empty() {
        return format!("{} deep link(s)", links.len());
    }
    format!(
        "{} deep link(s): {}",
        links.len(),
        destinations.join(", ")
    )
}

/// Strip the resource prefix from an `android:id` value.
///
/// Handles `@+id/detail`, `@id/detail`, package-qualified ids such as
/// `com.example:id/detail`, and a plain name.
fn destination_name(id: &str) -> String {
    let id = id.trim();
    let id = id.strip_prefix('@').unwrap_or(id);
    id.rsplit('/').next().unwrap_or(id).to_string()
}

/// Index just past the `>` that closes the tag, ignoring `>` inside quotes.
fn tag_end(text: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    for (index, ch) in text.char_indices() {
        match quote {
            Some(open) => {
                if ch == open {
                    quote = None;
                }
            }
            None => match ch {
                '"' | '\'' => quote = Some(ch),
                '>' => return Some(index + 1),
                _ => {}
            },
        }
    }
    None
}

/// The element name at the start of a tag body.
fn tag_name(body: &str) -> &str {
    let end = body
        .find(|ch: char| ch.is_whitespace() || ch == '/')
        .unwrap_or(body.len());
    &body[..end]
}

/// Split a tag body into `name="value"` pairs.
///
/// Attribute order and quote style do not matter, and an unquoted value is
/// tolerated because the editor may be showing a half-typed graph.
fn attributes(body: &str) -> Vec<(&str, &str)> {
    let mut attrs = Vec::new();
    let mut rest = body;
    while let Some(eq) = rest.find('=') {
        let name = rest[..eq]
            .trim_end()
            .rsplit(|ch: char| ch.is_whitespace())
            .next()
            .unwrap_or("");
        let after = rest[eq + 1..].trim_start();
        let Some(quote) = after.chars().next() else { break };
        if quote == '"' || quote == '\'' {
            let inner = &after[1..];
            if let Some(end) = inner.find(quote) {
                attrs.push((name, &inner[..end]));
                rest = &inner[end + 1..];
                continue;
            }
        }
        let end = after
            .find(|ch: char| ch.is_whitespace())
            .unwrap_or(after.len());
        attrs.push((name, &after[..end]));
        rest = &after[end..];
    }
    attrs
}

/// Look up an attribute by its full namespaced name.
fn attr_value<'a>(attrs: &[(&str, &'a str)], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(key, _)| *key == name)
        .map(|(_, value)| *value)
}

/// Split the part after `://` into host and the remaining path/query tail.
fn split_authority(rest: &str) -> (&str, &str) {
    let end = rest
        .find(|ch| ch == '/' || ch == '?')
        .unwrap_or(rest.len());
    (&rest[..end], &rest[end..])
}

/// Split a path tail into path and query at the first `?`.
fn split_path_query(tail: &str) -> (&str, &str) {
    match tail.split_once('?') {
        Some((path, query)) => (path, query),
        None => (tail, ""),
    }
}

/// Match path segments, capturing placeholders into `params`.
fn match_path(pattern: &str, uri: &str, params: &mut Vec<(String, String)>) -> bool {
    let pattern_segments: Vec<&str> = pattern.split('/').collect();
    let uri_segments: Vec<&str> = uri.split('/').collect();
    let mut uri_index = 0;

    for (pattern_index, segment) in pattern_segments.iter().enumerate() {
        // A trailing `.*` absorbs every remaining segment, mirroring regex
        // semantics where `.*` may also span slashes.
        if *segment == ".*" && pattern_index + 1 == pattern_segments.len() {
            return true;
        }
        let Some(value) = uri_segments.get(uri_index) else {
            return false;
        };
        if !match_segment(segment, value, params) {
            return false;
        }
        uri_index += 1;
    }
    uri_index == uri_segments.len()
}

/// Match one path segment: placeholder, wildcard, or literal.
fn match_segment(pattern: &str, value: &str, params: &mut Vec<(String, String)>) -> bool {
    if let Some(name) = placeholder_name(pattern) {
        params.push((name.to_string(), value.to_string()));
        return true;
    }
    if pattern.contains(".*") {
        return wildcard_match(pattern, value);
    }
    pattern == value
}

/// Match query parameters by name, capturing placeholder values.
///
/// Extra parameters in the URI are ignored: apps commonly append tracking
/// parameters that the navigation graph does not know about.
fn match_query(pattern: &str, uri: &str, params: &mut Vec<(String, String)>) -> bool {
    if pattern.is_empty() {
        return true;
    }
    let uri_pairs = query_pairs(uri);
    for pair in pattern.split('&').filter(|pair| !pair.is_empty()) {
        let (name, expected) = pair.split_once('=').unwrap_or((pair, ""));
        let Some((_, actual)) = uri_pairs.iter().find(|(key, _)| *key == name) else {
            return false;
        };
        if let Some(param) = placeholder_name(expected) {
            params.push((param.to_string(), (*actual).to_string()));
        } else if expected != ".*" && expected != *actual {
            return false;
        }
    }
    true
}

/// Split a query string into `(name, value)` pairs.
fn query_pairs(query: &str) -> Vec<(&str, &str)> {
    query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| pair.split_once('=').unwrap_or((pair, "")))
        .collect()
}

/// The name inside a whole-segment `{name}`, if this is a plain placeholder.
fn placeholder_name(segment: &str) -> Option<&str> {
    let name = segment.strip_prefix('{')?.strip_suffix('}')?;
    let name = name.trim();
    // Nested braces mean this is not a plain placeholder.
    if name.is_empty() || name.contains('{') || name.contains('}') {
        return None;
    }
    Some(name)
}

/// Glob match where `.*` stands for any run of characters.
fn wildcard_match(pattern: &str, value: &str) -> bool {
    let parts: Vec<&str> = pattern.split(".*").collect();
    let mut rest = value;
    for (index, part) in parts.iter().enumerate() {
        if index == 0 {
            if !rest.starts_with(part) {
                return false;
            }
            rest = &rest[part.len()..];
        } else if index + 1 == parts.len() {
            if !rest.ends_with(part) {
                return false;
            }
            rest = &rest[..rest.len() - part.len()];
        } else {
            let Some(found) = rest.find(part) else {
                return false;
            };
            rest = &rest[found + part.len()..];
        }
    }
    true
}

/// Escape a value for use inside a double-quoted XML attribute.
fn escape_attr(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            ch => out.push(ch),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(destination: &str, pattern: &str) -> DeepLink {
        DeepLink {
            uri_pattern: pattern.to_string(),
            destination: destination.to_string(),
        }
    }

    #[test]
    fn parses_one_deep_link() {
        let xml = r#"
<fragment android:id="@+id/detail">
    <deepLink app:uri="myapp://host/detail/{id}" />
</fragment>
"#;
        assert_eq!(
            parse(xml),
            vec![link("detail", "myapp://host/detail/{id}")]
        );
    }

    #[test]
    fn parses_two_deep_links_sorted_by_destination() {
        let xml = r#"
<fragment android:id="@+id/home">
    <deepLink app:uri="myapp://host/home" />
</fragment>
<dialog android:id="@+id/detail">
    <deepLink app:uri="myapp://host/detail/{id}" />
</dialog>
"#;
        // Written home-first, but parse sorts by destination.
        assert_eq!(
            parse(xml),
            vec![
                link("detail", "myapp://host/detail/{id}"),
                link("home", "myapp://host/home"),
            ]
        );
    }

    #[test]
    fn fragment_without_deep_link_is_skipped() {
        let xml = r#"
<fragment android:id="@+id/empty">
    <argument android:name="id" app:argType="string" />
</fragment>
<activity android:id="@+id/main">
    <deepLink app:uri="myapp://host/main" />
</activity>
"#;
        assert_eq!(parse(xml), vec![link("main", "myapp://host/main")]);
    }

    #[test]
    fn matches_path_parameter() {
        assert_eq!(
            match_pattern("myapp://host/detail/{id}", "myapp://host/detail/42"),
            Some(vec![("id".to_string(), "42".to_string())])
        );
    }

    #[test]
    fn matches_query_parameters_by_name() {
        assert_eq!(
            match_pattern(
                "myapp://host/search?q={query}&page=2",
                "myapp://host/search?page=2&q=rust&sort=name"
            ),
            Some(vec![("query".to_string(), "rust".to_string())])
        );
    }

    #[test]
    fn different_scheme_does_not_match() {
        assert_eq!(match_pattern("myapp://host/x", "other://host/x"), None);
    }

    #[test]
    fn wildcard_matches_any_segment_or_tail() {
        assert_eq!(
            match_pattern("myapp://host/files/.*", "myapp://host/files/a/b"),
            Some(Vec::new())
        );
        assert_eq!(
            match_pattern("myapp://host/.*/detail", "myapp://host/x/detail"),
            Some(Vec::new())
        );
    }

    #[test]
    fn placeholders_are_in_order_and_deduped() {
        assert_eq!(
            placeholders("myapp://host/{id}/item/{id}?q={q}&again={id}"),
            vec!["id".to_string(), "q".to_string()]
        );
    }

    #[test]
    fn resolve_returns_first_matching_destination() {
        let links = vec![
            link("home", "myapp://host/home"),
            link("detail", "myapp://host/detail/{id}"),
        ];
        assert_eq!(
            resolve(&links, "myapp://host/detail/7"),
            Some(("detail", vec![("id".to_string(), "7".to_string())]))
        );
        assert_eq!(resolve(&links, "myapp://host/missing"), None);
    }

    #[test]
    fn to_xml_emits_indented_element() {
        assert_eq!(
            to_xml("detail", "myapp://host/detail/{id}"),
            "    <deepLink android:id=\"@+id/deepLink\" app:uri=\"myapp://host/detail/{id}\"/>"
        );
        // `&` in a query must be escaped so the snippet stays valid XML.
        assert_eq!(
            to_xml("search", "myapp://host/search?q=a&b=2"),
            "    <deepLink android:id=\"@+id/deepLink\" app:uri=\"myapp://host/search?q=a&amp;b=2\"/>"
        );
    }

    #[test]
    fn summary_lists_sorted_destinations() {
        let links = vec![
            link("home", "myapp://host/home"),
            link("detail", "myapp://host/detail"),
        ];
        assert_eq!(summary(&links), "2 deep link(s): detail, home");
        assert_eq!(summary(&[]), "0 deep link(s)");
    }
}
