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
                    .map_or(true, |tag| entry.tag.to_lowercase().as_str() == tag)
                && entry.message.to_lowercase().contains(&folded_query)
        })
        .collect()
}

/// Take the next whitespace-delimited field, leaving `rest` after it.
fn take_field<'a>(rest: &mut &'a str) -> Option<&'a str> {
    let trimmed = rest.trim_start();
    if trimmed.is_empty() {
        *rest = trimmed;
        return None;
    }
    let end = trimmed
        .find(char::is_whitespace)
        .unwrap_or(trimmed.len());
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
}
