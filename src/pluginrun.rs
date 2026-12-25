//! Run configurations and project templates contributed by plugins.
//!
//! A plugin manifest can describe launch recipes (a label, a command template
//! and the resources the command needs) and project templates for the
//! new-project wizard. This module turns those declarative entries into
//! host-side values and expands `{placeholder}` arguments against values the
//! IDE discovers at run time, such as the selected device.
//!
//! Everything here is pure, std-only model code: it never spawns a process.

use crate::pluginmanifest::Manifest;

/// One run configuration contributed by a plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunConfig {
    /// Manifest id of the contributing plugin.
    pub plugin: String,
    /// Contribution key (`[contributes.run.<key>]`).
    pub key: String,
    /// Label shown in the run configuration dropdown.
    pub label: String,
    /// Command line, possibly containing `{placeholder}` arguments.
    pub command: String,
    /// Resources the command needs before it can run (for example `device`).
    pub requires: Vec<String>,
}

/// One project template contributed by a plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Template {
    /// Manifest id of the contributing plugin.
    pub plugin: String,
    /// Contribution key (`[contributes.templates.<key>]`).
    pub key: String,
    /// Label shown in the new-project wizard.
    pub label: String,
    /// Command line that creates the project.
    pub command: String,
}

/// One named command contributed by a plugin, run from the Plugin Tools
/// dialog into the Build panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginCommand {
    /// Manifest id of the contributing plugin.
    pub plugin: String,
    /// Contribution key (`[contributes.commands.<key>]`).
    pub key: String,
    /// Label shown for the command.
    pub label: String,
    /// Command template, may contain `{placeholder}` arguments.
    pub command: String,
}

/// Collect the named commands declared by `manifest`.
pub fn commands(manifest: &Manifest) -> Vec<PluginCommand> {
    manifest
        .commands
        .iter()
        .map(|command| PluginCommand {
            plugin: manifest.id.clone(),
            key: command.key.clone(),
            label: command.label.clone(),
            command: command.command.clone(),
        })
        .collect()
}

/// One tool window contributed by a plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolWindow {
    /// Manifest id of the contributing plugin.
    pub plugin: String,
    /// Contribution key (`[contributes.toolwindows.<key>]`).
    pub key: String,
    /// Label shown in the tool window menu.
    pub label: String,
    /// Command template, may contain `{placeholder}` arguments.
    pub command: String,
    /// Resources the command needs before it can start (e.g. `vm_service`).
    pub requires: Vec<String>,
}

/// Collect the tool windows declared by `manifest`.
pub fn tool_windows(manifest: &Manifest) -> Vec<ToolWindow> {
    manifest
        .toolwindows
        .iter()
        .map(|window| ToolWindow {
            plugin: manifest.id.clone(),
            key: window.key.clone(),
            label: window.label.clone(),
            command: window.command.clone(),
            requires: window.requires.clone(),
        })
        .collect()
}

/// The first `http://` / `https://` URL in `text`, if any. Used to offer an
/// "Open in browser" action for tool output such as DevTools server URLs.
pub fn first_http_url(text: &str) -> Option<String> {
    for (index, _) in text
        .match_indices("http://")
        .chain(text.match_indices("https://"))
    {
        let rest = &text[index..];
        let end = rest
            .find(|ch: char| ch.is_whitespace() || ch == '"' || ch == '\'')
            .unwrap_or(rest.len());
        let url = &rest[..end];
        if !url.is_empty() {
            return Some(url.to_string());
        }
    }
    None
}

/// Find a Dart VM service URI in tool output, e.g. the line `flutter run`
/// prints: `A Dart VM Service on ... is available at: http://127.0.0.1:1/x/`.
///
/// Only loopback `http://` URIs are returned, and the trailing `/` is kept
/// because the service expects it. The first match in `text` wins.
pub fn vm_service_from_log(text: &str) -> Option<String> {
    for line in text.lines() {
        let lower = line.to_ascii_lowercase();
        if !lower.contains("vm service") && !lower.contains("observatory") {
            continue;
        }
        if let Some(start) = line.find("http://") {
            let rest = &line[start..];
            let end = rest
                .find(|ch: char| ch.is_whitespace() || ch == '\"' || ch == '\'')
                .unwrap_or(rest.len());
            let uri = &rest[..end];
            if uri.starts_with("http://127.0.0.1:") || uri.starts_with("http://localhost:") {
                return Some(uri.to_string());
            }
        }
    }
    None
}

/// Collect the run configurations and templates declared by `manifest`.
///
/// The manifest id is prefixed into every entry's `plugin` field so two
/// plugins may use the same contribution key, and the manifest's own order is
/// preserved for both lists.
pub fn from_manifest(manifest: &Manifest) -> (Vec<RunConfig>, Vec<Template>) {
    let plugin = manifest.id.as_str();
    let configs = manifest
        .runs
        .iter()
        .map(|run| RunConfig {
            plugin: plugin.to_string(),
            key: run.key.clone(),
            label: run.label.clone(),
            command: run.command.clone(),
            requires: run.requires.clone(),
        })
        .collect();
    let templates = manifest
        .templates
        .iter()
        .map(|template| Template {
            plugin: plugin.to_string(),
            key: template.key.clone(),
            label: template.label.clone(),
            command: template.command.clone(),
        })
        .collect();
    (configs, templates)
}

/// Single-word programs that conventionally touch the network.
const NETWORK_SINGLE: &[&str] = &[
    "curl", "wget", "ssh", "scp", "sftp", "ftp", "rsync", "git", "svn", "hg",
];

/// Two-word program pairs that conventionally touch the network.
const NETWORK_PAIRS: &[(&str, &str)] = &[
    ("npm", "install"),
    ("npm", "publish"),
    ("pnpm", "install"),
    ("yarn", "add"),
    ("yarn", "install"),
    ("pip", "install"),
    ("pip3", "install"),
    ("uv", "pip"),
    ("cargo", "publish"),
    ("dart", "pub"),
    ("flutter", "pub"),
    ("go", "get"),
    ("go", "mod"),
    ("gem", "install"),
    ("bundle", "install"),
];

/// Whether `command` looks network-aware by its program tokens. This is a
/// conservative heuristic for the `network` capability gate: the host cannot
/// observe a child's sockets, so it refuses known network verbs unless the
/// plugin declared `capabilities = ["network"]`.
pub fn uses_network(command: &str) -> bool {
    let tokens: Vec<&str> = command.split_whitespace().collect();
    if let Some(first) = tokens.first() {
        if NETWORK_SINGLE.contains(first) {
            return true;
        }
    }
    tokens
        .windows(2)
        .any(|pair| NETWORK_PAIRS.contains(&(pair[0], pair[1])))
}

/// Expand every `{name}` in `command` with the matching value.
///
/// A placeholder may appear more than once and is replaced everywhere. `{{`
/// and `}}` are literal braces, so `{{device}}` expands to `{device}` rather
/// than being substituted. Values are inserted verbatim and never expanded
/// again. An unknown placeholder is an error that names it.
pub fn expand(command: &str, values: &[(&str, &str)]) -> Result<String, String> {
    let mut expanded = String::with_capacity(command.len());
    let mut chars = command.char_indices().peekable();

    while let Some((index, ch)) = chars.next() {
        match ch {
            '{' => {
                if let Some((_, '{')) = chars.peek() {
                    chars.next();
                    expanded.push('{');
                    continue;
                }
                let mut name = String::new();
                let mut closed = false;
                for (_, inner) in chars.by_ref() {
                    if inner == '}' {
                        closed = true;
                        break;
                    }
                    name.push(inner);
                }
                if !closed {
                    return Err(format!("unclosed placeholder starting at byte {index}"));
                }
                match values.iter().find(|(key, _)| *key == name) {
                    Some((_, value)) => expanded.push_str(value),
                    None => return Err(format!("unknown placeholder '{{{name}}}'")),
                }
            }
            '}' => {
                if let Some((_, '}')) = chars.peek() {
                    chars.next();
                }
                expanded.push('}');
            }
            other => expanded.push(other),
        }
    }

    Ok(expanded)
}

/// Split a command template into program and arguments, expanding each part.
///
/// Whitespace separates parts; a placeholder may not contain whitespace.
/// Values are inserted verbatim, so a device serial with a space stays one
/// argument instead of being split again.
pub fn parts(command: &str, values: &[(&str, &str)]) -> Result<(String, Vec<String>), String> {
    let expanded: Vec<String> = command
        .split_whitespace()
        .map(|part| expand(part, values))
        .collect::<Result<_, _>>()?;
    let mut parts = expanded.into_iter();
    let program = parts
        .next()
        .ok_or_else(|| "The plugin command is empty.".to_string())?;
    Ok((program, parts.collect()))
}

/// Names used as `{name}` placeholders in `command`, sorted and deduplicated.
///
/// Literal `{{` and `}}` braces are skipped, and an unclosed placeholder is
/// ignored because there is no error channel here.
pub fn placeholders(command: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut chars = command.chars().peekable();

    while let Some(ch) = chars.next() {
        match ch {
            '{' => {
                if chars.peek() == Some(&'{') {
                    chars.next();
                    continue;
                }
                let mut name = String::new();
                let mut closed = false;
                for inner in chars.by_ref() {
                    if inner == '}' {
                        closed = true;
                        break;
                    }
                    name.push(inner);
                }
                if closed && !name.is_empty() {
                    names.push(name);
                }
            }
            '}' if chars.peek() == Some(&'}') => {
                chars.next();
            }
            _ => {}
        }
    }

    names.sort();
    names.dedup();
    names
}

/// Whether `window` needs `requirement` before it can start.
pub fn tool_window_requires(window: &ToolWindow, requirement: &str) -> bool {
    window.requires.iter().any(|item| item == requirement)
}

/// Whether `config` needs a connected device before it can run.
pub fn device_required(config: &RunConfig) -> bool {
    config
        .requires
        .iter()
        .any(|requirement| requirement == "device")
}

/// One-line description of the contributed entries, for a plugin detail page.
pub fn summary(configs: &[RunConfig], templates: &[Template]) -> String {
    format!(
        "{} {}, {} {}",
        configs.len(),
        plural(configs.len(), "run configuration", "run configurations"),
        templates.len(),
        plural(templates.len(), "template", "templates")
    )
}

/// Pick the singular or plural form for `count`.
fn plural<'a>(count: usize, one: &'a str, many: &'a str) -> &'a str {
    if count == 1 {
        one
    } else {
        many
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_entry(
        key: &str,
        label: &str,
        command: &str,
        requires: &[&str],
    ) -> crate::pluginmanifest::RunContribution {
        crate::pluginmanifest::RunContribution {
            key: key.to_string(),
            label: label.to_string(),
            command: command.to_string(),
            requires: requires.iter().map(|value| value.to_string()).collect(),
        }
    }

    fn template_entry(
        key: &str,
        label: &str,
        command: &str,
    ) -> crate::pluginmanifest::TemplateContribution {
        crate::pluginmanifest::TemplateContribution {
            key: key.to_string(),
            label: label.to_string(),
            command: command.to_string(),
        }
    }

    fn manifest(
        id: &str,
        runs: Vec<crate::pluginmanifest::RunContribution>,
        templates: Vec<crate::pluginmanifest::TemplateContribution>,
    ) -> crate::pluginmanifest::Manifest {
        crate::pluginmanifest::Manifest {
            id: id.to_string(),
            runs,
            templates,
            ..Default::default()
        }
    }

    fn config(requires: &[&str]) -> RunConfig {
        RunConfig {
            plugin: "dart-flutter".to_string(),
            key: "flutter".to_string(),
            label: "Flutter Run".to_string(),
            command: "flutter run -d {device}".to_string(),
            requires: requires.iter().map(|value| value.to_string()).collect(),
        }
    }

    /// Parse a checked-in plugin manifest fixture by directory name.
    fn plugin_fixture(name: &str) -> crate::pluginmanifest::Manifest {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("fixtures")
            .join("plugins")
            .join(name)
            .join("plugin.toml");
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
        crate::pluginmanifest::parse(&text)
            .unwrap_or_else(|error| panic!("{name} fixture parses: {error}"))
    }

    /// Parse the checked-in Dart & Flutter manifest fixture.
    fn dart_flutter_fixture() -> crate::pluginmanifest::Manifest {
        plugin_fixture("dart-flutter")
    }

    #[test]
    fn uses_network_flags_known_network_verbs() {
        assert!(uses_network("git clone https://example.com/repo"));
        assert!(uses_network("flutter pub get"));
        assert!(uses_network("dart pub get"));
        assert!(uses_network("npm install"));
        assert!(uses_network("pip install requests"));
        assert!(uses_network("curl -sSL https://example.com"));
        assert!(!uses_network("flutter run -d emulator-5554"));
        assert!(!uses_network("gradle run"));
        assert!(!uses_network(""));
        assert!(!uses_network("cmd /C echo hi"));
    }

    #[test]
    fn first_http_url_finds_the_first_url_and_stops_at_whitespace() {
        assert_eq!(
            first_http_url("DevTools server started at http://127.0.0.1:9100 done\n"),
            Some("http://127.0.0.1:9100".to_string())
        );
        assert_eq!(
            first_http_url("see https://example.com/a?b=1 now"),
            Some("https://example.com/a?b=1".to_string())
        );
        assert_eq!(first_http_url("no urls here"), None);
    }

    #[test]
    fn expand_replaces_placeholder() {
        assert_eq!(
            expand("flutter run -d {device}", &[("device", "emulator-5554")]).unwrap(),
            "flutter run -d emulator-5554"
        );
    }

    #[test]
    fn expand_replaces_repeated_placeholder() {
        assert_eq!(
            expand("{name}/{name}.log", &[("name", "app")]).unwrap(),
            "app/app.log"
        );
    }

    #[test]
    fn expand_unknown_placeholder_names_it() {
        let error = expand("run {device}", &[]).unwrap_err();
        assert!(error.contains("device"), "error was: {error}");
        assert_eq!(error, "unknown placeholder '{device}'");
    }

    #[test]
    fn expand_literal_braces() {
        assert_eq!(expand("{{{name}}}", &[("name", "x")]).unwrap(), "{x}");
        assert_eq!(expand("a {{ b }}", &[]).unwrap(), "a { b }");
    }

    #[test]
    fn expand_does_not_re_expand_values() {
        assert_eq!(expand("{a}", &[("a", "{b}"), ("b", "x")]).unwrap(), "{b}");
    }

    #[test]
    fn expand_replaces_repeated_device_and_project() {
        assert_eq!(
            expand(
                "{project}/build/{device}/{project}-{device}.apk",
                &[("device", "emulator-5554"), ("project", "app")]
            )
            .unwrap(),
            "app/build/emulator-5554/app-emulator-5554.apk"
        );
    }

    #[test]
    fn expand_unknown_placeholder_among_known_is_error() {
        let error = expand("{device} {bogus}", &[("device", "emulator-5554")]).unwrap_err();
        assert_eq!(error, "unknown placeholder '{bogus}'");
    }

    #[test]
    fn expand_empty_value() {
        assert_eq!(expand("{device}", &[("device", "")]).unwrap(), "");
        assert_eq!(
            expand("flutter run -d {device}", &[("device", "")]).unwrap(),
            "flutter run -d "
        );
    }

    #[test]
    fn expand_windows_path_value_verbatim() {
        let sdk = r"C:\Program Files\Android\Sdk";
        assert_eq!(
            expand("--sdk {sdk}", &[("sdk", sdk)]).unwrap(),
            format!("--sdk {sdk}")
        );
    }

    #[test]
    fn expand_device_value_with_project_placeholder_is_not_re_expanded() {
        // Documented: values are inserted verbatim and never expanded again, so
        // the order of the values does not matter.
        let device = ("device", "{project}-5554");
        let project = ("project", "app");
        assert_eq!(
            expand("{device}", &[device, project]).unwrap(),
            "{project}-5554"
        );
        assert_eq!(
            expand("{device}", &[project, device]).unwrap(),
            "{project}-5554"
        );
    }

    #[test]
    fn expand_braced_placeholder_is_literal() {
        assert_eq!(
            expand("{{device}} {device}", &[("device", "x")]).unwrap(),
            "{device} x"
        );
    }

    #[test]
    fn expand_unclosed_placeholder_is_error() {
        let error = expand("{name", &[("name", "x")]).unwrap_err();
        assert!(error.contains("unclosed"), "error was: {error}");
    }

    #[test]
    fn expand_empty_command() {
        assert_eq!(expand("", &[]).unwrap(), "");
    }

    #[test]
    fn parts_splits_and_expands_each_argument() {
        let (program, args) =
            parts("flutter run -d {device}", &[("device", "emulator 5554")]).unwrap();
        assert_eq!(program, "flutter");
        assert_eq!(args, vec!["run", "-d", "emulator 5554"]);

        assert_eq!(parts("", &[]).unwrap_err(), "The plugin command is empty.");
        assert!(parts("run {file}", &[]).unwrap_err().contains("{file}"));
    }

    #[test]
    fn placeholders_sorted_and_deduped() {
        assert_eq!(
            placeholders("{b} {a} {b}"),
            vec!["a".to_string(), "b".to_string()]
        );
    }

    #[test]
    fn placeholders_ignores_literal_braces() {
        assert_eq!(
            placeholders("{{device}} {device}"),
            vec!["device".to_string()]
        );
        assert!(placeholders("").is_empty());
    }

    #[test]
    fn parts_expands_each_argument_and_keeps_spaced_values_whole() {
        let (program, args) = parts("flutter run -d {device}", &[("device", "Pixel 7")]).unwrap();
        assert_eq!(program, "flutter");
        assert_eq!(args, vec!["run", "-d", "Pixel 7"]);
        assert!(parts("", &[]).unwrap_err().contains("empty"));
    }

    #[test]
    fn parts_keeps_empty_value_argument() {
        let (program, args) = parts("flutter run -d {device}", &[("device", "")]).unwrap();
        assert_eq!(program, "flutter");
        assert_eq!(args, vec!["run", "-d", ""]);
    }

    #[test]
    fn parts_keeps_windows_path_with_spaces_whole() {
        let sdk = r"C:\Program Files\Android\Sdk";
        let (program, args) = parts("run --sdk {sdk}", &[("sdk", sdk)]).unwrap();
        assert_eq!(program, "run");
        assert_eq!(args, vec!["--sdk", sdk]);
    }

    #[test]
    fn from_manifest_prefixes_plugin_and_keeps_order() {
        let source = manifest(
            "dart-flutter",
            vec![
                run_entry(
                    "flutter",
                    "Flutter Run",
                    "flutter run -d {device}",
                    &["device"],
                ),
                run_entry("test", "Flutter Test", "flutter test", &[]),
            ],
            vec![
                template_entry("flutter_app", "Flutter App", "flutter create {name}"),
                template_entry(
                    "flutter_pkg",
                    "Flutter Package",
                    "flutter create --template=package {name}",
                ),
            ],
        );

        let (configs, templates) = from_manifest(&source);

        assert_eq!(configs.len(), 2);
        assert_eq!(configs[0].plugin, "dart-flutter");
        assert_eq!(configs[0].key, "flutter");
        assert_eq!(configs[0].label, "Flutter Run");
        assert_eq!(configs[0].requires, vec!["device".to_string()]);
        assert_eq!(configs[1].key, "test");

        assert_eq!(templates.len(), 2);
        assert_eq!(templates[0].plugin, "dart-flutter");
        assert_eq!(templates[0].key, "flutter_app");
        assert_eq!(templates[1].key, "flutter_pkg");
    }

    #[test]
    fn from_manifest_keeps_empty_template() {
        let source = manifest("empty-plugin", Vec::new(), vec![template_entry("", "", "")]);

        let (configs, templates) = from_manifest(&source);

        assert!(configs.is_empty());
        assert_eq!(templates.len(), 1);
        assert_eq!(templates[0].plugin, "empty-plugin");
        assert_eq!(templates[0].key, "");
        assert_eq!(templates[0].label, "");
        assert_eq!(templates[0].command, "");
    }

    #[test]
    fn manifest_with_no_runs() {
        let source = manifest("no-runs", Vec::new(), Vec::new());

        let (configs, templates) = from_manifest(&source);

        assert!(configs.is_empty());
        assert!(templates.is_empty());
        assert_eq!(
            summary(&configs, &templates),
            "0 run configurations, 0 templates"
        );
    }

    #[test]
    fn device_required_checks_every_requirement() {
        assert!(device_required(&config(&["device"])));
        assert!(device_required(&config(&["adb", "device"])));
        assert!(!device_required(&config(&["adb"])));
        assert!(!device_required(&config(&[])));
    }

    #[test]
    fn summary_text() {
        let configs = vec![config(&["device"]), config(&[])];
        let templates = vec![Template {
            plugin: "dart-flutter".to_string(),
            key: "flutter_app".to_string(),
            label: "Flutter App".to_string(),
            command: "flutter create {name}".to_string(),
        }];

        assert_eq!(
            summary(&configs, &templates),
            "2 run configurations, 1 template"
        );
        assert_eq!(
            summary(&configs[..1], &templates),
            "1 run configuration, 1 template"
        );
        assert_eq!(summary(&[], &[]), "0 run configurations, 0 templates");
    }

    #[test]
    fn dart_flutter_fixture_run_config_and_template() {
        let source = dart_flutter_fixture();
        let (configs, templates) = from_manifest(&source);

        assert_eq!(configs.len(), 1);
        let run = &configs[0];
        assert_eq!(run.plugin, "dart-flutter");
        assert_eq!(run.key, "flutter");
        assert_eq!(run.label, "Flutter Run");
        assert_eq!(run.command, "flutter run -d {device}");
        assert_eq!(run.requires, vec!["device".to_string()]);
        assert!(device_required(run));

        assert_eq!(templates.len(), 1);
        let template = &templates[0];
        assert_eq!(template.plugin, "dart-flutter");
        assert_eq!(template.key, "flutter_app");
        assert_eq!(template.label, "Flutter App");
        assert_eq!(template.command, "flutter create --org {org} {name}");
    }

    #[test]
    fn dart_flutter_fixture_expands_device_and_lists_placeholders() {
        let source = dart_flutter_fixture();
        let (configs, templates) = from_manifest(&source);

        let run = &configs[0];
        assert_eq!(placeholders(&run.command), vec!["device".to_string()]);
        assert_eq!(
            expand(&run.command, &[("device", "dea7de7b7d29")]).unwrap(),
            "flutter run -d dea7de7b7d29"
        );

        let template = &templates[0];
        assert_eq!(
            placeholders(&template.command),
            vec!["name".to_string(), "org".to_string()]
        );
    }

    #[test]
    fn language_fixture_run_commands_expand_windows_project_path() {
        let project = r"C:\work dir\app";
        let cases: [(&str, &str, Vec<String>); 3] = [
            ("gopls", "go", vec!["run".to_string(), project.to_string()]),
            (
                "clangd",
                "cmake",
                vec!["--build".to_string(), project.to_string()],
            ),
            (
                "rust-analyzer",
                "cargo",
                vec![
                    "run".to_string(),
                    "--manifest-path".to_string(),
                    format!("{project}/Cargo.toml"),
                ],
            ),
        ];

        for (name, program, args) in cases {
            let (configs, _) = from_manifest(&plugin_fixture(name));
            assert_eq!(configs.len(), 1, "{name}");
            let run = &configs[0];

            assert_eq!(
                placeholders(&run.command),
                vec!["project".to_string()],
                "{name}"
            );
            assert_eq!(
                expand(&run.command, &[("project", project)]).unwrap(),
                format!("{program} {}", args.join(" ")),
                "{name}"
            );
            let (got_program, got_args) = parts(&run.command, &[("project", project)]).unwrap();
            assert_eq!(got_program, program, "{name}");
            assert_eq!(got_args, args, "{name}");
        }
    }

    #[test]
    fn device_expands_in_non_dart_config() {
        // `{device}` is a generic placeholder: any plugin can use it, not only
        // the Dart & Flutter manifest.
        let run = RunConfig {
            plugin: "android-tools".to_string(),
            key: "install".to_string(),
            label: "Install on Device".to_string(),
            command: "adb -s {device} install {project}/app.apk".to_string(),
            requires: vec!["device".to_string()],
        };
        let values = [("device", "emulator-5554"), ("project", r"C:\work dir\app")];

        assert!(device_required(&run));
        assert_eq!(
            expand(&run.command, &values).unwrap(),
            r"adb -s emulator-5554 install C:\work dir\app/app.apk"
        );
        let (program, args) = parts(&run.command, &values).unwrap();
        assert_eq!(program, "adb");
        assert_eq!(
            args,
            vec!["-s", "emulator-5554", "install", r"C:\work dir\app/app.apk"]
        );
    }

    #[test]
    fn missing_project_value_errors_name_placeholder() {
        for name in ["gopls", "clangd", "rust-analyzer"] {
            let (configs, _) = from_manifest(&plugin_fixture(name));
            let run = &configs[0];

            let error = expand(&run.command, &[]).unwrap_err();
            assert!(error.contains("project"), "{name}: {error}");
            assert_eq!(error, "unknown placeholder '{project}'", "{name}");

            let error = parts(&run.command, &[]).unwrap_err();
            assert_eq!(error, "unknown placeholder '{project}'", "{name}");
        }
    }

    #[test]
    fn vm_service_uri_is_taken_from_the_run_log() {
        let log = "Launching lib\\main.dart on Redmi 6A in debug mode...\r\n\
                   A Dart VM Service on Redmi 6A is available at: http://127.0.0.1:51234/AbCdef=/\r\n\
                   The Flutter DevTools debugger is available at: http://127.0.0.1:51234/AbCdef=/devtools/?uri=ws\r\n";
        assert_eq!(
            vm_service_from_log(log).as_deref(),
            Some("http://127.0.0.1:51234/AbCdef=/")
        );
        assert_eq!(vm_service_from_log("no service here"), None);
        // A non-loopback service URI is refused: it is not reachable locally.
        let remote = "A Dart VM Service is available at: http://10.0.0.5:51234/AbC=/\n";
        assert_eq!(vm_service_from_log(remote), None);
    }

    #[test]
    fn tool_windows_are_collected_from_the_manifest() {
        let manifest = crate::pluginmanifest::parse(
            "id = \"p\"\napi = 305\n\
             [contributes.toolwindows.devtools]\nlabel = \"DevTools\"\n\
             command = \"dart devtools {vm_service}\"\nrequires = [\"vm_service\"]\n",
        )
        .unwrap();
        let windows = tool_windows(&manifest);
        assert_eq!(windows.len(), 1);
        assert_eq!(windows[0].plugin, "p");
        assert_eq!(windows[0].key, "devtools");
        assert!(tool_window_requires(&windows[0], "vm_service"));
        assert!(!tool_window_requires(&windows[0], "device"));
    }
}
