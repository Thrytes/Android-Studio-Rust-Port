//! ConstraintLayout editing: anchors, a tiny solver and a verifier.
//!
//! The visual layout editor lets the user drag a handle from one view side to
//! another; every drag becomes an [`Anchor`]. [`resolve`] turns that anchor
//! graph into concrete rectangles so the editor can draw the result, and
//! [`verify`] compares the solved geometry against what the editor expected.
//!
//! Everything here is `std` only, so the module can be compiled and tested on
//! its own as a crate root.

/// Axis-aligned rectangle in dp, in parent coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

/// One constraint between a side of `from` and a side of `to`.
///
/// Sides are `"start"`, `"end"`, `"top"`, `"bottom"` or `"baseline"`; `to` is
/// `"parent"` for the container itself. `margin` is the dp gap between the two
/// anchored sides.
#[derive(Debug, Clone, PartialEq)]
pub struct Anchor {
    pub from: String,
    pub side: String,
    pub to: String,
    pub to_side: String,
    pub margin: f32,
}

/// Parse ConstraintLayout attributes out of XML source.
///
/// Recognised attributes are `app:layout_constraint<Side>_to<ToSide>Of` and
/// `app:layout_margin<Side>`. The view id comes from `android:id="@+id/name"`
/// and stays current across lines, so a multi-line element keeps working.
/// XML comments are skipped, including comments that span lines.
pub fn parse_layout(text: &str) -> Vec<Anchor> {
    let mut anchors: Vec<Anchor> = Vec::new();
    // Margins are collected separately: an attribute may appear after the
    // constraint it belongs to, or on another line of the same element.
    let mut margins: Vec<(String, String, f32)> = Vec::new();
    let mut current_id: Option<String> = None;
    let mut in_comment = false;

    for raw_line in text.lines() {
        let line = strip_comment(raw_line, &mut in_comment);
        let attrs = attributes(&line);
        if let Some(id) = attrs
            .iter()
            .find(|(name, _)| *name == "android:id")
            .and_then(|(_, value)| view_id(value))
        {
            current_id = Some(id.to_string());
        }
        let from = match &current_id {
            Some(id) => id.clone(),
            // Constraints before the first id cannot belong to a view.
            None => continue,
        };
        for (name, value) in &attrs {
            if let Some(rest) = name.strip_prefix("app:layout_margin") {
                if let Some(side) = side_name(rest) {
                    if let Some(margin) = dp_value(value) {
                        margins.push((from.clone(), side.to_string(), margin));
                    }
                }
            } else if let Some(rest) = name.strip_prefix("app:layout_constraint") {
                if let Some((side, to_side)) = parse_constraint(rest) {
                    if let Some(to) = target(value) {
                        anchors.push(Anchor {
                            from: from.clone(),
                            side: side.to_string(),
                            to,
                            to_side: to_side.to_string(),
                            margin: 0.0,
                        });
                    }
                }
            }
        }
    }

    // Last margin wins, matching how a later XML attribute overrides an
    // earlier one for the same side.
    for anchor in &mut anchors {
        if let Some((_, _, margin)) = margins
            .iter()
            .rev()
            .find(|(id, side, _)| *id == anchor.from && *side == anchor.side)
        {
            anchor.margin = *margin;
        }
    }
    anchors
}

/// Solve anchors into rectangles.
///
/// `sizes` lists every view with its measured `(width, height)`; the result
/// keeps that order. Views start at `(0, 0)` with their own size. Parent
/// anchors pin a view to the container, then anchored sides follow the
/// referenced view. Because a chain may be longer than one pass, the whole
/// anchor list is re-applied until nothing changes, capped at 10 passes.
pub fn resolve(
    anchors: &[Anchor],
    sizes: &[(String, (f32, f32))],
    width: f32,
    height: f32,
) -> Vec<(String, Rect)> {
    let parent = Rect {
        left: 0.0,
        top: 0.0,
        right: width,
        bottom: height,
    };
    let mut solved: Vec<(String, Rect)> = sizes
        .iter()
        .map(|(id, (w, h))| {
            (
                id.clone(),
                Rect {
                    left: 0.0,
                    top: 0.0,
                    right: *w,
                    bottom: *h,
                },
            )
        })
        .collect();

    for _ in 0..10 {
        let mut changed = false;
        for anchor in anchors {
            let from = match solved.iter().position(|(id, _)| id == &anchor.from) {
                Some(index) => index,
                None => continue,
            };
            let target = if anchor.to == "parent" {
                parent
            } else {
                match solved.iter().find(|(id, _)| id == &anchor.to) {
                    Some((_, rect)) => *rect,
                    // Unknown target: the anchor is ignored, the view stays
                    // wherever the previous pass left it.
                    None => continue,
                }
            };
            let before = solved[from].1;
            apply_anchor(&mut solved[from].1, anchor, target);
            if solved[from].1 != before {
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    solved
}

/// Compare solved geometry with `expected`.
///
/// Returns one message per mismatched side, for example
/// `title: left 0 != 16 (margin)`, where the first number is the solved
/// position and the second the expected one. `tolerance` is in dp.
pub fn verify(
    anchors: &[Anchor],
    sizes: &[(String, (f32, f32))],
    expected: &[(String, Rect)],
    width: f32,
    height: f32,
    tolerance: f32,
) -> Vec<String> {
    let solved = resolve(anchors, sizes, width, height);
    let mut messages = Vec::new();
    for (id, want) in expected {
        let actual = match solved.iter().find(|(name, _)| name == id) {
            Some((_, rect)) => *rect,
            None => {
                messages.push(format!("{}: missing view", id));
                continue;
            }
        };
        let sides = [
            ("left", actual.left, want.left),
            ("top", actual.top, want.top),
            ("right", actual.right, want.right),
            ("bottom", actual.bottom, want.bottom),
        ];
        for (side, got, expected_pos) in sides {
            // Written as a negated `<=` so NaN is reported instead of passing.
            if !((got - expected_pos).abs() <= tolerance) {
                messages.push(format!(
                    "{}: {} {} != {} ({})",
                    id,
                    side,
                    got,
                    expected_pos,
                    reason(anchors, id, side)
                ));
            }
        }
    }
    messages
}

/// Human-readable anchor, e.g. `title.start -> parent.start (8)`.
pub fn anchor_label(anchor: &Anchor) -> String {
    format!(
        "{}.{} -> {}.{} ({})",
        anchor.from, anchor.side, anchor.to, anchor.to_side, anchor.margin
    )
}

/// Why a side ended up where it did: `margin`, `anchor` or `unanchored`.
fn reason(anchors: &[Anchor], id: &str, rect_side: &str) -> &'static str {
    // Rect sides are named left/right, anchors use start/end.
    let anchor_side = match rect_side {
        "left" => "start",
        "right" => "end",
        other => other,
    };
    match anchors
        .iter()
        .find(|anchor| anchor.from == id && anchor.side == anchor_side)
    {
        Some(anchor) if anchor.margin != 0.0 => "margin",
        Some(_) => "anchor",
        None => "unanchored",
    }
}

/// Apply one anchor to `rect`, keeping the view's size.
fn apply_anchor(rect: &mut Rect, anchor: &Anchor, target: Rect) {
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
    let edge = side_position(target, &anchor.to_side);
    match anchor.side.as_str() {
        "start" => {
            rect.left = edge + anchor.margin;
            rect.right = rect.left + width;
        }
        "end" => {
            rect.right = edge - anchor.margin;
            rect.left = rect.right - width;
        }
        "top" => {
            rect.top = edge + anchor.margin;
            rect.bottom = rect.top + height;
        }
        "bottom" => {
            rect.bottom = edge - anchor.margin;
            rect.top = rect.bottom - height;
        }
        // Baseline alignment needs font metrics we do not have. Aligning the
        // top edges keeps chains deterministic and is exact for equal views.
        _ => {
            rect.top = edge + anchor.margin;
            rect.bottom = rect.top + height;
        }
    }
}

/// Position of `side` on `rect`; baseline is approximated by the top edge.
fn side_position(rect: Rect, side: &str) -> f32 {
    match side {
        "start" => rect.left,
        "end" => rect.right,
        "top" => rect.top,
        "bottom" => rect.bottom,
        _ => rect.top,
    }
}

/// Remove XML comments from one line, carrying the open/closed state across
/// lines so `<!--` on one line and `-->` on the next are handled too.
fn strip_comment(line: &str, in_comment: &mut bool) -> String {
    let mut out = String::new();
    let mut rest = line;
    loop {
        if *in_comment {
            match rest.find("-->") {
                Some(pos) => {
                    rest = &rest[pos + 3..];
                    *in_comment = false;
                }
                None => break,
            }
        } else {
            match rest.find("<!--") {
                Some(pos) => {
                    out.push_str(&rest[..pos]);
                    rest = &rest[pos + 4..];
                    *in_comment = true;
                }
                None => {
                    out.push_str(rest);
                    break;
                }
            }
        }
    }
    out
}

/// Split a line into `(name, value)` attribute pairs.
///
/// This is deliberately not a full XML parser: it only needs to see the
/// attributes of a start tag, and tolerates tag names and `/>` tails.
fn attributes(line: &str) -> Vec<(&str, &str)> {
    let bytes = line.as_bytes();
    let mut attrs = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'=' {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        if bytes[i] != b'=' {
            // Tag name or self-closing tail, not an attribute.
            if i == start {
                i += 1;
            }
            continue;
        }
        let name = &line[start..i];
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let quote = bytes[i];
        if quote == b'"' || quote == b'\'' {
            i += 1;
            let value_start = i;
            while i < bytes.len() && bytes[i] != quote {
                i += 1;
            }
            attrs.push((name, &line[value_start..i]));
            if i < bytes.len() {
                i += 1;
            }
        } else {
            let value_start = i;
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            attrs.push((name, &line[value_start..i]));
        }
    }
    attrs
}

/// `@+id/title` or `@id/title` -> `title`.
fn view_id(raw: &str) -> Option<&str> {
    let raw = raw.trim();
    raw.strip_prefix("@+id/")
        .or_else(|| raw.strip_prefix("@id/"))
}

/// Anchor target: `parent` stays a keyword, ids lose their `@id/` prefix.
fn target(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw == "parent" {
        return Some("parent".to_string());
    }
    view_id(raw).map(str::to_string)
}

/// `Start` -> `start`, and the other ConstraintLayout side names.
fn side_name(raw: &str) -> Option<&'static str> {
    match raw.to_ascii_lowercase().as_str() {
        "start" => Some("start"),
        "end" => Some("end"),
        "top" => Some("top"),
        "bottom" => Some("bottom"),
        "baseline" => Some("baseline"),
        _ => None,
    }
}

/// `Start_toEndOf` -> `(start, end)`.
fn parse_constraint(rest: &str) -> Option<(&'static str, &'static str)> {
    let (from, to) = rest.split_once("_to")?;
    let to = to.strip_suffix("Of")?;
    Some((side_name(from)?, side_name(to)?))
}

/// Parse a dp dimension such as `8dp`; a bare number is accepted as dp too.
fn dp_value(raw: &str) -> Option<f32> {
    let raw = raw.trim();
    let number = raw
        .strip_suffix("dp")
        .or_else(|| raw.strip_suffix("dip"))
        .unwrap_or(raw);
    number.trim().parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size(id: &str, width: f32, height: f32) -> (String, (f32, f32)) {
        (id.to_string(), (width, height))
    }

    const LAYOUT: &str = r#"
<androidx.constraintlayout.widget.ConstraintLayout>
    <TextView
        android:id="@+id/title"
        app:layout_constraintStart_toStartOf="parent"
        app:layout_constraintTop_toTopOf="parent"
        app:layout_marginStart="8dp" />
    <TextView
        android:id="@+id/subtitle"
        app:layout_constraintStart_toEndOf="@id/title"
        app:layout_constraintTop_toBottomOf="@id/title"
        app:layout_marginTop="4dp" />
</androidx.constraintlayout.widget.ConstraintLayout>
"#;

    #[test]
    fn parse_two_constraints_with_margins() {
        let anchors = parse_layout(LAYOUT);
        assert_eq!(anchors.len(), 4);
        assert_eq!(
            anchors[0],
            Anchor {
                from: "title".into(),
                side: "start".into(),
                to: "parent".into(),
                to_side: "start".into(),
                margin: 8.0,
            }
        );
        assert_eq!(anchors[1].side, "top");
        assert_eq!(anchors[1].margin, 0.0);
        assert_eq!(
            anchors[2],
            Anchor {
                from: "subtitle".into(),
                side: "start".into(),
                to: "title".into(),
                to_side: "end".into(),
                margin: 0.0,
            }
        );
        assert_eq!(anchors[3].side, "top");
        assert_eq!(anchors[3].to_side, "bottom");
        assert_eq!(anchors[3].margin, 4.0);
    }

    #[test]
    fn parent_pinning_places_view() {
        let anchors = vec![
            Anchor {
                from: "box".into(),
                side: "start".into(),
                to: "parent".into(),
                to_side: "start".into(),
                margin: 10.0,
            },
            Anchor {
                from: "box".into(),
                side: "top".into(),
                to: "parent".into(),
                to_side: "top".into(),
                margin: 20.0,
            },
        ];
        let sizes = vec![size("box", 100.0, 50.0)];
        let solved = resolve(&anchors, &sizes, 360.0, 640.0);
        assert_eq!(
            solved[0].1,
            Rect {
                left: 10.0,
                top: 20.0,
                right: 110.0,
                bottom: 70.0,
            }
        );
    }

    #[test]
    fn chained_resolve_follows_reference() {
        // Child anchor first on purpose: the solver must iterate so the
        // chain settles even when the parent is pinned later in the list.
        let anchors = vec![
            Anchor {
                from: "subtitle".into(),
                side: "start".into(),
                to: "title".into(),
                to_side: "end".into(),
                margin: 8.0,
            },
            Anchor {
                from: "title".into(),
                side: "start".into(),
                to: "parent".into(),
                to_side: "start".into(),
                margin: 16.0,
            },
        ];
        let sizes = vec![size("title", 50.0, 20.0), size("subtitle", 40.0, 20.0)];
        let solved = resolve(&anchors, &sizes, 360.0, 640.0);
        let title = solved.iter().find(|(id, _)| id == "title").unwrap().1;
        let subtitle = solved.iter().find(|(id, _)| id == "subtitle").unwrap().1;
        assert_eq!(title.left, 16.0);
        assert_eq!(subtitle.left, title.right + 8.0);
    }

    #[test]
    fn margin_applied_to_end_anchor() {
        let anchors = vec![Anchor {
            from: "box".into(),
            side: "end".into(),
            to: "parent".into(),
            to_side: "end".into(),
            margin: 12.0,
        }];
        let sizes = vec![size("box", 40.0, 10.0)];
        let solved = resolve(&anchors, &sizes, 200.0, 100.0);
        assert_eq!(
            solved[0].1,
            Rect {
                left: 148.0,
                top: 0.0,
                right: 188.0,
                bottom: 10.0,
            }
        );
    }

    #[test]
    fn verify_reports_mismatch() {
        // Target is unknown, so the margin never gets applied.
        let anchors = vec![Anchor {
            from: "title".into(),
            side: "start".into(),
            to: "ghost".into(),
            to_side: "start".into(),
            margin: 16.0,
        }];
        let sizes = vec![size("title", 50.0, 20.0)];
        let expected = vec![(
            "title".to_string(),
            Rect {
                left: 16.0,
                top: 0.0,
                right: 50.0,
                bottom: 20.0,
            },
        )];
        let messages = verify(&anchors, &sizes, &expected, 360.0, 640.0, 0.5);
        assert_eq!(messages, vec!["title: left 0 != 16 (margin)".to_string()]);
    }

    #[test]
    fn verify_ok_is_empty() {
        let anchors = vec![Anchor {
            from: "title".into(),
            side: "start".into(),
            to: "parent".into(),
            to_side: "start".into(),
            margin: 16.0,
        }];
        let sizes = vec![size("title", 50.0, 20.0)];
        let expected = vec![(
            "title".to_string(),
            Rect {
                left: 16.0,
                top: 0.0,
                right: 66.0,
                bottom: 20.0,
            },
        )];
        assert!(verify(&anchors, &sizes, &expected, 360.0, 640.0, 0.5).is_empty());
    }

    #[test]
    fn label_reads_like_a_constraint() {
        let anchor = Anchor {
            from: "title".into(),
            side: "start".into(),
            to: "parent".into(),
            to_side: "start".into(),
            margin: 8.0,
        };
        assert_eq!(anchor_label(&anchor), "title.start -> parent.start (8)");
    }

    #[test]
    fn unknown_target_is_ignored() {
        let anchors = vec![Anchor {
            from: "box".into(),
            side: "start".into(),
            to: "ghost".into(),
            to_side: "start".into(),
            margin: 24.0,
        }];
        let sizes = vec![size("box", 30.0, 30.0)];
        let solved = resolve(&anchors, &sizes, 100.0, 100.0);
        assert_eq!(
            solved[0].1,
            Rect {
                left: 0.0,
                top: 0.0,
                right: 30.0,
                bottom: 30.0,
            }
        );
    }

    #[test]
    fn comments_are_skipped() {
        let layout = r#"
<TextView
    android:id="@+id/title"
    <!-- app:layout_constraintStart_toStartOf="parent" -->
    <!--
    app:layout_constraintEnd_toEndOf="parent"
    -->
    app:layout_constraintTop_toTopOf="parent" />
"#;
        let anchors = parse_layout(layout);
        assert_eq!(anchors.len(), 1);
        assert_eq!(anchors[0].side, "top");
    }
}
