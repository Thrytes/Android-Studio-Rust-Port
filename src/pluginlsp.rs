//! Plugin-contributed language servers.
//!
//! A plugin manifest declares one language server per language
//! ([`crate::pluginregistry::ServerSpec`]); this module turns that declaration
//! into a printable command line, a [`Command`] and a running
//! [`crate::lsp::LspClient`]. Only [`start`] touches a process: [`command_line`],
//! [`command`], [`language_matches`] and [`summary`] are pure model code.
//!
//! The file is written to compile on its own with
//! `rustc --test src/pluginlsp.rs`: the `#[cfg(test)]` shims below stand in for
//! the crate modules it uses, and the tests never start a real server.

use std::path::Path;
use std::process::Command;

use crate::pluginregistry::ServerSpec;

// A standalone `rustc --test` build has no serde_json dependency. At the top
// level of this file the alias is the crate root in that build, so
// `::serde_json` names this crate and its `Value` stand-in is enough for
// `Value::Null`. Inside the real crate the alias lives in a module, `::` still
// resolves the genuine extern crate, and both alias and stand-in are unused.
#[cfg(test)]
#[allow(unused_extern_crates)]
extern crate self as serde_json;

/// Stand-in for `serde_json::Value` in the standalone test build.
#[cfg(test)]
#[allow(dead_code)]
#[doc(hidden)]
#[derive(Debug, PartialEq, Eq)]
pub enum Value {
    Null,
}

/// The server command as one printable line.
///
/// Every part that contains whitespace (or is empty) is wrapped in double
/// quotes, so a path like `C:\Program Files\dart` stays one argument when the
/// line is pasted into a shell. Embedded double quotes are escaped.
pub fn command_line(spec: &ServerSpec) -> String {
    std::iter::once(&spec.command)
        .chain(&spec.args)
        .map(|part| quote(part))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Quote one command part when a shell would otherwise split it.
fn quote(part: &str) -> String {
    if part.is_empty() || part.chars().any(char::is_whitespace) {
        format!("\"{}\"", part.replace('"', "\\\""))
    } else {
        part.to_string()
    }
}

/// The process for `spec`'s language server, not started yet.
pub fn command(spec: &ServerSpec) -> Command {
    command_for(&spec.command, &spec.args)
}

/// The process for `program` with `args`, resolving PATH and batch shims.
///
/// Shared by language servers, run configurations and project templates so
/// every plugin child starts the same way.
pub fn command_for(program: &str, args: &[String]) -> Command {
    match resolve(program) {
        Some(path) if is_script(&path) => {
            // A .bat/.cmd shim (dart.bat, flutter.bat) only runs through cmd.
            let mut command = Command::new("cmd.exe");
            command.arg("/c").arg(&path).args(args);
            command
        }
        Some(path) => {
            let mut command = Command::new(path);
            command.args(args);
            command
        }
        None => {
            let mut command = Command::new(program);
            command.args(args);
            command
        }
    }
}

/// Resolve `name` on PATH, trying the PATHEXT suffixes on Windows.
pub fn resolve(name: &str) -> Option<std::path::PathBuf> {
    let path = std::env::var_os("PATH")?;
    let extensions: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_string())
            .split(';')
            .filter(|extension| !extension.is_empty())
            .map(|extension| extension.to_ascii_lowercase())
            .collect()
    } else {
        vec![String::new()]
    };
    for dir in std::env::split_paths(&path) {
        // On Windows the PATHEXT forms must win: the Flutter SDK ships an
        // extensionless `dart` bash script next to `dart.bat`, and only the
        // .bat is executable through CreateProcess.
        if cfg!(windows) {
            for extension in &extensions {
                let candidate = dir.join(format!("{name}{extension}"));
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
            let direct = dir.join(name);
            if direct.is_file() {
                return Some(direct);
            }
        } else {
            let direct = dir.join(name);
            if direct.is_file() {
                return Some(direct);
            }
        }
    }
    None
}

/// Whether `path` is a batch shim that needs `cmd.exe`.
fn is_script(path: &std::path::Path) -> bool {
    matches!(
        path.extension()
            .and_then(|extension| extension.to_str())
            .map(|extension| extension.to_ascii_lowercase())
            .as_deref(),
        Some("bat") | Some("cmd")
    )
}

/// Start `spec`'s language server for `project`.
///
/// The server is spawned by [`crate::lsp::LspClient`] with no extra
/// initialization options; a failure is reported with the plugin and command
/// that caused it, so a broken plugin declaration is easy to find.
pub fn start(spec: &ServerSpec, project: &Path) -> Result<crate::lsp::LspClient, String> {
    crate::lsp::LspClient::start_with_options(command(spec), project, ::serde_json::Value::Null)
        .map_err(|error| format!("{} ({}) failed: {error}", spec.plugin, spec.command))
}

/// Whether `path` is a file the server declared for its language handles.
pub fn language_matches(spec: &ServerSpec, path: &Path) -> bool {
    crate::lsp::language_id(path) == Some(spec.language.as_str())
}

/// One-line description of the server, e.g.
/// `dart-flutter language server for dart: dart language-server`.
pub fn summary(spec: &ServerSpec) -> String {
    format!(
        "{} language server for {}: {}",
        spec.plugin,
        spec.language,
        command_line(spec)
    )
}

// When this file is compiled on its own with `rustc --test`, the crate root is
// this module, so the `crate::pluginregistry` and `crate::lsp` paths above need
// stand-ins. Inside the real crate the root already has the genuine modules
// and these nested shims are unused.
#[cfg(test)]
mod pluginregistry {
    #![allow(dead_code)]

    /// One language server contributed by a plugin (mirrors the real spec).
    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct ServerSpec {
        /// Language id the server handles, e.g. `dart`.
        pub language: String,
        /// Executable to spawn.
        pub command: String,
        /// Arguments passed to `command`.
        pub args: Vec<String>,
        /// Id of the plugin that contributed the server.
        pub plugin: String,
    }
}

#[cfg(test)]
mod lsp {
    #![allow(dead_code)]

    use std::path::Path;
    use std::process::Command;

    /// Stand-in client: it never spawns a server.
    #[derive(Debug, Default)]
    pub struct LspClient {
        _private: (),
    }

    impl LspClient {
        /// Stand-in constructor.
        pub fn new() -> LspClient {
            LspClient::default()
        }

        /// Stand-in for the real spawn and handshake: fail with the program
        /// name instead of starting anything.
        pub fn start_with_options(
            command: Command,
            _root: &Path,
            _options: ::serde_json::Value,
        ) -> Result<LspClient, String> {
            Err(format!(
                "could not start language server: {}",
                command.get_program().to_string_lossy()
            ))
        }
    }

    /// Language id for a file (same table as the real client).
    pub fn language_id(path: &Path) -> Option<&'static str> {
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "kt" | "kts" => Some("kotlin"),
            "java" => Some("java"),
            "xml" => Some("xml"),
            "gradle" => Some("groovy"),
            "dart" => Some("dart"),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Serializes the tests that temporarily rewrite the process-wide PATH.
    #[cfg(windows)]
    static PATH_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// Scratch directory prepended to PATH. Dropping it restores the previous
    /// PATH and deletes the directory.
    #[cfg(windows)]
    struct ScratchPath {
        _lock: std::sync::MutexGuard<'static, ()>,
        previous: Option<std::ffi::OsString>,
        dir: std::path::PathBuf,
    }

    #[cfg(windows)]
    impl ScratchPath {
        fn new(label: &str) -> ScratchPath {
            let lock = PATH_LOCK
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let dir = std::env::temp_dir().join(format!(
                "rstudio-pluginlsp-{}-{label}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let previous = std::env::var_os("PATH");
            let mut path = dir.clone().into_os_string();
            if let Some(previous) = &previous {
                path.push(";");
                path.push(previous);
            }
            std::env::set_var("PATH", path);
            ScratchPath {
                _lock: lock,
                previous,
                dir,
            }
        }
    }

    #[cfg(windows)]
    impl Drop for ScratchPath {
        fn drop(&mut self) {
            match &self.previous {
                Some(previous) => std::env::set_var("PATH", previous),
                None => std::env::remove_var("PATH"),
            }
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn spec(language: &str, command: &str, args: &[&str], plugin: &str) -> ServerSpec {
        ServerSpec {
            language: language.to_string(),
            command: command.to_string(),
            args: args.iter().map(|arg| arg.to_string()).collect(),
            plugin: plugin.to_string(),
        }
    }

    #[test]
    fn command_line_keeps_plain_parts_unquoted() {
        let spec = spec(
            "dart",
            "dart",
            &["language-server", "--protocol=lsp"],
            "dart-flutter",
        );
        assert_eq!(command_line(&spec), "dart language-server --protocol=lsp");
    }

    #[test]
    fn command_line_of_a_server_without_arguments_is_the_program() {
        let spec = spec("kotlin", "kotlin-lsp", &[], "kotlin");
        assert_eq!(command_line(&spec), "kotlin-lsp");
    }

    #[test]
    fn command_line_quotes_parts_with_spaces() {
        let spec = spec(
            "dart",
            "C:\\Program Files\\dart\\dart.exe",
            &["--sdk", "C:\\Program Files\\dart"],
            "dart-flutter",
        );
        assert_eq!(
            command_line(&spec),
            "\"C:\\Program Files\\dart\\dart.exe\" --sdk \"C:\\Program Files\\dart\""
        );
    }

    #[test]
    fn command_line_quotes_empty_parts_and_escapes_quotes() {
        let spec = spec("dart", "dart", &["", "say \"hi\""], "dart-flutter");
        assert_eq!(command_line(&spec), "dart \"\" \"say \\\"hi\\\"\"");
    }

    #[test]
    fn command_carries_program_and_arguments() {
        // A name that cannot resolve on PATH keeps the program verbatim; using
        // a real tool name would make the assertion depend on the host machine.
        let spec = spec(
            "dart",
            "rstudio-no-such-language-server-xyz",
            &["language-server", "--protocol=lsp"],
            "dart-flutter",
        );
        let command = command(&spec);
        assert_eq!(
            command.get_program().to_string_lossy(),
            "rstudio-no-such-language-server-xyz"
        );
        let args: Vec<String> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().to_string())
            .collect();
        assert_eq!(args, vec!["language-server", "--protocol=lsp"]);
    }

    #[test]
    fn summary_names_plugin_language_and_command() {
        let spec = spec("dart", "dart", &["language-server"], "dart-flutter");
        assert_eq!(
            summary(&spec),
            "dart-flutter language server for dart: dart language-server"
        );
    }

    #[test]
    fn language_matches_a_dart_file_but_not_a_kotlin_file() {
        let spec = spec("dart", "dart", &[], "dart-flutter");
        assert!(language_matches(&spec, Path::new("lib/main.dart")));
        assert!(!language_matches(&spec, Path::new("app/src/main/Main.kt")));
    }

    #[test]
    fn language_matches_a_kotlin_file_but_not_a_dart_file() {
        let spec = spec("kotlin", "kotlin-lsp", &[], "kotlin");
        assert!(language_matches(&spec, Path::new("app/src/main/Main.kt")));
        assert!(!language_matches(&spec, Path::new("lib/main.dart")));
    }

    #[test]
    fn language_matches_ignores_extension_case() {
        let spec = spec("dart", "dart", &[], "dart-flutter");
        assert!(language_matches(&spec, Path::new("LIB/MAIN.DART")));
    }

    #[test]
    fn language_matches_is_false_for_unknown_or_missing_extensions() {
        let spec = spec("dart", "dart", &[], "dart-flutter");
        assert!(!language_matches(&spec, Path::new("README.md")));
        assert!(!language_matches(&spec, Path::new("no-extension")));
    }

    #[test]
    fn start_with_a_missing_binary_reports_plugin_and_command() {
        let spec = spec(
            "dart",
            "rstudio-no-such-language-server-xyz",
            &["language-server"],
            "dart-flutter",
        );
        let project = std::env::temp_dir();
        let error = match start(&spec, &project) {
            Ok(_) => panic!("a missing binary must not start a server"),
            Err(error) => error,
        };
        assert!(error.contains("dart-flutter"), "{error}");
        assert!(
            error.contains("rstudio-no-such-language-server-xyz"),
            "{error}"
        );
        assert!(error.contains("failed:"), "{error}");
    }

    /// The Flutter SDK ships an extensionless `dart` bash script next to
    /// `dart.bat`; only the .bat is executable through CreateProcess.
    #[cfg(windows)]
    #[test]
    fn resolve_prefers_the_pathext_batch_over_an_extensionless_script() {
        let scratch = ScratchPath::new("resolve");
        std::fs::write(scratch.dir.join("dart"), "#!/bin/sh\necho dart\n").unwrap();
        std::fs::write(scratch.dir.join("dart.bat"), "@echo off\r\n").unwrap();

        let resolved = resolve("dart").expect("dart resolves from the scratch directory");
        assert!(
            resolved.ends_with("dart.bat"),
            "expected dart.bat, got {}",
            resolved.display()
        );
        assert!(is_script(&resolved), "dart.bat must be treated as a script");
    }

    #[cfg(windows)]
    #[test]
    fn command_wraps_the_resolved_batch_shim_in_cmd_exe() {
        let scratch = ScratchPath::new("command");
        std::fs::write(scratch.dir.join("dart"), "#!/bin/sh\necho dart\n").unwrap();
        std::fs::write(scratch.dir.join("dart.bat"), "@echo off\r\n").unwrap();

        let spec = spec(
            "dart",
            "dart",
            &["language-server", "--protocol=lsp"],
            "dart-flutter",
        );
        let command = command(&spec);

        assert_eq!(command.get_program().to_string_lossy(), "cmd.exe");
        let args: Vec<String> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().to_string())
            .collect();
        assert_eq!(
            args,
            vec![
                "/c".to_string(),
                scratch.dir.join("dart.bat").to_string_lossy().to_string(),
                "language-server".to_string(),
                "--protocol=lsp".to_string(),
            ]
        );
    }
}
