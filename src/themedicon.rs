//! Themed launcher icon layers.
//!
//! Android 13 (API 33) can re-tint an adaptive icon when its descriptor
//! carries a `<monochrome>` layer: the launcher draws that drawable in a
//! single color instead of the full-color foreground. This module edits the
//! `mipmap-anydpi-v26` XML in place - add, detect, remove and validate the
//! layer - and reports which layers a descriptor has. Everything is plain
//! text; writing the resource back is left to the caller.

use std::ops::Range;

/// Tag name of the themed layer, shared by lookup, removal and reporting.
const MONOCHROME: &str = "monochrome";

/// Insert a monochrome layer before `</adaptive-icon>`.
///
/// Returns the XML unchanged when the layer is already present, and also
/// when the document has no closing root tag: there is no safe place to put
/// the layer, and [`validate`] reports the malformed document.
pub fn add_monochrome(xml: &str, drawable: &str) -> String {
    if has_monochrome(xml) {
        return xml.to_string();
    }
    let Some(close) = xml.rfind("</adaptive-icon>") else {
        return xml.to_string();
    };
    let layer = format!("<monochrome android:drawable=\"@drawable/{}\"/>", drawable);
    let line_start = xml[..close].rfind('\n').map_or(0, |idx| idx + 1);
    // Only split the line when the closing tag sits alone on it; one-line
    // descriptors stay one line.
    let on_own_line = line_start > 0 && xml[line_start..close].trim().is_empty();
    let mut out = String::with_capacity(xml.len() + layer.len() + 8);
    if on_own_line {
        let indent = child_indent(xml, close);
        out.push_str(&xml[..line_start]);
        out.push_str(indent);
        out.push_str(&layer);
        out.push('\n');
        out.push_str(&xml[line_start..]);
    } else {
        out.push_str(&xml[..close]);
        out.push_str(&layer);
        out.push_str(&xml[close..]);
    }
    out
}

/// True when the descriptor already carries a `<monochrome>` layer.
pub fn has_monochrome(xml: &str) -> bool {
    element(xml, MONOCHROME).is_some()
}

/// Remove the monochrome layer, if any.
///
/// The whole line goes with the layer when nothing else shares it, so an
/// add/remove round trip gives back the original document byte for byte.
pub fn remove_monochrome(xml: &str) -> String {
    let Some(range) = element(xml, MONOCHROME) else {
        return xml.to_string();
    };
    let mut start = range.start;
    let mut end = range.end;
    let line_start = xml[..start].rfind('\n').map_or(0, |idx| idx + 1);
    let line_end = xml[end..]
        .find('\n')
        .map_or(xml.len(), |idx| end + idx + 1);
    if xml[line_start..start].trim().is_empty() && xml[end..line_end].trim().is_empty() {
        start = line_start;
        end = line_end;
    }
    let mut out = String::with_capacity(xml.len() - (end - start));
    out.push_str(&xml[..start]);
    out.push_str(&xml[end..]);
    out
}

/// True when the platform can re-theme adaptive icons.
///
/// Monochrome layers are only read from Android 13 / API 33 on; older
/// launchers ignore the layer and draw the full-color icon.
pub fn supports_theming(api: u32) -> bool {
    api >= 33
}

/// Check the descriptor shape a launcher requires.
///
/// The root must be `<adaptive-icon>` with a background and a foreground
/// child; the monochrome layer is optional. Returns a human-readable error
/// naming the first problem found.
pub fn validate(xml: &str) -> Result<(), String> {
    let root = skip_prolog(xml);
    let Some(rest) = root.strip_prefix("<adaptive-icon") else {
        return Err("root element must be <adaptive-icon>".to_string());
    };
    // Reject `<adaptive-icon-extra>` style tags that share the prefix.
    if !rest.starts_with(|ch: char| ch.is_whitespace() || ch == '>' || ch == '/') {
        return Err("root element must be <adaptive-icon>".to_string());
    }
    if !root.contains("</adaptive-icon>") {
        return Err("<adaptive-icon> is not closed".to_string());
    }
    if element(root, "background").is_none() {
        return Err("missing <background> layer".to_string());
    }
    if element(root, "foreground").is_none() {
        return Err("missing <foreground> layer".to_string());
    }
    Ok(())
}

/// One-line description of the layers present, for logs and tooltips.
///
/// Example: `adaptive icon: foreground, background, monochrome`. The order
/// is fixed rather than document order so the text is stable across edits.
pub fn summary(xml: &str) -> String {
    let layers: Vec<&str> = ["foreground", "background", MONOCHROME]
        .into_iter()
        .filter(|name| element(xml, name).is_some())
        .collect();
    if layers.is_empty() {
        "adaptive icon:".to_string()
    } else {
        format!("adaptive icon: {}", layers.join(", "))
    }
}

/// Byte range of the first `<name ...>` element, closing tag included when
/// the element is paired.
///
/// This is a deliberately small scanner, not an XML parser: adaptive icon
/// descriptors are machine-generated, so matching the tag name at an element
/// boundary is enough, and std has no XML parser to lean on.
fn element(xml: &str, name: &str) -> Option<Range<usize>> {
    let open = format!("<{}", name);
    let mut search = 0;
    while let Some(relative) = xml[search..].find(&open) {
        let start = search + relative;
        let after = start + open.len();
        let boundary = xml[after..].chars().next();
        if matches!(boundary, Some(ch) if ch.is_whitespace() || ch == '>' || ch == '/') {
            // Attribute values never contain a bare `>`, so the first one
            // closes the start tag.
            let tag_end = start + xml[start..].find('>')? + 1;
            if xml[start..tag_end].ends_with("/>") {
                return Some(start..tag_end);
            }
            let close = format!("</{}>", name);
            let close_at = tag_end + xml[tag_end..].find(&close)?;
            return Some(start..close_at + close.len());
        }
        search = after;
    }
    None
}

/// Indentation for a new child of the root.
///
/// Uses the closing tag's own indentation, and when the root closes flush
/// left, mirrors the line above it - that is where the existing children are.
fn child_indent(xml: &str, close: usize) -> &str {
    let line_start = xml[..close].rfind('\n').map_or(0, |idx| idx + 1);
    let indent = &xml[line_start..close];
    if !indent.is_empty() || line_start == 0 {
        return indent;
    }
    let above = &xml[..line_start - 1];
    let start = above.rfind('\n').map_or(0, |idx| idx + 1);
    let end = above[start..]
        .find(|ch: char| !ch.is_whitespace())
        .map_or(above.len(), |idx| start + idx);
    &above[start..end]
}

/// Skip a leading XML declaration or comments so validation sees the root.
fn skip_prolog(xml: &str) -> &str {
    let mut rest = xml.trim_start();
    loop {
        let close = if rest.starts_with("<?") {
            "?>"
        } else if rest.starts_with("<!--") {
            "-->"
        } else {
            return rest;
        };
        let Some(idx) = rest.find(close) else {
            return rest;
        };
        rest = rest[idx + close.len()..].trim_start();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ICON: &str = concat!(
        "<adaptive-icon xmlns:android=\"http://schemas.android.com/apk/res/android\">\n",
        "    <background android:drawable=\"@color/ic_launcher_background\"/>\n",
        "    <foreground android:drawable=\"@drawable/ic_launcher_foreground\"/>\n",
        "</adaptive-icon>"
    );

    #[test]
    fn add_monochrome_inserts_the_layer_before_the_close_tag() {
        let xml = add_monochrome(ICON, "ic_launcher_monochrome");
        assert!(xml.contains(
            "<monochrome android:drawable=\"@drawable/ic_launcher_monochrome\"/>"
        ));
        assert!(xml.find("<monochrome").unwrap() < xml.find("</adaptive-icon>").unwrap());
        assert!(validate(&xml).is_ok());
    }

    #[test]
    fn add_monochrome_is_idempotent() {
        let once = add_monochrome(ICON, "mono");
        let twice = add_monochrome(&once, "mono");
        assert_eq!(once, twice);
        // A different drawable must not add a second layer either.
        assert_eq!(add_monochrome(&once, "other"), once);
    }

    #[test]
    fn has_monochrome_detects_the_layer() {
        assert!(!has_monochrome(ICON));
        assert!(has_monochrome(&add_monochrome(ICON, "mono")));
    }

    #[test]
    fn remove_monochrome_restores_the_descriptor() {
        let added = add_monochrome(ICON, "mono");
        let removed = remove_monochrome(&added);
        assert!(!has_monochrome(&removed));
        assert_eq!(removed, ICON);
        // Removing when absent is a no-op.
        assert_eq!(remove_monochrome(ICON), ICON);
    }

    #[test]
    fn theming_needs_android_13() {
        assert!(!supports_theming(0));
        assert!(!supports_theming(32));
        assert!(supports_theming(33));
        assert!(supports_theming(34));
    }

    #[test]
    fn validate_accepts_a_complete_adaptive_icon() {
        assert!(validate(ICON).is_ok());
        assert!(validate(&add_monochrome(ICON, "mono")).is_ok());
    }

    #[test]
    fn validate_rejects_a_missing_foreground() {
        let xml =
            "<adaptive-icon><background android:drawable=\"@color/bg\"/></adaptive-icon>";
        let err = validate(xml).unwrap_err();
        assert!(err.contains("foreground"), "{err}");
    }

    #[test]
    fn summary_lists_present_layers_in_order() {
        assert_eq!(summary(ICON), "adaptive icon: foreground, background");
        assert_eq!(
            summary(&add_monochrome(ICON, "mono")),
            "adaptive icon: foreground, background, monochrome"
        );
    }

    #[test]
    fn summary_of_empty_xml_has_no_layers() {
        assert_eq!(summary(""), "adaptive icon:");
    }
}
