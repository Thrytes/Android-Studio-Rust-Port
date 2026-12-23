//! Per-monitor DPI adaptation (RS-767).
//!
//! A window dragged between displays keeps reporting physical pixels while the
//! scale factor changes underneath it. These helpers keep the two coordinate
//! spaces explicit: physical pixels are what the pointer and caret report,
//! logical pixels are what layout math uses. Each monitor also carries its
//! physical top-left origin so a point can be associated with the display it is
//! nearest to.
//!
//! Everything is std only and free of crate references, so the file can be
//! compiled and tested on its own as a crate root.

/// One display, with its DPI scale and physical top-left origin.
#[derive(Debug, Clone, PartialEq)]
pub struct Monitor {
    pub name: String,
    pub scale: f32,
    pub origin: (i32, i32),
}

/// Parse monitor descriptions such as `Monitor1 scale=1.5 origin=0,0`.
///
/// Malformed lines are skipped rather than failing the whole list: monitor
/// descriptions arrive from settings text where one stale entry should not
/// hide the other displays. The result is sorted by name so callers and logs
/// see a stable order regardless of input order.
pub fn parse(text: &str) -> Vec<Monitor> {
    let mut monitors: Vec<Monitor> = text.lines().filter_map(parse_line).collect();
    monitors.sort_by(|left, right| left.name.cmp(&right.name));
    monitors
}

/// Parse one monitor line, or return `None` when a required field is missing.
fn parse_line(line: &str) -> Option<Monitor> {
    let mut fields = line.split_whitespace();
    let name = fields.next()?.to_string();
    let mut scale = None;
    let mut origin = None;

    for field in fields {
        if let Some(value) = field.strip_prefix("scale=") {
            scale = value.parse().ok();
        } else if let Some(value) = field.strip_prefix("origin=") {
            origin = parse_origin(value);
        }
    }

    Some(Monitor {
        name,
        scale: scale?,
        origin: origin?,
    })
}

/// Parse an `x,y` origin pair.
fn parse_origin(value: &str) -> Option<(i32, i32)> {
    let (x, y) = value.split_once(',')?;
    Some((x.parse().ok()?, y.parse().ok()?))
}

/// Convert a physical point to logical coordinates, rounded for display.
pub fn to_logical(point: (f32, f32), monitor: &Monitor) -> (f32, f32) {
    let (x, y) = logical_unrounded(point, monitor);
    (round1(x), round1(y))
}

/// Convert a logical point to physical coordinates, rounded for display.
pub fn to_physical(point: (f32, f32), monitor: &Monitor) -> (f32, f32) {
    (
        round1(point.0 * monitor.scale),
        round1(point.1 * monitor.scale),
    )
}

/// Physical to logical without display rounding.
///
/// Hit testing uses this version: rounding a coordinate before comparing a
/// distance could turn a point that is still inside the one-pixel tolerance
/// into a false mismatch.
fn logical_unrounded(point: (f32, f32), monitor: &Monitor) -> (f32, f32) {
    (point.0 / monitor.scale, point.1 / monitor.scale)
}

/// Round to one decimal place, matching the precision exposed by the API.
fn round1(value: f32) -> f32 {
    (value * 10.0).round() / 10.0
}

/// Whether the caret and pointer are within one logical pixel of each other.
///
/// Both inputs are physical pixels from the same monitor, so converting both to
/// logical space makes the tolerance independent of the current DPI scale.
pub fn caret_aligned(caret_px: (f32, f32), pointer_px: (f32, f32), monitor: &Monitor) -> bool {
    let caret = logical_unrounded(caret_px, monitor);
    let pointer = logical_unrounded(pointer_px, monitor);
    let dx = caret.0 - pointer.0;
    let dy = caret.1 - pointer.1;
    dx * dx + dy * dy < 1.0
}

/// Pick the monitor whose origin is nearest to `point` by squared distance.
///
/// Nearest-origin selection still gives an answer in the gaps between displays
/// or when a point lands on an overlap, where a strict containment test would
/// return nothing. Squared distance avoids a square root for the comparison.
pub fn monitor_for(point: (f32, f32), monitors: &[Monitor]) -> Option<&Monitor> {
    let mut best = None;
    let mut best_distance = f32::INFINITY;

    for monitor in monitors {
        let dx = point.0 - monitor.origin.0 as f32;
        let dy = point.1 - monitor.origin.1 as f32;
        let distance = dx * dx + dy * dy;
        // Strictly closer keeps the first monitor on a tie, which makes the
        // result deterministic for mirrored or overlapping origins.
        if distance < best_distance {
            best = Some(monitor);
            best_distance = distance;
        }
    }

    best
}

/// One-line overview such as `2 monitor(s): 100%, 150%`.
pub fn summary(monitors: &[Monitor]) -> String {
    if monitors.is_empty() {
        return "0 monitor(s)".to_string();
    }

    let scales: Vec<String> = monitors
        .iter()
        .map(|monitor| format!("{}%", (monitor.scale * 100.0).round() as i32))
        .collect();
    format!("{} monitor(s): {}", monitors.len(), scales.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(name: &str, scale: f32, origin: (i32, i32)) -> Monitor {
        Monitor {
            name: name.to_string(),
            scale,
            origin,
        }
    }

    #[test]
    fn parse_two_monitors_sorted_by_name() {
        let parsed = parse(
            "Monitor2 scale=2.0 origin=1920,0\n\
             Monitor1 scale=1.5 origin=0,0\n",
        );

        assert_eq!(
            parsed,
            vec![
                monitor("Monitor1", 1.5, (0, 0)),
                monitor("Monitor2", 2.0, (1920, 0)),
            ]
        );
    }

    #[test]
    fn parse_empty_text_is_empty() {
        assert!(parse("").is_empty());
    }

    #[test]
    fn to_logical_at_one_and_a_half_scale() {
        let display = monitor("Laptop", 1.5, (0, 0));
        assert_eq!(to_logical((150.0, 75.0), &display), (100.0, 50.0));
    }

    #[test]
    fn to_physical_at_double_scale() {
        let display = monitor("External", 2.0, (0, 0));
        assert_eq!(to_physical((100.0, 50.0), &display), (200.0, 100.0));
    }

    #[test]
    fn physical_and_logical_roundtrip() {
        let display = monitor("Laptop", 1.25, (0, 0));
        let physical = (250.0, 125.0);
        assert_eq!(
            to_physical(to_logical(physical, &display), &display),
            physical
        );
    }

    #[test]
    fn caret_aligned_when_within_one_logical_pixel() {
        let display = monitor("Laptop", 1.5, (0, 0));
        assert!(caret_aligned((150.0, 150.0), (151.0, 150.5), &display));
    }

    #[test]
    fn caret_not_aligned_when_distance_is_one_logical_pixel() {
        let display = monitor("Laptop", 1.5, (0, 0));
        assert!(!caret_aligned((0.0, 0.0), (1.5, 0.0), &display));
    }

    #[test]
    fn monitor_for_picks_nearest_origin() {
        let monitors = vec![
            monitor("Left", 1.0, (0, 0)),
            monitor("Right", 1.5, (1920, 0)),
        ];
        assert_eq!(
            monitor_for((1900.0, 25.0), &monitors).unwrap().name,
            "Right"
        );
        assert_eq!(monitor_for((100.0, 25.0), &monitors).unwrap().name, "Left");
    }

    #[test]
    fn monitor_for_none_when_list_is_empty() {
        assert!(monitor_for((0.0, 0.0), &[]).is_none());
    }

    #[test]
    fn summary_lists_scales_as_percentages() {
        let monitors = vec![
            monitor("Main", 1.0, (0, 0)),
            monitor("Side", 1.5, (1920, 0)),
        ];
        assert_eq!(summary(&monitors), "2 monitor(s): 100%, 150%");
    }
}
