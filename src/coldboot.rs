//! Cold-boot launch for an AVD.
//!
//! The Device Manager can start an emulator from its saved quick-boot snapshot
//! (fast, but it restores whatever state the previous session left behind) or
//! from the AVD's disk image. The cold path is what matters when the guest is
//! wedged, when a stale snapshot hides a bug, or when a test needs a known
//! starting state. This module owns the arguments for that launch and reads
//! emulator output back, so the window can tell "still booting" from "ready"
//! and from "failed" without spawning a second process.

/// Arguments for `emulator.exe`.
///
/// A cold boot must pass `-no-snapshot-load`; without it the emulator silently
/// restores the quick-boot snapshot and the launch is not cold at all. A warm
/// launch keeps the snapshot and only skips the boot animation.
pub fn launch_args(avd: &str, cold: bool) -> Vec<String> {
    let mut args = vec!["-avd".to_string(), avd.to_string()];
    if cold {
        args.push("-no-snapshot-load".to_string());
    } else {
        args.push("-no-boot-anim".to_string());
    }
    args
}

/// Classify emulator output as `"booting"`, `"ready"` or `"failed"`.
///
/// Failure wins over readiness because a log can contain both a late boot line
/// and a fatal error; treating that as ready would deploy to a dead emulator.
/// A bare `1` is accepted as ready because callers often feed the output of
/// `adb shell getprop sys.boot_completed` straight in.
pub fn state_after_launch(output: &str) -> &'static str {
    let lower = output.to_lowercase();

    // Markers are specific phrases, not the word "error" alone: the emulator
    // prints harmless warnings that contain it.
    const FAILED: &[&str] = &[
        "panic",
        "emulator: error",
        "failed to start",
        "failed to initialize",
        "cannot find avd",
        "unknown avd",
        "no such avd",
        "could not launch",
    ];
    if FAILED.iter().any(|marker| lower.contains(marker)) {
        return "failed";
    }

    if output.trim() == "1" {
        return "ready";
    }
    const READY: &[&str] = &[
        "boot completed",
        "sys.boot_completed=1",
        "emulator is ready",
        "device is ready",
    ];
    if READY.iter().any(|marker| lower.contains(marker)) {
        return "ready";
    }

    // Empty output and ordinary startup chatter both mean the launch is still
    // in progress; there is no reason to call an unfinished boot failed.
    "booting"
}

/// True when the output shows no snapshot being restored.
///
/// Cold boot is only proven by absence: the emulator does not print "cold
/// boot" on every version, but it does print when it loads a snapshot. So the
/// check looks for load/restore wording and passes only when none is present.
pub fn verify_no_snapshot_loaded(output: &str) -> bool {
    const SNAPSHOT_MARKERS: &[&str] = &[
        "loading snapshot",
        "loaded snapshot",
        "snapshot loaded",
        "restoring snapshot",
        "restored snapshot",
        "quickboot",
        "quick boot",
    ];
    // A line can mention a snapshot in order to deny it ("Cold boot: no
    // snapshot loaded"), so negation is checked per line before a marker
    // counts. Another line that really reports a restore still fails the
    // whole check.
    !output.lines().any(|line| {
        let lower = line.to_lowercase();
        let negated = lower.contains("no snapshot")
            || lower.contains("without snapshot")
            || lower.contains("-no-snapshot");
        !negated && SNAPSHOT_MARKERS.iter().any(|marker| lower.contains(marker))
    })
}

/// One-line launch description for the Device Manager log.
pub fn summary(avd: &str, cold: bool) -> String {
    let mode = if cold {
        "cold boot (no snapshot)"
    } else {
        "quick boot (snapshot allowed)"
    };
    format!("{avd}: {mode} -> {}", launch_args(avd, cold).join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cold_args_disable_snapshot_loading() {
        let args = launch_args("Pixel_7", true);
        assert_eq!(args, vec!["-avd", "Pixel_7", "-no-snapshot-load"]);
    }

    #[test]
    fn warm_args_keep_the_snapshot() {
        let args = launch_args("Pixel_7", false);
        assert!(!args.iter().any(|arg| arg == "-no-snapshot-load"));
        assert!(args.iter().any(|arg| arg == "-no-boot-anim"));
    }

    #[test]
    fn boot_completed_means_ready() {
        assert_eq!(
            state_after_launch("emulator: INFO: Boot completed for Pixel_7\n"),
            "ready"
        );
        assert_eq!(state_after_launch("sys.boot_completed=1\n"), "ready");
        assert_eq!(state_after_launch("1\n"), "ready");
    }

    #[test]
    fn fatal_output_means_failed() {
        assert_eq!(
            state_after_launch(
                "emulator: ERROR: x86 emulation currently requires hardware acceleration"
            ),
            "failed"
        );
        assert_eq!(
            state_after_launch("PANIC: Cannot find AVD system path"),
            "failed"
        );
    }

    #[test]
    fn ordinary_startup_is_still_booting() {
        assert_eq!(state_after_launch(""), "booting");
        assert_eq!(
            state_after_launch("emulator: Waiting for device to come online\n"),
            "booting"
        );
        // A late error must not be hidden by an earlier boot line.
        assert_eq!(
            state_after_launch("Boot completed\nemulator: ERROR: GPU driver failed"),
            "failed"
        );
    }

    #[test]
    fn snapshot_restore_is_detected() {
        assert!(!verify_no_snapshot_loaded(
            "emulator: Loading snapshot 'default_boot'..."
        ));
        assert!(!verify_no_snapshot_loaded("Quickboot: restored snapshot"));
        assert!(verify_no_snapshot_loaded(
            "emulator: Cold boot: no snapshot loaded\nBoot completed"
        ));
        assert!(verify_no_snapshot_loaded(""));
    }

    #[test]
    fn summary_names_the_mode_and_arguments() {
        assert_eq!(
            summary("Pixel_7", true),
            "Pixel_7: cold boot (no snapshot) -> -avd Pixel_7 -no-snapshot-load"
        );
        assert_eq!(
            summary("Pixel_7", false),
            "Pixel_7: quick boot (snapshot allowed) -> -avd Pixel_7 -no-boot-anim"
        );
    }
}
