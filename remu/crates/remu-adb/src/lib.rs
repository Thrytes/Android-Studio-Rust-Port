//! Local REMU process supervision and device-scoped Android platform-tools.
//! Output streams use inherited handles or files. No VM backend dependency.
#![warn(missing_docs)]
use std::{
    fs::OpenOptions,
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};

/// Default port for the local developer profile.
pub const DEFAULT_PORT: u16 = 15555;

/// Finds the first available loopback TCP port starting at `start` (stepping by 2
/// to follow Android emulator odd-port conventions).
pub fn pick_free_port(start: u16) -> Option<u16> {
    let mut port = if start.is_multiple_of(2) {
        start.saturating_add(1)
    } else {
        start
    };
    for _ in 0..128 {
        if std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return Some(port);
        }
        port = port.checked_add(2)?;
    }
    None
}

/// A single local ADB target. Never falls back to the first attached device.
#[derive(Debug, Clone)]
pub struct Adb {
    program: PathBuf,
    serial: String,
    cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
}

fn validate(value: &str) -> io::Result<()> {
    if value.is_empty()
        || value.len() > 255
        || !value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.".contains(&c))
        || value.starts_with("..")
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid Android identifier",
        ));
    }
    Ok(())
}
fn checked(status: ExitStatus) -> io::Result<()> {
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("adb failed ({status})")))
    }
}

// Only short status and activity-manager replies use this path.
fn reply(mut cmd: Command) -> io::Result<String> {
    let mut child = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()?;
    let mut bytes = Vec::new();
    if let Some(out) = child.stdout.take() {
        out.take(16385).read_to_end(&mut bytes)?;
    }
    checked(child.wait()?)?;
    if bytes.len() > 16384 {
        return Err(io::Error::other("oversized adb status reply"));
    }
    Ok(String::from_utf8_lossy(&bytes).trim().to_owned())
}

mod apk;
mod capture;
pub use apk::{check_apk_abis, inspect_apks};
pub use capture::BoundedCommand;

impl Adb {
    /// Select platform-tools from REMU_ADB or PATH.
    pub fn new(port: u16) -> Self {
        Self {
            program: std::env::var_os("REMU_ADB")
                .map(PathBuf::from)
                .unwrap_or_else(|| "adb".into()),
            serial: format!("127.0.0.1:{port}"),
            cancel: None,
        }
    }
    /// Cancel a running local install or developer command. Already committed guest actions remain effective.
    pub fn with_cancellation(
        mut self,
        flag: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> Self {
        self.cancel = Some(flag);
        self
    }
    /// Device identifier for other development tools.
    pub fn serial(&self) -> &str {
        &self.serial
    }
    /// Build a device-scoped command for streaming or custom platform-tools use.
    pub fn command(&self) -> Command {
        let mut cmd = Command::new(&self.program);
        cmd.args(["-s", self.serial()]);
        cmd
    }
    fn query(&self, args: &[&str]) -> io::Result<String> {
        let mut cmd = self.command();
        cmd.args(args);
        reply(cmd)
    }
    /// Attach and check online state, including Android authorization.
    pub fn connect(&self) -> io::Result<()> {
        let mut cmd = Command::new(&self.program);
        cmd.args(["connect", self.serial()]);
        let response = reply(cmd)?;
        if self.query(&["get-state"]).as_deref().ok() == Some("device") {
            Ok(())
        } else {
            Err(io::Error::other(format!(
                "{response}. Check guest readiness and approve the matching ADB key in Android."
            )))
        }
    }
    /// Forget only this loopback transport in the local ADB server.
    pub fn disconnect(&self) -> io::Result<()> {
        checked(
            Command::new(&self.program)
                .args(["disconnect", self.serial()])
                .status()?,
        )
    }
    /// Query Android framework readiness.
    pub fn ready(&self) -> io::Result<bool> {
        Ok(self.query(&["shell", "getprop", "sys.boot_completed"])? == "1")
    }
    /// Wait during startup with exponential backoff. No background polling.
    pub fn wait_ready(&self, timeout: Duration) -> io::Result<()> {
        self.wait_until(timeout, || Ok(()))
    }
    fn wait_until(
        &self,
        timeout: Duration,
        mut check: impl FnMut() -> io::Result<()>,
    ) -> io::Result<()> {
        let start = Instant::now();
        let mut delay = Duration::from_millis(250);
        loop {
            check()?;
            let online = self
                .command()
                .arg("get-state")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()?
                .success();
            if online && self.ready().unwrap_or(false) {
                return Ok(());
            }
            if start.elapsed() >= timeout {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "Android not ready. Check ADB authorization and the boot log.",
                ));
            }
            if !online {
                // Android may still be booting or awaiting the user's approval.
                // Reuse the server transport instead of disconnecting an outstanding prompt.
                let _ = Command::new(&self.program)
                    .args(["connect", self.serial()])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()?;
            }
            std::thread::sleep(delay.min(timeout.saturating_sub(start.elapsed())));
            delay = (delay * 2).min(Duration::from_secs(2));
        }
    }
    /// Stream the APK through platform-tools, preserving data on update.
    pub fn install(&self, path: &Path) -> io::Result<()> {
        let _ = self.install_with_output(path)?;
        Ok(())
    }
    /// Stream an APK and return platform-tools output or a classified error.
    pub fn install_with_output(&self, path: &Path) -> io::Result<String> {
        let apk = path.canonicalize()?;
        if !apk.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected an APK file",
            ));
        }
        check_apk_abis(std::slice::from_ref(&apk))?;
        let output = capture::capture(
            self.command()
                .args(["install", "--no-incremental", "-r"])
                .arg(apk),
            self.cancel.as_deref(),
            false,
        )?;
        let combined = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        if output.status.success() {
            Ok(combined.trim().to_owned())
        } else {
            let hint = classify_install_error(&combined);
            Err(io::Error::other(format!("{hint}: {}", combined.trim())))
        }
    }
    /// Install a set of split APKs via `adb install-multiple -r`.
    pub fn install_multiple(&self, paths: &[PathBuf]) -> io::Result<String> {
        if paths.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected at least one APK file for split install",
            ));
        }
        let mut canonical = Vec::with_capacity(paths.len());
        let mut cmd = self.command();
        cmd.args(["install-multiple", "--no-incremental", "-r"]);
        for path in paths {
            let apk = path.canonicalize()?;
            if !apk.is_file() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("expected an APK file: {}", path.display()),
                ));
            }
            canonical.push(apk);
        }
        check_apk_abis(&canonical)?;
        for apk in canonical {
            cmd.arg(apk);
        }
        let output = capture::capture(&mut cmd, self.cancel.as_deref(), false)?;
        let combined = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        if output.status.success() {
            Ok(combined.trim().to_owned())
        } else {
            let hint = classify_install_error(&combined);
            Err(io::Error::other(format!("{hint}: {}", combined.trim())))
        }
    }
    /// Clear application data and cache for `pkg` (`pm clear`).
    pub fn clear_data(&self, pkg: &str) -> io::Result<()> {
        validate(pkg)?;
        let out = self.query(&["shell", "pm", "clear", pkg])?;
        if out.contains("Success") {
            Ok(())
        } else {
            Err(io::Error::other(format!("pm clear failed: {out}")))
        }
    }
    /// Return user-installed package names as a vector.
    pub fn list_packages(&self) -> io::Result<Vec<String>> {
        let out = self.query(&["shell", "pm", "list", "packages", "-3"])?;
        Ok(out
            .lines()
            .filter_map(|line| line.trim().strip_prefix("package:"))
            .map(ToOwned::to_owned)
            .collect())
    }
    /// Push a local host file to the guest (defaults to `/sdcard/Download/`).
    pub fn push_file(&self, local: &Path, remote: &str) -> io::Result<String> {
        let src = local.canonicalize()?;
        if !src.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected a local file",
            ));
        }
        if remote.is_empty() || remote.starts_with('-') || remote.contains(['\0', '\r', '\n']) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid remote destination path",
            ));
        }
        let output = self
            .command()
            .arg("push")
            .arg(src)
            .arg(remote)
            .bounded_output()?;
        let combined = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        if output.status.success() {
            Ok(combined.trim().to_owned())
        } else {
            Err(io::Error::other(format!(
                "adb push failed: {}",
                combined.trim()
            )))
        }
    }
    /// Pull a remote guest file to a local host path.
    pub fn pull_file(&self, remote: &str, local: &Path) -> io::Result<String> {
        if remote.is_empty() || remote.starts_with('-') || remote.contains(['\0', '\r', '\n']) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid remote source path",
            ));
        }
        let output = self
            .command()
            .arg("pull")
            .arg(remote)
            .arg(local)
            .bounded_output()?;
        let combined = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        if output.status.success() {
            Ok(combined.trim().to_owned())
        } else {
            Err(io::Error::other(format!(
                "adb pull failed: {}",
                combined.trim()
            )))
        }
    }
    /// Explicitly inject ASCII text into the focused Android input field.
    /// Rejects control/non-ASCII characters instead of silently corrupting input.
    pub fn paste_text(&self, text: &str) -> io::Result<()> {
        if text.is_empty() {
            return Ok(());
        }
        if !text.is_ascii() || text.contains(['\0', '\r', '\n']) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "clipboard text paste currently supports single-line printable ASCII only",
            ));
        }
        let mut escaped = String::with_capacity(text.len() * 2);
        for ch in text.chars() {
            match ch {
                ' ' => escaped.push_str("%s"),
                '\'' => escaped.push_str("'\\''"),
                _ => escaped.push(ch),
            }
        }
        let cmd = format!("input text '{escaped}'");
        checked(self.command().args(["shell", &cmd]).status()?)
    }
    /// Query Android's reported battery status (`dumpsys battery`).
    pub fn battery_status(&self) -> io::Result<String> {
        self.query(&["shell", "dumpsys", "battery"])
    }
    /// Configure Android's simulated battery state via standard `dumpsys battery`
    /// commands. Validates bounds before invoking ADB.
    pub fn set_battery(&self, state: &BatteryState) -> io::Result<()> {
        state.validate()?;
        let ac = if state.ac_powered { "1" } else { "0" };
        let usb = if state.usb_powered { "1" } else { "0" };
        let status = state.charging_status.to_string();
        let level = state.level.to_string();
        let temp = state.temperature_tenths_c.to_string();
        for args in [
            ["shell", "dumpsys", "battery", "set", "ac", ac],
            ["shell", "dumpsys", "battery", "set", "usb", usb],
            ["shell", "dumpsys", "battery", "set", "status", &status],
            ["shell", "dumpsys", "battery", "set", "level", &level],
            ["shell", "dumpsys", "battery", "set", "temp", &temp],
        ] {
            checked(self.command().args(args).status()?)?;
        }
        Ok(())
    }
    /// Restore Android's battery service to the guest HAL's default values.
    pub fn reset_battery(&self) -> io::Result<()> {
        checked(
            self.command()
                .args(["shell", "dumpsys", "battery", "reset"])
                .status()?,
        )
    }
    /// Push a validated GPS fix through Android's standard mock-location test
    /// provider interface (`cmd location providers ...`). Requires no Play Services.
    ///
    /// Note: Android 17's `cmd location providers set-test-provider-location`
    /// shell interface only accepts `--location` and `--accuracy`; `altitude_m`,
    /// `speed_mps`, and `bearing_deg` are validated locally but not forwarded by
    /// the shell command.
    pub fn set_mock_location(&self, fix: &LocationFix) -> io::Result<()> {
        fix.validate()?;
        let _ = self
            .command()
            .args([
                "shell",
                "appops",
                "set",
                "com.android.shell",
                "android:mock_location",
                "allow",
            ])
            .bounded_output();
        let _ = self
            .command()
            .args(["shell", "cmd", "location", "set-location-enabled", "true"])
            .status();
        let _ = self
            .command()
            .args([
                "shell",
                "cmd",
                "location",
                "providers",
                "add-test-provider",
                "gps",
                "--supportsAltitude",
                "--supportsSpeed",
                "--supportsBearing",
                "--accuracy",
                "1",
            ])
            .bounded_output();
        checked(
            self.command()
                .args([
                    "shell",
                    "cmd",
                    "location",
                    "providers",
                    "set-test-provider-enabled",
                    "gps",
                    "true",
                ])
                .status()?,
        )?;
        let loc_arg = format!("{},{}", fix.latitude, fix.longitude);
        let acc = fix.accuracy_m.to_string();
        let cmd = format!(
            "cmd location providers set-test-provider-location gps --location {loc_arg} --accuracy {acc}"
        );
        checked(self.command().args(["shell", &cmd]).status()?)
    }
    /// Remove the GPS mock-location test provider cleanly and restore the
    /// shell package's `android:mock_location` AppOp to `default`.
    pub fn clear_mock_location(&self) -> io::Result<()> {
        let _ = self
            .command()
            .args([
                "shell",
                "cmd",
                "location",
                "providers",
                "remove-test-provider",
                "gps",
            ])
            .bounded_output()?;
        let _ = self
            .command()
            .args([
                "shell",
                "appops",
                "set",
                "com.android.shell",
                "android:mock_location",
                "default",
            ])
            .bounded_output()?;
        Ok(())
    }
    /// Launch a package/activity component, waiting for ActivityManager.
    pub fn launch(&self, component: &str) -> io::Result<String> {
        let (pkg, activity) = component.split_once('/').ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "expected package/.Activity")
        })?;
        validate(pkg)?;
        validate(activity)?;
        let text = self.query(&["shell", "am", "start", "-W", "-n", component])?;
        if !text.lines().any(|l| l.trim() == "Status: ok") {
            return Err(io::Error::other(text));
        }
        Ok(text)
    }
    /// Install or replace, then launch only on success.
    pub fn deploy(&self, apk: &Path, component: &str) -> io::Result<String> {
        let (package, activity) = component.split_once('/').ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "expected package/.Activity")
        })?;
        validate(package)?;
        validate(activity)?;
        self.install(apk)?;
        self.launch(component)
    }
    /// Execute a fixed developer operation. All shell arguments are validated before spawning.
    pub fn developer(&self, args: &[&str]) -> io::Result<String> {
        fn bad() -> io::Error {
            io::Error::new(io::ErrorKind::InvalidInput, "invalid developer arguments")
        }
        fn port(p: &str) -> io::Result<String> {
            let n = p.parse::<u16>().ok().filter(|n| *n != 0).ok_or_else(bad)?;
            Ok(format!("tcp:{n}"))
        }
        let mut cmd = self.command();
        match args {
            ["resolve" | "inspect" | "pid", pkg] => {
                validate(pkg)?;
                match args[0] {
                    "resolve" => cmd.args([
                        "shell",
                        "cmd",
                        "package",
                        "resolve-activity",
                        "--brief",
                        "-a",
                        "android.intent.action.MAIN",
                        "-c",
                        "android.intent.category.LAUNCHER",
                        pkg,
                    ]),
                    "inspect" => cmd.args(["shell", "dumpsys", "package", pkg]),
                    _ => cmd.args(["shell", "pidof", pkg]),
                };
            }
            ["instrument", runner] => {
                let (pkg, class) = runner.split_once('/').ok_or_else(bad)?;
                validate(pkg)?;
                validate(class)?;
                cmd.args(["shell", "am", "instrument", "-w", "-r", runner]);
            }
            ["jdwp"] => {
                cmd.arg("jdwp");
            }
            ["profile-tools"] => {
                cmd.args([
                    "shell",
                    "for t in perfetto dumpsys simpleperf; do which $t; done; true",
                ]);
            }
            ["forward" | "reverse", from, to] => {
                cmd.args([args[0], "--no-rebind", &port(from)?, &port(to)?]);
            }
            ["debug-forward", from, pid] => {
                let id = pid
                    .parse::<u32>()
                    .ok()
                    .filter(|id| *id != 0)
                    .ok_or_else(bad)?;
                cmd.args([
                    "forward",
                    "--no-rebind",
                    &port(from)?,
                    &format!("jdwp:{id}"),
                ]);
            }
            ["unforward" | "unreverse", from] => {
                let direction = &args[0][2..];
                let endpoint = port(from)?;
                if direction == "forward" {
                    let list = self.query(&["forward", "--list"])?;
                    if !list.lines().any(|l| {
                        l.split_whitespace()
                            .take(2)
                            .eq([self.serial(), endpoint.as_str()])
                    }) {
                        return Err(bad());
                    }
                }
                cmd.args([direction, "--remove", &endpoint]);
            }
            _ => return Err(bad()),
        }
        let snapshot = args[0] == "jdwp";
        let o = capture::capture(&mut cmd, self.cancel.as_deref(), snapshot)?;
        if snapshot && o.stderr.is_empty() {
            let mut ids = std::collections::BTreeSet::new();
            for line in String::from_utf8_lossy(&o.stdout).lines() {
                ids.insert(
                    line.trim()
                        .parse::<u32>()
                        .map_err(|_| io::Error::other("DEBUGGER_FAILED"))?,
                );
            }
            if ids.is_empty() && !o.status.success() {
                return Err(io::Error::other("TIMEOUT: no JDWP response"));
            }
            return Ok(ids
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join("\n"));
        }
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        if !o.status.success() {
            return Err(io::Error::other(text));
        }
        if args[0] == "instrument"
            && (!text.lines().any(|s| s.trim() == "INSTRUMENTATION_CODE: -1")
                || text.contains("FAILURES!!!")
                || text.contains("INSTRUMENTATION_FAILED")
                || text.contains("shortMsg="))
        {
            return Err(io::Error::other(format!("TEST_FAILED: {text}")));
        }

        Ok(text)
    }
    /// List user-installed applications on stdout.
    pub fn list(&self) -> io::Result<()> {
        checked(
            self.command()
                .args(["shell", "pm", "list", "packages", "-3"])
                .status()?,
        )
    }
    /// Force-stop a guest package.
    pub fn stop(&self, pkg: &str) -> io::Result<()> {
        validate(pkg)?;
        checked(
            self.command()
                .args(["shell", "am", "force-stop", pkg])
                .status()?,
        )
    }
    /// Remove the specified package and its data.
    pub fn uninstall(&self, pkg: &str) -> io::Result<()> {
        validate(pkg)?;
        checked(self.command().args(["uninstall", pkg]).status()?)
    }
    /// Build an application-tag log stream. The caller can pipe stdout or inherit it.
    pub fn logs(&self, tag: &str, follow: bool) -> io::Result<Command> {
        validate(tag)?;
        let mut c = self.command();
        c.arg("logcat");
        if !follow {
            c.arg("-d");
        }
        c.args(["-s", tag]);
        Ok(c)
    }
    /// Capture a binary PNG without shell redirection or overwriting a file.
    pub fn screenshot(&self, path: &Path) -> io::Result<()> {
        let file = OpenOptions::new().create_new(true).write(true).open(path)?;
        let result = (|| {
            checked(
                self.command()
                    .args(["exec-out", "screencap", "-p"])
                    .stdout(file)
                    .status()?,
            )?;
            let mut header = [0; 8];
            std::fs::File::open(path)?.read_exact(&mut header)?;
            if header != *b"\x89PNG\r\n\x1a\n" {
                return Err(io::Error::other("guest did not return a PNG"));
            }
            Ok(())
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(path);
        }
        result
    }
}

/// Translates common Android package-manager failure codes into readable guidance.
pub fn classify_install_error(output: &str) -> &'static str {
    if output.contains("INSTALL_FAILED_NO_MATCHING_ABIS") {
        "incompatible CPU architecture (guest requires x86_64 native libraries)"
    } else if output.contains("INSTALL_FAILED_OLDER_SDK") {
        "incompatible Android version (APK requires a newer API level)"
    } else if output.contains("INSTALL_FAILED_VERSION_DOWNGRADE") {
        "version downgrade rejected (uninstall existing app first)"
    } else if output.contains("INSTALL_FAILED_UPDATE_INCOMPATIBLE") {
        "signature mismatch (cannot update app signed with a different key)"
    } else if output.contains("INSTALL_PARSE_FAILED_NOT_APK")
        || output.contains("INSTALL_PARSE_FAILED_NO_CERTIFICATES")
    {
        "invalid or unsigned APK archive"
    } else if output.contains("INSTALL_FAILED_INSUFFICIENT_STORAGE") {
        "insufficient guest storage space"
    } else if output.contains("device offline") || output.contains("no devices/emulators") {
        "ADB device is not connected or not authorized"
    } else {
        "APK installation failed"
    }
}

/// Managed child process. Closing its dedicated stdin pipe requests cooperative shutdown.
pub struct Session {
    child: Child,
    /// Device-scoped platform-tools client.
    pub adb: Adb,
}
impl Session {
    /// Start REMU from a workspace with prepared images and stream serial output to log.
    pub fn start(exe: &Path, root: &Path, port: u16, window: bool, log: Stdio) -> io::Result<Self> {
        if port == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected a nonzero port",
            ));
        }
        // Refuse a known occupied endpoint before launching a managed session.
        drop(std::net::TcpListener::bind((
            std::net::Ipv4Addr::LOCALHOST,
            port,
        ))?);
        let mut command = Command::new(exe.canonicalize()?);
        command.current_dir(root).args([
            "start",
            "--control-stdin",
            "--adb-port",
            &port.to_string(),
        ]);
        if !window {
            command.arg("--headless");
        }
        let child = command.stdin(Stdio::piped()).stdout(log).spawn()?;
        Ok(Self {
            child,
            adb: Adb::new(port),
        })
    }
    /// Inspect process completion without blocking.
    pub fn status(&mut self) -> io::Result<Option<ExitStatus>> {
        self.child.try_wait()
    }
    /// Wait for this child to reach Android, returning early on a failed boot.
    pub fn wait_ready(&mut self, timeout: Duration) -> io::Result<()> {
        self.adb.wait_until(timeout, || {
            if let Some(status) = self.child.try_wait()? {
                return Err(io::Error::other(format!(
                    "REMU exited before readiness ({status})"
                )));
            }
            Ok(())
        })
    }
    /// Signal, wait for teardown and return the exit status.
    pub fn shutdown(mut self) -> io::Result<ExitStatus> {
        drop(self.child.stdin.take());
        self.child.wait()
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        let _ = self.child.wait();
    }
}

/// Configurable Android battery simulation state (applied via `dumpsys battery`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BatteryState {
    /// Charge percentage (`0..=100`).
    pub level: u8,
    /// Android `BatteryManager.BATTERY_STATUS_*` (`2`=charging, `3`=discharging, `4`=not charging, `5`=full).
    pub charging_status: u8,
    /// AC charger connected.
    pub ac_powered: bool,
    /// USB power connected.
    pub usb_powered: bool,
    /// Temperature in tenths of a degree Celsius (`250` = `25.0 °C`).
    pub temperature_tenths_c: i32,
}

impl Default for BatteryState {
    fn default() -> Self {
        Self {
            level: 85,
            charging_status: 2,
            ac_powered: true,
            usb_powered: true,
            temperature_tenths_c: 250,
        }
    }
}

impl BatteryState {
    /// Validates bounds before issuing guest commands.
    pub fn validate(&self) -> io::Result<()> {
        if self.level > 100 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "battery level must be in 0..=100",
            ));
        }
        if !(1..=5).contains(&self.charging_status) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "charging_status must be in 1..=5",
            ));
        }
        if !(-400..=850).contains(&self.temperature_tenths_c) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "temperature_tenths_c must be in -400..=850",
            ));
        }
        Ok(())
    }
}

/// Simulated GPS fix pushed through Android's standard mock-location provider.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LocationFix {
    /// Latitude in degrees (`-90.0..=90.0`).
    pub latitude: f64,
    /// Longitude in degrees (`-180.0..=180.0`).
    pub longitude: f64,
    /// Altitude in meters above sea level.
    pub altitude_m: f64,
    /// Horizontal accuracy radius in meters (`> 0`).
    pub accuracy_m: f64,
    /// Ground speed in meters per second (`>= 0`).
    pub speed_mps: f64,
    /// Bearing in degrees (`0.0..360.0`).
    pub bearing_deg: f64,
}

impl Default for LocationFix {
    fn default() -> Self {
        Self {
            latitude: 37.4219983,
            longitude: -122.084,
            altitude_m: 10.0,
            accuracy_m: 5.0,
            speed_mps: 0.0,
            bearing_deg: 0.0,
        }
    }
}

impl LocationFix {
    /// Validates coordinate and metric ranges.
    pub fn validate(&self) -> io::Result<()> {
        if !self.latitude.is_finite() || !(-90.0..=90.0).contains(&self.latitude) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "latitude must be in -90..=90",
            ));
        }
        if !self.longitude.is_finite() || !(-180.0..=180.0).contains(&self.longitude) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "longitude must be in -180..=180",
            ));
        }
        if !self.altitude_m.is_finite() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "altitude_m must be finite",
            ));
        }
        if !self.accuracy_m.is_finite() || self.accuracy_m <= 0.0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "accuracy_m must be positive and finite",
            ));
        }
        if !self.speed_mps.is_finite() || self.speed_mps < 0.0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "speed_mps must be non-negative and finite",
            ));
        }
        if !self.bearing_deg.is_finite() || !(0.0..360.0).contains(&self.bearing_deg) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "bearing_deg must be in 0..360",
            ));
        }
        Ok(())
    }
}

/// Parses a simple CSV route (`lat,lon[,alt[,accuracy[,speed[,bearing]]]]`).
pub fn parse_route_csv(csv: &str) -> io::Result<Vec<LocationFix>> {
    let mut fixes = Vec::new();
    for line in csv.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("lat") {
            continue;
        }
        let cols: Vec<&str> = line.split(',').map(str::trim).collect();
        if cols.len() < 2 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("expected lat,lon CSV row, got `{line}`"),
            ));
        }
        let parse = |idx: usize, default: f64| -> io::Result<f64> {
            match cols.get(idx) {
                Some(s) if !s.is_empty() => s.parse::<f64>().map_err(|_| {
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!("invalid float `{s}` in route CSV"),
                    )
                }),
                _ => Ok(default),
            }
        };
        let fix = LocationFix {
            latitude: parse(0, 0.0)?,
            longitude: parse(1, 0.0)?,
            altitude_m: parse(2, 10.0)?,
            accuracy_m: parse(3, 5.0)?,
            speed_mps: parse(4, 0.0)?,
            bearing_deg: parse(5, 0.0)?,
        };
        fix.validate()?;
        fixes.push(fix);
    }
    Ok(fixes)
}

/// Parses `<trkpt lat="..." lon="...">` waypoints (with optional `<ele>`) from GPX text.
pub fn parse_route_gpx(gpx: &str) -> io::Result<Vec<LocationFix>> {
    let mut fixes = Vec::new();
    let mut rest = gpx;
    while let Some(start) = rest.find("<trkpt") {
        let after = &rest[start..];
        let Some(tag_end) = after.find('>') else {
            break;
        };
        let tag = &after[..tag_end];
        let extract_attr = |name: &str| -> Option<f64> {
            let pat = format!("{name}=\"");
            let i = tag.find(&pat)? + pat.len();
            let end = tag[i..].find('"')?;
            tag[i..i + end].parse::<f64>().ok()
        };
        let (Some(lat), Some(lon)) = (extract_attr("lat"), extract_attr("lon")) else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "GPX <trkpt> missing valid lat/lon attributes",
            ));
        };
        let body_end = after.find("</trkpt>").unwrap_or(tag_end);
        let body = &after[tag_end..body_end];
        let alt = body
            .find("<ele>")
            .and_then(|i| {
                let s = &body[i + 5..];
                let e = s.find("</ele>")?;
                s[..e].trim().parse::<f64>().ok()
            })
            .unwrap_or(10.0);
        let fix = LocationFix {
            latitude: lat,
            longitude: lon,
            altitude_m: alt,
            ..LocationFix::default()
        };
        fix.validate()?;
        fixes.push(fix);
        rest = &after[tag_end + 1..];
    }
    Ok(fixes)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_local_target() {
        let a = Adb::new(15432);
        assert_eq!(a.serial(), "127.0.0.1:15432");
        assert_eq!(
            a.command().get_args().collect::<Vec<_>>(),
            ["-s", "127.0.0.1:15432"]
        );
    }
    #[test]
    fn reject_shell_metacharacters_before_spawning() {
        let a = Adb::new(DEFAULT_PORT);
        for bad in ["", "a;b", "$(id)", "-a", "x y", "x/y", "a|b", "a\nb"] {
            assert!(validate(bad).is_err());
        }
        assert!(a.launch("a/.Main;id").is_err());
        assert!(a.uninstall("--help").is_err());
        assert!(validate("dev.remu.probe").is_ok());
        assert!(validate(".MainActivity").is_ok());
    }
    #[test]
    fn log_stream_is_device_and_tag_scoped() {
        let c = Adb::new(DEFAULT_PORT).logs("RemuProbe", false).unwrap();
        assert_eq!(
            c.get_args().collect::<Vec<_>>(),
            ["-s", "127.0.0.1:15555", "logcat", "-d", "-s", "RemuProbe"]
        );
    }
    #[test]
    fn install_error_classifier_and_validation() {
        assert!(classify_install_error("INSTALL_FAILED_NO_MATCHING_ABIS").contains("architecture"));
        assert!(classify_install_error("INSTALL_FAILED_OLDER_SDK").contains("API level"));
        assert!(classify_install_error("INSTALL_FAILED_UPDATE_INCOMPATIBLE").contains("signature"));
        assert!(classify_install_error("INSTALL_PARSE_FAILED_NOT_APK").contains("invalid"));
        let a = Adb::new(DEFAULT_PORT);
        assert!(a.install_multiple(&[]).is_err());
        assert!(a.clear_data("bad;pkg").is_err());
        assert!(a.push_file(Path::new("x"), "").is_err());
    }
    #[test]
    fn battery_state_validates_bounds() {
        assert!(BatteryState::default().validate().is_ok());
        assert!(BatteryState {
            level: 101,
            ..BatteryState::default()
        }
        .validate()
        .is_err());
        assert!(BatteryState {
            charging_status: 9,
            ..BatteryState::default()
        }
        .validate()
        .is_err());
        assert!(BatteryState {
            temperature_tenths_c: 999,
            ..BatteryState::default()
        }
        .validate()
        .is_err());
    }
    #[test]
    fn location_fix_and_route_parsers_validate_inputs() {
        assert!(LocationFix::default().validate().is_ok());
        assert!(LocationFix {
            latitude: 95.0,
            ..LocationFix::default()
        }
        .validate()
        .is_err());
        let csv = "# sample\nlat,lon,alt\n37.42,-122.08,15.5\n37.43,-122.09\n";
        let pts = parse_route_csv(csv).unwrap();
        assert_eq!(pts.len(), 2);
        assert_eq!(pts[0].altitude_m, 15.5);
        assert_eq!(pts[1].altitude_m, 10.0);
        let gpx = r#"<gpx><trk><trkseg><trkpt lat="37.422" lon="-122.084"><ele>12.3</ele></trkpt><trkpt lat="37.423" lon="-122.085"/></trkseg></trk></gpx>"#;
        let gpts = parse_route_gpx(gpx).unwrap();
        assert_eq!(gpts.len(), 2);
        assert!((gpts[0].altitude_m - 12.3).abs() < 1e-6);
        assert!(parse_route_csv("bad").is_err());
        assert!(parse_route_gpx("<trkpt lat=\"x\" lon=\"1\"></trkpt>").is_err());
    }
    #[test]
    fn apk_abi_preflight_allows_java_and_x64_and_rejects_arm64_only() {
        let make_zip = |name: &str, entries: &[&str]| -> PathBuf {
            let p = std::env::temp_dir().join(format!("remu_abi_{}_{name}", std::process::id()));
            let mut cd = Vec::new();
            let mut data = Vec::new();
            for entry in entries {
                let offset = data.len() as u32;
                let nb = entry.as_bytes();
                data.extend_from_slice(&[0x50, 0x4b, 0x03, 0x04]);
                data.extend_from_slice(&[0u8; 22]);
                data.extend_from_slice(&(nb.len() as u16).to_le_bytes());
                data.extend_from_slice(&0u16.to_le_bytes());
                data.extend_from_slice(nb);

                cd.extend_from_slice(&[0x50, 0x4b, 0x01, 0x02]);
                cd.extend_from_slice(&[0u8; 24]);
                cd.extend_from_slice(&(nb.len() as u16).to_le_bytes());
                cd.extend_from_slice(&[0u8; 12]);
                cd.extend_from_slice(&offset.to_le_bytes());
                cd.extend_from_slice(nb);
            }
            let cd_off = data.len() as u32;
            let cd_size = cd.len() as u32;
            data.extend_from_slice(&cd);
            data.extend_from_slice(&[0x50, 0x4b, 0x05, 0x06]);
            data.extend_from_slice(&[0u8; 4]);
            for _ in 0..2 {
                data.extend_from_slice(&(entries.len() as u16).to_le_bytes());
            }
            data.extend_from_slice(&cd_size.to_le_bytes());
            data.extend_from_slice(&cd_off.to_le_bytes());
            data.extend_from_slice(&0u16.to_le_bytes());
            std::fs::write(&p, data).unwrap();
            p
        };
        let java_only = make_zip("java.apk", &["AndroidManifest.xml", "classes.dex"]);
        let x64_only = make_zip("x64.apk", &["classes.dex", "lib/x86_64/libfoo.so"]);
        let multi = make_zip(
            "multi.apk",
            &["lib/arm64-v8a/libfoo.so", "lib/x86_64/libfoo.so"],
        );
        let arm_only = make_zip("arm.apk", &["classes.dex", "lib/arm64-v8a/libfoo.so"]);
        let bad_zip = std::env::temp_dir().join(format!("remu_abi_{}_bad.apk", std::process::id()));
        std::fs::write(&bad_zip, b"not-a-zip").unwrap();

        assert!(check_apk_abis(std::slice::from_ref(&java_only)).is_ok());
        assert!(check_apk_abis(std::slice::from_ref(&x64_only)).is_ok());
        assert!(check_apk_abis(std::slice::from_ref(&multi)).is_ok());
        let err = check_apk_abis(std::slice::from_ref(&arm_only))
            .unwrap_err()
            .to_string();
        assert!(err.contains("INSTALL_FAILED_NO_MATCHING_ABIS") && err.contains("arm64-v8a"));
        // Split APK set combining base + x86_64 split is allowed.
        assert!(check_apk_abis(&[java_only.clone(), x64_only.clone()]).is_ok());
        // Invalid ZIP is distinct from a managed-only APK.
        assert!(check_apk_abis(std::slice::from_ref(&bad_zip)).is_err());

        let dup = make_zip("dup.apk", &["classes.dex", "classes.dex"]);
        let false_paths = make_zip(
            "notlib.apk",
            &[
                "assets/lib/arm64/libx.so",
                "lib/arm64/foo/bar.so",
                "lib/x86_64/notes.so",
            ],
        );
        assert_eq!(
            inspect_apks(std::slice::from_ref(&false_paths)).unwrap(),
            "NO_NATIVE_LIBRARIES"
        );
        assert!(check_apk_abis(&[x64_only.clone(), dup.clone()]).is_err());
        let bytes = std::fs::read(&x64_only).unwrap();
        let end = bytes.len() - 22;
        let cd = bytes.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
        for pos in [0, 30, cd, cd + 28, end + 12, end + 16, end + 20] {
            let mut data = bytes.clone();
            data[pos] ^= 1;
            std::fs::write(&bad_zip, &data).unwrap();
            assert!(
                inspect_apks(std::slice::from_ref(&bad_zip)).is_err(),
                "offset {pos}"
            );
        }
        let mut data = bytes.clone();
        data[end + 8..end + 12].fill(255);
        std::fs::write(&bad_zip, &data).unwrap();
        assert_eq!(
            inspect_apks(std::slice::from_ref(&bad_zip))
                .unwrap_err()
                .kind(),
            io::ErrorKind::Unsupported
        );
        let mut data = bytes;
        data[end + 20] = 4;
        data.extend_from_slice(b"PK\x05\x06");
        std::fs::write(&bad_zip, &data).unwrap();
        assert_eq!(
            inspect_apks(std::slice::from_ref(&bad_zip)).unwrap(),
            "COMPATIBLE"
        );
        for p in [
            java_only,
            x64_only,
            multi,
            arm_only,
            bad_zip,
            dup,
            false_paths,
        ] {
            let _ = std::fs::remove_file(p);
        }
    }

    #[test]
    fn developer_requests_validate_before_spawn() {
        let adb = Adb::new(12345);
        for bad in [
            &["resolve", "a;b"][..],
            &["instrument", "pkg/$(id)"],
            &["reverse", "0", "22"],
            &["debug-forward", "1234", "0"],
            &["unforward", "-1"],
        ] {
            assert_eq!(
                adb.developer(bad).unwrap_err().kind(),
                io::ErrorKind::InvalidInput
            )
        }
        let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        assert_eq!(
            adb.with_cancellation(flag)
                .developer(&["jdwp"])
                .unwrap_err()
                .to_string(),
            "CANCELLED"
        );
    }
}
