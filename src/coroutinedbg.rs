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
        assert_eq!(summary(&[]), "0 coroutine(s): 0 suspended, 0 running, 0 other");
    }

    #[test]
    fn malformed_lines_are_skipped() {
        let coroutines = parse("SUSPENDED\nat Orphan.kt:1\n\n# note\nRUNNING ok");

        assert_eq!(coroutines.len(), 1);
        assert_eq!(coroutines[0].name, "ok");
        assert!(coroutines[0].stack.is_empty());
    }
}
