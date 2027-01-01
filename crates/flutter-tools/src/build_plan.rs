//! Honest 8-stage Android APK build planner for Flutter projects.

use std::path::PathBuf;

use crate::project::FlutterProject;

/// Flutter/Android build mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildMode {
    Debug,
    Profile,
    Release,
}

impl BuildMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            BuildMode::Debug => "debug",
            BuildMode::Profile => "profile",
            BuildMode::Release => "release",
        }
    }

    pub fn gradle_task(&self) -> &'static str {
        match self {
            BuildMode::Debug => "assembleDebug",
            BuildMode::Profile => "assembleProfile",
            BuildMode::Release => "assembleRelease",
        }
    }

    pub fn flutter_apk_rel_path(&self) -> &'static str {
        match self {
            BuildMode::Debug => "build/app/outputs/flutter-apk/app-debug.apk",
            BuildMode::Profile => "build/app/outputs/flutter-apk/app-profile.apk",
            BuildMode::Release => "build/app/outputs/flutter-apk/app-release.apk",
        }
    }

    pub fn gradle_apk_rel_path(&self) -> &'static str {
        match self {
            BuildMode::Debug => "android/app/build/outputs/apk/debug/app-debug.apk",
            BuildMode::Profile => "android/app/build/outputs/apk/profile/app-profile.apk",
            BuildMode::Release => "android/app/build/outputs/apk/release/app-release.apk",
        }
    }
}

/// Whether a build stage is handled by native Rust tooling or an external toolchain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StageBackend {
    NativeRust,
    ExternalToolchain,
}

/// Current readiness status of a planned build stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StageReadiness {
    Ready,
    Partial,
    BlockedMissingTools,
    BlockedProjectIssue,
}

/// A single stage in the 8-stage Android APK build plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildStage {
    pub number: u8,
    pub name: String,
    pub backend: StageBackend,
    pub readiness: StageReadiness,
    pub required_tools: Vec<String>,
    pub missing_tools: Vec<String>,
    pub command_hints: Vec<String>,
    pub notes: Vec<String>,
}

/// Full 8-stage Android APK build plan derived from a [`FlutterProject`] snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AndroidBuildPlan {
    pub project_root: PathBuf,
    pub package_name: Option<String>,
    pub mode: BuildMode,
    pub can_execute_full_build: bool,
    pub blockers: Vec<String>,
    pub stages: Vec<BuildStage>,
}

/// Plans all 8 stages required to build, locate, install, and launch a Flutter Android APK.
///
/// Honest by construction: never reports `can_execute_full_build = true` unless the project
/// is valid, has an Android module, has no missing declared assets/fonts, and the host has
/// the required external SDKs (Flutter SDK, Dart SDK, Android SDK, JDK, and Gradle or `gradlew`).
pub fn plan_android_build(project: &FlutterProject, mode: BuildMode) -> AndroidBuildPlan {
    let tc = &project.toolchain;
    let package_name = project.pubspec.as_ref().map(|p| p.name.clone());
    let mut blockers = Vec::new();

    if project.pubspec.is_none() {
        blockers.push(match &project.pubspec_error {
            Some(e) => format!("invalid pubspec.yaml: {e}"),
            None => "missing pubspec.yaml".to_string(),
        });
    } else if !project.is_flutter_project {
        blockers.push("project does not appear to be a Flutter project (missing flutter dependency/section)".to_string());
    }

    // Stage 1: Resolve Dart/Flutter dependencies
    let mut s1_notes = Vec::new();
    let mut s1_missing = Vec::new();
    let mut s1_hints = Vec::new();
    let mut s1_readiness = StageReadiness::Ready;

    if project.pubspec.is_none() {
        s1_readiness = StageReadiness::BlockedProjectIssue;
        s1_notes.push("pubspec.yaml must be present and valid before resolving dependencies.".to_string());
    } else {
        if let Some(report) = &project.path_dependencies {
            if report.is_ok() {
                s1_notes.push(format!(
                    "Native Rust resolved {} local path dependency(ies) cleanly.",
                    report.resolved.len()
                ));
            } else {
                s1_readiness = StageReadiness::BlockedProjectIssue;
                s1_notes.push(format!(
                    "{} local path dependency issue(s) detected.",
                    report.issues.len()
                ));
                blockers.push(format!(
                    "path dependency resolution reported {} issue(s)",
                    report.issues.len()
                ));
            }
        }
        if project.lockfile.is_none() || project.package_config.is_none() {
            if !tc.flutter_sdk.present && !tc.dart_sdk.present {
                s1_missing.push("flutter or dart SDK".to_string());
                if s1_readiness == StageReadiness::Ready {
                    s1_readiness = StageReadiness::Partial;
                }
                s1_notes.push(
                    "pubspec.lock or .dart_tool/package_config.json is missing; hosted/git/sdk resolution requires official pub."
                        .to_string(),
                );
            } else if s1_readiness == StageReadiness::Ready {
                s1_readiness = StageReadiness::Partial;
                s1_notes.push("Run pub get to generate missing lockfile/package_config.json.".to_string());
            }
            s1_hints.push("flutter pub get".to_string());
        } else {
            s1_notes.push("pubspec.lock and .dart_tool/package_config.json are present.".to_string());
        }
    }

    let stage1 = BuildStage {
        number: 1,
        name: "Resolve Dart/Flutter dependencies".to_string(),
        backend: StageBackend::NativeRust,
        readiness: s1_readiness,
        required_tools: vec!["pubspec.yaml (native Rust); flutter/dart pub for hosted/git/sdk deps".to_string()],
        missing_tools: s1_missing,
        command_hints: s1_hints,
        notes: s1_notes,
    };

    // Stage 2: Compile supported Dart code
    let mut s2_missing = Vec::new();
    let mut s2_notes = Vec::new();
    if project.main_dart.is_none() {
        s2_notes.push("lib/main.dart was not found.".to_string());
        blockers.push("missing lib/main.dart entrypoint".to_string());
    }
    if !tc.flutter_sdk.present {
        s2_missing.push("flutter SDK".to_string());
    }
    if !tc.dart_sdk.present {
        s2_missing.push("dart SDK".to_string());
    }
    let s2_readiness = if project.main_dart.is_none() {
        StageReadiness::BlockedProjectIssue
    } else if tc.flutter_sdk.present && tc.dart_sdk.present {
        StageReadiness::Ready
    } else {
        s2_notes.push(
            "Full Flutter Dart kernel/AOT compilation requires the official Dart/Flutter SDK; native Rust tooling does not compile full Flutter apps."
                .to_string(),
        );
        StageReadiness::BlockedMissingTools
    };
    if !s2_missing.is_empty() {
        blockers.push(format!(
            "stage 2 (compile Dart) missing: {}",
            s2_missing.join(", ")
        ));
    }
    let stage2 = BuildStage {
        number: 2,
        name: "Compile supported Dart code".to_string(),
        backend: StageBackend::ExternalToolchain,
        readiness: s2_readiness,
        required_tools: vec!["dart SDK".to_string(), "flutter SDK".to_string()],
        missing_tools: s2_missing,
        command_hints: vec![
            format!("flutter build apk --{}", mode.as_str()),
            "dart analyze".to_string(),
        ],
        notes: s2_notes,
    };

    // Stage 3: Package runtime components
    let mut s3_missing = Vec::new();
    let mut s3_notes = vec![
        "Bundling the Flutter engine runtime (libflutter.so, isolate/VM snapshots) requires the official Flutter SDK artifacts."
            .to_string(),
    ];
    if !tc.flutter_sdk.present {
        s3_missing.push("flutter SDK".to_string());
    }
    let s3_readiness = if tc.flutter_sdk.present {
        StageReadiness::Ready
    } else {
        blockers.push("stage 3 (package runtime) missing: flutter SDK".to_string());
        s3_notes.push("No native Rust replacement for the Flutter engine runtime is available.".to_string());
        StageReadiness::BlockedMissingTools
    };
    let stage3 = BuildStage {
        number: 3,
        name: "Package runtime components".to_string(),
        backend: StageBackend::ExternalToolchain,
        readiness: s3_readiness,
        required_tools: vec!["flutter SDK".to_string(), "Android NDK (optional for native plugins)".to_string()],
        missing_tools: s3_missing,
        command_hints: vec![format!("flutter assemble --output=build/app -dBuildMode={}", mode.as_str())],
        notes: s3_notes,
    };

    // Stage 4: Package assets & fonts
    let mut s4_notes = Vec::new();
    let missing_assets = project.assets.missing.len();
    let missing_fonts = project.fonts.missing.len();
    let s4_readiness = if project.pubspec.is_none() {
        s4_notes.push("Cannot inspect assets/fonts without a valid pubspec.yaml.".to_string());
        StageReadiness::BlockedProjectIssue
    } else if missing_assets > 0 || missing_fonts > 0 {
        s4_notes.push(format!(
            "Found {} existing / {} missing asset(s) and {} existing / {} missing font(s).",
            project.assets.existing.len(),
            missing_assets,
            project.fonts.existing.len(),
            missing_fonts
        ));
        blockers.push(format!(
            "missing declared resources: {missing_assets} asset(s), {missing_fonts} font(s)"
        ));
        StageReadiness::BlockedProjectIssue
    } else {
        s4_notes.push(format!(
            "Verified {} asset entry(ies) and {} font file(s) exist on disk.",
            project.assets.existing.len(),
            project.fonts.existing.len()
        ));
        StageReadiness::Ready
    };
    let stage4 = BuildStage {
        number: 4,
        name: "Package assets & fonts".to_string(),
        backend: StageBackend::NativeRust,
        readiness: s4_readiness,
        required_tools: vec!["pubspec.yaml assets & fonts (native Rust verification)".to_string()],
        missing_tools: Vec::new(),
        command_hints: vec!["Verify flutter.assets and flutter.fonts paths exist before packaging flutter_assets/".to_string()],
        notes: s4_notes,
    };

    // Stage 5: Integrate Android resources
    let mut s5_missing = Vec::new();
    let mut s5_notes = Vec::new();
    if !tc.android_sdk.present {
        s5_missing.push("Android SDK".to_string());
    }
    let has_manifest = project.android.manifest.is_some();
    let s5_readiness = if !project.android.exists || !has_manifest {
        s5_notes.push("Missing android/ module or app/src/main/AndroidManifest.xml.".to_string());
        blockers.push("missing android/ module or AndroidManifest.xml".to_string());
        StageReadiness::BlockedProjectIssue
    } else if !s5_missing.is_empty() {
        blockers.push(format!(
            "stage 5 (Android resources) missing: {}",
            s5_missing.join(", ")
        ));
        StageReadiness::BlockedMissingTools
    } else {
        s5_notes.push("AndroidManifest.xml and Android SDK are present.".to_string());
        StageReadiness::Ready
    };
    let stage5 = BuildStage {
        number: 5,
        name: "Integrate Android resources".to_string(),
        backend: StageBackend::ExternalToolchain,
        readiness: s5_readiness,
        required_tools: vec!["Android SDK".to_string(), "android/app/src/main/AndroidManifest.xml".to_string()],
        missing_tools: s5_missing,
        command_hints: vec!["flutter create --platforms=android .".to_string()],
        notes: s5_notes,
    };

    // Stage 6: Run Gradle Android build
    let has_gradlew = project.android.gradlew_bat.is_some() || project.android.gradlew.is_some();
    let mut s6_missing = Vec::new();
    if !tc.jdk.present {
        s6_missing.push("JDK (javac)".to_string());
    }
    if !tc.android_sdk.present {
        s6_missing.push("Android SDK".to_string());
    }
    if !has_gradlew && !tc.gradle.present {
        s6_missing.push("Gradle (gradlew or system gradle)".to_string());
    }
    let mut s6_notes = Vec::new();
    let s6_readiness = if !project.android.exists {
        s6_notes.push("No android/ Gradle project directory found.".to_string());
        StageReadiness::BlockedProjectIssue
    } else if !s6_missing.is_empty() {
        blockers.push(format!(
            "stage 6 (Gradle build) missing: {}",
            s6_missing.join(", ")
        ));
        StageReadiness::BlockedMissingTools
    } else {
        s6_notes.push(if has_gradlew {
            "Project Gradle wrapper detected.".to_string()
        } else {
            "System Gradle detected (no gradlew wrapper).".to_string()
        });
        StageReadiness::Ready
    };
    let gradle_cmd = if project.android.gradlew_bat.is_some() {
        format!("android\\gradlew.bat {}", mode.gradle_task())
    } else if project.android.gradlew.is_some() {
        format!("cd android && ./gradlew {}", mode.gradle_task())
    } else {
        format!("gradle -p android {}", mode.gradle_task())
    };
    let stage6 = BuildStage {
        number: 6,
        name: "Run Gradle Android build".to_string(),
        backend: StageBackend::ExternalToolchain,
        readiness: s6_readiness,
        required_tools: vec![
            "JDK".to_string(),
            "Android SDK".to_string(),
            "Gradle (gradlew or gradle)".to_string(),
        ],
        missing_tools: s6_missing,
        command_hints: vec![
            gradle_cmd,
            format!("flutter build apk --{}", mode.as_str()),
        ],
        notes: s6_notes,
    };

    // Stage 7: Locate APK output
    let flutter_apk = project.root.join(mode.flutter_apk_rel_path());
    let gradle_apk = project.root.join(mode.gradle_apk_rel_path());
    let existing_apk = if flutter_apk.is_file() {
        Some(flutter_apk.clone())
    } else if gradle_apk.is_file() {
        Some(gradle_apk.clone())
    } else {
        None
    };
    let mut s7_notes = Vec::new();
    let s7_readiness = match &existing_apk {
        Some(p) => {
            s7_notes.push(format!("Existing APK found at {}", p.display()));
            StageReadiness::Ready
        }
        None => {
            s7_notes.push(format!(
                "No built APK present yet; expected '{}' or '{}'.",
                mode.flutter_apk_rel_path(),
                mode.gradle_apk_rel_path()
            ));
            StageReadiness::Partial
        }
    };
    let stage7 = BuildStage {
        number: 7,
        name: "Locate APK output".to_string(),
        backend: StageBackend::NativeRust,
        readiness: s7_readiness,
        required_tools: vec!["filesystem check (native Rust)".to_string()],
        missing_tools: Vec::new(),
        command_hints: vec![
            mode.flutter_apk_rel_path().to_string(),
            mode.gradle_apk_rel_path().to_string(),
        ],
        notes: s7_notes,
    };

    // Stage 8: Install & launch via ADB
    let mut s8_missing = Vec::new();
    if !tc.adb.present {
        s8_missing.push("adb".to_string());
    }
    let s8_readiness = if s8_missing.is_empty() {
        StageReadiness::Ready
    } else {
        StageReadiness::BlockedMissingTools
    };
    let apk_arg = existing_apk
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| mode.flutter_apk_rel_path().to_string());
    let stage8 = BuildStage {
        number: 8,
        name: "Install & launch via ADB".to_string(),
        backend: StageBackend::ExternalToolchain,
        readiness: s8_readiness,
        required_tools: vec!["adb".to_string(), "authorized Android device or emulator".to_string()],
        missing_tools: s8_missing,
        command_hints: vec![
            "adb devices -l".to_string(),
            format!("adb install -r \"{apk_arg}\""),
            "adb shell am start -n <applicationId>/.MainActivity".to_string(),
        ],
        notes: vec![
            "Device connectivity and authorization are not probed during offline build planning."
                .to_string(),
        ],
    };

    let can_execute_full_build = blockers.is_empty();

    AndroidBuildPlan {
        project_root: project.root.clone(),
        package_name,
        mode,
        can_execute_full_build,
        blockers,
        stages: vec![stage1, stage2, stage3, stage4, stage5, stage6, stage7, stage8],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{AndroidModuleInfo, AssetReport, FontReport, ToolStatus, ToolchainReport};
    use crate::pubspec::parse_pubspec;

    fn mock_toolchain(all_present: bool) -> ToolchainReport {
        let st = |ok: bool| ToolStatus {
            present: ok,
            path: ok.then(|| PathBuf::from("/mock/tool")),
            detail: String::new(),
        };
        ToolchainReport {
            android_sdk: st(all_present),
            android_ndk: st(all_present),
            adb: st(all_present),
            jdk: st(all_present),
            gradle: st(all_present),
            dart_sdk: st(all_present),
            flutter_sdk: st(all_present),
        }
    }

    fn base_project(all_tools: bool) -> FlutterProject {
        let pubspec = parse_pubspec(
            "name: demo_app\nversion: 1.0.0\ndependencies:\n  flutter:\n    sdk: flutter\n",
        )
        .unwrap();
        FlutterProject {
            root: PathBuf::from("G:/mock/demo_app"),
            is_flutter_project: true,
            pubspec: Some(pubspec),
            pubspec_error: None,
            lockfile: None,
            lockfile_error: None,
            package_config: None,
            package_config_error: None,
            main_dart: Some(PathBuf::from("G:/mock/demo_app/lib/main.dart")),
            test_dir: None,
            android: AndroidModuleInfo {
                exists: true,
                dir: PathBuf::from("G:/mock/demo_app/android"),
                gradlew_bat: Some(PathBuf::from("G:/mock/demo_app/android/gradlew.bat")),
                gradlew: None,
                build_gradle: Some(PathBuf::from("G:/mock/demo_app/android/build.gradle")),
                settings_gradle: None,
                app_build_gradle: Some(PathBuf::from("G:/mock/demo_app/android/app/build.gradle")),
                manifest: Some(PathBuf::from(
                    "G:/mock/demo_app/android/app/src/main/AndroidManifest.xml",
                )),
            },
            assets: AssetReport::default(),
            fonts: FontReport::default(),
            path_dependencies: None,
            toolchain: mock_toolchain(all_tools),
        }
    }

    #[test]
    fn plans_all_eight_stages_and_blocks_when_tools_missing() {
        let proj = base_project(false);
        let plan = plan_android_build(&proj, BuildMode::Debug);

        assert_eq!(plan.stages.len(), 8);
        assert_eq!(plan.package_name.as_deref(), Some("demo_app"));
        assert!(!plan.can_execute_full_build);
        assert!(!plan.blockers.is_empty());

        assert_eq!(plan.stages[0].backend, StageBackend::NativeRust);
        assert_eq!(plan.stages[1].backend, StageBackend::ExternalToolchain);
        assert_eq!(plan.stages[1].readiness, StageReadiness::BlockedMissingTools);
        assert_eq!(plan.stages[2].backend, StageBackend::ExternalToolchain);
        assert_eq!(plan.stages[3].backend, StageBackend::NativeRust);
        assert_eq!(plan.stages[3].readiness, StageReadiness::Ready);
        assert_eq!(plan.stages[4].backend, StageBackend::ExternalToolchain);
        assert_eq!(plan.stages[5].backend, StageBackend::ExternalToolchain);
        assert_eq!(plan.stages[5].readiness, StageReadiness::BlockedMissingTools);
        assert!(plan.stages[5].command_hints[0].contains("assembleDebug"));
        assert_eq!(plan.stages[6].backend, StageBackend::NativeRust);
        assert_eq!(plan.stages[7].backend, StageBackend::ExternalToolchain);
        assert!(plan.stages[7].command_hints.iter().any(|h| h.contains("adb install")));
    }

    #[test]
    fn marks_full_build_ready_when_project_and_all_external_tools_present() {
        let proj = base_project(true);
        let plan = plan_android_build(&proj, BuildMode::Release);
        assert_eq!(plan.stages.len(), 8);
        assert!(plan.can_execute_full_build, "unexpected blockers: {:?}", plan.blockers);
        assert!(plan.stages[5].command_hints[0].contains("assembleRelease"));
        assert!(plan.stages[6].command_hints[0].contains("app-release.apk"));
    }

    #[test]
    fn blocks_on_missing_android_module_and_missing_assets() {
        let mut proj = base_project(true);
        proj.android.exists = false;
        proj.android.manifest = None;
        proj.assets.missing.push(crate::project::DiscoveredAsset {
            declared: "assets/logo.png".into(),
            path: PathBuf::from("G:/mock/demo_app/assets/logo.png"),
            is_directory: false,
            exists: false,
            files: Vec::new(),
        });

        let plan = plan_android_build(&proj, BuildMode::Profile);
        assert!(!plan.can_execute_full_build);
        assert_eq!(plan.stages[3].readiness, StageReadiness::BlockedProjectIssue);
        assert_eq!(plan.stages[4].readiness, StageReadiness::BlockedProjectIssue);
        assert_eq!(plan.stages[5].readiness, StageReadiness::BlockedProjectIssue);
    }
}
