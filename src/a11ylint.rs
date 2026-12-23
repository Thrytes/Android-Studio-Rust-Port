//! Accessibility lint for Android layout XML.
//!
//! Layout files are edited as text, so this module deliberately uses a small
//! start-tag scanner instead of a full XML parser: attributes are what the
//! accessibility rules need, and comments must never produce findings. Every
//! issue carries a 1-based line number so the editor can jump to the source.
//!
//! The contrast helpers follow the WCAG relative-luminance formula. Everything
//! here is `std`-only, and malformed or unknown values are treated as unknown
//! rather than guessed at.

/// One accessibility finding at a layout source line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct A11yIssue {
    /// Stable rule name, such as `ContentDescription`.
    pub rule: String,
    /// Element tag that produced the finding.
    pub element: String,
    /// 1-based line of the element's start tag.
    pub line: usize,
    /// Human-readable explanation for the inspection panel.
    pub message: String,
}

/// Check layout XML against the supported accessibility rules.
///
/// Findings are returned in document order, and rules are evaluated in the
/// same order for each element. Comments, declarations and CDATA are skipped.
pub fn check(xml: &str) -> Vec<A11yIssue> {
    let mut issues = Vec::new();
    for tag in tags(xml) {
        check_content_description(&tag, &mut issues);
        check_touch_target(&tag, &mut issues);
        check_edit_text_label(&tag, &mut issues);
        check_contrast(&tag, &mut issues);
    }
    issues
}

/// Parse `#RGB`, `#RRGGBB` or `#AARRGGBB` (case-insensitive).
///
/// Alpha is dropped because contrast is about the visible RGB color. Anything
/// else, including resource references, is rejected instead of guessed at.
pub fn parse_color(value: &str) -> Option<(u8, u8, u8)> {
    let digits = value.trim().strip_prefix('#')?.as_bytes();
    match digits.len() {
        3 => {
            // Short form repeats each nibble: #f80 == #ff8800.
            let r = hex_nibble(*digits.first()?)?;
            let g = hex_nibble(*digits.get(1)?)?;
            let b = hex_nibble(*digits.get(2)?)?;
            Some((r * 17, g * 17, b * 17))
        }
        6 => Some((
            hex_pair(digits, 0)?,
            hex_pair(digits, 2)?,
            hex_pair(digits, 4)?,
        )),
        // #AARRGGBB: the first pair is alpha, so RGB starts at byte 2.
        8 => Some((
            hex_pair(digits, 2)?,
            hex_pair(digits, 4)?,
            hex_pair(digits, 6)?,
        )),
        _ => None,
    }
}

/// WCAG relative luminance of an 8-bit sRGB color.
pub fn relative_luminance(color: (u8, u8, u8)) -> f32 {
    0.2126 * linear_channel(color.0)
        + 0.7152 * linear_channel(color.1)
        + 0.0722 * linear_channel(color.2)
}

/// WCAG contrast ratio, rounded to two decimals.
pub fn contrast_ratio(fg: (u8, u8, u8), bg: (u8, u8, u8)) -> f32 {
    let fg = relative_luminance(fg);
    let bg = relative_luminance(bg);
    let ratio = (fg.max(bg) + 0.05) / (fg.min(bg) + 0.05);
    (ratio * 100.0).round() / 100.0
}

/// Whether normal text meets the WCAG AA contrast minimum of 4.5:1.
pub fn meets_contrast(fg: (u8, u8, u8), bg: (u8, u8, u8)) -> bool {
    contrast_ratio(fg, bg) >= 4.5
}

/// Whether a dimension is at least a 48dp touch target.
///
/// `wrap_content`, `match_parent`, resource references and other values whose
/// final size cannot be known from the layout are treated as acceptable: a lint
/// must not report a problem it cannot prove. Numeric dp values are exact.
pub fn touch_target(value: &str) -> bool {
    let value = value.trim();
    if value.is_empty()
        || value.eq_ignore_ascii_case("wrap_content")
        || value.eq_ignore_ascii_case("match_parent")
        || value.eq_ignore_ascii_case("fill_parent")
    {
        return true;
    }

    let lower = value.to_ascii_lowercase();
    let Some(number) = lower
        .strip_suffix("dip")
        .or_else(|| lower.strip_suffix("dp"))
    else {
        return true;
    };

    match number.trim().parse::<f32>() {
        Ok(dp) if dp.is_finite() => dp >= 48.0,
        // Unknown or unparsable dimensions are not evidence of a small target.
        _ => true,
    }
}

/// One-line count grouped by rule, in rule-catalog order.
pub fn summary(issues: &[A11yIssue]) -> String {
    if issues.is_empty() {
        return "0 accessibility issue(s)".to_string();
    }

    const RULE_ORDER: [&str; 4] = [
        "ContentDescription",
        "TouchTargetSize",
        "EditTextLabel",
        "Contrast",
    ];

    // Collect first-seen rules, then put known rules in catalog order. Unknown
    // rule names stay after them in encounter order, so summaries are stable
    // even if a future rule is added outside this list.
    let mut rules: Vec<String> = Vec::new();
    for issue in issues {
        if !rules.contains(&issue.rule) {
            rules.push(issue.rule.clone());
        }
    }
    rules.sort_by_key(|rule| {
        RULE_ORDER
            .iter()
            .position(|known| known == rule)
            .unwrap_or(RULE_ORDER.len())
    });

    let mut parts = Vec::new();
    for rule in rules {
        let count = issues.iter().filter(|issue| issue.rule == rule).count();
        parts.push(format!("{count} {rule}"));
    }
    format!(
        "{} accessibility issue(s): {}",
        issues.len(),
        parts.join(", ")
    )
}

/// One start tag found in the document.
struct Tag {
    name: String,
    attrs: Vec<(String, String)>,
    line: usize,
}

impl Tag {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(attr_name, _)| attr_name == name)
            .map(|(_, value)| value.as_str())
    }
}

/// Every start tag in document order, skipping comments and other markup.
fn tags(xml: &str) -> Vec<Tag> {
    let mut out = Vec::new();
    let mut index = 0;

    while index < xml.len() {
        let Some(offset) = xml[index..].find('<') else {
            break;
        };
        index += offset;

        if xml[index..].starts_with("<!--") {
            // A comment can contain complete-looking elements; skip all of it.
            let body = index + 4;
            let Some(end) = xml[body..].find("-->") else {
                break;
            };
            index = body + end + 3;
            continue;
        }

        if xml[index..].starts_with("<![CDATA[") {
            let body = index + "<![CDATA[".len();
            let Some(end) = xml[body..].find("]]>") else {
                break;
            };
            index = body + end + 3;
            continue;
        }

        if xml[index..].starts_with("<!") || xml[index..].starts_with("<?") {
            let Some(end) = xml[index..].find('>') else {
                break;
            };
            index += end + 1;
            continue;
        }

        if xml[index..].starts_with("</") {
            let Some(end) = xml[index..].find('>') else {
                break;
            };
            index += end + 1;
            continue;
        }

        match parse_start_tag(xml, index) {
            Some((tag, end)) => {
                out.push(tag);
                index = end;
            }
            // Malformed markup is skipped one byte at a time, never sliced at
            // an arbitrary offset: the next `<` is found by the loop above.
            None => index += 1,
        }
    }

    out
}

/// Parse the start tag beginning at `start` (which must be `<`).
fn parse_start_tag(xml: &str, start: usize) -> Option<(Tag, usize)> {
    let bytes = xml.as_bytes();
    let mut index = start + 1;

    let name_start = index;
    while index < bytes.len()
        && !bytes[index].is_ascii_whitespace()
        && !matches!(bytes[index], b'>' | b'/')
    {
        index += 1;
    }
    if index == name_start {
        return None;
    }
    let name = xml[name_start..index].to_string();

    let mut attrs = Vec::new();
    loop {
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if index >= bytes.len() {
            return None;
        }
        if bytes[index] == b'>' {
            index += 1;
            break;
        }
        if bytes[index] == b'/' && bytes.get(index + 1) == Some(&b'>') {
            index += 2;
            break;
        }

        let attr_start = index;
        while index < bytes.len()
            && !bytes[index].is_ascii_whitespace()
            && !matches!(bytes[index], b'=' | b'>' | b'/')
        {
            index += 1;
        }
        if index == attr_start {
            // A stray character is not an attribute; move past it instead of
            // getting stuck in an infinite loop on malformed input.
            index += 1;
            continue;
        }
        let attr_name = xml[attr_start..index].to_string();

        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }

        let mut value = String::new();
        if bytes.get(index) == Some(&b'=') {
            index += 1;
            while index < bytes.len() && bytes[index].is_ascii_whitespace() {
                index += 1;
            }
            match bytes.get(index).copied() {
                Some(quote @ (b'"' | b'\'')) => {
                    index += 1;
                    let value_start = index;
                    while index < bytes.len() && bytes[index] != quote {
                        index += 1;
                    }
                    if index >= bytes.len() {
                        return None;
                    }
                    value = xml[value_start..index].to_string();
                    index += 1;
                }
                Some(_) => {
                    // XML forbids unquoted values, but accepting one keeps a
                    // half-edited buffer useful instead of dropping the tag.
                    let value_start = index;
                    while index < bytes.len()
                        && !bytes[index].is_ascii_whitespace()
                        && bytes[index] != b'>'
                    {
                        index += 1;
                    }
                    value = xml[value_start..index].to_string();
                }
                None => return None,
            }
        }

        attrs.push((attr_name, value));
    }

    // Count newlines before the tag: line numbers are 1-based and CRLF still
    // contains exactly one `\n` per source line.
    let line = xml[..start].bytes().filter(|byte| *byte == b'\n').count() + 1;
    Some((Tag { name, attrs, line }, index))
}

/// The local class name of a tag, without package or namespace prefixes.
fn simple_name(tag: &str) -> &str {
    tag.rsplit(['.', ':']).next().unwrap_or(tag)
}

/// Whether a label attribute is present and actually names something.
fn has_label(tag: &Tag, name: &str) -> bool {
    match tag.attr(name) {
        Some(value) => {
            let value = value.trim();
            !value.is_empty() && !value.eq_ignore_ascii_case("@null")
        }
        None => false,
    }
}

/// Whether the element is expected to react to a tap.
fn is_clickable(tag: &Tag) -> bool {
    match tag.attr("android:clickable") {
        Some(value) if value.eq_ignore_ascii_case("true") => return true,
        Some(value) if value.eq_ignore_ascii_case("false") => {
            return tag.attr("android:onClick").is_some();
        }
        _ => {}
    }

    tag.attr("android:onClick").is_some() || inherently_clickable(simple_name(&tag.name))
}

/// Widgets that are clickable without an explicit `android:clickable`.
fn inherently_clickable(name: &str) -> bool {
    matches!(
        name,
        "Button"
            | "ImageButton"
            | "CheckBox"
            | "RadioButton"
            | "Switch"
            | "ToggleButton"
            | "Spinner"
            | "SeekBar"
            | "RatingBar"
            | "CheckedTextView"
    )
}

fn check_content_description(tag: &Tag, out: &mut Vec<A11yIssue>) {
    if !matches!(
        simple_name(&tag.name),
        "ImageView" | "ImageButton" | "Image"
    ) {
        return;
    }
    if has_label(tag, "android:contentDescription") {
        return;
    }
    out.push(A11yIssue {
        rule: "ContentDescription".to_string(),
        element: tag.name.clone(),
        line: tag.line,
        message: "image has no contentDescription".to_string(),
    });
}

fn check_touch_target(tag: &Tag, out: &mut Vec<A11yIssue>) {
    if !is_clickable(tag) {
        return;
    }

    let width = tag.attr("android:layout_width");
    let height = tag.attr("android:layout_height");
    let width_small = width.is_some_and(|value| !touch_target(value));
    let height_small = height.is_some_and(|value| !touch_target(value));
    if !width_small && !height_small {
        return;
    }

    let mut parts = Vec::new();
    if width_small {
        parts.push(format!("width {}", width.unwrap_or_default()));
    }
    if height_small {
        parts.push(format!("height {}", height.unwrap_or_default()));
    }
    out.push(A11yIssue {
        rule: "TouchTargetSize".to_string(),
        element: tag.name.clone(),
        line: tag.line,
        message: format!("clickable view is under 48dp ({})", parts.join(", ")),
    });
}

fn check_edit_text_label(tag: &Tag, out: &mut Vec<A11yIssue>) {
    if simple_name(&tag.name) != "EditText" {
        return;
    }
    if has_label(tag, "android:hint") || has_label(tag, "android:contentDescription") {
        return;
    }
    out.push(A11yIssue {
        rule: "EditTextLabel".to_string(),
        element: tag.name.clone(),
        line: tag.line,
        message: "EditText has neither a hint nor a contentDescription".to_string(),
    });
}

fn check_contrast(tag: &Tag, out: &mut Vec<A11yIssue>) {
    if simple_name(&tag.name) != "TextView" {
        return;
    }

    let Some(fg) = tag.attr("android:textColor").and_then(parse_color) else {
        return;
    };
    let Some(bg) = tag.attr("android:background").and_then(parse_color) else {
        return;
    };

    let ratio = contrast_ratio(fg, bg);
    if ratio < 4.5 {
        out.push(A11yIssue {
            rule: "Contrast".to_string(),
            element: tag.name.clone(),
            line: tag.line,
            message: format!("text contrast {ratio:.2}:1 is below 4.5:1"),
        });
    }
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn hex_pair(bytes: &[u8], at: usize) -> Option<u8> {
    Some(hex_nibble(*bytes.get(at)?)? * 16 + hex_nibble(*bytes.get(at + 1)?)?)
}

/// Convert one sRGB channel to its linear-light value for WCAG luminance.
fn linear_channel(value: u8) -> f32 {
    let channel = value as f32 / 255.0;
    if channel <= 0.03928 {
        channel / 12.92
    } else {
        ((channel + 0.055) / 1.055).powf(2.4)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn issue(rule: &str, element: &str, line: usize) -> A11yIssue {
        A11yIssue {
            rule: rule.to_string(),
            element: element.to_string(),
            line,
            message: String::new(),
        }
    }

    #[test]
    fn missing_content_description_is_reported() {
        let xml = "<LinearLayout>\n  <ImageView android:layout_width=\"48dp\" android:layout_height=\"48dp\" />\n</LinearLayout>";
        let issues = check(xml);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].rule, "ContentDescription");
        assert_eq!(issues[0].element, "ImageView");
        assert_eq!(issues[0].line, 2);
    }

    #[test]
    fn present_content_description_is_not_reported() {
        let xml = r#"<ImageView android:layout_width="48dp" android:layout_height="48dp" android:contentDescription="@string/logo" />"#;
        assert!(check(xml).is_empty());
    }

    #[test]
    fn small_touch_target_is_reported() {
        let xml = r#"<View android:clickable="true" android:layout_width="24dp" android:layout_height="48dp" />"#;
        let issues = check(xml);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].rule, "TouchTargetSize");
        assert!(issues[0].message.contains("width 24dp"));
    }

    #[test]
    fn wrap_content_touch_target_is_not_reported() {
        let xml = r#"<View android:clickable="true" android:layout_width="wrap_content" android:layout_height="wrap_content" />"#;
        assert!(check(xml).is_empty());
    }

    #[test]
    fn edit_text_without_hint_is_reported() {
        let xml = r#"<EditText android:layout_width="200dp" android:layout_height="48dp" />"#;
        let issues = check(xml);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].rule, "EditTextLabel");
    }

    #[test]
    fn low_contrast_text_is_reported() {
        let xml = r##"<TextView android:layout_width="wrap_content" android:layout_height="wrap_content" android:textColor="#777777" android:background="#FFFFFF" />"##;
        let issues = check(xml);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].rule, "Contrast");
    }

    #[test]
    fn sufficient_contrast_text_is_not_reported() {
        let xml = r##"<TextView android:layout_width="wrap_content" android:layout_height="wrap_content" android:textColor="#000000" android:background="#FFFFFF" />"##;
        assert!(check(xml).is_empty());
    }

    #[test]
    fn parse_color_accepts_supported_forms() {
        assert_eq!(parse_color("#fff"), Some((255, 255, 255)));
        assert_eq!(parse_color("#0f8"), Some((0, 255, 136)));
        assert_eq!(parse_color("#123456"), Some((0x12, 0x34, 0x56)));
        assert_eq!(parse_color("#80FF0000"), Some((255, 0, 0)));
        assert_eq!(parse_color("#12345"), None);
        assert_eq!(parse_color("#gggggg"), None);
        assert_eq!(parse_color("@color/black"), None);
    }

    #[test]
    fn luminance_of_white_and_black() {
        assert!((relative_luminance((255, 255, 255)) - 1.0).abs() < 1e-6);
        assert_eq!(relative_luminance((0, 0, 0)), 0.0);
    }

    #[test]
    fn contrast_ratio_of_black_and_white() {
        assert_eq!(contrast_ratio((0, 0, 0), (255, 255, 255)), 21.0);
        assert_eq!(contrast_ratio((255, 255, 255), (255, 255, 255)), 1.0);
        assert!(meets_contrast((0, 0, 0), (255, 255, 255)));
    }

    #[test]
    fn touch_target_values() {
        assert!(!touch_target("24dp"));
        assert!(!touch_target("47.9dp"));
        assert!(touch_target("48dp"));
        assert!(touch_target("48dip"));
        assert!(touch_target("wrap_content"));
        assert!(touch_target("match_parent"));
        assert!(touch_target("@dimen/button_size"));
    }

    #[test]
    fn summary_groups_by_rule() {
        let issues = vec![
            issue("Contrast", "TextView", 3),
            issue("ContentDescription", "ImageView", 1),
            issue("ContentDescription", "Image", 2),
        ];
        assert_eq!(
            summary(&issues),
            "3 accessibility issue(s): 2 ContentDescription, 1 Contrast"
        );
        assert_eq!(summary(&[]), "0 accessibility issue(s)");
    }

    #[test]
    fn comments_are_skipped() {
        let xml = r##"<LinearLayout>
  <!-- <ImageView android:layout_width="24dp" android:layout_height="24dp" /> -->
  <!--
    <TextView android:textColor="#000000" android:background="#000000" />
    <View android:clickable="true" android:layout_width="12dp" android:layout_height="12dp" />
  -->
  <TextView android:textColor="#000000" android:background="#FFFFFF" />
</LinearLayout>"##;
        assert!(check(xml).is_empty());
    }
}
