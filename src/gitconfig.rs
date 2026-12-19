//! Git configuration files: parsing, typed lookup, editing and includes.
//!
//! `.gitconfig`, `.git/config` and `.gitmodules` all share one INI-like
//! syntax. This module turns that text into an ordered list of [`Entry`]
//! values and exposes the lookups an IDE needs for identity, remotes, branch
//! tracking and signing settings - without running Git.
//!
//! # File format
//!
//! ```text
//! # comment
//! [user]
//!     name = Jane Doe
//!     email = jane@example.com
//! [remote "origin"]
//!     url = git@github.com:example/app.git
//!     fetch = +refs/heads/*:refs/remotes/origin/*
//! [includeIf "gitdir:~/work/"]
//!     path = ~/work.gitconfig
//! ```
//!
//! * A section header is `[name]`, `[name "subsection"]` or the deprecated
//!   `[name.subsection]`. Section and variable names are case-insensitive and
//!   stored lowercase; subsection names are case-sensitive. The legacy dotted
//!   form lowercases its subsection, exactly like Git.
//! * A variable line is `name`, `name = value` or `name` followed by a
//!   comment. A bare `name` stores no value ([`Entry::value`] is `None`) and
//!   reads as boolean true.
//! * Values may be C-quoted. Inside quotes `\"`, `\\`, `\n`, `\t` and `\b` are
//!   recognised, `#` and `;` are literal, and any other escaped character is
//!   kept without its backslash. Outside quotes `#` and `;` start a comment,
//!   backslashes are literal, and leading/trailing whitespace is trimmed;
//!   internal whitespace is preserved.
//! * A value line ending in an odd number of backslashes continues on the
//!   next line. The backslash and newline are removed and the next line is
//!   appended verbatim (its leading whitespace included). CRLF input is
//!   accepted, and a UTF-8 BOM at the start is ignored.
//!
//! Malformed lines are skipped; parsing never panics on arbitrary input.
//!
//! # Typed values
//!
//! [`Config::get_bool`] follows Git's rules (`true`/`yes`/`on` and non-zero
//! integers are true, `false`/`no`/`off`/empty/zero are false) and
//! [`Config::get_int`] accepts the `k`, `m` and `g` binary suffixes.
//! [`Config::get_path`] expands a leading `~/` with a supplied home directory.
//!
//! # Includes
//!
//! [`Config::includes`] lists `include.path` and `includeIf.<condition>.path`
//! directives. [`resolve_includes`] inlines them through a caller-provided
//! loader, matching `gitdir:`/`gitdir/i:`/`onbranch:` conditions against an
//! [`IncludeContext`] and stopping at a depth limit so include cycles end.

use std::fmt;

// ---------------------------------------------------------------- model

/// One variable assignment in a configuration file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Section name, lowercase (Git compares it case-insensitively).
    pub section: String,
    /// Subsection name, case-sensitive, when the section has one.
    pub subsection: Option<String>,
    /// Variable name, lowercase.
    pub name: String,
    /// Raw value; `None` for a bare `name` line (implicit boolean true).
    pub value: Option<String>,
}

impl Entry {
    /// The dotted key that addresses this entry, e.g. `remote.origin.url`.
    pub fn key(&self) -> Key {
        Key {
            section: self.section.clone(),
            subsection: self.subsection.clone(),
            name: self.name.clone(),
        }
    }
}

/// A dotted variable name: `section[.subsection].name`.
///
/// Subsection names may themselves contain dots (`url.git@host:repo.insteadof`),
/// so parsing splits at the *first* dot for the section and the *last* dot for
/// the variable name; everything between is the subsection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
    pub section: String,
    pub subsection: Option<String>,
    pub name: String,
}

impl Key {
    /// Parse `section[.subsection].name`; `None` without at least one dot or
    /// with an empty section or name.
    pub fn parse(text: &str) -> Option<Key> {
        let first = text.find('.')?;
        let last = text.rfind('.')?;
        let section = &text[..first];
        let name = &text[last + 1..];
        if section.is_empty() || name.is_empty() {
            return None;
        }
        if section.chars().any(char::is_whitespace) || name.chars().any(char::is_whitespace) {
            return None;
        }
        Some(Key {
            section: section.to_ascii_lowercase(),
            subsection: if first == last {
                None
            } else {
                Some(text[first + 1..last].to_string())
            },
            name: name.to_ascii_lowercase(),
        })
    }

    /// Render the key back to its dotted form.
    pub fn to_dotted(&self) -> String {
        match &self.subsection {
            Some(subsection) => format!("{}.{}.{}", self.section, subsection, self.name),
            None => format!("{}.{}", self.section, self.name),
        }
    }

    /// True when `entry` stores this key (subsection compared exactly).
    pub fn matches(&self, entry: &Entry) -> bool {
        entry.section == self.section
            && entry.name == self.name
            && entry.subsection == self.subsection
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_dotted())
    }
}

/// An ordered set of configuration entries, newest value last.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Config {
    entries: Vec<Entry>,
}

impl Config {
    /// Parse configuration text. Malformed lines are skipped, never panicked on.
    pub fn parse(text: &str) -> Config {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut config = Config::default();
        let mut current: Option<(String, Option<String>)> = None;
        let mut lines = text.lines();

        while let Some(raw) = lines.next() {
            let line = raw.strip_suffix('\r').unwrap_or(raw);
            let trimmed = line.trim_start();
            if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
                continue;
            }
            if trimmed.starts_with('[') {
                current = parse_section_header(trimmed);
                continue;
            }
            let Some((section, subsection)) = current.as_ref() else {
                continue;
            };
            let Some((name, rest)) = split_key(trimmed) else {
                continue;
            };
            let value = match rest {
                Some(rest) => Some(parse_value(&collect_value(rest, &mut lines))),
                None => None,
            };
            config.entries.push(Entry {
                section: section.clone(),
                subsection: subsection.clone(),
                name,
                value,
            });
        }
        config
    }

    /// Every entry in file order.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Number of stored entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True when no entry was stored.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Last entry for a dotted key, including bare entries without a value.
    pub fn get_entry(&self, key: &str) -> Option<&Entry> {
        let key = Key::parse(key)?;
        self.entries.iter().rev().find(|entry| key.matches(entry))
    }

    /// Last explicit value for a dotted key.
    ///
    /// A trailing bare `name` line has no value and yields `None`; use
    /// [`Config::get_bool`] when the boolean reading matters.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.get_entry(key).and_then(|entry| entry.value.as_deref())
    }

    /// Every explicit value for a dotted key, in file order.
    pub fn get_all(&self, key: &str) -> Vec<&str> {
        let Some(key) = Key::parse(key) else {
            return Vec::new();
        };
        self.entries
            .iter()
            .filter(|entry| key.matches(entry))
            .filter_map(|entry| entry.value.as_deref())
            .collect()
    }

    /// Boolean reading of the last entry for a key.
    ///
    /// A bare `name` line is true; otherwise the value follows Git's boolean
    /// rules (see [`parse_bool`]).
    pub fn get_bool(&self, key: &str) -> Option<bool> {
        let entry = self.get_entry(key)?;
        match &entry.value {
            None => Some(true),
            Some(value) => parse_bool(value),
        }
    }

    /// Integer reading of the last entry for a key.
    ///
    /// A bare `name` line counts as `1`. See [`parse_int`] for suffixes.
    pub fn get_int(&self, key: &str) -> Option<i64> {
        let entry = self.get_entry(key)?;
        match &entry.value {
            None => Some(1),
            Some(value) => parse_int(value),
        }
    }

    /// Value of a path-valued key with `~` and `~/` expanded to `home`.
    ///
    /// When `home` is empty the value is returned unchanged.
    pub fn get_path(&self, key: &str, home: &str) -> Option<String> {
        self.get(key).map(|value| expand_home(value, home))
    }

    /// Every entry belonging to `section`, any subsection, in file order.
    pub fn section_entries(&self, section: &str) -> Vec<&Entry> {
        self.entries
            .iter()
            .filter(|entry| entry.section.eq_ignore_ascii_case(section))
            .collect()
    }

    /// Distinct subsection names of `section`, in first-appearance order.
    pub fn subsections(&self, section: &str) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for entry in &self.entries {
            if !entry.section.eq_ignore_ascii_case(section) {
                continue;
            }
            if let Some(subsection) = entry.subsection.as_deref() {
                if !out.contains(&subsection) {
                    out.push(subsection);
                }
            }
        }
        out
    }

    /// Replace every value of a key with one new value.
    ///
    /// Returns true when the key already existed. An invalid key leaves the
    /// configuration untouched and returns false.
    pub fn set(&mut self, key: &str, value: &str) -> bool {
        let Some(key) = Key::parse(key) else {
            return false;
        };
        let matches: Vec<usize> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| key.matches(entry))
            .map(|(index, _)| index)
            .collect();
        if matches.is_empty() {
            self.push(&key, Some(value.to_string()));
            return false;
        }
        let last = matches[matches.len() - 1];
        self.entries[last].value = Some(value.to_string());
        for &index in matches[..matches.len() - 1].iter().rev() {
            self.entries.remove(index);
        }
        true
    }

    /// Append one more value for a key (Git's multi-valued form).
    ///
    /// Returns false for an invalid key.
    pub fn add(&mut self, key: &str, value: &str) -> bool {
        let Some(key) = Key::parse(key) else {
            return false;
        };
        self.push(&key, Some(value.to_string()));
        true
    }

    /// Remove every entry for a key; returns how many were removed.
    pub fn remove(&mut self, key: &str) -> usize {
        let Some(key) = Key::parse(key) else {
            return 0;
        };
        let before = self.entries.len();
        self.entries.retain(|entry| !key.matches(entry));
        before - self.entries.len()
    }

    /// Remove a section, or one subsection of it, and report the removed count.
    ///
    /// `subsection = None` removes every entry of the section, including all
    /// of its subsections; `Some(name)` removes only that exact subsection.
    pub fn remove_section(&mut self, section: &str, subsection: Option<&str>) -> usize {
        let before = self.entries.len();
        self.entries.retain(|entry| {
            let same_section = entry.section.eq_ignore_ascii_case(section);
            let same_subsection = match subsection {
                Some(name) => entry.subsection.as_deref() == Some(name),
                None => true,
            };
            !(same_section && same_subsection)
        });
        before - self.entries.len()
    }

    /// Append all entries of `other` after the current ones.
    pub fn merge(&mut self, other: &Config) {
        self.entries.extend(other.entries.iter().cloned());
    }

    /// `include.path` and `includeIf.<condition>.path` directives in order.
    pub fn includes(&self) -> Vec<Include> {
        self.entries
            .iter()
            .filter_map(|entry| {
                let (condition, path) = include_directive(entry)?;
                Some(Include { condition, path })
            })
            .collect()
    }

    /// Serialize back to Git-config text.
    ///
    /// Entries keep their order; a section header is written whenever the
    /// section or subsection changes, so a reparse yields the same entries.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        let mut previous: Option<(&str, Option<&str>)> = None;
        for entry in &self.entries {
            let header = (entry.section.as_str(), entry.subsection.as_deref());
            if previous != Some(header) {
                out.push('[');
                out.push_str(&entry.section);
                if let Some(subsection) = &entry.subsection {
                    out.push_str(" \"");
                    escape_into(&mut out, subsection);
                    out.push('"');
                }
                out.push_str("]\n");
                previous = Some(header);
            }
            out.push('\t');
            out.push_str(&entry.name);
            if let Some(value) = &entry.value {
                out.push_str(" = ");
                out.push_str(&quote_value(value));
            }
            out.push('\n');
        }
        out
    }

    fn push(&mut self, key: &Key, value: Option<String>) {
        self.entries.push(Entry {
            section: key.section.clone(),
            subsection: key.subsection.clone(),
            name: key.name.clone(),
            value,
        });
    }
}

impl fmt::Display for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_text())
    }
}

// ------------------------------------------------------- typed values

/// Parse a Git boolean value.
///
/// `true`/`yes`/`on` and any non-zero integer are true; `false`/`no`/`off`,
/// the empty string and zero are false. Comparison is ASCII case-insensitive.
pub fn parse_bool(value: &str) -> Option<bool> {
    let value = value.trim();
    if value.is_empty() {
        return Some(false);
    }
    if value.eq_ignore_ascii_case("true")
        || value.eq_ignore_ascii_case("yes")
        || value.eq_ignore_ascii_case("on")
    {
        return Some(true);
    }
    if value.eq_ignore_ascii_case("false")
        || value.eq_ignore_ascii_case("no")
        || value.eq_ignore_ascii_case("off")
    {
        return Some(false);
    }
    parse_int(value).map(|number| number != 0)
}

/// Parse a Git integer with an optional `k`, `m` or `g` binary suffix.
///
/// The suffix multiplies by 1024, 1024^2 or 1024^3 and is case-insensitive.
/// Overflow, empty digits and trailing junk yield `None`.
pub fn parse_int(value: &str) -> Option<i64> {
    let value = value.trim();
    let (negative, body) = match value.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, value.strip_prefix('+').unwrap_or(value)),
    };
    let (digits, scale) = match body.char_indices().last() {
        Some((index, suffix)) if matches!(suffix, 'k' | 'K' | 'm' | 'M' | 'g' | 'G') => {
            let scale = match suffix.to_ascii_lowercase() {
                'k' => 1024,
                'm' => 1024 * 1024,
                _ => 1024 * 1024 * 1024,
            };
            (&body[..index], scale)
        }
        _ => (body, 1),
    };
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let magnitude: i64 = digits.parse().ok()?;
    let magnitude = magnitude.checked_mul(scale)?;
    Some(if negative { -magnitude } else { magnitude })
}

fn expand_home(value: &str, home: &str) -> String {
    if home.is_empty() {
        return value.to_string();
    }
    let base = home.trim_end_matches(['/', '\\']);
    if value == "~" {
        return if base.is_empty() {
            home.to_string()
        } else {
            base.to_string()
        };
    }
    match value.strip_prefix("~/") {
        Some(rest) => {
            if base.is_empty() {
                format!("/{rest}")
            } else {
                format!("{base}/{rest}")
            }
        }
        None => value.to_string(),
    }
}

// ------------------------------------------------------------ includes

/// Condition guarding an `includeIf` directive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IncludeCondition {
    /// Plain `include.path`, always applied.
    Always,
    /// `gitdir:` / `gitdir/i:` - match the Git directory path.
    GitDir {
        pattern: String,
        case_insensitive: bool,
    },
    /// `onbranch:` - match the current branch name.
    OnBranch(String),
    /// Any other keyword; Git ignores it, and so does [`Self::matches`].
    Other(String),
}

impl IncludeCondition {
    /// True when this condition applies to `context`.
    ///
    /// `gitdir` patterns are matched like Git does: `~/` expands to
    /// [`IncludeContext::home`], a leading `**/` is implied unless the pattern
    /// starts with `~/`, `./`, `/` or a Windows drive prefix, and a trailing
    /// `/` implies `**`.
    /// `onbranch` patterns match the branch name with the same trailing-`/`
    /// rule. `*` does not cross `/`; `**` does; `?` matches one other character.
    pub fn matches(&self, context: &IncludeContext<'_>) -> bool {
        match self {
            IncludeCondition::Always => true,
            IncludeCondition::GitDir {
                pattern,
                case_insensitive,
            } => {
                // Windows paths arrive with either separator; match on `/`.
                let pattern = pattern.replace('\\', "/");
                let anchored = pattern.starts_with("~/")
                    || pattern.starts_with("./")
                    || pattern.starts_with('/')
                    || has_drive_prefix(&pattern);
                let mut expanded = String::new();
                if !anchored {
                    expanded.push_str("**/");
                }
                expanded.push_str(&expand_home(&pattern, context.home));
                if expanded.ends_with('/') {
                    expanded.push_str("**");
                }
                let git_dir = context.git_dir.replace('\\', "/");
                wildmatch(&expanded, &git_dir, *case_insensitive)
            }
            IncludeCondition::OnBranch(pattern) => {
                let pattern = if pattern.ends_with('/') {
                    format!("{pattern}**")
                } else {
                    pattern.clone()
                };
                wildmatch(&pattern, context.branch, false)
            }
            IncludeCondition::Other(_) => false,
        }
    }
}

/// One `include.path` / `includeIf.<condition>.path` directive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Include {
    pub condition: IncludeCondition,
    pub path: String,
}

/// What include conditions are evaluated against.
#[derive(Clone, Copy, Debug, Default)]
pub struct IncludeContext<'a> {
    /// Absolute path of the Git directory (or worktree root).
    pub git_dir: &'a str,
    /// Current branch name, e.g. `main` or `feature/login`.
    pub branch: &'a str,
    /// Home directory used to expand `~` in patterns.
    pub home: &'a str,
}

/// Inline include directives by loading and parsing the referenced files.
///
/// `load` returns the text of a path or `None` when it cannot be read; missing
/// files are skipped. Included entries are inserted where the directive sat,
/// and the directive itself is dropped. `max_depth` bounds recursion so a file
/// including itself terminates (`0` means "do not follow includes").
pub fn resolve_includes<F>(
    config: &Config,
    context: &IncludeContext<'_>,
    mut load: F,
    max_depth: usize,
) -> Config
where
    F: FnMut(&str) -> Option<String>,
{
    let mut out = Config::default();
    resolve_into(&mut out, config, context, &mut load, 0, max_depth);
    out
}

fn resolve_into<F>(
    out: &mut Config,
    config: &Config,
    context: &IncludeContext<'_>,
    load: &mut F,
    depth: usize,
    max_depth: usize,
) where
    F: FnMut(&str) -> Option<String>,
{
    for entry in &config.entries {
        if let Some((condition, path)) = include_directive(entry) {
            if depth < max_depth && condition.matches(context) {
                if let Some(text) = load(&path) {
                    let nested = Config::parse(&text);
                    resolve_into(out, &nested, context, load, depth + 1, max_depth);
                }
            }
            continue;
        }
        out.entries.push(entry.clone());
    }
}

fn include_directive(entry: &Entry) -> Option<(IncludeCondition, String)> {
    if entry.name != "path" {
        return None;
    }
    let path = entry.value.clone()?;
    if entry.section == "include" && entry.subsection.is_none() {
        return Some((IncludeCondition::Always, path));
    }
    if entry.section == "includeif" {
        let condition = parse_condition(entry.subsection.as_deref()?);
        return Some((condition, path));
    }
    None
}

fn parse_condition(text: &str) -> IncludeCondition {
    if let Some(rest) = text.strip_prefix("gitdir/i:") {
        return IncludeCondition::GitDir {
            pattern: rest.to_string(),
            case_insensitive: true,
        };
    }
    if let Some(rest) = text.strip_prefix("gitdir:") {
        return IncludeCondition::GitDir {
            pattern: rest.to_string(),
            case_insensitive: false,
        };
    }
    if let Some(rest) = text.strip_prefix("onbranch:") {
        return IncludeCondition::OnBranch(rest.to_string());
    }
    IncludeCondition::Other(text.to_string())
}

/// True for a Windows drive prefix like `C:/` or `D:\`.
fn has_drive_prefix(pattern: &str) -> bool {
    let mut chars = pattern.chars();
    matches!(
        (chars.next(), chars.next(), chars.next()),
        (Some(letter), Some(':'), Some('/') | Some('\\')) if letter.is_ascii_alphabetic()
    )
}

/// Match `text` against a `*`/`**`/`?` glob.
fn wildmatch(pattern: &str, text: &str, case_insensitive: bool) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    matches_from(&pattern, &text, case_insensitive)
}

fn matches_from(pattern: &[char], text: &[char], case_insensitive: bool) -> bool {
    let Some(&first) = pattern.first() else {
        return text.is_empty();
    };
    match first {
        '*' => {
            let double = pattern.get(1) == Some(&'*');
            let mut rest = if double { &pattern[2..] } else { &pattern[1..] };
            // A run of stars is one star at most.
            while rest.first() == Some(&'*') {
                rest = &rest[1..];
            }
            for take in 0..=text.len() {
                if take > 0 && !double && text[take - 1] == '/' {
                    break;
                }
                if matches_from(rest, &text[take..], case_insensitive) {
                    return true;
                }
            }
            false
        }
        '?' => {
            !text.is_empty()
                && text[0] != '/'
                && matches_from(&pattern[1..], &text[1..], case_insensitive)
        }
        literal => {
            !text.is_empty()
                && (if case_insensitive {
                    text[0].eq_ignore_ascii_case(&literal)
                } else {
                    text[0] == literal
                })
                && matches_from(&pattern[1..], &text[1..], case_insensitive)
        }
    }
}

// ------------------------------------------------------------- parsing

/// Parse a `[section]`, `[section "sub"]` or `[section.sub]` header.
fn parse_section_header(line: &str) -> Option<(String, Option<String>)> {
    let rest = line.strip_prefix('[')?;
    let mut quoted = false;
    let mut escaped = false;
    let mut close = None;
    for (index, c) in rest.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            ']' if !quoted => {
                close = Some(index);
                break;
            }
            _ => {}
        }
    }
    let close = close?;
    let after = rest[close + 1..].trim();
    if !after.is_empty() && !after.starts_with('#') && !after.starts_with(';') {
        return None;
    }
    let inner = rest[..close].trim();
    if inner.is_empty() {
        return None;
    }

    if let Some(quote) = inner.find('"') {
        let section = inner[..quote].trim();
        if !valid_section_name(section) {
            return None;
        }
        let (subsection, tail) = parse_quoted(&inner[quote..])?;
        if !tail.trim().is_empty() {
            return None;
        }
        return Some((section.to_ascii_lowercase(), Some(subsection)));
    }

    match inner.split_once('.') {
        Some((section, subsection)) => {
            let section = section.trim();
            let subsection = subsection.trim();
            if !valid_section_name(section)
                || subsection.is_empty()
                || subsection.chars().any(char::is_whitespace)
            {
                return None;
            }
            // Deprecated form: Git lowercases the subsection here.
            Some((
                section.to_ascii_lowercase(),
                Some(subsection.to_ascii_lowercase()),
            ))
        }
        None => {
            if !valid_section_name(inner) {
                return None;
            }
            Some((inner.to_ascii_lowercase(), None))
        }
    }
}

/// Read one double-quoted string, returning it and the unread tail.
fn parse_quoted(text: &str) -> Option<(String, &str)> {
    let rest = text.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = rest.char_indices();
    while let Some((index, c)) = chars.next() {
        match c {
            '"' => return Some((out, &rest[index + 1..])),
            '\\' => match chars.next() {
                Some((_, 'n')) => out.push('\n'),
                Some((_, 't')) => out.push('\t'),
                Some((_, 'b')) => out.push('\u{8}'),
                Some((_, other)) => out.push(other),
                None => return None,
            },
            other => out.push(other),
        }
    }
    None
}

fn valid_section_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .next()
            .map_or(false, |c| c.is_ascii_alphabetic())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_'))
}

fn valid_variable_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .next()
            .map_or(false, |c| c.is_ascii_alphabetic())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// Split `name = value` (or a bare `name`) off a variable line.
fn split_key(line: &str) -> Option<(String, Option<&str>)> {
    let end = line
        .find(|c: char| c.is_whitespace() || c == '=')
        .unwrap_or(line.len());
    let name = &line[..end];
    if !valid_variable_name(name) {
        return None;
    }
    let rest = line[end..].trim_start();
    if rest.is_empty() || rest.starts_with('#') || rest.starts_with(';') {
        return Some((name.to_ascii_lowercase(), None));
    }
    let value = rest.strip_prefix('=')?;
    Some((name.to_ascii_lowercase(), Some(value)))
}

/// Join continuation lines onto the value that starts at `first`.
fn collect_value<'a>(first: &str, lines: &mut std::str::Lines<'a>) -> String {
    let mut out = String::from(first);
    while ends_with_continuation(&out) {
        // Drop the continuation backslash, then append the next line verbatim.
        out.pop();
        match lines.next() {
            Some(next) => out.push_str(next.strip_suffix('\r').unwrap_or(next)),
            None => break,
        }
    }
    out
}

/// True when the line ends in an odd run of backslashes outside a comment.
fn ends_with_continuation(text: &str) -> bool {
    let mut quoted = false;
    let mut escaped = false;
    let mut effective = text.len();
    for (index, c) in text.char_indices() {
        if quoted && escaped {
            escaped = false;
            continue;
        }
        match c {
            '"' => quoted = !quoted,
            '\\' if quoted => escaped = true,
            '#' | ';' if !quoted => {
                effective = index;
                break;
            }
            _ => {}
        }
    }
    text[..effective]
        .chars()
        .rev()
        .take_while(|&c| c == '\\')
        .count()
        % 2
        == 1
}

/// Unquote a raw value and drop an unquoted trailing comment.
fn parse_value(raw: &str) -> String {
    let raw = raw.trim();
    // Cut an unquoted comment first, then trim the whitespace that preceded
    // it: trailing spaces before `#` are not part of the value, while spaces
    // inside a closing quote are.
    let mut quoted = false;
    let mut escaped = false;
    let mut cut = raw.len();
    for (index, c) in raw.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            '"' => quoted = !quoted,
            '\\' if quoted => escaped = true,
            '#' | ';' if !quoted => {
                cut = index;
                break;
            }
            _ => {}
        }
    }
    let raw = raw[..cut].trim_end();

    let mut out = String::new();
    let mut quoted = false;
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => quoted = !quoted,
            '\\' if quoted => match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('b') => out.push('\u{8}'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            },
            other => out.push(other),
        }
    }
    out
}

fn quote_value(value: &str) -> String {
    if !needs_quotes(value) {
        return value.to_string();
    }
    let mut out = String::from("\"");
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

fn needs_quotes(value: &str) -> bool {
    if value.is_empty() {
        return false;
    }
    if value
        .chars()
        .next()
        .map_or(false, char::is_whitespace)
        || value.chars().last().map_or(false, char::is_whitespace)
    {
        return true;
    }
    value
        .chars()
        .any(|c| matches!(c, '#' | ';' | '"' | '\\') || c.is_control())
}

fn escape_into(out: &mut String, text: &str) {
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
}

// --------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    const USER_CONFIG: &str = "\
[user]
\tname = Jane Doe
\temail = jane@example.com
[core]
\teditor = \"code --wait\"
\tautocrlf = input
[color \"diff\"]
\tmeta = yellow bold
[alias]
\tst = status -sb
\tlg = log --graph --oneline
";

    const REPO_CONFIG: &str = "\
[core]
\trepositoryformatversion = 0
\tfilemode = false
\tbare = false
[remote \"origin\"]
\turl = git@github.com:example/app.git
\tfetch = +refs/heads/*:refs/remotes/origin/*
[remote \"upstream\"]
\turl = https://github.com/example/app.git
[branch \"main\"]
\tremote = origin
\tmerge = refs/heads/main
";

    #[test]
    fn parses_user_identity_and_aliases() {
        let config = Config::parse(USER_CONFIG);
        assert_eq!(config.get("user.name"), Some("Jane Doe"));
        assert_eq!(config.get("user.email"), Some("jane@example.com"));
        assert_eq!(config.get("core.editor"), Some("code --wait"));
        assert_eq!(config.get("alias.st"), Some("status -sb"));
        assert_eq!(config.get("color.diff.meta"), Some("yellow bold"));
        assert_eq!(config.len(), 7);
    }

    #[test]
    fn parses_repository_config_remotes_and_branches() {
        let config = Config::parse(REPO_CONFIG);
        assert_eq!(
            config.get("remote.origin.url"),
            Some("git@github.com:example/app.git")
        );
        assert_eq!(
            config.get("remote.upstream.url"),
            Some("https://github.com/example/app.git")
        );
        assert_eq!(config.get("branch.main.remote"), Some("origin"));
        assert_eq!(config.get("core.filemode"), Some("false"));
        assert_eq!(config.subsections("remote"), vec!["origin", "upstream"]);
    }

    #[test]
    fn bare_key_is_implicit_true() {
        let config = Config::parse("[core]\n\tbare\n");
        let entry = config.get_entry("core.bare").expect("bare entry");
        assert_eq!(entry.value, None);
        assert_eq!(config.get("core.bare"), None);
        assert_eq!(config.get_bool("core.bare"), Some(true));
        assert_eq!(config.get_int("core.bare"), Some(1));
    }

    #[test]
    fn empty_assignment_is_empty_string() {
        let config = Config::parse("[user]\n\tname =\n");
        assert_eq!(config.get("user.name"), Some(""));
        assert_eq!(config.get_bool("user.name"), Some(false));
    }

    #[test]
    fn comments_end_values_outside_quotes() {
        let config = Config::parse(
            "# full line\n[core]\n\teditor = vim # trailing\n\texcludes = ; also\n",
        );
        assert_eq!(config.get("core.editor"), Some("vim"));
        assert_eq!(config.get("core.excludes"), Some(""));
        assert_eq!(config.len(), 2);
    }

    #[test]
    fn quoted_values_keep_comment_characters() {
        let config = Config::parse("[alias]\n\tnote = \"a # b ; c\"\n");
        assert_eq!(config.get("alias.note"), Some("a # b ; c"));
    }

    #[test]
    fn quoted_values_expand_escapes() {
        let config = Config::parse(
            "[core]\n\ttab = \"a\\tb\"\n\tnewline = \"a\\nb\"\n\tquote = \"say \\\"hi\\\"\"\n\tbackslash = \"C:\\\\tools\"\n\tbell = \"a\\bb\"\n",
        );
        assert_eq!(config.get("core.tab"), Some("a\tb"));
        assert_eq!(config.get("core.newline"), Some("a\nb"));
        assert_eq!(config.get("core.quote"), Some("say \"hi\""));
        assert_eq!(config.get("core.backslash"), Some("C:\\tools"));
        assert_eq!(config.get("core.bell"), Some("a\u{8}b"));
    }

    #[test]
    fn partially_quoted_value_concatenates() {
        let config = Config::parse("[alias]\n\tmix = before \"  middle  \" after\n");
        assert_eq!(config.get("alias.mix"), Some("before   middle   after"));
    }

    #[test]
    fn continuation_joins_the_next_line() {
        let config = Config::parse("[alias]\n\tmulti = one \\\n two \\\n three\n");
        // The next line is appended verbatim, so its leading space survives.
        assert_eq!(config.get("alias.multi"), Some("one  two  three"));
    }

    #[test]
    fn section_and_variable_names_are_case_insensitive() {
        let config = Config::parse("[Core]\n\tEditor = vim\n");
        assert_eq!(config.get("core.editor"), Some("vim"));
        assert_eq!(config.get("CORE.EDITOR"), Some("vim"));
        assert_eq!(config.entries()[0].section, "core");
        assert_eq!(config.entries()[0].name, "editor");
    }

    #[test]
    fn subsection_names_are_case_sensitive() {
        let config = Config::parse("[remote \"Origin\"]\n\turl = x\n");
        assert_eq!(config.get("remote.Origin.url"), Some("x"));
        assert_eq!(config.get("remote.origin.url"), None);
    }

    #[test]
    fn legacy_section_syntax_lowercases_subsection() {
        let config = Config::parse("[Section.SubPart]\n\tkey = v\n");
        let entry = &config.entries()[0];
        assert_eq!(entry.section, "section");
        assert_eq!(entry.subsection.as_deref(), Some("subpart"));
        assert_eq!(config.get("section.SubPart.key"), None);
        assert_eq!(config.get("section.subpart.key"), Some("v"));
    }

    #[test]
    fn crlf_bom_and_blank_lines_are_tolerated() {
        let text = "\u{feff}[user]\r\n\tname = Jane\r\n\r\n[core]\r\n\teditor = vim\r\n";
        let config = Config::parse(text);
        assert_eq!(config.get("user.name"), Some("Jane"));
        assert_eq!(config.get("core.editor"), Some("vim"));
    }

    #[test]
    fn malformed_lines_are_skipped() {
        let text = "\
key = before any section
[unclosed
[core]
\tok = 1
\tbad value without equals
[]
[section \"unterminated]
\tlost = v
= no name
[core]
\tstill = 2
";
        let config = Config::parse(text);
        assert_eq!(config.get("core.ok"), Some("1"));
        assert_eq!(config.get("core.still"), Some("2"));
        assert_eq!(config.len(), 2);
    }

    #[test]
    fn unicode_values_survive() {
        let config = Config::parse("[user]\n\tname = José María\n\tcity = 東京\n");
        assert_eq!(config.get("user.name"), Some("José María"));
        assert_eq!(config.get("user.city"), Some("東京"));
    }

    #[test]
    fn parse_never_panics_on_garbage() {
        let inputs = [
            "",
            "\0",
            "[",
            "[]",
            "[a",
            "[a \"",
            "[a \"x]",
            "[a]\\",
            "a = \"unterminated",
            "a = \"unterminated \\",
            "a = \\",
            "a = \\\n",
            "[a]\nb = \"\\q\\",
            "[a]\nb \\\n c = d",
            "[a]\n b = one\\\n[two]",
            "[a.\"b\"]\nc = d",
            "[[[[]]]]",
            "日本語 = 値",
            "[日本語]\nkey = 値",
            "\r\n\r\n[ a ]\r\n k = v \r\n",
        ];
        for input in inputs {
            let config = Config::parse(input);
            // Every lookup also has to survive the same hostile text.
            let _ = config.get("a.b");
            let _ = config.get_bool("a.b");
            let _ = config.get_int("a.b");
            let _ = config.get_all("a.b");
            let _ = config.to_text();
        }
    }

    #[test]
    fn get_returns_the_last_value() {
        let config = Config::parse("[remote \"origin\"]\n\turl = one\n\turl = two\n");
        assert_eq!(config.get("remote.origin.url"), Some("two"));
    }

    #[test]
    fn get_all_keeps_every_value_in_order() {
        let config = Config::parse(
            "[url \"git@github.com:\"]\n\tinsteadOf = gh:\n\tinsteadOf = ghs:\n[url \"https://github.com/\"]\n\tinsteadOf = gh:\n",
        );
        assert_eq!(
            config.get_all("url.git@github.com:.insteadof"),
            vec!["gh:", "ghs:"]
        );
        assert_eq!(
            config.get("url.https://github.com/.insteadof"),
            Some("gh:")
        );
        assert_eq!(config.get_all("missing.key"), Vec::<&str>::new());
    }

    #[test]
    fn dotted_lookup_with_dots_in_subsection() {
        let config = Config::parse("[url \"host:8443/team\"]\n\tinsteadOf = tp:\n");
        assert_eq!(config.get("url.host:8443/team.insteadof"), Some("tp:"));
        assert_eq!(config.entries()[0].key().to_dotted(), "url.host:8443/team.insteadof");
    }

    #[test]
    fn key_parses_and_formats() {
        let key = Key::parse("Remote.Origin.URL").expect("valid key");
        assert_eq!(key.section, "remote");
        assert_eq!(key.subsection.as_deref(), Some("Origin"));
        assert_eq!(key.name, "url");
        assert_eq!(key.to_dotted(), "remote.Origin.url");
        assert_eq!(format!("{key}"), "remote.Origin.url");

        let plain = Key::parse("core.editor").expect("valid key");
        assert_eq!(plain.subsection, None);

        assert_eq!(Key::parse("nodot"), None);
        assert_eq!(Key::parse(".name"), None);
        assert_eq!(Key::parse("section."), None);
        assert_eq!(Key::parse("sec tion.key"), None);
    }

    #[test]
    fn bool_values_follow_git_rules() {
        assert_eq!(parse_bool("true"), Some(true));
        assert_eq!(parse_bool("YES"), Some(true));
        assert_eq!(parse_bool("On"), Some(true));
        assert_eq!(parse_bool("1"), Some(true));
        assert_eq!(parse_bool("2"), Some(true));
        assert_eq!(parse_bool("false"), Some(false));
        assert_eq!(parse_bool("No"), Some(false));
        assert_eq!(parse_bool("off"), Some(false));
        assert_eq!(parse_bool("0"), Some(false));
        assert_eq!(parse_bool(""), Some(false));
        assert_eq!(parse_bool("maybe"), None);
    }

    #[test]
    fn int_values_accept_scale_suffixes() {
        assert_eq!(parse_int("42"), Some(42));
        assert_eq!(parse_int("-7"), Some(-7));
        assert_eq!(parse_int("+3"), Some(3));
        assert_eq!(parse_int("1k"), Some(1024));
        assert_eq!(parse_int("2M"), Some(2 * 1024 * 1024));
        assert_eq!(parse_int("1g"), Some(1024 * 1024 * 1024));
        assert_eq!(parse_int("  10  "), Some(10));
    }

    #[test]
    fn int_values_reject_overflow_and_junk() {
        assert_eq!(parse_int(""), None);
        assert_eq!(parse_int("-"), None);
        assert_eq!(parse_int("12x"), None);
        assert_eq!(parse_int("1kk"), None);
        assert_eq!(parse_int("9223372036854775807g"), None);
        assert_eq!(parse_int("99999999999999999999"), None);
    }

    #[test]
    fn path_values_expand_tilde() {
        let config = Config::parse("[core]\n\thooks = ~/hooks\n\tabs = /opt/x\n\tbare = ~\n");
        assert_eq!(
            config.get_path("core.hooks", "C:/Users/me"),
            Some("C:/Users/me/hooks".to_string())
        );
        assert_eq!(
            config.get_path("core.abs", "C:/Users/me"),
            Some("/opt/x".to_string())
        );
        assert_eq!(config.get_path("core.bare", "C:/Users/me/"), Some("C:/Users/me".to_string()));
        assert_eq!(config.get_path("core.hooks", ""), Some("~/hooks".to_string()));
        assert_eq!(config.get_path("missing.key", "C:/Users/me"), None);
    }

    #[test]
    fn set_replaces_every_existing_value() {
        let mut config = Config::parse("[remote \"origin\"]\n\turl = one\n\turl = two\n");
        assert!(config.set("remote.origin.url", "three"));
        assert_eq!(config.get_all("remote.origin.url"), vec!["three"]);
        assert_eq!(config.len(), 1);
    }

    #[test]
    fn set_adds_a_new_key() {
        let mut config = Config::default();
        assert!(!config.set("user.name", "Jane"));
        assert_eq!(config.get("user.name"), Some("Jane"));
        assert!(!config.set("not a key", "x"));
        assert_eq!(config.len(), 1);
    }

    #[test]
    fn add_keeps_values_append_only() {
        let mut config = Config::parse("[url \"a\"]\n\tinsteadOf = x:\n");
        assert!(config.add("url.a.insteadOf", "y:"));
        assert_eq!(config.get_all("url.a.insteadof"), vec!["x:", "y:"]);
        assert_eq!(config.get("url.a.insteadof"), Some("y:"));
        assert!(!config.add("bad", "x"));
    }

    #[test]
    fn remove_counts_removed_entries() {
        let mut config = Config::parse("[a]\n\tk = 1\n\tk = 2\n\tother = 3\n");
        assert_eq!(config.remove("a.k"), 2);
        assert_eq!(config.get("a.k"), None);
        assert_eq!(config.remove("a.k"), 0);
    }

    #[test]
    fn remove_section_scopes_by_subsection() {
        let mut config = Config::parse(
            "[remote \"origin\"]\n\turl = o\n[remote \"upstream\"]\n\turl = u\n[core]\n\teditor = vim\n",
        );
        assert_eq!(config.remove_section("remote", Some("origin")), 1);
        assert_eq!(config.get("remote.origin.url"), None);
        assert_eq!(config.get("remote.upstream.url"), Some("u"));
        assert_eq!(config.remove_section("remote", None), 1);
        assert_eq!(config.get("remote.upstream.url"), None);
        assert_eq!(config.get("core.editor"), Some("vim"));
    }

    #[test]
    fn section_entries_and_len() {
        let config = Config::parse("[remote \"a\"]\n\turl = x\n[core]\n\teditor = v\n[remote \"b\"]\n\turl = y\n");
        assert_eq!(config.section_entries("remote").len(), 2);
        assert_eq!(config.subsections("remote"), vec!["a", "b"]);
        assert_eq!(config.subsections("missing"), Vec::<&str>::new());
        assert!(!config.is_empty());
        assert!(Config::default().is_empty());
    }

    #[test]
    fn serialization_round_trips() {
        for sample in [USER_CONFIG, REPO_CONFIG] {
            let config = Config::parse(sample);
            let text = config.to_text();
            let reparsed = Config::parse(&text);
            assert_eq!(reparsed.entries(), config.entries());
            assert_eq!(format!("{config}"), text);
        }
    }

    #[test]
    fn serialization_round_trips_legacy_sections() {
        let config = Config::parse("[A.B]\n\tkey = v\n");
        let reparsed = Config::parse(&config.to_text());
        assert_eq!(reparsed.entries(), config.entries());
    }

    #[test]
    fn serialization_quotes_special_values() {
        let mut config = Config::default();
        config.set("core.hash", "a # b");
        config.set("core.semi", "a;b");
        config.set("core.quote", "say \"hi\"");
        config.set("core.newline", "a\nb");
        config.set("core.tabs", "a\tb");
        config.set("core.padded", "  padded  ");
        config.set("core.backslash", "ends\\");
        config.set("core.plain", "plain value");

        let text = config.to_text();
        let reparsed = Config::parse(&text);
        for key in [
            "core.hash",
            "core.semi",
            "core.quote",
            "core.newline",
            "core.tabs",
            "core.padded",
            "core.backslash",
            "core.plain",
        ] {
            assert_eq!(reparsed.get(key), config.get(key), "key {key}");
        }
        assert!(text.contains("core.plain = plain value") || text.contains("plain = plain value"));
    }

    #[test]
    fn includes_are_listed_with_conditions() {
        let config = Config::parse(
            "[include]\n\tpath = ~/.gitconfig.local\n[includeIf \"gitdir:~/work/\"]\n\tpath = ~/work.gitconfig\n[includeIf \"onbranch:feature/\"]\n\tpath = ~/feature.gitconfig\n[includeIf \"weird:thing\"]\n\tpath = ~/weird.gitconfig\n",
        );
        let includes = config.includes();
        assert_eq!(includes.len(), 4);
        assert_eq!(includes[0].condition, IncludeCondition::Always);
        assert_eq!(includes[0].path, "~/.gitconfig.local");
        assert_eq!(
            includes[1].condition,
            IncludeCondition::GitDir {
                pattern: "~/work/".to_string(),
                case_insensitive: false
            }
        );
        assert_eq!(
            includes[2].condition,
            IncludeCondition::OnBranch("feature/".to_string())
        );
        assert_eq!(
            includes[3].condition,
            IncludeCondition::Other("weird:thing".to_string())
        );
    }

    #[test]
    fn include_conditions_match_paths_and_branches() {
        let context = IncludeContext {
            git_dir: "C:/Users/me/work/project/.git",
            branch: "feature/login",
            home: "C:/Users/me",
        };
        let gitdir = |pattern: &str| IncludeCondition::GitDir {
            pattern: pattern.to_string(),
            case_insensitive: false,
        };
        assert!(IncludeCondition::Always.matches(&context));
        assert!(gitdir("~/work/").matches(&context));
        assert!(gitdir("C:/Users/me/work/**").matches(&context));
        assert!(!gitdir("~/other/").matches(&context));
        assert!(IncludeCondition::GitDir {
            pattern: "~/WORK/".to_string(),
            case_insensitive: true
        }
        .matches(&context));
        assert!(!IncludeCondition::GitDir {
            pattern: "~/WORK/".to_string(),
            case_insensitive: false
        }
        .matches(&context));
        assert!(IncludeCondition::OnBranch("feature/".to_string()).matches(&context));
        assert!(IncludeCondition::OnBranch("feature/*".to_string()).matches(&context));
        assert!(!IncludeCondition::OnBranch("feature/*".to_string()).matches(&IncludeContext {
            git_dir: "",
            branch: "feature/a/b",
            home: "",
        }));
        assert!(!IncludeCondition::OnBranch("main".to_string()).matches(&context));
        assert!(!IncludeCondition::Other("x".to_string()).matches(&context));
    }

    #[test]
    fn resolve_includes_inlines_files_in_place() {
        let mut files: HashMap<&str, &str> = HashMap::new();
        files.insert(
            "sub",
            "[user]\n\temail = sub@example.com\n[include]\n\tpath = nested\n",
        );
        files.insert("nested", "[core]\n\thooks = nested-hooks\n");
        let config = Config::parse("[user]\n\tname = Root\n[include]\n\tpath = sub\n[core]\n\teditor = vim\n");
        let context = IncludeContext::default();

        let resolved = resolve_includes(&config, &context, |path| {
            files.get(path).map(|text| text.to_string())
        }, 5);

        assert_eq!(resolved.get("user.name"), Some("Root"));
        assert_eq!(resolved.get("user.email"), Some("sub@example.com"));
        assert_eq!(resolved.get("core.hooks"), Some("nested-hooks"));
        assert_eq!(resolved.get("core.editor"), Some("vim"));
        assert!(resolved.includes().is_empty());
    }

    #[test]
    fn resolve_includes_respects_depth_limit() {
        let mut files: HashMap<&str, &str> = HashMap::new();
        files.insert("loop", "[include]\n\tpath = loop\n[core]\n\tlooped = yes\n");
        let config = Config::parse("[include]\n\tpath = loop\n");

        let none = resolve_includes(&config, &IncludeContext::default(), |path| {
            files.get(path).map(|text| text.to_string())
        }, 0);
        assert!(none.is_empty());

        let once = resolve_includes(&config, &IncludeContext::default(), |path| {
            files.get(path).map(|text| text.to_string())
        }, 1);
        assert_eq!(once.get("core.looped"), Some("yes"));
        assert_eq!(once.len(), 1);
    }

    #[test]
    fn resolve_includes_skips_missing_files() {
        let config = Config::parse("[include]\n\tpath = nowhere\n[core]\n\teditor = vim\n");
        let resolved = resolve_includes(&config, &IncludeContext::default(), |_| None, 4);
        assert_eq!(resolved.get("core.editor"), Some("vim"));
        assert_eq!(resolved.len(), 1);
    }

    #[test]
    fn merge_appends_entries() {
        let mut left = Config::parse("[a]\n\tk = 1\n");
        let right = Config::parse("[b]\n\tk = 2\n");
        left.merge(&right);
        assert_eq!(left.len(), 2);
        assert_eq!(left.get("a.k"), Some("1"));
        assert_eq!(left.get("b.k"), Some("2"));
    }
}
