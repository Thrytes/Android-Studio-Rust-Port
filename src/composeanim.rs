//! Compose animation inspection.
//!
//! Parses `animateFloatAsState` blocks out of Kotlin source text into a small
//! animation model that can be scrubbed over time. This is only the foundation
//! of the inspector: there is no renderer yet, so nothing here draws a frame or
//! runs Compose's real animation clock. `timeline` is a text approximation, and
//! `parse` is a heuristic scan of source text rather than a compiler front end:
//! it recognises the shapes we care about and ignores everything else.

/// One point on an animation curve.
pub struct Keyframe {
    pub at_ms: u64,
    pub value: f32,
}

/// A named float animation, modelled from an `animateFloatAsState` call.
pub struct Animation {
    pub name: String,
    pub duration_ms: u64,
    /// Sorted by `at_ms`; `parse` guarantees this order.
    pub keyframes: Vec<Keyframe>,
}

/// Characters used by `timeline`, from the lowest to the highest value.
const BUCKETS: [char; 10] = [' ', '.', ':', '-', '=', '+', '*', '#', '%', '@'];

/// The call this module knows how to model.
const CALL: &str = "animateFloatAsState(";

/// Model every `animateFloatAsState` animation found in `text`.
///
/// Animations are deduped by variable name, keeping the first definition.
pub fn parse(text: &str) -> Vec<Animation> {
    let mut animations: Vec<Animation> = Vec::new();
    let mut search_from = 0;
    while let Some(offset) = text[search_from..].find(CALL) {
        let call = search_from + offset;
        search_from = call + CALL.len();
        let Some(name) = assigned_name(text, call) else {
            continue;
        };
        let open = call + CALL.len() - 1; // byte index of the '('
        let Some(close) = matching_delimiter(text, open, '(', ')') else {
            continue;
        };
        if let Some(animation) = parse_block(name, &text[open + 1..close]) {
            if !animations
                .iter()
                .any(|existing| existing.name == animation.name)
            {
                animations.push(animation);
            }
        }
    }
    animations
}

/// Curve value at `ms`, linearly interpolated and clamped at the ends.
///
/// `animation.keyframes` is assumed sorted by time, as `parse` leaves it.
pub fn value_at(animation: &Animation, ms: u64) -> f32 {
    let keyframes = &animation.keyframes;
    let Some(first) = keyframes.first() else {
        return 0.0;
    };
    if ms <= first.at_ms {
        return first.value;
    }
    let last = &keyframes[keyframes.len() - 1];
    if ms >= last.at_ms {
        return last.value;
    }
    for pair in keyframes.windows(2) {
        let (start, end) = (&pair[0], &pair[1]);
        if ms >= start.at_ms && ms <= end.at_ms {
            let span = (end.at_ms - start.at_ms) as f32;
            if span <= 0.0 {
                return end.value;
            }
            let t = (ms - start.at_ms) as f32 / span;
            return start.value + (end.value - start.value) * t;
        }
    }
    last.value
}

/// Smoothstep: eases in and out with zero slope at both ends.
pub fn easing(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// `steps + 1` evenly spaced samples across the duration, endpoints included.
pub fn scrub(animation: &Animation, steps: u32) -> Vec<(u64, f32)> {
    let divisor = steps.max(1) as u128;
    (0..=steps)
        .map(|step| {
            // u128 keeps `duration * step` from overflowing for huge durations.
            let ms = (animation.duration_ms as u128 * step as u128 / divisor) as u64;
            (ms, value_at(animation, ms))
        })
        .collect()
}

/// A one-line text bar of `width` cells, one per sample across the duration.
pub fn timeline(animation: &Animation, width: usize) -> String {
    let mut bar = String::with_capacity(width);
    for cell in 0..width {
        // Cell times span the whole duration so the last cell shows the end.
        let ms = if width <= 1 {
            0
        } else {
            (animation.duration_ms as u128 * cell as u128 / (width - 1) as u128) as u64
        };
        bar.push(bucket(value_at(animation, ms)));
    }
    format!("{} {}ms [{}]", animation.name, animation.duration_ms, bar)
}

/// Ten-level character bucket for a value in `[0, 1]`.
fn bucket(value: f32) -> char {
    let index = (value.clamp(0.0, 1.0) * 10.0) as usize;
    BUCKETS[index.min(BUCKETS.len() - 1)]
}

/// The variable a call is assigned to, as in `val alpha by animateFloatAsState(`.
///
/// Only the current line is inspected: Compose code puts the delegate name on
/// the call line, and scanning further back would risk picking up an unrelated
/// `val`.
fn assigned_name(text: &str, call: usize) -> Option<String> {
    let line_start = text[..call].rfind('\n').map_or(0, |index| index + 1);
    let prefix = &text[line_start..call];
    let val = prefix.rfind("val ")?;
    let name: String = prefix[val + "val ".len()..]
        .trim_start()
        .chars()
        .take_while(|ch| ch.is_alphanumeric() || *ch == '_')
        .collect();
    if name.is_empty() {
        None
    } else {
        Some(name)
    }
}

/// Model one `animateFloatAsState(...)` body.
fn parse_block(name: String, body: &str) -> Option<Animation> {
    if let Some(keyframes) = parse_keyframes_block(body) {
        let duration_ms = keyframes.last().map_or(0, |keyframe| keyframe.at_ms);
        return Some(Animation {
            name,
            duration_ms,
            keyframes,
        });
    }
    if let Some(duration_ms) = parse_tween_duration(body) {
        // A plain tween has no explicit keyframes: Compose drives it from 0 to
        // 1 over the duration, which is the model exposed here.
        return Some(Animation {
            name,
            duration_ms,
            keyframes: vec![
                Keyframe {
                    at_ms: 0,
                    value: 0.0,
                },
                Keyframe {
                    at_ms: duration_ms,
                    value: 1.0,
                },
            ],
        });
    }
    None
}

/// Sorted, deduped keyframes from a `keyframes { ... }` spec, if present.
fn parse_keyframes_block(body: &str) -> Option<Vec<Keyframe>> {
    let keyword = body.find("keyframes")?;
    let open = body[keyword..].find('{').map(|offset| keyword + offset)?;
    let close = matching_delimiter(body, open, '{', '}')?;
    let mut keyframes: Vec<Keyframe> = body[open + 1..close]
        .lines()
        .filter_map(parse_keyframe_line)
        .collect();
    if keyframes.is_empty() {
        return None;
    }
    keyframes.sort_by_key(|keyframe| keyframe.at_ms);
    Some(dedupe_times(keyframes))
}

/// The duration inside `tween(...)`, if present.
fn parse_tween_duration(body: &str) -> Option<u64> {
    let keyword = body.find("tween")?;
    let open = body[keyword..].find('(').map(|offset| keyword + offset)?;
    let close = matching_delimiter(body, open, '(', ')')?;
    first_number(&body[open + 1..close]).map(|duration| duration as u64)
}

/// One keyframe declaration, in either `0.5f at 100` or `at 100 ms to 0.5f` form.
fn parse_keyframe_line(line: &str) -> Option<Keyframe> {
    let at = word_index(line, "at")?;
    let at_ms = first_number(&line[at + "at".len()..])? as u64;
    let value = match word_index(line, "to") {
        Some(to) if to > at => first_number(&line[to + "to".len()..])?,
        _ => first_number(&line[..at])?,
    };
    Some(Keyframe {
        at_ms,
        value: value as f32,
    })
}

/// Collapse keyframes that share a time, keeping the later declaration.
fn dedupe_times(keyframes: Vec<Keyframe>) -> Vec<Keyframe> {
    let mut result: Vec<Keyframe> = Vec::with_capacity(keyframes.len());
    for keyframe in keyframes {
        match result.last_mut() {
            Some(last) if last.at_ms == keyframe.at_ms => *last = keyframe,
            _ => result.push(keyframe),
        }
    }
    result
}

/// Byte index of the `close_ch` matching the delimiter at `open`.
///
/// Quoted strings are skipped: a label like `"fade (in)"` must not unbalance
/// the scan.
fn matching_delimiter(text: &str, open: usize, open_ch: char, close_ch: char) -> Option<usize> {
    if !text[open..].starts_with(open_ch) {
        return None;
    }
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for (offset, ch) in text[open..].char_indices() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        if ch == '"' {
            in_string = true;
        } else if ch == open_ch {
            depth += 1;
        } else if ch == close_ch {
            depth -= 1;
            if depth == 0 {
                return Some(open + offset);
            }
        }
    }
    None
}

/// Byte index of `word` in `text` where it is not part of a larger identifier.
fn word_index(text: &str, word: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(offset) = text[from..].find(word) {
        let index = from + offset;
        let before = text[..index].chars().next_back();
        let after = text[index + word.len()..].chars().next();
        let boundary = |ch: Option<char>| ch.map_or(true, |c| !c.is_alphanumeric() && c != '_');
        if boundary(before) && boundary(after) {
            return Some(index);
        }
        from = index + word.len();
    }
    None
}

/// Decimal number starting at `start`, with the byte offset just past it.
fn number_at(text: &str, start: usize) -> Option<(f64, usize)> {
    let bytes = text.as_bytes();
    let mut end = start;
    if matches!(bytes.get(end), Some(&b'-') | Some(&b'+')) {
        end += 1;
    }
    let mut digits = 0;
    while bytes.get(end).map_or(false, |byte| byte.is_ascii_digit()) {
        end += 1;
        digits += 1;
    }
    if bytes.get(end) == Some(&b'.') {
        end += 1;
        while bytes.get(end).map_or(false, |byte| byte.is_ascii_digit()) {
            end += 1;
            digits += 1;
        }
    }
    if digits == 0 {
        return None;
    }
    text[start..end].parse().ok().map(|value| (value, end))
}

/// First number appearing in `text`.
fn first_number(text: &str) -> Option<f64> {
    let bytes = text.as_bytes();
    for start in 0..bytes.len() {
        let byte = bytes[start];
        let signed = matches!(byte, b'-' | b'+')
            && bytes
                .get(start + 1)
                .map_or(false, |next| next.is_ascii_digit() || *next == b'.');
        if byte.is_ascii_digit() || signed {
            if let Some((value, _)) = number_at(text, start) {
                return Some(value);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const TWEEN: &str = r#"
        val alpha by animateFloatAsState(
            targetValue = if (visible) 1f else 0f,
            animationSpec = tween(300),
            label = "alpha"
        )
    "#;

    const KEYFRAMES: &str = r#"
        val slide by animateFloatAsState(
            targetValue = 1f,
            animationSpec = keyframes {
                0.0f at 0
                at 100 ms to 0.5f
                at 250 ms to 0.25f
                1.0f at 500
            }
        )
    "#;

    fn sample_animation() -> Animation {
        Animation {
            name: "x".to_string(),
            duration_ms: 100,
            keyframes: vec![
                Keyframe {
                    at_ms: 0,
                    value: 0.0,
                },
                Keyframe {
                    at_ms: 100,
                    value: 1.0,
                },
            ],
        }
    }

    #[test]
    fn parse_reads_a_tween_animation() {
        let animations = parse(TWEEN);
        assert_eq!(animations.len(), 1);
        let alpha = &animations[0];
        assert_eq!(alpha.name, "alpha");
        assert_eq!(alpha.duration_ms, 300);
        assert_eq!(alpha.keyframes.len(), 2);
        assert_eq!(alpha.keyframes[0].at_ms, 0);
        assert_eq!(alpha.keyframes[0].value, 0.0);
        assert_eq!(alpha.keyframes[1].at_ms, 300);
        assert_eq!(alpha.keyframes[1].value, 1.0);
    }

    #[test]
    fn parse_reads_a_keyframes_block() {
        let animations = parse(KEYFRAMES);
        assert_eq!(animations.len(), 1);
        let slide = &animations[0];
        assert_eq!(slide.name, "slide");
        // No tween: the duration is the last keyframe time.
        assert_eq!(slide.duration_ms, 500);
        let times: Vec<u64> = slide
            .keyframes
            .iter()
            .map(|keyframe| keyframe.at_ms)
            .collect();
        assert_eq!(times, vec![0, 100, 250, 500]);
        assert_eq!(slide.keyframes[1].value, 0.5);
        assert_eq!(slide.keyframes[2].value, 0.25);
        assert_eq!(slide.keyframes[3].value, 1.0);
    }

    #[test]
    fn parse_dedupes_by_name() {
        let animations = parse(&format!("{TWEEN}\n{TWEEN}"));
        assert_eq!(animations.len(), 1);
        assert_eq!(animations[0].name, "alpha");
    }

    #[test]
    fn value_at_interpolates_and_clamps() {
        let animation = sample_animation();
        assert_eq!(value_at(&animation, 0), 0.0);
        assert_eq!(value_at(&animation, 50), 0.5);
        assert_eq!(value_at(&animation, 100), 1.0);
        assert_eq!(value_at(&animation, 150), 1.0);
        let late = Animation {
            name: "late".to_string(),
            duration_ms: 100,
            keyframes: vec![
                Keyframe {
                    at_ms: 20,
                    value: 0.25,
                },
                Keyframe {
                    at_ms: 80,
                    value: 0.75,
                },
            ],
        };
        assert_eq!(value_at(&late, 0), 0.25);
        assert_eq!(value_at(&late, 50), 0.5);
    }

    #[test]
    fn easing_is_smoothstep() {
        assert_eq!(easing(0.0), 0.0);
        assert_eq!(easing(0.5), 0.5);
        assert_eq!(easing(1.0), 1.0);
        assert_eq!(easing(-1.0), 0.0);
        assert_eq!(easing(2.0), 1.0);
    }

    #[test]
    fn scrub_samples_endpoints_and_length() {
        let samples = scrub(&sample_animation(), 4);
        assert_eq!(samples.len(), 5);
        assert_eq!(samples[0], (0, 0.0));
        assert_eq!(samples[2], (50, 0.5));
        assert_eq!(samples[4], (100, 1.0));
        assert_eq!(scrub(&sample_animation(), 0).len(), 1);
    }

    #[test]
    fn timeline_is_bracketed_and_width_matches() {
        let line = timeline(&sample_animation(), 10);
        assert!(line.starts_with("x 100ms ["));
        assert!(line.ends_with(']'));
        let bar = &line[line.find('[').unwrap() + 1..line.len() - 1];
        assert_eq!(bar.chars().count(), 10);
        assert_eq!(bar.chars().next(), Some(' '));
        assert_eq!(bar.chars().last(), Some('@'));
        assert_eq!(timeline(&sample_animation(), 0), "x 100ms []");
    }

    #[test]
    fn parse_ignores_text_without_animations() {
        assert!(parse("").is_empty());
        assert!(parse("val x = 1\nfun f() = 2").is_empty());
    }
}
