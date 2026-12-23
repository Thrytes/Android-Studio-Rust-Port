//! External merge tool support for conflict resolution.
//!
//! A merge tool is configured with one line, e.g.
//!
//! ```text
//! mergetool.kdiff3.cmd = kdiff3 "$BASE" "$LOCAL" "$REMOTE" -o "$MERGED"
//! ```
//!
//! [`parse_config`] reads the command and its arguments, [`build_command`]
//! fills in the four paths, and [`consume`] accepts the tool's output only when
//! no conflict markers are left. [`summary`] is the one-line status for the UI.

/// Markers git leaves around a conflict hunk.
const MARKERS: [&str; 3] = ["<<<<<<<", "=======", ">>>>>>>"];

/// Command line for one external merge tool.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolConfig {
    /// Executable name or path, e.g. `kdiff3`.
    pub command: String,
    /// Arguments as written in the config, quotes included.
    pub args: Vec<String>,
}

/// Read the first `mergetool.<name>.cmd` line; `meld` when there is none.
pub fn parse_config(text: &str) -> ToolConfig {
    for line in text.lines() {
        let line = line.trim();
        // Comments and unrelated settings are not merge tool commands.
        if line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if !key.starts_with("mergetool.") || !key.ends_with(".cmd") {
            continue;
        }

        let mut words = tokenize(value.trim());
        if words.is_empty() {
            continue;
        }
        let command = words.remove(0);
        return ToolConfig {
            command,
            args: words,
        };
    }

    ToolConfig {
        command: "meld".to_string(),
        args: Vec::new(),
    }
}

/// Split a command line on whitespace outside quotes, keeping the quotes.
///
/// Keeping the quotes matters: an argument such as `"$BASE"` stays quoted
/// after substitution, so paths with spaces survive the round trip to the
/// shell.
fn tokenize(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut started = false;

    for ch in text.chars() {
        match quote {
            Some(open) => {
                // Inside quotes everything is literal, spaces included.
                current.push(ch);
                if ch == open {
                    quote = None;
                }
            }
            None if ch == '"' || ch == '\'' => {
                quote = Some(ch);
                current.push(ch);
                started = true;
            }
            None if ch.is_whitespace() => {
                if started {
                    tokens.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            None => {
                current.push(ch);
                started = true;
            }
        }
    }

    // An unterminated quote still yields its token; the tool will complain.
    if started {
        tokens.push(current);
    }
    tokens
}

/// Full command line with `$BASE`, `$LOCAL`, `$REMOTE` and `$MERGED` filled in.
pub fn build_command(
    tool: &ToolConfig,
    base: &str,
    local: &str,
    remote: &str,
    merged: &str,
) -> String {
    let mut parts = Vec::with_capacity(tool.args.len() + 1);
    parts.push(tool.command.clone());
    for arg in &tool.args {
        parts.push(substitute(arg, base, local, remote, merged));
    }
    parts.join(" ")
}

/// Arguments for a shell-free spawn: `build_command` without the quotes.
///
/// A direct `Command` gets each argument literally, so the quotes that keep a
/// shell from splitting `"$MERGED"` must be removed here.
pub fn command_args(
    tool: &ToolConfig,
    base: &str,
    local: &str,
    remote: &str,
    merged: &str,
) -> Vec<String> {
    tool.args
        .iter()
        .map(|arg| unquote(&substitute(arg, base, local, remote, merged)))
        .collect()
}

/// Strip one pair of matching surrounding quotes.
fn unquote(arg: &str) -> String {
    let arg = arg.trim();
    let mut chars = arg.chars();
    if let (Some(first), Some(last)) = (chars.next(), arg.chars().last()) {
        if (first == '"' || first == '\'') && first == last && arg.len() >= 2 {
            return arg[1..arg.len() - 1].to_string();
        }
    }
    arg.to_string()
}

/// Replace tool variables in one argument.
///
/// Substitution is single pass rather than four chained `replace` calls, so a
/// path that itself contains `$LOCAL` is not rewritten a second time.
fn substitute(arg: &str, base: &str, local: &str, remote: &str, merged: &str) -> String {
    let variables = [
        ("$BASE", base),
        ("$LOCAL", local),
        ("$REMOTE", remote),
        ("$MERGED", merged),
    ];

    let mut out = String::with_capacity(arg.len());
    let mut rest = arg;
    while let Some(index) = rest.find('$') {
        out.push_str(&rest[..index]);
        let tail = &rest[index..];
        match variables.iter().find(|(name, _)| tail.starts_with(name)) {
            Some((name, value)) => {
                out.push_str(value);
                rest = &tail[name.len()..];
            }
            None => {
                // Unknown variable: keep the dollar sign and keep scanning.
                out.push('$');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// True when the text still contains a conflict marker.
pub fn has_markers(text: &str) -> bool {
    MARKERS.iter().any(|marker| text.contains(marker))
}

/// Accept the merge tool's output, or reject it with the marker count.
pub fn consume(resolved: &str) -> Result<String, String> {
    let count = MARKERS
        .iter()
        .map(|marker| resolved.matches(marker).count())
        .sum::<usize>();
    if count == 0 {
        Ok(resolved.to_string())
    } else {
        Err(format!("{count} conflict markers remain"))
    }
}

/// One-line status for the UI, e.g. `kdiff3: resolved`.
pub fn summary(tool: &ToolConfig, consumed: bool) -> String {
    let state = if consumed {
        "resolved"
    } else {
        "markers remain"
    };
    format!("{}: {state}", tool.command)
}

/// One conflict being resolved with the external tool.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resolution {
    pub tool: ToolConfig,
    /// Paths handed to the tool.
    pub base: String,
    pub local: String,
    pub remote: String,
    pub merged: String,
}

impl Resolution {
    pub fn new(
        tool: ToolConfig,
        base: &str,
        local: &str,
        remote: &str,
        merged: &str,
    ) -> Resolution {
        Resolution {
            tool,
            base: base.to_string(),
            local: local.to_string(),
            remote: remote.to_string(),
            merged: merged.to_string(),
        }
    }

    /// Shell command line (quotes kept), for display.
    pub fn command(&self) -> String {
        build_command(
            &self.tool,
            &self.base,
            &self.local,
            &self.remote,
            &self.merged,
        )
    }

    /// Argument vector for a direct spawn (quotes removed).
    pub fn args(&self) -> Vec<String> {
        command_args(
            &self.tool,
            &self.base,
            &self.local,
            &self.remote,
            &self.merged,
        )
    }

    /// Read the tool's output file and accept it only when no markers remain.
    pub fn read(&self) -> Result<String, String> {
        let text = std::fs::read_to_string(&self.merged)
            .map_err(|e| format!("could not read {}: {e}", self.merged))?;
        consume(&text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(command: &str, args: &[&str]) -> ToolConfig {
        ToolConfig {
            command: command.to_string(),
            args: args.iter().map(|arg| arg.to_string()).collect(),
        }
    }

    #[test]
    fn parse_command_and_args() {
        let tool = parse_config(
            "mergetool.kdiff3.cmd = kdiff3 \"$BASE\" \"$LOCAL\" \"$REMOTE\" -o \"$MERGED\"",
        );
        assert_eq!(
            tool,
            config(
                "kdiff3",
                &[
                    "\"$BASE\"",
                    "\"$LOCAL\"",
                    "\"$REMOTE\"",
                    "-o",
                    "\"$MERGED\""
                ]
            )
        );
    }

    #[test]
    fn parse_default_command() {
        assert_eq!(parse_config(""), config("meld", &[]));
        assert_eq!(parse_config("merge.tool = kdiff3\n"), config("meld", &[]));
    }

    #[test]
    fn parse_skips_comments_and_other_keys() {
        let text = "# mergetool.old.cmd = old\nmerge.tool = kdiff3\nmergetool.meld.cmd = meld \"$LOCAL\" \"$MERGED\"\n";
        assert_eq!(
            parse_config(text),
            config("meld", &["\"$LOCAL\"", "\"$MERGED\""])
        );
    }

    #[test]
    fn build_command_substitution() {
        let tool = parse_config(
            "mergetool.kdiff3.cmd = kdiff3 \"$BASE\" \"$LOCAL\" \"$REMOTE\" -o \"$MERGED\"",
        );
        assert_eq!(
            build_command(
                &tool,
                "/tmp/base",
                "/tmp/local",
                "/tmp/remote",
                "/tmp/merged"
            ),
            "kdiff3 \"/tmp/base\" \"/tmp/local\" \"/tmp/remote\" -o \"/tmp/merged\""
        );
    }

    #[test]
    fn build_command_quoted_arg() {
        let tool = config("meld", &["--label", "\"mine is $LOCAL\"", "\"$MERGED\""]);
        assert_eq!(
            build_command(&tool, "b", "/tmp/local", "r", "/tmp/merged"),
            "meld --label \"mine is /tmp/local\" \"/tmp/merged\""
        );
    }

    #[test]
    fn has_markers_true() {
        assert!(has_markers("<<<<<<< HEAD\n"));
        assert!(has_markers("=======\n"));
        assert!(has_markers(">>>>>>> feature\n"));
        assert!(has_markers(
            "a\n<<<<<<< HEAD\nb\n=======\nc\n>>>>>>> feature\n"
        ));
    }

    #[test]
    fn has_markers_false() {
        assert!(!has_markers(""));
        assert!(!has_markers("resolved text\nwith two lines\n"));
    }

    #[test]
    fn consume_ok() {
        assert_eq!(consume("resolved\n"), Ok("resolved\n".to_string()));
        assert_eq!(consume(""), Ok(String::new()));
    }

    #[test]
    fn consume_err() {
        let err = consume("<<<<<<< HEAD\nmine\n=======\ntheirs\n>>>>>>> feature\n").unwrap_err();
        assert_eq!(err, "3 conflict markers remain");
    }

    #[test]
    fn summary_both() {
        let tool = config("kdiff3", &[]);
        assert_eq!(summary(&tool, true), "kdiff3: resolved");
        assert_eq!(summary(&tool, false), "kdiff3: markers remain");
    }

    #[test]
    fn empty_text() {
        let tool = parse_config("");
        assert_eq!(tool, config("meld", &[]));
        assert!(!has_markers(""));
        assert_eq!(consume(""), Ok(String::new()));
        assert_eq!(build_command(&tool, "", "", "", ""), "meld");
        assert_eq!(summary(&tool, true), "meld: resolved");
    }

    #[test]
    fn args_strip_quotes_for_a_direct_spawn() {
        let tool = parse_config(
            "mergetool.kdiff3.cmd = kdiff3 \"$BASE\" \"$LOCAL\" \"$REMOTE\" -o \"$MERGED\"",
        );
        assert_eq!(
            command_args(
                &tool,
                "/tmp/base",
                "/tmp/local",
                "/tmp/remote",
                "/tmp/merged"
            ),
            vec![
                "/tmp/base",
                "/tmp/local",
                "/tmp/remote",
                "-o",
                "/tmp/merged"
            ]
        );
    }

    #[test]
    fn args_keep_a_quoted_phrase_together() {
        let tool = config("meld", &["--label", "\"mine is $LOCAL\"", "\"$MERGED\""]);
        assert_eq!(
            command_args(&tool, "b", "/tmp/local", "r", "/tmp/merged"),
            vec!["--label", "mine is /tmp/local", "/tmp/merged"]
        );
    }

    #[test]
    fn args_keep_unknown_variables() {
        let tool = config("tool", &["$UNKNOWN", "'$BASE'"]);
        assert_eq!(
            command_args(&tool, "/tmp/base", "l", "r", "m"),
            vec!["$UNKNOWN", "/tmp/base"]
        );
    }

    #[test]
    fn resolution_exposes_command_and_args() {
        let tool = config("meld", &["\"$LOCAL\"", "\"$MERGED\""]);
        let resolution = Resolution::new(tool, "b", "/tmp/local", "r", "/tmp/merged");
        assert_eq!(resolution.command(), "meld \"/tmp/local\" \"/tmp/merged\"");
        assert_eq!(resolution.args(), vec!["/tmp/local", "/tmp/merged"]);
    }

    fn scratch(tag: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("rstudio-mergetool-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn resolution_read_accepts_a_clean_file() {
        let dir = scratch("read");
        let merged = dir.join("merged.txt");
        std::fs::write(&merged, "resolved\n").unwrap();
        let resolution = Resolution::new(
            config("meld", &[]),
            "b",
            "l",
            "r",
            &merged.display().to_string(),
        );
        assert_eq!(resolution.read(), Ok("resolved\n".to_string()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolution_read_rejects_markers() {
        let dir = scratch("markers");
        let merged = dir.join("merged.txt");
        std::fs::write(
            &merged,
            "<<<<<<< HEAD\nmine\n=======\ntheirs\n>>>>>>> feature\n",
        )
        .unwrap();
        let resolution = Resolution::new(
            config("meld", &[]),
            "b",
            "l",
            "r",
            &merged.display().to_string(),
        );
        assert!(resolution.read().unwrap_err().contains("conflict markers"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolution_read_missing_file_is_err() {
        let resolution = Resolution::new(
            config("meld", &[]),
            "b",
            "l",
            "r",
            "does-not-exist-mergetool.txt",
        );
        assert!(resolution.read().is_err());
    }
}
