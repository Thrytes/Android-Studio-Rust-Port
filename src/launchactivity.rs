//! Launch a specified activity on a connected device.
//!
//! Deployment usually resolves the launcher activity from the installed
//! package. This module handles the explicit case: the user names an activity,
//! it is validated and resolved against the application id, and the result is
//! turned into an `am start` command. Manifest parsing lives here too so the
//! caller can check the configured activity before touching a device.
//!
//! The module is self-contained (std only) so it can be compiled as its own
//! crate root for focused tests.

/// Build the Android component name for an activity.
///
/// Android treats a leading dot as relative to the package, a name without any
/// dot as a class below the package, and anything else as already qualified.
/// The package's trailing dots are dropped first so `com.app.` and `com.app`
/// produce the same component.
pub fn component(package: &str, activity: &str) -> String {
    let package = package.trim_end_matches('.');
    if activity.starts_with('.') {
        return format!("{package}/{activity}");
    }
    if activity.contains('.') {
        return activity.to_string();
    }
    format!("{package}/.{activity}")
}

/// Check that `activity` looks like an Android activity name.
///
/// The accepted shape is an optional single leading dot followed by
/// dot-separated segments made of letters, digits, `_` and `$`. Empty
/// segments (including a trailing dot) are rejected because `am` cannot
/// resolve them.
pub fn validate_activity(activity: &str) -> Result<(), String> {
    if activity.is_empty() {
        return Err("activity name is empty".to_string());
    }

    let body = activity.strip_prefix('.').unwrap_or(activity);
    if body.is_empty() {
        return Err("activity name needs a class name after the leading dot".to_string());
    }

    for ch in body.chars() {
        if !(ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '$')) {
            return Err(format!(
                "activity name contains `{ch}`; only letters, digits, dots, underscores and dollars are allowed"
            ));
        }
    }

    if body.split('.').any(str::is_empty) {
        return Err("activity name contains an empty segment".to_string());
    }

    Ok(())
}

/// Build the `adb shell am start` command for one activity.
///
/// Extras are passed as string extras (`--es`). Values with whitespace are
/// single-quoted for the device shell; plain values stay readable in logs.
pub fn am_start(serial: &str, component: &str, extras: &[(String, String)]) -> String {
    start_command(serial, component, false, extras)
}

/// Build an `am start -W` command, which waits for the launch to finish.
pub fn wait_command(serial: &str, component: &str) -> String {
    start_command(serial, component, true, &[])
}

/// Shared command builder for the two public launch forms.
fn start_command(
    serial: &str,
    component: &str,
    wait: bool,
    extras: &[(String, String)],
) -> String {
    let mut command = format!("adb -s {serial} shell am start");
    if wait {
        command.push_str(" -W");
    }
    command.push_str(" -n ");
    command.push_str(component);

    for (key, value) in extras {
        command.push_str(" --es ");
        command.push_str(key);
        command.push(' ');
        command.push_str(&shell_quote(value));
    }

    command
}

/// Quote one value for the POSIX shell used by `adb shell`.
///
/// Only values that need it are quoted, so ordinary extras remain easy to
/// read. A single quote cannot live inside single quotes, hence the close,
/// escape and reopen sequence.
fn shell_quote(value: &str) -> String {
    if !value.chars().any(char::is_whitespace) {
        return value.to_string();
    }

    let mut quoted = String::with_capacity(value.len() + 2);
    quoted.push('\'');
    for ch in value.chars() {
        if ch == '\'' {
            quoted.push_str("'\\''");
        } else {
            quoted.push(ch);
        }
    }
    quoted.push('\'');
    quoted
}

/// Every activity and activity-alias name in the manifest, in document order.
///
/// Names are deduplicated because a manifest may repeat an activity after a
/// merge, and a picker should show each component once.
pub fn parse_activities(manifest: &str) -> Vec<String> {
    let mut activities = Vec::new();

    for tag in tags(manifest) {
        if tag.closing || !matches!(tag.name, "activity" | "activity-alias") {
            continue;
        }
        let Some(name) = activity_name(&tag.attrs) else {
            continue;
        };
        if !activities.iter().any(|existing| existing == &name) {
            activities.push(name);
        }
    }

    activities
}

/// The first activity whose intent filter has both MAIN and LAUNCHER.
///
/// Both entries must be in the same filter: an activity with a MAIN filter and
/// a separate LAUNCHER filter is not a launcher.
pub fn launcher_activity(manifest: &str) -> Option<String> {
    let mut activity: Option<String> = None;
    let mut filter: Option<FilterState> = None;

    for tag in tags(manifest) {
        if tag.closing {
            match tag.name {
                "activity" | "activity-alias" => activity = None,
                "intent-filter" => {
                    if let Some(state) = filter.take() {
                        if state.has_main && state.has_launcher {
                            if let Some(name) = state.activity {
                                return Some(name);
                            }
                        }
                    }
                }
                _ => {}
            }
            continue;
        }

        match tag.name {
            "activity" | "activity-alias" => {
                activity = activity_name(&tag.attrs);
                // A self-closing activity has no children, so its name must not
                // leak into a later intent filter.
                if tag.self_closing {
                    activity = None;
                }
            }
            "intent-filter" => {
                filter = Some(FilterState {
                    activity: activity.clone(),
                    has_main: false,
                    has_launcher: false,
                });
                if tag.self_closing {
                    filter = None;
                }
            }
            "action" => {
                if let Some(state) = filter.as_mut() {
                    if attr_value(&tag.attrs, "android:name")
                        == Some("android.intent.action.MAIN")
                    {
                        state.has_main = true;
                    }
                }
            }
            "category" => {
                if let Some(state) = filter.as_mut() {
                    if attr_value(&tag.attrs, "android:name")
                        == Some("android.intent.category.LAUNCHER")
                    {
                        state.has_launcher = true;
                    }
                }
            }
            _ => {}
        }
    }

    // Tolerate a manifest that ends before the closing intent-filter tag.
    filter
        .filter(|state| state.has_main && state.has_launcher)
        .and_then(|state| state.activity)
}

/// Whether `activity` is absent from the manifest's declared activities.
pub fn missing_activity(manifest: &str, activity: &str) -> bool {
    !parse_activities(manifest)
        .iter()
        .any(|declared| declared == activity)
}

/// One filter while the manifest scanner is inside it.
struct FilterState {
    activity: Option<String>,
    has_main: bool,
    has_launcher: bool,
}

/// The `android:name` of an activity tag, ignoring an empty value.
fn activity_name(attrs: &[(&str, &str)]) -> Option<String> {
    attr_value(attrs, "android:name")
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
}

/// One XML tag from a manifest.
struct Tag<'a> {
    name: &'a str,
    attrs: Vec<(&'a str, &'a str)>,
    closing: bool,
    self_closing: bool,
}

/// Walk the manifest and return every tag, skipping comments and declarations.
///
/// The scan is deliberately tolerant: it honours quoted `>` in attribute
/// values and ignores text outside tags. It does not build a tree because both
/// consumers only need document order plus the current tag's attributes.
fn tags(manifest: &str) -> Vec<Tag<'_>> {
    let mut tags = Vec::new();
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
            tags.push(Tag {
                name: closing.trim_end_matches('>').trim(),
                attrs: Vec::new(),
                closing: true,
                self_closing: false,
            });
            continue;
        }

        let body = raw.trim_start_matches('<').trim_end_matches('>');
        let self_closing = body.trim_end().ends_with('/');
        let body = body.trim_end().trim_end_matches('/');
        tags.push(Tag {
            name: tag_name(body),
            attrs: attributes(body),
            closing: false,
            self_closing,
        });
    }

    tags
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
<manifest xmlns:android="http://schemas.android.com/apk/res/android"
    package="com.example.app">
    <application>
        <activity android:name=".MainActivity" android:exported="true">
            <intent-filter>
                <action android:name="android.intent.action.MAIN" />
                <category android:name="android.intent.category.LAUNCHER" />
            </intent-filter>
        </activity>
        <activity android:name=".SettingsActivity" />
        <activity-alias android:name=".AliasActivity"
            android:targetActivity=".MainActivity">
            <intent-filter>
                <action android:name="android.intent.action.MAIN" />
                <category android:name="android.intent.category.LAUNCHER" />
            </intent-filter>
        </activity-alias>
        <activity android:name=".MainActivity" />
    </application>
</manifest>
"#;

    const NO_LAUNCHER: &str = r#"
<manifest xmlns:android="http://schemas.android.com/apk/res/android">
    <application>
        <activity android:name=".MainActivity">
            <intent-filter>
                <action android:name="android.intent.action.VIEW" />
            </intent-filter>
        </activity>
    </application>
</manifest>
"#;

    #[test]
    fn component_accepts_relative_bare_and_qualified_names() {
        assert_eq!(component("com.app", ".MainActivity"), "com.app/.MainActivity");
        assert_eq!(component("com.app", "MainActivity"), "com.app/.MainActivity");
        assert_eq!(
            component("com.app", "com.other.OtherActivity"),
            "com.other.OtherActivity"
        );
        // A package with a trailing dot produces the same component.
        assert_eq!(component("com.app.", ".MainActivity"), "com.app/.MainActivity");
    }

    #[test]
    fn validate_accepts_android_activity_names() {
        for activity in [
            "MainActivity",
            ".MainActivity",
            "com.app.MainActivity",
            "com.app.Outer$Inner",
            "_Main2",
        ] {
            assert_eq!(validate_activity(activity), Ok(()), "{activity}");
        }
    }

    #[test]
    fn validate_rejects_bad_activity_names() {
        for activity in [
            "",
            "Main Activity",
            "Main-Activity",
            "..MainActivity",
            "Main/Activity",
            "Main.",
        ] {
            assert!(validate_activity(activity).is_err(), "{activity}");
        }
    }

    #[test]
    fn am_start_adds_extras_and_quotes_values_with_spaces() {
        let extras = vec![
            ("plain".to_string(), "value".to_string()),
            ("message".to_string(), "hello world".to_string()),
            ("apostrophe".to_string(), "it's here".to_string()),
        ];

        assert_eq!(
            am_start("emulator-5554", "com.app/.MainActivity", &extras),
            r#"adb -s emulator-5554 shell am start -n com.app/.MainActivity --es plain value --es message 'hello world' --es apostrophe 'it'\''s here'"#
        );
        assert_eq!(
            am_start("emulator-5554", "com.app/.MainActivity", &[]),
            "adb -s emulator-5554 shell am start -n com.app/.MainActivity"
        );
    }

    #[test]
    fn wait_command_uses_the_wait_flag() {
        assert_eq!(
            wait_command("emulator-5554", "com.app/.MainActivity"),
            "adb -s emulator-5554 shell am start -W -n com.app/.MainActivity"
        );
    }

    #[test]
    fn parse_activities_keeps_order_and_dedupes() {
        assert_eq!(
            parse_activities(MANIFEST),
            vec![
                ".MainActivity".to_string(),
                ".SettingsActivity".to_string(),
                ".AliasActivity".to_string(),
            ]
        );
    }

    #[test]
    fn launcher_activity_needs_main_and_launcher_in_one_filter() {
        assert_eq!(
            launcher_activity(MANIFEST),
            Some(".MainActivity".to_string())
        );
    }

    #[test]
    fn missing_activity_checks_the_declared_names() {
        assert!(!missing_activity(MANIFEST, ".SettingsActivity"));
        assert!(missing_activity(MANIFEST, ".MissingActivity"));
    }

    #[test]
    fn no_launcher_filter_returns_none() {
        assert_eq!(launcher_activity(NO_LAUNCHER), None);
    }
}
