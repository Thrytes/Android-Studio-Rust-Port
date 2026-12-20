//! Final SDK declarations from a packaged Android manifest.
//!
//! After manifest merging the `<uses-sdk>` values are what the app actually
//! ships with, so the IDE reads them instead of guessing from Gradle. The
//! scanner is intentionally small and tolerant: a half-typed manifest still
//! yields whatever declarations are readable.

/// SDK levels declared by the manifest.
///
/// `None` means the attribute was absent or held a codename such as `S`; it
/// does not mean API level zero. [`effective_target`] defines the fallback.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SdkInfo {
    pub min: Option<u32>,
    pub target: Option<u32>,
    pub compile: Option<u32>,
}

/// Read SDK declarations from XML attributes.
///
/// Names may carry a namespace prefix (`android:minSdkVersion`) or not
/// (`minSdkVersion`). Values that are codenames or otherwise not a `u32` are
/// ignored rather than treated as an unknown level.
pub fn from_attributes(attributes: &[(String, String)]) -> SdkInfo {
    let mut info = SdkInfo::default();
    for (name, value) in attributes {
        let name = name.trim();
        // The prefix is a namespace alias, not part of the attribute's meaning;
        // manifests may bind it to anything while keeping the local name.
        let local = name.rsplit_once(':').map_or(name, |(_, local)| local);
        let Some(level) = sdk_level(value) else {
            continue;
        };
        match local {
            "minSdkVersion" | "minSdk" => info.min = Some(level),
            "targetSdkVersion" | "targetSdk" => info.target = Some(level),
            "compileSdkVersion" | "compileSdk" => info.compile = Some(level),
            _ => {}
        }
    }
    info
}

/// Find the `<uses-sdk>` declarations in manifest text.
///
/// Attribute order and quote style do not matter, comments and declarations
/// are skipped, and `minSdk`/`targetSdk` short forms are accepted. Malformed
/// XML is scanned as far as possible instead of being rejected wholesale.
pub fn parse_xml(text: &str) -> SdkInfo {
    let mut attributes = Vec::new();
    let mut rest = text;

    while let Some(offset) = rest.find('<') {
        rest = &rest[offset..];

        // Comments, CDATA and declarations can contain tag-like text, so they
        // must be consumed as a whole before looking for the next element.
        if rest.starts_with("<!--") {
            let Some(end) = rest.find("-->") else { break };
            rest = &rest[end + 3..];
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            let Some(end) = rest.find("]]>") else { break };
            rest = &rest[end + 3..];
            continue;
        }
        if rest.starts_with("<?") {
            let Some(end) = rest.find("?>") else { break };
            rest = &rest[end + 2..];
            continue;
        }
        if rest.starts_with("</") || rest.starts_with("<!") {
            let Some(end) = find_tag_end(rest) else { break };
            rest = &rest[end..];
            continue;
        }

        let Some(end) = find_tag_end(rest) else { break };
        let raw = &rest[..end];
        rest = &rest[end..];

        let Some(body) = raw
            .strip_prefix('<')
            .and_then(|body| body.strip_suffix('>'))
        else {
            continue;
        };
        // `<uses-sdk />`: the slash is neither part of the name nor an
        // attribute, so remove it before scanning the body.
        let body = body.trim_end();
        let body = body.strip_suffix('/').unwrap_or(body);
        if tag_name(body) == "uses-sdk" {
            collect_attributes(body, &mut attributes);
        }
    }

    from_attributes(&attributes)
}

/// The target API level, falling back to the values that imply one.
pub fn effective_target(info: &SdkInfo) -> u32 {
    info.target.or(info.min).or(info.compile).unwrap_or(0)
}

/// Whether an app declaring this minimum can run on `api`.
///
/// A missing minimum places no restriction on the device.
pub fn supports(info: &SdkInfo, api: u32) -> bool {
    info.min.map_or(true, |min| api >= min)
}

/// What the packaged manifest declares, with consistency warnings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub info: SdkInfo,
    /// `effective_target`, i.e. the level the app is built against.
    pub effective_target: u32,
    /// `min > target`: the app claims to need a newer device than it targets.
    pub min_above_target: bool,
    /// `target > compile`: usually a merge mistake, since the compile SDK
    /// must know every targeted API.
    pub target_above_compile: bool,
    pub summary: String,
}

/// Build the report for one manifest's declarations.
pub fn report(info: &SdkInfo) -> Report {
    Report {
        effective_target: effective_target(info),
        min_above_target: matches!((info.min, info.target), (Some(min), Some(target)) if min > target),
        target_above_compile: matches!((info.target, info.compile), (Some(target), Some(compile)) if target > compile),
        summary: summary(info),
        info: *info,
    }
}

/// Compact one-line description, with `?` for undeclared levels.
pub fn summary(info: &SdkInfo) -> String {
    format!(
        "min {}, target {}, compile {}",
        level_text(info.min),
        level_text(info.target),
        level_text(info.compile)
    )
}

/// Human-readable minimum-SDK change between two manifest versions.
///
/// The delta is omitted when either side is unknown, because a codename does
/// not provide a number to subtract.
pub fn compare_min(old: &SdkInfo, new: &SdkInfo) -> String {
    match (old.min, new.min) {
        (Some(from), Some(to)) => {
            let delta = i64::from(to) - i64::from(from);
            if delta == 0 {
                format!("min SDK {from} -> {to} (0)")
            } else {
                format!("min SDK {from} -> {to} ({delta:+})")
            }
        }
        (Some(from), None) => format!("min SDK {from} -> ?"),
        (None, Some(to)) => format!("min SDK ? -> {to}"),
        (None, None) => "min SDK ? -> ?".to_string(),
    }
}

/// A declared level, or `None` for a codename/non-numeric value.
fn sdk_level(value: &str) -> Option<u32> {
    value.trim().parse::<u32>().ok()
}

/// Render one optional level for [`summary`].
fn level_text(level: Option<u32>) -> String {
    level.map_or_else(|| "?".to_string(), |level| level.to_string())
}

/// Element name at the start of a tag body.
fn tag_name(body: &str) -> &str {
    let body = body.trim_start();
    let end = body
        .find(|c: char| c.is_whitespace() || c == '/')
        .unwrap_or(body.len());
    &body[..end]
}

/// Append every attribute of a start-tag body to `out`.
fn collect_attributes(tag: &str, out: &mut Vec<(String, String)>) {
    let mut rest = tag.trim_start();
    // Skip the element name; it is not an attribute.
    let name_end = rest
        .find(|c: char| c.is_whitespace() || c == '/')
        .unwrap_or(rest.len());
    rest = &rest[name_end..];

    loop {
        rest = rest.trim_start();
        if rest.is_empty() || rest.starts_with('/') {
            break;
        }

        let name_end = rest
            .find(|c: char| c.is_whitespace() || c == '=' || c == '/')
            .unwrap_or(rest.len());
        if name_end == 0 {
            // A stray `=` has no attribute name; consume it so malformed input
            // cannot spin the loop forever.
            rest = &rest[1..];
            continue;
        }
        let name = &rest[..name_end];
        rest = rest[name_end..].trim_start();

        let Some(after_eq) = rest.strip_prefix('=') else {
            // Boolean attribute: there is no value to record.
            continue;
        };
        rest = after_eq.trim_start();

        let value;
        match rest.chars().next() {
            Some(quote @ ('"' | '\'')) => {
                let after_quote = &rest[quote.len_utf8()..];
                let Some(end) = after_quote.find(quote) else {
                    return;
                };
                value = &after_quote[..end];
                rest = &after_quote[end + quote.len_utf8()..];
            }
            Some(_) => {
                let end = rest
                    .find(|c: char| c.is_whitespace() || c == '/')
                    .unwrap_or(rest.len());
                if end == 0 {
                    rest = &rest[1..];
                    continue;
                }
                value = &rest[..end];
                rest = &rest[end..];
            }
            None => return,
        }

        out.push((name.to_string(), value.to_string()));
    }
}

/// Find the closing `>` of a tag, ignoring `>` inside quoted attributes.
fn find_tag_end(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut quote = None;

    for (index, &byte) in bytes.iter().enumerate().skip(1) {
        match quote {
            Some(q) if byte == q => quote = None,
            Some(_) => {}
            None => match byte {
                b'\'' | b'"' => quote = Some(byte),
                b'>' => return Some(index + 1),
                _ => {}
            },
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attrs(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect()
    }

    #[test]
    fn reads_prefixed_and_unprefixed_attributes() {
        let info = from_attributes(&attrs(&[
            ("android:minSdkVersion", "24"),
            ("targetSdkVersion", "34"),
            ("android:compileSdkVersion", "35"),
        ]));

        assert_eq!(
            info,
            SdkInfo {
                min: Some(24),
                target: Some(34),
                compile: Some(35),
            }
        );
    }

    #[test]
    fn codenames_and_out_of_range_values_are_ignored() {
        let info = from_attributes(&attrs(&[
            ("android:minSdkVersion", "S"),
            ("android:targetSdkVersion", "Tiramisu"),
            ("android:compileSdkVersion", "4294967296"),
        ]));

        assert_eq!(info, SdkInfo::default());
    }

    #[test]
    fn parses_uses_sdk_from_manifest() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<manifest xmlns:android="http://schemas.android.com/apk/res/android">
    <!-- <uses-sdk android:minSdkVersion="1" /> -->
    <uses-sdk
        android:targetSdkVersion="34"
        android:minSdkVersion='24' />
</manifest>"#;

        assert_eq!(
            parse_xml(xml),
            SdkInfo {
                min: Some(24),
                target: Some(34),
                compile: None,
            }
        );
    }

    #[test]
    fn accepts_short_sdk_attribute_names() {
        let info = parse_xml(r#"<uses-sdk minSdk="21" targetSdk="33" />"#);

        assert_eq!(
            info,
            SdkInfo {
                min: Some(21),
                target: Some(33),
                compile: None,
            }
        );
    }

    #[test]
    fn effective_target_falls_back_in_order() {
        let full = SdkInfo {
            min: Some(21),
            target: Some(33),
            compile: Some(35),
        };
        assert_eq!(effective_target(&full), 33);

        let no_target = SdkInfo {
            target: None,
            ..full
        };
        assert_eq!(effective_target(&no_target), 21);

        let compile_only = SdkInfo {
            min: None,
            target: None,
            ..full
        };
        assert_eq!(effective_target(&compile_only), 35);

        assert_eq!(effective_target(&SdkInfo::default()), 0);
    }

    #[test]
    fn supports_checks_the_minimum() {
        let info = SdkInfo {
            min: Some(24),
            ..SdkInfo::default()
        };

        assert!(supports(&info, 24));
        assert!(supports(&info, 34));
        assert!(!supports(&info, 23));
        // No declared minimum means every API level is supported.
        assert!(supports(&SdkInfo::default(), 1));
    }

    #[test]
    fn summary_shows_all_levels() {
        let info = SdkInfo {
            min: Some(24),
            target: Some(34),
            compile: Some(34),
        };

        assert_eq!(summary(&info), "min 24, target 34, compile 34");
    }

    #[test]
    fn summary_marks_missing_levels() {
        let info = SdkInfo {
            min: Some(24),
            ..SdkInfo::default()
        };

        assert_eq!(summary(&info), "min 24, target ?, compile ?");
    }

    #[test]
    fn compare_min_reports_a_raise() {
        let old = SdkInfo {
            min: Some(24),
            ..SdkInfo::default()
        };
        let new = SdkInfo {
            min: Some(26),
            ..SdkInfo::default()
        };

        assert_eq!(compare_min(&old, &new), "min SDK 24 -> 26 (+2)");
    }

    #[test]
    fn compare_min_reports_no_change() {
        let info = SdkInfo {
            min: Some(24),
            ..SdkInfo::default()
        };

        assert_eq!(compare_min(&info, &info), "min SDK 24 -> 24 (0)");
    }

    #[test]
    fn compare_min_handles_an_unknown_old_level() {
        let old = SdkInfo::default();
        let new = SdkInfo {
            min: Some(26),
            ..SdkInfo::default()
        };

        assert_eq!(compare_min(&old, &new), "min SDK ? -> 26");
    }

    #[test]
    fn report_flags_inconsistent_levels() {
        let info = SdkInfo {
            min: Some(26),
            target: Some(24),
            compile: Some(23),
        };
        let report = report(&info);
        assert!(report.min_above_target);
        assert!(report.target_above_compile);
        assert_eq!(report.effective_target, 24);
        assert_eq!(report.summary, "min 26, target 24, compile 23");
    }

    #[test]
    fn report_accepts_a_consistent_manifest_and_falls_back() {
        let info = SdkInfo {
            min: Some(21),
            target: Some(34),
            compile: Some(34),
        };
        let consistent = report(&info);
        assert!(!consistent.min_above_target);
        assert!(!consistent.target_above_compile);
        assert_eq!(consistent.effective_target, 34);

        // No target: the minimum, then compile, then zero.
        assert_eq!(
            report(&SdkInfo {
                min: Some(23),
                ..SdkInfo::default()
            })
            .effective_target,
            23
        );
        assert_eq!(report(&SdkInfo::default()).effective_target, 0);
    }
}
