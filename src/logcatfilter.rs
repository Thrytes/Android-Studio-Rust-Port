//! Structured parsing and filtering for Logcat's `threadtime` output.
//!
//! The Logcat view currently shows raw lines. This module turns the common
//! threadtime format into [`Entry`] values and applies the level, tag and
//! search filters the view needs:
//!
//! ```text
//! 01-02 03:04:05.678  1234  5678 I Tag     : message
//! ```
//!
//! The tag column is space padded and may itself contain spaces, while the
//! message may contain colons - so the tag/message split happens at the first
//! colon and nowhere else. Everything here is std-only and never panics: a
//! line that does not fit the format simply returns `None`.

/// Logcat severity, from least to most severe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Verbose,
    Debug,
    Info,
    Warn,
    Error,
    Fatal,
}

/// One parsed threadtime line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Date and time exactly as printed: `MM-DD HH:MM:SS.mmm`.
    pub timestamp: String,
    pub level: Level,
    /// Tag with its padding removed; spaces inside the tag are preserved.
    pub tag: String,
    /// Process id from the first numeric column.
    pub pid: Option<u32>,
    /// Everything after the `: ` separator.
    pub message: String,
}

/// One process as reported by the platform: its pid, its process name and,
/// for app processes, the package it belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProcessInfo {
    pub pid: u32,
    pub name: String,
    pub package: Option<String>,
}

/// The processes known on the running device, used to resolve an entry's pid
/// to a process name or package.
#[derive(Debug, Clone, Default)]
pub struct ProcessTable {
    processes: Vec<ProcessInfo>,
}

impl ProcessTable {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record one process. Later entries for the same pid win, because a
    /// restarted app reuses its pid with new details.
    pub fn add(&mut self, info: ProcessInfo) {
        self.processes.push(info);
    }

    /// Number of recorded processes.
    pub fn len(&self) -> usize {
        self.processes.len()
    }

    /// True when no process has been recorded.
    pub fn is_empty(&self) -> bool {
        self.processes.is_empty()
    }

    /// Build a table from `adb shell ps -A` output.
    ///
    /// The `PID` and `NAME` header columns are used when present; otherwise
    /// the first numeric field is the pid and the last field is the process
    /// name. Header and malformed lines are skipped rather than guessed at.
    pub fn from_ps_output(ps_output: &str) -> Self {
        let mut table = Self::new();
        let mut columns: Option<(usize, usize)> = None;
        for line in ps_output.lines() {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.is_empty() {
                continue;
            }
            if columns.is_none() {
                if let Some(pid_column) = fields
                    .iter()
                    .position(|field| field.eq_ignore_ascii_case("PID"))
                {
                    let name_column = fields
                        .iter()
                        .position(|field| field.eq_ignore_ascii_case("NAME"))
                        .unwrap_or(fields.len() - 1);
                    columns = Some((pid_column, name_column));
                    continue;
                }
            }
            let (pid, name) = match columns {
                Some((pid_column, name_column)) => (
                    fields
                        .get(pid_column)
                        .and_then(|field| field.parse::<u32>().ok()),
                    fields.get(name_column).copied(),
                ),
                None => (
                    fields.iter().find_map(|field| field.parse::<u32>().ok()),
                    fields.last().copied(),
                ),
            };
            let (Some(pid), Some(name)) = (pid, name) else {
                continue;
            };
            table.add(ProcessInfo {
                pid,
                name: name.to_string(),
                package: package_of(name),
            });
        }
        table
    }

    fn find(&self, pid: u32) -> Option<&ProcessInfo> {
        self.processes.iter().rev().find(|info| info.pid == pid)
    }

    /// Process name for `pid`, when it is known.
    pub fn name_of(&self, pid: u32) -> Option<&str> {
        self.find(pid).map(|info| info.name.as_str())
    }

    /// Package for `pid`, when the process belongs to an app.
    pub fn package_of(&self, pid: u32) -> Option<&str> {
        self.find(pid).and_then(|info| info.package.as_deref())
    }
}

/// Package for an Android process name, or `None` for a native process.
///
/// App processes are named after their package, optionally with a `:suffix`
/// for a secondary process, so `com.app:remote` belongs to `com.app`.
/// Best effort: `ps` does not report packages, so a dotted native name such
/// as `media.extractor` is the only kind of mistake this can make.
fn package_of(name: &str) -> Option<String> {
    let package = name.split(':').next().unwrap_or(name);
    let first = package.chars().next();
    let looks_like_package = package.contains('.')
        && !package.contains('/')
        && !package.contains('@')
        && first.is_some_and(|c| c.is_ascii_alphabetic());
    if looks_like_package {
        Some(package.to_string())
    } else {
        None
    }
}

impl Level {
    /// Map logcat's single-letter code. Only the uppercase codes the format
    /// defines are accepted; a longer token such as `Info` is not a level
    /// column and must not be guessed at.
    fn from_letter(letter: &str) -> Option<Self> {
        match letter {
            "V" => Some(Self::Verbose),
            "D" => Some(Self::Debug),
            "I" => Some(Self::Info),
            "W" => Some(Self::Warn),
            "E" => Some(Self::Error),
            "F" => Some(Self::Fatal),
            _ => None,
        }
    }

    /// Parse a level letter (`V`..`F`) or a full name such as `warning`.
    /// Case-insensitive; unknown text returns `None`.
    pub fn parse(text: &str) -> Option<Self> {
        match text.to_ascii_lowercase().as_str() {
            "v" | "verbose" => Some(Self::Verbose),
            "d" | "debug" => Some(Self::Debug),
            "i" | "info" => Some(Self::Info),
            "w" | "warn" | "warning" => Some(Self::Warn),
            "e" | "error" => Some(Self::Error),
            "f" | "fatal" => Some(Self::Fatal),
            _ => None,
        }
    }
}

/// Numeric severity rank. Explicit rather than derived from the enum order so
/// reordering the variants cannot silently flip filter results.
fn severity(level: Level) -> u8 {
    match level {
        Level::Verbose => 0,
        Level::Debug => 1,
        Level::Info => 2,
        Level::Warn => 3,
        Level::Error => 4,
        Level::Fatal => 5,
    }
}

/// Parse one `threadtime` line.
///
/// Returns `None` for anything that does not have the full shape: timestamp,
/// pid, tid, level letter and a tag/message separator. The tid is validated
/// even though [`Entry`] does not keep it, because a non-numeric column means
/// this is not a threadtime line.
pub fn parse_threadtime(line: &str) -> Option<Entry> {
    // adb on Windows can hand us CRLF line endings; the terminator is not part
    // of the message.
    let line = line.strip_suffix('\n').unwrap_or(line);
    let line = line.strip_suffix('\r').unwrap_or(line);

    let mut rest = line;
    let date = take_field(&mut rest)?;
    let time = take_field(&mut rest)?;
    let pid = take_field(&mut rest)?;
    let tid = take_field(&mut rest)?;
    let level = take_field(&mut rest)?;

    if !looks_like_date(date) || !looks_like_time(time) {
        return None;
    }
    // `u32::from_str` also accepts a leading '+', which is not a pid column.
    if !is_digits(pid) || !is_digits(tid) {
        return None;
    }
    let pid = pid.parse::<u32>().ok()?;
    let _tid = tid.parse::<u32>().ok()?;
    let level = Level::from_letter(level)?;

    // The tag is the padded column before the first colon. Splitting once
    // keeps every later colon in the message.
    let remainder = rest.trim_start();
    let (tag, message) = remainder.split_once(':')?;
    let tag = tag.trim_end();
    // Logcat writes ": ", but accept a bare colon so an empty message parses.
    let message = message.strip_prefix(' ').unwrap_or(message);

    Some(Entry {
        timestamp: format!("{date} {time}"),
        level,
        tag: tag.to_string(),
        pid: Some(pid),
        message: message.to_string(),
    })
}

/// True when `level` is at least as severe as `minimum`.
pub fn level_at_least(level: Level, minimum: Level) -> bool {
    severity(level) >= severity(minimum)
}

/// Keep entries at or above `minimum`, optionally restricted to one tag, and
/// whose message contains `query`.
///
/// The tag match is exact but case-insensitive; `query` is a case-insensitive
/// substring of the message. An empty query matches everything.
pub fn filter<'a>(
    entries: &'a [Entry],
    minimum: Level,
    tag: Option<&str>,
    query: &str,
) -> Vec<&'a Entry> {
    // Fold the fixed inputs once instead of once per entry.
    let folded_query = query.to_lowercase();
    let folded_tag = tag.map(str::to_lowercase);
    entries
        .iter()
        .filter(|entry| {
            level_at_least(entry.level, minimum)
                && folded_tag
                    .as_deref()
                    .is_none_or(|tag| entry.tag.to_lowercase().as_str() == tag)
                && entry.message.to_lowercase().contains(&folded_query)
        })
        .collect()
}

/// A reusable compound Logcat filter.
///
/// A query string combines process and package conditions with the existing
/// tag, severity and message filters:
///
/// ```text
/// tag:Net pid:200 app:com.example.net level:W request done
/// ```
///
/// - `tag:<text>` keeps entries whose tag equals `<text>` (case-insensitive).
/// - `pid:<number>` keeps entries from that process id.
/// - `proc:<text>` / `process:<text>` keeps entries whose process name equals
///   `<text>` (case-insensitive), resolved through a [`ProcessTable`].
/// - `app:<text>` / `package:<text>` / `pkg:<text>` keeps entries whose process
///   belongs to that package (case-insensitive), resolved through the table.
/// - `level:<code>` / `*:<code>` raises the minimum severity; a code is a
///   letter such as `W` or a name such as `warning`.
/// - Anything else, including a malformed condition, is free text. All free
///   text is joined with spaces and matched as one case-insensitive substring
///   of the message.
///
/// Conditions of different kinds must all hold; repeated values of one kind
/// are alternatives. An empty query matches every entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    pub minimum: Level,
    pub tags: Vec<String>,
    pub pids: Vec<u32>,
    pub processes: Vec<String>,
    pub packages: Vec<String>,
    pub text: Option<String>,
}

impl Default for Query {
    fn default() -> Self {
        Self {
            minimum: Level::Verbose,
            tags: Vec::new(),
            pids: Vec::new(),
            processes: Vec::new(),
            packages: Vec::new(),
            text: None,
        }
    }
}

impl Query {
    pub fn new() -> Self {
        Self::default()
    }

    /// Parse a query string. Unrecognized tokens become message text instead
    /// of being dropped, so a typo never silently widens the filter.
    pub fn parse(input: &str) -> Self {
        let mut query = Self::new();
        let mut words: Vec<&str> = Vec::new();
        for token in input.split_whitespace() {
            let mut used = false;
            if let Some((key, value)) = token.split_once(':') {
                match key.to_ascii_lowercase().as_str() {
                    "tag" if !value.is_empty() => {
                        query.tags.push(value.to_string());
                        used = true;
                    }
                    "pid" if is_digits(value) => {
                        if let Ok(pid) = value.parse::<u32>() {
                            query.pids.push(pid);
                            used = true;
                        }
                    }
                    "proc" | "process" if !value.is_empty() => {
                        query.processes.push(value.to_string());
                        used = true;
                    }
                    "app" | "package" | "pkg" if !value.is_empty() => {
                        query.packages.push(value.to_string());
                        used = true;
                    }
                    "level" | "*" => {
                        if let Some(level) = Level::parse(value) {
                            // Two level conditions are both minimums, so the
                            // stricter request is the one that must hold.
                            if severity(level) > severity(query.minimum) {
                                query.minimum = level;
                            }
                            used = true;
                        }
                    }
                    _ => {}
                }
            }
            if !used {
                words.push(token);
            }
        }
        if !words.is_empty() {
            query.text = Some(words.join(" "));
        }
        query
    }

    /// True when `entry` satisfies every condition in the query.
    pub fn matches(&self, entry: &Entry, processes: &ProcessTable) -> bool {
        if !level_at_least(entry.level, self.minimum) {
            return false;
        }
        if !self.tags.is_empty()
            && !self
                .tags
                .iter()
                .any(|tag| tag.eq_ignore_ascii_case(&entry.tag))
        {
            return false;
        }
        if !self.pids.is_empty() && !entry.pid.is_some_and(|pid| self.pids.contains(&pid)) {
            return false;
        }
        let process = entry.pid.and_then(|pid| processes.find(pid));
        if !self.processes.is_empty()
            && !process.is_some_and(|info| {
                self.processes
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(&info.name))
            })
        {
            return false;
        }
        if !self.packages.is_empty()
            && !process
                .and_then(|info| info.package.as_deref())
                .is_some_and(|package| {
                    self.packages
                        .iter()
                        .any(|wanted| wanted.eq_ignore_ascii_case(package))
                })
        {
            return false;
        }
        if let Some(text) = &self.text {
            if !entry.message.to_lowercase().contains(&text.to_lowercase()) {
                return false;
            }
        }
        true
    }

    /// Keep the entries that satisfy the query, preserving their order.
    pub fn apply<'a>(&self, entries: &'a [Entry], processes: &ProcessTable) -> Vec<&'a Entry> {
        entries
            .iter()
            .filter(|entry| self.matches(entry, processes))
            .collect()
    }
}

/// Take the next whitespace-delimited field, leaving `rest` after it.
fn take_field<'a>(rest: &mut &'a str) -> Option<&'a str> {
    let trimmed = rest.trim_start();
    if trimmed.is_empty() {
        *rest = trimmed;
        return None;
    }
    let end = trimmed.find(char::is_whitespace).unwrap_or(trimmed.len());
    let field = &trimmed[..end];
    *rest = &trimmed[end..];
    Some(field)
}

/// Non-empty ASCII digits only.
fn is_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// `MM-DD`, the date half of a threadtime stamp.
fn looks_like_date(text: &str) -> bool {
    match text.split_once('-') {
        Some((month, day)) => {
            month.len() == 2 && day.len() == 2 && is_digits(month) && is_digits(day)
        }
        None => false,
    }
}

/// `HH:MM:SS.mmm`, the time half of a threadtime stamp.
fn looks_like_time(text: &str) -> bool {
    let (clock, millis) = match text.split_once('.') {
        Some(parts) => parts,
        None => return false,
    };
    if !is_digits(millis) {
        return false;
    }
    let mut fields = clock.split(':');
    let hours = fields.next();
    let minutes = fields.next();
    let seconds = fields.next();
    // Exactly three clock fields: a fourth would mean this is not HH:MM:SS.
    if fields.next().is_some() {
        return false;
    }
    [hours, minutes, seconds]
        .iter()
        .all(|field| field.is_some_and(|field| field.len() == 2 && is_digits(field)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_line_of_each_level() {
        let cases = [
            ("V", Level::Verbose),
            ("D", Level::Debug),
            ("I", Level::Info),
            ("W", Level::Warn),
            ("E", Level::Error),
            ("F", Level::Fatal),
        ];
        for (letter, level) in cases {
            let line = format!("01-02 03:04:05.678  1234  5678 {letter} Tag     : message");
            let entry = parse_threadtime(&line).expect("valid threadtime line");
            assert_eq!(entry.level, level, "level letter {letter}");
            assert_eq!(entry.timestamp, "01-02 03:04:05.678");
            assert_eq!(entry.pid, Some(1234));
            assert_eq!(entry.tag, "Tag");
            assert_eq!(entry.message, "message");
        }
    }

    #[test]
    fn keeps_spaces_inside_a_multi_word_tag() {
        let entry = parse_threadtime("01-02 03:04:05.678  1234  5678 I My Fancy Tag  : hello")
            .expect("valid threadtime line");
        assert_eq!(entry.tag, "My Fancy Tag");
        assert_eq!(entry.message, "hello");
    }

    #[test]
    fn keeps_colons_inside_the_message() {
        let entry = parse_threadtime("01-02 03:04:05.678  1234  5678 E Tag: key: value: done")
            .expect("valid threadtime line");
        assert_eq!(entry.tag, "Tag");
        assert_eq!(entry.message, "key: value: done");
    }

    #[test]
    fn accepts_an_empty_message() {
        let entry = parse_threadtime("01-02 03:04:05.678  1234  5678 I Tag     :")
            .expect("valid threadtime line");
        assert_eq!(entry.tag, "Tag");
        assert_eq!(entry.message, "");
    }

    #[test]
    fn ignores_a_trailing_carriage_return() {
        let entry = parse_threadtime("01-02 03:04:05.678  1234  5678 I Tag: message\r\n")
            .expect("valid threadtime line");
        assert_eq!(entry.message, "message");
    }

    #[test]
    fn rejects_malformed_lines() {
        let malformed = [
            "",
            "   ",
            "not a log line",
            // Missing level, tag and message.
            "01-02 03:04:05.678  1234  5678",
            // Non-numeric pid.
            "01-02 03:04:05.678  pid  5678 I Tag: message",
            // Unknown level letter.
            "01-02 03:04:05.678  1234  5678 X Tag: message",
            // No tag/message separator.
            "01-02 03:04:05.678  1234  5678 I Tag message",
            // Broken date and time halves.
            "xx-xx 03:04:05.678  1234  5678 I Tag: message",
            "01-02 03:04  1234  5678 I Tag: message",
            "01-02 03:04:05  1234  5678 I Tag: message",
        ];
        for line in malformed {
            assert!(parse_threadtime(line).is_none(), "should reject: {line:?}");
        }
    }

    #[test]
    fn level_at_least_follows_severity_order() {
        assert!(level_at_least(Level::Error, Level::Warn));
        assert!(level_at_least(Level::Warn, Level::Warn));
        assert!(!level_at_least(Level::Info, Level::Warn));
        assert!(level_at_least(Level::Fatal, Level::Verbose));
        assert!(!level_at_least(Level::Verbose, Level::Fatal));
    }

    fn sample_entries() -> Vec<Entry> {
        [
            "01-02 03:04:05.678  100  100 V Verbose : chatter",
            "01-02 03:04:05.679  100  100 D Debug   : details",
            "01-02 03:04:05.680  100  100 I Info    : timeout started",
            "01-02 03:04:05.681  100  100 W Warn    : slow",
            "01-02 03:04:05.682  100  100 E Error   : Timeout failed",
            "01-02 03:04:05.683  100  100 F Fatal   : crash",
            "01-02 03:04:05.684  200  200 I Net     : request done",
        ]
        .iter()
        .filter_map(|line| parse_threadtime(line))
        .collect()
    }

    #[test]
    fn filter_applies_the_minimum_level() {
        let entries = sample_entries();
        let kept = filter(&entries, Level::Warn, None, "");
        assert_eq!(kept.len(), 3); // Warn, Error, Fatal
        assert!(kept
            .iter()
            .all(|entry| level_at_least(entry.level, Level::Warn)));
    }

    #[test]
    fn filter_matches_tag_exactly_and_case_insensitively() {
        let entries = sample_entries();
        let kept = filter(&entries, Level::Verbose, Some("net"), "");
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].tag, "Net");
        // A tag prefix is not an exact match.
        assert!(filter(&entries, Level::Verbose, Some("Ne"), "").is_empty());
    }

    #[test]
    fn filter_matches_query_as_a_case_insensitive_substring() {
        let entries = sample_entries();
        let kept = filter(&entries, Level::Verbose, None, "TIMEOUT");
        assert_eq!(kept.len(), 2); // Info "timeout started", Error "Timeout failed"
                                   // The query only looks at the message, never the tag.
        assert!(filter(&entries, Level::Verbose, None, "verb").is_empty());
    }

    #[test]
    fn filter_combines_all_three_constraints() {
        let entries = sample_entries();
        let kept = filter(&entries, Level::Warn, Some("Error"), "timeout");
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].message, "Timeout failed");
        assert!(filter(&entries, Level::Fatal, Some("Error"), "timeout").is_empty());
    }

    fn process_table() -> ProcessTable {
        let mut table = ProcessTable::new();
        table.add(ProcessInfo {
            pid: 100,
            name: "com.example.app".to_string(),
            package: Some("com.example.app".to_string()),
        });
        table.add(ProcessInfo {
            pid: 200,
            name: "NetService".to_string(),
            package: Some("com.example.net".to_string()),
        });
        table
    }

    #[test]
    fn query_parse_collects_compound_conditions() {
        let query = Query::parse("tag:Net pid:200 app:com.example.net level:W request done");
        assert_eq!(query.tags, vec!["Net"]);
        assert_eq!(query.pids, vec![200]);
        assert_eq!(query.packages, vec!["com.example.net"]);
        assert_eq!(query.minimum, Level::Warn);
        assert_eq!(query.text.as_deref(), Some("request done"));
    }

    #[test]
    fn query_parse_keeps_malformed_conditions_as_text() {
        let query = Query::parse("pid:not-a-pid level:Z tag:");
        assert!(query.pids.is_empty());
        assert!(query.tags.is_empty());
        assert_eq!(query.minimum, Level::Verbose);
        assert_eq!(query.text.as_deref(), Some("pid:not-a-pid level:Z tag:"));
    }

    #[test]
    fn query_parse_takes_the_most_severe_level() {
        assert_eq!(Query::parse("level:W level:E").minimum, Level::Error);
        let query = Query::parse("*:I Error");
        assert_eq!(query.minimum, Level::Info);
        assert_eq!(query.text.as_deref(), Some("Error"));
    }

    #[test]
    fn query_matches_all_condition_kinds_together() {
        let entries = sample_entries();
        let table = process_table();
        let kept = Query::parse("tag:Net pid:200 app:com.example.net level:I request")
            .apply(&entries, &table);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].tag, "Net");
        // Every condition is required, not just one of them.
        assert!(Query::parse("tag:Net pid:200 app:other level:I request")
            .apply(&entries, &table)
            .is_empty());
        assert!(
            Query::parse("tag:Net pid:200 app:com.example.net level:E request")
                .apply(&entries, &table)
                .is_empty()
        );
        assert!(
            Query::parse("tag:Net pid:200 app:com.example.net level:I missing")
                .apply(&entries, &table)
                .is_empty()
        );
    }

    #[test]
    fn query_package_needs_a_known_process() {
        let entries = sample_entries();
        let table = process_table();
        // pid 100 is known but has no package, and an empty table knows nothing.
        assert!(Query::parse("app:com.example.net pid:100")
            .apply(&entries, &table)
            .is_empty());
        assert!(Query::parse("app:com.example.net")
            .apply(&entries, &ProcessTable::new())
            .is_empty());
    }

    #[test]
    fn query_lists_are_alternatives_within_one_kind() {
        let entries = sample_entries();
        let table = process_table();
        let kept = Query::parse("tag:Net tag:Error pid:100 pid:200").apply(&entries, &table);
        assert_eq!(kept.len(), 2);
        assert!(kept
            .iter()
            .all(|entry| entry.tag == "Net" || entry.tag == "Error"));
    }

    #[test]
    fn query_matches_process_name_case_insensitively() {
        let entries = sample_entries();
        let table = process_table();
        let kept = Query::parse("proc:netservice").apply(&entries, &table);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].pid, Some(200));
    }

    #[test]
    fn empty_query_matches_everything() {
        let entries = sample_entries();
        assert_eq!(
            Query::new().apply(&entries, &ProcessTable::new()).len(),
            entries.len()
        );
    }

    #[test]
    fn process_table_prefers_the_latest_entry_for_a_pid() {
        let mut table = ProcessTable::new();
        table.add(ProcessInfo {
            pid: 7,
            name: "old".to_string(),
            package: Some("old.pkg".to_string()),
        });
        table.add(ProcessInfo {
            pid: 7,
            name: "new".to_string(),
            package: None,
        });
        assert_eq!(table.name_of(7), Some("new"));
        assert_eq!(table.package_of(7), None);
        assert_eq!(table.name_of(8), None);
    }

    const PS: &str = "\
USER           PID  PPID     VSZ    RSS WCHAN            ADDR S NAME
root             1     0   12345   6789 0                   0 S init
u0_a123       1234   567   123456  12345 0                   0 S com.app
u0_a123       1250   567   123456  12345 0                   0 S com.app:remote
u0_a124       2222   567   123456  12345 0                   0 S com.other
media            77     1   12345   6789 0                   0 S media.extractor
";

    #[test]
    fn process_table_from_android_ps_output() {
        let table = ProcessTable::from_ps_output(PS);
        assert_eq!(table.len(), 5);
        assert_eq!(table.name_of(1234), Some("com.app"));
        assert_eq!(table.package_of(1234), Some("com.app"));
        assert_eq!(table.name_of(1250), Some("com.app:remote"));
        // A secondary process belongs to the package before the colon.
        assert_eq!(table.package_of(1250), Some("com.app"));
        assert_eq!(table.name_of(1), Some("init"));
        assert_eq!(table.package_of(1), None);
    }

    #[test]
    fn process_table_from_desktop_ps_output() {
        let table = ProcessTable::from_ps_output(
            "  PID TTY          TIME CMD\n 4242 pts/0    00:00:00 com.example.tool\n",
        );
        assert_eq!(table.len(), 1);
        assert_eq!(table.name_of(4242), Some("com.example.tool"));
        assert_eq!(table.package_of(4242), Some("com.example.tool"));
    }

    #[test]
    fn process_table_skips_headers_and_malformed_rows() {
        let table = ProcessTable::from_ps_output("PID NAME\nnot a row\n1234\n");
        assert!(table.is_empty());
        assert_eq!(ProcessTable::from_ps_output("").len(), 0);
    }

    #[test]
    fn query_resolves_process_and_package_from_ps_output() {
        let entries = sample_entries();
        let table = ProcessTable::from_ps_output(
            "USER PID PPID NAME\nu0_a1 100 1 com.example.app\nu0_a2 200 1 com.example.net:remote\n",
        );
        let kept = Query::parse("app:com.example.net level:I request").apply(&entries, &table);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].pid, Some(200));
        assert_eq!(
            Query::parse("proc:com.example.net:remote tag:Net")
                .apply(&entries, &table)
                .len(),
            1
        );
        // An unknown package excludes everything instead of falling open.
        assert!(Query::parse("app:com.missing")
            .apply(&entries, &table)
            .is_empty());
    }
}
