//! Screenshots and screen recording from a device, without ffmpeg.
//!
//! `adb exec-out screencap -p` streams a PNG on stdout and `adb shell
//! screenrecord` records an MP4 on the device, so the host only has to build
//! the arguments, validate the PNG, and store the file. Nothing here shells
//! out: callers run the commands and pass the captured bytes in.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// The 8-byte signature every PNG file starts with (RFC 2083, section 3.1).
const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

/// Smallest possible chunk: 4-byte length, 4-byte type, 4-byte CRC.
const MIN_CHUNK_LEN: usize = 12;

/// One in-flight screen recording.
#[derive(Debug, Clone)]
pub struct Recording {
    /// Path on the device, e.g. `/sdcard/recording.mp4`.
    pub remote: String,
    /// Where the recording is pulled to on the host.
    pub local: PathBuf,
    /// When the recording started, for elapsed-time display.
    pub started_at: Instant,
}

/// Replace every character outside `[A-Za-z0-9._-]` with `-`.
///
/// Stamps come from clocks and user input, so they may contain spaces,
/// colons, or path separators; none of those are safe in a file name.
fn sanitize_stamp(stamp: &str) -> String {
    stamp
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '-'
            }
        })
        .collect()
}

/// File name for a screenshot taken at `stamp`.
pub fn screenshot_file_name(stamp: &str) -> String {
    format!("screenshot-{}.png", sanitize_stamp(stamp))
}

/// File name for a recording taken at `stamp`.
pub fn recording_file_name(stamp: &str) -> String {
    format!("recording-{}.mp4", sanitize_stamp(stamp))
}

/// Whether `bytes` looks like a PNG: the signature plus at least one chunk.
///
/// Only the framing is checked here. Decoding the image is the viewer's job;
/// this guard exists so a failed `screencap` (an error message on stdout) is
/// not written out as a `.png`.
pub fn validate_png(bytes: &[u8]) -> bool {
    bytes.starts_with(&PNG_SIGNATURE) && bytes.len() >= PNG_SIGNATURE.len() + MIN_CHUNK_LEN
}

/// Validate `bytes` as a PNG and write them to `directory/<screenshot name>`.
///
/// The directory is created if needed. An existing file is never replaced:
/// a second capture with the same stamp returns an error instead of losing
/// the first one.
pub fn write_screenshot(directory: &Path, stamp: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    if !validate_png(bytes) {
        return Err("Screenshot data is not a valid PNG".to_string());
    }

    std::fs::create_dir_all(directory)
        .map_err(|e| format!("Could not create {}: {e}", directory.display()))?;

    let path = directory.join(screenshot_file_name(stamp));
    if path.exists() {
        return Err(format!("Screenshot already exists: {}", path.display()));
    }

    // `create_new` also refuses the file if it appears between the check above
    // and this open, so a race cannot overwrite a screenshot either.
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|e| format!("Could not create {}: {e}", path.display()))?;
    file.write_all(bytes)
        .map_err(|e| format!("Could not write {}: {e}", path.display()))?;

    Ok(path)
}

/// adb arguments that stream a PNG screenshot to stdout.
pub fn screencap_args(serial: &str) -> Vec<String> {
    [
        "-s",
        serial,
        "exec-out",
        "screencap",
        // `-p` asks for PNG; without it screencap emits raw pixels.
        "-p",
    ]
    .iter()
    .map(|arg| arg.to_string())
    .collect()
}

/// adb arguments that record the screen to `remote` on the device.
///
/// `duration_s` becomes `--time-limit` and `bitrate_mbps` becomes
/// `--bit-rate` (Android expects bits per second). Both flags are omitted
/// when the caller does not set them, leaving screenrecord's defaults.
pub fn recording_args(
    serial: &str,
    remote: &str,
    duration_s: Option<u32>,
    bitrate_mbps: Option<u32>,
) -> Vec<String> {
    let mut args: Vec<String> = ["-s", serial, "shell", "screenrecord"]
        .iter()
        .map(|arg| arg.to_string())
        .collect();

    if let Some(seconds) = duration_s {
        args.push("--time-limit".to_string());
        args.push(seconds.to_string());
    }
    if let Some(mbps) = bitrate_mbps {
        args.push("--bit-rate".to_string());
        // u64 keeps even u32::MAX megabits exact instead of saturating.
        args.push((u64::from(mbps) * 1_000_000).to_string());
    }

    // The remote path must come last: screenrecord treats it as the output.
    args.push(remote.to_string());
    args
}

/// Convert a non-zero duration in seconds to `u32`, or `None`.
fn nonzero_u32(value: u64) -> Option<u32> {
    if value == 0 || value > u64::from(u32::MAX) {
        return None;
    }
    u32::try_from(value).ok()
}

/// Parse a recording length: `90`, `90s`, `2m30s`, `1h2m3s`.
///
/// Returns `None` for zero, empty or malformed text, and for values that do
/// not fit in `u32`. A bare number is seconds; with units, every number must
/// carry one and units must appear at most once, largest first.
pub fn parse_recording_duration(text: &str) -> Option<u32> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }

    // Plain digits are seconds (`90`); anything else needs unit pairs.
    if text.bytes().all(|b| b.is_ascii_digit()) {
        return nonzero_u32(text.parse::<u64>().ok()?);
    }

    let mut total: u64 = 0;
    let mut digits = String::new();
    let mut last_rank: Option<u8> = None;

    for c in text.chars() {
        if c.is_ascii_digit() {
            digits.push(c);
            continue;
        }

        let (unit_seconds, rank) = match c {
            'h' | 'H' => (3600u64, 3u8),
            'm' | 'M' => (60u64, 2),
            's' | 'S' => (1u64, 1),
            _ => return None,
        };
        if digits.is_empty() {
            return None;
        }
        // Reject duplicates (`2m3m`) and out-of-order units (`30s2m`).
        if last_rank.is_some_and(|last| rank >= last) {
            return None;
        }

        let value = digits.parse::<u64>().ok()?;
        total = total.checked_add(value.checked_mul(unit_seconds)?)?;
        digits.clear();
        last_rank = Some(rank);
    }

    // `2m30` is ambiguous (seconds or minutes?), so a trailing bare number
    // after a unit is rejected rather than guessed.
    if !digits.is_empty() {
        return None;
    }

    nonzero_u32(total)
}

/// Format seconds as `mm:ss`; minutes keep counting past 59.
pub fn format_duration(seconds: u32) -> String {
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Signature + one empty IEND chunk: the smallest well-formed PNG.
    const MINIMAL_PNG: [u8; 20] = [
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, // signature
        0, 0, 0, 0, b'I', b'E', b'N', b'D', // empty IEND chunk
        0xAE, 0x42, 0x60, 0x82, // IEND CRC
    ];

    fn temp_dir(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!("rstudio-capture-{}-{label}", std::process::id()))
    }

    #[test]
    fn screenshot_names_are_sanitized() {
        assert_eq!(
            screenshot_file_name("2026-12-09_10-20-30"),
            "screenshot-2026-12-09_10-20-30.png"
        );
        assert_eq!(
            screenshot_file_name("2026-12-09 10:20:30"),
            "screenshot-2026-12-09-10-20-30.png"
        );
        assert_eq!(screenshot_file_name("a/b\\c"), "screenshot-a-b-c.png");
        assert_eq!(screenshot_file_name(""), "screenshot-.png");
    }

    #[test]
    fn recording_names_are_sanitized() {
        assert_eq!(
            recording_file_name("2026-12-09_10-20-30"),
            "recording-2026-12-09_10-20-30.mp4"
        );
        assert_eq!(
            recording_file_name("2026-12-09 10:20:30"),
            "recording-2026-12-09-10-20-30.mp4"
        );
    }

    #[test]
    fn validates_png_signature_and_length() {
        assert!(validate_png(&MINIMAL_PNG));
        assert!(validate_png(&[MINIMAL_PNG.as_slice(), &[0u8; 4],].concat()));

        // Right length, wrong signature.
        let mut bad_signature = MINIMAL_PNG;
        bad_signature[1] = b'X';
        assert!(!validate_png(&bad_signature));

        // Right signature, but no complete chunk.
        assert!(!validate_png(&PNG_SIGNATURE));
        assert!(!validate_png(
            &MINIMAL_PNG[..PNG_SIGNATURE.len() + MIN_CHUNK_LEN - 1]
        ));
        assert!(!validate_png(&[]));
    }

    #[test]
    fn write_screenshot_creates_directory_and_refuses_overwrite() {
        let dir = temp_dir("write").join("nested");
        let stamp = "2026-12-09 10:20:30";

        let first = write_screenshot(&dir, stamp, &MINIMAL_PNG).expect("first write");
        assert_eq!(first, dir.join("screenshot-2026-12-09-10-20-30.png"));
        assert_eq!(std::fs::read(&first).expect("read back"), MINIMAL_PNG);

        // Same stamp again: the existing screenshot must survive untouched.
        let second = write_screenshot(&dir, stamp, &MINIMAL_PNG);
        assert!(second.is_err());
        assert_eq!(std::fs::read(&first).expect("still readable"), MINIMAL_PNG);

        // Invalid PNG is rejected before anything is written.
        let invalid = write_screenshot(&dir, "other", b"not a png");
        assert!(invalid.is_err());
        assert!(!dir.join("screenshot-other.png").exists());

        let _ = std::fs::remove_dir_all(temp_dir("write"));
    }

    #[test]
    fn screencap_args_name_serial_and_png_mode() {
        let args = screencap_args("emulator-5554");
        assert_eq!(
            args,
            vec!["-s", "emulator-5554", "exec-out", "screencap", "-p"]
        );
    }

    #[test]
    fn recording_args_include_flags_and_remote() {
        let args = recording_args("R58M12345", "/sdcard/demo.mp4", Some(90), Some(8));
        assert_eq!(
            args,
            vec![
                "-s",
                "R58M12345",
                "shell",
                "screenrecord",
                "--time-limit",
                "90",
                "--bit-rate",
                "8000000",
                "/sdcard/demo.mp4",
            ]
        );

        // No options: screenrecord defaults, path still last.
        let bare = recording_args("serial", "/sdcard/a.mp4", None, None);
        assert_eq!(
            bare,
            vec!["-s", "serial", "shell", "screenrecord", "/sdcard/a.mp4"]
        );
    }

    #[test]
    fn parses_recording_durations() {
        assert_eq!(parse_recording_duration("90"), Some(90));
        assert_eq!(parse_recording_duration("90s"), Some(90));
        assert_eq!(parse_recording_duration("2m30s"), Some(150));
        assert_eq!(parse_recording_duration("1h2m3s"), Some(3723));
        assert_eq!(parse_recording_duration(" 45s "), Some(45));
        // A zero component is fine as long as the total is not zero.
        assert_eq!(parse_recording_duration("0m30s"), Some(30));

        for garbage in [
            "",
            "abc",
            "0",
            "0s",
            "0m0s",
            "-5",
            "1.5m",
            "2m30",
            "30s2m",
            "2m3m",
            "m30s",
            "99999999999999999999s",
        ] {
            assert_eq!(parse_recording_duration(garbage), None, "{garbage:?}");
        }
    }

    #[test]
    fn formats_and_round_trips_durations() {
        assert_eq!(format_duration(0), "00:00");
        assert_eq!(format_duration(90), "01:30");
        assert_eq!(format_duration(3600), "60:00");

        // Parse a unit form, format it, and parse the formatted seconds back.
        for text in ["90", "90s", "2m30s", "1h2m3s"] {
            let seconds = parse_recording_duration(text).expect("valid duration");
            let formatted = format_duration(seconds);
            let round_trip = parse_recording_duration(&format!("{seconds}s"));
            assert_eq!(round_trip, Some(seconds), "{text} -> {formatted}");
        }
    }
}
