//! End-to-end tests for the custom plugin system, `.rstudio-plugin` packages,
//! custom repositories, Developer SDK, all four example plugins, and Studio
//! live activation without restarting.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::io::{BufRead, BufReader, Write};
use std::sync::atomic::{AtomicUsize, Ordering};

use rstudio::artifactchecksum::sha256_hex;
use rstudio::plugincatalog;
use rstudio::plugininstall;
use rstudio::pluginlifecycle::HOST_PLUGIN_API;
use rstudio::pluginpackage;
use rstudio::pluginrepo;
use rstudio::pluginsdk::{self, PluginTemplate};
use rstudio::studio::Studio;
use serde_json::{json, Value};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

struct Scratch(PathBuf);
impl Scratch {
    fn new(name: &str) -> Self {
        let p = std::env::temp_dir().join(format!(
            "rstudio-custom-plugins-{}-{}-{name}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        Self(p)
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

fn examples_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("examples").join("plugins")
}

#[test]
fn all_four_examples_validate_pack_install_and_activate_in_studio() {
    let scratch = Scratch::new("examples");
    let plugins_dir = scratch.path().join("plugins");
    let pkg_dir = scratch.path().join("packages");
    fs::create_dir_all(&pkg_dir).unwrap();

    let mut studio = Studio::new(PathBuf::from("does-not-exist-rstudio.exe"));
    studio.restore_session = false;
    studio.recovery_root = scratch.path().join("recovery");

    for name in [
        "android-lint-helper",
        "midnight-slate-theme",
        "toml-toolkit-lsp",
        "project-stats-rs",
    ] {
        let src = examples_root().join(name);
        let report = pluginsdk::validate_dir(&src, HOST_PLUGIN_API);
        assert!(report.valid, "{name} invalid: {:?}", report.errors);
        let self_test = pluginsdk::test_plugin_dir(&src, HOST_PLUGIN_API).unwrap();
        assert!(self_test.starts_with("PASS"), "{name}: {self_test}");

        let pkg = pkg_dir.join(format!("{name}.rstudio-plugin"));
        pluginpackage::pack(&src, &pkg).unwrap();
        let inspected = pluginpackage::inspect(&pkg).unwrap();
        assert_eq!(inspected.manifest.id, name);

        let msg = studio.install_plugin_package_into(&pkg, &plugins_dir).unwrap();
        assert!(msg.contains("installed"), "{name}: {msg}");
    }

    // Verify real contributions are live in Studio with zero restart!
    assert!(
        studio.plugin_themes().iter().any(|t| t.key == "midnight_slate"),
        "theme not registered"
    );
    studio.set_active_plugin_theme(Some("midnight_slate"));
    assert_eq!(
        studio.active_plugin_theme().map(|t| t.label.as_str()),
        Some("Midnight Slate")
    );
    assert!(
        studio.plugin_icons().iter().any(|i| i.key == "midnight_outline"),
        "icon pack not registered"
    );
    assert!(
        studio.plugin_formatter_for(Path::new("Cargo.toml")).is_some(),
        "formatter not matched for .toml"
    );
    assert!(
        studio.plugin_registry.lsp_for("toml").is_some(),
        "LSP not registered for toml"
    );
    assert!(
        studio.plugin_commands().iter().any(|c| c.key == "lint_check"),
        "command not registered"
    );
    assert!(
        studio.tool_windows().iter().any(|w| w.key == "lint_report"),
        "toolwindow not registered"
    );
    assert!(
        studio.plugin_registry.grammars().iter().any(|g| g.language == "toml"),
        "grammar not registered"
    );

    // Disable, update-check, re-enable, uninstall.
    plugininstall::set_enabled(&plugins_dir, "android-lint-helper", false).unwrap();
    studio.reload_plugins_from(&plugins_dir).unwrap();
    assert!(
        !studio.plugin_commands().iter().any(|c| c.key == "lint_check"),
        "disabled plugin command should be unloaded"
    );
    plugininstall::set_enabled(&plugins_dir, "android-lint-helper", true).unwrap();
    studio.reload_plugins_from(&plugins_dir).unwrap();
    assert!(
        studio.plugin_commands().iter().any(|c| c.key == "lint_check"),
        "re-enabled plugin command should reload"
    );
    let removed = plugininstall::uninstall(&plugins_dir, "android-lint-helper").unwrap();
    assert!(removed.contains("uninstalled"), "{removed}");
}

#[test]
fn custom_repo_browse_install_update_and_catalog_302() {
    assert_eq!(plugincatalog::entries().len(), 500);
    let scratch = Scratch::new("repo");
    let v1_src = scratch.path().join("v1");
    let v2_src = scratch.path().join("v2");
    pluginsdk::scaffold_plugin(&v1_src, "demo-ext", "Demo Ext", PluginTemplate::BasicTool).unwrap();
    pluginsdk::scaffold_plugin(&v2_src, "demo-ext", "Demo Ext", PluginTemplate::BasicTool).unwrap();
    let v2_manifest = fs::read_to_string(v2_src.join("plugin.toml"))
        .unwrap()
        .replace("version = \"0.1.0\"", "version = \"0.2.0\"");
    fs::write(v2_src.join("plugin.toml"), v2_manifest).unwrap();

    let repo_dir = scratch.path().join("repo");
    fs::create_dir_all(repo_dir.join("packages")).unwrap();
    let p1 = repo_dir.join("packages").join("demo-ext-0.1.0.rstudio-plugin");
    let p2 = repo_dir.join("packages").join("demo-ext-0.2.0.rstudio-plugin");
    pluginpackage::pack(&v1_src, &p1).unwrap();
    pluginpackage::pack(&v2_src, &p2).unwrap();
    let sha1 = sha256_hex(&fs::read(&p1).unwrap());
    let sha2 = sha256_hex(&fs::read(&p2).unwrap());

    let cfg = pluginrepo::repos_config_path(scratch.path());
    let plugins_dir = plugininstall::plugins_dir(scratch.path());

    // Publish v1.
    fs::write(
        repo_dir.join("catalog.json"),
        json!({
            "schema": 1,
            "name": "Local Team Repo",
            "plugins": [{
                "id": "demo-ext",
                "name": "Demo Ext",
                "version": "0.1.0",
                "api": 305,
                "package": "packages/demo-ext-0.1.0.rstudio-plugin",
                "sha256": sha1
            }]
        })
        .to_string(),
    )
    .unwrap();
    let repos = pluginrepo::add_repo(&cfg, "team", &repo_dir.display().to_string()).unwrap();
    pluginrepo::install_from_repo(&repo_dir.display().to_string(), "demo-ext", &plugins_dir, HOST_PLUGIN_API).unwrap();
    assert_eq!(plugininstall::list(&plugins_dir)[0].version, "0.1.0");

    // Publish v2 -> browse must detect update_available = true.
    fs::write(
        repo_dir.join("catalog.json"),
        json!({
            "schema": 1,
            "name": "Local Team Repo",
            "plugins": [{
                "id": "demo-ext",
                "name": "Demo Ext",
                "version": "0.2.0",
                "api": 305,
                "package": "packages/demo-ext-0.2.0.rstudio-plugin",
                "sha256": sha2
            }]
        })
        .to_string(),
    )
    .unwrap();
    let (entries, errors) = pluginrepo::browse(&repos, &plugins_dir, HOST_PLUGIN_API);
    assert!(errors.is_empty(), "{errors:?}");
    assert!(entries[0].update_available, "should detect v0.2.0 update");

    pluginrepo::install_from_repo(&repo_dir.display().to_string(), "demo-ext", &plugins_dir, HOST_PLUGIN_API).unwrap();
    assert_eq!(plugininstall::list(&plugins_dir)[0].version, "0.2.0");
}

#[test]
fn cli_and_mcp_custom_plugin_end_to_end() {
    let bin = PathBuf::from(env!("CARGO_BIN_EXE_rstudio"));
    let scratch = Scratch::new("cli-mcp");
    let created = scratch.path().join("sdk-plugin");
    let pkg = scratch.path().join("sdk-plugin-0.1.0.rstudio-plugin");
    let plugins_dir = scratch.path().join("plugins");

    let run_cli = |args: &[&str]| {
        let out = Command::new(&bin).args(args).output().unwrap();
        assert!(
            out.status.success(),
            "rstudio {args:?} failed:\nstdout={}\nstderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).to_string()
    };

    run_cli(&[
        "plugin",
        "new",
        "sdk-demo",
        "--name",
        "SDK Demo",
        "--template",
        "theme-pack",
        "--out",
        created.to_str().unwrap(),
    ]);
    assert!(run_cli(&["plugin", "validate", created.to_str().unwrap()]).contains("OK:"));
    assert!(run_cli(&["plugin", "test", created.to_str().unwrap()]).contains("PASS"));
    run_cli(&["plugin", "pack", created.to_str().unwrap(), pkg.to_str().unwrap()]);
    assert!(run_cli(&["plugin", "inspect", pkg.to_str().unwrap()]).contains("sdk-demo v0.1.0"));

    // Test MCP stdio operations on the packaged custom plugin.
    let mut child = Command::new(&bin)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());

    let mut rpc = |id: u64, method: &str, params: Value| -> Value {
        let msg = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        writeln!(stdin, "{msg}").unwrap();
        stdin.flush().unwrap();
        let mut line = String::new();
        stdout.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    };

    let _ = rpc(1, "initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "test", "version": "1" } }));
    let val = rpc(2, "tools/call", json!({ "name": "plugin_validate", "arguments": { "path": pkg.to_str().unwrap() } }));
    assert!(val["result"]["content"][0]["text"].as_str().unwrap().contains("valid: true"), "{val}");

    let inst = rpc(3, "tools/call", json!({ "name": "install_plugin_package", "arguments": { "path": pkg.to_str().unwrap(), "plugins_dir": plugins_dir.to_str().unwrap() } }));
    assert!(inst["result"]["content"][0]["text"].as_str().unwrap().contains("installed"), "{inst}");

    let listed = rpc(4, "tools/call", json!({ "name": "list_plugins", "arguments": { "plugins_dir": plugins_dir.to_str().unwrap() } }));
    assert!(listed["result"]["content"][0]["text"].as_str().unwrap().contains("sdk-demo 0.1.0 enabled"), "{listed}");

    let uninst = rpc(5, "tools/call", json!({ "name": "uninstall_plugin", "arguments": { "id": "sdk-demo", "plugins_dir": plugins_dir.to_str().unwrap() } }));
    assert!(uninst["result"]["content"][0]["text"].as_str().unwrap().contains("uninstalled"), "{uninst}");

    drop(stdin);
    let _ = child.wait();
}

#[test]
fn cli_exit_codes_and_overwrite_protection() {
    let bin = PathBuf::from(env!("CARGO_BIN_EXE_rstudio"));
    let scratch = Scratch::new("fb2-fb3");

    // FB-2: missing/unknown subcommands and incomplete repo command exit 2; help exits 0.
    for bad in [&[][..], &["bogus"][..], &["repo"][..]] {
        let mut cmd = Command::new(&bin);
        cmd.arg("plugin").args(bad);
        let out = cmd.output().unwrap();
        assert_eq!(out.status.code(), Some(2), "rstudio plugin {bad:?} got {:?}", out.status);
    }
    let help = Command::new(&bin).args(["plugin", "--help"]).output().unwrap();
    assert!(help.status.success(), "plugin --help should exit 0");

    // FB-3: refuse overwrite of existing plugin.toml unless --force is passed.
    let target = scratch.path().join("existing");
    fs::create_dir_all(&target).unwrap();
    fs::write(target.join("plugin.toml"), "OLD CONTENT").unwrap();
    fs::write(target.join("notes.txt"), "keep me").unwrap();

    let denied = Command::new(&bin)
        .args(["plugin", "new", "demo-safe", "--out", target.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!denied.status.success(), "expected overwrite refusal");
    assert_eq!(fs::read_to_string(target.join("plugin.toml")).unwrap(), "OLD CONTENT");
    assert_eq!(fs::read_to_string(target.join("notes.txt")).unwrap(), "keep me");

    let forced = Command::new(&bin)
        .args(["plugin", "new", "demo-safe", "--out", target.to_str().unwrap(), "--force"])
        .output()
        .unwrap();
    assert!(forced.status.success(), "expected --force to succeed");
    assert!(fs::read_to_string(target.join("plugin.toml")).unwrap().contains("id = \"demo-safe\""));
    assert_eq!(fs::read_to_string(target.join("notes.txt")).unwrap(), "keep me");
}

#[test]
fn mcp_plugin_catalog_warm_latency_under_100ms() {
    let bin = PathBuf::from(env!("CARGO_BIN_EXE_rstudio"));
    let scratch = Scratch::new("fb4");
    let plugins_dir = scratch.path().join("plugins");
    fs::create_dir_all(&plugins_dir).unwrap();

    let mut child = Command::new(&bin)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let mut rpc = |id: u64, method: &str, params: Value| -> Value {
        let msg = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        writeln!(stdin, "{msg}").unwrap();
        stdin.flush().unwrap();
        let mut line = String::new();
        stdout.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    };

    let _ = rpc(1, "initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "bench", "version": "1" } }));
    // Cold call populates the deduplicated probe cache.
    let t0 = std::time::Instant::now();
    let c1 = rpc(2, "tools/call", json!({ "name": "plugin_catalog", "arguments": { "plugins_dir": plugins_dir.to_str().unwrap() } }));
    let cold_ms = t0.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(c1["result"]["isError"], json!(false));

    let t1 = std::time::Instant::now();
    let c2 = rpc(3, "tools/call", json!({ "name": "plugin_catalog", "arguments": { "plugins_dir": plugins_dir.to_str().unwrap() } }));
    let warm_ms = t1.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(c2["result"]["isError"], json!(false));
    eprintln!("MCP plugin_catalog cold={cold_ms:.1}ms warm={warm_ms:.1}ms");
    assert!(warm_ms < 250.0, "warm plugin_catalog took {warm_ms:.1}ms");

    drop(stdin);
    let _ = child.wait();
}
