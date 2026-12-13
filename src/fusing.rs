//! Feature fusing inspection for dynamic feature delivery.
//!
//! A `<dist:module>` block in the manifest may override whether a feature is
//! fused into the base APK via `dist:fusing dist:include="true|false"`. When the
//! attribute is absent the base module's fusing flag applies, so the effective
//! value can only be computed with that base flag at hand. This module parses
//! the manifest text, resolves the effective values and renders the status back
//! as text or as an XML block.

/// Parse one boolean attribute such as `dist:include="true"`.
///
/// Returns the attribute name and its value. Anything that is not a quoted
/// `true`/`false` pair is rejected: the callers only care about fusing flags,
/// and a non-boolean attribute (for example `android:name`) must not silently
/// become `false`.
pub fn parse_attribute(text: &str) -> Option<(String, bool)> {
    let (name, value) = text.trim().split_once('=')?;
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    let value = value.trim().trim_matches(|ch| ch == '"' || ch == '\'');
    let flag = match value {
        "true" => true,
        "false" => false,
        _ => return None,
    };
    Some((name.to_string(), flag))
}

/// Per `<dist:module android:name="featureX">` block, its `dist:include` value.
///
/// `None` means the block has no explicit fusing override. Entries are sorted by
/// feature name so listings stay stable regardless of declaration order. Blocks
/// without an `android:name` cannot be attributed and are skipped.
pub fn parse(manifest: &str) -> Vec<(String, Option<bool>)> {
    let mut entries = Vec::new();
    let mut rest = manifest;

    while let Some(start) = rest.find("<dist:module") {
        let after = &rest[start..];
        let Some(open_end) = after.find('>') else {
            break;
        };
        let tag = &after[..=open_end];
        // A self-closing module tag is its own block; otherwise the block runs
        // to the matching close tag (or the end of input when unterminated).
        let self_closing = tag[..tag.len() - 1].trim_end().ends_with('/');
        let block = if self_closing {
            tag
        } else {
            match after[open_end + 1..].find("</dist:module>") {
                Some(close) => &after[..open_end + 1 + close + "</dist:module>".len()],
                None => after,
            }
        };

        if let Some(name) = attribute_value(tag, "android:name") {
            let include = attribute_value(block, "dist:include").and_then(|value| match value {
                "true" => Some(true),
                "false" => Some(false),
                // Unknown values behave like an absent override instead of
                // guessing a boolean.
                _ => None,
            });
            entries.push((name.to_string(), include));
        }

        rest = &after[open_end + 1..];
    }

    entries.sort_by(|a, b| a.0.cmp(&b.0));
    entries
}

/// Resolve each feature's fusing flag: explicit value wins, else the base flag.
pub fn effective(entries: &[(String, Option<bool>)], base_fusing: bool) -> Vec<(String, bool)> {
    entries
        .iter()
        .map(|(name, value)| (name.clone(), value.unwrap_or(base_fusing)))
        .collect()
}

/// Render one indented `<dist:module>` block for a feature.
pub fn to_xml(name: &str, fusing: bool) -> String {
    format!(
        "<dist:module android:name=\"{}\">\n  <dist:fusing dist:include=\"{}\"/>\n</dist:module>",
        name, fusing
    )
}

/// Human-readable delivery status for one feature.
pub fn conditions_met(fusing: bool, on_demand: bool) -> &'static str {
    if fusing && !on_demand {
        "fused into the base APK"
    } else if on_demand {
        "delivered on demand"
    } else {
        "delivered as a dynamic feature"
    }
}

/// One-line fusing inventory, e.g. `2 feature(s): 1 fused, 1 not fused`.
///
/// Only an explicit `true` counts as fused; an absent override is reported as
/// not fused here because this summary does not know the base flag.
pub fn summary(entries: &[(String, Option<bool>)]) -> String {
    let fused = entries
        .iter()
        .filter(|entry| entry.1 == Some(true))
        .count();
    format!(
        "{} feature(s): {} fused, {} not fused",
        entries.len(),
        fused,
        entries.len() - fused
    )
}

/// Value of `name="..."` inside `text`, if present.
fn attribute_value<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = text;
    while let Some(index) = rest.find(name) {
        let after = &rest[index + name.len()..];
        if let Some(tail) = after.trim_start().strip_prefix('=') {
            let tail = tail.trim_start();
            if let Some(inner) = tail.strip_prefix('"').or_else(|| tail.strip_prefix('\'')) {
                let quote = &tail[..1];
                if let Some(end) = inner.find(quote) {
                    return Some(&inner[..end]);
                }
            }
        }
        // Keep scanning: the name may appear again as a real attribute.
        rest = after;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = r#"<manifest xmlns:dist="http://schemas.android.com/apk/distribution">
  <dist:module android:name="featureB">
    <dist:fusing dist:include="false"/>
  </dist:module>
  <dist:module android:name="featureA">
    <dist:fusing dist:include="true"/>
  </dist:module>
</manifest>"#;

    #[test]
    fn parse_attribute_reads_boolean() {
        assert_eq!(
            parse_attribute("dist:include=\"true\""),
            Some(("dist:include".to_string(), true))
        );
        assert_eq!(
            parse_attribute(" dist:fusing = 'false' "),
            Some(("dist:fusing".to_string(), false))
        );
        assert_eq!(parse_attribute("android:name=\"featureX\""), None);
        assert_eq!(parse_attribute("dist:include"), None);
    }

    #[test]
    fn parse_two_modules_sorted() {
        assert_eq!(
            parse(MANIFEST),
            vec![
                ("featureA".to_string(), Some(true)),
                ("featureB".to_string(), Some(false)),
            ]
        );
    }

    #[test]
    fn parse_explicit_true_and_none() {
        let manifest = r#"<dist:module android:name="featureA">
  <dist:fusing dist:include="true"/>
</dist:module>
<dist:module android:name="featureB"/> "#;
        assert_eq!(
            parse(manifest),
            vec![
                ("featureA".to_string(), Some(true)),
                ("featureB".to_string(), None),
            ]
        );
    }

    #[test]
    fn effective_with_base_true() {
        let entries = vec![
            ("a".to_string(), Some(false)),
            ("b".to_string(), None),
            ("c".to_string(), Some(true)),
        ];
        assert_eq!(
            effective(&entries, true),
            vec![
                ("a".to_string(), false),
                ("b".to_string(), true),
                ("c".to_string(), true),
            ]
        );
    }

    #[test]
    fn effective_with_base_false() {
        let entries = vec![
            ("a".to_string(), Some(true)),
            ("b".to_string(), None),
            ("c".to_string(), Some(false)),
        ];
        assert_eq!(
            effective(&entries, false),
            vec![
                ("a".to_string(), true),
                ("b".to_string(), false),
                ("c".to_string(), false),
            ]
        );
    }

    #[test]
    fn to_xml_renders_block() {
        assert_eq!(
            to_xml("featureA", true),
            "<dist:module android:name=\"featureA\">\n  <dist:fusing dist:include=\"true\"/>\n</dist:module>"
        );
        // The rendered block must parse back to the same entry.
        assert_eq!(
            parse(&to_xml("featureA", false)),
            vec![("featureA".to_string(), Some(false))]
        );
    }

    #[test]
    fn conditions_each_combination() {
        assert_eq!(conditions_met(true, false), "fused into the base APK");
        assert_eq!(conditions_met(true, true), "delivered on demand");
        assert_eq!(conditions_met(false, true), "delivered on demand");
        assert_eq!(
            conditions_met(false, false),
            "delivered as a dynamic feature"
        );
    }

    #[test]
    fn summary_counts_fused() {
        let entries = vec![
            ("a".to_string(), Some(true)),
            ("b".to_string(), Some(false)),
        ];
        assert_eq!(summary(&entries), "2 feature(s): 1 fused, 1 not fused");
        let entries = vec![
            ("a".to_string(), Some(true)),
            ("b".to_string(), Some(true)),
            ("c".to_string(), None),
        ];
        assert_eq!(summary(&entries), "3 feature(s): 2 fused, 1 not fused");
    }

    #[test]
    fn empty_input_is_empty() {
        let entries = parse("");
        assert!(entries.is_empty());
        assert!(effective(&entries, true).is_empty());
        assert_eq!(summary(&entries), "0 feature(s): 0 fused, 0 not fused");
    }
}
