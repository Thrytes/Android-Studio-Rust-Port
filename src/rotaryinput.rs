//! Rotary crown input for Wear lists (RS-751).
//!
//! The crown reports relative deltas, never an absolute position, so a scroll
//! is reproduced by replaying the same delta sequence. These helpers split a
//! total delta into events, build the adb command that injects one event, and
//! measure where a sequence leaves the list: the pixel offset, the first
//! visible row, and whether two sequences end at the same place.
//!
//! Everything is std only and free of crate references, so the file can be
//! compiled and tested on its own as a crate root.

/// adb command that sends one rotary scroll event to the device.
pub fn command(serial: &str, delta: i32) -> String {
    format!("adb -s {serial} shell input rotary scroll {delta}")
}

/// Split `delta` into `steps` events; the last event takes the remainder.
///
/// The quotient keeps the sign of `delta` and the remainder finishes the sum,
/// so the events always add up to `delta` exactly. Zero steps is the empty
/// sequence: nothing to replay.
pub fn events(delta: i32, steps: u32) -> Vec<i32> {
    if steps == 0 {
        return Vec::new();
    }

    // i64 keeps the reconstruction of the remainder from overflowing even for
    // extremes such as i32::MIN or a step count near u32::MAX.
    let step_count = steps as i64;
    let base = (delta as i64) / step_count;

    let mut events = Vec::with_capacity(steps as usize);
    for _ in 1..steps {
        events.push(base as i32);
    }
    events.push((delta as i64 - base * (step_count - 1)) as i32);
    events
}

/// Accumulate rotary events into `(pixel offset, first visible index)`.
///
/// The offset is clamped after every event, not just at the end: a Wear list
/// cannot show a row above its first item, so overscrolling up is lost instead
/// of being carried as negative debt into the next downward event. `visible`
/// is the number of rows on screen; an empty viewport has no first visible row
/// and reports index zero, as does a zero item height where pixels cannot be
/// mapped to rows at all.
pub fn scroll_position(events: &[i32], item_height: u32, visible: u32) -> (i32, u32) {
    let offset = events
        .iter()
        .fold(0i32, |offset, delta| offset.saturating_add(*delta).max(0));

    if item_height == 0 || visible == 0 {
        return (offset, 0);
    }
    // The offset is non-negative here, so the cast to u32 cannot wrap.
    (offset, offset as u32 / item_height)
}

/// True when both sequences end with the same total delta.
///
/// Summed as i64 so a long sequence cannot overflow into a false match.
pub fn reproducible(a: &[i32], b: &[i32]) -> bool {
    total(a) == total(b)
}

/// One-line overview such as `4 event(s), total 120`.
pub fn summary(events: &[i32]) -> String {
    format!("{} event(s), total {}", events.len(), total(events))
}

/// Sum of a sequence, widened so accumulation never wraps.
fn total(events: &[i32]) -> i64 {
    events.iter().map(|delta| *delta as i64).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_targets_rotary_scroll() {
        assert_eq!(
            command("emulator-5554", 120),
            "adb -s emulator-5554 shell input rotary scroll 120"
        );
        assert_eq!(
            command("wear-1234", -30),
            "adb -s wear-1234 shell input rotary scroll -30"
        );
    }

    #[test]
    fn events_split_a_delta_evenly() {
        assert_eq!(events(120, 4), vec![30, 30, 30, 30]);
        assert_eq!(events(-120, 4), vec![-30, -30, -30, -30]);
        assert_eq!(events(120, 1), vec![120]);
    }

    #[test]
    fn events_give_the_remainder_to_the_last_event() {
        assert_eq!(events(10, 3), vec![3, 3, 4]);
        assert_eq!(events(7, 2), vec![3, 4]);

        // Whatever the split, the events must replay the original delta.
        for delta in [0, 1, 7, 120, -7, -120] {
            for steps in [1, 2, 3, 4, 7] {
                assert_eq!(total(&events(delta, steps)), delta as i64);
            }
        }
    }

    #[test]
    fn events_with_zero_steps_is_empty() {
        assert!(events(120, 0).is_empty());
        assert!(events(-5, 0).is_empty());
    }

    #[test]
    fn negative_events_keep_the_sign() {
        let split = events(-10, 3);
        assert_eq!(split, vec![-3, -3, -4]);
        assert!(split.iter().all(|delta| *delta <= 0));

        // Truncating division gives a zero quotient for small totals, and the
        // remainder still carries the whole negative delta.
        assert_eq!(events(-2, 5), vec![0, 0, 0, 0, -2]);
    }

    #[test]
    fn scroll_position_maps_offset_to_first_visible_row() {
        assert_eq!(scroll_position(&[30, 30, 30, 30], 40, 5), (120, 3));
        assert_eq!(scroll_position(&[10, 25], 10, 5), (35, 3));
        assert_eq!(scroll_position(&[], 40, 5), (0, 0));
    }

    #[test]
    fn scroll_position_never_goes_negative() {
        // Overscrolling up is clamped per event: the 20 afterwards counts.
        assert_eq!(scroll_position(&[-50, 20], 10, 3), (20, 2));
        assert_eq!(scroll_position(&[-50, 20, -100], 10, 3), (0, 0));
    }

    #[test]
    fn scroll_position_handles_degenerate_geometry() {
        assert_eq!(scroll_position(&[50], 0, 5), (50, 0));
        assert_eq!(scroll_position(&[50], 10, 0), (50, 0));
    }

    #[test]
    fn reproducible_compares_total_delta() {
        assert!(reproducible(&[30, 30, 60], &[120]));
        assert!(reproducible(&[], &[0]));
        assert!(!reproducible(&[30, 30, 60], &[119]));
        assert!(!reproducible(&[-120], &[120]));
    }

    #[test]
    fn summary_counts_events_and_totals_them() {
        assert_eq!(summary(&[30, 30, 30, 30]), "4 event(s), total 120");
        assert_eq!(summary(&[-10, 5]), "2 event(s), total -5");
    }

    #[test]
    fn empty_input_is_handled() {
        assert!(events(0, 0).is_empty());
        assert_eq!(scroll_position(&[], 10, 3), (0, 0));
        assert!(reproducible(&[], &[]));
        assert_eq!(summary(&[]), "0 event(s), total 0");
    }
}
