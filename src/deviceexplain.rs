//! Explain why an Android device is not usable, and what to do about it
//! (parity catalog RS-172, "Explain unauthorized status").
//!
//! adb reports one transport state per attached device and prints free-form
//! error text when a command cannot reach one. This module is the explanation
//! layer over those strings: it classifies a state token, attaches a cause and
//! an ordered list of fixes, and recognizes the common adb error messages so a
//! Device Manager can show a useful diagnosis instead of raw output.
//!
//! # Input format
//!
//! A transport state is the second column of `adb devices` (optionally with
//! trailing `usb:`, `product:`, `model:` and `transport_id:` fields):
//!
//! ```text
//! List of devices attached
//! R58M12345              unauthorized usb:1-1 transport_id:3
//! emulator-5554          device
//! 192.168.1.7:5555       offline
//! ```
//!
//! Only the state token is classified here. The device row itself - serial,
//! model, transport - belongs to the device-list parser. Error text is matched
//! by signature phrases, case-insensitively, so an `adb` failure such as
//! `error: device unauthorized.` lands on the same explanation as the state
//! token.
//!
//! # Guarantees
//!
//! Every entry point accepts arbitrary `&str` input and never panics: unknown
//! tokens become [`DeviceState::Unknown`] instead of disappearing, empty input
//! is handled, and matching is ASCII-case-insensitive so multi-byte text is
//! left untouched rather than sliced.
//!
//! The module is std-only and has no crate-internal dependencies, so it can be
//! compiled and tested on its own:
//!
//! ```text
//! rustc --edition 2021 --test src\deviceexplain.rs -o %TEMP%\deviceexplain_tests.exe
//! ```

use std::fmt;

/// Transport state of one adb device.
///
/// The variants mirror the tokens adb prints in `adb devices`; `Unknown`
/// keeps an unrecognized token visible instead of silently dropping it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DeviceState {
    /// `device`: online, authorized and ready for app work.
    Ready,
    /// `unauthorized`: USB debugging is on, but this computer's RSA key has
    /// not been accepted on the device.
    Unauthorized,
    /// `offline`: the transport exists but the device is not answering.
    Offline,
    /// `connecting` or `authorizing`: adb is still negotiating the transport.
    Connecting,
    /// `bootloader` / `fastboot`: the device is in the bootloader, where adb
    /// commands do not run.
    Bootloader,
    /// `recovery`: the device booted into recovery.
    Recovery,
    /// `sideload`: the device is waiting for `adb sideload`.
    Sideload,
    /// `host`: the device is acting as a USB host.
    Host,
    /// `no permissions`: the operating system denied access to the USB node.
    NoPermissions,
    /// No device is attached, or adb cannot see one.
    NotFound,
    /// A token this module does not recognize.
    Unknown,
}

impl DeviceState {
    /// Classify one adb state token.
    ///
    /// Surrounding whitespace is ignored and matching is ASCII
    /// case-insensitive. Compound tokens such as `no permissions` and
    /// `insufficient permissions` are accepted, as are the `fastbootd` and
    /// `authorizing` spellings adb and fastboot use.
    pub fn parse(token: &str) -> DeviceState {
        match token.trim().to_ascii_lowercase().as_str() {
            "device" => DeviceState::Ready,
            "unauthorized" => DeviceState::Unauthorized,
            "offline" => DeviceState::Offline,
            "connecting" | "authorizing" => DeviceState::Connecting,
            "bootloader" | "fastboot" | "fastbootd" => DeviceState::Bootloader,
            "recovery" => DeviceState::Recovery,
            "sideload" => DeviceState::Sideload,
            "host" => DeviceState::Host,
            "no permissions" | "no_permissions" | "insufficient permissions"
            | "permission denied" => DeviceState::NoPermissions,
            "not found" | "missing" | "disconnected" => DeviceState::NotFound,
            _ => DeviceState::Unknown,
        }
    }

    /// The canonical adb token for this state, suitable for logs and tests.
    pub fn token(self) -> &'static str {
        match self {
            DeviceState::Ready => "device",
            DeviceState::Unauthorized => "unauthorized",
            DeviceState::Offline => "offline",
            DeviceState::Connecting => "connecting",
            DeviceState::Bootloader => "bootloader",
            DeviceState::Recovery => "recovery",
            DeviceState::Sideload => "sideload",
            DeviceState::Host => "host",
            DeviceState::NoPermissions => "no permissions",
            DeviceState::NotFound => "not found",
            DeviceState::Unknown => "unknown",
        }
    }

    /// How much the state blocks ordinary work.
    pub fn severity(self) -> Severity {
        match self {
            DeviceState::Ready => Severity::Ready,
            DeviceState::Connecting => Severity::Waiting,
            _ => Severity::Blocked,
        }
    }

    /// Whether an APK can be installed and launched on this device now.
    ///
    /// Only [`DeviceState::Ready`] qualifies: every other state either has no
    /// usable transport or has not finished authorization.
    pub fn can_deploy(self) -> bool {
        self == DeviceState::Ready
    }
}

impl fmt::Display for DeviceState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.token())
    }
}

/// How much a state blocks ordinary work.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Severity {
    /// The device can be used.
    Ready,
    /// adb is still negotiating; retry in a moment.
    Waiting,
    /// Something must be fixed, on the device, the cable or the computer.
    Blocked,
}

impl Severity {
    /// Short lowercase label for the status bar.
    pub fn label(self) -> &'static str {
        match self {
            Severity::Ready => "ready",
            Severity::Waiting => "waiting",
            Severity::Blocked => "blocked",
        }
    }
}

impl fmt::Display for Severity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// One thing the user can do to unblock a device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fix {
    /// Imperative title, for example `Allow USB debugging`.
    pub title: &'static str,
    /// Why it works or exactly where to click.
    pub detail: &'static str,
}

/// Cause and remediation for one device state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Explanation {
    /// The state being explained.
    pub state: DeviceState,
    /// One line describing what the user sees.
    pub headline: &'static str,
    /// Why the state happens.
    pub cause: &'static str,
    /// How much it blocks.
    pub severity: Severity,
    /// Whether deployment is possible right now.
    pub can_deploy: bool,
    /// Ordered fixes; empty only when the device is ready.
    pub fixes: &'static [Fix],
}

// Shared fix lists. Fix is Copy, so these live in read-only memory and every
// Explanation can borrow the same slice.

const NO_FIXES: [Fix; 0] = [];

const AUTHORIZE: [Fix; 3] = [
    Fix {
        title: "Unlock the device",
        detail: "The RSA authorization dialog only appears while the screen is on and unlocked.",
    },
    Fix {
        title: "Allow USB debugging",
        detail: "Tap \"Allow\" in the dialog on the device; tick \"Always allow from this computer\" to keep the key.",
    },
    Fix {
        title: "Revoke and retry",
        detail: "If no dialog appears, revoke USB debugging authorizations in Developer options, run `adb kill-server`, then reconnect the cable.",
    },
];

const OFFLINE: [Fix; 3] = [
    Fix {
        title: "Reconnect the transport",
        detail: "Unplug and replug the cable, or run `adb reconnect offline` for a wireless device.",
    },
    Fix {
        title: "Restart the server",
        detail: "`adb kill-server` followed by `adb start-server` clears a wedged daemon.",
    },
    Fix {
        title: "Check the device",
        detail: "A device that is rebooting, in deep sleep or out of battery reports offline until it answers again.",
    },
];

const WAIT: [Fix; 2] = [
    Fix {
        title: "Wait for the handshake",
        detail: "Authorization or connection setup is still in progress; the state changes to `device` or `unauthorized` shortly.",
    },
    Fix {
        title: "Wake the device",
        detail: "Unlock the screen so the authorization prompt can be shown.",
    },
];

const BOOTLOADER: [Fix; 2] = [
    Fix {
        title: "Use fastboot",
        detail: "In the bootloader adb is not running; flash or query with `fastboot devices` instead.",
    },
    Fix {
        title: "Boot Android",
        detail: "Choose Start / Reboot system now on the device, then wait for the system to boot.",
    },
];

const RECOVERY: [Fix; 2] = [
    Fix {
        title: "Reboot to the system",
        detail: "Choose \"Reboot system now\" in recovery; adb is only available there if recovery exposes it.",
    },
    Fix {
        title: "Use sideload deliberately",
        detail: "If you meant to apply an OTA package, select \"Apply update from ADB\" and run `adb sideload <file>`.",
    },
];

const SIDELOAD: [Fix; 2] = [
    Fix {
        title: "Send the package",
        detail: "Run `adb sideload path\\to\\update.zip`; the device is waiting for exactly that stream.",
    },
    Fix {
        title: "Leave sideload",
        detail: "Reboot the device if you did not mean to apply an update.",
    },
];

const HOST: [Fix; 2] = [
    Fix {
        title: "Change the USB mode",
        detail: "The device is acting as a USB host; set it back to charging or file transfer in the notification shade.",
    },
    Fix {
        title: "Reconnect",
        detail: "Unplug and replug the cable after changing the mode.",
    },
];

const PERMISSIONS: [Fix; 3] = [
    Fix {
        title: "Fix udev rules (Linux)",
        detail: "Install the Android udev rules and add your user to the `plugdev` group, then log out and back in.",
    },
    Fix {
        title: "Run with more rights (Windows)",
        detail: "A driver installed for another device can lock the interface; reinstall the Google USB driver or run the IDE as administrator once.",
    },
    Fix {
        title: "Try another cable or port",
        detail: "A charge-only cable or a hub without data lines also surfaces as a permission failure.",
    },
];

const NOT_FOUND: [Fix; 3] = [
    Fix {
        title: "Attach a device",
        detail: "Connect the phone over USB, start an emulator, or pair a wireless device with `adb pair`.",
    },
    Fix {
        title: "Start the server",
        detail: "`adb start-server` - if adb is not installed or not on PATH, point the IDE at the Android SDK platform-tools folder.",
    },
    Fix {
        title: "Check the cable",
        detail: "Use a data cable and a direct port; charge-only cables never show up.",
    },
];

const UNKNOWN: [Fix; 2] = [
    Fix {
        title: "Look at the raw state",
        detail: "Run `adb devices -l` and read the exact token; vendor transports print states adb does not document.",
    },
    Fix {
        title: "Restart the transport",
        detail: "`adb kill-server`, reconnect the device, and check again.",
    },
];

/// Explain one state.
///
/// The returned [`Explanation`] always carries a headline, a cause and the
/// severity of the state; only a ready device has an empty fix list.
pub fn explain(state: DeviceState) -> Explanation {
    let (headline, cause, fixes): (&'static str, &'static str, &'static [Fix]) = match state {
        DeviceState::Ready => (
            "Device is ready",
            "The transport is online and this computer is authorized.",
            &NO_FIXES,
        ),
        DeviceState::Unauthorized => (
            "Device is waiting for USB debugging authorization",
            "USB debugging is enabled, but this computer's RSA key has not been accepted on the device.",
            &AUTHORIZE,
        ),
        DeviceState::Offline => (
            "Device is offline",
            "adb knows the transport but the device stopped answering - a reboot, a bad cable or a wedged server.",
            &OFFLINE,
        ),
        DeviceState::Connecting => (
            "Device is still connecting",
            "The adb handshake or the authorization prompt is in progress.",
            &WAIT,
        ),
        DeviceState::Bootloader => (
            "Device is in the bootloader",
            "adb does not run in the bootloader or fastboot mode.",
            &BOOTLOADER,
        ),
        DeviceState::Recovery => (
            "Device is in recovery",
            "The device booted into the recovery image, not the Android system.",
            &RECOVERY,
        ),
        DeviceState::Sideload => (
            "Device is waiting for a sideload",
            "Recovery is in ADB sideload mode and expects an OTA package on stdin.",
            &SIDELOAD,
        ),
        DeviceState::Host => (
            "Device is acting as a USB host",
            "The USB role is reversed, so the computer is not the host adb expects.",
            &HOST,
        ),
        DeviceState::NoPermissions => (
            "The operating system denied USB access",
            "The user running adb is not allowed to open the device's USB interface.",
            &PERMISSIONS,
        ),
        DeviceState::NotFound => (
            "No device was found",
            "Nothing is attached, or the adb server is not running.",
            &NOT_FOUND,
        ),
        DeviceState::Unknown => (
            "Unrecognized device state",
            "adb (or a vendor transport) printed a state this build does not know.",
            &UNKNOWN,
        ),
    };
    Explanation {
        state,
        headline,
        cause,
        severity: state.severity(),
        can_deploy: state.can_deploy(),
        fixes,
    }
    .normalized()
}

impl Explanation {
    /// Keep the documented invariant even if a future arm forgets it: a ready
    /// device has no fixes and a blocked device always has at least one.
    fn normalized(mut self) -> Explanation {
        if self.can_deploy {
            self.fixes = &NO_FIXES;
        } else if self.fixes.is_empty() {
            self.fixes = &UNKNOWN;
        }
        self
    }
}

/// Parse `token` and explain the resulting state.
pub fn explain_token(token: &str) -> Explanation {
    explain(DeviceState::parse(token))
}

/// Explain every token, preserving order and length.
pub fn explain_all(tokens: &[&str]) -> Vec<Explanation> {
    tokens.iter().map(|token| explain_token(token)).collect()
}

/// Recognize an adb error message and explain the state behind it.
///
/// Matching is ASCII-case-insensitive over signature phrases, most specific
/// first (`no permissions` before `device offline`, `unauthorized` before a
/// generic `connecting`). Returns `None` when the text carries no recognizable
/// transport state - callers should then show the original error unchanged.
pub fn diagnose(message: &str) -> Option<Explanation> {
    let text = message.to_ascii_lowercase();
    let state = if text.contains("unauthorized")
        || text.contains("authentication failed")
        || text.contains("failed to authenticate")
    {
        DeviceState::Unauthorized
    } else if text.contains("no permissions")
        || text.contains("insufficient permissions")
        || text.contains("permission denied")
    {
        DeviceState::NoPermissions
    } else if text.contains("offline") {
        DeviceState::Offline
    } else if text.contains("no devices")
        || text.contains("no emulators")
        || text.contains("device not found")
        || text.contains("no device")
        || text.contains("cannot find device")
        || (text.contains("device") && text.contains("not found"))
    {
        DeviceState::NotFound
    } else if text.contains("connecting") || text.contains("still authorizing") {
        DeviceState::Connecting
    } else if text.contains("sideload") {
        DeviceState::Sideload
    } else if text.contains("recovery") {
        DeviceState::Recovery
    } else if text.contains("fastboot") || text.contains("bootloader") {
        DeviceState::Bootloader
    } else {
        return None;
    };
    Some(explain(state))
}

/// One-line status for a set of explanations.
///
/// Format: `N device(s): R ready, W waiting, B blocked` followed by the
/// distinct blocked state tokens in first-seen order, in parentheses, for
/// example `3 devices: 1 ready, 0 waiting, 2 blocked (unauthorized, offline)`.
/// An empty slice reads `No devices attached.`.
pub fn summary(explanations: &[Explanation]) -> String {
    if explanations.is_empty() {
        return "No devices attached.".to_string();
    }
    let mut ready = 0usize;
    let mut waiting = 0usize;
    let mut blocked = 0usize;
    let mut blocked_states: Vec<&'static str> = Vec::new();
    for explanation in explanations {
        match explanation.severity {
            Severity::Ready => ready += 1,
            Severity::Waiting => waiting += 1,
            Severity::Blocked => {
                blocked += 1;
                let token = explanation.state.token();
                if !blocked_states.contains(&token) {
                    blocked_states.push(token);
                }
            }
        }
    }
    let total = explanations.len();
    let noun = if total == 1 { "device" } else { "devices" };
    let mut line = format!("{total} {noun}: {ready} ready, {waiting} waiting, {blocked} blocked");
    if !blocked_states.is_empty() {
        line.push_str(" (");
        line.push_str(&blocked_states.join(", "));
        line.push(')');
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A realistic `adb devices -l` state column with transport noise.
    const UNAUTHORIZED_ROW: &str = "R58M12345              unauthorized usb:1-1 transport_id:3";

    #[test]
    fn parse_known_tokens() {
        let cases = [
            ("device", DeviceState::Ready),
            ("unauthorized", DeviceState::Unauthorized),
            ("offline", DeviceState::Offline),
            ("connecting", DeviceState::Connecting),
            ("authorizing", DeviceState::Connecting),
            ("bootloader", DeviceState::Bootloader),
            ("fastbootd", DeviceState::Bootloader),
            ("recovery", DeviceState::Recovery),
            ("sideload", DeviceState::Sideload),
            ("host", DeviceState::Host),
            ("no permissions", DeviceState::NoPermissions),
            ("insufficient permissions", DeviceState::NoPermissions),
            ("not found", DeviceState::NotFound),
        ];
        for (token, expected) in cases {
            assert_eq!(DeviceState::parse(token), expected, "{token}");
        }
    }

    #[test]
    fn parse_is_trimmed_and_case_insensitive() {
        assert_eq!(DeviceState::parse("  UNAUTHORIZED \r\n"), DeviceState::Unauthorized);
        assert_eq!(DeviceState::parse("Device"), DeviceState::Ready);
        assert_eq!(DeviceState::parse("No Permissions"), DeviceState::NoPermissions);
    }

    #[test]
    fn parse_never_panics_on_malformed_input() {
        let cases = ["", " ", "\u{0000}", "неизвестно", "d\u{0435}vice", "🌍", "device\nunauthorized"];
        for case in cases {
            let state = DeviceState::parse(case);
            // Multi-byte text is never accidentally the ASCII token.
            assert_eq!(state, DeviceState::Unknown, "{case:?}");
        }
        assert_eq!(DeviceState::parse("device🎉"), DeviceState::Unknown);
    }

    #[test]
    fn every_state_round_trips_through_its_token() {
        let states = [
            DeviceState::Ready,
            DeviceState::Unauthorized,
            DeviceState::Offline,
            DeviceState::Connecting,
            DeviceState::Bootloader,
            DeviceState::Recovery,
            DeviceState::Sideload,
            DeviceState::Host,
            DeviceState::NoPermissions,
            DeviceState::NotFound,
            DeviceState::Unknown,
        ];
        for state in states {
            assert_eq!(DeviceState::parse(state.token()), state, "{state}");
        }
    }

    #[test]
    fn only_ready_devices_can_deploy() {
        assert!(DeviceState::Ready.can_deploy());
        for state in [
            DeviceState::Unauthorized,
            DeviceState::Offline,
            DeviceState::Connecting,
            DeviceState::Bootloader,
            DeviceState::Recovery,
            DeviceState::Sideload,
            DeviceState::Host,
            DeviceState::NoPermissions,
            DeviceState::NotFound,
            DeviceState::Unknown,
        ] {
            assert!(!state.can_deploy(), "{state}");
            assert_ne!(state.severity(), Severity::Ready, "{state}");
        }
    }

    #[test]
    fn severity_classifies_blocked_and_waiting() {
        assert_eq!(DeviceState::Ready.severity(), Severity::Ready);
        assert_eq!(DeviceState::Connecting.severity(), Severity::Waiting);
        assert_eq!(DeviceState::Unauthorized.severity(), Severity::Blocked);
        assert_eq!(Severity::Blocked.label(), "blocked");
    }

    #[test]
    fn ready_device_needs_no_fixes() {
        let explanation = explain(DeviceState::Ready);
        assert!(explanation.can_deploy);
        assert!(explanation.fixes.is_empty());
        assert!(explanation.headline.contains("ready"));
        assert!(!explanation.cause.is_empty());
    }

    #[test]
    fn unauthorized_explains_the_rsa_prompt() {
        let explanation = explain_token(UNAUTHORIZED_ROW.split_whitespace().nth(1).unwrap());
        assert_eq!(explanation.state, DeviceState::Unauthorized);
        assert_eq!(explanation.severity, Severity::Blocked);
        assert!(!explanation.can_deploy);
        assert!(explanation.cause.contains("RSA key"));
        let titles: Vec<&str> = explanation.fixes.iter().map(|fix| fix.title).collect();
        assert_eq!(titles, vec!["Unlock the device", "Allow USB debugging", "Revoke and retry"]);
        assert!(explanation.fixes[2].detail.contains("adb kill-server"));
    }

    #[test]
    fn every_non_ready_state_has_a_cause_and_at_least_one_fix() {
        for token in [
            "unauthorized",
            "offline",
            "connecting",
            "bootloader",
            "recovery",
            "sideload",
            "host",
            "no permissions",
            "not found",
            "mystery-transport",
        ] {
            let explanation = explain_token(token);
            assert!(!explanation.headline.is_empty(), "{token}");
            assert!(!explanation.cause.is_empty(), "{token}");
            assert!(!explanation.fixes.is_empty(), "{token}");
            assert!(!explanation.can_deploy, "{token}");
        }
    }

    #[test]
    fn offline_and_permissions_have_specific_advice() {
        let offline = explain(DeviceState::Offline);
        assert!(offline.fixes.iter().any(|fix| fix.detail.contains("adb reconnect offline")));
        let permissions = explain(DeviceState::NoPermissions);
        assert!(permissions.fixes.iter().any(|fix| fix.detail.contains("udev")));
    }

    #[test]
    fn diagnose_recognizes_real_adb_errors() {
        let samples = [
            (
                "error: device unauthorized.\nThis adb server's $ADB_VENDOR_KEYS is not set\nTry 'adb kill-server' if that seems wrong.\nOtherwise check for a confirmation dialog on your device.",
                DeviceState::Unauthorized,
            ),
            ("error: device offline", DeviceState::Offline),
            ("error: no devices/emulators found", DeviceState::NotFound),
            (
                "error: insufficient permissions for device: user in plugdev group; are you root?",
                DeviceState::NoPermissions,
            ),
            ("adb: device still authorizing", DeviceState::Connecting),
            ("adb: failed to authenticate to 192.168.1.7:5555", DeviceState::Unauthorized),
            ("adb: device 'R58M12345' not found", DeviceState::NotFound),
        ];
        for (message, expected) in samples {
            let explanation = diagnose(message).unwrap_or_else(|| panic!("not recognized: {message}"));
            assert_eq!(explanation.state, expected, "{message}");
        }
    }

    #[test]
    fn diagnose_is_case_insensitive() {
        assert_eq!(diagnose("ERROR: DEVICE OFFLINE").unwrap().state, DeviceState::Offline);
        assert_eq!(diagnose("Device Unauthorized").unwrap().state, DeviceState::Unauthorized);
    }

    #[test]
    fn diagnose_returns_none_for_unrelated_text() {
        for message in [
            "",
            "error: cannot connect to daemon",
            "error: closed",
            "more than one device/emulator",
            "BUILD FAILED in 3s",
            "Kotlin: unresolved reference: foo",
        ] {
            assert!(diagnose(message).is_none(), "{message}");
        }
    }

    #[test]
    fn diagnose_never_panics_on_malformed_input() {
        let cases = [
            "unauthorized\u{0000}",
            "\u{FEFF}offline",
            "🌍 offline 🌍",
            "no permissions\n\t",
            &"offline ".repeat(10_000),
            "неизвестная ошибка",
            "\r\n\r\n",
        ];
        for case in cases {
            let _ = diagnose(case);
        }
        assert_eq!(diagnose(&"offline ".repeat(10_000)).unwrap().state, DeviceState::Offline);
    }

    #[test]
    fn explain_all_preserves_order_and_length() {
        let explanations = explain_all(&["device", "unauthorized", "offline", "device"]);
        let states: Vec<DeviceState> = explanations.iter().map(|e| e.state).collect();
        assert_eq!(
            states,
            vec![
                DeviceState::Ready,
                DeviceState::Unauthorized,
                DeviceState::Offline,
                DeviceState::Ready
            ]
        );
    }

    #[test]
    fn explain_all_of_nothing_is_empty() {
        assert!(explain_all(&[]).is_empty());
        assert_eq!(summary(&[]), "No devices attached.");
    }

    #[test]
    fn summary_counts_and_lists_blocked_states_once() {
        let explanations = explain_all(&["device", "unauthorized", "offline", "unauthorized"]);
        assert_eq!(
            summary(&explanations),
            "4 devices: 1 ready, 0 waiting, 3 blocked (unauthorized, offline)"
        );
        let single = explain_all(&["connecting"]);
        assert_eq!(summary(&single), "1 device: 0 ready, 1 waiting, 0 blocked");
    }

    #[test]
    fn summary_of_a_ready_device_has_no_state_list() {
        let explanations = explain_all(&["device", "device"]);
        assert_eq!(summary(&explanations), "2 devices: 2 ready, 0 waiting, 0 blocked");
    }

    #[test]
    fn display_uses_the_canonical_token() {
        assert_eq!(DeviceState::Unauthorized.to_string(), "unauthorized");
        assert_eq!(DeviceState::NoPermissions.to_string(), "no permissions");
        assert_eq!(Severity::Ready.to_string(), "ready");
    }
}
