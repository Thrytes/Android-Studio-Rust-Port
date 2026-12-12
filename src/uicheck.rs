//! Static UI checks for Android layout XML.
//!
//! This is the checker foundation for the Compose UI Check catalog item
//! (RS-145): it reports accessibility and layout problems in a rendered
//! preview by reading the layout source once, with no renderer involved.
//! Every issue carries a 1-based line, the element tag and a stable rule name
//! so an editor can jump straight to the offending view.
//!
//! The module is `std`-only and can be compiled as its own crate root.

use std::collections::HashMap;

/// Smallest readable text size, in scaled pixels.
const MIN_TEXT_SP: f32 = 12.0;

/// Smallest comfortable touch target, in density-independent pixels.
const MIN_TOUCH_TARGET_DP: f32 = 48.0;

/// One finding for a layout element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub severity: String,
    pub rule: String,
    pub message: String,
    pub element: String,
    pub line: usize,
}

/// Check every start tag in `xml` and return findings in document order.
///
/// Only start tags are inspected: closing tags, declarations and comments are
/// skipped, and attribute values are read with their quotes intact so a `>`
/// inside a value cannot end a tag early.
pub fn check(xml: &str) -> Vec<Issue> {
    let mut issues = Vec::new();
    let mut ids: HashMap<String, usize> = HashMap::new();

    for tag in start_tags(xml) {
        let local = local_name(&tag.name);

        // Images are the common accessibility trap: without a description a
        // screen reader has nothing to announce.
        if matches!(local, "ImageView" | "ImageButton" | "Image")
            && !has_value(&tag, "android:contentDescription")
            && !has_value(&tag, "tools:contentDescription")
        {
            issues.push(finding(
                "error",
                "missing-content-description",
                format!("{} has no content description", tag.name),
                &tag,
            ));
        }

        // An EditText with neither a hint nor an input type gives the user no
        // clue about what to type. The full touchable/text heuristic is left
        // for the renderer-backed checker; this is the useful static subset.
        if local == "EditText"
            && !has_value(&tag, "android:hint")
            && !has_value(&tag, "android:inputType")
        {
            issues.push(finding(
                "warning",
                "edit-text-hint",
                "EditText needs android:hint or android:inputType".to_string(),
                &tag,
            ));
        }

        if let Some(value) = attr(&tag, "android:textSize") {
            if let Some(size) = sp_value(value) {
                if size < MIN_TEXT_SP {
                    issues.push(finding(
                        "warning",
                        "small-text",
                        format!("textSize {value} is below 12sp"),
                        &tag,
                    ));
                }
            }
        }

        if is_clickable(&tag) {
            if let Some(side) = small_touch_side(&tag) {
                issues.push(finding(
                    "warning",
                    "touch-target",
                    format!("clickable view has {side} under 48dp"),
                    &tag,
                ));
            }
        }

        if let Some(id) = attr(&tag, "android:id").map(str::trim).filter(|id| !id.is_empty()) {
            let key = id_key(id);
            if let Some(first_line) = ids.get(key).copied() {
                issues.push(finding(
                    "error",
                    "duplicate-id",
                    format!("id {id} is already used on line {first_line}"),
                    &tag,
                ));
            } else {
                ids.insert(key.to_string(), tag.line);
            }
        }

        let missing_width = !has_value(&tag, "android:layout_width");
        let missing_height = !has_value(&tag, "android:layout_height");
        if missing_width || missing_height {
            let mut missing = Vec::new();
            if missing_width {
                missing.push("android:layout_width");
            }
            if missing_height {
                missing.push("android:layout_height");
            }
            issues.push(finding(
                "error",
                "missing-layout-size",
                format!("missing {}", missing.join(" and ")),
                &tag,
            ));
        }

        if let Some(text) = attr(&tag, "android:text") {
            if !text.trim_start().starts_with('@') {
                issues.push(finding(
                    "info",
                    "hardcoded-text",
                    format!("hardcoded text {text:?}; use a @string resource"),
                    &tag,
                ));
            }
        }
    }

    issues
}

/// Short count line, e.g. `3 errors, 2 warnings, 1 info`.
///
/// All three severities are always shown so the line has a stable shape in the
/// status bar; `info` is invariant and `error`/`warning` are pluralized.
pub fn summary(issues: &[Issue]) -> String {
    let errors = count_severity(issues, "error");
    let warnings = count_severity(issues, "warning");
    let infos = count_severity(issues, "info");
    format!(
        "{}, {}, {}",
        plural(errors, "error", "errors"),
        plural(warnings, "warning", "warnings"),
        plural(infos, "info", "info")
    )
}

/// Group findings by severity: error, warning, info, dropping empty groups.
///
/// Within a group the original document order is preserved, so the UI can show
/// the first problem on a line before later ones.
pub fn by_severity(issues: &[Issue]) -> Vec<(String, Vec<&Issue>)> {
    let mut grouped = Vec::new();
    for severity in ["error", "warning", "info"] {
        let group: Vec<&Issue> = issues
            .iter()
            .filter(|issue| issue.severity == severity)
            .collect();
        if !group.is_empty() {
            grouped.push((severity.to_string(), group));
        }
    }
    grouped
}

/// Whether `issues` contains no errors. Warnings and infos still count as clean.
pub fn is_clean(issues: &[Issue]) -> bool {
    issues.iter().all(|issue| issue.severity != "error")
}

/// One start tag in document order, with its 1-based source line.
#[derive(Debug)]
struct StartTag {
    name: String,
    attributes: Vec<(String, String)>,
    line: usize,
}

/// Scan `xml` once and collect every start tag.
///
/// Comments are skipped as a unit because they may contain `>` or even fake
/// tags. Attribute parsing is quote-aware; line numbers advance on `\n`, which
/// also covers CRLF input because the `\r` is just an ordinary character.
fn start_tags(xml: &str) -> Vec<StartTag> {
    let chars: Vec<char> = xml.chars().collect();
    let mut tags = Vec::new();
    let mut index = 0;
    let mut line = 1;

    while index < chars.len() {
        if chars[index] != '<' {
            if chars[index] == '\n' {
                line += 1;
            }
            index += 1;
            continue;
        }

        match chars.get(index + 1).copied() {
            Some('!') => {
                if chars[index..].starts_with(&['<', '!', '-', '-']) {
                    index += 4;
                    while index < chars.len() {
                        if chars[index] == '\n' {
                            line += 1;
                        }
                        if chars[index] == '-'
                            && chars.get(index + 1) == Some(&'-')
                            && chars.get(index + 2) == Some(&'>')
                        {
                            index += 3;
                            break;
                        }
                        index += 1;
                    }
                } else {
                    index = skip_tag_end(&chars, index, &mut line);
                }
            }
            Some('?') | Some('/') => {
                index = skip_tag_end(&chars, index, &mut line);
            }
            _ => {
                let tag_line = line;
                let mut cursor = index + 1;
                let mut name = String::new();
                while cursor < chars.len()
                    && !chars[cursor].is_whitespace()
                    && !matches!(chars[cursor], '>' | '/')
                {
                    name.push(chars[cursor]);
                    cursor += 1;
                }

                let mut attributes = Vec::new();
                while cursor < chars.len() {
                    while cursor < chars.len() && chars[cursor].is_whitespace() {
                        if chars[cursor] == '\n' {
                            line += 1;
                        }
                        cursor += 1;
                    }
                    if cursor >= chars.len() {
                        break;
                    }
                    if chars[cursor] == '>' {
                        cursor += 1;
                        break;
                    }
                    if chars[cursor] == '/' {
                        cursor += 1;
                        if chars.get(cursor) == Some(&'>') {
                            cursor += 1;
                        }
                        break;
                    }

                    let mut attribute = String::new();
                    while cursor < chars.len()
                        && !chars[cursor].is_whitespace()
                        && !matches!(chars[cursor], '=' | '>' | '/')
                    {
                        attribute.push(chars[cursor]);
                        cursor += 1;
                    }
                    if attribute.is_empty() {
                        cursor += 1;
                        continue;
                    }

                    while cursor < chars.len() && chars[cursor].is_whitespace() {
                        if chars[cursor] == '\n' {
                            line += 1;
                        }
                        cursor += 1;
                    }

                    let mut value = String::new();
                    if chars.get(cursor) == Some(&'=') {
                        cursor += 1;
                        while cursor < chars.len() && chars[cursor].is_whitespace() {
                            if chars[cursor] == '\n' {
                                line += 1;
                            }
                            cursor += 1;
                        }
                        if let Some(quote) = chars
                            .get(cursor)
                            .copied()
                            .filter(|ch| *ch == '"' || *ch == '\'')
                        {
                            cursor += 1;
                            while cursor < chars.len() && chars[cursor] != quote {
                                if chars[cursor] == '\n' {
                                    line += 1;
                                }
                                value.push(chars[cursor]);
                                cursor += 1;
                            }
                            if cursor < chars.len() {
                                cursor += 1;
                            }
                        } else {
                            while cursor < chars.len()
                                && !chars[cursor].is_whitespace()
                                && !matches!(chars[cursor], '>' | '/')
                            {
                                value.push(chars[cursor]);
                                cursor += 1;
                            }
                        }
                    }
                    attributes.push((attribute, value));
                }

                if !name.is_empty() {
                    tags.push(StartTag {
                        name,
                        attributes,
                        line: tag_line,
                    });
                }
                index = cursor;
            }
        }
    }

    tags
}

/// Advance past the next `>`, counting newlines on the way.
fn skip_tag_end(chars: &[char], mut index: usize, line: &mut usize) -> usize {
    while index < chars.len() && chars[index] != '>' {
        if chars[index] == '\n' {
            *line += 1;
        }
        index += 1;
    }
    if index < chars.len() {
        index += 1;
    }
    index
}

/// Local part of a tag name: `android.widget.TextView` -> `TextView`.
fn local_name(tag: &str) -> &str {
    let name = tag.rsplit(':').next().unwrap_or(tag);
    name.rsplit('.').next().unwrap_or(name)
}

/// First attribute named `name`.
fn attr<'a>(tag: &'a StartTag, name: &str) -> Option<&'a str> {
    tag.attributes
        .iter()
        .find(|(attribute, _)| attribute == name)
        .map(|(_, value)| value.as_str())
}

/// Whether `name` exists with a non-blank value.
fn has_value(tag: &StartTag, name: &str) -> bool {
    attr(tag, name)
        .map(|value| !value.trim().is_empty())
        .unwrap_or(false)
}

/// Numeric part of an `sp` dimension, if the value is a literal size.
fn sp_value(value: &str) -> Option<f32> {
    value.trim().strip_suffix("sp")?.trim().parse().ok()
}

/// Numeric part of a `dp`/`dip` dimension, if the value is a literal size.
fn dp_value(value: &str) -> Option<f32> {
    let value = value.trim();
    let number = value
        .strip_suffix("dip")
        .or_else(|| value.strip_suffix("dp"))?;
    number.trim().parse().ok()
}

/// Whether the view handles taps through an onClick handler or clickable=true.
fn is_clickable(tag: &StartTag) -> bool {
    attr(tag, "android:onClick").is_some()
        || attr(tag, "android:clickable")
            .map(|value| value.eq_ignore_ascii_case("true"))
            .unwrap_or(false)
}

/// The first layout side that is known to be under the 48dp touch minimum.
fn small_touch_side(tag: &StartTag) -> Option<&'static str> {
    for side in ["android:layout_width", "android:layout_height"] {
        if let Some(dp) = attr(tag, side).and_then(dp_value) {
            if dp < MIN_TOUCH_TARGET_DP {
                return Some(side);
            }
        }
    }
    None
}

/// Resource key for an id, so `@+id/title` and `@id/title` collide.
fn id_key(id: &str) -> &str {
    id.strip_prefix("@+id/")
        .or_else(|| id.strip_prefix("@id/"))
        .unwrap_or(id)
}

/// Build one issue anchored at `tag`.
fn finding(severity: &str, rule: &str, message: String, tag: &StartTag) -> Issue {
    Issue {
        severity: severity.to_string(),
        rule: rule.to_string(),
        message,
        element: tag.name.clone(),
        line: tag.line,
    }
}

/// Number of findings with exactly `severity`.
fn count_severity(issues: &[Issue], severity: &str) -> usize {
    issues
        .iter()
        .filter(|issue| issue.severity == severity)
        .count()
}

/// `1 error` / `2 errors`, with `info` passing the same word twice.
fn plural(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(xml: &str) -> Vec<(String, String)> {
        check(xml)
            .into_iter()
            .map(|issue| (issue.severity, issue.rule))
            .collect()
    }

    fn sample_issue(severity: &str, rule: &str) -> Issue {
        Issue {
            severity: severity.to_string(),
            rule: rule.to_string(),
            message: String::new(),
            element: "View".to_string(),
            line: 1,
        }
    }

    #[test]
    fn missing_content_description_is_an_error() {
        let xml = r#"<LinearLayout xmlns:android="http://schemas.android.com/apk/res/android"
    android:layout_width="match_parent"
    android:layout_height="match_parent">
    <ImageView
        android:layout_width="48dp"
        android:layout_height="48dp" />
</LinearLayout>"#;
        let issues = check(xml);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].severity, "error");
        assert_eq!(issues[0].rule, "missing-content-description");
        assert_eq!(issues[0].element, "ImageView");
        assert_eq!(issues[0].line, 4);
        assert!(!is_clean(&issues));

        let described = r#"<ImageView
    android:layout_width="48dp"
    android:layout_height="48dp"
    android:contentDescription="@string/photo" />"#;
        assert!(check(described).is_empty());

        let tools = r#"<ImageButton
    android:layout_width="48dp"
    android:layout_height="48dp"
    tools:contentDescription="@string/photo" />"#;
        assert!(check(tools).is_empty());
    }

    #[test]
    fn edit_text_without_hint_or_input_type_warns() {
        let xml = r#"<EditText android:layout_width="match_parent" android:layout_height="wrap_content" />"#;
        assert_eq!(
            rules(xml),
            vec![("warning".to_string(), "edit-text-hint".to_string())]
        );

        let with_hint = r#"<EditText android:hint="@string/name" android:layout_width="match_parent" android:layout_height="wrap_content" />"#;
        assert!(check(with_hint).is_empty());

        let with_input = r#"<EditText android:inputType="text" android:layout_width="match_parent" android:layout_height="wrap_content" />"#;
        assert!(check(with_input).is_empty());
    }

    #[test]
    fn small_text_size_warns() {
        let xml = r#"<TextView android:textSize="11sp" android:layout_width="wrap_content" android:layout_height="wrap_content" />"#;
        assert_eq!(
            rules(xml),
            vec![("warning".to_string(), "small-text".to_string())]
        );

        let just_enough = r#"<TextView android:textSize="12sp" android:layout_width="wrap_content" android:layout_height="wrap_content" />"#;
        assert!(check(just_enough).is_empty());

        let reference = r#"<TextView android:textSize="@dimen/caption" android:layout_width="wrap_content" android:layout_height="wrap_content" />"#;
        assert!(check(reference).is_empty());
    }

    #[test]
    fn clickable_view_under_48dp_warns() {
        let xml = r#"<Button android:onClick="save" android:layout_width="40dp" android:layout_height="48dp" />"#;
        assert_eq!(
            rules(xml),
            vec![("warning".to_string(), "touch-target".to_string())]
        );

        let clickable = r#"<View android:clickable="true" android:layout_width="48dp" android:layout_height="47dp" />"#;
        assert_eq!(
            rules(clickable),
            vec![("warning".to_string(), "touch-target".to_string())]
        );

        let big_enough = r#"<Button android:onClick="save" android:layout_width="48dp" android:layout_height="48dp" />"#;
        assert!(check(big_enough).is_empty());

        let not_clickable = r#"<View android:clickable="false" android:layout_width="20dp" android:layout_height="20dp" />"#;
        assert!(check(not_clickable).is_empty());
    }

    #[test]
    fn duplicate_id_is_reported_on_the_later_element() {
        let xml = r#"<LinearLayout android:layout_width="match_parent" android:layout_height="match_parent">
    <TextView android:id="@+id/title" android:layout_width="wrap_content" android:layout_height="wrap_content" />
    <TextView android:id="@+id/title" android:layout_width="wrap_content" android:layout_height="wrap_content" />
</LinearLayout>"#;
        let issues = check(xml);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].severity, "error");
        assert_eq!(issues[0].rule, "duplicate-id");
        assert_eq!(issues[0].element, "TextView");
        assert_eq!(issues[0].line, 3);
    }

    #[test]
    fn missing_layout_size_is_an_error() {
        let xml = r#"<View android:layout_width="match_parent" />"#;
        let issues = check(xml);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].severity, "error");
        assert_eq!(issues[0].rule, "missing-layout-size");
        assert_eq!(issues[0].line, 1);

        let empty = r#"<View android:layout_width="" android:layout_height="48dp" />"#;
        assert_eq!(check(empty)[0].rule, "missing-layout-size");
    }

    #[test]
    fn hardcoded_text_is_info() {
        let xml = r#"<TextView android:text="Hello" android:layout_width="wrap_content" android:layout_height="wrap_content" />"#;
        assert_eq!(
            rules(xml),
            vec![("info".to_string(), "hardcoded-text".to_string())]
        );

        let reference = r#"<TextView android:text="@string/greeting" android:layout_width="wrap_content" android:layout_height="wrap_content" />"#;
        assert!(check(reference).is_empty());
    }

    #[test]
    fn clean_layout_has_no_issues() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<LinearLayout xmlns:android="http://schemas.android.com/apk/res/android"
    android:layout_width="match_parent"
    android:layout_height="match_parent">
    <TextView
        android:text="@string/title"
        android:layout_width="wrap_content"
        android:layout_height="wrap_content" />
    <ImageView
        android:contentDescription="@string/icon"
        android:layout_width="48dp"
        android:layout_height="48dp" />
    <EditText
        android:hint="@string/name"
        android:layout_width="match_parent"
        android:layout_height="wrap_content" />
</LinearLayout>"#;
        let issues = check(xml);
        assert!(issues.is_empty());
        assert!(is_clean(&issues));
    }

    #[test]
    fn summary_counts_each_severity() {
        let issues = vec![
            sample_issue("error", "e1"),
            sample_issue("error", "e2"),
            sample_issue("error", "e3"),
            sample_issue("warning", "w1"),
            sample_issue("warning", "w2"),
            sample_issue("info", "i1"),
        ];
        assert_eq!(summary(&issues), "3 errors, 2 warnings, 1 info");
        assert_eq!(summary(&[]), "0 errors, 0 warnings, 0 info");
    }

    #[test]
    fn by_severity_keeps_order_and_drops_empty_groups() {
        let issues = vec![
            sample_issue("warning", "w1"),
            sample_issue("error", "e1"),
            sample_issue("info", "i1"),
            sample_issue("error", "e2"),
        ];
        let grouped = by_severity(&issues);
        assert_eq!(grouped.len(), 3);
        assert_eq!(grouped[0].0, "error");
        assert_eq!(
            grouped[0]
                .1
                .iter()
                .map(|issue| issue.rule.as_str())
                .collect::<Vec<_>>(),
            vec!["e1", "e2"]
        );
        assert_eq!(grouped[1].0, "warning");
        assert_eq!(grouped[1].1[0].rule, "w1");
        assert_eq!(grouped[2].0, "info");
        assert_eq!(grouped[2].1[0].rule, "i1");

        let warnings = [sample_issue("warning", "w")];
        let only_warning = by_severity(&warnings);
        assert_eq!(only_warning.len(), 1);
        assert_eq!(only_warning[0].0, "warning");
    }

    #[test]
    fn comments_are_skipped() {
        let xml = r#"<!--
<ImageView />
<EditText />
-->
<View android:layout_width="48dp" android:layout_height="48dp" />"#;
        assert!(check(xml).is_empty());

        let after_comment = r#"<!-- note -->
<ImageView android:layout_width="48dp" android:layout_height="48dp" />"#;
        let issues = check(after_comment);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].line, 2);
    }
}
