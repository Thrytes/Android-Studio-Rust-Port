//! Real-Gradle proof that the resource resolver matches what the build packages.
//!
//! Builds the fixture's Free Debug and Pro Debug APKs, inspects the packaged
//! string values with the SDK's `aapt2`, and compares them with the declaration
//! Rust Studio selects for the same variant.
//!
//! Ignored by default: needs the SDK and a warm Gradle cache.

#![cfg(windows)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use rstudio::resources::{resolve_string, Resolution};
use rstudio::sync::{sync_project, ProjectModel, Variant};

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join("variants-app")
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

/// Whether the SDK has a build-tools copy of `aapt2`.
fn aapt2_available(sdk: &Path) -> bool {
    fs::read_dir(sdk.join("build-tools"))
        .map(|entries| {
            entries
                .flatten()
                .any(|entry| entry.path().join("aapt2.exe").is_file())
        })
        .unwrap_or(false)
}

/// Fail fast with one readable line when the real-Gradle environment is absent.
fn require_real_environment(fixture: &Path) {
    let mut missing: Vec<String> = Vec::new();
    match sdk_root() {
        None => {
            missing.push("Android SDK (ANDROID_HOME or %LOCALAPPDATA%\\Android\\Sdk)".to_string())
        }
        Some(sdk) if !aapt2_available(&sdk) => {
            missing.push("SDK build-tools with aapt2.exe".to_string())
        }
        Some(_) => {}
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
        panic!("real_variants requires {}", missing.join("; "));
    }
    let sdk = sdk_root().expect("checked above");
    println!("real_variants environment ready: sdk={}", sdk.display());
}

fn build(project: &Path, task: &str) {
    use std::os::windows::process::CommandExt;
    let mut command = Command::new("cmd.exe");
    command
        .arg("/C")
        .raw_arg(format!(
            "\"\"{}\\gradlew.bat\" --console=plain {task}\"",
            project.display()
        ))
        .current_dir(project);
    let output = command.output().expect("gradle should start");
    assert!(
        output.status.success(),
        "build {task} failed:\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn aapt2() -> PathBuf {
    let sdk = sdk_root().expect("the environment check found an SDK");
    let tools = sdk.join("build-tools");
    let mut versions: Vec<PathBuf> = fs::read_dir(&tools)
        .expect("build-tools")
        .flatten()
        .map(|e| e.path())
        .collect();
    versions.sort();
    versions
        .into_iter()
        .rev()
        .map(|dir| dir.join("aapt2.exe"))
        .find(|p| p.is_file())
        .expect("aapt2.exe in build-tools")
}

/// `aapt2 dump resources` prints, per config, lines like
/// `resource 0x7f0f0000 string/app_name: t=... (default) "Free App"`.
fn packaged_value(dump: &str, name: &str) -> Option<String> {
    let mut in_resource = false;
    for line in dump.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("resource ") {
            in_resource = trimmed.contains(&format!("string/{name}"));
            continue;
        }
        if in_resource && trimmed.starts_with("()") {
            let start = trimmed.find('"')?;
            let end = trimmed[start + 1..].find('"')?;
            return Some(trimmed[start + 1..start + 1 + end].to_string());
        }
    }
    None
}

fn variant<'a>(model: &'a ProjectModel, name: &str) -> &'a Variant {
    model
        .variants
        .iter()
        .find(|v| v.name == name)
        .unwrap_or_else(|| panic!("variant {name}"))
}

fn selected(model: &ProjectModel, variant: &Variant, name: &str) -> (String, String) {
    match resolve_string(model, variant, name) {
        Resolution::Found(d) => (
            d.value,
            d.path.file_name().unwrap().to_string_lossy().to_string(),
        ),
        other => panic!("unexpected resolution for {name}: {other:?}"),
    }
}

#[test]
#[ignore = "needs Android SDK (build-tools aapt2) + JDK + warm Gradle cache; run with --ignored"]
fn packaged_resources_match_the_variant_aware_declarations() {
    require_real_environment(&fixture());
    let project = fixture();
    let model = sync_project(&project).expect("sync should succeed");
    assert_eq!(model.variants.len(), 4, "free/pro debug/release");

    let mobile = variant(&model, "freeDebug");
    assert_eq!(mobile.module_path, ":mobile");
    assert_eq!(
        mobile.module_dir,
        project.join("products/client"),
        "the model must carry the remapped folder"
    );
    assert!(
        mobile
            .resource_dirs
            .iter()
            .any(|p| p.ends_with(Path::new("src/debug/res")))
            && mobile
                .resource_dirs
                .iter()
                .any(|p| p.ends_with(Path::new("src/free/res")))
            && mobile
                .resource_dirs
                .iter()
                .any(|p| p.ends_with(Path::new("src/main/res"))),
        "variant resource roots missing: {:?}",
        mobile.resource_dirs
    );

    for task in [":mobile:assembleFreeDebug", ":mobile:assembleProDebug"] {
        build(&project, task);
    }

    let aapt2 = aapt2();
    for (variant_name, task, expected_id) in [
        (
            "freeDebug",
            ":mobile:assembleFreeDebug",
            "com.example.variants.free",
        ),
        (
            "proDebug",
            ":mobile:assembleProDebug",
            "com.example.variants.pro",
        ),
    ] {
        let v = variant(&model, variant_name).clone();
        let task_ref = rstudio::apk::validate_task(task).unwrap();
        let info = rstudio::apk::resolve_with(&project, &task_ref, Some(&v.module_dir))
            .unwrap_or_else(|e| panic!("resolve {variant_name}: {e}"));
        assert_eq!(info.application_id, expected_id);
        let apk = info.apk;
        assert!(apk.is_file(), "missing {}", apk.display());
        let dump = Command::new(&aapt2)
            .args(["dump", "resources"])
            .arg(&apk)
            .output()
            .expect("aapt2 should run");
        assert!(dump.status.success(), "aapt2 failed");
        let dump = String::from_utf8_lossy(&dump.stdout);

        for name in ["app_name", "debug_override", "only_main"] {
            let packaged = packaged_value(&dump, name)
                .unwrap_or_else(|| panic!("{name} missing from {variant_name} APK"));
            let (resolved_value, file) = selected(&model, &v, name);
            assert_eq!(
                packaged, resolved_value,
                "{variant_name} {name}: APK says {packaged:?}, resolver picked {file} with {resolved_value:?}"
            );
        }
    }

    // The same reference selects different files per variant.
    let free = selected(&model, variant(&model, "freeDebug"), "app_name");
    let pro = selected(&model, variant(&model, "proDebug"), "app_name");
    assert_ne!(free, pro, "variant switch must change the declaration");
    assert!(free.1.contains("overlay") && pro.1.contains("overlay"));
}
