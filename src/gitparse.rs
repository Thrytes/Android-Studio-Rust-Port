//! Parsing for the VCS tool window.
//!
//! `git status --porcelain=v1` packs two status letters, a space and a path
//! into one line. Rename lines add `old -> new`, and unusual paths are
//! C-quoted. This module turns that text into the small model the window
//! renders; malformed lines are skipped instead of causing a panic.

/// Status shown next to a changed file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GitStatus {
    Added,
    Modified,
    Deleted,
    Renamed,
    Untracked,
    Conflict,
}

/// One changed path from `git status --porcelain=v1`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitFile {
    pub path: String,
    pub status: GitStatus,
}

/// Parse every porcelain line, skipping malformed or too-short lines.
pub fn parse_status(porcelain: &str) -> Vec<GitFile> {
    porcelain.lines().filter_map(parse_line).collect()
}

/// Single-letter badge for the status column.
pub fn status_label(status: GitStatus) -> &'static str {
    match status {
        GitStatus::Added => "A",
        GitStatus::Modified => "M",
        GitStatus::Deleted => "D",
        GitStatus::Renamed => "R",
        GitStatus::Untracked => "?",
        GitStatus::Conflict => "C",
    }
}

fn parse_line(line: &str) -> Option<GitFile> {
    let mut chars = line.chars();
    let x = chars.next()?;
    let y = chars.next()?;
    // The format is exactly XY, one space, then the path.
    if chars.next()? != ' ' {
        return None;
    }
    let raw_path = chars.as_str();
    // A three-character line has no path, and blank lines are not entries.
    if raw_path.is_empty() {
        return None;
    }

    let status = classify(x, y);
    // Rename lines carry both names; the tool window shows the destination.
    let path = if x == 'R' || y == 'R' {
        rename_destination(raw_path)
    } else {
        raw_path
    };

    Some(GitFile {
        path: unquote_path(path),
        status,
    })
}

fn classify(x: char, y: char) -> GitStatus {
    // Unmerged states win: the file is not simply added, deleted or modified.
    if x == 'U' || y == 'U' || (x == 'A' && y == 'A') || (x == 'D' && y == 'D') {
        return GitStatus::Conflict;
    }
    if x == '?' && y == '?' {
        return GitStatus::Untracked;
    }

    // Porcelain's X column describes the index; Y describes the worktree.
    // The order below matches the precedence the VCS window displays.
    if x == 'A' {
        GitStatus::Added
    } else if x == 'D' || y == 'D' {
        GitStatus::Deleted
    } else if x == 'R' || y == 'R' {
        GitStatus::Renamed
    } else {
        GitStatus::Modified
    }
}

/// Return the destination after the rename arrow, ignoring arrows in quotes.
fn rename_destination(path: &str) -> &str {
    let mut quoted = false;
    let mut escaped = false;

    for (index, ch) in path.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            ' ' if !quoted => {
                // `get` keeps malformed, non-boundary input from panicking.
                if let Some(rest) = path
                    .get(index..)
                    .and_then(|tail| tail.strip_prefix(" -> "))
                {
                    return rest;
                }
            }
            _ => {}
        }
    }

    path
}

/// Remove Git's surrounding quotes and the escapes porcelain emits.
fn unquote_path(path: &str) -> String {
    let Some(inner) = path
        .strip_prefix('"')
        .and_then(|text| text.strip_suffix('"'))
    else {
        return path.to_string();
    };

    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('\\') => out.push('\\'),
            Some('"') => out.push('"'),
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            // Keep unknown escapes visible rather than dropping information.
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str, status: GitStatus) -> GitFile {
        GitFile {
            path: path.to_string(),
            status,
        }
    }

    #[test]
    fn mixed_statuses() {
        let files = parse_status(
            " M src/main.rs\nA  src/added.rs\nD  src/old.rs\n?? notes.txt\nUU conflict.rs\nR  old.rs -> new.rs\n",
        );

        assert_eq!(
            files,
            vec![
                entry("src/main.rs", GitStatus::Modified),
                entry("src/added.rs", GitStatus::Added),
                entry("src/old.rs", GitStatus::Deleted),
                entry("notes.txt", GitStatus::Untracked),
                entry("conflict.rs", GitStatus::Conflict),
                entry("new.rs", GitStatus::Renamed),
            ]
        );
    }

    #[test]
    fn staged_vs_unstaged_modification() {
        let files = parse_status("M  staged.rs\n M unstaged.rs\nMM both.rs\n");

        assert_eq!(
            files,
            vec![
                entry("staged.rs", GitStatus::Modified),
                entry("unstaged.rs", GitStatus::Modified),
                entry("both.rs", GitStatus::Modified),
            ]
        );
    }

    #[test]
    fn rename_with_arrow() {
        let files = parse_status("R  src/old.rs -> src/new.rs\n");

        assert_eq!(files, vec![entry("src/new.rs", GitStatus::Renamed)]);
    }

    #[test]
    fn quoted_rename_arrow_is_not_the_separator() {
        let files = parse_status("R  \"old -> name.rs\" -> \"new -> name.rs\"\n");

        assert_eq!(files, vec![entry("new -> name.rs", GitStatus::Renamed)]);
    }

    #[test]
    fn untracked() {
        let files = parse_status("?? notes.txt\n");

        assert_eq!(files, vec![entry("notes.txt", GitStatus::Untracked)]);
    }

    #[test]
    fn conflict() {
        let files = parse_status("UU merge.rs\nAA both.rs\nDD gone.rs\nAU one.rs\n");

        assert_eq!(files.len(), 4);
        assert!(files.iter().all(|file| file.status == GitStatus::Conflict));
    }

    #[test]
    fn quoted_path_with_spaces() {
        let files = parse_status("?? \"dir/my file.txt\"\n");

        assert_eq!(
            files,
            vec![entry("dir/my file.txt", GitStatus::Untracked)]
        );
    }

    #[test]
    fn quoted_path_unescapes() {
        let files = parse_status(" M \"a\\tb\\n\\\"c\\\\d.txt\"\n");

        assert_eq!(files, vec![entry("a\tb\n\"c\\d.txt", GitStatus::Modified)]);
    }

    #[test]
    fn empty_input() {
        assert!(parse_status("").is_empty());
    }

    #[test]
    fn short_lines_are_skipped() {
        assert!(parse_status("M \n??\n\n").is_empty());
    }

    #[test]
    fn status_labels() {
        assert_eq!(status_label(GitStatus::Added), "A");
        assert_eq!(status_label(GitStatus::Modified), "M");
        assert_eq!(status_label(GitStatus::Deleted), "D");
        assert_eq!(status_label(GitStatus::Renamed), "R");
        assert_eq!(status_label(GitStatus::Untracked), "?");
        assert_eq!(status_label(GitStatus::Conflict), "C");
    }
}
