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
    stop_args(serial).join(" ")
}

/// [`stop_command`] as arguments, for callers that spawn without a shell.
pub fn stop_args(serial: &str) -> Vec<String> {
    [
        "adb",
        "-s",
        serial,
        "shell",
        "pkill",
        "-SIGINT",
        "screenrecord",
    ]
    .iter()
    .map(|part| part.to_string())
    .collect()
}

/// Build the command that copies the finished recording to the host.
pub fn pull_args(serial: &str, remote: &str, local: &str) -> Vec<String> {
    ["adb", "-s", serial, "pull", remote, local]
        .iter()
        .map(|part| part.to_string())
        .collect()
}

/// Command that opens a saved recording in the system player.
pub fn playback_args(local: &str) -> Vec<String> {
    let parts: &[&str] = if cfg!(windows) {
        // `start` is a cmd builtin and takes the empty title before the file.
        &["cmd", "/C", "start", "", local]
    } else if cfg!(target_os = "macos") {
        &["open", local]
    } else {
        &["xdg-open", local]
    };
    parts.iter().map(|part| part.to_string()).collect()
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

/// Reject pulled bytes that are not a playable MP4.
///
/// An MP4 starts with a box header: a 4-byte size followed by `ftyp`. An empty
/// or truncated pull (screenrecord killed before finalizing the container)
/// fails here even when its size is non-zero.
pub fn playable_bytes(data: &[u8]) -> Result<(), String> {
    if data.is_empty() {
        return Err("The recording is empty.".to_string());
    }
    if data.len() < 8 || &data[4..8] != b"ftyp" {
        return Err("The recording is not a playable MP4.".to_string());
    }
    Ok(())
}

/// Name the local file for a recording made at `stamp`.
///
/// Stamps often contain `:`, spaces or `/`, none of which are portable in
/// file names, so every non-alphanumeric character becomes a dash.
pub fn local_name(stamp: &str) -> String {
    let sanitized: String = stamp
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '-' })
        .collect();
    format!("session-{sanitized}.mp4")
}

/// Stage of one recording workflow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Nothing has run yet.
    Idle,
    /// `screenrecord` is running on the device.
    Recording,
    /// Recording was stopped; the remote file is ready to pull.
    Stopped,
    /// The file was copied to the host and waits for a size check.
    Pulled,
    /// The non-empty file was accepted as the saved recording.
    Saved,
}

impl Phase {
    /// Short word for status lines and errors.
    pub fn label(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Recording => "recording",
            Self::Stopped => "stopped",
            Self::Pulled => "pulled",
            Self::Saved => "saved",
        }
    }
}

/// One recording's progress through start, stop, pull and save.
///
/// Each step returns the adb command to run and refuses to advance out of
/// order, so a stop cannot fire before a start and a file is never declared
/// saved before it was pulled and checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub recording: Recording,
    pub phase: Phase,
}

impl Session {
    /// A new idle session for `serial`, writing `remote` and saving `local`.
    pub fn new(serial: &str, remote: &str, local: &str) -> Self {
        Self {
            recording: Recording {
                serial: serial.to_string(),
                remote: remote.to_string(),
                local: local.to_string(),
                started: false,
            },
            phase: Phase::Idle,
        }
    }

    /// Start recording and return the adb arguments.
    ///
    /// The bit rate is validated here, and both the remote and local paths
    /// must be non-empty, before the phase moves to [`Phase::Recording`].
    pub fn start(
        &mut self,
        bitrate: Option<&str>,
        time_limit: Option<u32>,
    ) -> Result<Vec<String>, String> {
        if self.phase != Phase::Idle {
            return Err(format!(
                "Cannot start: the recording is {}.",
                self.phase.label()
            ));
        }
        if let Some(bitrate) = bitrate {
            validate_bitrate(bitrate)?;
        }
        if self.recording.remote.trim().is_empty() {
            return Err("Choose a remote recording path.".to_string());
        }
        if self.recording.local.trim().is_empty() {
            return Err("Choose a local recording file.".to_string());
        }
        self.phase = Phase::Recording;
        self.recording.started = true;
        Ok(start_args(
            &self.recording.serial,
            &self.recording.remote,
            bitrate,
            time_limit,
        ))
    }

    /// Stop the running recording and return the adb command.
    pub fn stop(&mut self) -> Result<String, String> {
        if self.phase != Phase::Recording {
            return Err(format!(
                "Cannot stop: the recording is {}.",
                self.phase.label()
            ));
        }
        self.phase = Phase::Stopped;
        self.recording.started = false;
        Ok(stop_command(&self.recording.serial))
    }

    /// Copy the stopped recording to the host and return the adb arguments.
    pub fn pull(&mut self) -> Result<Vec<String>, String> {
        if self.phase != Phase::Stopped {
            return Err(format!(
                "Cannot pull: the recording is {}.",
                self.phase.label()
            ));
        }
        self.phase = Phase::Pulled;
        Ok(pull_args(
            &self.recording.serial,
            &self.recording.remote,
            &self.recording.local,
        ))
    }

    /// Accept the pulled file when `size_bytes` proves it is playable.
    ///
    /// Returns the local path. An empty file keeps the session at
    /// [`Phase::Pulled`] so a second pull can be tried.
    pub fn save(&mut self, size_bytes: u64) -> Result<String, String> {
        if self.phase != Phase::Pulled {
            return Err(format!(
                "Cannot save: the recording is {}.",
                self.phase.label()
            ));
        }
        playable_check(size_bytes)?;
        self.phase = Phase::Saved;
        Ok(self.recording.local.clone())
    }

    /// Accept the pulled file when its bytes are a playable MP4.
    ///
    /// Like [`Session::save`], but checks the container instead of only the
    /// size. Bad bytes keep the session at [`Phase::Pulled`] so a second pull
    /// can be tried.
    pub fn save_bytes(&mut self, data: &[u8]) -> Result<String, String> {
        if self.phase != Phase::Pulled {
            return Err(format!(
                "Cannot save: the recording is {}.",
                self.phase.label()
            ));
        }
        playable_bytes(data)?;
        self.phase = Phase::Saved;
        Ok(self.recording.local.clone())
    }

    /// Accept the pulled file by reading and validating it from disk.
    ///
    /// The local path is read, checked with [`playable_bytes`] and saved like
    /// [`Session::save_bytes`]. An unreadable or unplayable file keeps the
    /// session at [`Phase::Pulled`] so the pull can be retried.
    pub fn save_file(&mut self) -> Result<String, String> {
        if self.phase != Phase::Pulled {
            return Err(format!(
                "Cannot save: the recording is {}.",
                self.phase.label()
            ));
        }
        let data = std::fs::read(&self.recording.local)
            .map_err(|error| format!("{}: {error}", self.recording.local))?;
        playable_bytes(&data)?;
        self.phase = Phase::Saved;
        Ok(self.recording.local.clone())
    }
}

/// Run one recording workflow end to end with `run`.
///
/// `run` executes one adb argument vector and reports success; `pulled_size`
/// is the size of the file the pull produced. The session is restored to its
/// state before the call when any command fails, so a retry starts clean
/// instead of being stuck in a half-advanced phase. Returns the final phase.
pub fn run_session(
    session: &mut Session,
    bitrate: Option<&str>,
    time_limit: Option<u32>,
    pulled_size: u64,
    mut run: impl FnMut(&[String]) -> Result<(), String>,
) -> Result<Phase, String> {
    let snapshot = session.clone();
    let result = (|| {
        run(&session.start(bitrate, time_limit)?)?;
        session.stop()?;
        run(&stop_args(&session.recording.serial))?;
        run(&session.pull()?)?;
        session.save(pulled_size)?;
        Ok(session.phase)
    })();
    if result.is_err() {
        *session = snapshot;
    }
    result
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
        assert_eq!(
            playable_check(0),
            Err("The recording is empty.".to_string())
        );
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

    #[test]
    fn session_runs_start_stop_pull_save() {
        let mut session = Session::new("emulator-5554", default_remote(), "session.mp4");
        assert_eq!(session.phase, Phase::Idle);

        assert_eq!(
            session.start(Some("4M"), Some(60)).unwrap(),
            start_args("emulator-5554", default_remote(), Some("4M"), Some(60))
        );
        assert!(session.recording.started);
        assert_eq!(session.phase, Phase::Recording);

        assert_eq!(session.stop().unwrap(), stop_command("emulator-5554"));
        assert!(!session.recording.started);
        assert_eq!(session.phase, Phase::Stopped);

        assert_eq!(
            session.pull().unwrap(),
            pull_args("emulator-5554", default_remote(), "session.mp4")
        );
        assert_eq!(session.phase, Phase::Pulled);

        assert_eq!(session.save(1024).unwrap(), "session.mp4");
        assert_eq!(session.phase, Phase::Saved);
    }

    #[test]
    fn session_rejects_out_of_order_steps() {
        let mut session = Session::new("serial", default_remote(), "local.mp4");
        assert!(session.stop().is_err());
        assert!(session.pull().is_err());
        assert!(session.save(1).is_err());

        session.start(None, None).unwrap();
        assert!(session.start(None, None).is_err());
        assert!(session.pull().is_err());

        session.stop().unwrap();
        assert!(session.save(1).is_err());
        assert!(session.stop().is_err());

        session.pull().unwrap();
        assert!(session.pull().is_err());
    }

    #[test]
    fn save_rejects_an_empty_file_and_can_retry() {
        let mut session = Session::new("serial", default_remote(), "local.mp4");
        session.start(None, None).unwrap();
        session.stop().unwrap();
        session.pull().unwrap();

        let error = session.save(0).unwrap_err();
        assert!(error.contains("empty"), "{error}");
        assert_eq!(session.phase, Phase::Pulled);
        assert_eq!(session.save(10).unwrap(), "local.mp4");
    }

    #[test]
    fn start_validates_bitrate_and_paths() {
        let mut no_remote = Session::new("serial", "", "local.mp4");
        assert!(no_remote.start(None, None).is_err());
        assert_eq!(no_remote.phase, Phase::Idle);

        let mut no_local = Session::new("serial", default_remote(), "");
        assert!(no_local.start(None, None).is_err());

        let mut bad_bitrate = Session::new("serial", default_remote(), "local.mp4");
        assert!(bad_bitrate.start(Some("fast"), None).is_err());
        assert_eq!(bad_bitrate.phase, Phase::Idle);
        assert!(!bad_bitrate.recording.started);
    }

    #[test]
    fn playable_bytes_requires_an_mp4_container() {
        assert!(playable_bytes(b"\x00\x00\x00\x18ftypmp42").is_ok());
        assert!(playable_bytes(b"").is_err());
        assert!(playable_bytes(b"not a video").is_err());
        // Truncated before the ftyp box.
        assert!(playable_bytes(b"\x00\x00\x00\x18").is_err());
    }

    #[test]
    fn save_bytes_rejects_bad_containers_and_can_retry() {
        let mut session = Session::new("serial", default_remote(), "local.mp4");
        session.start(None, None).unwrap();
        session.stop().unwrap();
        session.pull().unwrap();

        assert!(session.save_bytes(b"junk").is_err());
        assert_eq!(session.phase, Phase::Pulled);
        assert_eq!(
            session.save_bytes(b"\x00\x00\x00\x18ftypmp42").unwrap(),
            "local.mp4"
        );
        assert_eq!(session.phase, Phase::Saved);
    }

    #[test]
    fn run_session_executes_start_stop_pull_save() {
        let mut session = Session::new("emulator-5554", default_remote(), "session.mp4");
        let mut ran = Vec::new();
        let phase = run_session(&mut session, Some("4M"), Some(60), 1024, |args| {
            ran.push(args.join(" "));
            Ok(())
        })
        .unwrap();

        assert_eq!(phase, Phase::Saved);
        assert_eq!(ran.len(), 3);
        assert!(
            ran[0].starts_with("adb -s emulator-5554 shell screenrecord --bit-rate 4M"),
            "{}",
            ran[0]
        );
        assert_eq!(
            ran[1],
            "adb -s emulator-5554 shell pkill -SIGINT screenrecord"
        );
        assert!(
            ran[2].starts_with("adb -s emulator-5554 pull"),
            "{}",
            ran[2]
        );
    }

    #[test]
    fn run_session_restores_the_session_when_a_command_fails() {
        let mut session = Session::new("emulator-5554", default_remote(), "session.mp4");
        let error = run_session(&mut session, None, None, 1024, |args| {
            if args.iter().any(|arg| arg == "pull") {
                Err("device offline".to_string())
            } else {
                Ok(())
            }
        })
        .unwrap_err();

        assert_eq!(error, "device offline");
        assert_eq!(session.phase, Phase::Idle);
        assert!(!session.recording.started);

        // An unplayable pull also restores instead of leaving it pulled.
        let error = run_session(&mut session, None, None, 0, |_| Ok(())).unwrap_err();
        assert!(error.contains("empty"), "{error}");
        assert_eq!(session.phase, Phase::Idle);
    }

    #[test]
    fn playback_opens_the_saved_file() {
        let args = playback_args("session-demo.mp4");
        assert_eq!(args.last().map(String::as_str), Some("session-demo.mp4"));
        if cfg!(windows) {
            assert_eq!(
                &args[..3],
                &["cmd".to_string(), "/C".to_string(), "start".to_string()]
            );
        }
    }

    #[test]
    fn save_file_validates_the_pulled_file_on_disk() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0);
        let good = std::env::temp_dir().join(format!(
            "rustudio-session-{}-{unique}.mp4",
            std::process::id()
        ));
        let bad = std::env::temp_dir().join(format!(
            "rustudio-session-bad-{}-{unique}.mp4",
            std::process::id()
        ));
        std::fs::write(&good, b"\x00\x00\x00\x18ftypmp42").unwrap();
        std::fs::write(&bad, b"junk").unwrap();

        let mut session = Session::new("serial", default_remote(), &good.display().to_string());
        session.start(None, None).unwrap();
        session.stop().unwrap();
        session.pull().unwrap();
        assert_eq!(session.save_file().unwrap(), good.display().to_string());
        assert_eq!(session.phase, Phase::Saved);

        // A non-MP4 file is rejected and stays retryable.
        let mut session = Session::new("serial", default_remote(), &bad.display().to_string());
        session.start(None, None).unwrap();
        session.stop().unwrap();
        session.pull().unwrap();
        assert!(session.save_file().is_err());
        assert_eq!(session.phase, Phase::Pulled);

        let _ = std::fs::remove_file(&good);
        let _ = std::fs::remove_file(&bad);
    }
}
