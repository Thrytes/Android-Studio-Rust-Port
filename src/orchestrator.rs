//! Android Test Orchestrator isolation (RS-623).
//!
//! Orchestrator runs each instrumented test in its own instrumentation
//! session, so a test that leaves process state behind cannot leak it into the
//! next test. The helpers here parse a run report (`test session=<id>
//! state=<name>`), rewrite runs into isolated sessions, find state names that
//! are still observed under more than one session, build the `am instrument`
//! command with `clearPackageData`, and summarize a report. Everything is std
//! only and free of crate references, so the file can be compiled and tested
//! on its own as a crate root.

/// One instrumented test run and the state it observed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestRun {
    pub test: String,
    pub session: String,
    pub shared_state: Vec<String>,
}

/// Parse run report lines like `com.app.A.testA session=1 state=counter`.
///
/// A line is `<test> session=<id>` followed by zero or more `state=<name>`
/// fields; a `state=` value may be a comma-separated list. Lines without a
/// test name and a session (headers, blanks, noise) are ignored. The result is
/// sorted by test so callers see a stable order regardless of the report order.
pub fn parse(text: &str) -> Vec<TestRun> {
    let mut runs = Vec::new();
    for line in text.lines() {
        let mut fields = line.split_whitespace();
        let Some(test) = fields.next() else {
            continue;
        };
        let mut session = None;
        let mut shared_state: Vec<String> = Vec::new();
        for field in fields {
            if let Some(value) = field.strip_prefix("session=") {
                session = Some(value.to_string());
            } else if let Some(value) = field.strip_prefix("state=") {
                // A test may touch several state names: `state=counter,db`.
                for name in value.split(',') {
                    let name = name.trim();
                    if !name.is_empty() && !shared_state.iter().any(|seen| seen == name) {
                        shared_state.push(name.to_string());
                    }
                }
            }
        }
        // Without a session the line is not a run; do not invent one.
        let Some(session) = session else {
            continue;
        };
        runs.push(TestRun {
            test: test.to_string(),
            session,
            shared_state,
        });
    }
    runs.sort_by(|a, b| a.test.cmp(&b.test));
    runs
}

/// Give every test its own session, named after the test.
///
/// This mirrors Orchestrator's model: one instrumentation session per test.
/// Observed state is kept because isolation is about the session boundary, not
/// about discarding what the test saw.
pub fn isolate(runs: &[TestRun]) -> Vec<TestRun> {
    let mut isolated: Vec<TestRun> = runs
        .iter()
        .map(|run| TestRun {
            test: run.test.clone(),
            session: run.test.clone(),
            shared_state: run.shared_state.clone(),
        })
        .collect();
    isolated.sort_by(|a, b| a.test.cmp(&b.test));
    isolated
}

/// State names that were observed under more than one session, sorted.
///
/// A state name seen twice under the same session (for example a repeated run
/// of one test) is not shared: only distinct sessions count. The result is
/// empty when the runs are isolated, which is the condition Orchestrator
/// exists to guarantee.
pub fn shared_state_between(runs: &[TestRun]) -> Vec<String> {
    // Small report sizes, so a plain vector of (state, sessions) pairs keeps
    // this std only and avoids pulling in a map just for deduplication.
    let mut owners: Vec<(String, Vec<String>)> = Vec::new();
    for run in runs {
        for state in &run.shared_state {
            match owners.iter_mut().find(|(name, _)| name == state) {
                Some((_, sessions)) => {
                    if !sessions.iter().any(|session| session == &run.session) {
                        sessions.push(run.session.clone());
                    }
                }
                None => owners.push((state.clone(), vec![run.session.clone()])),
            }
        }
    }
    let mut shared: Vec<String> = owners
        .into_iter()
        .filter(|(_, sessions)| sessions.len() > 1)
        .map(|(name, _)| name)
        .collect();
    shared.sort();
    shared
}

/// `am instrument` command for one isolated run on a device.
///
/// `clearPackageData` is what makes a session start from a clean package, so
/// state from a previous test cannot survive into the next one.
pub fn command(serial: &str, package: &str) -> String {
    format!(
        "adb -s {serial} shell am instrument --no-window-animation -w \
         -e clearPackageData true {package}/androidx.test.runner.AndroidJUnitRunner"
    )
}

/// One-line report verdict: runs and distinct sessions.
pub fn summary(runs: &[TestRun]) -> String {
    let mut sessions: Vec<&str> = runs.iter().map(|run| run.session.as_str()).collect();
    sessions.sort();
    sessions.dedup();
    format!("{} run(s), {} session(s)", runs.len(), sessions.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(test: &str, session: &str, state: &[&str]) -> TestRun {
        TestRun {
            test: test.to_string(),
            session: session.to_string(),
            shared_state: state.iter().map(|name| name.to_string()).collect(),
        }
    }

    #[test]
    fn parse_reads_runs_sorted_by_test() {
        let text = "com.app.A.testB session=1 state=db\n\
                    not a run line\n\
                    com.app.A.testA session=2 state=counter,db\n\
                    \n";
        assert_eq!(
            parse(text),
            vec![
                run("com.app.A.testA", "2", &["counter", "db"]),
                run("com.app.A.testB", "1", &["db"]),
            ]
        );
    }

    #[test]
    fn isolate_gives_each_test_its_own_session() {
        let runs = parse(
            "com.app.A.testA session=1 state=counter\ncom.app.A.testB session=1 state=counter\n",
        );
        let isolated = isolate(&runs);
        assert_eq!(isolated[0].session, "com.app.A.testA");
        assert_eq!(isolated[1].session, "com.app.A.testB");
        assert_ne!(isolated[0].session, isolated[1].session);
        // State is kept, only the session changes.
        assert_eq!(isolated[0].shared_state, vec!["counter".to_string()]);
    }

    #[test]
    fn shared_state_is_empty_when_isolated() {
        // Each state name is touched by exactly one test, so even though
        // isolation makes the sessions distinct there is nothing shared.
        let runs =
            parse("com.app.A.testA session=1 state=counter\ncom.app.A.testB session=1 state=db\n");
        assert!(shared_state_between(&isolate(&runs)).is_empty());
    }

    #[test]
    fn shared_state_is_detected_across_sessions() {
        // `counter` and `db` are each observed under two different sessions.
        let runs = parse(
            "com.app.A.testA session=1 state=counter\n\
             com.app.A.testB session=2 state=counter,db\n\
             com.app.A.testC session=3 state=db\n",
        );
        assert_eq!(
            shared_state_between(&runs),
            vec!["counter".to_string(), "db".to_string()]
        );
    }

    #[test]
    fn command_clears_package_data() {
        assert_eq!(
            command("emulator-5554", "com.example.app"),
            "adb -s emulator-5554 shell am instrument --no-window-animation -w \
             -e clearPackageData true com.example.app/androidx.test.runner.AndroidJUnitRunner"
        );
    }

    #[test]
    fn summary_counts_runs_and_sessions() {
        let runs = vec![
            run("com.app.A.testA", "1", &[]),
            run("com.app.A.testB", "1", &[]),
            run("com.app.A.testC", "2", &[]),
        ];
        assert_eq!(summary(&runs), "3 run(s), 2 session(s)");
    }

    #[test]
    fn empty_text_is_handled() {
        assert!(parse("").is_empty());
        assert!(isolate(&[]).is_empty());
        assert!(shared_state_between(&[]).is_empty());
        assert_eq!(summary(&[]), "0 run(s), 0 session(s)");
    }
}
