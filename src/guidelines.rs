//! Guidelines and barriers for the layout editor.
//!
//! A Guideline is an invisible helper a child view can constrain to, and a
//! Barrier tracks the extreme edge of a set of views. The editor stores both as
//! plain XML text, so this module keeps parsing, offset resolution and emission
//! together. Offsets are already resolved to container coordinates; the caller
//! only has to place them on the canvas.
//!
//! Everything is std only and free of crate references, so the file can be
//! compiled and tested on its own as a crate root.

/// One `<androidx.constraintlayout.widget.Guideline>` element.
///
/// `position` is the display label used everywhere else in the editor:
/// `50%` for a percent guide, `16dp` for a fixed guide, or `start`/`end` for a
/// guide pinned to a container edge.
pub struct Guideline {
    pub id: String,
    pub orientation: String,
    pub position: String,
}

/// Parse every Guideline element in `text`, skipping XML comments.
pub fn parse(text: &str) -> Vec<Guideline> {
    let cleaned = strip_comments(text);
    let mut out = Vec::new();
    let mut rest = cleaned.as_str();

    // Walk tag by tag instead of pulling in an XML parser: guideline elements
    // are flat and self-contained, and the layout editor only needs them.
    while let Some(start) = rest.find("<androidx.constraintlayout.widget.Guideline") {
        let after = &rest[start..];
        let Some(end) = after.find('>') else {
            break; // Malformed tail; nothing more can be parsed safely.
        };
        if let Some(guideline) = parse_element(&after[..=end]) {
            out.push(guideline);
        }
        rest = &after[end + 1..];
    }
    out
}

/// Resolve a guideline to a pixel offset inside `container`.
pub fn offset(guideline: &Guideline, container: f32) -> f32 {
    match guideline.position.as_str() {
        "start" => 0.0,
        "end" => container,
        position if position.ends_with('%') => {
            let percent = position
                .trim_end_matches('%')
                .trim()
                .parse::<f32>()
                .unwrap_or(0.0);
            container * percent / 100.0
        }
        position => position
            .trim_end_matches("dp")
            .trim()
            .parse::<f32>()
            .unwrap_or(0.0),
    }
}

/// Emit one valid Guideline element line.
pub fn xml(guideline: &Guideline) -> String {
    let position = if let Some(percent) = guideline.position.strip_suffix('%') {
        let fraction = percent.trim().parse::<f32>().unwrap_or(0.0) / 100.0;
        format!(
            "app:layout_constraintGuide_percent=\"{}\"",
            trim_number(fraction)
        )
    } else if guideline.position == "start" {
        "app:layout_constraintGuide_begin=\"0dp\"".to_string()
    } else if guideline.position == "end" {
        "app:layout_constraintGuide_end=\"0dp\"".to_string()
    } else {
        format!(
            "app:layout_constraintGuide_begin=\"{}\"",
            guideline.position
        )
    };
    format!(
        "<androidx.constraintlayout.widget.Guideline android:id=\"@+id/{}\" android:orientation=\"{}\" {}/>",
        guideline.id, guideline.orientation, position
    )
}

/// Emit a Barrier element referencing `views` in order.
pub fn barrier(id: &str, direction: &str, views: &[String]) -> String {
    format!(
        "<androidx.constraintlayout.widget.Barrier android:id=\"@+id/{}\" app:barrierDirection=\"{}\" app:constraint_referenced_ids=\"{}\"/>",
        id,
        direction,
        views.join(",")
    )
}

/// Insert a Guideline as the last child of the layout in `text`.
///
/// The element goes before the document's last closing tag (the root's), one
/// indent level deeper than it, using the document's own line ending. Text
/// without a closing tag is returned unchanged.
pub fn insert_guideline(text: &str, guideline: &Guideline) -> String {
    let element = xml(guideline);
    let Some(close) = text.rfind("</") else {
        return text.to_string();
    };
    let line_start = text[..close]
        .rfind('\n')
        .map(|index| index + 1)
        .unwrap_or(0);
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let indent: String = text[line_start..close]
        .chars()
        .take_while(|ch| ch.is_whitespace())
        .collect();

    let mut out = String::with_capacity(text.len() + element.len() + indent.len() + 8);
    if text[line_start..close].chars().all(char::is_whitespace) {
        // Closing tag on its own line: add a sibling line above it.
        out.push_str(&text[..line_start]);
        out.push_str(&indent);
        out.push_str("    ");
        out.push_str(&element);
        out.push_str(newline);
        out.push_str(&text[line_start..]);
    } else {
        // Closing tag shares a line with content: insert inline.
        out.push_str(&text[..close]);
        out.push_str(&element);
        out.push_str(&text[close..]);
    }
    out
}

/// Resolve a barrier edge from `(id, start_or_top, end_or_bottom)` tuples.
///
/// A start/left barrier hugs the smallest leading edge, an end/right barrier
/// the largest trailing edge; top and bottom use the same two coordinates
/// because a view's top is its leading vertical edge.
pub fn barrier_offset(direction: &str, views: &[(String, f32, f32)]) -> f32 {
    let Some(first) = views.first() else {
        return 0.0;
    };
    match direction {
        "start" | "left" | "top" => views
            .iter()
            .map(|(_, start, _)| *start)
            .fold(first.1, f32::min),
        "end" | "right" | "bottom" => views
            .iter()
            .map(|(_, _, end)| *end)
            .fold(first.2, f32::max),
        _ => 0.0,
    }
}

/// Constraint attributes anchoring a child's `anchor_side` to a guideline.
///
/// Returns only the attributes, ready to be inserted into a view's start tag.
pub fn constrain(anchor_side: &str, guideline_id: &str, margin: Option<f32>) -> String {
    let side = capitalize(anchor_side);
    let mut out = format!(
        "app:layout_constraint{}_to{}Of=\"@id/{}\"",
        side, side, guideline_id
    );
    if let Some(margin) = margin {
        out.push_str(&format!(
            " app:layout_margin{}=\"{}dp\"",
            side,
            trim_number(margin)
        ));
    }
    out
}

/// Anchor a live child view to a guideline by editing its start tag.
///
/// Both ids accept `@id/`, `@+id/` or a bare name, and the guideline must exist
/// (and not be commented out), so a child can never be constrained to a helper
/// that is not in the document. The attributes from [`constrain`] are set on
/// the view, replacing an existing anchor on the same side; every other byte
/// of the document is preserved. `None` when either element is missing.
pub fn constrain_view(
    xml: &str,
    view_id: &str,
    anchor_side: &str,
    guideline_id: &str,
    margin: Option<f32>,
) -> Option<String> {
    let view = clean_id(view_id);
    let guideline = clean_id(guideline_id);
    element_span(
        xml,
        "androidx.constraintlayout.widget.Guideline",
        &guideline,
    )?;
    let (start, end) = element_span_by_id(xml, &view)?;
    let attributes = constrain(anchor_side, &guideline, margin);
    let mut tag = xml[start..end].to_string();
    for (name, value) in attrs(&attributes) {
        tag = set_attr(&tag, name, value);
    }
    Some(splice(xml, start, end, &tag))
}

/// Rewrite a Barrier's direction and referenced views in place.
///
/// `barrier_id` may be written with or without its `@id/` prefix. Returns the
/// whole document with only that element's start tag edited, or `None` when no
/// live (non-commented) barrier with the id exists.
pub fn edit_barrier(
    xml: &str,
    barrier_id: &str,
    direction: &str,
    referenced: &[String],
) -> Option<String> {
    let (start, end) = element_span(
        xml,
        "androidx.constraintlayout.widget.Barrier",
        &clean_id(barrier_id),
    )?;
    let mut tag = set_attr(&xml[start..end], "app:barrierDirection", direction);
    tag = set_attr(
        &tag,
        "app:constraint_referenced_ids",
        &referenced.join(","),
    );
    Some(splice(xml, start, end, &tag))
}

/// Every live child constraint that anchors to `guideline_id`.
///
/// Returns `(view id, attribute name)` in document order, one entry per
/// matching attribute; both `@id/g` and `@+id/g` references match. Elements
/// without an id cannot be named and are skipped, as are commented-out tags.
pub fn live_constraints(xml: &str, guideline_id: &str) -> Vec<(String, String)> {
    let target = clean_id(guideline_id);
    let mut out = Vec::new();
    for (from, to) in live_ranges(xml) {
        let chunk = &xml[from..to];
        let mut cursor = 0;
        while let Some(found) = chunk[cursor..].find('<') {
            let start = cursor + found;
            let after = &chunk[start..];
            if after.starts_with("</") || after.starts_with("<!") || after.starts_with("<?") {
                cursor = start + 2;
                continue;
            }
            let Some(end) = tag_end(after) else {
                break; // Malformed tail; nothing more can be parsed safely.
            };
            let tag = &after[..=end];
            if let Some(view) = attr(tag, "android:id").map(clean_id) {
                for (name, value) in attrs(tag) {
                    if name.ends_with("Of") && clean_id(value) == target {
                        out.push((view.clone(), name.to_string()));
                    }
                }
            }
            cursor = start + end + 1;
        }
    }
    out
}

/// Move a guideline while every constraint attached to it stays valid.
///
/// Only the guideline's position attributes are rewritten; children anchor to
/// the guideline by id, so [`live_constraints`] returns the same pairs before
/// and after the move. `new_position` uses the editor labels: `50%`, `16dp`,
/// `start` or `end`. An unknown id leaves the document unchanged.
pub fn sync_after_move(xml: &str, guideline_id: &str, new_position: &str) -> String {
    let Some((start, end)) = element_span(
        xml,
        "androidx.constraintlayout.widget.Guideline",
        &clean_id(guideline_id),
    ) else {
        return xml.to_string();
    };
    let mut tag = remove_attr(&xml[start..end], "app:layout_constraintGuide_percent");
    tag = remove_attr(&tag, "app:layout_constraintGuide_begin");
    tag = remove_attr(&tag, "app:layout_constraintGuide_end");
    let (name, value) = position_attr(new_position);
    let tag = set_attr(&tag, name, &value);
    splice(xml, start, end, &tag)
}

fn parse_element(tag: &str) -> Option<Guideline> {
    let id = attr(tag, "android:id")
        .map(clean_id)
        .unwrap_or_default();
    let orientation = attr(tag, "android:orientation")
        .unwrap_or("vertical")
        .to_string();
    let position = if let Some(percent) = attr(tag, "app:layout_constraintGuide_percent") {
        percent_label(percent)
    } else if let Some(begin) = attr(tag, "app:layout_constraintGuide_begin") {
        edge_label(begin, "start")
    } else if let Some(end) = attr(tag, "app:layout_constraintGuide_end") {
        edge_label(end, "end")
    } else {
        return None; // A guideline without a position cannot be placed.
    };
    Some(Guideline {
        id,
        orientation,
        position,
    })
}

/// Remove comments so a commented-out guideline is never reported as live.
fn strip_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        match rest[start..].find("-->") {
            Some(end) => rest = &rest[start + end + 3..],
            None => return out, // Unterminated comment swallows the tail.
        }
    }
    out.push_str(rest);
    out
}

/// Read one `name="value"` attribute out of a start tag.
fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let needle = format!("{}=\"", name);
    let start = tag.find(&needle)? + needle.len();
    let rest = &tag[start..];
    let end = rest.find('"')?;
    Some(&rest[..end])
}

fn clean_id(value: &str) -> String {
    value
        .trim()
        .trim_start_matches("@+id/")
        .trim_start_matches("@id/")
        .to_string()
}

/// Byte ranges of `text` that are not inside an XML comment.
fn live_ranges(text: &str) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut cursor = 0;
    while let Some(found) = text[cursor..].find("<!--") {
        let start = cursor + found;
        if start > cursor {
            ranges.push((cursor, start));
        }
        match text[start..].find("-->") {
            Some(end) => cursor = start + end + 3,
            None => return ranges, // Unterminated comment swallows the tail.
        }
    }
    if cursor < text.len() {
        ranges.push((cursor, text.len()));
    }
    ranges
}

/// Index of the `>` closing a start tag, ignoring `>` inside quoted values.
fn tag_end(text: &str) -> Option<usize> {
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
                '>' => return Some(index),
                _ => {}
            },
        }
    }
    None
}

/// Byte span of the start tag of the first live `tag` element with `id`.
fn element_span(text: &str, tag: &str, id: &str) -> Option<(usize, usize)> {
    let needle = format!("<{}", tag);
    for (from, to) in live_ranges(text) {
        let chunk = &text[from..to];
        let mut cursor = 0;
        while let Some(found) = chunk[cursor..].find(&needle) {
            let start = cursor + found;
            let after = &chunk[start + needle.len()..];
            if !after.starts_with([' ', '\t', '\n', '\r', '>', '/']) {
                cursor = start + needle.len();
                continue;
            }
            let Some(end) = tag_end(&chunk[start..]) else {
                break;
            };
            let start_tag = &chunk[start..=start + end];
            if attr(start_tag, "android:id").map(clean_id).as_deref() == Some(id) {
                return Some((from + start, from + start + end + 1));
            }
            cursor = start + end + 1;
        }
    }
    None
}

/// Byte span of the start tag of the first live element with `id`.
fn element_span_by_id(text: &str, id: &str) -> Option<(usize, usize)> {
    for (from, to) in live_ranges(text) {
        let chunk = &text[from..to];
        let mut cursor = 0;
        while let Some(found) = chunk[cursor..].find('<') {
            let start = cursor + found;
            let after = &chunk[start..];
            if after.starts_with("</") || after.starts_with("<!") || after.starts_with("<?") {
                cursor = start + 2;
                continue;
            }
            let Some(end) = tag_end(after) else {
                break;
            };
            let tag = &after[..=end];
            if attr(tag, "android:id").map(clean_id).as_deref() == Some(id) {
                return Some((from + start, from + start + end + 1));
            }
            cursor = start + end + 1;
        }
    }
    None
}

/// All `name="value"` pairs in a start tag, in order.
fn attrs(tag: &str) -> Vec<(&str, &str)> {    let mut out = Vec::new();
    let mut rest = tag;
    while let Some(eq) = rest.find('=') {
        let name = rest[..eq]
            .trim_end()
            .rsplit(|ch: char| ch.is_whitespace() || ch == '<')
            .next()
            .unwrap_or("");
        let after = rest[eq + 1..].trim_start();
        if let Some(quoted) = after.strip_prefix('"') {
            if let Some(end) = quoted.find('"') {
                out.push((name, &quoted[..end]));
                rest = &quoted[end + 1..];
                continue;
            }
        }
        rest = &rest[eq + 1..];
    }
    out
}

/// Replace `name="..."` in a start tag, or insert it before the tag closes.
fn set_attr(tag: &str, name: &str, value: &str) -> String {
    let needle = format!("{}=\"", name);
    if let Some(start) = tag.find(&needle) {
        let value_start = start + needle.len();
        if let Some(end) = tag[value_start..].find('"') {
            let end = value_start + end;
            return format!("{}{}{}", &tag[..value_start], value, &tag[end..]);
        }
    }
    let close = tag.rfind('>').unwrap_or(tag.len());
    let insert_at = if tag[..close].ends_with('/') {
        close - 1
    } else {
        close
    };
    format!(
        "{} {}=\"{}\"{}",
        &tag[..insert_at],
        name,
        value,
        &tag[insert_at..]
    )
}

/// Drop `name="..."` from a start tag, including one separating space.
fn remove_attr(tag: &str, name: &str) -> String {
    let needle = format!("{}=\"", name);
    let Some(start) = tag.find(&needle) else {
        return tag.to_string();
    };
    let value_start = start + needle.len();
    let Some(end) = tag[value_start..].find('"') else {
        return tag.to_string();
    };
    let end = value_start + end + 1;
    let start = if tag[..start].ends_with(' ') {
        start - 1
    } else {
        start
    };
    format!("{}{}", &tag[..start], &tag[end..])
}

/// Replace `text[start..end]` with `replacement`.
fn splice(text: &str, start: usize, end: usize, replacement: &str) -> String {
    let mut out = String::with_capacity(text.len() - (end - start) + replacement.len());
    out.push_str(&text[..start]);
    out.push_str(replacement);
    out.push_str(&text[end..]);
    out
}

/// Map an editor position label to the guideline attribute that encodes it.
fn position_attr(position: &str) -> (&'static str, String) {
    if let Some(percent) = position.strip_suffix('%') {
        let fraction = percent.trim().parse::<f32>().unwrap_or(0.0) / 100.0;
        (
            "app:layout_constraintGuide_percent",
            trim_number(fraction),
        )
    } else if position == "start" {
        ("app:layout_constraintGuide_begin", "0dp".to_string())
    } else if position == "end" {
        ("app:layout_constraintGuide_end", "0dp".to_string())
    } else {
        (
            "app:layout_constraintGuide_begin",
            position.trim().to_string(),
        )
    }
}

/// Percent guides are authored as fractions but shown as percentages.
fn percent_label(value: &str) -> String {
    let fraction = value.trim().parse::<f32>().unwrap_or(0.0);
    format!("{}%", trim_number(fraction * 100.0))
}

/// A zero begin/end guide is an edge pin; anything else keeps its dp label.
fn edge_label(value: &str, zero: &str) -> String {
    if is_zero(value) {
        zero.to_string()
    } else {
        value.trim().to_string()
    }
}

fn is_zero(value: &str) -> bool {
    value
        .trim()
        .trim_end_matches("dp")
        .parse::<f32>()
        .map(|number| number == 0.0)
        .unwrap_or(false)
}

/// Format a number without a trailing `.0` or float noise.
fn trim_number(value: f32) -> String {
    let mut text = format!("{:.4}", value);
    while text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    if text == "-0" {
        text = "0".to_string();
    }
    text
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guide(position: &str) -> Guideline {
        Guideline {
            id: "g".to_string(),
            orientation: "vertical".to_string(),
            position: position.to_string(),
        }
    }

    #[test]
    fn parses_percent_guideline() {
        let parsed = parse(
            r#"<androidx.constraintlayout.widget.Guideline android:id="@+id/g" android:orientation="vertical" app:layout_constraintGuide_percent="0.5"/>"#,
        );
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].id, "g");
        assert_eq!(parsed[0].orientation, "vertical");
        assert_eq!(parsed[0].position, "50%");
    }

    #[test]
    fn parses_begin_guideline() {
        let parsed = parse(
            r#"<androidx.constraintlayout.widget.Guideline android:id="@+id/top" android:orientation="horizontal" app:layout_constraintGuide_begin="16dp"/>"#,
        );
        assert_eq!(parsed[0].position, "16dp");
        assert_eq!(parsed[0].orientation, "horizontal");
    }

    #[test]
    fn parses_end_guideline() {
        let parsed = parse(
            r#"<androidx.constraintlayout.widget.Guideline android:id="@+id/g" android:orientation="vertical" app:layout_constraintGuide_end="0dp"/>"#,
        );
        assert_eq!(parsed[0].position, "end");
    }

    #[test]
    fn skips_commented_guidelines() {
        let text = r#"
            <!-- <androidx.constraintlayout.widget.Guideline android:id="@+id/old" app:layout_constraintGuide_percent="0.2"/> -->
            <androidx.constraintlayout.widget.Guideline android:id="@+id/g" android:orientation="vertical" app:layout_constraintGuide_percent="0.5"/>
        "#;
        let parsed = parse(text);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].id, "g");
        assert_eq!(parsed[0].position, "50%");
    }

    #[test]
    fn offset_variations() {
        assert_eq!(offset(&guide("50%"), 400.0), 200.0);
        assert_eq!(offset(&guide("16dp"), 400.0), 16.0);
        assert_eq!(offset(&guide("start"), 400.0), 0.0);
        assert_eq!(offset(&guide("end"), 400.0), 400.0);
    }

    #[test]
    fn xml_roundtrip_contains_id_and_orientation() {
        let emitted = xml(&guide("50%"));
        assert!(emitted.contains("@+id/g"));
        assert!(emitted.contains("android:orientation=\"vertical\""));
        assert!(emitted.contains("app:layout_constraintGuide_percent=\"0.5\""));

        let parsed = parse(&emitted);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].id, "g");
        assert_eq!(parsed[0].position, "50%");
    }

    #[test]
    fn barrier_xml_references_views() {
        let emitted = barrier(
            "b",
            "end",
            &["a".to_string(), "c".to_string()],
        );
        assert!(emitted.contains("android:id=\"@+id/b\""));
        assert!(emitted.contains("app:barrierDirection=\"end\""));
        assert!(emitted.contains("app:constraint_referenced_ids=\"a,c\""));
    }

    #[test]
    fn barrier_offset_tracks_requested_edge() {
        let views = vec![
            ("a".to_string(), 10.0, 40.0),
            ("b".to_string(), 30.0, 90.0),
        ];
        assert_eq!(barrier_offset("end", &views), 90.0);
        assert_eq!(barrier_offset("start", &views), 10.0);
        assert_eq!(barrier_offset("top", &views), 10.0);
        assert_eq!(barrier_offset("bottom", &views), 90.0);
        assert_eq!(barrier_offset("end", &[]), 0.0);
    }

    #[test]
    fn constrain_without_margin() {
        assert_eq!(
            constrain("start", "g", None),
            "app:layout_constraintStart_toStartOf=\"@id/g\""
        );
    }

    #[test]
    fn constrain_with_margin() {
        assert_eq!(
            constrain("start", "g", Some(8.0)),
            "app:layout_constraintStart_toStartOf=\"@id/g\" app:layout_marginStart=\"8dp\""
        );
    }

    const LAYOUT: &str = r#"
        <androidx.constraintlayout.widget.ConstraintLayout>
            <androidx.constraintlayout.widget.Guideline
                android:id="@+id/guide"
                android:orientation="vertical"
                app:layout_constraintGuide_percent="0.5"/>
            <Button
                android:id="@+id/save"
                app:layout_constraintStart_toStartOf="@id/guide"/>
            <TextView
                android:id="@+id/label"
                app:layout_constraintEnd_toEndOf="@+id/guide"
                app:layout_constraintTop_toTopOf="parent"/>
            <!-- <Button android:id="@+id/old" app:layout_constraintStart_toStartOf="@id/guide"/> -->
        </androidx.constraintlayout.widget.ConstraintLayout>
    "#;

    fn pairs(items: &[(&str, &str)]) -> Vec<(String, String)> {
        items
            .iter()
            .map(|(view, attr)| (view.to_string(), attr.to_string()))
            .collect()
    }

    #[test]
    fn edit_barrier_rewrites_direction_and_references() {
        let text = barrier("b", "start", &["a".to_string()]);
        let edited = edit_barrier(
            &text,
            "@+id/b",
            "end",
            &["a".to_string(), "c".to_string()],
        )
        .expect("barrier exists");
        assert!(edited.contains("android:id=\"@+id/b\""));
        assert!(edited.contains("app:barrierDirection=\"end\""));
        assert!(edited.contains("app:constraint_referenced_ids=\"a,c\""));
        assert!(!edited.contains("app:barrierDirection=\"start\""));
    }

    #[test]
    fn edit_barrier_inserts_missing_attributes() {
        let text = r#"<androidx.constraintlayout.widget.Barrier android:id="@+id/b"/>"#;
        let edited = edit_barrier(text, "b", "top", &["x".to_string()]).expect("barrier exists");
        assert_eq!(
            edited,
            r#"<androidx.constraintlayout.widget.Barrier android:id="@+id/b" app:barrierDirection="top" app:constraint_referenced_ids="x"/>"#
        );
    }

    #[test]
    fn edit_barrier_ignores_comments_and_unknown_ids() {
        let text = r#"<!-- <androidx.constraintlayout.widget.Barrier android:id="@+id/b" app:barrierDirection="start" app:constraint_referenced_ids="a"/> -->"#;
        assert!(edit_barrier(text, "b", "end", &[]).is_none());
        assert!(edit_barrier(LAYOUT, "b", "end", &[]).is_none());
    }

    #[test]
    fn live_constraints_reports_children_in_document_order() {
        assert_eq!(
            live_constraints(LAYOUT, "guide"),
            pairs(&[
                ("save", "app:layout_constraintStart_toStartOf"),
                ("label", "app:layout_constraintEnd_toEndOf"),
            ])
        );
        assert_eq!(
            live_constraints(LAYOUT, "@+id/guide"),
            live_constraints(LAYOUT, "guide")
        );
    }

    #[test]
    fn live_constraints_skips_comments_and_other_targets() {
        assert!(live_constraints(LAYOUT, "other").is_empty());
        let commented = r#"<!-- <Button android:id="@+id/old" app:layout_constraintStart_toStartOf="@id/guide"/> -->"#;
        assert!(live_constraints(commented, "guide").is_empty());
    }

    #[test]
    fn sync_after_move_updates_position_and_keeps_constraints() {
        let moved = sync_after_move(LAYOUT, "guide", "20%");
        assert!(moved.contains("app:layout_constraintGuide_percent=\"0.2\""));
        assert!(!moved.contains("0.5"));
        assert!(moved.contains("app:layout_constraintStart_toStartOf=\"@id/guide\""));
        assert_eq!(
            live_constraints(&moved, "guide"),
            live_constraints(LAYOUT, "guide")
        );
        let parsed = parse(&moved);
        assert_eq!(parsed[0].id, "guide");
        assert_eq!(parsed[0].position, "20%");
        assert_eq!(parsed[0].orientation, "vertical");
    }

    #[test]
    fn sync_after_move_supports_dp_and_edge_pins() {
        let dp = sync_after_move(LAYOUT, "guide", "12dp");
        assert!(dp.contains("app:layout_constraintGuide_begin=\"12dp\""));
        assert_eq!(parse(&dp)[0].position, "12dp");

        let start = sync_after_move(LAYOUT, "guide", "start");
        assert!(start.contains("app:layout_constraintGuide_begin=\"0dp\""));
        assert_eq!(parse(&start)[0].position, "start");

        let end = sync_after_move(LAYOUT, "guide", "end");
        assert!(end.contains("app:layout_constraintGuide_end=\"0dp\""));
        assert_eq!(parse(&end)[0].position, "end");
    }

    #[test]
    fn sync_after_move_unknown_guideline_is_identity() {
        assert_eq!(sync_after_move(LAYOUT, "missing", "20%"), LAYOUT);
        let commented = r#"<!-- <androidx.constraintlayout.widget.Guideline android:id="@+id/guide" app:layout_constraintGuide_percent="0.5"/> -->"#;
        assert_eq!(sync_after_move(commented, "guide", "20%"), commented);
    }

    #[test]
    fn insert_guideline_places_the_helper_in_the_root() {
        let layout = "<androidx.constraintlayout.widget.ConstraintLayout>\n    <Button android:id=\"@+id/a\" />\n</androidx.constraintlayout.widget.ConstraintLayout>\n";
        let updated = insert_guideline(layout, &guide("50%"));
        assert_eq!(
            updated,
            "<androidx.constraintlayout.widget.ConstraintLayout>\n    <Button android:id=\"@+id/a\" />\n    <androidx.constraintlayout.widget.Guideline android:id=\"@+id/g\" android:orientation=\"vertical\" app:layout_constraintGuide_percent=\"0.5\"/>\n</androidx.constraintlayout.widget.ConstraintLayout>\n"
        );
        assert_eq!(parse(&updated).len(), 1);

        // CRLF documents keep their line ending; text without a root is identity.
        let crlf = "<Root>\r\n</Root>\r\n";
        assert!(insert_guideline(crlf, &guide("50%")).contains("/>\r\n</Root>"));
        assert_eq!(insert_guideline("no tags", &guide("50%")), "no tags");
    }

    #[test]
    fn constrain_view_anchors_a_real_child_to_the_guideline() {
        let updated =
            constrain_view(LAYOUT, "@+id/save", "start", "guide", Some(8.0)).expect("both exist");
        assert!(updated.contains("app:layout_marginStart=\"8dp\""), "{updated}");
        assert_eq!(
            live_constraints(&updated, "guide"),
            pairs(&[
                ("save", "app:layout_constraintStart_toStartOf"),
                ("label", "app:layout_constraintEnd_toEndOf"),
            ])
        );
        // Only the Button's tag gained the margin attribute.
        assert_eq!(updated.matches("app:layout_marginStart").count(), 1);
        assert_eq!(updated.matches("@+id/guide").count(), LAYOUT.matches("@+id/guide").count());
    }

    #[test]
    fn constrain_view_replaces_the_same_anchor_and_needs_both_elements() {
        let updated =
            constrain_view(LAYOUT, "label", "end", "guide", None).expect("both exist");
        assert!(updated.contains("app:layout_constraintEnd_toEndOf=\"@id/guide\""));
        assert!(!updated.contains("app:layout_constraintEnd_toEndOf=\"@+id/guide\""));

        assert_eq!(constrain_view(LAYOUT, "missing", "start", "guide", None), None);
        assert_eq!(constrain_view(LAYOUT, "save", "start", "missing", None), None);
        let commented = r#"<!-- <androidx.constraintlayout.widget.Guideline android:id="@+id/guide" app:layout_constraintGuide_percent="0.5"/> -->"#;
        assert_eq!(constrain_view(commented, "save", "start", "guide", None), None);
    }

    #[test]
    fn place_helper_then_constrain_children_to_it() {
        let layout = "<androidx.constraintlayout.widget.ConstraintLayout>\n    <Button android:id=\"@+id/save\" />\n</androidx.constraintlayout.widget.ConstraintLayout>";
        let with_guide = insert_guideline(layout, &guide("30%"));
        let constrained =
            constrain_view(&with_guide, "save", "start", "g", Some(16.0)).expect("helper exists");
        assert!(constrained.contains("app:layout_constraintStart_toStartOf=\"@id/g\""));
        assert!(constrained.contains("app:layout_marginStart=\"16dp\""));
        assert_eq!(
            live_constraints(&constrained, "g"),
            pairs(&[("save", "app:layout_constraintStart_toStartOf")])
        );
        // The helper is real XML, so it parses back with its position.
        assert_eq!(parse(&constrained)[0].position, "30%");
    }
}
