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
fn start_command(serial: &str, component: &str, wait: bool, extras: &[(String, String)]) -> String {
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
/// Only values made of characters the shell cannot interpret stay bare, so
/// ordinary extras remain easy to read. Everything else is single-quoted: a
/// single quote cannot live inside single quotes, hence the close, escape and
/// reopen sequence.
fn shell_quote(value: &str) -> String {
    let safe = !value.is_empty()
        && value.chars().all(|ch| {
            ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.' | '/' | ':' | '@' | '+')
        });
    if safe {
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

/// Fully qualified class name for an activity written relative to `package`.
///
/// A leading dot is joined to the package, a bare class is placed below it and
/// a dotted name is already qualified.
fn qualified_class(package: &str, activity: &str) -> String {
    let package = package.trim_end_matches('.');
    if activity.starts_with('.') {
        format!("{package}{activity}")
    } else if activity.contains('.') {
        activity.to_string()
    } else {
        format!("{package}.{activity}")
    }
}

/// The activity declared in `manifest` that `activity` names, if any.
///
/// Android resolves a leading dot against the package and a bare class below
/// it; a fully qualified name matches as-is. The declared spelling is returned
/// so the dialog can show what the manifest actually contains.
pub fn resolve_activity(package: &str, activity: &str, manifest: &str) -> Option<String> {
    let wanted = qualified_class(package, activity);
    parse_activities(manifest)
        .into_iter()
        .find(|declared| qualified_class(package, declared) == wanted)
}

/// Validate, resolve and build the launch command for a configured activity.
///
/// The component is qualified against `package` exactly like [`component`],
/// then turned into an `am start` command. A malformed activity is an error
/// instead of a command the device would reject.
pub fn launch_command(
    serial: &str,
    package: &str,
    activity: &str,
    extras: &[(String, String)],
) -> Result<String, String> {
    validate_activity(activity)?;
    Ok(am_start(serial, &component(package, activity), extras))
}

/// A validated, manifest-checked launch that is ready to execute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchPlan {
    /// The activity spelling found in the manifest, e.g. `.MainActivity`.
    pub declared: String,
    /// Android component name, e.g. `com.example.app/.MainActivity`.
    pub component: String,
    /// Arguments for `adb`; the executable itself is not included, so a
    /// caller can hand these straight to `std::process::Command`.
    pub args: Vec<String>,
}

impl LaunchPlan {
    /// The equivalent command line, for logs and the copy button.
    pub fn command(&self) -> String {
        let mut command = String::from("adb");
        for arg in &self.args {
            command.push(' ');
            command.push_str(arg);
        }
        command
    }
}

/// Resolve a configured activity against the manifest and prepare its launch.
///
/// Unlike [`launch_command`], the activity must actually be declared by the
/// manifest, so a typo is reported before anything touches a device. The plan
/// keeps both the resolved component and the exact `adb` arguments, which is
/// what lets the dialog run the chosen component instead of only copying text.
pub fn launch_plan(
    serial: &str,
    package: &str,
    activity: &str,
    manifest: &str,
    extras: &[(String, String)],
) -> Result<LaunchPlan, String> {
    build_plan(serial, package, activity, manifest, false, extras)
}

/// Like [`launch_plan`] with `am start -W`, which waits for the launch result.
pub fn wait_plan(
    serial: &str,
    package: &str,
    activity: &str,
    manifest: &str,
) -> Result<LaunchPlan, String> {
    build_plan(serial, package, activity, manifest, true, &[])
}

fn build_plan(
    serial: &str,
    package: &str,
    activity: &str,
    manifest: &str,
    wait: bool,
    extras: &[(String, String)],
) -> Result<LaunchPlan, String> {
    if package.trim().is_empty() {
        return Err("application id is empty".to_string());
    }
    validate_activity(activity)?;
    let declared = resolve_activity(package, activity, manifest)
        .ok_or_else(|| format!("activity `{activity}` is not declared in the manifest"))?;
    let component = component(package, &declared);

    let mut args = vec![
        "-s".to_string(),
        serial.to_string(),
        "shell".to_string(),
        "am".to_string(),
        "start".to_string(),
    ];
    if wait {
        args.push("-W".to_string());
    }
    args.push("-n".to_string());
    args.push(component.clone());
    for (key, value) in extras {
        args.push("--es".to_string());
        args.push(key.clone());
        // adb joins the arguments and the device shell re-parses them, so the
        // value still needs the same quoting as the copied command.
        args.push(shell_quote(value));
    }

    Ok(LaunchPlan {
        declared,
        component,
        args,
    })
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
                    if attr_value(&tag.attrs, "android:name") == Some("android.intent.action.MAIN")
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
        assert_eq!(
            component("com.app", ".MainActivity"),
            "com.app/.MainActivity"
        );
        assert_eq!(
            component("com.app", "MainActivity"),
            "com.app/.MainActivity"
        );
        assert_eq!(
            component("com.app", "com.other.OtherActivity"),
            "com.other.OtherActivity"
        );
        // A package with a trailing dot produces the same component.
        assert_eq!(
            component("com.app.", ".MainActivity"),
            "com.app/.MainActivity"
        );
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

    #[test]
    fn am_start_quotes_shell_metacharacters() {
        let extras = vec![
            ("semi".to_string(), "a;b".to_string()),
            ("dollar".to_string(), "$HOME".to_string()),
            ("empty".to_string(), String::new()),
        ];
        let command = am_start("emulator-5554", "com.app/.MainActivity", &extras);
        assert!(command.contains("--es semi 'a;b'"), "{command}");
        assert!(command.contains("--es dollar '$HOME'"), "{command}");
        assert!(command.contains("--es empty ''"), "{command}");
    }

    #[test]
    fn resolve_activity_matches_manifest_spellings() {
        assert_eq!(
            resolve_activity("com.example.app", "MainActivity", MANIFEST),
            Some(".MainActivity".to_string())
        );
        assert_eq!(
            resolve_activity("com.example.app", ".MainActivity", MANIFEST),
            Some(".MainActivity".to_string())
        );
        assert_eq!(
            resolve_activity("com.example.app", "com.example.app.MainActivity", MANIFEST),
            Some(".MainActivity".to_string())
        );
        assert_eq!(
            resolve_activity("com.example.app", "Missing", MANIFEST),
            None
        );
    }

    #[test]
    fn launch_command_validates_and_builds() {
        assert_eq!(
            launch_command("emulator-5554", "com.app", ".MainActivity", &[]).unwrap(),
            "adb -s emulator-5554 shell am start -n com.app/.MainActivity"
        );
        assert!(launch_command("emulator-5554", "com.app", "bad name", &[]).is_err());
    }

    #[test]
    fn launch_plan_resolves_the_manifest_spelling() {
        let plan = launch_plan(
            "emulator-5554",
            "com.example.app",
            "MainActivity",
            MANIFEST,
            &[],
        )
        .expect("declared activity");
        assert_eq!(plan.declared, ".MainActivity");
        assert_eq!(plan.component, "com.example.app/.MainActivity");
        assert_eq!(
            plan.command(),
            am_start("emulator-5554", "com.example.app/.MainActivity", &[])
        );
    }

    #[test]
    fn launch_plan_rejects_an_undeclared_activity() {
        let error = launch_plan(
            "emulator-5554",
            "com.example.app",
            "MissingActivity",
            MANIFEST,
            &[],
        )
        .expect_err("undeclared activity");
        assert!(error.contains("not declared"), "{error}");
    }

    #[test]
    fn launch_plan_rejects_a_malformed_activity_and_empty_package() {
        assert!(launch_plan(
            "emulator-5554",
            "com.example.app",
            "bad name",
            MANIFEST,
            &[]
        )
        .is_err());
        assert!(launch_plan("emulator-5554", " ", ".MainActivity", MANIFEST, &[]).is_err());
    }

    #[test]
    fn launch_plan_args_are_ready_to_execute() {
        let extras = vec![("message".to_string(), "hello world".to_string())];
        let plan = launch_plan(
            "emulator-5554",
            "com.example.app",
            ".MainActivity",
            MANIFEST,
            &extras,
        )
        .expect("declared activity");
        let args: Vec<&str> = plan.args.iter().map(String::as_str).collect();
        assert_eq!(
            args,
            vec![
                "-s",
                "emulator-5554",
                "shell",
                "am",
                "start",
                "-n",
                "com.example.app/.MainActivity",
                "--es",
                "message",
                "'hello world'",
            ]
        );
    }

    #[test]
    fn wait_plan_adds_the_wait_flag() {
        let plan = wait_plan(
            "emulator-5554",
            "com.example.app",
            ".MainActivity",
            MANIFEST,
        )
        .expect("declared activity");
        assert_eq!(
            plan.command(),
            wait_command("emulator-5554", "com.example.app/.MainActivity")
        );
        let args: Vec<&str> = plan.args.iter().map(String::as_str).collect();
        assert_eq!(args[5], "-W");
        assert_eq!(args[6], "-n");
    }
}
