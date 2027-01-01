//! Breakpoint storage and stepping state machine shared between a DAP session
//! and a Dart runtime `DebugHook`.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

/// Action returned by the controller to the VM after inspecting a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DebugAction {
    Continue,
    Pause,
    Stop,
}

/// Active stepping granularity requested by the debugger client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepMode {
    Run,
    PauseNext,
    StepIn,
    StepOver { target_depth: usize },
    StepOut { target_depth: usize },
}

/// One verified source breakpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Breakpoint {
    pub id: u64,
    pub path: PathBuf,
    pub line: u32,
    pub verified: bool,
    pub condition: Option<String>,
}

/// Variable snapshot reported in DAP `variables` responses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VariableSnapshot {
    pub name: String,
    pub value: String,
    pub type_name: String,
}

/// Stack frame snapshot reported in DAP `stackTrace` responses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameSnapshot {
    pub id: u64,
    pub name: String,
    pub source_path: Option<PathBuf>,
    pub line: u32,
    pub column: u32,
    pub locals: Vec<VariableSnapshot>,
}

/// Complete paused execution state captured at a stop event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebugSnapshot {
    pub reason: String,
    pub frames: Vec<FrameSnapshot>,
}

/// Manages source breakpoints and stepping transitions deterministically.
#[derive(Debug)]
pub struct BreakpointController {
    next_bp_id: u64,
    breakpoints: HashMap<PathBuf, Vec<Breakpoint>>,
    lines_by_file: HashMap<PathBuf, BTreeSet<u32>>,
    step_mode: StepMode,
    last_line: Option<(PathBuf, u32)>,
    stop_requested: bool,
    pub last_snapshot: Option<DebugSnapshot>,
}

impl Default for BreakpointController {
    fn default() -> Self {
        Self::new()
    }
}

impl BreakpointController {
    pub fn new() -> Self {
        Self {
            next_bp_id: 1,
            breakpoints: HashMap::new(),
            lines_by_file: HashMap::new(),
            step_mode: StepMode::Run,
            last_line: None,
            stop_requested: false,
            last_snapshot: None,
        }
    }

    /// Replace all breakpoints for `path` (per DAP `setBreakpoints` semantics).
    pub fn set_breakpoints(
        &mut self,
        path: &Path,
        lines: &[u32],
        conditions: &[Option<String>],
    ) -> Vec<Breakpoint> {
        let key = normalize_bp_path(path);
        let mut list = Vec::with_capacity(lines.len());
        let mut set = BTreeSet::new();
        for (i, &line) in lines.iter().enumerate() {
            let id = self.next_bp_id;
            self.next_bp_id += 1;
            let condition = conditions.get(i).cloned().flatten();
            set.insert(line);
            list.push(Breakpoint {
                id,
                path: path.to_path_buf(),
                line,
                verified: line > 0,
                condition,
            });
        }
        self.breakpoints.insert(key.clone(), list.clone());
        self.lines_by_file.insert(key, set);
        list
    }

    pub fn has_breakpoint(&self, path: &Path, line: u32) -> bool {
        let key = normalize_bp_path(path);
        self.lines_by_file
            .get(&key)
            .is_some_and(|set| set.contains(&line))
    }

    pub fn request_continue(&mut self) {
        self.step_mode = StepMode::Run;
        self.last_snapshot = None;
    }

    pub fn request_pause(&mut self) {
        self.step_mode = StepMode::PauseNext;
    }

    pub fn request_step_in(&mut self) {
        self.step_mode = StepMode::StepIn;
        self.last_snapshot = None;
    }

    pub fn request_step_over(&mut self, current_depth: usize) {
        self.step_mode = StepMode::StepOver {
            target_depth: current_depth,
        };
        self.last_snapshot = None;
    }

    pub fn request_step_out(&mut self, current_depth: usize) {
        self.step_mode = StepMode::StepOut {
            target_depth: current_depth.saturating_sub(1),
        };
        self.last_snapshot = None;
    }

    pub fn request_stop(&mut self) {
        self.stop_requested = true;
    }

    pub fn step_mode(&self) -> StepMode {
        self.step_mode
    }

    /// Evaluate whether the VM should pause at `(path, line, depth)`.
    /// Returns `Some(reason)` when execution should stop at this site.
    pub fn should_pause(&mut self, path: &Path, line: u32, depth: usize) -> Option<&'static str> {
        if self.stop_requested {
            return None;
        }
        let key = normalize_bp_path(path);
        let cur = (key.clone(), line);
        let line_changed = self.last_line.as_ref() != Some(&cur);
        self.last_line = Some(cur);

        if line_changed && self.has_breakpoint(path, line) {
            self.step_mode = StepMode::Run;
            return Some("breakpoint");
        }
        match self.step_mode {
            StepMode::Run => None,
            StepMode::PauseNext => {
                self.step_mode = StepMode::Run;
                Some("pause")
            }
            StepMode::StepIn if line_changed => {
                self.step_mode = StepMode::Run;
                Some("step")
            }
            StepMode::StepOver { target_depth } if line_changed && depth <= target_depth => {
                self.step_mode = StepMode::Run;
                Some("step")
            }
            StepMode::StepOut { target_depth } if depth <= target_depth => {
                self.step_mode = StepMode::Run;
                Some("step")
            }
            _ => None,
        }
    }

    /// Return the final [`DebugAction`] for a VM hook call.
    pub fn action(&self) -> DebugAction {
        if self.stop_requested {
            DebugAction::Stop
        } else {
            DebugAction::Continue
        }
    }

    /// Return breakpoints currently registered for `path`.
    pub fn breakpoints_for(&self, path: &Path) -> Vec<Breakpoint> {
        self.breakpoints
            .get(&normalize_bp_path(path))
            .cloned()
            .unwrap_or_default()
    }
}

fn normalize_bp_path(path: &Path) -> PathBuf {
    let raw = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    #[cfg(windows)]
    {
        let s = raw.to_string_lossy();
        let stripped = if let Some(unc) = s.strip_prefix(r"\\?\UNC\") {
            format!(r"\\{unc}")
        } else if let Some(local) = s.strip_prefix(r"\\?\") {
            local.to_string()
        } else {
            s.into_owned()
        };
        return PathBuf::from(stripped.replace('/', "\\").to_ascii_lowercase());
    }
    #[cfg(not(windows))]
    {
        raw
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breakpoint_and_step_transitions() {
        let mut ctrl = BreakpointController::new();
        let file = PathBuf::from("main.dart");
        let bps = ctrl.set_breakpoints(&file, &[3, 8], &[None, None]);
        assert_eq!(bps.len(), 2);
        assert!(bps[0].verified);

        assert_eq!(ctrl.should_pause(&file, 2, 1), None);
        assert_eq!(ctrl.should_pause(&file, 3, 1), Some("breakpoint"));
        // Same line does not double-fire.
        assert_eq!(ctrl.should_pause(&file, 3, 1), None);

        ctrl.request_step_over(1);
        // Inside callee (depth 2) should NOT pause on step over.
        assert_eq!(ctrl.should_pause(&file, 4, 2), None);
        // Returning to depth 1 pauses.
        assert_eq!(ctrl.should_pause(&file, 5, 1), Some("step"));

        ctrl.request_step_out(2);
        assert_eq!(ctrl.should_pause(&file, 6, 2), None);
        assert_eq!(ctrl.should_pause(&file, 7, 1), Some("step"));

        ctrl.request_stop();
        assert_eq!(ctrl.action(), DebugAction::Stop);
    }
}
