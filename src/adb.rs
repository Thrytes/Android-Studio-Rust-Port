//! Thin wrapper over the SDK's `adb.exe`.
//!
//! Every step is checked and returns early on failure, so a failed install never
//! reports a launch. `adb` is treated as an external process; there is no attempt
//! to speak the ADB protocol here.

use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc::Receiver;
use std::thread;

#[derive(Debug, Clone)]
pub struct Device {
    pub serial: String,
    pub state: String,
}

fn is_batch(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()).map(|e| e.to_lowercase()),
        Some(ext) if ext == "bat" || ext == "cmd"
    )
}

/// Run adb with `args`, capturing output.
fn run(adb: &Path, args: &[&str]) -> Result<Output, String> {
    let mut command = if is_batch(adb) {
        let mut c = Command::new("cmd.exe");
        let mut line = String::from("\"");
        line.push('"');
        line.push_str(&adb.to_string_lossy());
        line.push('"');
        for a in args {
            line.push(' ');
            line.push('"');
            line.push_str(a);
            line.push('"');
        }
        line.push('"');
        c.arg("/C");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            c.raw_arg(line);
        }
        #[cfg(not(windows))]
        {
            let _ = line;
            c.arg(&adb);
            c.args(args);
        }
        c
    } else {
        let mut c = Command::new(adb);
        c.args(args);
        c
    };

    crate::processext::hide_window(&mut command);
    command
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("could not run {}: {e}", adb.display()))
}

fn text(output: &Output) -> String {
    let mut s = String::from_utf8_lossy(&output.stdout).to_string();
    let err = String::from_utf8_lossy(&output.stderr);
    if !err.trim().is_empty() {
        if !s.is_empty() && !s.ends_with('\n') {
            s.push('\n');
        }
        s.push_str(&err);
    }
    s
}

/// Run one shell command on the selected device and return its output.
pub fn shell(adb: &Path, serial: &str, command: &str) -> Result<String, String> {
    let output = run(adb, &["-s", serial, "shell", command])?;
    if !output.status.success() {
        return Err(format!("adb shell failed: {}", text(&output).trim()));
    }
    Ok(text(&output))
}

/// Copy a device file to a local path.
pub fn pull(adb: &Path, serial: &str, remote: &str, local: &Path) -> Result<(), String> {
    let local = local.to_string_lossy().to_string();
    let output = run(adb, &["-s", serial, "pull", remote, &local])?;
    if !output.status.success() {
        return Err(format!("adb pull failed: {}", text(&output).trim()));
    }
    Ok(())
}

/// Database files under an app's private `databases/` directory, through
/// `run-as` (debuggable apps only).
pub fn list_app_databases(adb: &Path, serial: &str, package: &str) -> Result<Vec<String>, String> {
    if package.trim().is_empty()
        || package
            .chars()
            .any(|c| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '_')))
    {
        return Err(format!("invalid package name: {package}"));
    }
    let output = shell(adb, serial, &format!("run-as {package} ls databases"))?;
    let mut names: Vec<String> = output
        .lines()
        .map(str::trim)
        .filter(|line| {
            !line.is_empty()
                && !line.ends_with("-wal")
                && !line.ends_with("-shm")
                && !line.ends_with("-journal")
        })
        .map(str::to_string)
        .collect();
    names.sort();
    names.dedup();
    Ok(names)
}

/// Read one file from an app's private storage through `run-as` and return its
/// raw bytes. Binary output is read as bytes, never as text.
pub fn read_app_file(
    adb: &Path,
    serial: &str,
    package: &str,
    device_path: &str,
) -> Result<Vec<u8>, String> {
    if package.trim().is_empty()
        || package
            .chars()
            .any(|c| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '_')))
    {
        return Err(format!("invalid package name: {package}"));
    }
    let output = run(
        adb,
        &[
            "-s",
            serial,
            "exec-out",
            "run-as",
            package,
            "cat",
            device_path,
        ],
    )?;
    if !output.status.success() {
        return Err(format!("adb run-as failed: {}", text(&output).trim()));
    }
    if output.stdout.is_empty() {
        return Err(format!(
            "{device_path} is empty or unreadable - is {package} debuggable?"
        ));
    }
    Ok(output.stdout)
}

/// Pair with a device over Wi-Fi. The code goes to stdin, never argv, so it
/// cannot leak through a process listing or log.
pub fn pair(adb: &Path, host: &str, port: u16, code: &str) -> Result<String, String> {
    if is_batch(adb) {
        return Err("wireless pairing needs adb.exe, not a batch wrapper".to_string());
    }
    let address = format!("{host}:{port}");
    let mut command = Command::new(adb);
    command
        .args(["pair", &address])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    crate::processext::hide_window(&mut command);
    let mut child = command
        .spawn()
        .map_err(|e| format!("could not run {}: {e}", adb.display()))?;
    if let Some(stdin) = child.stdin.as_mut() {
        use std::io::Write;
        writeln!(stdin, "{code}").map_err(|e| format!("could not send pairing code: {e}"))?;
    }
    let output = child
        .wait_with_output()
        .map_err(|e| format!("adb pair failed: {e}"))?;
    Ok(text(&output))
}

/// Connect to a paired device over Wi-Fi.
pub fn connect(adb: &Path, address: &str) -> Result<String, String> {
    let output = run(adb, &["connect", address])?;
    Ok(text(&output))
}

/// Drop one wireless connection.
pub fn disconnect(adb: &Path, address: &str) -> Result<String, String> {
    let output = run(adb, &["disconnect", address])?;
    Ok(text(&output))
}

/// Raw `adb devices -l` text, for the richer device model.
pub fn devices_long(adb: &Path) -> Result<String, String> {
    let output = run(adb, &["devices", "-l"])?;
    if !output.status.success() {
        return Err(format!("adb devices failed: {}", text(&output).trim()));
    }
    Ok(text(&output))
}

/// One adb invocation's outcome for the server-reconnect check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdbReply {
    pub success: bool,
    pub output: String,
}

impl AdbReply {
    /// Convenience constructor for injected runners and tests.
    pub fn new(success: bool, output: &str) -> Self {
        Self {
            success,
            output: output.to_string(),
        }
    }
}

/// Make sure the adb server answers, restarting it once if needed.
///
/// Runs `adb devices`; when the server is dead or unreachable it runs
/// `adb kill-server`, then `adb start-server`, and retries `adb devices` once.
/// Returns `true` when a restart was required. Every process is spawned hidden
/// by [`run`]. Errors carry the adb output so the caller can show it.
pub fn ensure_adb_running(adb: &Path) -> Result<bool, String> {
    ensure_adb_running_with(|args| {
        let output = run(adb, args)?;
        Ok(AdbReply {
            success: output.status.success(),
            output: text(&output),
        })
    })
}

/// [`ensure_adb_running`] with an injected runner, so tests need no adb.
pub fn ensure_adb_running_with(
    mut run: impl FnMut(&[&str]) -> Result<AdbReply, String>,
) -> Result<bool, String> {
    let first = run(&["devices"])?;
    if !server_failed(&first) {
        return Ok(false);
    }

    let kill = run(&["kill-server"])?;
    if !kill.success {
        return Err(format!("adb kill-server failed: {}", kill.output.trim()));
    }
    let start = run(&["start-server"])?;
    if !start.success {
        return Err(format!("adb start-server failed: {}", start.output.trim()));
    }
    let retry = run(&["devices"])?;
    if server_failed(&retry) {
        return Err(format!(
            "adb is still unavailable after restart: {}",
            retry.output.trim()
        ));
    }
    Ok(true)
}

/// Whether a reply shows a dead or unreachable adb server.
fn server_failed(reply: &AdbReply) -> bool {
    if !reply.success {
        return true;
    }
    let lower = reply.output.to_ascii_lowercase();
    lower.contains("cannot connect to daemon")
        || lower.contains("failed to start daemon")
        || lower.contains("adb server didn't ack")
        || lower.contains("could not connect to adb")
}

/// The AVD name behind an emulator serial (`adb -s <serial> emu avd name`).
pub fn avd_name(adb: &Path, serial: &str) -> Result<String, String> {
    let output = run(adb, &["-s", serial, "emu", "avd", "name"])?;
    Ok(text(&output))
}

/// Ask an emulator to shut down (`adb -s <serial> emu kill`).
pub fn emu_kill(adb: &Path, serial: &str) -> Result<String, String> {
    let output = run(adb, &["-s", serial, "emu", "kill"])?;
    if !output.status.success() {
        return Err(format!("adb emu kill failed: {}", text(&output).trim()));
    }
    Ok(text(&output))
}

/// PID of one package on the device, when it is running.
pub fn pid_of(adb: &Path, serial: &str, package: &str) -> Result<Option<u32>, String> {
    let output = run(adb, &["-s", serial, "shell", "pidof", package])?;
    Ok(text(&output)
        .split_whitespace()
        .next()
        .and_then(|pid| pid.parse().ok()))
}

/// Forward a local TCP port to a device endpoint (e.g. `jdwp:<pid>`).
pub fn forward(adb: &Path, serial: &str, local: u16, remote: &str) -> Result<(), String> {
    let output = run(
        adb,
        &["-s", serial, "forward", &format!("tcp:{local}"), remote],
    )?;
    if !output.status.success() {
        return Err(format!("adb forward failed: {}", text(&output).trim()));
    }
    Ok(())
}

/// Drop a forward created by [`forward`].
pub fn forward_remove(adb: &Path, serial: &str, local: u16) -> Result<(), String> {
    let output = run(
        adb,
        &["-s", serial, "forward", "--remove", &format!("tcp:{local}")],
    )?;
    if !output.status.success() {
        return Err(format!(
            "adb forward --remove failed: {}",
            text(&output).trim()
        ));
    }
    Ok(())
}

/// Find `adb.exe`: explicit flag, then the SDK environment, then the usual SDK
/// locations, then `PATH`.
pub fn locate(explicit: Option<&Path>) -> Result<PathBuf, String> {
    if let Some(path) = explicit {
        if path.is_file() {
            return Ok(path.to_path_buf());
        }
        return Err(format!("--adb path does not exist: {}", path.display()));
    }

    let mut candidates: Vec<PathBuf> = Vec::new();
    for var in ["ANDROID_SDK_ROOT", "ANDROID_HOME"] {
        if let Ok(root) = std::env::var(var) {
            candidates.push(PathBuf::from(root).join("platform-tools").join("adb.exe"));
        }
    }
    for var in ["LOCALAPPDATA", "USERPROFILE"] {
        if let Ok(base) = std::env::var(var) {
            let base = PathBuf::from(base);
            let sdks = if var == "USERPROFILE" {
                vec![base
                    .join("AppData")
                    .join("Local")
                    .join("Android")
                    .join("Sdk")]
            } else {
                vec![base.join("Android").join("Sdk")]
            };
            for sdk in sdks {
                candidates.push(sdk.join("platform-tools").join("adb.exe"));
            }
        }
    }
    for candidate in candidates {
        if candidate.is_file() {
            return Ok(candidate);
        }
    }

    let mut where_command = Command::new("where");
    where_command.arg("adb.exe");
    crate::processext::hide_window(&mut where_command);
    if let Ok(output) = where_command.output() {
        if output.status.success() {
            let first = String::from_utf8_lossy(&output.stdout)
                .lines()
                .next()
                .unwrap_or("")
                .trim()
                .to_string();
            if !first.is_empty() {
                return Ok(PathBuf::from(first));
            }
        }
    }

    Err(
        "could not find adb.exe. Set ANDROID_HOME/ANDROID_SDK_ROOT or pass --adb <path>."
            .to_string(),
    )
}

pub fn list_devices(adb: &Path) -> Result<Vec<Device>, String> {
    let output = run(adb, &["devices", "-l"])?;
    if !output.status.success() {
        return Err(format!("`adb devices` failed: {}", text(&output).trim()));
    }
    let mut devices = Vec::new();
    for line in text(&output).lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('*') || line.starts_with("List of devices") {
            continue;
        }
        let mut fields = line.split_whitespace();
        let (Some(serial), Some(state)) = (fields.next(), fields.next()) else {
            continue;
        };
        devices.push(Device {
            serial: serial.to_string(),
            state: state.to_string(),
        });
    }
    Ok(devices)
}

/// Choose the device to deploy to. One authorized device is used automatically;
/// more than one requires an explicit serial.
pub fn select_device(devices: &[Device], requested: Option<&str>) -> Result<String, String> {
    let ready: Vec<&Device> = devices.iter().filter(|d| d.state == "device").collect();

    if let Some(serial) = requested {
        return match ready.iter().find(|d| d.serial == serial) {
            Some(_) => Ok(serial.to_string()),
            None => {
                let state = devices.iter().find(|d| d.serial == serial);
                Err(match state {
                    Some(d) => format!("device `{serial}` is not ready (state: {})", d.state),
                    None => format!("device `{serial}` is not connected"),
                })
            }
        };
    }

    match ready.len() {
        0 => {
            let others: Vec<String> = devices
                .iter()
                .map(|d| format!("{} ({})", d.serial, d.state))
                .collect();
            Err(if others.is_empty() {
                "no authorized device attached; connect a device or start an emulator".to_string()
            } else {
                format!(
                    "no authorized device attached; attached but not ready: {}",
                    others.join(", ")
                )
            })
        }
        1 => Ok(ready[0].serial.clone()),
        _ => {
            let list = ready
                .iter()
                .map(|d| d.serial.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            Err(format!(
                "{} devices are ready; choose one with --device <serial>: {list}",
                ready.len()
            ))
        }
    }
}

pub fn install(adb: &Path, serial: &str, apk: &Path) -> Result<(), String> {
    let apk = apk.to_string_lossy().to_string();
    let output = run(adb, &["-s", serial, "install", "-r", &apk])?;
    let body = text(&output);
    if !output.status.success() || !body.contains("Success") {
        return Err(format!("adb install failed on {serial}:\n{}", body.trim()));
    }
    Ok(())
}

/// Validate the output of `cmd package resolve-activity`.
///
/// Deliberately strict: the command must have succeeded, the component must come
/// from stdout (not a warning on stderr), and its package must be the one we just
/// installed. Otherwise a stale or misleading line could be launched.
pub fn parse_launcher(
    status_success: bool,
    stdout: &str,
    stderr: &str,
    package: &str,
) -> Result<String, String> {
    if !status_success {
        return Err(format!(
            "`cmd package resolve-activity` failed for {package}:\n{}",
            stderr.trim()
        ));
    }

    let component = stdout
        .lines()
        .map(str::trim)
        .rfind(|line| line.contains('/'))
        .unwrap_or("")
        .to_string();

    if component.is_empty() {
        return Err(format!(
            "no launcher activity reported for {package}; stdout was:\n{}",
            stdout.trim()
        ));
    }

    let (component_package, activity) = match component.split_once('/') {
        Some(parts) => parts,
        None => unreachable!("component line always contains a slash"),
    };
    if activity.trim().is_empty() {
        return Err(format!(
            "launcher component `{component}` has no activity name"
        ));
    }
    if component_package != package {
        return Err(format!(
            "resolved activity `{component}` does not belong to the installed package {package}"
        ));
    }

    Ok(component)
}

/// Ask the device which component the package exposes as its launcher.
pub fn resolve_launcher(adb: &Path, serial: &str, package: &str) -> Result<String, String> {
    let output = run(
        adb,
        &[
            "-s",
            serial,
            "shell",
            "cmd",
            "package",
            "resolve-activity",
            "--brief",
            "-c",
            "android.intent.category.LAUNCHER",
            package,
        ],
    )?;
    parse_launcher(
        output.status.success(),
        &String::from_utf8_lossy(&output.stdout),
        &String::from_utf8_lossy(&output.stderr),
        package,
    )
    .map_err(|e| format!("{e}\n(on {serial})"))
}

pub fn launch(adb: &Path, serial: &str, component: &str) -> Result<(), String> {
    let output = run(
        adb,
        &["-s", serial, "shell", "am", "start", "-n", component],
    )?;
    let body = text(&output);
    let lower = body.to_lowercase();
    if !output.status.success() || lower.contains("error:") || lower.contains("exception") {
        return Err(format!(
            "am start failed for {component} on {serial}:\n{}",
            body.trim()
        ));
    }
    Ok(())
}

// ------------------------------------------------------------------ logcat

/// Android log priority, ordered so a threshold comparison is meaningful.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum LogLevel {
    #[default]
    Verbose,
    Debug,
    Info,
    Warn,
    Error,
    Fatal,
}

impl LogLevel {
    pub const ALL: [LogLevel; 6] = [
        LogLevel::Verbose,
        LogLevel::Debug,
        LogLevel::Info,
        LogLevel::Warn,
        LogLevel::Error,
        LogLevel::Fatal,
    ];

    pub fn label(self) -> &'static str {
        match self {
            LogLevel::Verbose => "Verbose",
            LogLevel::Debug => "Debug",
            LogLevel::Info => "Info",
            LogLevel::Warn => "Warn",
            LogLevel::Error => "Error",
            LogLevel::Fatal => "Fatal",
        }
    }

    pub fn from_letter(letter: char) -> Option<Self> {
        match letter.to_ascii_uppercase() {
            'V' => Some(LogLevel::Verbose),
            'D' => Some(LogLevel::Debug),
            'I' => Some(LogLevel::Info),
            'W' => Some(LogLevel::Warn),
            'E' => Some(LogLevel::Error),
            'F' | 'A' => Some(LogLevel::Fatal),
            _ => None,
        }
    }

    /// Level of a `logcat -v threadtime` line, or of the brief `I/Tag( pid):`
    /// form. Lines that are not log entries (errors from adb, blank lines) give
    /// `None` and are always shown.
    pub fn of_line(line: &str) -> Option<Self> {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if tokens.len() >= 5 && tokens[0].contains('-') && tokens[1].contains(':') {
            let letter = tokens[4].chars().next()?;
            return Self::from_letter(letter);
        }
        let first = tokens.first()?;
        let mut chars = first.chars();
        let letter = chars.next()?;
        if chars.next() == Some('/') {
            return Self::from_letter(letter);
        }
        None
    }
}

/// A running `adb logcat` whose lines arrive on a channel, so the window never
/// blocks on the device.
pub struct LogcatStream {
    child: Child,
    rx: Receiver<String>,
}

impl LogcatStream {
    pub fn start(adb: &Path, serial: &str) -> Result<Self, String> {
        let mut command = Command::new(adb);
        command
            .args(["-s", serial, "logcat", "-v", "threadtime"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let mut child = command
            .spawn()
            .map_err(|e| format!("could not start adb logcat: {e}"))?;

        let (tx, rx) = std::sync::mpsc::channel::<String>();
        if let Some(stdout) = child.stdout.take() {
            let tx_out = tx.clone();
            thread::spawn(move || {
                for line in crate::lines::lossy_lines(BufReader::new(stdout)) {
                    match line {
                        Ok(line) => {
                            if tx_out.send(line).is_err() {
                                break;
                            }
                        }
                        Err(e) => {
                            let _ =
                                tx_out.send(format!("[logcat] {}", crate::lines::stream_error(&e)));
                            break;
                        }
                    }
                }
            });
        }
        if let Some(stderr) = child.stderr.take() {
            thread::spawn(move || {
                for line in crate::lines::lossy_lines(BufReader::new(stderr)) {
                    match line {
                        Ok(line) => {
                            if tx.send(line).is_err() {
                                break;
                            }
                        }
                        Err(e) => {
                            let _ = tx.send(format!("[logcat] {}", crate::lines::stream_error(&e)));
                            break;
                        }
                    }
                }
            });
        }

        Ok(Self { child, rx })
    }

    /// At most `limit` buffered lines, so one busy device cannot stall a frame.
    pub fn poll(&mut self, limit: usize) -> Vec<String> {
        let mut lines = Vec::new();
        while lines.len() < limit {
            match self.rx.try_recv() {
                Ok(line) => lines.push(line),
                Err(_) => break,
            }
        }
        lines
    }

    /// Like [`Self::poll`], but each line is parsed into a [`LogRow`] that
    /// carries its priority and source link. The same `limit` bounds the batch.
    pub fn poll_rows(&mut self, limit: usize) -> Vec<LogRow> {
        self.poll(limit).into_iter().map(LogRow::parse).collect()
    }

    pub fn exited(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(Some(_)))
    }

    pub fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for LogcatStream {
    fn drop(&mut self) {
        self.stop();
    }
}

// ------------------------------------------------------- logcat source links

/// A source position extracted from a logcat stack frame.
///
/// `at com.example.MainActivity.onCreate(MainActivity.kt:42)` becomes a link
/// to `MainActivity.kt` line 42, keeping the owning class and method so the row
/// can be shown and navigated. Frames without a real position (`Native Method`,
/// `Unknown Source`) give `None` instead of a bogus line 0.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceLink {
    /// Source file exactly as the frame prints it, e.g. `MainActivity.kt`.
    pub file: String,
    /// 1-based line number.
    pub line: usize,
    /// 1-based column, when the frame prints one (`File.kt:42:7`).
    pub column: Option<usize>,
    /// Dotted class name, e.g. `com.example.MainActivity`.
    pub class: String,
    /// Method name, including `<init>` for constructors.
    pub method: String,
}

impl SourceLink {
    /// Parse one `at class.method(File.kt:42[:7])` frame.
    pub fn from_frame(line: &str) -> Option<Self> {
        let frame = line.trim().strip_prefix("at ")?.trim_start();
        let open = frame.find('(')?;
        let close = frame[open..].find(')')? + open;
        let head = frame[..open].trim();
        let (class, method) = head.rsplit_once('.')?;
        if class.is_empty() || method.is_empty() {
            return None;
        }
        let (file, line, column) = parse_location(&frame[open + 1..close])?;
        Some(Self {
            file,
            line,
            column,
            class: class.to_string(),
            method: method.to_string(),
        })
    }

    /// The first source position in a log row, if any.
    ///
    /// The row prefix (`threadtime`, brief or none) is not stripped: the scan
    /// accepts any `at ` token and, failing that, a parenthesised
    /// `file.ext:line` location with a known source extension.
    pub fn of_row(line: &str) -> Option<Self> {
        let mut rest = line;
        while let Some(position) = rest.find("at ") {
            let boundary = rest[..position]
                .chars()
                .next_back()
                .is_none_or(char::is_whitespace);
            if boundary {
                if let Some(link) = Self::from_frame(&rest[position..]) {
                    return Some(link);
                }
            }
            rest = &rest[position + 3..];
        }
        let mut rest = line;
        while let Some(open) = rest.find('(') {
            let after = &rest[open + 1..];
            let Some(close) = after.find(')') else {
                break;
            };
            if let Some((file, line, column)) = parse_location(&after[..close]) {
                if looks_like_source_file(&file) {
                    return Some(Self {
                        file,
                        line,
                        column,
                        class: String::new(),
                        method: String::new(),
                    });
                }
            }
            rest = &after[close + 1..];
        }
        None
    }

    /// `File.kt:42` or `File.kt:42:7`, the text an editor jump needs.
    pub fn location(&self) -> String {
        match self.column {
            Some(column) => format!("{}:{}:{}", self.file, self.line, column),
            None => format!("{}:{}", self.file, self.line),
        }
    }
}

/// Split `File.kt:42[:7]` into its file, line and optional column.
fn parse_location(location: &str) -> Option<(String, usize, Option<usize>)> {
    let mut parts = location.split(':');
    let file = parts.next()?.trim();
    if file.is_empty() || file.chars().any(char::is_whitespace) {
        return None;
    }
    let line = parts.next()?;
    if line.is_empty() || !line.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let line: usize = line.parse().ok()?;
    if line == 0 {
        return None;
    }
    let column = match parts.next() {
        Some(column) => {
            if column.is_empty() || !column.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            Some(column.parse().ok()?)
        }
        None => None,
    };
    if parts.next().is_some() {
        return None;
    }
    Some((file.to_string(), line, column))
}

/// Source-file extensions accepted for a bare `(file:line)` location, so an
/// address such as `(192.168.1.5:5555)` is not mistaken for a source link.
fn looks_like_source_file(file: &str) -> bool {
    const EXTENSIONS: [&str; 17] = [
        "kt", "kts", "java", "xml", "c", "h", "cc", "cpp", "cxx", "hpp", "rs", "py", "js", "ts",
        "cs", "go", "smali",
    ];
    file.rsplit_once('.')
        .map(|(_, extension)| {
            EXTENSIONS
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
        })
        .unwrap_or(false)
}

/// One logcat row kept for display and navigation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogRow {
    /// The raw line, unchanged; the view renders exactly this text.
    pub line: String,
    /// Priority parsed from the row prefix, when the row is a log entry.
    pub level: Option<LogLevel>,
    /// First source position in the row, for click-to-open and next/previous.
    pub source: Option<SourceLink>,
}

impl LogRow {
    pub fn parse(line: impl Into<String>) -> Self {
        let line = line.into();
        Self {
            level: LogLevel::of_line(&line),
            source: SourceLink::of_row(&line),
            line,
        }
    }

    /// Whether the row can navigate somewhere.
    pub fn navigable(&self) -> bool {
        self.source.is_some()
    }
}

/// First navigable row at or after `from`, with its index.
pub fn next_source(rows: &[LogRow], from: usize) -> Option<(usize, SourceLink)> {
    rows.iter()
        .enumerate()
        .skip(from)
        .find_map(|(index, row)| row.source.clone().map(|source| (index, source)))
}

/// Last navigable row at or before `from`, with its index.
pub fn previous_source(rows: &[LogRow], from: usize) -> Option<(usize, SourceLink)> {
    rows.iter()
        .enumerate()
        .take(from.saturating_add(1))
        .rev()
        .find_map(|(index, row)| row.source.clone().map(|source| (index, source)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(serial: &str, state: &str) -> Device {
        Device {
            serial: serial.to_string(),
            state: state.to_string(),
        }
    }

    #[test]
    fn single_ready_device_is_used_automatically() {
        let devices = vec![device("ONLY1", "device")];
        assert_eq!(select_device(&devices, None).unwrap(), "ONLY1");
    }

    #[test]
    fn several_ready_devices_require_a_serial() {
        let devices = vec![device("A", "device"), device("B", "device")];
        let err = select_device(&devices, None).unwrap_err();
        assert!(err.contains("choose one with --device"), "{err}");
        assert_eq!(select_device(&devices, Some("B")).unwrap(), "B");
    }

    #[test]
    fn unauthorized_device_is_not_selected() {
        let devices = vec![device("A", "unauthorized")];
        let err = select_device(&devices, None).unwrap_err();
        assert!(err.contains("not ready"), "{err}");
        assert!(select_device(&devices, Some("A")).is_err());
    }

    #[test]
    fn empty_device_list_is_reported() {
        let err = select_device(&[], None).unwrap_err();
        assert!(err.contains("no authorized device"), "{err}");
    }

    #[test]
    fn failed_resolve_is_rejected_even_with_a_component_on_stderr() {
        let err = parse_launcher(
            false,
            "",
            "ERROR: com.example.other/.MainActivity not found",
            "dev.rstudio.fixture.free",
        )
        .unwrap_err();
        assert!(err.contains("failed"), "{err}");
    }

    #[test]
    fn component_of_another_package_is_rejected() {
        let err = parse_launcher(
            true,
            "priority=0 preferredOrder=0\ncom.example.other/.MainActivity\n",
            "",
            "dev.rstudio.fixture.free",
        )
        .unwrap_err();
        assert!(err.contains("does not belong"), "{err}");
    }

    #[test]
    fn matching_component_is_accepted() {
        let component = parse_launcher(
            true,
            "priority=0 preferredOrder=0\ndev.rstudio.fixture.free/.MainActivity\n",
            "",
            "dev.rstudio.fixture.free",
        )
        .unwrap();
        assert_eq!(component, "dev.rstudio.fixture.free/.MainActivity");
    }

    #[test]
    fn missing_component_is_rejected() {
        let err = parse_launcher(true, "No activity found\n", "", "dev.rstudio.fixture.free")
            .unwrap_err();
        assert!(err.contains("no launcher activity"), "{err}");
    }

    #[test]
    fn threadtime_log_levels_are_parsed() {
        assert_eq!(
            LogLevel::of_line("12-06 10:31:05.484  1234  1250 I ActivityManager: Start proc"),
            Some(LogLevel::Info)
        );
        assert_eq!(
            LogLevel::of_line("12-06 10:31:06.001  1234  1250 E AndroidRuntime: FATAL"),
            Some(LogLevel::Error)
        );
        assert_eq!(
            LogLevel::of_line("12-06 10:31:06.002   900   900 W WindowManager: slow"),
            Some(LogLevel::Warn)
        );
        assert_eq!(LogLevel::of_line("--------- beginning of main"), None);
        assert_eq!(LogLevel::of_line("adb: device offline"), None);
    }

    #[test]
    fn brief_log_levels_are_parsed() {
        assert_eq!(
            LogLevel::of_line("I/ActivityManager( 1234): Displayed"),
            Some(LogLevel::Info)
        );
        assert_eq!(LogLevel::of_line("plain text"), None);
        assert_eq!(LogLevel::of_line(""), None);
    }

    #[test]
    fn source_link_parses_a_frame() {
        let link =
            SourceLink::from_frame("    at com.example.MainActivity.onCreate(MainActivity.kt:42)")
                .expect("frame carries a source position");
        assert_eq!(link.file, "MainActivity.kt");
        assert_eq!(link.line, 42);
        assert_eq!(link.column, None);
        assert_eq!(link.class, "com.example.MainActivity");
        assert_eq!(link.method, "onCreate");
        assert_eq!(link.location(), "MainActivity.kt:42");
    }

    #[test]
    fn source_link_parses_a_column_and_a_constructor() {
        let link = SourceLink::from_frame("at a.b.Foo.<init>(File.kt:7:19)").expect("frame");
        assert_eq!(link.line, 7);
        assert_eq!(link.column, Some(19));
        assert_eq!(link.method, "<init>");
        assert_eq!(link.location(), "File.kt:7:19");
    }

    #[test]
    fn frames_without_a_position_are_not_links() {
        for line in [
            "at java.lang.reflect.Method.invoke(Native Method)",
            "at com.example.Foo.run(Unknown Source)",
            "at com.example.Foo.run(Foo.kt)",
            "at com.example.Foo.run(Foo.kt:0)",
            "at com.example.Foo.run(Foo.kt:x)",
            "plain text",
            "",
        ] {
            assert!(
                SourceLink::from_frame(line).is_none(),
                "should reject: {line:?}"
            );
        }
    }

    #[test]
    fn row_keeps_the_raw_line_and_parses_its_level() {
        let line = "12-06 10:31:06.001  1234  1250 E AndroidRuntime: boom";
        let row = LogRow::parse(line);
        assert_eq!(row.line, line);
        assert_eq!(row.level, Some(LogLevel::Error));
        assert!(!row.navigable());
    }

    #[test]
    fn row_finds_a_frame_inside_a_threadtime_message() {
        let row = LogRow::parse(
            "12-06 10:31:06.002  1234  1250 E AndroidRuntime: \tat com.example.MainActivity.onCreate(MainActivity.kt:42)",
        );
        let source = row.source.clone().expect("row carries a frame");
        assert_eq!(source.location(), "MainActivity.kt:42");
        assert!(row.navigable());
    }

    #[test]
    fn row_falls_back_to_an_inline_location() {
        let row = LogRow::parse(
            "12-06 10:31:06.002  1234  1250 E ActivityManager: crash (MainActivity.kt:42)",
        );
        assert_eq!(
            row.source.map(|source| source.location()),
            Some("MainActivity.kt:42".to_string())
        );
        // An address in parentheses is not a source file.
        let address =
            LogRow::parse("12-06 10:31:06.003  1234  1250 I adb: disconnected (192.168.1.5:5555)");
        assert_eq!(address.source, None);
    }

    fn rows(lines: &[&str]) -> Vec<LogRow> {
        lines.iter().map(|line| LogRow::parse(*line)).collect()
    }

    #[test]
    fn navigation_skips_rows_without_a_source() {
        let rows = rows(&[
            "12-06 10:31:05.000  1  1 I ActivityManager: start",
            "12-06 10:31:05.001  1  1 E AndroidRuntime: \tat com.example.One.a(One.kt:10)",
            "12-06 10:31:05.002  1  1 E AndroidRuntime: \tat com.example.Two.b(Two.kt:20)",
            "12-06 10:31:05.003  1  1 I ActivityManager: done",
        ]);
        assert_eq!(next_source(&rows, 0).map(|(index, _)| index), Some(1));
        assert_eq!(next_source(&rows, 1).map(|(index, _)| index), Some(1));
        assert_eq!(next_source(&rows, 2).map(|(index, _)| index), Some(2));
        assert_eq!(next_source(&rows, 3), None);
        assert_eq!(next_source(&rows, 99), None);
        assert_eq!(previous_source(&rows, 99).map(|(index, _)| index), Some(2));
        assert_eq!(previous_source(&rows, 2).map(|(index, _)| index), Some(2));
        assert_eq!(previous_source(&rows, 1).map(|(index, _)| index), Some(1));
        assert_eq!(previous_source(&rows, 0), None);
    }

    #[test]
    fn navigation_returns_the_link_to_open() {
        let rows =
            rows(&["12-06 10:31:05.001  1  1 E AndroidRuntime: \tat com.example.One.a(One.kt:10)"]);
        let (index, link) = next_source(&rows, 0).expect("navigable row");
        assert_eq!(index, 0);
        assert_eq!(link.location(), "One.kt:10");
    }

    #[test]
    fn ensure_adb_running_leaves_a_healthy_server_alone() {
        let mut calls: Vec<String> = Vec::new();
        let restarted = ensure_adb_running_with(|args| {
            calls.push(args.join(" "));
            Ok(AdbReply::new(
                true,
                "List of devices attached\nemulator-5554\tdevice",
            ))
        })
        .unwrap();
        assert!(!restarted);
        assert_eq!(calls, vec!["devices"]);
    }

    #[test]
    fn ensure_adb_running_restarts_a_dead_server_once() {
        let mut calls: Vec<String> = Vec::new();
        let mut replies = vec![
            AdbReply::new(false, "cannot connect to daemon at tcp:5037"),
            AdbReply::new(true, ""),
            AdbReply::new(true, "daemon started"),
            AdbReply::new(true, "List of devices attached"),
        ]
        .into_iter();
        let restarted = ensure_adb_running_with(|args| {
            calls.push(args.join(" "));
            Ok(replies.next().unwrap())
        })
        .unwrap();
        assert!(restarted);
        assert_eq!(
            calls,
            vec!["devices", "kill-server", "start-server", "devices"]
        );
    }

    #[test]
    fn ensure_adb_running_reports_a_failed_restart() {
        let mut replies = vec![
            AdbReply::new(false, "cannot connect to daemon"),
            AdbReply::new(true, ""),
            AdbReply::new(false, "could not start server"),
        ]
        .into_iter();
        let error = ensure_adb_running_with(|_| Ok(replies.next().unwrap())).unwrap_err();
        assert!(error.contains("start-server"), "{error}");
        assert!(error.contains("could not start server"), "{error}");
    }

    #[test]
    fn ensure_adb_running_reports_a_retry_that_still_fails() {
        let mut replies = vec![
            AdbReply::new(false, "cannot connect to daemon"),
            AdbReply::new(true, ""),
            AdbReply::new(true, ""),
            AdbReply::new(false, "cannot connect to daemon"),
        ]
        .into_iter();
        let error = ensure_adb_running_with(|_| Ok(replies.next().unwrap())).unwrap_err();
        assert!(error.contains("still unavailable"), "{error}");
    }

    #[test]
    fn ensure_adb_running_reports_a_failed_kill() {
        let mut replies = vec![
            AdbReply::new(false, "cannot connect to daemon"),
            AdbReply::new(false, "permission denied"),
        ]
        .into_iter();
        let error = ensure_adb_running_with(|_| Ok(replies.next().unwrap())).unwrap_err();
        assert!(error.contains("kill-server"), "{error}");
        assert!(error.contains("permission denied"), "{error}");
    }

    #[test]
    fn ensure_adb_running_propagates_the_runner_error() {
        let error = ensure_adb_running_with(|_| Err("adb.exe missing".to_string())).unwrap_err();
        assert!(error.contains("adb.exe missing"), "{error}");
    }

    #[test]
    fn ensure_adb_running_accepts_an_auto_started_daemon() {
        let restarted = ensure_adb_running_with(|_| {
            Ok(AdbReply::new(
                true,
                "daemon not running; starting now at tcp:5037\nList of devices attached",
            ))
        })
        .unwrap();
        assert!(!restarted);
    }
}
