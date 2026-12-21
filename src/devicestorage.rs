//! Device storage: free space on the connected device's data partition.
//!
//! Under one "storage" label the IDE can show two unrelated numbers: the
//! device's `/data` partition (adb/df/dumpsys) and the host machine's disk.
//! Mixing them up yields nonsense such as "4 TB free" for a phone, so
//! `distinguish` labels the source and the UI keeps the two apart. Sizes are
//! binary (1024) like the rest of the Android tooling, std only, and nothing
//! here panics on malformed output.

/// One binary kilobyte - the unit `df` reports in.
const KB: u64 = 1024;
/// One binary megabyte.
const MB: u64 = 1024 * KB;
/// One binary gigabyte.
const GB: u64 = 1024 * MB;

/// Parse a human size such as `12G`, `512M`, `1024` or `1.5G`.
///
/// Units are binary and case-insensitive; a decimal part is rounded to the
/// nearest whole byte. Returns `None` for empty, negative or unknown input.
pub fn parse_size(value: &str) -> Option<u64> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    // Digits and at most one dot form the number; the rest is the unit.
    let number_end = value
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(value.len());
    let (number, unit) = value.split_at(number_end);
    let multiplier = unit_multiplier(unit.trim())?;

    let (int_digits, frac_digits) = match number.split_once('.') {
        Some((int, frac)) => (int, frac),
        None => (number, ""),
    };
    if int_digits.is_empty() || !int_digits.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    // A second dot lands in `frac` and fails the digit check.
    if !frac_digits.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    if number.contains('.') && frac_digits.is_empty() {
        return None;
    }

    // Exact integer math keeps 1.5G on the byte instead of near it.
    let mut combined: u128 = 0;
    for digit in int_digits.chars().chain(frac_digits.chars()) {
        combined = combined
            .checked_mul(10)?
            .checked_add((digit as u8 - b'0') as u128)?;
    }
    let denominator = 10u128.checked_pow(u32::try_from(frac_digits.len()).ok()?)?;
    let scaled = combined.checked_mul(multiplier as u128)?;
    // Round half up so a typed size stays as close as possible to what was meant.
    let rounded = scaled.checked_add(denominator / 2)? / denominator;
    u64::try_from(rounded).ok()
}

/// Byte multiplier for a unit token, or `None` when it is not a size unit.
fn unit_multiplier(unit: &str) -> Option<u64> {
    let exponent = match unit.to_ascii_uppercase().as_str() {
        "" | "B" => 0,
        "K" | "KB" => 1,
        "M" | "MB" => 2,
        "G" | "GB" => 3,
        "T" | "TB" => 4,
        _ => return None,
    };
    Some(1u64 << (10 * exponent))
}

/// Read `(free, total)` bytes from `df /data` or dumpsys-style output.
pub fn parse_df(text: &str) -> Option<(u64, u64)> {
    parse_df_table(text).or_else(|| parse_dumpsys(text))
}

/// Parse a `Filesystem 1K-blocks Used Available Use% Mounted` table.
fn parse_df_table(text: &str) -> Option<(u64, u64)> {
    // df's default column order; the header below overrides it when present.
    let mut blocks_col = 1;
    let mut available_col = 3;
    let mut fallback = None;
    for line in text.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.is_empty() {
            continue;
        }
        if let Some(pos) = fields
            .iter()
            .position(|f| f.eq_ignore_ascii_case("1K-blocks"))
        {
            blocks_col = pos;
            if let Some(avail) = fields
                .iter()
                .position(|f| f.eq_ignore_ascii_case("Available"))
            {
                available_col = avail;
            }
            continue;
        }
        let total = match fields.get(blocks_col).and_then(|f| f.parse::<u64>().ok()) {
            Some(v) => v,
            None => continue,
        };
        let free = match fields
            .get(available_col)
            .and_then(|f| f.parse::<u64>().ok())
        {
            Some(v) => v,
            None => continue,
        };
        // df reports 1K blocks; the UI needs bytes.
        let pair = (free.checked_mul(KB)?, total.checked_mul(KB)?);
        // Prefer the /data row when df printed several filesystems.
        if fields.contains(&"/data") {
            return Some(pair);
        }
        if fallback.is_none() {
            fallback = Some(pair);
        }
    }
    fallback
}

/// Parse `Data: 128G total, 30G free` from dumpsys-style output.
fn parse_dumpsys(text: &str) -> Option<(u64, u64)> {
    // Prefer the line naming the data partition; dumpsys prints every one.
    let line = text
        .lines()
        .find(|l| l.to_ascii_lowercase().contains("data"))
        .unwrap_or(text);
    let tokens: Vec<&str> = line.split_whitespace().collect();
    let mut total = None;
    let mut free = None;
    // A size is labelled by the token that follows it.
    for pair in tokens.windows(2) {
        let label = pair[1].trim_end_matches(',');
        if label.eq_ignore_ascii_case("total") && total.is_none() {
            total = parse_size(pair[0]);
        } else if label.eq_ignore_ascii_case("free") && free.is_none() {
            free = parse_size(pair[0]);
        }
    }
    Some((free?, total?))
}

/// Format bytes as GB or MB with one decimal: `30.0 GB`, `512.0 MB`.
pub fn format(bytes: u64) -> String {
    // GB is the useful scale for a modern phone; MB keeps small values readable.
    if bytes >= GB {
        format!("{:.1} GB", bytes as f64 / GB as f64)
    } else {
        format!("{:.1} MB", bytes as f64 / MB as f64)
    }
}

/// Free space as a percentage of total, one decimal; 0.0 when total is 0.
pub fn percent(free: u64, total: u64) -> f32 {
    if total == 0 {
        return 0.0;
    }
    // One decimal: the badge refreshes constantly and more digits just jitter.
    let pct = free as f64 * 100.0 / total as f64;
    ((pct * 10.0).round() / 10.0) as f32
}

/// Whether free space is strictly below `threshold`.
pub fn low(free: u64, threshold: u64) -> bool {
    // Equality still counts as enough; only being under the line is low.
    free < threshold
}

/// One-line label: `device 30.0 GB free of 128.0 GB (23.4%)`.
pub fn summary(free: u64, total: u64) -> String {
    format!(
        "device {} free of {} ({:.1}%)",
        format(free),
        format(total),
        percent(free, total)
    )
}

/// Label where a storage figure came from: `device`, `host` or `unknown`.
///
/// The UI must never mix the two disks, so an unlabelled number is `unknown`
/// rather than a guess.
pub fn distinguish(source: &str) -> &'static str {
    let source = source.trim();
    if source.is_empty() {
        return "unknown";
    }
    // A Windows drive letter only appears in host paths; adb output is POSIX.
    // Checked first so a host path that happens to mention adb stays host.
    if has_drive_letter(source) {
        return "host";
    }
    let lower = source.to_ascii_lowercase();
    if [
        "adb",
        "dumpsys",
        "/data",
        "/dev/block",
        "1k-blocks",
        "emulator",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
    {
        return "device";
    }
    "unknown"
}

/// One labelled storage reading.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    /// `device`, `host` or `unknown`, from [`distinguish`].
    pub source: &'static str,
    pub free: u64,
    pub total: u64,
    pub percent: f32,
    /// True when free space is under the threshold.
    pub low: bool,
    pub summary: String,
}

/// Parse a storage dump and label where it came from.
///
/// `source` is the command or path that produced `text`; `threshold` marks a
/// low-space warning. `None` when no storage numbers are readable.
pub fn reading(source: &str, text: &str, threshold: u64) -> Option<Reading> {
    let (free, total) = parse_df(text)?;
    Some(Reading {
        source: distinguish(source),
        percent: percent(free, total),
        low: low(free, threshold),
        summary: summary(free, total),
        free,
        total,
    })
}

/// Whether `text` contains a Windows drive prefix such as `C:\` or `D:/`.
fn has_drive_letter(text: &str) -> bool {
    let bytes = text.as_bytes();
    (0..bytes.len().saturating_sub(1)).any(|i| {
        bytes[i].is_ascii_alphabetic()
            && bytes[i + 1] == b':'
            && matches!(bytes.get(i + 2), Some(b'\\') | Some(b'/') | None)
            // Keeps URL schemes such as http:// from looking like a drive.
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_size_reads_binary_units() {
        assert_eq!(parse_size("12G"), Some(12 * GB));
        assert_eq!(parse_size("512M"), Some(512 * MB));
        assert_eq!(parse_size("1024"), Some(1024));
        assert_eq!(parse_size("1.5G"), Some(GB + GB / 2));
        assert_eq!(parse_size("2 gb"), Some(2 * GB));
        assert_eq!(parse_size(" 8K "), Some(8 * KB));
    }

    #[test]
    fn parse_size_rejects_malformed_values() {
        assert_eq!(parse_size(""), None);
        assert_eq!(parse_size("   "), None);
        assert_eq!(parse_size("G"), None);
        assert_eq!(parse_size("-1G"), None);
        assert_eq!(parse_size("1.2.3G"), None);
        assert_eq!(parse_size("1."), None);
        assert_eq!(parse_size("12X"), None);
        assert_eq!(parse_size("1e3"), None);
    }

    #[test]
    fn parse_df_reads_available_and_total_columns() {
        let text = "Filesystem      1K-blocks     Used Available Use% Mounted on\n\
                    /dev/block/dm-60  26214400 13107200  13107200  50% /data\n";
        assert_eq!(parse_df(text), Some((13107200 * KB, 26214400 * KB)));
    }

    #[test]
    fn parse_df_reads_dumpsys_style() {
        assert_eq!(
            parse_df("Data: 128G total, 30G free"),
            Some((30 * GB, 128 * GB))
        );
    }

    #[test]
    fn parse_df_returns_none_without_numbers() {
        assert_eq!(
            parse_df("Filesystem 1K-blocks Used Available Use% Mounted"),
            None
        );
        assert_eq!(parse_df("no storage information"), None);
    }

    #[test]
    fn format_uses_gb_and_mb_with_one_decimal() {
        assert_eq!(format(0), "0.0 MB");
        assert_eq!(format(512 * KB), "0.5 MB");
        assert_eq!(format(MB), "1.0 MB");
        assert_eq!(format(GB), "1.0 GB");
        assert_eq!(format(GB + GB / 2), "1.5 GB");
        assert_eq!(format(30 * GB), "30.0 GB");
    }

    #[test]
    fn percent_is_one_decimal_and_zero_when_total_is_zero() {
        assert_eq!(percent(0, 0), 0.0);
        assert_eq!(percent(5, 0), 0.0);
        assert_eq!(percent(1, 2), 50.0);
        assert_eq!(format!("{:.1}", percent(30 * GB, 128 * GB)), "23.4");
    }

    #[test]
    fn low_is_strictly_below_threshold() {
        assert!(low(100, 200));
        assert!(!low(200, 200));
        assert!(!low(300, 200));
    }

    #[test]
    fn summary_names_the_device_and_mixes_free_with_total() {
        assert_eq!(
            summary(30 * GB, 128 * GB),
            "device 30.0 GB free of 128.0 GB (23.4%)"
        );
        assert_eq!(summary(0, 0), "device 0.0 MB free of 0.0 MB (0.0%)");
    }

    #[test]
    fn distinguish_keeps_device_and_host_space_apart() {
        assert_eq!(distinguish("adb shell df /data"), "device");
        assert_eq!(
            distinguish("/dev/block/dm-60 26214400 13107200 13107200 50% /data"),
            "device"
        );
        assert_eq!(distinguish(r"C:\Users\ADMIN\AppData"), "host");
        assert_eq!(distinguish("D:/PROJECTS/ANDROID STUDIO RUST PORT"), "host");
        assert_eq!(distinguish("128.0 GB"), "unknown");
        assert_eq!(distinguish("hello"), "unknown");
    }

    #[test]
    fn empty_input_is_never_guessed() {
        assert_eq!(parse_size(""), None);
        assert_eq!(parse_df(""), None);
        assert_eq!(parse_df("   \n  "), None);
        assert_eq!(distinguish(""), "unknown");
        assert_eq!(reading("adb -s x shell df /data", "", GB), None);
    }

    #[test]
    fn reading_labels_the_device_and_its_numbers() {
        let df = "Filesystem 1K-blocks Used Available Use% Mounted\n\
                  /dev/block/dm-60 26214400 13107200 13107200 50% /data\n";
        let reading = reading("adb -s emulator-5554 shell df /data", df, GB).unwrap();
        assert_eq!(reading.source, "device");
        assert_eq!(reading.free, 13107200 * KB);
        assert_eq!(reading.total, 26214400 * KB);
        assert_eq!(reading.percent, 50.0);
        assert!(!reading.low);
        assert_eq!(reading.summary, "device 12.5 GB free of 25.0 GB (50.0%)");
    }

    #[test]
    fn reading_keeps_host_and_device_apart_and_flags_low_space() {
        let df = "Data: 128G total, 0.5G free\n";
        let host = reading(r"C:\Users\ADMIN", df, GB).unwrap();
        assert_eq!(host.source, "host");
        assert!(host.low);
        let unknown = reading("128.0 GB", df, 0).unwrap();
        assert_eq!(unknown.source, "unknown");
        assert!(!unknown.low);
    }
}
