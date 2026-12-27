//! Integration tests for the plugin system.
//!
//! They drive the public manifest, registry, run-configuration and install
//! APIs with the real fixture manifests under `fixtures/plugins/`. Scratch
//! directories live under the system temp dir exactly like `tests/cli.rs`;
//! nothing here touches the real `%APPDATA%\RustStudio`.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use rstudio::plugininstall;
use rstudio::pluginlifecycle::HOST_PLUGIN_API;
use rstudio::pluginlsp;
use rstudio::pluginmanifest::{self, Manifest};
use rstudio::pluginregistry::Registry;
use rstudio::pluginrun;

static COUNTER: AtomicUsize = AtomicUsize::new(0);

/// Temporary directory removed when it drops.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let path = std::env::temp_dir().join(format!(
            "rstudio-plugins-{}-{}-{name}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Scratch(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// `fixtures/plugins/<name>` in the checkout.
fn fixture_dir(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join("plugins")
        .join(name)
}

/// The raw `plugin.toml` text of a fixture.
fn fixture_text(name: &str) -> String {
    let path = fixture_dir(name).join("plugin.toml");
    fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()))
}

/// A fixture parsed through the public manifest API.
fn fixture_manifest(name: &str) -> Manifest {
    pluginmanifest::parse(&fixture_text(name))
        .unwrap_or_else(|error| panic!("{name} fixture does not parse: {error}"))
}

/// Copy `fixtures/plugins/<name>` into `root/<name>`, like a user-installed
/// plugin folder.
fn copy_fixture(root: &Path, name: &str) -> PathBuf {
    let target = root.join(name);
    fs::create_dir_all(&target).unwrap();
    for entry in fs::read_dir(fixture_dir(name)).unwrap() {
        let entry = entry.unwrap();
        assert!(entry.path().is_file(), "fixtures are flat files");
        fs::copy(entry.path(), target.join(entry.file_name())).unwrap();
    }
    target
}

#[test]
fn fixture_manifests_match_their_files() {
    let dart = fixture_manifest("dart-flutter");
    assert_eq!(dart.id, "dart-flutter");
    assert_eq!(dart.name, "Dart & Flutter");
    assert_eq!(dart.version, "0.1.0");
    assert_eq!(dart.api, 305);
    assert_eq!(
        dart.capabilities,
        vec!["spawn", "project-read", "project-write"]
    );
    assert!(
        pluginmanifest::compatible(&dart, HOST_PLUGIN_API),
        "the fixture is written for the host API"
    );

    assert_eq!(dart.lsp.len(), 1);
    assert_eq!(dart.lsp[0].language, "dart");
    assert_eq!(dart.lsp[0].command, "dart");
    assert_eq!(dart.lsp[0].args, vec!["language-server", "--protocol=lsp"]);

    assert_eq!(dart.dap.len(), 1);
    assert_eq!(dart.dap[0].language, "dart");
    assert_eq!(dart.dap[0].command, "flutter");
    assert_eq!(dart.dap[0].args, vec!["debug-adapter"]);

    assert_eq!(dart.runs.len(), 1);
    assert_eq!(dart.runs[0].key, "flutter");
    assert_eq!(dart.runs[0].label, "Flutter Run");
    assert_eq!(dart.runs[0].command, "flutter run -d {device}");
    assert_eq!(dart.runs[0].requires, vec!["device"]);

    assert_eq!(dart.templates.len(), 1);
    assert_eq!(dart.templates[0].key, "flutter_app");
    assert_eq!(dart.templates[0].label, "Flutter App");
    assert_eq!(
        dart.templates[0].command,
        "flutter create --org {org} {name}"
    );

    assert_eq!(
        dart.filetypes,
        vec![("dart".to_string(), "dart".to_string())]
    );
    assert_eq!(
        pluginmanifest::summary(&dart),
        "dart-flutter 0.1.0 (api 305): 1 lsp, 1 dap, 1 run, 1 template, 1 filetype"
    );

    let python = fixture_manifest("python-lsp");
    assert_eq!(python.id, "python-lsp");
    assert_eq!(python.name, "Python");
    assert_eq!(python.version, "0.1.0");
    assert_eq!(python.api, 305);
    assert_eq!(
        python.capabilities,
        vec!["spawn", "project-read", "project-write"]
    );
    assert!(pluginmanifest::compatible(&python, HOST_PLUGIN_API));

    assert_eq!(python.lsp.len(), 1);
    assert_eq!(python.lsp[0].language, "python");
    assert_eq!(python.lsp[0].command, "pyright-langserver");
    assert_eq!(python.lsp[0].args, vec!["--stdio"]);

    assert!(python.dap.is_empty());

    assert_eq!(python.runs.len(), 1);
    assert_eq!(python.runs[0].key, "python");
    assert_eq!(python.runs[0].label, "Python File");
    assert_eq!(python.runs[0].command, "python {project}/main.py");
    assert!(python.runs[0].requires.is_empty());

    assert!(python.templates.is_empty());
    assert_eq!(
        python.filetypes,
        vec![
            ("py".to_string(), "python".to_string()),
            ("pyi".to_string(), "python".to_string()),
        ]
    );
    assert_eq!(
        pluginmanifest::summary(&python),
        "python-lsp 0.1.0 (api 305): 1 lsp, 0 dap, 1 run, 0 template, 2 filetype"
    );

    // A third language on the same schema: the plugin system is not tied to
    // Android, Dart or Python.
    let typescript = fixture_manifest("typescript-lsp");
    assert_eq!(typescript.id, "typescript-lsp");
    assert_eq!(typescript.name, "TypeScript");
    assert_eq!(typescript.version, "0.1.0");
    assert_eq!(typescript.api, 305);
    assert_eq!(
        typescript.capabilities,
        vec!["spawn", "project-read", "project-write"]
    );
    assert!(pluginmanifest::compatible(&typescript, HOST_PLUGIN_API));

    assert_eq!(typescript.lsp.len(), 1);
    assert_eq!(typescript.lsp[0].language, "typescript");
    assert_eq!(typescript.lsp[0].command, "typescript-language-server");
    assert_eq!(typescript.lsp[0].args, vec!["--stdio"]);

    assert!(typescript.dap.is_empty());

    assert_eq!(typescript.runs.len(), 1);
    assert_eq!(typescript.runs[0].key, "typescript");
    assert_eq!(typescript.runs[0].label, "TypeScript (Node)");
    assert_eq!(typescript.runs[0].command, "node {project}/index.js");
    assert!(typescript.runs[0].requires.is_empty());

    assert!(typescript.templates.is_empty());
    assert_eq!(
        typescript.filetypes,
        vec![
            ("ts".to_string(), "typescript".to_string()),
            ("tsx".to_string(), "typescript".to_string()),
        ]
    );
    assert_eq!(
        pluginmanifest::summary(&typescript),
        "typescript-lsp 0.1.0 (api 305): 1 lsp, 0 dap, 1 run, 0 template, 2 filetype"
    );
}

#[test]
fn registry_resolves_lsp_and_dap_from_the_fixtures() {
    let scratch = Scratch::new("registry");
    copy_fixture(scratch.path(), "dart-flutter");
    copy_fixture(scratch.path(), "python-lsp");
    copy_fixture(scratch.path(), "typescript-lsp");

    let mut registry = Registry::new();
    assert_eq!(registry.load_dir(scratch.path()), 3);
    assert!(registry.errors().is_empty(), "{:?}", registry.errors());
    assert_eq!(
        registry.plugins(),
        &[
            "dart-flutter".to_string(),
            "python-lsp".to_string(),
            "typescript-lsp".to_string(),
        ],
        "folders load in sorted order"
    );

    let dart_lsp = registry.lsp_for("dart").expect("dart LSP server resolves");
    assert_eq!(dart_lsp.command, "dart");
    assert_eq!(dart_lsp.args, vec!["language-server", "--protocol=lsp"]);
    assert_eq!(dart_lsp.plugin, "dart-flutter");

    let dart_dap = registry.dap_for("dart").expect("dart DAP adapter resolves");
    assert_eq!(dart_dap.command, "flutter");
    assert_eq!(dart_dap.args, vec!["debug-adapter"]);
    assert_eq!(dart_dap.plugin, "dart-flutter");

    let python_lsp = registry
        .lsp_for("python")
        .expect("python LSP server resolves");
    assert_eq!(python_lsp.command, "pyright-langserver");
    assert_eq!(python_lsp.args, vec!["--stdio"]);
    assert_eq!(python_lsp.plugin, "python-lsp");

    let typescript_lsp = registry
        .lsp_for("typescript")
        .expect("typescript LSP server resolves");
    assert_eq!(typescript_lsp.command, "typescript-language-server");
    assert_eq!(typescript_lsp.args, vec!["--stdio"]);
    assert_eq!(typescript_lsp.plugin, "typescript-lsp");

    assert!(registry.dap_for("python").is_none());
    assert!(registry.dap_for("typescript").is_none());
    assert_eq!(registry.runs.len(), 3);
    assert_eq!(registry.templates.len(), 1);
}

#[test]
fn disabled_plugin_is_excluded_from_the_registry() {
    let scratch = Scratch::new("disabled");
    let dart = copy_fixture(scratch.path(), "dart-flutter");
    copy_fixture(scratch.path(), "python-lsp");
    fs::write(dart.join("disabled"), b"").unwrap();

    let mut registry = Registry::new();
    assert_eq!(registry.load_dir(scratch.path()), 1);
    assert!(registry.errors().is_empty(), "{:?}", registry.errors());
    assert_eq!(registry.plugins(), &["python-lsp".to_string()]);

    assert!(
        registry.lsp_for("dart").is_none(),
        "disabled LSP must not load"
    );
    assert!(
        registry.dap_for("dart").is_none(),
        "disabled DAP must not load"
    );
    assert!(registry.templates.is_empty());
    assert_eq!(registry.runs.len(), 1);
    assert_eq!(registry.runs[0].plugin, "python-lsp");

    let python_lsp = registry
        .lsp_for("python")
        .expect("the enabled plugin still resolves");
    assert_eq!(python_lsp.command, "pyright-langserver");
}

#[test]
fn contributed_run_config_expands_device_and_project() {
    let manifest = fixture_manifest("dart-flutter");
    let mut registry = Registry::new();
    registry.add_manifest(&manifest);

    let run = registry
        .runs
        .iter()
        .find(|run| run.key == "flutter")
        .expect("the flutter run configuration is registered");
    assert_eq!(run.plugin, "dart-flutter");
    assert_eq!(run.label, "Flutter Run");
    assert_eq!(run.command, "flutter run -d {device}");
    assert_eq!(run.requires, vec!["device"]);
    assert!(pluginrun::device_required(run));
    assert_eq!(
        pluginrun::placeholders(&run.command),
        vec!["device".to_string()]
    );

    // The contributed command, with the device (and an extra project value
    // the command does not use) available to the host.
    let expanded = pluginrun::expand(
        &run.command,
        &[("device", "emulator-5554"), ("project", "D:\\work\\app")],
    )
    .unwrap();
    assert_eq!(expanded, "flutter run -d emulator-5554");

    // A host-side launch line prefixes the project directory; both
    // `{project}` and `{device}` must expand, and a device serial with a
    // space must stay one argument.
    let launch = format!("{} --project-dir {{project}}", run.command);
    assert_eq!(
        pluginrun::placeholders(&launch),
        vec!["device".to_string(), "project".to_string()]
    );
    let expanded = pluginrun::expand(
        &launch,
        &[("device", "Pixel 7"), ("project", "D:\\work\\app")],
    )
    .unwrap();
    assert_eq!(
        expanded,
        "flutter run -d Pixel 7 --project-dir D:\\work\\app"
    );

    let (program, args) = pluginrun::parts(&run.command, &[("device", "Pixel 7")]).unwrap();
    assert_eq!(program, "flutter");
    assert_eq!(args, vec!["run", "-d", "Pixel 7"]);

    let template = &registry.templates[0];
    assert_eq!(template.plugin, "dart-flutter");
    assert_eq!(template.key, "flutter_app");
    assert_eq!(
        pluginrun::expand(
            &template.command,
            &[("org", "dev.example"), ("name", "app")]
        )
        .unwrap(),
        "flutter create --org dev.example app"
    );
}

#[test]
fn typescript_run_config_expands_project() {
    let manifest = fixture_manifest("typescript-lsp");
    let mut registry = Registry::new();
    registry.add_manifest(&manifest);

    let run = registry
        .runs
        .iter()
        .find(|run| run.key == "typescript")
        .expect("the typescript run configuration is registered");
    assert_eq!(run.plugin, "typescript-lsp");
    assert_eq!(run.label, "TypeScript (Node)");
    assert_eq!(run.command, "node {project}/index.js");
    assert!(run.requires.is_empty());
    assert!(!pluginrun::device_required(run));
    assert_eq!(
        pluginrun::placeholders(&run.command),
        vec!["project".to_string()]
    );

    let expanded = pluginrun::expand(&run.command, &[("project", "D:\\work\\web")]).unwrap();
    assert_eq!(expanded, "node D:\\work\\web/index.js");

    let (program, args) = pluginrun::parts(&run.command, &[("project", "D:\\work\\web")]).unwrap();
    assert_eq!(program, "node");
    assert_eq!(args, vec!["D:\\work\\web/index.js"]);

    // Without the project value the placeholder is reported, not guessed.
    let error = pluginrun::expand(&run.command, &[]).unwrap_err();
    assert!(error.contains("{project}"), "{error}");
}

#[test]
fn install_round_trips_a_fixture_through_a_scratch_home() {
    let scratch = Scratch::new("install");
    let home = scratch.path().join("home");
    let plugins = plugininstall::plugins_dir(&home);
    assert_eq!(plugins, home.join("RustStudio").join("plugins"));

    let fixture = fixture_dir("dart-flutter");
    let id = plugininstall::install_from(&plugins, &fixture).expect("fixture installs");
    assert_eq!(id, "dart-flutter");

    let installed = plugininstall::list(&plugins);
    assert_eq!(installed.len(), 1);
    assert_eq!(installed[0].id, "dart-flutter");
    assert_eq!(installed[0].version, "0.1.0");
    assert!(installed[0].enabled);
    assert_eq!(installed[0].dir, plugins.join("dart-flutter"));
    assert_eq!(
        plugininstall::summary(&installed),
        "1 plugin(s): 1 enabled, 0 disabled"
    );

    // The installed manifest is the fixture manifest.
    let text = fs::read_to_string(installed[0].dir.join("plugin.toml")).unwrap();
    assert_eq!(
        pluginmanifest::parse(&text).unwrap(),
        fixture_manifest("dart-flutter")
    );

    // Disabling toggles the marker and the listing follows.
    plugininstall::set_enabled(&plugins, "dart-flutter", false).unwrap();
    let disabled = plugininstall::list(&plugins);
    assert_eq!(disabled.len(), 1);
    assert!(!disabled[0].enabled);
    assert_eq!(
        plugininstall::summary(&disabled),
        "1 plugin(s): 0 enabled, 1 disabled"
    );
}

/// A coarse performance smoke test: the operations are timed, but the only
/// assertions are generous ceilings so a loaded machine cannot make it flake.
/// Run with `--nocapture` to see the measured means.
#[test]
fn perf_smoke_registry_load_and_run_config_expansion() {
    const LOADS: u32 = 200;
    const EXPANSIONS: u32 = 2000;

    let scratch = Scratch::new("perf");
    copy_fixture(scratch.path(), "dart-flutter");
    copy_fixture(scratch.path(), "python-lsp");

    // Warm up the filesystem cache and the parser before timing.
    for _ in 0..10 {
        let mut registry = Registry::new();
        assert_eq!(registry.load_dir(scratch.path()), 2);
    }

    let start = Instant::now();
    for _ in 0..LOADS {
        let mut registry = Registry::new();
        assert_eq!(registry.load_dir(scratch.path()), 2);
        assert!(registry.errors().is_empty(), "{:?}", registry.errors());
    }
    let load_mean_ms = start.elapsed().as_secs_f64() * 1000.0 / f64::from(LOADS);

    let manifest = fixture_manifest("dart-flutter");
    let run = manifest
        .runs
        .iter()
        .find(|run| run.key == "flutter")
        .expect("the flutter run configuration is in the fixture");
    let launch = format!("{} --project-dir {{project}}", run.command);
    let values = [("device", "emulator-5554"), ("project", "D:\\work\\app")];

    let mut expanded = String::new();
    let start = Instant::now();
    for _ in 0..EXPANSIONS {
        expanded = pluginrun::expand(&launch, &values).unwrap();
    }
    let expand_mean_ms = start.elapsed().as_secs_f64() * 1000.0 / f64::from(EXPANSIONS);
    assert_eq!(
        expanded,
        "flutter run -d emulator-5554 --project-dir D:\\work\\app"
    );

    eprintln!(
        "perf: Registry::load_dir over the fixture plugins: mean {load_mean_ms:.3} ms ({LOADS} runs)"
    );
    eprintln!("perf: run-config expansion: mean {expand_mean_ms:.4} ms ({EXPANSIONS} runs)");

    assert!(
        load_mean_ms < 50.0,
        "Registry::load_dir mean {load_mean_ms:.3} ms exceeded the 50 ms smoke ceiling"
    );
    assert!(
        expand_mean_ms < 1.0,
        "run-config expansion mean {expand_mean_ms:.4} ms exceeded the 1 ms smoke ceiling"
    );
}

/// Scale/robustness: a hundred synthetic plugin folders load in one scan
/// without errors, resolve their contributions in a stable order, and a
/// duplicate id is skipped silently (the first folder in sorted order wins,
/// as documented on `Registry::load_dir`).
#[test]
fn registry_scales_to_a_hundred_plugins_deterministically() {
    const PLUGINS: usize = 100;
    // Generous ceiling so a loaded machine cannot make this flake.
    const CEILING_SECS: f64 = 2.0;

    let scratch = Scratch::new("scale");
    let root = scratch.path();

    fn plugin_text(index: usize) -> String {
        format!(
            "id = \"scale-plugin-{index:03}\"\n\
             name = \"Scale Plugin {index:03}\"\n\
             version = \"0.1.0\"\n\
             api = {HOST_PLUGIN_API}\n\
             capabilities = [\"spawn\", \"project-read\"]\n\
             \n\
             [contributes.lsp.scale-lang-{index:03}]\n\
             command = \"lsp-{index:03}\"\n\
             args = [\"--stdio\", \"--plugin={index:03}\"]\n\
             \n\
             [contributes.run.scale-run-{index:03}]\n\
             label = \"Scale Run {index:03}\"\n\
             command = \"run-{index:03} {{project}}\"\n\
             requires = [\"project\"]\n\
             \n\
             [contributes.templates.scale-template-{index:03}]\n\
             label = \"Scale Template {index:03}\"\n\
             command = \"create-{index:03} {{name}}\"\n"
        )
    }

    for index in 0..PLUGINS {
        let dir = root.join(format!("scale-{index:03}"));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("plugin.toml"), plugin_text(index)).unwrap();
    }
    // Sorts after every `scale-*` folder, so its id is already loaded when it
    // is reached: the folder is skipped with no error and none of its
    // contributions are registered.
    let duplicate = root.join("zzz-duplicate");
    fs::create_dir_all(&duplicate).unwrap();
    fs::write(
        duplicate.join("plugin.toml"),
        format!(
            "id = \"scale-plugin-000\"\n\
             api = {HOST_PLUGIN_API}\n\
             [contributes.lsp.scale-lang-000]\n\
             command = \"duplicate-lsp\"\n\
             [contributes.run.scale-run-dup]\n\
             command = \"duplicate run\"\n\
             [contributes.templates.scale-template-dup]\n\
             command = \"duplicate create\"\n"
        ),
    )
    .unwrap();

    let start = Instant::now();
    let mut first = Registry::new();
    assert_eq!(first.load_dir(root), PLUGINS);
    let elapsed = start.elapsed();
    eprintln!("scale: Registry::load_dir over {PLUGINS} plugins: {elapsed:?}");

    assert!(
        first.errors().is_empty(),
        "a hundred valid manifests must load without errors: {:?}",
        first.errors()
    );
    assert_eq!(first.plugins().len(), PLUGINS);
    assert_eq!(first.servers().len(), PLUGINS);
    assert_eq!(first.runs.len(), PLUGINS);
    assert_eq!(first.templates.len(), PLUGINS);
    for index in 0..PLUGINS {
        let id = format!("scale-plugin-{index:03}");
        // Folders load in sorted order and each manifest keeps its own
        // entries, so every resolved list follows that same order.
        assert_eq!(first.plugins()[index], id);
        assert_eq!(
            first.servers()[index].language,
            format!("scale-lang-{index:03}")
        );
        assert_eq!(first.servers()[index].plugin, id);
        assert_eq!(first.runs[index].plugin, id);
        assert_eq!(first.templates[index].plugin, id);
    }

    // The duplicate id was skipped: the first folder keeps the language and
    // the duplicate's run/template keys never appear.
    assert_eq!(
        first
            .plugins()
            .iter()
            .filter(|id| id.as_str() == "scale-plugin-000")
            .count(),
        1,
        "a duplicate id is loaded once"
    );
    assert_eq!(first.lsp_for("scale-lang-000").unwrap().command, "lsp-000");
    assert!(!first.runs.iter().any(|run| run.key == "scale-run-dup"));
    assert!(!first
        .templates
        .iter()
        .any(|template| template.key == "scale-template-dup"));

    // A second load over the same folders resolves the same contributions in
    // the same order.
    let mut second = Registry::new();
    assert_eq!(second.load_dir(root), PLUGINS);
    assert!(second.errors().is_empty(), "{:?}", second.errors());
    assert_eq!(second.plugins(), first.plugins());
    assert_eq!(second.servers(), first.servers());
    assert_eq!(second.runs, first.runs);
    assert_eq!(second.templates, first.templates);

    assert!(
        elapsed.as_secs_f64() < CEILING_SECS,
        "Registry::load_dir over {PLUGINS} plugins took {elapsed:?}, over the {CEILING_SECS} s ceiling"
    );
}

#[test]
fn native_fixture_manifests_match_their_files() {
    let gopls = fixture_manifest("gopls");
    assert_eq!(gopls.id, "gopls");
    assert_eq!(gopls.name, "Go");
    assert_eq!(gopls.version, "0.1.0");
    assert_eq!(gopls.api, 305);
    assert_eq!(
        gopls.capabilities,
        vec!["spawn", "project-read", "project-write"]
    );
    assert!(pluginmanifest::compatible(&gopls, HOST_PLUGIN_API));

    assert_eq!(gopls.lsp.len(), 1);
    assert_eq!(gopls.lsp[0].language, "go");
    assert_eq!(gopls.lsp[0].command, "gopls");
    assert!(gopls.lsp[0].args.is_empty());

    assert!(gopls.dap.is_empty());
    assert_eq!(gopls.runs.len(), 1);
    assert_eq!(gopls.runs[0].key, "go");
    assert_eq!(gopls.runs[0].label, "Go Run");
    assert_eq!(gopls.runs[0].command, "go run {project}");
    assert!(gopls.runs[0].requires.is_empty());

    assert!(gopls.templates.is_empty());
    assert_eq!(gopls.filetypes, vec![("go".to_string(), "go".to_string())]);

    let clangd = fixture_manifest("clangd");
    assert_eq!(clangd.id, "clangd");
    assert_eq!(clangd.name, "C/C++");
    assert_eq!(clangd.version, "0.1.0");
    assert_eq!(clangd.api, 305);
    assert_eq!(
        clangd.capabilities,
        vec!["spawn", "project-read", "project-write"]
    );
    assert!(pluginmanifest::compatible(&clangd, HOST_PLUGIN_API));

    assert_eq!(clangd.lsp.len(), 1);
    assert_eq!(clangd.lsp[0].language, "cpp");
    assert_eq!(clangd.lsp[0].command, "clangd");
    assert!(clangd.lsp[0].args.is_empty());

    assert!(clangd.dap.is_empty());
    assert_eq!(clangd.runs.len(), 1);
    assert_eq!(clangd.runs[0].key, "cmake");
    assert_eq!(clangd.runs[0].label, "CMake Build");
    assert_eq!(clangd.runs[0].command, "cmake --build {project}");
    assert!(clangd.runs[0].requires.is_empty());

    assert!(clangd.templates.is_empty());
    // `.c` maps to "cpp" because that is clangd's language id for C too.
    assert_eq!(
        clangd.filetypes,
        vec![
            ("cpp".to_string(), "cpp".to_string()),
            ("cc".to_string(), "cpp".to_string()),
            ("hpp".to_string(), "cpp".to_string()),
            ("hh".to_string(), "cpp".to_string()),
            ("c".to_string(), "cpp".to_string()),
        ]
    );

    let rust_analyzer = fixture_manifest("rust-analyzer");
    assert_eq!(rust_analyzer.id, "rust-analyzer");
    assert_eq!(rust_analyzer.name, "Rust");
    assert_eq!(rust_analyzer.version, "0.1.0");
    assert_eq!(rust_analyzer.api, 305);
    assert_eq!(
        rust_analyzer.capabilities,
        vec!["spawn", "project-read", "project-write"]
    );
    assert!(pluginmanifest::compatible(&rust_analyzer, HOST_PLUGIN_API));

    assert_eq!(rust_analyzer.lsp.len(), 1);
    assert_eq!(rust_analyzer.lsp[0].language, "rust");
    assert_eq!(rust_analyzer.lsp[0].command, "rust-analyzer");
    assert!(rust_analyzer.lsp[0].args.is_empty());

    assert!(rust_analyzer.dap.is_empty());
    assert_eq!(rust_analyzer.runs.len(), 1);
    assert_eq!(rust_analyzer.runs[0].key, "cargo");
    assert_eq!(rust_analyzer.runs[0].label, "Cargo Run");
    assert_eq!(
        rust_analyzer.runs[0].command,
        "cargo run --manifest-path {project}/Cargo.toml"
    );
    assert!(rust_analyzer.runs[0].requires.is_empty());

    assert!(rust_analyzer.templates.is_empty());
    assert_eq!(
        rust_analyzer.filetypes,
        vec![("rs".to_string(), "rust".to_string())]
    );
}

#[test]
fn registry_resolves_native_lsp_servers_from_the_fixtures() {
    let scratch = Scratch::new("native-registry");
    copy_fixture(scratch.path(), "clangd");
    copy_fixture(scratch.path(), "gopls");
    copy_fixture(scratch.path(), "rust-analyzer");

    let mut registry = Registry::new();
    assert_eq!(registry.load_dir(scratch.path()), 3);
    assert!(registry.errors().is_empty(), "{:?}", registry.errors());
    assert_eq!(
        registry.plugins(),
        &[
            "clangd".to_string(),
            "gopls".to_string(),
            "rust-analyzer".to_string(),
        ],
        "folders load in sorted order"
    );

    let go_lsp = registry.lsp_for("go").expect("gopls resolves for go");
    assert_eq!(go_lsp.command, "gopls");
    assert!(go_lsp.args.is_empty());
    assert_eq!(go_lsp.plugin, "gopls");

    let cpp_lsp = registry.lsp_for("cpp").expect("clangd resolves for cpp");
    assert_eq!(cpp_lsp.command, "clangd");
    assert!(cpp_lsp.args.is_empty());
    assert_eq!(cpp_lsp.plugin, "clangd");

    let rust_lsp = registry
        .lsp_for("rust")
        .expect("rust-analyzer resolves for rust");
    assert_eq!(rust_lsp.command, "rust-analyzer");
    assert!(rust_lsp.args.is_empty());
    assert_eq!(rust_lsp.plugin, "rust-analyzer");

    assert!(registry.dap_for("go").is_none());
    assert!(registry.dap_for("cpp").is_none());
    assert!(registry.dap_for("rust").is_none());
    assert_eq!(registry.runs.len(), 3);
    assert!(registry.templates.is_empty());
}

#[test]
fn native_run_configs_expand_project() {
    let cases = [
        ("gopls", "go", "go run {project}", "go run D:\\work\\goapp"),
        (
            "clangd",
            "cmake",
            "cmake --build {project}",
            "cmake --build D:\\work\\native",
        ),
        (
            "rust-analyzer",
            "cargo",
            "cargo run --manifest-path {project}/Cargo.toml",
            "cargo run --manifest-path D:\\work\\rustapp/Cargo.toml",
        ),
    ];
    let projects = [
        ("project", "D:\\work\\goapp"),
        ("project", "D:\\work\\native"),
        ("project", "D:\\work\\rustapp"),
    ];

    for (index, (fixture, key, command, expected)) in cases.iter().enumerate() {
        let manifest = fixture_manifest(fixture);
        let mut registry = Registry::new();
        registry.add_manifest(&manifest);

        let run = registry
            .runs
            .iter()
            .find(|run| run.key == *key)
            .unwrap_or_else(|| panic!("{fixture} registers its {key} run configuration"));
        assert_eq!(run.plugin, *fixture);
        assert_eq!(run.command, *command);
        assert_eq!(
            pluginrun::placeholders(&run.command),
            vec!["project".to_string()]
        );
        assert!(!pluginrun::device_required(run));

        let expanded = pluginrun::expand(&run.command, &[projects[index]]).unwrap();
        assert_eq!(&expanded, expected);

        // Without the project value the placeholder is reported, not guessed.
        let error = pluginrun::expand(&run.command, &[]).unwrap_err();
        assert!(error.contains("{project}"), "{error}");
    }
}

/// Every extension a fixture declares routes to that fixture's own server,
/// and an extension owned by one language never leaks to another server.
#[test]
fn every_fixture_extension_routes_to_its_own_server() {
    const FIXTURES: [&str; 6] = [
        "dart-flutter",
        "python-lsp",
        "typescript-lsp",
        "gopls",
        "clangd",
        "rust-analyzer",
    ];

    let scratch = Scratch::new("filetypes");
    for fixture in FIXTURES {
        copy_fixture(scratch.path(), fixture);
    }

    let mut registry = Registry::new();
    assert_eq!(registry.load_dir(scratch.path()), FIXTURES.len());
    assert!(registry.errors().is_empty(), "{:?}", registry.errors());

    for fixture in FIXTURES {
        let filetypes = fixture_manifest(fixture).filetypes;
        assert!(
            !filetypes.is_empty(),
            "{fixture} declares at least one filetype"
        );
        for (extension, _language) in &filetypes {
            let sample = PathBuf::from(format!("sample.{extension}"));
            assert!(
                registry
                    .servers()
                    .iter()
                    .any(|server| server.plugin == fixture
                        && pluginlsp::language_matches_with_filetypes(server, &sample, &filetypes)),
                "{fixture}: no server from {fixture} matches sample.{extension}"
            );
        }
    }

    // sample.py must match the python server through the filetype table, not
    // only through the built-in extension fallback. The table is consulted
    // first: an entry naming another language suppresses the fallback, so this
    // override assertion can only pass if the declared table really decides.
    let python = fixture_manifest("python-lsp");
    let python_server = registry
        .servers()
        .iter()
        .find(|server| server.plugin == "python-lsp")
        .expect("python-lsp contributes a server");
    assert!(
        python
            .filetypes
            .contains(&("py".to_string(), "python".to_string())),
        "python-lsp declares py for python"
    );
    assert!(
        pluginlsp::language_matches_with_filetypes(
            python_server,
            Path::new("sample.py"),
            &python.filetypes,
        ),
        "sample.py must match the python server through the filetype table"
    );
    assert!(
        !pluginlsp::language_matches_with_filetypes(
            python_server,
            Path::new("sample.py"),
            &[("py".to_string(), "not-python".to_string())],
        ),
        "the filetype table must decide before the built-in fallback"
    );

    // Cross-routing: an extension owned by one language must not match a
    // different fixture's server.
    let typescript = fixture_manifest("typescript-lsp");
    let typescript_server = registry
        .servers()
        .iter()
        .find(|server| server.plugin == "typescript-lsp")
        .expect("typescript-lsp contributes a server");
    assert!(
        !pluginlsp::language_matches_with_filetypes(
            typescript_server,
            Path::new("sample.dart"),
            &typescript.filetypes,
        ),
        "a .dart path must not match the typescript server"
    );

    let dart = fixture_manifest("dart-flutter");
    let dart_server = registry
        .servers()
        .iter()
        .find(|server| server.plugin == "dart-flutter")
        .expect("dart-flutter contributes a server");
    assert!(
        !pluginlsp::language_matches_with_filetypes(
            dart_server,
            Path::new("sample.go"),
            &dart.filetypes,
        ),
        "a .go path must not match the dart server"
    );

    let rust = fixture_manifest("rust-analyzer");
    let rust_server = registry
        .servers()
        .iter()
        .find(|server| server.plugin == "rust-analyzer")
        .expect("rust-analyzer contributes a server");
    assert!(
        !pluginlsp::language_matches_with_filetypes(
            rust_server,
            Path::new("sample.py"),
            &rust.filetypes,
        ),
        "a .py path must not match the rust-analyzer server"
    );

    // An unknown extension matches nothing, even with every declared
    // filetype table present.
    let unknown = Path::new("sample.xyz");
    for server in registry.servers() {
        assert!(
            !pluginlsp::language_matches_with_filetypes(server, unknown, &registry.filetypes),
            "the {} server must not claim an unknown extension",
            server.plugin
        );
    }
}
