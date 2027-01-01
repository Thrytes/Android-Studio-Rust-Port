//! Flutter project, asset, font, Android module, and host toolchain discovery.

use std::path::{Path, PathBuf};

use crate::lockfile::{resolve_path_dependencies, Lockfile, PathDependencyReport};
use crate::package_config::PackageConfig;
use crate::pubspec::Pubspec;

/// Information about the `android/` Gradle module inside a Flutter project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AndroidModuleInfo {
    pub exists: bool,
    pub dir: PathBuf,
    pub gradlew_bat: Option<PathBuf>,
    pub gradlew: Option<PathBuf>,
    pub build_gradle: Option<PathBuf>,
    pub settings_gradle: Option<PathBuf>,
    pub app_build_gradle: Option<PathBuf>,
    pub manifest: Option<PathBuf>,
}

impl AndroidModuleInfo {
    /// Inspects `<root>/android` without mutating any files.
    pub fn discover(root: &Path) -> Self {
        let dir = root.join("android");
        let exists = dir.is_dir();
        if !exists {
            return Self {
                exists: false,
                dir,
                gradlew_bat: None,
                gradlew: None,
                build_gradle: None,
                settings_gradle: None,
                app_build_gradle: None,
                manifest: None,
            };
        }

        let pick_file = |rel: &str| {
            let p = dir.join(rel);
            p.is_file().then_some(p)
        };

        Self {
            exists: true,
            gradlew_bat: pick_file("gradlew.bat"),
            gradlew: pick_file("gradlew"),
            build_gradle: pick_file("build.gradle.kts").or_else(|| pick_file("build.gradle")),
            settings_gradle: pick_file("settings.gradle.kts")
                .or_else(|| pick_file("settings.gradle")),
            app_build_gradle: pick_file("app/build.gradle.kts")
                .or_else(|| pick_file("app/build.gradle")),
            manifest: pick_file("app/src/main/AndroidManifest.xml"),
            dir,
        }
    }
}

/// A declared asset entry resolved against the project directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredAsset {
    pub declared: String,
    pub path: PathBuf,
    pub is_directory: bool,
    pub exists: bool,
    /// For directory entries ending with `/`, the immediate regular files found inside.
    pub files: Vec<PathBuf>,
}

/// Partitioned report of existing vs missing assets declared in `pubspec.yaml`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AssetReport {
    pub existing: Vec<DiscoveredAsset>,
    pub missing: Vec<DiscoveredAsset>,
}

/// A declared font asset entry resolved against the project directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredFontAsset {
    pub family: String,
    pub declared: String,
    pub path: PathBuf,
    pub weight: Option<u16>,
    pub style: Option<String>,
    pub exists: bool,
}

/// Partitioned report of existing vs missing font files declared in `pubspec.yaml`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FontReport {
    pub existing: Vec<DiscoveredFontAsset>,
    pub missing: Vec<DiscoveredFontAsset>,
}

/// Host presence status for an external SDK or CLI tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolStatus {
    pub present: bool,
    pub path: Option<PathBuf>,
    pub detail: String,
}

impl ToolStatus {
    fn found(path: PathBuf, detail: impl Into<String>) -> Self {
        Self {
            present: true,
            path: Some(path),
            detail: detail.into(),
        }
    }

    fn missing(detail: impl Into<String>) -> Self {
        Self {
            present: false,
            path: None,
            detail: detail.into(),
        }
    }
}

/// Honest report of which external toolchains are present vs missing on the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolchainReport {
    pub android_sdk: ToolStatus,
    pub android_ndk: ToolStatus,
    pub adb: ToolStatus,
    pub jdk: ToolStatus,
    pub gradle: ToolStatus,
    pub dart_sdk: ToolStatus,
    pub flutter_sdk: ToolStatus,
}

impl ToolchainReport {
    /// Produces a clear `flutter doctor`-style plain-text summary of host toolchain status.
    ///
    /// Honestly reports found vs missing status for `flutter`, `dart`, `javac`, `java`,
    /// `gradle`, `adb`, Android SDK (with setup hints when missing), and Android NDK.
    pub fn summary(&self) -> String {
        let mut out = String::from("Flutter/Android Toolchain Summary\n");

        let format_status = |out: &mut String, label: &str, status: &ToolStatus| {
            if status.present {
                let loc = status
                    .path
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "present".to_string());
                if status.detail.is_empty() {
                    out.push_str(&format!("[OK] {label}: {loc}\n"));
                } else {
                    out.push_str(&format!("[OK] {label}: {loc} ({})\n", status.detail));
                }
            } else {
                let reason = if status.detail.is_empty() {
                    "not found".to_string()
                } else {
                    status.detail.clone()
                };
                out.push_str(&format!("[MISSING] {label}: {reason}\n"));
            }
        };

        format_status(&mut out, "Flutter SDK (flutter)", &self.flutter_sdk);
        format_status(&mut out, "Dart SDK (dart)", &self.dart_sdk);
        format_status(&mut out, "Java compiler (javac)", &self.jdk);

        // Derive java runtime status honestly from detected JDK location without guessing.
        let sibling_java = self
            .jdk
            .path
            .as_ref()
            .and_then(|p| p.parent())
            .and_then(|bin| first_existing_file(bin, &["java.exe", "java"]));
        if let Some(java_path) = sibling_java {
            out.push_str(&format!(
                "[OK] Java runtime (java): {} (sibling of javac)\n",
                java_path.display()
            ));
        } else if self.jdk.present {
            out.push_str(
                "[--] Java runtime (java): sibling java binary not verified alongside javac\n",
            );
        } else {
            out.push_str(
                "[MISSING] Java runtime (java): not found (install a JDK and set JAVA_HOME or add java/javac to PATH)\n",
            );
        }

        format_status(&mut out, "Gradle (gradle)", &self.gradle);
        format_status(&mut out, "Android SDK", &self.android_sdk);
        format_status(&mut out, "Android NDK (optional)", &self.android_ndk);
        format_status(&mut out, "Android Debug Bridge (adb)", &self.adb);

        let present_count = [
            &self.flutter_sdk,
            &self.dart_sdk,
            &self.jdk,
            &self.gradle,
            &self.android_sdk,
            &self.android_ndk,
            &self.adb,
        ]
        .iter()
        .filter(|s| s.present)
        .count();

        out.push_str(&format!(
            "\nSummary: {present_count}/7 host toolchains detected.\n"
        ));

        if !self.android_sdk.present {
            out.push_str(
                "Android SDK hint: install Android SDK command-line tools and set ANDROID_HOME (or ANDROID_SDK_ROOT).\n",
            );
        }
        if !self.flutter_sdk.present || !self.dart_sdk.present {
            out.push_str(
                "Flutter/Dart hint: set FLUTTER_ROOT (or DART_SDK) or add flutter/dart to PATH.\n",
            );
        }
        if !self.jdk.present {
            out.push_str(
                "JDK hint: install JDK 17+ and set JAVA_HOME or add javac/java to PATH.\n",
            );
        }
        out.push_str(
            "Note: checks filesystem/PATH presence only; tool versions, SDK licenses, and connected devices are not probed.\n",
        );

        out
    }
}

/// Discovered snapshot of a Flutter/Dart project directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlutterProject {
    pub root: PathBuf,
    pub is_flutter_project: bool,
    pub pubspec: Option<Pubspec>,
    pub pubspec_error: Option<String>,
    pub lockfile: Option<Lockfile>,
    pub lockfile_error: Option<String>,
    pub package_config: Option<PackageConfig>,
    pub package_config_error: Option<String>,
    pub main_dart: Option<PathBuf>,
    pub test_dir: Option<PathBuf>,
    pub android: AndroidModuleInfo,
    pub assets: AssetReport,
    pub fonts: FontReport,
    pub path_dependencies: Option<PathDependencyReport>,
    pub toolchain: ToolchainReport,
}

impl FlutterProject {
    /// Discovers project metadata, manifests, assets, fonts, Android module, and host toolchain.
    pub fn discover(root: &Path) -> Self {
        let root_buf = root.to_path_buf();
        let pubspec_path = root.join("pubspec.yaml");

        let (pubspec, pubspec_error) = if pubspec_path.is_file() {
            match Pubspec::from_file(&pubspec_path) {
                Ok(p) => (Some(p), None),
                Err(e) => (None, Some(e.to_string())),
            }
        } else {
            (None, None)
        };

        let lock_path = root.join("pubspec.lock");
        let (lockfile, lockfile_error) = if lock_path.is_file() {
            match Lockfile::from_file(&lock_path) {
                Ok(l) => (Some(l), None),
                Err(e) => (None, Some(e.to_string())),
            }
        } else {
            (None, None)
        };

        let pkg_cfg_path = root.join(".dart_tool").join("package_config.json");
        let (package_config, package_config_error) = if pkg_cfg_path.is_file() {
            match PackageConfig::from_file(&pkg_cfg_path) {
                Ok(c) => (Some(c), None),
                Err(e) => (None, Some(e.to_string())),
            }
        } else {
            (None, None)
        };

        let main_dart_path = root.join("lib").join("main.dart");
        let main_dart = main_dart_path.is_file().then_some(main_dart_path);

        let test_dir_path = root.join("test");
        let test_dir = test_dir_path.is_dir().then_some(test_dir_path);

        let android = AndroidModuleInfo::discover(root);

        let (assets, fonts, path_dependencies, is_flutter_project) = match &pubspec {
            Some(spec) => (
                discover_assets(root, spec),
                discover_fonts(root, spec),
                Some(resolve_path_dependencies(root, spec)),
                spec.is_flutter_project(),
            ),
            None => (AssetReport::default(), FontReport::default(), None, false),
        };

        let toolchain = detect_toolchain();

        Self {
            root: root_buf,
            is_flutter_project,
            pubspec,
            pubspec_error,
            lockfile,
            lockfile_error,
            package_config,
            package_config_error,
            main_dart,
            test_dir,
            android,
            assets,
            fonts,
            path_dependencies,
            toolchain,
        }
    }
}

/// Checks all `flutter.assets` entries against the filesystem.
///
/// Trailing-slash entries (e.g. `assets/images/`) are treated as directory entries
/// and list their immediate files (matching Flutter's asset directory semantics).
pub fn discover_assets(root: &Path, pubspec: &Pubspec) -> AssetReport {
    let mut report = AssetReport::default();

    for declared in &pubspec.flutter.assets {
        let is_dir_entry = declared.ends_with('/');
        let rel = declared.trim_end_matches('/');
        let path = root.join(rel);

        let (exists, is_directory, files) = if is_dir_entry {
            if path.is_dir() {
                let mut found = Vec::new();
                if let Ok(entries) = std::fs::read_dir(&path) {
                    for entry in entries.flatten() {
                        let p = entry.path();
                        if p.is_file() {
                            found.push(p);
                        }
                    }
                }
                found.sort();
                (true, true, found)
            } else {
                (false, true, Vec::new())
            }
        } else if path.is_file() {
            (true, false, vec![path.clone()])
        } else if path.is_dir() {
            let mut found = Vec::new();
            if let Ok(entries) = std::fs::read_dir(&path) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if p.is_file() {
                        found.push(p);
                    }
                }
            }
            found.sort();
            (true, true, found)
        } else {
            (false, false, Vec::new())
        };

        let asset = DiscoveredAsset {
            declared: declared.clone(),
            path,
            is_directory,
            exists,
            files,
        };

        if asset.exists {
            report.existing.push(asset);
        } else {
            report.missing.push(asset);
        }
    }

    report
}

/// Checks all `flutter.fonts` asset files against the filesystem.
pub fn discover_fonts(root: &Path, pubspec: &Pubspec) -> FontReport {
    let mut report = FontReport::default();

    for family in &pubspec.flutter.fonts {
        for font in &family.fonts {
            let path = root.join(&font.asset);
            let exists = path.is_file();
            let entry = DiscoveredFontAsset {
                family: family.family.clone(),
                declared: font.asset.clone(),
                path,
                weight: font.weight,
                style: font.style.clone(),
                exists,
            };
            if exists {
                report.existing.push(entry);
            } else {
                report.missing.push(entry);
            }
        }
    }

    report
}

/// Detects external SDKs and tools by inspecting environment variables, standard paths, and `PATH`.
///
/// Does not spawn subprocesses or modify host state.
pub fn detect_toolchain() -> ToolchainReport {
    let android_sdk_path = find_android_sdk();
    let android_sdk = match &android_sdk_path {
        Some(p) => ToolStatus::found(p.clone(), "Android SDK directory found"),
        None => ToolStatus::missing("Set ANDROID_HOME or ANDROID_SDK_ROOT"),
    };

    let android_ndk = match find_android_ndk(android_sdk_path.as_deref()) {
        Some(p) => ToolStatus::found(p, "Android NDK directory found"),
        None => ToolStatus::missing("Set ANDROID_NDK_HOME or install NDK under <sdk>/ndk"),
    };

    let adb = match find_adb(android_sdk_path.as_deref()) {
        Some(p) => ToolStatus::found(p, "adb executable found"),
        None => ToolStatus::missing("adb not found in ANDROID_HOME/platform-tools or PATH"),
    };

    let jdk = match find_jdk() {
        Some(p) => ToolStatus::found(p, "JDK javac found"),
        None => ToolStatus::missing("Set JAVA_HOME or add javac to PATH"),
    };

    let gradle = match find_in_env_bin("GRADLE_HOME", &["gradle.bat", "gradle"])
        .or_else(|| find_on_path(&["gradle.bat", "gradle"]))
    {
        Some(p) => ToolStatus::found(p, "Gradle executable found"),
        None => ToolStatus::missing("gradle not found in GRADLE_HOME or PATH (project gradlew may still work)"),
    };

    let flutter_sdk = match find_flutter_sdk() {
        Some(p) => ToolStatus::found(p, "Flutter SDK executable found"),
        None => ToolStatus::missing("flutter not found in FLUTTER_ROOT or PATH"),
    };

    let dart_sdk = match find_in_env_bin("DART_SDK", &["dart.exe", "dart.bat", "dart"])
        .or_else(|| find_on_path(&["dart.exe", "dart.bat", "dart"]))
        .or_else(|| {
            flutter_sdk
                .path
                .as_ref()
                .and_then(|fp| fp.parent())
                .map(|bin| bin.join("cache").join("dart-sdk").join("bin"))
                .and_then(|dart_bin| first_existing_file(&dart_bin, &["dart.exe", "dart"]))
        }) {
        Some(p) => ToolStatus::found(p, "Dart SDK executable found"),
        None => ToolStatus::missing("dart not found in DART_SDK, PATH, or Flutter SDK cache"),
    };

    ToolchainReport {
        android_sdk,
        android_ndk,
        adb,
        jdk,
        gradle,
        dart_sdk,
        flutter_sdk,
    }
}

fn find_android_sdk() -> Option<PathBuf> {
    for var in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
        if let Ok(val) = std::env::var(var) {
            let p = PathBuf::from(val);
            if p.is_dir() {
                return Some(p);
            }
        }
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let p = PathBuf::from(local).join("Android").join("Sdk");
        if p.is_dir() {
            return Some(p);
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        for rel in ["Android/Sdk", "Library/Android/sdk"] {
            let p = PathBuf::from(&home).join(rel);
            if p.is_dir() {
                return Some(p);
            }
        }
    }
    None
}

fn find_android_ndk(sdk_dir: Option<&Path>) -> Option<PathBuf> {
    for var in ["ANDROID_NDK_HOME", "ANDROID_NDK_ROOT", "NDK_HOME"] {
        if let Ok(val) = std::env::var(var) {
            let p = PathBuf::from(val);
            if p.is_dir() {
                return Some(p);
            }
        }
    }
    if let Some(sdk) = sdk_dir {
        let ndk_bundle = sdk.join("ndk-bundle");
        if ndk_bundle.is_dir() {
            return Some(ndk_bundle);
        }
        let ndk_root = sdk.join("ndk");
        if ndk_root.is_dir() {
            if let Ok(entries) = std::fs::read_dir(&ndk_root) {
                let mut versions: Vec<PathBuf> = entries
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| p.is_dir())
                    .collect();
                versions.sort();
                if let Some(latest) = versions.pop() {
                    return Some(latest);
                }
            }
        }
    }
    None
}

fn find_adb(sdk_dir: Option<&Path>) -> Option<PathBuf> {
    if let Some(sdk) = sdk_dir {
        let pt = sdk.join("platform-tools");
        if let Some(p) = first_existing_file(&pt, &["adb.exe", "adb"]) {
            return Some(p);
        }
    }
    find_on_path(&["adb.exe", "adb"])
}

fn find_jdk() -> Option<PathBuf> {
    find_in_env_bin("JAVA_HOME", &["javac.exe", "javac"])
        .or_else(|| find_on_path(&["javac.exe", "javac"]))
}

fn find_flutter_sdk() -> Option<PathBuf> {
    find_in_env_bin("FLUTTER_ROOT", &["flutter.bat", "flutter"])
        .or_else(|| find_on_path(&["flutter.bat", "flutter"]))
}

fn find_in_env_bin(var: &str, names: &[&str]) -> Option<PathBuf> {
    let val = std::env::var_os(var)?;
    let bin = PathBuf::from(val).join("bin");
    first_existing_file(&bin, names)
}

fn find_on_path(names: &[&str]) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        if let Some(found) = first_existing_file(&dir, names) {
            return Some(found);
        }
    }
    None
}

fn first_existing_file(dir: &Path, names: &[&str]) -> Option<PathBuf> {
    for name in names {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_project_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "flutter_tools_proj_{label}_{}_{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn discovers_project_assets_fonts_and_android_module() {
        let root = temp_project_dir("discover");
        std::fs::create_dir_all(root.join("lib")).unwrap();
        std::fs::create_dir_all(root.join("test")).unwrap();
        std::fs::create_dir_all(root.join("assets/images")).unwrap();
        std::fs::create_dir_all(root.join("fonts")).unwrap();
        std::fs::create_dir_all(root.join("android/app/src/main")).unwrap();
        std::fs::create_dir_all(root.join(".dart_tool")).unwrap();

        std::fs::write(root.join("lib/main.dart"), "void main() {}\n").unwrap();
        std::fs::write(root.join("assets/images/logo.png"), b"png").unwrap();
        std::fs::write(root.join("fonts/App-Regular.ttf"), b"ttf").unwrap();
        std::fs::write(root.join("android/gradlew.bat"), "@echo off\n").unwrap();
        std::fs::write(root.join("android/build.gradle.kts"), "// root\n").unwrap();
        std::fs::write(root.join("android/app/build.gradle"), "// app\n").unwrap();
        std::fs::write(
            root.join("android/app/src/main/AndroidManifest.xml"),
            "<manifest/>\n",
        )
        .unwrap();
        std::fs::write(
            root.join(".dart_tool/package_config.json"),
            r#"{"configVersion":2,"packages":[{"name":"demo","rootUri":"../","packageUri":"lib/"}]}"#,
        )
        .unwrap();
        std::fs::write(
            root.join("pubspec.lock"),
            "packages:\n  flutter:\n    dependency: \"direct main\"\n    description: flutter\n    source: sdk\n    version: \"0.0.0\"\n",
        )
        .unwrap();
        std::fs::write(
            root.join("pubspec.yaml"),
            r#"name: demo
version: 1.0.0+1
environment:
  sdk: ">=3.0.0 <4.0.0"
dependencies:
  flutter:
    sdk: flutter
flutter:
  uses-material-design: true
  assets:
    - assets/images/
    - assets/missing.json
  fonts:
    - family: AppFont
      fonts:
        - asset: fonts/App-Regular.ttf
        - asset: fonts/App-Bold.ttf
          weight: 700
"#,
        )
        .unwrap();

        let proj = FlutterProject::discover(&root);
        assert!(proj.is_flutter_project);
        assert!(proj.pubspec_error.is_none());
        assert!(proj.lockfile.is_some());
        assert!(proj.package_config.is_some());
        assert!(proj.main_dart.is_some());
        assert!(proj.test_dir.is_some());

        assert!(proj.android.exists);
        assert!(proj.android.gradlew_bat.is_some());
        assert!(proj.android.build_gradle.is_some());
        assert!(proj.android.app_build_gradle.is_some());
        assert!(proj.android.manifest.is_some());

        assert_eq!(proj.assets.existing.len(), 1);
        assert_eq!(proj.assets.existing[0].files.len(), 1);
        assert_eq!(proj.assets.missing.len(), 1);
        assert_eq!(proj.assets.missing[0].declared, "assets/missing.json");

        assert_eq!(proj.fonts.existing.len(), 1);
        assert_eq!(proj.fonts.missing.len(), 1);
        assert_eq!(proj.fonts.missing[0].declared, "fonts/App-Bold.ttf");
        assert_eq!(proj.fonts.missing[0].weight, Some(700));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn reports_non_flutter_empty_dir_gracefully() {
        let root = temp_project_dir("empty");
        let proj = FlutterProject::discover(&root);
        assert!(!proj.is_flutter_project);
        assert!(proj.pubspec.is_none());
        assert!(proj.pubspec_error.is_none());
        assert!(!proj.android.exists);
        assert!(proj.assets.existing.is_empty());
        assert!(proj.assets.missing.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn toolchain_report_summary_reports_found_and_missing_honestly() {
        let missing_all = ToolchainReport {
            android_sdk: ToolStatus::missing("Set ANDROID_HOME or ANDROID_SDK_ROOT"),
            android_ndk: ToolStatus::missing("NDK missing"),
            adb: ToolStatus::missing("adb not found"),
            jdk: ToolStatus::missing("Set JAVA_HOME or add javac to PATH"),
            gradle: ToolStatus::missing("gradle not found"),
            dart_sdk: ToolStatus::missing("dart not found"),
            flutter_sdk: ToolStatus::missing("flutter not found"),
        };
        let summary_missing = missing_all.summary();
        assert!(summary_missing.contains("[MISSING] Flutter SDK (flutter)"));
        assert!(summary_missing.contains("[MISSING] Dart SDK (dart)"));
        assert!(summary_missing.contains("[MISSING] Java compiler (javac)"));
        assert!(summary_missing.contains("[MISSING] Java runtime (java)"));
        assert!(summary_missing.contains("[MISSING] Gradle (gradle)"));
        assert!(summary_missing.contains("[MISSING] Android SDK"));
        assert!(summary_missing.contains("[MISSING] Android Debug Bridge (adb)"));
        assert!(summary_missing.contains("0/7 host toolchains detected."));
        assert!(summary_missing.contains("ANDROID_HOME"));

        let bin_dir = temp_project_dir("fake_jdk_bin");
        let javac_path = bin_dir.join("javac.exe");
        let java_path = bin_dir.join("java.exe");
        std::fs::write(&javac_path, b"").unwrap();
        std::fs::write(&java_path, b"").unwrap();

        let partial = ToolchainReport {
            android_sdk: ToolStatus::found(PathBuf::from("C:/Android/Sdk"), "Android SDK directory found"),
            android_ndk: ToolStatus::missing("optional"),
            adb: ToolStatus::found(PathBuf::from("C:/Android/Sdk/platform-tools/adb.exe"), "adb found"),
            jdk: ToolStatus::found(javac_path.clone(), "JDK javac found"),
            gradle: ToolStatus::missing("gradle not found"),
            dart_sdk: ToolStatus::found(PathBuf::from("C:/dart/bin/dart.exe"), "dart found"),
            flutter_sdk: ToolStatus::missing("flutter not found"),
        };
        let summary_partial = partial.summary();
        assert!(summary_partial.contains("[OK] Dart SDK (dart)"));
        assert!(summary_partial.contains("[OK] Java compiler (javac)"));
        assert!(summary_partial.contains("[OK] Java runtime (java)"));
        assert!(summary_partial.contains("[OK] Android SDK"));
        assert!(summary_partial.contains("[OK] Android Debug Bridge (adb)"));
        assert!(summary_partial.contains("[MISSING] Flutter SDK (flutter)"));
        assert!(summary_partial.contains("[MISSING] Gradle (gradle)"));
        assert!(summary_partial.contains("4/7 host toolchains detected."));
        assert!(!summary_partial.contains("Android SDK hint:"));

        let _ = std::fs::remove_dir_all(&bin_dir);
    }
}
