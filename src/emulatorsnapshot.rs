//! Emulator snapshot management for the running device.
//!
//! The emulator console exposes quick-boot snapshots over `adb emu avd
//! snapshot`: `list` prints one line per snapshot with a human-readable size and
//! age, and `save`/`load` take a snapshot name. This module parses that output,
//! validates user-chosen names, builds the adb commands and renders a snapshot
//! for the UI. Everything is std only and never panics on bad input.

/// One emulator snapshot as reported by `adb emu avd snapshot list`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub name: String,
    pub avd: String,
    pub size_bytes: u64,
    pub age_days: u32,
}

/// Unit suffixes in ascending order; the index is the power of 1024.
const UNITS: [&str; 7] = ["B", "KB", "MB", "GB", "TB", "PB", "EB"];

/// Longest name the emulator's snapshot directory handling stays comfortable
/// with, and what the save dialog enforces.
const MAX_NAME_LEN: usize = 32;

/// Size of one unit step: `1 << (10 * unit)`.
fn unit_size(unit: usize) -> u64 {
    1u64 << (10 * unit)
}

/// Parse a size such as `1.2 GB`, `512 MB`, `12 KB` or `800 B`.
///
/// Units are binary (1024) and case-insensitive, matching what the emulator
/// prints. The decimal is scaled with integer math so `1.2 GB` lands on the
/// intended byte instead of an f64 approximation, and values that do not fit a
/// `u64` are rejected rather than wrapped.
pub fn parse_size(value: &str) -> Option<u64> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    // The numeric part is digits plus at most one dot; the rest is the unit.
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
    // A second dot lands in `frac` and fails the digit check below.
    if !frac_digits.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    if number.contains('.') && frac_digits.is_empty() {
        return None;
    }

    let mut combined: u128 = 0;
    for digit in int_digits.chars().chain(frac_digits.chars()) {
        combined = combined
            .checked_mul(10)?
            .checked_add((digit as u8 - b'0') as u128)?;
    }
    let denominator = 10u128.checked_pow(u32::try_from(frac_digits.len()).ok()?)?;
    let scaled = combined.checked_mul(multiplier as u128)?;
    // Round half up: a printed size should stay as close as possible to what
    // was meant even when it does not divide into whole bytes.
    let rounded = scaled.checked_add(denominator / 2)? / denominator;
    u64::try_from(rounded).ok()
}

/// Byte multiplier for a unit token, or `None` if it is unknown.
fn unit_multiplier(unit: &str) -> Option<u64> {
    let exponent = match unit.to_ascii_uppercase().as_str() {
        "B" => 0,
        "KB" => 1,
        "MB" => 2,
        "GB" => 3,
        "TB" => 4,
        "PB" => 5,
        "EB" => 6,
        _ => return None,
    };
    Some(unit_size(exponent))
}

/// Parse the output of `adb emu avd snapshot list` for one AVD.
///
/// Each snapshot line is `name  size  age` (`default_boot  1.2 GB  3 days`);
/// headers, blank lines and anything else are skipped. Sizes and ages are
/// whitespace-separated tokens, so the line is split from both ends instead of
/// assuming fixed columns. The result is sorted by name for a stable UI.
pub fn parse_snapshots(output: &str, avd: &str) -> Vec<Snapshot> {
    let mut snapshots = Vec::new();
    for line in output.lines() {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        // name + size number + size unit + age number + age unit
        if tokens.len() < 5 {
            continue;
        }
        let name = tokens[0];
        let age_unit = tokens[tokens.len() - 1].to_ascii_lowercase();
        let Ok(age_days) = tokens[tokens.len() - 2].parse::<u32>() else {
            continue;
        };
        if age_unit != "day" && age_unit != "days" {
            continue;
        }
        // Whatever sits between the name and the age is the size text; joining
        // keeps `1.2 GB` together no matter how many spaces the emulator used.
        let size_text = tokens[1..tokens.len() - 2].join(" ");
        let Some(size_bytes) = parse_size(&size_text) else {
            continue;
        };
        snapshots.push(Snapshot {
            name: name.to_string(),
            avd: avd.to_string(),
            size_bytes,
            age_days,
        });
    }
    // `list` order is emulator-internal; callers display and compare names.
    snapshots.sort_by(|left, right| left.name.cmp(&right.name));
    snapshots
}

/// Check that a snapshot name is safe to save.
///
/// Snapshot names become directory names under the AVD, so only letters,
/// digits, `_` and `-` are allowed, the length is capped, and the emulator's
/// reserved `default` snapshot is refused. `default` is matched without regard
/// to case because the snapshot directories are case-insensitive on Windows.
pub fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("snapshot name must not be empty".to_string());
    }
    if name.chars().count() > MAX_NAME_LEN {
        return Err(format!(
            "snapshot name must be at most {MAX_NAME_LEN} characters"
        ));
    }
    if name.eq_ignore_ascii_case("default") {
        return Err("snapshot name \"default\" is reserved".to_string());
    }
    if let Some(bad) = name
        .chars()
        .find(|character| !is_name_character(*character))
    {
        return Err(format!(
            "snapshot name contains unsupported character {bad:?}; use letters, digits, '_' or '-'"
        ));
    }
    Ok(())
}

fn is_name_character(character: char) -> bool {
    character.is_ascii_alphanumeric() || matches!(character, '_' | '-')
}

/// adb command that saves the running emulator state as `name`.
pub fn save_command(serial: &str, name: &str) -> String {
    format!("adb -s {serial} emu avd snapshot save {name}")
}

/// adb command that restores the emulator to snapshot `name`.
pub fn restore_command(serial: &str, name: &str) -> String {
    format!("adb -s {serial} emu avd snapshot load {name}")
}

/// adb command that lists the snapshots of the running emulator.
pub fn list_command(serial: &str) -> String {
    format!("adb -s {serial} emu avd snapshot list")
}

/// Action performed on a snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapshotAction {
    Save,
    Restore,
}

impl SnapshotAction {
    /// Console verb: `save` or `load`.
    pub fn verb(self) -> &'static str {
        match self {
            Self::Save => "save",
            Self::Restore => "load",
        }
    }

    /// Past tense for the success message.
    fn done(self) -> &'static str {
        match self {
            Self::Save => "saved",
            Self::Restore => "restored",
        }
    }
}

/// Visible outcome of one save or restore command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotResult {
    pub action: SnapshotAction,
    pub name: String,
    pub success: bool,
    /// Message ready for the banner or the device tools log.
    pub message: String,
}

/// Validate `name` and build the command for `action`.
///
/// Unlike the raw [`save_command`]/[`restore_command`] builders this refuses a
/// name the emulator cannot store, so a button never copies an unusable line.
pub fn action_command(serial: &str, action: SnapshotAction, name: &str) -> Result<String, String> {
    validate_name(name)?;
    Ok(match action {
        SnapshotAction::Save => save_command(serial, name),
        SnapshotAction::Restore => restore_command(serial, name),
    })
}

/// Read the emulator console answer to a save/load command.
///
/// The console prints `OK` on success and `KO: <reason>` on failure; adb may
/// add surrounding lines, so every line is inspected and the last status wins.
/// Empty or unrecognised output becomes a failure that still shows the text,
/// so the result is never silently swallowed.
pub fn parse_result(action: SnapshotAction, name: &str, output: &str) -> SnapshotResult {
    let mut status: Option<Result<(), String>> = None;
    for line in output.lines() {
        let line = line.trim();
        if line.eq_ignore_ascii_case("OK") {
            status = Some(Ok(()));
        } else if line
            .get(..3)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("KO:"))
        {
            status = Some(Err(line[3..].trim().to_string()));
        }
    }
    match status {
        Some(Ok(())) => SnapshotResult {
            action,
            name: name.to_string(),
            success: true,
            message: format!("{name} {}.", action.done()),
        },
        Some(Err(reason)) => SnapshotResult {
            action,
            name: name.to_string(),
            success: false,
            message: format!("Could not {} {name}: {reason}", action.verb()),
        },
        None => {
            let text = output.trim();
            let reason = if text.is_empty() {
                "no response from the emulator".to_string()
            } else {
                text.to_string()
            };
            SnapshotResult {
                action,
                name: name.to_string(),
                success: false,
                message: format!("Could not {} {name}: {reason}", action.verb()),
            }
        }
    }
}

/// Render one snapshot as `default_boot (Pixel 10a, 1.2 GB, 3 days old)`.
pub fn display(snapshot: &Snapshot) -> String {
    format!(
        "{} ({}, {}, {} old)",
        snapshot.name,
        snapshot.avd,
        format_size(snapshot.size_bytes),
        age_label(snapshot.age_days)
    )
}

/// `1 day` vs `3 days`; 0 is plural like everything above one.
fn age_label(days: u32) -> String {
    if days == 1 {
        "1 day".to_string()
    } else {
        format!("{days} days")
    }
}

/// Render a byte count the way the emulator prints it: `800 B`, `12 KB`,
/// `512 MB`, `1.2 GB`.
///
/// One decimal is kept below ten units because that is where it is a
/// significant digit; at ten and above it is noise. Values are rounded with
/// integer math so huge byte counts cannot overflow.
pub fn format_size(bytes: u64) -> String {
    let mut unit = 0;
    while unit + 1 < UNITS.len() && bytes >= unit_size(unit + 1) {
        unit += 1;
    }
    if unit == 0 {
        return format!("{bytes} B");
    }
    let size = unit_size(unit) as u128;
    let tenths = (bytes as u128 * 10 + size / 2) / size;
    if tenths >= 100 {
        let whole = (bytes as u128 + size / 2) / size;
        format!("{whole} {}", UNITS[unit])
    } else {
        format!("{}.{} {}", tenths / 10, tenths % 10, UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KB: u64 = 1024;
    const MB: u64 = 1024 * KB;
    const GB: u64 = 1024 * MB;

    #[test]
    fn parse_size_accepts_the_documented_forms() {
        assert_eq!(parse_size("800 B"), Some(800));
        assert_eq!(parse_size("12 KB"), Some(12 * KB));
        assert_eq!(parse_size("512 MB"), Some(512 * MB));
        // 1.2 GB is 1288490188.8 bytes, rounded half up.
        assert_eq!(parse_size("1.2 GB"), Some(1_288_490_189));
    }

    #[test]
    fn parse_size_is_case_insensitive_and_tolerates_spacing() {
        assert_eq!(parse_size("1.5 gb"), parse_size("1.5 GB"));
        assert_eq!(parse_size("  512mb  "), Some(512 * MB));
        assert_eq!(parse_size("12KB"), Some(12 * KB));
    }

    #[test]
    fn parse_size_rejects_bad_input() {
        assert_eq!(parse_size(""), None);
        assert_eq!(parse_size("   "), None);
        assert_eq!(parse_size("MB"), None);
        assert_eq!(parse_size("1"), None);
        assert_eq!(parse_size("-1 MB"), None);
        assert_eq!(parse_size("1 XB"), None);
        assert_eq!(parse_size("1.2.3 MB"), None);
        assert_eq!(parse_size("1. MB"), None);
        assert_eq!(parse_size("1e3 B"), None);
        // 16 EB is one byte past u64::MAX.
        assert_eq!(parse_size("16 EB"), None);
    }

    #[test]
    fn parse_snapshots_reads_two_lines() {
        let output = "default_boot  1.2 GB  3 days\nquickboot  512 MB  1 day\n";
        let snapshots = parse_snapshots(output, "Pixel 10a");

        assert_eq!(snapshots.len(), 2);
        assert_eq!(snapshots[0].name, "default_boot");
        assert_eq!(snapshots[0].avd, "Pixel 10a");
        assert_eq!(snapshots[0].size_bytes, parse_size("1.2 GB").unwrap());
        assert_eq!(snapshots[0].age_days, 3);
        assert_eq!(snapshots[1].name, "quickboot");
        assert_eq!(snapshots[1].size_bytes, 512 * MB);
        assert_eq!(snapshots[1].age_days, 1);
    }

    #[test]
    fn parse_snapshots_ignores_other_lines() {
        let output = "\
List of snapshots for AVD Pixel_10a:
  default_boot  1.2 GB  3 days
no size or age here
quickboot  512 MB  soon
frozen  800 B  0 days
";
        let snapshots = parse_snapshots(output, "Pixel 10a");
        let names: Vec<&str> = snapshots.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, vec!["default_boot", "frozen"]);
    }

    #[test]
    fn parse_snapshots_sorts_by_name() {
        let output = "zeta  1 GB  2 days\nalpha  2 GB  5 days\nmiddle  3 GB  1 day\n";
        let snapshots = parse_snapshots(output, "Pixel 10a");
        let names: Vec<&str> = snapshots.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, vec!["alpha", "middle", "zeta"]);
    }

    #[test]
    fn validate_name_accepts_safe_names() {
        assert!(validate_name("quickboot").is_ok());
        assert!(validate_name("cold_boot-01").is_ok());
        assert!(validate_name("A1_b-2").is_ok());
        assert!(validate_name(&"a".repeat(MAX_NAME_LEN)).is_ok());
    }

    #[test]
    fn validate_name_rejects_bad_names() {
        assert!(validate_name("").is_err());
        assert!(validate_name(&"a".repeat(MAX_NAME_LEN + 1)).is_err());
        assert!(validate_name("has space").is_err());
        assert!(validate_name("path/name").is_err());
        assert!(validate_name("dot.name").is_err());
        assert!(validate_name("emoji 😀").is_err());
    }

    #[test]
    fn validate_name_rejects_the_reserved_default() {
        assert!(validate_name("default").is_err());
        // Snapshot directories are case-insensitive on Windows.
        assert!(validate_name("Default").is_err());
    }

    #[test]
    fn commands_target_the_serial_and_snapshot() {
        assert_eq!(
            save_command("emulator-5554", "quickboot"),
            "adb -s emulator-5554 emu avd snapshot save quickboot"
        );
        assert_eq!(
            restore_command("emulator-5554", "quickboot"),
            "adb -s emulator-5554 emu avd snapshot load quickboot"
        );
        assert_eq!(
            list_command("emulator-5554"),
            "adb -s emulator-5554 emu avd snapshot list"
        );
    }

    #[test]
    fn display_renders_name_avd_size_and_age() {
        let snapshot = Snapshot {
            name: "default_boot".to_string(),
            avd: "Pixel 10a".to_string(),
            size_bytes: parse_size("1.2 GB").unwrap(),
            age_days: 3,
        };
        assert_eq!(
            display(&snapshot),
            "default_boot (Pixel 10a, 1.2 GB, 3 days old)"
        );
    }

    #[test]
    fn display_uses_singular_day() {
        let snapshot = Snapshot {
            name: "quickboot".to_string(),
            avd: "Pixel 10a".to_string(),
            size_bytes: 512 * MB,
            age_days: 1,
        };
        assert_eq!(
            display(&snapshot),
            "quickboot (Pixel 10a, 512 MB, 1 day old)"
        );
    }

    #[test]
    fn format_size_matches_the_emulator_labels() {
        assert_eq!(format_size(800), "800 B");
        assert_eq!(format_size(12 * KB), "12 KB");
        assert_eq!(format_size(512 * MB), "512 MB");
        assert_eq!(format_size(GB), "1.0 GB");
        assert_eq!(format_size(GB + GB / 2), "1.5 GB");
    }

    #[test]
    fn format_size_round_trips_exact_sizes() {
        // Whole units keep every bit through the text form.
        for bytes in [
            0u64,
            1,
            800,
            12 * KB,
            512 * MB,
            GB,
            GB + GB / 2,
            3 * GB,
            2 * 1024 * GB,
        ] {
            let text = format_size(bytes);
            assert_eq!(
                parse_size(&text),
                Some(bytes),
                "round trip {bytes} as {text}"
            );
        }
    }

    #[test]
    fn action_command_validates_and_targets_the_action() {
        assert_eq!(
            action_command("emulator-5554", SnapshotAction::Save, "quickboot").unwrap(),
            save_command("emulator-5554", "quickboot")
        );
        assert_eq!(
            action_command("emulator-5554", SnapshotAction::Restore, "quickboot").unwrap(),
            restore_command("emulator-5554", "quickboot")
        );
        assert!(action_command("emulator-5554", SnapshotAction::Save, "bad name").is_err());
    }

    #[test]
    fn parse_result_reports_ok_for_both_actions() {
        assert_eq!(
            parse_result(SnapshotAction::Save, "quickboot", "OK\n").message,
            "quickboot saved."
        );
        assert_eq!(
            parse_result(SnapshotAction::Restore, "quickboot", "ok").message,
            "quickboot restored."
        );
        assert!(parse_result(SnapshotAction::Save, "quickboot", "OK").success);
    }

    #[test]
    fn parse_result_surfaces_the_ko_reason() {
        let result = parse_result(
            SnapshotAction::Restore,
            "quickboot",
            "KO: snapshot not found\n",
        );
        assert!(!result.success);
        assert_eq!(result.action, SnapshotAction::Restore);
        assert_eq!(result.name, "quickboot");
        assert_eq!(
            result.message,
            "Could not load quickboot: snapshot not found"
        );
    }

    #[test]
    fn parse_result_keeps_unexpected_text_visible() {
        let result = parse_result(SnapshotAction::Save, "quickboot", "unknown command");
        assert!(!result.success);
        assert!(
            result.message.contains("unknown command"),
            "{}",
            result.message
        );

        let empty = parse_result(SnapshotAction::Save, "quickboot", "");
        assert!(!empty.success);
        assert!(empty.message.contains("no response"), "{}", empty.message);
    }

    #[test]
    fn last_console_status_wins() {
        let result = parse_result(SnapshotAction::Save, "quickboot", "OK\nKO: disk full\n");
        assert!(!result.success);
        assert!(result.message.contains("disk full"), "{}", result.message);
    }

    #[test]
    fn non_ascii_output_does_not_panic() {
        let result = parse_result(SnapshotAction::Save, "quickboot", "échec inattendu");
        assert!(!result.success);
        assert!(result.message.contains("échec"), "{}", result.message);
    }
}
