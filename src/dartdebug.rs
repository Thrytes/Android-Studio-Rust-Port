//! Dart/Flutter debug adapter support for the plugin system.
//!
//! A plugin manifest describes its debug adapter per language
//! (`[contributes.dap.dart]` -> `flutter debug-adapter`). This module turns
//! that declaration into an [`AdapterSpec`], builds the arguments of the DAP
//! `launch` request, prints the command for logs and parses the adapter's
//! `Content-Length`-style header lines.
//!
//! Everything here is pure, std-only model code: it never spawns a process.
//! It is written to compile on its own with `rustc --test`.

use std::path::Path;

/// A debug adapter contributed by a plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterSpec {
    /// Executable to start, e.g. `flutter`.
    pub command: String,
    /// Arguments passed to `command`, e.g. `debug-adapter`.
    pub args: Vec<String>,
}

/// The debug adapter registered for `language`, if a plugin contributes one.
///
/// The registry resolves the DAP contribution the same way it resolves a
/// language server, and the language id is matched after trimming surrounding
/// whitespace. A language no enabled plugin handles has no adapter.
pub fn adapter_for(
    language: &str,
    registry: &crate::pluginregistry::Registry,
) -> Option<AdapterSpec> {
    let language = language.trim();
    if language.is_empty() {
        return None;
    }
    let contribution = registry.dap_for(language)?;
    Some(AdapterSpec {
        command: contribution.command.clone(),
        args: contribution.args.clone(),
    })
}

/// Arguments of the DAP `launch` request for `program`.
///
/// The program path comes first; a device, when given, is appended as
/// `-d <device>` so the Flutter adapter runs the app on that device. A blank
/// device is ignored rather than producing a dangling `-d`.
pub fn launch_args(program: &Path, device: Option<&str>) -> Vec<String> {
    let mut args = vec![program.display().to_string()];
    if let Some(device) = device {
        if !device.trim().is_empty() {
            args.push("-d".to_string());
            args.push(device.to_string());
        }
    }
    args
}

/// The adapter command as one printable line.
///
/// Every part that contains whitespace (or is empty) is wrapped in double
/// quotes, so a path like `C:\Program Files\flutter` stays one argument when
/// the line is pasted into a shell. Embedded double quotes are escaped.
pub fn dap_command(spec: &AdapterSpec) -> String {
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

/// One-line description of the adapter, e.g.
/// `debug adapter: flutter debug-adapter (1 argument)`.
pub fn summary(spec: &AdapterSpec) -> String {
    let count = spec.args.len();
    let plural = if count == 1 { "argument" } else { "arguments" };
    format!(
        "debug adapter: {} ({} {})",
        dap_command(spec),
        count,
        plural
    )
}

/// Parse one DAP header line into its key and value.
///
/// Debug adapters frame messages with HTTP-style headers
/// (`Content-Length: 42`, `Content-Type: application/vscode-jsonrpc; charset=utf-8`)
/// followed by a blank line and a JSON body. This returns `None` for anything
/// that is not a header: the blank separator, JSON body lines and malformed
/// lines. Keys are limited to ASCII letters, digits and `-`; both sides are
/// trimmed, so CRLF input works.
pub fn parse_adapter_output(line: &str) -> Option<(String, String)> {
    let (key, value) = line.split_once(':')?;
    let key = key.trim();
    let value = value.trim();
    if key.is_empty() || value.is_empty() {
        return None;
    }
    if !key
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
    {
        return None;
    }
    Some((key.to_string(), value.to_string()))
}

// When this file is compiled on its own with `rustc --test`, the crate root is
// this module, so the `crate::pluginregistry` path above needs a stand-in. The
// real registry lives in `src/pluginregistry.rs`; inside the crate this nested
// shim is unused.
#[cfg(test)]
mod pluginregistry {
    #![allow(dead_code)]

    /// One debug adapter entry, mirroring the registry's language servers.
    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct DapSpec {
        pub language: String,
        pub command: String,
        pub args: Vec<String>,
    }

    #[derive(Debug, Clone, Default)]
    pub struct Registry {
        dap: Vec<DapSpec>,
    }

    impl Registry {
        pub fn new() -> Registry {
            Registry::default()
        }

        pub fn add_dap(&mut self, language: &str, command: &str, args: &[&str]) {
            self.dap.push(DapSpec {
                language: language.to_string(),
                command: command.to_string(),
                args: args.iter().map(|arg| arg.to_string()).collect(),
            });
        }

        pub fn dap_for(&self, language: &str) -> Option<&DapSpec> {
            self.dap.iter().find(|spec| spec.language == language)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pluginregistry::Registry;

    fn spec(command: &str, args: &[&str]) -> AdapterSpec {
        AdapterSpec {
            command: command.to_string(),
            args: args.iter().map(|arg| arg.to_string()).collect(),
        }
    }

    fn registry_with_dart() -> Registry {
        let mut registry = Registry::new();
        registry.add_dap("dart", "flutter", &["debug-adapter"]);
        registry
    }

    #[test]
    fn adapter_for_finds_the_dart_adapter() {
        let adapter = adapter_for("dart", &registry_with_dart()).unwrap();
        assert_eq!(adapter.command, "flutter");
        assert_eq!(adapter.args, vec!["debug-adapter".to_string()]);
        assert_eq!(adapter, spec("flutter", &["debug-adapter"]));
    }

    #[test]
    fn adapter_for_returns_none_for_an_unknown_language() {
        assert!(adapter_for("kotlin", &registry_with_dart()).is_none());
    }

    #[test]
    fn adapter_for_returns_none_for_an_empty_registry() {
        assert!(adapter_for("dart", &Registry::new()).is_none());
    }

    #[test]
    fn adapter_for_trims_the_language() {
        assert!(adapter_for("  dart  ", &registry_with_dart()).is_some());
        assert!(adapter_for("   ", &registry_with_dart()).is_none());
    }

    #[test]
    fn launch_args_without_a_device() {
        assert_eq!(
            launch_args(Path::new("lib/main.dart"), None),
            vec!["lib/main.dart"]
        );
    }

    #[test]
    fn launch_args_with_a_device() {
        assert_eq!(
            launch_args(Path::new("lib/main.dart"), Some("emulator-5554")),
            vec!["lib/main.dart", "-d", "emulator-5554"]
        );
    }

    #[test]
    fn launch_args_ignores_a_blank_device() {
        assert_eq!(
            launch_args(Path::new("lib/main.dart"), Some("  ")),
            vec!["lib/main.dart"]
        );
    }

    #[test]
    fn dap_command_joins_plain_parts() {
        assert_eq!(
            dap_command(&spec("flutter", &["debug-adapter"])),
            "flutter debug-adapter"
        );
        assert_eq!(dap_command(&spec("dart", &[])), "dart");
    }

    #[test]
    fn dap_command_quotes_parts_with_spaces() {
        let spec = spec(
            "C:\\Program Files\\flutter\\flutter.bat",
            &["debug-adapter", "my app"],
        );
        assert_eq!(
            dap_command(&spec),
            "\"C:\\Program Files\\flutter\\flutter.bat\" debug-adapter \"my app\""
        );
    }

    #[test]
    fn dap_command_quotes_empty_parts() {
        assert_eq!(dap_command(&spec("dart", &[""])), "dart \"\"");
    }

    #[test]
    fn summary_names_the_command_and_counts_arguments() {
        assert_eq!(
            summary(&spec("flutter", &["debug-adapter"])),
            "debug adapter: flutter debug-adapter (1 argument)"
        );
        assert_eq!(
            summary(&spec("dart", &[])),
            "debug adapter: dart (0 arguments)"
        );
        assert_eq!(
            summary(&spec("dart", &["a", "b"])),
            "debug adapter: dart a b (2 arguments)"
        );
    }

    #[test]
    fn parse_header_content_length() {
        assert_eq!(
            parse_adapter_output("Content-Length: 42"),
            Some(("Content-Length".to_string(), "42".to_string()))
        );
    }

    #[test]
    fn parse_header_keeps_colons_in_the_value() {
        assert_eq!(
            parse_adapter_output("Content-Type: application/vscode-jsonrpc; charset=utf-8"),
            Some((
                "Content-Type".to_string(),
                "application/vscode-jsonrpc; charset=utf-8".to_string()
            ))
        );
    }

    #[test]
    fn parse_header_trims_spaces_and_crlf() {
        assert_eq!(
            parse_adapter_output("  Content-Length :  7 \r"),
            Some(("Content-Length".to_string(), "7".to_string()))
        );
    }

    #[test]
    fn parse_rejects_non_header_lines() {
        assert!(parse_adapter_output("").is_none());
        assert!(parse_adapter_output("   ").is_none());
        assert!(parse_adapter_output("just text").is_none());
        assert!(parse_adapter_output("{\"type\": \"event\"}").is_none());
        assert!(parse_adapter_output("Content-Length: 42").is_some());
    }

    #[test]
    fn parse_rejects_empty_key_or_value() {
        assert!(parse_adapter_output(": 42").is_none());
        assert!(parse_adapter_output("Content-Length:").is_none());
        assert!(parse_adapter_output("Content Length: 42").is_none());
    }
}
