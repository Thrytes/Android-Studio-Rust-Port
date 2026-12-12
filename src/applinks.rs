//! App Links Assistant: connect a web domain to an activity.
//!
//! The assistant has three jobs: read the `VIEW` intent filters back out of a
//! manifest, emit the two artefacts a verified link needs (the
//! `assetlinks.json` served by the domain and the manifest snippet that claims
//! it), and give the developer a command for testing the link on a device.
//! The scan below walks tags directly instead of pulling in an XML dependency,
//! and stays tolerant of a manifest that is half-typed in the editor.

/// One web link an activity claims to handle.
///
/// `host` and `path_prefix` are copied verbatim from the `<data>` element so
/// the assistant can show exactly what the manifest declares; `activity` is
/// the `android:name` of the activity that owns the filter.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AppLink {
    pub host: String,
    pub path_prefix: String,
    pub activity: String,
}

/// The state gathered while inside one `<intent-filter>`.
#[derive(Default)]
struct PendingFilter {
    has_view: bool,
    scheme: String,
    host: String,
    path_prefix: String,
}

/// Collect the web links declared by `VIEW` intent filters in `manifest`.
///
/// A filter counts only when it has `android.intent.action.VIEW`, an http(s)
/// scheme and a host. Attributes may be spread across several `<data>` tags,
/// as the manifest merger often emits them, so each field takes its first
/// non-empty value. Identical links are deduplicated because a merged
/// manifest can repeat the same filter in several source sets.
pub fn parse_intent_filter(manifest: &str) -> Vec<AppLink> {
    let mut links = Vec::new();
    let mut activity = String::new();
    let mut pending: Option<PendingFilter> = None;
    let mut pos = 0;

    while pos < manifest.len() {
        let Some(offset) = manifest[pos..].find('<') else {
            break;
        };
        pos += offset;
        let rest = &manifest[pos..];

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
            match name {
                "activity" => activity.clear(),
                "intent-filter" => {
                    if let Some(filter) = pending.take() {
                        push_link(filter, &activity, &mut links);
                    }
                }
                _ => {}
            }
            continue;
        }

        let body = raw.trim_start_matches('<').trim_end_matches('>');
        let self_closing = body.trim_end().ends_with('/');
        let body = body.trim_end().trim_end_matches('/');
        let element = tag_name(body);
        let attrs = attributes(body);

        match element {
            "activity" => {
                activity = attr_value(&attrs, "android:name")
                    .unwrap_or_default()
                    .to_string();
                // `<activity ... />` has no children, so it must not leak its
                // name into filters declared later.
                if self_closing {
                    activity.clear();
                }
            }
            "intent-filter" => {
                pending = Some(PendingFilter::default());
                if self_closing {
                    if let Some(filter) = pending.take() {
                        push_link(filter, &activity, &mut links);
                    }
                }
            }
            "action" => {
                if let Some(filter) = pending.as_mut() {
                    if attr_value(&attrs, "android:name")
                        == Some("android.intent.action.VIEW")
                    {
                        filter.has_view = true;
                    }
                }
            }
            "data" => {
                if let Some(filter) = pending.as_mut() {
                    assign(&mut filter.scheme, attr_value(&attrs, "android:scheme"));
                    assign(&mut filter.host, attr_value(&attrs, "android:host"));
                    assign(
                        &mut filter.path_prefix,
                        attr_value(&attrs, "android:pathPrefix"),
                    );
                }
            }
            _ => {}
        }
    }

    // A manifest can be unclosed while the developer is typing it; keeping the
    // last filter is more useful than silently dropping it.
    if let Some(filter) = pending {
        push_link(filter, &activity, &mut links);
    }
    links
}

/// Validate a finished filter and append it when it is a web link.
fn push_link(filter: PendingFilter, activity: &str, links: &mut Vec<AppLink>) {
    if !filter.has_view || activity.is_empty() || filter.host.is_empty() {
        return;
    }
    // Only http(s) is a web link; custom schemes and mailto are not handled
    // by the App Links Assistant.
    if !filter.scheme.eq_ignore_ascii_case("http")
        && !filter.scheme.eq_ignore_ascii_case("https")
    {
        return;
    }

    let link = AppLink {
        host: filter.host,
        path_prefix: filter.path_prefix,
        activity: activity.to_string(),
    };
    if !links.contains(&link) {
        links.push(link);
    }
}

/// Fill a field from the first non-empty attribute value.
///
/// Repeated `<data>` elements are common after merging, and one
/// representative value is all this model can hold, so the first one wins.
fn assign(field: &mut String, value: Option<&str>) {
    if field.is_empty() {
        if let Some(value) = value {
            *field = value.to_string();
        }
    }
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
/// tolerated because the editor may be showing a half-typed manifest.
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

/// The `assetlinks.json` document a domain must serve to verify its links.
///
/// The output is one line because Digital Asset Links fetches it as a single
/// JSON document; the package and fingerprint are escaped so a stray quote
/// cannot break it.
pub fn assetlinks_json(package: &str, sha256: &str) -> String {
    format!(
        "[{{\"relation\":[\"delegate_permission/common.handle_all_urls\"],\
\"target\":{{\"namespace\":\"android_app\",\"package_name\":\"{}\",\
\"sha256_cert_fingerprints\":[\"{}\"]}}}}]",
        json_escape(package),
        json_escape(sha256)
    )
}

/// Escape a string for use inside a JSON string literal.
fn json_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if (ch as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", ch as u32)),
            ch => out.push(ch),
        }
    }
    out
}

/// The manifest `<intent-filter>` snippet that claims `host` and `path`.
///
/// It is indented for pasting inside an existing `<activity>`; https is fixed
/// because App Links verification only works over a secure scheme.
pub fn domain_filter(host: &str, path: &str) -> String {
    format!(
        r#"    <intent-filter>
        <action android:name="android.intent.action.VIEW" />
        <category android:name="android.intent.category.BROWSABLE" />
        <category android:name="android.intent.category.DEFAULT" />
        <data android:scheme="https" android:host="{host}" android:pathPrefix="{path}" />
    </intent-filter>"#
    )
}

/// The adb command that opens `url` on the device `serial`.
pub fn test_command(serial: &str, url: &str) -> String {
    format!("adb -s {serial} shell am start -a android.intent.action.VIEW -d \"{url}\"")
}

/// Whether `assetlinks` names both the app `package` and the signing
/// certificate `fingerprint`.
///
/// This mirrors what the assistant reports after fetching the domain's
/// `assetlinks.json`: both values must appear for Android to verify the link.
pub fn verified(assetlinks: &str, package: &str, fingerprint: &str) -> bool {
    !package.is_empty()
        && !fingerprint.is_empty()
        && assetlinks.contains(package)
        && assetlinks.contains(fingerprint)
}

/// One-line overview of the parsed links, e.g.
/// `2 app link(s) on example.com, other.com`.
///
/// Hosts are sorted and deduplicated so the line is stable regardless of
/// manifest order; the count still reflects every link.
pub fn summary(links: &[AppLink]) -> String {
    let mut hosts: Vec<&str> = links.iter().map(|link| link.host.as_str()).collect();
    hosts.sort_unstable();
    hosts.dedup();
    if hosts.is_empty() {
        return format!("{} app link(s)", links.len());
    }
    format!("{} app link(s) on {}", links.len(), hosts.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE_ACTIVITY: &str = r#"
<manifest xmlns:android="http://schemas.android.com/apk/res/android">
    <application>
        <activity android:name=".LinkActivity">
            <intent-filter>
                <action android:name="android.intent.action.VIEW" />
                <category android:name="android.intent.category.BROWSABLE" />
                <data android:scheme="https" android:host="example.com" android:pathPrefix="/open" />
            </intent-filter>
        </activity>
    </application>
</manifest>
"#;

    #[test]
    fn parses_one_activity_filter() {
        assert_eq!(
            parse_intent_filter(ONE_ACTIVITY),
            vec![AppLink {
                host: "example.com".to_string(),
                path_prefix: "/open".to_string(),
                activity: ".LinkActivity".to_string(),
            }]
        );
    }

    #[test]
    fn parses_two_activity_filters() {
        let manifest = r#"
<manifest xmlns:android="http://schemas.android.com/apk/res/android">
    <application>
        <activity android:name=".FirstActivity">
            <intent-filter>
                <action android:name="android.intent.action.VIEW" />
                <data android:scheme="https" android:host="example.com" android:pathPrefix="/one" />
            </intent-filter>
        </activity>
        <activity android:name=".SecondActivity">
            <intent-filter>
                <action android:name="android.intent.action.VIEW" />
                <data android:scheme="http" android:host="other.com" />
            </intent-filter>
        </activity>
    </application>
</manifest>
"#;
        let links = parse_intent_filter(manifest);
        assert_eq!(links.len(), 2);
        assert_eq!(links[0].activity, ".FirstActivity");
        assert_eq!(links[1].host, "other.com");
        assert_eq!(links[1].path_prefix, "");
    }

    #[test]
    fn non_http_scheme_is_ignored() {
        let manifest = r#"
<activity android:name=".MailActivity">
    <intent-filter>
        <action android:name="android.intent.action.VIEW" />
        <data android:scheme="mailto" android:host="example.com" />
    </intent-filter>
</activity>
"#;
        assert!(parse_intent_filter(manifest).is_empty());
    }

    #[test]
    fn filter_without_view_is_ignored() {
        let manifest = r#"
<activity android:name=".MainActivity">
    <intent-filter>
        <action android:name="android.intent.action.MAIN" />
        <data android:scheme="https" android:host="example.com" />
    </intent-filter>
</activity>
"#;
        assert!(parse_intent_filter(manifest).is_empty());
    }

    #[test]
    fn duplicate_links_are_deduplicated() {
        let manifest = r#"
<activity android:name=".LinkActivity">
    <intent-filter>
        <action android:name="android.intent.action.VIEW" />
        <data android:scheme="https" android:host="example.com" android:pathPrefix="/open" />
    </intent-filter>
    <intent-filter>
        <action android:name="android.intent.action.VIEW" />
        <data android:scheme="https" android:host="example.com" android:pathPrefix="/open" />
    </intent-filter>
</activity>
"#;
        assert_eq!(parse_intent_filter(manifest).len(), 1);
    }

    #[test]
    fn assetlinks_json_contains_fields() {
        let json = assetlinks_json("com.example.app", "AA:BB:CC");
        assert!(json.starts_with('[') && json.ends_with(']'));
        assert!(json.contains("delegate_permission/common.handle_all_urls"));
        assert!(json.contains("\"namespace\":\"android_app\""));
        assert!(json.contains("\"package_name\":\"com.example.app\""));
        assert!(json.contains("\"sha256_cert_fingerprints\":[\"AA:BB:CC\"]"));
        assert_eq!(json.lines().count(), 1);
    }

    #[test]
    fn domain_filter_snippet_is_indented() {
        let snippet = domain_filter("example.com", "/open");
        assert_eq!(
            snippet,
            r#"    <intent-filter>
        <action android:name="android.intent.action.VIEW" />
        <category android:name="android.intent.category.BROWSABLE" />
        <category android:name="android.intent.category.DEFAULT" />
        <data android:scheme="https" android:host="example.com" android:pathPrefix="/open" />
    </intent-filter>"#
        );
        for line in snippet.lines() {
            assert!(line.starts_with("    "), "line is not indented: {line:?}");
        }
    }

    #[test]
    fn test_command_targets_serial() {
        assert_eq!(
            test_command("emulator-5554", "https://example.com/open"),
            "adb -s emulator-5554 shell am start -a android.intent.action.VIEW \
             -d \"https://example.com/open\""
        );
    }

    #[test]
    fn verified_requires_package_and_fingerprint() {
        let json = assetlinks_json("com.example.app", "AA:BB:CC");
        assert!(verified(&json, "com.example.app", "AA:BB:CC"));
        assert!(!verified(&json, "com.other.app", "AA:BB:CC"));
        assert!(!verified(&json, "com.example.app", "DD:EE:FF"));
    }

    #[test]
    fn summary_sorts_hosts() {
        let links = vec![
            AppLink {
                host: "other.com".to_string(),
                ..AppLink::default()
            },
            AppLink {
                host: "example.com".to_string(),
                ..AppLink::default()
            },
        ];
        assert_eq!(summary(&links), "2 app link(s) on example.com, other.com");
    }

    #[test]
    fn empty_manifest_has_no_links() {
        assert!(parse_intent_filter("").is_empty());
        assert!(parse_intent_filter("<manifest></manifest>").is_empty());
    }
}
