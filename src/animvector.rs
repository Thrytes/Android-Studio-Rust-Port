//! Animated vector timeline preview: play a vector path animation and pause it
//! at a reproducible intermediate frame.
//!
//! An Android animated-vector animates `pathData` between two strings. This
//! module turns those animators into a small keyframe timeline, interpolates
//! path data token-wise (command letters never move, numbers lerp), and seeks
//! to any time. It is std-only on purpose: a tiny attribute reader stands in
//! for an XML dependency, so the module compiles as its own crate root.

/// One point on the animation timeline: a path and the time it is reached.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Keyframe {
    pub time_ms: u64,
    pub path_data: String,
}

/// A path-data token: a command letter, a number, or a separator.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Token {
    Command(char),
    Number(f32),
    Separator(char),
}

/// Parse a duration such as `300ms`, `0.3s` or a plain millisecond count.
///
/// The suffix decides the unit; a bare number is milliseconds. Negative,
/// non-finite and unparseable values are rejected so callers can skip a
/// malformed animator instead of animating for zero milliseconds.
pub fn parse_duration(text: &str) -> Option<u64> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let (number, scale) = if let Some(number) = text.strip_suffix("ms") {
        (number, 1.0)
    } else if let Some(number) = text.strip_suffix('s') {
        (number, 1000.0)
    } else {
        (text, 1.0)
    };
    let value: f64 = number.trim().parse().ok()?;
    if !value.is_finite() || value < 0.0 {
        return None;
    }
    Some((value * scale).round() as u64)
}

/// Collect path keyframes from `<objectAnimator>` elements.
///
/// Each animator with `propertyName="pathData"` contributes `valueFrom` at
/// 0 ms and `valueTo` at its duration. Multiple animators are merged into one
/// timeline sorted by time; when two land on the same time the first one wins,
/// so a seek always resolves to a single path.
pub fn parse(text: &str) -> Vec<Keyframe> {
    let mut frames = Vec::new();
    for tag in object_animator_tags(text) {
        let attributes = attributes(tag);
        // Other animators (fillColor, trimPathEnd, ...) have no path to show.
        if let Some(property) = attr(&attributes, "propertyName") {
            if property != "pathData" {
                continue;
            }
        }
        let (Some(from), Some(to), Some(duration)) = (
            attr(&attributes, "valueFrom"),
            attr(&attributes, "valueTo"),
            attr(&attributes, "duration").and_then(parse_duration),
        ) else {
            continue;
        };
        frames.push(Keyframe {
            time_ms: 0,
            path_data: from.to_string(),
        });
        frames.push(Keyframe {
            time_ms: duration,
            path_data: to.to_string(),
        });
    }
    // Stable sort + dedup keeps the first animator at a shared timestamp.
    frames.sort_by_key(|frame| frame.time_ms);
    frames.dedup_by_key(|frame| frame.time_ms);
    frames
}

/// Interpolate two path strings token-wise.
///
/// Command letters and separators come from `from`, so the shape of the path
/// never changes mid-animation. Every number in `from` is lerped toward the
/// number at the same position in `to` (missing targets keep their value).
/// `fraction` is clamped to 0..=1 and numbers print with at most two decimals.
pub fn interpolate(from: &str, to: &str, fraction: f32) -> String {
    // A NaN from a bad seek should not poison the path; treat it as the start.
    let fraction = if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let targets: Vec<f32> = tokenize(to)
        .into_iter()
        .filter_map(|token| match token {
            Token::Number(value) => Some(value),
            _ => None,
        })
        .collect();

    let mut out = String::new();
    let mut number_index = 0;
    for token in tokenize(from) {
        match token {
            Token::Command(letter) => out.push(letter),
            Token::Separator(separator) => out.push(separator),
            Token::Number(value) => {
                let target = targets.get(number_index).copied().unwrap_or(value);
                number_index += 1;
                out.push_str(&format_number(value + (target - value) * fraction));
            }
        }
    }
    out.trim().to_string()
}

/// Path shown at `time_ms`.
///
/// Times before the first keyframe and after the last one clamp to the nearest
/// endpoint, which is what a paused preview scrubber should show. An empty
/// timeline has no frame.
pub fn frame_at(keyframes: &[Keyframe], time_ms: u64) -> Option<String> {
    let first = keyframes.first()?;
    let last = keyframes.last()?;
    if time_ms <= first.time_ms {
        return Some(first.path_data.clone());
    }
    if time_ms >= last.time_ms {
        return Some(last.path_data.clone());
    }
    for pair in keyframes.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        if time_ms >= a.time_ms && time_ms <= b.time_ms {
            let span = b.time_ms - a.time_ms;
            if span == 0 {
                return Some(b.path_data.clone());
            }
            let fraction = (time_ms - a.time_ms) as f32 / span as f32;
            return Some(interpolate(&a.path_data, &b.path_data, fraction));
        }
    }
    Some(last.path_data.clone())
}

/// Progress through a timeline as a percentage, rounded to two decimals.
///
/// A zero duration has no meaningful progress; it reports 0.0 instead of
/// dividing by zero.
pub fn percent(time_ms: u64, duration_ms: u64) -> f32 {
    if duration_ms == 0 {
        return 0.0;
    }
    let value = time_ms as f32 * 100.0 / duration_ms as f32;
    (value * 100.0).round() / 100.0
}

/// Check that a timeline can be played: times strictly increase, every path
/// has data, and neighbours share the same command-letter structure.
pub fn validate(keyframes: &[Keyframe]) -> Result<(), String> {
    for (index, keyframe) in keyframes.iter().enumerate() {
        if keyframe.path_data.trim().is_empty() {
            return Err(format!("keyframe {index} has empty path data"));
        }
    }
    for pair in keyframes.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        if b.time_ms <= a.time_ms {
            return Err(format!(
                "keyframe times must increase: {} ms then {} ms",
                a.time_ms, b.time_ms
            ));
        }
        if command_letters(&a.path_data) != command_letters(&b.path_data) {
            return Err(format!(
                "keyframes at {} ms and {} ms have different command structure",
                a.time_ms, b.time_ms
            ));
        }
    }
    Ok(())
}

/// One-line timeline description, for a preview header or test assertion.
pub fn summary(keyframes: &[Keyframe]) -> String {
    // The last timestamp is the timeline length; an empty timeline is 0 ms.
    let duration = keyframes
        .iter()
        .map(|frame| frame.time_ms)
        .max()
        .unwrap_or(0);
    format!("{} keyframe(s), {} ms", keyframes.len(), duration)
}

/// Split path data into commands, numbers and separators.
///
/// Numbers may carry a sign, a decimal point and an exponent; everything else
/// is preserved verbatim so interpolation can rebuild the original spacing.
fn tokenize(data: &str) -> Vec<Token> {
    let chars: Vec<char> = data.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_ascii_alphabetic() {
            tokens.push(Token::Command(c));
            i += 1;
        } else if c == ',' {
            tokens.push(Token::Separator(','));
            i += 1;
        } else if c.is_whitespace() {
            // Collapse whitespace runs; a single space remains a separator.
            if tokens.last() != Some(&Token::Separator(' ')) {
                tokens.push(Token::Separator(' '));
            }
            i += 1;
        } else if c.is_ascii_digit() || c == '.' || c == '-' || c == '+' {
            let start = i;
            if c == '-' || c == '+' {
                i += 1;
            }
            let mut seen_dot = false;
            let mut seen_exponent = false;
            while i < chars.len() {
                let d = chars[i];
                if d.is_ascii_digit() {
                    i += 1;
                } else if d == '.' && !seen_dot {
                    seen_dot = true;
                    i += 1;
                } else if (d == 'e' || d == 'E')
                    && !seen_exponent
                    && i + 1 < chars.len()
                    && (chars[i + 1].is_ascii_digit()
                        || ((chars[i + 1] == '+' || chars[i + 1] == '-')
                            && i + 2 < chars.len()
                            && chars[i + 2].is_ascii_digit()))
                {
                    seen_exponent = true;
                    i += 1;
                    if chars[i] == '+' || chars[i] == '-' {
                        i += 1;
                    }
                } else {
                    break;
                }
            }
            let text: String = chars[start..i].iter().collect();
            match text.parse::<f32>() {
                Ok(value) => tokens.push(Token::Number(value)),
                Err(_) => {
                    // A lone sign or dot is not a number; keep it as punctuation.
                    tokens.push(Token::Separator(chars[start]));
                    i = start + 1;
                }
            }
        } else {
            tokens.push(Token::Separator(c));
            i += 1;
        }
    }
    tokens
}

/// Render a number with at most two decimals, trimming trailing zeros.
fn format_number(value: f32) -> String {
    if !value.is_finite() {
        // Path data with NaN/inf would be unparseable; keep the string valid.
        return "0".to_string();
    }
    let mut text = format!("{value:.2}");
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

/// Command letters in order, used to prove two paths have the same shape.
fn command_letters(data: &str) -> Vec<char> {
    tokenize(data)
        .into_iter()
        .filter_map(|token| match token {
            Token::Command(letter) => Some(letter),
            _ => None,
        })
        .collect()
}

/// Inner text of every `<objectAnimator ...>` start tag.
fn object_animator_tags(text: &str) -> Vec<&str> {
    const OPEN: &str = "<objectAnimator";
    let mut tags = Vec::new();
    let mut rest = text;
    while let Some(position) = rest.find(OPEN) {
        let after = &rest[position + OPEN.len()..];
        // `<objectAnimatorX` is a different tag, not an animator.
        if !after.starts_with(|c: char| c.is_whitespace() || c == '>' || c == '/') {
            rest = after;
            continue;
        }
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

/// Read `name="value"` pairs from the inside of a start tag.
fn attributes(tag: &str) -> Vec<(String, String)> {
    let chars: Vec<char> = tag.chars().collect();
    let mut pairs = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_whitespace() || chars[i] == '/' {
            i += 1;
            continue;
        }
        let key_start = i;
        while i < chars.len() && !chars[i].is_whitespace() && chars[i] != '=' {
            i += 1;
        }
        let key: String = chars[key_start..i].iter().collect();
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        if i >= chars.len() || chars[i] != '=' {
            continue;
        }
        i += 1;
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        if i >= chars.len() || (chars[i] != '"' && chars[i] != '\'') {
            continue;
        }
        let quote = chars[i];
        i += 1;
        let value_start = i;
        while i < chars.len() && chars[i] != quote {
            i += 1;
        }
        let value: String = chars[value_start..i].iter().collect();
        if i < chars.len() {
            i += 1;
        }
        if !key.is_empty() {
            pairs.push((key, value));
        }
    }
    pairs
}

/// Look up an attribute, accepting an `android:` (or any) namespace prefix.
fn attr<'a>(pairs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    let suffix = format!(":{name}");
    pairs
        .iter()
        .find(|(key, _)| key == name || key.ends_with(&suffix))
        .map(|(_, value)| value.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SNIPPET: &str = r#"<animated-vector xmlns:android="http://schemas.android.com/apk/res/android">
        <target android:name="path">
            <aapt:attr name="android:animation">
                <objectAnimator
                    android:propertyName="pathData"
                    android:valueFrom="M0,0 L10,10"
                    android:valueTo="M0,0 L20,20"
                    android:duration="300"/>
            </aapt:attr>
        </target>
    </animated-vector>"#;

    fn two_keyframes() -> Vec<Keyframe> {
        vec![
            Keyframe {
                time_ms: 0,
                path_data: "M0,0 L10,10".to_string(),
            },
            Keyframe {
                time_ms: 300,
                path_data: "M0,0 L20,20".to_string(),
            },
        ]
    }

    #[test]
    fn parses_duration_forms() {
        assert_eq!(parse_duration("300ms"), Some(300));
        assert_eq!(parse_duration("0.3s"), Some(300));
        assert_eq!(parse_duration("300"), Some(300));
        assert_eq!(parse_duration("1.5s"), Some(1500));
        assert_eq!(parse_duration(" 250 ms "), Some(250));
    }

    #[test]
    fn rejects_invalid_durations() {
        assert_eq!(parse_duration(""), None);
        assert_eq!(parse_duration("fast"), None);
        assert_eq!(parse_duration("12x"), None);
        assert_eq!(parse_duration("-5ms"), None);
    }

    #[test]
    fn parses_two_keyframes() {
        assert_eq!(parse(SNIPPET), two_keyframes());
    }

    #[test]
    fn parses_multiple_animators_sorted() {
        let text = r#"<objectAnimator android:propertyName="pathData" android:valueFrom="M0,0 L10,10" android:valueTo="M0,0 L20,20" android:duration="300"/>
            <objectAnimator android:propertyName="pathData" android:valueFrom="M0,0 L1,1" android:valueTo="M0,0 L2,2" android:duration="100"/>"#;
        let frames = parse(text);
        assert_eq!(
            frames.iter().map(|frame| frame.time_ms).collect::<Vec<_>>(),
            vec![0, 100, 300]
        );
        // The first animator wins the shared t=0 slot.
        assert_eq!(frames[0].path_data, "M0,0 L10,10");
        assert_eq!(frames[1].path_data, "M0,0 L2,2");
        assert_eq!(frames[2].path_data, "M0,0 L20,20");
    }

    #[test]
    fn interpolates_numbers() {
        assert_eq!(
            interpolate("M0,0 L10,10", "M0,0 L20,20", 0.5),
            "M0,0 L15,15"
        );
        assert_eq!(
            interpolate("M0,0 L10,10", "M0,0 L20,20", 0.0),
            "M0,0 L10,10"
        );
        assert_eq!(
            interpolate("M0,0 L10,10", "M0,0 L20,20", 1.0),
            "M0,0 L20,20"
        );
        // Two decimals max, trailing zeros trimmed.
        assert_eq!(interpolate("M0,0", "M1,1", 1.0 / 3.0), "M0.33,0.33");
    }

    #[test]
    fn interpolate_clamps_fraction() {
        assert_eq!(interpolate("M0,0", "M10,10", -1.0), "M0,0");
        assert_eq!(interpolate("M0,0", "M10,10", 2.0), "M10,10");
    }

    #[test]
    fn frame_at_middle() {
        assert_eq!(
            frame_at(&two_keyframes(), 150).as_deref(),
            Some("M0,0 L15,15")
        );
    }

    #[test]
    fn frame_at_ends_clamps() {
        let frames = two_keyframes();
        assert_eq!(frame_at(&frames, 0).as_deref(), Some("M0,0 L10,10"));
        assert_eq!(frame_at(&frames, 300).as_deref(), Some("M0,0 L20,20"));
        assert_eq!(frame_at(&frames, 9_999).as_deref(), Some("M0,0 L20,20"));
    }

    #[test]
    fn percent_of_duration() {
        assert_eq!(percent(150, 300), 50.0);
        assert!((percent(100, 300) - 33.33).abs() < 0.001);
        assert_eq!(percent(10, 0), 0.0);
    }

    #[test]
    fn validates_consistent_timeline() {
        assert!(validate(&two_keyframes()).is_ok());
    }

    #[test]
    fn rejects_unsorted_timeline() {
        let frames = vec![
            Keyframe {
                time_ms: 300,
                path_data: "M0,0 L10,10".to_string(),
            },
            Keyframe {
                time_ms: 0,
                path_data: "M0,0 L20,20".to_string(),
            },
        ];
        assert!(validate(&frames).is_err());
    }

    #[test]
    fn summarizes_timeline() {
        assert_eq!(summary(&two_keyframes()), "2 keyframe(s), 300 ms");
    }

    #[test]
    fn handles_empty_timeline() {
        assert!(parse("").is_empty());
        assert_eq!(frame_at(&[], 10), None);
        assert!(validate(&[]).is_ok());
        assert_eq!(summary(&[]), "0 keyframe(s), 0 ms");
    }

    #[test]
    fn ignores_tags_sharing_the_prefix() {
        let text = r#"<objectAnimatorX android:propertyName="pathData" android:valueFrom="M0,0" android:valueTo="M1,1" android:duration="10"/>
            <objectAnimator android:propertyName="pathData" android:valueFrom="M0,0" android:valueTo="M2,2" android:duration="20"/>"#;
        let frames = parse(text);
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[1].path_data, "M2,2");
    }
}
