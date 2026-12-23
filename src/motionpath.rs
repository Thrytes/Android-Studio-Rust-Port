//! Motion path key positions: move a path key off the straight line and
//! verify the animated view passes through the new location.
//!
//! A motion scene animates a view from a start point to an end point with
//! `<KeyFrame>` entries at percentage positions. This module reads those keys,
//! interpolates the view position between them, and proves that a key was
//! actually visited. It is std-only on purpose: a tiny attribute reader stands
//! in for an XML dependency, so the module compiles as its own crate root.

/// One path key: where the animated view is at a given frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Key {
    pub position: (f32, f32),
    pub frame: u64,
}

/// Parse `<KeyFrame>` elements from a motion scene.
///
/// `framePosition` is the percentage along the path; `percentX`/`percentY` are
/// the key's position. Entries missing any of the three attributes (or
/// carrying unparseable numbers) are skipped rather than poisoning the
/// timeline, and the result is sorted by frame so callers can interpolate
/// directly.
pub fn parse(text: &str) -> Vec<Key> {
    let mut keys = Vec::new();
    for tag in key_frame_tags(text) {
        let Some(frame) =
            attr(tag, "framePosition").and_then(|value| value.trim().parse::<u64>().ok())
        else {
            continue;
        };
        let (Some(x), Some(y)) = (
            attr(tag, "percentX").and_then(parse_number),
            attr(tag, "percentY").and_then(parse_number),
        ) else {
            continue;
        };
        keys.push(Key {
            position: (x, y),
            frame,
        });
    }
    keys.sort_by_key(|key| key.frame);
    keys
}

/// Position of the animated view at `frame` (0..=100).
///
/// The timeline is the start point at frame 0, every key, and the end point at
/// frame 100. Frames outside that range clamp to the nearest end, and keys
/// outside it clamp to the boundary, so a bad key cannot stretch the path
/// beyond the view's travel. Each coordinate is rounded to three decimals.
pub fn path(start: (f32, f32), end: (f32, f32), keys: &[Key], frame: u64) -> (f32, f32) {
    let mut stops: Vec<(u64, (f32, f32))> = Vec::with_capacity(keys.len() + 2);
    stops.push((0, start));
    for key in keys {
        stops.push((key.frame.clamp(0, 100), key.position));
    }
    stops.push((100, end));
    // Stable sort keeps start first at frame 0 and end last at frame 100.
    stops.sort_by_key(|(frame, _)| *frame);

    let frame = frame.clamp(0, 100);
    for pair in stops.windows(2) {
        let (a_frame, a) = pair[0];
        let (b_frame, b) = pair[1];
        if frame < a_frame || frame > b_frame {
            continue;
        }
        // Landing exactly on a stop returns it untouched apart from rounding.
        if frame == b_frame || a_frame == b_frame {
            return round_position(b);
        }
        let t = (frame - a_frame) as f32 / (b_frame - a_frame) as f32;
        return (round3(a.0 + (b.0 - a.0) * t), round3(a.1 + (b.1 - a.1) * t));
    }
    // Only reachable with an empty timeline, where end is both stops.
    round_position(end)
}

/// Whether any key lies within `tolerance` of `point`.
pub fn passes_through(keys: &[Key], point: (f32, f32), tolerance: f32) -> bool {
    keys.iter()
        .any(|key| distance(key.position, point) <= tolerance)
}

/// Whether the interpolated path visits `point` at one of `steps + 1` frames.
///
/// This checks the animation, not the keys: a key that was moved off the
/// straight line is reached when the path bends through it. Frames are sampled
/// evenly over 0..=100 and compared with the same tolerance rule as
/// [`passes_through`].
pub fn path_passes_through(
    start: (f32, f32),
    end: (f32, f32),
    keys: &[Key],
    point: (f32, f32),
    tolerance: f32,
    steps: u32,
) -> bool {
    let frames = if steps == 0 {
        vec![0u64]
    } else {
        (0..=steps)
            .map(|step| (step as f32 / steps as f32 * 100.0).round() as u64)
            .collect()
    };
    frames
        .into_iter()
        .any(|frame| distance(path(start, end, keys, frame), point) <= tolerance)
}

/// Whether `key` sits off the straight segment from `start` to `end`.
///
/// The threshold is 0.01, roughly a pixel at normal densities, so float noise
/// from interpolation does not flag a key that is visually on the line.
pub fn is_off_line(start: (f32, f32), end: (f32, f32), key: &Key) -> bool {
    segment_distance(start, end, key.position) > 0.01
}

/// One-line key list, for a motion editor header or test assertion.
pub fn summary(keys: &[Key]) -> String {
    let mut text = format!("{} keyframe(s):", keys.len());
    for (index, key) in keys.iter().enumerate() {
        if index > 0 {
            text.push(',');
        }
        text.push_str(&format!(
            " {} at ({}, {})",
            key.frame,
            format_coord(key.position.0),
            format_coord(key.position.1)
        ));
    }
    text
}

/// Inner text of every `<KeyFrame ...>` start tag.
fn key_frame_tags(text: &str) -> Vec<&str> {
    const OPEN: &str = "<KeyFrame";
    let mut tags = Vec::new();
    let mut rest = text;
    while let Some(position) = rest.find(OPEN) {
        let after = &rest[position + OPEN.len()..];
        // Find the closing '>' without being fooled by quoted attribute values.
        let mut quote = None;
        let mut end = after.len();
        for (index, c) in after.char_indices() {
            match quote {
                Some(open) => {
                    if c == open {
                        quote = None;
                    }
                }
                None => match c {
                    '"' | '\'' => quote = Some(c),
                    '>' => {
                        end = index;
                        break;
                    }
                    _ => {}
                },
            }
        }
        tags.push(&after[..end]);
        rest = &after[(end + 1).min(after.len())..];
    }
    tags
}

/// Look up an attribute value by its (optionally namespaced) name.
///
/// `motion:framePosition` and `framePosition` both match, but a name embedded
/// in a longer attribute (`keyframePosition`) does not.
fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = tag;
    loop {
        let index = rest.find(name)?;
        let before = &rest[..index];
        let after = &rest[index + name.len()..];
        let boundary =
            before.is_empty() || before.ends_with(|c: char| c.is_whitespace() || c == ':');
        let after_trimmed = after.trim_start();
        if boundary && after_trimmed.starts_with('=') {
            let value_part = after_trimmed[1..].trim_start();
            let quote = value_part.chars().next()?;
            if quote == '"' || quote == '\'' {
                let value = &value_part[1..];
                if let Some(end) = value.find(quote) {
                    return Some(&value[..end]);
                }
            }
        }
        rest = after;
    }
}

/// Parse a finite coordinate; rejects NaN/inf and malformed text.
fn parse_number(text: &str) -> Option<f32> {
    let value: f32 = text.trim().parse().ok()?;
    value.is_finite().then_some(value)
}

/// Euclidean distance between two points.
fn distance(a: (f32, f32), b: (f32, f32)) -> f32 {
    let dx = a.0 - b.0;
    let dy = a.1 - b.1;
    (dx * dx + dy * dy).sqrt()
}

/// Shortest distance from `point` to the segment, not the infinite line.
fn segment_distance(start: (f32, f32), end: (f32, f32), point: (f32, f32)) -> f32 {
    let dx = end.0 - start.0;
    let dy = end.1 - start.1;
    let length_sq = dx * dx + dy * dy;
    // A zero-length segment is just a point.
    if length_sq == 0.0 {
        return distance(start, point);
    }
    let t = (((point.0 - start.0) * dx + (point.1 - start.1) * dy) / length_sq).clamp(0.0, 1.0);
    distance((start.0 + dx * t, start.1 + dy * t), point)
}

/// Round both coordinates to the preview's displayed precision.
fn round_position(position: (f32, f32)) -> (f32, f32) {
    (round3(position.0), round3(position.1))
}

/// Round to three decimals.
fn round3(value: f32) -> f32 {
    (value * 1000.0).round() / 1000.0
}

/// Render a coordinate with up to three decimals, trailing zeros trimmed.
fn format_coord(value: f32) -> String {
    if !value.is_finite() {
        // A non-finite coordinate has no useful display; keep the text valid.
        return "0".to_string();
    }
    let mut text = format!("{value:.3}");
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

#[cfg(test)]
mod tests {
    use super::*;

    fn key(position: (f32, f32), frame: u64) -> Key {
        Key { position, frame }
    }

    const SCENE: &str = r#"<MotionScene>
        <Transition motion:constraintSetStart="@id/start" motion:constraintSetEnd="@id/end">
            <KeyFrame motion:framePosition="50" android:percentX="0.3" android:percentY="0.8"/>
            <KeyFrame motion:framePosition="20" android:percentX="0.1" android:percentY="0.2"/>
        </Transition>
    </MotionScene>"#;

    #[test]
    fn parses_two_sorted() {
        assert_eq!(parse(SCENE), vec![key((0.1, 0.2), 20), key((0.3, 0.8), 50)]);
    }

    #[test]
    fn parses_empty() {
        assert!(parse("").is_empty());
        assert!(parse("<MotionScene></MotionScene>").is_empty());
    }

    #[test]
    fn path_at_key_frame_equals_key() {
        let keys = vec![key((0.3, 0.8), 50)];
        assert_eq!(path((0.0, 0.0), (1.0, 1.0), &keys, 50), (0.3, 0.8));
    }

    #[test]
    fn path_between_keys_interpolates() {
        let keys = vec![key((0.5, 0.0), 25), key((0.5, 0.5), 75)];
        // Frame 50 is halfway between the two keys.
        assert_eq!(path((0.0, 0.0), (1.0, 1.0), &keys, 50), (0.5, 0.25));
    }

    #[test]
    fn path_clamps_beyond_last_key() {
        let keys = vec![key((0.2, 0.4), 30)];
        assert_eq!(path((0.0, 0.0), (1.0, 1.0), &keys, 250), (1.0, 1.0));
    }

    #[test]
    fn path_clamps_key_outside_range() {
        // A key past frame 100 is pinned to the end instead of stretching the path.
        let keys = vec![key((0.9, 0.9), 150)];
        assert_eq!(path((0.0, 0.0), (1.0, 1.0), &keys, 100), (0.9, 0.9));
    }

    #[test]
    fn detects_off_line_keys() {
        let start = (0.0, 0.0);
        let end = (1.0, 1.0);
        assert!(!is_off_line(start, end, &key((0.5, 0.5), 50)));
        assert!(is_off_line(start, end, &key((0.5, 0.6), 50)));
        // Collinear but past the end is still off the *segment*.
        assert!(is_off_line(start, end, &key((2.0, 2.0), 100)));
    }

    #[test]
    fn passes_through_near_key() {
        let keys = vec![key((0.3, 0.8), 50)];
        assert!(passes_through(&keys, (0.31, 0.79), 0.05));
        assert!(!passes_through(&keys, (0.5, 0.5), 0.05));
    }

    #[test]
    fn path_visits_a_moved_key() {
        let start = (0.0, 0.0);
        let end = (1.0, 1.0);
        let straight = vec![key((0.5, 0.5), 50)];
        assert!(path_passes_through(
            start,
            end,
            &straight,
            (0.5, 0.5),
            0.01,
            100
        ));
        // Moving the key bends the path: the new point is visited, the old one
        // is no longer within tolerance.
        let moved = vec![key((0.5, 0.8), 50)];
        assert!(path_passes_through(
            start,
            end,
            &moved,
            (0.5, 0.8),
            0.01,
            100
        ));
        assert!(!path_passes_through(
            start,
            end,
            &moved,
            (0.5, 0.5),
            0.01,
            100
        ));
        // Zero steps samples only frame 0.
        assert!(path_passes_through(start, end, &[], start, 0.01, 0));
        assert!(!path_passes_through(start, end, &[], end, 0.01, 0));
    }

    #[test]
    fn summarizes_keys() {
        let keys = vec![key((0.3, 0.8), 50), key((1.0, 0.25), 100)];
        assert_eq!(
            summary(&keys),
            "2 keyframe(s): 50 at (0.3, 0.8), 100 at (1, 0.25)"
        );
        assert_eq!(summary(&[]), "0 keyframe(s):");
    }

    #[test]
    fn skips_malformed_lines() {
        let text = r#"<KeyFrame motion:framePosition="50" android:percentX="0.3" android:percentY="0.8"/>
            <KeyFrame motion:framePosition="bad" android:percentX="0.1" android:percentY="0.2"/>
            <KeyFrame motion:framePosition="70" android:percentX="nope" android:percentY="0.2"/>
            <KeyFrame motion:framePosition="80" android:percentX="0.4"/>"#;
        assert_eq!(parse(text), vec![key((0.3, 0.8), 50)]);
    }
}
