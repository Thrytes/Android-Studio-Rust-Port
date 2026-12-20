//! Request timing phases: separate time spent waiting for a response from
//! time spent transferring the body.
//!
//! Catalog item RS-798. The network inspector shows a request as a small set
//! of phases (`waiting`, `transferring`, `total`). Waiting is time the client
//! spends idle after sending the request, before the first byte of the
//! response arrives; transferring is the body download. The phases are
//! sampled separately, so they can disagree with the total by a few
//! milliseconds. The helpers here parse the phase lines, reconcile that drift
//! and render the split for the UI.
//!
//! Everything is std only and free of crate references, so the file can be
//! compiled and tested on its own as a crate root.

/// Parse phase durations from lines like `waiting 120 ms`.
///
/// Order is preserved exactly as written. Lines that are not a
/// `<name> <number> ms` triple are skipped, so a missing `total` line yields
/// fewer entries instead of failing the whole block.
pub fn parse(text: &str) -> Vec<(String, u64)> {
    let mut phases = Vec::new();
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let (Some(name), Some(value), Some("ms")) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let Ok(value) = value.parse::<u64>() else {
            continue;
        };
        phases.push((name.to_string(), value));
    }
    phases
}

/// Reconcile separately measured phases so they add up to `total`.
///
/// Waiting and transferring are sampled independently and can drift from the
/// total by a few milliseconds. The larger phase is trusted as measured; the
/// smaller one absorbs the difference. A phase larger than the total is
/// capped, so the pair always sums to `total`.
pub fn split(waiting: u64, transferring: u64, total: u64) -> (u64, u64) {
    if waiting >= transferring {
        let waiting = waiting.min(total);
        (waiting, total - waiting)
    } else {
        let transferring = transferring.min(total);
        (total - transferring, transferring)
    }
}

/// Share of the total spent waiting, in percent rounded to one decimal.
///
/// A zero total returns `0.0` rather than `NaN`, so a request that never
/// completed still renders.
pub fn percent_waiting(waiting: u64, total: u64) -> f32 {
    if total == 0 {
        return 0.0;
    }
    let percent = waiting as f32 / total as f32 * 100.0;
    // Round to one decimal so float noise never reaches the display.
    (percent * 10.0).round() / 10.0
}

/// Waiting, transferring and total read from phase text, reconciled.
///
/// Names are matched case-insensitively and the last line for a name wins, so
/// a repeated sample does not silently keep the first value. Missing `total`
/// (or either phase) returns `None`; the pair is passed through [`split`] so
/// it always sums to the total.
pub fn from_text(text: &str) -> Option<(u64, u64, u64)> {
    let phases = parse(text);
    let value = |name: &str| {
        phases
            .iter()
            .rev()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| *value)
    };
    let total = value("total")?;
    let (waiting, transferring) = split(value("waiting")?, value("transferring")?, total);
    Some((waiting, transferring, total))
}

/// One-line phase label: `waited 120 ms, transferred 300 ms`.
pub fn label(waiting: u64, transferring: u64) -> String {
    format!("waited {waiting} ms, transferred {transferring} ms")
}

/// Readable split: `40% waiting, 60% transferring`.
///
/// Reuses [`percent_waiting`]. `f32` display drops a trailing `.0`, so exact
/// shares stay short while fractional ones keep their decimal.
pub fn summary(waiting: u64, transferring: u64) -> String {
    let total = waiting + transferring;
    format!(
        "{}% waiting, {}% transferring",
        percent_waiting(waiting, total),
        percent_waiting(transferring, total)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_three_phases_in_order() {
        let phases = parse("waiting 120 ms\ntransferring 300 ms\ntotal 420 ms");
        assert_eq!(
            phases,
            vec![
                ("waiting".to_string(), 120),
                ("transferring".to_string(), 300),
                ("total".to_string(), 420),
            ]
        );
    }

    #[test]
    fn parses_without_total() {
        let phases = parse("waiting 120 ms\ntransferring 300 ms");
        assert_eq!(
            phases,
            vec![
                ("waiting".to_string(), 120),
                ("transferring".to_string(), 300),
            ]
        );
    }

    #[test]
    fn empty_text_has_no_phases() {
        assert!(parse("").is_empty());
        assert!(parse(" \n\t\n").is_empty());
    }

    #[test]
    fn split_reconciles_drift() {
        // Transfer is trusted at 300 ms, so waiting absorbs the 20 ms drift.
        assert_eq!(split(120, 300, 400), (100, 300));
    }

    #[test]
    fn split_keeps_exact_values() {
        assert_eq!(split(120, 300, 420), (120, 300));
        // The pair still sums to the total when a phase overshoots it.
        assert_eq!(split(500, 100, 420), (420, 0));
    }

    #[test]
    fn percent_waiting_rounds_to_one_decimal() {
        assert_eq!(percent_waiting(120, 420), 28.6);
        assert_eq!(percent_waiting(300, 420), 71.4);
    }

    #[test]
    fn percent_waiting_with_zero_total() {
        assert_eq!(percent_waiting(120, 0), 0.0);
    }

    #[test]
    fn from_text_reconciles_the_phases() {
        assert_eq!(
            from_text("waiting 120 ms\ntransferring 300 ms\ntotal 400 ms"),
            Some((100, 300, 400))
        );
        // Names are case-insensitive and the last sample wins.
        assert_eq!(
            from_text("Waiting 50 ms\nwaiting 120 ms\ntransferring 300 ms\ntotal 420 ms"),
            Some((120, 300, 420))
        );
        // Without a total there is nothing to reconcile against.
        assert_eq!(from_text("waiting 120 ms\ntransferring 300 ms"), None);
        assert_eq!(from_text(""), None);
    }

    #[test]
    fn label_names_both_phases() {
        assert_eq!(label(120, 300), "waited 120 ms, transferred 300 ms");
    }

    #[test]
    fn summary_shows_the_share() {
        assert_eq!(summary(40, 60), "40% waiting, 60% transferring");
        assert_eq!(summary(120, 300), "28.6% waiting, 71.4% transferring");
    }
}
