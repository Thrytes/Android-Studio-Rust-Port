//! Breakpoint groups for the debugger (catalog RS-613).
//!
//! Android Studio lets the user organise breakpoints into named groups and
//! switch a whole group on or off while breakpoints outside it keep firing.
//! This module is the pure model behind that list plus the text format used to
//! persist it. Nothing here talks to JDWP, the file system or egui, so the
//! enablement rules can be tested on their own.
//!
//! # Effective state
//!
//! A [`Breakpoint`] carries its own `enabled` flag and may belong to several
//! [`Group`]s. It is *effectively enabled* only when its own flag is set
//! **and** every group that contains it is enabled
//! ([`BreakpointGroups::effective_enabled`]). Disabling a group therefore
//! suppresses its members without losing their individual flags: re-enabling
//! the group restores exactly the members that were enabled before. A
//! breakpoint outside every group depends on its own flag only.
//!
//! # Persistence format
//!
//! UTF-8 text with LF or CRLF line endings and an optional leading byte-order
//! mark. One directive per line; blank lines are skipped and a line whose first
//! non-blank character is `#` is a comment. Sections are introduced by a
//! header and every following directive belongs to that section:
//!
//! ```text
//! # Rust Studio breakpoint groups
//! [breakpoint 1]
//! location = com.example.ui.MainActivity.kt:42
//! enabled = true
//!
//! [group Network]
//! enabled = false
//! breakpoint = 1
//! breakpoint = 2
//! ```
//!
//! * `[breakpoint <id>]` - `<id>` is an unsigned 64-bit number and must be
//!   unique. `location` is free text after the first `=` (it may itself
//!   contain `=`) and defaults to the empty string. `enabled` accepts `true`
//!   or `false`, case-insensitively, and defaults to `true`.
//! * `[group <name>]` - the name is everything between the keyword and the
//!   final `]`, trimmed; it may contain spaces but not `]` or a line break, and
//!   must be non-empty and unique. `enabled` behaves as for a breakpoint.
//! * `breakpoint = <id>` inside a group adds that breakpoint as a member. The
//!   id may be declared later in the file, but it must exist by the end.
//!   Duplicate membership lines are folded into one member.
//!
//! Unknown sections or keys, duplicate ids or names, a directive before the
//! first header, trailing text after a header and unparsable numbers are
//! errors reported with the 1-based line number ([`GroupError::line`]).
//!
//! [`BreakpointGroups::serialize`] writes a canonical form: breakpoints by id,
//! groups by name, members by id, every field explicit. Parsing that output
//! reproduces the same model.

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

/// An error raised by the group model or by its text format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupError {
    line: Option<usize>,
    message: String,
}

impl GroupError {
    fn model(message: impl Into<String>) -> GroupError {
        GroupError {
            line: None,
            message: message.into(),
        }
    }

    fn at(line: usize, message: impl Into<String>) -> GroupError {
        GroupError {
            line: Some(line),
            message: message.into(),
        }
    }

    /// 1-based line of the persistence text when the error came from parsing.
    pub fn line(&self) -> Option<usize> {
        self.line
    }

    /// Human-readable explanation of what was rejected.
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for GroupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.line {
            Some(line) => write!(f, "line {line}: {}", self.message),
            None => f.write_str(&self.message),
        }
    }
}

impl std::error::Error for GroupError {}

/// One breakpoint as the debugger list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Breakpoint {
    id: u64,
    location: String,
    enabled: bool,
}

impl Breakpoint {
    /// Request id used to remove the breakpoint from the VM.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Source location or other free-text description, single line.
    pub fn location(&self) -> &str {
        &self.location
    }

    /// The breakpoint's own flag, before group gating.
    pub fn enabled(&self) -> bool {
        self.enabled
    }
}

/// A named subset of breakpoints that can be switched together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    name: String,
    enabled: bool,
    members: Vec<u64>,
}

impl Group {
    /// Name shown in the breakpoint list.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Whether the group itself is switched on.
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Member ids, sorted ascending and without duplicates.
    pub fn members(&self) -> &[u64] {
        &self.members
    }

    /// Whether `id` belongs to this group.
    pub fn contains(&self, id: u64) -> bool {
        self.members.binary_search(&id).is_ok()
    }
}

/// Breakpoints plus the named groups that gate them.
///
/// Breakpoints are ordered by id and groups by name, so serialization and
/// iteration are deterministic.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BreakpointGroups {
    breakpoints: BTreeMap<u64, Breakpoint>,
    groups: BTreeMap<String, Group>,
}

impl BreakpointGroups {
    /// An empty list.
    pub fn new() -> BreakpointGroups {
        BreakpointGroups::default()
    }

    // ----- breakpoints -------------------------------------------------

    /// Register a breakpoint. The location must be a single line.
    ///
    /// Fails when `id` is already present or `location` contains a line break.
    pub fn add_breakpoint(
        &mut self,
        id: u64,
        location: impl Into<String>,
    ) -> Result<(), GroupError> {
        let location = location.into();
        if location.contains(['\n', '\r']) {
            return Err(GroupError::model(
                "a breakpoint location must be a single line",
            ));
        }
        if self.breakpoints.contains_key(&id) {
            return Err(GroupError::model(format!(
                "breakpoint {id} already exists"
            )));
        }
        self.breakpoints.insert(
            id,
            Breakpoint {
                id,
                location,
                enabled: true,
            },
        );
        Ok(())
    }

    /// Remove a breakpoint and every group membership that pointed at it.
    pub fn remove_breakpoint(&mut self, id: u64) -> bool {
        if self.breakpoints.remove(&id).is_none() {
            return false;
        }
        for group in self.groups.values_mut() {
            group.members.retain(|member| *member != id);
        }
        true
    }

    /// Look a breakpoint up by id.
    pub fn breakpoint(&self, id: u64) -> Option<&Breakpoint> {
        self.breakpoints.get(&id)
    }

    /// Change one breakpoint's own flag. Returns false for an unknown id.
    pub fn set_breakpoint_enabled(&mut self, id: u64, enabled: bool) -> bool {
        match self.breakpoints.get_mut(&id) {
            Some(breakpoint) => {
                breakpoint.enabled = enabled;
                true
            }
            None => false,
        }
    }

    /// All breakpoints in id order.
    pub fn breakpoints(&self) -> impl Iterator<Item = &Breakpoint> {
        self.breakpoints.values()
    }

    /// Number of registered breakpoints.
    pub fn breakpoint_count(&self) -> usize {
        self.breakpoints.len()
    }

    // ----- groups ------------------------------------------------------

    /// Create an empty group. The name must be non-empty, single line and
    /// must not contain `]`; it is taken literally (no trimming).
    pub fn add_group(&mut self, name: impl Into<String>) -> Result<(), GroupError> {
        let name = name.into();
        if name.is_empty() {
            return Err(GroupError::model("a group name must not be empty"));
        }
        if name.contains([']', '\n', '\r']) {
            return Err(GroupError::model(
                "a group name must not contain `]` or a line break",
            ));
        }
        if self.groups.contains_key(&name) {
            return Err(GroupError::model(format!(
                "group `{name}` already exists"
            )));
        }
        self.groups.insert(
            name.clone(),
            Group {
                name,
                enabled: true,
                members: Vec::new(),
            },
        );
        Ok(())
    }

    /// Remove a group. Breakpoints keep their own flags.
    pub fn remove_group(&mut self, name: &str) -> bool {
        self.groups.remove(name).is_some()
    }

    /// Look a group up by name.
    pub fn group(&self, name: &str) -> Option<&Group> {
        self.groups.get(name)
    }

    /// All groups in name order.
    pub fn groups(&self) -> impl Iterator<Item = &Group> {
        self.groups.values()
    }

    /// Number of groups.
    pub fn group_count(&self) -> usize {
        self.groups.len()
    }

    /// Add `id` to `name`.
    ///
    /// `Ok(true)` means the member was added, `Ok(false)` that it was already
    /// a member. Both the group and the breakpoint must exist.
    pub fn add_to_group(&mut self, name: &str, id: u64) -> Result<bool, GroupError> {
        if !self.breakpoints.contains_key(&id) {
            return Err(GroupError::model(format!(
                "unknown breakpoint {id}"
            )));
        }
        let group = self
            .groups
            .get_mut(name)
            .ok_or_else(|| GroupError::model(format!("unknown group `{name}`")))?;
        if group.contains(id) {
            return Ok(false);
        }
        group.members.push(id);
        group.members.sort_unstable();
        Ok(true)
    }

    /// Remove `id` from `name`. Returns false when either side is unknown or
    /// the breakpoint was not a member.
    pub fn remove_from_group(&mut self, name: &str, id: u64) -> bool {
        match self.groups.get_mut(name) {
            Some(group) => {
                let before = group.members.len();
                group.members.retain(|member| *member != id);
                group.members.len() != before
            }
            None => false,
        }
    }

    /// Switch a group on or off. Returns false for an unknown name.
    pub fn set_group_enabled(&mut self, name: &str, enabled: bool) -> bool {
        match self.groups.get_mut(name) {
            Some(group) => {
                group.enabled = enabled;
                true
            }
            None => false,
        }
    }

    /// Flip a group and return its new state, or `None` for an unknown name.
    pub fn toggle_group(&mut self, name: &str) -> Option<bool> {
        let group = self.groups.get_mut(name)?;
        group.enabled = !group.enabled;
        Some(group.enabled)
    }

    /// Every group containing `id`, in name order.
    pub fn groups_of(&self, id: u64) -> Vec<&str> {
        self.groups
            .values()
            .filter(|group| group.contains(id))
            .map(|group| group.name.as_str())
            .collect()
    }

    /// The members of `name` as breakpoint records, in id order.
    pub fn group_members(&self, name: &str) -> Option<Vec<&Breakpoint>> {
        let group = self.groups.get(name)?;
        Some(
            group
                .members
                .iter()
                .filter_map(|id| self.breakpoints.get(id))
                .collect(),
        )
    }

    // ----- effective state --------------------------------------------

    /// Whether a breakpoint would actually stop execution: its own flag and
    /// every containing group are enabled. `None` for an unknown id.
    pub fn effective_enabled(&self, id: u64) -> Option<bool> {
        let breakpoint = self.breakpoints.get(&id)?;
        let groups_allow = self
            .groups
            .values()
            .filter(|group| group.contains(id))
            .all(|group| group.enabled);
        Some(breakpoint.enabled && groups_allow)
    }

    /// Breakpoints that would actually stop execution, in id order.
    pub fn enabled_breakpoints(&self) -> Vec<&Breakpoint> {
        self.breakpoints
            .values()
            .filter(|breakpoint| self.effective_enabled(breakpoint.id) == Some(true))
            .collect()
    }

    /// One-line status: `2 group(s), 3 breakpoint(s), 1 enabled`.
    pub fn summary(&self) -> String {
        format!(
            "{} group(s), {} breakpoint(s), {} enabled",
            self.groups.len(),
            self.breakpoints.len(),
            self.enabled_breakpoints().len()
        )
    }

    // ----- persistence ------------------------------------------------

    /// Parse the persistence format documented at the module level.
    pub fn parse(text: &str) -> Result<BreakpointGroups, GroupError> {
        enum Section {
            None,
            Breakpoint(u64),
            Group(String),
        }

        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut model = BreakpointGroups::new();
        let mut section = Section::None;
        // Membership lines are resolved after the whole file is read so a
        // group may reference a breakpoint declared below it.
        let mut pending: Vec<(String, u64, usize)> = Vec::new();

        for (index, raw) in text.split('\n').enumerate() {
            let line_no = index + 1;
            let line = raw.strip_suffix('\r').unwrap_or(raw).trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }

            if line.starts_with('[') {
                let close = line.rfind(']').ok_or_else(|| {
                    GroupError::at(line_no, "section header is missing `]`")
                })?;
                if close != line.len() - 1 {
                    return Err(GroupError::at(
                        line_no,
                        "trailing text after section header",
                    ));
                }
                let inner = line[1..close].trim();
                if inner.is_empty() {
                    return Err(GroupError::at(line_no, "empty section header"));
                }
                let (kind, rest) = match inner.split_once(char::is_whitespace) {
                    Some((kind, rest)) => (kind, rest.trim()),
                    None => (inner, ""),
                };
                match kind.to_ascii_lowercase().as_str() {
                    "breakpoint" => {
                        let id = rest.parse::<u64>().map_err(|_| {
                            GroupError::at(
                                line_no,
                                format!("expected a breakpoint id, found `{rest}`"),
                            )
                        })?;
                        if model.breakpoints.contains_key(&id) {
                            return Err(GroupError::at(
                                line_no,
                                format!("duplicate breakpoint section {id}"),
                            ));
                        }
                        model.breakpoints.insert(
                            id,
                            Breakpoint {
                                id,
                                location: String::new(),
                                enabled: true,
                            },
                        );
                        section = Section::Breakpoint(id);
                    }
                    "group" => {
                        if rest.is_empty() {
                            return Err(GroupError::at(line_no, "empty group name"));
                        }
                        if rest.contains(']') {
                            return Err(GroupError::at(
                                line_no,
                                "a group name must not contain `]`",
                            ));
                        }
                        if model.groups.contains_key(rest) {
                            return Err(GroupError::at(
                                line_no,
                                format!("duplicate group section `{rest}`"),
                            ));
                        }
                        model.groups.insert(
                            rest.to_string(),
                            Group {
                                name: rest.to_string(),
                                enabled: true,
                                members: Vec::new(),
                            },
                        );
                        section = Section::Group(rest.to_string());
                    }
                    other => {
                        return Err(GroupError::at(
                            line_no,
                            format!("unknown section `{other}`"),
                        ))
                    }
                }
                continue;
            }

            let (key, value) = line.split_once('=').ok_or_else(|| {
                GroupError::at(line_no, "expected `key = value`")
            })?;
            let key = key.trim();
            let value = value.trim();

            match &section {
                Section::None => {
                    return Err(GroupError::at(
                        line_no,
                        "directive before the first section header",
                    ))
                }
                Section::Breakpoint(id) => match key {
                    "location" => {
                        if let Some(breakpoint) = model.breakpoints.get_mut(id) {
                            breakpoint.location = value.to_string();
                        }
                    }
                    "enabled" => {
                        let enabled = parse_bool(value, line_no)?;
                        if let Some(breakpoint) = model.breakpoints.get_mut(id) {
                            breakpoint.enabled = enabled;
                        }
                    }
                    other => {
                        return Err(GroupError::at(
                            line_no,
                            format!("unknown breakpoint key `{other}`"),
                        ))
                    }
                },
                Section::Group(name) => match key {
                    "enabled" => {
                        let enabled = parse_bool(value, line_no)?;
                        if let Some(group) = model.groups.get_mut(name) {
                            group.enabled = enabled;
                        }
                    }
                    "breakpoint" => {
                        let id = value.parse::<u64>().map_err(|_| {
                            GroupError::at(
                                line_no,
                                format!("expected a breakpoint id, found `{value}`"),
                            )
                        })?;
                        pending.push((name.clone(), id, line_no));
                    }
                    other => {
                        return Err(GroupError::at(
                            line_no,
                            format!("unknown group key `{other}`"),
                        ))
                    }
                },
            }
        }

        for (name, id, line_no) in pending {
            if !model.breakpoints.contains_key(&id) {
                return Err(GroupError::at(
                    line_no,
                    format!("group `{name}` references unknown breakpoint {id}"),
                ));
            }
            if let Some(group) = model.groups.get_mut(&name) {
                if !group.contains(id) {
                    group.members.push(id);
                    group.members.sort_unstable();
                }
            }
        }

        Ok(model)
    }

    /// Write the canonical persistence text. An empty model writes `""`.
    pub fn serialize(&self) -> String {
        let mut out = String::new();
        for breakpoint in self.breakpoints.values() {
            out.push_str(&format!("[breakpoint {}]\n", breakpoint.id));
            out.push_str(&format!("location = {}\n", breakpoint.location));
            out.push_str(&format!("enabled = {}\n\n", breakpoint.enabled));
        }
        for group in self.groups.values() {
            out.push_str(&format!("[group {}]\n", group.name));
            out.push_str(&format!("enabled = {}\n", group.enabled));
            for member in &group.members {
                out.push_str(&format!("breakpoint = {member}\n"));
            }
            out.push('\n');
        }
        out.trim_end().to_string()
    }
}

impl FromStr for BreakpointGroups {
    type Err = GroupError;

    fn from_str(text: &str) -> Result<BreakpointGroups, GroupError> {
        BreakpointGroups::parse(text)
    }
}

impl fmt::Display for BreakpointGroups {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.serialize())
    }
}

fn parse_bool(value: &str, line_no: usize) -> Result<bool, GroupError> {
    if value.eq_ignore_ascii_case("true") {
        Ok(true)
    } else if value.eq_ignore_ascii_case("false") {
        Ok(false)
    } else {
        Err(GroupError::at(
            line_no,
            format!("expected `true` or `false`, found `{value}`"),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> BreakpointGroups {
        let mut model = BreakpointGroups::new();
        model
            .add_breakpoint(1, "com.example.Main.kt:42")
            .expect("breakpoint 1");
        model
            .add_breakpoint(2, "com.example.Api.kt:10")
            .expect("breakpoint 2");
        model
            .add_breakpoint(3, "com.example.Util.kt:7")
            .expect("breakpoint 3");
        model.add_group("Network").expect("Network");
        model.add_group("UI").expect("UI");
        assert!(model.add_to_group("Network", 1).expect("member 1"));
        assert!(model.add_to_group("Network", 2).expect("member 2"));
        assert!(model.add_to_group("UI", 2).expect("member 2 again"));
        model
    }

    const REALISTIC: &str = "\
# Rust Studio breakpoint groups
[breakpoint 1]
location = com.example.ui.MainActivity.kt:42
enabled = true

[breakpoint 2]
location = com.example.data.Repository.kt:128
enabled = false

[group Network]
enabled = false
breakpoint = 2
breakpoint = 1

[group UI]
enabled = true
breakpoint = 1
";

    #[test]
    fn new_model_is_empty() {
        let model = BreakpointGroups::new();
        assert_eq!(model.breakpoint_count(), 0);
        assert_eq!(model.group_count(), 0);
        assert_eq!(model.summary(), "0 group(s), 0 breakpoint(s), 0 enabled");
        assert_eq!(model.serialize(), "");
    }

    #[test]
    fn breakpoints_are_looked_up_by_id() {
        let model = sample();
        let breakpoint = model.breakpoint(2).expect("breakpoint 2");
        assert_eq!(breakpoint.id(), 2);
        assert_eq!(breakpoint.location(), "com.example.Api.kt:10");
        assert!(breakpoint.enabled());
        assert!(model.breakpoint(9).is_none());
        assert_eq!(model.breakpoint_count(), 3);
    }

    #[test]
    fn duplicate_breakpoint_is_rejected() {
        let mut model = sample();
        let error = model.add_breakpoint(1, "elsewhere.kt:1").unwrap_err();
        assert_eq!(error.line(), None);
        assert!(error.message().contains("already exists"));
    }

    #[test]
    fn breakpoint_location_must_be_single_line() {
        let mut model = BreakpointGroups::new();
        assert!(model.add_breakpoint(1, "a\nb").is_err());
        assert!(model.add_breakpoint(1, "a\rb").is_err());
        assert_eq!(model.breakpoint_count(), 0);
    }

    #[test]
    fn removing_a_breakpoint_clears_membership() {
        let mut model = sample();
        assert!(model.remove_breakpoint(2));
        assert!(!model.remove_breakpoint(2));
        for group in model.groups() {
            assert!(!group.contains(2), "group {} kept 2", group.name());
        }
        assert_eq!(model.groups_of(2), Vec::<&str>::new());
    }

    #[test]
    fn duplicate_group_is_rejected() {
        let mut model = sample();
        let error = model.add_group("Network").unwrap_err();
        assert!(error.message().contains("already exists"));
    }

    #[test]
    fn invalid_group_names_are_rejected() {
        let mut model = BreakpointGroups::new();
        assert!(model.add_group("").is_err());
        assert!(model.add_group("a]b").is_err());
        assert!(model.add_group("a\nb").is_err());
    }

    #[test]
    fn membership_is_idempotent_and_removable() {
        let mut model = sample();
        assert!(!model.add_to_group("UI", 2).expect("already member"));
        assert!(model.remove_from_group("UI", 2));
        assert!(!model.remove_from_group("UI", 2));
        assert!(!model.remove_from_group("Missing", 2));
    }

    #[test]
    fn membership_requires_existing_group_and_breakpoint() {
        let mut model = sample();
        assert!(model.add_to_group("Missing", 1).is_err());
        assert!(model.add_to_group("UI", 99).is_err());
    }

    #[test]
    fn disabling_a_group_suppresses_members() {
        let mut model = sample();
        assert!(model.set_group_enabled("Network", false));
        assert_eq!(model.effective_enabled(1), Some(false));
        assert_eq!(model.effective_enabled(2), Some(false));
        // Outside every group, so unaffected.
        assert_eq!(model.effective_enabled(3), Some(true));
    }

    #[test]
    fn enabling_a_group_restores_individual_flags() {
        let mut model = sample();
        model.set_group_enabled("Network", false);
        model.set_breakpoint_enabled(1, false);
        assert!(model.set_group_enabled("Network", true));
        assert_eq!(model.effective_enabled(1), Some(false));
        assert_eq!(model.effective_enabled(2), Some(true));
    }

    #[test]
    fn a_breakpoint_in_two_groups_needs_both_enabled() {
        let mut model = sample();
        assert_eq!(model.effective_enabled(2), Some(true));
        model.set_group_enabled("UI", false);
        assert_eq!(model.effective_enabled(2), Some(false));
        model.set_group_enabled("UI", true);
        model.set_group_enabled("Network", false);
        assert_eq!(model.effective_enabled(2), Some(false));
        model.set_group_enabled("Network", true);
        assert_eq!(model.effective_enabled(2), Some(true));
    }

    #[test]
    fn breakpoint_outside_groups_uses_its_own_flag() {
        let mut model = sample();
        model.set_group_enabled("Network", false);
        model.set_group_enabled("UI", false);
        assert_eq!(model.effective_enabled(3), Some(true));
        assert!(model.set_breakpoint_enabled(3, false));
        assert_eq!(model.effective_enabled(3), Some(false));
        assert_eq!(model.effective_enabled(99), None);
    }

    #[test]
    fn toggle_group_flips_and_reports() {
        let mut model = sample();
        assert_eq!(model.toggle_group("Network"), Some(false));
        assert_eq!(model.toggle_group("Network"), Some(true));
        assert_eq!(model.toggle_group("Missing"), None);
        assert!(!model.set_group_enabled("Missing", false));
    }

    #[test]
    fn groups_of_lists_every_group_in_name_order() {
        let mut model = sample();
        model.add_group("Alpha").expect("Alpha");
        model.add_to_group("Alpha", 2).expect("member");
        assert_eq!(model.groups_of(2), vec!["Alpha", "Network", "UI"]);
        assert_eq!(model.groups_of(3), Vec::<&str>::new());
    }

    #[test]
    fn group_members_are_sorted_by_id() {
        let model = BreakpointGroups::parse(
            "[breakpoint 2]\n[breakpoint 1]\n[group G]\nbreakpoint = 2\nbreakpoint = 1\n",
        )
        .expect("parse");
        let members = model.group_members("G").expect("G");
        let ids: Vec<u64> = members.iter().map(|breakpoint| breakpoint.id()).collect();
        assert_eq!(ids, vec![1, 2]);
        assert!(model.group_members("Missing").is_none());
    }

    #[test]
    fn enabled_breakpoints_respects_groups() {
        let mut model = sample();
        model.set_group_enabled("Network", false);
        let ids: Vec<u64> = model
            .enabled_breakpoints()
            .iter()
            .map(|breakpoint| breakpoint.id())
            .collect();
        assert_eq!(ids, vec![3]);
    }

    #[test]
    fn summary_counts_effective_enabled() {
        let mut model = sample();
        assert_eq!(model.summary(), "2 group(s), 3 breakpoint(s), 3 enabled");
        model.set_group_enabled("Network", false);
        assert_eq!(model.summary(), "2 group(s), 3 breakpoint(s), 1 enabled");
    }

    #[test]
    fn parse_reads_a_realistic_file() {
        let model = BreakpointGroups::parse(REALISTIC).expect("parse");
        assert_eq!(model.breakpoint_count(), 2);
        assert_eq!(model.group_count(), 2);
        assert_eq!(
            model.breakpoint(1).expect("1").location(),
            "com.example.ui.MainActivity.kt:42"
        );
        assert!(!model.breakpoint(2).expect("2").enabled());
        assert_eq!(model.group("Network").expect("Network").members(), &[1, 2]);
        assert!(!model.group("Network").expect("Network").enabled());
        assert_eq!(model.effective_enabled(1), Some(false));
        assert_eq!(model.effective_enabled(2), Some(false));
    }

    #[test]
    fn parse_accepts_crlf_comments_and_bom() {
        let text = "\u{feff}# comment\r\n[breakpoint 7]\r\nlocation = Foo.kt:1\r\n\r\n[group G]\r\nbreakpoint = 7\r\n";
        let model = BreakpointGroups::parse(text).expect("parse");
        assert_eq!(model.breakpoint(7).expect("7").location(), "Foo.kt:1");
        assert_eq!(model.group("G").expect("G").members(), &[7]);
    }

    #[test]
    fn parse_defaults_enabled_to_true() {
        let model = BreakpointGroups::parse("[breakpoint 1]\n[group G]\nbreakpoint = 1\n")
            .expect("parse");
        assert!(model.breakpoint(1).expect("1").enabled());
        assert!(model.group("G").expect("G").enabled());
        assert_eq!(model.effective_enabled(1), Some(true));
    }

    #[test]
    fn parse_preserves_equals_in_location() {
        let model = BreakpointGroups::parse("[breakpoint 1]\nlocation = a=b=c\n")
            .expect("parse");
        assert_eq!(model.breakpoint(1).expect("1").location(), "a=b=c");
    }

    #[test]
    fn parse_group_names_may_contain_spaces() {
        let model =
            BreakpointGroups::parse("[group Long Name Here]\nenabled = false\n").expect("parse");
        let group = model.group("Long Name Here").expect("group");
        assert!(!group.enabled());
    }

    #[test]
    fn parse_rejects_unknown_section() {
        let error = BreakpointGroups::parse("[oops]\n").unwrap_err();
        assert_eq!(error.line(), Some(1));
        assert!(error.message().contains("unknown section"));
    }

    #[test]
    fn parse_rejects_unknown_key() {
        let error = BreakpointGroups::parse("[breakpoint 1]\ncolor = red\n").unwrap_err();
        assert_eq!(error.line(), Some(2));
        assert!(error.message().contains("unknown breakpoint key"));
        let error = BreakpointGroups::parse("[group G]\ncolor = red\n").unwrap_err();
        assert!(error.message().contains("unknown group key"));
    }

    #[test]
    fn parse_rejects_duplicate_sections() {
        let error = BreakpointGroups::parse("[breakpoint 1]\n[breakpoint 1]\n").unwrap_err();
        assert_eq!(error.line(), Some(2));
        let error = BreakpointGroups::parse("[group G]\n[group G]\n").unwrap_err();
        assert_eq!(error.line(), Some(2));
    }

    #[test]
    fn parse_rejects_bad_numbers_with_line() {
        let error = BreakpointGroups::parse("[breakpoint x]\n").unwrap_err();
        assert_eq!(error.line(), Some(1));
        let error =
            BreakpointGroups::parse("[group G]\nbreakpoint = 18446744073709551616\n")
                .unwrap_err();
        assert_eq!(error.line(), Some(2));
    }

    #[test]
    fn parse_rejects_unknown_group_member() {
        let error = BreakpointGroups::parse("[group G]\nbreakpoint = 9\n").unwrap_err();
        assert_eq!(error.line(), Some(2));
        assert!(error.message().contains("unknown breakpoint 9"));
    }

    #[test]
    fn parse_rejects_directive_before_section() {
        let error = BreakpointGroups::parse("location = foo\n").unwrap_err();
        assert_eq!(error.line(), Some(1));
    }

    #[test]
    fn parse_rejects_bad_headers() {
        assert!(BreakpointGroups::parse("[breakpoint 1\n").is_err());
        assert!(BreakpointGroups::parse("[breakpoint 1] trailing\n").is_err());
        assert!(BreakpointGroups::parse("[]\n").is_err());
        assert!(BreakpointGroups::parse("[group ]\n").is_err());
        assert!(BreakpointGroups::parse("[group A]B]\n").is_err());
        assert!(BreakpointGroups::parse("[breakpoint 1]\nenabled = maybe\n").is_err());
        assert!(BreakpointGroups::parse("[breakpoint 1]\nnot a directive\n").is_err());
    }

    #[test]
    fn serialize_round_trips() {
        let model = sample();
        let text = model.serialize();
        let reparsed = BreakpointGroups::parse(&text).expect("parse");
        assert_eq!(reparsed, model);
        assert_eq!(reparsed.serialize(), text);
    }

    #[test]
    fn serialize_is_canonical() {
        let mut model = BreakpointGroups::new();
        model.add_group("Zeta").expect("Zeta");
        model.add_group("Alpha").expect("Alpha");
        model.add_breakpoint(2, "b.kt:2").expect("2");
        model.add_breakpoint(1, "a.kt:1").expect("1");
        model.add_to_group("Zeta", 2).expect("member");

        let text = model.serialize();
        let first = text.find("[breakpoint 1]").expect("1");
        let second = text.find("[breakpoint 2]").expect("2");
        let alpha = text.find("[group Alpha]").expect("Alpha");
        let zeta = text.find("[group Zeta]").expect("Zeta");
        assert!(first < second);
        assert!(alpha < zeta);
    }

    #[test]
    fn from_str_and_display_delegate_to_the_format() {
        let model: BreakpointGroups = REALISTIC.parse().expect("parse");
        assert_eq!(model.to_string(), model.serialize());
    }

    #[test]
    fn malformed_input_never_panics() {
        let junk = [
            "",
            "[",
            "]",
            "[]",
            "=",
            "==",
            "[group",
            "[group ]",
            "[breakpoint",
            "[breakpoint ]",
            "[breakpoint -1]",
            "[breakpoint 1]\n=",
            "[breakpoint 1]\nlocation",
            "[group G]\nbreakpoint",
            "[group G]\nbreakpoint = ",
            "\u{feff}",
            "\r\n\r\n",
            "\0\0",
            "é[group é]\né = é",
            "[GROUP A]\nENABLED = TRUE\nBREAKPOINT = 1",
        ];
        for text in junk {
            let _ = BreakpointGroups::parse(text);
        }
        // Every prefix of a valid file: none may panic.
        for end in 0..=REALISTIC.len() {
            if REALISTIC.is_char_boundary(end) {
                let _ = BreakpointGroups::parse(&REALISTIC[..end]);
            }
        }
    }
}
