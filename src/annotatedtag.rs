//! Annotated tag creation.
//!
//! Creating an annotated tag is a two-part operation: git stores a tag object
//! that carries a message and points at a commit, and the user wants to be sure
//! that pointer is the commit they intended. This module validates the tag
//! name, builds the `git tag -a` command, parses `git show` output back into a
//! [`Tag`] and checks the parsed target against the expected commit. Everything
//! is plain string work, so each step can be tested without a repository.

/// An annotated tag object as git reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tag {
    /// Tag name (`v1.0`).
    pub name: String,
    /// Commit hash the tag object points at.
    pub target: String,
    /// First non-empty line of the tag message; `None` for a lightweight tag.
    pub message: Option<String>,
}

/// Build `git tag -a <name> -m "<message>" <target>`.
///
/// The message is double quoted, so quote and backslash are escaped; every
/// other character is passed through unchanged.
pub fn command(name: &str, target: &str, message: &str) -> String {
    let mut escaped = String::with_capacity(message.len());
    for ch in message.chars() {
        // Why: these are the only characters that can break out of the
        // double-quoted argument.
        if ch == '\\' || ch == '"' {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    format!("git tag -a {} -m \"{}\" {}", name, escaped, target)
}

/// Check a proposed tag name against the ref rules the dialog can show inline.
///
/// Returns the first violated rule as a message.
pub fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("tag name must not be empty".to_string());
    }
    if name.starts_with('-') {
        return Err("tag name must not start with '-'".to_string());
    }
    if name.chars().any(char::is_whitespace) {
        return Err("tag name must not contain spaces".to_string());
    }
    // Why: these characters are special to git's revision syntax or to the
    // shell glob it uses for refspecs, so git refuses them in ref names.
    for forbidden in ['~', '^', ':', '?', '*', '[', '\\'] {
        if name.contains(forbidden) {
            return Err(format!("tag name must not contain '{}'", forbidden));
        }
    }
    Ok(())
}

/// Parse `git show <tag>` (or `git cat-file -p`) output into a [`Tag`].
///
/// Header lines supply the name and target; the first non-empty line after the
/// header block becomes the message. Missing fields default to empty.
pub fn parse_show(text: &str) -> Tag {
    let mut tag = Tag {
        name: String::new(),
        target: String::new(),
        message: None,
    };
    let mut seen_header = false;
    let mut in_body = false;

    for line in text.lines() {
        let line = line.trim_end();
        if line.is_empty() {
            // Why: the first blank line after the header block separates the
            // tag message from `tag`/`object`/`Tagger` metadata.
            if seen_header {
                in_body = true;
            }
            continue;
        }
        if !in_body {
            if let Some(rest) = line.strip_prefix("tag ") {
                tag.name = rest.trim().to_string();
                seen_header = true;
                continue;
            }
            if let Some(rest) = line.strip_prefix("object ") {
                tag.target = rest.trim().to_string();
                seen_header = true;
                continue;
            }
            if line.starts_with("Tagger:") || line.starts_with("tagger ") {
                seen_header = true;
                continue;
            }
            if line.starts_with("Date:") || line.starts_with("type ") {
                seen_header = true;
                continue;
            }
            // Other header metadata (for example a PGP signature block) is not
            // needed here, so it is skipped until the blank separator.
            continue;
        }
        if tag.message.is_none() {
            tag.message = Some(line.trim().to_string());
        }
    }

    tag
}

/// True when the tag object points at `commit`.
///
/// `commit` may be a short hash, so a prefix match is enough.
pub fn points_to(tag: &Tag, commit: &str) -> bool {
    // Why: `starts_with("")` is always true, and an empty commit is not a
    // meaningful target.
    !commit.is_empty() && tag.target.starts_with(commit)
}

/// One-line summary for the tag list: `v1.0 -> abc1234 (annotated)`.
pub fn summary(tag: &Tag) -> String {
    let kind = if tag.message.is_some() {
        "annotated"
    } else {
        "lightweight"
    };
    format!("{} -> {} ({})", tag.name, tag.target, kind)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag(name: &str, target: &str, message: Option<&str>) -> Tag {
        Tag {
            name: name.to_string(),
            target: target.to_string(),
            message: message.map(str::to_string),
        }
    }

    #[test]
    fn command_uses_annotated_tag_form() {
        assert_eq!(
            command("v1.0", "abc1234", "Release 1.0"),
            "git tag -a v1.0 -m \"Release 1.0\" abc1234"
        );
    }

    #[test]
    fn command_escapes_quotes_and_backslashes() {
        assert_eq!(
            command("v1.0", "abc1234", "say \"hi\""),
            "git tag -a v1.0 -m \"say \\\"hi\\\"\" abc1234"
        );
        assert_eq!(
            command("v1.0", "abc1234", "path\\to"),
            "git tag -a v1.0 -m \"path\\\\to\" abc1234"
        );
    }

    #[test]
    fn validate_accepts_git_tag_names() {
        for name in ["v1.0", "release/1.0", "fix_123", "android-14"] {
            assert!(validate_name(name).is_ok(), "{name:?} should be valid");
        }
    }

    #[test]
    fn validate_rejects_bad_names() {
        let bad = [
            "",
            "-dash",
            "has space",
            "a\tb",
            "a~b",
            "a^b",
            "a:b",
            "a?b",
            "a*b",
            "a[b",
            "a\\b",
        ];
        for name in bad {
            assert!(
                validate_name(name).is_err(),
                "{name:?} should be rejected"
            );
        }
    }

    #[test]
    fn parse_full_show_output() {
        let text = "tag v1.0\n\
                    object abc1234deadbeef\n\
                    Tagger: Alice <alice@example.com>\n\
                    Date:   Mon Jan 1 12:00:00 2024 +0000\n\
                    \n\
                    Release 1.0\n\
                    \n\
                    Notes for the release.\n\
                    \n\
                    commit 9fceb02d0ae598e95dc970b74767f19372d61af8\n\
                    Author: Alice <alice@example.com>\n";

        let tag = parse_show(text);
        assert_eq!(tag.name, "v1.0");
        assert_eq!(tag.target, "abc1234deadbeef");
        // Only the first non-empty message line is kept.
        assert_eq!(tag.message.as_deref(), Some("Release 1.0"));
    }

    #[test]
    fn parse_minimal_tag_object() {
        assert_eq!(
            parse_show("tag v1.0\nobject abc1234\n"),
            tag("v1.0", "abc1234", None)
        );
    }

    #[test]
    fn parse_lowercase_tagger_and_crlf() {
        let text = "object abc1234\r\ntag v1.0\r\ntagger Bob <bob@example.com>\r\n\r\nFix crash\r\n";
        assert_eq!(parse_show(text), tag("v1.0", "abc1234", Some("Fix crash")));
    }

    #[test]
    fn points_to_matches_short_hash() {
        let tag = tag("v1.0", "abc1234deadbeef", Some("Release"));
        assert!(points_to(&tag, "abc1234"));
        assert!(points_to(&tag, "abc1234deadbeef"));
        assert!(!points_to(&tag, "def5678"));
        assert!(!points_to(&tag, "abc1234deadbeef00"));
        assert!(!points_to(&tag, ""));
    }

    #[test]
    fn summary_marks_annotated_and_lightweight() {
        assert_eq!(
            summary(&tag("v1.0", "abc1234", Some("Release"))),
            "v1.0 -> abc1234 (annotated)"
        );
        assert_eq!(
            summary(&tag("v1.0", "abc1234", None)),
            "v1.0 -> abc1234 (lightweight)"
        );
    }

    #[test]
    fn empty_text_gives_defaults() {
        let empty = tag("", "", None);
        assert_eq!(parse_show(""), empty);
        assert_eq!(parse_show("\n  \n\t\n"), empty);
    }
}
