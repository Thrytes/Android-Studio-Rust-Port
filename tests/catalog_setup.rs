//! Guided catalog setup: real background install command, cancellation,
//! failures, missing toolchains and registry reload.
//!
//! Fake `npm.cmd` shims stand in for the real toolchain so the tests are
//! deterministic and never touch the network. Its own test binary because
//! `PATH` and `APPDATA` are process-wide.

#![cfg(windows)]

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use rstudio::plugincatalog::{self, SetupState};
use rstudio::studio::{Banner, CatalogSetupPhase, CatalogSetupStage, Studio};

static ENV_LOCK: Mutex<()> = Mutex::new(());
static COUNTER: AtomicUsize = AtomicUsize::new(0);

struct EnvRestore {
    path: Option<OsString>,
    appdata: Option<OsString>,
    marketplace: Option<OsString>,
    init_delay: Option<OsString>,
}

impl Drop for EnvRestore {
    fn drop(&mut self) {
        restore("PATH", &self.path);
        restore("APPDATA", &self.appdata);
        restore("RUSTUDIO_MARKETPLACE", &self.marketplace);
        restore("RUSTUDIO_FAKE_LSP_INIT_DELAY_MS", &self.init_delay);
    }
}

fn restore(name: &str, value: &Option<OsString>) {
    match value {
        Some(value) => std::env::set_var(name, value),
        None => std::env::remove_var(name),
    }
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "rstudio-catalog-setup-{}-{}-{name}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn studio_for(root: &Path) -> Studio {
    let appdata = root.join("appdata");
    fs::create_dir_all(&appdata).unwrap();
    std::env::set_var("APPDATA", &appdata);
    let project = root.join("project");
    fs::create_dir_all(&project).unwrap();
    let mut studio = Studio::new(PathBuf::from("does-not-exist-rstudio.exe"));
    studio.restore_session = false;
    studio.recovery_root = root.join("recovery");
    studio.load_project(&project);
    studio
}

fn lock_env() -> (MutexGuard<'static, ()>, EnvRestore) {
    let guard = ENV_LOCK.lock().unwrap_or_else(|poison| poison.into_inner());
    let restore = EnvRestore {
        path: std::env::var_os("PATH"),
        appdata: std::env::var_os("APPDATA"),
        marketplace: std::env::var_os("RUSTUDIO_MARKETPLACE"),
        init_delay: std::env::var_os("RUSTUDIO_FAKE_LSP_INIT_DELAY_MS"),
    };
    (guard, restore)
}

fn prepend_path(dir: &Path) {
    let old = std::env::var_os("PATH").unwrap_or_default();
    let mut entries = vec![dir.to_path_buf()];
    entries.extend(std::env::split_paths(&old));
    std::env::set_var("PATH", std::env::join_paths(entries).unwrap());
}

/// Write an npm.cmd shim plus a server template it copies on success.
fn fake_npm(dir: &Path, body: &str) {
    fs::create_dir_all(dir).unwrap();
    let fake_lsp = std::env::var("CARGO_BIN_EXE_fake-lsp")
        .or_else(|_| std::env::var("CARGO_BIN_EXE_fake_lsp"))
        .unwrap_or_else(|_| {
            let mut path = std::env::current_exe().unwrap();
            path.pop(); // deps
            path.pop(); // debug
            path.push("fake-lsp.exe");
            path.display().to_string()
        });
    fs::copy(fake_lsp, dir.join("server.template")).unwrap();
    let script = format!(
        "@echo off\r\n{}\r\n",
        body.replace("{{DIR}}", &dir.display().to_string())
    );
    fs::write(dir.join("npm.cmd"), script).unwrap();
}

const NPM_SUCCESS: &str = "echo fake npm install %*\r\ncopy /Y \"%~dp0server.template\" \"%~dp0yaml-language-server.exe\" >nul\r\nexit /b 0";
const NPM_FAIL: &str = "echo fake npm failure 1>&2\r\necho more detail 1>&2\r\nexit /b 3";
const NPM_HANG: &str = "echo fake npm started\r\nping -n 30 127.0.0.1 >nul\r\nexit /b 0";
/// A server executable that starts and dies without answering initialize.
const BROKEN_SERVER: &str = "@echo off\r\necho broken server 1>&2\r\nexit /b 1\r\n";

fn fake_lsp_path() -> PathBuf {
    std::env::var("CARGO_BIN_EXE_fake-lsp")
        .or_else(|_| std::env::var("CARGO_BIN_EXE_fake_lsp"))
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            let mut path = std::env::current_exe().unwrap();
            path.pop(); // deps
            path.pop(); // debug
            path.push("fake-lsp.exe");
            path
        })
}

/// Place a working fake `yaml-language-server.exe` on PATH.
fn install_working_server(dir: &Path) {
    fs::create_dir_all(dir).unwrap();
    fs::copy(fake_lsp_path(), dir.join("yaml-language-server.exe")).unwrap();
    prepend_path(dir);
}

/// Place a server that exits without answering initialize earlier on PATH.
fn install_broken_server(dir: &Path) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("yaml-language-server.cmd"), BROKEN_SERVER).unwrap();
    prepend_path(dir);
}

fn row_for(studio: &Studio, id: &str) -> rstudio::studio::CatalogPluginRow {
    studio
        .catalog_plugin_rows()
        .into_iter()
        .find(|row| row.id == id)
        .unwrap_or_else(|| panic!("catalog row {id} missing"))
}

fn wait_for_setup(studio: &mut Studio) {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        studio.poll();
        let done = studio
            .catalog_setup
            .as_ref()
            .is_some_and(|job| !job.is_running());
        if done {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "guided setup did not finish: {:?}",
            studio.catalog_setup.as_ref().map(|job| (
                job.phase,
                job.output.clone(),
                job.error.clone()
            ))
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn guided_install_runs_hidden_reloads_registry_and_enables_disable_remove() {
    let root = scratch("success");
    let (_guard, _restore) = lock_env();
    let bin = root.join("bin");
    fake_npm(&bin, NPM_SUCCESS);
    prepend_path(&bin);
    let mut studio = studio_for(&root);

    let before = studio
        .catalog_plugin_rows()
        .into_iter()
        .find(|row| row.id == "yaml-lsp")
        .unwrap();
    assert!(!before.installed);
    assert_eq!(before.setup, SetupState::NotInstalled);

    studio.start_catalog_install("yaml-lsp").unwrap();
    wait_for_setup(&mut studio);
    let job = studio.catalog_setup.as_ref().unwrap();
    assert_eq!(job.phase, CatalogSetupPhase::Succeeded, "{:?}", job.error);
    assert_eq!(job.exit_code, Some(0));
    assert!(job.output.contains("fake npm install"), "{}", job.output);
    assert!(job.command.starts_with("npm install --global --prefix"));
    assert!(job.command.contains("yaml-language-server"));

    // Manifest + server executable exist, and the registry was reloaded.
    assert!(studio.plugin_installed_on_disk("yaml-lsp"));
    assert!(plugincatalog::server_available(
        plugincatalog::entry("yaml-lsp").unwrap()
    ));
    assert!(studio
        .plugin_registry
        .plugins()
        .iter()
        .any(|id| id == "yaml-lsp"));
    let row = studio
        .catalog_plugin_rows()
        .into_iter()
        .find(|row| row.id == "yaml-lsp")
        .unwrap();
    assert!(row.installed);
    assert!(row.server_available);
    // The fake server answered initialize/shutdown on this machine.
    assert_eq!(row.setup, SetupState::Ready);
    assert!(row.setup.is_ready());

    // Disable removes it from the registry; enable brings it back.
    studio
        .set_catalog_plugin_enabled("yaml-lsp", false)
        .unwrap();
    assert!(!studio
        .plugin_registry
        .plugins()
        .iter()
        .any(|id| id == "yaml-lsp"));
    let row = studio
        .catalog_plugin_rows()
        .into_iter()
        .find(|row| row.id == "yaml-lsp")
        .unwrap();
    assert!(row.disabled);
    assert_eq!(row.setup, SetupState::Disabled);
    studio.set_catalog_plugin_enabled("yaml-lsp", true).unwrap();
    assert!(studio
        .plugin_registry
        .plugins()
        .iter()
        .any(|id| id == "yaml-lsp"));

    // Remove deletes the folder and reloads the empty registry.
    studio.remove_installed_plugin("yaml-lsp").unwrap();
    assert!(!studio.plugin_installed_on_disk("yaml-lsp"));
    assert!(studio.plugin_registry.plugins().is_empty());
    assert!(studio.remove_installed_plugin("yaml-lsp").is_err());
}

#[test]
fn failed_install_is_visible_and_retryable() {
    let root = scratch("retry");
    let (_guard, _restore) = lock_env();
    let bin = root.join("bin");
    fake_npm(&bin, NPM_FAIL);
    prepend_path(&bin);
    let mut studio = studio_for(&root);

    studio.start_catalog_install("yaml-lsp").unwrap();
    wait_for_setup(&mut studio);
    let job = studio.catalog_setup.as_ref().unwrap();
    assert_eq!(job.phase, CatalogSetupPhase::Failed);
    assert_eq!(job.exit_code, Some(3));
    let error = job.error.clone().unwrap();
    assert!(error.contains("Install command exited"), "{error}");
    assert!(error.contains("fake npm failure"), "{error}");
    assert!(job.output.contains("more detail"), "{}", job.output);

    // The manifest was written, but no server exists and nothing claims ready.
    let row = studio
        .catalog_plugin_rows()
        .into_iter()
        .find(|row| row.id == "yaml-lsp")
        .unwrap();
    assert!(row.installed);
    assert!(!row.server_available);
    assert_eq!(row.setup, SetupState::InstalledServerMissing);

    // Fix the toolchain and retry: no duplicate manifest error, server appears.
    fake_npm(&bin, NPM_SUCCESS);
    studio.start_catalog_install("yaml-lsp").unwrap();
    wait_for_setup(&mut studio);
    let job = studio.catalog_setup.as_ref().unwrap();
    assert_eq!(job.phase, CatalogSetupPhase::Succeeded, "{:?}", job.error);
    let row = studio
        .catalog_plugin_rows()
        .into_iter()
        .find(|row| row.id == "yaml-lsp")
        .unwrap();
    assert!(row.server_available);
    assert_eq!(row.setup, SetupState::Ready);
}

#[test]
fn running_install_can_be_cancelled() {
    let root = scratch("cancel");
    let (_guard, _restore) = lock_env();
    let bin = root.join("bin");
    fake_npm(&bin, NPM_HANG);
    prepend_path(&bin);
    let mut studio = studio_for(&root);

    studio.start_catalog_install("yaml-lsp").unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        studio.poll();
        let running = studio
            .catalog_setup
            .as_ref()
            .is_some_and(|job| job.is_running());
        if running
            && studio
                .catalog_setup
                .as_ref()
                .is_some_and(|job| !job.output.is_empty())
        {
            break;
        }
        assert!(Instant::now() < deadline, "install did not start running");
        std::thread::sleep(Duration::from_millis(30));
    }
    studio.cancel_catalog_install();
    let job = studio.catalog_setup.as_ref().unwrap();
    assert_eq!(job.phase, CatalogSetupPhase::Cancelled);
    assert!(job.error.is_none());
    assert!(job.output.contains("fake npm started"), "{}", job.output);
    studio.poll();
    assert_eq!(
        studio.catalog_setup.as_ref().unwrap().phase,
        CatalogSetupPhase::Cancelled,
        "polling after cancel must not flip the phase"
    );
    assert!(studio.plugin_installed_on_disk("yaml-lsp"));
    let row = studio
        .catalog_plugin_rows()
        .into_iter()
        .find(|row| row.id == "yaml-lsp")
        .unwrap();
    assert!(!row.server_available);
    assert!(!row.setup.is_ready());
}

#[test]
fn missing_toolchain_and_manual_entries_report_clear_guidance() {
    let root = scratch("missing-toolchain");
    let (_guard, _restore) = lock_env();
    let bin = root.join("empty-bin");
    fs::create_dir_all(&bin).unwrap();
    // Replace PATH completely so npm cannot be found.
    std::env::set_var("PATH", &bin);
    let mut studio = studio_for(&root);

    let error = studio.start_catalog_install("yaml-lsp").unwrap_err();
    assert!(error.contains("Toolchain missing"), "{error}");
    assert!(error.contains("npm"), "{error}");
    let job = studio.catalog_setup.as_ref().unwrap();
    assert_eq!(job.phase, CatalogSetupPhase::Failed);
    assert!(job.error.as_deref().unwrap().contains("Toolchain missing"));
    let row = studio
        .catalog_plugin_rows()
        .into_iter()
        .find(|row| row.id == "yaml-lsp")
        .unwrap();
    assert!(row.installed);
    assert_eq!(row.setup, SetupState::ToolchainMissing("npm"));

    // Manual SDK entry: manifest written, setup returns guidance instead of
    // pretending the server is installed.
    let error = studio.start_catalog_install("xml-lsp").unwrap_err();
    assert!(error.contains("Guided setup is not available"), "{error}");
    assert!(error.contains("LemMinX"), "{error}");
    assert!(studio.plugin_installed_on_disk("xml-lsp"));
    let row = studio
        .catalog_plugin_rows()
        .into_iter()
        .find(|row| row.id == "xml-lsp")
        .unwrap();
    assert!(row.installed);
    assert!(!row.setup.is_ready());
}

#[test]
fn marketplace_download_failure_is_visible_and_does_not_install() {
    let root = scratch("marketplace-failure");
    let (_guard, _restore) = lock_env();
    let mut studio = studio_for(&root);
    let listing = root.join("marketplace.json");
    fs::write(
        &listing,
        r#"{"plugins": [{
            "id": "broken-fetch",
            "name": "Broken Fetch",
            "publisher": "acme",
            "version": "1.0.0",
            "description": "Unreachable manifest.",
            "tags": ["tool"],
            "download_url": "file:///C:/rstudio-definitely-missing-file.toml"
        }]}"#,
    )
    .unwrap();
    std::env::set_var("RUSTUDIO_MARKETPLACE", &listing);

    let error = studio
        .install_marketplace_plugin("broken-fetch")
        .unwrap_err();
    assert!(
        error.contains("download failed")
            || error.contains("could not run curl")
            || error.contains("could not read downloaded manifest"),
        "{error}"
    );
    assert!(!studio.plugin_installed_on_disk("broken-fetch"));
    assert!(studio.plugin_registry.plugins().is_empty());
}

#[test]
fn existing_server_is_reused_and_verified_without_running_an_installer() {
    let root = scratch("existing-server");
    let (_guard, _restore) = lock_env();
    let bin = root.join("bin");
    install_working_server(&bin);
    let mut studio = studio_for(&root);

    studio.start_catalog_install("yaml-lsp").unwrap();
    wait_for_setup(&mut studio);
    let job = studio.catalog_setup.as_ref().unwrap();
    assert_eq!(job.phase, CatalogSetupPhase::Succeeded, "{:?}", job.error);
    assert!(
        job.command.starts_with("verify yaml-language-server"),
        "an existing server must be verified, not reinstalled: {}",
        job.command
    );
    assert!(job.verified);
    assert!(studio.plugin_installed_on_disk("yaml-lsp"));
    assert_eq!(row_for(&studio, "yaml-lsp").setup, SetupState::Ready);
    assert!(studio.catalog_verified_on_machine("yaml-lsp"));
    assert!(studio
        .plugin_registry
        .plugins()
        .iter()
        .any(|id| id == "yaml-lsp"));
}

#[test]
fn failed_verification_stays_unready_and_retry_after_fixing_server_succeeds() {
    let root = scratch("failed-verify");
    let (_guard, _restore) = lock_env();
    let broken = root.join("broken-bin");
    install_broken_server(&broken);
    let mut studio = studio_for(&root);

    studio.start_catalog_install("yaml-lsp").unwrap();
    wait_for_setup(&mut studio);
    let job = studio.catalog_setup.as_ref().unwrap();
    assert_eq!(job.phase, CatalogSetupPhase::Failed, "{:?}", job.error);
    assert!(!job.verified);
    assert!(
        job.error.is_some(),
        "a failed verification must explain why"
    );
    assert!(studio.plugin_installed_on_disk("yaml-lsp"));
    assert!(!studio.catalog_verified_on_machine("yaml-lsp"));
    assert!(
        !studio
            .plugin_registry
            .plugins()
            .iter()
            .any(|id| id == "yaml-lsp"),
        "a plugin that failed verification must not be registered"
    );
    assert!(!row_for(&studio, "yaml-lsp").setup.is_ready());
    assert_eq!(
        row_for(&studio, "yaml-lsp").setup,
        SetupState::ServerPresent
    );

    // Fix the server and retry: setup reuses the now-working server.
    let good = root.join("good-bin");
    install_working_server(&good);
    studio.start_catalog_install("yaml-lsp").unwrap();
    wait_for_setup(&mut studio);
    let job = studio.catalog_setup.as_ref().unwrap();
    assert_eq!(job.phase, CatalogSetupPhase::Succeeded, "{:?}", job.error);
    assert_eq!(row_for(&studio, "yaml-lsp").setup, SetupState::Ready);
    assert!(studio
        .plugin_registry
        .plugins()
        .iter()
        .any(|id| id == "yaml-lsp"));
}

#[test]
fn verification_can_be_cancelled_and_duplicate_installs_are_prevented() {
    let root = scratch("cancel-verify");
    let (_guard, _restore) = lock_env();
    let bin = root.join("bin");
    install_working_server(&bin);
    std::env::set_var("RUSTUDIO_FAKE_LSP_INIT_DELAY_MS", "8000");
    let mut studio = studio_for(&root);

    studio.start_catalog_install("yaml-lsp").unwrap();
    studio.poll();
    let job = studio.catalog_setup.as_ref().unwrap();
    assert_eq!(job.phase, CatalogSetupPhase::Running);
    assert_eq!(job.stage, CatalogSetupStage::Verifying);

    // A duplicate install of the same plugin does not start another job.
    studio.start_catalog_install("yaml-lsp").unwrap();
    assert!(
        matches!(&studio.banner, Some(Banner::Info(message)) if message.contains("already being installed")),
        "duplicate install banner was {:?}",
        studio.banner
    );
    // A second plugin cannot start while one job is running.
    let error = studio.start_catalog_install("python-lsp").unwrap_err();
    assert!(
        error.contains("Another plugin installation is running"),
        "{error}"
    );

    studio.cancel_catalog_install();
    let job = studio.catalog_setup.as_ref().unwrap();
    assert_eq!(job.phase, CatalogSetupPhase::Cancelled);
    assert!(!job.is_running());
    studio.poll();
    assert_eq!(
        studio.catalog_setup.as_ref().unwrap().phase,
        CatalogSetupPhase::Cancelled,
        "polling after a cancelled verification must keep the Cancelled state"
    );
    assert!(!row_for(&studio, "yaml-lsp").setup.is_ready());
    assert!(!studio
        .plugin_registry
        .plugins()
        .iter()
        .any(|id| id == "yaml-lsp"));
    std::env::remove_var("RUSTUDIO_FAKE_LSP_INIT_DELAY_MS");
}

#[test]
fn verified_plugin_survives_restart_and_activates_for_a_matching_file() {
    let root = scratch("restart");
    let (_guard, _restore) = lock_env();
    let bin = root.join("bin");
    fake_npm(&bin, NPM_SUCCESS);
    prepend_path(&bin);
    let mut studio = studio_for(&root);
    let project = root.join("project");
    let file = project.join("config.yaml");
    fs::write(&file, "key: value\n").unwrap();
    studio.open_tab(&file);

    studio.start_catalog_install("yaml-lsp").unwrap();
    wait_for_setup(&mut studio);
    let job = studio.catalog_setup.as_ref().unwrap();
    assert_eq!(job.phase, CatalogSetupPhase::Succeeded, "{:?}", job.error);
    assert!(
        studio.lsp.is_some(),
        "opening a matching file after verification must start the language service: {:?}",
        studio.lsp_error
    );
    assert!(studio.catalog_verified_on_machine("yaml-lsp"));
    let evidence = studio.catalog_verified.get("yaml-lsp").cloned().unwrap();
    drop(studio);

    // Restart: a fresh Studio reads the persisted verification and reloads the registry.
    let mut restarted = studio_for(&root);
    restarted.load_default_plugins();
    assert!(restarted
        .plugin_registry
        .plugins()
        .iter()
        .any(|id| id == "yaml-lsp"));
    assert!(restarted.catalog_verified_on_machine("yaml-lsp"));
    assert_eq!(row_for(&restarted, "yaml-lsp").setup, SetupState::Ready);
    assert_eq!(restarted.catalog_verified.get("yaml-lsp"), Some(&evidence));
}

#[test]
fn failed_reverification_keeps_previous_record_but_never_reports_ready() {
    let root = scratch("failed-update");
    let (_guard, _restore) = lock_env();
    let bin = root.join("bin");
    install_working_server(&bin);
    let mut studio = studio_for(&root);
    studio.start_catalog_install("yaml-lsp").unwrap();
    wait_for_setup(&mut studio);
    assert_eq!(row_for(&studio, "yaml-lsp").setup, SetupState::Ready);
    let previous = studio.catalog_verified.get("yaml-lsp").cloned().unwrap();

    // A broken server appears earlier on PATH (simulating a bad update).
    let broken = root.join("broken-bin");
    install_broken_server(&broken);
    studio.start_catalog_install("yaml-lsp").unwrap();
    wait_for_setup(&mut studio);
    let job = studio.catalog_setup.as_ref().unwrap();
    assert_eq!(job.phase, CatalogSetupPhase::Failed, "{:?}", job.error);
    assert!(!job.verified);
    // The earlier evidence record is kept, but the changed server does not
    // match its fingerprint, so the plugin is not reported Ready.
    assert_eq!(studio.catalog_verified.get("yaml-lsp"), Some(&previous));
    assert!(!studio.catalog_verified_on_machine("yaml-lsp"));
    assert!(!row_for(&studio, "yaml-lsp").setup.is_ready());
    assert!(studio.plugin_installed_on_disk("yaml-lsp"));

    // Restoring a working server lets a retry reach Ready again.
    let restored = root.join("restored-bin");
    install_working_server(&restored);
    studio.start_catalog_install("yaml-lsp").unwrap();
    wait_for_setup(&mut studio);
    let job = studio.catalog_setup.as_ref().unwrap();
    assert_eq!(job.phase, CatalogSetupPhase::Succeeded, "{:?}", job.error);
    assert!(studio.catalog_verified_on_machine("yaml-lsp"));
    assert_eq!(row_for(&studio, "yaml-lsp").setup, SetupState::Ready);
}

#[test]
fn tool_window_entry_installs_and_verifies_with_a_tool_probe() {
    let root = scratch("tool-entry");
    let (_guard, _restore) = lock_env();
    let bin = root.join("bin");
    fake_npm(&bin, NPM_SUCCESS);
    // A fake pip that installs `yamllint` as the fake LSP binary, which exits
    // cleanly when invoked with a version flag and closed stdin.
    fs::copy(fake_lsp_path(), bin.join("server.template")).unwrap();
    fs::write(
        bin.join("pip.cmd"),
        "@echo off\r\ncopy /Y \"%~dp0server.template\" \"%~dp0yamllint.exe\" >nul\r\nexit /b 0\r\n",
    )
    .unwrap();
    prepend_path(&bin);
    let mut studio = studio_for(&root);

    studio.start_catalog_install("yamllint").unwrap();
    wait_for_setup(&mut studio);
    let job = studio.catalog_setup.as_ref().unwrap();
    assert_eq!(job.phase, CatalogSetupPhase::Succeeded, "{:?}", job.error);
    assert!(
        job.command.starts_with("pip install --prefix"),
        "{}",
        job.command
    );
    let row = row_for(&studio, "yamllint");
    assert!(row.server_available);
    assert_eq!(row.setup, SetupState::Ready);
    assert!(studio
        .plugin_registry
        .plugins()
        .iter()
        .any(|id| id == "yamllint"));
}

#[test]
fn catalog_metadata_covers_all_entries_without_overstating_verification() {
    let entries = plugincatalog::entries();
    assert!(entries.len() >= 100, "{}", entries.len());
    let mut verified = 0;
    for entry in entries {
        let meta = plugincatalog::metadata(entry.id)
            .unwrap_or_else(|| panic!("{} has no metadata", entry.id));
        if meta.verification.is_server_verified() {
            verified += 1;
            assert!(!meta.verification.capabilities().is_empty());
        } else {
            assert!(meta
                .verification
                .label()
                .contains("manifest validated only"));
        }
    }
    assert_eq!(verified, 55);
    let entry = plugincatalog::entry("yaml-lsp").unwrap();
    assert!(!entry.manifest.is_empty());
}
