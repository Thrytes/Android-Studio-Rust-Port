//! DHU fuel-level injection helpers.
//!
//! The Desktop Head Unit exposes a fuel sensor to car fixtures over a
//! broadcast. These helpers build that broadcast, read levels back from text,
//! and decide whether two levels are far enough apart to be distinguishable.

/// Broadcast one fuel level to the DHU attached to `serial`.
pub fn command(serial: &str, level: u8) -> String {
    format!(
        "adb -s {serial} shell am broadcast -a com.example.FUEL --ei level {level}"
    )
}

/// Read every `fuelLevel=<n>` value from `text` in order.
///
/// Values are clamped to the percentage range the DHU accepts. Malformed
/// markers are skipped so a noisy log line does not hide later readings.
pub fn parse(text: &str) -> Vec<u8> {
    const MARKER: &str = "fuelLevel=";
    let mut levels = Vec::new();
    let mut rest = text;

    while let Some(start) = rest.find(MARKER) {
        let after = &rest[start + MARKER.len()..];
        // Keep a sign while scanning so an under-range value such as -5
        // clamps to zero instead of being discarded as malformed.
        let end = after
            .find(|c: char| !(c.is_ascii_digit() || c == '-' || c == '+'))
            .unwrap_or(after.len());
        if let Ok(level) = after[..end].parse::<i32>() {
            levels.push(clamp(level));
        }
        rest = &after[end..];
    }

    levels
}

/// Whether a car fixture can tell two levels apart at `threshold` percent.
pub fn distinguishable(a: u8, b: u8, threshold: u8) -> bool {
    // abs_diff avoids the wraparound of subtracting a larger u8 from a smaller.
    a.abs_diff(b) >= threshold
}

/// Saturate a signed level to the DHU's 0..=100 percentage range.
pub fn clamp(level: i32) -> u8 {
    level.clamp(0, 100) as u8
}

/// One-line summary such as `2 level(s): 20, 80`.
pub fn summary(levels: &[u8]) -> String {
    if levels.is_empty() {
        return "0 level(s):".to_string();
    }

    let list = levels
        .iter()
        .map(u8::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    format!("{} level(s): {list}", levels.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_broadcasts_fuel_level() {
        assert_eq!(
            command("emulator-5554", 42),
            "adb -s emulator-5554 shell am broadcast -a com.example.FUEL --ei level 42"
        );
    }

    #[test]
    fn parse_reads_one_level() {
        assert_eq!(parse("broadcast fuelLevel=20"), vec![20]);
    }

    #[test]
    fn parse_reads_two_levels_in_order() {
        assert_eq!(parse("fuelLevel=20 then fuelLevel=80"), vec![20, 80]);
    }

    #[test]
    fn parse_clamps_out_of_range_levels() {
        assert_eq!(parse("fuelLevel=-5 fuelLevel=150"), vec![0, 100]);
    }

    #[test]
    fn distinguishable_uses_threshold() {
        assert!(distinguishable(20, 80, 60));
        assert!(!distinguishable(20, 80, 61));
    }

    #[test]
    fn clamp_bounds_and_keeps_range() {
        assert_eq!(clamp(-1), 0);
        assert_eq!(clamp(101), 100);
        assert_eq!(clamp(42), 42);
    }

    #[test]
    fn summary_lists_levels() {
        assert_eq!(summary(&[20, 80]), "2 level(s): 20, 80");
    }

    #[test]
    fn empty_inputs_are_safe() {
        assert!(parse("").is_empty());
        assert_eq!(summary(&[]), "0 level(s):");
    }
}
