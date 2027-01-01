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

use crate::devices::{DeviceEngine, RemuEndpoint};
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

/// Discover active REMU ADB endpoints from the CLI JSON protocol.
///
/// It queries `remu devices list --json` and then the live instance metadata
/// (`remu instances list --json` and `remu instances status <id> --json`).
/// Stopped or stale instances are excluded, so a shut down emulator never
/// claims a loopback TCP device. A missing or unsupported command gives an
/// empty list, never an error or a guessed port.
pub fn discover_endpoints(exe: &Path) -> Vec<RemuEndpoint> {
    if !exe.is_file() {
        return Vec::new();
    }
    let mut endpoints: Vec<RemuEndpoint> = Vec::new();
    let mut ids: Vec<String> = Vec::new();
    if let Some(value) = run_json(exe, &["devices", "list", "--json"], 5) {
        let (found, mut listed_ids) = collect_device_entries(&value);
        endpoints.extend(found);
        ids.append(&mut listed_ids);
    }
    if let Some(value) = run_json(exe, &["instances", "list", "--json"], 5) {
        for item in items_of(&value) {
            if let Some(id) = id_of(item) {
                ids.push(id);
            }
        }
    }
    ids.sort();
    ids.dedup();
    for id in &ids {
        let args = ["instances", "status", id.as_str(), "--json"];
        let Some(value) = run_json(exe, &args, 5) else {
            continue;
        };
        apply_instance_status(&mut endpoints, id, &value);
    }
    dedupe_endpoints(endpoints)
}

fn collect_device_entries(value: &serde_json::Value) -> (Vec<RemuEndpoint>, Vec<String>) {
    let mut endpoints = Vec::new();
    let mut ids = Vec::new();
    for item in items_of(value) {
        let state = state_of(item);
        if !active_state(state.as_deref()) {
            continue;
        }
        let id = id_of(item).unwrap_or_default();
        if !id.is_empty() {
            ids.push(id.clone());
        }
        if let Some(serial) = serial_of(item) {
            let instance = if id.is_empty() { "remu" } else { id.as_str() };
            endpoints.push(RemuEndpoint::from_engine(
                instance,
                engine_of(item),
                Some(serial),
            ));
        }
        // A device entry without an ADB serial (for example a future REMU
        // Lite engine) is recorded by id only and never matches adb devices.
    }
    (endpoints, ids)
}

fn apply_instance_status(
    endpoints: &mut Vec<RemuEndpoint>,
    id: &str,
    value: &serde_json::Value,
) {
    let Some(object) = status_object(value) else {
        return;
    };
    let state = state_of(object);
    if !active_state(state.as_deref()) {
        // Shutdown or stale metadata: drop any earlier endpoint for this id.
        endpoints.retain(|endpoint| endpoint.instance != id);
        return;
    }
    if let Some(serial) = serial_of(object) {
        endpoints.retain(|endpoint| endpoint.instance != id);
        endpoints.push(RemuEndpoint::from_engine(
            id,
            engine_of(object),
            Some(serial),
        ));
    } else if has_port_field(object) {
        // Running without a bound ADB port (or port 0) has no endpoint yet.
        endpoints.retain(|endpoint| endpoint.instance != id);
    }
}

fn dedupe_endpoints(endpoints: Vec<RemuEndpoint>) -> Vec<RemuEndpoint> {
    let mut seen = std::collections::HashSet::new();
    let mut result = Vec::new();
    for endpoint in endpoints {
        let Some(serial) = endpoint.serial.as_ref() else {
            continue;
        };
        if seen.insert(serial.clone()) {
            result.push(endpoint);
        }
    }
    result
}

fn items_of(value: &serde_json::Value) -> Vec<&serde_json::Value> {
    match value {
        serde_json::Value::Array(items) => items.iter().collect(),
        serde_json::Value::Object(map) => {
            for key in ["devices", "instances", "items"] {
                if let Some(serde_json::Value::Array(items)) = map.get(key) {
                    return items.iter().collect();
                }
            }
            if let Some(data) = map.get("data") {
                return match data {
                    serde_json::Value::Array(items) => items.iter().collect(),
                    serde_json::Value::Object(_) => {
                        for key in ["devices", "instances", "items"] {
                            if let Some(serde_json::Value::Array(items)) = data.get(key) {
                                return items.iter().collect();
                            }
                        }
                        vec![data]
                    }
                    _ => Vec::new(),
                };
            }
            Vec::new()
        }
        _ => Vec::new(),
    }
}

fn status_object(value: &serde_json::Value) -> Option<&serde_json::Value> {
    let object = value.as_object()?;
    if let Some(data) = object.get("data") {
        if data.is_object() {
            return Some(data);
        }
    }
    Some(value)
}

fn id_of(value: &serde_json::Value) -> Option<String> {
    match value {
        serde_json::Value::String(id) if !id.trim().is_empty() => Some(id.clone()),
        serde_json::Value::Object(map) => ["id", "instance", "name"]
            .iter()
            .find_map(|key| map.get(*key).and_then(serde_json::Value::as_str))
            .filter(|id| !id.trim().is_empty())
            .map(str::to_string),
        _ => None,
    }
}

fn state_of(value: &serde_json::Value) -> Option<String> {
    value
        .as_object()?
        .get("state")
        .and_then(serde_json::Value::as_str)
        .map(str::to_string)
}

fn active_state(state: Option<&str>) -> bool {
    match state {
        None => true,
        Some(state) => matches!(
            state.trim().to_ascii_lowercase().as_str(),
            "running" | "active" | "online" | "ready"
        ),
    }
}

fn engine_of(value: &serde_json::Value) -> DeviceEngine {
    match value
        .as_object()
        .and_then(|object| object.get("engine"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("lite") => DeviceEngine::Lite,
        _ => DeviceEngine::Standard,
    }
}

fn has_port_field(value: &serde_json::Value) -> bool {
    value
        .as_object()
        .is_some_and(|object| object.contains_key("adb_port") || object.contains_key("port"))
}

fn serial_of(value: &serde_json::Value) -> Option<String> {
    let object = value.as_object()?;
    for key in ["adb_serial", "serial", "endpoint"] {
        if let Some(serial) = object.get(key).and_then(serde_json::Value::as_str) {
            let serial = serial.trim();
            if !serial.is_empty() {
                return Some(serial.to_string());
            }
        }
    }
    for key in ["adb_port", "port"] {
        let Some(port) = object.get(key) else {
            continue;
        };
        let port = port
            .as_u64()
            .or_else(|| port.as_str().and_then(|text| text.trim().parse::<u64>().ok()))
            .unwrap_or(0);
        if (1..=65535).contains(&port) {
            return Some(format!("127.0.0.1:{port}"));
        }
    }
    None
}

fn run_json(exe: &Path, args: &[&str], timeout_secs: u64) -> Option<serde_json::Value> {
    let mut command = Command::new(exe);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    crate::processext::hide_window(&mut command);
    let mut child = command.spawn().ok()?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(timeout_secs.max(1));
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                thread::sleep(std::time::Duration::from_millis(15));
            }
            Err(_) => return None,
        }
    }
    let output = child.wait_with_output().ok()?;
    if !output.status.success() {
        return None;
    }
    parse_json_stdout(&String::from_utf8_lossy(&output.stdout))
}

fn parse_json_stdout(text: &str) -> Option<serde_json::Value> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(value) = serde_json::from_str(trimmed) {
        return Some(value);
    }
    for line in trimmed.lines().rev() {
        let line = line.trim();
        if line.starts_with('{') || line.starts_with('[') {
            if let Ok(value) = serde_json::from_str(line) {
                return Some(value);
            }
        }
    }
    None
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
    fn devices_list_json_extracts_dynamic_ports_and_ignores_engines_without_adb() {
        let value: serde_json::Value = serde_json::from_str(
            r#"[
                {"id":"phone1","state":"running","provider":"remu","engine":"standard","adb_port":41001},
                {"id":"phone2","state":"running","provider":"remu","engine":"standard","adb_serial":"127.0.0.1:41002"},
                {"id":"stopped","state":"stopped","adb_port":41003},
                {"id":"lite1","state":"running","provider":"remu","engine":"lite"}
            ]"#,
        )
        .unwrap();
        let (endpoints, ids) = collect_device_entries(&value);
        assert_eq!(ids, vec!["phone1", "phone2", "lite1"]);
        assert_eq!(endpoints.len(), 2);
        assert_eq!(endpoints[0].serial.as_deref(), Some("127.0.0.1:41001"));
        assert_eq!(endpoints[0].engine, DeviceEngine::Standard);
        assert_eq!(endpoints[1].serial.as_deref(), Some("127.0.0.1:41002"));
    }

    #[test]
    fn live_instance_status_updates_ports_and_drops_shutdown_instances() {
        let mut endpoints = vec![RemuEndpoint::from_engine(
            "phone1",
            DeviceEngine::Standard,
            Some("127.0.0.1:41001".to_string()),
        )];
        // A live instance keeps its endpoint when status confirms running.
        let running: serde_json::Value = serde_json::from_str(
            r#"{"id":"phone1","state":"running","adb_port":41001}"#,
        )
        .unwrap();
        apply_instance_status(&mut endpoints, "phone1", &running);
        assert_eq!(endpoints.len(), 1);
        assert_eq!(endpoints[0].serial.as_deref(), Some("127.0.0.1:41001"));

        // Shutdown or stale metadata removes the endpoint.
        let stopped: serde_json::Value = serde_json::from_str(
            r#"{"id":"phone1","state":"stopped","adb_port":41001}"#,
        )
        .unwrap();
        apply_instance_status(&mut endpoints, "phone1", &stopped);
        assert!(endpoints.is_empty());

        // Running without a bound port has no ADB endpoint yet.
        let no_port: serde_json::Value =
            serde_json::from_str(r#"{"id":"phone1","state":"running","adb_port":0}"#)
                .unwrap();
        endpoints.push(RemuEndpoint::from_engine(
            "phone1",
            DeviceEngine::Standard,
            Some("127.0.0.1:41001".to_string()),
        ));
        apply_instance_status(&mut endpoints, "phone1", &no_port);
        assert!(endpoints.is_empty());
    }

    #[test]
    fn status_envelope_data_object_is_unwrapped() {
        let mut endpoints = Vec::new();
        let value: serde_json::Value = serde_json::from_str(
            r#"{"protocol":1,"ok":true,"data":{"id":"phone1","state":"running","adb_port":42000}}"#,
        )
        .unwrap();
        apply_instance_status(&mut endpoints, "phone1", &value);
        assert_eq!(endpoints.len(), 1);
        assert_eq!(endpoints[0].serial.as_deref(), Some("127.0.0.1:42000"));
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
