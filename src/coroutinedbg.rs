//! Kotlin coroutine debugging: suspended coroutines and their call stacks.
//!
//! A coroutine-aware debugger lists one line per coroutine with its state and
//! the frames it is parked on, for example
//! `SUSPENDED com.app.loadUser at Main.kt:12`. Callers may follow on indented
//! `at ...` continuation lines. [`parse`] reads that listing, [`suspended`]
//! keeps only resumable entries, [`resume_plan`] renders the console commands
//! for one resume and [`summary`] gives the header line.
//!
//! Only the standard library is used, so the module compiles standalone.

/// One coroutine as reported by the debugger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Coroutine {
    /// Debug name, such as `com.app.loadUser`.
    pub name: String,
    /// Upper-case state token, such as `SUSPENDED` or `RUNNING`.
    pub state: String,
    /// Frames from innermost to outermost, as `File.kt:line`.
    pub stack: Vec<String>,
}

/// Parse a coroutine listing.
///
/// Each coroutine starts with `<STATE> <name> [at <frame>]...`; a following
/// line that begins with `at ` appends another frame to the coroutine above.
/// Blank lines and `#` comments are ignored, and a line without a state token
/// or name is skipped. States are upper-cased so `suspended` and `SUSPENDED`
/// compare equal.
pub fn parse(text: &str) -> Vec<Coroutine> {
    let mut coroutines: Vec<Coroutine> = Vec::new();

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }

        if let Some(frame) = line.strip_prefix("at ") {
            // Continuation lines belong to the coroutine above; a stray frame
            // without a coroutine has nothing to attach to and is dropped.
            if let Some(last) = coroutines.last_mut() {
                let frame = frame.trim();
                if !frame.is_empty() {
                    last.stack.push(frame.to_string());
                }
            }
            continue;
        }

        let mut fields = line.splitn(2, char::is_whitespace);
        let state = fields.next().unwrap_or("");
        let rest = fields.next().unwrap_or("").trim();
        if state.is_empty() || rest.is_empty() {
            continue;
        }

        // Everything after the state is `name [at frame]...`; only the first
        // ` at ` separates the name from the frames.
        let (name, frames) = match rest.find(" at ") {
            Some(position) => (&rest[..position], &rest[position + " at ".len()..]),
            None => (rest, ""),
        };
        if name.is_empty() {
            continue;
        }

        coroutines.push(Coroutine {
            name: name.to_string(),
            state: state.to_ascii_uppercase(),
            stack: split_frames(frames),
        });
    }

    coroutines
}

/// Split `A.kt:1 at B.kt:2` into its frames.
fn split_frames(text: &str) -> Vec<String> {
    text.split(" at ")
        .map(str::trim)
        .filter(|frame| !frame.is_empty())
        .map(str::to_string)
        .collect()
}

/// Coroutines that are suspended and can therefore be resumed.
pub fn suspended(coroutines: &[Coroutine]) -> Vec<&Coroutine> {
    coroutines
        .iter()
        .filter(|coroutine| coroutine.state.eq_ignore_ascii_case("SUSPENDED"))
        .collect()
}

/// Console commands that resume a suspended coroutine.
///
/// A running coroutine cannot be resumed, so its plan is empty. The plan
/// selects the coroutine, lists the frames from innermost to outermost (the
/// order the resume continues in) and finally resumes it.
pub fn resume_plan(coroutine: &Coroutine) -> Vec<String> {
    if !coroutine.state.eq_ignore_ascii_case("SUSPENDED") {
        return Vec::new();
    }

    let mut plan = vec![format!("select {}", coroutine.name)];
    for (index, frame) in coroutine.stack.iter().enumerate() {
        plan.push(format!("frame {index} {frame}"));
    }
    plan.push(format!("resume {}", coroutine.name));
    plan
}

/// Header line: total count plus a breakdown by state.
pub fn summary(coroutines: &[Coroutine]) -> String {
    let mut suspended = 0;
    let mut running = 0;
    let mut other = 0;

    for coroutine in coroutines {
        if coroutine.state.eq_ignore_ascii_case("SUSPENDED") {
            suspended += 1;
        } else if coroutine.state.eq_ignore_ascii_case("RUNNING") {
            running += 1;
        } else {
            other += 1;
        }
    }

    format!(
        "{} coroutine(s): {} suspended, {} running, {} other",
        coroutines.len(),
        suspended,
        running,
        other
    )
}

/// One stack frame split into its source path and 1-based line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameLocation {
    pub path: String,
    pub line: usize,
}

/// Parse `File.kt:12` (or `C:\proj\File.kt:12`) into a navigable location.
///
/// The line marker is the last `:<digits>` because a Windows path already
/// contains a colon. A frame without a positive line or a path is not
/// navigable and returns `None`.
pub fn frame_location(frame: &str) -> Option<FrameLocation> {
    let frame = frame
        .trim()
        .strip_prefix("at ")
        .unwrap_or(frame.trim())
        .trim();
    let colon = frame.rfind(':')?;
    let line: usize = frame[colon + 1..].trim().parse().ok()?;
    let path = frame[..colon].trim();
    if line == 0 || path.is_empty() {
        return None;
    }
    Some(FrameLocation {
        path: path.to_string(),
        line,
    })
}

/// The coroutine with this exact name, else the first one ending in `.<name>`.
///
/// The suffix rule lets a short `loadUser` select `com.app.loadUser` when the
/// full debug name is not known.
pub fn find<'a>(coroutines: &'a [Coroutine], name: &str) -> Option<&'a Coroutine> {
    coroutines
        .iter()
        .find(|coroutine| coroutine.name == name)
        .or_else(|| {
            let suffix = format!(".{name}");
            coroutines
                .iter()
                .find(|coroutine| coroutine.name.ends_with(&suffix))
        })
}

/// Case-insensitive name substring and exact state filter.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Filter {
    pub name: Option<String>,
    pub state: Option<String>,
}

impl Filter {
    /// Whether one coroutine passes every set part of the filter.
    pub fn matches(&self, coroutine: &Coroutine) -> bool {
        let name_ok = match &self.name {
            Some(query) => coroutine
                .name
                .to_ascii_lowercase()
                .contains(&query.to_ascii_lowercase()),
            None => true,
        };
        let state_ok = match &self.state {
            Some(state) => coroutine.state.eq_ignore_ascii_case(state),
            None => true,
        };
        name_ok && state_ok
    }
}

/// Keep at most `limit` innermost frames, returning how many were dropped.
///
/// The outermost frames are the ones further from the suspension point, so
/// they go first when the panel is bounded.
pub fn truncate_stack(coroutine: &mut Coroutine, limit: usize) -> usize {
    if coroutine.stack.len() <= limit {
        return 0;
    }
    let hidden = coroutine.stack.len() - limit;
    coroutine.stack.truncate(limit);
    hidden
}

/// Selection and filtering state for the coroutine panel.
///
/// `selected` is an index into the listing, not into the filtered rows, so a
/// selection stays stable while the filter changes. `hidden_frames` counts
/// frames dropped by `stack_limit` across the last load.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CoroutineView {
    pub coroutines: Vec<Coroutine>,
    pub selected: usize,
    pub filter: Filter,
    /// Frames kept per coroutine; 0 keeps every frame.
    pub stack_limit: usize,
    pub hidden_frames: usize,
}

impl CoroutineView {
    /// An empty view that keeps every frame.
    pub fn new() -> Self {
        Self::default()
    }

    /// Replace the listing and reset the selection. Returns the row count.
    pub fn load(&mut self, text: &str) -> usize {
        self.coroutines = parse(text);
        self.hidden_frames = 0;
        if self.stack_limit > 0 {
            for coroutine in &mut self.coroutines {
                self.hidden_frames += truncate_stack(coroutine, self.stack_limit);
            }
        }
        self.selected = 0;
        self.coroutines.len()
    }

    /// Listing indices of the rows that pass the filter, in order.
    pub fn visible(&self) -> Vec<usize> {
        self.coroutines
            .iter()
            .enumerate()
            .filter(|(_, coroutine)| self.filter.matches(coroutine))
            .map(|(index, _)| index)
            .collect()
    }

    /// Select a row by its listing index.
    pub fn select(&mut self, index: usize) -> bool {
        if index >= self.coroutines.len() {
            return false;
        }
        self.selected = index;
        true
    }

    /// The selected coroutine, even when the filter hides it.
    pub fn selected(&self) -> Option<&Coroutine> {
        self.coroutines.get(self.selected)
    }

    /// Header: state summary, then filter and truncation counts when they bite.
    pub fn header(&self) -> String {
        let visible = self.visible().len();
        let mut text = summary(&self.coroutines);
        if visible != self.coroutines.len() {
            text.push_str(&format!("; {visible} shown"));
        }
        if self.hidden_frames > 0 {
            text.push_str(&format!("; {} frame(s) hidden", self.hidden_frames));
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LISTING: &str = "\
# Coroutines
SUSPENDED com.app.loadUser at Main.kt:12
    at Network.kt:88
RUNNING com.app.tick at Timer.kt:5 at Loop.kt:20
CREATED com.app.idle
";

    #[test]
    fn parses_states_names_and_frames() {
        let coroutines = parse(LISTING);

        assert_eq!(coroutines.len(), 3);
        assert_eq!(coroutines[0].name, "com.app.loadUser");
        assert_eq!(coroutines[0].state, "SUSPENDED");
        assert_eq!(coroutines[1].name, "com.app.tick");
        assert_eq!(coroutines[1].state, "RUNNING");
        assert_eq!(coroutines[2].name, "com.app.idle");
        assert_eq!(coroutines[2].state, "CREATED");
        assert!(coroutines[2].stack.is_empty());
    }

    #[test]
    fn continuation_line_appends_to_previous_stack() {
        let coroutines = parse(LISTING);

        assert_eq!(
            coroutines[0].stack,
            vec!["Main.kt:12".to_string(), "Network.kt:88".to_string()]
        );
    }

    #[test]
    fn inline_frames_are_split() {
        let coroutines = parse(LISTING);

        assert_eq!(
            coroutines[1].stack,
            vec!["Timer.kt:5".to_string(), "Loop.kt:20".to_string()]
        );
    }

    #[test]
    fn state_is_case_insensitive() {
        let coroutines = parse("suspended com.app.wait at A.kt:1");

        assert_eq!(coroutines[0].state, "SUSPENDED");
        assert_eq!(suspended(&coroutines).len(), 1);
    }

    #[test]
    fn suspended_keeps_only_suspended_coroutines() {
        let coroutines = parse(LISTING);
        let waiting = suspended(&coroutines);

        assert_eq!(waiting.len(), 1);
        assert_eq!(waiting[0].name, "com.app.loadUser");
    }

    #[test]
    fn resume_plan_selects_frames_then_resumes() {
        let coroutines = parse(LISTING);

        assert_eq!(
            resume_plan(&coroutines[0]),
            vec![
                "select com.app.loadUser".to_string(),
                "frame 0 Main.kt:12".to_string(),
                "frame 1 Network.kt:88".to_string(),
                "resume com.app.loadUser".to_string(),
            ]
        );
    }

    #[test]
    fn running_coroutine_has_no_resume_plan() {
        let coroutines = parse(LISTING);

        assert!(resume_plan(&coroutines[1]).is_empty());
    }

    #[test]
    fn summary_counts_each_state() {
        let coroutines = parse(LISTING);

        assert_eq!(
            summary(&coroutines),
            "3 coroutine(s): 1 suspended, 1 running, 1 other"
        );
        assert_eq!(
            summary(&[]),
            "0 coroutine(s): 0 suspended, 0 running, 0 other"
        );
    }

    #[test]
    fn malformed_lines_are_skipped() {
        let coroutines = parse("SUSPENDED\nat Orphan.kt:1\n\n# note\nRUNNING ok");

        assert_eq!(coroutines.len(), 1);
        assert_eq!(coroutines[0].name, "ok");
        assert!(coroutines[0].stack.is_empty());
    }

    #[test]
    fn frame_location_parses_the_last_line_marker() {
        assert_eq!(
            frame_location("Main.kt:12"),
            Some(FrameLocation {
                path: "Main.kt".to_string(),
                line: 12
            })
        );
        assert_eq!(
            frame_location(r"at C:\proj\Main.kt:7"),
            Some(FrameLocation {
                path: r"C:\proj\Main.kt".to_string(),
                line: 7
            })
        );
    }

    #[test]
    fn frame_location_rejects_non_navigable_frames() {
        assert_eq!(frame_location("Main.kt"), None);
        assert_eq!(frame_location("Main.kt:0"), None);
        assert_eq!(frame_location("Main.kt:abc"), None);
        assert_eq!(frame_location(":12"), None);
        assert_eq!(frame_location(""), None);
    }

    #[test]
    fn find_prefers_the_exact_name_then_a_suffix() {
        let coroutines = parse(LISTING);
        assert_eq!(find(&coroutines, "com.app.tick").unwrap().state, "RUNNING");
        assert_eq!(
            find(&coroutines, "loadUser").unwrap().name,
            "com.app.loadUser"
        );
        assert_eq!(find(&coroutines, "missing"), None);
    }

    #[test]
    fn filter_matches_name_and_state() {
        let coroutines = parse(LISTING);
        let by_name = Filter {
            name: Some("LOAD".to_string()),
            state: None,
        };
        assert!(by_name.matches(&coroutines[0]));
        assert!(!by_name.matches(&coroutines[1]));

        let by_state = Filter {
            name: None,
            state: Some("running".to_string()),
        };
        assert!(by_state.matches(&coroutines[1]));
        assert!(!by_state.matches(&coroutines[0]));
        assert!(Filter::default().matches(&coroutines[2]));
    }

    #[test]
    fn truncate_stack_keeps_the_innermost_frames() {
        let mut coroutine = parse(LISTING)[0].clone();
        assert_eq!(truncate_stack(&mut coroutine, 1), 1);
        assert_eq!(coroutine.stack, vec!["Main.kt:12".to_string()]);
        assert_eq!(truncate_stack(&mut coroutine, 5), 0);
    }

    #[test]
    fn view_loads_selects_and_filters() {
        let mut view = CoroutineView::new();
        assert_eq!(view.load(LISTING), 3);
        assert_eq!(view.selected().unwrap().name, "com.app.loadUser");
        assert!(view.select(2));
        assert!(!view.select(9));
        assert_eq!(view.selected().unwrap().name, "com.app.idle");

        view.filter.state = Some("SUSPENDED".to_string());
        assert_eq!(view.visible(), vec![0]);
        assert_eq!(
            view.header(),
            "3 coroutine(s): 1 suspended, 1 running, 1 other; 1 shown"
        );
    }

    #[test]
    fn view_reports_hidden_frames() {
        let mut view = CoroutineView::new();
        view.stack_limit = 1;
        view.load(LISTING);
        assert_eq!(view.hidden_frames, 2);
        assert!(view.header().ends_with("; 2 frame(s) hidden"));
        assert_eq!(view.coroutines[0].stack.len(), 1);
    }
}
