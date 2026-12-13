//! Packet-loss accounting for a saved trace capture.
//!
//! A capture is only as good as the packets that reached the file. The trace
//! writer leaves a short summary next to the capture (`1200 read, 30 lost,
//! ...`), and this module turns that text into a [`Loss`], decides whether the
//! capture is complete, and renders the diagnostic shown to the user.

/// Packet counters reported for one capture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Loss {
    /// Packets successfully read from the capture.
    pub read: u64,
    /// Packets the writer never wrote.
    pub lost: u64,
    /// Packets written but discarded before they could be used.
    pub dropped: u64,
    /// Whether the capture ended before the writer finished.
    pub truncated: bool,
}

/// Parse a capture summary such as
/// `packets: 1200 read, 30 lost, 5 dropped` plus `truncated=true`.
///
/// Numbers are paired with the label that follows them, so the `packets:`
/// prefix and separator punctuation need no fixed grammar. Missing fields stay
/// at zero: older writers may not report dropped packets or truncation at all.
pub fn parse(text: &str) -> Loss {
    let mut loss = Loss {
        read: 0,
        lost: 0,
        dropped: 0,
        truncated: false,
    };

    // Commas both separate fields and trail values, so treating them as
    // whitespace makes `5 dropped,` and `5 dropped` equivalent.
    let tokens: Vec<&str> = text
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|token| !token.is_empty())
        .collect();

    for (index, token) in tokens.iter().enumerate() {
        if let Some((key, value)) = token.split_once('=') {
            if key.eq_ignore_ascii_case("truncated") {
                loss.truncated = value.eq_ignore_ascii_case("true") || value == "1";
            }
            continue;
        }

        let Ok(number) = token.parse::<u64>() else {
            continue;
        };
        // The label follows its number. An unknown label is ignored rather
        // than attributed to the previous counter.
        let Some(label) = tokens.get(index + 1) else {
            continue;
        };
        let label = label.trim_end_matches(':');
        if label.eq_ignore_ascii_case("read") {
            loss.read = number;
        } else if label.eq_ignore_ascii_case("lost") {
            loss.lost = number;
        } else if label.eq_ignore_ascii_case("dropped") {
            loss.dropped = number;
        }
    }

    loss
}

/// Whether the capture has every packet and was not cut off.
pub fn is_complete(loss: &Loss) -> bool {
    loss.lost == 0 && loss.dropped == 0 && !loss.truncated
}

/// Human-readable reason a capture is unusable, or that it is complete.
pub fn diagnostic(loss: &Loss) -> String {
    if is_complete(loss) {
        return "complete capture".to_string();
    }

    // A capture can lose packets and be cut off at the same time; report both
    // reasons so fixing one does not make the trace look healthy.
    let mut reasons = Vec::new();
    if loss.lost > 0 || loss.dropped > 0 {
        reasons.push(format!(
            "{} packet(s) lost, {} dropped",
            loss.lost, loss.dropped
        ));
    }
    if loss.truncated {
        reasons.push("truncated".to_string());
    }
    format!("incomplete capture: {}", reasons.join(", "))
}

/// Share of `total` packets that never made it into the capture, in percent.
///
/// The result is rounded to two decimals because it is shown next to a count.
/// An empty capture has no share to report, so it returns `0.0` instead of
/// dividing by zero.
pub fn percent(loss: &Loss, total: u64) -> f32 {
    if total == 0 {
        return 0.0;
    }

    // Sum in u128 so two large counters cannot wrap before the conversion.
    let missing = u128::from(loss.lost) + u128::from(loss.dropped);
    let share = missing as f64 / total as f64 * 100.0;
    // Round in f64 before narrowing so the f32 matches the two printed decimals.
    ((share * 100.0).round() / 100.0) as f32
}

/// Combine two captures, keeping every loss reason.
pub fn merge(a: &Loss, b: &Loss) -> Loss {
    Loss {
        // Counters come from files, so saturate rather than wrap on absurd input.
        read: a.read.saturating_add(b.read),
        lost: a.lost.saturating_add(b.lost),
        dropped: a.dropped.saturating_add(b.dropped),
        // One truncated half makes the merged capture incomplete.
        truncated: a.truncated || b.truncated,
    }
}

/// One-line summary, e.g. `1200 read, 30 lost (2.50%)`.
///
/// `read` is the denominator because it is the packet count the capture
/// actually contains; no larger total is known here.
pub fn summary(loss: &Loss) -> String {
    format!(
        "{} read, {} lost ({:.2}%)",
        loss.read,
        loss.lost,
        percent(loss, loss.read)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loss(read: u64, lost: u64, dropped: u64, truncated: bool) -> Loss {
        Loss {
            read,
            lost,
            dropped,
            truncated,
        }
    }

    #[test]
    fn parses_full_summary() {
        let parsed = parse("packets: 1200 read, 30 lost, 5 dropped\ntruncated=true");
        assert_eq!(parsed, loss(1200, 30, 5, true));
    }

    #[test]
    fn parse_defaults_missing_fields() {
        assert_eq!(parse("packets: 7 read"), loss(7, 0, 0, false));
        assert_eq!(parse("truncated=false"), loss(0, 0, 0, false));
    }

    #[test]
    fn empty_text_is_empty_loss() {
        assert_eq!(parse(""), loss(0, 0, 0, false));
        assert_eq!(parse(" , \n"), loss(0, 0, 0, false));
    }

    #[test]
    fn completeness_requires_no_loss_and_no_truncation() {
        assert!(is_complete(&loss(10, 0, 0, false)));
        assert!(!is_complete(&loss(10, 1, 0, false)));
        assert!(!is_complete(&loss(10, 0, 1, false)));
        assert!(!is_complete(&loss(10, 0, 0, true)));
    }

    #[test]
    fn diagnostic_names_packet_loss() {
        assert_eq!(
            diagnostic(&loss(1200, 30, 5, false)),
            "incomplete capture: 30 packet(s) lost, 5 dropped"
        );
    }

    #[test]
    fn diagnostic_names_truncation() {
        assert_eq!(
            diagnostic(&loss(1200, 0, 0, true)),
            "incomplete capture: truncated"
        );
    }

    #[test]
    fn diagnostic_reports_complete_capture() {
        assert_eq!(diagnostic(&loss(1200, 0, 0, false)), "complete capture");
    }

    #[test]
    fn percent_is_share_of_total() {
        // (30 + 5) / 1200 * 100 = 2.916..., rounded to 2.92.
        assert_eq!(percent(&loss(0, 30, 5, false), 1200), 2.92);
        assert_eq!(percent(&loss(0, 0, 0, false), 1200), 0.0);
        assert_eq!(percent(&loss(0, 30, 5, false), 0), 0.0);
    }

    #[test]
    fn merge_sums_counts_and_keeps_truncation() {
        let a = loss(100, 3, 1, false);
        let b = loss(50, 2, 4, true);

        assert_eq!(merge(&a, &b), loss(150, 5, 5, true));
        // OR is symmetric: either side being truncated is enough.
        assert_eq!(merge(&b, &a), loss(150, 5, 5, true));
    }

    #[test]
    fn summary_shows_read_and_loss_rate() {
        assert_eq!(
            summary(&loss(1200, 30, 0, false)),
            "1200 read, 30 lost (2.50%)"
        );
    }
}
