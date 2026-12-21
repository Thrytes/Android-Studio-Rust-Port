//! External scrcpy mirroring session for the device panel.
//!
//! Mirroring is delegated to the real scrcpy binary instead of being
//! reimplemented: this module only locates the tool, turns UI choices into
//! command-line arguments, and tracks which device already has a live session.
//! Embedded video comes later; nothing here spawns a process.

use std::path::PathBuf;

/// Environment override for the scrcpy binary (file or install directory).
const ENV_VAR: &str = "RUSTUDIO_SCRCPY";

/// Candidate binary names, searched in this order.
const BINARY_NAMES: &[&str] = &["scrcpy.exe", "scrcpy"];

/// Index of the Balanced preset, the default for new sessions.
const BALANCED_INDEX: usize = 1;

/// Find scrcpy: an explicit path, then `RUSTUDIO_SCRCPY`, then `PATH`.
pub fn locate(explicit: Option<&std::path::Path>) -> Option<PathBuf> {
    if let Some(path) = explicit {
        if path.is_file() {
            return Some(path.to_path_buf());
        }
    }
    if let Some(value) = std::env::var_os(ENV_VAR) {
        let configured = PathBuf::from(value);
        if configured.is_file() {
            return Some(configured);
        }
        // A directory is accepted as well so the variable can point at an
        // unpacked scrcpy folder instead of the executable itself.
        for name in BINARY_NAMES {
            let candidate = configured.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    which(BINARY_NAMES)
}

/// Search every `PATH` entry for the first existing binary name.
fn which(names: &[&str]) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    for directory in std::env::split_paths(&path) {
        for name in names {
            let candidate = directory.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Read `scrcpy X.Y` out of version output.
///
/// scrcpy prints a banner such as `scrcpy 3.1 <https://...>`; other lines may
/// carry unrelated text, so only a `scrcpy` token followed by a version counts.
pub fn parse_version(output: &str) -> Option<(u32, u32)> {
    for line in output.lines() {
        let mut tokens = line.split_whitespace();
        while let Some(token) = tokens.next() {
            if token == "scrcpy" {
                if let Some(version) = tokens.next() {
                    if let Some(parsed) = parse_major_minor(version) {
                        return Some(parsed);
                    }
                }
            }
        }
    }
    None
}

/// Parse the leading `major.minor` of a version token, ignoring a patch part.
fn parse_major_minor(token: &str) -> Option<(u32, u32)> {
    let token = token.strip_prefix('v').unwrap_or(token);
    let mut parts = token.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next()?.parse::<u32>().ok()?;
    Some((major, minor))
}

/// One video quality preset offered by the mirror dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoPreset {
    pub name: &'static str,
    pub max_size: u32,
    pub fps: u32,
    pub bitrate_mbps: u32,
}

const BATTERY_SAVER: VideoPreset = VideoPreset {
    name: "Battery Saver",
    max_size: 720,
    fps: 20,
    bitrate_mbps: 2,
};

const BALANCED: VideoPreset = VideoPreset {
    name: "Balanced",
    max_size: 1080,
    fps: 30,
    bitrate_mbps: 4,
};

const SMOOTH: VideoPreset = VideoPreset {
    name: "Smooth",
    max_size: 1080,
    fps: 60,
    bitrate_mbps: 8,
};

const HIGH_QUALITY: VideoPreset = VideoPreset {
    name: "High Quality",
    max_size: 1440,
    fps: 60,
    bitrate_mbps: 12,
};

static PRESETS: [VideoPreset; 4] = [BATTERY_SAVER, BALANCED, SMOOTH, HIGH_QUALITY];

/// The preset table shown in the mirror dialog, cheapest first.
pub fn presets() -> &'static [VideoPreset] {
    &PRESETS
}

/// Resolve a stored preset index without indexing into the table.
fn preset_at(index: usize) -> &'static VideoPreset {
    // Indices persisted by an older build can be stale; falling back keeps a
    // launch possible instead of panicking.
    PRESETS.get(index).unwrap_or(&BALANCED)
}

/// User choices for one mirroring session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MirrorOptions {
    pub preset: usize,
    pub custom_fps: Option<u32>,
    pub custom_bitrate: Option<u32>,
    pub audio: bool,
    pub keep_awake: bool,
    pub turn_screen_off: bool,
    pub window_title: String,
}

impl Default for MirrorOptions {
    fn default() -> Self {
        Self {
            preset: BALANCED_INDEX,
            custom_fps: None,
            custom_bitrate: None,
            audio: false,
            keep_awake: true,
            turn_screen_off: false,
            window_title: "Rust Studio".to_string(),
        }
    }
}

/// Build the scrcpy command line for one device.
///
/// Custom fps/bitrate override the preset; the preset still supplies the size
/// cap because it is the one value the dialog never exposes separately.
pub fn launch_args(serial: &str, options: &MirrorOptions) -> Vec<String> {
    let preset = preset_at(options.preset);
    let fps = options.custom_fps.unwrap_or(preset.fps);
    let bitrate = options.custom_bitrate.unwrap_or(preset.bitrate_mbps);

    let mut args = Vec::new();
    args.push("-s".to_string());
    args.push(serial.to_string());
    args.push("--max-size".to_string());
    args.push(preset.max_size.to_string());
    args.push("--max-fps".to_string());
    args.push(fps.to_string());
    args.push("--video-bit-rate".to_string());
    args.push(format!("{bitrate}M"));
    args.push("--window-title".to_string());
    args.push(options.window_title.clone());
    if !options.audio {
        args.push("--no-audio".to_string());
    }
    if options.keep_awake {
        args.push("--stay-awake".to_string());
    }
    if options.turn_screen_off {
        args.push("--turn-screen-off".to_string());
    }
    args
}

/// Lifecycle of one mirroring session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MirrorState {
    Stopped,
    Starting,
    Running,
    Failed,
    Disconnected,
}

/// One scrcpy process, tracked per device serial.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MirrorSession {
    pub serial: String,
    pub state: MirrorState,
    pub args: Vec<String>,
}

/// Whether `serial` already has a session that is starting or running.
///
/// Used to refuse a second mirror window for the same device; terminal states
/// (stopped, failed, disconnected) do not block a retry.
pub fn is_running(sessions: &[MirrorSession], serial: &str) -> bool {
    sessions.iter().any(|session| {
        session.serial == serial
            && matches!(session.state, MirrorState::Starting | MirrorState::Running)
    })
}

/// One input event from the embedded mirror surface.
///
/// Coordinates are device pixels, so the caller first maps the pointer from
/// the painted view with [`map_pointer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MirrorInput {
    /// Finger down at device pixels.
    Down { x: u32, y: u32 },
    /// Finger moved while down.
    Move { x: u32, y: u32 },
    /// Finger lifted at device pixels.
    Up { x: u32, y: u32 },
    /// Key press by Android key code.
    Key { code: u32 },
}

/// Map a pointer position from the painted view to device pixels.
///
/// `view` is the painted size of the mirror inside the panel and `device` the
/// phone's screen size. `None` for an empty view or device. The result is
/// clamped to the screen, so a drag past the edge cannot produce an
/// off-screen coordinate.
pub fn map_pointer(
    position: (f32, f32),
    view: (f32, f32),
    device: (u32, u32),
) -> Option<(u32, u32)> {
    if view.0 <= 0.0
        || view.1 <= 0.0
        || view.0.is_nan()
        || view.1.is_nan()
        || device.0 == 0
        || device.1 == 0
    {
        return None;
    }
    let x = (position.0.max(0.0) / view.0 * device.0 as f32).round() as u32;
    let y = (position.1.max(0.0) / view.1 * device.1 as f32).round() as u32;
    Some((
        x.min(device.0.saturating_sub(1)),
        y.min(device.1.saturating_sub(1)),
    ))
}

/// adb command routing one input event to `serial`.
///
/// Touch events use `input motionevent`, which keeps a drag as separate
/// down/move/up events instead of replaying it as one swipe. `None` when the
/// serial is blank, since `adb -s` would otherwise target an empty selector.
pub fn input_command(serial: &str, input: MirrorInput) -> Option<String> {
    let serial = serial.trim();
    if serial.is_empty() {
        return None;
    }
    let shell = match input {
        MirrorInput::Down { x, y } => format!("input motionevent DOWN {x} {y}"),
        MirrorInput::Move { x, y } => format!("input motionevent MOVE {x} {y}"),
        MirrorInput::Up { x, y } => format!("input motionevent UP {x} {y}"),
        MirrorInput::Key { code } => format!("input keyevent {code}"),
    };
    Some(format!("adb -s {serial} shell {shell}"))
}

/// adb command for one finished gesture: a tap when the finger stayed put,
/// a swipe of `duration_ms` otherwise.
pub fn gesture_command(
    serial: &str,
    from: (u32, u32),
    to: (u32, u32),
    duration_ms: u32,
) -> Option<String> {
    let serial = serial.trim();
    if serial.is_empty() {
        return None;
    }
    let shell = if from == to {
        format!("input tap {} {}", from.0, from.1)
    } else {
        format!(
            "input swipe {} {} {} {} {}",
            from.0, from.1, to.0, to.1, duration_ms
        )
    };
    Some(format!("adb -s {serial} shell {shell}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args_for(preset: usize) -> Vec<String> {
        launch_args(
            "emulator-5554",
            &MirrorOptions {
                preset,
                ..MirrorOptions::default()
            },
        )
    }

    fn value_after<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
        let position = args.iter().position(|arg| arg == flag)?;
        args.get(position + 1).map(String::as_str)
    }

    fn session(serial: &str, state: MirrorState) -> MirrorSession {
        MirrorSession {
            serial: serial.to_string(),
            state,
            args: Vec::new(),
        }
    }

    #[test]
    fn locate_returns_an_explicit_existing_file() {
        let path = std::env::temp_dir().join(format!(
            "rustudio-mirror-locate-{}-{}.exe",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_nanos())
                .unwrap_or(0)
        ));
        if std::fs::write(&path, b"stub").is_err() {
            // A read-only temp directory is not what this test is about.
            return;
        }
        let found = locate(Some(&path));
        let _ = std::fs::remove_file(&path);
        assert_eq!(found.as_deref(), Some(path.as_path()));
    }

    #[test]
    fn parses_the_scrcpy_version_banner() {
        let banner = "scrcpy 3.1 <https://github.com/Genymobile/scrcpy>";
        assert_eq!(parse_version(banner), Some((3, 1)));
    }

    #[test]
    fn ignores_leading_text_on_other_lines() {
        let output = "INFO: Using SDL 2.30.9\nscrcpy 2.4 <https://github.com/Genymobile/scrcpy>\n";
        assert_eq!(parse_version(output), Some((2, 4)));
    }

    #[test]
    fn accepts_a_patch_release() {
        assert_eq!(
            parse_version("scrcpy 3.10.2 <https://example>"),
            Some((3, 10))
        );
    }

    #[test]
    fn rejects_output_without_a_version() {
        assert_eq!(parse_version("adb error: device offline"), None);
        assert_eq!(
            parse_version("scrcpy <https://github.com/Genymobile/scrcpy>"),
            None
        );
    }

    #[test]
    fn preset_table_matches_the_ui() {
        let table: Vec<(&str, u32, u32, u32)> = presets()
            .iter()
            .map(|preset| {
                (
                    preset.name,
                    preset.max_size,
                    preset.fps,
                    preset.bitrate_mbps,
                )
            })
            .collect();
        assert_eq!(
            table,
            vec![
                ("Battery Saver", 720, 20, 2),
                ("Balanced", 1080, 30, 4),
                ("Smooth", 1080, 60, 8),
                ("High Quality", 1440, 60, 12),
            ]
        );
    }

    #[test]
    fn defaults_are_balanced_and_quiet() {
        let options = MirrorOptions::default();
        assert_eq!(options.preset, 1);
        assert_eq!(options.custom_fps, None);
        assert_eq!(options.custom_bitrate, None);
        assert!(!options.audio);
        assert!(options.keep_awake);
        assert!(!options.turn_screen_off);
        assert_eq!(options.window_title, "Rust Studio");
    }

    #[test]
    fn launch_args_follow_each_preset() {
        let expected = [(720, 20, 2), (1080, 30, 4), (1080, 60, 8), (1440, 60, 12)];
        for (index, (max_size, fps, bitrate)) in expected.iter().enumerate() {
            let args = args_for(index);
            let max_size_text = max_size.to_string();
            let fps_text = fps.to_string();
            let bitrate_text = format!("{bitrate}M");
            assert_eq!(
                value_after(&args, "--max-size"),
                Some(max_size_text.as_str())
            );
            assert_eq!(value_after(&args, "--max-fps"), Some(fps_text.as_str()));
            assert_eq!(
                value_after(&args, "--video-bit-rate"),
                Some(bitrate_text.as_str())
            );
        }
    }

    #[test]
    fn launch_args_start_with_the_serial_and_title() {
        let args = launch_args("emulator-5554", &MirrorOptions::default());
        assert_eq!(args.first().map(String::as_str), Some("-s"));
        assert_eq!(value_after(&args, "-s"), Some("emulator-5554"));
        assert_eq!(value_after(&args, "--window-title"), Some("Rust Studio"));
    }

    #[test]
    fn custom_fps_and_bitrate_override_the_preset() {
        let options = MirrorOptions {
            preset: 0,
            custom_fps: Some(45),
            custom_bitrate: Some(6),
            ..MirrorOptions::default()
        };
        let args = launch_args("emulator-5554", &options);
        assert_eq!(value_after(&args, "--max-fps"), Some("45"));
        assert_eq!(value_after(&args, "--video-bit-rate"), Some("6M"));
        // The preset still supplies the size cap.
        assert_eq!(value_after(&args, "--max-size"), Some("720"));
    }

    #[test]
    fn launch_args_include_toggles() {
        let args = launch_args("R58M1234", &MirrorOptions::default());
        assert!(args.iter().any(|arg| arg == "--no-audio"));
        assert!(args.iter().any(|arg| arg == "--stay-awake"));
        assert!(!args.iter().any(|arg| arg == "--turn-screen-off"));

        let options = MirrorOptions {
            audio: true,
            keep_awake: false,
            turn_screen_off: true,
            ..MirrorOptions::default()
        };
        let args = launch_args("R58M1234", &options);
        assert!(!args.iter().any(|arg| arg == "--no-audio"));
        assert!(!args.iter().any(|arg| arg == "--stay-awake"));
        assert!(args.iter().any(|arg| arg == "--turn-screen-off"));
    }

    #[test]
    fn unknown_preset_falls_back_instead_of_panicking() {
        let args = launch_args(
            "emulator-5554",
            &MirrorOptions {
                preset: usize::MAX,
                ..MirrorOptions::default()
            },
        );
        assert_eq!(value_after(&args, "--max-fps"), Some("30"));
        assert_eq!(value_after(&args, "--max-size"), Some("1080"));
    }

    #[test]
    fn duplicate_prevention_covers_active_states() {
        let sessions = vec![
            session("emulator-5554", MirrorState::Running),
            session("R58M1234", MirrorState::Starting),
            session("offline-1", MirrorState::Stopped),
            session("offline-2", MirrorState::Failed),
            session("offline-3", MirrorState::Disconnected),
        ];
        assert!(is_running(&sessions, "emulator-5554"));
        assert!(is_running(&sessions, "R58M1234"));
        assert!(!is_running(&sessions, "offline-1"));
        assert!(!is_running(&sessions, "offline-2"));
        assert!(!is_running(&sessions, "offline-3"));
        assert!(!is_running(&sessions, "unknown"));
        assert!(!is_running(&[], "emulator-5554"));
    }

    #[test]
    fn pointer_mapping_scales_and_clamps() {
        // A 540x1200 painted view of a 1080x2400 phone doubles coordinates.
        assert_eq!(
            map_pointer((100.0, 200.0), (540.0, 1200.0), (1080, 2400)),
            Some((200, 400))
        );
        // Out-of-view pointers clamp to the last device pixel.
        assert_eq!(
            map_pointer((9999.0, 9999.0), (540.0, 1200.0), (1080, 2400)),
            Some((1079, 2399))
        );
        assert_eq!(
            map_pointer((-5.0, -5.0), (540.0, 1200.0), (1080, 2400)),
            Some((0, 0))
        );
        // Degenerate surfaces have nothing to map.
        assert_eq!(map_pointer((1.0, 1.0), (0.0, 100.0), (1080, 2400)), None);
        assert_eq!(map_pointer((1.0, 1.0), (100.0, 100.0), (0, 0)), None);
    }

    #[test]
    fn input_commands_route_to_the_serial() {
        assert_eq!(
            input_command("emulator-5554", MirrorInput::Down { x: 10, y: 20 }).as_deref(),
            Some("adb -s emulator-5554 shell input motionevent DOWN 10 20")
        );
        assert_eq!(
            input_command("emulator-5554", MirrorInput::Move { x: 11, y: 21 }).as_deref(),
            Some("adb -s emulator-5554 shell input motionevent MOVE 11 21")
        );
        assert_eq!(
            input_command("emulator-5554", MirrorInput::Up { x: 12, y: 22 }).as_deref(),
            Some("adb -s emulator-5554 shell input motionevent UP 12 22")
        );
        // 4 is KEYCODE_BACK.
        assert_eq!(
            input_command("R58M1234", MirrorInput::Key { code: 4 }).as_deref(),
            Some("adb -s R58M1234 shell input keyevent 4")
        );
        assert_eq!(input_command("  ", MirrorInput::Key { code: 4 }), None);
    }

    #[test]
    fn gestures_collapse_to_tap_or_swipe() {
        assert_eq!(
            gesture_command("serial-1", (5, 6), (5, 6), 100).as_deref(),
            Some("adb -s serial-1 shell input tap 5 6")
        );
        assert_eq!(
            gesture_command("serial-1", (5, 6), (50, 60), 250).as_deref(),
            Some("adb -s serial-1 shell input swipe 5 6 50 60 250")
        );
        assert_eq!(gesture_command("", (0, 0), (1, 1), 10), None);
    }

    #[test]
    fn a_painted_pointer_routes_end_to_end() {
        let (x, y) = map_pointer((360.0, 800.0), (720.0, 1600.0), (1080, 2400)).unwrap();
        assert_eq!((x, y), (540, 1200));
        assert_eq!(
            input_command("emulator-5554", MirrorInput::Down { x, y }).as_deref(),
            Some("adb -s emulator-5554 shell input motionevent DOWN 540 1200")
        );
    }
}
