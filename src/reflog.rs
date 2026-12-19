//! Git reflog model and parsers.
//!
//! The reflog is Git's append-only record of where a ref pointed after every
//! operation that moved it. It is the recovery tool behind "restore lost
//! commit" after a reset, rebase or cherry-pick, and the data source for the
//! Reflog view in the VCS log window. This module is the pure model: it reads
//! both formats Git exposes, classifies entries by action, and answers the
//! questions the window asks (what did a checkout move between, what revision
//! did a reset jump to, which entry is `HEAD@{n}`).
//!
//! # On-disk format
//!
//! `.git/logs/HEAD` and `.git/logs/<ref>` hold one entry per line, oldest
//! first:
//!
//! ```text
//! <old> <new> <name> <<email>> <seconds> <tz>\t<message>
//! ```
//!
//! * `old` / `new` - full object names (SHA-1 of 40 hex digits, SHA-256 of
//!   64). The initial entry uses an all-zero `old`.
//! * `name <email>` - the identity that performed the operation.
//! * `seconds` - Unix time, decimal.
//! * `tz` - the local offset as `+HHMM` / `-HHMM`.
//! * `message` - everything after the first TAB, e.g.
//!   `commit (amend): Fix typo` or `checkout: moving from main to feature`.
//!
//! [`parse_log`] keeps the file order; [`render_log`] writes it back, so a
//! parsed file round-trips. A line without a TAB, with fewer than five
//! leading fields, or with a non-hex object name is skipped, and never
//! panics. CRLF input is accepted.
//!
//! # Pretty format
//!
//! `git reflog` prints newest first:
//!
//! ```text
//! <abbrev-hash> <ref>@{<index>}: <message>
//! ```
//!
//! [`parse_pretty`] reads that form into [`PrettyEntry`] values. `@{0}` is the
//! newest entry, which is also what [`at_index`] returns for index 0 when it
//! is given an on-disk log.

// ---------------------------------------------------------------- time

/// A reflog timestamp: Unix seconds plus the author's raw timezone token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Time {
    /// Seconds since the Unix epoch.
    pub seconds: i64,
    /// Raw `+HHMM` / `-HHMM` token exactly as Git wrote it.
    pub timezone: String,
}

impl Time {
    /// Offset in minutes, e.g. `+0530` becomes `330` and `-0730` becomes `-450`.
    ///
    /// Returns `None` when the token is not a five-byte signed `HHMM` value
    /// with minutes below 60.
    pub fn offset_minutes(&self) -> Option<i32> {
        let bytes = self.timezone.as_bytes();
        if bytes.len() != 5 {
            return None;
        }
        let sign = match bytes[0] {
            b'+' => 1,
            b'-' => -1,
            _ => return None,
        };
        if !bytes[1..].iter().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let hours = i32::from(bytes[1] - b'0') * 10 + i32::from(bytes[2] - b'0');
        let minutes = i32::from(bytes[3] - b'0') * 10 + i32::from(bytes[4] - b'0');
        if hours >= 24 || minutes >= 60 {
            return None;
        }
        Some(sign * (hours * 60 + minutes))
    }

    /// The timestamp rendered in its own timezone as
    /// `YYYY-MM-DD HH:MM:SS +HHMM`.
    ///
    /// A malformed timezone is shown as UTC (`+0000` offset applied, raw token
    /// still printed), and dates before the epoch work because the arithmetic
    /// uses Euclidean division.
    pub fn display(&self) -> String {
        let offset = self.offset_minutes().unwrap_or(0);
        // `seconds` is any i64 read from the file: saturate instead of
        // overflowing on an absurd timestamp.
        let local = self
            .seconds
            .saturating_add(i64::from(offset) * 60);
        let days = local.div_euclid(86_400);
        let rest = local.rem_euclid(86_400);
        let (year, month, day) = civil_from_days(days);
        let hour = rest / 3600;
        let minute = (rest % 3600) / 60;
        let second = rest % 60;
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02} {}",
            year, month, day, hour, minute, second, self.timezone
        )
    }
}

/// Days since 1970-01-01 to a civil date.
///
/// Howard Hinnant's `civil_from_days` algorithm; it is exact for the whole
/// `i64` range and has no leap-year special cases.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let day = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let month = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    (year + i64::from(month <= 2), month as u32, day as u32)
}

// ---------------------------------------------------------------- author

/// The identity that performed an operation, from `Name <email>`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Author {
    pub name: String,
    pub email: String,
}

impl Author {
    /// Write the identity back in Git's `Name <email>` form.
    ///
    /// Missing halves are omitted rather than written as empty `<>`.
    pub fn render(&self) -> String {
        match (self.name.is_empty(), self.email.is_empty()) {
            (false, false) => format!("{} <{}>", self.name, self.email),
            (true, false) => format!("<{}>", self.email),
            (false, true) => self.name.clone(),
            (true, true) => String::new(),
        }
    }
}

/// Split a reflog identity into name and email.
///
/// The last `<...>` group wins, because a display name may itself contain
/// angle brackets. Without brackets the whole text is the name and the email
/// stays empty.
pub fn parse_ident(ident: &str) -> Author {
    let ident = ident.trim();
    if let Some(open) = ident.rfind('<') {
        if let Some(close) = ident[open..].find('>').map(|offset| open + offset) {
            return Author {
                name: ident[..open].trim().to_string(),
                email: ident[open + 1..close].trim().to_string(),
            };
        }
    }
    Author {
        name: ident.to_string(),
        email: String::new(),
    }
}

// ---------------------------------------------------------------- message

/// Coarse category of a reflog message, for the icon in the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionKind {
    Commit,
    Checkout,
    Reset,
    Rebase,
    Merge,
    Pull,
    Push,
    CherryPick,
    Revert,
    Stash,
    Branch,
    Clone,
    Tag,
    Worktree,
    Other,
}

impl ActionKind {
    /// Short human label, e.g. `Cherry-pick`.
    pub fn label(self) -> &'static str {
        match self {
            ActionKind::Commit => "Commit",
            ActionKind::Checkout => "Checkout",
            ActionKind::Reset => "Reset",
            ActionKind::Rebase => "Rebase",
            ActionKind::Merge => "Merge",
            ActionKind::Pull => "Pull",
            ActionKind::Push => "Push",
            ActionKind::CherryPick => "Cherry-pick",
            ActionKind::Revert => "Revert",
            ActionKind::Stash => "Stash",
            ActionKind::Branch => "Branch",
            ActionKind::Clone => "Clone",
            ActionKind::Tag => "Tag",
            ActionKind::Worktree => "Worktree",
            ActionKind::Other => "Other",
        }
    }
}

/// A reflog message split into its action phrase and detail.
///
/// Git writes `<action>[(<qualifier>)][ <target>]: <detail>`, where every
/// part after the action is optional. Examples:
///
/// | message | action | qualifier | target | detail |
/// |---|---|---|---|---|
/// | `commit (amend): Fix typo` | `commit` | `amend` | - | `Fix typo` |
/// | `merge feature: Merge made by ...` | `merge` | - | `feature` | `Merge made by ...` |
/// | `checkout: moving from main to dev` | `checkout` | - | - | `moving from main to dev` |
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    /// First word, e.g. `commit`.
    pub action: String,
    /// Text inside the first parentheses, e.g. `amend`.
    pub qualifier: Option<String>,
    /// Words between the action and the colon, e.g. the merged branch.
    pub target: Option<String>,
    /// Everything after the first colon, as written.
    pub detail: Option<String>,
}

impl Message {
    /// Classify [`Message::action`] into an [`ActionKind`].
    pub fn kind(&self) -> ActionKind {
        match self.action.to_ascii_lowercase().as_str() {
            "commit" => ActionKind::Commit,
            "checkout" => ActionKind::Checkout,
            "reset" => ActionKind::Reset,
            "rebase" => ActionKind::Rebase,
            "merge" => ActionKind::Merge,
            "pull" => ActionKind::Pull,
            "push" => ActionKind::Push,
            "cherry-pick" => ActionKind::CherryPick,
            "revert" => ActionKind::Revert,
            "stash" => ActionKind::Stash,
            "branch" => ActionKind::Branch,
            "clone" => ActionKind::Clone,
            "tag" => ActionKind::Tag,
            "worktree" => ActionKind::Worktree,
            _ => ActionKind::Other,
        }
    }

    /// True for `commit (amend): ...` entries.
    pub fn is_amend(&self) -> bool {
        self.qualifier.as_deref() == Some("amend")
    }
}

/// Parse one reflog message.
///
/// The action phrase ends at the first colon; the detail keeps any further
/// colons (`commit: fix: typo` has detail `fix: typo`). Empty input yields an
/// empty action.
pub fn parse_message(raw: &str) -> Message {
    let (head, detail) = match raw.find(": ") {
        Some(at) => (&raw[..at], Some(raw[at + 2..].to_string())),
        // A colon without a following space is still a separator.
        None => match raw.find(':') {
            Some(at) => (&raw[..at], Some(raw[at + 1..].to_string())),
            None => (raw, None),
        },
    };

    let head = head.trim();
    let action_end = head.find(char::is_whitespace).unwrap_or(head.len());
    let action = head[..action_end].to_string();
    let rest = head[action_end..].trim();

    let (qualifier, target) = if let Some(inner) = rest.strip_prefix('(') {
        match inner.find(')') {
            Some(close) => {
                let tail = inner[close + 1..].trim();
                (
                    Some(inner[..close].trim().to_string()),
                    (!tail.is_empty()).then(|| tail.to_string()),
                )
            }
            // Unterminated parenthesis: keep the text as a target instead of
            // dropping it.
            None => (None, Some(rest.to_string())),
        }
    } else if rest.is_empty() {
        (None, None)
    } else {
        (None, Some(rest.to_string()))
    };

    Message {
        action,
        qualifier,
        target,
        detail,
    }
}

// ---------------------------------------------------------------- entries

/// One line of an on-disk reflog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Commit the ref pointed at before the operation (all zeros initially).
    pub old_hash: String,
    /// Commit the ref points at after the operation.
    pub new_hash: String,
    /// Who performed the operation.
    pub author: Author,
    /// When it happened.
    pub time: Time,
    /// Full message after the TAB.
    pub message: String,
}

impl Entry {
    /// First seven hex digits of the new hash, or the whole hash if shorter.
    pub fn short_hash(&self) -> &str {
        self.new_hash.get(..7).unwrap_or(&self.new_hash)
    }

    /// True when the operation actually moved the ref.
    ///
    /// Some entries (checking out a branch that points at the same commit)
    /// record the same hash twice.
    pub fn moved(&self) -> bool {
        self.old_hash != self.new_hash
    }

    /// The message parsed into action, qualifier, target and detail.
    pub fn action(&self) -> Message {
        parse_message(&self.message)
    }

    /// Coarse category of the action.
    pub fn kind(&self) -> ActionKind {
        self.action().kind()
    }

    /// Write the entry back in the on-disk line format (without the newline).
    pub fn to_log_line(&self) -> String {
        format!(
            "{} {} {} {} {}\t{}",
            self.old_hash,
            self.new_hash,
            self.author.render(),
            self.time.seconds,
            self.time.timezone,
            self.message
        )
    }
}

/// Object names are hex; four digits is the shortest Git ever abbreviates to.
fn is_hashish(token: &str) -> bool {
    token.len() >= 4 && token.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Parse an on-disk reflog file, keeping its order (oldest entry first).
pub fn parse_log(text: &str) -> Vec<Entry> {
    text.lines().filter_map(parse_log_line).collect()
}

fn parse_log_line(raw: &str) -> Option<Entry> {
    let line = raw.strip_suffix('\r').unwrap_or(raw);
    if line.trim().is_empty() {
        return None;
    }
    // The message is free text and may itself contain TABs, so only the first
    // TAB separates it from the structured prefix.
    let (head, message) = line.split_once('\t')?;
    let mut parts = head.split_whitespace();
    let old_hash = parts.next()?;
    let new_hash = parts.next()?;
    if !is_hashish(old_hash) || !is_hashish(new_hash) {
        return None;
    }
    // Ident contains spaces, so read the two fixed fields from the right.
    let timezone = parts.next_back()?;
    let seconds: i64 = parts.next_back()?.parse().ok()?;
    let ident = parts.collect::<Vec<_>>().join(" ");

    Some(Entry {
        old_hash: old_hash.to_string(),
        new_hash: new_hash.to_string(),
        author: parse_ident(&ident),
        time: Time {
            seconds,
            timezone: timezone.to_string(),
        },
        message: message.to_string(),
    })
}

/// Render entries back to the on-disk format, one line each with a trailing
/// newline. Empty input renders as an empty string.
pub fn render_log(entries: &[Entry]) -> String {
    let mut out = String::new();
    for entry in entries {
        out.push_str(&entry.to_log_line());
        out.push('\n');
    }
    out
}

// ---------------------------------------------------------------- pretty view

/// One line of `git reflog` output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrettyEntry {
    /// Abbreviated object name.
    pub hash: String,
    /// Ref before `@{`, usually `HEAD` or a branch name.
    pub refname: String,
    /// Selector index; `0` is the newest entry.
    pub index: usize,
    /// Message after the colon.
    pub message: String,
}

impl PrettyEntry {
    /// Write the line back as `hash ref@{index}: message`.
    pub fn render(&self) -> String {
        format!(
            "{} {}@{{{}}}: {}",
            self.hash, self.refname, self.index, self.message
        )
    }
}

/// Parse `git reflog` output, keeping its order (newest entry first).
pub fn parse_pretty(text: &str) -> Vec<PrettyEntry> {
    text.lines().filter_map(parse_pretty_line).collect()
}

fn parse_pretty_line(raw: &str) -> Option<PrettyEntry> {
    let line = raw.strip_suffix('\r').unwrap_or(raw).trim();
    if line.is_empty() {
        return None;
    }
    let space = line.find(' ')?;
    let hash = &line[..space];
    if !is_hashish(hash) {
        return None;
    }
    let rest = line[space..].trim_start();
    let open = rest.find("@{")?;
    let refname = &rest[..open];
    if refname.is_empty() {
        return None;
    }
    let after = &rest[open + 2..];
    let close = after.find('}')?;
    let index: usize = after[..close].parse().ok()?;
    let tail = after[close + 1..].trim();
    let message = match tail.strip_prefix(':') {
        Some(rest) => rest.trim_start().to_string(),
        None => tail.to_string(),
    };
    Some(PrettyEntry {
        hash: hash.to_string(),
        refname: refname.to_string(),
        index,
        message,
    })
}

// ---------------------------------------------------------------- queries

/// The entry for `HEAD@{index}`: index 0 is the newest (last in file order).
pub fn at_index(entries: &[Entry], index: usize) -> Option<&Entry> {
    entries.iter().rev().nth(index)
}

/// The newest entry whose old or new hash starts with `prefix`.
///
/// Matching is case-insensitive. `None` is returned for an empty or non-hex
/// prefix, or when nothing matches.
pub fn find_by_prefix<'a>(entries: &'a [Entry], prefix: &str) -> Option<&'a Entry> {
    if prefix.is_empty() || !prefix.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    entries.iter().rev().find(|entry| {
        starts_with_ignore_ascii_case(&entry.new_hash, prefix)
            || starts_with_ignore_ascii_case(&entry.old_hash, prefix)
    })
}

fn starts_with_ignore_ascii_case(haystack: &str, prefix: &str) -> bool {
    match haystack.get(..prefix.len()) {
        Some(head) => head.eq_ignore_ascii_case(prefix),
        None => false,
    }
}

/// Branch names a checkout moved between, from
/// `checkout: moving from <from> to <to>`.
pub fn checkout_move(message: &str) -> Option<(String, String)> {
    let detail = parse_message(message).detail?;
    let rest = detail.strip_prefix("moving from ")?;
    // Ref names cannot contain spaces, so the first ` to ` ends the source.
    let (from, to) = rest.split_once(" to ")?;
    let (from, to) = (from.trim(), to.trim());
    if from.is_empty() || to.is_empty() {
        return None;
    }
    Some((from.to_string(), to.to_string()))
}

/// Revision a reset jumped to, from `reset: moving to <rev>`.
pub fn reset_target(message: &str) -> Option<String> {
    let detail = parse_message(message).detail?;
    let target = detail.strip_prefix("moving to ")?.trim();
    if target.is_empty() {
        None
    } else {
        Some(target.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "3b18e512dba79e4c8300dd08aeb37f8e728b8dad";
    const B: &str = "9a2f5c1e8c0d6a4b3f2e1d0c9b8a796857463524";

    const LOG: &str = "\
0000000000000000000000000000000000000000 3b18e512dba79e4c8300dd08aeb37f8e728b8dad Alice Dev <alice@example.com> 1700000000 +0100\tcommit (initial): Add README
3b18e512dba79e4c8300dd08aeb37f8e728b8dad 9a2f5c1e8c0d6a4b3f2e1d0c9b8a796857463524 Alice Dev <alice@example.com> 1700000100 +0100\tcommit: Fix parser
9a2f5c1e8c0d6a4b3f2e1d0c9b8a796857463524 9a2f5c1e8c0d6a4b3f2e1d0c9b8a796857463524 Alice Dev <alice@example.com> 1700000200 +0100\tcheckout: moving from main to feature
";

    // ------------------------------------------------------------ log parse

    #[test]
    fn parses_a_full_log_line() {
        let entries = parse_log(LOG);
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].old_hash, "0".repeat(40));
        assert_eq!(entries[0].new_hash, A);
        assert_eq!(entries[0].author.name, "Alice Dev");
        assert_eq!(entries[0].author.email, "alice@example.com");
        assert_eq!(entries[0].time.seconds, 1_700_000_000);
        assert_eq!(entries[0].time.timezone, "+0100");
        assert_eq!(entries[0].message, "commit (initial): Add README");
    }

    #[test]
    fn skips_blank_garbage_and_truncated_lines() {
        let text = "\nnot a reflog line\n\
3b18e512dba79e4c8300dd08aeb37f8e728b8dad 9a2f5c1e8c0d6a4b3f2e1d0c9b8a796857463524 Alice <a@b.c> 1700000100 +0100\tcommit: ok\n\
0000000000000000000000000000000000000000 9a2f5c1e8c0d6a4b3f2e1d0c9b8a796857463524 missing everything\n";
        let entries = parse_log(text);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].message, "commit: ok");
    }

    #[test]
    fn line_without_tab_separator_is_skipped() {
        let text = "3b18e512dba79e4c8300dd08aeb37f8e728b8dad 9a2f5c1e8c0d6a4b3f2e1d0c9b8a796857463524 A <a@b> 1 +0000 commit: no tab\n";
        assert!(parse_log(text).is_empty());
    }

    #[test]
    fn crlf_input_is_tolerated() {
        let text = LOG.replace('\n', "\r\n");
        let entries = parse_log(&text);
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[2].message, "checkout: moving from main to feature");
    }

    #[test]
    fn empty_message_after_tab_is_kept() {
        let line = format!("{A} {B} A <a@b> 1700000100 +0000\t");
        let entries = parse_log(&line);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].message, "");
    }

    #[test]
    fn non_hex_object_name_is_rejected() {
        let text = "zzzzzzzz 9a2f5c1e8c0d6a4b3f2e1d0c9b8a796857463524 A <a@b> 1 +0000\tcommit: bad\n";
        assert!(parse_log(text).is_empty());
    }

    #[test]
    fn bad_timestamp_is_rejected() {
        let text = format!("{A} {B} A <a@b> yesterday +0000\tcommit: bad\n");
        assert!(parse_log(&text).is_empty());
    }

    #[test]
    fn sha256_length_hash_is_accepted() {
        let long = "0123456789abcdef".repeat(4);
        let text = format!("{long} {long} A <a@b> 1 +0000\tcommit: sha256\n");
        let entries = parse_log(&text);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].new_hash.len(), 64);
    }

    #[test]
    fn ident_without_email_keeps_the_name() {
        let text = format!("{A} {B} Alice 1700000100 +0000\tcommit: x\n");
        let entries = parse_log(&text);
        assert_eq!(entries[0].author.name, "Alice");
        assert_eq!(entries[0].author.email, "");
    }

    #[test]
    fn ident_name_may_contain_angle_brackets() {
        let author = parse_ident("Weird < Name <weird@example.com>");
        assert_eq!(author.name, "Weird < Name");
        assert_eq!(author.email, "weird@example.com");
    }

    // ------------------------------------------------------------ message

    #[test]
    fn message_splits_action_and_detail() {
        let message = parse_message("commit: Fix parser");
        assert_eq!(message.action, "commit");
        assert_eq!(message.qualifier, None);
        assert_eq!(message.target, None);
        assert_eq!(message.detail.as_deref(), Some("Fix parser"));
    }

    #[test]
    fn message_reads_the_qualifier() {
        let message = parse_message("commit (amend): Fix typo");
        assert_eq!(message.action, "commit");
        assert_eq!(message.qualifier.as_deref(), Some("amend"));
        assert!(message.is_amend());
        assert_eq!(message.detail.as_deref(), Some("Fix typo"));
    }

    #[test]
    fn message_reads_the_merge_target() {
        let message = parse_message("merge feature/login: Merge made by the 'ort' strategy.");
        assert_eq!(message.action, "merge");
        assert_eq!(message.target.as_deref(), Some("feature/login"));
        assert_eq!(
            message.detail.as_deref(),
            Some("Merge made by the 'ort' strategy.")
        );
    }

    #[test]
    fn message_without_colon_has_no_detail() {
        let message = parse_message("push");
        assert_eq!(message.action, "push");
        assert_eq!(message.detail, None);
    }

    #[test]
    fn detail_may_contain_colons() {
        let message = parse_message("commit: fix: typo in parser");
        assert_eq!(message.detail.as_deref(), Some("fix: typo in parser"));
    }

    #[test]
    fn message_with_unterminated_qualifier_keeps_text() {
        // The first colon still ends the action phrase, so `(amend` becomes
        // the target instead of being dropped.
        let message = parse_message("commit (amend: Fix typo");
        assert_eq!(message.action, "commit");
        assert_eq!(message.qualifier, None);
        assert_eq!(message.target.as_deref(), Some("(amend"));
        assert_eq!(message.detail.as_deref(), Some("Fix typo"));
    }

    #[test]
    fn action_kind_classifies_known_actions() {
        let cases = [
            ("commit: x", ActionKind::Commit),
            ("checkout: moving from a to b", ActionKind::Checkout),
            ("reset: moving to HEAD~1", ActionKind::Reset),
            ("rebase (pick): x", ActionKind::Rebase),
            ("merge dev: x", ActionKind::Merge),
            ("pull: Fast-forward", ActionKind::Pull),
            ("push", ActionKind::Push),
            ("cherry-pick: x", ActionKind::CherryPick),
            ("revert: x", ActionKind::Revert),
            ("stash: x", ActionKind::Stash),
            ("branch: Created from HEAD", ActionKind::Branch),
            ("clone: from https://example.com/x.git", ActionKind::Clone),
            ("tag: x", ActionKind::Tag),
            ("worktree add: x", ActionKind::Worktree),
            ("WIP on main: abc123 x", ActionKind::Other),
        ];
        for (raw, kind) in cases {
            assert_eq!(parse_message(raw).kind(), kind, "{raw}");
        }
    }

    #[test]
    fn action_kind_is_case_insensitive() {
        assert_eq!(parse_message("Commit: x").kind(), ActionKind::Commit);
        assert_eq!(ActionKind::CherryPick.label(), "Cherry-pick");
        assert_eq!(ActionKind::Other.label(), "Other");
    }

    // ------------------------------------------------------------ queries

    #[test]
    fn checkout_move_extracts_from_and_to() {
        assert_eq!(
            checkout_move("checkout: moving from main to feature/login"),
            Some(("main".to_string(), "feature/login".to_string()))
        );
    }

    #[test]
    fn checkout_move_rejects_other_messages() {
        assert_eq!(checkout_move("commit: x"), None);
        assert_eq!(checkout_move("checkout: moving from main"), None);
        assert_eq!(checkout_move("checkout: moving from  to dev"), None);
    }

    #[test]
    fn reset_target_extracts_the_revision() {
        assert_eq!(
            reset_target("reset: moving to HEAD~1"),
            Some("HEAD~1".to_string())
        );
        assert_eq!(reset_target("reset: moving to origin/main"), Some("origin/main".to_string()));
        assert_eq!(reset_target("reset: moving to "), None);
        assert_eq!(reset_target("commit: x"), None);
    }

    #[test]
    fn at_index_counts_from_the_newest_entry() {
        let entries = parse_log(LOG);
        assert_eq!(at_index(&entries, 0).unwrap().kind(), ActionKind::Checkout);
        assert_eq!(at_index(&entries, 2).unwrap().message, "commit (initial): Add README");
        assert_eq!(at_index(&entries, 3), None);
    }

    #[test]
    fn find_by_prefix_matches_new_and_old_hashes() {
        let entries = parse_log(LOG);
        // Newest-first scan: `B` is HEAD@{0}'s hash, `A` appears as entry 1's old.
        assert_eq!(find_by_prefix(&entries, "9a2f").unwrap().kind(), ActionKind::Checkout);
        assert_eq!(find_by_prefix(&entries, "3b18").unwrap().message, "commit: Fix parser");
    }

    #[test]
    fn find_by_prefix_is_case_insensitive_and_rejects_junk() {
        let entries = parse_log(LOG);
        assert!(find_by_prefix(&entries, "3B18").is_some());
        assert_eq!(find_by_prefix(&entries, ""), None);
        assert_eq!(find_by_prefix(&entries, "xyz"), None);
        assert_eq!(find_by_prefix(&entries, "ffff"), None);
    }

    #[test]
    fn moved_compares_old_and_new() {
        let entries = parse_log(LOG);
        assert!(entries[0].moved());
        assert!(!entries[2].moved());
        assert_eq!(entries[0].short_hash(), &A[..7]);
    }

    // ------------------------------------------------------------ pretty

    const PRETTY: &str = "\
9a2f5c1 HEAD@{0}: checkout: moving from main to feature
9a2f5c1 HEAD@{1}: commit: Fix parser
3b18e51 HEAD@{2}: commit (initial): Add README
";

    #[test]
    fn pretty_parses_default_output() {
        let entries = parse_pretty(PRETTY);
        assert_eq!(entries.len(), 3);
        assert_eq!(
            entries[0],
            PrettyEntry {
                hash: "9a2f5c1".to_string(),
                refname: "HEAD".to_string(),
                index: 0,
                message: "checkout: moving from main to feature".to_string(),
            }
        );
        assert_eq!(entries[2].index, 2);
    }

    #[test]
    fn pretty_skips_malformed_lines() {
        let text = "\
not a reflog line
abc HEAD@{x}: bad index
abc @{0}: missing ref
abc HEAD{0}: missing at
zzzzzzz HEAD@{0}: bad hash
9a2f5c1 main@{3}: branch entry
";
        let entries = parse_pretty(text);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].refname, "main");
        assert_eq!(entries[0].index, 3);
        assert_eq!(entries[0].message, "branch entry");
    }

    #[test]
    fn pretty_render_round_trips() {
        let entries = parse_pretty(PRETTY);
        let rendered: String = entries
            .iter()
            .map(|entry| entry.render() + "\n")
            .collect();
        assert_eq!(rendered, PRETTY);
    }

    // ------------------------------------------------------------ time

    #[test]
    fn offset_minutes_reads_signs() {
        let time = |tz: &str| Time {
            seconds: 0,
            timezone: tz.to_string(),
        };
        assert_eq!(time("+0000").offset_minutes(), Some(0));
        assert_eq!(time("+0530").offset_minutes(), Some(330));
        assert_eq!(time("-0730").offset_minutes(), Some(-450));
        assert_eq!(time("+1400").offset_minutes(), Some(840));
    }

    #[test]
    fn offset_minutes_rejects_malformed_tokens() {
        let time = |tz: &str| Time {
            seconds: 0,
            timezone: tz.to_string(),
        };
        assert_eq!(time("").offset_minutes(), None);
        assert_eq!(time("+01").offset_minutes(), None);
        assert_eq!(time("0100").offset_minutes(), None);
        assert_eq!(time("+01x0").offset_minutes(), None);
        assert_eq!(time("+0160").offset_minutes(), None);
        assert_eq!(time("+2400").offset_minutes(), None);
    }

    #[test]
    fn display_formats_the_epoch_and_a_known_timestamp() {
        let epoch = Time {
            seconds: 0,
            timezone: "+0000".to_string(),
        };
        assert_eq!(epoch.display(), "1970-01-01 00:00:00 +0000");
        let known = Time {
            seconds: 1_700_000_000,
            timezone: "+0000".to_string(),
        };
        assert_eq!(known.display(), "2023-11-14 22:13:20 +0000");
        let local = Time {
            seconds: 1_700_000_000,
            timezone: "+0100".to_string(),
        };
        assert_eq!(local.display(), "2023-11-14 23:13:20 +0100");
    }

    #[test]
    fn display_handles_leap_day() {
        let time = Time {
            seconds: 1_582_934_400, // 2020-02-29T00:00:00Z
            timezone: "+0000".to_string(),
        };
        assert_eq!(time.display(), "2020-02-29 00:00:00 +0000");
        let shifted = Time {
            seconds: 1_582_934_400,
            timezone: "-0530".to_string(),
        };
        assert_eq!(shifted.display(), "2020-02-28 18:30:00 -0530");
    }

    #[test]
    fn display_handles_negative_seconds() {
        let time = Time {
            seconds: -1,
            timezone: "+0000".to_string(),
        };
        assert_eq!(time.display(), "1969-12-31 23:59:59 +0000");
    }

    #[test]
    fn display_saturates_at_extreme_timestamps() {
        // `seconds` comes from the reflog file, so it can be any i64.
        let max = Time {
            seconds: i64::MAX,
            timezone: "+0100".to_string(),
        };
        let _ = max.display();
        let min = Time {
            seconds: i64::MIN,
            timezone: "-0730".to_string(),
        };
        let _ = min.display();
    }

    #[test]
    fn display_falls_back_to_utc_for_a_bad_timezone() {
        let time = Time {
            seconds: 0,
            timezone: "nope".to_string(),
        };
        assert_eq!(time.display(), "1970-01-01 00:00:00 nope");
    }

    // ------------------------------------------------------------ rendering

    #[test]
    fn render_log_round_trips() {
        let entries = parse_log(LOG);
        assert_eq!(render_log(&entries), LOG);
        assert_eq!(parse_log(&render_log(&entries)), entries);
        assert_eq!(render_log(&[]), "");
    }

    #[test]
    fn author_render_omits_missing_halves() {
        let both = Author {
            name: "Alice".to_string(),
            email: "a@b.c".to_string(),
        };
        assert_eq!(both.render(), "Alice <a@b.c>");
        let no_email = Author {
            name: "Alice".to_string(),
            email: String::new(),
        };
        assert_eq!(no_email.render(), "Alice");
        let no_name = Author {
            name: String::new(),
            email: "a@b.c".to_string(),
        };
        assert_eq!(no_name.render(), "<a@b.c>");
        assert_eq!(Author::default().render(), "");
    }

    #[test]
    fn empty_and_garbage_input_never_panics() {
        let samples = [
            "",
            "\n\n\t\t",
            "```",
            "HEAD@{0}",
            "\u{1f600}\u{0}\r\n",
            "a b c",
            "0000 0000",
            "0123 4567 x <y> 999999999999999999999999 +9999\tcommit: overflow",
            "gggggggg hhhhhhhh A <a@b> 1 +0000\tcommit: not hex",
            "abc HEAD@{-1}: negative index",
        ];
        for sample in samples {
            let _ = parse_log(sample);
            let _ = parse_pretty(sample);
            let _ = parse_message(sample);
            let _ = parse_ident(sample);
            let _ = checkout_move(sample);
            let _ = reset_target(sample);
            let _ = find_by_prefix(&parse_log(sample), sample);
        }
        let overflow = parse_log("0123 4567 x <y> 999999999999999999999999 +9999\tcommit: overflow");
        assert!(overflow.is_empty());
    }
}
