//! Launcher activity listing for a built artifact (RS-713).
//!
//! A manifest can declare more than one activity with a LAUNCHER intent
//! filter, so the single launcher icon does not say what is actually
//! startable. This module reads activity/category pairs from the manifest
//! text, keeps the launchable components, and builds the `am start` command
//! used to open one on a device.
//!
//! The scan is forgiving like the editor's other manifest readers: comments,
//! declarations and half-written tags are skipped so an artifact under
//! inspection still reports what it declares. Everything is std only and free
//! of crate references, so the file compiles and tests on its own as a crate
//! root.

/// Category segment that marks an activity as launchable.
const LAUNCHER: &str = "LAUNCHER";

/// One activity and the category segments its intent filters declare.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Component {
    /// `android:name` of the `<activity>`.
    pub activity: String,
    /// Last segment of every `<category android:name="...">`, in document order.
    pub categories: Vec<String>,
}

/// One entry per named `<activity>`, sorted by activity name.
///
/// Categories are only collected while an `<intent-filter>` is open inside
/// the activity, matching how Android decides what an activity can handle.
pub fn parse(manifest: &str) -> Vec<Component> {
    let mut components = Vec::new();
    let mut stack: Vec<String> = Vec::new();
    let mut current: Option<Component> = None;

    for tag in tags(manifest) {
        if tag.closing {
            // Forgiving close: pop through the matching element and finish the
            // activity if it was among the popped elements.
            let Some(position) = stack.iter().rposition(|name| *name == tag.name) else {
                continue;
            };
            let popped = stack.split_off(position);
            if popped.iter().any(|name| name == "activity") {
                if let Some(component) = current.take() {
                    components.push(component);
                }
            }
            continue;
        }

        match tag.name.as_str() {
            "activity" => {
                // Malformed nesting: do not lose the previous activity.
                if let Some(component) = current.take() {
                    components.push(component);
                }
                current = activity_name(&tag.attrs).map(|activity| Component {
                    activity,
                    categories: Vec::new(),
                });
                if tag.self_closing {
                    if let Some(component) = current.take() {
                        components.push(component);
                    }
                }
            }
            "category" if current.is_some() && inside_intent_filter(&stack) => {
                if let Some(category) = attr(&tag.attrs, "android:name").and_then(last_segment) {
                    if let Some(component) = current.as_mut() {
                        component.categories.push(category.to_string());
                    }
                }
            }
            _ => {}
        }

        if !tag.self_closing {
            stack.push(tag.name);
        }
    }

    // Tolerate a truncated document with an unclosed activity.
    if let Some(component) = current.take() {
        components.push(component);
    }

    components.sort_by(|a, b| a.activity.cmp(&b.activity));
    components
}

/// Components that declare a LAUNCHER category, sorted by activity name.
pub fn launcher(components: &[Component]) -> Vec<&Component> {
    let mut launchable: Vec<&Component> = components
        .iter()
        .filter(|component| {
            component
                .categories
                .iter()
                .any(|category| category == LAUNCHER)
        })
        .collect();
    launchable.sort_by(|a, b| a.activity.cmp(&b.activity));
    launchable
}

/// Names of activities with `android:exported="true"`, sorted.
pub fn exported(manifest: &str) -> Vec<String> {
    let mut activities = Vec::new();
    for tag in tags(manifest) {
        if tag.closing || tag.name != "activity" {
            continue;
        }
        if !is_true(attr(&tag.attrs, "android:exported")) {
            continue;
        }
        if let Some(name) = activity_name(&tag.attrs) {
            activities.push(name);
        }
    }
    activities.sort();
    activities
}

/// adb command that starts one component on a device.
pub fn command(serial: &str, package: &str, activity: &str) -> String {
    format!("adb -s {serial} shell am start -n {package}/{activity}")
}

/// One-line overview, e.g. `3 component(s), 2 launcher(s)`.
pub fn summary(components: &[Component]) -> String {
    format!(
        "{} component(s), {} launcher(s)",
        components.len(),
        launcher(components).len()
    )
}

/// Whether an intent filter is open above the current activity on the stack.
fn inside_intent_filter(stack: &[String]) -> bool {
    stack
        .iter()
        .rev()
        .take_while(|name| name.as_str() != "activity")
        .any(|name| name == "intent-filter")
}

fn activity_name(attrs: &[(String, String)]) -> Option<String> {
    attr(attrs, "android:name")
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
}

/// Last dotted segment of a category, e.g. `LAUNCHER` for
/// `android.intent.category.LAUNCHER`.
fn last_segment(name: &str) -> Option<&str> {
    let name = name.trim();
    let segment = name.rsplit('.').next().unwrap_or(name).trim();
    (!segment.is_empty()).then_some(segment)
}

fn is_true(value: Option<&str>) -> bool {
    value.map_or(false, |value| value.trim().eq_ignore_ascii_case("true"))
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
    let mut out = Vec::new();
    let mut rest = xml;

    while let Some(offset) = rest.find('<') {
        rest = &rest[offset..];

        if rest.starts_with("<!--") {
            match rest.find("-->") {
                Some(end) => rest = &rest[end + 3..],
                None => break,
            }
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            match rest.find("]]>") {
                Some(end) => rest = &rest[end + 3..],
                None => break,
            }
            continue;
        }
        if rest.starts_with("<?") {
            match rest.find("?>") {
                Some(end) => rest = &rest[end + 2..],
                None => break,
            }
            continue;
        }
        if rest.starts_with("<!") {
            match rest.find('>') {
                Some(end) => rest = &rest[end + 1..],
                None => break,
            }
            continue;
        }

        let Some(end) = tag_end(rest) else { break };
        let raw = &rest[..end];
        rest = &rest[end..];

        let closing = raw.starts_with("</");
        let body = raw
            .strip_prefix('<')
            .and_then(|body| body.strip_suffix('>'))
            .unwrap_or(raw);
        let body = if closing {
            body.strip_prefix('/').unwrap_or(body)
        } else {
            body
        };
        // A trailing slash marks a self-closing tag; trim it before reading
        // the name and attributes.
        let self_closing = body.trim_end().ends_with('/');
        let body = body.trim_end().trim_end_matches('/');
        let split = body.find(char::is_whitespace).unwrap_or(body.len());
        let name = &body[..split];
        if name.is_empty() {
            continue;
        }

        out.push(Tag {
            name: name.to_string(),
            attrs: if closing {
                Vec::new()
            } else {
                attrs(&body[split..])
            },
            closing,
            self_closing,
        });
    }

    out
}

/// Find the closing `>` of a tag, ignoring `>` inside quoted attribute values.
fn tag_end(text: &str) -> Option<usize> {
    let mut quote = None;
    for (offset, ch) in text.char_indices() {
        match quote {
            Some(open) => {
                if ch == open {
                    quote = None;
                }
            }
            None => match ch {
                '"' | '\'' => quote = Some(ch),
                '>' => return Some(offset + 1),
                _ => {}
            },
        }
    }
    None
}

fn attrs(text: &str) -> Vec<(String, String)> {
    let bytes = text.as_bytes();
    let mut result = Vec::new();
    let mut pos = 0;

    while pos < bytes.len() {
        while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        let name_start = pos;
        while pos < bytes.len() && !bytes[pos].is_ascii_whitespace() && bytes[pos] != b'=' {
            pos += 1;
        }
        if name_start == pos {
            break;
        }
        let name = &text[name_start..pos];
        while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        if pos >= bytes.len() || bytes[pos] != b'=' {
            break;
        }
        pos += 1;
        while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        if pos >= bytes.len() {
            break;
        }
        let quote = bytes[pos];
        if quote != b'"' && quote != b'\'' {
            break;
        }
        pos += 1;
        let value_start = pos;
        while pos < bytes.len() && bytes[pos] != quote {
            pos += 1;
        }
        let value = &text[value_start..pos];
        if pos < bytes.len() {
            pos += 1;
        }
        result.push((name.to_string(), unescape(value)));
    }

    result
}

/// Decode the five predefined XML entities in an attribute value.
fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(index) = rest.find('&') {
        out.push_str(&rest[..index]);
        let tail = &rest[index..];
        if let Some(end) = tail.find(';') {
            let decoded = match &tail[1..end] {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ => None,
            };
            if let Some(ch) = decoded {
                out.push(ch);
                rest = &tail[end + 1..];
                continue;
            }
        }
        out.push('&');
        rest = &tail[1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android"
    package="com.example.demo">
    <application android:label="Demo">
        <activity
            android:name=".SettingsActivity"
            android:exported="true">
            <intent-filter>
                <action android:name="android.intent.action.MAIN" />
                <category android:name="android.intent.category.DEFAULT" />
            </intent-filter>
        </activity>
        <activity
            android:name=".MainActivity"
            android:exported="true">
            <intent-filter>
                <action android:name="android.intent.action.MAIN" />
                <category android:name="android.intent.category.LAUNCHER" />
            </intent-filter>
        </activity>
    </application>
</manifest>"#;

    #[test]
    fn parse_returns_one_entry_per_activity_sorted() {
        let components = parse(MANIFEST);
        assert_eq!(components.len(), 2);
        assert_eq!(components[0].activity, ".MainActivity");
        assert_eq!(components[0].categories, vec!["LAUNCHER"]);
        assert_eq!(components[1].activity, ".SettingsActivity");
        assert_eq!(components[1].categories, vec!["DEFAULT"]);
    }

    #[test]
    fn categories_keep_only_the_last_segment() {
        let manifest = r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android">
  <application>
    <activity android:name=".Custom">
      <intent-filter>
        <category android:name="com.example.category.CUSTOM" />
      </intent-filter>
      <category android:name="android.intent.category.IGNORED" />
    </activity>
  </application>
</manifest>"#;
        let components = parse(manifest);
        // The second category sits outside an intent filter, so Android would
        // never see it; only the filter's category is reported.
        assert_eq!(components[0].categories, vec!["CUSTOM"]);
    }

    #[test]
    fn launcher_keeps_only_launcher_components() {
        let components = parse(MANIFEST);
        let launchable = launcher(&components);
        assert_eq!(launchable.len(), 1);
        assert_eq!(launchable[0].activity, ".MainActivity");
    }

    #[test]
    fn exported_lists_only_exported_activities_sorted() {
        let manifest = r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android">
  <application>
    <activity android:name=".Second" android:exported="true" />
    <activity android:name=".Hidden" android:exported="false" />
    <activity android:name=".First" android:exported="true" />
  </application>
</manifest>"#;
        assert_eq!(
            exported(manifest),
            vec![".First".to_string(), ".Second".to_string()]
        );
    }

    #[test]
    fn command_targets_the_serial_and_component() {
        assert_eq!(
            command("emulator-5554", "com.example.demo", ".MainActivity"),
            "adb -s emulator-5554 shell am start -n com.example.demo/.MainActivity"
        );
    }

    #[test]
    fn summary_counts_components_and_launchers() {
        let components = vec![
            Component {
                activity: ".A".to_string(),
                categories: vec!["LAUNCHER".to_string()],
            },
            Component {
                activity: ".B".to_string(),
                categories: vec!["LAUNCHER".to_string()],
            },
            Component {
                activity: ".C".to_string(),
                categories: vec!["DEFAULT".to_string()],
            },
        ];
        assert_eq!(summary(&components), "3 component(s), 2 launcher(s)");
    }

    #[test]
    fn empty_manifest_has_nothing() {
        assert!(parse("").is_empty());
        assert!(parse("  \n\t ").is_empty());
        assert!(launcher(&[]).is_empty());
        assert!(exported("").is_empty());
        assert_eq!(summary(&[]), "0 component(s), 0 launcher(s)");
    }
}
