//! Stopping the running app (catalog RS-194).
//!
//! The Run action starts an app; Stop has to end it again. On a device the
//! reliable way is `adb shell am force-stop <package>`, which terminates every
//! process of the app and clears its process state. A gentler `am kill` ends
//! only the background processes, and a raw `kill <pid>` is the fallback when
//! the shell already runs as the app's own user.
//!
//! This module is the headless half of the Stop button:
//!
//! - it parses the two command outputs that describe what is running:
//!   `pidof <package>` (whitespace-separated pids) and `ps -A` (one process
//!   per line: `USER PID PPID ... NAME` on Android, `PID ... CMD` elsewhere);
//! - it decides whether a process name belongs to the launched package - a
//!   subprocess `com.app:remote` does, a different package that merely shares
//!   the prefix (`com.app2`, `com.app.helper`) does not;
//! - it tracks the run/stop lifecycle of one launched app and turns a Stop
//!   click into the exact adb command lines, for the primary user or for a
//!   work-profile user.
//!
//! Everything is `std` only and parses untrusted shell output, so malformed
//! lines are skipped instead of panicking.

/// The Android user id of the device owner.
pub const PRIMARY_USER: u32 = 0;

/// How a running app should be ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopMode {
    /// `am force-stop`: every process dies and the app state is cleared.
    ForceStop,
    /// `am kill`: only background processes die; a visible app survives.
    Kill,
    /// `kill <pid>...` for each known process, when the shell owns them.
    Signal,
}

impl StopMode {
    /// Every mode, in the order a menu would list them.
    pub const ALL: [StopMode; 3] = [StopMode::ForceStop, StopMode::Kill, StopMode::Signal];

    /// Short human label for the Stop menu.
    pub fn label(self) -> &'static str {
        match self {
            StopMode::ForceStop => "Force stop",
            StopMode::Kill => "Kill background processes",
            StopMode::Signal => "Kill processes",
        }
    }
}

/// One process on the device that belongs to the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppProcess {
    /// Process id.
    pub pid: u32,
    /// Owning user column (`u0_a123`, `root`, `?` when the ps layout has no
    /// user column).
    pub user: String,
    /// Process name: the package itself or `package:<subprocess>`.
    pub name: String,
}

impl AppProcess {
    /// True when this is the app's main process, not a subprocess.
    pub fn is_main(&self, package: &str) -> bool {
        self.name == package
    }
}

/// Parse `pidof` output.
///
/// `pidof` prints the matching pids separated by spaces (several pids when the
/// package runs a main process plus `:remote` services). Tokens that are not
/// plain positive decimal numbers - error text, a negative pid, a value wider
/// than `u32` - are skipped, and duplicates keep their first position.
pub fn parse_pidof(text: &str) -> Vec<u32> {
    let mut pids = Vec::new();
    for token in text.split_whitespace() {
        if !token.bytes().all(|byte| byte.is_ascii_digit()) {
            continue;
        }
        let Ok(pid) = token.parse::<u32>() else {
            continue;
        };
        if pid != 0 && !pids.contains(&pid) {
            pids.push(pid);
        }
    }
    pids
}

/// True when `name` is `package` or one of its subprocesses.
///
/// Android names a secondary process `package:tag`, so only a colon followed
/// by something makes the names related. `com.app2` and `com.app.helper` are
/// different packages and must not match `com.app`.
pub fn belongs_to(name: &str, package: &str) -> bool {
    if package.is_empty() {
        return false;
    }
    if name == package {
        return true;
    }
    match name.strip_prefix(package) {
        Some(suffix) => suffix.starts_with(':') && suffix.len() > 1,
        None => false,
    }
}

/// Parse one `ps` line into a process.
///
/// Accepts the Android layout (`USER PID ... NAME`, user first) and the
/// desktop layout (`PID ... CMD`, pid first). Header lines, lines without a
/// valid pid and lines whose last column is not a name are rejected.
pub fn parse_ps_line(line: &str) -> Option<AppProcess> {
    let fields: Vec<&str> = line.split_whitespace().collect();
    if fields.len() < 2 {
        return None;
    }
    let (user, pid) = match fields[0].parse::<u32>() {
        Ok(pid) => ("?".to_string(), pid),
        Err(_) => (fields[0].to_string(), fields[1].parse::<u32>().ok()?),
    };
    if pid == 0 {
        return None;
    }
    let name = *fields.last()?;
    if name == "NAME" || name == "CMD" || name.parse::<u32>().is_ok() {
        return None;
    }
    Some(AppProcess {
        pid,
        user,
        name: name.to_string(),
    })
}

/// The processes of an app at one moment.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProcessSnapshot {
    /// Matching processes, in the order the shell reported them.
    pub processes: Vec<AppProcess>,
}

impl ProcessSnapshot {
    /// Wrap an already parsed process list.
    pub fn new(processes: Vec<AppProcess>) -> Self {
        Self { processes }
    }

    /// Build a snapshot from `pidof` output; every pid is named `package`.
    pub fn from_pidof(package: &str, text: &str) -> Self {
        let processes = parse_pidof(text)
            .into_iter()
            .map(|pid| AppProcess {
                pid,
                user: "?".to_string(),
                name: package.to_string(),
            })
            .collect();
        Self { processes }
    }

    /// Build a snapshot from `ps -A` output, keeping only `package` and its
    /// subprocesses.
    pub fn from_ps(text: &str, package: &str) -> Self {
        let processes = text
            .lines()
            .filter_map(parse_ps_line)
            .filter(|process| belongs_to(&process.name, package))
            .collect();
        Self { processes }
    }

    /// True when no process matched.
    pub fn is_empty(&self) -> bool {
        self.processes.is_empty()
    }

    /// Number of matching processes.
    pub fn len(&self) -> usize {
        self.processes.len()
    }

    /// Sorted, deduplicated pids.
    pub fn pids(&self) -> Vec<u32> {
        let mut pids: Vec<u32> = self.processes.iter().map(|process| process.pid).collect();
        pids.sort_unstable();
        pids.dedup();
        pids
    }

    /// Pid of the main process, when it was reported.
    pub fn main_pid(&self, package: &str) -> Option<u32> {
        self.processes
            .iter()
            .find(|process| process.is_main(package))
            .map(|process| process.pid)
    }
}

/// Lifecycle of the app started by the Run action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunState {
    /// Nothing has been launched yet.
    NotRunning,
    /// The app was launched and has not been stopped.
    Running,
    /// A stop was requested and its result is outstanding.
    Stopping,
    /// The app and all its processes are gone.
    Stopped,
}

impl RunState {
    /// Short label for the Run/Stop toolbar.
    pub fn label(self) -> &'static str {
        match self {
            RunState::NotRunning => "not running",
            RunState::Running => "running",
            RunState::Stopping => "stopping",
            RunState::Stopped => "stopped",
        }
    }

    /// True while a process may still exist.
    pub fn is_active(self) -> bool {
        matches!(self, RunState::Running | RunState::Stopping)
    }
}

/// What a Stop click should execute.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StopPlan {
    /// adb command lines, in execution order.
    pub commands: Vec<String>,
    /// True when the app was already gone and nothing needs to run.
    pub already_stopped: bool,
    /// Why no command was produced, when that is not simply "already gone".
    pub warning: Option<String>,
}

impl StopPlan {
    /// True when there is nothing to execute.
    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }

    /// The commands as one copy-pasteable block, one per line.
    pub fn render(&self) -> String {
        self.commands.join("\n")
    }
}

/// One launched app on one device, as the Stop button sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppSession {
    device: String,
    package: String,
    user: u32,
    state: RunState,
    processes: Vec<AppProcess>,
}

impl AppSession {
    /// A session for `package` on `device` (`emulator-5554`, `R58M12345`).
    pub fn new(device: &str, package: &str) -> Self {
        Self {
            device: device.to_string(),
            package: package.to_string(),
            user: PRIMARY_USER,
            state: RunState::NotRunning,
            processes: Vec::new(),
        }
    }

    /// Target a secondary Android user (a work profile) instead of the owner.
    pub fn with_user(mut self, user: u32) -> Self {
        self.user = user;
        self
    }

    /// Device serial the app runs on.
    pub fn device(&self) -> &str {
        &self.device
    }

    /// Package being managed.
    pub fn package(&self) -> &str {
        &self.package
    }

    /// Android user the app runs as.
    pub fn user(&self) -> u32 {
        self.user
    }

    /// Current lifecycle state.
    pub fn state(&self) -> RunState {
        self.state
    }

    /// Last known processes.
    pub fn processes(&self) -> &[AppProcess] {
        &self.processes
    }

    /// True while the app may still have processes.
    pub fn is_running(&self) -> bool {
        self.state.is_active()
    }

    /// The launcher reported the app started; remember its first processes.
    pub fn on_launched(&mut self, snapshot: ProcessSnapshot) {
        self.processes = snapshot.processes;
        self.state = RunState::Running;
    }

    /// Re-read the process list. A running app whose processes disappeared is
    /// treated as stopped.
    pub fn refresh(&mut self, snapshot: ProcessSnapshot) {
        self.processes = snapshot.processes;
        if self.state.is_active() && self.processes.is_empty() {
            self.state = RunState::Stopped;
        }
    }

    /// True while a Stop click makes sense.
    pub fn can_stop(&self) -> bool {
        self.state == RunState::Running
    }

    /// The commands a Stop click would run, without changing the state.
    pub fn stop_plan(&self, mode: StopMode) -> StopPlan {
        if self.device.trim().is_empty() || self.package.trim().is_empty() {
            return StopPlan {
                commands: Vec::new(),
                already_stopped: false,
                warning: Some("no app has been launched".to_string()),
            };
        }
        if self.state == RunState::Stopped
            || (self.state == RunState::NotRunning && self.processes.is_empty())
        {
            return StopPlan {
                commands: Vec::new(),
                already_stopped: true,
                warning: None,
            };
        }
        if mode == StopMode::Signal {
            let pids = self.pid_list();
            if pids.is_empty() {
                return StopPlan {
                    commands: Vec::new(),
                    already_stopped: false,
                    warning: Some(
                        "no process ids are known; refresh the process list first".to_string(),
                    ),
                };
            }
            let joined = pids
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(" ");
            return StopPlan {
                commands: vec![format!("adb -s {} shell kill {joined}", self.device)],
                already_stopped: false,
                warning: None,
            };
        }
        let action = if mode == StopMode::Kill {
            "kill"
        } else {
            "force-stop"
        };
        StopPlan {
            commands: vec![am_stop_command(
                &self.device,
                &self.package,
                self.user,
                action,
            )],
            already_stopped: false,
            warning: None,
        }
    }

    /// Ask to stop the app: produce the plan and move to `Stopping` when there
    /// is something to execute.
    pub fn request_stop(&mut self, mode: StopMode) -> StopPlan {
        let plan = self.stop_plan(mode);
        if !plan.commands.is_empty() {
            self.state = RunState::Stopping;
        } else if plan.already_stopped {
            self.state = RunState::Stopped;
        }
        plan
    }

    /// Record how the executed stop ended.
    pub fn on_stop_finished(&mut self, success: bool) {
        if success {
            self.state = RunState::Stopped;
            self.processes.clear();
        } else if self.state == RunState::Stopping {
            self.state = RunState::Running;
        }
    }

    /// Sorted, deduplicated pids of the last snapshot.
    fn pid_list(&self) -> Vec<u32> {
        let mut pids: Vec<u32> = self.processes.iter().map(|process| process.pid).collect();
        pids.sort_unstable();
        pids.dedup();
        pids
    }
}

/// One `am` stop command, with `--user` only when it is not the owner.
fn am_stop_command(device: &str, package: &str, user: u32, action: &str) -> String {
    if user == PRIMARY_USER {
        format!("adb -s {device} shell am {action} {package}")
    } else {
        format!("adb -s {device} shell am {action} --user {user} {package}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PS_ANDROID: &str = "\
USER           PID  PPID     VSZ    RSS WCHAN            ADDR S NAME
root             1     0   12345   6789 0                   0 S init
u0_a123       1234   567   123456  12345 0                   0 S com.example.app
u0_a123       1250   567   123456  12345 0                   0 S com.example.app:remote
u0_a124       2222   567   123456  12345 0                   0 S com.example.app2
u0_a125       3333   567   123456  12345 0                   0 S com.example.app.helper
u10_a123      4444   567   123456  12345 0                   0 S com.example.app
";

    const PS_DESKTOP: &str = "\
  PID TTY          TIME CMD
 1234 ?        00:00:01 com.example.app
 4321 ?        00:00:00 bash
";

    fn launched() -> AppSession {
        let mut session = AppSession::new("emulator-5554", "com.example.app");
        session.on_launched(ProcessSnapshot::from_ps(PS_ANDROID, "com.example.app"));
        session
    }

    #[test]
    fn pidof_parses_a_single_pid() {
        assert_eq!(parse_pidof("1234\n"), vec![1234]);
    }

    #[test]
    fn pidof_keeps_order_and_removes_duplicates() {
        assert_eq!(parse_pidof("1250 1234 1250\n"), vec![1250, 1234]);
    }

    #[test]
    fn pidof_skips_garbage_negative_zero_and_overflow() {
        assert_eq!(
            parse_pidof("not-a-pid -5 0 99999999999 +7 42"),
            vec![42],
            "only plain positive u32 numbers survive"
        );
    }

    #[test]
    fn pidof_of_nothing_is_empty() {
        assert!(parse_pidof("").is_empty());
        assert!(parse_pidof("   \r\n\t ").is_empty());
    }

    #[test]
    fn package_matches_itself_and_colon_subprocesses() {
        assert!(belongs_to("com.app", "com.app"));
        assert!(belongs_to("com.app:remote", "com.app"));
        assert!(belongs_to("com.app:sync:worker", "com.app"));
    }

    #[test]
    fn package_does_not_match_prefix_or_dotted_neighbours() {
        assert!(!belongs_to("com.app2", "com.app"));
        assert!(!belongs_to("com.app.helper", "com.app"));
        assert!(!belongs_to("com.app:", "com.app"));
        assert!(!belongs_to("xcom.app", "com.app"));
        assert!(!belongs_to("com.app", ""));
    }

    #[test]
    fn ps_line_reads_the_android_layout() {
        let process = parse_ps_line(
            "u0_a123       1234   567   123456  12345 0                   0 S com.example.app:remote",
        )
        .expect("a process");
        assert_eq!(process.pid, 1234);
        assert_eq!(process.user, "u0_a123");
        assert_eq!(process.name, "com.example.app:remote");
    }

    #[test]
    fn ps_line_reads_the_desktop_layout() {
        let process = parse_ps_line(" 1234 ?        00:00:01 com.example.app").expect("a process");
        assert_eq!(process.pid, 1234);
        assert_eq!(process.user, "?");
        assert_eq!(process.name, "com.example.app");
    }

    #[test]
    fn ps_line_rejects_headers_and_malformed_rows() {
        assert!(parse_ps_line("USER PID PPID VSZ RSS WCHAN ADDR S NAME").is_none());
        assert!(parse_ps_line("  PID TTY          TIME CMD").is_none());
        assert!(parse_ps_line("").is_none());
        assert!(parse_ps_line("com.example.app").is_none());
        assert!(parse_ps_line("u0_a1 99999999999 0 S com.big").is_none());
        assert!(parse_ps_line("u0_a1 -7 0 S com.negative").is_none());
        assert!(parse_ps_line("u0_a1 1234 567 89 S 1234").is_none());
    }

    #[test]
    fn ps_snapshot_keeps_only_the_package_family() {
        let snapshot = ProcessSnapshot::from_ps(PS_ANDROID, "com.example.app");
        assert_eq!(snapshot.len(), 3);
        assert_eq!(snapshot.pids(), vec![1234, 1250, 4444]);
        assert!(snapshot.processes.iter().all(|process| {
            process.name == "com.example.app" || process.name == "com.example.app:remote"
        }));
    }

    #[test]
    fn ps_snapshot_keeps_work_profile_processes() {
        let snapshot = ProcessSnapshot::from_ps(PS_ANDROID, "com.example.app");
        assert!(
            snapshot.processes.iter().any(|process| process.user == "u10_a123"),
            "a second Android user runs the same package"
        );
    }

    #[test]
    fn ps_snapshot_from_desktop_output() {
        let snapshot = ProcessSnapshot::from_ps(PS_DESKTOP, "com.example.app");
        assert_eq!(snapshot.pids(), vec![1234]);
    }

    #[test]
    fn ps_snapshot_survives_garbage() {
        let garbage = "\u{0}\u{fffd} totally not ps\r\n\u{1F600} 12 \r\nUSER PID\r\n";
        let snapshot = ProcessSnapshot::from_ps(garbage, "com.example.app");
        assert!(snapshot.is_empty());
    }

    #[test]
    fn pidof_snapshot_names_every_pid_with_the_package() {
        let snapshot = ProcessSnapshot::from_pidof("com.example.app", "1234 1250");
        assert_eq!(snapshot.len(), 2);
        assert_eq!(snapshot.main_pid("com.example.app"), Some(1234));
        assert_eq!(snapshot.pids(), vec![1234, 1250]);
    }

    #[test]
    fn main_pid_is_the_process_without_a_colon() {
        let snapshot = ProcessSnapshot::from_ps(PS_ANDROID, "com.example.app");
        assert_eq!(snapshot.main_pid("com.example.app"), Some(1234));
    }

    #[test]
    fn force_stop_targets_the_owner_without_a_user_flag() {
        let plan = launched().stop_plan(StopMode::ForceStop);
        assert_eq!(
            plan.commands,
            vec!["adb -s emulator-5554 shell am force-stop com.example.app".to_string()]
        );
        assert!(!plan.already_stopped);
        assert!(plan.warning.is_none());
    }

    #[test]
    fn force_stop_adds_the_user_flag_for_a_work_profile() {
        let session = launched().with_user(10);
        let plan = session.stop_plan(StopMode::ForceStop);
        assert_eq!(
            plan.commands,
            vec![
                "adb -s emulator-5554 shell am force-stop --user 10 com.example.app".to_string()
            ]
        );
    }

    #[test]
    fn kill_mode_uses_am_kill() {
        let plan = launched().stop_plan(StopMode::Kill);
        assert_eq!(
            plan.commands,
            vec!["adb -s emulator-5554 shell am kill com.example.app".to_string()]
        );
    }

    #[test]
    fn signal_mode_kills_every_sorted_pid() {
        let plan = launched().stop_plan(StopMode::Signal);
        assert_eq!(
            plan.commands,
            vec!["adb -s emulator-5554 shell kill 1234 1250 4444".to_string()]
        );
    }

    #[test]
    fn signal_mode_without_pids_warns_instead_of_guessing() {
        let mut session = AppSession::new("emulator-5554", "com.example.app");
        session.on_launched(ProcessSnapshot::default());
        let plan = session.stop_plan(StopMode::Signal);
        assert!(plan.is_empty());
        assert!(plan.warning.is_some());
        assert!(!plan.already_stopped);
    }

    #[test]
    fn stopping_a_session_that_never_ran_is_already_stopped() {
        let session = AppSession::new("emulator-5554", "com.example.app");
        let plan = session.stop_plan(StopMode::ForceStop);
        assert!(plan.is_empty());
        assert!(plan.already_stopped);
        assert!(plan.warning.is_none());
    }

    #[test]
    fn an_incomplete_session_warns() {
        let session = AppSession::new("", "com.example.app");
        let plan = session.stop_plan(StopMode::ForceStop);
        assert!(plan.is_empty());
        assert!(!plan.already_stopped);
        assert!(plan.warning.unwrap().contains("no app"));
    }

    #[test]
    fn launch_moves_to_running_and_can_stop() {
        let session = launched();
        assert_eq!(session.state(), RunState::Running);
        assert!(session.is_running());
        assert!(session.can_stop());
    }

    #[test]
    fn refresh_to_an_empty_process_list_marks_the_app_stopped() {
        let mut session = launched();
        session.refresh(ProcessSnapshot::default());
        assert_eq!(session.state(), RunState::Stopped);
        assert!(!session.can_stop());
    }

    #[test]
    fn refresh_with_processes_keeps_the_app_running() {
        let mut session = launched();
        session.refresh(ProcessSnapshot::from_pidof("com.example.app", "1234"));
        assert_eq!(session.state(), RunState::Running);
        assert_eq!(session.processes().len(), 1);
    }

    #[test]
    fn request_stop_moves_to_stopping_and_success_finishes() {
        let mut session = launched();
        let plan = session.request_stop(StopMode::ForceStop);
        assert!(!plan.is_empty());
        assert_eq!(session.state(), RunState::Stopping);
        assert!(!session.can_stop());
        session.on_stop_finished(true);
        assert_eq!(session.state(), RunState::Stopped);
        assert!(session.processes().is_empty());
        assert!(session.stop_plan(StopMode::ForceStop).already_stopped);
    }

    #[test]
    fn a_failed_stop_returns_to_running() {
        let mut session = launched();
        session.request_stop(StopMode::ForceStop);
        session.on_stop_finished(false);
        assert_eq!(session.state(), RunState::Running);
        assert!(session.can_stop());
    }

    #[test]
    fn stop_plan_renders_one_command_per_line() {
        let mut session = launched();
        session.on_launched(ProcessSnapshot::default());
        let plan = session.stop_plan(StopMode::ForceStop);
        assert_eq!(plan.render(), plan.commands.join("\n"));
        assert!(!plan.render().contains("\r"));
    }

    #[test]
    fn every_stop_mode_has_a_label() {
        assert_eq!(StopMode::ALL.len(), 3);
        for mode in StopMode::ALL {
            assert!(!mode.label().is_empty());
        }
    }

    #[test]
    fn run_state_labels_and_activity() {
        assert!(RunState::Running.is_active());
        assert!(RunState::Stopping.is_active());
        assert!(!RunState::Stopped.is_active());
        assert!(!RunState::NotRunning.is_active());
        assert_eq!(RunState::Stopped.label(), "stopped");
    }
}
