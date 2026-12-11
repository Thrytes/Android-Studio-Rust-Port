//! Child processes must never flash a console window over the IDE - or over
//! whatever the user is running next to it.

use std::process::Command;

/// Hide the console window a child process would otherwise create.
///
/// `CREATE_NO_WINDOW` (0x0800_0000) only exists on Windows, so the helper
/// compiles everywhere and call sites stay platform-neutral.
pub fn hide_window(command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    #[cfg(not(windows))]
    {
        let _ = command;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hides_without_changing_program() {
        let mut command = Command::new("git");
        command.arg("--version");
        hide_window(&mut command);
        // The helper must not consume or rewrite the command's program.
        assert_eq!(
            command.get_program().to_string_lossy().to_string(),
            "git"
        );
    }
}
