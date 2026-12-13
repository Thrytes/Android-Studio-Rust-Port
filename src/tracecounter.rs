//! Trace counter visualization.
//!
//! A trace counter is a timestamped stream of integer readings, one per line
//! as `ts=<timestamp> value=<counter>`. [`parse`] reads that text, [`plot`]
//! renders it as a one-line ASCII chart, [`normalize`] resamples it to a fixed
//! number of buckets and [`transition`] finds the exact timestamp where the
//! counter moved from one known value to another. Malformed lines are skipped
//! rather than rejected: traces are often pasted from logs that mix in other
//! output.

/// One counter reading at a timestamp.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sample {
    /// Timestamp in the trace's own units.
    pub ts: u64,
    /// Counter value at `ts`.
    pub value: i64,
}

/// Dark-to-light ramp used by [`plot`], low values first.
const RAMP: &[u8] = b" .:-=+*#%@";

/// Parse `ts=<u64> value=<i64>` lines, sorted by timestamp.
///
/// Lines missing either field are ignored. Extra tokens are ignored too, so a
/// line that also carries a counter name still parses.
pub fn parse(text: &str) -> Vec<Sample> {
    let mut samples = Vec::new();

    for line in text.lines() {
        let mut ts = None;
        let mut value = None;
        for token in line.split_whitespace() {
            if let Some(rest) = token.strip_prefix("ts=") {
                ts = rest.parse::<u64>().ok();
            } else if let Some(rest) = token.strip_prefix("value=") {
                value = rest.parse::<i64>().ok();
            }
        }
        // Both halves must be valid; otherwise this is a comment or log noise.
        if let (Some(ts), Some(value)) = (ts, value) {
            samples.push(Sample { ts, value });
        }
    }

    // The file format does not promise order, but every later function does.
    samples.sort_by_key(|sample| sample.ts);
    samples
}

/// Timestamp of the first sample equal to `to` whose previous value was
/// `from`, or `None` when the counter never made that move.
pub fn transition(samples: &[Sample], from: i64, to: i64) -> Option<u64> {
    samples.windows(2).find_map(|pair| {
        if pair[0].value == from && pair[1].value == to {
            Some(pair[1].ts)
        } else {
            None
        }
    })
}

/// Minimum and maximum counter value, `(0, 0)` when there are no samples.
pub fn range(samples: &[Sample]) -> (i64, i64) {
    match samples.split_first() {
        None => (0, 0),
        Some((first, rest)) => rest
            .iter()
            .fold((first.value, first.value), |(low, high), sample| {
                (low.min(sample.value), high.max(sample.value))
            }),
    }
}

/// Render the counter as one line of `width` characters.
///
/// Columns are filled by nearest-neighbour resampling of the samples, then
/// each value is mapped onto the ` .:-=+*#%@` ramp between the trace minimum
/// and maximum. An empty trace still occupies a full line of spaces so that
/// callers can align it with other output.
pub fn plot(samples: &[Sample], width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    if samples.is_empty() {
        return " ".repeat(width);
    }

    let (low, high) = range(samples);
    let mut line = String::with_capacity(width);
    for column in 0..width {
        let index = nearest_index(column, width, samples.len());
        line.push(level_char(samples[index].value, low, high));
    }
    line
}

/// Average value of each of `buckets` equally sized runs of samples.
///
/// Buckets that receive no sample (possible when there are more buckets than
/// samples) are reported as `0`. Averages use integer division, which
/// truncates toward zero.
pub fn normalize(samples: &[Sample], buckets: usize) -> Vec<i64> {
    if buckets == 0 {
        return Vec::new();
    }
    if samples.is_empty() {
        return vec![0; buckets];
    }

    // i128 sums so that many samples at i64::MAX cannot overflow.
    let mut sums = vec![0i128; buckets];
    let mut counts = vec![0u64; buckets];
    for (index, sample) in samples.iter().enumerate() {
        // Boundaries are fractions of the sample count, so each bucket covers
        // the same number of samples (plus or minus one).
        let bucket = index * buckets / samples.len();
        sums[bucket] += sample.value as i128;
        counts[bucket] += 1;
    }

    sums.iter()
        .zip(&counts)
        .map(|(sum, &count)| {
            if count == 0 {
                0
            } else {
                (sum / count as i128) as i64
            }
        })
        .collect()
}

/// One-line description such as `3 sample(s), value 0..10`.
pub fn summary(samples: &[Sample]) -> String {
    let (low, high) = range(samples);
    format!("{} sample(s), value {low}..{high}", samples.len())
}

/// Sample index nearest to the centre of `column` when `len` samples are
/// stretched across `width` columns.
fn nearest_index(column: usize, width: usize, len: usize) -> usize {
    // The column centre is at (column + 0.5) * len / width - 0.5 samples.
    // Rounding that is floor(((2 * column + 1) * len) / (2 * width)), which
    // keeps the whole calculation in integers.
    let numerator = (2 * column as u128 + 1) * len as u128;
    let denominator = 2 * width as u128;
    ((numerator / denominator) as usize).min(len - 1)
}

/// Map a value onto the ramp between `low` and `high`.
fn level_char(value: i64, low: i64, high: i64) -> char {
    if high <= low {
        // A flat trace has no range to stretch; draw it at the bottom.
        return RAMP[0] as char;
    }
    // Widen before subtracting: i64::MIN..i64::MAX would overflow in i64.
    let span = high as i128 - low as i128;
    let offset = value as i128 - low as i128;
    let level = offset * (RAMP.len() as i128 - 1) / span;
    RAMP[level as usize] as char
}

#[cfg(test)]
mod tests {
    use super::*;

    fn samples() -> Vec<Sample> {
        vec![
            Sample { ts: 10, value: 0 },
            Sample { ts: 20, value: 5 },
            Sample { ts: 30, value: 10 },
        ]
    }

    #[test]
    fn parse_two_sorted() {
        let text = "ts=200 value=-3\r\n\
                    noise\n\
                    ts=100   value=7\n\
                    ts=300 value=oops\n";
        assert_eq!(
            parse(text),
            vec![
                Sample { ts: 100, value: 7 },
                Sample { ts: 200, value: -3 },
            ]
        );
    }

    #[test]
    fn transition_found() {
        assert_eq!(transition(&samples(), 5, 10), Some(30));
        assert_eq!(transition(&samples(), 0, 5), Some(20));
    }

    #[test]
    fn transition_not_found() {
        assert_eq!(transition(&samples(), 10, 0), None);
        // 0 and 10 are never adjacent, so there is no direct move.
        assert_eq!(transition(&samples(), 0, 10), None);
    }

    #[test]
    fn range_min_max() {
        assert_eq!(range(&samples()), (0, 10));
        assert_eq!(range(&[Sample { ts: 1, value: 42 }]), (42, 42));
        assert_eq!(range(&[]), (0, 0));
    }

    #[test]
    fn plot_length_and_content() {
        let line = plot(&samples(), 5);
        assert_eq!(line.chars().count(), 5);
        assert_eq!(line, "  =@@");
        assert!(line.chars().all(|c| " .:-=+*#%@".contains(c)));
        assert_eq!(plot(&samples(), 2), " @");
        // A single column sits at the middle of the trace, nearest value 5.
        assert_eq!(plot(&samples(), 1), "=");
        assert_eq!(plot(&samples(), 0), "");
    }

    #[test]
    fn normalize_buckets() {
        let trace = [
            Sample { ts: 1, value: 2 },
            Sample { ts: 2, value: 4 },
            Sample { ts: 3, value: 10 },
            Sample { ts: 4, value: 20 },
        ];
        assert_eq!(normalize(&trace, 2), vec![3, 15]);
        assert_eq!(normalize(&trace, 4), vec![2, 4, 10, 20]);
        // More buckets than samples: the tail buckets stay empty.
        assert_eq!(normalize(&trace[..1], 3), vec![2, 0, 0]);
        assert_eq!(normalize(&[], 2), vec![0, 0]);
        assert_eq!(normalize(&trace, 0), Vec::<i64>::new());
    }

    #[test]
    fn summary_line() {
        assert_eq!(summary(&samples()), "3 sample(s), value 0..10");
    }

    #[test]
    fn empty() {
        assert!(parse("").is_empty());
        assert_eq!(transition(&[], 0, 1), None);
        assert_eq!(range(&[]), (0, 0));
        assert_eq!(plot(&[], 4), "    ");
        assert_eq!(normalize(&[], 2), vec![0, 0]);
        assert_eq!(summary(&[]), "0 sample(s), value 0..0");
    }
}
