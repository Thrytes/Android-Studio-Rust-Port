//! Hide-passing toggle for the Test Results view.
//!
//! A large suite is mostly green, so the view can hide passing cases and keep
//! only the ones that need attention. Failures must stay visible even when the
//! toggle is on, otherwise the toggle could hide the reason a run stopped.
//! A case is `(name, passed)`; skipped cases count as not passing so they stay
//! visible too.
//!
//! Only the standard library is used, so the module compiles standalone.

/// Parse `name status` lines into `(name, passed)`.
///
/// Known statuses are `passed`/`pass`/`ok` and `failed`/`fail`/`error`/
/// `skipped`/`ignored`. The name may contain spaces; only the last token is
/// the status. Unknown statuses and blank lines are skipped.
pub fn parse(text: &str) -> Vec<(String, bool)> {
    let mut cases = Vec::new();

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }

        let tokens: Vec<&str> = line.split_whitespace().collect();
        let Some((last, name_tokens)) = tokens.split_last() else {
            continue;
        };
        if name_tokens.is_empty() {
            continue;
        }
        let Some(passed) = status(last) else {
            continue;
        };

        cases.push((name_tokens.join(" "), passed));
    }

    cases
}

/// Map a status word to its `passed` flag.
fn status(word: &str) -> Option<bool> {
    match word {
        "passed" | "pass" | "ok" => Some(true),
        // Skipped and ignored are not passing: hiding "passing" must not hide
        // cases the user still has to look at.
        "failed" | "fail" | "error" | "skipped" | "ignored" => Some(false),
        _ => None,
    }
}

/// Cases the view should show.
///
/// With `hide_passing` off every case is shown. With it on only non-passing
/// cases remain, so failures are always visible.
pub fn visible(cases: &[(String, bool)], hide_passing: bool) -> Vec<&(String, bool)> {
    cases
        .iter()
        .filter(|(_, passed)| !hide_passing || !passed)
        .collect()
}

/// Flip the toggle.
pub fn toggle(hide_passing: bool) -> bool {
    !hide_passing
}

/// Header line: pass and fail counts.
pub fn summary(cases: &[(String, bool)]) -> String {
    let passed = cases.iter().filter(|(_, passed)| *passed).count();
    format!(
        "{} test(s): {} passed, {} failed",
        cases.len(),
        passed,
        cases.len() - passed
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPORT: &str = "\
# results
testA passed
testB failed
testC skipped
testD passed
";

    #[test]
    fn parses_names_and_statuses() {
        let cases = parse("testA passed\ntestB failed");

        assert_eq!(
            cases,
            vec![
                ("testA".to_string(), true),
                ("testB".to_string(), false)
            ]
        );
    }

    #[test]
    fn skipped_and_ignored_are_not_passing() {
        let cases = parse("a skipped\nb ignored\nc ok");

        assert_eq!(
            cases,
            vec![
                ("a".to_string(), false),
                ("b".to_string(), false),
                ("c".to_string(), true)
            ]
        );
    }

    #[test]
    fn unknown_status_and_bare_word_are_skipped() {
        let cases = parse("testA passed\ntestB flaky\ntestC\n");

        assert_eq!(cases.len(), 1);
        assert_eq!(cases[0].0, "testA");
    }

    #[test]
    fn hide_passing_keeps_failures() {
        let cases = parse(REPORT);
        let shown = visible(&cases, true);

        assert_eq!(shown.len(), 2);
        assert_eq!(shown[0].0, "testB");
        assert_eq!(shown[1].0, "testC");
    }

    #[test]
    fn hide_passing_off_shows_everything() {
        let cases = parse(REPORT);

        assert_eq!(visible(&cases, false).len(), 4);
    }

    #[test]
    fn toggle_flips() {
        assert!(toggle(false));
        assert!(!toggle(true));
    }

    #[test]
    fn summary_counts_passes() {
        let cases = parse(REPORT);

        assert_eq!(summary(&cases), "4 test(s): 2 passed, 2 failed");
        assert_eq!(summary(&[]), "0 test(s): 0 passed, 0 failed");
    }
}
