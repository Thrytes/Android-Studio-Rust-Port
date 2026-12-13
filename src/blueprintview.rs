//! Blueprint view for the layout editor (RS-127).
//!
//! Blueprint mode shows structure instead of skin: an outline for every
//! placed view, the constraint lines the canvas draws for anchors, and a
//! compact count for the panel header. No rendered properties are emitted, so
//! the preview stays readable while a layout is being measured.
//!
//! All coordinates are in dp and the module is std only.

/// Label for the design panel's mode switch.
pub fn mode(blueprint: bool) -> &'static str {
    if blueprint {
        "blueprint"
    } else {
        "design"
    }
}

/// Outline elements for `placed` views, one XML line per view.
///
/// `placed` entries are `(id, x, y, width, height)` in dp. Only geometry is
/// emitted: no background, text or other rendered properties, which is
/// exactly what blueprint mode shows. The id goes in an attribute rather than
/// the tag name so ids with spaces or punctuation still produce valid XML.
pub fn bounds_xml(placed: &[(String, f32, f32, f32, f32)]) -> Vec<String> {
    placed
        .iter()
        .map(|(id, x, y, width, height)| {
            format!(
                "<view id=\"{}\" x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" />",
                escape(id),
                number(*x),
                number(*y),
                number(*width),
                number(*height)
            )
        })
        .collect()
}

/// Constraint lines for the blueprint canvas.
///
/// `anchors` entries are `(view id, anchor side, resolved position)` in dp.
/// The line names the anchor and its position so overlapping constraints stay
/// distinguishable even though only one end of the constraint is known.
pub fn constraint_lines(anchors: &[(String, String, f32)]) -> Vec<String> {
    anchors
        .iter()
        .map(|(view, side, at)| format!("{view}.{side} @ {}dp", number(*at)))
        .collect()
}

/// One-line status for the blueprint panel header.
///
/// [`bounds_xml`] emits lines starting with `<view ` and
/// [`constraint_lines`] emits `view.side @ n`, so the prefix is enough to
/// split the two kinds without another type.
pub fn summary(lines: &[String]) -> String {
    if lines.is_empty() {
        return "blueprint: empty".to_string();
    }
    let bounds = lines
        .iter()
        .filter(|line| line.starts_with("<view "))
        .count();
    let constraints = lines.len() - bounds;
    format!(
        "blueprint: {bounds} bound{}, {constraints} constraint{}",
        plural(bounds),
        plural(constraints)
    )
}

/// Suffix for a count, so `1 bound` does not read `1 bounds`.
fn plural(count: usize) -> &'static str {
    if count == 1 {
        ""
    } else {
        "s"
    }
}

/// Escape text for a double-quoted XML attribute.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

/// Format a dp value without a trailing `.0`, hiding f32 noise.
fn number(value: f32) -> String {
    let rounded = (value * 10.0).round() / 10.0;
    format!("{rounded}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placed(name: &str, x: f32, y: f32, width: f32, height: f32) -> (String, f32, f32, f32, f32) {
        (name.to_string(), x, y, width, height)
    }

    #[test]
    fn mode_labels_the_switch() {
        assert_eq!(mode(true), "blueprint");
        assert_eq!(mode(false), "design");
    }

    #[test]
    fn bounds_xml_contains_geometry_only() {
        let placed = vec![placed("header", 0.0, 8.0, 360.0, 56.5)];
        assert_eq!(
            bounds_xml(&placed),
            vec![
                "<view id=\"header\" x=\"0\" y=\"8\" width=\"360\" height=\"56.5\" />".to_string()
            ]
        );
    }

    #[test]
    fn bounds_xml_escapes_ids() {
        let placed = vec![placed("a\"b&c<d", 0.0, 0.0, 10.0, 10.0)];
        let line = &bounds_xml(&placed)[0];
        assert!(line.contains("id=\"a&quot;b&amp;c&lt;d\""));
        assert!(!line.contains("a\"b"));
    }

    #[test]
    fn constraint_lines_name_each_anchor() {
        let anchors = vec![
            ("button".to_string(), "start".to_string(), 16.0),
            ("button".to_string(), "top".to_string(), 8.5),
        ];
        assert_eq!(
            constraint_lines(&anchors),
            vec![
                "button.start @ 16dp".to_string(),
                "button.top @ 8.5dp".to_string(),
            ]
        );
    }

    #[test]
    fn summary_counts_bounds_and_constraints() {
        let lines = vec![
            "<view id=\"a\" x=\"0\" y=\"0\" width=\"1\" height=\"1\" />".to_string(),
            "<view id=\"b\" x=\"0\" y=\"0\" width=\"1\" height=\"1\" />".to_string(),
            "a.start @ 16dp".to_string(),
        ];
        assert_eq!(summary(&lines), "blueprint: 2 bounds, 1 constraint");
    }

    #[test]
    fn empty_blueprint_has_its_own_label() {
        assert_eq!(summary(&[]), "blueprint: empty");
    }
}
