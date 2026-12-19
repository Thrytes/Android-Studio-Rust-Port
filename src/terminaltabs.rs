//! Multiple terminal tabs for the Terminal tool window.
//!
//! Android Studio can keep several shells open at once: every terminal tab is
//! its own shell process with its own working directory, and exactly one tab is
//! active (the one on screen). This module is the headless half of that
//! feature - it owns the tab set, tracks which tab is active, numbers repeated
//! titles and persists the set for session restore. It never spawns a process
//! and never touches egui, so tab behaviour is testable without a terminal or
//! a window.
//!
//! A [`TerminalTab`] is metadata only. The caller owns the real shell process
//! and reports its state through [`TerminalTabs::set_running`] and
//! [`TerminalTabs::finish`].
//!
//! # Session format
//!
//! [`TerminalTabs::to_text`] writes a small line-oriented text file and
//! [`TerminalTabs::from_text`] reads it back without ever panicking:
//!
//! ```text
//! terminal-tabs 1
//! tab id=0 shell=powershell title="PowerShell" dir="D:/proj"
//! tab id=1 shell=bash title="build log"
//! active 1
//! ```
//!
//! Rules of the format:
//!
//! - One record per line: `tab <fields>` or `active <id>`. `#` starts a comment
//!   and blank lines are ignored. The `terminal-tabs 1` header is written but
//!   not required when reading.
//! - Tab fields are `key=value` pairs in any order. `id` is required; every
//!   other key falls back to a default when absent: `shell` to `custom`,
//!   `title` to the shell label (numbered when repeated) and `dir` to none.
//! - String values are double-quoted and escape `\"`, `\\`, `\n`, `\t` and
//!   `\r`; an unterminated quote simply runs to the end of the line. For `dir`,
//!   `-` or an empty value means "no working directory".
//! - Unknown records, unknown keys, unparsable ids and duplicate tab ids are
//!   ignored. `active` names a tab that is not in the file falls back to the
//!   first tab.
//! - Runtime state (running, exit code) is not saved: a restored tab is idle
//!   until its shell is spawned again.

/// Which shell a terminal tab runs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum ShellKind {
    /// Windows PowerShell 5.x (`powershell.exe`).
    PowerShell,
    /// PowerShell 7+ (`pwsh.exe`).
    PowerShellCore,
    /// The classic Windows command processor (`cmd.exe`).
    CommandPrompt,
    /// A POSIX shell: `bash`, or `sh` treated as the same quoting family.
    Bash,
    /// The Z shell (`zsh`).
    Zsh,
    /// A Linux distribution through Windows Subsystem for Linux (`wsl.exe`).
    Wsl,
    /// The device shell reached through `adb shell`.
    Adb,
    /// Anything else; the caller supplies the program.
    #[default]
    Custom,
}

impl ShellKind {
    /// Human-readable name, used as the tab's default title.
    pub fn label(self) -> &'static str {
        match self {
            ShellKind::PowerShell => "PowerShell",
            ShellKind::PowerShellCore => "PowerShell 7",
            ShellKind::CommandPrompt => "Command Prompt",
            ShellKind::Bash => "Bash",
            ShellKind::Zsh => "Zsh",
            ShellKind::Wsl => "WSL",
            ShellKind::Adb => "ADB Shell",
            ShellKind::Custom => "Shell",
        }
    }

    /// Stable token used by the saved session format.
    pub fn token(self) -> &'static str {
        match self {
            ShellKind::PowerShell => "powershell",
            ShellKind::PowerShellCore => "pwsh",
            ShellKind::CommandPrompt => "cmd",
            ShellKind::Bash => "bash",
            ShellKind::Zsh => "zsh",
            ShellKind::Wsl => "wsl",
            ShellKind::Adb => "adb",
            ShellKind::Custom => "custom",
        }
    }

    /// Parse a [`token`](ShellKind::token); unknown tokens are `Custom`.
    ///
    /// Matching ignores ASCII case and surrounding whitespace so a hand-edited
    /// session file still loads.
    pub fn from_token(token: &str) -> ShellKind {
        match token.trim().to_ascii_lowercase().as_str() {
            "powershell" => ShellKind::PowerShell,
            "pwsh" => ShellKind::PowerShellCore,
            "cmd" => ShellKind::CommandPrompt,
            "bash" => ShellKind::Bash,
            "zsh" => ShellKind::Zsh,
            "wsl" => ShellKind::Wsl,
            "adb" => ShellKind::Adb,
            _ => ShellKind::Custom,
        }
    }

    /// Preferred executable for the preset, when it names one.
    pub fn program(self) -> Option<&'static str> {
        match self {
            ShellKind::PowerShell => Some("powershell.exe"),
            ShellKind::PowerShellCore => Some("pwsh.exe"),
            ShellKind::CommandPrompt => Some("cmd.exe"),
            ShellKind::Bash => Some("bash.exe"),
            ShellKind::Zsh => Some("zsh.exe"),
            ShellKind::Wsl => Some("wsl.exe"),
            ShellKind::Adb => Some("adb.exe"),
            ShellKind::Custom => None,
        }
    }

    /// Detect the shell from a program name or path.
    ///
    /// The last path component is matched case-insensitively after dropping a
    /// known executable extension, so `C:\Windows\System32\cmd.exe`, `cmd` and
    /// `CMD.EXE` are all [`ShellKind::CommandPrompt`]. `sh` maps to
    /// [`ShellKind::Bash`] because both follow POSIX quoting. Anything
    /// unrecognised, including an empty string, is [`ShellKind::Custom`].
    pub fn from_program(program: &str) -> ShellKind {
        let name = program.rsplit(['/', '\\']).next().unwrap_or("");
        let mut name = name.to_ascii_lowercase();
        for ext in [".exe", ".cmd", ".bat", ".com", ".ps1", ".sh"] {
            if name.ends_with(ext) {
                name.truncate(name.len() - ext.len());
                break;
            }
        }
        match name.as_str() {
            "powershell" | "powershell_ise" => ShellKind::PowerShell,
            "pwsh" => ShellKind::PowerShellCore,
            "cmd" => ShellKind::CommandPrompt,
            "bash" | "sh" | "git-bash" => ShellKind::Bash,
            "zsh" => ShellKind::Zsh,
            "wsl" => ShellKind::Wsl,
            "adb" => ShellKind::Adb,
            _ => ShellKind::Custom,
        }
    }

    /// Whether the shell follows POSIX quoting (`'...'`, `$VAR`).
    ///
    /// [`ShellKind::Wsl`] and [`ShellKind::Custom`] return false because the
    /// quoting rules depend on the program that ends up running.
    pub fn is_posix(self) -> bool {
        matches!(self, ShellKind::Bash | ShellKind::Zsh)
    }
}

/// One open terminal tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalTab {
    /// Stable identity, unique among the open tabs.
    pub id: u64,
    /// Tab title, sanitized and never empty.
    pub title: String,
    /// Shell the tab runs.
    pub shell: ShellKind,
    /// Directory the shell starts in, kept verbatim and never empty.
    pub working_dir: Option<String>,
    /// Whether the shell process is alive.
    pub running: bool,
    /// Exit code of the last finished process, cleared when it runs again.
    pub exit_code: Option<i32>,
}

impl TerminalTab {
    /// Compact label for the tab strip.
    ///
    /// ` *` marks a running shell and ` !` a finished one with a non-zero exit
    /// code, so the strip shows activity without opening a tooltip.
    pub fn label(&self) -> String {
        if self.running {
            format!("{} *", self.title)
        } else if matches!(self.exit_code, Some(code) if code != 0) {
            format!("{} !", self.title)
        } else {
            self.title.clone()
        }
    }

    /// Multi-line tooltip: title, shell, directory and state.
    pub fn tooltip(&self) -> String {
        let state = if self.running {
            "running".to_string()
        } else if let Some(code) = self.exit_code {
            format!("exited with code {code}")
        } else {
            "idle".to_string()
        };
        format!(
            "{}\nShell: {}\nDirectory: {}\nState: {}",
            self.title,
            self.shell.label(),
            self.working_dir.as_deref().unwrap_or("(none)"),
            state
        )
    }
}

/// The terminal tabs of one tool window.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TerminalTabs {
    tabs: Vec<TerminalTab>,
    active: Option<u64>,
    next_id: u64,
}

impl TerminalTabs {
    /// An empty tab strip.
    pub fn new() -> Self {
        Self {
            tabs: Vec::new(),
            active: None,
            next_id: 0,
        }
    }

    /// Open tabs, in strip order.
    pub fn tabs(&self) -> &[TerminalTab] {
        &self.tabs
    }

    /// Number of open tabs.
    pub fn len(&self) -> usize {
        self.tabs.len()
    }

    /// Whether no tab is open.
    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    /// Id of the active tab.
    pub fn active_id(&self) -> Option<u64> {
        self.active
    }

    /// Position of the active tab in the strip.
    pub fn active_index(&self) -> Option<usize> {
        self.active.and_then(|id| self.index_of(id))
    }

    /// The active tab.
    pub fn active_tab(&self) -> Option<&TerminalTab> {
        self.active.and_then(|id| self.tab(id))
    }

    /// A tab by id.
    pub fn tab(&self, id: u64) -> Option<&TerminalTab> {
        self.tabs.iter().find(|tab| tab.id == id)
    }

    /// Tab at `index` in strip order.
    pub fn tab_at(&self, index: usize) -> Option<&TerminalTab> {
        self.tabs.get(index)
    }

    /// Position of a tab in the strip.
    pub fn index_of(&self, id: u64) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.id == id)
    }

    /// Every tab id, in strip order.
    pub fn ids(&self) -> Vec<u64> {
        self.tabs.iter().map(|tab| tab.id).collect()
    }

    /// Every tab title, in strip order.
    pub fn titles(&self) -> Vec<&str> {
        self.tabs.iter().map(|tab| tab.title.as_str()).collect()
    }

    /// Open a tab for `shell`, make it active and return its id.
    ///
    /// The title is the shell's label, numbered when a tab with that label is
    /// already open (`PowerShell`, `PowerShell (2)`, ...). The tab starts idle:
    /// the caller marks it running once the shell process is spawned.
    pub fn open(&mut self, shell: ShellKind) -> u64 {
        self.open_in(shell, None)
    }

    /// Open a tab that starts in `working_dir`.
    ///
    /// An empty directory is the same as no directory.
    pub fn open_in(&mut self, shell: ShellKind, working_dir: Option<&str>) -> u64 {
        let title = self.unique_title(shell.label());
        self.push(shell, title, working_dir)
    }

    /// Open a tab with an explicit title.
    ///
    /// The title is sanitized ([`sanitize_title`]); when nothing is left the
    /// shell label is used instead. Explicit titles are not numbered, so the
    /// caller may pick a duplicate on purpose.
    pub fn open_titled(&mut self, shell: ShellKind, title: &str) -> u64 {
        let title = sanitize_title(title);
        let title = if title.is_empty() {
            self.unique_title(shell.label())
        } else {
            title
        };
        self.push(shell, title, None)
    }

    /// Append a tab, make it active and return its id.
    fn push(&mut self, shell: ShellKind, title: String, working_dir: Option<&str>) -> u64 {
        let id = self.fresh_id();
        self.tabs.push(TerminalTab {
            id,
            title,
            shell,
            working_dir: working_dir
                .filter(|dir| !dir.is_empty())
                .map(str::to_string),
            running: false,
            exit_code: None,
        });
        self.active = Some(id);
        id
    }

    /// Next unused id.
    ///
    /// Ids only grow during normal use; the probe only matters after a
    /// restored strip that already used `next_id`.
    fn fresh_id(&mut self) -> u64 {
        while self.index_of(self.next_id).is_some() {
            self.next_id = self.next_id.wrapping_add(1);
        }
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        id
    }

    /// Close one tab and return it.
    ///
    /// Closing the active tab activates the tab that took its place, or the
    /// previous one when it was last. Closing another tab leaves the active
    /// tab alone. Unknown ids return `None`.
    pub fn close(&mut self, id: u64) -> Option<TerminalTab> {
        let index = self.index_of(id)?;
        let closed = self.tabs.remove(index);
        if self.active == Some(id) {
            self.active = self
                .tabs
                .get(index)
                .or_else(|| self.tabs.last())
                .map(|tab| tab.id);
        }
        Some(closed)
    }

    /// Close the active tab.
    pub fn close_active(&mut self) -> Option<TerminalTab> {
        self.active.and_then(|id| self.close(id))
    }

    /// Close every tab except `id`, which becomes active.
    ///
    /// Returns the closed tabs in strip order. An unknown id closes nothing.
    pub fn close_others(&mut self, id: u64) -> Vec<TerminalTab> {
        if self.index_of(id).is_none() {
            return Vec::new();
        }
        let mut closed = Vec::new();
        let mut kept = Vec::new();
        for tab in std::mem::take(&mut self.tabs) {
            if tab.id == id {
                kept.push(tab);
            } else {
                closed.push(tab);
            }
        }
        self.tabs = kept;
        self.active = Some(id);
        closed
    }

    /// Close every tab and return them in strip order.
    pub fn close_all(&mut self) -> Vec<TerminalTab> {
        self.active = None;
        std::mem::take(&mut self.tabs)
    }

    /// Make a tab active. Unknown ids return false and change nothing.
    pub fn activate(&mut self, id: u64) -> bool {
        if self.index_of(id).is_none() {
            return false;
        }
        self.active = Some(id);
        true
    }

    /// Activate the tab at `index`. Out-of-range indices return false.
    pub fn activate_index(&mut self, index: usize) -> bool {
        let Some(tab) = self.tabs.get(index) else {
            return false;
        };
        let id = tab.id;
        self.active = Some(id);
        true
    }

    /// Activate the next tab, wrapping past the last one.
    pub fn next(&mut self) -> Option<u64> {
        self.cycle(true)
    }

    /// Activate the previous tab, wrapping before the first one.
    pub fn previous(&mut self) -> Option<u64> {
        self.cycle(false)
    }

    /// Step the active tab forward or backward with wrap-around.
    fn cycle(&mut self, forward: bool) -> Option<u64> {
        if self.tabs.is_empty() {
            return None;
        }
        let Some(index) = self.active_index() else {
            let id = self.tabs[0].id;
            self.active = Some(id);
            return Some(id);
        };
        let len = self.tabs.len();
        let index = if forward {
            (index + 1) % len
        } else {
            (index + len - 1) % len
        };
        let id = self.tabs[index].id;
        self.active = Some(id);
        Some(id)
    }

    /// Move a tab `delta` places along the strip, clamped to its ends.
    ///
    /// Returns false when the id is unknown or the tab cannot move (`delta`
    /// zero or already at the requested end). The active tab stays active
    /// because the active tab is tracked by id, not by position.
    pub fn move_tab(&mut self, id: u64, delta: isize) -> bool {
        let Some(index) = self.index_of(id) else {
            return false;
        };
        let last = self.tabs.len() as isize - 1;
        let target = (index as isize).saturating_add(delta).clamp(0, last) as usize;
        if target == index {
            return false;
        }
        let tab = self.tabs.remove(index);
        self.tabs.insert(target, tab);
        true
    }

    /// Rename a tab.
    ///
    /// The title is sanitized; an empty result is rejected, keeping the old
    /// title. Unknown ids return false.
    pub fn rename(&mut self, id: u64, title: &str) -> bool {
        let title = sanitize_title(title);
        if title.is_empty() {
            return false;
        }
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) else {
            return false;
        };
        tab.title = title;
        true
    }

    /// Change the shell a tab runs. Unknown ids return false.
    pub fn set_shell(&mut self, id: u64, shell: ShellKind) -> bool {
        match self.tab_mut(id) {
            Some(tab) => {
                tab.shell = shell;
                true
            }
            None => false,
        }
    }

    /// Set or clear a tab's starting directory. Unknown ids return false.
    ///
    /// An empty directory clears the field.
    pub fn set_working_dir(&mut self, id: u64, working_dir: Option<&str>) -> bool {
        match self.tab_mut(id) {
            Some(tab) => {
                tab.working_dir = working_dir
                    .filter(|dir| !dir.is_empty())
                    .map(str::to_string);
                true
            }
            None => false,
        }
    }

    /// Mark a tab's shell as running or stopped.
    ///
    /// Starting clears the previous exit code so a stale failure is not shown
    /// next to a live process. Unknown ids return false.
    pub fn set_running(&mut self, id: u64, running: bool) -> bool {
        match self.tab_mut(id) {
            Some(tab) => {
                tab.running = running;
                if running {
                    tab.exit_code = None;
                }
                true
            }
            None => false,
        }
    }

    /// Record that a tab's process finished with `exit_code`.
    pub fn finish(&mut self, id: u64, exit_code: i32) -> bool {
        match self.tab_mut(id) {
            Some(tab) => {
                tab.running = false;
                tab.exit_code = Some(exit_code);
                true
            }
            None => false,
        }
    }

    /// Mutable access for the setters.
    fn tab_mut(&mut self, id: u64) -> Option<&mut TerminalTab> {
        self.tabs.iter_mut().find(|tab| tab.id == id)
    }

    /// Number of tabs whose shell is running.
    pub fn running_count(&self) -> usize {
        self.tabs.iter().filter(|tab| tab.running).count()
    }

    /// Status line: `no terminal tabs`, `1 tab`, `3 tabs, 2 running`.
    pub fn summary(&self) -> String {
        let tabs = match self.tabs.len() {
            0 => return "no terminal tabs".to_string(),
            1 => "1 tab".to_string(),
            n => format!("{n} tabs"),
        };
        match self.running_count() {
            0 => tabs,
            running => format!("{tabs}, {running} running"),
        }
    }

    /// Label of one tab, or `None` for an unknown id.
    pub fn tab_label(&self, id: u64) -> Option<String> {
        self.tab(id).map(TerminalTab::label)
    }

    /// Tooltip of one tab, or `None` for an unknown id.
    pub fn tooltip(&self, id: u64) -> Option<String> {
        self.tab(id).map(TerminalTab::tooltip)
    }

    /// Title for a new tab: `base`, numbered `(2)`, `(3)`, ... while taken.
    fn unique_title(&self, base: &str) -> String {
        if !self.tabs.iter().any(|tab| tab.title == base) {
            return base.to_string();
        }
        let mut n = 2;
        loop {
            let candidate = format!("{base} ({n})");
            if !self.tabs.iter().any(|tab| tab.title == candidate) {
                return candidate;
            }
            n += 1;
        }
    }

    /// Saved form of the strip, documented in the module header.
    pub fn to_text(&self) -> String {
        let mut out = String::from("terminal-tabs 1\n");
        for tab in &self.tabs {
            out.push_str(&format!(
                "tab id={} shell={} title={}",
                tab.id,
                tab.shell.token(),
                quote(&tab.title)
            ));
            if let Some(dir) = &tab.working_dir {
                out.push_str(&format!(" dir={}", quote(dir)));
            }
            out.push('\n');
        }
        if let Some(active) = self.active {
            out.push_str(&format!("active {active}\n"));
        }
        out
    }

    /// Rebuild a strip from [`to_text`](TerminalTabs::to_text) output.
    ///
    /// Malformed lines are skipped and runtime state starts idle, as
    /// documented in the module header.
    pub fn from_text(text: &str) -> Self {
        let mut tabs = TerminalTabs::new();
        let mut active = None;
        let mut max_id: Option<u64> = None;
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let split = line.find(|c: char| c.is_whitespace()).unwrap_or(line.len());
            let (record, rest) = (&line[..split], line[split..].trim_start());
            match record {
                "active" => {
                    let value = rest.trim().trim_start_matches('=').trim();
                    if let Ok(id) = value.parse::<u64>() {
                        active = Some(id);
                    }
                }
                "tab" => {
                    if let Some(tab) = parse_tab(rest, &tabs) {
                        max_id = Some(max_id.map_or(tab.id, |max| max.max(tab.id)));
                        tabs.tabs.push(tab);
                    }
                }
                _ => {}
            }
        }
        tabs.next_id = max_id.map_or(0, |id| id.wrapping_add(1));
        tabs.active = active
            .filter(|id| tabs.index_of(*id).is_some())
            .or_else(|| tabs.tabs.first().map(|tab| tab.id));
        tabs
    }
}

/// Parse one `tab` record body, rejecting duplicates and lines without an id.
fn parse_tab(text: &str, existing: &TerminalTabs) -> Option<TerminalTab> {
    let mut id: Option<u64> = None;
    let mut shell = ShellKind::Custom;
    let mut title = String::new();
    let mut working_dir: Option<String> = None;
    for (key, value) in parse_fields(text) {
        match key.as_str() {
            "id" => id = value.parse::<u64>().ok(),
            "shell" => shell = ShellKind::from_token(&value),
            "title" => title = value,
            "dir" | "directory" => {
                working_dir = if value.is_empty() || value == "-" {
                    None
                } else {
                    Some(value)
                };
            }
            _ => {}
        }
    }
    let id = id?;
    if existing.index_of(id).is_some() {
        return None;
    }
    let title = sanitize_title(&title);
    let title = if title.is_empty() {
        existing.unique_title(shell.label())
    } else {
        title
    };
    Some(TerminalTab {
        id,
        title,
        shell,
        working_dir,
        running: false,
        exit_code: None,
    })
}

/// Tab title with control characters removed and whitespace runs collapsed.
///
/// A terminal title can arrive from the shell with stray control bytes; the
/// tab strip shows one clean line. Printable text is kept verbatim, including
/// non-ASCII characters.
pub fn sanitize_title(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut pending_space = false;
    for ch in raw.chars() {
        if ch.is_whitespace() {
            pending_space = !out.is_empty();
        } else if !ch.is_control() {
            if pending_space {
                out.push(' ');
                pending_space = false;
            }
            out.push(ch);
        }
    }
    out
}

/// Split a record body into `key=value` fields.
///
/// Values are either double-quoted (with `\\`, `\"`, `\n`, `\t` and `\r`
/// escapes) or bare words that end at whitespace. A bare word without `=` is
/// kept as a flag with an empty value, unknown characters are skipped, and an
/// unterminated quote simply runs to the end of the line.
fn parse_fields(text: &str) -> Vec<(String, String)> {
    let mut fields = Vec::new();
    let mut chars = text.chars().peekable();
    loop {
        while matches!(chars.peek(), Some(c) if c.is_whitespace()) {
            chars.next();
        }
        if chars.peek().is_none() {
            break;
        }
        let mut key = String::new();
        while let Some(&c) = chars.peek() {
            if c == '=' || c.is_whitespace() {
                break;
            }
            key.push(c);
            chars.next();
        }
        if chars.peek() == Some(&'=') {
            chars.next();
            fields.push((key, read_value(&mut chars)));
        } else if !key.is_empty() {
            fields.push((key, String::new()));
        } else {
            // Neither a key nor whitespace: skip one character so the loop
            // always makes progress.
            chars.next();
        }
    }
    fields
}

/// Read one field value: quoted with escapes, or a bare word.
fn read_value(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> String {
    let mut value = String::new();
    if chars.peek() == Some(&'"') {
        chars.next();
        while let Some(c) = chars.next() {
            match c {
                '"' => break,
                '\\' => match chars.next() {
                    Some('n') => value.push('\n'),
                    Some('t') => value.push('\t'),
                    Some('r') => value.push('\r'),
                    Some('"') => value.push('"'),
                    Some('\\') => value.push('\\'),
                    Some(other) => {
                        value.push('\\');
                        value.push(other);
                    }
                    None => value.push('\\'),
                },
                other => value.push(other),
            }
        }
    } else {
        while let Some(&c) = chars.peek() {
            if c.is_whitespace() {
                break;
            }
            value.push(c);
            chars.next();
        }
    }
    value
}

/// Quote one field value, escaping the characters the reader understands.
fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strip() -> TerminalTabs {
        TerminalTabs::new()
    }

    #[test]
    fn new_strip_is_empty() {
        let tabs = strip();
        assert!(tabs.is_empty());
        assert_eq!(tabs.len(), 0);
        assert_eq!(tabs.active_id(), None);
        assert_eq!(tabs.active_tab(), None);
        assert_eq!(tabs.active_index(), None);
        assert_eq!(tabs.summary(), "no terminal tabs");
        assert_eq!(tabs.ids(), Vec::<u64>::new());
    }

    #[test]
    fn open_activates_and_numbers_repeated_titles() {
        let mut tabs = strip();
        let first = tabs.open(ShellKind::PowerShell);
        let second = tabs.open(ShellKind::PowerShell);
        let bash = tabs.open(ShellKind::Bash);

        assert_eq!((first, second, bash), (0, 1, 2));
        assert_eq!(
            tabs.titles(),
            vec!["PowerShell", "PowerShell (2)", "Bash"]
        );
        assert_eq!(tabs.active_id(), Some(bash));
        assert_eq!(tabs.len(), 3);
    }

    #[test]
    fn ids_are_never_reused() {
        let mut tabs = strip();
        let first = tabs.open(ShellKind::Bash);
        tabs.close(first);
        let second = tabs.open(ShellKind::Bash);
        assert_eq!(second, first + 1);
    }

    #[test]
    fn closing_the_active_tab_selects_the_one_that_took_its_place() {
        let mut tabs = strip();
        let a = tabs.open(ShellKind::Bash);
        let b = tabs.open(ShellKind::Bash);
        let c = tabs.open(ShellKind::Bash);
        tabs.activate(b);
        let closed = tabs.close(b).unwrap();
        assert_eq!(closed.id, b);
        assert_eq!(tabs.active_id(), Some(c));
        assert_eq!(tabs.ids(), vec![a, c]);
    }

    #[test]
    fn closing_the_last_active_tab_selects_the_previous_one() {
        let mut tabs = strip();
        let a = tabs.open(ShellKind::Bash);
        let b = tabs.open(ShellKind::Bash);
        tabs.close(b);
        assert_eq!(tabs.active_id(), Some(a));
    }

    #[test]
    fn closing_another_tab_keeps_the_active_one() {
        let mut tabs = strip();
        let a = tabs.open(ShellKind::Bash);
        let b = tabs.open(ShellKind::Bash);
        tabs.activate(b);
        tabs.close(a);
        assert_eq!(tabs.active_id(), Some(b));
    }

    #[test]
    fn closing_the_only_tab_leaves_no_active_tab() {
        let mut tabs = strip();
        let only = tabs.open(ShellKind::Adb);
        assert!(tabs.close(only).is_some());
        assert!(tabs.is_empty());
        assert_eq!(tabs.active_id(), None);
        assert_eq!(tabs.close(only), None);
    }

    #[test]
    fn next_and_previous_wrap_around() {
        let mut tabs = strip();
        let a = tabs.open(ShellKind::Bash);
        let b = tabs.open(ShellKind::Bash);
        let c = tabs.open(ShellKind::Bash);
        assert_eq!(tabs.next(), Some(a));
        assert_eq!(tabs.next(), Some(b));
        assert_eq!(tabs.previous(), Some(a));
        assert_eq!(tabs.previous(), Some(c));
        assert_eq!(tabs.active_id(), Some(c));
    }

    #[test]
    fn a_single_tab_stays_active_when_cycling() {
        let mut tabs = strip();
        let only = tabs.open(ShellKind::Bash);
        assert_eq!(tabs.next(), Some(only));
        assert_eq!(tabs.previous(), Some(only));
        assert_eq!(tabs.active_id(), Some(only));
    }

    #[test]
    fn moving_a_tab_reorders_the_strip() {
        let mut tabs = strip();
        let a = tabs.open(ShellKind::Bash);
        let b = tabs.open(ShellKind::Bash);
        let c = tabs.open(ShellKind::Bash);
        tabs.activate(a);
        assert!(tabs.move_tab(a, 1));
        assert_eq!(tabs.ids(), vec![b, a, c]);
        assert_eq!(tabs.active_id(), Some(a));
        // Clamped at the end.
        assert!(tabs.move_tab(a, 5));
        assert_eq!(tabs.ids(), vec![b, c, a]);
        // Already at the end: nothing to do.
        assert!(!tabs.move_tab(a, 1));
    }

    #[test]
    fn moving_an_unknown_tab_is_rejected() {
        let mut tabs = strip();
        tabs.open(ShellKind::Bash);
        assert!(!tabs.move_tab(99, 1));
        assert!(!tabs.move_tab(0, 0));
    }

    #[test]
    fn activating_an_unknown_tab_changes_nothing() {
        let mut tabs = strip();
        let a = tabs.open(ShellKind::Bash);
        let b = tabs.open(ShellKind::Bash);
        assert!(!tabs.activate(42));
        assert_eq!(tabs.active_id(), Some(b));
        assert!(tabs.activate(a));
        assert_eq!(tabs.active_id(), Some(a));
    }

    #[test]
    fn activate_index_selects_by_position() {
        let mut tabs = strip();
        let a = tabs.open(ShellKind::Bash);
        tabs.open(ShellKind::Bash);
        assert!(tabs.activate_index(0));
        assert_eq!(tabs.active_id(), Some(a));
        assert!(!tabs.activate_index(9));
        assert_eq!(tabs.active_id(), Some(a));
    }

    #[test]
    fn renaming_sanitizes_and_rejects_blank_titles() {
        let mut tabs = strip();
        let id = tabs.open(ShellKind::Bash);
        assert!(tabs.rename(id, "  build\tlog  "));
        assert_eq!(tabs.tab(id).unwrap().title, "build log");
        assert!(!tabs.rename(id, " \t\n "));
        assert_eq!(tabs.tab(id).unwrap().title, "build log");
        assert!(!tabs.rename(99, "x"));
    }

    #[test]
    fn explicit_titles_are_sanitized_and_may_repeat() {
        let mut tabs = strip();
        let first = tabs.open_titled(ShellKind::Custom, "  dev server ");
        let second = tabs.open_titled(ShellKind::Custom, "dev server");
        assert_eq!(tabs.tab(first).unwrap().title, "dev server");
        assert_eq!(tabs.tab(second).unwrap().title, "dev server");
        // Nothing usable in the title: the shell label is used instead.
        let fallback = tabs.open_titled(ShellKind::Adb, "\u{1b}\u{7}");
        assert_eq!(tabs.tab(fallback).unwrap().title, "ADB Shell");
    }

    #[test]
    fn running_state_and_exit_code_track_each_other() {
        let mut tabs = strip();
        let id = tabs.open(ShellKind::Bash);
        assert!(tabs.set_running(id, true));
        assert!(tabs.finish(id, 2));
        let tab = tabs.tab(id).unwrap();
        assert!(!tab.running);
        assert_eq!(tab.exit_code, Some(2));
        // Starting again clears the stale failure.
        assert!(tabs.set_running(id, true));
        assert_eq!(tabs.tab(id).unwrap().exit_code, None);
        assert!(!tabs.finish(99, 0));
        assert!(!tabs.set_running(99, true));
    }

    #[test]
    fn summary_counts_tabs_and_running_shells() {
        let mut tabs = strip();
        assert_eq!(tabs.summary(), "no terminal tabs");
        let a = tabs.open(ShellKind::Bash);
        assert_eq!(tabs.summary(), "1 tab");
        tabs.set_running(a, true);
        assert_eq!(tabs.summary(), "1 tab, 1 running");
        let b = tabs.open(ShellKind::PowerShell);
        assert_eq!(tabs.summary(), "2 tabs, 1 running");
        tabs.set_running(b, true);
        assert_eq!(tabs.summary(), "2 tabs, 2 running");
        tabs.finish(a, 0);
        assert_eq!(tabs.summary(), "2 tabs, 1 running");
    }

    #[test]
    fn working_directory_is_kept_per_tab() {
        let mut tabs = strip();
        let id = tabs.open_in(ShellKind::Bash, Some("D:/proj/app"));
        assert_eq!(
            tabs.tab(id).unwrap().working_dir.as_deref(),
            Some("D:/proj/app")
        );
        assert!(tabs.set_working_dir(id, None));
        assert_eq!(tabs.tab(id).unwrap().working_dir, None);
        // An empty directory is the same as none.
        tabs.set_working_dir(id, Some(""));
        assert_eq!(tabs.tab(id).unwrap().working_dir, None);
        assert!(!tabs.set_working_dir(99, Some("x")));
    }

    #[test]
    fn shell_can_be_changed_later() {
        let mut tabs = strip();
        let id = tabs.open(ShellKind::Bash);
        assert!(tabs.set_shell(id, ShellKind::Wsl));
        assert_eq!(tabs.tab(id).unwrap().shell, ShellKind::Wsl);
        assert!(!tabs.set_shell(99, ShellKind::Wsl));
    }

    #[test]
    fn close_others_keeps_one_tab() {
        let mut tabs = strip();
        let a = tabs.open(ShellKind::Bash);
        let b = tabs.open(ShellKind::Bash);
        let c = tabs.open(ShellKind::Bash);
        let closed = tabs.close_others(b);
        assert_eq!(
            closed.iter().map(|tab| tab.id).collect::<Vec<_>>(),
            vec![a, c]
        );
        assert_eq!(tabs.ids(), vec![b]);
        assert_eq!(tabs.active_id(), Some(b));
        // An unknown id closes nothing.
        assert!(tabs.close_others(99).is_empty());
        assert_eq!(tabs.len(), 1);
    }

    #[test]
    fn close_all_returns_every_tab() {
        let mut tabs = strip();
        tabs.open(ShellKind::Bash);
        tabs.open(ShellKind::Adb);
        let closed = tabs.close_all();
        assert_eq!(closed.len(), 2);
        assert!(tabs.is_empty());
        assert_eq!(tabs.active_id(), None);
    }

    #[test]
    fn tooltip_names_shell_directory_and_state() {
        let mut tabs = strip();
        let id = tabs.open_in(ShellKind::PowerShellCore, Some("D:/proj"));
        assert_eq!(
            tabs.tooltip(id).unwrap(),
            "PowerShell 7\nShell: PowerShell 7\nDirectory: D:/proj\nState: idle"
        );
        tabs.set_running(id, true);
        assert!(tabs.tooltip(id).unwrap().ends_with("State: running"));
        tabs.finish(id, 1);
        assert!(tabs
            .tooltip(id)
            .unwrap()
            .ends_with("State: exited with code 1"));
    }

    #[test]
    fn label_marks_activity_and_failure() {
        let mut tabs = strip();
        let id = tabs.open(ShellKind::Bash);
        assert_eq!(tabs.tab_label(id), Some("Bash".to_string()));
        tabs.set_running(id, true);
        assert_eq!(tabs.tab_label(id), Some("Bash *".to_string()));
        tabs.finish(id, 0);
        assert_eq!(tabs.tab_label(id), Some("Bash".to_string()));
        tabs.set_running(id, true);
        tabs.finish(id, 127);
        assert_eq!(tabs.tab_label(id), Some("Bash !".to_string()));
    }

    #[test]
    fn sanitize_title_drops_controls_and_collapses_spaces() {
        assert_eq!(sanitize_title("  a\tb\n c \u{1b} "), "a b c");
        assert_eq!(sanitize_title(""), "");
        assert_eq!(sanitize_title("\u{0}\u{7}"), "");
        assert_eq!(sanitize_title("构建 → 测试"), "构建 → 测试");
    }

    #[test]
    fn shell_detection_reads_program_paths() {
        assert_eq!(
            ShellKind::from_program(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"),
            ShellKind::PowerShell
        );
        assert_eq!(ShellKind::from_program("pwsh"), ShellKind::PowerShellCore);
        assert_eq!(
            ShellKind::from_program("C:/Program Files/PowerShell/7/pwsh.EXE"),
            ShellKind::PowerShellCore
        );
        assert_eq!(ShellKind::from_program("cmd.exe"), ShellKind::CommandPrompt);
        assert_eq!(ShellKind::from_program("/bin/bash"), ShellKind::Bash);
        assert_eq!(ShellKind::from_program("sh"), ShellKind::Bash);
        assert_eq!(ShellKind::from_program("zsh"), ShellKind::Zsh);
        assert_eq!(ShellKind::from_program("wsl.exe"), ShellKind::Wsl);
        assert_eq!(ShellKind::from_program("adb.exe"), ShellKind::Adb);
        assert_eq!(ShellKind::from_program(""), ShellKind::Custom);
        assert_eq!(ShellKind::from_program(r"D:\tools\weird.exe"), ShellKind::Custom);
    }

    #[test]
    fn every_named_shell_round_trips_through_its_program() {
        for shell in [
            ShellKind::PowerShell,
            ShellKind::PowerShellCore,
            ShellKind::CommandPrompt,
            ShellKind::Bash,
            ShellKind::Zsh,
            ShellKind::Wsl,
            ShellKind::Adb,
        ] {
            let program = shell.program().unwrap();
            assert_eq!(ShellKind::from_program(program), shell);
        }
        assert_eq!(ShellKind::Custom.program(), None);
    }

    #[test]
    fn shell_tokens_round_trip() {
        for shell in [
            ShellKind::PowerShell,
            ShellKind::PowerShellCore,
            ShellKind::CommandPrompt,
            ShellKind::Bash,
            ShellKind::Zsh,
            ShellKind::Wsl,
            ShellKind::Adb,
            ShellKind::Custom,
        ] {
            assert_eq!(ShellKind::from_token(shell.token()), shell);
        }
        assert_eq!(ShellKind::from_token(" BASH "), ShellKind::Bash);
        assert_eq!(ShellKind::from_token("frobnitz"), ShellKind::Custom);
    }

    #[test]
    fn shell_labels_are_distinct() {
        let kinds = [
            ShellKind::PowerShell,
            ShellKind::PowerShellCore,
            ShellKind::CommandPrompt,
            ShellKind::Bash,
            ShellKind::Zsh,
            ShellKind::Wsl,
            ShellKind::Adb,
            ShellKind::Custom,
        ];
        let mut labels: Vec<&str> = kinds.iter().map(|kind| kind.label()).collect();
        labels.sort_unstable();
        labels.dedup();
        assert_eq!(labels.len(), kinds.len());
    }

    #[test]
    fn text_round_trips_an_idle_strip() {
        let mut tabs = strip();
        tabs.open_in(ShellKind::PowerShell, Some("D:/proj"));
        let second = tabs.open_titled(ShellKind::Bash, "say \"hi\"");
        tabs.set_working_dir(second, Some("D:\\work\napp"));
        let text = tabs.to_text();
        assert!(text.starts_with("terminal-tabs 1\n"));
        assert!(text.contains("active 1"));
        assert_eq!(TerminalTabs::from_text(&text), tabs);
    }

    #[test]
    fn restore_brings_tabs_back_idle() {
        let mut tabs = strip();
        let id = tabs.open(ShellKind::Bash);
        tabs.set_running(id, true);
        let restored = TerminalTabs::from_text(&tabs.to_text());
        let tab = restored.tab(id).unwrap();
        assert!(!tab.running);
        assert_eq!(tab.exit_code, None);
        assert_eq!(restored.active_id(), Some(id));
    }

    #[test]
    fn restore_falls_back_when_active_is_missing() {
        let tabs = TerminalTabs::from_text("tab id=7 shell=bash\nactive 99");
        assert_eq!(tabs.active_id(), Some(7));
        let tabs = TerminalTabs::from_text("active=3");
        assert_eq!(tabs.active_id(), None);
    }

    #[test]
    fn unknown_shell_tokens_load_as_custom() {
        let tabs = TerminalTabs::from_text("tab id=1 shell=frobnitz title=x");
        assert_eq!(tabs.tab(1).unwrap().shell, ShellKind::Custom);
    }

    #[test]
    fn malformed_strip_text_never_panics() {
        let cases = [
            "",
            "terminal-tabs 1",
            "tab",
            "tab id=",
            "tab id=abc title=x",
            "tab id=1",
            "tab id=1 shell=",
            "tab id=1 title=\"unterminated",
            "tab id=1 title=a\\",
            "tab id=1 title=\"a\\\"",
            "tab id=1 id=2 title=dup",
            "tab id=1 shell=bash\n tab id=1 shell=zsh",
            "active",
            "active=",
            "active=notanumber",
            "active 999",
            "\u{0}\u{1}",
            "tab id=18446744073709551615 shell=adb",
            "tab id=1 title=\"\\q\"",
            "tab id=1 title=构建 shell=unknown",
        ];
        for case in cases {
            let tabs = TerminalTabs::from_text(case);
            // Every restored strip is internally consistent.
            assert_eq!(tabs.is_empty(), tabs.active_id().is_none());
            if let Some(id) = tabs.active_id() {
                assert!(tabs.tab(id).is_some());
            }
        }
        // A duplicate id keeps the first record.
        let tabs = TerminalTabs::from_text("tab id=1 shell=bash title=One\ntab id=1 shell=zsh title=Two");
        assert_eq!(tabs.titles(), vec!["One"]);
        assert_eq!(tabs.tab(1).unwrap().shell, ShellKind::Bash);
    }

    #[test]
    fn unknown_ids_are_harmless_everywhere() {
        let mut tabs = strip();
        let missing = u64::MAX;
        assert_eq!(tabs.close(missing), None);
        assert!(!tabs.activate(missing));
        assert!(!tabs.rename(missing, "x"));
        assert!(!tabs.set_shell(missing, ShellKind::Bash));
        assert!(!tabs.set_running(missing, true));
        assert!(!tabs.finish(missing, 0));
        assert!(!tabs.move_tab(missing, 1));
        assert_eq!(tabs.tab(missing), None);
        assert_eq!(tabs.tab_at(usize::MAX), None);
        assert_eq!(tabs.index_of(missing), None);
        assert_eq!(tabs.tab_label(missing), None);
        assert_eq!(tabs.tooltip(missing), None);
        assert_eq!(tabs.active_id(), None);
    }

    #[test]
    fn default_strip_matches_new() {
        assert_eq!(TerminalTabs::default(), TerminalTabs::new());
        assert_eq!(ShellKind::default(), ShellKind::Custom);
    }
}
