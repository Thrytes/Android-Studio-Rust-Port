//! Managed device test matrix.
//!
//! Gradle managed devices run the same instrumented tests on several emulator
//! profiles. Results arrive one cell at a time (device, test, outcome), so the
//! matrix is kept as a flat list of cells: it renders as a grid, and grouping
//! by test or by device is just a pass over the same data.

use std::collections::BTreeMap;

/// One managed device profile the matrix can run on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceProfile {
    pub name: String,
    pub api: u32,
    pub abi: String,
}

/// One (device, test) result. `outcome` is `pending`, `passed` or `failed`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatrixCell {
    pub device: String,
    pub test: String,
    pub outcome: String,
}

/// Parse managed device profiles, one per line.
///
/// Both the Gradle-generated form (`Pixel_2_API_30 x86_64 android-30`) and the
/// hand-written form (`Pixel 2 API 30 x86_64`) are accepted: the ABI token is
/// recognised by name, the API level comes from an `android-NN` token or, when
/// that is absent, from the last number in the device name (`Pixel 2 API 30`
/// ends in the API level, not the model number). A device listed twice with
/// different variants keeps its first entry, which is the one the user
/// configured.
pub fn parse_devices(text: &str) -> Vec<DeviceProfile> {
    let mut devices: Vec<DeviceProfile> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some(profile) = parse_device_line(line) else {
            continue;
        };
        if devices.iter().any(|device| device.name == profile.name) {
            continue;
        }
        devices.push(profile);
    }
    devices
}

fn parse_device_line(line: &str) -> Option<DeviceProfile> {
    let mut abi = String::new();
    let mut api = None;
    let mut name_parts: Vec<&str> = Vec::new();
    for token in line.split_whitespace() {
        if let Some(level) = android_api(token) {
            api = Some(level);
        } else if abi.is_empty() && is_abi(token) {
            abi = token.to_string();
        } else {
            name_parts.push(token);
        }
    }
    // The name is whatever is left once the platform facts are removed.
    let name = name_parts.join(" ");
    if name.is_empty() {
        return None;
    }
    let api = api.or_else(|| api_in_name(&name)).unwrap_or(0);
    Some(DeviceProfile { name, api, abi })
}

/// `android-30` -> `30`; the suffix may carry extra qualifiers.
fn android_api(token: &str) -> Option<u32> {
    let (prefix, rest) = token.split_once('-')?;
    if !prefix.eq_ignore_ascii_case("android") {
        return None;
    }
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// Last run of digits in a name, e.g. `Pixel_2_API_30` -> 30.
fn api_in_name(name: &str) -> Option<u32> {
    name.split(|character: char| !character.is_ascii_digit())
        .filter(|run| !run.is_empty())
        .next_back()?
        .parse()
        .ok()
}

/// ABI tokens Android reports, including the family aliases a user may write.
fn is_abi(token: &str) -> bool {
    matches!(
        token.to_ascii_lowercase().as_str(),
        "armeabi"
            | "armeabi-v7a"
            | "arm64-v8a"
            | "arm64"
            | "arm"
            | "x86"
            | "x86_64"
            | "mips"
            | "mips64"
            | "riscv64"
    )
}

/// Cartesian product of devices and tests, device-major.
///
/// Device-major order keeps one device's whole row contiguous, which is how
/// the grid and the per-device report are laid out. Every cell starts
/// `pending`; results are filled in by [`record`] as the run reports them.
pub fn cells(devices: &[DeviceProfile], tests: &[String]) -> Vec<MatrixCell> {
    let mut matrix = Vec::with_capacity(devices.len() * tests.len());
    for device in devices {
        for test in tests {
            matrix.push(MatrixCell {
                device: device.name.clone(),
                test: test.clone(),
                outcome: "pending".to_string(),
            });
        }
    }
    matrix
}

/// Copy the matrix, replacing the outcome of one (device, test) cell.
///
/// Only `passed` and `failed` are finished states. Anything else (a skipped
/// test, a crash report, a typo) stays `pending` so it is never counted as a
/// pass and can be re-run.
pub fn record(cells: &[MatrixCell], device: &str, test: &str, outcome: &str) -> Vec<MatrixCell> {
    let outcome = normalize_outcome(outcome);
    cells
        .iter()
        .map(|cell| {
            if cell.device == device && cell.test == test {
                MatrixCell {
                    outcome: outcome.to_string(),
                    ..cell.clone()
                }
            } else {
                cell.clone()
            }
        })
        .collect()
}

fn normalize_outcome(outcome: &str) -> &'static str {
    match outcome.trim().to_ascii_lowercase().as_str() {
        "passed" => "passed",
        "failed" => "failed",
        _ => "pending",
    }
}

/// Record one result only if the cell has no finished outcome yet.
///
/// Results can arrive late or twice (a retried test, a stale worker). The
/// first finished result wins, so a late pass cannot turn a fresh failure
/// green; returns the matrix and whether the result was accepted.
pub fn record_once(
    cells: &[MatrixCell],
    device: &str,
    test: &str,
    outcome: &str,
) -> (Vec<MatrixCell>, bool) {
    let finished = matches!(normalize_outcome(outcome), "passed" | "failed");
    let already = cells.iter().any(|cell| {
        cell.device == device
            && cell.test == test
            && matches!(cell.outcome.as_str(), "passed" | "failed")
    });
    if !finished || already {
        return (cells.to_vec(), false);
    }
    (record(cells, device, test, outcome), true)
}

/// Fill a matrix from `device test outcome` lines, ignoring unknown pairs.
///
/// Every line goes through [`record_once`], so duplicate or late results do
/// not overwrite the first outcome.
pub fn apply_results(cells: &[MatrixCell], results: &str) -> Vec<MatrixCell> {
    let mut matrix = cells.to_vec();
    for line in results.lines() {
        let mut fields = line.split_whitespace();
        let (Some(device), Some(test), Some(outcome)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        matrix = record_once(&matrix, device, test, outcome).0;
    }
    matrix
}

/// Whether every cell has a finished outcome (`passed` or `failed`).
pub fn complete(cells: &[MatrixCell]) -> bool {
    !cells.is_empty()
        && cells
            .iter()
            .all(|cell| matches!(cell.outcome.as_str(), "passed" | "failed"))
}

/// Finished and total cell counts, for a progress bar.
pub fn progress(cells: &[MatrixCell]) -> (usize, usize) {
    let finished = cells
        .iter()
        .filter(|cell| matches!(cell.outcome.as_str(), "passed" | "failed"))
        .count();
    (finished, cells.len())
}

/// Group outcomes per test: `(test, [(device, outcome)])`, both levels sorted.
///
/// Sorting makes two runs comparable by position even when devices finished
/// in a different order.
pub fn compare(cells: &[MatrixCell]) -> Vec<(String, Vec<(String, String)>)> {
    let mut grouped: BTreeMap<&str, Vec<(&str, &str)>> = BTreeMap::new();
    for cell in cells {
        grouped
            .entry(cell.test.as_str())
            .or_default()
            .push((cell.device.as_str(), cell.outcome.as_str()));
    }
    grouped
        .into_iter()
        .map(|(test, mut rows)| {
            rows.sort_by(|left, right| left.0.cmp(right.0));
            let rows = rows
                .into_iter()
                .map(|(device, outcome)| (device.to_string(), outcome.to_string()))
                .collect();
            (test.to_string(), rows)
        })
        .collect()
}

/// Failed cells in matrix order, ready to show as a list of rows.
pub fn failures(cells: &[MatrixCell]) -> Vec<&MatrixCell> {
    cells
        .iter()
        .filter(|cell| cell.outcome == "failed")
        .collect()
}

/// Tests that passed on some devices and failed on others, sorted.
///
/// A test that only fails everywhere is a real failure, not flaky, so both
/// states must be present.
pub fn flaky(cells: &[MatrixCell]) -> Vec<String> {
    let mut states: BTreeMap<&str, (bool, bool)> = BTreeMap::new();
    for cell in cells {
        let state = states.entry(cell.test.as_str()).or_default();
        match cell.outcome.as_str() {
            "passed" => state.0 = true,
            "failed" => state.1 = true,
            _ => {}
        }
    }
    states
        .into_iter()
        .filter(|(_, (passed, failed))| *passed && *failed)
        .map(|(test, _)| test.to_string())
        .collect()
}

/// One status line, e.g. `6 cells: 4 passed, 1 failed, 1 pending`.
pub fn summary(cells: &[MatrixCell]) -> String {
    let mut passed = 0;
    let mut failed = 0;
    let mut pending = 0;
    for cell in cells {
        match cell.outcome.as_str() {
            "passed" => passed += 1,
            "failed" => failed += 1,
            // Unknown outcomes are counted as pending so the totals always
            // add up to the cell count.
            _ => pending += 1,
        }
    }
    format!(
        "{} cells: {} passed, {} failed, {} pending",
        cells.len(),
        passed,
        failed,
        pending
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(name: &str, api: u32, abi: &str) -> DeviceProfile {
        DeviceProfile {
            name: name.to_string(),
            api,
            abi: abi.to_string(),
        }
    }

    fn test_names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| name.to_string()).collect()
    }

    fn cell(device: &str, test: &str, outcome: &str) -> MatrixCell {
        MatrixCell {
            device: device.to_string(),
            test: test.to_string(),
            outcome: outcome.to_string(),
        }
    }

    #[test]
    fn parses_two_device_lines() {
        let devices = parse_devices("Pixel_2_API_30 x86_64 android-30\nPixel 2 API 30 x86_64\n");
        assert_eq!(
            devices,
            [
                profile("Pixel_2_API_30", 30, "x86_64"),
                profile("Pixel 2 API 30", 30, "x86_64"),
            ]
        );
    }

    #[test]
    fn dedupes_by_name_keeping_first() {
        let devices =
            parse_devices("Pixel_2_API_30 x86_64 android-30\nPixel_2_API_30 x86 android-29");
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].api, 30);
        assert_eq!(devices[0].abi, "x86_64");
    }

    #[test]
    fn cells_are_device_major() {
        let devices = [profile("A", 30, "x86_64"), profile("B", 31, "arm64-v8a")];
        let matrix = cells(&devices, &test_names(&["t1", "t2"]));
        assert_eq!(matrix.len(), 4);
        let order: Vec<(&str, &str)> = matrix
            .iter()
            .map(|cell| (cell.device.as_str(), cell.test.as_str()))
            .collect();
        assert_eq!(order, [("A", "t1"), ("A", "t2"), ("B", "t1"), ("B", "t2")]);
        assert!(matrix.iter().all(|cell| cell.outcome == "pending"));
    }

    #[test]
    fn record_updates_one_cell() {
        let devices = [profile("A", 30, "x86_64"), profile("B", 30, "x86_64")];
        let matrix = cells(&devices, &test_names(&["t1", "t2"]));
        let updated = record(&matrix, "A", "t2", "passed");
        assert_eq!(updated[0].outcome, "pending");
        assert_eq!(updated[1].outcome, "passed");
        assert_eq!(updated[2].outcome, "pending");
        assert_eq!(updated[3].outcome, "pending");
        // The input matrix is left alone.
        assert_eq!(matrix[1].outcome, "pending");
        // Unknown device or test changes nothing.
        let unchanged = record(&matrix, "Z", "t1", "failed");
        assert!(unchanged.iter().all(|cell| cell.outcome == "pending"));
        // Outcome spelling is normalized, unknown states stay pending.
        assert_eq!(record(&matrix, "A", "t1", "PASSED")[0].outcome, "passed");
        assert_eq!(record(&matrix, "A", "t1", "skipped")[0].outcome, "pending");
    }

    #[test]
    fn compare_groups_by_test_with_sorted_devices() {
        let matrix = vec![
            cell("B", "t2", "failed"),
            cell("A", "t2", "passed"),
            cell("B", "t1", "passed"),
            cell("A", "t1", "passed"),
        ];
        let grouped = compare(&matrix);
        assert_eq!(grouped.len(), 2);
        assert_eq!(grouped[0].0, "t1");
        assert_eq!(
            grouped[0].1,
            [
                ("A".to_string(), "passed".to_string()),
                ("B".to_string(), "passed".to_string()),
            ]
        );
        assert_eq!(grouped[1].0, "t2");
        assert_eq!(
            grouped[1].1,
            [
                ("A".to_string(), "passed".to_string()),
                ("B".to_string(), "failed".to_string()),
            ]
        );
    }

    #[test]
    fn failures_only_failed_in_order() {
        let matrix = vec![
            cell("A", "t1", "failed"),
            cell("A", "t2", "passed"),
            cell("B", "t1", "failed"),
        ];
        let failed: Vec<(&str, &str)> = failures(&matrix)
            .iter()
            .map(|cell| (cell.device.as_str(), cell.test.as_str()))
            .collect();
        assert_eq!(failed, [("A", "t1"), ("B", "t1")]);
    }

    #[test]
    fn flaky_detection() {
        let matrix = vec![
            cell("B", "stable", "passed"),
            cell("A", "stable", "passed"),
            cell("B", "flaky", "failed"),
            cell("A", "flaky", "passed"),
            cell("A", "broken", "failed"),
            cell("B", "broken", "failed"),
        ];
        assert_eq!(flaky(&matrix), ["flaky"]);
    }

    #[test]
    fn summary_counts_outcomes() {
        let matrix = vec![
            cell("A", "t1", "passed"),
            cell("B", "t1", "passed"),
            cell("A", "t2", "passed"),
            cell("B", "t2", "passed"),
            cell("A", "t3", "failed"),
            cell("B", "t3", "pending"),
        ];
        assert_eq!(summary(&matrix), "6 cells: 4 passed, 1 failed, 1 pending");
    }

    #[test]
    fn empty_inputs() {
        assert!(parse_devices("  \n\n").is_empty());
        let matrix = cells(&[], &test_names(&["t1"]));
        assert!(matrix.is_empty());
        assert!(compare(&matrix).is_empty());
        assert!(failures(&matrix).is_empty());
        assert!(flaky(&matrix).is_empty());
        assert_eq!(summary(&matrix), "0 cells: 0 passed, 0 failed, 0 pending");
        assert!(!complete(&matrix));
        assert_eq!(progress(&matrix), (0, 0));
    }

    #[test]
    fn a_late_result_does_not_overwrite_the_first() {
        let devices = [profile("A", 30, "x86_64")];
        let matrix = cells(&devices, &test_names(&["t1"]));

        let (matrix, accepted) = record_once(&matrix, "A", "t1", "failed");
        assert!(accepted);
        // A retry that passed later must not turn the failure green.
        let (matrix, accepted) = record_once(&matrix, "A", "t1", "passed");
        assert!(!accepted);
        assert_eq!(matrix[0].outcome, "failed");
        // Unknown states are not finished results.
        assert!(!record_once(&matrix, "A", "t1", "skipped").1);
    }

    #[test]
    fn apply_results_fills_known_cells_only() {
        let devices = [profile("A", 30, "x86_64"), profile("B", 31, "arm64-v8a")];
        let matrix = cells(&devices, &test_names(&["t1", "t2"]));
        let filled = apply_results(
            &matrix,
            "A t1 passed\nB t2 failed\nA t1 failed\nghost t9 passed\nmalformed\n",
        );

        assert_eq!(filled[0].outcome, "passed");
        assert_eq!(filled[1].outcome, "pending");
        assert_eq!(filled[2].outcome, "pending");
        assert_eq!(filled[3].outcome, "failed");
        assert_eq!(progress(&filled), (2, 4));
        assert!(!complete(&filled));
    }

    #[test]
    fn a_fully_reported_matrix_is_complete() {
        let devices = [profile("A", 30, "x86_64")];
        let matrix = cells(&devices, &test_names(&["t1", "t2"]));
        let filled = apply_results(&matrix, "A t1 passed\nA t2 failed\n");
        assert!(complete(&filled));
        assert_eq!(progress(&filled), (2, 2));
    }
}
