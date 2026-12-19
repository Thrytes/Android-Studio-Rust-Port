//! Git tags: listing, validation, natural ordering and command planning.
//!
//! The Git log window decorates commits with tag labels and its context menu
//! creates, deletes and pushes tags. This module is the pure model behind
//! those actions: it parses the plain text Git prints, validates names the way
//! `git check-ref-format` does, orders versions naturally and builds the argv
//! for the commands. There is no I/O and no UI: commands are returned as
//! argument vectors, so a tag message never has to be quoted into a shell
//! string by the caller.
//!
//! # Input formats
//!
//! **Plain list** ([`parse_list`]) - `git tag`:
//!
//! ```text
//! v1.0.0
//! v1.1.0-rc1
//! ```
//!
//! **Ref listing** ([`parse_ref_listing`]) - one tag per line with the fields
//! produced by [`REF_LISTING_FORMAT`]:
//!
//! ```text
//! git for-each-ref refs/tags --format="<REF_LISTING_FORMAT>"
//! ```
//!
//! Each line is nine `|`-separated fields:
//!
//! ```text
//! name|objecttype|objectname|*objecttype|*objectname|taggername|taggeremail|taggerdate|subject
//! ```
//!
//! The `*` fields are the peeled target of an annotated tag and stay empty for
//! lightweight tags. The subject is the last field, so a `|` inside it does not
//! split the record.
//!
//! **Refs** ([`parse_show_ref`]) - `git show-ref --tags` (optionally with
//! `-d`, which adds peeled `^{}` lines):
//!
//! ```text
//! 4d3c... refs/tags/v1.0.0
//! 9f2c... refs/tags/v1.0.0^{}
//! ```
//!
//! **Remote tags** ([`parse_ls_remote`]) - `git ls-remote --tags origin`:
//!
//! ```text
//! 9f2c... refs/tags/v1.0.0
//! 4d3c... refs/tags/v1.0.0^{}
//! ```
//!
//! The `^{}` line carries the peeled commit of an annotated tag.
//!
//! **Tag object** ([`parse_tag_object`]) - `git cat-file tag v1.0.0`:
//!
//! ```text
//! object 4d3c...
//! type commit
//! tag v1.0.0
//! tagger Jane Doe <jane@example.com> 1714550400 +0200
//!
//! Release 1.0.0
//! ```
//!
//! Parsers are line oriented, tolerate CRLF and skip malformed lines instead
//! of panicking.

use std::cmp::Ordering;
use std::fmt;

/// The `--format` string [`parse_ref_listing`] understands.
///
/// ```text
/// %(refname:short)|%(objecttype)|%(objectname)|%(*objecttype)|%(*objectname)|\
/// %(taggername)|%(taggeremail)|%(taggerdate:iso-strict)|%(contents:subject)
/// ```
pub const REF_LISTING_FORMAT: &str = "%(refname:short)|%(objecttype)|%(objectname)|\
%(*objecttype)|%(*objectname)|%(taggername)|%(taggeremail)|%(taggerdate:iso-strict)|\
%(contents:subject)";

/// Minimum length accepted for an abbreviated object name.
const MIN_OBJECT_NAME: usize = 4;

// ---------------------------------------------------------------- object kind

/// Kind of object a ref or tag points at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectKind {
    Commit,
    Tag,
    Tree,
    Blob,
    /// Empty or unrecognized type, for example a broken ref.
    Unknown,
}

impl ObjectKind {
    /// Parse Git's lowercase object type, returning `None` when unknown.
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim() {
            "commit" => Some(Self::Commit),
            "tag" => Some(Self::Tag),
            "tree" => Some(Self::Tree),
            "blob" => Some(Self::Blob),
            _ => None,
        }
    }

    /// Like [`ObjectKind::parse`] but falls back to [`ObjectKind::Unknown`].
    pub fn parse_or_unknown(text: &str) -> Self {
        Self::parse(text).unwrap_or(Self::Unknown)
    }

    /// The name Git prints for this kind.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Commit => "commit",
            Self::Tag => "tag",
            Self::Tree => "tree",
            Self::Blob => "blob",
            Self::Unknown => "unknown",
        }
    }
}

// ---------------------------------------------------------------- identity

/// A Git identity: display name plus e-mail address.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Identity {
    /// Display name, possibly empty.
    pub name: String,
    /// E-mail address without angle brackets, possibly empty.
    pub email: String,
}

impl Identity {
    /// True when both parts are empty.
    pub fn is_empty(&self) -> bool {
        self.name.is_empty() && self.email.is_empty()
    }

    /// `Name <email>`, or just the non-empty part.
    pub fn label(&self) -> String {
        match (self.name.is_empty(), self.email.is_empty()) {
            (false, false) => format!("{} <{}>", self.name, self.email),
            (false, true) => self.name.clone(),
            (true, false) => format!("<{}>", self.email),
            (true, true) => String::new(),
        }
    }
}

/// Parse `Name <email>` (a trailing timestamp is ignored) or a bare name.
///
/// Returns `None` for empty input.
pub fn parse_identity(text: &str) -> Option<Identity> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    if let Some(open) = text.find('<') {
        if let Some(close) = text[open + 1..].find('>') {
            return Some(Identity {
                name: text[..open].trim().to_string(),
                email: text[open + 1..open + 1 + close].trim().to_string(),
            });
        }
    }
    Some(Identity {
        name: text.to_string(),
        email: String::new(),
    })
}

// ---------------------------------------------------------------- tag model

/// One tag from a ref listing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tag {
    /// Short name without `refs/tags/`.
    pub name: String,
    /// Object the ref points at: the tag object for annotated tags, the
    /// commit (or other object) for lightweight tags.
    pub object: String,
    /// Kind of [`Tag::object`].
    pub object_kind: ObjectKind,
    /// Peeled target of an annotated tag.
    pub target: Option<String>,
    /// Kind of [`Tag::target`].
    pub target_kind: Option<ObjectKind>,
    /// Tagger identity, annotated tags only.
    pub tagger: Option<Identity>,
    /// Tagger date as printed (ISO-8601 recommended).
    pub date: Option<String>,
    /// First line of the tag message.
    pub subject: Option<String>,
}

impl Tag {
    /// An annotated tag is a tag object, not a direct commit pointer.
    pub fn is_annotated(&self) -> bool {
        self.object_kind == ObjectKind::Tag
    }

    /// The opposite of [`Tag::is_annotated`].
    pub fn is_lightweight(&self) -> bool {
        !self.is_annotated()
    }

    /// The commit this tag ultimately names, when it is known.
    ///
    /// Annotated tags use the peeled target; lightweight tags use the object
    /// itself when it is a commit. A tag of a tree or blob has no commit.
    pub fn target_commit(&self) -> Option<&str> {
        match &self.target {
            Some(target) => Some(target.as_str()),
            None if self.object_kind == ObjectKind::Commit => Some(self.object.as_str()),
            None => None,
        }
    }

    /// Key used when comparing local and remote tags: the peeled commit when
    /// known, otherwise the object name.
    pub fn compare_key(&self) -> &str {
        self.target_commit().unwrap_or(&self.object)
    }
}

/// One `<object> refs/tags/<name>` line from `show-ref` or `ls-remote`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagRef {
    /// Short name without `refs/tags/`.
    pub name: String,
    /// Object the remote/local ref points at.
    pub object: String,
    /// Peeled target from a `^{}` line, when present.
    pub peeled: Option<String>,
}

impl TagRef {
    /// The peeled target when known, otherwise the object name.
    pub fn target(&self) -> &str {
        self.peeled.as_deref().unwrap_or(&self.object)
    }
}

/// A parsed annotated tag object (`git cat-file tag`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnnotatedTag {
    /// Object header: the tagged object.
    pub object: String,
    /// `type` header: kind of the tagged object.
    pub object_kind: ObjectKind,
    /// `tag` header: the tag name.
    pub name: String,
    /// `tagger` header, when present.
    pub tagger: Option<Identity>,
    /// Message body, verbatim except for trailing line terminators.
    pub message: String,
}

impl AnnotatedTag {
    /// First line of the message.
    pub fn subject(&self) -> &str {
        self.message.lines().next().unwrap_or("")
    }
}

/// Counts of lightweight and annotated tags.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    /// Total number of tags.
    pub total: usize,
    /// Tags backed by a tag object.
    pub annotated: usize,
    /// Direct refs.
    pub lightweight: usize,
}

// ---------------------------------------------------------------- parsing

/// True for a hex object name of at least [`MIN_OBJECT_NAME`] characters.
fn is_object_name(text: &str) -> bool {
    text.len() >= MIN_OBJECT_NAME && text.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Parse the plain `git tag` list.
///
/// One name per line; blank lines and lines containing whitespace are skipped
/// as malformed. CRLF is accepted.
pub fn parse_list(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.chars().any(char::is_whitespace))
        .map(str::to_string)
        .collect()
}

/// Parse a [`REF_LISTING_FORMAT`] listing into tags.
///
/// Lines with fewer than nine fields, an empty name or a non-hex object name
/// are skipped. Optional fields that are malformed are treated as absent.
pub fn parse_ref_listing(text: &str) -> Vec<Tag> {
    text.lines().filter_map(parse_ref_line).collect()
}

fn parse_ref_line(line: &str) -> Option<Tag> {
    let fields: Vec<&str> = line.splitn(9, '|').collect();
    if fields.len() != 9 {
        return None;
    }
    let name = fields[0].trim();
    if name.is_empty() {
        return None;
    }
    let object = fields[2].trim();
    if !is_object_name(object) {
        return None;
    }
    let object_kind = ObjectKind::parse_or_unknown(fields[1]);

    let peeled = fields[4].trim();
    let (target, target_kind) = if is_object_name(peeled) {
        (
            Some(peeled.to_string()),
            Some(ObjectKind::parse_or_unknown(fields[3])),
        )
    } else {
        (None, None)
    };

    let tagger = identity_from_fields(fields[5], fields[6]);
    let date = non_empty(fields[7]);
    let subject = non_empty(fields[8]);

    Some(Tag {
        name: name.to_string(),
        object: object.to_string(),
        object_kind,
        target,
        target_kind,
        tagger,
        date,
        subject,
    })
}

fn non_empty(field: &str) -> Option<String> {
    let field = field.trim();
    if field.is_empty() {
        None
    } else {
        Some(field.to_string())
    }
}

fn identity_from_fields(name: &str, email: &str) -> Option<Identity> {
    let name = name.trim();
    let email = email.trim().trim_start_matches('<').trim_end_matches('>');
    if name.is_empty() && email.is_empty() {
        None
    } else {
        Some(Identity {
            name: name.to_string(),
            email: email.to_string(),
        })
    }
}

/// Parse `<object> refs/tags/<name>` lines from `git show-ref --tags`.
///
/// Peeled `^{}` lines (from `show-ref -d`) are folded into the matching entry.
/// Other ref namespaces, malformed hashes and lines without exactly two
/// columns are skipped.
pub fn parse_show_ref(text: &str) -> Vec<TagRef> {
    parse_tag_refs(text)
}

/// Parse `<object> refs/tags/<name>` lines from `git ls-remote --tags`.
///
/// Peeled `^{}` lines are folded into the matching entry. Other ref namespaces
/// are skipped.
pub fn parse_ls_remote(text: &str) -> Vec<TagRef> {
    parse_tag_refs(text)
}

fn parse_tag_refs(text: &str) -> Vec<TagRef> {
    let mut refs: Vec<TagRef> = Vec::new();
    for line in text.lines() {
        let mut columns = line.split_whitespace();
        let (object, refname) = match (columns.next(), columns.next()) {
            (Some(object), Some(refname)) if columns.next().is_none() => (object, refname),
            _ => continue,
        };
        if !is_object_name(object) {
            continue;
        }
        let short = match refname.strip_prefix("refs/tags/") {
            Some(short) => short,
            None => continue,
        };
        let (name, peeled) = match short.strip_suffix("^{}") {
            Some(name) => (name, true),
            None => (short, false),
        };
        if name.is_empty() {
            continue;
        }
        if peeled {
            match refs.iter_mut().find(|entry| entry.name == name) {
                Some(entry) => entry.peeled = Some(object.to_string()),
                None => refs.push(TagRef {
                    name: name.to_string(),
                    object: String::new(),
                    peeled: Some(object.to_string()),
                }),
            }
        } else {
            match refs.iter_mut().find(|entry| entry.name == name) {
                Some(entry) => entry.object = object.to_string(),
                None => refs.push(TagRef {
                    name: name.to_string(),
                    object: object.to_string(),
                    peeled: None,
                }),
            }
        }
    }
    refs.retain(|entry| is_object_name(&entry.object));
    refs
}

/// Parse an annotated tag object (`git cat-file tag <name>`).
///
/// Headers run until the first blank line; `object` and `tag` are required.
/// Continuation lines of multi-line headers (a GPG signature, for example)
/// start with a space and are ignored. Returns `None` when the input is not a
/// tag object.
pub fn parse_tag_object(text: &str) -> Option<AnnotatedTag> {
    let mut object: Option<String> = None;
    let mut object_kind = ObjectKind::Unknown;
    let mut name: Option<String> = None;
    let mut tagger: Option<Identity> = None;
    let mut in_message = false;
    let mut message_lines: Vec<&str> = Vec::new();

    for line in text.lines() {
        if in_message {
            message_lines.push(line);
            continue;
        }
        if line.is_empty() {
            in_message = true;
            continue;
        }
        if line.starts_with(' ') {
            // Continuation of a multi-line header such as `gpgsig`.
            continue;
        }
        if let Some(value) = line.strip_prefix("object ") {
            object = Some(value.trim().to_string());
        } else if let Some(value) = line.strip_prefix("type ") {
            object_kind = ObjectKind::parse_or_unknown(value);
        } else if let Some(value) = line.strip_prefix("tag ") {
            name = Some(value.trim().to_string());
        } else if let Some(value) = line.strip_prefix("tagger ") {
            tagger = parse_identity(value);
        }
    }

    let object = object.filter(|value| is_object_name(value))?;
    let name = name.filter(|value| !value.is_empty())?;
    Some(AnnotatedTag {
        object,
        object_kind,
        name,
        tagger,
        message: message_lines.join("\n").trim_end_matches('\n').to_string(),
    })
}

// ---------------------------------------------------------------- ordering

/// Compare tag names the way a version-aware tag list should.
///
/// A single leading `v`/`V` followed by a digit is ignored. Digit runs compare
/// numerically (`1.9 < 1.10`), other runs compare ASCII case-insensitively,
/// and a digit run sorts before a letter run at the same position. When one
/// name is a prefix of the other, a `-` suffix on the longer name marks a
/// pre-release, so `2.0.0-rc1 < 2.0.0`; any other continuation is newer, so
/// `1.2 < 1.2.1`.
pub fn compare_names(a: &str, b: &str) -> Ordering {
    let a = strip_version_prefix(a);
    let b = strip_version_prefix(b);
    let (ab, bb) = (a.as_bytes(), b.as_bytes());
    let (mut ai, mut bi) = (0, 0);

    while ai < ab.len() && bi < bb.len() {
        let a_digit = ab[ai].is_ascii_digit();
        let b_digit = bb[bi].is_ascii_digit();
        if a_digit && b_digit {
            let a_start = ai;
            while ai < ab.len() && ab[ai].is_ascii_digit() {
                ai += 1;
            }
            let b_start = bi;
            while bi < bb.len() && bb[bi].is_ascii_digit() {
                bi += 1;
            }
            let a_num = trim_leading_zeros(&ab[a_start..ai]);
            let b_num = trim_leading_zeros(&bb[b_start..bi]);
            let ordering = a_num.len().cmp(&b_num.len()).then_with(|| a_num.cmp(b_num));
            if ordering != Ordering::Equal {
                return ordering;
            }
        } else if a_digit != b_digit {
            return if a_digit {
                Ordering::Less
            } else {
                Ordering::Greater
            };
        } else {
            let ac = ab[ai].to_ascii_lowercase();
            let bc = bb[bi].to_ascii_lowercase();
            if ac != bc {
                return ac.cmp(&bc);
            }
            ai += 1;
            bi += 1;
        }
    }

    match (ai < ab.len(), bi < bb.len()) {
        (false, false) => Ordering::Equal,
        (false, true) => {
            if bb[bi] == b'-' {
                Ordering::Greater
            } else {
                Ordering::Less
            }
        }
        (true, false) => {
            if ab[ai] == b'-' {
                Ordering::Less
            } else {
                Ordering::Greater
            }
        }
        // Unreachable: the loop only ends when one side is exhausted.
        (true, true) => Ordering::Equal,
    }
}

fn strip_version_prefix(text: &str) -> &str {
    let bytes = text.as_bytes();
    if bytes.len() >= 2 && (bytes[0] == b'v' || bytes[0] == b'V') && bytes[1].is_ascii_digit() {
        &text[1..]
    } else {
        text
    }
}

fn trim_leading_zeros(digits: &[u8]) -> &[u8] {
    let mut start = 0;
    while start + 1 < digits.len() && digits[start] == b'0' {
        start += 1;
    }
    &digits[start..]
}

/// Sort tags by [`compare_names`] on their names.
pub fn sort_tags(tags: &mut [Tag]) {
    tags.sort_by(|a, b| compare_names(&a.name, &b.name));
}

/// The tag with the highest name under [`compare_names`].
pub fn latest(tags: &[Tag]) -> Option<&Tag> {
    tags.iter().max_by(|a, b| compare_names(&a.name, &b.name))
}

/// Tags whose name starts with `prefix`, in input order.
pub fn with_prefix<'a>(tags: &'a [Tag], prefix: &str) -> Vec<&'a Tag> {
    tags.iter()
        .filter(|tag| tag.name.starts_with(prefix))
        .collect()
}

/// Count annotated and lightweight tags.
pub fn summarize(tags: &[Tag]) -> Summary {
    let annotated = tags.iter().filter(|tag| tag.is_annotated()).count();
    Summary {
        total: tags.len(),
        annotated,
        lightweight: tags.len() - annotated,
    }
}

// ---------------------------------------------------------------- validation

/// Why a tag name, remote or target was rejected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TagError {
    /// The name is empty.
    EmptyName,
    /// A name, remote or target begins with `-` and would parse as an option.
    LeadingDash,
    /// A character `git check-ref-format` forbids.
    ForbiddenChar(char),
    /// An ASCII control character.
    ControlChar(char),
    /// The sequence `..`.
    DoubleDot,
    /// The sequence `@{`.
    AtBrace,
    /// The single character `@`.
    LoneAt,
    /// Two consecutive slashes, or a leading/trailing slash.
    EmptyComponent,
    /// A path component starting with `.`.
    ComponentStartsDot,
    /// A path component ending with `.lock`.
    ComponentLock,
    /// The name ends with `.`.
    TrailingDot,
    /// The name ends with `/`.
    TrailingSlash,
    /// A remote name was empty.
    EmptyRemote,
    /// A target revision was empty.
    EmptyTarget,
}

impl TagError {
    /// One-line human-readable explanation.
    pub fn message(self) -> &'static str {
        match self {
            Self::EmptyName => "tag name is empty",
            Self::LeadingDash => "value must not begin with '-'",
            Self::ForbiddenChar(_) => "tag name contains a forbidden character",
            Self::ControlChar(_) => "tag name contains a control character",
            Self::DoubleDot => "tag name must not contain '..'",
            Self::AtBrace => "tag name must not contain '@{'",
            Self::LoneAt => "tag name must not be '@' alone",
            Self::EmptyComponent => "tag name has an empty path component",
            Self::ComponentStartsDot => "tag name component must not start with '.'",
            Self::ComponentLock => "tag name component must not end with '.lock'",
            Self::TrailingDot => "tag name must not end with '.'",
            Self::TrailingSlash => "tag name must not end with '/'",
            Self::EmptyRemote => "remote name is empty",
            Self::EmptyTarget => "target revision is empty",
        }
    }
}

impl fmt::Display for TagError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ForbiddenChar(ch) => write!(f, "tag name contains forbidden character {ch:?}"),
            Self::ControlChar(ch) => write!(f, "tag name contains control character {ch:?}"),
            other => f.write_str(other.message()),
        }
    }
}

impl std::error::Error for TagError {}

/// Validate a short tag name against `git check-ref-format refs/tags/<name>`.
///
/// `git tag` itself also refuses names that begin with `-`, so that is
/// rejected here as well. The first problem found is returned.
pub fn validate_name(name: &str) -> Result<(), TagError> {
    if name.is_empty() {
        return Err(TagError::EmptyName);
    }
    if name.starts_with('-') {
        return Err(TagError::LeadingDash);
    }
    if name == "@" {
        return Err(TagError::LoneAt);
    }
    if name.ends_with('/') {
        return Err(TagError::TrailingSlash);
    }
    if name.ends_with('.') {
        return Err(TagError::TrailingDot);
    }
    if name.contains("..") {
        return Err(TagError::DoubleDot);
    }
    if name.contains("@{") {
        return Err(TagError::AtBrace);
    }
    for ch in name.chars() {
        if ch.is_control() {
            return Err(TagError::ControlChar(ch));
        }
        if " ~^:?*[\\".contains(ch) {
            return Err(TagError::ForbiddenChar(ch));
        }
    }
    for component in name.split('/') {
        if component.is_empty() {
            return Err(TagError::EmptyComponent);
        }
        if component.starts_with('.') {
            return Err(TagError::ComponentStartsDot);
        }
        if component.ends_with(".lock") {
            return Err(TagError::ComponentLock);
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- commands

fn validate_word(word: &str, empty: TagError) -> Result<String, TagError> {
    let word = word.trim();
    if word.is_empty() {
        return Err(empty);
    }
    if word.starts_with('-') {
        return Err(TagError::LeadingDash);
    }
    Ok(word.to_string())
}

/// Arguments for creating a tag.
///
/// With a message this is an annotated tag (`git tag -a <name> -m <msg>
/// [<target>]`), otherwise a lightweight one (`git tag <name> [<target>]`).
/// An empty target defaults to `HEAD` in Git and is simply omitted.
pub fn create_args(
    name: &str,
    target: Option<&str>,
    message: Option<&str>,
) -> Result<Vec<String>, TagError> {
    validate_name(name)?;
    let target = match target {
        Some(target) => Some(validate_word(target, TagError::EmptyTarget)?),
        None => None,
    };
    let mut args = vec!["tag".to_string()];
    match message {
        Some(message) => {
            args.push("-a".to_string());
            args.push(name.to_string());
            args.push("-m".to_string());
            args.push(message.to_string());
        }
        None => args.push(name.to_string()),
    }
    if let Some(target) = target {
        args.push(target);
    }
    Ok(args)
}

/// Arguments for deleting a local tag: `git tag -d <name>`.
pub fn delete_args(name: &str) -> Result<Vec<String>, TagError> {
    validate_name(name)?;
    Ok(vec!["tag".to_string(), "-d".to_string(), name.to_string()])
}

/// Arguments for pushing one tag: `git push <remote> refs/tags/<name>`.
pub fn push_args(remote: &str, name: &str) -> Result<Vec<String>, TagError> {
    validate_name(name)?;
    let remote = validate_word(remote, TagError::EmptyRemote)?;
    Ok(vec![
        "push".to_string(),
        remote,
        format!("refs/tags/{name}"),
    ])
}

/// Arguments for pushing every tag: `git push <remote> --tags`.
pub fn push_all_args(remote: &str) -> Result<Vec<String>, TagError> {
    let remote = validate_word(remote, TagError::EmptyRemote)?;
    Ok(vec!["push".to_string(), remote, "--tags".to_string()])
}

/// Tags that a push would send: unknown on the remote, or moved.
///
/// A tag is outgoing when the remote has no tag with its name, or when the
/// remote tag names a different object. The comparison uses the peeled commit
/// when both sides know it, so re-tagging the same commit is not outgoing
/// while a tag force-moved to another commit is.
pub fn outgoing<'a>(local: &'a [Tag], remote: &[TagRef]) -> Vec<&'a Tag> {
    local
        .iter()
        .filter(|tag| match remote.iter().find(|entry| entry.name == tag.name) {
            None => true,
            Some(entry) => entry.target() != tag.compare_key(),
        })
        .collect()
}

/// Render an argument vector for display, not for execution.
///
/// Simple arguments stay bare; anything else is single-quoted with embedded
/// quotes escaped, which reads like a POSIX shell command line.
pub fn render(args: &[String]) -> String {
    args.iter()
        .map(|arg| quote(arg))
        .collect::<Vec<_>>()
        .join(" ")
}

fn quote(arg: &str) -> String {
    let plain = !arg.is_empty()
        && arg
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || "-_./:=@+,".contains(ch));
    if plain {
        arg.to_string()
    } else {
        format!("'{}'", arg.replace('\'', "'\\''"))
    }
}

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;

    /// A 40-character SHA-1-looking object name.
    const A: &str = "4d3c2b1a0f9e8d7c6b5a4938271605f4e3d2c1b0";
    /// Another 40-character object name.
    const B: &str = "9f2c8a1b7d4e6f8091a2b3c4d5e6f708192a3b4c";

    fn tag(name: &str) -> Tag {
        Tag {
            name: name.to_string(),
            object: A.to_string(),
            object_kind: ObjectKind::Commit,
            target: None,
            target_kind: None,
            tagger: None,
            date: None,
            subject: None,
        }
    }

    // ------------------------------------------------------------ parsing

    #[test]
    fn parses_plain_tag_list() {
        let tags = parse_list("v1.0.0\r\nv1.1.0-rc1\n\n  release/2.0  \n");
        assert_eq!(tags, ["v1.0.0", "v1.1.0-rc1", "release/2.0"]);
    }

    #[test]
    fn plain_list_skips_lines_with_whitespace() {
        assert_eq!(parse_list("v1 v2\nv3.0\n"), ["v3.0"]);
    }

    #[test]
    fn parses_ref_listing_fields() {
        let text = format!(
            "v1.0.0|tag|{B}|commit|{A}|Jane Doe|<jane@example.com>|2024-05-01T10:00:00+02:00|Release 1.0.0\n\
             v1.0.1|commit|{A}||||||\n"
        );
        let tags = parse_ref_listing(&text);
        assert_eq!(tags.len(), 2);

        assert_eq!(tags[0].name, "v1.0.0");
        assert!(tags[0].is_annotated());
        assert!(!tags[0].is_lightweight());
        assert_eq!(tags[0].object, B);
        assert_eq!(tags[0].object_kind, ObjectKind::Tag);
        assert_eq!(tags[0].target.as_deref(), Some(A));
        assert_eq!(tags[0].target_kind, Some(ObjectKind::Commit));
        assert_eq!(tags[0].target_commit(), Some(A));
        let tagger = tags[0].tagger.as_ref().unwrap();
        assert_eq!(tagger.name, "Jane Doe");
        assert_eq!(tagger.email, "jane@example.com");
        assert_eq!(tags[0].date.as_deref(), Some("2024-05-01T10:00:00+02:00"));
        assert_eq!(tags[0].subject.as_deref(), Some("Release 1.0.0"));

        assert!(tags[1].is_lightweight());
        assert_eq!(tags[1].target, None);
        assert_eq!(tags[1].tagger, None);
        assert_eq!(tags[1].target_commit(), Some(A));
    }

    #[test]
    fn ref_listing_keeps_pipes_in_subject() {
        let text = format!("v2.0|commit|{A}||||||fix: handle a|b\n");
        let tags = parse_ref_listing(&text);
        assert_eq!(tags.len(), 1);
        assert_eq!(tags[0].subject.as_deref(), Some("fix: handle a|b"));
    }

    #[test]
    fn ref_listing_skips_malformed_lines() {
        let text = format!(
            "not enough|fields\n\
             |commit|{A}||||||\n\
             v1|commit|not-a-hash||||||\n\
             v2|commit|{A}||||||ok\n"
        );
        let tags = parse_ref_listing(&text);
        assert_eq!(tags.len(), 1);
        assert_eq!(tags[0].name, "v2");
    }

    #[test]
    fn ref_listing_ignores_bad_optional_fields() {
        let text = format!("v1|commit|{A}|commit|zzzz|Jane|<jane@e>|when|subj\n");
        let tags = parse_ref_listing(&text);
        assert_eq!(tags.len(), 1);
        assert_eq!(tags[0].target, None);
        assert_eq!(tags[0].target_kind, None);
        assert_eq!(tags[0].date.as_deref(), Some("when"));
    }

    #[test]
    fn parses_show_ref_with_peeled_lines() {
        let text = format!(
            "{B} refs/tags/v1.0.0\n\
             {A} refs/tags/v1.0.0^{{}}\n\
             {A} refs/heads/main\n\
             nothex refs/tags/bad\n"
        );
        let refs = parse_show_ref(&text);
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].name, "v1.0.0");
        assert_eq!(refs[0].object, B);
        assert_eq!(refs[0].peeled.as_deref(), Some(A));
        assert_eq!(refs[0].target(), A);
    }

    #[test]
    fn parses_ls_remote_tags() {
        let text = format!(
            "{A}\trefs/tags/v1.0.1\n\
             {B}\trefs/tags/v1.0.0\n\
             {A}\trefs/tags/v1.0.0^{{}}\n\
             {A}\trefs/heads/main\n"
        );
        let refs = parse_ls_remote(&text);
        assert_eq!(refs.len(), 2);
        assert_eq!(refs[0].name, "v1.0.1");
        assert_eq!(refs[0].peeled, None);
        assert_eq!(refs[0].target(), A);
        assert_eq!(refs[1].name, "v1.0.0");
        assert_eq!(refs[1].object, B);
        assert_eq!(refs[1].peeled.as_deref(), Some(A));
    }

    #[test]
    fn ls_remote_folds_peeled_line_arriving_first() {
        let text = format!("{A} refs/tags/v1^{{}}\n{B} refs/tags/v1\n");
        let refs = parse_ls_remote(&text);
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].object, B);
        assert_eq!(refs[0].peeled.as_deref(), Some(A));
    }

    #[test]
    fn parses_annotated_tag_object() {
        let text = format!(
            "object {A}\n\
             type commit\n\
             tag v1.0.0\n\
             tagger Jane Doe <jane@example.com> 1714550400 +0200\n\
             \n\
             Release 1.0.0\n\
             \n\
             Notes:\n\
             - first stable build\n"
        );
        let tag = parse_tag_object(&text).unwrap();
        assert_eq!(tag.object, A);
        assert_eq!(tag.object_kind, ObjectKind::Commit);
        assert_eq!(tag.name, "v1.0.0");
        assert_eq!(tag.tagger.as_ref().unwrap().name, "Jane Doe");
        assert_eq!(tag.tagger.as_ref().unwrap().email, "jane@example.com");
        assert_eq!(tag.subject(), "Release 1.0.0");
        assert_eq!(tag.message, "Release 1.0.0\n\nNotes:\n- first stable build");
    }

    #[test]
    fn tag_object_without_tagger_or_message() {
        let text = format!("object {A}\ntype commit\ntag v0\n");
        let tag = parse_tag_object(&text).unwrap();
        assert_eq!(tag.tagger, None);
        assert_eq!(tag.message, "");
        assert_eq!(tag.subject(), "");
    }

    #[test]
    fn tag_object_ignores_gpg_signature_continuation() {
        let text = format!(
            "object {A}\n\
             type commit\n\
             tag signed\n\
             tagger Jane Doe <jane@example.com> 1714550400 +0200\n\
             gpgsig -----BEGIN PGP SIGNATURE-----\n \n iQIzBAABCAAdFiEE\n -----END PGP SIGNATURE-----\n\
             \n\
             Signed release\n"
        );
        let tag = parse_tag_object(&text).unwrap();
        assert_eq!(tag.name, "signed");
        assert_eq!(tag.message, "Signed release");
    }

    #[test]
    fn tag_object_rejects_non_tag_input() {
        assert_eq!(parse_tag_object(""), None);
        assert_eq!(parse_tag_object("not a tag at all"), None);
        assert_eq!(parse_tag_object("tag v1\n\nmessage"), None);
        assert_eq!(parse_tag_object("object zzzz\ntag v1\n"), None);
    }

    #[test]
    fn parses_identities() {
        let id = parse_identity("Jane Doe <jane@example.com> 1714550400 +0200").unwrap();
        assert_eq!(id.name, "Jane Doe");
        assert_eq!(id.email, "jane@example.com");
        assert_eq!(id.label(), "Jane Doe <jane@example.com>");

        assert_eq!(parse_identity("").unwrap_or_default().name, "");
        let bare = parse_identity("just a name").unwrap();
        assert_eq!(bare.name, "just a name");
        assert_eq!(bare.email, "");
        assert!(!bare.is_empty());

        let email_only = parse_identity("<x@y.z>").unwrap();
        assert_eq!(email_only.name, "");
        assert_eq!(email_only.email, "x@y.z");
        assert_eq!(email_only.label(), "<x@y.z>");
    }

    // ------------------------------------------------------------ ordering

    #[test]
    fn compares_versions_naturally() {
        assert_eq!(compare_names("v1.9.0", "v1.10.0"), Ordering::Less);
        assert_eq!(compare_names("v1.10.0", "v1.9.0"), Ordering::Greater);
        assert_eq!(compare_names("v1.0.0", "v2.0.0"), Ordering::Less);
        assert_eq!(compare_names("release-9", "release-10"), Ordering::Less);
        assert_eq!(compare_names("v1.0.0", "v1.0.0"), Ordering::Equal);
        assert_eq!(compare_names("v1.0.0", "1.0.0"), Ordering::Equal);
    }

    #[test]
    fn prereleases_sort_before_release() {
        assert_eq!(compare_names("v2.0.0-rc1", "v2.0.0"), Ordering::Less);
        assert_eq!(compare_names("v2.0.0", "v2.0.0-rc1"), Ordering::Greater);
        assert_eq!(compare_names("v2.0.0-rc2", "v2.0.0-rc1"), Ordering::Greater);
        assert_eq!(compare_names("v1.0.0-beta", "v1.0.0-rc1"), Ordering::Less);
    }

    #[test]
    fn prefix_versions_sort_first() {
        assert_eq!(compare_names("v1.2", "v1.2.0"), Ordering::Less);
        assert_eq!(compare_names("v1.2.0", "v1.2"), Ordering::Greater);
    }

    #[test]
    fn sorts_and_picks_latest_tag() {
        let mut tags = vec![
            tag("v1.10.0"),
            tag("v1.9.0"),
            tag("v2.0.0-rc1"),
            tag("v2.0.0"),
        ];
        sort_tags(&mut tags);
        let names: Vec<&str> = tags.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names, ["v1.9.0", "v1.10.0", "v2.0.0-rc1", "v2.0.0"]);
        assert_eq!(latest(&tags).unwrap().name, "v2.0.0");
        assert_eq!(latest(&[]), None);
    }

    #[test]
    fn filters_by_prefix() {
        let tags = vec![tag("v1.0.0"), tag("release-1"), tag("v2.0.0")];
        let names: Vec<&str> = with_prefix(&tags, "v")
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        assert_eq!(names, ["v1.0.0", "v2.0.0"]);
        assert!(with_prefix(&tags, "nightly").is_empty());
    }

    #[test]
    fn summarizes_annotated_and_lightweight() {
        let mut annotated = tag("v1");
        annotated.object_kind = ObjectKind::Tag;
        annotated.target = Some(A.to_string());
        let tags = vec![annotated, tag("v2"), tag("v3")];
        assert_eq!(
            summarize(&tags),
            Summary {
                total: 3,
                annotated: 1,
                lightweight: 2,
            }
        );
        assert_eq!(summarize(&[]), Summary::default());
    }

    #[test]
    fn object_kinds_round_trip() {
        for (text, kind) in [
            ("commit", ObjectKind::Commit),
            ("tag", ObjectKind::Tag),
            ("tree", ObjectKind::Tree),
            ("blob", ObjectKind::Blob),
        ] {
            assert_eq!(ObjectKind::parse(text), Some(kind));
            assert_eq!(kind.as_str(), text);
        }
        assert_eq!(ObjectKind::parse("unknown"), None);
        assert_eq!(ObjectKind::parse(""), None);
        assert_eq!(ObjectKind::parse_or_unknown("weird"), ObjectKind::Unknown);
    }

    // ------------------------------------------------------------ validation

    #[test]
    fn accepts_valid_tag_names() {
        for name in [
            "v1.0.0",
            "release/1.2.3",
            "a-b_c.d",
            "v1.0.0-β",
            "1.2.3+meta",
            "nightly-2024.05.01",
        ] {
            assert_eq!(validate_name(name), Ok(()), "{name}");
        }
    }

    #[test]
    fn rejects_invalid_tag_names() {
        assert_eq!(validate_name(""), Err(TagError::EmptyName));
        assert_eq!(validate_name("-v1"), Err(TagError::LeadingDash));
        assert_eq!(validate_name("@"), Err(TagError::LoneAt));
        assert_eq!(validate_name("a b"), Err(TagError::ForbiddenChar(' ')));
        for ch in ['~', '^', ':', '?', '*', '[', '\\'] {
            let name = format!("a{ch}b");
            assert_eq!(
                validate_name(&name),
                Err(TagError::ForbiddenChar(ch)),
                "{name}"
            );
        }
        assert_eq!(validate_name("a..b"), Err(TagError::DoubleDot));
        assert_eq!(validate_name("a@{b"), Err(TagError::AtBrace));
        assert_eq!(validate_name("a//b"), Err(TagError::EmptyComponent));
        assert_eq!(validate_name("/a"), Err(TagError::EmptyComponent));
        assert_eq!(validate_name("a/"), Err(TagError::TrailingSlash));
        assert_eq!(validate_name(".hidden"), Err(TagError::ComponentStartsDot));
        assert_eq!(validate_name("a/.hidden"), Err(TagError::ComponentStartsDot));
        assert_eq!(validate_name("a.lock"), Err(TagError::ComponentLock));
        assert_eq!(validate_name("a/b.lock"), Err(TagError::ComponentLock));
        assert_eq!(validate_name("v1."), Err(TagError::TrailingDot));
        assert_eq!(validate_name("a\nb"), Err(TagError::ControlChar('\n')));
    }

    #[test]
    fn errors_have_messages() {
        assert_eq!(TagError::EmptyName.to_string(), "tag name is empty");
        assert!(TagError::ForbiddenChar('?').to_string().contains('?'));
        let _: &dyn std::error::Error = &TagError::DoubleDot;
    }

    // ------------------------------------------------------------ commands

    #[test]
    fn plans_lightweight_tag_creation() {
        assert_eq!(
            create_args("v1.0.0", None, None).unwrap(),
            ["tag", "v1.0.0"]
        );
        assert_eq!(
            create_args("v1.0.0", Some(A), None).unwrap(),
            ["tag", "v1.0.0", A]
        );
    }

    #[test]
    fn plans_annotated_tag_creation() {
        assert_eq!(
            create_args("v1.0.0", Some(A), Some("Release 1.0.0")).unwrap(),
            ["tag", "-a", "v1.0.0", "-m", "Release 1.0.0", A]
        );
    }

    #[test]
    fn plans_delete_and_push() {
        assert_eq!(delete_args("v1.0.0").unwrap(), ["tag", "-d", "v1.0.0"]);
        assert_eq!(
            push_args("origin", "v1.0.0").unwrap(),
            ["push", "origin", "refs/tags/v1.0.0"]
        );
        assert_eq!(
            push_all_args("origin").unwrap(),
            ["push", "origin", "--tags"]
        );
    }

    #[test]
    fn command_planning_rejects_bad_input() {
        assert_eq!(
            create_args("bad name", None, None),
            Err(TagError::ForbiddenChar(' '))
        );
        assert_eq!(create_args("v1", Some(""), None), Err(TagError::EmptyTarget));
        assert_eq!(
            create_args("v1", Some("-x"), None),
            Err(TagError::LeadingDash)
        );
        assert_eq!(delete_args(""), Err(TagError::EmptyName));
        assert_eq!(push_args("", "v1"), Err(TagError::EmptyRemote));
        assert_eq!(push_args("-o", "v1"), Err(TagError::LeadingDash));
        assert_eq!(push_all_args("  "), Err(TagError::EmptyRemote));
    }

    #[test]
    fn renders_display_command() {
        let args = create_args("v1.0.0", Some(A), Some("Release 1.0.0")).unwrap();
        assert_eq!(
            render(&args),
            format!("tag -a v1.0.0 -m 'Release 1.0.0' {A}")
        );
        assert_eq!(render(&[]), "");
        let quoted = vec!["echo".to_string(), "it's".to_string()];
        assert_eq!(render(&quoted), "echo 'it'\\''s'");
    }

    // ------------------------------------------------------------ outgoing

    #[test]
    fn finds_outgoing_tags() {
        let mut annotated = tag("v1.0");
        annotated.object = B.to_string();
        annotated.object_kind = ObjectKind::Tag;
        annotated.target = Some(A.to_string());

        let local = vec![annotated, tag("v2.0"), tag("v3.0")];
        let remote = vec![
            TagRef {
                name: "v1.0".to_string(),
                object: B.to_string(),
                peeled: Some(A.to_string()),
            },
            TagRef {
                name: "v2.0".to_string(),
                object: "1111111111111111111111111111111111111111".to_string(),
                peeled: None,
            },
        ];
        let names: Vec<&str> = outgoing(&local, &remote)
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        assert_eq!(names, ["v2.0", "v3.0"]);
    }

    #[test]
    fn re_tagged_same_commit_is_not_outgoing() {
        let mut annotated = tag("v1.0");
        annotated.object = B.to_string();
        annotated.object_kind = ObjectKind::Tag;
        annotated.target = Some(A.to_string());
        let remote = vec![TagRef {
            name: "v1.0".to_string(),
            object: A.to_string(),
            peeled: None,
        }];
        assert!(outgoing(&[annotated], &remote).is_empty());
    }

    // ------------------------------------------------------------ robustness

    #[test]
    fn malformed_inputs_never_panic() {
        let nasty = [
            "",
            "\n\n",
            "|",
            "||||||||",
            "not a ref",
            "zz|commit|zz||||||",
            "refs/tags/",
            "refs/tags/^{}",
            "object\n\ntype",
            "tagger <<<>>>",
            "v1.0.0|tag|abc",
            "\u{0}\u{7f}",
            "🎉|commit|🎉||||||",
            "0000 refs/tags/x\n0000 refs/tags/x^{}",
            "object 0000\ntag \n\nmessage",
        ];
        for input in nasty {
            let _ = parse_list(input);
            let _ = parse_ref_listing(input);
            let _ = parse_show_ref(input);
            let _ = parse_ls_remote(input);
            let _ = parse_tag_object(input);
            let _ = parse_identity(input);
            let _ = validate_name(input);
            let _ = compare_names(input, "v1.0");
        }
    }
}
