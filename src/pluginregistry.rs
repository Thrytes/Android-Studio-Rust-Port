//! Plugin contribution registry (plugin system plan, milestone M1).
//!
//! A plugin is a folder with a `plugin.toml` manifest. The registry reads the
//! installed folders, keeps the ones that are enabled and built for this
//! host's API and resolves their contributions into plain data the rest of
//! the IDE can use - language servers ([`ServerSpec`]) and project templates
//! ([`crate::pluginrun::Template`]). No plugin code runs here: every
//! contribution is a process description.

use std::fs;
use std::path::{Path, PathBuf};

use crate::pluginlifecycle::HOST_PLUGIN_API;
use crate::pluginmanifest::{self, Manifest};

/// One language server contributed by a plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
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

/// One hand-written grammar contributed by a plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginGrammar {
    /// Id of the plugin that contributed the grammar.
    pub plugin: String,
    /// Language key/extension the grammar applies to.
    pub language: String,
    /// Words coloured as keywords.
    pub keywords: Vec<String>,
    /// Comment style code (see `highlight::CommentStyle`): 0 slash, 1 hash,
    /// 2 dash.
    pub comment: u8,
}

/// One user-editable setting contributed by a plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginSetting {
    /// Id of the plugin that contributed the setting.
    pub plugin: String,
    /// Key from the table header.
    pub key: String,
    /// Label shown in the Plugins dialog.
    pub label: String,
    /// Value kind; decides the editor widget.
    pub kind: crate::pluginmanifest::SettingKind,
    /// Default value before the user overrides it.
    pub default: String,
    /// Allowed values for a `choice` kind.
    pub options: Vec<String>,
}

/// One theme contributed by a plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginTheme {
    pub plugin: String,
    pub key: String,
    pub label: String,
    pub mode: String,
    pub file: String,
    pub accent: String,
    pub background: String,
    pub panel: String,
    pub text: String,
}

/// One icon pack contributed by a plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginIconPack {
    pub plugin: String,
    pub key: String,
    pub label: String,
    pub style: String,
    pub path: String,
}

/// One formatter contributed by a plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginFormatter {
    pub plugin: String,
    pub language: String,
    pub label: String,
    pub command: String,
    pub args: Vec<String>,
    pub extensions: Vec<String>,
}

/// Resolved plugin contributions for the host.
#[derive(Debug, Clone, Default)]
pub struct Registry {
    /// Language servers, one per language.
    pub servers: Vec<ServerSpec>,
    /// Debug adapters, one per language.
    pub dap: Vec<ServerSpec>,
    /// Run configurations contributed by accepted plugins.
    pub runs: Vec<crate::pluginrun::RunConfig>,
    /// Project templates contributed by accepted plugins.
    pub templates: Vec<crate::pluginrun::Template>,
    /// Tool windows contributed by accepted plugins.
    pub toolwindows: Vec<crate::pluginrun::ToolWindow>,
    /// File extension to language id pairs contributed by accepted plugins.
    pub filetypes: Vec<(String, String)>,
    /// User-editable settings contributed by accepted plugins.
    pub settings: Vec<PluginSetting>,
    /// Named commands contributed by accepted plugins.
    pub commands: Vec<crate::pluginrun::PluginCommand>,
    /// Hand-written grammar tables contributed by accepted plugins.
    pub grammars: Vec<PluginGrammar>,
    /// Themes contributed by accepted plugins.
    pub themes: Vec<PluginTheme>,
    /// Icon packs contributed by accepted plugins.
    pub icons: Vec<PluginIconPack>,
    /// Formatters contributed by accepted plugins.
    pub formatters: Vec<PluginFormatter>,
    /// Declared permissions per plugin id (`spawn`, `project-read`, ...).
    pub capabilities: Vec<(String, Vec<String>)>,
    /// Ids of the plugins whose manifests were accepted.
    pub plugins: Vec<String>,
    /// Problems met while loading; they never abort the scan.
    pub errors: Vec<String>,
}

/// The API number is `major * 100 + minor` (see `pluginlifecycle`), so two
/// numbers are compatible when they agree on the major line.
const API_MAJOR: u32 = 100;

impl Registry {
    /// An empty registry.
    pub fn new() -> Registry {
        Registry::default()
    }

    /// Load every plugin folder directly under `dir`.
    ///
    /// A folder is a plugin when it contains `plugin.toml`. A `disabled`
    /// marker file, an API line other than the host's or an already loaded id
    /// skips the folder; a manifest that fails to parse is recorded in
    /// [`Registry::errors`] and the scan continues. Returns how many plugins
    /// were loaded.
    pub fn load_dir(&mut self, dir: &Path) -> usize {
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(error) => {
                self.errors.push(format!("{}: {}", dir.display(), error));
                return 0;
            }
        };

        let mut dirs: Vec<PathBuf> = Vec::new();
        for entry in entries {
            match entry {
                Ok(entry) => {
                    let path = entry.path();
                    if path.is_dir() && path.join("plugin.toml").is_file() {
                        dirs.push(path);
                    }
                }
                Err(error) => self.errors.push(error.to_string()),
            }
        }
        // Sorted so which plugin wins a language does not depend on the
        // filesystem's directory order.
        dirs.sort();

        let mut loaded = 0;
        for path in dirs {
            if path.join("disabled").exists() {
                continue;
            }

            let manifest_path = path.join("plugin.toml");
            let text = match fs::read_to_string(&manifest_path) {
                Ok(text) => text,
                Err(error) => {
                    self.errors
                        .push(format!("{}: {}", manifest_path.display(), error));
                    continue;
                }
            };
            let manifest = match pluginmanifest::parse(&text) {
                Ok(manifest) => manifest,
                Err(error) => {
                    self.errors
                        .push(format!("{}: {}", manifest_path.display(), error));
                    continue;
                }
            };

            if !api_compatible(manifest.api) {
                continue;
            }
            if self.plugins.contains(&manifest.id) {
                continue;
            }

            self.add_manifest(&manifest);
            loaded += 1;
        }
        loaded
    }

    /// Reload every plugin folder directly under `dir`, replacing the
    /// contributions loaded before.
    ///
    /// Manifest-derived state - language servers, debug adapters, run
    /// configurations, templates, tool windows, filetypes, plugin ids and errors - is
    /// cleared first, then [`Registry::load_dir`] scans the folder again.
    /// Debug adapters registered through [`Registry::add_dap`] carry the
    /// `host` plugin id and are kept across the reload, so a host adapter
    /// still wins its language over a plugin contributing the same one.
    /// Filetypes have no host entries, so they are always rebuilt.
    ///
    /// A manifest that fails to parse behaves as documented on
    /// [`Registry::load_dir`]: the problem goes to [`Registry::errors`] and
    /// the reload continues. Only an unreadable `dir` returns `Err` (also
    /// recorded in `errors`); in that case the previous contributions are
    /// kept, so a bad path cannot empty a working registry.
    pub fn reload_from_dir(&mut self, dir: &Path) -> Result<(), String> {
        if let Err(error) = fs::read_dir(dir) {
            let message = format!("{}: {}", dir.display(), error);
            self.errors.push(message.clone());
            return Err(message);
        }

        let host_adapters: Vec<ServerSpec> = self
            .dap
            .iter()
            .filter(|adapter| adapter.plugin == "host")
            .cloned()
            .collect();

        self.servers.clear();
        self.dap = host_adapters;
        self.runs.clear();
        self.templates.clear();
        self.toolwindows.clear();
        self.filetypes.clear();
        self.settings.clear();
        self.commands.clear();
        self.grammars.clear();
        self.themes.clear();
        self.icons.clear();
        self.formatters.clear();
        self.capabilities.clear();
        self.plugins.clear();
        self.errors.clear();

        self.load_dir(dir);
        Ok(())
    }

    /// Register a manifest's contributions.
    ///
    /// The first plugin to claim a language keeps its server: a later plugin
    /// cannot silently replace one that already works.
    pub fn add_manifest(&mut self, manifest: &Manifest) {
        self.plugins.push(manifest.id.clone());
        self.capabilities
            .push((manifest.id.clone(), manifest.capabilities.clone()));
        for lsp in &manifest.lsp {
            if self.lsp_for(&lsp.language).is_some() {
                continue;
            }
            self.servers.push(ServerSpec {
                language: lsp.language.clone(),
                command: lsp.command.clone(),
                args: lsp.args.clone(),
                plugin: manifest.id.clone(),
            });
        }
        for dap in &manifest.dap {
            if self.dap_for(&dap.language).is_some() {
                continue;
            }
            self.dap.push(ServerSpec {
                language: dap.language.clone(),
                command: dap.command.clone(),
                args: dap.args.clone(),
                plugin: manifest.id.clone(),
            });
        }
        let (runs, templates) = crate::pluginrun::from_manifest(manifest);
        self.runs.extend(runs);
        self.templates.extend(templates);
        self.toolwindows
            .extend(crate::pluginrun::tool_windows(manifest));
        self.filetypes.extend(manifest.filetypes.iter().cloned());
        self.settings
            .extend(manifest.settings.iter().map(|setting| PluginSetting {
                plugin: manifest.id.clone(),
                key: setting.key.clone(),
                label: setting.label.clone(),
                kind: setting.kind,
                default: setting.default.clone(),
                options: setting.options.clone(),
            }));
        self.commands.extend(crate::pluginrun::commands(manifest));
        self.grammars
            .extend(manifest.grammars.iter().map(|grammar| PluginGrammar {
                plugin: manifest.id.clone(),
                language: grammar.language.clone(),
                keywords: grammar.keywords.clone(),
                comment: grammar.comment.code(),
            }));
        self.themes
            .extend(manifest.themes.iter().map(|theme| PluginTheme {
                plugin: manifest.id.clone(),
                key: theme.key.clone(),
                label: theme.label.clone(),
                mode: theme.mode.clone(),
                file: theme.file.clone(),
                accent: theme.accent.clone(),
                background: theme.background.clone(),
                panel: theme.panel.clone(),
                text: theme.text.clone(),
            }));
        self.icons
            .extend(manifest.icons.iter().map(|icon| PluginIconPack {
                plugin: manifest.id.clone(),
                key: icon.key.clone(),
                label: icon.label.clone(),
                style: icon.style.clone(),
                path: icon.path.clone(),
            }));
        self.formatters
            .extend(manifest.formatters.iter().map(|fmt| PluginFormatter {
                plugin: manifest.id.clone(),
                language: fmt.language.clone(),
                label: fmt.label.clone(),
                command: fmt.command.clone(),
                args: fmt.args.clone(),
                extensions: fmt.extensions.clone(),
            }));
    }

    /// Themes contributed by accepted plugins.
    pub fn themes(&self) -> &[PluginTheme] {
        &self.themes
    }

    /// Icon packs contributed by accepted plugins.
    pub fn icons(&self) -> &[PluginIconPack] {
        &self.icons
    }

    /// Formatters contributed by accepted plugins.
    pub fn formatters(&self) -> &[PluginFormatter] {
        &self.formatters
    }

    /// Named commands contributed by accepted plugins.
    pub fn commands(&self) -> &[crate::pluginrun::PluginCommand] {
        &self.commands
    }

    /// The named command contributed under `key`, if any.
    pub fn command(&self, key: &str) -> Option<&crate::pluginrun::PluginCommand> {
        self.commands.iter().find(|command| command.key == key)
    }

    /// Hand-written grammar tables contributed by accepted plugins.
    pub fn grammars(&self) -> &[PluginGrammar] {
        &self.grammars
    }

    /// Permissions a plugin declared, e.g. `["spawn", "project-read"]`.
    pub fn capabilities_of(&self, plugin: &str) -> &[String] {
        self.capabilities
            .iter()
            .find(|(id, _)| id == plugin)
            .map(|(_, capabilities)| capabilities.as_slice())
            .unwrap_or(&[])
    }

    /// Record permissions for a plugin registered outside a manifest (host
    /// adapters, tests). An existing entry is replaced.
    pub fn add_capabilities(&mut self, plugin: &str, capabilities: &[&str]) {
        let capabilities: Vec<String> = capabilities.iter().map(|c| (*c).to_string()).collect();
        if let Some((_, existing)) = self.capabilities.iter_mut().find(|(id, _)| id == plugin) {
            *existing = capabilities;
        } else {
            self.capabilities.push((plugin.to_string(), capabilities));
        }
    }

    /// All settings contributed by accepted plugins.
    pub fn settings(&self) -> &[PluginSetting] {
        &self.settings
    }

    /// Settings contributed by `plugin`, in manifest order.
    pub fn settings_for(&self, plugin: &str) -> Vec<&PluginSetting> {
        self.settings
            .iter()
            .filter(|setting| setting.plugin == plugin)
            .collect()
    }

    /// The tool window contributed under `key`, if any.
    pub fn tool_window(&self, key: &str) -> Option<&crate::pluginrun::ToolWindow> {
        self.toolwindows.iter().find(|window| window.key == key)
    }

    /// The debug adapter registered for `language`, if any.
    pub fn dap_for(&self, language: &str) -> Option<&ServerSpec> {
        self.dap.iter().find(|adapter| adapter.language == language)
    }

    /// Register a debug adapter directly (tests and programmatic setup).
    ///
    /// Like the manifest path the first adapter for a language wins.
    pub fn add_dap(&mut self, language: &str, command: &str, args: &[&str]) {
        if self.dap_for(language).is_some() {
            return;
        }
        self.dap.push(ServerSpec {
            language: language.to_string(),
            command: command.to_string(),
            args: args.iter().map(|arg| arg.to_string()).collect(),
            plugin: "host".to_string(),
        });
    }

    /// The server registered for `language`, if any.
    pub fn lsp_for(&self, language: &str) -> Option<&ServerSpec> {
        self.servers
            .iter()
            .find(|server| server.language == language)
    }

    /// All registered language servers.
    pub fn servers(&self) -> &[ServerSpec] {
        &self.servers
    }

    /// Ids of the loaded plugins.
    pub fn plugins(&self) -> &[String] {
        &self.plugins
    }

    /// Problems recorded while loading.
    pub fn errors(&self) -> &[String] {
        &self.errors
    }

    /// One-line state, e.g. `2 plugin(s), 3 server(s), 0 error(s)`.
    pub fn summary(&self) -> String {
        format!(
            "{} plugin(s), {} server(s), {} error(s)",
            self.plugins.len(),
            self.servers.len(),
            self.errors.len()
        )
    }
}

/// Whether a plugin built for `api` can run on this host.
///
/// Same rule as [`crate::pluginmanifest::compatible`]: the same API major
/// line and an API at most [`HOST_PLUGIN_API`].
fn api_compatible(api: u32) -> bool {
    api <= HOST_PLUGIN_API && api / API_MAJOR == HOST_PLUGIN_API / API_MAJOR
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "opencode-pluginregistry-{}-{}",
            std::process::id(),
            name
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_plugin(root: &Path, folder: &str, text: &str) -> PathBuf {
        let dir = root.join(folder);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("plugin.toml"), text).unwrap();
        dir
    }

    fn manifest_text(id: &str, api: u32, language: &str, command: &str) -> String {
        format!(
            "id = \"{id}\"\n\
             name = \"{id}\"\n\
             version = \"0.1.0\"\n\
             api = {api}\n\
             capabilities = [\"spawn\"]\n\
             \n\
             [contributes.lsp.{language}]\n\
             command = \"{command}\"\n\
             args = [\"language-server\"]\n"
        )
    }

    fn lsp_manifest(id: &str, language: &str, command: &str) -> Manifest {
        crate::pluginmanifest::parse(&manifest_text(id, HOST_PLUGIN_API, language, command))
            .unwrap()
    }

    /// Copy the checked-in `fixtures/plugins/<name>/plugin.toml` into a
    /// scratch plugins dir, like a user-installed plugin folder.
    fn copy_fixture_plugin(root: &Path, name: &str) -> PathBuf {
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("fixtures/plugins")
            .join(name)
            .join("plugin.toml");
        let dir = root.join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::copy(source, dir.join("plugin.toml")).unwrap();
        dir
    }

    #[test]
    fn loads_a_valid_plugin() {
        let root = scratch("valid");
        write_plugin(
            &root,
            "dart-flutter",
            &manifest_text("dart-flutter", HOST_PLUGIN_API, "dart", "dart"),
        );

        let mut registry = Registry::new();
        assert_eq!(registry.load_dir(&root), 1);
        assert_eq!(registry.plugins().len(), 1);
        assert_eq!(registry.plugins()[0], "dart-flutter");

        let server = registry.lsp_for("dart").unwrap();
        assert_eq!(server.command, "dart");
        assert_eq!(server.args, vec!["language-server".to_string()]);
        assert_eq!(server.plugin, "dart-flutter");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn disabled_marker_skips_the_plugin() {
        let root = scratch("disabled");
        let dir = write_plugin(
            &root,
            "dart-flutter",
            &manifest_text("dart-flutter", HOST_PLUGIN_API, "dart", "dart"),
        );
        fs::write(dir.join("disabled"), "").unwrap();

        let mut registry = Registry::new();
        assert_eq!(registry.load_dir(&root), 0);
        assert!(registry.plugins().is_empty());
        assert!(registry.servers().is_empty());
        assert!(registry.errors().is_empty(), "{:?}", registry.errors());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn incompatible_api_is_skipped() {
        let root = scratch("incompatible");
        write_plugin(
            &root,
            "future",
            &manifest_text(
                "future",
                (HOST_PLUGIN_API / API_MAJOR + 1) * API_MAJOR,
                "dart",
                "dart",
            ),
        );

        let mut registry = Registry::new();
        assert_eq!(registry.load_dir(&root), 0);
        assert!(registry.plugins().is_empty());
        assert!(registry.lsp_for("dart").is_none());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn duplicate_id_is_loaded_once() {
        let root = scratch("duplicate");
        write_plugin(
            &root,
            "a-first",
            &manifest_text("dup", HOST_PLUGIN_API, "dart", "first"),
        );
        write_plugin(
            &root,
            "z-second",
            &manifest_text("dup", HOST_PLUGIN_API, "dart", "second"),
        );

        let mut registry = Registry::new();
        assert_eq!(registry.load_dir(&root), 1);
        assert_eq!(registry.plugins().len(), 1);
        // Folders load in sorted order, so the "a-first" folder wins.
        assert_eq!(registry.lsp_for("dart").unwrap().command, "first");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn parse_error_is_recorded_without_stopping() {
        let root = scratch("parse-error");
        write_plugin(&root, "broken", "id = \"broken\"\nthis is not a manifest\n");
        write_plugin(
            &root,
            "good",
            &manifest_text("good", HOST_PLUGIN_API, "dart", "dart"),
        );

        let mut registry = Registry::new();
        assert_eq!(registry.load_dir(&root), 1);
        assert_eq!(registry.plugins().len(), 1);
        assert_eq!(registry.plugins()[0], "good");
        assert_eq!(registry.errors().len(), 1);
        assert!(
            registry.errors()[0].contains("broken"),
            "{:?}",
            registry.errors()
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn lsp_for_first_plugin_wins() {
        let mut registry = Registry::new();
        registry.add_manifest(&lsp_manifest("one", "dart", "dart-one"));
        registry.add_manifest(&lsp_manifest("two", "dart", "dart-two"));

        assert_eq!(registry.servers().len(), 1);
        assert_eq!(registry.plugins().len(), 2);
        let server = registry.lsp_for("dart").unwrap();
        assert_eq!(server.command, "dart-one");
        assert_eq!(server.plugin, "one");
    }

    #[test]
    fn unknown_language_has_no_server() {
        let mut registry = Registry::new();
        registry.add_manifest(&lsp_manifest("dart-flutter", "dart", "dart"));
        assert!(registry.lsp_for("kotlin").is_none());
    }

    #[test]
    fn summary_reports_counts() {
        let mut registry = Registry::new();
        assert_eq!(registry.summary(), "0 plugin(s), 0 server(s), 0 error(s)");

        registry.add_manifest(&lsp_manifest("dart-flutter", "dart", "dart"));
        registry.add_manifest(&lsp_manifest("python", "python", "pylsp"));
        assert_eq!(registry.summary(), "2 plugin(s), 2 server(s), 0 error(s)");
    }

    #[test]
    fn empty_dir_loads_nothing() {
        let root = scratch("empty");
        let mut registry = Registry::new();
        assert_eq!(registry.load_dir(&root), 0);
        assert!(registry.plugins().is_empty());
        assert!(registry.errors().is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn add_manifest_registers_lsp_servers() {
        let text = "id = \"multi\"\n\
                    name = \"Multi\"\n\
                    version = \"1.0.0\"\n\
                    api = 305\n\
                    capabilities = [\"spawn\"]\n\
                    \n\
                    [contributes.lsp.dart]\n\
                    command = \"dart\"\n\
                    args = [\"language-server\", \"--protocol=lsp\"]\n\
                    \n\
                    [contributes.lsp.kotlin]\n\
                    command = \"kotlin-ls\"\n\
                    args = []\n";
        let manifest = crate::pluginmanifest::parse(text).unwrap();

        let mut registry = Registry::new();
        registry.add_manifest(&manifest);

        assert_eq!(registry.plugins(), &["multi".to_string()]);
        assert_eq!(registry.servers().len(), 2);
        let dart = registry.lsp_for("dart").unwrap();
        assert_eq!(dart.command, "dart");
        assert_eq!(
            dart.args,
            vec!["language-server".to_string(), "--protocol=lsp".to_string()]
        );
        assert_eq!(registry.lsp_for("kotlin").unwrap().command, "kotlin-ls");
    }

    #[test]
    fn missing_dir_records_an_error() {
        let root = scratch("missing");
        let mut registry = Registry::new();
        assert_eq!(registry.load_dir(&root.join("does-not-exist")), 0);
        assert_eq!(registry.errors().len(), 1);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn folders_without_a_manifest_are_ignored() {
        let root = scratch("no-manifest");
        fs::create_dir_all(root.join("assets")).unwrap();
        fs::write(root.join("notes.txt"), "hello").unwrap();

        let mut registry = Registry::new();
        assert_eq!(registry.load_dir(&root), 0);
        assert!(registry.plugins().is_empty());
        assert!(registry.errors().is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn loads_the_dart_fixture_end_to_end() {
        let root = scratch("dart-fixture");
        copy_fixture_plugin(&root, "dart-flutter");

        let mut registry = Registry::new();
        assert_eq!(registry.load_dir(&root), 1);
        assert_eq!(registry.plugins(), &["dart-flutter".to_string()]);
        assert_eq!(registry.summary(), "1 plugin(s), 1 server(s), 0 error(s)");

        let lsp = registry.lsp_for("dart").expect("dart language server");
        assert_eq!(lsp.command, "dart");
        assert_eq!(
            lsp.args,
            vec!["language-server".to_string(), "--protocol=lsp".to_string()]
        );
        assert_eq!(lsp.plugin, "dart-flutter");

        let dap = registry.dap_for("dart").expect("dart debug adapter");
        assert_eq!(dap.command, "flutter");
        assert_eq!(dap.args, vec!["debug-adapter".to_string()]);
        assert_eq!(dap.plugin, "dart-flutter");

        assert_eq!(registry.templates.len(), 1);
        assert_eq!(registry.templates[0].key, "flutter_app");
        assert_eq!(registry.templates[0].label, "Flutter App");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn loads_the_python_fixture_and_skips_a_disabled_plugin() {
        let root = scratch("python-fixture");
        copy_fixture_plugin(&root, "python-lsp");
        let disabled = copy_fixture_plugin(&root, "dart-flutter");
        fs::write(disabled.join("disabled"), "").unwrap();

        let mut registry = Registry::new();
        assert_eq!(registry.load_dir(&root), 1);
        assert_eq!(registry.plugins(), &["python-lsp".to_string()]);
        assert_eq!(registry.summary(), "1 plugin(s), 1 server(s), 0 error(s)");

        let server = registry.lsp_for("python").expect("python language server");
        assert_eq!(server.command, "pyright-langserver");
        assert_eq!(server.args, vec!["--stdio".to_string()]);
        assert_eq!(server.plugin, "python-lsp");

        assert!(
            registry.lsp_for("dart").is_none(),
            "disabled plugin must not load"
        );
        assert!(
            registry.dap_for("dart").is_none(),
            "disabled plugin must not load"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn first_plugin_wins_each_kind_but_later_plugins_still_contribute_others() {
        let first = crate::pluginmanifest::parse(
            "id = \"first\"\n\
             api = 305\n\
             [contributes.lsp.dart]\n\
             command = \"dart-first\"\n\
             [contributes.dap.dart]\n\
             command = \"flutter-first\"\n\
             [contributes.run.flutter]\n\
             command = \"first run\"\n",
        )
        .unwrap();
        let second = crate::pluginmanifest::parse(
            "id = \"second\"\n\
             api = 305\n\
             [contributes.lsp.dart]\n\
             command = \"dart-second\"\n\
             [contributes.dap.dart]\n\
             command = \"flutter-second\"\n\
             [contributes.run.flutter]\n\
             command = \"second run\"\n\
             [contributes.templates.flutter_app]\n\
             command = \"flutter create\"\n",
        )
        .unwrap();

        let mut registry = Registry::new();
        registry.add_manifest(&first);
        registry.add_manifest(&second);

        assert_eq!(
            registry.plugins(),
            &["first".to_string(), "second".to_string()]
        );
        // One contribution per kind and language: the first plugin keeps dart.
        assert_eq!(registry.servers().len(), 1);
        assert_eq!(registry.lsp_for("dart").unwrap().command, "dart-first");
        assert_eq!(registry.lsp_for("dart").unwrap().plugin, "first");
        assert_eq!(registry.dap_for("dart").unwrap().command, "flutter-first");
        assert_eq!(registry.dap_for("dart").unwrap().plugin, "first");
        // Kinds without a conflict are still collected from every plugin.
        assert_eq!(registry.runs.len(), 2);
        assert_eq!(registry.runs[0].plugin, "first");
        assert_eq!(registry.runs[1].plugin, "second");
        assert_eq!(registry.templates.len(), 1);
        assert_eq!(registry.templates[0].plugin, "second");
    }

    #[test]
    fn disabled_plugin_loses_the_language_to_an_enabled_one() {
        let root = scratch("disabled-competition");
        // `a-disabled` sorts first, so it would claim dart if the marker were
        // ignored.
        let disabled = write_plugin(
            &root,
            "a-disabled",
            &format!(
                "id = \"a-disabled\"\n\
                 api = {HOST_PLUGIN_API}\n\
                 [contributes.lsp.dart]\n\
                 command = \"disabled-dart\"\n\
                 [contributes.run.disabled]\n\
                 command = \"disabled run\"\n\
                 [contributes.templates.disabled]\n\
                 command = \"disabled create\"\n"
            ),
        );
        fs::write(disabled.join("disabled"), "").unwrap();
        write_plugin(
            &root,
            "b-enabled",
            &manifest_text("b-enabled", HOST_PLUGIN_API, "dart", "enabled-dart"),
        );

        let mut registry = Registry::new();
        assert_eq!(registry.load_dir(&root), 1);
        assert_eq!(registry.plugins(), &["b-enabled".to_string()]);
        let server = registry
            .lsp_for("dart")
            .expect("enabled plugin serves dart");
        assert_eq!(server.command, "enabled-dart");
        assert_eq!(server.plugin, "b-enabled");
        // Nothing of the disabled plugin is resolved, not even run entries.
        assert!(registry.runs.is_empty());
        assert!(registry.templates.is_empty());
        assert_eq!(registry.summary(), "1 plugin(s), 1 server(s), 0 error(s)");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn missing_contributions_look_up_empty() {
        let registry = Registry::new();
        assert!(registry.lsp_for("dart").is_none());
        assert!(registry.dap_for("dart").is_none());
        assert!(registry.servers().is_empty());
        assert!(registry.plugins().is_empty());
        assert!(registry.errors().is_empty());
        assert_eq!(registry.summary(), "0 plugin(s), 0 server(s), 0 error(s)");

        let mut registry = Registry::new();
        registry.add_manifest(&lsp_manifest("dart-flutter", "dart", "dart"));
        // A server is not a debug adapter: each kind is looked up on its own.
        assert!(registry.dap_for("dart").is_none());
        assert!(registry.lsp_for("kotlin").is_none());
        assert!(registry.dap_for("kotlin").is_none());
    }

    #[test]
    fn language_ids_route_to_their_own_plugin() {
        let mut registry = Registry::new();
        registry.add_manifest(&lsp_manifest("python-lsp", "python", "pyright-langserver"));
        registry.add_manifest(&lsp_manifest("dart-flutter", "dart", "dart"));
        registry.add_manifest(&lsp_manifest("kotlin-tools", "kotlin.script", "kotlin-ls"));

        assert_eq!(registry.lsp_for("dart").unwrap().plugin, "dart-flutter");
        assert_eq!(registry.lsp_for("python").unwrap().plugin, "python-lsp");
        // A language id may itself contain dots; it must match exactly.
        assert_eq!(
            registry.lsp_for("kotlin.script").unwrap().command,
            "kotlin-ls"
        );
        assert_eq!(
            registry.lsp_for("kotlin.script").unwrap().plugin,
            "kotlin-tools"
        );
        assert!(registry.lsp_for("kotlin").is_none());
        assert_eq!(registry.servers().len(), 3);
    }

    #[test]
    fn resolved_lists_are_ordered_and_deterministic() {
        let root = scratch("ordering");
        // Written in reverse order on purpose: folders are sorted before
        // loading, so the result must not depend on directory order.
        write_plugin(
            &root,
            "z-dart",
            &manifest_text("z-dart", HOST_PLUGIN_API, "dart", "dart"),
        );
        write_plugin(
            &root,
            "a-python",
            &manifest_text("a-python", HOST_PLUGIN_API, "python", "pylsp"),
        );

        let mut first = Registry::new();
        assert_eq!(first.load_dir(&root), 2);
        let mut second = Registry::new();
        assert_eq!(second.load_dir(&root), 2);

        assert_eq!(
            first.plugins(),
            &["a-python".to_string(), "z-dart".to_string()]
        );
        let commands: Vec<&str> = first
            .servers()
            .iter()
            .map(|server| server.command.as_str())
            .collect();
        assert_eq!(commands, vec!["pylsp", "dart"]);
        assert_eq!(first.servers(), second.servers());
        assert_eq!(first.plugins(), second.plugins());

        // Loading the same folder again is a no-op.
        assert_eq!(first.load_dir(&root), 0);
        assert_eq!(first.plugins().len(), 2);
        assert_eq!(first.servers().len(), 2);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn reload_picks_up_a_newly_added_plugin_folder() {
        let root = scratch("reload-added");
        write_plugin(
            &root,
            "dart-flutter",
            &manifest_text("dart-flutter", HOST_PLUGIN_API, "dart", "dart"),
        );

        let mut registry = Registry::new();
        assert_eq!(registry.load_dir(&root), 1);
        assert_eq!(registry.plugins(), &["dart-flutter".to_string()]);
        assert!(registry.lsp_for("python").is_none());

        write_plugin(
            &root,
            "python-lsp",
            &manifest_text("python-lsp", HOST_PLUGIN_API, "python", "pylsp"),
        );
        registry.reload_from_dir(&root).unwrap();

        assert_eq!(
            registry.plugins(),
            &["dart-flutter".to_string(), "python-lsp".to_string()]
        );
        assert_eq!(registry.lsp_for("python").unwrap().command, "pylsp");
        assert!(registry.errors().is_empty(), "{:?}", registry.errors());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn reload_drops_a_removed_plugin_folder() {
        let root = scratch("reload-removed");
        write_plugin(
            &root,
            "a-dart",
            &manifest_text("a-dart", HOST_PLUGIN_API, "dart", "dart"),
        );
        write_plugin(
            &root,
            "b-python",
            &manifest_text("b-python", HOST_PLUGIN_API, "python", "pylsp"),
        );

        let mut registry = Registry::new();
        assert_eq!(registry.load_dir(&root), 2);
        assert!(registry.lsp_for("python").is_some());

        fs::remove_dir_all(root.join("b-python")).unwrap();
        registry.reload_from_dir(&root).unwrap();

        assert_eq!(registry.plugins(), &["a-dart".to_string()]);
        assert!(registry.lsp_for("python").is_none());
        assert_eq!(registry.lsp_for("dart").unwrap().plugin, "a-dart");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn reload_keeps_a_host_added_dap_adapter() {
        let root = scratch("reload-host-dap");
        // The plugin also contributes a kotlin adapter: the host one was
        // registered first, so it must keep winning after the reload.
        write_plugin(
            &root,
            "kotlin-tools",
            "id = \"kotlin-tools\"\n\
             api = 305\n\
             [contributes.dap.kotlin]\n\
             command = \"plugin-kotlin-dap\"\n",
        );

        let mut registry = Registry::new();
        registry.add_dap("kotlin", "kotlin-dap", &["--port", "{port}"]);
        assert_eq!(registry.load_dir(&root), 1);
        registry.reload_from_dir(&root).unwrap();

        let hosted = registry.dap_for("kotlin").expect("host adapter kept");
        assert_eq!(hosted.command, "kotlin-dap");
        assert_eq!(
            hosted.args,
            vec!["--port".to_string(), "{port}".to_string()]
        );
        assert_eq!(hosted.plugin, "host");
        assert_eq!(registry.plugins(), &["kotlin-tools".to_string()]);
        // Manifest-derived adapters are still reloaded for other languages.
        assert_eq!(registry.dap.len(), 1);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn reload_removes_a_plugin_that_gained_a_disabled_marker() {
        let root = scratch("reload-disabled");
        let dir = write_plugin(
            &root,
            "dart-flutter",
            &manifest_text("dart-flutter", HOST_PLUGIN_API, "dart", "dart"),
        );

        let mut registry = Registry::new();
        assert_eq!(registry.load_dir(&root), 1);
        assert!(registry.lsp_for("dart").is_some());

        fs::write(dir.join("disabled"), "").unwrap();
        registry.reload_from_dir(&root).unwrap();

        assert!(registry.plugins().is_empty());
        assert!(registry.servers().is_empty());
        assert!(registry.errors().is_empty(), "{:?}", registry.errors());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn reload_of_a_missing_dir_returns_err_and_keeps_the_previous_plugins() {
        let root = scratch("reload-missing");
        write_plugin(
            &root,
            "dart-flutter",
            &manifest_text("dart-flutter", HOST_PLUGIN_API, "dart", "dart"),
        );

        let mut registry = Registry::new();
        assert_eq!(registry.load_dir(&root), 1);

        let missing = root.join("does-not-exist");
        assert!(registry.reload_from_dir(&missing).is_err());
        // The bad path is reported but the working registry is untouched.
        assert_eq!(registry.plugins(), &["dart-flutter".to_string()]);
        assert_eq!(registry.lsp_for("dart").unwrap().command, "dart");
        assert_eq!(registry.errors().len(), 1);
        assert!(registry.errors()[0].contains("does-not-exist"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn add_manifest_preserves_manifest_and_plugin_order() {
        let multi = crate::pluginmanifest::parse(
            "id = \"multi\"\n\
             api = 305\n\
             [contributes.lsp.dart]\n\
             command = \"dart\"\n\
             [contributes.lsp.kotlin]\n\
             command = \"kotlin-ls\"\n\
             [contributes.run.flutter]\n\
             command = \"flutter run\"\n\
             [contributes.templates.flutter_app]\n\
             command = \"flutter create\"\n",
        )
        .unwrap();
        let python = crate::pluginmanifest::parse(
            "id = \"python\"\n\
             api = 305\n\
             [contributes.lsp.python]\n\
             command = \"pylsp\"\n\
             [contributes.run.python]\n\
             command = \"python {project}/main.py\"\n",
        )
        .unwrap();

        let mut registry = Registry::new();
        registry.add_manifest(&multi);
        registry.add_manifest(&python);

        let languages: Vec<&str> = registry
            .servers()
            .iter()
            .map(|server| server.language.as_str())
            .collect();
        assert_eq!(languages, vec!["dart", "kotlin", "python"]);
        let run_keys: Vec<&str> = registry.runs.iter().map(|run| run.key.as_str()).collect();
        assert_eq!(run_keys, vec!["flutter", "python"]);
        let template_keys: Vec<&str> = registry
            .templates
            .iter()
            .map(|template| template.key.as_str())
            .collect();
        assert_eq!(template_keys, vec!["flutter_app"]);
    }

    #[test]
    fn dap_resolution_first_wins_and_add_dap_registers_a_host_adapter() {
        let manifest = crate::pluginmanifest::parse(
            "id = \"dart-flutter\"\n\
             api = 305\n\
             [contributes.dap.dart]\n\
             command = \"flutter\"\n\
             args = [\"debug-adapter\"]\n",
        )
        .unwrap();
        let later = crate::pluginmanifest::parse(
            "id = \"other\"\n\
             api = 305\n\
             [contributes.dap.dart]\n\
             command = \"other-debugger\"\n",
        )
        .unwrap();

        let mut registry = Registry::new();
        registry.add_manifest(&manifest);
        registry.add_manifest(&later);
        assert_eq!(registry.dap.len(), 1);
        assert_eq!(registry.dap_for("dart").unwrap().command, "flutter");
        assert_eq!(registry.dap_for("dart").unwrap().plugin, "dart-flutter");

        registry.add_dap("kotlin", "kotlin-dap", &["--port", "{port}"]);
        let hosted = registry.dap_for("kotlin").expect("host adapter");
        assert_eq!(hosted.command, "kotlin-dap");
        assert_eq!(
            hosted.args,
            vec!["--port".to_string(), "{port}".to_string()]
        );
        assert_eq!(hosted.plugin, "host");

        // The first adapter for a language is kept.
        registry.add_dap("kotlin", "replacement", &[]);
        assert_eq!(registry.dap_for("kotlin").unwrap().command, "kotlin-dap");
        assert_eq!(registry.dap.len(), 2);
    }

    #[test]
    fn same_major_line_requires_the_api_ceiling() {
        let root = scratch("same-major");
        write_plugin(
            &root,
            "newer-minor",
            &manifest_text("newer-minor", HOST_PLUGIN_API + 1, "dart", "dart"),
        );

        let mut registry = Registry::new();
        assert_eq!(registry.load_dir(&root), 0);
        assert!(registry.lsp_for("dart").is_none());
        let _ = fs::remove_dir_all(&root);

        for (api, expected) in [(304, 0), (305, 1), (306, 0), (405, 0)] {
            let root = scratch(&format!("api-{api}"));
            write_plugin(
                &root,
                "versioned",
                &manifest_text("versioned", api, "dart", "dart"),
            );
            let mut registry = Registry::new();
            assert_eq!(registry.load_dir(&root), expected, "api {api}");
            assert_eq!(
                registry.lsp_for("dart").is_some(),
                expected == 1,
                "api {api}"
            );
            let _ = fs::remove_dir_all(&root);
        }
    }

    #[test]
    fn filetypes_from_every_accepted_plugin_are_registered() {
        let root = scratch("filetypes-two");
        write_plugin(
            &root,
            "a-dart",
            &format!(
                "id = \"a-dart\"\n\
                 api = {HOST_PLUGIN_API}\n\
                 [contributes.filetypes]\n\
                 dart = \"dart\"\n"
            ),
        );
        write_plugin(
            &root,
            "b-python",
            &format!(
                "id = \"b-python\"\n\
                 api = {HOST_PLUGIN_API}\n\
                 [contributes.filetypes]\n\
                 py = \"python\"\n"
            ),
        );

        let mut registry = Registry::new();
        assert_eq!(registry.load_dir(&root), 2);
        assert_eq!(
            registry.filetypes,
            vec![
                ("dart".to_string(), "dart".to_string()),
                ("py".to_string(), "python".to_string()),
            ]
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn disabled_plugin_filetypes_are_absent() {
        let root = scratch("filetypes-disabled");
        let disabled = write_plugin(
            &root,
            "a-disabled",
            &format!(
                "id = \"a-disabled\"\n\
                 api = {HOST_PLUGIN_API}\n\
                 [contributes.filetypes]\n\
                 dart = \"dart\"\n"
            ),
        );
        fs::write(disabled.join("disabled"), "").unwrap();
        write_plugin(
            &root,
            "b-enabled",
            &format!(
                "id = \"b-enabled\"\n\
                 api = {HOST_PLUGIN_API}\n\
                 [contributes.filetypes]\n\
                 py = \"python\"\n"
            ),
        );

        let mut registry = Registry::new();
        assert_eq!(registry.load_dir(&root), 1);
        assert_eq!(
            registry.filetypes,
            vec![("py".to_string(), "python".to_string())]
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn reload_rebuilds_filetypes() {
        let root = scratch("filetypes-reload");
        let dart = write_plugin(
            &root,
            "a-dart",
            &format!(
                "id = \"a-dart\"\n\
                 api = {HOST_PLUGIN_API}\n\
                 [contributes.filetypes]\n\
                 dart = \"dart\"\n"
            ),
        );
        write_plugin(
            &root,
            "b-python",
            &format!(
                "id = \"b-python\"\n\
                 api = {HOST_PLUGIN_API}\n\
                 [contributes.filetypes]\n\
                 py = \"python\"\n"
            ),
        );

        let mut registry = Registry::new();
        assert_eq!(registry.load_dir(&root), 2);
        assert_eq!(registry.filetypes.len(), 2);

        // The python plugin goes away; dart gains an extension.
        fs::remove_dir_all(root.join("b-python")).unwrap();
        fs::write(
            dart.join("plugin.toml"),
            format!(
                "id = \"a-dart\"\n\
                 api = {HOST_PLUGIN_API}\n\
                 [contributes.filetypes]\n\
                 dart = \"dart\"\n\
                 kt = \"kotlin\"\n"
            ),
        )
        .unwrap();
        registry.reload_from_dir(&root).unwrap();

        assert_eq!(
            registry.filetypes,
            vec![
                ("dart".to_string(), "dart".to_string()),
                ("kt".to_string(), "kotlin".to_string()),
            ]
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn settings_are_registered_with_their_plugin_and_rebuilt_on_reload() {
        let root = scratch("settings");
        write_plugin(
            &root,
            "a-settings",
            &format!(
                "id = \"a-settings\"\n\
                 api = {HOST_PLUGIN_API}\n\
                 [contributes.settings.theme]\n\
                 label = \"Theme\"\n\
                 type = \"choice\"\n\
                 default = \"dark\"\n\
                 options = [\"light\", \"dark\"]\n\
                 [contributes.settings.verbose]\n\
                 type = \"bool\"\n\
                 default = \"false\"\n"
            ),
        );

        let mut registry = Registry::new();
        assert_eq!(registry.load_dir(&root), 1);
        assert_eq!(registry.settings.len(), 2);
        let theme = registry.settings_for("a-settings");
        assert_eq!(theme.len(), 2);
        assert_eq!(theme[0].key, "theme");
        assert_eq!(theme[0].label, "Theme");
        assert_eq!(theme[0].kind, crate::pluginmanifest::SettingKind::Choice);
        assert_eq!(theme[0].default, "dark");
        assert_eq!(theme[0].options, vec!["light", "dark"]);
        assert_eq!(theme[1].key, "verbose");
        assert_eq!(theme[1].kind, crate::pluginmanifest::SettingKind::Bool);
        assert!(registry.settings_for("missing").is_empty());

        registry.reload_from_dir(&root).unwrap();
        assert_eq!(registry.settings_for("a-settings").len(), 2);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn commands_and_grammars_are_registered_and_rebuilt_on_reload() {
        let root = scratch("commands-grammars");
        write_plugin(
            &root,
            "a-tools",
            &format!(
                "id = \"a-tools\"\n\
                 api = {HOST_PLUGIN_API}\n\
                 capabilities = [\"spawn\"]\n\
                 [contributes.commands.build]\nlabel = \"Build all\"\ncommand = \"make\"\n\
                 [contributes.grammars.glorn]\n\
                 keywords = [\"wibble\"]\ncomment = \"slash\"\n"
            ),
        );

        let mut registry = Registry::new();
        assert_eq!(registry.load_dir(&root), 1);
        assert_eq!(registry.commands.len(), 1);
        assert_eq!(registry.commands[0].key, "build");
        assert_eq!(registry.commands[0].label, "Build all");
        assert_eq!(registry.commands[0].command, "make");
        assert_eq!(registry.commands[0].plugin, "a-tools");
        assert_eq!(registry.command("build").unwrap().label, "Build all");
        assert!(registry.command("missing").is_none());

        assert_eq!(registry.grammars.len(), 1);
        assert_eq!(registry.grammars[0].language, "glorn");
        assert_eq!(registry.grammars[0].keywords, vec!["wibble"]);
        assert_eq!(registry.grammars[0].comment, 0);
        assert_eq!(registry.grammars[0].plugin, "a-tools");

        registry.reload_from_dir(&root).unwrap();
        assert_eq!(registry.commands.len(), 1);
        assert_eq!(registry.grammars.len(), 1);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn capabilities_are_registered_added_and_cleared_on_reload() {
        let root = scratch("capabilities");
        write_plugin(
            &root,
            "a-tools",
            &format!(
                "id = \"a-tools\"\n\
                 api = {HOST_PLUGIN_API}\n\
                 capabilities = [\"spawn\", \"project-read\"]\n\
                 [contributes.run.demo]\nlabel = \"Demo\"\ncommand = \"echo hi\"\n"
            ),
        );

        let mut registry = Registry::new();
        assert_eq!(registry.load_dir(&root), 1);
        assert_eq!(
            registry.capabilities_of("a-tools"),
            vec!["spawn", "project-read"]
        );
        assert!(registry.capabilities_of("missing").is_empty());

        registry.add_capabilities("a-tools", &["network"]);
        assert_eq!(registry.capabilities_of("a-tools"), vec!["network"]);
        registry.add_capabilities("host", &["spawn"]);
        assert_eq!(registry.capabilities_of("host"), vec!["spawn"]);

        registry.reload_from_dir(&root).unwrap();
        assert_eq!(
            registry.capabilities_of("a-tools"),
            vec!["spawn", "project-read"]
        );
        assert!(registry.capabilities_of("host").is_empty());

        let _ = fs::remove_dir_all(&root);
    }
}
