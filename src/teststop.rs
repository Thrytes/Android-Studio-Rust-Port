//! Stop a test run (parity item RS-233).
//!
//! Stopping a run leaves cases in every possible state: some finished, one
//! running, the rest still pending. Pending and running work is marked
//! interrupted so the report never shows unfinished cases as real outcomes,
//! and the next run can start without waiting for a stale running case.
//!
//! Input is line based (`com.app.FooTest.testA passed`), std only, and unknown
//! states fall back to pending so a newer runner cannot break the view.

/// Lifecycle of one test case.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaseState {
    Pending,
    Running,
    Passed,
    Failed,
    Skipped,
    Interrupted,
}

/// One test case and its last known state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Case {
    pub id: String,
    pub state: CaseState,
}

/// Parse one `id state` line per case.
///
/// Blank lines are ignored. A missing or unrecognized state is treated as
/// pending: the case exists, but nothing has finished yet.
pub fn parse_states(text: &str) -> Vec<Case> {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let id = parts.next()?;
            let state = parts
                .next()
                .map(parse_state)
                .unwrap_or(CaseState::Pending);
            Some(Case {
                id: id.to_string(),
                state,
            })
        })
        .collect()
}

/// Map a runner state token to the view's state, defaulting to pending.
fn parse_state(token: &str) -> CaseState {
    match token.to_ascii_lowercase().as_str() {
        "running" => CaseState::Running,
        "passed" => CaseState::Passed,
        "failed" => CaseState::Failed,
        "skipped" => CaseState::Skipped,
        "interrupted" => CaseState::Interrupted,
        // `pending` and any future/unknown token share the safe default: the
        // case is known but not finished, so it may still be run again.
        _ => CaseState::Pending,
    }
}

/// Mark all unfinished work as interrupted.
///
/// Finished cases keep their outcome: a pass or failure that already happened
/// is evidence, not something stopping the run can take away.
pub fn interrupt(cases: &[Case]) -> Vec<Case> {
    cases
        .iter()
        .map(|case| Case {
            id: case.id.clone(),
            state: match case.state {
                CaseState::Pending | CaseState::Running => CaseState::Interrupted,
                state => state,
            },
        })
        .collect()
}

/// Cases marked interrupted, in input order.
pub fn interrupted(cases: &[Case]) -> Vec<&Case> {
    cases
        .iter()
        .filter(|case| case.state == CaseState::Interrupted)
        .collect()
}

/// Whether a new run may start: nothing may still be running.
///
/// Interrupted cases are deliberately not running anymore, which is what
/// unblocks the next run after [`interrupt`].
pub fn can_start(cases: &[Case]) -> bool {
    !cases.iter().any(|case| case.state == CaseState::Running)
}

/// Prepare the next run: interrupted cases become pending again.
///
/// Everything else is kept, so a rerun can still show the previous outcomes
/// until the runner reports fresh ones.
pub fn next_run(cases: &[Case]) -> Vec<Case> {
    cases
        .iter()
        .map(|case| Case {
            id: case.id.clone(),
            state: if case.state == CaseState::Interrupted {
                CaseState::Pending
            } else {
                case.state
            },
        })
        .collect()
}

/// One-line outcome count, e.g.
/// `6 case(s): 2 passed, 1 failed, 1 skipped, 2 interrupted`.
///
/// Pending and running are transitional states and only contribute to the
/// total; the four counters describe the outcomes worth reporting.
pub fn summary(cases: &[Case]) -> String {
    let mut passed = 0;
    let mut failed = 0;
    let mut skipped = 0;
    let mut interrupted = 0;

    for case in cases {
        match case.state {
            CaseState::Passed => passed += 1,
            CaseState::Failed => failed += 1,
            CaseState::Skipped => skipped += 1,
            CaseState::Interrupted => interrupted += 1,
            CaseState::Pending | CaseState::Running => {}
        }
    }

    format!(
        "{} case(s): {} passed, {} failed, {} skipped, {} interrupted",
        cases.len(),
        passed,
        failed,
        skipped,
        interrupted
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn case(id: &str, state: CaseState) -> Case {
        Case {
            id: id.to_string(),
            state,
        }
    }

    #[test]
    fn parses_known_states() {
        let cases = parse_states(
            "com.app.FooTest.testA passed\n\
             com.app.FooTest.testB failed\n\
             com.app.FooTest.testC skipped\n\
             com.app.FooTest.testD running\n\
             com.app.FooTest.testE pending\n",
        );

        assert_eq!(cases.len(), 5);
        assert_eq!(cases[0].id, "com.app.FooTest.testA");
        assert_eq!(cases[0].state, CaseState::Passed);
        assert_eq!(cases[1].state, CaseState::Failed);
        assert_eq!(cases[2].state, CaseState::Skipped);
        assert_eq!(cases[3].state, CaseState::Running);
        assert_eq!(cases[4].state, CaseState::Pending);
    }

    #[test]
    fn unknown_state_is_pending() {
        let cases = parse_states("com.app.FooTest.testA not-a-state");

        assert_eq!(cases, vec![case("com.app.FooTest.testA", CaseState::Pending)]);
    }

    #[test]
    fn interrupt_marks_pending_and_running_only() {
        let cases = [
            case("pending", CaseState::Pending),
            case("running", CaseState::Running),
        ];

        assert_eq!(
            interrupt(&cases),
            vec![
                case("pending", CaseState::Interrupted),
                case("running", CaseState::Interrupted),
            ]
        );
    }

    #[test]
    fn interrupt_keeps_passed() {
        let cases = [case("passed", CaseState::Passed)];

        assert_eq!(interrupt(&cases), vec![case("passed", CaseState::Passed)]);
    }

    #[test]
    fn interrupted_lists_only_interrupted_cases() {
        let cases = [
            case("a", CaseState::Passed),
            case("b", CaseState::Interrupted),
            case("c", CaseState::Running),
            case("d", CaseState::Interrupted),
        ];

        let ids: Vec<&str> = interrupted(&cases)
            .into_iter()
            .map(|case| case.id.as_str())
            .collect();

        assert_eq!(ids, vec!["b", "d"]);
    }

    #[test]
    fn cannot_start_while_running() {
        let cases = [
            case("pending", CaseState::Pending),
            case("running", CaseState::Running),
        ];

        assert!(!can_start(&cases));
    }

    #[test]
    fn can_start_after_interrupt() {
        let cases = [case("running", CaseState::Running)];

        assert!(can_start(&interrupt(&cases)));
    }

    #[test]
    fn next_run_resets_interrupted_to_pending() {
        let cases = [
            case("interrupted", CaseState::Interrupted),
            case("passed", CaseState::Passed),
            case("failed", CaseState::Failed),
            case("skipped", CaseState::Skipped),
            case("pending", CaseState::Pending),
            case("running", CaseState::Running),
        ];

        assert_eq!(
            next_run(&cases),
            vec![
                case("interrupted", CaseState::Pending),
                case("passed", CaseState::Passed),
                case("failed", CaseState::Failed),
                case("skipped", CaseState::Skipped),
                case("pending", CaseState::Pending),
                case("running", CaseState::Running),
            ]
        );
    }

    #[test]
    fn summary_counts_outcomes() {
        let cases = [
            case("p1", CaseState::Passed),
            case("p2", CaseState::Passed),
            case("f", CaseState::Failed),
            case("s", CaseState::Skipped),
            case("i1", CaseState::Interrupted),
            case("i2", CaseState::Interrupted),
        ];

        assert_eq!(
            summary(&cases),
            "6 case(s): 2 passed, 1 failed, 1 skipped, 2 interrupted"
        );
    }

    #[test]
    fn empty_input_has_no_cases_and_can_start() {
        let cases = parse_states("");

        assert!(cases.is_empty());
        assert!(interrupted(&cases).is_empty());
        assert!(can_start(&cases));
        assert!(next_run(&cases).is_empty());
        assert_eq!(
            summary(&cases),
            "0 case(s): 0 passed, 0 failed, 0 skipped, 0 interrupted"
        );
    }
}
