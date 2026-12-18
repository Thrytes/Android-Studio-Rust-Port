//! Real Gradle project discovery and APK resolution for the sync → select →
//! build path. Ignored by default: it needs a JDK, Gradle caches and the Android
//! SDK, and it builds two APKs.

#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/modules-app")
}

/// Android SDK root from the environment, if one exists.
fn sdk_root() -> Option<PathBuf> {
    for var in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
        if let Ok(value) = std::env::var(var) {
            let path = PathBuf::from(&value);
            if !value.trim().is_empty() && path.is_dir() {
                return Some(path);
            }
        }
    }
    let base = std::env::var("LOCALAPPDATA").ok()?;
    let path = PathBuf::from(base).join("Android").join("Sdk");
    path.is_dir().then_some(path)
}

/// Whether `java` can be started from PATH.
fn java_available() -> bool {
    Command::new("java")
        .arg("-version")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

/// Fail fast with one readable line when the real-Gradle environment is absent.
fn require_real_environment(fixture: &Path) {
    let mut missing: Vec<String> = Vec::new();
    if sdk_root().is_none() {
        missing.push("Android SDK (ANDROID_HOME or %LOCALAPPDATA%\\Android\\Sdk)".to_string());
    }
    if !java_available() {
        missing.push("JDK (`java` on PATH)".to_string());
    }
    if !fixture.join("gradlew.bat").is_file() {
        missing.push(format!(
            "Gradle wrapper ({})",
            fixture.join("gradlew.bat").display()
        ));
    }
    if !missing.is_empty() {
        panic!("real_sync requires {}", missing.join("; "));
    }
    let sdk = sdk_root().expect("checked above");
    println!("real_sync environment ready: sdk={}", sdk.display());
}

fn copy_fixture() -> PathBuf {
    let source = fixture();
    // Tests in one binary run in parallel; a process-wide name would make them
    // copy over each other and fail on a file Gradle still has open.
    let target = std::env::temp_dir().join(format!(
        "rstudio-sync-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&target);
    copy_dir(&source, &target);
    // Start from no build outputs, as a clean checkout would.
    let _ = std::fs::remove_dir_all(target.join("products/android-client/build"));
    let _ = std::fs::remove_dir_all(target.join("shared/build"));
    let _ = std::fs::remove_dir_all(target.join(".gradle"));
    target
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let path = entry.path();
        let destination = to.join(entry.file_name());
        if path.is_dir() {
            copy_dir(&path, &destination);
        } else {
            std::fs::copy(&path, &destination).unwrap();
        }
    }
}

#[test]
#[ignore = "needs Android SDK + JDK + warm Gradle cache; run with --ignored"]
fn sync_discovers_module_in_non_matching_folder_and_its_variants() {
    require_real_environment(&fixture());
    let project = copy_fixture();
    let model = rstudio::sync::sync_project(&project).expect("sync should succeed");

    assert_eq!(model.variants.len(), 4, "variants: {:?}", model.variants);
    let demo = model
        .variants
        .iter()
        .find(|v| v.name == "demoDebug")
        .expect("demoDebug missing");
    assert_eq!(demo.module_path, ":mobile");
    assert_eq!(demo.module_name, "mobile");
    assert_eq!(demo.application_id, "com.example.mobile.demo");
    assert_eq!(demo.task(), ":mobile:assembleDemoDebug");
    assert!(
        demo.module_dir.ends_with(Path::new("products").join("android-client")),
        "module dir was {}",
        demo.module_dir.display()
    );
    assert_eq!(demo.label(), "mobile · demoDebug");

    let full = model
        .variants
        .iter()
        .find(|v| v.name == "fullDebug")
        .expect("fullDebug missing");
    assert_eq!(full.application_id, "com.example.mobile.full");

    assert!(
        model.library_modules.contains(&"shared".to_string()),
        "library module missing: {:?}",
        model.library_modules
    );
    assert!(model.agp.is_some(), "AGP version was not reported");
    assert_eq!(model.gradle.split('.').next(), Some("9"));

    println!(
        "sync: gradle={} agp={:?} variants={} libraries={:?}",
        model.gradle,
        model.agp,
        model.variants.len(),
        model.library_modules
    );

    let _ = std::fs::remove_dir_all(&project);
}

#[test]
#[ignore = "needs Android SDK + JDK + warm Gradle cache; run with --ignored"]
fn builds_each_flavor_and_resolves_the_apk_from_its_real_module_dir() {
    use rstudio::apk;

    require_real_environment(&fixture());
    let project = copy_fixture();
    let model = rstudio::sync::sync_project(&project).expect("sync should succeed");

    for (variant, expected_id) in [
        ("demoDebug", "com.example.mobile.demo"),
        ("fullDebug", "com.example.mobile.full"),
    ] {
        let variant = model
            .variants
            .iter()
            .find(|v| v.name == variant)
            .unwrap_or_else(|| panic!("{variant} missing"));
        let task = variant.task();
        use std::os::windows::process::CommandExt;
        let gradlew = project.join("gradlew.bat");
        let mut command = std::process::Command::new("cmd.exe");
        command
            .arg("/C")
            .raw_arg(format!(
                "\"\"{}\" --console=plain {}\"",
                gradlew.display(),
                task
            ));
        let status = command
            .current_dir(&project)
            .status()
            .expect("gradle should start");
        assert!(status.success(), "build of {task} failed");

        let task_ref = apk::validate_task(&task).unwrap();
        let info = apk::resolve_with(&project, &task_ref, Some(&variant.module_dir))
            .expect("APK metadata should resolve");
        assert_eq!(info.application_id, expected_id);
        assert!(
            info.variant.eq_ignore_ascii_case(&variant.name),
            "metadata variant {} did not match {}",
            info.variant,
            variant.name
        );
        assert!(info.apk.is_file(), "APK missing at {}", info.apk.display());
    }

    let _ = std::fs::remove_dir_all(&project);
}
