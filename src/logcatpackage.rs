//! Package filtering for the device log stream.
//!
//! A running app shares the log with every other process on the device. These
//! helpers map a package to the pids that `ps -A` reports for it, then keep
//! only the log lines whose pid belongs to that package.

/// True for the single-letter Android log priorities (including `A` for
/// assert), used to recognise log lines instead of arbitrary text.
fn is_level_char(c: char) -> bool {
    matches!(c, 'V' | 'D' | 'I' | 'W' | 'E' | 'F' | 'A')
}

/// True when the token starts with a log priority letter.
fn is_level(token: &str) -> bool {
    token.chars().next().map_or(false, is_level_char)
}

/// Extract the pid from a `logcat -v threadtime` line
/// (`06-11 12:00:00.123  1234  5678 I Tag: msg`) or from the brief format
/// (`I/Tag ( 1234): msg`).
///
/// Lines that are not log entries - adb errors, stream separators, blank
/// lines - have no pid and return `None`.
pub fn parse_pid(line: &str) -> Option<i32> {
    let tokens: Vec<&str> = line.split_whitespace().collect();

    // Threadtime: date, time, pid, tid, level, tag, message. The date and
    // time shapes are the reliable marker; the numeric fields disambiguate
    // from a message that merely starts with numbers.
    if tokens.len() >= 5 && tokens[0].contains('-') && tokens[1].contains(':') {
        let pid = tokens[2].parse().ok()?;
        tokens[3].parse::<i32>().ok()?;
        if !is_level(tokens[4]) {
            return None;
        }
        return Some(pid);
    }

    // Brief: `I/Tag ( 1234): msg`. The tag can itself look like a pid, so
    // only the digits inside the parentheses are trusted.
    let first = tokens.first()?;
    let mut chars = first.chars();
    let level = chars.next()?;
    if chars.next() != Some('/') || !is_level_char(level) {
        return None;
    }
    // Skip only the `I/` prefix so a `(` in the tag cannot be mistaken for
    // the pid delimiter, while both `I/Tag ( 1234)` and `I/1234( 5678)`
    // still find their opening parenthesis.
    let open = 2 + line[2..].find('(')?;
    let rest = line[open + 1..].trim_start();
    let digits = rest.chars().take_while(|c| c.is_ascii_digit()).count();
    // Digits must be followed by `)`; otherwise this is a message that
    // happens to contain `(` and not the brief pid field.
    if digits == 0 || !rest[digits..].starts_with(')') {
        return None;
    }
    rest[..digits].parse().ok()
}

/// Pids of every process named `package` or `package:<process>` (for
/// example `com.app:remote`), read from `ps -A` output.
///
/// The result is sorted and deduplicated so callers can compare or display
/// it deterministically.
pub fn pids_for(ps_output: &str, package: &str) -> Vec<i32> {
    let mut pids = Vec::new();
    for line in ps_output.lines() {
        let mut fields = line.split_whitespace();
        let Some(first) = fields.next() else {
            continue;
        };
        // Android's `ps -A` puts USER before PID; a desktop ps puts PID
        // first. Accept either so the same parser serves both fixtures.
        let pid = match first.parse::<i32>() {
            Ok(pid) => pid,
            Err(_) => match fields.next().and_then(|field| field.parse::<i32>().ok()) {
                Some(pid) => pid,
                None => continue,
            },
        };
        // The process name is the last column, after the padded size and
        // state fields. Header lines fail the pid parse above and never
        // reach here.
        let Some(name) = line.split_whitespace().last() else {
            continue;
        };
        let matches = name == package
            || name
                .strip_prefix(package)
                .map_or(false, |suffix| suffix.starts_with(':') && suffix.len() > 1);
        if matches {
            pids.push(pid);
        }
    }
    pids.sort_unstable();
    pids.dedup();
    pids
}

/// True when the line carries a pid that belongs to the filtered package.
pub fn is_package_line(line: &str, pids: &[i32]) -> bool {
    match parse_pid(line) {
        Some(pid) => pids.contains(&pid),
        // Without a pid (an adb error, a separator) the line cannot be
        // attributed to the package, so it is hidden as unrelated.
        None => false,
    }
}

/// Keep only the log lines from `package`, preserving their original order.
pub fn filter_to_package(lines: &[String], package: &str, ps_output: &str) -> Vec<String> {
    let pids = pids_for(ps_output, package);
    lines
        .iter()
        .filter(|line| is_package_line(line, &pids))
        .cloned()
        .collect()
}

/// One-line count of what filtering hid, for the logcat toolbar.
///
/// The package name is not part of this API; the view labels the filter.
pub fn summary(before: usize, after: usize) -> String {
    // Counts can come from different snapshots of the stream; saturate so a
    // filtered list that grew between them never underflows.
    let hidden = before.saturating_sub(after);
    format!("hid {hidden} of {before} line(s)")
}

#[cfg(test)]
mod tests {
    use super::*;

    const PS: &str = "\
USER           PID  PPID     VSZ    RSS WCHAN            ADDR S NAME
root             1     0   12345   6789 0                   0 S init
u0_a123       1234   567   123456  12345 0                   0 S com.app
u0_a123       1250   567   123456  12345 0                   0 S com.app:remote
u0_a124       2222   567   123456  12345 0                   0 S com.other
u0_a124       2223   567   123456  12345 0                   0 S com.application
";

    #[test]
    fn parse_pid_threadtime() {
        assert_eq!(
            parse_pid("06-11 12:00:00.123  1234  5678 I Tag: msg"),
            Some(1234)
        );
    }

    #[test]
    fn parse_pid_brief() {
        assert_eq!(parse_pid("I/Tag ( 1234): msg"), Some(1234));
        assert_eq!(parse_pid("E/1234( 5678): msg"), Some(5678));
    }

    #[test]
    fn parse_pid_none() {
        assert_eq!(parse_pid(""), None);
        assert_eq!(parse_pid("--------- beginning of main"), None);
        assert_eq!(parse_pid("[logcat] adb: no devices"), None);
        assert_eq!(
            parse_pid("06-11 12:00:00.123  not-a-pid  5678 I Tag: msg"),
            None
        );
    }

    #[test]
    fn pids_for_exact_and_process_suffix() {
        assert_eq!(pids_for(PS, "com.app"), vec![1234, 1250]);
    }

    #[test]
    fn pids_for_none() {
        assert!(pids_for(PS, "com.missing").is_empty());
        // A shared prefix is not the same package.
        assert!(pids_for(PS, "com").is_empty());
        assert_eq!(pids_for(PS, "com.other"), vec![2222]);
    }

    #[test]
    fn is_package_line_matches_known_pid() {
        let pids = [1234, 1250];
        assert!(is_package_line(
            "06-11 12:00:00.123  1234  5678 I Tag: msg",
            &pids
        ));
        assert!(is_package_line("I/Tag ( 1250): msg", &pids));
        assert!(!is_package_line(
            "06-11 12:00:00.123  2222  5678 I Tag: msg",
            &pids
        ));
        assert!(!is_package_line("--------- beginning of main", &pids));
    }

    #[test]
    fn filter_keeps_two_lines() {
        let lines = vec![
            "06-11 12:00:00.123  1234  5678 I App: started".to_string(),
            "06-11 12:00:00.124  2222  5678 I Other: noise".to_string(),
            "06-11 12:00:00.125  1250  5678 I App: remote".to_string(),
        ];
        assert_eq!(
            filter_to_package(&lines, "com.app", PS),
            vec![
                "06-11 12:00:00.123  1234  5678 I App: started".to_string(),
                "06-11 12:00:00.125  1250  5678 I App: remote".to_string(),
            ]
        );
    }

    #[test]
    fn summary_counts_hidden_lines() {
        assert_eq!(summary(20, 8), "hid 12 of 20 line(s)");
        assert_eq!(summary(5, 5), "hid 0 of 5 line(s)");
        // A filtered list can grow between snapshots; never underflow.
        assert_eq!(summary(5, 7), "hid 0 of 5 line(s)");
    }

    #[test]
    fn empty_input_stays_empty() {
        assert!(pids_for("", "com.app").is_empty());
        assert!(filter_to_package(&[], "com.app", PS).is_empty());
        assert!(filter_to_package(&[], "com.app", "").is_empty());
    }
}
