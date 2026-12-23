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

    /// Register a manifest's contributions.
    ///
    /// The first plugin to claim a language keeps its server: a later plugin
    /// cannot silently replace one that already works.
    pub fn add_manifest(&mut self, manifest: &Manifest) {
        self.plugins.push(manifest.id.clone());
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
fn api_compatible(api: u32) -> bool {
    api / API_MAJOR == HOST_PLUGIN_API / API_MAJOR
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
}
