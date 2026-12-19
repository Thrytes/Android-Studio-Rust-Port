//! Git submodules: configuration, status and the commands that move them.
//!
//! A superproject tracks submodules in two independent places, and the panel
//! has to show both without a repository:
//!
//! # `.gitmodules`
//!
//! Git-config syntax. One section per submodule, the subsection is the
//! submodule name (usually its path):
//!
//! ```text
//! [submodule "libs/foo"]
//!     path = libs/foo
//!     url = https://example.com/foo.git
//!     branch = main
//! ```
//!
//! Keys and section names are case-insensitive, `#` and `;` start a comment
//! outside quotes, values may be C-quoted (`\"`, `\\`, `\n`, `\t`), and a
//! duplicated section merges with the earlier one (last value wins), exactly
//! like `git config`. Sections other than `submodule` and keys other than
//! `path`, `url`, `branch` and `update` are ignored.
//!
//! # `git submodule status`
//!
//! One line per submodule: a marker, the commit currently checked out, the
//! path and an optional `(describe)` suffix:
//!
//! ```text
//!  1a2b... libs/foo (v1.2.0)
//! +9f8e... libs/bar (heads/main)
//! -0a1b... third_party/baz
//! Uabcd... nested/qux
//! ```
//!
//! The marker says where the working tree stands relative to the gitlink
//! recorded in the superproject index: a space means they match, `+` means the
//! checked-out commit differs, `-` means the submodule was never initialized
//! and `U` means the gitlink has merge conflicts. Both SHA-1 (40 hex) and
//! SHA-256 (64 hex) object names are accepted.
//!
//! Every parser here is plain string work, skips malformed input and never
//! panics, so the model can be tested without a repository.

/// Relationship between a submodule's working tree and the recorded gitlink.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// A space marker: checked out at the commit recorded in the index.
    Current,
    /// `+`: the checked-out commit differs from the recorded gitlink.
    Modified,
    /// `-`: not initialized, so there is no working tree yet.
    NotInitialized,
    /// `U`: the gitlink is in a merge conflict.
    Conflict,
    /// Configured in `.gitmodules` but absent from the status output.
    Missing,
}

impl State {
    /// Short human label for the status column.
    pub fn label(self) -> &'static str {
        match self {
            State::Current => "current",
            State::Modified => "modified",
            State::NotInitialized => "not initialized",
            State::Conflict => "conflict",
            State::Missing => "missing",
        }
    }

    /// Map the first character of a status line to a state.
    pub fn from_marker(marker: char) -> Option<Self> {
        match marker {
            ' ' => Some(State::Current),
            '+' => Some(State::Modified),
            '-' => Some(State::NotInitialized),
            'U' => Some(State::Conflict),
            _ => None,
        }
    }
}

/// One line of `git submodule status`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    /// Commit checked out in the submodule's working tree.
    pub sha: String,
    /// Path relative to the superproject root.
    pub path: String,
    /// Text from the trailing `(describe)` suffix, when git printed one.
    pub describe: Option<String>,
    /// State encoded by the leading marker.
    pub state: State,
}

/// One `[submodule "..."]` section of `.gitmodules`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Submodule {
    /// Subsection name; git defaults it to the path when the section is added.
    pub name: String,
    /// Where the submodule is mounted, relative to the superproject root.
    pub path: String,
    /// Remote to clone from, possibly relative to the superproject remote.
    pub url: String,
    /// Branch git should track on update, when configured.
    pub branch: Option<String>,
    /// `update` strategy (`checkout`, `rebase`, `merge`, `none`), when set.
    pub update: Option<String>,
}

impl Submodule {
    /// A section is usable once it has both a path and a URL.
    pub fn is_complete(&self) -> bool {
        !self.path.is_empty() && !self.url.is_empty()
    }
}

/// `.gitmodules` configuration joined with the matching status line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Submodule name from `.gitmodules`, or the path for an orphan gitlink.
    pub name: String,
    /// Mount point relative to the superproject root.
    pub path: String,
    /// Configured remote; empty for a gitlink with no `.gitmodules` section.
    pub url: String,
    /// Configured branch, when any.
    pub branch: Option<String>,
    /// Status line for this path, when git reported one.
    pub status: Option<Status>,
}

impl Entry {
    /// State of this entry; `Missing` when the status output had no line.
    pub fn state(&self) -> State {
        match &self.status {
            Some(status) => status.state,
            None => State::Missing,
        }
    }

    /// True when the working tree needs `git submodule update --init`.
    pub fn needs_init(&self) -> bool {
        matches!(self.state(), State::NotInitialized | State::Missing)
    }

    /// True when the checked-out commit differs from the recorded gitlink.
    pub fn drift(&self) -> bool {
        matches!(self.state(), State::Modified | State::Conflict)
    }
}

// ------------------------------------------------------------- .gitmodules

/// Parse `.gitmodules` into one [`Submodule`] per section, in file order.
///
/// Malformed headers, keys outside a section and unknown keys are skipped.
/// Repeated sections merge by name: the later value of a key wins.
pub fn parse_gitmodules(text: &str) -> Vec<Submodule> {
    let mut out: Vec<Submodule> = Vec::new();
    let mut current: Option<usize> = None;

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') {
            current = parse_section(line).map(|name| match out.iter().position(|s| s.name == name) {
                Some(index) => index,
                None => {
                    out.push(Submodule {
                        name,
                        ..Submodule::default()
                    });
                    out.len() - 1
                }
            });
            continue;
        }
        let Some(index) = current else {
            continue;
        };
        let Some((key, value)) = split_key_value(line) else {
            continue;
        };
        let target = &mut out[index];
        match key.as_str() {
            "path" => target.path = value,
            "url" => target.url = value,
            "branch" => target.branch = Some(value),
            "update" => target.update = Some(value),
            _ => {}
        }
    }
    out
}

/// Parse a `[submodule "name"]` header, returning the subsection name.
fn parse_section(line: &str) -> Option<String> {
    let body = line.strip_prefix('[')?;
    let name_end = body.find(|c: char| c.is_whitespace())?;
    if !body[..name_end].eq_ignore_ascii_case("submodule") {
        return None;
    }
    let rest = body[name_end..].trim_start();
    let name = if let Some(quoted) = rest.strip_prefix('"') {
        let mut out = String::new();
        let mut chars = quoted.chars();
        while let Some(c) = chars.next() {
            match c {
                '"' => break,
                '\\' => match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some('b') => out.push('\u{8}'),
                    Some(other) => out.push(other),
                    None => break,
                },
                other => out.push(other),
            }
        }
        out
    } else {
        let end = rest.find(']').unwrap_or(rest.len());
        rest[..end].trim().to_string()
    };
    if name.is_empty() {
        None
    } else {
        Some(name)
    }
}

/// Split `key = value`, dropping a trailing comment from the value.
fn split_key_value(line: &str) -> Option<(String, String)> {
    let eq = line.find('=')?;
    let key = line[..eq].trim().to_ascii_lowercase();
    if key.is_empty() {
        return None;
    }
    let raw = strip_comment(&line[eq + 1..]);
    Some((key, unquote_git_value(raw.trim())))
}

/// Cut at the first `#` or `;` that is outside a quoted span.
fn strip_comment(text: &str) -> &str {
    let mut in_quotes = false;
    let mut escaped = false;
    for (index, c) in text.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            '\\' if in_quotes => escaped = true,
            '"' => in_quotes = !in_quotes,
            '#' | ';' if !in_quotes => return &text[..index],
            _ => {}
        }
    }
    text
}

/// Remove the surrounding quotes of a git-config value and expand escapes.
fn unquote_git_value(raw: &str) -> String {
    let Some(inner) = raw
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
    else {
        return raw.to_string();
    };
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('b') => out.push('\u{8}'),
            Some('"') => out.push('"'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

// ---------------------------------------------------------------- status

/// Parse `git submodule status [--recursive]` output.
///
/// Lines with an unknown marker, a short/invalid object name or no path are
/// skipped. A trailing `(describe)` suffix is split from the path.
pub fn parse_status(text: &str) -> Vec<Status> {
    text.lines().filter_map(parse_status_line).collect()
}

fn parse_status_line(line: &str) -> Option<Status> {
    let line = line.trim_end_matches('\r');
    if line.trim().is_empty() {
        return None;
    }
    let mut chars = line.chars();
    let state = State::from_marker(chars.next()?)?;
    let rest = chars.as_str().trim_start();
    let sha_end = rest.find(|c: char| c.is_whitespace())?;
    let sha = &rest[..sha_end];
    if !is_sha(sha) {
        return None;
    }
    let after = rest[sha_end..].trim();
    if after.is_empty() {
        return None;
    }
    let (path, describe) = split_describe(after);
    Some(Status {
        sha: sha.to_ascii_lowercase(),
        path: path.to_string(),
        describe,
        state,
    })
}

/// Split `path (describe)` at the last ` (` when the line ends with `)`.
fn split_describe(after: &str) -> (&str, Option<String>) {
    if after.ends_with(')') {
        if let Some(open) = after.rfind(" (") {
            return (
                after[..open].trim_end(),
                Some(after[open + 2..after.len() - 1].to_string()),
            );
        }
    }
    (after, None)
}

/// True for a full SHA-1 (40 hex) or SHA-256 (64 hex) object name.
pub fn is_sha(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.bytes().all(|b| b.is_ascii_hexdigit())
}

// ------------------------------------------------------------ reconciliation

/// Join `.gitmodules` sections with status lines by path.
///
/// The result is sorted by path and also contains status lines whose path has
/// no `.gitmodules` section (an orphan gitlink), with an empty URL. A
/// configured submodule without a status line is kept with `status: None`.
pub fn reconcile(submodules: &[Submodule], statuses: &[Status]) -> Vec<Entry> {
    let mut entries: Vec<Entry> = Vec::new();
    for sub in submodules {
        if entries.iter().any(|entry| entry.path == sub.path) {
            continue;
        }
        let status = statuses
            .iter()
            .find(|status| status.path == sub.path)
            .cloned();
        entries.push(Entry {
            name: sub.name.clone(),
            path: sub.path.clone(),
            url: sub.url.clone(),
            branch: sub.branch.clone(),
            status,
        });
    }
    for status in statuses {
        if entries.iter().any(|entry| entry.path == status.path) {
            continue;
        }
        entries.push(Entry {
            name: status.path.clone(),
            path: status.path.clone(),
            url: String::new(),
            branch: None,
            status: Some(status.clone()),
        });
    }
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    entries
}

// ---------------------------------------------------------------- commands

/// Command that registers submodules from `.gitmodules` in `.git/config`.
pub fn init_command() -> String {
    "git submodule init".to_string()
}

/// Command that clones/checks out submodules at the recorded gitlink.
///
/// With paths, only those submodules are updated (after `--`).
pub fn update_command(paths: &[String], recursive: bool) -> String {
    let mut command = String::from("git submodule update --init");
    if recursive {
        command.push_str(" --recursive");
    }
    append_paths(&mut command, paths);
    command
}

/// Command that re-copies the remote URL from `.gitmodules` into `.git/config`.
pub fn sync_command(paths: &[String]) -> String {
    let mut command = String::from("git submodule sync --recursive");
    append_paths(&mut command, paths);
    command
}

/// Command that unregisters and removes a submodule's working tree.
pub fn deinit_command(paths: &[String]) -> String {
    let mut command = String::from("git submodule deinit -f");
    append_paths(&mut command, paths);
    command
}

/// Command that runs `command` inside every submodule.
pub fn foreach_command(command: &str) -> String {
    format!(
        "git submodule foreach --recursive {}",
        shell_single_quote(command)
    )
}

fn append_paths(command: &mut String, paths: &[String]) {
    if paths.is_empty() {
        return;
    }
    command.push_str(" --");
    for path in paths {
        command.push(' ');
        command.push_str(&quote_arg(path));
    }
}

/// Quote a path for the shell only when it contains characters that need it.
fn quote_arg(text: &str) -> String {
    let needs_quotes = text.is_empty()
        || text
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '"' | '\'' | '$' | '`' | '&' | '|' | '<' | '>'));
    if !needs_quotes {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '$' | '`' => {
                out.push('\\');
                out.push(c);
            }
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

/// POSIX single-quote a command so the shell passes it through verbatim.
fn shell_single_quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('\'');
    for c in text.chars() {
        if c == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(c);
        }
    }
    out.push('\'');
    out
}

// -------------------------------------------------------------- serializing

/// Render sections back to canonical `.gitmodules` text.
///
/// Sections without a name are skipped; empty path/url keys are omitted so a
/// half-filled section cannot produce an invalid file.
pub fn serialize_gitmodules(submodules: &[Submodule]) -> String {
    let mut out = String::new();
    for sub in submodules {
        if sub.name.is_empty() {
            continue;
        }
        out.push_str("[submodule \"");
        out.push_str(&escape_name(&sub.name));
        out.push_str("\"]\n");
        if !sub.path.is_empty() {
            out.push_str("\tpath = ");
            out.push_str(&quote_value(&sub.path));
            out.push('\n');
        }
        if !sub.url.is_empty() {
            out.push_str("\turl = ");
            out.push_str(&quote_value(&sub.url));
            out.push('\n');
        }
        if let Some(branch) = &sub.branch {
            out.push_str("\tbranch = ");
            out.push_str(&quote_value(branch));
            out.push('\n');
        }
        if let Some(update) = &sub.update {
            out.push_str("\tupdate = ");
            out.push_str(&quote_value(update));
            out.push('\n');
        }
    }
    out
}

fn escape_name(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out
}

fn quote_value(value: &str) -> String {
    let needs_quotes = value.is_empty()
        || value.starts_with(char::is_whitespace)
        || value.ends_with(char::is_whitespace)
        || value
            .chars()
            .any(|c| matches!(c, '#' | ';' | '"' | '\\') || c.is_control());
    if !needs_quotes {
        return value.to_string();
    }
    let mut out = String::new();
    out.push('"');
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

// ------------------------------------------------------------------- paths

/// Reject a submodule path that is empty, absolute or escapes the repository.
pub fn validate_path(path: &str) -> Result<(), String> {
    if path.is_empty() {
        return Err("submodule path is empty".to_string());
    }
    if path.contains('\0') {
        return Err("submodule path contains a NUL byte".to_string());
    }
    if path.starts_with('/') || path.starts_with('\\') {
        return Err(format!("submodule path `{path}` is absolute"));
    }
    let mut chars = path.chars();
    if let (Some(first), Some(':')) = (chars.next(), chars.next()) {
        if first.is_ascii_alphabetic() {
            return Err(format!("submodule path `{path}` is absolute"));
        }
    }
    if path
        .split(|c| c == '/' || c == '\\')
        .any(|component| component == "..")
    {
        return Err(format!("submodule path `{path}` escapes the repository"));
    }
    Ok(())
}

// --------------------------------------------------------------------- url

/// Resolve a relative submodule URL against the superproject's remote URL.
///
/// Git resolves `./x` and `../x` against the directory of the superproject
/// remote, not against the working tree, so the host always stays intact:
/// `https://h/o/super.git` + `../x.git` becomes `https://h/x.git`. Absolute
/// URLs (anything not starting with `./` or `../`) are returned unchanged.
pub fn resolve_url(base: &str, url: &str) -> String {
    if !(url.starts_with("./") || url.starts_with("../")) {
        return url.to_string();
    }
    let Some((prefix, mut components)) = base_directory(base) else {
        return url.to_string();
    };
    for segment in url.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                components.pop();
            }
            other => components.push(other.to_string()),
        }
    }
    let mut out = prefix;
    out.push_str(&components.join("/"));
    out
}

/// Split a remote URL into its fixed prefix and the directory components.
fn base_directory(base: &str) -> Option<(String, Vec<String>)> {
    let (prefix, path) = if let Some(scheme) = base.find("://") {
        let after = &base[scheme + 3..];
        let host_end = after.find('/')?;
        (
            format!("{}://{}/", &base[..scheme], &after[..host_end]),
            &after[host_end + 1..],
        )
    } else if let Some(colon) = base.find(':') {
        if base[..colon].contains('/') {
            (String::new(), base)
        } else {
            (format!("{}:", &base[..colon]), &base[colon + 1..])
        }
    } else {
        (String::new(), base)
    };
    let directory = match path.rfind('/') {
        Some(slash) => &path[..slash],
        None => "",
    };
    let components = directory
        .split('/')
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect();
    Some((prefix, components))
}

// ------------------------------------------------------------------ summary

/// One-line count per state for the VCS panel: `3 submodule(s): 2 current, 1 missing`.
pub fn summary(entries: &[Entry]) -> String {
    if entries.is_empty() {
        return "0 submodule(s)".to_string();
    }
    let mut current = 0;
    let mut modified = 0;
    let mut uninitialized = 0;
    let mut conflict = 0;
    let mut missing = 0;
    for entry in entries {
        match entry.state() {
            State::Current => current += 1,
            State::Modified => modified += 1,
            State::NotInitialized => uninitialized += 1,
            State::Conflict => conflict += 1,
            State::Missing => missing += 1,
        }
    }
    let mut details = Vec::new();
    for (count, label) in [
        (current, "current"),
        (modified, "modified"),
        (uninitialized, "not initialized"),
        (conflict, "conflict"),
        (missing, "missing"),
    ] {
        if count > 0 {
            details.push(format!("{count} {label}"));
        }
    }
    if details.is_empty() {
        format!("{} submodule(s)", entries.len())
    } else {
        format!("{} submodule(s): {}", entries.len(), details.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA_FOO: &str = "1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b";
    const SHA_BAR: &str = "9f8e7d6c5b4a39281706f5e4d3c2b1a09f8e7d6c";
    const SHA_BAZ: &str = "0a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d";
    const SHA_QUX: &str = "abcdef0123456789abcdef0123456789abcdef01";

    fn sub(name: &str, path: &str, url: &str) -> Submodule {
        Submodule {
            name: name.to_string(),
            path: path.to_string(),
            url: url.to_string(),
            branch: None,
            update: None,
        }
    }

    fn status(sha: &str, path: &str, state: State) -> Status {
        Status {
            sha: sha.to_string(),
            path: path.to_string(),
            describe: None,
            state,
        }
    }

    #[test]
    fn gitmodules_parses_sections_in_order() {
        let text = "\
# project modules
[submodule \"libs/foo\"]
\tpath = libs/foo
\turl = https://example.com/foo.git
\tbranch = main

[submodule \"third_party/bar\"]
\tpath = third_party/bar
\turl = ../bar.git
";
        let subs = parse_gitmodules(text);
        assert_eq!(subs.len(), 2);
        assert_eq!(subs[0].name, "libs/foo");
        assert_eq!(subs[0].path, "libs/foo");
        assert_eq!(subs[0].url, "https://example.com/foo.git");
        assert_eq!(subs[0].branch.as_deref(), Some("main"));
        assert_eq!(subs[1].url, "../bar.git");
        assert!(subs[1].is_complete());
        assert_eq!(subs[1].branch, None);
    }

    #[test]
    fn gitmodules_merges_duplicate_sections() {
        let text = "\
[submodule \"x\"]
\tpath = x
[submodule \"x\"]
\turl = https://example.com/x.git
";
        let subs = parse_gitmodules(text);
        assert_eq!(subs.len(), 1);
        assert_eq!(subs[0].path, "x");
        assert_eq!(subs[0].url, "https://example.com/x.git");
    }

    #[test]
    fn gitmodules_ignores_other_sections_and_keys() {
        let text = "\
[core]
\trepositoryformatversion = 0
[submodule \"a\"]
\tpath = a
\turl = https://example.com/a.git
\tshallow = true
\tignored = value
";
        let subs = parse_gitmodules(text);
        assert_eq!(subs.len(), 1);
        assert_eq!(subs[0].name, "a");
        assert_eq!(subs[0].update, None);
    }

    #[test]
    fn gitmodules_reads_quoted_values_and_comments() {
        let text = "\
[submodule \"spacey\"]
\tpath = \"libs/with space\"
\turl = \"https://example.com/a b.git\" ; pinned mirror
";
        let subs = parse_gitmodules(text);
        assert_eq!(subs.len(), 1);
        assert_eq!(subs[0].path, "libs/with space");
        assert_eq!(subs[0].url, "https://example.com/a b.git");
    }

    #[test]
    fn gitmodules_expands_escapes_in_quoted_names_and_values() {
        let text = "[submodule \"a\\\"b\"]\n\tpath = a\n\turl = \"u\\tv\"\n";
        let subs = parse_gitmodules(text);
        assert_eq!(subs.len(), 1);
        assert_eq!(subs[0].name, "a\"b");
        assert_eq!(subs[0].url, "u\tv");
    }

    #[test]
    fn gitmodules_skips_keys_outside_a_section() {
        let subs = parse_gitmodules("path = loose\nurl = loose\n");
        assert!(subs.is_empty());
    }

    #[test]
    fn gitmodules_empty_input_is_empty() {
        assert!(parse_gitmodules("").is_empty());
        assert!(parse_gitmodules("\n\n# only comments\n").is_empty());
    }

    #[test]
    fn status_parses_every_marker() {
        let text = format!(
            " {SHA_FOO} libs/foo (v1.2.0)\n+{SHA_BAR} libs/bar (heads/main)\n-{SHA_BAZ} third_party/baz\nU{SHA_QUX} nested/qux\n"
        );
        let statuses = parse_status(&text);
        assert_eq!(statuses.len(), 4);
        assert_eq!(statuses[0].state, State::Current);
        assert_eq!(statuses[0].describe.as_deref(), Some("v1.2.0"));
        assert_eq!(statuses[1].state, State::Modified);
        assert_eq!(statuses[1].path, "libs/bar");
        assert_eq!(statuses[2].state, State::NotInitialized);
        assert_eq!(statuses[3].state, State::Conflict);
        assert_eq!(statuses[0].sha, SHA_FOO);
    }

    #[test]
    fn status_keeps_spaces_in_paths() {
        let text = format!(" {SHA_FOO} libs/my module (v2)\n");
        let statuses = parse_status(&text);
        assert_eq!(statuses.len(), 1);
        assert_eq!(statuses[0].path, "libs/my module");
        assert_eq!(statuses[0].describe.as_deref(), Some("v2"));
    }

    #[test]
    fn status_accepts_sha256_object_names() {
        let sha256 = "a".repeat(64);
        let text = format!("+{sha256} libs/foo\n");
        let statuses = parse_status(&text);
        assert_eq!(statuses.len(), 1);
        assert_eq!(statuses[0].sha, sha256);
    }

    #[test]
    fn status_skips_malformed_lines() {
        let text = "\
not a status line
 abc123 libs/short
+1234567890 libs/nothex
+\n
";
        assert!(parse_status(text).is_empty());
    }

    #[test]
    fn status_handles_crlf_and_blank_lines() {
        let text = format!("\r\n {SHA_FOO} libs/foo\r\n\r\n");
        let statuses = parse_status(&text);
        assert_eq!(statuses.len(), 1);
        assert_eq!(statuses[0].path, "libs/foo");
    }

    #[test]
    fn is_sha_checks_length_and_hex() {
        assert!(is_sha(SHA_FOO));
        assert!(is_sha(&"0".repeat(64)));
        assert!(!is_sha("abc123"));
        assert!(!is_sha(&"g".repeat(40)));
        assert!(!is_sha(""));
    }

    #[test]
    fn reconcile_joins_config_and_status_by_path() {
        let subs = vec![
            sub("libs/foo", "libs/foo", "https://example.com/foo.git"),
            sub("libs/bar", "libs/bar", "https://example.com/bar.git"),
        ];
        let statuses = vec![
            status(SHA_FOO, "libs/foo", State::Current),
            status(SHA_BAR, "libs/bar", State::Modified),
        ];
        let entries = reconcile(&subs, &statuses);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].path, "libs/bar");
        assert_eq!(entries[0].state(), State::Modified);
        assert!(entries[0].drift());
        assert_eq!(entries[1].state(), State::Current);
        assert!(!entries[1].drift());
    }

    #[test]
    fn reconcile_marks_configured_but_unreported_as_missing() {
        let subs = vec![sub("libs/foo", "libs/foo", "https://example.com/foo.git")];
        let entries = reconcile(&subs, &[]);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].state(), State::Missing);
        assert!(entries[0].needs_init());
    }

    #[test]
    fn reconcile_keeps_orphan_status_lines() {
        let statuses = vec![status(SHA_BAZ, "third_party/baz", State::NotInitialized)];
        let entries = reconcile(&[], &statuses);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "third_party/baz");
        assert_eq!(entries[0].url, "");
        assert!(entries[0].needs_init());
    }

    #[test]
    fn reconcile_sorts_by_path() {
        let subs = vec![
            sub("z", "z", "u"),
            sub("a", "a", "u"),
            sub("m", "m", "u"),
        ];
        let paths: Vec<String> = reconcile(&subs, &[])
            .into_iter()
            .map(|entry| entry.path)
            .collect();
        assert_eq!(paths, vec!["a", "m", "z"]);
    }

    #[test]
    fn serialize_round_trips_through_parser() {
        let subs = vec![
            Submodule {
                branch: Some("main".to_string()),
                ..sub("libs/foo", "libs/foo", "https://example.com/foo.git")
            },
            sub("bar", "third_party/bar", "../bar.git"),
        ];
        let text = serialize_gitmodules(&subs);
        assert_eq!(parse_gitmodules(&text), subs);
    }

    #[test]
    fn serialize_quotes_values_that_need_it() {
        let subs = vec![sub("x", "x", "https://example.com/a#b")];
        let text = serialize_gitmodules(&subs);
        assert!(text.contains("url = \"https://example.com/a#b\""));
        assert_eq!(parse_gitmodules(&text), subs);
    }

    #[test]
    fn serialize_skips_unnamed_sections() {
        let subs = vec![Submodule {
            path: "x".to_string(),
            ..Submodule::default()
        }];
        assert_eq!(serialize_gitmodules(&subs), "");
    }

    #[test]
    fn validate_path_accepts_relative_paths() {
        assert!(validate_path("libs/foo").is_ok());
        assert!(validate_path("a/b/c").is_ok());
        assert!(validate_path("./x").is_ok());
        assert!(validate_path("nested\\win\\path").is_ok());
    }

    #[test]
    fn validate_path_rejects_absolute_and_escaping_paths() {
        assert!(validate_path("").is_err());
        assert!(validate_path("/abs").is_err());
        assert!(validate_path("\\abs").is_err());
        assert!(validate_path("C:/abs").is_err());
        assert!(validate_path("a/../b").is_err());
        assert!(validate_path("..\\b").is_err());
        assert!(validate_path("a\0b").is_err());
    }

    #[test]
    fn update_command_quotes_paths_and_honours_recursion() {
        let paths = vec!["libs/foo".to_string(), "libs/my module".to_string()];
        assert_eq!(
            update_command(&paths, true),
            "git submodule update --init --recursive -- libs/foo \"libs/my module\""
        );
        assert_eq!(
            update_command(&[], false),
            "git submodule update --init"
        );
    }

    #[test]
    fn other_commands_are_well_formed() {
        assert_eq!(init_command(), "git submodule init");
        assert_eq!(
            sync_command(&["a".to_string()]),
            "git submodule sync --recursive -- a"
        );
        assert_eq!(deinit_command(&[]), "git submodule deinit -f");
        assert_eq!(
            foreach_command("git clean -ffd"),
            "git submodule foreach --recursive 'git clean -ffd'"
        );
        assert_eq!(
            foreach_command("echo 'hi'"),
            "git submodule foreach --recursive 'echo '\\''hi'\\'''"
        );
    }

    #[test]
    fn resolve_url_handles_relative_forms() {
        let base = "https://github.com/org/super.git";
        assert_eq!(
            resolve_url(base, "./sub.git"),
            "https://github.com/org/sub.git"
        );
        assert_eq!(resolve_url(base, "../sibling.git"), "https://github.com/sibling.git");
        // Extra `..` segments never remove the host.
        assert_eq!(
            resolve_url(base, "../../up.git"),
            "https://github.com/up.git"
        );
    }

    #[test]
    fn resolve_url_keeps_absolute_urls() {
        assert_eq!(
            resolve_url("https://github.com/org/super.git", "https://other/x.git"),
            "https://other/x.git"
        );
        assert_eq!(resolve_url("base", "/abs/x.git"), "/abs/x.git");
    }

    #[test]
    fn resolve_url_handles_scp_like_remotes() {
        assert_eq!(
            resolve_url("git@github.com:org/super.git", "../x.git"),
            "git@github.com:x.git"
        );
        assert_eq!(
            resolve_url("git@github.com:org/super.git", "./y.git"),
            "git@github.com:org/y.git"
        );
    }

    #[test]
    fn summary_counts_each_state() {
        let subs = vec![
            sub("a", "a", "u"),
            sub("b", "b", "u"),
            sub("c", "c", "u"),
            sub("d", "d", "u"),
            sub("e", "e", "u"),
        ];
        let statuses = vec![
            status(SHA_FOO, "a", State::Current),
            status(SHA_FOO, "b", State::Current),
            status(SHA_FOO, "c", State::Modified),
            status(SHA_FOO, "d", State::Conflict),
        ];
        let entries = reconcile(&subs, &statuses);
        assert_eq!(
            summary(&entries),
            "5 submodule(s): 2 current, 1 modified, 1 conflict, 1 missing"
        );
        assert_eq!(summary(&[]), "0 submodule(s)");
    }

    #[test]
    fn malformed_input_never_panics() {
        let corpus = [
            "",
            "[",
            "[submodule",
            "[submodule \"unterminated",
            "[submodule \"\"]",
            "[]",
            "[submodule x",
            "path =",
            "= value",
            "url = \"unterminated",
            "url = \"a\\",
            "\u{1F600} = \u{1F600}",
            " \t ",
            "\0\0\0",
            "-\u{1F600}",
            "+",
            "U",
            "  ",
        ];
        for sample in corpus {
            let _ = parse_gitmodules(sample);
            let _ = parse_status(sample);
            let _ = serialize_gitmodules(&parse_gitmodules(sample));
            let _ = validate_path(sample);
            let _ = resolve_url(sample, sample);
            let _ = summary(&reconcile(&parse_gitmodules(sample), &parse_status(sample)));
        }
    }
}
