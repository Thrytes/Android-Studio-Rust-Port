//! Managed REMU virtual device: launch, stop byte and state in `Studio`.
//!
//! `fake-remu` stands in for `remu.exe`; `fake-adb` stands in for adb so no
//! real VM or device is touched. All scratch files stay inside the project
//! tree under `target/tmp`.
//!
//! `FAKE_REMU_*` and `FAKE_ADB_*` are process environment variables, so every
//! test in this binary takes `ENV_LOCK` before it changes them or spawns a
//! child that reads them.

#![cfg(windows)]

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use rstudio::emulator::EmulatorState;
use rstudio::remu::{RemuConfig, RemuSession};
use rstudio::studio::{Banner, Studio};

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn env_lock() -> MutexGuard<'static, ()> {
    ENV_LOCK.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// Sets one environment variable for a test and restores the old value on drop.
struct EnvVar {
    key: &'static str,
    old: Option<OsString>,
}

impl EnvVar {
    fn set(key: &'static str, value: impl AsRef<std::ffi::OsStr>) -> Self {
        let old = std::env::var_os(key);
        std::env::set_var(key, value);
        Self { key, old }
    }

    fn update(&mut self, value: impl AsRef<std::ffi::OsStr>) {
        std::env::set_var(self.key, value);
    }
}

impl Drop for EnvVar {
    fn drop(&mut self) {
        match self.old.take() {
            Some(value) => std::env::set_var(self.key, value),
            None => std::env::remove_var(self.key),
        }
    }
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        // Keep scratch folders inside the project, never in the C: user temp.
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("tmp")
            .join(format!(
                "rstudio-remu-it-{}-{}-{}",
                std::process::id(),
                name,
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|elapsed| elapsed.as_nanos())
                    .unwrap_or(0)
            ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn fake_remu() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_fake-remu"))
}

fn fake_adb() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_fake-adb"))
}

fn studio_for(root: &Path) -> Studio {
    let mut studio = Studio::new(PathBuf::from("rstudio-not-used-here.exe"));
    studio.restore_session = false;
    studio.recovery_root = root.join("recovery");
    studio.load_project(root);
    studio
}

fn use_fake_adb(studio: &mut Studio, root: &Path) {
    studio.sdk_location = Some(rstudio::sdk::SdkLocation {
        root: root.to_path_buf(),
        adb: Some(fake_adb()),
        emulator: None,
        avdmanager: None,
        sdkmanager: None,
    });
}

/// Poll `Studio` like the window frame loop until `ready` holds or time runs out.
fn wait_for(studio: &mut Studio, secs: u64, mut ready: impl FnMut(&Studio) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        studio.poll();
        if ready(studio) {
            return;
        }
        if Instant::now() >= deadline {
            panic!(
                "condition not met in {secs}s; state={:?}, banner={:?}, detail={:?}",
                studio.remu_state(),
                studio.banner,
                studio.remu_status_detail()
            );
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn wait_for_state(studio: &mut Studio, secs: u64, state: EmulatorState) {
    wait_for(studio, secs, |studio| studio.remu_state() == Some(state));
}

fn start_fake_remu(studio: &mut Studio) {
    studio.remu_path = Some(fake_remu());
    studio.remu_headless = true;
    studio.launch_remu().expect("REMU starts");
}

#[test]
fn studio_launches_and_stops_the_managed_remu_emulator() {
    let _lock = env_lock();
    let scratch = Scratch::new("studio");
    fs::write(scratch.0.join("a.txt"), "alpha").unwrap();
    let mut studio = studio_for(&scratch.0);
    use_fake_adb(&mut studio, &scratch.0);
    studio.remu_path = Some(fake_remu());
    studio.remu_headless = true;
    assert_eq!(studio.remu_state(), None);

    studio.launch_remu().expect("REMU starts");
    assert_eq!(studio.remu_state(), Some(EmulatorState::Starting));
    assert_eq!(studio.remu_serial().as_deref(), Some("127.0.0.1:15555"));
    assert!(
        matches!(&studio.banner, Some(Banner::Info(text)) if text.contains("Started REMU")),
        "banner: {:?}",
        studio.banner
    );

    // A second start must not spawn a second emulator.
    assert!(studio.launch_remu().is_err());

    studio.stop_remu().expect("stop byte reaches REMU");
    wait_for(&mut studio, 3, |studio| {
        studio.remu_state() == Some(EmulatorState::Stopped)
    });
    assert!(
        matches!(&studio.banner, Some(Banner::Info(text)) if text.contains("REMU emulator stopped")),
        "banner: {:?}",
        studio.banner
    );
    assert!(!studio.remu_process_alive());
}

#[test]
fn spawn_failure_is_reported_without_panicking() {
    let _lock = env_lock();
    let scratch = Scratch::new("missing");
    let missing = scratch.0.join("missing-remu.exe");
    let error = RemuSession::spawn(&missing, None, RemuConfig::default(), None)
        .err()
        .expect("missing executable must fail");
    assert!(error.contains("could not launch REMU"), "{error}");
}

#[test]
fn adb_connect_serial_is_the_loopback_bridge() {
    let _lock = env_lock();
    assert_eq!(RemuConfig::default().serial(), "127.0.0.1:15555");
}

#[test]
fn startup_failure_reports_stderr_and_allows_a_retry() {
    let _lock = env_lock();
    let scratch = Scratch::new("startup-fail");
    let fail = EnvVar::set("FAKE_REMU_FAIL", "1");
    let mut studio = studio_for(&scratch.0);
    use_fake_adb(&mut studio, &scratch.0);
    let _boot = EnvVar::set("FAKE_ADB_DEVICES", "127.0.0.1:15555:device");
    studio.remu_path = Some(fake_remu());
    studio.remu_headless = true;
    studio.launch_remu().expect("spawn itself succeeds");

    // The exit is detected, the stderr tail is kept and the banner explains it.
    wait_for(&mut studio, 5, |studio| {
        studio.remu_state() == Some(EmulatorState::Failed)
            && studio
                .remu_status_detail()
                .is_some_and(|detail| detail.contains("simulated startup failure"))
    });
    assert!(!studio.remu_process_alive());
    let detail = studio.remu_status_detail().unwrap();
    assert!(detail.contains("exit code 3"), "{detail}");
    assert!(detail.contains("ADB bridge: 127.0.0.1:15555"), "{detail}");
    assert!(
        matches!(&studio.banner, Some(Banner::Error(text)) if text.contains("simulated startup failure")),
        "banner: {:?}",
        studio.banner
    );

    // A failed process that exited can be started again.
    drop(fail);
    studio.launch_remu().expect("retry after failure");
    assert_eq!(studio.remu_state(), Some(EmulatorState::Starting));
    studio.stop_remu().expect("stop byte reaches REMU");
    wait_for_state(&mut studio, 3, EmulatorState::Stopped);
}

#[test]
fn startup_timeout_fails_the_launch_but_keeps_the_process_owned() {
    let _lock = env_lock();
    let scratch = Scratch::new("timeout");
    let mut studio = studio_for(&scratch.0);
    use_fake_adb(&mut studio, &scratch.0);
    // The bridge never reports the REMU serial, so the launch stays Starting.
    let _devices = EnvVar::set("FAKE_ADB_DEVICES", "emulator-5554:device");
    studio.remu_path = Some(fake_remu());
    studio.remu_headless = true;
    studio.remu_startup_timeout_secs = 1;
    studio.launch_remu().expect("REMU starts");

    wait_for(&mut studio, 5, |studio| {
        studio.remu_state() == Some(EmulatorState::Failed)
            && studio
                .remu_status_detail()
                .is_some_and(|detail| detail.contains("did not finish booting"))
    });
    let detail = studio.remu_status_detail().unwrap().to_string();
    assert!(detail.contains("127.0.0.1:15555"), "{detail}");
    assert!(detail.contains("within 1 s"), "{detail}");
    // The process was not killed by the timeout; ownership is kept.
    assert!(studio.remu_process_alive());
    let duplicate = studio
        .launch_remu()
        .err()
        .expect("a live failed process blocks a second launch");
    assert!(duplicate.contains("still running"), "{duplicate}");
    assert!(
        matches!(&studio.banner, Some(Banner::Error(text)) if text.contains("did not finish booting")),
        "banner: {:?}",
        studio.banner
    );

    // Stop still works on a Failed launch whose process is alive.
    studio.stop_remu().expect("stop works after a timeout");
    wait_for_state(&mut studio, 3, EmulatorState::Stopped);
    assert!(!studio.remu_process_alive());
}

#[test]
fn unexpected_exit_after_start_reports_the_code() {
    let _lock = env_lock();
    let scratch = Scratch::new("unexpected-exit");
    let mut studio = studio_for(&scratch.0);
    use_fake_adb(&mut studio, &scratch.0);
    let _exit_after = EnvVar::set("FAKE_REMU_EXIT_AFTER_MS", "200");
    let _exit_code = EnvVar::set("FAKE_REMU_EXIT_CODE", "7");
    studio.remu_path = Some(fake_remu());
    studio.remu_headless = true;
    studio.launch_remu().expect("REMU starts");
    assert_eq!(studio.remu_state(), Some(EmulatorState::Starting));

    wait_for(&mut studio, 5, |studio| {
        studio.remu_state() == Some(EmulatorState::Failed)
            && studio
                .remu_status_detail()
                .is_some_and(|detail| detail.contains("exited with code 7"))
            || studio
                .remu_status_detail()
                .is_some_and(|detail| detail.contains("exit code 7"))
    });
    assert!(!studio.remu_process_alive());
    assert!(
        matches!(&studio.banner, Some(Banner::Error(text)) if text.contains("exit code 7")),
        "banner: {:?}",
        studio.banner
    );
}

#[test]
fn connected_then_lost_bridge_disconnects_but_keeps_the_process_owned() {
    let _lock = env_lock();
    let scratch = Scratch::new("bridge-lost");
    let mut studio = studio_for(&scratch.0);
    use_fake_adb(&mut studio, &scratch.0);
    let mut devices = EnvVar::set("FAKE_ADB_DEVICES", "127.0.0.1:15555:device");
    let _boot = EnvVar::set("FAKE_ADB_BOOT", "0");
    studio.remu_path = Some(fake_remu());
    studio.remu_headless = true;
    studio.launch_remu().expect("REMU starts");

    // ADB online but boot property still 0: Booting, not Ready.
    wait_for_state(&mut studio, 5, EmulatorState::Booting);

    // Bridge goes away while the process stays alive.
    devices.update("127.0.0.1:15555:offline");
    wait_for_state(&mut studio, 6, EmulatorState::Disconnected);
    assert!(studio.remu_process_alive());
    let detail = studio.remu_status_detail().unwrap();
    assert!(detail.contains("still running"), "{detail}");
    let duplicate = studio
        .launch_remu()
        .err()
        .expect("a disconnected but live process blocks a second launch");
    assert!(
        duplicate.contains("ADB bridge is not connected"),
        "{duplicate}"
    );

    // Stop closes the process even without a bridge.
    studio.stop_remu().expect("stop works while disconnected");
    wait_for_state(&mut studio, 3, EmulatorState::Stopped);
    assert!(!studio.remu_process_alive());
}

#[test]
fn ready_after_boot_routes_deployment_and_relaunches_cleanly() {
    let _lock = env_lock();
    let scratch = Scratch::new("ready-relaunch");
    let mut studio = studio_for(&scratch.0);
    use_fake_adb(&mut studio, &scratch.0);
    // An Android Studio emulator is listed first; REMU must still be chosen.
    let _devices = EnvVar::set(
        "FAKE_ADB_DEVICES",
        "emulator-5554:device,127.0.0.1:15555:device",
    );
    let _boot = EnvVar::set("FAKE_ADB_BOOT", "1");
    studio.remu_path = Some(fake_remu());
    studio.remu_headless = true;

    for round in 0..2 {
        studio.launch_remu().expect("REMU starts");
        wait_for_state(&mut studio, 5, EmulatorState::Ready);
        assert_eq!(
            studio.remu_serial().as_deref(),
            Some("127.0.0.1:15555"),
            "round {round}"
        );
        assert_eq!(
            studio.selected_device.as_deref(),
            Some("127.0.0.1:15555"),
            "deployment must route to the managed REMU serial"
        );
        assert!(
            studio.remu_status_detail().is_none(),
            "a ready device has no error detail: {:?}",
            studio.remu_status_detail()
        );
        assert!(
            matches!(&studio.banner, Some(Banner::Info(text)) if text.contains("REMU emulator ready")),
            "banner: {:?}",
            studio.banner
        );
        assert!(studio.remu_process_alive());

        studio.stop_remu().expect("stop byte reaches REMU");
        wait_for_state(&mut studio, 3, EmulatorState::Stopped);
        assert!(!studio.remu_process_alive());
    }
}

#[test]
fn port_conflict_is_refused_before_spawning() {
    let _lock = env_lock();
    let scratch = Scratch::new("port-conflict");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
    let port = listener.local_addr().unwrap().port();
    let mut studio = studio_for(&scratch.0);
    use_fake_adb(&mut studio, &scratch.0);
    studio.remu_path = Some(fake_remu());
    studio.remu_headless = true;
    studio.remu_port = port;

    let error = studio
        .launch_remu()
        .err()
        .expect("a busy ADB bridge port must refuse the launch");
    assert!(error.contains("already in use"), "{error}");
    assert!(error.contains(&port.to_string()), "{error}");
    assert_eq!(studio.remu_state(), None, "no process was spawned");
    drop(listener);
}

#[test]
fn refresh_devices_prefers_remu_and_keeps_an_explicit_selection() {
    let _lock = env_lock();
    let scratch = Scratch::new("routing");
    let sdk = scratch.0.join("fake-sdk");
    let tools = sdk.join("platform-tools");
    fs::create_dir_all(&tools).unwrap();
    fs::copy(fake_adb(), tools.join("adb.exe")).unwrap();
    let _sdk_root = EnvVar::set("ANDROID_SDK_ROOT", &sdk);
    let _sdk_home = EnvVar::set("ANDROID_HOME", &sdk);
    let mut devices = EnvVar::set(
        "FAKE_ADB_DEVICES",
        "emulator-5554:device,127.0.0.1:15555:device",
    );
    let mut studio = studio_for(&scratch.0);
    use_fake_adb(&mut studio, &scratch.0);
    start_fake_remu(&mut studio);

    // With nothing chosen, refresh_devices picks the managed REMU serial even
    // though an Android Studio emulator is listed first.
    studio.selected_device = None;
    studio.refresh_devices();
    assert_eq!(
        studio.selected_device.as_deref(),
        Some("127.0.0.1:15555"),
        "device_error: {:?}",
        studio.device_error
    );
    let remu_row = studio
        .device_infos
        .iter()
        .find(|info| info.serial == "127.0.0.1:15555")
        .expect("managed REMU row");
    assert_eq!(remu_row.kind, rstudio::devices::DeviceKind::Emulator);
    assert_eq!(remu_row.provider, rstudio::devices::DeviceProvider::Remu);
    assert_eq!(remu_row.engine, Some(rstudio::devices::DeviceEngine::Standard));
    assert_eq!(remu_row.connection, rstudio::devices::DeviceConnection::Tcp);
    let emulator_row = studio
        .device_infos
        .iter()
        .find(|info| info.serial == "emulator-5554")
        .expect("official emulator row");
    assert_eq!(emulator_row.kind, rstudio::devices::DeviceKind::Emulator);
    assert_eq!(
        emulator_row.provider,
        rstudio::devices::DeviceProvider::AndroidEmulator
    );

    // An explicit selection is never retargeted by a refresh.
    studio.selected_device = Some("emulator-5554".to_string());
    studio.refresh_devices();
    assert_eq!(studio.selected_device.as_deref(), Some("emulator-5554"));

    // A refresh that no longer sees the selected REMU serial keeps it selected
    // and reports the problem instead of switching to the other emulator.
    studio.selected_device = Some("127.0.0.1:15555".to_string());
    devices.update("emulator-5554:device");
    studio.refresh_devices();
    assert_eq!(studio.selected_device.as_deref(), Some("127.0.0.1:15555"));
    let error = studio.device_error.clone().unwrap_or_default();
    assert!(error.contains("disconnected"), "{error}");

    studio.stop_remu().expect("stop byte reaches REMU");
    wait_for_state(&mut studio, 3, EmulatorState::Stopped);
}

#[test]
fn remu_child_temp_directory_stays_inside_the_workspace() {
    let _lock = env_lock();
    let scratch = Scratch::new("child-temp");
    let workspace = scratch.0.join("remu-workspace");
    fs::create_dir_all(&workspace).unwrap();
    let env_file = scratch.0.join("child-env.txt");
    let _env_file = EnvVar::set("FAKE_REMU_ENV_FILE", &env_file);
    let config = RemuConfig {
        port: 15556,
        headless: true,
        stop_timeout_secs: 2,
        ..RemuConfig::default()
    };
    let session =
        RemuSession::spawn(&fake_remu(), Some(&workspace), config, None).expect("fake REMU starts");
    let deadline = Instant::now() + Duration::from_secs(3);
    while !env_file.is_file() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(25));
    }
    let text = fs::read_to_string(&env_file).expect("fake REMU wrote its env");
    let expected = workspace.join("tmp");
    assert!(expected.is_dir(), "child temp directory was created");
    let read = |key: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(&format!("{key}=")))
            .unwrap_or_default()
            .to_string()
    };
    assert_eq!(PathBuf::from(read("TEMP")), expected, "env: {text}");
    assert_eq!(PathBuf::from(read("TMP")), expected, "env: {text}");
    drop(session);
}
