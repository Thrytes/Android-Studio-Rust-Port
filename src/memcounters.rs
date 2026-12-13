//! Per-process memory counters, read independently of a managed heap dump.
//!
//! `/proc/<pid>/status` and meminfo-style text record resident memory as
//! `RSS Anon: 12345 kB` lines. A heap dump answers what the managed runtime
//! holds; these counters answer what the process actually costs on the
//! device, so they are parsed and totalled on their own here.
//!
//! [`parse`] keeps the printed name, value and unit. [`to_bytes`] normalises
//! the unit, and [`summary`] renders the RSS total. Malformed or unrelated
//! lines are skipped instead of causing a panic, and CRLF input is accepted.

/// One recorded memory counter, e.g. `RSS Anon: 12345 kB`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Counter {
    /// Counter label without the trailing colon, e.g. `RSS Anon`.
    pub name: String,
    /// Number exactly as printed.
    pub value: u64,
    /// Unit token exactly as printed, e.g. `kB`.
    pub unit: String,
}

/// Unit suffixes in ascending order; the index is the power of 1024.
const UNITS: [&str; 7] = ["B", "KB", "MB", "GB", "TB", "PB", "EB"];

/// Byte multiplier for a unit token, or `None` if the unit is unknown.
///
/// Android prints `kB` for 1024 bytes, so `kB` and `KiB` mean the same thing
/// here. Casing is ignored because meminfo and app dumps disagree on it.
fn unit_multiplier(unit: &str) -> Option<u64> {
    let upper = unit.trim().to_ascii_uppercase();
    let exponent = match upper.as_str() {
        "B" | "BYTE" | "BYTES" => 0,
        "K" | "KB" | "KIB" => 1,
        "M" | "MB" | "MIB" => 2,
        "G" | "GB" | "GIB" => 3,
        "T" | "TB" | "TIB" => 4,
        _ => return None,
    };
    Some(1u64 << (10 * exponent))
}

/// Parse every `name: value unit` line of `text`, sorted by name.
///
/// A missing unit is treated as bytes so unitless counters such as
/// `HugePages_Total: 0` still survive the round trip through [`to_bytes`].
pub fn parse(text: &str) -> Vec<Counter> {
    let mut counters = Vec::new();

    for raw in text.lines() {
        // `lines` splits CRLF, but a lone trailing CR is cheap to drop.
        let line = raw.trim_end_matches('\r').trim();
        if line.is_empty() {
            continue;
        }
        let Some((name, rest)) = line.split_once(':') else {
            continue;
        };
        let name = name.trim();
        if name.is_empty() {
            continue;
        }
        let mut fields = rest.split_whitespace();
        let Some(value) = fields.next().and_then(|v| v.parse::<u64>().ok()) else {
            continue;
        };
        let unit = fields.next().unwrap_or("B");
        counters.push(Counter {
            name: name.to_string(),
            value,
            unit: unit.to_string(),
        });
    }

    // Sorting here keeps callers from having to care about the file order.
    counters.sort_by(|a, b| a.name.cmp(&b.name));
    counters
}

/// Value of the counter named `name`, compared case-insensitively.
pub fn get(counters: &[Counter], name: &str) -> Option<u64> {
    counters
        .iter()
        .find(|counter| counter.name.eq_ignore_ascii_case(name))
        .map(|counter| counter.value)
}

/// Convert a counter to bytes, or `None` when its unit is unknown.
pub fn to_bytes(counter: &Counter) -> Option<u64> {
    let multiplier = unit_multiplier(&counter.unit)?;
    // A recorded value that overflows u64 bytes is not a usable counter.
    counter.value.checked_mul(multiplier)
}

/// Render `value` (expressed in `unit`) using the largest binary unit.
///
/// Non-byte units always keep one decimal (`12.1 MB`, `48.0 MB`): memory
/// figures are estimates, and the tenth is what separates 12.1 from 12.9.
/// Bytes are whole numbers because a fraction of a byte means nothing.
pub fn format(value: u64, unit: &str) -> String {
    let Some(multiplier) = unit_multiplier(unit) else {
        // Unknown unit: echo the record rather than pretending it is bytes.
        return if unit.is_empty() {
            value.to_string()
        } else {
            format!("{value} {unit}")
        };
    };

    let bytes = value.saturating_mul(multiplier);
    let mut scaled = bytes as f64;
    let mut index = 0;
    // Stop at the last unit so a huge input stays in EB instead of indexing out.
    while scaled >= 1024.0 && index < UNITS.len() - 1 {
        scaled /= 1024.0;
        index += 1;
    }

    if index == 0 {
        format!("{bytes} B")
    } else {
        format!("{scaled:.1} {}", UNITS[index])
    }
}

/// Sum of the values of counters whose name starts with `RSS`.
///
/// Values are added as recorded; [`summary`] normalises them to bytes.
pub fn total(counters: &[Counter]) -> u64 {
    counters
        .iter()
        .filter(|counter| counter.name.starts_with("RSS"))
        .fold(0u64, |sum, counter| sum.saturating_add(counter.value))
}

/// One-line report: counter count and the RSS total in bytes.
pub fn summary(counters: &[Counter]) -> String {
    let rss_bytes = counters
        .iter()
        .filter(|counter| counter.name.starts_with("RSS"))
        // An unknown unit cannot be converted; count its raw value instead of
        // dropping the counter from the report.
        .fold(0u64, |sum, counter| {
            sum.saturating_add(to_bytes(counter).unwrap_or(counter.value))
        });
    format!(
        "{} counter(s), RSS total {}",
        counters.len(),
        format(rss_bytes, "B")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
MemTotal:       1000000 kB
RSS Anon:           12345 kB
RSS File:            2048 kB
Cached:              500 kB
RSS Shmem:            512 B
";

    #[test]
    fn parse_keeps_fields_and_sorts_by_name() {
        let counters = parse(SAMPLE);
        let names: Vec<&str> = counters.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(
            names,
            ["Cached", "MemTotal", "RSS Anon", "RSS File", "RSS Shmem"]
        );
        let anon = counters.iter().find(|c| c.name == "RSS Anon").unwrap();
        assert_eq!(anon.value, 12345);
        assert_eq!(anon.unit, "kB");
    }

    #[test]
    fn get_ignores_case() {
        let counters = parse(SAMPLE);
        assert_eq!(get(&counters, "rss anon"), Some(12345));
        assert_eq!(get(&counters, "RSS FILE"), Some(2048));
        assert_eq!(get(&counters, "CACHED"), Some(500));
        assert_eq!(get(&counters, "missing"), None);
    }

    #[test]
    fn to_bytes_handles_kb_b_and_unknown() {
        let kb = Counter {
            name: "RSS Anon".into(),
            value: 2,
            unit: "kB".into(),
        };
        assert_eq!(to_bytes(&kb), Some(2048));

        let bytes = Counter {
            name: "RSS Shmem".into(),
            value: 512,
            unit: "B".into(),
        };
        assert_eq!(to_bytes(&bytes), Some(512));

        let mib = Counter {
            name: "RSS File".into(),
            value: 3,
            unit: "MiB".into(),
        };
        assert_eq!(to_bytes(&mib), Some(3 * 1024 * 1024));

        let unknown = Counter {
            name: "Odd".into(),
            value: 1,
            unit: "furlongs".into(),
        };
        assert_eq!(to_bytes(&unknown), None);
    }

    #[test]
    fn format_scales_from_the_recorded_unit() {
        assert_eq!(format(12345, "kB"), "12.1 MB");
        assert_eq!(format(48 * 1024, "kB"), "48.0 MB");
        assert_eq!(format(512, "B"), "512 B");
        assert_eq!(format(1024, "B"), "1.0 KB");
    }

    #[test]
    fn total_adds_only_rss_counters() {
        let counters = parse("RSS Anon: 10 kB\nRSS File: 5 kB\nCached: 100 kB\n");
        assert_eq!(total(&counters), 15);
    }

    #[test]
    fn summary_reports_count_and_rss_bytes() {
        let counters = parse("RSS Anon: 4096 kB\nRSS File: 8192 kB\nCached: 1000 kB\n");
        assert_eq!(summary(&counters), "3 counter(s), RSS total 12.0 MB");
    }

    #[test]
    fn empty_input_has_empty_values() {
        let counters = parse("");
        assert!(counters.is_empty());
        assert_eq!(get(&counters, "RSS"), None);
        assert_eq!(total(&counters), 0);
        assert_eq!(summary(&counters), "0 counter(s), RSS total 0 B");
    }
}
