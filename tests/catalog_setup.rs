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

/// Replace PATH with the test directory plus the Windows system folders.
///
/// The guided-setup tests must not see a real language server that happens
/// to be installed on the developer machine's PATH. Production resolution is
/// unchanged; only the test process PATH is isolated here. The system folders
/// stay available so `cmd.exe` and its built-in commands still run the fake
/// `.cmd` shims.
fn prepend_path(dir: &Path) {
    let system_root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:\\Windows"));
    let entries = vec![
        dir.to_path_buf(),
        system_root.join("System32"),
        system_root,
    ];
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

const NPM_SUCCESS: &str = "echo fake npm install %*\r\ncopy /Y \"%~dp0server.template\" \"%~dp0jest.exe\" >nul\r\nexit /b 0";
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

/// Place a working fake `jest.exe` on PATH.
fn install_working_server(dir: &Path) {
    fs::create_dir_all(dir).unwrap();
    fs::copy(fake_lsp_path(), dir.join("jest.exe")).unwrap();
    prepend_path(dir);
}

/// Place a server that exits without answering initialize earlier on PATH.
fn install_broken_server(dir: &Path) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("jest.cmd"), BROKEN_SERVER).unwrap();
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
        .find(|row| row.id == "jest")
        .unwrap();
    assert!(!before.installed);
    assert_eq!(before.setup, SetupState::NotInstalled);

    studio.start_catalog_install("jest").unwrap();
    wait_for_setup(&mut studio);
    let job = studio.catalog_setup.as_ref().unwrap();
    assert_eq!(job.phase, CatalogSetupPhase::Succeeded, "{:?}", job.error);
    assert_eq!(job.exit_code, Some(0));
    assert!(job.output.contains("fake npm install"), "{}", job.output);
    assert!(job.command.starts_with("npm install --global --prefix"));
    assert!(job.command.contains("jest"));

    // Manifest + server executable exist, and the registry was reloaded.
    assert!(studio.plugin_installed_on_disk("jest"));
    assert!(plugincatalog::server_available(
        plugincatalog::entry("jest").unwrap()
    ));
    assert!(studio
        .plugin_registry
        .plugins()
        .iter()
        .any(|id| id == "jest"));
    let row = studio
        .catalog_plugin_rows()
        .into_iter()
        .find(|row| row.id == "jest")
        .unwrap();
    assert!(row.installed);
    assert!(row.server_available);
    // The fake server answered initialize/shutdown on this machine.
    assert_eq!(row.setup, SetupState::Ready);
    assert!(row.setup.is_ready());

    // Disable removes it from the registry; enable brings it back.
    studio
        .set_catalog_plugin_enabled("jest", false)
        .unwrap();
    assert!(!studio
        .plugin_registry
        .plugins()
        .iter()
        .any(|id| id == "jest"));
    let row = studio
        .catalog_plugin_rows()
        .into_iter()
        .find(|row| row.id == "jest")
        .unwrap();
    assert!(row.disabled);
    assert_eq!(row.setup, SetupState::Disabled);
    studio.set_catalog_plugin_enabled("jest", true).unwrap();
    assert!(studio
        .plugin_registry
        .plugins()
        .iter()
        .any(|id| id == "jest"));

    // Remove deletes the folder and reloads the empty registry.
    studio.remove_installed_plugin("jest").unwrap();
    assert!(!studio.plugin_installed_on_disk("jest"));
    assert!(studio.plugin_registry.plugins().is_empty());
    assert!(studio.remove_installed_plugin("jest").is_err());
}

#[test]
fn failed_install_is_visible_and_retryable() {
    let root = scratch("retry");
    let (_guard, _restore) = lock_env();
    let bin = root.join("bin");
    fake_npm(&bin, NPM_FAIL);
    prepend_path(&bin);
    let mut studio = studio_for(&root);

    studio.start_catalog_install("jest").unwrap();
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
        .find(|row| row.id == "jest")
        .unwrap();
    assert!(row.installed);
    assert!(!row.server_available);
    assert_eq!(row.setup, SetupState::InstalledServerMissing);

    // Fix the toolchain and retry: no duplicate manifest error, server appears.
    fake_npm(&bin, NPM_SUCCESS);
    studio.start_catalog_install("jest").unwrap();
    wait_for_setup(&mut studio);
    let job = studio.catalog_setup.as_ref().unwrap();
    assert_eq!(job.phase, CatalogSetupPhase::Succeeded, "{:?}", job.error);
    let row = studio
        .catalog_plugin_rows()
        .into_iter()
        .find(|row| row.id == "jest")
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

    studio.start_catalog_install("jest").unwrap();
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
    assert!(studio.plugin_installed_on_disk("jest"));
    let row = studio
        .catalog_plugin_rows()
        .into_iter()
        .find(|row| row.id == "jest")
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

    let error = studio.start_catalog_install("jest").unwrap_err();
    assert!(error.contains("Toolchain missing"), "{error}");
    assert!(error.contains("npm"), "{error}");
    let job = studio.catalog_setup.as_ref().unwrap();
    assert_eq!(job.phase, CatalogSetupPhase::Failed);
    assert!(job.error.as_deref().unwrap().contains("Toolchain missing"));
    let row = studio
        .catalog_plugin_rows()
        .into_iter()
        .find(|row| row.id == "jest")
        .unwrap();
    assert!(row.installed);
    assert_eq!(row.setup, SetupState::ToolchainMissing("npm"));

    // Manual SDK entry: manifest written, setup returns guidance instead of
    // pretending the server is installed.
    let error = studio.start_catalog_install("ktlint").unwrap_err();
    assert!(error.contains("Guided setup is not available"), "{error}");
    assert!(error.contains("ktlint"), "{error}");
    assert!(studio.plugin_installed_on_disk("ktlint"));
    let row = studio
        .catalog_plugin_rows()
        .into_iter()
        .find(|row| row.id == "ktlint")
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

    studio.start_catalog_install("jest").unwrap();
    wait_for_setup(&mut studio);
    let job = studio.catalog_setup.as_ref().unwrap();
    assert_eq!(job.phase, CatalogSetupPhase::Succeeded, "{:?}", job.error);
    assert!(
        job.command.starts_with("verify jest"),
        "an existing server must be verified, not reinstalled: {}",
        job.command
    );
    assert!(job.verified);
    assert!(studio.plugin_installed_on_disk("jest"));
    assert_eq!(row_for(&studio, "jest").setup, SetupState::Ready);
    assert!(studio.catalog_verified_on_machine("jest"));
    assert!(studio
        .plugin_registry
        .plugins()
        .iter()
        .any(|id| id == "jest"));
}

#[test]
fn failed_verification_stays_unready_and_retry_after_fixing_server_succeeds() {
    let root = scratch("failed-verify");
    let (_guard, _restore) = lock_env();
    let broken = root.join("broken-bin");
    install_broken_server(&broken);
    let mut studio = studio_for(&root);

    studio.start_catalog_install("jest").unwrap();
    wait_for_setup(&mut studio);
    let job = studio.catalog_setup.as_ref().unwrap();
    assert_eq!(job.phase, CatalogSetupPhase::Failed, "{:?}", job.error);
    assert!(!job.verified);
    assert!(
        job.error.is_some(),
        "a failed verification must explain why"
    );
    assert!(studio.plugin_installed_on_disk("jest"));
    assert!(!studio.catalog_verified_on_machine("jest"));
    assert!(
        !studio
            .plugin_registry
            .plugins()
            .iter()
            .any(|id| id == "jest"),
        "a plugin that failed verification must not be registered"
    );
    assert!(!row_for(&studio, "jest").setup.is_ready());
    assert_eq!(
        row_for(&studio, "jest").setup,
        SetupState::ServerPresent
    );

    // Fix the server and retry: setup reuses the now-working server.
    let good = root.join("good-bin");
    install_working_server(&good);
    studio.start_catalog_install("jest").unwrap();
    wait_for_setup(&mut studio);
    let job = studio.catalog_setup.as_ref().unwrap();
    assert_eq!(job.phase, CatalogSetupPhase::Succeeded, "{:?}", job.error);
    assert_eq!(row_for(&studio, "jest").setup, SetupState::Ready);
    assert!(studio
        .plugin_registry
        .plugins()
        .iter()
        .any(|id| id == "jest"));
}

#[test]
fn verification_can_be_cancelled_and_duplicate_installs_are_prevented() {
    let root = scratch("cancel-verify");
    let (_guard, _restore) = lock_env();
    let bin = root.join("bin");
    install_working_server(&bin);
    std::env::set_var("RUSTUDIO_FAKE_LSP_INIT_DELAY_MS", "8000");
    let mut studio = studio_for(&root);

    studio.start_catalog_install("jest").unwrap();
    studio.poll();
    let job = studio.catalog_setup.as_ref().unwrap();
    assert_eq!(job.phase, CatalogSetupPhase::Running);
    assert_eq!(job.stage, CatalogSetupStage::Verifying);

    // A duplicate install of the same plugin does not start another job.
    studio.start_catalog_install("jest").unwrap();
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
    assert!(!row_for(&studio, "jest").setup.is_ready());
    assert!(!studio
        .plugin_registry
        .plugins()
        .iter()
        .any(|id| id == "jest"));
    std::env::remove_var("RUSTUDIO_FAKE_LSP_INIT_DELAY_MS");
}

#[test]
fn verified_plugin_survives_restart_and_is_registered_for_a_matching_file() {
    let root = scratch("restart");
    let (_guard, _restore) = lock_env();
    let bin = root.join("bin");
    fake_npm(&bin, NPM_SUCCESS);
    prepend_path(&bin);
    let mut studio = studio_for(&root);
    let project = root.join("project");
    let file = project.join("app.js");
    fs::write(&file, "const value = 1;\n").unwrap();
    studio.open_tab(&file);

    studio.start_catalog_install("jest").unwrap();
    wait_for_setup(&mut studio);
    let job = studio.catalog_setup.as_ref().unwrap();
    assert_eq!(job.phase, CatalogSetupPhase::Succeeded, "{:?}", job.error);
    assert_eq!(row_for(&studio, "jest").setup, SetupState::Ready);
    assert!(studio.catalog_verified_on_machine("jest"));
    let evidence = studio.catalog_verified.get("jest").cloned().unwrap();
    drop(studio);

    // Restart: a fresh Studio reads the persisted verification and reloads the registry.
    let mut restarted = studio_for(&root);
    restarted.load_default_plugins();
    assert!(restarted
        .plugin_registry
        .plugins()
        .iter()
        .any(|id| id == "jest"));
    assert!(restarted.catalog_verified_on_machine("jest"));
    assert_eq!(row_for(&restarted, "jest").setup, SetupState::Ready);
    assert_eq!(restarted.catalog_verified.get("jest"), Some(&evidence));
}

#[test]
fn failed_reverification_keeps_previous_record_but_never_reports_ready() {
    let root = scratch("failed-update");
    let (_guard, _restore) = lock_env();
    let bin = root.join("bin");
    install_working_server(&bin);
    let mut studio = studio_for(&root);
    studio.start_catalog_install("jest").unwrap();
    wait_for_setup(&mut studio);
    assert_eq!(row_for(&studio, "jest").setup, SetupState::Ready);
    let previous = studio.catalog_verified.get("jest").cloned().unwrap();

    // A broken server appears earlier on PATH (simulating a bad update).
    let broken = root.join("broken-bin");
    install_broken_server(&broken);
    studio.start_catalog_install("jest").unwrap();
    wait_for_setup(&mut studio);
    let job = studio.catalog_setup.as_ref().unwrap();
    assert_eq!(job.phase, CatalogSetupPhase::Failed, "{:?}", job.error);
    assert!(!job.verified);
    // The earlier evidence record is kept, but the changed server does not
    // match its fingerprint, so the plugin is not reported Ready.
    assert_eq!(studio.catalog_verified.get("jest"), Some(&previous));
    assert!(!studio.catalog_verified_on_machine("jest"));
    assert!(!row_for(&studio, "jest").setup.is_ready());
    assert!(studio.plugin_installed_on_disk("jest"));

    // Restoring a working server lets a retry reach Ready again.
    let restored = root.join("restored-bin");
    install_working_server(&restored);
    studio.start_catalog_install("jest").unwrap();
    wait_for_setup(&mut studio);
    let job = studio.catalog_setup.as_ref().unwrap();
    assert_eq!(job.phase, CatalogSetupPhase::Succeeded, "{:?}", job.error);
    assert!(studio.catalog_verified_on_machine("jest"));
    assert_eq!(row_for(&studio, "jest").setup, SetupState::Ready);
}

#[test]
fn tool_window_entry_installs_and_verifies_with_a_tool_probe() {
    let root = scratch("tool-entry");
    let (_guard, _restore) = lock_env();
    let bin = root.join("bin");
    fake_npm(&bin, NPM_SUCCESS);
    // A fake pip that installs `behave` as the fake LSP binary, which exits
    // cleanly when invoked with a version flag and closed stdin.
    fs::copy(fake_lsp_path(), bin.join("server.template")).unwrap();
    fs::write(
        bin.join("pip.cmd"),
        "@echo off\r\ncopy /Y \"%~dp0server.template\" \"%~dp0behave.exe\" >nul\r\nexit /b 0\r\n",
    )
    .unwrap();
    prepend_path(&bin);
    let mut studio = studio_for(&root);

    studio.start_catalog_install("behave").unwrap();
    wait_for_setup(&mut studio);
    let job = studio.catalog_setup.as_ref().unwrap();
    assert_eq!(job.phase, CatalogSetupPhase::Succeeded, "{:?}", job.error);
    assert!(
        job.command.starts_with("pip install --prefix"),
        "{}",
        job.command
    );
    let row = row_for(&studio, "behave");
    assert!(row.server_available);
    assert_eq!(row.setup, SetupState::Ready);
    assert!(studio
        .plugin_registry
        .plugins()
        .iter()
        .any(|id| id == "behave"));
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
    // 55 prior real-tool/real-server entries plus 74 native shared-server
    // entries (minus 7 overlap) = 122, plus 59 newly verified Batch C-G
    // native devtools entries (39 of 98 were already verified as external CLIs).
    assert_eq!(verified, 181);
    let entry = plugincatalog::entry("jest").unwrap();
    assert!(!entry.manifest.is_empty());
}

// --- Background discovery regression tests -------------------------------

use rstudio::plugin_discovery::{
    DiscoveryProvider, DiscoverySnapshot, InstalledFilter, LocalDiscovery,
};
use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Condvar};

#[derive(Default)]
struct GateState {
    entered: usize,
    released: bool,
}

/// Deterministic worker gate: proves the visible surface returns while a
/// discovery pass is still running and that only one pass is in flight.
struct Gate {
    state: Mutex<GateState>,
    cv: Condvar,
}

impl Gate {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(GateState::default()),
            cv: Condvar::new(),
        })
    }

    fn wait(&self) {
        let mut state = self.state.lock().unwrap();
        state.entered += 1;
        self.cv.notify_all();
        while !state.released {
            let (next, timeout) = self
                .cv
                .wait_timeout(state, Duration::from_secs(10))
                .unwrap();
            state = next;
            if timeout.timed_out() {
                break;
            }
        }
    }

    fn wait_until_entered(&self, count: usize) {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut state = self.state.lock().unwrap();
        while state.entered < count {
            let remaining = deadline.saturating_duration_since(Instant::now());
            assert!(!remaining.is_zero(), "discovery worker never started");
            let (next, _) = self.cv.wait_timeout(state, remaining).unwrap();
            state = next;
        }
    }

    fn release(&self) {
        let mut state = self.state.lock().unwrap();
        state.released = true;
        self.cv.notify_all();
    }
}

impl Drop for Gate {
    fn drop(&mut self) {
        if let Ok(mut state) = self.state.lock() {
            state.released = true;
            self.cv.notify_all();
        }
    }
}

struct FixtureProvider {
    calls: Arc<AtomicUsize>,
    gate: Option<Arc<Gate>>,
    fail: Arc<AtomicBool>,
    available: Arc<AtomicBool>,
    installed: Vec<String>,
    disabled: Vec<String>,
}

impl FixtureProvider {
    fn new() -> Self {
        Self {
            calls: Arc::new(AtomicUsize::new(0)),
            gate: None,
            fail: Arc::new(AtomicBool::new(false)),
            available: Arc::new(AtomicBool::new(false)),
            installed: Vec::new(),
            disabled: Vec::new(),
        }
    }
}

impl DiscoveryProvider for FixtureProvider {
    fn discover(&self, generation: u64) -> Result<DiscoverySnapshot, String> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if let Some(gate) = &self.gate {
            gate.wait();
        }
        if self.fail.load(Ordering::SeqCst) {
            return Err("fixture discovery failed".to_string());
        }
        let available = self.available.load(Ordering::SeqCst);
        let rows: Vec<_> = plugincatalog::entries()
            .iter()
            .map(|entry| {
                let installed = self.installed.iter().any(|id| id == entry.id);
                let disabled = installed && self.disabled.iter().any(|id| id == entry.id);
                let server_available = available && entry.id == "rust-analyzer";
                let setup = if disabled {
                    SetupState::Disabled
                } else if installed && matches!(entry.id, "typescript-lsp") {
                    SetupState::ServerPresent
                } else if installed {
                    SetupState::Ready
                } else if server_available {
                    SetupState::ServerPresent
                } else {
                    SetupState::NotInstalled
                };
                rstudio::studio::CatalogPluginRow {
                    id: entry.id.to_string(),
                    installed,
                    disabled,
                    needs_update: false,
                    server_available,
                    setup,
                }
            })
            .collect();
        let entry_count = rows.len();
        let mut snapshot = DiscoverySnapshot::from_rows(generation, rows);
        snapshot.stats.entries = entry_count;
        snapshot
            .marketplace_tools
            .insert("fixture-marketplace-tool".to_string(), true);
        Ok(snapshot)
    }
}

fn wait_for_discovery(studio: &mut Studio) -> Option<Arc<DiscoverySnapshot>> {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        studio.poll_plugin_discovery();
        if !studio.discovery_pending() {
            return studio.discovery_snapshot();
        }
        assert!(
            Instant::now() < deadline,
            "background discovery did not finish"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn row_in(snapshot: &DiscoverySnapshot, id: &str) -> rstudio::studio::CatalogPluginRow {
    snapshot
        .rows
        .iter()
        .find(|row| row.id == id)
        .unwrap_or_else(|| panic!("catalog row {id} missing"))
        .clone()
}

#[test]
fn discovery_runs_in_background_once_and_returns_cached_snapshot() {
    let root = scratch("discovery-async");
    let (_guard, _restore) = lock_env();
    let mut studio = studio_for(&root);
    let gate = Gate::new();
    let provider = FixtureProvider {
        gate: Some(gate.clone()),
        available: Arc::new(AtomicBool::new(true)),
        ..FixtureProvider::new()
    };
    let calls = provider.calls.clone();
    studio.set_discovery_provider(Some(Arc::new(provider)));

    // First visible frame must paint static catalog metadata immediately even
    // though the worker is blocked; it must not wait on PATH/executable work.
    let started = Instant::now();
    let placeholder = studio.catalog_ui_snapshot();
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "catalog UI blocked for {:?}",
        started.elapsed()
    );
    assert_eq!(placeholder.generation, 0);
    assert!(placeholder.rows.len() >= 100);
    assert!(studio.discovery_pending());
    gate.wait_until_entered(1);
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    // Repeated visible frames while one pass is in flight never spawn a
    // second worker.
    for _ in 0..5 {
        let again = studio.catalog_ui_snapshot();
        assert_eq!(again.generation, 0);
        studio.ensure_plugin_discovery();
    }
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    gate.release();
    let snapshot = wait_for_discovery(&mut studio).expect("discovery succeeds");
    assert_eq!(snapshot.generation, studio.discovery_generation());
    assert_eq!(snapshot.rows.len(), plugincatalog::entries().len());
    assert!(row_in(&snapshot, "rust-analyzer").server_available);
    assert!(snapshot.stats.entries >= 100);
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    // Cached status: painting again does not rerun discovery or rebuild the
    // immutable snapshot.
    let cached = studio.catalog_ui_snapshot();
    assert!(Arc::ptr_eq(&snapshot, &cached));
    studio.ensure_plugin_discovery();
    assert!(!studio.discovery_pending());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn failed_discovery_is_bounded_and_refresh_recovers() {
    let root = scratch("discovery-failure");
    let (_guard, _restore) = lock_env();
    let mut studio = studio_for(&root);
    let provider = FixtureProvider {
        fail: Arc::new(AtomicBool::new(true)),
        ..FixtureProvider::new()
    };
    let calls = provider.calls.clone();
    let fail = provider.fail.clone();
    studio.set_discovery_provider(Some(Arc::new(provider)));

    let placeholder = studio.catalog_ui_snapshot();
    assert_eq!(placeholder.generation, 0);
    assert!(wait_for_discovery(&mut studio).is_none());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(studio
        .discovery_error
        .as_deref()
        .unwrap_or_default()
        .contains("fixture discovery failed"));

    // A failed generation is not retried on every repaint (no worker loop),
    // and the UI keeps rendering the static placeholder.
    for _ in 0..5 {
        let snapshot = studio.catalog_ui_snapshot();
        assert_eq!(snapshot.generation, 0);
        studio.ensure_plugin_discovery();
    }
    std::thread::sleep(Duration::from_millis(30));
    studio.poll_plugin_discovery();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(!studio.discovery_pending());

    // Explicit Refresh clears the error and starts one fresh pass.
    fail.store(false, Ordering::SeqCst);
    studio.refresh_plugin_discovery();
    assert!(studio.discovery_error.is_none());
    let _ = studio.catalog_ui_snapshot();
    let snapshot = wait_for_discovery(&mut studio).expect("retry succeeds");
    assert!(studio.discovery_error.is_none());
    assert_eq!(snapshot.generation, studio.discovery_generation());
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    let _ = fs::remove_dir_all(&root);
}

struct LocalFixtureProvider {
    calls: Arc<AtomicUsize>,
    plugins_dir: Option<PathBuf>,
    bin: PathBuf,
}

impl DiscoveryProvider for LocalFixtureProvider {
    fn discover(&self, generation: u64) -> Result<DiscoverySnapshot, String> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let resolver = rstudio::pluginlsp::ResolveEnv::from_dirs(
            vec![self.bin.clone()],
            vec![".exe".to_string(), ".cmd".to_string(), String::new()],
        );
        let discovery = LocalDiscovery::with_resolver(
            self.plugins_dir.clone(),
            resolver,
            HashMap::new(),
            HashMap::new(),
            Arc::new(Vec::new()),
        );
        discovery.discover(generation)
    }
}

#[test]
fn refresh_detects_new_tools_and_install_toggle_remove_invalidate() {
    let root = scratch("discovery-refresh");
    let (_guard, _restore) = lock_env();
    let mut studio = studio_for(&root);
    let plugins_dir = root.join("appdata").join("RustStudio").join("plugins");
    let bin = root.join("bin");
    fs::create_dir_all(&plugins_dir).unwrap();
    fs::create_dir_all(&bin).unwrap();
    let provider = LocalFixtureProvider {
        calls: Arc::new(AtomicUsize::new(0)),
        plugins_dir: Some(plugins_dir.clone()),
        bin: bin.clone(),
    };
    let calls = provider.calls.clone();
    studio.set_discovery_provider(Some(Arc::new(provider)));

    let _ = studio.catalog_ui_snapshot();
    let first = wait_for_discovery(&mut studio).expect("first pass");
    assert!(!row_in(&first, "rust-analyzer").server_available);
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    // A tool installed while the IDE stays open is found by explicit Refresh
    // because each pass snapshots PATH/dirs afresh instead of reusing a stale
    // resolver cache.
    // rust-analyzer is a native catalog plugin, so its routed server name is
    // the shared native executable.
    fs::write(bin.join("rstudio-lang-lsp.exe"), "stub").unwrap();
    let generation_before = studio.discovery_generation();
    studio.refresh_plugin_discovery();
    assert!(studio.discovery_generation() > generation_before);
    assert!(studio.discovery_snapshot().is_none());
    let _ = studio.catalog_ui_snapshot();
    let refreshed = wait_for_discovery(&mut studio).expect("refresh pass");
    assert!(row_in(&refreshed, "rust-analyzer").server_available);
    assert_eq!(calls.load(Ordering::SeqCst), 2);

    // Install/reload invalidates and the fresh pass reports the plugin.
    let entry = plugincatalog::entry("jest").unwrap();
    let fixture = plugins_dir.join(entry.id);
    fs::create_dir_all(&fixture).unwrap();
    fs::write(fixture.join("plugin.toml"), entry.manifest).unwrap();
    let generation_before = studio.discovery_generation();
    studio.reload_plugins().unwrap();
    assert!(studio.discovery_generation() > generation_before);
    assert!(studio.discovery_snapshot().is_none());
    let _ = studio.catalog_ui_snapshot();
    let installed = wait_for_discovery(&mut studio).expect("install pass");
    let row = row_in(&installed, "jest");
    assert!(row.installed);
    assert!(!row.disabled);

    // Disable invalidates and the next pass reports the disabled state.
    let generation_before = studio.discovery_generation();
    studio
        .set_catalog_plugin_enabled("jest", false)
        .unwrap();
    assert!(studio.discovery_generation() > generation_before);
    assert!(studio.discovery_snapshot().is_none());
    let _ = studio.catalog_ui_snapshot();
    let disabled = wait_for_discovery(&mut studio).expect("disable pass");
    let row = row_in(&disabled, "jest");
    assert!(row.installed && row.disabled);
    assert_eq!(row.setup, SetupState::Disabled);

    // Enable invalidates too.
    let generation_before = studio.discovery_generation();
    studio.set_catalog_plugin_enabled("jest", true).unwrap();
    assert!(studio.discovery_generation() > generation_before);
    let _ = studio.catalog_ui_snapshot();
    let enabled = wait_for_discovery(&mut studio).expect("enable pass");
    let row = row_in(&enabled, "jest");
    assert!(row.installed && !row.disabled);

    // Remove invalidates; the removed plugin is no longer reported installed.
    let generation_before = studio.discovery_generation();
    studio.remove_installed_plugin("jest").unwrap();
    assert!(studio.discovery_generation() > generation_before);
    assert!(studio.discovery_snapshot().is_none());
    let _ = studio.catalog_ui_snapshot();
    let removed = wait_for_discovery(&mut studio).expect("remove pass");
    assert!(!row_in(&removed, "jest").installed);
    assert_eq!(calls.load(Ordering::SeqCst), 6);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn cached_catalog_and_marketplace_filters_match_entries() {
    let root = scratch("discovery-filters");
    let (_guard, _restore) = lock_env();
    let mut studio = studio_for(&root);
    let provider = FixtureProvider {
        installed: vec![
            "dart-flutter".to_string(),
            "python-lsp".to_string(),
            "typescript-lsp".to_string(),
        ],
        disabled: vec!["python-lsp".to_string()],
        ..FixtureProvider::new()
    };
    studio.set_discovery_provider(Some(Arc::new(provider)));
    let _ = studio.catalog_ui_snapshot();
    let snapshot = wait_for_discovery(&mut studio).expect("filter snapshot");

    // Installed-tab filters only consider installed rows.
    let all = studio.plugin_filtered_indices(false, "", InstalledFilter::All);
    assert_eq!(all.len(), 3);
    let all_again = studio.plugin_filtered_indices(false, "", InstalledFilter::All);
    assert!(
        Arc::ptr_eq(&all, &all_again),
        "filter result must be cached"
    );
    assert!(all.iter().all(|index| snapshot.rows[*index].installed));
    let enabled = studio.plugin_filtered_indices(false, "", InstalledFilter::Enabled);
    assert_eq!(enabled.len(), 2);
    assert!(enabled.iter().all(|index| !snapshot.rows[*index].disabled));
    let disabled = studio.plugin_filtered_indices(false, "", InstalledFilter::Disabled);
    assert_eq!(disabled.len(), 1);
    assert_eq!(snapshot.rows[disabled[0]].id, "python-lsp");
    let needs = studio.plugin_filtered_indices(false, "", InstalledFilter::NeedsSetup);
    assert_eq!(needs.len(), 1);
    assert_eq!(snapshot.rows[needs[0]].id, "typescript-lsp");

    // Catalog-tab search is case-insensitive across cached lowercase fields.
    let catalog = studio.plugin_filtered_indices(true, "  TYPESCRIPT ", InstalledFilter::All);
    assert!(catalog
        .iter()
        .any(|index| snapshot.rows[*index].id == "typescript-lsp"));
    let installed_search = studio.plugin_filtered_indices(false, "Python", InstalledFilter::All);
    assert_eq!(installed_search.len(), 1);
    assert_eq!(snapshot.rows[installed_search[0]].id, "python-lsp");
    let none = studio.plugin_filtered_indices(false, "no-such-plugin", InstalledFilter::All);
    assert!(none.is_empty());

    // Marketplace search/category/toggle filters and cached counts.
    studio.marketplace_query = "VUE".to_string();
    let (cards, _search) = studio.marketplace_ui();
    let (filtered, verified_count, _ready_count) =
        studio.marketplace_filtered_view(false, false, false);
    assert!(!filtered.is_empty());
    assert!(filtered.iter().any(|index| cards[*index].id == "vue"));
    assert!(filtered.iter().all(|index| {
        let card = &cards[*index];
        let haystack = format!(
            "{} {} {} {} {} {}",
            card.id,
            card.name,
            card.publisher,
            card.description,
            card.category,
            card.tags.join(" ")
        )
        .to_lowercase();
        haystack.contains("vue")
    }));
    let expected_verified = filtered
        .iter()
        .filter(|index| !cards[**index].verified.is_empty())
        .count();
    assert_eq!(verified_count, expected_verified);

    studio.marketplace_query.clear();
    studio.marketplace_category = "Web & Frontend".to_string();
    let (web, _, _) = studio.marketplace_filtered_view(false, false, false);
    assert!(!web.is_empty());
    assert!(web
        .iter()
        .all(|index| cards[*index].category == "Web & Frontend"));
    assert!(web.iter().any(|index| cards[*index].id == "vue"));
    let (web_again, _, _) = studio.marketplace_filtered_view(false, false, false);
    assert!(
        Arc::ptr_eq(&web, &web_again),
        "marketplace filter must be cached"
    );

    let (installed_only, _, _) = studio.marketplace_filtered_view(true, false, false);
    assert!(installed_only.is_empty());
    let (ready_only, _, _) = studio.marketplace_filtered_view(false, false, true);
    assert!(ready_only.is_empty());
    studio.marketplace_query = "no-such-marketplace-plugin".to_string();
    let (none, verified, ready) = studio.marketplace_filtered_view(false, false, false);
    assert!(none.is_empty());
    assert_eq!((verified, ready), (0, 0));
    let _ = fs::remove_dir_all(&root);
}
