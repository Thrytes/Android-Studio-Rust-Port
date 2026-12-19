//! Dependent breakpoints (catalog RS-606).
//!
//! In a debugger, a *dependent* breakpoint stays out of the way until another
//! breakpoint has fired. The classic use is a helper called from everywhere:
//! the user sets a normal breakpoint in the caller and makes the helper's
//! breakpoint depend on it, so the first hundred unrelated calls run through
//! and only the call reached from that caller stops.
//!
//! # Model
//!
//! Every breakpoint has an `id`, a source location and an optional master it
//! depends on. A breakpoint with no master is a *root* and is armed from the
//! start. A dependent breakpoint is armed only after its master has
//! *suspended*. Arming propagates one level per suspended hit, so a chain
//! `C after B after A` needs A to stop first, then B, before C can stop.
//!
//! A hit on a breakpoint that is not armed yet is ignored - that is exactly
//! the "earlier call runs through" behaviour. A disabled breakpoint never
//! suspends, so it never arms its dependents either. Arming is session state:
//! [`Engine::reset`] puts every dependent back to waiting.
//!
//! # Config format
//!
//! A breakpoint list is line-oriented text. Blank lines and lines starting
//! with `#` are comments. Every other line is:
//!
//! ```text
//! <id> <path>:<line> [after <master-id>] [off]
//! ```
//!
//! * `<id>` is a positive integer, unique in the list.
//! * `<path>:<line>` ends at the last `:<digits>` marker, so a Windows drive
//!   colon (`C:\proj\Main.kt:12`) and paths containing spaces both work.
//! * `after <master-id>` makes the breakpoint dependent on that id.
//! * `off` starts the breakpoint disabled; the default is enabled.
//!
//! ```text
//! # Session for the login regression.
//! 1  app/src/main/java/com/example/LoginViewModel.kt:88
//! 2  app/src/main/java/com/example/AuthRepository.kt:118 after 1
//! 3  app/src/main/java/com/example/AuthRepository.kt:140 after 2
//! 4  app/src/main/java/com/example/LegacyAuth.kt:7 off
//! ```
//!
//! Malformed lines are reported with their 1-based line number; nothing here
//! panics on arbitrary input. Everything is `std` only and this file compiles
//! as its own crate root.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// One configured breakpoint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BreakpointSpec {
    /// Positive, unique id used by `after` references.
    pub id: u32,
    /// Source path exactly as the user wrote it (a Windows path keeps its
    /// backslashes and drive colon).
    pub path: String,
    /// 1-based source line.
    pub line: usize,
    /// Master breakpoint that must suspend before this one is armed.
    pub depends_on: Option<u32>,
    /// Whether the breakpoint is enabled at all. A disabled one never stops
    /// and never arms its dependents.
    pub enabled: bool,
}

impl BreakpointSpec {
    /// A plain enabled breakpoint at `path:line`.
    pub fn new(id: u32, path: impl Into<String>, line: usize) -> BreakpointSpec {
        BreakpointSpec {
            id,
            path: path.into(),
            line,
            depends_on: None,
            enabled: true,
        }
    }

    /// Make this breakpoint dependent on `master`.
    pub fn after(mut self, master: u32) -> BreakpointSpec {
        self.depends_on = Some(master);
        self
    }

    /// Start this breakpoint disabled.
    pub fn disabled(mut self) -> BreakpointSpec {
        self.enabled = false;
        self
    }

    /// `path:line` as shown in the breakpoint list.
    pub fn location(&self) -> String {
        format!("{}:{}", self.path, self.line)
    }

    /// Parse one config line (`<id> <path>:<line> [after <id>] [off]`).
    ///
    /// Surrounding whitespace is ignored. The error is a human-readable
    /// message; [`Engine::from_config`] adds the line number.
    pub fn parse(line: &str) -> Result<BreakpointSpec, String> {
        let text = line.trim();
        if text.is_empty() {
            return Err("empty breakpoint line".to_string());
        }
        let (id_text, tail) = text
            .split_once(char::is_whitespace)
            .ok_or_else(|| "expected `<id> <path>:<line>`".to_string())?;
        let id: u32 = id_text
            .parse()
            .map_err(|_| format!("invalid breakpoint id `{id_text}`"))?;
        if id == 0 {
            return Err("breakpoint id must be greater than zero".to_string());
        }

        let (path, line, directives) = split_location(tail.trim())
            .ok_or_else(|| "expected a `path:line` location".to_string())?;
        if path.is_empty() {
            return Err("breakpoint path is empty".to_string());
        }
        if line == 0 {
            return Err("breakpoint line must be greater than zero".to_string());
        }

        let mut spec = BreakpointSpec::new(id, path, line);
        let mut expect_master = false;
        for token in directives.split_whitespace() {
            if expect_master {
                let master: u32 = token
                    .parse()
                    .map_err(|_| format!("invalid master id `{token}`"))?;
                if master == 0 {
                    return Err("master id must be greater than zero".to_string());
                }
                if spec.depends_on.replace(master).is_some() {
                    return Err("`after` given more than once".to_string());
                }
                expect_master = false;
            } else {
                match token {
                    "after" => expect_master = true,
                    "off" => spec.enabled = false,
                    other => return Err(format!("unknown directive `{other}`")),
                }
            }
        }
        if expect_master {
            return Err("`after` needs a master id".to_string());
        }
        Ok(spec)
    }
}

/// Find the last `:<digits>` marker in `text`, returning the path before it,
/// the number and the directives after it.
///
/// The marker must end at whitespace or at the end of the text, so the colon
/// of a Windows drive prefix is not mistaken for a line number.
fn split_location(text: &str) -> Option<(&str, usize, &str)> {
    let bytes = text.as_bytes();
    let mut marker = None;
    for colon in 0..bytes.len() {
        if bytes[colon] != b':' {
            continue;
        }
        let mut end = colon + 1;
        while end < bytes.len() && bytes[end].is_ascii_digit() {
            end += 1;
        }
        if end > colon + 1 && (end == bytes.len() || bytes[end].is_ascii_whitespace()) {
            marker = Some((colon, end));
        }
    }
    let (colon, end) = marker?;
    let line = text[colon + 1..end].parse().ok()?;
    Some((text[..colon].trim(), line, text[end..].trim()))
}

/// A config line that could not be used, with its 1-based line number.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigError {
    pub line: usize,
    pub message: String,
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.line == 0 {
            write!(f, "{}", self.message)
        } else {
            write!(f, "line {}: {}", self.line, self.message)
        }
    }
}

/// Why a set of breakpoints cannot be wired together.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DependencyError {
    /// Two breakpoints share an id.
    DuplicateId(u32),
    /// A breakpoint names a master that is not in the list.
    UnknownMaster { id: u32, master: u32 },
    /// A breakpoint depends on itself.
    SelfDependency(u32),
    /// Dependencies form a cycle; the ids are sorted.
    Cycle(Vec<u32>),
}

impl fmt::Display for DependencyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DependencyError::DuplicateId(id) => {
                write!(f, "duplicate breakpoint id {id}")
            }
            DependencyError::UnknownMaster { id, master } => write!(
                f,
                "breakpoint {id} depends on unknown breakpoint {master}"
            ),
            DependencyError::SelfDependency(id) => {
                write!(f, "breakpoint {id} depends on itself")
            }
            DependencyError::Cycle(ids) => {
                let mut path = ids.iter().map(u32::to_string).collect::<Vec<_>>();
                if let Some(first) = ids.first() {
                    path.push(first.to_string());
                }
                write!(f, "breakpoint dependency cycle: {}", path.join(" -> "))
            }
        }
    }
}

/// What one breakpoint hit means for the debugger.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HitDecision {
    /// The breakpoint is armed: suspend and arm these dependents.
    Suspend { id: u32, newly_armed: Vec<u32> },
    /// Not armed yet; the hit runs through. `master` is the direct
    /// dependency whose suspension is still missing.
    NotArmed { id: u32, master: Option<u32> },
    /// The breakpoint is disabled, so it neither stops nor arms anything.
    Disabled { id: u32 },
    /// No breakpoint with that id is configured.
    Unknown { id: u32 },
}

impl HitDecision {
    /// True only for [`HitDecision::Suspend`].
    pub fn suspends(&self) -> bool {
        matches!(self, HitDecision::Suspend { .. })
    }

    /// The breakpoint id the decision is about.
    pub fn id(&self) -> u32 {
        match self {
            HitDecision::Suspend { id, .. }
            | HitDecision::NotArmed { id, .. }
            | HitDecision::Disabled { id }
            | HitDecision::Unknown { id } => *id,
        }
    }
}

impl fmt::Display for HitDecision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HitDecision::Suspend { id, newly_armed } => {
                if newly_armed.is_empty() {
                    write!(f, "breakpoint {id}: suspend")
                } else {
                    let armed = newly_armed
                        .iter()
                        .map(u32::to_string)
                        .collect::<Vec<_>>()
                        .join(", ");
                    write!(f, "breakpoint {id}: suspend, armed {armed}")
                }
            }
            HitDecision::NotArmed { id, master } => match master {
                Some(master) => write!(f, "breakpoint {id}: runs through, waiting for {master}"),
                None => write!(f, "breakpoint {id}: runs through"),
            },
            HitDecision::Disabled { id } => write!(f, "breakpoint {id}: disabled"),
            HitDecision::Unknown { id } => write!(f, "breakpoint {id}: not configured"),
        }
    }
}

/// Breakpoint list plus the arming state of one debug session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Engine {
    specs: BTreeMap<u32, BreakpointSpec>,
    armed: BTreeSet<u32>,
    hits: BTreeMap<u32, u64>,
}

impl Engine {
    /// Wire a breakpoint list together, rejecting duplicate ids, unknown
    /// masters, self-dependencies and cycles. Roots start armed.
    pub fn new(specs: Vec<BreakpointSpec>) -> Result<Engine, DependencyError> {
        let mut map = BTreeMap::new();
        for spec in specs {
            let id = spec.id;
            if spec.depends_on == Some(id) {
                return Err(DependencyError::SelfDependency(id));
            }
            if map.insert(id, spec).is_some() {
                return Err(DependencyError::DuplicateId(id));
            }
        }
        for spec in map.values() {
            if let Some(master) = spec.depends_on {
                if !map.contains_key(&master) {
                    return Err(DependencyError::UnknownMaster {
                        id: spec.id,
                        master,
                    });
                }
            }
        }
        // Walk every master chain; a repeated node is a cycle.
        for &start in map.keys() {
            let mut seen = BTreeSet::new();
            let mut current = start;
            loop {
                if !seen.insert(current) {
                    let mut cycle = vec![current];
                    let mut next = map[&current].depends_on.unwrap_or(current);
                    while next != current {
                        cycle.push(next);
                        next = map[&next].depends_on.unwrap_or(current);
                    }
                    cycle.sort_unstable();
                    return Err(DependencyError::Cycle(cycle));
                }
                match map.get(&current).and_then(|spec| spec.depends_on) {
                    Some(master) => current = master,
                    None => break,
                }
            }
        }
        let armed = map
            .values()
            .filter(|spec| spec.depends_on.is_none())
            .map(|spec| spec.id)
            .collect();
        Ok(Engine {
            specs: map,
            armed,
            hits: BTreeMap::new(),
        })
    }

    /// Parse a whole config text and build its engine.
    ///
    /// The first unusable line (or dependency error) is reported with its
    /// 1-based line number. A UTF-8 BOM and CRLF endings are accepted.
    pub fn from_config(text: &str) -> Result<Engine, ConfigError> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut specs = Vec::new();
        let mut lines: BTreeMap<u32, usize> = BTreeMap::new();
        for (index, raw) in text.lines().enumerate() {
            let number = index + 1;
            let trimmed = raw.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let spec = BreakpointSpec::parse(trimmed).map_err(|message| ConfigError {
                line: number,
                message,
            })?;
            if let Some(&first) = lines.get(&spec.id) {
                return Err(ConfigError {
                    line: number,
                    message: format!(
                        "duplicate breakpoint id {} (first defined on line {first})",
                        spec.id
                    ),
                });
            }
            lines.insert(spec.id, number);
            specs.push(spec);
        }
        Engine::new(specs).map_err(|error| {
            let line = match &error {
                DependencyError::DuplicateId(id) => lines.get(id).copied().unwrap_or(0),
                DependencyError::UnknownMaster { id, .. }
                | DependencyError::SelfDependency(id) => lines.get(id).copied().unwrap_or(0),
                DependencyError::Cycle(ids) => {
                    ids.iter().filter_map(|id| lines.get(id).copied()).min().unwrap_or(0)
                }
            };
            ConfigError {
                line,
                message: error.to_string(),
            }
        })
    }

    /// Every breakpoint, sorted by id.
    pub fn breakpoints(&self) -> Vec<&BreakpointSpec> {
        self.specs.values().collect()
    }

    /// Number of configured breakpoints.
    pub fn len(&self) -> usize {
        self.specs.len()
    }

    /// True when no breakpoint is configured.
    pub fn is_empty(&self) -> bool {
        self.specs.is_empty()
    }

    /// One breakpoint by id.
    pub fn get(&self, id: u32) -> Option<&BreakpointSpec> {
        self.specs.get(&id)
    }

    /// The direct master of `id`, when it has one.
    pub fn master_of(&self, id: u32) -> Option<u32> {
        self.specs.get(&id).and_then(|spec| spec.depends_on)
    }

    /// Breakpoints that depend directly on `id`, sorted by id.
    pub fn dependents_of(&self, id: u32) -> Vec<u32> {
        self.specs
            .values()
            .filter(|spec| spec.depends_on == Some(id))
            .map(|spec| spec.id)
            .collect()
    }

    /// Master chain from the root to `id`, inclusive.
    ///
    /// A root returns just itself. The list is bounded by the breakpoint
    /// count even if a cycle were ever constructed.
    pub fn chain_of(&self, id: u32) -> Vec<u32> {
        let mut chain = Vec::new();
        let mut current = id;
        while chain.len() <= self.specs.len() {
            chain.push(current);
            match self.master_of(current) {
                Some(master) if !chain.contains(&master) => current = master,
                _ => break,
            }
        }
        chain.reverse();
        chain
    }

    /// Whether `id` may suspend right now.
    pub fn is_armed(&self, id: u32) -> bool {
        self.armed.contains(&id)
    }

    /// Armed breakpoint ids, sorted.
    pub fn armed(&self) -> Vec<u32> {
        self.armed.iter().copied().collect()
    }

    /// How many times `id` has suspended in this session.
    pub fn hits(&self, id: u32) -> u64 {
        self.hits.get(&id).copied().unwrap_or(0)
    }

    /// Report one hit. Suspending arms the direct dependents.
    pub fn on_hit(&mut self, id: u32) -> HitDecision {
        let (enabled, master) = match self.specs.get(&id) {
            Some(spec) => (spec.enabled, spec.depends_on),
            None => return HitDecision::Unknown { id },
        };
        if !enabled {
            return HitDecision::Disabled { id };
        }
        if !self.armed.contains(&id) {
            return HitDecision::NotArmed { id, master };
        }
        *self.hits.entry(id).or_insert(0) += 1;
        let newly_armed: Vec<u32> = self
            .specs
            .values()
            .filter(|spec| spec.depends_on == Some(id) && !self.armed.contains(&spec.id))
            .map(|spec| spec.id)
            .collect();
        for &dependent in &newly_armed {
            self.armed.insert(dependent);
        }
        HitDecision::Suspend { id, newly_armed }
    }

    /// Enable or disable one breakpoint; false when the id is unknown.
    pub fn set_enabled(&mut self, id: u32, enabled: bool) -> bool {
        match self.specs.get_mut(&id) {
            Some(spec) => {
                spec.enabled = enabled;
                true
            }
            None => false,
        }
    }

    /// Start a fresh debug session: disarm every dependent and clear hit
    /// counts. Roots stay armed.
    pub fn reset(&mut self) {
        self.armed = self
            .specs
            .values()
            .filter(|spec| spec.depends_on.is_none())
            .map(|spec| spec.id)
            .collect();
        self.hits.clear();
    }

    /// One-line state for the breakpoint list, e.g.
    /// `4 breakpoint(s): 2 armed, 1 waiting, 1 disabled`.
    ///
    /// Enabled breakpoints are either armed or waiting; disabled ones are
    /// counted only as disabled.
    pub fn summary(&self) -> String {
        let mut armed = 0;
        let mut waiting = 0;
        let mut disabled = 0;
        for spec in self.specs.values() {
            if !spec.enabled {
                disabled += 1;
            } else if self.armed.contains(&spec.id) {
                armed += 1;
            } else {
                waiting += 1;
            }
        }
        format!(
            "{} breakpoint(s): {} armed, {} waiting, {} disabled",
            self.specs.len(),
            armed,
            waiting,
            disabled
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine(lines: &[&str]) -> Engine {
        Engine::from_config(&lines.join("\n")).expect("config should build")
    }

    fn sample() -> Engine {
        engine(&[
            "1 app/src/main/java/LoginViewModel.kt:88",
            "2 app/src/main/java/AuthRepository.kt:118 after 1",
            "3 app/src/main/java/AuthRepository.kt:140 after 2",
        ])
    }

    #[test]
    fn parses_a_plain_breakpoint() {
        let spec = BreakpointSpec::parse("7  app/src/Main.kt:42 ").unwrap();
        assert_eq!(spec, BreakpointSpec::new(7, "app/src/Main.kt", 42));
        assert_eq!(spec.location(), "app/src/Main.kt:42");
        assert!(spec.enabled);
        assert_eq!(spec.depends_on, None);
    }

    #[test]
    fn parses_windows_paths_with_a_drive_colon() {
        let spec = BreakpointSpec::parse(r"3 C:\proj\app\Main.kt:12").unwrap();
        assert_eq!(spec.path, r"C:\proj\app\Main.kt");
        assert_eq!(spec.line, 12);
    }

    #[test]
    fn parses_paths_with_spaces() {
        let spec = BreakpointSpec::parse("4 C:/work dir/My File.kt:90").unwrap();
        assert_eq!(spec.path, "C:/work dir/My File.kt");
        assert_eq!(spec.line, 90);
    }

    #[test]
    fn parses_directives() {
        let spec = BreakpointSpec::parse("5 Main.kt:9 after 2 off").unwrap();
        assert_eq!(spec.depends_on, Some(2));
        assert!(!spec.enabled);
        let spec = BreakpointSpec::parse("5 Main.kt:9 off after 2").unwrap();
        assert_eq!(spec.depends_on, Some(2));
        assert!(!spec.enabled);
    }

    #[test]
    fn rejects_malformed_lines() {
        for bad in [
            "",
            "   ",
            "Main.kt:1",
            "x Main.kt:1",
            "0 Main.kt:1",
            "1 no-location",
            "1 :12",
            "1 Main.kt:0",
            "1 Main.kt:12 after",
            "1 Main.kt:12 after 0",
            "1 Main.kt:12 after 1 after 2",
            "1 Main.kt:12 frobnicate",
        ] {
            assert!(BreakpointSpec::parse(bad).is_err(), "should reject {bad:?}");
        }
    }

    #[test]
    fn last_line_marker_wins() {
        // A colon-number inside the path is part of the path.
        let spec = BreakpointSpec::parse("1 C:/gen/foo:12/Bar.kt:30").unwrap();
        assert_eq!(spec.path, "C:/gen/foo:12/Bar.kt");
        assert_eq!(spec.line, 30);
    }

    #[test]
    fn config_accepts_comments_blanks_crlf_and_bom() {
        let text = "\u{feff}# list\r\n\r\n1 Main.kt:10\r\n2 Main.kt:20 after 1\r\n";
        let built = Engine::from_config(text).unwrap();
        assert_eq!(built.len(), 2);
        assert_eq!(built.master_of(2), Some(1));
        assert_eq!(built.breakpoints()[0].path, "Main.kt");
    }

    #[test]
    fn config_reports_the_bad_line_number() {
        let error = Engine::from_config("1 Main.kt:1\n\n2 oops\n3 Util.kt:4").unwrap_err();
        assert_eq!(error.line, 3);
        assert!(error.to_string().starts_with("line 3:"));
    }

    #[test]
    fn config_reports_duplicate_ids_with_both_lines() {
        let error = Engine::from_config("1 Main.kt:1\n1 Util.kt:2").unwrap_err();
        assert_eq!(error.line, 2);
        assert!(error.message.contains("first defined on line 1"));
    }

    #[test]
    fn rejects_unknown_master() {
        let error = Engine::from_config("1 Main.kt:1 after 9").unwrap_err();
        assert_eq!(error.line, 1);
        assert!(error.message.contains("unknown breakpoint 9"));
        assert_eq!(
            Engine::new(vec![BreakpointSpec::new(1, "Main.kt", 1).after(9)]).unwrap_err(),
            DependencyError::UnknownMaster { id: 1, master: 9 }
        );
    }

    #[test]
    fn rejects_self_dependency() {
        assert_eq!(
            Engine::new(vec![BreakpointSpec::new(4, "Main.kt", 1).after(4)]).unwrap_err(),
            DependencyError::SelfDependency(4)
        );
    }

    #[test]
    fn rejects_two_node_cycle() {
        let error = Engine::new(vec![
            BreakpointSpec::new(1, "A.kt", 1).after(2),
            BreakpointSpec::new(2, "B.kt", 2).after(1),
        ])
        .unwrap_err();
        assert_eq!(error, DependencyError::Cycle(vec![1, 2]));
    }

    #[test]
    fn rejects_three_node_cycle_and_reports_a_line() {
        let error = Engine::from_config(
            "1 A.kt:1 after 3\n2 B.kt:2 after 1\n3 C.kt:3 after 2",
        )
        .unwrap_err();
        assert_eq!(error.line, 1);
        assert!(error.message.contains("cycle"));
    }

    #[test]
    fn root_suspends_immediately() {
        let mut e = sample();
        let decision = e.on_hit(1);
        assert_eq!(
            decision,
            HitDecision::Suspend {
                id: 1,
                newly_armed: vec![2]
            }
        );
        assert!(decision.suspends());
        assert_eq!(e.hits(1), 1);
    }

    #[test]
    fn earlier_call_to_dependent_runs_through() {
        let mut e = sample();
        // B is called before A ever fires: no suspension, C stays unarmed.
        assert_eq!(
            e.on_hit(2),
            HitDecision::NotArmed {
                id: 2,
                master: Some(1)
            }
        );
        assert_eq!(e.hits(2), 0);
        assert!(!e.is_armed(3));
        // Now A fires and the same call to B stops.
        e.on_hit(1);
        assert_eq!(
            e.on_hit(2),
            HitDecision::Suspend {
                id: 2,
                newly_armed: vec![3]
            }
        );
        assert!(e.on_hit(3).suspends());
    }

    #[test]
    fn chain_needs_every_link_in_order() {
        let mut e = sample();
        e.on_hit(1);
        // C is still waiting on B even though A already fired.
        assert_eq!(
            e.on_hit(3),
            HitDecision::NotArmed {
                id: 3,
                master: Some(2)
            }
        );
        e.on_hit(2);
        assert!(e.on_hit(3).suspends());
    }

    #[test]
    fn disabled_master_never_arms_dependents() {
        let mut e = engine(&["1 A.kt:1 off", "2 B.kt:2 after 1"]);
        assert_eq!(e.on_hit(1), HitDecision::Disabled { id: 1 });
        assert!(!e.is_armed(2));
        assert_eq!(
            e.on_hit(2),
            HitDecision::NotArmed {
                id: 2,
                master: Some(1)
            }
        );
    }

    #[test]
    fn disabled_dependent_stays_quiet_when_armed() {
        let mut e = engine(&["1 A.kt:1", "2 B.kt:2 after 1 off"]);
        e.on_hit(1);
        assert!(e.is_armed(2));
        assert_eq!(e.on_hit(2), HitDecision::Disabled { id: 2 });
        e.set_enabled(2, true);
        assert!(e.on_hit(2).suspends());
    }

    #[test]
    fn unknown_id_is_reported_without_panicking() {
        let mut e = sample();
        assert_eq!(e.on_hit(99), HitDecision::Unknown { id: 99 });
        assert!(!e.set_enabled(99, true));
        assert_eq!(e.master_of(99), None);
        assert!(e.chain_of(99) == vec![99]);
        assert!(e.dependents_of(99).is_empty());
    }

    #[test]
    fn reset_restores_the_start_state() {
        let mut e = sample();
        e.on_hit(1);
        e.on_hit(2);
        e.reset();
        assert!(e.is_armed(1));
        assert!(!e.is_armed(2));
        assert!(!e.is_armed(3));
        assert_eq!(e.hits(1), 0);
        assert_eq!(
            e.on_hit(3),
            HitDecision::NotArmed {
                id: 3,
                master: Some(2)
            }
        );
    }

    #[test]
    fn dependents_and_chains_are_ordered() {
        let e = engine(&[
            "1 A.kt:1",
            "5 B.kt:2 after 1",
            "3 C.kt:3 after 1",
            "4 D.kt:4 after 3",
        ]);
        assert_eq!(e.dependents_of(1), vec![3, 5]);
        assert_eq!(e.chain_of(4), vec![1, 3, 4]);
        assert_eq!(e.chain_of(1), vec![1]);
        assert_eq!(e.armed(), vec![1]);
    }

    #[test]
    fn arming_is_idempotent_and_hits_accumulate() {
        let mut e = sample();
        let first = e.on_hit(1);
        assert_eq!(
            first,
            HitDecision::Suspend {
                id: 1,
                newly_armed: vec![2]
            }
        );
        let second = e.on_hit(1);
        assert_eq!(
            second,
            HitDecision::Suspend {
                id: 1,
                newly_armed: vec![]
            }
        );
        assert_eq!(e.hits(1), 2);
    }

    #[test]
    fn summary_splits_buckets() {
        let mut e = engine(&[
            "1 A.kt:1",
            "2 B.kt:2 after 1",
            "3 C.kt:3 off",
            "4 D.kt:4 after 2 off",
        ]);
        assert_eq!(e.summary(), "4 breakpoint(s): 1 armed, 1 waiting, 2 disabled");
        e.on_hit(1);
        assert_eq!(e.summary(), "4 breakpoint(s): 2 armed, 0 waiting, 2 disabled");
    }

    #[test]
    fn decision_display_is_readable() {
        assert_eq!(
            HitDecision::Suspend {
                id: 2,
                newly_armed: vec![3, 4]
            }
            .to_string(),
            "breakpoint 2: suspend, armed 3, 4"
        );
        assert_eq!(
            HitDecision::NotArmed {
                id: 2,
                master: Some(1)
            }
            .to_string(),
            "breakpoint 2: runs through, waiting for 1"
        );
        assert_eq!(HitDecision::Unknown { id: 9 }.id(), 9);
    }

    #[test]
    fn arbitrary_input_never_panics() {
        for text in [
            "1",
            "1 :",
            "1 A.kt:",
            "1 A.kt:999999999999999999999",
            "4294967296 A.kt:1",
            "1 A.kt:1 after 4294967296",
            "1 A.kt:1 after 1 off off after",
            "1 日本語/ファイル.kt:3",
            "\u{0}\u{1}",
            "1 A.kt:1\n1 A.kt:1\n1 A.kt:1",
        ] {
            let _ = BreakpointSpec::parse(text);
            let _ = Engine::from_config(text);
        }
        // Empty config is a valid, empty engine.
        let empty = Engine::from_config("").unwrap();
        assert!(empty.is_empty());
        assert_eq!(empty.summary(), "0 breakpoint(s): 0 armed, 0 waiting, 0 disabled");
    }
}
