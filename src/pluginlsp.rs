//! Plugin-contributed language servers.
//!
//! A plugin manifest declares one language server per language
//! ([`crate::pluginregistry::ServerSpec`]); this module turns that declaration
//! into a printable command line, a [`Command`] and a running
//! [`crate::lsp::LspClient`]. Only [`start`] touches a process: [`command_line`],
//! [`command`], [`language_matches`], [`language_matches_with_filetypes`] and
//! [`summary`] are pure model code.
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
        .map(|part| crate::dartdebug::quote(part))
        .collect::<Vec<_>>()
        .join(" ")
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
            // cmd.exe re-parses its own command line, so Rust's per-argument
            // quoting is not enough: an argument with spaces (a project path
            // such as `D:\My Projects\app`) would be split. Quote every field
            // and pass the whole line with raw_arg, as the adb bridge does.
            let mut command = Command::new("cmd.exe");
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                let mut line = String::from("\"");
                line.push('"');
                line.push_str(&path.to_string_lossy());
                line.push('"');
                for arg in args {
                    line.push(' ');
                    line.push('"');
                    line.push_str(arg);
                    line.push('"');
                }
                line.push('"');
                command.arg("/C");
                command.raw_arg(line);
            }
            #[cfg(not(windows))]
            {
                command.arg("/c").arg(&path).args(args);
            }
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

/// PATHEXT suffixes used on Windows, lowercased; one empty suffix elsewhere.
fn path_extensions() -> Vec<String> {
    if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_string())
            .split(';')
            .filter(|extension| !extension.is_empty())
            .map(|extension| extension.to_ascii_lowercase())
            .collect()
    } else {
        vec![String::new()]
    }
}

/// Cached PATH / PATHEXT / managed-tool folders and executable lookups.
///
/// A plugin discovery pass checks every catalog server and marketplace tool,
/// often the same executable more than once. Reading PATH once and memoising
/// each program name turns hundreds of repeated filesystem probes into one
/// probe per distinct executable and keeps the GUI thread out of the search.
#[derive(Debug, Clone)]
pub struct ResolveEnv {
    dirs: Vec<std::path::PathBuf>,
    extensions: Vec<String>,
    cache: std::collections::HashMap<String, Option<std::path::PathBuf>>,
    unique_lookups: usize,
    cache_hits: usize,
}

impl ResolveEnv {
    /// Snapshot the process PATH, PATHEXT and managed tool folders.
    pub fn from_process() -> Self {
        let Some(path) = std::env::var_os("PATH") else {
            return Self::from_dirs(Vec::new(), path_extensions());
        };
        let mut dirs: Vec<std::path::PathBuf> = std::env::split_paths(&path).collect();
        // Managed installs do not change the user's PATH. Search the Rust
        // Studio tools folder too, after PATH, so an existing user install
        // still wins.
        dirs.extend(managed_tool_dirs());
        Self::from_dirs(dirs, path_extensions())
    }

    /// Build a resolver over explicit folders and suffixes (test fixtures and
    /// deterministic benchmarks).
    pub fn from_dirs(dirs: Vec<std::path::PathBuf>, extensions: Vec<String>) -> Self {
        let mut seen = std::collections::HashSet::new();
        let dirs = dirs
            .into_iter()
            .filter(|dir| seen.insert(dir.clone()))
            .collect();
        Self {
            dirs,
            extensions,
            cache: std::collections::HashMap::new(),
            unique_lookups: 0,
            cache_hits: 0,
        }
    }

    /// Resolve `name` once; repeated names return the cached result.
    pub fn resolve(&mut self, name: &str) -> Option<std::path::PathBuf> {
        if let Some(cached) = self.cache.get(name) {
            self.cache_hits += 1;
            return cached.clone();
        }
        self.unique_lookups += 1;
        let found = self
            .dirs
            .iter()
            .find_map(|dir| find_in_dir(dir, name, &self.extensions));
        self.cache.insert(name.to_string(), found.clone());
        found
    }

    /// Distinct executable names searched on disk.
    pub fn unique_lookups(&self) -> usize {
        self.unique_lookups
    }

    /// Repeated lookups answered from the cache.
    pub fn cache_hits(&self) -> usize {
        self.cache_hits
    }
}

/// Resolve `name` on PATH, trying the PATHEXT suffixes on Windows.
pub fn resolve(name: &str) -> Option<std::path::PathBuf> {
    let path = std::env::var_os("PATH")?;
    let extensions = path_extensions();
    for dir in std::env::split_paths(&path) {
        if let Some(found) = find_in_dir(&dir, name, &extensions) {
            return Some(found);
        }
    }
    // Managed installs do not change the user's PATH. Search the Rust Studio
    // tools folder too, after PATH, so an existing user install still wins.
    for dir in managed_tool_dirs() {
        if let Some(found) = find_in_dir(&dir, name, &extensions) {
            return Some(found);
        }
    }
    None
}

fn find_in_dir(
    dir: &std::path::Path,
    name: &str,
    extensions: &[String],
) -> Option<std::path::PathBuf> {
    // On Windows the PATHEXT forms must win: the Flutter SDK ships an
    // extensionless `dart` bash script next to `dart.bat`, and only the .bat
    // is executable through CreateProcess.
    if cfg!(windows) {
        for extension in extensions {
            let candidate = dir.join(format!("{name}{extension}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        let direct = dir.join(name);
        if direct.is_file() {
            return Some(direct);
        }
        None
    } else {
        let direct = dir.join(name);
        direct.is_file().then_some(direct)
    }
}

/// Folders that hold IDE-managed tools, in search order.
///
/// Must match the prefixes used by [`crate::plugincatalog::InstallMethod::command_in`].
fn managed_tool_dirs() -> Vec<std::path::PathBuf> {
    let Some(root) = crate::plugincatalog::managed_tools_root() else {
        return Vec::new();
    };
    vec![
        root.join("bin"),
        root.join("npm"),
        root.join("npm").join("bin"),
        root.join("python").join("Scripts"),
        root.join("cargo").join("bin"),
        root.join("go").join("bin"),
        root.join("gem").join("bin"),
        root.join("dotnet"),
    ]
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
    language_matches_with_filetypes(spec, path, &[])
}

/// Like [`language_matches`], but the plugin's `[contributes.filetypes]`
/// table (`extension`, `language` pairs) is consulted first.
///
/// When the table has an entry for the path's extension, only that entry
/// decides: an extension claimed by another language does not fall back to
/// the built-in table. Without an entry, [`crate::lsp::language_id`] decides,
/// exactly as in [`language_matches`]. Extension comparison ignores case.
pub fn language_matches_with_filetypes(
    spec: &ServerSpec,
    path: &Path,
    filetypes: &[(String, String)],
) -> bool {
    // Recognized conventional names win over both the declared suffix table
    // and the built-in table, so Dockerfile.json stays a Docker file.
    if let Some(name) = crate::lsp::file_name_of(path) {
        if let Some(language) = crate::lsp::special_basename_language(name) {
            return language == spec.language;
        }
    }
    if let Some(extension) = path.extension().and_then(|extension| extension.to_str()) {
        let mut declared = filetypes
            .iter()
            .filter(|(key, _)| key.eq_ignore_ascii_case(extension))
            .peekable();
        if declared.peek().is_some() {
            return declared.any(|(_, language)| language == &spec.language);
        }
    }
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

    /// Conventional file name -> language (same table as the real client).
    pub fn file_name_of(path: &Path) -> Option<&str> {
        path.file_name()?.to_str()
    }

    /// Recognized conventional names (same table as the real client).
    pub fn special_basename_language(name: &str) -> Option<&'static str> {
        if name.eq_ignore_ascii_case("Dockerfile") {
            return Some("dockerfile");
        }
        None
    }

    /// Language id for a file (same table as the real client).
    pub fn language_id(path: &Path) -> Option<&'static str> {
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "kt" | "kts" => Some("kotlin"),
            "java" => Some("java"),
            "xml" => Some("xml"),
            "gradle" => Some("groovy"),
            "dart" => Some("dart"),
            "py" => Some("python"),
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
            let dir = std::env::temp_dir()
                .join(format!("rstudio-pluginlsp-{}-{label}", std::process::id()));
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
    fn command_for_keeps_program_and_arguments_separate() {
        // No shell parsing: the program stays one field and each argument
        // stays its own argv entry, even when it contains spaces.
        let args = vec![
            "language-server".to_string(),
            "--sdk=C:\\Program Files\\dart".to_string(),
        ];
        let command = command_for("rstudio-no-such-language-server-xyz", &args);

        assert_eq!(
            command.get_program().to_string_lossy(),
            "rstudio-no-such-language-server-xyz"
        );
        let actual: Vec<String> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().to_string())
            .collect();
        assert_eq!(actual, args);
    }

    /// A resolved `.exe` runs directly: no `cmd.exe` wrapper, arguments intact.
    #[cfg(windows)]
    #[test]
    fn command_for_runs_a_resolved_exe_without_a_shell() {
        let scratch = ScratchPath::new("exe");
        let exe = scratch.dir.join("rstudio-fake-language-server.exe");
        std::fs::write(&exe, "").unwrap();

        let args = vec!["language-server".to_string(), "--protocol=lsp".to_string()];
        let command = command_for("rstudio-fake-language-server", &args);

        let program = command.get_program().to_string_lossy().to_string();
        assert_eq!(program, exe.to_string_lossy().to_string());
        assert_ne!(program, "cmd.exe");
        let actual: Vec<String> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().to_string())
            .collect();
        assert_eq!(actual, args);
    }

    /// `.cmd` shims take the same `cmd.exe /c` path as `.bat`.
    #[cfg(windows)]
    #[test]
    fn command_wraps_the_resolved_cmd_shim_in_cmd_exe() {
        let scratch = ScratchPath::new("cmd");
        std::fs::write(scratch.dir.join("dart.cmd"), "@echo off\r\n").unwrap();

        let spec = spec("dart", "dart", &["language-server"], "dart-flutter");
        let command = command(&spec);

        assert_eq!(command.get_program().to_string_lossy(), "cmd.exe");
        let args: Vec<String> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().to_string())
            .collect();
        let shim = scratch.dir.join("dart.cmd").to_string_lossy().to_string();
        assert_eq!(
            args,
            vec![
                "/C".to_string(),
                format!("\"\"{shim}\" \"language-server\"\""),
            ]
        );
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

    fn filetypes(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(extension, language)| (extension.to_string(), language.to_string()))
            .collect()
    }

    #[test]
    fn filetypes_route_a_ts_file_to_a_typescript_server() {
        let spec = spec("typescript", "tsserver", &[], "typescript-lsp");
        let filetypes = filetypes(&[("ts", "typescript")]);
        assert!(language_matches_with_filetypes(
            &spec,
            Path::new("src/app.ts"),
            &filetypes
        ));
    }

    #[test]
    fn filetypes_for_another_extension_do_not_match_a_dart_file() {
        let spec = spec("typescript", "tsserver", &[], "typescript-lsp");
        let filetypes = filetypes(&[("ts", "typescript")]);
        assert!(!language_matches_with_filetypes(
            &spec,
            Path::new("lib/main.dart"),
            &filetypes
        ));
    }

    #[test]
    fn empty_filetypes_fall_back_to_language_id() {
        let spec = spec("dart", "dart", &[], "dart-flutter");
        assert!(language_matches_with_filetypes(
            &spec,
            Path::new("lib/main.dart"),
            &[]
        ));
        assert!(!language_matches_with_filetypes(
            &spec,
            Path::new("app/src/main/Main.kt"),
            &[]
        ));
    }

    #[test]
    fn a_filetype_entry_for_another_language_blocks_the_builtin_match() {
        // .dart is "dart" in the built-in table, but the plugin claims it for
        // "flutter"; the declared table wins, so a dart server must not match.
        let spec = spec("dart", "dart", &[], "dart-flutter");
        let filetypes = filetypes(&[("dart", "flutter")]);
        assert!(!language_matches_with_filetypes(
            &spec,
            Path::new("lib/main.dart"),
            &filetypes
        ));
    }

    #[test]
    fn special_basenames_win_over_declared_suffixes() {
        let filetypes = filetypes(&[("json", "json"), ("sh", "bash")]);
        let json = spec("json", "rstudio-files", &[], "rstudio-files");
        let docker = spec("dockerfile", "rstudio-files", &[], "rstudio-files");
        let makefile = spec("makefile", "rstudio-files", &[], "rstudio-files");
        let bash = spec("bash", "rstudio-files", &[], "rstudio-files");
        let starlark = spec("starlark", "rstudio-files", &[], "rstudio-files");
        let cmake = spec("cmake", "rstudio-files", &[], "rstudio-files");
        let editorconfig = spec("editorconfig", "rstudio-files", &[], "rstudio-files");
        assert!(!language_matches_with_filetypes(
            &json,
            Path::new("Dockerfile.json"),
            &filetypes
        ));
        assert!(language_matches_with_filetypes(
            &docker,
            Path::new("Dockerfile.json"),
            &filetypes
        ));
        for (spec, file) in [
            (&docker, "Dockerfile.dev"),
            (&docker, "C:\\work\\DOCKERFILE.DEV"),
            (&makefile, "Makefile"),
            (&makefile, "GNUmakefile"),
            (&bash, ".bashrc"),
            (&bash, ".bash_profile"),
            (&cmake, "CMakeLists.txt"),
            (&editorconfig, ".editorconfig"),
            (&starlark, "BUILD"),
            (&starlark, "WORKSPACE"),
        ] {
            assert!(
                language_matches_with_filetypes(spec, Path::new(file), &filetypes),
                "{file}"
            );
        }
        assert!(!language_matches_with_filetypes(
            &json,
            Path::new("notes.txt"),
            &filetypes
        ));
        assert!(!language_matches_with_filetypes(
            &json,
            Path::new(".gitignore"),
            &filetypes
        ));
    }

    #[test]
    fn filetypes_match_the_extension_case_insensitively() {
        let spec = spec("typescript", "tsserver", &[], "typescript-lsp");
        let filetypes = filetypes(&[("ts", "typescript")]);
        assert!(language_matches_with_filetypes(
            &spec,
            Path::new("SRC/APP.TS"),
            &filetypes
        ));
    }

    #[test]
    fn language_matches_maps_dart_and_python() {
        // The core client's language table maps .dart to "dart" and .py to
        // "python"; a server spec matches only files of its own language.
        let dart = spec("dart", "dart", &[], "dart-flutter");
        assert!(language_matches(&dart, Path::new("tool/bin/main.dart")));
        assert!(!language_matches(&dart, Path::new("scripts/build.py")));

        let python = spec("python", "pylsp", &[], "python");
        assert!(language_matches(&python, Path::new("scripts/build.py")));
        assert!(!language_matches(&python, Path::new("tool/bin/main.dart")));

        let unknown = spec("xyz", "server", &[], "plugin");
        assert!(!language_matches(&unknown, Path::new("data.xyz")));
    }

    #[test]
    fn language_matches_does_not_treat_an_unknown_extension_as_a_language() {
        let spec = spec("xyz", "server", &[], "plugin");
        assert!(!language_matches(&spec, Path::new("data.xyz")));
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

    #[test]
    fn start_error_text_names_the_plugin_and_command_before_the_cause() {
        let spec = spec(
            "dart",
            "rstudio-no-such-language-server-xyz",
            &["language-server"],
            "dart-flutter",
        );
        let error = match start(&spec, &std::env::temp_dir()) {
            Ok(_) => panic!("a missing binary must not start a server"),
            Err(error) => error,
        };
        assert!(
            error.starts_with("dart-flutter (rstudio-no-such-language-server-xyz) failed: "),
            "{error}"
        );
        assert!(error.contains("could not start language server"), "{error}");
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
        let shim = scratch.dir.join("dart.bat").to_string_lossy().to_string();
        assert_eq!(
            args,
            vec![
                "/C".to_string(),
                format!("\"\"{shim}\" \"language-server\" \"--protocol=lsp\"\""),
            ]
        );
    }

    /// A batch shim receives one fully quoted cmd line, so an argument with
    /// spaces (a project path) stays one argument.
    #[cfg(windows)]
    #[test]
    fn command_quotes_batch_arguments_with_spaces() {
        let scratch = ScratchPath::new("spaces");
        std::fs::write(scratch.dir.join("ktlint.bat"), "@echo off\r\n").unwrap();

        let args = vec!["D:\\My Projects\\app".to_string()];
        let command = command_for("ktlint", &args);

        assert_eq!(command.get_program().to_string_lossy(), "cmd.exe");
        let line = format!(
            "\"\"{}\" \"D:\\My Projects\\app\"\"",
            scratch.dir.join("ktlint.bat").to_string_lossy()
        );
        let actual: Vec<String> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().to_string())
            .collect();
        assert_eq!(actual, vec!["/C".to_string(), line]);
    }

    /// The pure decision that routes `.bat`/`.cmd` through `cmd.exe`.
    #[test]
    fn is_script_recognizes_bat_and_cmd_case_insensitively() {
        assert!(is_script(Path::new("dart.bat")));
        assert!(is_script(Path::new("flutter.BAT")));
        assert!(is_script(Path::new("gradlew.cmd")));
        assert!(is_script(Path::new("gradlew.CMD")));
        assert!(!is_script(Path::new("dart.exe")));
        assert!(!is_script(Path::new("dart")));
    }

    /// PATHEXT forms are tried first, but an extensionless executable on PATH
    /// is still found when no suffixed form exists.
    #[cfg(windows)]
    #[test]
    fn resolve_falls_back_to_an_extensionless_file() {
        let scratch = ScratchPath::new("direct");
        let direct = scratch.dir.join("dart");
        std::fs::write(&direct, "#!/bin/sh\necho dart\n").unwrap();

        assert_eq!(resolve("dart"), Some(direct));
    }
}
