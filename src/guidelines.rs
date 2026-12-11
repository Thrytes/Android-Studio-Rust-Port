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
}
