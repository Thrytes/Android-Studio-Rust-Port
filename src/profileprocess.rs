//! Choose profiling process (catalog RS-253).
//!
//! Before the CPU or memory profiler can capture anything it has to know which
//! process to attach to. Android Studio builds that picker from plain device
//! text:
//!
//! - `adb shell ps -A` (or `ps -ef`, `ps -A -o ...`) is the process table. On a
//!   device it is a fixed-width table with a header line; the same command on a
//!   desktop prints a different set of columns, so [`parse_ps`] maps columns by
//!   their header name and falls back to the two layouts that appear without
//!   one.
//! - App processes are the rows whose owner looks like an Android app uid
//!   (`u0_a123`, `u10_a45` in a work profile, `u0_i5` for an isolated process).
//!   Every other row belongs to a system daemon - even when its name is dotted
//!   like `android.hardware.audio.service`.
//! - One package runs as a main process plus optional `package:tag`
//!   subprocesses, so the picker groups rows by package and remembers which pid
//!   is the main one.
//! - `adb shell dumpsys package <id>` says whether the app allows profiling: a
//!   bracketed flag list containing `DEBUGGABLE` or `PROFILEABLE`, or an
//!   explicit `profileableByShell=true`.
//!
//! [`ProcessChooser`] keeps the chosen package while the process list refreshes
//! and filters by package name or pid, the way the dropdown behaves.
//!
//! Everything is `std` only, and every parser treats device output as
//! untrusted: malformed lines are skipped and never panic.

use std::collections::{BTreeMap, HashSet};

/// One row of a `ps` table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Process {
    /// Owner column: `u0_a123` for an app, `system`/`root`/`shell` for a daemon.
    pub user: String,
    /// Process id.
    pub pid: u32,
    /// Parent process id; `0` when the layout has no PPID column.
    pub ppid: u32,
    /// Resident set size in KiB; `0` when the layout has no RSS column.
    pub rss_kb: u64,
    /// Program name: the first token of the command column.
    pub name: String,
}

impl Process {
    /// The app id this process belongs to, or `None` when the name is not
    /// shaped like a package.
    ///
    /// Android names a secondary process `package:tag`, so the name is cut at
    /// the first colon. A path (`/system/bin/tool`) or a bare daemon name
    /// (`surfaceflinger`) has no package. A dotted system daemon such as
    /// `android.hardware.audio.service` passes this check, so pair it with
    /// [`Process::is_app`] before treating a row as an app.
    pub fn package(&self) -> Option<&str> {
        let base = self.name.split(':').next().unwrap_or(&self.name);
        if is_package_name(base) {
            Some(base)
        } else {
            None
        }
    }

    /// The `tag` of a `package:tag` subprocess, if this row has one.
    pub fn subprocess(&self) -> Option<&str> {
        match self.name.split_once(':') {
            Some((_, tag)) if !tag.is_empty() => Some(tag),
            _ => None,
        }
    }

    /// Whether this row is an app process: an Android app uid that owns a
    /// package-shaped name.
    pub fn is_app(&self) -> bool {
        is_app_user(&self.user) && self.package().is_some()
    }

    /// Whether this row is the main process of its package (not a `:tag`
    /// subprocess).
    pub fn is_main(&self) -> bool {
        self.package().map_or(false, |package| self.name == package)
    }

    /// One-line label for a process row.
    pub fn label(&self) -> String {
        format!("{} (pid {})", self.name, self.pid)
    }
}

/// Whether a `ps` owner column is an Android app uid.
///
/// App uids are `u<user>_a<uid>` for normal apps and `u<user>_i<uid>` for
/// isolated processes; the user number is non-zero in a work profile
/// (`u10_a45`). System daemons run as `root`, `system`, `shell`, `radio`,
/// `u0_a123`-style app uids never appear for them.
pub fn is_app_user(user: &str) -> bool {
    let Some(rest) = user.strip_prefix('u') else {
        return false;
    };
    let Some((user_id, rest)) = rest.split_once('_') else {
        return false;
    };
    if user_id.is_empty() || !user_id.bytes().all(|byte| byte.is_ascii_digit()) {
        return false;
    }
    let mut chars = rest.bytes();
    match chars.next() {
        Some(b'a') | Some(b'i') => {}
        _ => return false,
    }
    let uid = &rest[1..];
    !uid.is_empty() && uid.bytes().all(|byte| byte.is_ascii_digit())
}

/// Whether `name` has the shape of an application id.
///
/// At least two dot-separated segments, each starting with a letter or `_` and
/// continuing with letters, digits or `_`. Paths, bare daemon names and names
/// with a dash or an empty segment are rejected.
pub fn is_package_name(name: &str) -> bool {
    if name.is_empty() || name.len() > 255 {
        return false;
    }
    let mut segments = 0;
    for segment in name.split('.') {
        let mut bytes = segment.bytes();
        let Some(first) = bytes.next() else {
            return false;
        };
        if !(first.is_ascii_alphabetic() || first == b'_') {
            return false;
        }
        if !bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_') {
            return false;
        }
        segments += 1;
    }
    segments >= 2
}

/// Parse a whole `ps` output into process rows, in input order.
///
/// A header line maps the columns (`USER`/`UID`, `PID`, `PPID`, `RSS`,
/// `CMD`/`COMMAND`/`NAME`/`ARGS`) and the mapping is reused for the following
/// rows, so `ps -ef` and `ps -A -o PID,NAME` work as well as the default
/// Android table. Without a header the first two columns are read as
/// `[user] pid`; the Android `USER PID PPID VSZ RSS ... CMD` layout is
/// recognised by a numeric VSZ column.
///
/// Rows with no numeric pid, pid `0`, a numeric program name, or too few
/// columns are skipped. A pid repeated later in the output keeps its first
/// row.
pub fn parse_ps(text: &str) -> Vec<Process> {
    let mut processes = Vec::new();
    let mut seen = HashSet::new();
    let mut columns: Option<Columns> = None;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.is_empty() {
            continue;
        }
        if let Some(header) = Columns::from_header(&fields) {
            columns = Some(header);
            continue;
        }
        let parsed = match &columns {
            Some(columns) => columns.parse_row(&fields),
            None => parse_default_row(&fields),
        };
        if let Some(process) = parsed {
            if seen.insert(process.pid) {
                processes.push(process);
            }
        }
    }
    processes
}

/// Header-mapped column positions for one `ps` invocation.
#[derive(Debug, Clone, Copy)]
struct Columns {
    user: Option<usize>,
    pid: usize,
    ppid: Option<usize>,
    rss: Option<usize>,
    command: usize,
}

impl Columns {
    /// Read a header row, if this line is one.
    ///
    /// A header needs a `PID` and a command column; everything else is
    /// optional so reduced `-o` formats still parse.
    fn from_header(fields: &[&str]) -> Option<Self> {
        let mut user = None;
        let mut pid = None;
        let mut ppid = None;
        let mut rss = None;
        let mut command = None;
        for (index, field) in fields.iter().enumerate() {
            match field.to_ascii_uppercase().as_str() {
                "USER" | "UID" => user = Some(index),
                "PID" => pid = Some(index),
                "PPID" => ppid = Some(index),
                "RSS" => rss = Some(index),
                "CMD" | "COMMAND" | "NAME" | "ARGS" => command = Some(index),
                _ => {}
            }
        }
        Some(Self {
            user,
            pid: pid?,
            ppid,
            rss,
            command: command?,
        })
    }

    /// Parse one data row with the header mapping.
    fn parse_row(&self, fields: &[&str]) -> Option<Process> {
        let pid = fields.get(self.pid)?.parse::<u32>().ok()?;
        if pid == 0 {
            return None;
        }
        let name = *fields.get(self.command)?;
        if !is_program_name(name) {
            return None;
        }
        let user = self
            .user
            .and_then(|index| fields.get(index))
            .map(|field| field.to_string())
            .unwrap_or_else(|| "?".to_string());
        let ppid = self
            .ppid
            .and_then(|index| fields.get(index))
            .and_then(|field| field.parse::<u32>().ok())
            .unwrap_or(0);
        let rss_kb = self
            .rss
            .and_then(|index| fields.get(index))
            .and_then(|field| field.parse::<u64>().ok())
            .unwrap_or(0);
        Some(Process {
            user,
            pid,
            ppid,
            rss_kb,
            name: name.to_string(),
        })
    }
}

/// Parse a row of a headerless `ps` table.
fn parse_default_row(fields: &[&str]) -> Option<Process> {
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
    if !is_program_name(name) {
        return None;
    }
    let ppid = fields
        .get(2)
        .and_then(|field| field.parse::<u32>().ok())
        .unwrap_or(0);
    // The Android layout (`USER PID PPID VSZ RSS ...`) is recognised by a
    // numeric VSZ in column 3; on a desktop that column is a percentage.
    let rss_kb = if fields
        .get(3)
        .map_or(false, |field| field.parse::<u64>().is_ok())
    {
        fields
            .get(4)
            .and_then(|field| field.parse::<u64>().ok())
            .unwrap_or(0)
    } else {
        0
    };
    Some(Process {
        user,
        pid,
        ppid,
        rss_kb,
        name: name.to_string(),
    })
}

/// Reject header words and numbers as a program name.
fn is_program_name(name: &str) -> bool {
    if name.is_empty() || name.parse::<u32>().is_ok() {
        return false;
    }
    !matches!(
        name.to_ascii_uppercase().as_str(),
        "CMD" | "COMMAND" | "NAME" | "ARGS"
    )
}

/// One app package that the profiler can attach to.
///
/// Built by [`app_candidates`] from the process table: every app process of
/// one package is folded into one candidate, with the main process pid first
/// and the remaining pids sorted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    package: String,
    main_pid: u32,
    pids: Vec<u32>,
}

impl Candidate {
    /// Application id (the process name without any `:tag`).
    pub fn package(&self) -> &str {
        &self.package
    }

    /// Pid of the package's main process, or the smallest pid when no main
    /// process is running.
    pub fn main_pid(&self) -> u32 {
        self.main_pid
    }

    /// Every running pid of the package, sorted, including the main one.
    pub fn pids(&self) -> &[u32] {
        &self.pids
    }

    /// The pids of the package's subprocesses (everything but the main pid).
    pub fn extra_pids(&self) -> Vec<u32> {
        self.pids
            .iter()
            .copied()
            .filter(|pid| *pid != self.main_pid)
            .collect()
    }

    /// How many processes of this package are running.
    pub fn process_count(&self) -> usize {
        self.pids.len()
    }

    /// One-line label for the process dropdown.
    pub fn label(&self) -> String {
        format!("{} (pid {})", self.package, self.main_pid)
    }

    /// Whether a lowered search query keeps this candidate.
    fn matches(&self, query: &str) -> bool {
        if query.is_empty() {
            return true;
        }
        if self.package.to_ascii_lowercase().contains(query) {
            return true;
        }
        match query.parse::<u32>() {
            Ok(pid) => self.pids.contains(&pid),
            Err(_) => false,
        }
    }
}

/// Group the app processes of `processes` into one candidate per package,
/// sorted by package name.
///
/// Rows that are not app processes ([`Process::is_app`]) are ignored, so
/// system daemons never appear even when their names contain dots.
pub fn app_candidates(processes: &[Process]) -> Vec<Candidate> {
    let mut by_package: BTreeMap<&str, Vec<&Process>> = BTreeMap::new();
    for process in processes {
        if process.is_app() {
            if let Some(package) = process.package() {
                by_package.entry(package).or_default().push(process);
            }
        }
    }
    by_package
        .into_iter()
        .map(|(package, processes)| {
            let main_pid = processes
                .iter()
                .find(|process| process.is_main())
                .map(|process| process.pid)
                .or_else(|| processes.iter().map(|process| process.pid).min())
                .unwrap_or(0);
            let mut pids: Vec<u32> = processes.iter().map(|process| process.pid).collect();
            pids.sort_unstable();
            pids.dedup();
            Candidate {
                package: package.to_string(),
                main_pid,
                pids,
            }
        })
        .collect()
}

/// The process dropdown: candidates, a search query and one selection.
///
/// The selection is always a visible candidate (or nothing). Changing the
/// query re-selects the first visible candidate when the old selection is
/// filtered out; [`ProcessChooser::refresh`] keeps the selection when the
/// package is still running.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProcessChooser {
    candidates: Vec<Candidate>,
    query: String,
    selected: Option<String>,
}

impl ProcessChooser {
    /// Build a chooser from a process table, selecting the first package.
    pub fn new(processes: &[Process]) -> Self {
        let candidates = app_candidates(processes);
        let selected = candidates.first().map(|candidate| candidate.package.clone());
        Self {
            candidates,
            query: String::new(),
            selected,
        }
    }

    /// Build a chooser straight from `ps` output.
    pub fn from_ps(text: &str) -> Self {
        Self::new(&parse_ps(text))
    }

    /// Replace the process list after a refresh.
    ///
    /// Returns true when the previously selected package is still running (the
    /// selection is kept); otherwise the first visible candidate is selected.
    pub fn refresh(&mut self, processes: &[Process]) -> bool {
        let previous = self.selected.clone();
        self.candidates = app_candidates(processes);
        let kept = previous.as_deref().map_or(false, |package| {
            self.candidates
                .iter()
                .any(|candidate| candidate.package == package)
        });
        if !kept {
            self.selected = self.first_visible();
        }
        kept
    }

    /// Number of candidate packages, before filtering.
    pub fn len(&self) -> usize {
        self.candidates.len()
    }

    /// Whether any app package is running.
    pub fn is_empty(&self) -> bool {
        self.candidates.is_empty()
    }

    /// Every candidate package, sorted by name.
    pub fn candidates(&self) -> &[Candidate] {
        &self.candidates
    }

    /// The current search text.
    pub fn query(&self) -> &str {
        &self.query
    }

    /// Set the search text and keep the selection if it still matches.
    ///
    /// Matching is a case-insensitive package substring, or an exact pid when
    /// the query is a number.
    pub fn set_query(&mut self, query: &str) {
        self.query = query.trim().to_string();
        let visible: Vec<String> = self
            .visible()
            .iter()
            .map(|candidate| candidate.package.clone())
            .collect();
        let keep = self
            .selected
            .as_deref()
            .map_or(false, |package| visible.iter().any(|name| name == package));
        if !keep {
            self.selected = visible.first().cloned();
        }
    }

    /// Candidates that match the current query, in display order.
    pub fn visible(&self) -> Vec<&Candidate> {
        let query = self.query.to_ascii_lowercase();
        self.candidates
            .iter()
            .filter(|candidate| candidate.matches(&query))
            .collect()
    }

    /// Number of candidates that match the current query.
    pub fn visible_len(&self) -> usize {
        self.visible().len()
    }

    /// The selected candidate.
    pub fn selected(&self) -> Option<&Candidate> {
        let selected = self.selected.as_deref()?;
        self.candidates
            .iter()
            .find(|candidate| candidate.package == selected)
    }

    /// Position of the selection in [`ProcessChooser::visible`].
    pub fn selected_index(&self) -> Option<usize> {
        let selected = self.selected.as_deref()?;
        self.visible()
            .iter()
            .position(|candidate| candidate.package == selected)
    }

    /// Select by position in the visible list.
    pub fn select(&mut self, index: usize) -> bool {
        let package = self
            .visible()
            .get(index)
            .map(|candidate| candidate.package.clone());
        match package {
            Some(package) => {
                self.selected = Some(package);
                true
            }
            None => false,
        }
    }

    /// Select a package by name, when it is visible.
    pub fn select_package(&mut self, package: &str) -> bool {
        let exists = self
            .visible()
            .iter()
            .any(|candidate| candidate.package == package);
        if exists {
            self.selected = Some(package.to_string());
        }
        exists
    }

    /// Move the selection by `delta` in the visible list, wrapping around.
    ///
    /// With nothing selected a positive step starts at the first candidate and
    /// a negative one at the last. Returns false (and clears the selection)
    /// when the visible list is empty.
    pub fn step(&mut self, delta: isize) -> bool {
        if delta == 0 {
            return self.selected.is_some();
        }
        let visible = self.visible();
        if visible.is_empty() {
            self.selected = None;
            return false;
        }
        let count = visible.len() as isize;
        let current = self
            .selected_index()
            .map(|index| index as isize)
            .unwrap_or(if delta < 0 { 0 } else { -1 });
        let next = (current + delta).rem_euclid(count) as usize;
        let package = visible[next].package.clone();
        self.selected = Some(package);
        true
    }

    /// Drop the selection; the next [`ProcessChooser::step`] starts over.
    pub fn clear_selection(&mut self) {
        self.selected = None;
    }

    /// One line for a status bar: visible/total packages and the selection.
    pub fn summary(&self) -> String {
        let shown = self.visible_len();
        let total = self.candidates.len();
        match self.selected() {
            Some(candidate) => format!(
                "{shown}/{total} packages shown, {} selected (pid {})",
                candidate.package, candidate.main_pid
            ),
            None => format!("{shown}/{total} packages shown, nothing selected"),
        }
    }

    /// First candidate that matches the current query.
    fn first_visible(&self) -> Option<String> {
        self.visible()
            .first()
            .map(|candidate| candidate.package.clone())
    }
}

/// What `dumpsys package` says about one installed package.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PackageState {
    /// Package id from the `Package [id]` header, when one was seen.
    pub package: Option<String>,
    /// `DEBUGGABLE` in the package flag list.
    pub debuggable: bool,
    /// `PROFILEABLE` in a flag list, or an explicit `profileableByShell=true`.
    pub profileable: bool,
}

impl PackageState {
    /// Whether the profiler may attach: a debuggable or profileable app.
    pub fn can_profile(&self) -> bool {
        self.debuggable || self.profileable
    }

    /// Short explanation of why profiling is or is not allowed.
    pub fn reason(&self) -> &'static str {
        match (self.debuggable, self.profileable) {
            (true, true) => "debuggable and profileable",
            (true, false) => "debuggable",
            (false, true) => "profileable",
            (false, false) => "neither debuggable nor profileable",
        }
    }
}

/// Parse every package block of `dumpsys package` output.
///
/// A block starts at `Package [<id>]` and owns the lines after it. Within a
/// block a bracketed flag list (`flags=[ ... ]` or `privateFlags=[ ... ]`)
/// marks the package debuggable when it contains `DEBUGGABLE` and profileable
/// when it contains `PROFILEABLE`; `profileableByShell=true` and
/// `debuggable=true` are honoured too. Text before the first block is ignored -
/// a flag line with no package cannot be attributed.
pub fn parse_package_states(text: &str) -> Vec<PackageState> {
    let mut states: Vec<PackageState> = Vec::new();
    for line in text.lines() {
        if let Some(package) = package_header(line) {
            states.push(PackageState {
                package: Some(package),
                ..PackageState::default()
            });
            continue;
        }
        let Some(state) = states.last_mut() else {
            continue;
        };
        apply_package_flags(state, line);
    }
    states
}

/// Parse the first package block of `dumpsys package` output.
pub fn parse_package_state(text: &str) -> PackageState {
    parse_package_states(text).into_iter().next().unwrap_or_default()
}

/// The `PackageState` of a candidate's package, when the dump has one.
pub fn candidate_state<'a>(
    candidate: &Candidate,
    states: &'a [PackageState],
) -> Option<&'a PackageState> {
    states
        .iter()
        .find(|state| state.package.as_deref() == Some(candidate.package.as_str()))
}

/// Read `Package [id]` and return the id.
fn package_header(line: &str) -> Option<String> {
    let marker = "Package [";
    let start = line.find(marker)? + marker.len();
    let rest = &line[start..];
    let end = rest.find(']')?;
    let name = rest[..end].trim();
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

/// Fold one line of a package block into its state.
fn apply_package_flags(state: &mut PackageState, line: &str) {
    let upper = line.to_ascii_uppercase();
    if upper.contains("FLAGS=[") {
        if upper.contains("DEBUGGABLE") {
            state.debuggable = true;
        }
        if upper.contains("PROFILEABLE") {
            state.profileable = true;
        }
    }
    if upper.contains("DEBUGGABLE=TRUE") {
        state.debuggable = true;
    }
    if upper.contains("PROFILEABLE") && (upper.contains("=TRUE") || upper.contains("=1")) {
        state.profileable = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(user: &str, pid: u32, name: &str) -> Process {
        Process {
            user: user.to_string(),
            pid,
            ppid: 0,
            rss_kb: 0,
            name: name.to_string(),
        }
    }

    const ANDROID_PS: &str = "\
USER           PID  PPID     VSZ    RSS WCHAN            ADDR S TTY      TIME CMD
root             1     0  123456   1234 0                   0 S ?     00:00:01 init
system         789     1 1234567   5678 0                   0 S ?     00:00:02 system_server
u0_a123       4321   456 2345678  56789 0                   0 S ?     00:00:03 com.example.app
u0_a123       4455   456 1234567  23456 0                   0 S ?     00:00:01 com.example.app:remote
u10_a45       9001   456 1234567  12345 0                   0 S ?     00:00:01 com.example.work
";

    #[test]
    fn parses_the_android_ps_table() {
        let processes = parse_ps(ANDROID_PS);
        assert_eq!(processes.len(), 5);
        assert_eq!(
            processes[0],
            Process {
                user: "root".to_string(),
                pid: 1,
                ppid: 0,
                rss_kb: 1234,
                name: "init".to_string(),
            }
        );
        assert_eq!(processes[2].user, "u0_a123");
        assert_eq!(processes[2].pid, 4321);
        assert_eq!(processes[2].ppid, 456);
        assert_eq!(processes[2].rss_kb, 56789);
        assert_eq!(processes[2].name, "com.example.app");
    }

    #[test]
    fn parses_a_linux_ps_table_by_header() {
        let text = "\
USER       PID %CPU %MEM    VSZ   RSS TTY      STAT START   TIME COMMAND
ssggi     1234  0.0  0.1  12345  6789 pts/0    S+   12:00   0:00 bash
root       567  0.0  0.0   1234   567 ?        Ss   11:00   0:00 /usr/sbin/cron
";
        let processes = parse_ps(text);
        assert_eq!(processes.len(), 2);
        assert_eq!(processes[0].user, "ssggi");
        assert_eq!(processes[0].pid, 1234);
        assert_eq!(processes[0].rss_kb, 6789);
        assert_eq!(processes[0].name, "bash");
        assert_eq!(processes[1].name, "/usr/sbin/cron");
    }

    #[test]
    fn parses_ps_ef_with_uid_and_ppid_columns() {
        let text = "\
UID          PID    PPID  C STIME TTY          TIME CMD
root           1       0  0 10:00 ?        00:00:01 /sbin/init
ssggi       2345    1234  0 12:00 pts/0    00:00:00 powershell.exe
";
        let processes = parse_ps(text);
        assert_eq!(processes.len(), 2);
        assert_eq!(processes[0].user, "root");
        assert_eq!(processes[0].ppid, 0);
        assert_eq!(processes[1].user, "ssggi");
        assert_eq!(processes[1].ppid, 1234);
        assert_eq!(processes[1].name, "powershell.exe");
    }

    #[test]
    fn parses_a_reduced_header_without_a_user_column() {
        let text = "PID   TTY      STAT   TIME COMMAND\n1234 pts/0    Ss     0:00 bash\n";
        let processes = parse_ps(text);
        assert_eq!(processes.len(), 1);
        assert_eq!(processes[0].user, "?");
        assert_eq!(processes[0].pid, 1234);
        assert_eq!(processes[0].name, "bash");
    }

    #[test]
    fn parses_headerless_android_rows() {
        let text = "u0_a123 4321 456 2345678 56789 0 0 S ? 00:00:03 com.example.app\n";
        let processes = parse_ps(text);
        assert_eq!(processes.len(), 1);
        assert_eq!(processes[0].user, "u0_a123");
        assert_eq!(processes[0].pid, 4321);
        assert_eq!(processes[0].ppid, 456);
        assert_eq!(processes[0].rss_kb, 56789);
        assert_eq!(processes[0].name, "com.example.app");
    }

    #[test]
    fn parses_a_pid_first_layout() {
        let text = "1234 0 0 123456 1234 0 0 S ? 00:00:01 com.example.app\n";
        let processes = parse_ps(text);
        assert_eq!(processes.len(), 1);
        assert_eq!(processes[0].user, "?");
        assert_eq!(processes[0].pid, 1234);
        assert_eq!(processes[0].rss_kb, 1234);
        assert_eq!(processes[0].name, "com.example.app");
    }

    #[test]
    fn malformed_ps_lines_are_skipped() {
        let text = "\
garbage
u0_a123 not-a-pid 1 2 3 4 5 S ? 00:00:01 x
u0_a123 0 1 2 3 4 5 S ? 00:00:01 zero
u0_a123 99999999999 1 2 3 4 5 S ? 00:00:01 overflow
u0_a123 77 1 2 3 4 5 S ? 00:00:01 123
";
        assert!(parse_ps(text).is_empty());
    }

    #[test]
    fn a_repeated_pid_keeps_the_first_row() {
        let text = "\
u0_a123 4321 1 2 3 0 0 S ? 00:00:01 com.example.app
u0_a123 4321 1 2 3 0 0 S ? 00:00:02 com.example.app:remote
";
        let processes = parse_ps(text);
        assert_eq!(processes.len(), 1);
        assert_eq!(processes[0].name, "com.example.app");
    }

    #[test]
    fn crlf_and_blank_lines_do_not_disturb_parsing() {
        let text = "USER PID PPID RSS CMD\r\n\r\nu0_a123 42 1 100 com.example.app\r\n";
        let processes = parse_ps(text);
        assert_eq!(processes.len(), 1);
        assert_eq!(processes[0].pid, 42);
        assert_eq!(processes[0].rss_kb, 100);
        assert_eq!(processes[0].name, "com.example.app");
    }

    #[test]
    fn empty_and_header_only_ps_input_is_empty() {
        assert!(parse_ps("").is_empty());
        assert!(parse_ps("   \r\n\t").is_empty());
        assert!(parse_ps("USER PID PPID RSS CMD\n").is_empty());
    }

    #[test]
    fn package_cuts_at_the_subprocess_colon() {
        let row = process("u0_a123", 10, "com.example.app:remote");
        assert_eq!(row.package(), Some("com.example.app"));
        assert_eq!(row.subprocess(), Some("remote"));
        assert!(row.is_app());
        assert!(!row.is_main());
    }

    #[test]
    fn package_rejects_paths_and_bare_names() {
        assert_eq!(process("system", 1, "/system/bin/tool").package(), None);
        assert_eq!(process("root", 2, "surfaceflinger").package(), None);
        assert_eq!(process("root", 3, "zygote64").package(), None);
        assert_eq!(process("root", 4, "com.example").subprocess(), None);
    }

    #[test]
    fn a_dotted_daemon_is_not_an_app() {
        let daemon = process("system", 100, "android.hardware.audio.service");
        assert_eq!(daemon.package(), Some("android.hardware.audio.service"));
        assert!(!daemon.is_app());
    }

    #[test]
    fn app_users_cover_work_profiles_and_isolated_processes() {
        assert!(is_app_user("u0_a123"));
        assert!(is_app_user("u10_a45"));
        assert!(is_app_user("u0_i5"));
        assert!(!is_app_user("root"));
        assert!(!is_app_user("system"));
        assert!(!is_app_user("u0_x1"));
        assert!(!is_app_user("u_a1"));
        assert!(!is_app_user("u0_a"));
        assert!(!is_app_user("u0_a12x"));
        assert!(!is_app_user("au0_a1"));
    }

    #[test]
    fn package_names_need_two_valid_segments() {
        assert!(is_package_name("com.example"));
        assert!(is_package_name("com.example.my_app2"));
        assert!(is_package_name("_private.app"));
        assert!(!is_package_name("com"));
        assert!(!is_package_name("com..app"));
        assert!(!is_package_name("1com.example"));
        assert!(!is_package_name("com.example-app"));
        assert!(!is_package_name(""));
    }

    #[test]
    fn main_process_is_recognised_by_its_exact_name() {
        assert!(process("u0_a123", 1, "com.example.app").is_main());
        assert!(!process("u0_a123", 2, "com.example.app:remote").is_main());
        // A look-alike name is the main process of its own package, not a
        // subprocess of `com.example.app`.
        assert!(process("u0_a123", 3, "com.example.app2").is_main());
        assert!(!process("u0_a123", 4, "com.example.app2:remote").is_main());
    }

    #[test]
    fn process_labels_show_name_and_pid() {
        assert_eq!(
            process("u0_a123", 42, "com.example.app").label(),
            "com.example.app (pid 42)"
        );
    }

    #[test]
    fn candidates_group_subprocesses_under_one_package() {
        let processes = parse_ps(ANDROID_PS);
        let candidates = app_candidates(&processes);
        assert_eq!(candidates.len(), 2);
        assert_eq!(candidates[0].package(), "com.example.app");
        assert_eq!(candidates[0].main_pid(), 4321);
        assert_eq!(candidates[0].pids(), &[4321, 4455]);
        assert_eq!(candidates[0].extra_pids(), vec![4455]);
        assert_eq!(candidates[0].process_count(), 2);
        assert_eq!(candidates[1].package(), "com.example.work");
        assert_eq!(candidates[1].main_pid(), 9001);
    }

    #[test]
    fn candidates_ignore_system_processes() {
        let processes = vec![
            process("system", 100, "android.hardware.audio.service"),
            process("root", 1, "init"),
            process("u0_a123", 500, "com.example.app"),
        ];
        let candidates = app_candidates(&processes);
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].package(), "com.example.app");
    }

    #[test]
    fn a_candidate_without_a_main_process_uses_the_smallest_pid() {
        let processes = vec![
            process("u0_a123", 400, "com.example.app:remote"),
            process("u0_a123", 300, "com.example.app:push"),
        ];
        let candidates = app_candidates(&processes);
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].main_pid(), 300);
        assert_eq!(candidates[0].pids(), &[300, 400]);
    }

    #[test]
    fn candidates_of_nothing_is_empty() {
        assert!(app_candidates(&[]).is_empty());
    }

    fn chooser() -> ProcessChooser {
        ProcessChooser::new(&[
            process("u0_a123", 100, "com.alpha"),
            process("u0_a123", 200, "com.beta"),
            process("u0_a123", 210, "com.beta:remote"),
        ])
    }

    #[test]
    fn a_new_chooser_selects_the_first_package() {
        let chooser = chooser();
        assert_eq!(chooser.len(), 2);
        assert_eq!(chooser.selected().map(Candidate::package), Some("com.alpha"));
        assert_eq!(chooser.selected_index(), Some(0));
    }

    #[test]
    fn visible_filters_by_package_substring_case_insensitively() {
        let mut chooser = chooser();
        chooser.set_query("BETA");
        let visible = chooser.visible();
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].package(), "com.beta");
        assert_eq!(chooser.visible_len(), 1);
    }

    #[test]
    fn visible_filters_by_pid() {
        let mut chooser = chooser();
        chooser.set_query("210");
        let visible = chooser.visible();
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].package(), "com.beta");
    }

    #[test]
    fn set_query_keeps_a_still_visible_selection() {
        let mut chooser = chooser();
        chooser.select_package("com.beta");
        chooser.set_query("com.");
        assert_eq!(chooser.selected().map(Candidate::package), Some("com.beta"));
    }

    #[test]
    fn set_query_reselects_when_the_selection_is_filtered_out() {
        let mut chooser = chooser();
        chooser.select_package("com.beta");
        chooser.set_query("alpha");
        assert_eq!(chooser.selected().map(Candidate::package), Some("com.alpha"));
        assert_eq!(chooser.query(), "alpha");
    }

    #[test]
    fn a_query_with_no_matches_clears_the_selection() {
        let mut chooser = chooser();
        chooser.set_query("does-not-exist");
        assert!(chooser.visible().is_empty());
        assert_eq!(chooser.selected(), None);
        assert_eq!(chooser.selected_index(), None);
    }

    #[test]
    fn step_wraps_in_both_directions() {
        let mut chooser = chooser();
        assert!(chooser.step(1));
        assert_eq!(chooser.selected().map(Candidate::package), Some("com.beta"));
        assert!(chooser.step(1));
        assert_eq!(chooser.selected().map(Candidate::package), Some("com.alpha"));
        assert!(chooser.step(-1));
        assert_eq!(chooser.selected().map(Candidate::package), Some("com.beta"));
    }

    #[test]
    fn step_after_clearing_starts_at_an_end() {
        let mut chooser = chooser();
        chooser.clear_selection();
        assert_eq!(chooser.selected(), None);
        assert!(chooser.step(1));
        assert_eq!(chooser.selected().map(Candidate::package), Some("com.alpha"));

        chooser.clear_selection();
        assert!(chooser.step(-1));
        assert_eq!(chooser.selected().map(Candidate::package), Some("com.beta"));
    }

    #[test]
    fn step_on_an_empty_list_fails() {
        let mut chooser = ProcessChooser::default();
        assert!(!chooser.step(1));
        assert_eq!(chooser.selected(), None);
        assert!(chooser.summary().contains("nothing selected"));
    }

    #[test]
    fn select_uses_visible_positions_only() {
        let mut chooser = chooser();
        assert!(chooser.select(1));
        assert_eq!(chooser.selected().map(Candidate::package), Some("com.beta"));
        assert!(!chooser.select(2));
        chooser.set_query("alpha");
        assert!(chooser.select(0));
        assert_eq!(chooser.selected().map(Candidate::package), Some("com.alpha"));
        assert!(!chooser.select(1));
    }

    #[test]
    fn select_package_requires_a_visible_candidate() {
        let mut chooser = chooser();
        assert!(chooser.select_package("com.beta"));
        assert!(!chooser.select_package("com.gamma"));
        chooser.set_query("alpha");
        assert!(!chooser.select_package("com.beta"));
    }

    #[test]
    fn refresh_keeps_a_running_selection() {
        let mut chooser = chooser();
        chooser.select_package("com.beta");
        let same = [
            process("u0_a123", 100, "com.alpha"),
            process("u0_a123", 200, "com.beta"),
        ];
        assert!(chooser.refresh(&same));
        assert_eq!(chooser.selected().map(Candidate::package), Some("com.beta"));
    }

    #[test]
    fn refresh_drops_a_stopped_selection() {
        let mut chooser = chooser();
        chooser.select_package("com.beta");
        let only_alpha = [process("u0_a123", 100, "com.alpha")];
        assert!(!chooser.refresh(&only_alpha));
        assert_eq!(chooser.selected().map(Candidate::package), Some("com.alpha"));
    }

    #[test]
    fn refresh_respects_the_current_query() {
        let mut chooser = chooser();
        chooser.set_query("beta");
        let only_alpha = [process("u0_a123", 100, "com.alpha")];
        assert!(!chooser.refresh(&only_alpha));
        assert_eq!(chooser.selected(), None);
        assert_eq!(chooser.visible_len(), 0);
    }

    #[test]
    fn summary_reports_counts_and_selection() {
        let chooser = chooser();
        let summary = chooser.summary();
        assert!(summary.contains("2/2 packages shown"));
        assert!(summary.contains("com.alpha selected (pid 100)"));
    }

    #[test]
    fn from_ps_builds_the_same_candidates() {
        let chooser = ProcessChooser::from_ps(ANDROID_PS);
        assert_eq!(
            chooser
                .candidates()
                .iter()
                .map(Candidate::package)
                .collect::<Vec<_>>(),
            vec!["com.example.app", "com.example.work"]
        );
        assert_eq!(chooser.selected().map(Candidate::package), Some("com.example.app"));
    }

    #[test]
    fn package_flags_mark_a_debuggable_app() {
        let text = "\
Packages:
  Package [com.example.app] (5f3a1b):
    userId=10123
    flags=[ DEBUGGABLE HAS_CODE ALLOW_BACKUP ]
    privateFlags=[ PRIVATE_FLAG_IS_RESOURCE ]
";
        let state = parse_package_state(text);
        assert_eq!(state.package.as_deref(), Some("com.example.app"));
        assert!(state.debuggable);
        assert!(!state.profileable);
        assert!(state.can_profile());
        assert_eq!(state.reason(), "debuggable");
    }

    #[test]
    fn package_flags_mark_a_profileable_app() {
        let text = "\
Package [com.example.lib] (abc):
    flags=[ HAS_CODE ]
    privateFlags=[ PROFILEABLE ]
    profileableByShell=true
";
        let state = parse_package_state(text);
        assert!(!state.debuggable);
        assert!(state.profileable);
        assert!(state.can_profile());
    }

    #[test]
    fn package_blocks_keep_their_flags_separate() {
        let text = "\
Package [com.a] (x):
    flags=[ DEBUGGABLE ]
Package [com.b] (y):
    privateFlags=[ PROFILEABLE ]
";
        let states = parse_package_states(text);
        assert_eq!(states.len(), 2);
        assert_eq!(states[0].package.as_deref(), Some("com.a"));
        assert!(states[0].debuggable);
        assert!(!states[0].profileable);
        assert_eq!(states[1].package.as_deref(), Some("com.b"));
        assert!(!states[1].debuggable);
        assert!(states[1].profileable);
    }

    #[test]
    fn flags_before_a_package_header_are_ignored() {
        let state = parse_package_state("flags=[ DEBUGGABLE ]\n");
        assert_eq!(state.package, None);
        assert!(!state.debuggable);
        assert!(!state.can_profile());
        assert_eq!(state.reason(), "neither debuggable nor profileable");
    }

    #[test]
    fn malformed_package_dumps_do_not_panic() {
        assert_eq!(parse_package_state(""), PackageState::default());
        assert_eq!(parse_package_state("Package [\n"), PackageState::default());
        let odd = parse_package_state("Package [] (x):\n flags=[\n");
        assert_eq!(odd.package, None);
    }

    #[test]
    fn candidate_state_finds_the_matching_package() {
        let chooser = chooser();
        let states = parse_package_states(
            "Package [com.alpha] (x):\n flags=[ DEBUGGABLE ]\nPackage [com.beta] (y):\n flags=[ HAS_CODE ]\n",
        );
        let alpha = chooser
            .candidates()
            .iter()
            .find(|candidate| candidate.package() == "com.alpha")
            .expect("alpha candidate");
        let beta = chooser
            .candidates()
            .iter()
            .find(|candidate| candidate.package() == "com.beta")
            .expect("beta candidate");
        assert_eq!(
            candidate_state(alpha, &states).map(PackageState::can_profile),
            Some(true)
        );
        assert_eq!(
            candidate_state(beta, &states).map(PackageState::can_profile),
            Some(false)
        );
    }
}
