//! Choose the instrumentation runner for a launch configuration.
//!
//! A device can have more than one test runner installed, but `am instrument`
//! accepts exactly one component. Parsing keeps the picker deterministic,
//! choosing reports what is actually installed when the wanted runner is
//! missing, and the command builders share one component format.

/// Parse installed runner class names, one per line.
///
/// Blank lines and surrounding whitespace are ignored. The result is sorted and
/// deduplicated so the picker and error messages are stable regardless of the
/// order `pm` listed the packages in.
pub fn parse(text: &str) -> Vec<String> {
    let mut runners: Vec<String> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect();
    runners.sort();
    runners.dedup();
    runners
}

/// Pick `wanted` from `runners`, or explain which runners are available.
///
/// Matching is exact: the runner class is part of the instrumentation
/// component, so accepting a prefix could silently launch a different runner.
pub fn choose(runners: &[String], wanted: &str) -> Result<String, String> {
    if runners.iter().any(|runner| runner == wanted) {
        return Ok(wanted.to_string());
    }

    let available = if runners.is_empty() {
        "(none)".to_string()
    } else {
        runners.join(", ")
    };
    Err(format!(
        "runner not found: {wanted}; available: {available}"
    ))
}

/// Build the `package/runner` component that `am instrument` expects.
pub fn component(package: &str, runner: &str) -> String {
    format!("{package}/{runner}")
}

/// Build the adb command that launches one instrumentation runner.
pub fn launch_command(serial: &str, package: &str, runner: &str) -> String {
    format!(
        "adb -s {serial} shell am instrument -w {}",
        component(package, runner)
    )
}

/// One-line overview, e.g. `2 runner(s): androidx..., com...`.
pub fn summary(runners: &[String]) -> String {
    let mut text = format!("{} runner(s):", runners.len());
    for (index, runner) in runners.iter().enumerate() {
        // Entries are comma-separated; the heading already ends in a colon.
        if index > 0 {
            text.push(',');
        }
        text.push(' ');
        text.push_str(runner);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANDROIDX: &str = "androidx.test.runner.AndroidJUnitRunner";
    const ESPRESSO: &str = "com.example.EspressoRunner";

    fn runners() -> Vec<String> {
        vec![ANDROIDX.to_string(), ESPRESSO.to_string()]
    }

    #[test]
    fn parse_keeps_two_runners_sorted() {
        let text = "com.example.EspressoRunner\nandroidx.test.runner.AndroidJUnitRunner\n";
        assert_eq!(
            parse(text),
            vec![ANDROIDX.to_string(), ESPRESSO.to_string()]
        );
    }

    #[test]
    fn parse_ignores_blank_lines_and_duplicates() {
        let text = "\n  androidx.test.runner.AndroidJUnitRunner  \r\n\
                    com.example.EspressoRunner\n\
                    androidx.test.runner.AndroidJUnitRunner\n\n";
        assert_eq!(
            parse(text),
            vec![ANDROIDX.to_string(), ESPRESSO.to_string()]
        );
    }

    #[test]
    fn choose_returns_an_installed_runner() {
        assert_eq!(choose(&runners(), ANDROIDX), Ok(ANDROIDX.to_string()));
    }

    #[test]
    fn choose_missing_runner_lists_available_ones() {
        let err = choose(&runners(), "com.example.MissingRunner").unwrap_err();
        assert!(err.contains("com.example.MissingRunner"));
        assert!(err.contains(ANDROIDX));
        assert!(err.contains(ESPRESSO));
    }

    #[test]
    fn component_joins_package_and_runner() {
        assert_eq!(
            component("com.example.notes.test", ANDROIDX),
            "com.example.notes.test/androidx.test.runner.AndroidJUnitRunner"
        );
    }

    #[test]
    fn launch_command_names_the_runner_component() {
        assert_eq!(
            launch_command("emulator-5554", "com.example.notes.test", ANDROIDX),
            "adb -s emulator-5554 shell am instrument -w \
             com.example.notes.test/androidx.test.runner.AndroidJUnitRunner"
        );
    }

    #[test]
    fn summary_lists_each_runner() {
        assert_eq!(
            summary(&runners()),
            "2 runner(s): androidx.test.runner.AndroidJUnitRunner, com.example.EspressoRunner"
        );
    }

    #[test]
    fn empty_input_stays_empty() {
        assert!(parse("").is_empty());
        assert_eq!(summary(&[]), "0 runner(s):");
        assert_eq!(
            choose(&[], ANDROIDX),
            Err(format!("runner not found: {ANDROIDX}; available: (none)"))
        );
    }
}
