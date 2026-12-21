//! Deep link / App Link extraction from an `AndroidManifest.xml` document.
//!
//! The scan is deliberately forgiving, like the editor's other structure
//! tools: comments, declarations and half-written tags are skipped so a
//! manifest being edited still produces the links found so far.
//!
//! Only `<intent-filter>` children of `<activity>` and `<activity-alias>`
//! are considered. A filter contributes links only when it declares
//! `android.intent.action.VIEW`; each `<data>` element with an
//! `android:scheme` attribute then becomes one [`DeepLink`]. Attributes are
//! read per `<data>` element exactly as written - Android may merge sibling
//! `<data>` elements at runtime, but the report keeps them separate so every
//! link stays traceable to its source line.

/// One deep link declared by a `<data>` element inside a VIEW intent filter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeepLink {
    /// `android:name` of the enclosing `<activity>` or `<activity-alias>`.
    pub activity: Option<String>,
    /// URI scheme, e.g. `https` or a custom `myapp`.
    pub scheme: String,
    /// `android:host`, if the data element declares one.
    pub host: Option<String>,
    /// `android:pathPrefix`, if the data element declares one.
    pub path_prefix: Option<String>,
    /// `android:autoVerify` on the intent filter (App Links verification).
    pub auto_verify: bool,
}

const VIEW_ACTION: &str = "android.intent.action.VIEW";

/// Every deep link declared in the manifest, in document order.
pub fn deep_links(manifest: &str) -> Vec<DeepLink> {
    let mut links = Vec::new();
    let mut stack: Vec<OpenElement> = Vec::new();
    let mut filter: Option<PendingFilter> = None;

    for tag in tags(manifest) {
        if tag.closing {
            // Forgiving close: drop everything up to the matching element, and
            // flush the filter if it was what got popped.
            let popped_filter = match stack.iter().rposition(|open| open.name == tag.name) {
                Some(position) => stack
                    .split_off(position)
                    .iter()
                    .any(|open| open.name == "intent-filter"),
                None => false,
            };
            if popped_filter {
                if let Some(pending) = filter.take() {
                    pending.finish(&mut links);
                }
            }
            continue;
        }

        let parent_is_filter = stack
            .last()
            .is_some_and(|open| open.name == "intent-filter");

        if tag.name == "intent-filter" {
            let parent = stack.last();
            let is_activity = parent
                .is_some_and(|open| matches!(open.name.as_str(), "activity" | "activity-alias"));
            if is_activity {
                // Malformed nesting: do not lose the previous filter.
                if let Some(pending) = filter.take() {
                    pending.finish(&mut links);
                }
                filter = Some(PendingFilter {
                    activity: parent
                        .and_then(|open| attr(&open.attrs, "android:name"))
                        .map(str::to_string),
                    auto_verify: attr(&tag.attrs, "android:autoVerify")
                        .is_some_and(|value| value.trim().eq_ignore_ascii_case("true")),
                    view: false,
                    data: Vec::new(),
                });
            }
        } else if parent_is_filter {
            if let Some(pending) = filter.as_mut() {
                match tag.name.as_str() {
                    "action" => {
                        if attr(&tag.attrs, "android:name").map(str::trim) == Some(VIEW_ACTION) {
                            pending.view = true;
                        }
                    }
                    "data" => pending.data.push(PendingData {
                        scheme: attr(&tag.attrs, "android:scheme").map(str::to_string),
                        host: attr(&tag.attrs, "android:host").map(str::to_string),
                        path_prefix: attr(&tag.attrs, "android:pathPrefix").map(str::to_string),
                    }),
                    _ => {}
                }
            }
        }

        if tag.self_closing {
            // A self-closing filter has no children, so it is complete already.
            if tag.name == "intent-filter" {
                if let Some(pending) = filter.take() {
                    pending.finish(&mut links);
                }
            }
        } else {
            stack.push(OpenElement {
                name: tag.name,
                attrs: tag.attrs,
            });
        }
    }

    // Tolerate a truncated document with an unclosed filter.
    if let Some(pending) = filter.take() {
        pending.finish(&mut links);
    }
    links
}

/// Human-readable problems with one link; empty when the link is usable.
pub fn validate(link: &DeepLink) -> Vec<String> {
    let mut problems = Vec::new();
    let scheme = link.scheme.trim();
    let host = link
        .host
        .as_deref()
        .map(str::trim)
        .filter(|host| !host.is_empty());

    if scheme.is_empty() {
        match host {
            Some(host) => problems.push(format!("host \"{host}\" is set but the scheme is empty")),
            None => problems.push("scheme is empty".to_string()),
        }
    }

    match host {
        Some(host) if host.starts_with("*.") => {
            if scheme.is_empty() {
                problems.push(format!(
                    "wildcard host \"{host}\" needs an http(s) scheme to match"
                ));
            } else if !is_web_scheme(scheme) {
                problems.push(format!(
                    "wildcard host \"{host}\" only matches http(s), not \"{scheme}\""
                ));
            }
        }
        // A plain host with no scheme was already reported above.
        Some(_) => {}
        None => {
            if is_web_scheme(scheme) {
                problems.push(format!("{scheme} link has no host"));
            }
        }
    }

    if link
        .path_prefix
        .as_deref()
        .is_some_and(|prefix| !prefix.trim().is_empty())
        && host.is_none()
    {
        problems.push("pathPrefix is set but the host is missing".to_string());
    }

    problems
}

/// One-line overview, e.g. `3 deep links: 2 verified http(s), 1 custom scheme`.
pub fn summary(links: &[DeepLink]) -> String {
    let mut verified_web = 0;
    let mut unverified_web = 0;
    let mut custom = 0;
    let mut no_scheme = 0;

    for link in links {
        let scheme = link.scheme.trim();
        if scheme.is_empty() {
            no_scheme += 1;
        } else if is_web_scheme(scheme) {
            if link.auto_verify {
                verified_web += 1;
            } else {
                unverified_web += 1;
            }
        } else {
            custom += 1;
        }
    }

    let mut parts = Vec::new();
    if verified_web > 0 {
        parts.push(format!("{verified_web} verified http(s)"));
    }
    if unverified_web > 0 {
        parts.push(format!("{unverified_web} unverified http(s)"));
    }
    if custom > 0 {
        parts.push(format!("{custom} custom scheme{}", plural(custom)));
    }
    if no_scheme > 0 {
        parts.push(format!("{no_scheme} without a scheme"));
    }

    let count = links.len();
    let noun = if count == 1 {
        "deep link"
    } else {
        "deep links"
    };
    if parts.is_empty() {
        format!("{count} {noun}")
    } else {
        format!("{count} {noun}: {}", parts.join(", "))
    }
}

fn is_web_scheme(scheme: &str) -> bool {
    scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
}

fn plural(count: usize) -> &'static str {
    if count == 1 {
        ""
    } else {
        "s"
    }
}

/// A filter being collected until its `</intent-filter>`.
struct PendingFilter {
    activity: Option<String>,
    auto_verify: bool,
    view: bool,
    data: Vec<PendingData>,
}

impl PendingFilter {
    fn finish(self, out: &mut Vec<DeepLink>) {
        if !self.view {
            return;
        }
        for data in self.data {
            if let Some(scheme) = data.scheme {
                out.push(DeepLink {
                    activity: self.activity.clone(),
                    scheme,
                    host: data.host,
                    path_prefix: data.path_prefix,
                    auto_verify: self.auto_verify,
                });
            }
        }
    }
}

struct PendingData {
    scheme: Option<String>,
    host: Option<String>,
    path_prefix: Option<String>,
}

/// An element that is still open, with the attributes needed by its children.
struct OpenElement {
    name: String,
    attrs: Vec<(String, String)>,
}

fn attr<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
}

// --- forgiving XML scan -------------------------------------------------

struct Tag {
    name: String,
    attrs: Vec<(String, String)>,
    closing: bool,
    self_closing: bool,
}

/// Start tags, end tags and self-closing tags in document order. Comments,
/// declarations, CDATA and processing instructions are skipped.
fn tags(xml: &str) -> Vec<Tag> {
    let chars: Vec<char> = xml.chars().collect();
    let mut out = Vec::new();
    let mut index = 0;

    while index < chars.len() {
        if chars[index] != '<' {
            index += 1;
            continue;
        }
        if starts_with(&chars, index, "<!--") {
            index = skip_past(&chars, index + 4, "-->");
            continue;
        }
        if starts_with(&chars, index, "<![CDATA[") {
            index = skip_past(&chars, index + 9, "]]>");
            continue;
        }
        if starts_with(&chars, index, "<?") {
            index = skip_past(&chars, index + 2, "?>");
            continue;
        }
        if starts_with(&chars, index, "<!") {
            index = skip_past(&chars, index + 2, ">");
            continue;
        }

        let closing = chars.get(index + 1) == Some(&'/');
        let mut at = if closing { index + 2 } else { index + 1 };

        let mut name = String::new();
        while at < chars.len() && !chars[at].is_whitespace() && !matches!(chars[at], '>' | '/') {
            name.push(chars[at]);
            at += 1;
        }

        let mut attrs = Vec::new();
        let mut self_closing = false;
        while at < chars.len() {
            while at < chars.len() && chars[at].is_whitespace() {
                at += 1;
            }
            match chars.get(at).copied() {
                Some('>') => {
                    at += 1;
                    break;
                }
                Some('/') => {
                    self_closing = true;
                    at += 1;
                }
                Some(_) => {
                    let mut key = String::new();
                    while at < chars.len()
                        && !chars[at].is_whitespace()
                        && !matches!(chars[at], '=' | '>' | '/')
                    {
                        key.push(chars[at]);
                        at += 1;
                    }
                    while at < chars.len() && chars[at].is_whitespace() {
                        at += 1;
                    }
                    let mut value = String::new();
                    if chars.get(at) == Some(&'=') {
                        at += 1;
                        while at < chars.len() && chars[at].is_whitespace() {
                            at += 1;
                        }
                        match chars.get(at).copied() {
                            Some(quote) if quote == '"' || quote == '\'' => {
                                at += 1;
                                while at < chars.len() && chars[at] != quote {
                                    value.push(chars[at]);
                                    at += 1;
                                }
                                if at < chars.len() {
                                    at += 1;
                                }
                            }
                            _ => {
                                while at < chars.len()
                                    && !chars[at].is_whitespace()
                                    && chars[at] != '>'
                                {
                                    value.push(chars[at]);
                                    at += 1;
                                }
                            }
                        }
                    }
                    if !key.is_empty() {
                        attrs.push((key, unescape(&value)));
                    }
                }
                None => break,
            }
        }

        if !name.is_empty() {
            out.push(Tag {
                name,
                attrs,
                closing,
                self_closing,
            });
        }
        index = at.max(index + 1);
    }

    out
}

fn starts_with(chars: &[char], at: usize, needle: &str) -> bool {
    needle
        .chars()
        .enumerate()
        .all(|(offset, ch)| chars.get(at + offset) == Some(&ch))
}

fn skip_past(chars: &[char], from: usize, needle: &str) -> usize {
    let needle: Vec<char> = needle.chars().collect();
    let mut at = from;
    while at + needle.len() <= chars.len() {
        if chars[at..at + needle.len()] == needle[..] {
            return at + needle.len();
        }
        at += 1;
    }
    chars.len()
}

/// Decode the five predefined XML entities in an attribute value.
fn unescape(value: &str) -> String {
    const ENTITIES: [(&str, char); 5] = [
        ("&amp;", '&'),
        ("&lt;", '<'),
        ("&gt;", '>'),
        ("&quot;", '"'),
        ("&apos;", '\''),
    ];
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(position) = rest.find('&') {
        out.push_str(&rest[..position]);
        rest = &rest[position..];
        let mut replaced = false;
        for (entity, ch) in ENTITIES {
            if let Some(tail) = rest.strip_prefix(entity) {
                out.push(ch);
                rest = tail;
                replaced = true;
                break;
            }
        }
        if !replaced {
            out.push('&');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<manifest xmlns:android="http://schemas.android.com/apk/res/android"
    package="com.example.demo">
    <application
        android:label="Demo"
        android:icon="@mipmap/ic_launcher">
        <activity
            android:name=".MainActivity"
            android:exported="true">
            <intent-filter>
                <action android:name="android.intent.action.MAIN" />
                <category android:name="android.intent.category.LAUNCHER" />
            </intent-filter>
            <intent-filter android:autoVerify="true">
                <action android:name="android.intent.action.VIEW" />
                <category android:name="android.intent.category.DEFAULT" />
                <category android:name="android.intent.category.BROWSABLE" />
                <data android:scheme="https" android:host="example.com" />
                <data
                    android:host="example.com"
                    android:scheme="http"
                    android:pathPrefix="/articles" />
            </intent-filter>
        </activity>
        <activity android:name=".ProfileActivity">
            <intent-filter>
                <action android:name="android.intent.action.VIEW" />
                <data
                    android:scheme="demo"
                    android:host="profile"
                    android:pathPrefix="/user" />
            </intent-filter>
            <intent-filter>
                <action android:name="android.intent.action.SEND" />
                <data android:scheme="demo" android:host="ignored" />
            </intent-filter>
        </activity>
        <activity-alias
            android:name=".AliasActivity"
            android:targetActivity=".MainActivity"
            android:exported="true">
            <intent-filter android:autoVerify="true">
                <action android:name="android.intent.action.VIEW" />
                <data android:scheme="https" android:host="alias.example.com" />
            </intent-filter>
        </activity-alias>
    </application>
</manifest>
"#;

    fn make_link(scheme: &str, host: Option<&str>, path_prefix: Option<&str>) -> DeepLink {
        DeepLink {
            activity: None,
            scheme: scheme.to_string(),
            host: host.map(str::to_string),
            path_prefix: path_prefix.map(str::to_string),
            auto_verify: false,
        }
    }

    #[test]
    fn extracts_links_from_activities_and_alias() {
        let links = deep_links(MANIFEST);
        assert_eq!(links.len(), 4);

        assert_eq!(links[0].activity.as_deref(), Some(".MainActivity"));
        assert_eq!(links[0].scheme, "https");
        assert_eq!(links[0].host.as_deref(), Some("example.com"));
        assert_eq!(links[0].path_prefix, None);
        assert!(links[0].auto_verify);

        // Attributes in any order, and a path prefix on the second data element.
        assert_eq!(links[1].scheme, "http");
        assert_eq!(links[1].host.as_deref(), Some("example.com"));
        assert_eq!(links[1].path_prefix.as_deref(), Some("/articles"));
        assert!(links[1].auto_verify);

        assert_eq!(links[2].activity.as_deref(), Some(".ProfileActivity"));
        assert_eq!(links[2].scheme, "demo");
        assert_eq!(links[2].host.as_deref(), Some("profile"));
        assert_eq!(links[2].path_prefix.as_deref(), Some("/user"));
        assert!(!links[2].auto_verify);

        // An activity-alias reports its own name.
        assert_eq!(links[3].activity.as_deref(), Some(".AliasActivity"));
        assert_eq!(links[3].scheme, "https");
        assert_eq!(links[3].host.as_deref(), Some("alias.example.com"));
        assert!(links[3].auto_verify);
    }

    #[test]
    fn attributes_may_come_in_any_order_and_single_quotes() {
        let manifest = r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android">
  <application>
    <activity android:name=".A">
      <intent-filter>
        <data android:host='example.org' android:pathPrefix='/x' android:scheme='https'/>
        <action android:name="android.intent.action.VIEW"/>
      </intent-filter>
    </activity>
  </application>
</manifest>"#;
        let links = deep_links(manifest);
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].scheme, "https");
        assert_eq!(links[0].host.as_deref(), Some("example.org"));
        assert_eq!(links[0].path_prefix.as_deref(), Some("/x"));
    }

    #[test]
    fn non_view_filters_and_scheme_less_data_are_ignored() {
        let manifest = r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android">
  <application>
    <activity android:name=".A">
      <intent-filter>
        <action android:name="android.intent.action.SEND" />
        <data android:scheme="https" android:host="ignored.example.com" />
      </intent-filter>
      <intent-filter>
        <action android:name="android.intent.action.VIEW" />
        <data android:host="no-scheme.example.com" />
      </intent-filter>
      <intent-filter>
        <action android:name="android.intent.action.VIEW" />
        <data android:scheme="demo" />
      </intent-filter>
    </activity>
  </application>
</manifest>"#;
        let links = deep_links(manifest);
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].scheme, "demo");
        assert_eq!(links[0].host, None);
    }

    #[test]
    fn auto_verify_is_true_only_when_the_filter_says_so() {
        let manifest = r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android">
  <application>
    <activity android:name=".A">
      <intent-filter android:autoVerify="false">
        <action android:name="android.intent.action.VIEW" />
        <data android:scheme="https" android:host="a.example.com" />
      </intent-filter>
      <intent-filter>
        <action android:name="android.intent.action.VIEW" />
        <data android:scheme="https" android:host="b.example.com" />
      </intent-filter>
    </activity>
  </application>
</manifest>"#;
        let links = deep_links(manifest);
        assert_eq!(links.len(), 2);
        assert!(!links[0].auto_verify);
        assert!(!links[1].auto_verify);
    }

    #[test]
    fn empty_and_activity_free_manifests_have_no_links() {
        assert!(deep_links("").is_empty());
        assert!(deep_links("  \n\t ").is_empty());
        assert!(deep_links(
            "<manifest xmlns:android=\"http://schemas.android.com/apk/res/android\" />"
        )
        .is_empty());
        assert!(deep_links(
            "<manifest><application><activity android:name=\".A\" /></application></manifest>"
        )
        .is_empty());
    }

    #[test]
    fn commented_out_activities_are_ignored() {
        let manifest = r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android">
  <!--
  <activity android:name=".Old">
    <intent-filter>
      <action android:name="android.intent.action.VIEW"/>
      <data android:scheme="https" android:host="old.example.com"/>
    </intent-filter>
  </activity>
  -->
  <application>
    <activity android:name=".New">
      <intent-filter>
        <action android:name="android.intent.action.VIEW"/>
        <data android:scheme="https" android:host="new.example.com"/>
      </intent-filter>
    </activity>
  </application>
</manifest>"#;
        let links = deep_links(manifest);
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].activity.as_deref(), Some(".New"));
    }

    #[test]
    fn validate_accepts_complete_links() {
        assert!(validate(&make_link("https", Some("example.com"), Some("/articles"))).is_empty());
        assert!(validate(&make_link("myapp", Some("profile"), None)).is_empty());
        assert!(validate(&make_link("myapp", None, None)).is_empty());
        assert!(validate(&make_link("https", Some("*.example.com"), None)).is_empty());
    }

    #[test]
    fn validate_reports_missing_parts() {
        assert_eq!(
            validate(&make_link("", None, None)),
            vec!["scheme is empty"]
        );
        assert_eq!(
            validate(&make_link("https", None, None)),
            vec!["https link has no host"]
        );
        assert_eq!(
            validate(&make_link("http", None, Some("/x"))),
            vec![
                "http link has no host",
                "pathPrefix is set but the host is missing"
            ]
        );
        assert_eq!(
            validate(&make_link("", Some("example.com"), None)),
            vec!["host \"example.com\" is set but the scheme is empty"]
        );
    }

    #[test]
    fn validate_notes_wildcard_hosts() {
        assert_eq!(
            validate(&make_link("", Some("*.example.com"), None)),
            vec![
                "host \"*.example.com\" is set but the scheme is empty",
                "wildcard host \"*.example.com\" needs an http(s) scheme to match",
            ]
        );
        assert_eq!(
            validate(&make_link("demo", Some("*.example.com"), None)),
            vec!["wildcard host \"*.example.com\" only matches http(s), not \"demo\""]
        );
    }

    #[test]
    fn summary_counts_verified_web_and_custom_links() {
        let links = vec![
            DeepLink {
                auto_verify: true,
                ..make_link("https", Some("a.example.com"), None)
            },
            DeepLink {
                auto_verify: true,
                ..make_link("http", Some("b.example.com"), None)
            },
            make_link("demo", Some("profile"), None),
        ];
        assert_eq!(
            summary(&links),
            "3 deep links: 2 verified http(s), 1 custom scheme"
        );
    }

    #[test]
    fn summary_covers_unverified_and_scheme_less_links() {
        let links = vec![
            make_link("https", Some("a.example.com"), None),
            make_link("", None, None),
            make_link("demo", None, None),
            make_link("demo", None, None),
        ];
        assert_eq!(
            summary(&links),
            "4 deep links: 1 unverified http(s), 2 custom schemes, 1 without a scheme"
        );
        assert_eq!(summary(&[]), "0 deep links");
    }
}
