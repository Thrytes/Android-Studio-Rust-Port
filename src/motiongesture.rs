//! Motion gesture bindings (RS-783).
//!
//! A swipe transition binds a drag direction to the anchor view that receives
//! the gesture and the target view the gesture moves toward. This module parses
//! the `OnSwipe` lines from a motion scene, classifies a raw drag vector, checks
//! whether a drag completes a binding, and plans the `input swipe` commands
//! that replay it on the fixture view.
//!
//! The target id is only a label here: a standalone module has no layout to
//! resolve ids to coordinates, so [`plan`] uses the fixture view's fixed
//! geometry plus the drag direction. Everything is std only and free of crate
//! references, so this file can be compiled and tested on its own as a crate
//! root.

/// Shortest drag, in pixels, that counts as completing a swipe.
const MIN_DISTANCE: f32 = 50.0;

/// Fixture screen and anchor view used by [`plan`], in device pixels.
const SCREEN_W: i32 = 1080;
const SCREEN_H: i32 = 1920;
const ANCHOR_W: i32 = 540;
const ANCHOR_H: i32 = 960;

/// Press duration for the down command, in milliseconds.
const DOWN_MS: i32 = 120;

/// Drag duration for the move command, in milliseconds.
const DRAG_MS: i32 = 300;

/// The swipe directions the catalog knows, in summary order.
const DIRECTIONS: [&str; 4] = ["left", "right", "up", "down"];

/// One `OnSwipe` binding: drag `direction` on `anchor` toward `target`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Swipe {
    /// `left`, `right`, `up` or `down`.
    pub direction: String,
    /// View id that receives the gesture, such as `@id/view`.
    pub anchor: String,
    /// View id the gesture moves toward, such as `@id/end`.
    pub target: String,
}

/// Read every `OnSwipe` binding in a motion scene, sorted by anchor.
///
/// Lines without an anchor or with an unknown drag direction cannot describe a
/// swipe and are skipped. The target is informational, so a binding without one
/// still parses with an empty target.
pub fn parse(text: &str) -> Vec<Swipe> {
    let mut swipes = Vec::new();
    for line in text.lines() {
        if !line.contains("OnSwipe") {
            continue;
        }
        let Some(anchor) = attribute(line, "motion:touchAnchorId") else {
            continue;
        };
        let Some(direction) =
            attribute(line, "motion:dragDirection").and_then(direction_name)
        else {
            continue;
        };
        let target = attribute(line, "motion:targetId").unwrap_or("");
        swipes.push(Swipe {
            direction: direction.to_string(),
            anchor: anchor.to_string(),
            target: target.to_string(),
        });
    }
    // Scene order is authoring order; anchor order makes plans reproducible.
    swipes.sort_by(|a, b| a.anchor.cmp(&b.anchor));
    swipes
}

/// Dominant axis and sign of a drag vector.
///
/// Screen coordinates grow downward, so a positive y is a downward drag. An
/// exact diagonal keeps the horizontal axis, giving one stable answer instead
/// of flip-flopping on float noise. A zero vector has no direction.
pub fn direction_of(drag: (f32, f32)) -> &'static str {
    let (dx, dy) = drag;
    if dx == 0.0 && dy == 0.0 {
        return "none";
    }
    if dx.abs() >= dy.abs() {
        if dx > 0.0 {
            "right"
        } else {
            "left"
        }
    } else if dy > 0.0 {
        "down"
    } else {
        "up"
    }
}

/// Whether `drag` completes `swipe`.
///
/// The direction must match the binding, and the drag must travel at least
/// [`MIN_DISTANCE`]. The magnitude is the full length of the vector, so a
/// diagonal drag counts all of its travel rather than one axis.
pub fn complete(swipe: &Swipe, drag: (f32, f32)) -> bool {
    replay(swipe, drag).is_ok()
}

/// Replay check for one binding: the commands when `drag` completes it.
///
/// A wrong direction or a short drag is returned as a message naming the
/// cause, so the inspector can explain why the gesture did not fire instead
/// of only showing that nothing happened.
pub fn replay(swipe: &Swipe, drag: (f32, f32)) -> Result<Vec<String>, String> {
    let direction = direction_of(drag);
    if swipe.direction != direction {
        return Err(format!(
            "dragged {direction}, but {} is bound to {}",
            swipe.anchor, swipe.direction
        ));
    }
    if magnitude(drag) < MIN_DISTANCE {
        return Err(format!(
            "drag of {} px is shorter than {MIN_DISTANCE} px",
            magnitude(drag)
        ));
    }
    Ok(plan(swipe))
}

/// Two `input swipe` commands replaying `swipe` on the fixture view.
///
/// The first command is a zero-length swipe, which presses the finger down on
/// the anchor edge opposite the drag. The second crosses the anchor toward the
/// target. The fixture geometry is fixed, so only the direction changes the
/// coordinates.
pub fn plan(swipe: &Swipe) -> Vec<String> {
    let (start_x, start_y, end_x, end_y) = drag_path(&swipe.direction);
    vec![
        // Put the finger down first so the drag starts from a known edge.
        swipe_command(start_x, start_y, start_x, start_y, DOWN_MS),
        // Then move across the anchor toward the target view.
        swipe_command(start_x, start_y, end_x, end_y, DRAG_MS),
    ]
}

/// `N swipe(s): left 1, right 1` for a set of bindings.
///
/// Known directions are listed in catalog order; anything else is grouped as
/// `other` after them so the counts still add up to the total.
pub fn summary(swipes: &[Swipe]) -> String {
    let mut parts = Vec::new();
    for direction in DIRECTIONS {
        let count = swipes
            .iter()
            .filter(|swipe| swipe.direction == direction)
            .count();
        if count > 0 {
            parts.push(format!("{direction} {count}"));
        }
    }
    let other = swipes
        .iter()
        .filter(|swipe| !DIRECTIONS.contains(&swipe.direction.as_str()))
        .count();
    if other > 0 {
        parts.push(format!("other {other}"));
    }

    let list = parts.join(", ");
    if list.is_empty() {
        format!("{} swipe(s):", swipes.len())
    } else {
        format!("{} swipe(s): {list}", swipes.len())
    }
}

/// Map an Android drag direction attribute to a swipe direction.
fn direction_name(drag: &str) -> Option<&'static str> {
    match drag {
        "dragLeft" => Some("left"),
        "dragRight" => Some("right"),
        "dragUp" => Some("up"),
        "dragDown" => Some("down"),
        _ => None,
    }
}

/// Value of `name="..."` on a scene line.
fn attribute<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let start = line.find(name)? + name.len();
    let rest = line[start..].strip_prefix("=\"")?;
    let end = rest.find('"')?;
    Some(&rest[..end])
}

/// Euclidean length of a drag vector.
fn magnitude((dx, dy): (f32, f32)) -> f32 {
    (dx * dx + dy * dy).sqrt()
}

/// Start at the anchor edge opposite the drag and end at the far edge.
fn drag_path(direction: &str) -> (i32, i32, i32, i32) {
    let cx = SCREEN_W / 2;
    let cy = SCREEN_H / 2;
    let half_w = ANCHOR_W / 2;
    let half_h = ANCHOR_H / 2;
    match direction {
        // Dragging left starts at the right edge and ends at the left edge.
        "left" => (cx + half_w, cy, cx - half_w, cy),
        "right" => (cx - half_w, cy, cx + half_w, cy),
        "up" => (cx, cy + half_h, cx, cy - half_h),
        "down" => (cx, cy - half_h, cx, cy + half_h),
        // An unknown direction has no edge to start from; stay at the center.
        _ => (cx, cy, cx, cy),
    }
}

/// One `input swipe x1 y1 x2 y2 duration` command.
fn swipe_command(x1: i32, y1: i32, x2: i32, y2: i32, duration_ms: i32) -> String {
    format!("input swipe {x1} {y1} {x2} {y2} {duration_ms}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn swipe(direction: &str, anchor: &str, target: &str) -> Swipe {
        Swipe {
            direction: direction.to_string(),
            anchor: anchor.to_string(),
            target: target.to_string(),
        }
    }

    #[test]
    fn parse_reads_two_bindings_sorted_by_anchor() {
        let text = concat!(
            "<OnSwipe motion:touchAnchorId=\"@id/end\" motion:dragDirection=\"dragRight\" motion:targetId=\"@id/start\"/>\n",
            "<OnSwipe motion:touchAnchorId=\"@id/start\" motion:dragDirection=\"dragLeft\" motion:targetId=\"@id/end\"/>",
        );
        // Anchor order, not scene order: "@id/end" sorts before "@id/start".
        assert_eq!(
            parse(text),
            vec![
                swipe("right", "@id/end", "@id/start"),
                swipe("left", "@id/start", "@id/end"),
            ]
        );
    }

    #[test]
    fn parse_maps_every_drag_direction() {
        let text = concat!(
            "<OnSwipe motion:touchAnchorId=\"@id/a\" motion:dragDirection=\"dragLeft\" motion:targetId=\"@id/z\"/>\n",
            "<OnSwipe motion:touchAnchorId=\"@id/b\" motion:dragDirection=\"dragRight\" motion:targetId=\"@id/z\"/>\n",
            "<OnSwipe motion:touchAnchorId=\"@id/c\" motion:dragDirection=\"dragUp\" motion:targetId=\"@id/z\"/>\n",
            "<OnSwipe motion:touchAnchorId=\"@id/d\" motion:dragDirection=\"dragDown\" motion:targetId=\"@id/z\"/>",
        );
        let directions: Vec<String> = parse(text)
            .into_iter()
            .map(|parsed| parsed.direction)
            .collect();
        assert_eq!(directions, ["left", "right", "up", "down"]);
    }

    #[test]
    fn direction_of_picks_dominant_axis_and_sign() {
        assert_eq!(direction_of((-80.0, 10.0)), "left");
        assert_eq!(direction_of((80.0, 10.0)), "right");
        assert_eq!(direction_of((10.0, -80.0)), "up");
        assert_eq!(direction_of((10.0, 80.0)), "down");
    }

    #[test]
    fn direction_of_zero_is_none() {
        assert_eq!(direction_of((0.0, 0.0)), "none");
    }

    #[test]
    fn complete_requires_the_bound_direction() {
        let left = swipe("left", "@id/view", "@id/end");
        assert!(complete(&left, (-80.0, 0.0)));
        assert!(!complete(&left, (80.0, 0.0)));

        let up = swipe("up", "@id/view", "@id/end");
        assert!(complete(&up, (0.0, -80.0)));
        assert!(!complete(&up, (0.0, 80.0)));
    }

    #[test]
    fn complete_rejects_short_drags() {
        let left = swipe("left", "@id/view", "@id/end");
        // 49 px is below the 50 px threshold even though the direction is right.
        assert!(!complete(&left, (-49.0, 0.0)));
        assert!(complete(&left, (-50.0, 0.0)));
    }

    #[test]
    fn plan_presses_anchor_edge_then_drags_toward_target() {
        assert_eq!(
            plan(&swipe("left", "@id/view", "@id/end")),
            vec![
                "input swipe 810 960 810 960 120",
                "input swipe 810 960 270 960 300",
            ]
        );
    }

    #[test]
    fn replay_explains_why_a_gesture_does_not_fire() {
        let left = swipe("left", "@id/view", "@id/end");
        assert_eq!(replay(&left, (-80.0, 0.0)).unwrap(), plan(&left));
        assert_eq!(
            replay(&left, (80.0, 0.0)).unwrap_err(),
            "dragged right, but @id/view is bound to left"
        );
        assert_eq!(
            replay(&left, (-20.0, 0.0)).unwrap_err(),
            "drag of 20 px is shorter than 50 px"
        );
    }

    #[test]
    fn summary_counts_by_direction() {
        let swipes = vec![
            swipe("left", "@id/a", "@id/b"),
            swipe("right", "@id/b", "@id/c"),
        ];
        assert_eq!(summary(&swipes), "2 swipe(s): left 1, right 1");
    }

    #[test]
    fn empty_text_has_no_bindings() {
        assert!(parse("").is_empty());
        assert_eq!(summary(&[]), "0 swipe(s):");
    }
}
