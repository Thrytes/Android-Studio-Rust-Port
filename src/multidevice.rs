//! Multiple-device execution.
//!
//! Deploying to several devices at once means three separate questions:
//! which devices can run the build, what command runs on each of them, and
//! what happened on each one afterwards. Each step is kept as plain data so
//! the UI can show a per-device row without re-running anything. [`deploy`]
//! answers all three in one call, including the devices that were selected
//! but could not be served.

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

/// One device in a multi-device deployment: the artifact it receives, the
/// command that sends it, and what happened once the install ran.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeployStep {
    pub serial: String,
    pub apk: String,
    pub outcome: Option<Outcome>,
}

impl DeployStep {
    /// The exact `adb install` line for this device.
    pub fn command(&self) -> String {
        format!("adb -s {} install -r {}", self.serial, self.apk)
    }

    /// `pending` until this device's install finished, then its outcome.
    pub fn status(&self) -> &str {
        self.outcome
            .as_ref()
            .map_or("pending", |outcome| outcome.status.as_str())
    }
}

/// The per-device deployment plan for a real artifact.
///
/// Selection uses the same compatibility filter as [`select`], so every step
/// is a device that can actually run the build. Each step carries the APK
/// itself rather than a placeholder, which is what makes execution possible.
pub fn plan(
    targets: &[DeviceTarget],
    serials: &[String],
    min_sdk: u32,
    abi: &str,
    apk: &str,
) -> Vec<DeployStep> {
    select(targets, serials, min_sdk, abi)
        .into_iter()
        .map(|target| DeployStep {
            serial: target.serial,
            apk: apk.to_string(),
            outcome: None,
        })
        .collect()
}

/// Execute the plan once per device, in order, and record each outcome.
///
/// `install` is the real installer (serial, APK) so this stays device-free in
/// tests. A failure on one device does not stop the rest: the point of a
/// multi-device run is a complete per-device report, not an all-or-nothing
/// batch. Returns the recorded outcomes for [`summary`].
pub fn execute<F>(steps: &mut [DeployStep], mut install: F) -> Vec<Outcome>
where
    F: FnMut(&str, &str) -> Result<(), String>,
{
    let mut out = Vec::with_capacity(steps.len());
    for step in steps.iter_mut() {
        let (status, detail) = match install(&step.serial, &step.apk) {
            Ok(()) => ("succeeded".to_string(), "Success".to_string()),
            Err(message) => ("failed".to_string(), message),
        };
        let outcome = Outcome {
            serial: step.serial.clone(),
            status,
            detail,
        };
        step.outcome = Some(outcome.clone());
        out.push(outcome);
    }
    out
}

/// Progress line for a plan, e.g. `1 succeeded, 1 failed, 1 pending`.
pub fn step_summary(steps: &[DeployStep]) -> String {
    let count = |status: &str| steps.iter().filter(|step| step.status() == status).count();
    let pending = count("pending");
    if pending == 0 {
        format!(
            "{} succeeded, {} failed",
            count("succeeded"),
            count("failed")
        )
    } else {
        format!(
            "{} succeeded, {} failed, {pending} pending",
            count("succeeded"),
            count("failed")
        )
    }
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
///
/// Skipped devices are only mentioned when there are any, so the usual line
/// keeps its shape: `1 succeeded, 1 failed, 2 skipped`.
pub fn summary(outcomes: &[Outcome]) -> String {
    let succeeded = outcomes.iter().filter(|o| o.status == "succeeded").count();
    let failed = outcomes.iter().filter(|o| o.status == "failed").count();
    let skipped = outcomes.iter().filter(|o| o.status == "skipped").count();
    if skipped == 0 {
        format!("{succeeded} succeeded, {failed} failed")
    } else {
        format!("{succeeded} succeeded, {failed} failed, {skipped} skipped")
    }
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

/// One row per requested serial that [`plan`] cannot serve.
///
/// Without these rows a deployment report silently loses a device the user
/// selected: either it is no longer connected or the build cannot run on it.
/// The reason is kept in `detail` and the status is `skipped`, so [`summary`]
/// can count it without pretending an install ran there.
pub fn skipped(
    targets: &[DeviceTarget],
    serials: &[String],
    min_sdk: u32,
    abi: &str,
) -> Vec<Outcome> {
    let mut out = Vec::new();
    let mut seen: Vec<&str> = Vec::new();
    for serial in serials {
        if serial.trim().is_empty() || seen.contains(&serial.as_str()) {
            continue;
        }
        seen.push(serial);
        let Some(target) = targets.iter().find(|target| &target.serial == serial) else {
            out.push(Outcome {
                serial: serial.clone(),
                status: "skipped".to_string(),
                detail: "No connected device with this serial.".to_string(),
            });
            continue;
        };
        if compatible(target, min_sdk, abi) {
            continue;
        }
        let detail = if target.api < min_sdk {
            format!("API {} is below the minimum SDK {min_sdk}.", target.api)
        } else {
            format!("ABI {} does not match the build ABI {abi}.", target.abi)
        };
        out.push(Outcome {
            serial: serial.clone(),
            status: "skipped".to_string(),
            detail,
        });
    }
    out
}

/// Deploy `apk` to the selected devices and return one row per device.
///
/// Combines [`plan`], [`execute`] and [`skipped`]: compatible devices are
/// installed in order and the requested devices that could not be served are
/// appended with their reason, so no selected serial disappears from the
/// report. `install` is the real installer (serial, APK), as in [`execute`].
pub fn deploy<F>(
    targets: &[DeviceTarget],
    serials: &[String],
    min_sdk: u32,
    abi: &str,
    apk: &str,
    install: F,
) -> Vec<Outcome>
where
    F: FnMut(&str, &str) -> Result<(), String>,
{
    let mut steps = plan(targets, serials, min_sdk, abi, apk);
    let mut out = execute(&mut steps, install);
    out.extend(skipped(targets, serials, min_sdk, abi));
    out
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
        let targets = vec![device("A", 30, "arm64-v8a"), device("A", 30, "arm64-v8a")];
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

    #[test]
    fn plan_pairs_each_compatible_device_with_the_real_apk() {
        let targets = vec![
            device("A", 30, "arm64-v8a"),
            device("B", 19, "arm64-v8a"),
            device("C", 30, "x86"),
        ];
        let steps = plan(&targets, &[], 21, "arm64", "app-debug.apk");
        let rows: Vec<(&str, &str)> = steps
            .iter()
            .map(|step| (step.serial.as_str(), step.status()))
            .collect();
        assert_eq!(rows, [("A", "pending")]);
        assert_eq!(steps[0].command(), "adb -s A install -r app-debug.apk");
    }

    #[test]
    fn plan_respects_requested_serials_and_dedupes() {
        let targets = vec![
            device("A", 30, "arm64-v8a"),
            device("A", 30, "arm64-v8a"),
            device("B", 30, "arm64-v8a"),
        ];
        let steps = plan(&targets, &serials(&["B", "A"]), 21, "", "app.apk");
        let names: Vec<&str> = steps.iter().map(|step| step.serial.as_str()).collect();
        assert_eq!(names, ["A", "B"]);
    }

    #[test]
    fn execute_records_every_device_and_keeps_going_after_a_failure() {
        let targets = vec![device("A", 30, "arm64-v8a"), device("B", 30, "x86")];
        let mut steps = plan(&targets, &[], 21, "", "app.apk");
        let mut calls = Vec::new();
        let results = execute(&mut steps, |serial, apk| {
            calls.push((serial.to_string(), apk.to_string()));
            if serial == "A" {
                Err("INSTALL_FAILED_INSUFFICIENT_STORAGE".to_string())
            } else {
                Ok(())
            }
        });
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[1], ("B".to_string(), "app.apk".to_string()));
        let seen: Vec<(&str, &str)> = results
            .iter()
            .map(|outcome| (outcome.serial.as_str(), outcome.status.as_str()))
            .collect();
        assert_eq!(seen, [("A", "failed"), ("B", "succeeded")]);
        assert_eq!(results[0].detail, "INSTALL_FAILED_INSUFFICIENT_STORAGE");
        assert_eq!(steps[0].status(), "failed");
        assert_eq!(steps[1].status(), "succeeded");
        assert_eq!(summary(&results), "1 succeeded, 1 failed");
    }

    #[test]
    fn execute_with_no_devices_runs_nothing() {
        let mut steps: Vec<DeployStep> = Vec::new();
        let mut calls = 0;
        let results = execute(&mut steps, |_, _| {
            calls += 1;
            Ok(())
        });
        assert_eq!(calls, 0);
        assert!(results.is_empty());
    }

    #[test]
    fn step_summary_reports_pending_then_final_counts() {
        let targets = vec![device("A", 30, "arm64-v8a"), device("B", 30, "arm64-v8a")];
        let mut steps = plan(&targets, &[], 21, "", "app.apk");
        assert_eq!(step_summary(&steps), "0 succeeded, 0 failed, 2 pending");
        execute(&mut steps, |serial, _| {
            if serial == "A" {
                Ok(())
            } else {
                Err("boom".to_string())
            }
        });
        assert_eq!(step_summary(&steps), "1 succeeded, 1 failed");
    }

    #[test]
    fn skipped_explains_unavailable_and_incompatible_devices() {
        let targets = vec![
            device("A", 30, "arm64-v8a"),
            device("B", 19, "arm64-v8a"),
            device("C", 30, "x86"),
        ];
        let rows = skipped(&targets, &serials(&["A", "B", "C", "GONE"]), 21, "arm64");
        let seen: Vec<(&str, &str)> = rows
            .iter()
            .map(|row| (row.serial.as_str(), row.status.as_str()))
            .collect();
        assert_eq!(
            seen,
            [("B", "skipped"), ("C", "skipped"), ("GONE", "skipped")]
        );
        assert!(rows[0].detail.contains("19"), "{}", rows[0].detail);
        assert!(rows[1].detail.contains("x86"), "{}", rows[1].detail);
        assert!(
            rows[2].detail.contains("No connected device"),
            "{}",
            rows[2].detail
        );
    }

    #[test]
    fn skipped_dedupes_and_ignores_blank_serials() {
        let targets = vec![device("A", 30, "arm64-v8a")];
        assert!(skipped(&targets, &serials(&["A", "A", "", "  "]), 21, "").is_empty());
        assert_eq!(
            skipped(&targets, &serials(&["GONE", "GONE"]), 21, "").len(),
            1
        );
    }

    #[test]
    fn deploy_installs_compatible_devices_and_reports_the_rest() {
        let targets = vec![
            device("A", 30, "arm64-v8a"),
            device("B", 19, "arm64-v8a"),
            device("C", 30, "x86"),
            device("D", 30, "arm64-v8a"),
        ];
        let mut calls = Vec::new();
        let rows = deploy(
            &targets,
            &serials(&["A", "B", "C", "D"]),
            21,
            "arm64",
            "app-debug.apk",
            |serial, apk| {
                calls.push((serial.to_string(), apk.to_string()));
                if serial == "D" {
                    Err("INSTALL_FAILED_INSUFFICIENT_STORAGE".to_string())
                } else {
                    Ok(())
                }
            },
        );

        assert_eq!(
            calls,
            [
                ("A".to_string(), "app-debug.apk".to_string()),
                ("D".to_string(), "app-debug.apk".to_string()),
            ]
        );
        let seen: Vec<(&str, &str)> = rows
            .iter()
            .map(|row| (row.serial.as_str(), row.status.as_str()))
            .collect();
        assert_eq!(
            seen,
            [
                ("A", "succeeded"),
                ("D", "failed"),
                ("B", "skipped"),
                ("C", "skipped"),
            ]
        );
        assert_eq!(summary(&rows), "1 succeeded, 1 failed, 2 skipped");
    }

    #[test]
    fn summary_mentions_skipped_only_when_present() {
        assert_eq!(
            summary(&[outcome("A", "skipped", "not connected")]),
            "0 succeeded, 0 failed, 1 skipped"
        );
        assert_eq!(
            summary(&[outcome("A", "succeeded", "")]),
            "1 succeeded, 0 failed"
        );
    }
}
