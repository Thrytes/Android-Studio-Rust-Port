//! Push a selected tag to a remote.
//!
//! The tags popup lists every tag in the repository with a mark for the ones
//! already published. Only the selected tag is pushed, so tags that were never
//! pushed stay local:
//!
//! ```text
//! v1.0 pushed
//! v1.1
//! ```
//!
//! Pushing uses an explicit refspec (`refs/tags/<tag>`) so a tag cannot be
//! confused with a branch of the same name. Deleting a published tag needs the
//! `--delete` form. Everything is plain string work, so each step is testable
//! without a repository.

/// One tag and whether it has been pushed to a remote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tag {
    /// Tag name, e.g. `v1.0`.
    pub name: String,
    /// True once the tag was published to a remote.
    pub pushed: bool,
}

/// Parse tag lines from the popup, sorted by name.
///
/// A line is a tag name optionally followed by `pushed`:
/// `v1.0 pushed` is published, `v1.1` is still local.
pub fn parse(text: &str) -> Vec<Tag> {
    let mut tags = Vec::new();
    for line in text.lines() {
        let mut words = line.split_whitespace();
        let Some(name) = words.next() else {
            // Blank line: nothing to list.
            continue;
        };
        // Why: only the exact marker counts; anything else leaves the tag
        // local, which is the safe default for a push.
        let pushed = words.next() == Some("pushed");
        tags.push(Tag {
            name: name.to_string(),
            pushed,
        });
    }
    tags.sort_by(|a, b| a.name.cmp(&b.name));
    tags
}

/// Build `git push <remote> refs/tags/<tag>`.
///
/// The full refspec keeps git from matching a branch with the same name.
pub fn command(tag: &str, remote: &str) -> String {
    format!("git push {} refs/tags/{}", remote, tag)
}

/// Return the tags with `name` marked as pushed.
///
/// The input is left untouched so the caller can keep the previous list; an
/// unknown name changes nothing.
pub fn push(tags: &[Tag], name: &str) -> Vec<Tag> {
    tags.iter()
        .map(|tag| {
            let mut tag = tag.clone();
            if tag.name == name {
                tag.pushed = true;
            }
            tag
        })
        .collect()
}

/// Names of the tags that were never pushed, sorted.
pub fn local_only(tags: &[Tag]) -> Vec<String> {
    let mut names: Vec<String> = tags
        .iter()
        .filter(|tag| !tag.pushed)
        .map(|tag| tag.name.clone())
        .collect();
    names.sort();
    names
}

/// Build `git push <remote> --delete <tag>`.
pub fn delete_command(tag: &str, remote: &str) -> String {
    format!("git push {} --delete {}", remote, tag)
}

/// One-line status for the popup footer, e.g. `3 tag(s), 1 pushed`.
pub fn summary(tags: &[Tag]) -> String {
    let pushed = tags.iter().filter(|tag| tag.pushed).count();
    format!("{} tag(s), {} pushed", tags.len(), pushed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_two_sorted() {
        let tags = parse("v1.1\nv1.0 pushed\n");
        assert_eq!(
            tags,
            vec![
                Tag {
                    name: "v1.0".to_string(),
                    pushed: true,
                },
                Tag {
                    name: "v1.1".to_string(),
                    pushed: false,
                },
            ]
        );
    }

    #[test]
    fn push_marks() {
        let tags = parse("v1.0\nv1.1\n");
        let tags = push(&tags, "v1.1");
        assert!(tags[1].pushed);
        assert!(!tags[0].pushed);
    }

    #[test]
    fn push_unknown_unchanged() {
        let tags = parse("v1.0 pushed\nv1.1\n");
        assert_eq!(push(&tags, "v2.0"), tags);
    }

    #[test]
    fn local_only_lists_unpushed() {
        let tags = parse("v1.2\nv1.0 pushed\nv1.1\n");
        assert_eq!(local_only(&tags), vec!["v1.1", "v1.2"]);
    }

    #[test]
    fn command_uses_refspec() {
        assert_eq!(command("v1.0", "origin"), "git push origin refs/tags/v1.0");
    }

    #[test]
    fn delete_command_uses_delete() {
        assert_eq!(
            delete_command("v1.0", "origin"),
            "git push origin --delete v1.0"
        );
    }

    #[test]
    fn summary_counts_pushed() {
        let tags = parse("v1.0 pushed\nv1.1\nv1.2 pushed\n");
        assert_eq!(summary(&tags), "3 tag(s), 2 pushed");
    }

    #[test]
    fn empty_input() {
        let tags = parse("");
        assert!(tags.is_empty());
        assert!(local_only(&tags).is_empty());
        assert_eq!(summary(&tags), "0 tag(s), 0 pushed");
    }
}
