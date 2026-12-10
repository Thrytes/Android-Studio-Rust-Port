//! Duration formatting and parsing for build and run timings.
//!
//! Gradle prints elapsed time as a bare second count, compact units
//! (`2m 30s`) or clock fields (`1:02:03`). The same value is shown in the
//! status line and stored in build history, so [`clock`] and [`human`] must
//! produce text that [`parse`] understands. All arithmetic is checked: real
//! builds are small, but a pasted duration can still overflow `u32`.

const SECONDS_PER_MINUTE: u32 = 60;
const SECONDS_PER_HOUR: u32 = 60 * SECONDS_PER_MINUTE;

/// Split seconds into hours, minutes and seconds.
fn fields(seconds: u32) -> (u32, u32, u32) {
    (
        seconds / SECONDS_PER_HOUR,
        (seconds % SECONDS_PER_HOUR) / SECONDS_PER_MINUTE,
        seconds % SECONDS_PER_MINUTE,
    )
}

/// Format seconds as a clock: `00:45`, `12:03`, `1:02:03`.
///
/// Hours are omitted while zero so short build steps stay compact; minutes
/// and seconds are always two digits.
pub fn clock(seconds: u32) -> String {
    let (hours, minutes, secs) = fields(seconds);
    if hours == 0 {
        format!("{minutes:02}:{secs:02}")
    } else {
        format!("{hours}:{minutes:02}:{secs:02}")
    }
}

/// Format seconds with unit suffixes: `45s`, `1m 5s`, `2h 1m`.
///
/// Zero components are left out (`2h 1m`, not `2h 1m 0s`); zero itself becomes
/// `0s` so the result is never empty.
pub fn human(seconds: u32) -> String {
    let (hours, minutes, secs) = fields(seconds);
    let mut parts = Vec::new();
    if hours > 0 {
        parts.push(format!("{hours}h"));
    }
    if minutes > 0 {
        parts.push(format!("{minutes}m"));
    }
    if secs > 0 || parts.is_empty() {
        parts.push(format!("{secs}s"));
    }
    parts.join(" ")
}

/// Parse `90`, `90s`, `2m30s`, `1h2m`, `1:30` or `1:02:03`.
///
/// Unit components may be separated by whitespace so [`human`] output round
/// trips. Malformed text and values above `u32::MAX` return `None`.
pub fn parse(text: &str) -> Option<u32> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    if text.contains(':') {
        parse_clock(text)
    } else if text.bytes().all(|b| b.is_ascii_digit()) {
        text.parse::<u32>().ok()
    } else {
        parse_units(text)
    }
}

/// Parse colon clock fields. Two fields are minutes:seconds; three are
/// hours:minutes:seconds. The rightmost fields must be below 60, as on a clock.
fn parse_clock(text: &str) -> Option<u32> {
    let mut parts = text.split(':');
    let first = parse_field(parts.next()?)?;
    let second = parse_field(parts.next()?)?;
    let third = match parts.next() {
        Some(field) => Some(parse_field(field)?),
        None => None,
    };
    if parts.next().is_some() {
        return None;
    }
    match third {
        None => {
            if second >= SECONDS_PER_MINUTE {
                return None;
            }
            first.checked_mul(SECONDS_PER_MINUTE)?.checked_add(second)
        }
        Some(third) => {
            if second >= SECONDS_PER_MINUTE || third >= SECONDS_PER_MINUTE {
                return None;
            }
            first
                .checked_mul(SECONDS_PER_HOUR)?
                .checked_add(second.checked_mul(SECONDS_PER_MINUTE)?)?
                .checked_add(third)
        }
    }
}

/// A colon field must be non-empty ASCII digits and fit in `u32`.
fn parse_field(field: &str) -> Option<u32> {
    if field.is_empty() || !field.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    field.parse().ok()
}

/// Parse a sequence of `<number><unit>` components, with optional whitespace
/// between them. Each multiplication and addition is checked.
fn parse_units(text: &str) -> Option<u32> {
    let bytes = text.as_bytes();
    let mut index = 0;
    let mut total = 0u32;
    let mut saw_component = false;
    while index < bytes.len() {
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if index == bytes.len() {
            break;
        }
        let number_start = index;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
        if number_start == index {
            return None;
        }
        let value: u32 = text[number_start..index].parse().ok()?;
        let unit = *bytes.get(index)?;
        index += 1;
        let factor = match unit {
            b's' => 1,
            b'm' => SECONDS_PER_MINUTE,
            b'h' => SECONDS_PER_HOUR,
            _ => return None,
        };
        total = total.checked_add(value.checked_mul(factor)?)?;
        saw_component = true;
    }
    if saw_component {
        Some(total)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_has_a_short_form() {
        assert_eq!(clock(0), "00:00");
        assert_eq!(human(0), "0s");
        assert_eq!(parse("0"), Some(0));
        assert_eq!(parse("0s"), Some(0));
        assert_eq!(parse("0:00"), Some(0));
    }

    #[test]
    fn minute_and_hour_boundaries_roll_over() {
        assert_eq!(clock(59), "00:59");
        assert_eq!(clock(60), "01:00");
        assert_eq!(clock(3599), "59:59");
        assert_eq!(clock(3600), "1:00:00");
        assert_eq!(clock(3661), "1:01:01");

        assert_eq!(human(59), "59s");
        assert_eq!(human(60), "1m");
        assert_eq!(human(61), "1m 1s");
        assert_eq!(human(3599), "59m 59s");
        assert_eq!(human(3600), "1h");
        assert_eq!(human(3661), "1h 1m 1s");
        assert_eq!(human(7260), "2h 1m");
    }

    #[test]
    fn formatted_values_parse_back() {
        for seconds in [
            0,
            1,
            59,
            60,
            61,
            3599,
            3600,
            3601,
            3661,
            86_399,
            86_400,
            u32::MAX,
        ] {
            assert_eq!(parse(&clock(seconds)), Some(seconds), "clock {seconds}");
            assert_eq!(parse(&human(seconds)), Some(seconds), "human {seconds}");
        }
    }

    #[test]
    fn colon_forms_are_minutes_then_hours() {
        assert_eq!(parse("1:30"), Some(90));
        assert_eq!(parse("01:30"), Some(90));
        assert_eq!(parse("90:00"), Some(5400));
        assert_eq!(parse("1:02:03"), Some(3723));
        assert_eq!(parse("0:00:05"), Some(5));
        assert_eq!(parse("1193046:28:15"), Some(u32::MAX));
    }

    #[test]
    fn unit_and_bare_forms_are_summed() {
        assert_eq!(parse("90"), Some(90));
        assert_eq!(parse("90s"), Some(90));
        assert_eq!(parse("2m30s"), Some(150));
        assert_eq!(parse("1h2m"), Some(3720));
        assert_eq!(parse(" 1h 2m 3s "), Some(3723));
        assert_eq!(parse("1m 5s"), Some(65));
        assert_eq!(parse("4294967295"), Some(u32::MAX));
        assert_eq!(parse("4294967295s"), Some(u32::MAX));
    }

    #[test]
    fn garbage_and_overflow_are_rejected() {
        for text in [
            "",
            "   ",
            "abc",
            "1x",
            "h1",
            "1h2",
            "1 2",
            "1 h",
            "1.5h",
            "-1",
            "1::30",
            "1:60",
            "1:00:60",
            "1:2:3:4",
            "4294967296",
            "4294967295m",
            "1h4294967295s",
        ] {
            assert_eq!(parse(text), None, "{text:?}");
        }
    }
}
