//! Multiple-device execution.
//!
//! Deploying to several devices at once means three separate questions:
//! which devices can run the build, what command runs on each of them, and
//! what happened on each one afterwards. Each step is kept as plain data so
//! the UI can show a per-device row without re-running anything.

/// One connected device and the platform facts that decide compatibility.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceTarget {
    pub serial: String,
    pub api: u32,
    pub abi: String,
}

/// Result of installing on one device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub serial: String,
    pub status: String,
    pub detail: String,
}

/// True when `requested` names the same ABI as `device`, or a family of it.
///
/// Android reports the most specific name (`arm64-v8a`) while a build may only
/// carry the family (`arm64`). Only a `-` boundary counts, so `arm` does not
/// match `arm64` and `x86` does not match `x86_64` (different instruction set).
fn abi_matches(requested: &str, device: &str) -> bool {
    if requested == device {
        return true;
    }
    fn family(short: &str, long: &str) -> bool {
        !short.is_empty()
            && long.len() > short.len()
            && long.starts_with(short)
            && long.as_bytes()[short.len()] == b'-'
    }
    family(requested, device) || family(device, requested)
}

/// A device can take the build when its API is high enough and its ABI fits.
pub fn compatible(target: &DeviceTarget, min_sdk: u32, abi: &str) -> bool {
    target.api >= min_sdk && (abi.is_empty() || abi_matches(abi, &target.abi))
}

/// The devices to deploy to: requested serials (all when `serials` is empty),
/// filtered by compatibility, in the order the devices were listed.
pub fn select(
    targets: &[DeviceTarget],
    serials: &[String],
    min_sdk: u32,
    abi: &str,
) -> Vec<DeviceTarget> {
    let mut chosen: Vec<DeviceTarget> = Vec::new();
    for target in targets {
        let requested = serials.is_empty() || serials.iter().any(|s| s == &target.serial);
        if !requested || !compatible(target, min_sdk, abi) {
            continue;
        }
        // The same serial can appear twice when adb lists an emulator both by
        // name and by port; install only once per device.
        if chosen.iter().any(|t| t.serial == target.serial) {
            continue;
        }
        chosen.push(target.clone());
    }
    chosen
}

/// One `adb install` command per serial.
pub fn install_commands(serials: &[String], apk: &str) -> Vec<String> {
    serials
        .iter()
        .map(|serial| format!("adb -s {serial} install -r {apk}"))
        .collect()
}

fn outcome_of((serial, success, detail): &(String, bool, String)) -> Outcome {
    Outcome {
        serial: serial.clone(),
        status: if *success { "succeeded" } else { "failed" }.to_string(),
        detail: detail.clone(),
    }
}

/// Pair install results with the devices they belong to.
///
/// Output follows device order so the rows match the device list. Results for
/// serials that are no longer listed are kept at the end: an install that
/// finished after a disconnect must not silently disappear.
pub fn outcomes(targets: &[DeviceTarget], results: &[(String, bool, String)]) -> Vec<Outcome> {
    let mut used = vec![false; results.len()];
    let mut out = Vec::new();
    for target in targets {
        if let Some(index) = results
            .iter()
            .enumerate()
            .position(|(i, r)| !used[i] && r.0 == target.serial)
        {
            used[index] = true;
            out.push(outcome_of(&results[index]));
        }
    }
    for (index, result) in results.iter().enumerate() {
        if !used[index] {
            out.push(outcome_of(result));
        }
    }
    out
}

/// One line for the status bar, e.g. `2 succeeded, 1 failed`.
pub fn summary(outcomes: &[Outcome]) -> String {
    let succeeded = outcomes.iter().filter(|o| o.status == "succeeded").count();
    let failed = outcomes.iter().filter(|o| o.status == "failed").count();
    format!("{succeeded} succeeded, {failed} failed")
}

/// Serials worth retrying: sorted, unique and never blank.
pub fn retry(serials: &[String]) -> Vec<String> {
    let mut retry: Vec<String> = serials
        .iter()
        .map(|serial| serial.trim())
        .filter(|serial| !serial.is_empty())
        .map(str::to_string)
        .collect();
    retry.sort();
    retry.dedup();
    retry
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(serial: &str, api: u32, abi: &str) -> DeviceTarget {
        DeviceTarget {
            serial: serial.to_string(),
            api,
            abi: abi.to_string(),
        }
    }

    fn serials(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn outcome(serial: &str, status: &str, detail: &str) -> Outcome {
        Outcome {
            serial: serial.to_string(),
            status: status.to_string(),
            detail: detail.to_string(),
        }
    }

    #[test]
    fn compatible_by_api() {
        let target = device("A", 30, "arm64-v8a");
        assert!(compatible(&target, 30, ""));
        assert!(compatible(&target, 21, ""));
        assert!(!compatible(&target, 31, ""));
    }

    #[test]
    fn compatible_by_abi() {
        let target = device("A", 30, "arm64-v8a");
        assert!(compatible(&target, 21, "arm64-v8a"));
        assert!(!compatible(&target, 21, "x86_64"));
    }

    #[test]
    fn compatible_abi_prefix_match() {
        let specific = device("A", 30, "arm64-v8a");
        assert!(compatible(&specific, 21, "arm64"));
        let family = device("B", 30, "arm64");
        assert!(compatible(&family, 21, "arm64-v8a"));
    }

    #[test]
    fn incompatible_when_api_too_low_or_abi_unrelated() {
        let target = device("A", 19, "arm64-v8a");
        assert!(!compatible(&target, 21, "arm64-v8a"));
        let other = device("B", 30, "x86");
        assert!(!compatible(&other, 21, "arm"));
    }

    #[test]
    fn select_only_requested() {
        let targets = vec![device("A", 30, "arm64-v8a"), device("B", 30, "arm64-v8a")];
        let chosen = select(&targets, &serials(&["B"]), 21, "");
        assert_eq!(chosen.len(), 1);
        assert_eq!(chosen[0].serial, "B");
    }

    #[test]
    fn select_empty_means_all_compatible_in_order() {
        let targets = vec![
            device("A", 30, "arm64-v8a"),
            device("B", 21, "arm64-v8a"),
            device("C", 19, "arm64-v8a"),
        ];
        let chosen = select(&targets, &[], 21, "");
        let names: Vec<&str> = chosen.iter().map(|t| t.serial.as_str()).collect();
        assert_eq!(names, ["A", "B"]);
    }

    #[test]
    fn select_dedupes_by_serial() {
        let targets = vec![
            device("A", 30, "arm64-v8a"),
            device("A", 30, "arm64-v8a"),
        ];
        assert_eq!(select(&targets, &[], 21, "").len(), 1);
    }

    #[test]
    fn install_commands_per_serial() {
        let commands = install_commands(&serials(&["A", "B"]), "app.apk");
        assert_eq!(
            commands,
            ["adb -s A install -r app.apk", "adb -s B install -r app.apk"]
        );
    }

    #[test]
    fn outcomes_mixed() {
        let targets = vec![device("A", 30, "arm64-v8a"), device("B", 30, "x86")];
        let results = vec![
            ("B".to_string(), false, "INSTALL_FAILED".to_string()),
            ("A".to_string(), true, "Success".to_string()),
            ("GONE".to_string(), true, "Success".to_string()),
        ];
        let out = outcomes(&targets, &results);
        let seen: Vec<(&str, &str)> = out
            .iter()
            .map(|o| (o.serial.as_str(), o.status.as_str()))
            .collect();
        assert_eq!(
            seen,
            [("A", "succeeded"), ("B", "failed"), ("GONE", "succeeded")]
        );
        assert_eq!(out[1].detail, "INSTALL_FAILED");
    }

    #[test]
    fn summary_counts() {
        let out = vec![
            outcome("A", "succeeded", ""),
            outcome("B", "succeeded", ""),
            outcome("C", "failed", "boom"),
        ];
        assert_eq!(summary(&out), "2 succeeded, 1 failed");
        assert_eq!(summary(&[]), "0 succeeded, 0 failed");
    }

    #[test]
    fn retry_sorted_unique_non_empty() {
        let retry_list = retry(&serials(&["B", "A", "", "B", "  "]));
        assert_eq!(retry_list, ["A", "B"]);
    }
}
