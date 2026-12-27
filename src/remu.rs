//! Managed REMU emulator process.
//!
//! REMU is an independent Android emulator built on Windows Hypervisor
//! Platform. Rust Studio integrates with it as a subprocess only: it runs
//! `remu.exe start --control-stdin --adb-port <port>`, connects ADB to
//! `127.0.0.1:<port>`, and stops the guest by writing one byte to REMU's
//! stdin. The emulator syncs and shuts down cleanly when it reads that byte.
//!
//! This module stays free of GUI types so the lifecycle is testable headless.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;

use crate::emulator::{EmulatorEvent, EmulatorLaunch, EmulatorState};

/// Default ADB bridge port of `remu start`.
pub const DEFAULT_ADB_PORT: u16 = 15555;

/// Label used for the REMU launch in the shared emulator state machine.
pub const LAUNCH_LABEL: &str = "REMU emulator";

/// Number of stderr lines kept for failure messages.
const LOG_LINES: usize = 40;

/// Longest stderr line kept; REMU may print very long diagnostic lines.
const LOG_LINE_MAX: usize = 300;

/// How long a requested stop may take before the process is killed.
///
/// REMU runs `adb shell sync` with a 10 s deadline and then drains the guest,
/// so 2 s was too short and forced a kill during a normal shutdown.
pub const STOP_TIMEOUT_SECS: u64 = 20;

/// Default time allowed for the ADB bridge to come online and finish boot.
pub const STARTUP_TIMEOUT_SECS: u64 = 240;

/// Settings for one `remu.exe start` launch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemuConfig {
    /// Host loopback port for the ADB bridge.
    pub port: u16,
    /// Run without REMU's own Win32 window.
    pub headless: bool,
    /// REMU host runtime limit in seconds.
    pub timeout_secs: u64,
    /// Start without virtio-net networking.
    pub no_net: bool,
    /// Time allowed for ADB to come online and report boot complete.
    pub startup_timeout_secs: u64,
    /// Time a requested stop may take before the process is killed.
    pub stop_timeout_secs: u64,
}

impl Default for RemuConfig {
    fn default() -> Self {
        Self {
            port: DEFAULT_ADB_PORT,
            headless: false,
            timeout_secs: 86_400,
            no_net: false,
            startup_timeout_secs: STARTUP_TIMEOUT_SECS,
            stop_timeout_secs: STOP_TIMEOUT_SECS,
        }
    }
}

impl RemuConfig {
    /// ADB serial REMU registers on the host loopback bridge.
    pub fn serial(&self) -> String {
        format!("127.0.0.1:{}", self.port)
    }

    /// Arguments passed to `remu.exe`.
    pub fn args(&self) -> Vec<String> {
        let mut args = vec![
            "start".to_string(),
            "--control-stdin".to_string(),
            "--adb-port".to_string(),
            self.port.to_string(),
            "--timeout".to_string(),
            self.timeout_secs.to_string(),
        ];
        if self.headless {
            args.push("--headless".to_string());
        }
        if self.no_net {
            args.push("--no-net".to_string());
        }
        args
    }
}

/// Locate `remu.exe`: explicit path, `RUSTUDIO_REMU`, next to Rust Studio,
/// or a build inside the project's `remu/` folder.
pub fn locate(
    explicit: Option<&Path>,
    project: Option<&Path>,
    exe_dir: Option<&Path>,
) -> Option<PathBuf> {
    if let Some(path) = explicit.filter(|path| path.is_file()) {
        return Some(path.to_path_buf());
    }
    if let Some(value) = std::env::var_os("RUSTUDIO_REMU") {
        let path = PathBuf::from(value);
        if path.is_file() {
            return Some(path);
        }
    }
    let mut candidates = Vec::new();
    if let Some(dir) = exe_dir {
        candidates.push(dir.join("remu.exe"));
        candidates.push(dir.join("remu").join("remu.exe"));
        candidates.push(
            dir.join("remu")
                .join("target")
                .join("release")
                .join("remu.exe"),
        );
    }
    if let Some(project) = project {
        candidates.push(project.join("remu/target/release/remu.exe"));
        candidates.push(project.join("remu/target/debug/remu.exe"));
    }
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    candidates.push(manifest.join("remu/target/release/remu.exe"));
    candidates.push(manifest.join("remu/target/debug/remu.exe"));
    candidates.into_iter().find(|path| path.is_file())
}

/// Workspace folder REMU uses to find `guest/android/...` images.
///
/// For `<root>/target/release/remu.exe` (or `debug`) this returns `<root>`,
/// so the working directory keeps REMU images and userdata inside the
/// project folder instead of the user profile.
pub fn workspace_dir(exe: &Path) -> Option<PathBuf> {
    let profile = exe.parent()?;
    let name = profile.file_name()?.to_string_lossy().to_lowercase();
    if name != "release" && name != "debug" {
        return None;
    }
    let target = profile.parent()?;
    if !target
        .file_name()
        .map(|name| name.eq_ignore_ascii_case("target"))
        .unwrap_or(false)
    {
        return None;
    }
    target.parent().map(Path::to_path_buf)
}

/// Temp directory handed to the REMU child.
///
/// Keeps REMU's scratch files inside the project workspace (or beside the
/// executable when there is no workspace layout) instead of the user temp
/// folder on another drive.
pub fn child_temp_dir(exe: &Path, workspace: Option<&Path>) -> PathBuf {
    if let Some(workspace) = workspace {
        return workspace.join("tmp");
    }
    match exe.parent() {
        Some(dir) => dir.join("remu-tmp"),
        None => std::env::temp_dir(),
    }
}

/// True when nothing is listening on the loopback ADB port.
///
/// REMU binds `127.0.0.1:<port>` for ADB; a failed bind makes `remu start`
/// fail with an unrelated socket error, so check the port first.
pub fn port_available(port: u16) -> bool {
    std::net::TcpListener::bind(("127.0.0.1", port)).is_ok()
}

/// One running `remu.exe start` process.
pub struct RemuSession {
    pub launch: EmulatorLaunch,
    pub config: RemuConfig,
    child: Child,
    log: Arc<Mutex<VecDeque<String>>>,
    exe: PathBuf,
    workspace: Option<PathBuf>,
    started: std::time::Instant,
}

impl RemuSession {
    /// Start REMU with `--control-stdin` and keep its stdin open for stop.
    pub fn spawn(
        exe: &Path,
        workspace: Option<&Path>,
        config: RemuConfig,
        adb: Option<&Path>,
    ) -> Result<Self, String> {
        let mut command = Command::new(exe);
        command.args(config.args());
        if let Some(workspace) = workspace {
            command.current_dir(workspace);
        }
        if let Some(adb) = adb {
            command.env("REMU_ADB", adb);
        }
        let temp = child_temp_dir(exe, workspace);
        let _ = std::fs::create_dir_all(&temp);
        command.env("TEMP", &temp).env("TMP", &temp);
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        crate::processext::hide_window(&mut command);
        let mut child = command
            .spawn()
            .map_err(|error| format!("could not launch REMU ({}): {error}", exe.display()))?;
        let log = Arc::new(Mutex::new(VecDeque::new()));
        if let Some(stderr) = child.stderr.take() {
            let log = Arc::clone(&log);
            thread::spawn(move || {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    let line = truncate_line(&line);
                    if let Ok(mut guard) = log.lock() {
                        if guard.len() == LOG_LINES {
                            guard.pop_front();
                        }
                        guard.push_back(line);
                    }
                }
            });
        }
        let mut launch = EmulatorLaunch::new(LAUNCH_LABEL);
        launch.apply(EmulatorEvent::ProcessStarted);
        launch.serial = Some(config.serial());
        Ok(Self {
            launch,
            config,
            child,
            log,
            exe: exe.to_path_buf(),
            workspace: workspace.map(Path::to_path_buf),
            started: std::time::Instant::now(),
        })
    }

    /// True while the `remu.exe` process is still alive, independent of ADB.
    pub fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// Time since the process was spawned.
    pub fn elapsed(&self) -> std::time::Duration {
        self.started.elapsed()
    }

    /// Executable this session launched.
    pub fn executable(&self) -> &Path {
        &self.exe
    }

    /// Working directory passed to the process, when one was chosen.
    pub fn workspace(&self) -> Option<&Path> {
        self.workspace.as_deref()
    }

    /// Actionable failure text: executable, working directory, exit code and
    /// the last useful stderr lines (bounded by the session log).
    pub fn diagnostics(&self, exit_code: Option<i32>) -> String {
        let mut text = format!(
            "REMU emulator failed ({}){}",
            self.exe.display(),
            match exit_code {
                Some(code) => format!(" with exit code {code}"),
                None => String::new(),
            }
        );
        text.push_str(&format!(
            "\n  working directory: {}",
            self.workspace
                .as_deref()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| "(inherited)".to_string())
        ));
        text.push_str(&format!("\n  ADB bridge: {}", self.serial()));
        let log = self.log_tail();
        let useful: Vec<&str> = log
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect();
        if useful.is_empty() {
            text.push_str("\n  last output: (none)");
        } else {
            text.push_str("\n  last output:");
            for line in useful.iter().rev().take(4).rev() {
                text.push_str(&format!("\n    {line}"));
            }
        }
        text
    }

    /// ADB serial of this session (`127.0.0.1:<port>`).
    pub fn serial(&self) -> String {
        self.config.serial()
    }

    pub fn state(&self) -> EmulatorState {
        self.launch.state
    }

    /// Keep the last stderr lines so a failed start shows REMU's message.
    pub fn log_tail(&self) -> String {
        self.log
            .lock()
            .map(|guard| guard.iter().cloned().collect::<Vec<_>>().join("\n"))
            .unwrap_or_default()
    }

    /// Non-blocking exit check; returns the exit code once the child exited.
    pub fn try_wait(&mut self) -> Option<i32> {
        match self.child.try_wait() {
            Ok(Some(status)) => Some(status.code().unwrap_or(-1)),
            _ => None,
        }
    }

    /// Apply the observed exit code to the launch state.
    pub fn process_exited(&mut self, code: i32) {
        self.launch.apply(EmulatorEvent::ProcessExited(code));
    }

    /// Ask REMU to stop: one byte on stdin makes it sync and shut down.
    pub fn request_stop(&mut self) -> Result<(), String> {
        if self.launch.state == EmulatorState::Stopped {
            return Ok(());
        }
        self.launch.apply(EmulatorEvent::StopRequested);
        let stdin = self
            .child
            .stdin
            .as_mut()
            .ok_or("REMU control stdin is not available")?;
        stdin
            .write_all(b"q")
            .and_then(|_| stdin.flush())
            .map_err(|error| format!("could not ask REMU to stop: {error}"))
    }

    /// Feed the ADB bridge state into the launch state machine.
    ///
    /// The probe reports the real online state, so one online report advances
    /// Starting through WaitingForAdb to Booting. A lost bridge before or
    /// after boot moves to Disconnected; the process stays owned and Stop
    /// still works. A returned bridge goes back to Booting until the boot
    /// property is read again.
    pub fn observe_adb(&mut self, online: bool) {
        if !online {
            if matches!(
                self.launch.state,
                EmulatorState::Starting
                    | EmulatorState::WaitingForAdb
                    | EmulatorState::Booting
                    | EmulatorState::Ready
            ) {
                self.launch.apply(EmulatorEvent::AdbLost);
            }
            return;
        }
        let serial = self.config.serial();
        for _ in 0..3 {
            match self.launch.state {
                EmulatorState::Starting
                | EmulatorState::WaitingForAdb
                | EmulatorState::Disconnected => {
                    self.launch
                        .apply(EmulatorEvent::AdbAppeared(serial.clone()));
                }
                _ => break,
            }
            // One online report is enough to reach Booting; stop there so the
            // boot property (not ADB alone) decides Ready.
            if self.launch.state == EmulatorState::Booting {
                break;
            }
        }
    }

    /// Android reported `sys.boot_completed=1`.
    pub fn mark_booted(&mut self) {
        self.launch.apply(EmulatorEvent::BootCompleted);
    }

    /// Record a startup failure (for example a startup timeout) on the launch.
    pub fn fail(&mut self, message: String) {
        self.launch.apply(EmulatorEvent::Error(message));
    }
}

/// One-line bounded copy of a REMU diagnostic line.
fn truncate_line(line: &str) -> String {
    if line.chars().count() <= LOG_LINE_MAX {
        return line.to_string();
    }
    let mut short: String = line.chars().take(LOG_LINE_MAX).collect();
    short.push('…');
    short
}

impl Drop for RemuSession {
    fn drop(&mut self) {
        if !matches!(self.child.try_wait(), Ok(None)) {
            return;
        }
        let _ = self.request_stop();
        // A normal stop runs `adb shell sync` (10 s guest deadline) and drains
        // the guest. Give it time and kill only when the deadline passes.
        let deadline = std::time::Instant::now()
            + std::time::Duration::from_secs(self.config.stop_timeout_secs.max(1));
        while std::time::Instant::now() < deadline {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            thread::sleep(std::time::Duration::from_millis(25));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn has_pair(args: &[String], first: &str, second: &str) -> bool {
        args.windows(2)
            .any(|pair| pair[0] == first && pair[1] == second)
    }

    #[test]
    fn default_args_request_control_stdin_and_adb_port() {
        let args = RemuConfig::default().args();
        assert_eq!(args.first().map(String::as_str), Some("start"));
        assert!(args.iter().any(|arg| arg == "--control-stdin"));
        assert!(has_pair(&args, "--adb-port", "15555"));
        assert!(!args.iter().any(|arg| arg == "--headless"));
        assert!(!args.iter().any(|arg| arg == "--no-net"));
    }

    #[test]
    fn headless_and_no_net_are_opt_in_flags() {
        let config = RemuConfig {
            port: 15556,
            headless: true,
            timeout_secs: 600,
            no_net: true,
            ..RemuConfig::default()
        };
        let args = config.args();
        assert!(args.iter().any(|arg| arg == "--headless"));
        assert!(args.iter().any(|arg| arg == "--no-net"));
        assert!(has_pair(&args, "--adb-port", "15556"));
        assert!(has_pair(&args, "--timeout", "600"));
        assert_eq!(config.serial(), "127.0.0.1:15556");
    }

    #[test]
    fn workspace_dir_is_the_folder_above_target() {
        let exe = Path::new("D:/PROJECTS/studio/remu/target/release/remu.exe");
        assert_eq!(
            workspace_dir(exe),
            Some(PathBuf::from("D:/PROJECTS/studio/remu"))
        );
        let debug = Path::new("D:/PROJECTS/studio/remu/target/debug/remu.exe");
        assert_eq!(
            workspace_dir(debug),
            Some(PathBuf::from("D:/PROJECTS/studio/remu"))
        );
        // A portable copy beside Rust Studio has no workspace to derive.
        assert_eq!(
            workspace_dir(Path::new("D:/PROJECTS/studio/remu.exe")),
            None
        );
    }

    #[test]
    fn explicit_and_project_paths_are_found() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("tmp")
            .join(format!("rstudio-remu-locate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let project = root.join("proj");
        let exe = project.join("remu/target/release/remu.exe");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, b"stub").unwrap();
        assert_eq!(locate(None, Some(&project), None), Some(exe.clone()));
        assert_eq!(locate(Some(&exe), None, None), Some(exe.clone()));
        // A missing explicit path falls through to the project build.
        let missing = root.join("missing.exe");
        assert_eq!(locate(Some(&missing), Some(&project), None), Some(exe));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn adb_bridge_moves_the_launch_to_booting() {
        let config = RemuConfig::default();
        let mut launch = EmulatorLaunch::new(LAUNCH_LABEL);
        launch.apply(EmulatorEvent::ProcessStarted);
        launch.serial = Some(config.serial());
        // Same transitions RemuSession::observe_adb drives.
        launch.apply(EmulatorEvent::AdbAppeared(config.serial()));
        assert_eq!(launch.state, EmulatorState::WaitingForAdb);
        launch.apply(EmulatorEvent::AdbAppeared(config.serial()));
        assert_eq!(launch.state, EmulatorState::Booting);
        launch.apply(EmulatorEvent::BootCompleted);
        assert_eq!(launch.state, EmulatorState::Ready);
    }
}
