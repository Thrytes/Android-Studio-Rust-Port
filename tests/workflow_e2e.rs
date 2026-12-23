//! End-to-end workflow tests for the Rust Studio Android IDE.
//!
//! These drive the real `Studio` model (no GUI, no Gradle, no ADB device) over
//! copies of the checked-in fixtures. Every test that mutates a file works on a
//! temporary copy, because `fixtures/` is read-only input.
//!
//! The five workflows mirror the master brief:
//! 1. edit a Kotlin buffer, switch the active variant, resolve a resource;
//! 2. plan a generic Gradle test task and prove it never deploys;
//! 3. load JUnit reports, jump to a failure, rerun and reject a stale report;
//! 4. resolve a variant APK and prove a disconnected device gets no command;
//! 5. close/reopen the workspace and reject a late result from the old project.
//!
//! The last batch also fixed the production defects this suite found: project
//! switches clear old test results, a late sync from another project is
//! rejected, the test-results path includes Gradle's `build` directory, a
//! failed/stale load keeps the current results, and the Gradle child process is
//! spawned without a console window.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rstudio::adb::{self, Device};
use rstudio::apk;
use rstudio::builtartifact;
use rstudio::deviceops;
use rstudio::devices;
use rstudio::findinfiles;
use rstudio::generictasks::{self, Output, TaskKind};
use rstudio::multidevice;
use rstudio::stacktrace;
use rstudio::studio::{Run, RunPhase, Studio, SyncState};
use rstudio::sync::{ProjectModel, Variant};
use rstudio::testreport;
use rstudio::testresults;

static COUNTER: AtomicUsize = AtomicUsize::new(0);

/// A unique temporary directory; tests in one binary run in parallel.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "rstudio-workflow-{}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::SeqCst),
        name
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().flatten() {
        let path = entry.path();
        let destination = to.join(entry.file_name());
        if path.is_dir() {
            copy_dir(&path, &destination);
        } else {
            fs::copy(&path, &destination).unwrap();
        }
    }
}

/// Copy one checked-in fixture so the test can write into it.
fn copy_fixture(name: &str) -> PathBuf {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join(name);
    let target = scratch(name);
    copy_dir(&source, &target);
    target
}

fn studio_for(root: &Path) -> Studio {
    let mut studio = Studio::new(PathBuf::from("rstudio-not-used-here.exe"));
    studio.restore_session = false;
    // Exact file contents are asserted, so do not rewrite the saved text.
    studio.save_actions.ensure_final_newline = false;
    studio.load_project(root);
    studio
}

fn model(variants: Vec<Variant>) -> ProjectModel {
    ProjectModel {
        gradle: "9.5.0".to_string(),
        agp: Some("8.9.0".to_string()),
        variants,
        library_modules: Vec::new(),
    }
}

/// A `variants-app` variant with AGP overlay order: build type, flavor, main.
fn app_variant(root: &Path, name: &str, flavor: &str, application_id: &str) -> Variant {
    let module_dir = root.join("products").join("client");
    let res = |set: &str| module_dir.join("src").join(set).join("res");
    Variant {
        module_path: ":client".to_string(),
        module_name: "client".to_string(),
        module_dir: module_dir.clone(),
        name: name.to_string(),
        build_type: "debug".to_string(),
        flavors: vec![flavor.to_string()],
        application_id: application_id.to_string(),
        resource_dirs: vec![res("debug"), res(flavor), res("main")],
        java_dirs: vec![module_dir.join("src/main/java")],
        manifests: vec![module_dir.join("src/main/AndroidManifest.xml")],
    }
}

/// A `modules-app` variant; the module lives in `products/android-client`,
/// not in a folder named after its Gradle path (`:mobile`).
fn module_variant(root: &Path, name: &str) -> Variant {
    let module_dir = root.join("products").join("android-client");
    Variant {
        module_path: ":mobile".to_string(),
        module_name: "mobile".to_string(),
        module_dir: module_dir.clone(),
        name: name.to_string(),
        build_type: "debug".to_string(),
        flavors: vec!["demo".to_string()],
        application_id: "com.example.mobile.demo".to_string(),
        resource_dirs: vec![module_dir.join("src/main/res")],
        java_dirs: vec![module_dir.join("src/main/java")],
        manifests: vec![module_dir.join("src/main/AndroidManifest.xml")],
    }
}

fn unix_secs(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).unwrap().as_secs()
}

/// Give a report file an explicit run timestamp; freshness is mtime-based.
fn set_mtime(path: &Path, seconds: u64) {
    let file = fs::OpenOptions::new().write(true).open(path).unwrap();
    let modified = UNIX_EPOCH + Duration::from_secs(seconds);
    file.set_times(fs::FileTimes::new().set_modified(modified))
        .unwrap();
}

fn junit(class: &str, method: &str, failure: Option<&str>) -> String {
    let body = match failure {
        Some(trace) => format!("<failure message=\"boom\">{trace}</failure>"),
        None => String::new(),
    };
    format!(
        "<testsuite name=\"suite\"><testcase classname=\"{class}\" name=\"{method}\" \
         time=\"0.01\">{body}</testcase></testsuite>"
    )
}

fn write_report(dir: &Path, name: &str, xml: &str, mtime: u64) -> PathBuf {
    fs::create_dir_all(dir).unwrap();
    let path = dir.join(name);
    fs::write(&path, xml).unwrap();
    set_mtime(&path, mtime);
    path
}

const FAILURE_TRACE: &str = "java.lang.AssertionError: expected true\n\
    \tat com.example.mobile.NoteTest.noteFails(NoteTest.kt:5)";

// ---------------------------------------------------------------- workflow 1

#[test]
fn unsaved_kotlin_edit_survives_variant_switch_and_resolves_variant_resource() {
    let root = copy_fixture("variants-app");
    let module_dir = root.join("products").join("client");
    let mut studio = studio_for(&root);
    studio.apply_sync(model(vec![
        app_variant(&root, "freeDebug", "free", "com.example.variants.free"),
        app_variant(&root, "proDebug", "pro", "com.example.variants.pro"),
    ]));

    // Open a Kotlin buffer and make an unsaved edit through the editor model.
    let kotlin = module_dir.join("src/main/java/com/example/variants/Extra.kt");
    fs::create_dir_all(kotlin.parent().unwrap()).unwrap();
    fs::write(&kotlin, "package com.example.variants\n\nclass Extra\n").unwrap();
    studio.open_tab(&kotlin);

    let before = studio.doc().unwrap().caret_state();
    let end = {
        let doc = studio.doc_mut().unwrap();
        doc.text.push_str("\n// unsaved workflow edit\n");
        doc.text.chars().count()
    };
    {
        let doc = studio.doc_mut().unwrap();
        doc.set_caret(end, end);
    }
    let after = studio.doc().unwrap().caret_state();
    assert!(
        studio.doc_mut().unwrap().record_typed_change(before, after),
        "the edit should be recorded as a typed change"
    );
    assert!(studio.doc().unwrap().dirty(), "the edit must stay unsaved");

    // Resolve the active variant, then switch it.
    let free = studio.active_variant().unwrap().clone();
    assert_eq!(free.name, "freeDebug");
    assert_eq!(free.application_id, "com.example.variants.free");

    studio.selected_config = 1;
    let pro = studio.active_variant().unwrap().clone();
    assert_eq!(pro.name, "proDebug");
    assert_eq!(pro.application_id, "com.example.variants.pro");

    // The unsaved buffer is untouched by the variant switch.
    let edited = studio.tabs.iter().find(|doc| doc.path == kotlin).unwrap();
    assert!(edited.text.contains("unsaved workflow edit"));
    assert!(edited.dirty());

    // The pro variant must resolve app_name to the pro overlay, not main.
    studio.open_resource_reference("app_name").unwrap();
    let pro_overlay = module_dir.join("src/pro/res/values/overlay.xml");
    assert_eq!(studio.doc().unwrap().path, pro_overlay);
    assert!(studio.doc().unwrap().text.contains("Pro App"));

    // And back: the free variant resolves the same reference to free.
    studio.selected_config = 0;
    studio.open_resource_reference("app_name").unwrap();
    let free_overlay = module_dir.join("src/free/res/values/overlay.xml");
    assert_eq!(studio.doc().unwrap().path, free_overlay);
    assert!(studio.doc().unwrap().text.contains("Free App"));

    // Navigation opened other tabs; the edit is still there.
    let edited = studio.tabs.iter().find(|doc| doc.path == kotlin).unwrap();
    assert!(edited.text.contains("unsaved workflow edit"));

    let _ = fs::remove_dir_all(&root);
}

// ---------------------------------------------------------------- workflow 2

/// The generic Gradle task path has no injectable runner: `run_gradle_task_args`
/// spawns the real wrapper (and, unlike the deployment `Run` adapter, does not
/// hide its console window). This test therefore asserts the plan and the
/// cancellation model; `run_adapter_streams_fake_process_output_and_cancels`
/// exercises the injectable `Run` adapter separately.
#[test]
fn generic_test_task_plan_never_deploys() {
    let root = scratch("generic-task");
    let task = ":app:testDebugUnitTest";

    assert_eq!(generictasks::classify(task), TaskKind::Test);
    assert!(!generictasks::deploys(generictasks::classify(task)));
    generictasks::validate_task(task).unwrap();

    // The wrapper command carries the task exactly once and no ADB install.
    let args = generictasks::command_args(task, &[]);
    assert_eq!(args.iter().filter(|arg| arg.as_str() == task).count(), 1);
    let wrapper = root.join("gradlew.bat");
    let command = std::iter::once(wrapper.to_string_lossy().to_string())
        .chain(args.iter().cloned())
        .collect::<Vec<_>>()
        .join(" ");
    let lower = command.to_ascii_lowercase();
    assert!(
        !lower.contains("install"),
        "test task command must not install: {command}"
    );
    assert!(
        !lower.contains(" adb"),
        "test task command must not call adb: {command}"
    );

    // Both deploy paths reject a test task before a wrapper could start.
    assert!(apk::validate_task(task).is_err());
    assert!(rstudio::studio::validate_task(task).is_err());

    // A test task cannot become the Run configuration either.
    let mut studio = studio_for(&root);
    studio.use_custom = true;
    studio.custom_task = task.to_string();
    assert!(
        studio.task().is_err(),
        "the Run configuration must refuse a non-assemble task"
    );

    // Cancellation state is explicit: cancellation wins over an exit code.
    let mut output = Output::default();
    generictasks::stream_line(&mut output, "> Task :app:testDebugUnitTest");
    output.exit_code = Some(1);
    output.cancelled = true;
    assert_eq!(generictasks::exit_state(&output), "cancelled");
    assert!(generictasks::summary(task, &output).contains("cancelled"));

    let _ = fs::remove_dir_all(&root);
}

/// The deployment `Run` adapter is the injectable process path: its CLI is a
/// parameter, so the checked-in `fake-adb` double stands in for the real tool.
#[test]
fn run_adapter_streams_fake_process_output_and_cancels() {
    let root = scratch("run-adapter");
    let cli = PathBuf::from(env!("CARGO_BIN_EXE_fake-adb"));
    let task = ":app:testDebugUnitTest";

    let mut run = Run::start(&cli, &root, task, None, Some("emulator-5554"), &[]).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while run.is_running() && Instant::now() < deadline {
        run.poll();
        std::thread::sleep(Duration::from_millis(10));
    }
    run.poll();

    let text = run.log.text();
    assert!(
        text.contains("fake-adb: unhandled arguments"),
        "no streamed output: {text}"
    );
    assert_eq!(
        text.matches(task).count(),
        1,
        "task must appear once: {text}"
    );
    assert!(
        text.contains("emulator-5554"),
        "device was not forwarded: {text}"
    );
    assert!(!text.to_ascii_lowercase().contains(" install "), "{text}");
    assert_eq!(run.phase, RunPhase::Succeeded);

    let mut cancelled = Run::start(&cli, &root, task, None, Some("emulator-5554"), &[]).unwrap();
    cancelled.cancel();
    assert_eq!(cancelled.phase, RunPhase::Cancelled);
    assert!(cancelled.log.text().contains("run cancelled"));

    let _ = fs::remove_dir_all(&root);
}

// ---------------------------------------------------------------- workflow 3

#[test]
fn test_results_follow_failure_rerun_and_reject_stale_report() {
    let root = copy_fixture("modules-app");
    let module_dir = root.join("products").join("android-client");
    let source = module_dir.join("src/main/java/com/example/mobile/NoteTest.kt");
    fs::create_dir_all(source.parent().unwrap()).unwrap();
    fs::write(
        &source,
        "package com.example.mobile\n\nclass NoteTest {\n    fun noteFails() {\n        assert(false)\n    }\n}\n",
    )
    .unwrap();

    let mut studio = studio_for(&root);
    studio.apply_sync(model(vec![module_variant(&root, "demoDebug")]));
    // The helper is derived from the synced module directory. DEFECT: it
    // currently returns <module>/test-results while Gradle writes
    // <module>/build/test-results (studio.rs:9884); see the ignored test.
    let helper = studio.test_results_directory();
    assert!(
        helper.starts_with(&module_dir),
        "test results must come from the synced module dir: {}",
        helper.display()
    );

    // Gradle's real layout: <module>/build/test-results/<task>.
    let reports = module_dir
        .join("build")
        .join("test-results")
        .join("testDemoDebugUnitTest");
    let now = unix_secs(SystemTime::now());
    let stale = now.saturating_sub(3600);
    let run1 = now.saturating_sub(120);
    let run2 = now;
    let started1 = run1.saturating_sub(10);
    let started2 = run2.saturating_sub(10);

    let stale_path = write_report(
        &reports,
        "TEST-NoteTest-old.xml",
        &junit(
            "com.example.mobile.NoteTest",
            "noteFails",
            Some(FAILURE_TRACE),
        ),
        stale,
    );
    let run1_path = write_report(
        &reports,
        "TEST-NoteTest-run1.xml",
        &junit(
            "com.example.mobile.NoteTest",
            "noteFails",
            Some(FAILURE_TRACE),
        ),
        run1,
    );

    assert!(!testreport::is_fresh(&stale_path, started1));
    assert!(testreport::is_fresh(&run1_path, started1));

    // Only the first run's failure is loaded; the older report is rejected.
    studio.load_test_results(&reports, started1).unwrap();
    assert_eq!(
        testreport::failed(&studio.test_suites),
        vec!["NoteTest.noteFails"]
    );

    // Follow the failure into source through the report module's frame.
    let xml = fs::read_to_string(&run1_path).unwrap();
    let nodes = testresults::parse_junit(&xml);
    let case = testresults::failures(&nodes)[0];
    let (file, line) = testresults::source_frame(case).unwrap();
    assert_eq!((file.as_str(), line), ("NoteTest.kt", 5));
    // The stack-trace parser agrees with the report parser.
    let frames = stacktrace::parse(FAILURE_TRACE);
    let frame = stacktrace::first_source_frame(&frames).unwrap();
    assert_eq!(
        (frame.file.as_deref(), frame.line),
        (Some("NoteTest.kt"), Some(5))
    );
    studio.open_file_by_name(&file, line).unwrap();
    assert_eq!(studio.doc().unwrap().path, source);
    assert_eq!(studio.cursor, (5, 1));

    // Rerun wrote a passing report; the first run is now stale.
    let run2_path = write_report(
        &reports,
        "TEST-NoteTest-run2.xml",
        &junit("com.example.mobile.NoteTest", "noteFails", None),
        run2,
    );
    assert!(testreport::is_fresh(&run2_path, started2));
    assert!(!testreport::is_fresh(&run1_path, started2));

    studio.load_test_results(&reports, started2).unwrap();
    assert_eq!(testreport::totals(&studio.test_suites), (1, 0, 0));
    assert!(testreport::failed(&studio.test_suites).is_empty());

    // A late writer rewrites the old failing report. Its identity is older
    // than the current run, so it must not overwrite the newer result.
    let late = write_report(
        &reports,
        "TEST-NoteTest-old.xml",
        &junit(
            "com.example.mobile.NoteTest",
            "noteFails",
            Some(FAILURE_TRACE),
        ),
        stale,
    );
    assert!(!testreport::is_fresh(&late, started2));
    studio.load_test_results(&reports, started2).unwrap();
    assert_eq!(testreport::totals(&studio.test_suites), (1, 0, 0));
    assert!(testreport::failed(&studio.test_suites).is_empty());

    let _ = fs::remove_dir_all(&root);
}

// ---------------------------------------------------------------- workflow 4

#[test]
fn variant_apk_resolution_and_disconnected_device_gets_no_command() {
    let root = copy_fixture("variants-app");
    let mut studio = studio_for(&root);
    let variant = app_variant(&root, "freeDebug", "free", "com.example.variants.free");
    studio.apply_sync(model(vec![variant.clone()]));

    // "Assembled": the fixture carries AGP-shaped outputs (no Gradle here).
    let task = studio.task().unwrap();
    assert_eq!(task, ":client:assembleFreeDebug");
    let module_dir = studio.module_dir().unwrap();
    assert_eq!(module_dir, variant.module_dir);

    let task_ref = apk::validate_task(&task).unwrap();
    let info = apk::resolve_with(&root, &task_ref, Some(&module_dir)).unwrap();
    assert_eq!(info.application_id, "com.example.variants.free");
    // ApkInfo.variant is the task's display name (`FreeDebug`), not metadata's.
    assert!(
        info.variant.eq_ignore_ascii_case("freeDebug"),
        "variant was {}",
        info.variant
    );
    assert!(info.apk.is_file(), "APK missing at {}", info.apk.display());

    // The metadata helper resolves the same artifact.
    let metadata_path = module_dir.join("build/outputs/apk/free/debug/output-metadata.json");
    let artifacts = builtartifact::parse_metadata(&fs::read_to_string(&metadata_path).unwrap());
    let artifact = builtartifact::locate(&artifacts, "freeDebug").expect("freeDebug artifact");
    let resolved =
        builtartifact::resolve_path(metadata_path.parent().unwrap().to_str().unwrap(), artifact);
    assert_eq!(
        fs::canonicalize(&resolved).unwrap(),
        fs::canonicalize(&info.apk).unwrap(),
        "the two APK resolvers disagree"
    );

    // Two simulated emulators: an explicit choice is required.
    let first = Device {
        serial: "emulator-5554".to_string(),
        state: "device".to_string(),
    };
    let second = Device {
        serial: "emulator-5556".to_string(),
        state: "device".to_string(),
    };
    let attached = vec![first.clone(), second.clone()];
    assert!(adb::select_device(&attached, None).is_err());
    assert_eq!(
        adb::select_device(&attached, Some(first.serial.as_str())).unwrap(),
        first.serial
    );

    studio.devices = attached;
    studio.selected_device = Some(first.serial.clone());
    assert_eq!(studio.device_label(), first.serial);

    // The first device disconnects. The explicit selection is kept, never
    // retargeted to the second device.
    let remaining = vec![second.clone()];
    studio.devices = remaining.clone();
    assert_eq!(studio.device_label(), first.serial);
    assert!(adb::select_device(&studio.devices, studio.selected_device.as_deref()).is_err());
    assert!(
        deviceops::validate_target(&first.serial, std::slice::from_ref(&second.serial)).is_err()
    );

    // The connected second device still gets no command for the lost serial.
    // The Device Manager keeps an explicit selection too; it never falls
    // back to another online device.
    let infos = devices::parse_devices(
        "List of devices attached\nemulator-5554 device\nemulator-5556 device\n",
    );
    assert_eq!(
        devices::choose(&infos, Some(&first.serial)).unwrap().serial,
        first.serial
    );
    let infos_after = devices::parse_devices("List of devices attached\nemulator-5556 device\n");
    assert!(
        devices::choose(&infos_after, Some(&first.serial)).is_none(),
        "the Device Manager must not fall back to the second device"
    );

    let targets = vec![
        multidevice::DeviceTarget {
            serial: first.serial.clone(),
            api: 34,
            abi: "x86_64".to_string(),
        },
        multidevice::DeviceTarget {
            serial: second.serial.clone(),
            api: 34,
            abi: "x86_64".to_string(),
        },
    ];
    // After the disconnect the target list only has the second device; the
    // requested serial is gone, so nothing is selected for it.
    let targets_after = vec![targets[1].clone()];
    let chosen = multidevice::select(&targets_after, std::slice::from_ref(&first.serial), 24, "");
    assert!(
        chosen.is_empty(),
        "a disconnected serial must select nothing, got {chosen:?}"
    );
    let serials: Vec<String> = chosen.iter().map(|target| target.serial.clone()).collect();
    let commands = multidevice::install_commands(&serials, &info.apk.display().to_string());
    assert!(
        commands.is_empty(),
        "the second device must receive no command: {commands:?}"
    );

    // Without an explicit request the same planner would pick both, which is
    // exactly the fallback the explicit selection prevents.
    assert_eq!(multidevice::select(&targets, &[], 24, "").len(), 2);

    let _ = fs::remove_dir_all(&root);
}

// ---------------------------------------------------------------- workflow 5

#[test]
fn workspace_close_reopen_keeps_saved_edits_and_rejects_late_old_results() {
    let root = copy_fixture("modules-app");
    let module_dir = root.join("products").join("android-client");
    let file = root.join("notes").join("Edit.kt");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, "package notes\n\nval original = 1\n").unwrap();

    let mut studio = studio_for(&root);
    studio.apply_sync(model(vec![module_variant(&root, "demoDebug")]));
    studio.open_tab(&file);

    let before = studio.doc().unwrap().caret_state();
    let end = {
        let doc = studio.doc_mut().unwrap();
        doc.text = doc.text.replace("original = 1", "edited = 2");
        doc.text.chars().count()
    };
    {
        let doc = studio.doc_mut().unwrap();
        doc.set_caret(end, end);
    }
    let after = studio.doc().unwrap().caret_state();
    assert!(studio.doc_mut().unwrap().record_typed_change(before, after));
    studio.save_active().unwrap();
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "package notes\n\nval edited = 2\n"
    );

    // Close and reopen the workspace: the saved edit is on disk.
    studio.close_project();
    assert!(studio.tabs.is_empty());
    studio.load_project(&root);
    studio.open_tab(&file);
    assert_eq!(
        studio.doc().unwrap().text,
        "package notes\n\nval edited = 2\n"
    );
    assert!(!studio.doc().unwrap().dirty());

    // Switch to a different project: no old project state may remain.
    let other = scratch("other-project");
    fs::write(other.join("Marker.kt"), "package other\n").unwrap();
    studio.load_project(&other);
    assert!(studio.tabs.is_empty());
    assert!(studio.configs.is_empty());
    assert!(matches!(&studio.sync, SyncState::Never));
    assert!(studio.active_variant().is_none());

    // A late report from the old project is rejected by the run identity
    // (testreport::is_fresh / Studio::load_test_results) and cannot add a
    // failure to the new project.
    let reports = module_dir
        .join("build")
        .join("test-results")
        .join("testDemoDebugUnitTest");
    let now = unix_secs(SystemTime::now());
    let started = now.saturating_sub(10);
    let late = write_report(
        &reports,
        "TEST-late.xml",
        &junit(
            "com.example.mobile.NoteTest",
            "noteFails",
            Some(FAILURE_TRACE),
        ),
        now.saturating_sub(3600),
    );
    assert!(!testreport::is_fresh(&late, started));
    assert!(studio.load_test_results(&reports, started).is_err());
    assert!(studio.test_suites.is_empty());
    assert!(testreport::failed(&studio.test_suites).is_empty());

    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&other);
}

// ------------------------------------------------- documented production gaps

#[test]
fn late_sync_result_from_previous_project_is_rejected() {
    let old_root = copy_fixture("modules-app");
    let new_root = scratch("project-b");
    let mut studio = studio_for(&old_root);
    let old_model = model(vec![module_variant(&old_root, "demoDebug")]);
    studio.apply_sync(old_model.clone());
    assert_eq!(studio.configs.len(), 1);

    studio.load_project(&new_root);
    assert!(studio.configs.is_empty());

    // A sync worker that started before the switch delivers its result late.
    studio.apply_sync(old_model);
    assert!(
        studio.configs.is_empty(),
        "a late sync from the old project replaced the new project's configurations"
    );
    assert!(studio.active_variant().is_none());

    let _ = fs::remove_dir_all(&old_root);
    let _ = fs::remove_dir_all(&new_root);
}

#[test]
fn switching_projects_clears_previous_test_results() {
    let old_root = copy_fixture("modules-app");
    let new_root = scratch("project-b");
    let now = unix_secs(SystemTime::now());
    let reports = old_root.join("products/android-client/build/test-results/testDemoDebugUnitTest");
    write_report(
        &reports,
        "TEST-NoteTest.xml",
        &junit("com.example.mobile.NoteTest", "noteFails", None),
        now,
    );

    let mut studio = studio_for(&old_root);
    studio
        .load_test_results(&reports, now.saturating_sub(10))
        .unwrap();
    assert!(!studio.test_suites.is_empty());

    studio.load_project(&new_root);
    assert!(
        studio.test_suites.is_empty(),
        "the old project's test results survived the project switch"
    );

    let _ = fs::remove_dir_all(&old_root);
    let _ = fs::remove_dir_all(&new_root);
}

#[test]
fn test_results_directory_uses_gradle_build_layout() {
    let root = copy_fixture("modules-app");
    let mut studio = studio_for(&root);
    studio.apply_sync(model(vec![module_variant(&root, "demoDebug")]));

    let directory = studio.test_results_directory();
    assert!(
        directory.ends_with(Path::new("build").join("test-results")),
        "expected <module>/build/test-results, got {}",
        directory.display()
    );

    let _ = fs::remove_dir_all(&root);
}

// ---------------------------------------------------------------- workflow 6

#[test]
fn replace_in_files_applies_only_checked_rows_and_undoes_as_one_step() {
    let root = scratch("replace-in-files");
    let edited = root.join("Edited.kt");
    let written = root.join("Written.kt");
    fs::write(&edited, "val token = 1\nval token = 2\n").unwrap();
    fs::write(&written, "val token = 3\n").unwrap();

    let mut studio = studio_for(&root);
    studio.open_tab(&edited);
    studio.find_in_files.query = "token".to_string();
    studio.find_in_files.replace_with = "marker".to_string();
    studio.find_in_files.case_sensitive = true;
    // The search results normally come from the worker; the preview only
    // needs the file entries.
    studio.find_in_files.results = vec![
        findinfiles::FileMatches {
            path: edited.clone(),
            relative: "Edited.kt".to_string(),
            matches: Vec::new(),
        },
        findinfiles::FileMatches {
            path: written.clone(),
            relative: "Written.kt".to_string(),
            matches: Vec::new(),
        },
    ];

    studio.preview_replace_in_files();
    assert_eq!(studio.find_in_files.replace_preview.len(), 2);
    // Two changed lines in the open file, one in the other file.
    assert_eq!(studio.find_in_files_checked, vec![true, true, true]);

    // Uncheck the open file's second row, then apply.
    studio.find_in_files_checked[1] = false;
    assert_eq!(studio.apply_checked_replace_in_files(), Ok((2, 2)));

    assert_eq!(
        studio.doc().unwrap().text,
        "val marker = 1\nval token = 2\n"
    );
    assert_eq!(fs::read_to_string(&written).unwrap(), "val marker = 3\n");

    // The open buffer edit is one undo step, not one per replaced row.
    assert!(studio.undo());
    assert_eq!(studio.doc().unwrap().text, "val token = 1\nval token = 2\n");

    let _ = fs::remove_dir_all(&root);
}

// ---------------------------------------------------------------- workflow 7

#[test]
fn safe_delete_refuses_usages_and_needs_force_for_unreadable_files() {
    let root = scratch("safe-delete");
    let declaring = root.join("Decl.kt");
    let user = root.join("Use.kt");
    let orphan = root.join("Orphan.kt");
    // Every file exists before the project is loaded: the file tree is a
    // snapshot, so a file written later would not be scanned.
    fs::write(&declaring, "package demo\n\nclass Widget\n").unwrap();
    fs::write(&user, "package demo\n\nfun build(): Widget = Widget()\n").unwrap();
    fs::write(&orphan, "package demo\n\nclass Orphan\n").unwrap();
    fs::write(root.join("Broken.kt"), [0xFFu8, 0xFE, 0x00, 0x80]).unwrap();

    let mut studio = studio_for(&root);
    studio.open_tab(&declaring);
    studio.cursor = (3, 7);
    studio.safe_delete_at_caret().unwrap();

    assert!(studio.safe_delete_open);
    assert_eq!(studio.safe_delete_symbol, "Widget");
    let scan = studio.safe_delete_scan.as_ref().expect("scan result");
    assert!(!scan.allows_delete(false));
    assert!(
        scan.usages
            .iter()
            .any(|usage| usage.path.ends_with("Use.kt")),
        "the usage in the other file must be listed: {:?}",
        scan.usages
    );
    // Force never overrides a found usage.
    assert!(studio.safe_delete_force().is_err());
    assert!(studio.doc().unwrap().text.contains("class Widget"));
    studio.dismiss_safe_delete();

    // The unreadable file makes the coverage incomplete even with no usages.
    studio.open_tab(&orphan);
    studio.cursor = (3, 7);
    studio.safe_delete_at_caret().unwrap();

    let scan = studio.safe_delete_scan.as_ref().expect("scan result");
    assert!(scan.usages.is_empty());
    assert!(!scan.allows_delete(false));
    assert!(matches!(
        scan.verdict(),
        rstudio::safedelete::DeleteVerdict::Uncertain
    ));
    // Only coverage was incomplete, so force is allowed and deletes.
    studio.safe_delete_force().unwrap();
    assert!(!studio.doc().unwrap().text.contains("class Orphan"));

    let _ = fs::remove_dir_all(&root);
}

// ---------------------------------------------------------------- workflow 8

#[test]
fn change_impact_lists_dependents_module_and_test_then_jumps() {
    let root = scratch("change-impact");
    let module = root.join("app");
    let declaration = module.join("src/main/java/com/example/User.kt");
    let reference = module.join("src/main/java/com/example/Profile.kt");
    let test_file = module.join("src/test/java/com/example/UserTest.kt");
    fs::create_dir_all(declaration.parent().unwrap()).unwrap();
    fs::create_dir_all(reference.parent().unwrap()).unwrap();
    fs::create_dir_all(test_file.parent().unwrap()).unwrap();
    fs::write(module.join("build.gradle.kts"), "plugins {}\n").unwrap();
    fs::write(
        &declaration,
        "package com.example\n\nclass User(val name: String)\n",
    )
    .unwrap();
    fs::write(
        &reference,
        "package com.example\n\nfun show(user: User) = user.name\n",
    )
    .unwrap();
    fs::write(
        &test_file,
        "package com.example\n\nclass UserTest { fun renders() { User(\"a\") } }\n",
    )
    .unwrap();

    let mut studio = studio_for(&root);
    studio.open_tab(&declaration);
    // Change Impact reads the document caret, not the cursor field.
    let text = studio.doc().unwrap().text.clone();
    let caret = rstudio::studio::offset_of(&text, 3, 7);
    studio.doc_mut().unwrap().set_caret(caret, caret);
    studio.open_change_impact();

    assert!(studio.impact_open);
    let impact = studio.impact.as_ref().expect("impact result");
    assert_eq!(impact.symbol, "User");
    let dependent = impact
        .references
        .iter()
        .position(|entry| entry.path.ends_with("Profile.kt"))
        .expect("the referencing file is a dependent");
    assert_eq!(impact.references[dependent].kind, "reference");
    assert!(
        impact.modules.contains(&"app".to_string()),
        "affected module missing: {:?}",
        impact.modules
    );
    assert!(
        impact
            .tests
            .iter()
            .any(|path| path.ends_with("UserTest.kt")),
        "probable test missing: {:?}",
        impact.tests
    );

    // Jumping to the dependent opens its file at the referencing line.
    studio.open_impact_reference(dependent);
    assert_eq!(studio.doc().unwrap().path, reference);
    assert_eq!(studio.cursor.0, 3);

    let _ = fs::remove_dir_all(&root);
}
