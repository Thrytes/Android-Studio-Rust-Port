//! Device session recording: start, stop and save a playable video.
//!
//! `screenrecord` runs on the device and writes an MP4 to a remote path. A
//! session is only useful once the remote file is pulled back and confirmed to
//! be non-empty, so this module builds each adb command and tracks the pieces
//! of one recording. Commands are built as argument vectors instead of a
//! single shell string so serials and paths with spaces survive unchanged.

/// One in-flight or finished screen recording of a device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recording {
    pub serial: String,
    pub remote: String,
    pub local: String,
    pub started: bool,
}

/// Where `screenrecord` writes on the device by default.
pub fn default_remote() -> &'static str {
    "/sdcard/session.mp4"
}

/// Check a `--bit-rate` value before it reaches the device.
///
/// `screenrecord` accepts bits per second as plain digits with an optional
/// `K`, `M` or `G` suffix. Validating here turns a device-side failure into an
/// immediate, readable error at the point the user typed the value.
pub fn validate_bitrate(value: &str) -> Result<(), String> {
    let digits = value
        .strip_suffix('K')
        .or_else(|| value.strip_suffix('M'))
        .or_else(|| value.strip_suffix('G'))
        .unwrap_or(value);

    // Only ASCII digits: a decimal point or sign would be rejected by
    // screenrecord, and a bare suffix has no number at all.
    if !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()) {
        Ok(())
    } else {
        Err("Use a bit rate such as 4M, 16M or 6000000.".to_string())
    }
}

/// Build the adb command that starts recording on `serial`.
///
/// `time_limit` is in seconds and lets the recording stop on its own, which
/// matters when the stop command cannot reach the device.
pub fn start_args(
    serial: &str,
    remote: &str,
    bitrate: Option<&str>,
    time_limit: Option<u32>,
) -> Vec<String> {
    let mut args: Vec<String> = ["adb", "-s", serial, "shell", "screenrecord"]
        .iter()
        .map(|part| part.to_string())
        .collect();

    if let Some(bitrate) = bitrate {
        args.push("--bit-rate".to_string());
        args.push(bitrate.to_string());
    }
    if let Some(time_limit) = time_limit {
        args.push("--time-limit".to_string());
        args.push(time_limit.to_string());
    }

    // The remote path must come last: screenrecord treats it as the output
    // file, not as an option.
    args.push(remote.to_string());
    args
}

/// Build the command that stops the running recording.
///
/// SIGINT lets `screenrecord` finish the MP4 container before exiting;
/// terminating it harder would leave a file that players cannot open.
pub fn stop_command(serial: &str) -> String {
    format!("adb -s {serial} shell pkill -SIGINT screenrecord")
}

/// Build the command that copies the finished recording to the host.
pub fn pull_args(serial: &str, remote: &str, local: &str) -> Vec<String> {
    ["adb", "-s", serial, "pull", remote, local]
        .iter()
        .map(|part| part.to_string())
        .collect()
}

/// Reject a pulled file that cannot be played.
///
/// A zero-byte pull usually means the device never wrote the file or the
/// recording was killed before the container was finalized; either way there
/// is nothing a player could open.
pub fn playable_check(size_bytes: u64) -> Result<(), String> {
    if size_bytes > 0 {
        Ok(())
    } else {
        Err("The recording is empty.".to_string())
    }
}

/// Name the local file for a recording made at `stamp`.
///
/// Stamps often contain `:`, spaces or `/`, none of which are portable in
/// file names, so every non-alphanumeric character becomes a dash.
pub fn local_name(stamp: &str) -> String {
    let sanitized: String = stamp
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() {
                ch
            } else {
                '-'
            }
        })
        .collect();
    format!("session-{sanitized}.mp4")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|part| part.to_string()).collect()
    }

    #[test]
    fn default_remote_is_the_session_file() {
        assert_eq!(default_remote(), "/sdcard/session.mp4");
    }

    #[test]
    fn bitrate_accepts_units_and_plain_digits() {
        for value in ["4M", "16M", "800K", "1G", "6000000"] {
            assert!(
                validate_bitrate(value).is_ok(),
                "expected {value} to be accepted"
            );
        }
    }

    #[test]
    fn bitrate_rejects_empty_and_garbage() {
        for value in ["", "M", "4T", "4.5M", "4 M", "-4M", "4m", "fast"] {
            assert!(
                validate_bitrate(value).is_err(),
                "expected {value} to be rejected"
            );
        }
    }

    #[test]
    fn start_args_bare() {
        assert_eq!(
            start_args("emulator-5554", default_remote(), None, None),
            strings(&[
                "adb",
                "-s",
                "emulator-5554",
                "shell",
                "screenrecord",
                "/sdcard/session.mp4",
            ])
        );
    }

    #[test]
    fn start_args_with_bitrate_and_time_limit() {
        assert_eq!(
            start_args("R58M12345", "/sdcard/demo.mp4", Some("16M"), Some(180)),
            strings(&[
                "adb",
                "-s",
                "R58M12345",
                "shell",
                "screenrecord",
                "--bit-rate",
                "16M",
                "--time-limit",
                "180",
                "/sdcard/demo.mp4",
            ])
        );
    }

    #[test]
    fn stop_command_targets_screenrecord() {
        assert_eq!(
            stop_command("R58M12345"),
            "adb -s R58M12345 shell pkill -SIGINT screenrecord"
        );
    }

    #[test]
    fn pull_args_copy_remote_to_local() {
        assert_eq!(
            pull_args("emulator-5554", "/sdcard/session.mp4", "session-demo.mp4"),
            strings(&[
                "adb",
                "-s",
                "emulator-5554",
                "pull",
                "/sdcard/session.mp4",
                "session-demo.mp4",
            ])
        );
    }

    #[test]
    fn playable_check_rejects_only_empty_files() {
        assert_eq!(playable_check(0), Err("The recording is empty.".to_string()));
        assert!(playable_check(1).is_ok());
        assert!(playable_check(1024).is_ok());
    }

    #[test]
    fn local_name_sanitizes_the_stamp() {
        assert_eq!(
            local_name("2026-12-12 10:30:00"),
            "session-2026-12-12-10-30-00.mp4"
        );
        assert_eq!(local_name("2026/12/12"), "session-2026-12-12.mp4");
        assert_eq!(local_name("20261212T103000"), "session-20261212T103000.mp4");
    }
}
