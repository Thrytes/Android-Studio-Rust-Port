//! Motion easing curves for transition fixtures (RS-793).
//!
//! Android motion XML can express easing two ways: a literal transition
//! easing (`app:transitionEasing="easeInOut"`) or an interpolator resource
//! (`app:interpolator="@android:anim/accelerate_decelerate_interpolator"`).
//! This module normalises both spellings to the four kinds the editor knows,
//! evaluates the curve, and samples intermediate progress for a fixture.
//!
//! Everything is std only and free of crate references, so this file can be
//! compiled and tested on its own as a crate root.

/// Parse easing declarations out of motion XML, one entry per matched line.
///
/// Both `app:transitionEasing="..."` and `app:interpolator="..."` are
/// accepted; returned line numbers are 1-based so they line up with an editor
/// gutter. Lines without a recognised easing are skipped so one unknown value
/// does not hide the rest of the file.
pub fn parse(text: &str) -> Vec<(u64, String)> {
    let mut kinds = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let kind = attr_value(line, "transitionEasing")
            .and_then(kind_from_name)
            .or_else(|| attr_value(line, "interpolator").and_then(kind_from_name));
        if let Some(kind) = kind {
            kinds.push((index as u64 + 1, kind));
        }
    }
    kinds
}

/// Evaluate an easing curve at normalised time `t`.
///
/// `t` is clamped to 0..=1 (NaN reads as the start), unknown kinds fall back
/// to linear motion, and the result is rounded to three decimals so fixture
/// assertions stay stable across float noise.
pub fn ease(kind: &str, t: f32) -> f32 {
    let t = if t.is_nan() { 0.0 } else { t.clamp(0.0, 1.0) };
    let eased = match kind {
        "easeIn" => t * t,
        "easeOut" => 1.0 - (1.0 - t) * (1.0 - t),
        // Smoothstep: starts and ends flat, exactly 0.5 at the midpoint.
        "easeInOut" => t * t * (3.0 - 2.0 * t),
        _ => t,
    };
    three_decimals(eased)
}

/// `steps + 1` samples of a curve from t=0 to t=1, as `(t, eased)` points.
pub fn progress(kind: &str, steps: u32) -> Vec<(f32, f32)> {
    if steps == 0 {
        // steps + 1 is a single sample; dividing by zero steps would be NaN.
        return vec![(0.0, ease(kind, 0.0))];
    }
    (0..=steps)
        .map(|step| {
            let t = step as f32 / steps as f32;
            (t, ease(kind, t))
        })
        .collect()
}

/// Alias of [`ease`], named for "value at time t" call sites.
pub fn at(kind: &str, t: f32) -> f32 {
    ease(kind, t)
}

/// Both curves sampled at the same times: `(t, before, after)`.
///
/// Used when the editor switches a transition from one easing to another: the
/// pairs show where the intermediate progress actually differs instead of
/// only comparing the midpoint.
pub fn compare(before: &str, after: &str, steps: u32) -> Vec<(f32, f32, f32)> {
    progress(before, steps)
        .into_iter()
        .zip(progress(after, steps))
        .map(|((t, first), (_, second))| (t, first, second))
        .collect()
}

/// First easing kind in the text, if the text declares one.
pub fn parse_kind(text: &str) -> Option<String> {
    parse(text).into_iter().next().map(|(_, kind)| kind)
}

/// One-line description such as `easing easeInOut: midpoint 0.500`.
pub fn summary(kind: &str) -> String {
    format!("easing {kind}: midpoint {:.3}", ease(kind, 0.5))
}

/// Normalise an easing value or interpolator resource to a known kind.
///
/// Matching is case-insensitive and substring based because Android writes
/// interpolators as resource paths such as
/// `@android:anim/accelerate_decelerate_interpolator`. The combined name is
/// checked before its `accelerate`/`decelerate` halves.
fn kind_from_name(name: &str) -> Option<String> {
    let name = name.to_ascii_lowercase();
    let kind = if name.contains("accelerate_decelerate") || name.contains("easeinout") {
        "easeInOut"
    } else if name.contains("accelerate") || name.contains("easein") {
        "easeIn"
    } else if name.contains("decelerate") || name.contains("easeout") {
        "easeOut"
    } else if name.contains("linear") {
        "linear"
    } else {
        return None;
    };
    Some(kind.to_string())
}

/// Value of `name="..."` in a tag, ignoring any namespace prefix.
///
/// Requiring `=` right after the name keeps `interpolator` from matching a
/// longer attribute that merely starts with it.
fn attr_value<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = tag;
    while let Some(position) = rest.find(name) {
        let after = rest[position + name.len()..].trim_start();
        if let Some(after) = after.strip_prefix('=') {
            let after = after.trim_start();
            if let Some(quote) = after.chars().next().filter(|c| *c == '"' || *c == '\'') {
                let body = &after[quote.len_utf8()..];
                if let Some(end) = body.find(quote) {
                    return Some(&body[..end]);
                }
            }
        }
        rest = &rest[position + name.len()..];
    }
    None
}

/// Round to the three decimals the fixture prints, and never return `-0.0`.
fn three_decimals(value: f32) -> f32 {
    if !value.is_finite() {
        return 0.0;
    }
    let rounded = (value * 1000.0).round() / 1000.0;
    if rounded == 0.0 {
        0.0
    } else {
        rounded
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOTION_XML: &str = r#"<transition xmlns:app="http://schemas.android.com/apk/res-auto">
        <item app:transitionEasing="easeInOut" app:duration="300"/>
        <item app:transitionEasing="easeOut" app:duration="150"/>
    </transition>"#;

    #[test]
    fn parses_two_transition_easing_entries() {
        assert_eq!(
            parse(MOTION_XML),
            vec![(2, "easeInOut".to_string()), (3, "easeOut".to_string())]
        );
    }

    #[test]
    fn parses_interpolator_resource() {
        let text = r#"<item app:interpolator="@android:anim/accelerate_decelerate_interpolator"/>"#;
        assert_eq!(parse(text), vec![(1, "easeInOut".to_string())]);
        assert_eq!(parse_kind(text), Some("easeInOut".to_string()));
        assert_eq!(
            parse_kind(r#"app:interpolator="@android:anim/accelerate_interpolator""#),
            Some("easeIn".to_string())
        );
        assert_eq!(
            parse_kind(r#"app:interpolator="@android:anim/decelerate_interpolator""#),
            Some("easeOut".to_string())
        );
    }

    #[test]
    fn parses_no_easing() {
        let text = r#"<transition app:duration="300" app:interpolatorMissing="x"/>"#;
        assert!(parse(text).is_empty());
        assert_eq!(parse_kind(text), None);
    }

    #[test]
    fn eases_each_kind() {
        assert_eq!(ease("linear", 0.25), 0.25);
        assert_eq!(ease("easeIn", 0.5), 0.25);
        assert_eq!(ease("easeOut", 0.5), 0.75);
        assert_eq!(ease("easeInOut", 0.5), 0.5);
        // Smoothstep is symmetric: 0.25 * 0.25 * (3 - 0.5) = 0.15625.
        assert_eq!(ease("easeInOut", 0.25), 0.156);
    }

    #[test]
    fn unknown_kind_falls_back_to_linear() {
        assert_eq!(ease("bounce", 0.3), ease("linear", 0.3));
        assert_eq!(ease("bounce", 0.3), 0.3);
    }

    #[test]
    fn clamps_t() {
        assert_eq!(ease("easeInOut", -0.5), 0.0);
        assert_eq!(ease("easeInOut", 1.5), 1.0);
        assert_eq!(ease("linear", f32::NAN), 0.0);
    }

    #[test]
    fn progress_samples_steps_plus_one_points() {
        let samples = progress("easeInOut", 4);
        assert_eq!(samples.len(), 5);
        assert_eq!(samples[0], (0.0, 0.0));
        assert_eq!(samples[2], (0.5, 0.5));
        assert_eq!(samples[4], (1.0, 1.0));
    }

    #[test]
    fn progress_with_zero_steps_is_one_sample() {
        assert_eq!(progress("linear", 0), vec![(0.0, 0.0)]);
    }

    #[test]
    fn at_is_an_alias_of_ease() {
        for kind in ["linear", "easeIn", "easeOut", "easeInOut", "unknown"] {
            assert_eq!(at(kind, 0.4), ease(kind, 0.4));
        }
    }

    #[test]
    fn compare_pairs_both_curves_at_the_same_times() {
        let samples = compare("linear", "easeIn", 4);
        assert_eq!(samples.len(), 5);
        assert_eq!(samples[0], (0.0, 0.0, 0.0));
        assert_eq!(samples[1], (0.25, 0.25, 0.063));
        assert_eq!(samples[2], (0.5, 0.5, 0.25));
        assert_eq!(samples[4], (1.0, 1.0, 1.0));
        // The same kind has no difference anywhere.
        assert!(compare("easeOut", "easeOut", 8)
            .iter()
            .all(|(_, first, second)| first == second));
    }

    #[test]
    fn parse_kind_returns_first_kind() {
        let text = "app:transitionEasing=\"easeOut\"\napp:transitionEasing=\"easeIn\"";
        assert_eq!(parse_kind(text), Some("easeOut".to_string()));
    }

    #[test]
    fn summary_reports_midpoint() {
        assert_eq!(summary("easeInOut"), "easing easeInOut: midpoint 0.500");
        assert_eq!(summary("easeIn"), "easing easeIn: midpoint 0.250");
    }

    #[test]
    fn empty_text_has_no_entries() {
        assert!(parse("").is_empty());
        assert_eq!(parse_kind(""), None);
    }
}
