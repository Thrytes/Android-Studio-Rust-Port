//! Deep-link delivery for Run configurations.
//!
//! A deep link is the URI the IDE hands to `am start -d` to prove that a
//! screen can be reached from outside the app. The manifest side only needs a
//! handful of attributes, so the scan below walks tags directly instead of
//! pulling in an XML dependency, and it stays tolerant of a manifest that is
//! half-typed in the editor. Matching mirrors Android intent resolution:
//! scheme and host select a filter, then the path prefix narrows it.

/// A URI split into the parts an intent filter can match on.
///
/// Scheme and host are lowercased because Android treats both as
/// case-insensitive; path and query keep their original case.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeepLink {
    pub scheme: String,
    pub host: String,
    pub path: String,
    pub query: String,
}

/// Parse `scheme://host/path?query` into its matching parts.
///
/// Returns `None` without a non-empty scheme or a `://` separator. An absent
/// path becomes `/`, and the query is kept verbatim without its `?` because
/// the activity receives it as-is.
pub fn parse(uri: &str) -> Option<DeepLink> {
    let uri = uri.trim();
    let (scheme, rest) = uri.split_once("://")?;
    if scheme.is_empty() {
        return None;
    }

    // The authority ends at the first path, query or fragment delimiter. A
    // fragment is dropped: Android never forwards it to the activity.
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, after) = rest.split_at(end);
    let after = match after.find('#') {
        Some(index) => &after[..index],
        None => after,
    };

    // Split the query off before reading the path: a query may contain '/'.
    let (path, query) = match after.split_once('?') {
        Some((path, query)) => (path, query),
        None => (after, ""),
    };

    Some(DeepLink {
        scheme: scheme.to_ascii_lowercase(),
        host: authority.to_ascii_lowercase(),
        path: if path.is_empty() {
            "/".to_string()
        } else {
            path.to_string()
        },
        query: query.to_string(),
    })
}

/// Check that a URI can actually be delivered.
///
/// Parsing alone is not enough: `myapp:///path` parses but has no host, so
/// Android would have nothing to route it to.
pub fn validate(uri: &str) -> Result<(), String> {
    let link = parse(uri).ok_or_else(|| format!("not a deep link: {uri:?}"))?;
    if link.scheme.is_empty() {
        return Err(format!("missing scheme: {uri:?}"));
    }
    if link.host.is_empty() {
        return Err(format!("missing host: {uri:?}"));
    }
    Ok(())
}

/// Build the adb command that delivers `uri` to a device.
///
/// `package` is appended as the explicit target component, which is what the
/// Run configuration uses when the app is not the only handler.
pub fn am_command(serial: &str, uri: &str, package: Option<&str>) -> String {
    let mut command =
        format!("adb -s {serial} shell am start -a android.intent.action.VIEW -d \"{uri}\"");
    if let Some(package) = package {
        command.push(' ');
        command.push_str(package);
    }
    command
}

/// One `<intent-filter>`'s deep-link matching attributes.
///
/// A missing attribute stays empty: an empty path prefix matches every path,
/// while an empty scheme or host matches nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IntentFilter {
    pub scheme: String,
    pub host: String,
    pub path_prefix: String,
}

/// Collect every `<intent-filter>` in document order.
///
/// Each block yields exactly one filter, built from its `<data>` elements;
/// attributes may be split across several `<data>` tags, as the manifest
/// merger often emits them.
pub fn intent_filters(manifest: &str) -> Vec<IntentFilter> {
    scan(manifest)
        .into_iter()
        .map(|entry| entry.filter)
        .collect()
}

/// Whether `link` would resolve to `filter`.
///
/// The scheme is compared case-insensitively, `*` matches any host, and the
/// path must start with the filter's prefix.
pub fn matches_filter(link: &DeepLink, filter: &IntentFilter) -> bool {
    link.scheme.eq_ignore_ascii_case(&filter.scheme)
        && (filter.host == "*" || link.host == filter.host)
        && link.path.starts_with(&filter.path_prefix)
}

/// The `android:name` of the first activity that handles `uri`.
///
/// Activities are considered in document order, matching how Android resolves
/// an intent when several filters overlap.
pub fn handling_activity(manifest: &str, uri: &str) -> Option<String> {
    let link = parse(uri)?;
    scan(manifest).into_iter().find_map(|entry| {
        let activity = entry.activity?;
        matches_filter(&link, &entry.filter).then_some(activity)
    })
}

/// `package` attribute of the manifest root, when declared.
pub fn manifest_package(manifest: &str) -> Option<String> {
    let mut pos = 0;
    while pos < manifest.len() {
        let offset = manifest[pos..].find('<')?;
        pos += offset;
        let rest = &manifest[pos..];
        if rest.starts_with("<!--") {
            let end = rest.find("-->")?;
            pos += end + 3;
            continue;
        }
        if rest.starts_with("<?") || rest.starts_with("<!") {
            let end = find_tag_end(rest)?;
            pos += end;
            continue;
        }
        let end = find_tag_end(rest)?;
        let raw = &rest[..end];
        pos += end;
        if raw.starts_with("</") {
            continue;
        }
        let body = raw.trim_start_matches('<').trim_end_matches('>');
        let body = body.trim_end().trim_end_matches('/');
        if tag_name(body) == "manifest" {
            return attr_value(&attributes(body), "package").map(str::to_string);
        }
    }
    None
}

/// One planned deep-link delivery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delivery {
    /// URI as configured, trimmed.
    pub uri: String,
    /// adb command that delivers it.
    pub command: String,
    /// Fully qualified activity the manifest says handles it, when one does.
    pub activity: Option<String>,
    /// True when the command names the target package.
    pub explicit: bool,
}

/// Plan a delivery and resolve the activity the manifest expects.
///
/// Fails only for an invalid URI; a URI with no matching activity still plans
/// (with `activity: None`) so the dialog can warn instead of refusing.
pub fn delivery(
    manifest: &str,
    serial: &str,
    uri: &str,
    package: Option<&str>,
) -> Result<Delivery, String> {
    validate(uri)?;
    let uri = uri.trim();
    let activity =
        handling_activity(manifest, uri).map(|activity| match manifest_package(manifest) {
            Some(package) => resolve_component(&package, &activity),
            None => activity,
        });
    Ok(Delivery {
        uri: uri.to_string(),
        command: am_command(serial, uri, package),
        activity,
        explicit: package.is_some(),
    })
}

/// Result of comparing a delivery with the activity actually resumed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeliveryCheck {
    /// The manifest's handler is the resumed activity.
    Handled,
    /// A different activity resumed; the link went elsewhere.
    OtherActivity(String),
    /// The dump had no resumed activity to compare.
    Unknown,
}

/// Component of the resumed (front) activity in `dumpsys activity` output.
///
/// Reads `mResumedActivity`, `topResumedActivity` or the older
/// `mFocusedActivity` line and returns its first `package/activity` token.
pub fn resumed_activity(dumpsys: &str) -> Option<String> {
    for line in dumpsys.lines() {
        let trimmed = line.trim();
        if !(trimmed.contains("mResumedActivity")
            || trimmed.contains("topResumedActivity")
            || trimmed.contains("mFocusedActivity"))
        {
            continue;
        }
        for token in trimmed.split_whitespace() {
            if token.contains('/') && !token.starts_with('{') {
                return Some(
                    token
                        .trim_matches(|ch| matches!(ch, '{' | '}' | ',' | ';'))
                        .to_string(),
                );
            }
        }
    }
    None
}

/// Compare a planned delivery with a `dumpsys activity` dump.
///
/// Without a predicted handler any resumed activity is `OtherActivity`, and
/// an unreadable dump is `Unknown`.
pub fn check_delivery(delivery: &Delivery, dumpsys: &str) -> DeliveryCheck {
    let Some(resumed) = resumed_activity(dumpsys) else {
        return DeliveryCheck::Unknown;
    };
    match &delivery.activity {
        Some(expected) if component_class(expected) == component_class(&resumed) => {
            DeliveryCheck::Handled
        }
        _ => DeliveryCheck::OtherActivity(resumed),
    }
}

/// Resolve a leading `.` in an activity name against its package.
fn resolve_component(package: &str, activity: &str) -> String {
    match activity.strip_prefix('.') {
        Some(rest) => format!("{package}.{rest}"),
        None => activity.to_string(),
    }
}

/// Class name of a component token: `p/.Main` and `p.Main` both mean `p.Main`.
fn component_class(component: &str) -> String {
    match component.split_once('/') {
        Some((package, activity)) => resolve_component(package, activity),
        None => component.to_string(),
    }
}

/// An intent filter together with the activity that declared it.
struct ManifestFilter {
    activity: Option<String>,
    filter: IntentFilter,
}

/// Walk the manifest once, pairing each intent filter with its activity.
///
/// The scan is deliberately tolerant: it skips comments and declarations,
/// honours quoted `>` in attribute values, and flushes an unclosed filter at
/// the end instead of dropping it.
fn scan(manifest: &str) -> Vec<ManifestFilter> {
    let mut entries = Vec::new();
    let mut activity: Option<String> = None;
    let mut pending: Option<IntentFilter> = None;
    let mut pos = 0;

    while pos < manifest.len() {
        let Some(offset) = manifest[pos..].find('<') else {
            break;
        };
        pos += offset;
        let rest = &manifest[pos..];

        // Comments and declarations may contain `>` or tag-like text, so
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
            let Some(end) = find_tag_end(rest) else { break };
            pos += end;
            continue;
        }

        let Some(end) = find_tag_end(rest) else { break };
        let raw = &rest[..end];
        pos += end;

        if let Some(closing) = raw.strip_prefix("</") {
            let name = closing.trim_end_matches('>').trim();
            match name {
                "activity" => activity = None,
                "intent-filter" => {
                    if let Some(filter) = pending.take() {
                        entries.push(ManifestFilter {
                            activity: activity.clone(),
                            filter,
                        });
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
                activity = attr_value(&attrs, "android:name").map(str::to_string);
                // `<activity ... />` has no children, so it must not leak its
                // name into filters declared later.
                if self_closing {
                    activity = None;
                }
            }
            "intent-filter" => {
                pending = Some(IntentFilter::default());
                if self_closing {
                    entries.push(ManifestFilter {
                        activity: activity.clone(),
                        filter: pending.take().unwrap_or_default(),
                    });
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

    if let Some(filter) = pending {
        entries.push(ManifestFilter { activity, filter });
    }
    entries
}

/// Fill a field from the first non-empty attribute value.
///
/// Repeated `<data>` elements are common after merging, and one representative
/// value is all this model can hold, so the first one wins.
fn assign(field: &mut String, value: Option<&str>) {
    if field.is_empty() {
        if let Some(value) = value {
            *field = value.to_string();
        }
    }
}

/// Index just past the `>` that closes the tag, ignoring `>` inside quotes.
fn find_tag_end(text: &str) -> Option<usize> {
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
        let Some(quote) = after.chars().next() else {
            break;
        };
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

/// The value of the first attribute called `name`.
fn attr_value<'a>(attrs: &[(&'a str, &'a str)], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(key, _)| *key == name)
        .map(|(_, value)| *value)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = r#"
<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="com.example.app">
    <application>
        <activity android:name=".MainActivity">
            <intent-filter>
                <action android:name="android.intent.action.MAIN" />
                <category android:name="android.intent.category.LAUNCHER" />
            </intent-filter>
        </activity>
        <activity android:name=".LinkActivity">
            <intent-filter>
                <action android:name="android.intent.action.VIEW" />
                <data android:scheme="myapp" android:host="example.com" android:pathPrefix="/open" />
            </intent-filter>
        </activity>
        <activity android:name=".FallbackActivity">
            <intent-filter>
                <data android:scheme="myapp" android:host="*" />
            </intent-filter>
        </activity>
    </application>
</manifest>
"#;

    #[test]
    fn parses_full_uri() {
        let link = parse("MyApp://Example.COM/open/item?id=7&name=rust").unwrap();
        assert_eq!(link.scheme, "myapp");
        assert_eq!(link.host, "example.com");
        assert_eq!(link.path, "/open/item");
        assert_eq!(link.query, "id=7&name=rust");
    }

    #[test]
    fn no_query_leaves_query_empty() {
        let link = parse("myapp://host/path").unwrap();
        assert_eq!(link.path, "/path");
        assert_eq!(link.query, "");
        assert_eq!(parse("myapp://host").unwrap().path, "/");
    }

    #[test]
    fn invalid_uri_is_none() {
        assert!(parse("example.com/path").is_none());
        assert!(parse("myapp:/host/path").is_none());
        assert!(parse("://host/path").is_none());
    }

    #[test]
    fn validate_checks_scheme_and_host() {
        assert!(validate("myapp://host/path").is_ok());
        assert!(validate("myapp:///path").is_err());
        assert!(validate("no-scheme").is_err());
    }

    #[test]
    fn am_command_without_package() {
        assert_eq!(
            am_command("emulator-5554", "myapp://host/path", None),
            "adb -s emulator-5554 shell am start -a android.intent.action.VIEW \
             -d \"myapp://host/path\""
        );
    }

    #[test]
    fn am_command_with_package() {
        assert_eq!(
            am_command(
                "emulator-5554",
                "myapp://host/path",
                Some("com.example.app")
            ),
            "adb -s emulator-5554 shell am start -a android.intent.action.VIEW \
             -d \"myapp://host/path\" com.example.app"
        );
    }

    #[test]
    fn intent_filters_are_parsed() {
        let manifest = r#"
            <activity android:name=".LinkActivity">
                <intent-filter>
                    <data android:scheme="myapp" />
                    <data android:host="example.com" android:pathPrefix="/open" />
                </intent-filter>
            </activity>
        "#;
        let filters = intent_filters(manifest);
        assert_eq!(filters.len(), 1);
        assert_eq!(filters[0].scheme, "myapp");
        assert_eq!(filters[0].host, "example.com");
        assert_eq!(filters[0].path_prefix, "/open");
    }

    #[test]
    fn wildcard_host_matches() {
        let link = parse("myapp://anything.example/item").unwrap();
        let filter = IntentFilter {
            scheme: "MyApp".to_string(),
            host: "*".to_string(),
            path_prefix: String::new(),
        };
        assert!(matches_filter(&link, &filter));
    }

    #[test]
    fn path_prefix_narrows_the_match() {
        let link = parse("myapp://example.com/open/item").unwrap();
        let base = IntentFilter {
            scheme: "myapp".to_string(),
            host: "example.com".to_string(),
            path_prefix: "/open".to_string(),
        };
        assert!(matches_filter(&link, &base));
        let other = IntentFilter {
            path_prefix: "/closed".to_string(),
            ..base
        };
        assert!(!matches_filter(&link, &other));
    }

    #[test]
    fn handling_activity_picks_matching_filter() {
        assert_eq!(
            handling_activity(MANIFEST, "myapp://example.com/open/item?id=7").as_deref(),
            Some(".LinkActivity")
        );
    }

    #[test]
    fn no_handler_returns_none() {
        assert_eq!(
            handling_activity(MANIFEST, "otherapp://example.com/open"),
            None
        );
        assert_eq!(handling_activity(MANIFEST, "not a uri"), None);
    }

    #[test]
    fn delivery_resolves_the_expected_activity() {
        let plan = delivery(
            MANIFEST,
            "emulator-5554",
            "myapp://example.com/open/item",
            None,
        )
        .unwrap();
        assert_eq!(
            plan.activity.as_deref(),
            Some("com.example.app.LinkActivity")
        );
        assert_eq!(
            plan.command,
            am_command("emulator-5554", "myapp://example.com/open/item", None)
        );
        assert!(!plan.explicit);
        assert_eq!(
            manifest_package(MANIFEST).as_deref(),
            Some("com.example.app")
        );

        let explicit = delivery(
            MANIFEST,
            "serial",
            "myapp://example.com/open",
            Some("com.example.app"),
        )
        .unwrap();
        assert!(explicit.explicit);
        assert!(delivery(MANIFEST, "serial", "not a uri", None).is_err());
        // No matching filter still plans, so the dialog can warn.
        let unhandled = delivery(MANIFEST, "serial", "otherapp://x/y", None).unwrap();
        assert_eq!(unhandled.activity, None);
    }

    #[test]
    fn resumed_activity_reads_dumpsys_lines() {
        assert_eq!(
            resumed_activity(
                "  topResumedActivity=ActivityRecord{abc u0 com.example.app/.LinkActivity t5}"
            )
            .as_deref(),
            Some("com.example.app/.LinkActivity")
        );
        assert_eq!(
            resumed_activity(
                "    mResumedActivity: ActivityRecord{8f1a u0 com.example.app/com.example.app.MainActivity t123}"
            )
            .as_deref(),
            Some("com.example.app/com.example.app.MainActivity")
        );
        assert_eq!(resumed_activity("nothing here"), None);
    }

    #[test]
    fn check_delivery_compares_with_the_resumed_activity() {
        let plan = delivery(MANIFEST, "serial", "myapp://example.com/open/item", None).unwrap();
        assert_eq!(
            check_delivery(
                &plan,
                "mResumedActivity: ActivityRecord{x u0 com.example.app/.LinkActivity t1}"
            ),
            DeliveryCheck::Handled
        );
        assert_eq!(
            check_delivery(
                &plan,
                "mResumedActivity: ActivityRecord{x u0 com.example.app/.MainActivity t1}"
            ),
            DeliveryCheck::OtherActivity("com.example.app/.MainActivity".to_string())
        );
        assert_eq!(check_delivery(&plan, ""), DeliveryCheck::Unknown);
    }
}
