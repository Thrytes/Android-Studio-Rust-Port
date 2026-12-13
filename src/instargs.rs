//! Instrumentation runner arguments for the Test Runner.
//!
//! Android instrumentation tests receive extra values through
//! `-e`/`-P android.testInstrumentationRunnerArguments.<key>=<value>`, and the
//! runner echoes what it actually received in `INSTRUMENTATION_RESULT:` lines.
//! Building the command and checking the echo in one place keeps the run
//! configuration and the test console from drifting apart: an argument that
//! was typed but never delivered should be reported, not silently ignored.

/// Prefix Gradle uses for instrumentation runner arguments.
const PREFIX: &str = "android.testInstrumentationRunnerArguments.";

/// Marker the Test Runner writes when it prints an argument line.
const ARGS_MARKER: &str = "args:";

/// Parse argument lines into sorted `(key, value)` pairs.
///
/// Two spellings appear in run configurations and logs:
/// `-P android.testInstrumentationRunnerArguments.repro=123` and the shorter
/// `args: repro=123`. A key can be repeated (edited configuration, merged
/// defaults), so the last value wins; the final sort makes the result stable
/// regardless of line order.
pub fn parse(text: &str) -> Vec<(String, String)> {
    let mut args: Vec<(String, String)> = Vec::new();

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }

        let rest = if let Some(rest) = line.strip_prefix(ARGS_MARKER) {
            rest
        } else if let Some(rest) = line.strip_prefix("-P") {
            let rest = rest.trim_start();
            match rest.strip_prefix(PREFIX) {
                Some(rest) => rest,
                // A plain `-P` property is not an instrumentation argument.
                None => continue,
            }
        } else {
            continue;
        };

        // One line may carry several assignments separated by whitespace.
        for assignment in rest.split_whitespace() {
            let Some((key, value)) = assignment.split_once('=') else {
                continue;
            };
            let key = key.trim();
            if key.is_empty() {
                continue;
            }
            let value = value.trim();

            if let Some(existing) = args.iter_mut().find(|(name, _)| name == key) {
                existing.1 = value.to_string();
            } else {
                args.push((key.to_string(), value.to_string()));
            }
        }
    }

    args.sort_by(|left, right| left.0.cmp(&right.0));
    args
}

/// Build the `-P` arguments that pass `args` to the instrumentation runner.
pub fn command(args: &[(String, String)]) -> String {
    args.iter()
        .map(|(key, value)| format!("-P {PREFIX}{key}={value}"))
        .collect::<Vec<String>>()
        .join(" ")
}

/// Value the runner reported for `key`, if it was delivered.
///
/// The runner prints one `INSTRUMENTATION_RESULT: key=value` line per
/// argument. The last occurrence wins, matching the runner's own final report.
pub fn delivered(output: &str, key: &str) -> Option<String> {
    let mut found: Option<String> = None;

    for line in output.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix("INSTRUMENTATION_RESULT:") else {
            continue;
        };
        let Some((name, value)) = rest.trim().split_once('=') else {
            continue;
        };
        if name.trim() == key {
            found = Some(value.trim().to_string());
        }
    }

    found
}

/// Check every requested argument against the runner output.
///
/// Returns `missing <key>` for arguments the runner never reported and
/// `<key>: expected <a> got <b>` for arguments that arrived with another
/// value. Sorted so the console shows a stable list between runs.
pub fn verify(args: &[(String, String)], output: &str) -> Vec<String> {
    let mut problems: Vec<String> = Vec::new();

    for (key, expected) in args {
        match delivered(output, key) {
            None => problems.push(format!("missing {key}")),
            Some(got) if &got != expected => {
                problems.push(format!("{key}: expected {expected} got {got}"));
            }
            Some(_) => {}
        }
    }

    problems.sort();
    problems
}

/// One-line status for the console: `3 argument(s), 1 missing`.
pub fn summary(args: &[(String, String)], output: &str) -> String {
    // A mismatch is delivered, just wrong, so only absent keys count as missing.
    let missing = args
        .iter()
        .filter(|(key, _)| delivered(output, key).is_none())
        .count();
    format!("{} argument(s), {missing} missing", args.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUTPUT: &str = "\
INSTRUMENTATION_STATUS: class=com.example.ReproTest
INSTRUMENTATION_RESULT: repro=123
INSTRUMENTATION_RESULT: seed=7
INSTRUMENTATION_CODE: -1
";

    #[test]
    fn parse_reads_both_spellings_sorted() {
        let text = "args: seed=7\n-P android.testInstrumentationRunnerArguments.repro=123";
        assert_eq!(
            parse(text),
            vec![
                ("repro".to_string(), "123".to_string()),
                ("seed".to_string(), "7".to_string()),
            ]
        );
    }

    #[test]
    fn parse_keeps_last_value_of_repeated_key() {
        let text = "args: repro=1\n-P android.testInstrumentationRunnerArguments.repro=2";
        assert_eq!(parse(text), vec![("repro".to_string(), "2".to_string())]);
    }

    #[test]
    fn command_writes_runner_properties() {
        let args = vec![
            ("repro".to_string(), "123".to_string()),
            ("seed".to_string(), "7".to_string()),
        ];
        assert_eq!(
            command(&args),
            "-P android.testInstrumentationRunnerArguments.repro=123 -P android.testInstrumentationRunnerArguments.seed=7"
        );
    }

    #[test]
    fn delivered_finds_value_and_reports_missing() {
        assert_eq!(delivered(OUTPUT, "repro"), Some("123".to_string()));
        assert_eq!(delivered(OUTPUT, "absent"), None);
    }

    #[test]
    fn verify_is_empty_when_every_argument_arrives() {
        let args = vec![
            ("repro".to_string(), "123".to_string()),
            ("seed".to_string(), "7".to_string()),
        ];
        assert!(verify(&args, OUTPUT).is_empty());
    }

    #[test]
    fn verify_reports_missing_and_mismatch_sorted() {
        let args = vec![
            ("seed".to_string(), "8".to_string()),
            ("absent".to_string(), "1".to_string()),
        ];
        assert_eq!(
            verify(&args, OUTPUT),
            vec![
                "missing absent".to_string(),
                "seed: expected 8 got 7".to_string(),
            ]
        );
    }

    #[test]
    fn summary_counts_delivered_and_missing() {
        let args = vec![
            ("repro".to_string(), "123".to_string()),
            ("seed".to_string(), "7".to_string()),
            ("absent".to_string(), "1".to_string()),
        ];
        assert_eq!(summary(&args, OUTPUT), "3 argument(s), 1 missing");
    }

    #[test]
    fn empty_input_has_no_arguments() {
        assert!(parse("").is_empty());
        assert_eq!(command(&[]), "");
        assert_eq!(delivered("", "repro"), None);
        assert!(verify(&[], "").is_empty());
        assert_eq!(summary(&[], ""), "0 argument(s), 0 missing");
    }
}
