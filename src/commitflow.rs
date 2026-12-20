//! Commit workflow: review changes, select the intended content, commit.
//!
//! The review list is plain data parsed from `git status --porcelain=v1`.
//! Every entry starts unselected so the user picks exactly what goes into the
//! local commit, then the module builds the staging and commit commands.

/// One path reported by `git status --porcelain=v1`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub path: String,
    /// The index side already holds content for this path.
    pub staged: bool,
    /// Checked in the review list; only selected paths are committed.
    pub selected: bool,
}

/// Parse porcelain v1 status lines into selectable changes.
///
/// The result is sorted by path so the review list keeps a stable order while
/// entries are toggled.
pub fn parse(status: &str) -> Vec<Change> {
    let mut changes: Vec<Change> = status.lines().filter_map(parse_line).collect();
    changes.sort_by(|a, b| a.path.cmp(&b.path));
    changes
}

fn parse_line(line: &str) -> Option<Change> {
    let mut chars = line.chars();
    let x = chars.next()?;
    // Y describes the worktree; the review list only needs the index side.
    let _y = chars.next()?;
    // The format is exactly XY, one space, then the path.
    if chars.next()? != ' ' {
        return None;
    }
    let raw_path = chars.as_str();
    if raw_path.is_empty() {
        return None;
    }

    // Rename and copy lines carry both names; only the destination can be
    // committed, so the source name is dropped.
    let path = if x == 'R' || x == 'C' {
        rename_destination(raw_path)
    } else {
        raw_path
    };

    Some(Change {
        path: unquote(path),
        // X describes the index. `?` means untracked, which is never staged.
        staged: x != ' ' && x != '?',
        selected: false,
    })
}

/// Toggle selection of one path, leaving every other entry untouched.
pub fn select(changes: &[Change], path: &str) -> Vec<Change> {
    changes
        .iter()
        .map(|change| {
            if change.path == path {
                Change {
                    selected: !change.selected,
                    ..change.clone()
                }
            } else {
                change.clone()
            }
        })
        .collect()
}

/// Set selection on every entry, for "select all" and "select none".
pub fn select_all(changes: &[Change], selected: bool) -> Vec<Change> {
    changes
        .iter()
        .map(|change| Change {
            selected,
            ..change.clone()
        })
        .collect()
}

/// Paths currently selected, sorted and free of duplicates.
pub fn selected_paths(changes: &[Change]) -> Vec<String> {
    let mut paths: Vec<String> = changes
        .iter()
        .filter(|change| change.selected)
        .map(|change| change.path.clone())
        .collect();
    paths.sort();
    paths.dedup();
    paths
}

/// Build `git add -- "a" "b"` for the selected paths.
///
/// An empty selection yields an empty command so the caller can skip running
/// git instead of invoking it with no pathspec (which would stage nothing).
pub fn stage_command(paths: &[String]) -> String {
    if paths.is_empty() {
        return String::new();
    }

    let mut command = String::from("git add --");
    for path in paths {
        command.push_str(" \"");
        // Quotes inside a path would end the shell argument early.
        for ch in path.chars() {
            if ch == '"' {
                command.push('\\');
            }
            command.push(ch);
        }
        command.push('"');
    }
    command
}

/// Build `git commit -m "<message>"`, refusing an empty message.
pub fn commit_command(message: &str) -> Result<String, String> {
    if message.trim().is_empty() {
        return Err("commit message is empty".to_string());
    }

    let mut escaped = String::with_capacity(message.len());
    for ch in message.chars() {
        // Backslash and quote are the only characters that can break out of
        // the double-quoted argument.
        if ch == '\\' || ch == '"' {
            escaped.push('\\');
        }
        escaped.push(ch);
    }

    Ok(format!("git commit -m \"{escaped}\""))
}

/// Build `git commit --only -m "<message>" -- "a" "b"`.
///
/// `--only` commits the working-tree content of exactly these paths and leaves
/// anything else already staged in the index, so the review selection - not
/// the whole index - decides what the commit contains.
pub fn commit_paths_command(message: &str, paths: &[String]) -> Result<String, String> {
    if paths.is_empty() {
        return Err("no files selected".to_string());
    }
    let mut command = commit_command(message)?.replacen("git commit", "git commit --only", 1);
    // `--` ends the options so a path starting with `-` is still a path.
    command.push_str(" --");
    for path in paths {
        command.push_str(" \"");
        for ch in path.chars() {
            // A quote inside a path would end the shell argument early.
            if ch == '"' {
                command.push('\\');
            }
            command.push(ch);
        }
        command.push('"');
    }
    Ok(command)
}

/// Arguments for the planned commit, for callers that run Git directly.
///
/// Same rules as [`commit_paths_command`], but without shell quoting so a
/// process can be spawned with one argument per element.
pub fn commit_args(message: &str, paths: &[String]) -> Result<Vec<String>, String> {
    if message.trim().is_empty() {
        return Err("commit message is empty".to_string());
    }
    if paths.is_empty() {
        return Err("no files selected".to_string());
    }
    let mut args = vec![
        "commit".to_string(),
        "--only".to_string(),
        "-m".to_string(),
        message.to_string(),
        "--".to_string(),
    ];
    args.extend(paths.iter().cloned());
    Ok(args)
}

/// The commit command for the current review selection, ready to run.
///
/// Errors keep the dialog open: nothing selected, or a message that
/// [`commit_command`] rejects.
pub fn plan(changes: &[Change], message: &str) -> Result<String, String> {
    commit_paths_command(message, &selected_paths(changes))
}

/// Staged paths that are NOT selected.
///
/// A plain `git commit` would include them; [`plan`] uses `--only` to keep
/// them out, and the dialog can show this list as a warning.
pub fn staged_elsewhere(changes: &[Change]) -> Vec<String> {
    let mut paths: Vec<String> = changes
        .iter()
        .filter(|change| change.staged && !change.selected)
        .map(|change| change.path.clone())
        .collect();
    paths.sort();
    paths.dedup();
    paths
}

/// One-line review summary such as `3 change(s), 2 selected, 1 staged elsewhere`.
pub fn summary(changes: &[Change]) -> String {
    format!(
        "{} change(s), {} selected, {} staged elsewhere",
        changes.len(),
        selected_paths(changes).len(),
        staged_elsewhere(changes).len()
    )
}

/// A usable summary: a non-blank first line of at most 72 characters.
pub fn message_ok(message: &str) -> bool {
    let first = message.lines().next().unwrap_or("");
    !first.trim().is_empty() && first.chars().count() <= 72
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
fn unquote(path: &str) -> String {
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
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            // Keep unknown escapes visible rather than dropping information.
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(path: &str, staged: bool) -> Change {
        Change {
            path: path.to_string(),
            staged,
            selected: false,
        }
    }

    #[test]
    fn parse_staged_unstaged_and_untracked() {
        let changes = parse("M  staged.rs\n M unstaged.rs\n?? new.rs\n");

        assert_eq!(
            changes,
            vec![
                change("new.rs", false),
                change("staged.rs", true),
                change("unstaged.rs", false),
            ]
        );
    }

    #[test]
    fn rename_keeps_new_path() {
        let changes = parse("R  old/a.rs -> new/b.rs\n");

        assert_eq!(changes, vec![change("new/b.rs", true)]);
    }

    #[test]
    fn parse_sorts_by_path() {
        let changes = parse("M  zebra.rs\n M alpha.rs\n?? middle.rs\n");
        let paths: Vec<&str> = changes.iter().map(|c| c.path.as_str()).collect();

        assert_eq!(paths, ["alpha.rs", "middle.rs", "zebra.rs"]);
    }

    #[test]
    fn select_toggles_one_path() {
        let changes = vec![change("a.rs", false), change("b.rs", true)];

        let once = select(&changes, "a.rs");
        assert!(once[0].selected);
        assert!(!once[1].selected);

        let twice = select(&once, "a.rs");
        assert!(!twice[0].selected);
    }

    #[test]
    fn select_all_sets_every_entry() {
        let changes = vec![change("a.rs", false), change("b.rs", true)];

        assert!(select_all(&changes, true).iter().all(|c| c.selected));
        assert!(select_all(&changes, false).iter().all(|c| !c.selected));
    }

    #[test]
    fn selected_paths_are_sorted() {
        let changes = vec![
            Change {
                path: "z.rs".to_string(),
                staged: false,
                selected: true,
            },
            Change {
                path: "a.rs".to_string(),
                staged: true,
                selected: true,
            },
            change("m.rs", false),
        ];

        assert_eq!(
            selected_paths(&changes),
            vec!["a.rs".to_string(), "z.rs".to_string()]
        );
    }

    #[test]
    fn stage_command_quotes_paths() {
        let paths = vec!["src/a.rs".to_string(), "my file.txt".to_string()];

        assert_eq!(
            stage_command(&paths),
            "git add -- \"src/a.rs\" \"my file.txt\""
        );
    }

    #[test]
    fn stage_command_empty_selection() {
        assert_eq!(stage_command(&[]), "");
    }

    #[test]
    fn commit_rejects_empty_message() {
        assert!(commit_command("").is_err());
        assert!(commit_command("   \n").is_err());
    }

    #[test]
    fn commit_command_quotes_message() {
        assert_eq!(
            commit_command("fix bug").unwrap(),
            "git commit -m \"fix bug\""
        );
        assert_eq!(
            commit_command("say \"hi\"").unwrap(),
            "git commit -m \"say \\\"hi\\\"\""
        );
    }

    #[test]
    fn message_ok_rules() {
        assert!(message_ok("Short summary"));
        assert!(message_ok(&"x".repeat(72)));
        assert!(!message_ok(&"x".repeat(73)));
        assert!(!message_ok(""));
        assert!(!message_ok("\nbody only"));
    }

    #[test]
    fn plan_commits_only_the_selected_paths() {
        let changes = vec![
            Change {
                path: "staged.rs".to_string(),
                staged: true,
                selected: false,
            },
            Change {
                path: "picked.rs".to_string(),
                staged: false,
                selected: true,
            },
        ];

        assert_eq!(
            plan(&changes, "fix bug").unwrap(),
            "git commit --only -m \"fix bug\" -- \"picked.rs\""
        );
        // The unselected staged path stays in the index instead of leaking in.
        assert_eq!(staged_elsewhere(&changes), vec!["staged.rs".to_string()]);
        assert_eq!(
            summary(&changes),
            "2 change(s), 1 selected, 1 staged elsewhere"
        );
    }

    #[test]
    fn plan_rejects_an_empty_selection_or_message() {
        let changes = vec![change("a.rs", false)];
        assert_eq!(plan(&changes, "msg").unwrap_err(), "no files selected");
        let picked = select(&changes, "a.rs");
        assert!(plan(&picked, "   ").is_err());
        assert_eq!(
            commit_paths_command("msg", &[]).unwrap_err(),
            "no files selected"
        );
    }

    #[test]
    fn commit_paths_quotes_every_path() {
        let paths = vec!["src/a.rs".to_string(), "say \"hi\".txt".to_string()];
        assert_eq!(
            commit_paths_command("msg", &paths).unwrap(),
            "git commit --only -m \"msg\" -- \"src/a.rs\" \"say \\\"hi\\\".txt\""
        );
        assert_eq!(
            commit_args("msg", &paths).unwrap(),
            vec![
                "commit",
                "--only",
                "-m",
                "msg",
                "--",
                "src/a.rs",
                "say \"hi\".txt",
            ]
        );
        assert_eq!(
            commit_args("msg", &[]).unwrap_err(),
            "no files selected"
        );
        assert_eq!(
            commit_args("", &paths).unwrap_err(),
            "commit message is empty"
        );
    }
}
