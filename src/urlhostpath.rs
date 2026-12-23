//! URL host and path helper: turn a URL into the intent filter an activity
//! needs so Android can open it.
//!
//! The flow is deliberately small and dependency-free: [`parse`] splits a URL,
//! [`intent_filter`] renders the manifest snippet, and [`insert_into_manifest`]
//! places it inside the matching `<activity>`. Everything works on plain
//! strings so a half-typed manifest stays editable.

/// One URL an activity should handle, split into the parts an intent filter
/// needs. `path` always starts with `/` after [`parse`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UrlEntry {
    pub scheme: String,
    pub host: String,
    pub path: String,
}

/// Split `text` into scheme, host and path.
///
/// Returns `None` when the scheme or host is missing, because an intent filter
/// without either would claim nothing. A URL without a path gets `/`, which is
/// the path prefix that matches every path on the host.
pub fn parse(text: &str) -> Option<UrlEntry> {
    let (scheme, rest) = text.split_once("://")?;
    if scheme.is_empty() {
        return None;
    }

    // The host ends at the first slash; everything from there on is the path.
    let (host, path) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, "/"),
    };
    if host.is_empty() {
        return None;
    }

    Some(UrlEntry {
        scheme: scheme.to_string(),
        host: host.to_string(),
        path: path_prefix(path),
    })
}

/// Check that `host` is a plausible domain name.
///
/// A host needs a dot (so `localhost` is rejected), must not carry a scheme and
/// must not contain whitespace. Case is irrelevant: `Example.COM` is fine,
/// because host names are compared case-insensitively.
pub fn validate_host(host: &str) -> Result<(), String> {
    if host.contains("://") {
        return Err(format!("host must not include a scheme: {host}"));
    }
    if host.chars().any(char::is_whitespace) {
        return Err(format!("host must not contain spaces: {host}"));
    }
    if !host.contains('.') {
        return Err(format!("host must contain a dot: {host}"));
    }
    Ok(())
}

/// Ensure `path` starts with `/`, keeping it unchanged otherwise.
///
/// The empty path becomes `/` so the resulting prefix matches every path.
pub fn path_prefix(path: &str) -> String {
    if path.starts_with('/') {
        path.to_string()
    } else {
        format!("/{path}")
    }
}

/// The manifest `<intent-filter>` that opens `entry` in an activity.
///
/// It is indented for pasting inside an existing `<activity>` and declares the
/// VIEW action plus the BROWSABLE and DEFAULT categories Android requires for
/// a link that can be opened from a browser.
pub fn intent_filter(entry: &UrlEntry) -> String {
    format!(
        r#"    <intent-filter>
        <action android:name="android.intent.action.VIEW" />
        <category android:name="android.intent.category.BROWSABLE" />
        <category android:name="android.intent.category.DEFAULT" />
        <data android:scheme="{scheme}" android:host="{host}" android:pathPrefix="{path}" />
    </intent-filter>"#,
        scheme = entry.scheme,
        host = entry.host,
        path = entry.path,
    )
}

/// Insert the filter for `entry` before `activity`'s closing `</activity>`.
///
/// `activity` is matched against the full `android:name` attribute value, so it
/// must be written exactly as in the manifest (for example `.MainActivity`).
/// Returns `Err` when no such activity exists or it has no closing tag.
pub fn insert_into_manifest(
    manifest: &str,
    activity: &str,
    entry: &UrlEntry,
) -> Result<String, String> {
    let needle = format!("android:name=\"{activity}\"");
    let Some(name_pos) = manifest.find(&needle) else {
        return Err(format!("activity {activity} not found in manifest"));
    };
    let Some(close_offset) = manifest[name_pos..].find("</activity>") else {
        return Err(format!(
            "activity {activity} has no closing </activity> tag"
        ));
    };
    let close = name_pos + close_offset;

    // Prefer inserting at the start of the closing tag's line so the filter
    // keeps its own 4-space indentation and the closing tag keeps its original
    // one. If the tag is inline, fall back to inserting right before it.
    let line_start = manifest[..close]
        .rfind('\n')
        .map(|index| index + 1)
        .unwrap_or(0);
    let filter = intent_filter(entry);
    if manifest[line_start..close].trim().is_empty() {
        Ok(format!(
            "{}{}\n{}",
            &manifest[..line_start],
            filter,
            &manifest[line_start..]
        ))
    } else {
        Ok(format!(
            "{}\n{}\n{}",
            &manifest[..close],
            filter,
            &manifest[close..]
        ))
    }
}

/// One-line form of `entry`, e.g. `https://example.com/foo`.
pub fn summary(entry: &UrlEntry) -> String {
    format!("{}://{}{}", entry.scheme, entry.host, entry.path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry() -> UrlEntry {
        UrlEntry {
            scheme: "https".to_string(),
            host: "example.com".to_string(),
            path: "/foo".to_string(),
        }
    }

    const MANIFEST: &str = r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android">
    <application>
        <activity android:name=".MainActivity">
        </activity>
        <activity android:name=".OtherActivity"></activity>
    </application>
</manifest>
"#;

    #[test]
    fn parse_with_path() {
        assert_eq!(
            parse("https://example.com/foo"),
            Some(UrlEntry {
                scheme: "https".to_string(),
                host: "example.com".to_string(),
                path: "/foo".to_string(),
            })
        );
    }

    #[test]
    fn parse_without_path_defaults_to_root() {
        let parsed = parse("https://example.com").unwrap();
        assert_eq!(parsed.path, "/");
        assert_eq!(parsed.host, "example.com");
    }

    #[test]
    fn parse_invalid_is_none() {
        assert_eq!(parse("example.com/foo"), None);
        assert_eq!(parse("https://"), None);
        assert_eq!(parse(""), None);
        assert_eq!(parse("not a url"), None);
    }

    #[test]
    fn validate_host_accepts_domain() {
        assert_eq!(validate_host("example.com"), Ok(()));
        // Host names are case-insensitive, so mixed case is valid too.
        assert_eq!(validate_host("Example.COM"), Ok(()));
    }

    #[test]
    fn validate_host_rejects_bad_values() {
        assert!(validate_host("localhost").is_err());
        assert!(validate_host("https://example.com").is_err());
        assert!(validate_host("exa mple.com").is_err());
        assert!(validate_host("").is_err());
    }

    #[test]
    fn path_prefix_is_added() {
        assert_eq!(path_prefix("foo/bar"), "/foo/bar");
        assert_eq!(path_prefix(""), "/");
    }

    #[test]
    fn path_prefix_is_kept() {
        assert_eq!(path_prefix("/foo"), "/foo");
    }

    #[test]
    fn intent_filter_contains_data() {
        let filter = intent_filter(&entry());
        assert!(filter.trim_start().starts_with("<intent-filter>"));
        assert!(filter.contains("android.intent.action.VIEW"));
        assert!(filter.contains("android.intent.category.BROWSABLE"));
        assert!(filter.contains("android.intent.category.DEFAULT"));
        assert!(filter.contains(
            r#"<data android:scheme="https" android:host="example.com" android:pathPrefix="/foo" />"#
        ));
        // Every line is indented for pasting inside an activity.
        assert!(filter.lines().all(|line| line.starts_with("    ")));
    }

    #[test]
    fn insert_into_manifest_places_filter_before_closing_tag() {
        let result = insert_into_manifest(MANIFEST, ".MainActivity", &entry()).unwrap();
        let main_close = result.find("</activity>").unwrap();
        let filter = result.find("<intent-filter>").unwrap();
        assert!(filter < main_close, "filter must be inside the activity");
        assert!(result.contains("android:pathPrefix=\"/foo\""));
        // The other activity is untouched and nothing was lost.
        assert_eq!(result.matches("</activity>").count(), 2);
        assert!(result.contains(".OtherActivity"));
    }

    #[test]
    fn insert_into_manifest_missing_activity_is_err() {
        let result = insert_into_manifest(MANIFEST, ".MissingActivity", &entry());
        assert!(result.is_err());
        assert!(result.unwrap_err().contains(".MissingActivity"));
    }

    #[test]
    fn summary_is_full_url() {
        assert_eq!(summary(&entry()), "https://example.com/foo");
    }
}
