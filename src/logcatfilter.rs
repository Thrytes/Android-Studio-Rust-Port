//! Logcat threadtime parsing and filtering.
//!
//! `adb logcat -v threadtime` is what the IDE streams from a device: one line
//! per record, `MM-DD HH:MM:SS.mmm  PID  TID L TAG: message`, plus continuation
//! lines (stack traces) that carry no header at all. Parsing is deliberately
//! lenient about the date/time prefix - some variants drop it - and looks for
//! the first `<pid> <tid> <letter> <tag>:` run instead. Filtering treats a
//! continuation line as part of the text search only.

/// Severity of one log record, ordered from least to most severe.
///
/// The declaration order is the ordering: `Verbose` is the lowest level and
/// `Fatal` the highest, so `level >= filter.min_level` reads naturally.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LogLevel {
    Verbose,
    Debug,
    Info,
    Warn,
    Error,
    Fatal,
}

impl LogLevel {
    /// Map the single-letter level used by logcat to a [`LogLevel`].
    ///
    /// Uppercase is what logcat prints; lowercase is accepted because callers
    /// often hold user-typed filters. `A` (assert) is a real logcat level above
    /// `F` but has no separate slot here, so it folds into [`LogLevel::Fatal`].
    pub fn of_letter(letter: char) -> Option<LogLevel> {
        match letter.to_ascii_uppercase() {
            'V' => Some(LogLevel::Verbose),
            'D' => Some(LogLevel::Debug),
            'I' => Some(LogLevel::Info),
            'W' => Some(LogLevel::Warn),
            'E' => Some(LogLevel::Error),
            'F' | 'A' => Some(LogLevel::Fatal),
            _ => None,
        }
    }
}

impl std::fmt::Display for LogLevel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            LogLevel::Verbose => "V",
            LogLevel::Debug => "D",
            LogLevel::Info => "I",
            LogLevel::Warn => "W",
            LogLevel::Error => "E",
            LogLevel::Fatal => "F",
        })
    }
}

/// One parsed logcat record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogLine {
    pub pid: u32,
    pub tid: u32,
    pub level: LogLevel,
    pub tag: String,
    pub message: String,
}

/// Parse an `adb logcat -v threadtime` line.
///
/// The date/time prefix is optional: the header is recognised by scanning the
/// whitespace-separated tokens for `<pid> <tid> <letter>`, then taking the tag
/// up to the first `:` and the message as everything after it (so colons inside
/// the message survive). Continuation lines such as stack-trace frames have no
/// such header and yield `None`. A trailing `\r` from CRLF input is ignored.
pub fn parse_threadtime(line: &str) -> Option<LogLine> {
    let line = line.trim_end();
    let tokens = tokens_with_offsets(line);
    for window in tokens.windows(3) {
        let pid: u32 = match window[0].1.parse() {
            Ok(pid) => pid,
            Err(_) => continue,
        };
        let tid: u32 = match window[1].1.parse() {
            Ok(tid) => tid,
            Err(_) => continue,
        };
        let (level_start, level_token) = window[2];
        let mut letters = level_token.chars();
        let level = match (letters.next(), letters.next()) {
            (Some(letter), None) => match LogLevel::of_letter(letter) {
                Some(level) => level,
                None => continue,
            },
            _ => continue,
        };

        // Everything after the level letter: ` TAG : message`. The tag ends at
        // the first colon; the message keeps any further colons.
        let rest = &line[level_start + level_token.len()..];
        let colon = rest.find(':')?;
        return Some(LogLine {
            pid,
            tid,
            level,
            tag: rest[..colon].trim().to_string(),
            message: rest[colon + 1..].trim().to_string(),
        });
    }
    None
}

/// Split `line` on whitespace, keeping each token's byte offset in the line.
fn tokens_with_offsets(line: &str) -> Vec<(usize, &str)> {
    let mut tokens = Vec::new();
    let mut start = None;
    for (index, ch) in line.char_indices() {
        if ch.is_whitespace() {
            if let Some(token_start) = start.take() {
                tokens.push((token_start, &line[token_start..index]));
            }
        } else if start.is_none() {
            start = Some(index);
        }
    }
    if let Some(token_start) = start {
        tokens.push((token_start, &line[token_start..]));
    }
    tokens
}

/// Which log lines to show.
///
/// All fields are ANDed for parseable lines. Empty `pids`/`tag`/`text` mean
/// "no restriction", and `min_level` of `Verbose` accepts every level.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filter {
    pub min_level: LogLevel,
    pub pids: Vec<u32>,
    pub tag: String,
    pub text: String,
}

impl Default for Filter {
    fn default() -> Self {
        Self {
            min_level: LogLevel::Verbose,
            pids: Vec::new(),
            tag: String::new(),
            text: String::new(),
        }
    }
}

impl Filter {
    /// Whether `line` passes this filter.
    ///
    /// Parseable lines must satisfy every field. Unparseable lines (stack
    /// traces and other continuation output) match only the text filter,
    /// applied to the raw line: they pass when `text` is empty or found.
    pub fn matches(&self, line: &str) -> bool {
        match parse_threadtime(line) {
            Some(parsed) => {
                parsed.level >= self.min_level
                    && (self.pids.is_empty() || self.pids.contains(&parsed.pid))
                    && contains_ignore_case(&parsed.tag, &self.tag)
                    && contains_ignore_case(&parsed.message, &self.text)
            }
            None => contains_ignore_case(line, &self.text),
        }
    }
}

/// Case-insensitive substring test. Lowercasing both sides keeps this correct
/// for non-ASCII log output, which plain byte comparison would not.
fn contains_ignore_case(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    haystack.to_lowercase().contains(&needle.to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    const REAL_LINE: &str = "12-11 14:23:45.678  1234  5678 I ActivityManager: Start proc 4321:com.example/u0a123 for activity";

    fn parsed(line: &str) -> LogLine {
        parse_threadtime(line).expect("line should parse")
    }

    #[test]
    fn parses_real_threadtime_line() {
        let line = parsed(REAL_LINE);
        assert_eq!(line.pid, 1234);
        assert_eq!(line.tid, 5678);
        assert_eq!(line.level, LogLevel::Info);
        assert_eq!(line.tag, "ActivityManager");
        assert_eq!(line.message, "Start proc 4321:com.example/u0a123 for activity");
    }

    #[test]
    fn parses_single_digit_pid_with_padding() {
        let line = parsed("12-11 09:08:07.006     5   321 D OpenGLRenderer: drew frame");
        assert_eq!(line.pid, 5);
        assert_eq!(line.tid, 321);
        assert_eq!(line.level, LogLevel::Debug);
        assert_eq!(line.tag, "OpenGLRenderer");
        assert_eq!(line.message, "drew frame");
    }

    #[test]
    fn parses_without_date_time_prefix() {
        let line = parsed("  42  43 W SomeTag: careful");
        assert_eq!(line.pid, 42);
        assert_eq!(line.tid, 43);
        assert_eq!(line.level, LogLevel::Warn);
        assert_eq!(line.tag, "SomeTag");
        assert_eq!(line.message, "careful");
    }

    #[test]
    fn tag_may_contain_spaces_and_message_may_contain_colons() {
        let line = parsed("12-11 14:23:45.678  100  200 E My Fancy Tag: it failed: code 42");
        assert_eq!(line.pid, 100);
        assert_eq!(line.tag, "My Fancy Tag");
        assert_eq!(line.message, "it failed: code 42");
    }

    #[test]
    fn tolerates_extra_spaces() {
        let line = parsed("12-11  14:23:45.678    100     200   I     Tag   :   spaced out");
        assert_eq!(line.pid, 100);
        assert_eq!(line.tid, 200);
        assert_eq!(line.tag, "Tag");
        assert_eq!(line.message, "spaced out");
    }

    #[test]
    fn rejects_continuation_lines() {
        assert!(parse_threadtime("").is_none());
        assert!(parse_threadtime(
            "\tat android.app.ActivityThread.performLaunchActivity(ActivityThread.java:3449)"
        )
        .is_none());
        assert!(
            parse_threadtime("java.lang.RuntimeException: Unable to start activity").is_none()
        );
        assert!(parse_threadtime("--------- beginning of main").is_none());
    }

    #[test]
    fn crlf_input_parses_without_carriage_return() {
        let line = parsed("12-11 14:23:45.678  1234  5678 I Tag: message\r\n");
        assert_eq!(line.tag, "Tag");
        assert_eq!(line.message, "message");
        assert!(Filter {
            text: "MESSAGE".into(),
            ..Filter::default()
        }
        .matches("12-11 14:23:45.678  1234  5678 I Tag: message\r\n"));
    }

    #[test]
    fn level_letter_mapping_and_display() {
        assert_eq!(LogLevel::of_letter('V'), Some(LogLevel::Verbose));
        assert_eq!(LogLevel::of_letter('D'), Some(LogLevel::Debug));
        assert_eq!(LogLevel::of_letter('I'), Some(LogLevel::Info));
        assert_eq!(LogLevel::of_letter('W'), Some(LogLevel::Warn));
        assert_eq!(LogLevel::of_letter('E'), Some(LogLevel::Error));
        assert_eq!(LogLevel::of_letter('F'), Some(LogLevel::Fatal));
        assert_eq!(LogLevel::of_letter('A'), Some(LogLevel::Fatal));
        assert_eq!(LogLevel::of_letter('i'), Some(LogLevel::Info));
        assert_eq!(LogLevel::of_letter('?'), None);
        assert_eq!(LogLevel::Verbose.to_string(), "V");
        assert_eq!(LogLevel::Debug.to_string(), "D");
        assert_eq!(LogLevel::Info.to_string(), "I");
        assert_eq!(LogLevel::Warn.to_string(), "W");
        assert_eq!(LogLevel::Error.to_string(), "E");
        assert_eq!(LogLevel::Fatal.to_string(), "F");
    }

    #[test]
    fn level_order_is_verbose_lowest() {
        let mut levels = vec![
            LogLevel::Error,
            LogLevel::Verbose,
            LogLevel::Fatal,
            LogLevel::Info,
            LogLevel::Warn,
            LogLevel::Debug,
        ];
        levels.sort();
        assert_eq!(
            levels,
            vec![
                LogLevel::Verbose,
                LogLevel::Debug,
                LogLevel::Info,
                LogLevel::Warn,
                LogLevel::Error,
                LogLevel::Fatal,
            ]
        );
        assert!(LogLevel::Verbose < LogLevel::Debug);
        assert!(LogLevel::Error < LogLevel::Fatal);
    }

    #[test]
    fn default_filter_matches_everything() {
        let filter = Filter::default();
        assert_eq!(filter.min_level, LogLevel::Verbose);
        assert!(filter.pids.is_empty());
        assert!(filter.tag.is_empty());
        assert!(filter.text.is_empty());
        assert!(filter.matches(REAL_LINE));
        assert!(filter.matches("a stack trace line"));
    }

    #[test]
    fn min_level_filter() {
        let filter = Filter {
            min_level: LogLevel::Warn,
            ..Filter::default()
        };
        assert!(!filter.matches("12-11 14:23:45.678  1  1 I Tag: info"));
        assert!(filter.matches("12-11 14:23:45.678  1  1 W Tag: warn"));
        assert!(filter.matches("12-11 14:23:45.678  1  1 E Tag: error"));
    }

    #[test]
    fn pid_filter() {
        let filter = Filter {
            pids: vec![4321, 1234],
            ..Filter::default()
        };
        assert!(filter.matches(REAL_LINE));
        assert!(!filter.matches("12-11 14:23:45.678  99  5678 I ActivityManager: other"));
    }

    #[test]
    fn tag_filter_is_case_insensitive_substring() {
        let filter = Filter {
            tag: "activity".into(),
            ..Filter::default()
        };
        assert!(filter.matches(REAL_LINE));
        assert!(!filter.matches("12-11 14:23:45.678  1  1 I Choreographer: skipped frames"));
    }

    #[test]
    fn text_filter_is_case_insensitive_substring_of_message() {
        let filter = Filter {
            text: "START PROC".into(),
            ..Filter::default()
        };
        assert!(filter.matches(REAL_LINE));
        // The tag is not part of the text search for parsed lines.
        let tag_only = Filter {
            text: "ActivityManager".into(),
            ..Filter::default()
        };
        assert!(!tag_only.matches(REAL_LINE));
    }

    #[test]
    fn filters_combine_with_and() {
        let filter = Filter {
            min_level: LogLevel::Info,
            pids: vec![1234],
            tag: "manager".into(),
            text: "start".into(),
        };
        assert!(filter.matches(REAL_LINE));
        let wrong_pid = Filter {
            pids: vec![1],
            ..filter
        };
        assert!(!wrong_pid.matches(REAL_LINE));
    }

    #[test]
    fn unparseable_lines_follow_only_the_text_filter() {
        let stack =
            "\tat android.app.ActivityThread.performLaunchActivity(ActivityThread.java:3449)";
        // Empty text: continuation lines pass.
        assert!(Filter::default().matches(stack));
        // Text found in the raw line, case-insensitively.
        let matching = Filter {
            text: "activitythread".into(),
            ..Filter::default()
        };
        assert!(matching.matches(stack));
        let missing = Filter {
            text: "NullPointerException".into(),
            ..Filter::default()
        };
        assert!(!missing.matches(stack));
        // pid, tag and level do not apply to unparseable lines.
        let other = Filter {
            min_level: LogLevel::Fatal,
            pids: vec![7],
            tag: "nope".into(),
            ..Filter::default()
        };
        assert!(other.matches(stack));
    }
}
