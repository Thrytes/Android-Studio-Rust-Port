//! TV touchscreen requirement check (RS-756).
//!
//! Android TV devices are usually driven by a remote and have no touchscreen.
//! A `<uses-feature>` declaration that requires
//! `android.hardware.touchscreen` makes the Play Store hide the app from those
//! devices, so a TV fixture that declares it by accident - often by omitting
//! `android:required="false"` - is worth flagging during manifest review.
//!
//! Self-contained on purpose: std only, no crate references and no external
//! crates, so this module compiles and verifies on its own as a crate root.

/// Hardware feature that TV apps should leave optional.
const TOUCHSCREEN: &str = "android.hardware.touchscreen";

/// Prefixes dropped from feature names in the one-line summary.
const FEATURE_PREFIXES: [&str; 2] = ["android.hardware.", "android.software."];

/// One start tag found by the forgiving scan.
struct Tag {
    name: String,
    attrs: Vec<(String, String)>,
}

impl Tag {
    /// Value of the attribute called `name`, if it was written.
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

/// Whether the declaration is required.
///
/// A missing `android:required` counts as `true`, matching Android. That is
/// what makes a bare
/// `<uses-feature android:name="android.hardware.touchscreen" />` a
/// requirement; only an explicit `android:required="false"` opts out.
fn is_required(tag: &Tag) -> bool {
    tag.attr("android:required")
        .map_or(true, |value| value.trim() != "false")
}

/// `android:name` values of required `<uses-feature>` declarations, sorted.
///
/// Tags without a name (for example a `glEsVersion`-only declaration) are
/// skipped.
pub fn uses_features(manifest: &str) -> Vec<String> {
    let mut names: Vec<String> = tags(manifest)
        .iter()
        .filter(|tag| tag.name == "uses-feature" && is_required(tag))
        .filter_map(|tag| tag.attr("android:name"))
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect();
    names.sort();
    names
}

/// Whether the required feature list includes touchscreen hardware.
pub fn touchscreen_required(features: &[String]) -> bool {
    features.iter().any(|feature| feature == TOUCHSCREEN)
}

/// Whether a feature should be declared with `android:required="true"`.
///
/// Touchscreen is the exception: requiring it filters a TV app off Leanback
/// devices. Leanback itself and other features stay required so the listing
/// targets the devices the app actually supports.
pub fn should_declare_required(name: &str) -> bool {
    name != TOUCHSCREEN
}

/// Warning for a TV fixture that requires touchscreen, or `None` when clean.
pub fn flag(features: &[String]) -> Option<String> {
    if touchscreen_required(features) {
        Some(format!(
            "{} is required - TV apps should set required=false",
            TOUCHSCREEN
        ))
    } else {
        None
    }
}

/// One-line inventory of required features, e.g.
/// `2 required feature(s): leanback, touchscreen`.
pub fn summary(features: &[String]) -> String {
    if features.is_empty() {
        // No trailing colon when there is nothing to list.
        return "0 required feature(s)".to_string();
    }
    let mut names: Vec<&str> = features
        .iter()
        .map(|feature| short_name(feature))
        .collect();
    names.sort();
    format!(
        "{} required feature(s): {}",
        features.len(),
        names.join(", ")
    )
}

/// Feature name without its `android.hardware.` / `android.software.` prefix.
fn short_name(name: &str) -> &str {
    FEATURE_PREFIXES
        .iter()
        .find_map(|prefix| name.strip_prefix(*prefix))
        .unwrap_or(name)
}

// --- forgiving XML scan -------------------------------------------------

/// Start tags in document order. Comments, CDATA, declarations, processing
/// instructions and closing tags are skipped.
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
        if rest.starts_with("<!") || rest.starts_with("</") {
            match rest.find('>') {
                Some(end) => rest = &rest[end + 1..],
                None => break,
            }
            continue;
        }

        let Some(end) = tag_end(rest) else { break };
        let raw = &rest[..end];
        rest = &rest[end..];

        let body = raw
            .strip_prefix('<')
            .and_then(|body| body.strip_suffix('>'))
            .unwrap_or(raw)
            .trim_end();
        // A trailing slash marks a self-closing tag; it is not part of the
        // name or the attribute list.
        let body = body.strip_suffix('/').unwrap_or(body).trim_end();
        let split = body.find(char::is_whitespace).unwrap_or(body.len());
        let name = &body[..split];
        if name.is_empty() {
            continue;
        }
        out.push(Tag {
            name: name.to_string(),
            attrs: attrs(&body[split..]),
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

/// Attribute name/value pairs of a start tag body.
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
        result.push((name.to_string(), text[value_start..pos].to_string()));
        if pos < bytes.len() {
            pos += 1;
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn features(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    const TV_MANIFEST: &str = r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android">
    <!-- TV apps must not require touchscreen. -->
    <uses-feature android:name="android.software.leanback" android:required="true" />
    <uses-feature android:name="android.hardware.touchscreen" />
    <uses-feature android:name="android.hardware.gamepad" android:required="false" />
</manifest>"#;

    #[test]
    fn touchscreen_required_from_manifest() {
        // Missing android:required counts as true, so the bare touchscreen
        // declaration is still a requirement.
        assert_eq!(
            uses_features(TV_MANIFEST),
            features(&["android.hardware.touchscreen", "android.software.leanback"])
        );
    }

    #[test]
    fn explicit_required_false_is_skipped() {
        let manifest = r#"<manifest>
            <uses-feature android:name="android.hardware.touchscreen" android:required="false" />
            <uses-feature android:name="android.software.leanback" android:required="false" />
        </manifest>"#;
        assert!(uses_features(manifest).is_empty());
    }

    #[test]
    fn other_features_are_listed_and_sorted() {
        let manifest = r#"<manifest>
            <uses-feature android:required="true" android:name="android.hardware.gamepad" />
            <uses-feature android:name="android.software.leanback" />
        </manifest>"#;
        assert_eq!(
            uses_features(manifest),
            features(&["android.hardware.gamepad", "android.software.leanback"])
        );
    }

    #[test]
    fn touchscreen_required_detects_only_touchscreen() {
        assert!(touchscreen_required(&features(&[
            "android.hardware.touchscreen"
        ])));
        assert!(touchscreen_required(&features(&[
            "android.software.leanback",
            "android.hardware.touchscreen"
        ])));
        assert!(!touchscreen_required(&features(&[
            "android.software.leanback"
        ])));
        assert!(!touchscreen_required(&[]));
    }

    #[test]
    fn touchscreen_should_not_be_required_but_leanback_should() {
        assert!(!should_declare_required("android.hardware.touchscreen"));
        assert!(should_declare_required("android.software.leanback"));
        assert!(should_declare_required("android.hardware.gamepad"));
    }

    #[test]
    fn flag_reports_required_touchscreen_only() {
        assert_eq!(
            flag(&features(&["android.hardware.touchscreen"])).as_deref(),
            Some("android.hardware.touchscreen is required - TV apps should set required=false")
        );
        assert_eq!(flag(&features(&["android.software.leanback"])), None);
        assert_eq!(flag(&[]), None);
    }

    #[test]
    fn summary_lists_short_names() {
        let required = features(&[
            "android.hardware.touchscreen",
            "android.software.leanback",
            "android.hardware.gamepad",
        ]);
        assert_eq!(
            summary(&required),
            "3 required feature(s): gamepad, leanback, touchscreen"
        );
        assert_eq!(summary(&[]), "0 required feature(s)");
    }

    #[test]
    fn empty_manifest_has_no_required_features() {
        assert!(uses_features("").is_empty());
        assert!(uses_features("<manifest />").is_empty());
    }
}
