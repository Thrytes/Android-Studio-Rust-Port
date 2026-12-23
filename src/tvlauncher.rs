//! TV launcher discovery for apps with separate phone and TV front doors
//! (RS-745).
//!
//! An Android TV app commonly ships two launcher activities: a phone entry
//! with the `LAUNCHER` category and a Leanback entry with
//! `LEANBACK_LAUNCHER`. Reading them out of the manifest makes it possible to
//! tell whether the TV door exists at all and to start that exact component
//! instead of whichever launcher the device happens to resolve first.
//!
//! The scan is forgiving like the editor's other manifest readers: comments,
//! declarations and half-written tags are skipped, attributes may arrive in
//! any order, and a truncated document still reports the front doors seen so
//! far. Everything is std only and free of crate references, so the file
//! compiles and tests on its own as a crate root.

/// Category segment that marks a normal phone launcher.
const LAUNCHER: &str = "LAUNCHER";

/// Category segment that marks a Leanback (TV) launcher.
const LEANBACK_LAUNCHER: &str = "LEANBACK_LAUNCHER";

/// One launcher entry point declared by an `<activity>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrontDoor {
    /// Last segment of the activity name, e.g. `MainActivity`.
    pub name: String,
    /// `android:name` of the activity exactly as written in the manifest.
    pub activity: String,
    /// True when the activity declares a `LEANBACK_LAUNCHER` category.
    pub tv: bool,
}

/// One entry per activity that declares `LAUNCHER` or `LEANBACK_LAUNCHER`,
/// sorted by activity name.
///
/// Categories are only collected while an `<intent-filter>` is open inside
/// the activity, matching how Android decides what an activity can handle. An
/// activity with both a phone and a TV filter still produces one entry; the
/// TV flag wins because the same component is reachable from both doors.
pub fn parse(manifest: &str) -> Vec<FrontDoor> {
    let mut front_doors = Vec::new();
    let mut stack: Vec<String> = Vec::new();
    let mut current: Option<PendingFrontDoor> = None;

    for tag in tags(manifest) {
        if tag.closing {
            // Forgiving close: pop through the matching element and finish the
            // activity if it was among the popped elements.
            let Some(position) = stack.iter().rposition(|name| *name == tag.name) else {
                continue;
            };
            let popped = stack.split_off(position);
            if popped.iter().any(|name| name == "activity") {
                if let Some(pending) = current.take() {
                    pending.finish(&mut front_doors);
                }
            }
            continue;
        }

        match tag.name.as_str() {
            "activity" => {
                // Malformed nesting: do not lose the previous activity.
                if let Some(pending) = current.take() {
                    pending.finish(&mut front_doors);
                }
                current = activity_name(&tag.attrs).map(|activity| PendingFrontDoor {
                    activity,
                    launcher: false,
                    tv: false,
                });
                if tag.self_closing {
                    // A self-closing activity cannot contain an intent
                    // filter, so it is never a front door.
                    current = None;
                }
            }
            "category" if current.is_some() && inside_intent_filter(&stack) => {
                if let Some(category) = attr(&tag.attrs, "android:name").and_then(last_segment) {
                    if let Some(pending) = current.as_mut() {
                        match category {
                            LAUNCHER => pending.launcher = true,
                            LEANBACK_LAUNCHER => {
                                pending.launcher = true;
                                pending.tv = true;
                            }
                            _ => {}
                        }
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
    if let Some(pending) = current.take() {
        pending.finish(&mut front_doors);
    }

    front_doors.sort_by(|a, b| a.activity.cmp(&b.activity));
    front_doors
}

/// TV front doors, in the order they appear in `front_doors`.
pub fn leanback(front_doors: &[FrontDoor]) -> Vec<&FrontDoor> {
    front_doors.iter().filter(|door| door.tv).collect()
}

/// adb command that starts one component directly on a device.
pub fn command(serial: &str, package: &str, activity: &str) -> String {
    format!("adb -s {serial} shell am start -n {package}/{activity}")
}

/// Whether the manifest has no Leanback launcher at all.
pub fn missing_tv(manifest: &str) -> bool {
    !parse(manifest).iter().any(|door| door.tv)
}

/// One-line overview, e.g. `2 front door(s): 1 TV, 1 phone`.
pub fn summary(front_doors: &[FrontDoor]) -> String {
    let tv = front_doors.iter().filter(|door| door.tv).count();
    let phone = front_doors.len() - tv;
    format!(
        "{} front door(s): {} TV, {} phone",
        front_doors.len(),
        tv,
        phone
    )
}

/// An activity being collected until its `</activity>`.
struct PendingFrontDoor {
    activity: String,
    launcher: bool,
    tv: bool,
}

impl PendingFrontDoor {
    /// Keep the activity only when one of its filters is a launcher door.
    fn finish(self, out: &mut Vec<FrontDoor>) {
        if !self.launcher {
            return;
        }
        // A trailing dot or an empty activity name would leave no last
        // segment; fall back to the full name so the entry stays usable.
        let name = last_segment(&self.activity)
            .unwrap_or(&self.activity)
            .to_string();
        out.push(FrontDoor {
            name,
            activity: self.activity,
            tv: self.tv,
        });
    }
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

/// Last dotted segment, e.g. `LAUNCHER` for
/// `android.intent.category.LAUNCHER`.
fn last_segment(name: &str) -> Option<&str> {
    let name = name.trim();
    let segment = name.rsplit('.').next().unwrap_or(name).trim();
    (!segment.is_empty()).then_some(segment)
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

    const BOTH: &str = r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android"
    package="com.example.demo">
    <application android:label="Demo">
        <activity
            android:name=".PhoneActivity"
            android:exported="true">
            <intent-filter>
                <action android:name="android.intent.action.MAIN" />
                <category android:name="android.intent.category.LAUNCHER" />
            </intent-filter>
        </activity>
        <activity
            android:name=".TvActivity"
            android:exported="true">
            <intent-filter>
                <action android:name="android.intent.action.MAIN" />
                <category android:name="android.intent.category.LEANBACK_LAUNCHER" />
            </intent-filter>
        </activity>
    </application>
</manifest>"#;

    const PHONE_ONLY: &str = r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android">
  <application>
    <activity android:name=".MainActivity">
      <intent-filter>
        <action android:name="android.intent.action.MAIN" />
        <category android:name="android.intent.category.LAUNCHER" />
      </intent-filter>
    </activity>
  </application>
</manifest>"#;

    const TV_ONLY: &str = r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android">
  <application>
    <activity android:name=".LeanbackActivity">
      <intent-filter>
        <action android:name="android.intent.action.MAIN" />
        <category android:name="android.intent.category.LEANBACK_LAUNCHER" />
      </intent-filter>
    </activity>
  </application>
</manifest>"#;

    #[test]
    fn parses_phone_and_tv_front_doors() {
        let doors = parse(BOTH);
        assert_eq!(doors.len(), 2);

        assert_eq!(doors[0].activity, ".PhoneActivity");
        assert_eq!(doors[0].name, "PhoneActivity");
        assert!(!doors[0].tv);

        assert_eq!(doors[1].activity, ".TvActivity");
        assert_eq!(doors[1].name, "TvActivity");
        assert!(doors[1].tv);
    }

    #[test]
    fn parses_only_phone() {
        let doors = parse(PHONE_ONLY);
        assert_eq!(doors.len(), 1);
        assert_eq!(doors[0].name, "MainActivity");
        assert!(!doors[0].tv);
    }

    #[test]
    fn parses_only_tv() {
        let doors = parse(TV_ONLY);
        assert_eq!(doors.len(), 1);
        assert_eq!(doors[0].name, "LeanbackActivity");
        assert!(doors[0].tv);
    }

    #[test]
    fn one_activity_with_both_filters_is_one_tv_door() {
        let manifest = r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android">
  <application>
    <activity android:name=".SharedActivity">
      <intent-filter>
        <category android:name="android.intent.category.LAUNCHER" />
      </intent-filter>
      <intent-filter>
        <category android:name="android.intent.category.LEANBACK_LAUNCHER" />
      </intent-filter>
    </activity>
  </application>
</manifest>"#;
        let doors = parse(manifest);
        assert_eq!(doors.len(), 1);
        assert!(doors[0].tv);
    }

    #[test]
    fn leanback_keeps_only_tv_doors() {
        let doors = parse(BOTH);
        let tv = leanback(&doors);
        assert_eq!(tv.len(), 1);
        assert_eq!(tv[0].activity, ".TvActivity");
        assert!(leanback(&[]).is_empty());
    }

    #[test]
    fn command_targets_the_serial_and_component() {
        assert_eq!(
            command("emulator-5554", "com.example.demo", ".TvActivity"),
            "adb -s emulator-5554 shell am start -n com.example.demo/.TvActivity"
        );
    }

    #[test]
    fn missing_tv_matches_the_declared_doors() {
        assert!(missing_tv(PHONE_ONLY));
        assert!(missing_tv(""));
        assert!(!missing_tv(TV_ONLY));
        assert!(!missing_tv(BOTH));
    }

    #[test]
    fn summary_counts_tv_and_phone_doors() {
        assert_eq!(summary(&parse(BOTH)), "2 front door(s): 1 TV, 1 phone");
        assert_eq!(
            summary(&parse(PHONE_ONLY)),
            "1 front door(s): 0 TV, 1 phone"
        );
        assert_eq!(summary(&parse(TV_ONLY)), "1 front door(s): 1 TV, 0 phone");
        assert_eq!(summary(&[]), "0 front door(s): 0 TV, 0 phone");
    }

    #[test]
    fn empty_manifest_has_nothing() {
        assert!(parse("").is_empty());
        assert!(parse("  \n\t ").is_empty());
        assert!(
            parse("<manifest xmlns:android=\"http://schemas.android.com/apk/res/android\" />")
                .is_empty()
        );
        assert!(leanback(&parse("")).is_empty());
        assert!(missing_tv(""));
    }

    #[test]
    fn commented_out_doors_are_ignored() {
        let manifest = r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android">
  <!--
  <activity android:name=".OldTv">
    <intent-filter>
      <category android:name="android.intent.category.LEANBACK_LAUNCHER" />
    </intent-filter>
  </activity>
  -->
  <application>
    <activity android:name=".NewTv">
      <intent-filter>
        <category android:name="android.intent.category.LEANBACK_LAUNCHER" />
      </intent-filter>
    </activity>
  </application>
</manifest>"#;
        let doors = parse(manifest);
        assert_eq!(doors.len(), 1);
        assert_eq!(doors[0].activity, ".NewTv");
        assert!(doors[0].tv);
    }
}
