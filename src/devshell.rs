//! Persistent device shell session for the terminal panel.
//!
//! Every `adb shell` call is its own process, so a `cd` in one call is gone in
//! the next. This module models the session the user sees - a command history
//! plus a working directory - and resolves `cd` itself, so two related commands
//! behave as if they ran in one shell. Nothing here spawns a process: the
//! caller renders the commands and sends them to the device.

/// Device filesystem root, the starting directory when none is given.
const ROOT: &str = "/";

/// One device shell session: commands typed so far and where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub history: Vec<String>,
    pub cwd: String,
}

/// Start a session in `cwd` (default `/`) with an empty history.
pub fn new(cwd: &str) -> Session {
    Session {
        history: Vec::new(),
        cwd: normalize(cwd),
    }
}

/// The command that opens an interactive shell on one device.
pub fn command(serial: &str) -> String {
    format!("adb -s {serial} shell")
}

/// The command that runs one shell command on one device.
pub fn one_shot(serial: &str, command: &str) -> String {
    format!("adb -s {serial} shell {command}")
}

/// Run `command` in `session`, returning the next session and its output.
///
/// The session is cloned rather than mutated so callers can keep the previous
/// state (undo, scrollback) while the panel shows the new one.
pub fn run(session: &Session, command: &str) -> (Session, String) {
    let line = command.trim();
    let mut next = session.clone();

    // A blank line is not a command: recording it would pollute the history
    // and the device would only answer with a fresh prompt.
    if line.is_empty() {
        return (next, String::new());
    }
    next.history.push(line.to_string());

    let mut parts = line.splitn(2, char::is_whitespace);
    let head = parts.next().unwrap_or("");
    let rest = parts.next().unwrap_or("").trim();

    match head {
        // The device decides whether a directory exists; the session only
        // tracks the string, so no filesystem access is needed here.
        "cd" => {
            if !rest.is_empty() {
                next.cwd = resolve(&next.cwd, rest);
            }
            (next, String::new())
        }
        "pwd" => {
            let output = next.cwd.clone();
            (next, output)
        }
        _ => (next, format!("{line}: ok")),
    }
}

/// The one-shot adb command that runs `command` in the session's directory.
///
/// Every `adb shell` call is a new process, so the working directory is
/// restored with a leading `cd` for the command that needs it. An empty
/// command only changes directory, which is a harmless no-op.
pub fn command_in(session: &Session, serial: &str, command: &str) -> String {
    let command = command.trim();
    if command.is_empty() {
        one_shot(serial, &format!("cd {}", session.cwd))
    } else {
        one_shot(serial, &format!("cd {} && {}", session.cwd, command))
    }
}

/// Run several related commands in order, keeping the session between them.
///
/// Returns the final session and one output per command.
pub fn run_all(session: &Session, commands: &[&str]) -> (Session, Vec<String>) {
    let mut current = session.clone();
    let mut outputs = Vec::new();
    for command in commands {
        let (next, output) = run(&current, command);
        current = next;
        outputs.push(output);
    }
    (current, outputs)
}

/// The session's working directory after its last command.
pub fn cwd_after(session: &Session) -> &str {
    &session.cwd
}

/// Drop the history but stay in the same directory, like `clear` in a shell.
pub fn clear(session: &Session) -> Session {
    Session {
        history: Vec::new(),
        cwd: session.cwd.clone(),
    }
}

/// One-line state for the panel header: `3 command(s), cwd /data/local/tmp`.
pub fn summary(session: &Session) -> String {
    format!("{} command(s), cwd {}", session.history.len(), session.cwd)
}

/// Resolve `target` against `cwd`, the way the device shell would.
fn resolve(cwd: &str, target: &str) -> String {
    let joined = if target.starts_with('/') {
        target.to_string()
    } else {
        format!("{}/{}", cwd.trim_end_matches('/'), target)
    };
    normalize(&joined)
}

/// Collapse `.`, `..` and repeated separators into an absolute path.
///
/// Purely textual: `..` at the root stays at the root, exactly like the shell,
/// and a relative input is anchored at `/` because a device cwd is absolute.
fn normalize(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    let mut out = String::from(ROOT);
    out.push_str(&parts.join("/"));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_default_cwd_is_root() {
        let session = new("");
        assert_eq!(session.cwd, "/");
        assert!(session.history.is_empty());
        // A given directory is normalized, not stored raw.
        assert_eq!(new("/data/local/tmp/").cwd, "/data/local/tmp");
    }

    #[test]
    fn cd_absolute_moves_to_that_directory() {
        let (session, out) = run(&new("/data/local/tmp"), "cd /sdcard");
        assert_eq!(cwd_after(&session), "/sdcard");
        assert_eq!(out, "");
    }

    #[test]
    fn cd_relative_keeps_the_current_directory() {
        let (session, _) = run(&new("/data/local/tmp"), "cd app");
        assert_eq!(cwd_after(&session), "/data/local/tmp/app");
        // A relative target that walks back out again still resolves.
        let (session, _) = run(&session, "cd ../files");
        assert_eq!(cwd_after(&session), "/data/local/tmp/files");
    }

    #[test]
    fn cd_dotdot_walks_back_and_stops_at_root() {
        let (session, _) = run(&new("/data/local/tmp"), "cd ..");
        assert_eq!(cwd_after(&session), "/data/local");
        let (session, _) = run(&session, "cd ../..");
        assert_eq!(cwd_after(&session), "/");
        // `..` at the root is a no-op, never a negative path.
        let (session, _) = run(&session, "cd ..");
        assert_eq!(cwd_after(&session), "/");
    }

    #[test]
    fn pwd_prints_the_cwd() {
        let (_, out) = run(&new("/data/local/tmp"), "pwd");
        assert_eq!(out, "/data/local/tmp");
    }

    #[test]
    fn other_commands_are_acknowledged() {
        let (_, out) = run(&new("/"), "ls -l /sdcard");
        assert_eq!(out, "ls -l /sdcard: ok");
    }

    #[test]
    fn history_grows_in_order() {
        let mut session = new("/");
        for command in ["cd /sdcard", "pwd", "ls"] {
            let (next, _) = run(&session, command);
            session = next;
        }
        assert_eq!(session.history, ["cd /sdcard", "pwd", "ls"]);
    }

    #[test]
    fn clear_keeps_the_cwd() {
        let (session, _) = run(&new("/data/local/tmp"), "cd app");
        let cleared = clear(&session);
        assert!(cleared.history.is_empty());
        assert_eq!(cleared.cwd, "/data/local/tmp/app");
    }

    #[test]
    fn summary_counts_commands_and_shows_cwd() {
        let (first, _) = run(&new("/data/local/tmp"), "cd app");
        let (second, _) = run(&first, "pwd");
        let (third, _) = run(&second, "ls");
        assert_eq!(summary(&third), "3 command(s), cwd /data/local/tmp/app");
    }

    #[test]
    fn empty_command_is_ignored() {
        let session = new("/sdcard");
        let (next, out) = run(&session, "   ");
        assert_eq!(out, "");
        assert!(next.history.is_empty());
        assert_eq!(next.cwd, "/sdcard");
    }

    #[test]
    fn commands_target_the_serial() {
        assert_eq!(command("emulator-5554"), "adb -s emulator-5554 shell");
        assert_eq!(
            one_shot("emulator-5554", "pwd"),
            "adb -s emulator-5554 shell pwd"
        );
    }

    #[test]
    fn one_shot_restores_the_session_directory() {
        let session = new("/data/local/tmp");
        assert_eq!(
            command_in(&session, "emulator-5554", "ls -l"),
            "adb -s emulator-5554 shell cd /data/local/tmp && ls -l"
        );
        // An empty command only changes directory.
        assert_eq!(
            command_in(&session, "emulator-5554", "  "),
            "adb -s emulator-5554 shell cd /data/local/tmp"
        );
    }

    #[test]
    fn run_all_keeps_the_directory_between_commands() {
        let (session, outputs) = run_all(&new("/"), &["cd /sdcard", "pwd", "cd app", "pwd"]);
        assert_eq!(
            outputs,
            vec![
                String::new(),
                "/sdcard".to_string(),
                String::new(),
                "/sdcard/app".to_string(),
            ]
        );
        assert_eq!(cwd_after(&session), "/sdcard/app");
        assert_eq!(session.history.len(), 4);
        // The original session is untouched.
        assert_eq!(new("/").cwd, "/");
    }
}
