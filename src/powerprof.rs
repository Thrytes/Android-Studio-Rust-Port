//! Power-rail profiling: rail samples in, energy and top consumers out.
//!
//! A power monitor reports one rail at a time as `name ts micro_amps`, e.g.
//! `SBM 1000 250000`: rail SBM drew 250000 µA at millisecond 1000. Samples of
//! one rail are normally 1 ms apart; when timestamps show a longer gap the
//! reading covers it, and the final reading covers one step. Energy is current
//! times duration: 1 µA for 1 ms is 1 nJ, so accumulated µA·ms is divided by
//! 1000 for microjoules.
//!
//! Everything is std only: this module is also verified standalone as its own
//! crate root.

use std::collections::{BTreeMap, BTreeSet};

/// One power-rail sample at a point in time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rail {
    /// Rail name, e.g. `SBM` or `VDD_CPU`.
    pub name: String,
    /// Milliseconds on the capture timeline.
    pub ts: u64,
    /// Current draw in microamperes.
    pub micro_amps: u64,
}

/// Parse `name ts micro_amps` lines.
///
/// Blank or malformed lines are skipped; the input order is kept because it
/// is the capture timeline.
pub fn parse(text: &str) -> Vec<Rail> {
    let mut rails = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let mut fields = line.split_whitespace();
        let (Some(name), Some(ts), Some(micro_amps)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        // Extra tokens mean this is not a plain sample row.
        if fields.next().is_some() {
            continue;
        }
        let (Ok(ts), Ok(micro_amps)) = (ts.parse::<u64>(), micro_amps.parse::<u64>()) else {
            continue;
        };
        rails.push(Rail {
            name: name.to_string(),
            ts,
            micro_amps,
        });
    }
    rails
}

/// Energy per rail in nanojoules, keyed by rail name.
///
/// Each rail has its own timeline, so samples are grouped first, sorted by
/// timestamp, and charged for the time until their successor. The last sample
/// has no successor and covers one 1 ms step.
fn per_rail(readings: &[Rail]) -> BTreeMap<String, u128> {
    let mut samples: BTreeMap<&str, Vec<(u64, u64)>> = BTreeMap::new();
    for rail in readings {
        samples
            .entry(rail.name.as_str())
            .or_default()
            .push((rail.ts, rail.micro_amps));
    }
    let mut totals = BTreeMap::new();
    for (name, mut samples) in samples {
        // Timestamps can arrive out of order; a duration only makes sense on
        // a sorted timeline.
        samples.sort_by_key(|(ts, _)| *ts);
        let mut nano = 0u128;
        for (i, (ts, micro_amps)) in samples.iter().enumerate() {
            let duration = match samples.get(i + 1) {
                Some((next, _)) => next.saturating_sub(*ts),
                None => 1,
            };
            // u128 keeps a long trace from overflowing; µA × ms is nJ.
            nano = nano.saturating_add(u128::from(*micro_amps) * u128::from(duration));
        }
        totals.insert(name.to_string(), nano);
    }
    totals
}

/// Convert nanojoules to microjoules, flooring and clamping to `u64`.
fn to_micro_joules(nanojoules: u128) -> u64 {
    // 1 µA × 1 ms = 1 nJ; integer division floors, so sub-µJ traces report 0.
    (nanojoules / 1000).min(u128::from(u64::MAX)) as u64
}

/// Total energy of the readings in microjoules.
pub fn energy_micro_joules(readings: &[Rail]) -> u64 {
    let nano = per_rail(readings)
        .values()
        .fold(0u128, |sum, rail| sum.saturating_add(*rail));
    to_micro_joules(nano)
}

/// The `limit` rails drawing the most energy, in microjoules.
///
/// Energy ranks first because a brief high-current rail can matter less than
/// a steady one; names break ties deterministically.
pub fn top_rails(readings: &[Rail], limit: usize) -> Vec<(String, u64)> {
    let mut ranked: Vec<(String, u64)> = per_rail(readings)
        .into_iter()
        .map(|(name, nano)| (name, to_micro_joules(nano)))
        .collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    ranked.truncate(limit);
    ranked
}

/// One line totalling the capture: samples, rails and energy.
pub fn summary(readings: &[Rail]) -> String {
    let names: BTreeSet<&str> = readings.iter().map(|rail| rail.name.as_str()).collect();
    format!(
        "{} sample(s), {} rail(s), {} uJ",
        readings.len(),
        names.len(),
        energy_micro_joules(readings)
    )
}

/// Samples inside the half-open interval `[start, end)`.
///
/// A workload is one time range of a longer capture; the end is exclusive so
/// consecutive ranges never count a boundary sample twice.
pub fn within(readings: &[Rail], start: u64, end: u64) -> Vec<Rail> {
    readings
        .iter()
        .filter(|rail| rail.ts >= start && rail.ts < end)
        .cloned()
        .collect()
}

/// Capture span in milliseconds: last timestamp minus first, at least one step.
pub fn duration_ms(readings: &[Rail]) -> u64 {
    let Some(first) = readings.iter().map(|rail| rail.ts).min() else {
        return 0;
    };
    let last = readings
        .iter()
        .map(|rail| rail.ts)
        .max()
        .unwrap_or(first);
    last.saturating_sub(first).saturating_add(1)
}

/// The sample drawing the most current, ties broken by rail name.
pub fn peak(readings: &[Rail]) -> Option<&Rail> {
    readings.iter().max_by(|a, b| {
        a.micro_amps
            .cmp(&b.micro_amps)
            .then_with(|| b.name.cmp(&a.name))
    })
}

/// Average current over the capture in microamperes.
///
/// Total energy divided by the span; zero for an empty capture. Sub-unit
/// rounding comes from the same integer energy the panel shows.
pub fn average_micro_amps(readings: &[Rail]) -> u64 {
    let duration = duration_ms(readings);
    if duration == 0 {
        return 0;
    }
    let nano = per_rail(readings)
        .values()
        .fold(0u128, |sum, rail| sum.saturating_add(*rail));
    // 1 nJ / 1 ms = 1 µA.
    (nano / u128::from(duration)).min(u128::from(u64::MAX)) as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rail(name: &str, ts: u64, micro_amps: u64) -> Rail {
        Rail {
            name: name.to_string(),
            ts,
            micro_amps,
        }
    }

    #[test]
    fn parses_rail_samples() {
        let text = "SBM 1000 250000\nVDD_CPU 1000 900000\n";
        assert_eq!(
            parse(text),
            vec![rail("SBM", 1000, 250000), rail("VDD_CPU", 1000, 900000)]
        );
    }

    #[test]
    fn malformed_lines_are_skipped() {
        let text = "SBM 1000 250000\n\nSBM x 1\nSBM 1 2 3\nonly name\n";
        assert_eq!(parse(text), vec![rail("SBM", 1000, 250000)]);
    }

    #[test]
    fn empty_input_yields_no_rails() {
        assert!(parse("").is_empty());
        assert!(parse("\n \n").is_empty());
    }

    #[test]
    fn energy_uses_time_to_the_next_sample_and_one_step_for_the_last() {
        // 1000 µA for 2 ms plus 2000 µA for the final 1 ms = 4000 nJ = 4 µJ.
        let readings = vec![rail("SBM", 0, 1000), rail("SBM", 2, 2000)];
        assert_eq!(energy_micro_joules(&readings), 4);
    }

    #[test]
    fn energy_handles_out_of_order_samples() {
        let readings = vec![rail("SBM", 2, 1000), rail("SBM", 0, 1000)];
        assert_eq!(energy_micro_joules(&readings), 3);
    }

    #[test]
    fn rails_are_measured_independently() {
        // a: 1000 nJ + 1000 nJ, b: 500 nJ; total 2500 nJ floors to 2 µJ.
        let readings = vec![rail("a", 0, 1000), rail("b", 0, 500), rail("a", 1, 1000)];
        assert_eq!(energy_micro_joules(&readings), 2);
    }

    #[test]
    fn top_rails_ranks_by_energy_and_limits() {
        let readings = vec![rail("low", 0, 100), rail("high", 0, 3000), rail("mid", 0, 1000)];
        assert_eq!(
            top_rails(&readings, 2),
            vec![("high".to_string(), 3), ("mid".to_string(), 1)]
        );
        assert!(top_rails(&readings, 0).is_empty());
    }

    #[test]
    fn summary_counts_samples_rails_and_energy() {
        let readings = vec![rail("a", 0, 1000), rail("a", 1, 1000), rail("b", 0, 500)];
        // a: 2000 nJ, b: 500 nJ; 2500 nJ floors to 2 µJ.
        assert_eq!(summary(&readings), "3 sample(s), 2 rail(s), 2 uJ");
        assert_eq!(summary(&[]), "0 sample(s), 0 rail(s), 0 uJ");
    }

    #[test]
    fn within_keeps_the_half_open_interval() {
        let readings = vec![
            rail("a", 0, 1),
            rail("a", 5, 1),
            rail("a", 10, 1),
        ];
        let kept = within(&readings, 5, 10);
        assert_eq!(kept, vec![rail("a", 5, 1)]);
        assert!(within(&readings, 20, 30).is_empty());
    }

    #[test]
    fn duration_and_average_describe_the_capture() {
        // Two samples: 1000 µA for 2 ms, 2000 µA for 1 ms = 4000 nJ.
        let readings = vec![rail("SBM", 0, 1000), rail("SBM", 2, 2000)];
        assert_eq!(duration_ms(&readings), 3);
        assert_eq!(average_micro_amps(&readings), 1333);
        assert_eq!(duration_ms(&[]), 0);
        assert_eq!(average_micro_amps(&[]), 0);
    }

    #[test]
    fn peak_is_the_highest_current_with_a_stable_tie() {
        let readings = vec![rail("b", 0, 500), rail("a", 0, 500), rail("c", 0, 100)];
        assert_eq!(peak(&readings).unwrap().name, "a");
        assert_eq!(peak(&[]), None);
    }
}
