//! Non-destructive Flutter project scaffolding.

use std::io;
use std::path::{Component, Path, PathBuf};

/// Specification for generating a minimal Flutter project skeleton.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScaffoldSpec {
    pub target_dir: PathBuf,
    pub package_name: String,
    pub description: String,
    pub org: Option<String>,
    pub dart_sdk_constraint: String,
    pub flutter_sdk_constraint: Option<String>,
    pub overwrite_existing: bool,
}

impl ScaffoldSpec {
    /// Creates a default non-destructive spec for a Flutter app in `target_dir`.
    pub fn new(target_dir: impl Into<PathBuf>, package_name: impl Into<String>) -> Self {
        Self {
            target_dir: target_dir.into(),
            package_name: package_name.into(),
            description: "A new Flutter project.".to_string(),
            org: None,
            dart_sdk_constraint: ">=3.0.0 <4.0.0".to_string(),
            flutter_sdk_constraint: Some(">=3.16.0".to_string()),
            overwrite_existing: false,
        }
    }

    /// Sets the project description in a builder style.
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = description.into();
        self
    }

    /// Sets the reverse-domain Android organization prefix (e.g. `"com.example"`).
    pub fn with_org(mut self, org: impl Into<String>) -> Self {
        self.org = Some(org.into());
        self
    }

    /// Sets whether existing files may be overwritten.
    pub fn with_overwrite(mut self, overwrite: bool) -> Self {
        self.overwrite_existing = overwrite;
        self
    }
}

const DART_RESERVED_WORDS: &[&str] = &[
    "assert", "break", "case", "catch", "class", "const", "continue", "default", "do", "else",
    "enum", "extends", "false", "final", "finally", "for", "if", "in", "is", "new", "null",
    "rethrow", "return", "super", "switch", "this", "throw", "true", "try", "var", "void",
    "while", "with",
];

/// Validates a Dart package name against `^[a-z][a-z0-9_]*$` and reserved words.
pub fn validate_package_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("package name must not be empty".to_string());
    }
    let mut chars = name.bytes();
    let first = chars.next().unwrap();
    if !first.is_ascii_lowercase() {
        return Err(format!(
            "package name '{name}' must start with a lowercase ASCII letter (a-z)"
        ));
    }
    if !chars.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_') {
        return Err(format!(
            "package name '{name}' must contain only lowercase ASCII letters, digits, and underscores (^[a-z][a-z0-9_]*$)"
        ));
    }
    if DART_RESERVED_WORDS.contains(&name) {
        return Err(format!(
            "package name '{name}' must not be a Dart reserved word"
        ));
    }
    Ok(())
}

/// Generates a minimal Flutter project without overwriting existing files unless
/// `spec.overwrite_existing` is explicitly `true`.
///
/// Generates:
/// - `pubspec.yaml`
/// - `lib/main.dart`
/// - `test/widget_test.dart`
/// - `analysis_options.yaml`
/// - `.gitignore`
/// - `README.md`
///
/// Conflict checking runs across all target paths before creating any directory or file.
pub fn create_flutter_project(spec: &ScaffoldSpec) -> Result<Vec<PathBuf>, String> {
    validate_package_name(&spec.package_name)?;

    let files = build_scaffold_files(spec);

    if !spec.overwrite_existing {
        let existing: Vec<String> = files
            .iter()
            .filter_map(|(rel, _)| {
                let p = spec.target_dir.join(rel);
                p.exists().then(|| p.display().to_string())
            })
            .collect();
        if !existing.is_empty() {
            return Err(format!(
                "refusing to overwrite existing file(s): {}",
                existing.join(", ")
            ));
        }
    }

    let mut written = Vec::with_capacity(files.len());
    for (rel, content) in files {
        let full_path = spec.target_dir.join(rel);
        if let Some(parent) = full_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                format!(
                    "failed to create directory '{}': {e}",
                    parent.display()
                )
            })?;
        }
        std::fs::write(&full_path, content).map_err(|e| {
            format!("failed to write '{}': {e}", full_path.display())
        })?;
        written.push(full_path);
    }

    Ok(written)
}

fn build_scaffold_files(spec: &ScaffoldSpec) -> Vec<(&'static str, String)> {
    let app_title = title_case_package(&spec.package_name);
    let escaped_desc = spec.description.replace('\\', "\\\\").replace('"', "\\\"");

    let mut env_block = format!("  sdk: \"{}\"\n", spec.dart_sdk_constraint);
    if let Some(fl) = &spec.flutter_sdk_constraint {
        env_block.push_str(&format!("  flutter: \"{fl}\"\n"));
    }

    let pubspec = format!(
        r#"name: {pkg}
description: "{escaped_desc}"
publish_to: 'none'
version: 1.0.0+1

environment:
{env_block}
dependencies:
  flutter:
    sdk: flutter

dev_dependencies:
  flutter_test:
    sdk: flutter
  flutter_lints: ^3.0.0

flutter:
  uses-material-design: true
"#,
        pkg = spec.package_name,
    );

    let main_dart = format!(
        r#"import 'package:flutter/material.dart';

void main() {{
  runApp(const MyApp());
}}

class MyApp extends StatelessWidget {{
  const MyApp({{super.key}});

  @override
  Widget build(BuildContext context) {{
    return MaterialApp(
      title: '{app_title}',
      theme: ThemeData(
        colorScheme: ColorScheme.fromSeed(seedColor: Colors.deepPurple),
        useMaterial3: true,
      ),
      home: const MyHomePage(title: '{app_title}'),
    );
  }}
}}

class MyHomePage extends StatefulWidget {{
  const MyHomePage({{super.key, required this.title}});

  final String title;

  @override
  State<MyHomePage> createState() => _MyHomePageState();
}}

class _MyHomePageState extends State<MyHomePage> {{
  int _counter = 0;

  void _incrementCounter() {{
    setState(() {{
      _counter++;
    }});
  }}

  @override
  Widget build(BuildContext context) {{
    return Scaffold(
      appBar: AppBar(
        backgroundColor: Theme.of(context).colorScheme.inversePrimary,
        title: Text(widget.title),
      ),
      body: Center(
        child: Column(
          mainAxisAlignment: MainAxisAlignment.center,
          children: <Widget>[
            const Text('You have pushed the button this many times:'),
            Text(
              '$_counter',
              style: Theme.of(context).textTheme.headlineMedium,
            ),
          ],
        ),
      ),
      floatingActionButton: FloatingActionButton(
        onPressed: _incrementCounter,
        tooltip: 'Increment',
        child: const Icon(Icons.add),
      ),
    );
  }}
}}
"#
    );

    let widget_test = format!(
        r#"import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

import 'package:{pkg}/main.dart';

void main() {{
  testWidgets('Counter increments smoke test', (WidgetTester tester) async {{
    await tester.pumpWidget(const MyApp());

    expect(find.text('0'), findsOneWidget);
    expect(find.text('1'), findsNothing);

    await tester.tap(find.byIcon(Icons.add));
    await tester.pump();

    expect(find.text('0'), findsNothing);
    expect(find.text('1'), findsOneWidget);
  }});
}}
"#,
        pkg = spec.package_name,
    );

    let analysis_options = r#"include: package:flutter_lints/flutter.yaml

linter:
  rules:
    prefer_const_constructors: true
"#
    .to_string();

    let gitignore = r#".dart_tool/
.packages
.flutter-plugins
.flutter-plugins-dependencies
build/
*.iml
.idea/
.vscode/
"#
    .to_string();

    let org_note = spec
        .org
        .as_deref()
        .map(|o| format!("\nOrganization: `{o}`\n"))
        .unwrap_or_default();

    let readme = format!(
        r#"# {pkg}

{desc}
{org_note}
## Getting Started

Run with the Flutter SDK to generate platform runners (such as `android/`) if needed:

```sh
flutter create .
flutter pub get
flutter run
```
"#,
        pkg = spec.package_name,
        desc = spec.description,
    );

    vec![
        ("pubspec.yaml", pubspec),
        ("lib/main.dart", main_dart),
        ("test/widget_test.dart", widget_test),
        ("analysis_options.yaml", analysis_options),
        (".gitignore", gitignore),
        ("README.md", readme),
    ]
}

fn title_case_package(name: &str) -> String {
    name.split('_')
        .filter(|s| !s.is_empty())
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) => first.to_ascii_uppercase().to_string() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn validate_org_prefix(org: &str) -> io::Result<String> {
    let trimmed = org.trim();
    if trimmed.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Android organization prefix must not be empty",
        ));
    }
    if trimmed.contains('/') || trimmed.contains('\\') || trimmed.contains("..") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("Android organization prefix '{trimmed}' must not contain path separators or '..'"),
        ));
    }

    let mut normalized_segments = Vec::new();
    for seg in trimmed.split('.') {
        if seg.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("Android organization prefix '{trimmed}' contains an empty segment"),
            ));
        }
        let mut bytes = seg.bytes();
        let first = bytes.next().unwrap();
        if !first.is_ascii_alphabetic() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "Android organization segment '{seg}' must start with an ASCII letter"
                ),
            ));
        }
        if !bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "Android organization segment '{seg}' must contain only ASCII letters, digits, and underscores"
                ),
            ));
        }
        normalized_segments.push(seg.to_ascii_lowercase());
    }

    Ok(normalized_segments.join("."))
}

fn ensure_safe_relative_path(rel: &str) -> io::Result<()> {
    let path = Path::new(rel);
    if path.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("refusing absolute scaffold path '{rel}'"),
        ));
    }
    for comp in path.components() {
        if !matches!(comp, Component::Normal(_)) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("refusing unsafe scaffold path '{rel}'"),
            ));
        }
    }
    Ok(())
}

fn escape_xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

/// Generates a modern Kotlin-DSL Android runner inside `project_dir/android/`.
///
/// Generated files:
/// - `android/settings.gradle.kts`
/// - `android/build.gradle.kts`
/// - `android/gradle.properties`
/// - `android/app/build.gradle.kts`
/// - `android/app/src/main/AndroidManifest.xml`
/// - `android/app/src/main/kotlin/<org_path>/MainActivity.kt`
/// - `android/app/src/main/res/values/styles.xml`
///
/// When `overwrite` is `false`, existing files are left untouched and omitted from the
/// returned list, making repeated calls idempotent. When `overwrite` is `true`, all
/// generated files are written/replaced and returned.
///
/// Validates `spec.package_name` and `spec.org` (defaulting to `"com.example"`) and
/// rejects path traversal or unsafe identifier segments.
pub fn generate_android_runner(
    project_dir: &Path,
    spec: &ScaffoldSpec,
    overwrite: bool,
) -> io::Result<Vec<PathBuf>> {
    validate_package_name(&spec.package_name)
        .map_err(|msg| io::Error::new(io::ErrorKind::InvalidInput, msg))?;

    let org = match spec.org.as_deref() {
        Some(raw) => validate_org_prefix(raw)?,
        None => "com.example".to_string(),
    };
    let application_id = format!("{org}.{}", spec.package_name);
    let org_path = application_id.replace('.', "/");
    let app_label = escape_xml(&title_case_package(&spec.package_name));

    let settings_gradle_kts = r#"pluginManagement {
    val flutterSdkPath = run {
        val properties = java.util.Properties()
        val localPropertiesFile = file("local.properties")
        if (localPropertiesFile.exists()) {
            localPropertiesFile.inputStream().use { properties.load(it) }
        }
        val flutterSdkPath = properties.getProperty("flutter.sdk")
        require(flutterSdkPath != null) { "flutter.sdk not set in local.properties" }
        flutterSdkPath
    }

    includeBuild("$flutterSdkPath/packages/flutter_tools/gradle")

    repositories {
        google()
        mavenCentral()
        gradlePluginPortal()
    }
}

plugins {
    id("dev.flutter.flutter-plugin-loader") version "1.0.0"
    id("com.android.application") version "8.7.0" apply false
    id("org.jetbrains.kotlin.android") version "2.1.0" apply false
}

include(":app")
"#
    .to_string();

    let build_gradle_kts = r#"allprojects {
    repositories {
        google()
        mavenCentral()
    }
}

val newBuildDir: Directory = rootProject.layout.buildDirectory.dir("../../build").get()
rootProject.layout.buildDirectory.value(newBuildDir)

subprojects {
    val newSubprojectBuildDir: Directory = newBuildDir.dir(project.name)
    project.layout.buildDirectory.value(newSubprojectBuildDir)
}

subprojects {
    project.evaluationDependsOn(":app")
}

tasks.register<Delete>("clean") {
    delete(rootProject.layout.buildDirectory)
}
"#
    .to_string();

    let gradle_properties = r#"org.gradle.jvmargs=-Xmx4G -XX:MaxMetaspaceSize=2G -XX:+HeapDumpOnOutOfMemoryError
android.useAndroidX=true
android.enableJetifier=true
"#
    .to_string();

    let app_build_gradle_kts = format!(
        r#"plugins {{
    id("com.android.application")
    id("kotlin-android")
    // The Flutter Gradle Plugin must be applied after the Android and Kotlin Gradle plugins.
    id("dev.flutter.flutter-gradle-plugin")
}}

android {{
    namespace = "{application_id}"
    compileSdk = flutter.compileSdkVersion
    ndkVersion = flutter.ndkVersion

    compileOptions {{
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }}

    kotlinOptions {{
        jvmTarget = JavaVersion.VERSION_17.toString()
    }}

    defaultConfig {{
        applicationId = "{application_id}"
        minSdk = flutter.minSdkVersion
        targetSdk = flutter.targetSdkVersion
        versionCode = flutter.versionCode
        versionName = flutter.versionName
    }}

    buildTypes {{
        release {{
            // Signing with the debug keys for now so `flutter run --release` works.
            signingConfig = signingConfigs.getByName("debug")
        }}
    }}
}}

flutter {{
    source = "../.."
}}
"#
    );

    let android_manifest = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<manifest xmlns:android="http://schemas.android.com/apk/res/android">
    <application
        android:label="{app_label}"
        android:name="${{applicationName}}">
        <activity
            android:name=".MainActivity"
            android:exported="true"
            android:launchMode="singleTop"
            android:theme="@style/LaunchTheme"
            android:configChanges="orientation|keyboardHidden|keyboard|screenSize|smallestScreenSize|locale|layoutDirection|fontScale|screenLayout|density|uiMode"
            android:hardwareAccelerated="true"
            android:windowSoftInputMode="adjustResize">
            <meta-data
                android:name="io.flutter.embedding.android.NormalTheme"
                android:resource="@style/NormalTheme" />
            <intent-filter>
                <action android:name="android.intent.action.MAIN" />
                <category android:name="android.intent.category.LAUNCHER" />
            </intent-filter>
        </activity>
        <meta-data
            android:name="flutterEmbedding"
            android:value="2" />
    </application>
    <queries>
        <intent>
            <action android:name="android.intent.action.PROCESS_TEXT" />
            <data android:mimeType="text/plain" />
        </intent>
    </queries>
</manifest>
"#
    );

    let main_activity_rel = format!("android/app/src/main/kotlin/{org_path}/MainActivity.kt");
    let main_activity_kt = format!(
        r#"package {application_id}

import io.flutter.embedding.android.FlutterActivity

class MainActivity : FlutterActivity()
"#
    );

    let styles_xml = r#"<?xml version="1.0" encoding="utf-8"?>
<resources>
    <style name="LaunchTheme" parent="@android:style/Theme.Light.NoTitleBar">
        <item name="android:windowBackground">@android:color/white</item>
    </style>
    <style name="NormalTheme" parent="@android:style/Theme.Light.NoTitleBar">
        <item name="android:windowBackground">?android:colorBackground</item>
    </style>
</resources>
"#
    .to_string();

    let files = vec![
        ("android/settings.gradle.kts".to_string(), settings_gradle_kts),
        ("android/build.gradle.kts".to_string(), build_gradle_kts),
        ("android/gradle.properties".to_string(), gradle_properties),
        ("android/app/build.gradle.kts".to_string(), app_build_gradle_kts),
        (
            "android/app/src/main/AndroidManifest.xml".to_string(),
            android_manifest,
        ),
        (main_activity_rel, main_activity_kt),
        (
            "android/app/src/main/res/values/styles.xml".to_string(),
            styles_xml,
        ),
    ];

    for (rel, _) in &files {
        ensure_safe_relative_path(rel)?;
    }

    let mut written = Vec::new();
    for (rel, content) in files {
        let full_path = project_dir.join(&rel);
        if !overwrite && full_path.exists() {
            continue;
        }
        if let Some(parent) = full_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&full_path, content)?;
        written.push(full_path);
    }

    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pubspec::parse_pubspec;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "flutter_tools_scaffold_{label}_{}_{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn validates_dart_package_names() {
        assert!(validate_package_name("my_app").is_ok());
        assert!(validate_package_name("app2").is_ok());
        assert!(validate_package_name("a").is_ok());

        for bad in ["", "MyApp", "2app", "_private", "my-app", "my app", "class", "void"] {
            assert!(
                validate_package_name(bad).is_err(),
                "expected error for package name {bad:?}"
            );
        }
    }

    #[test]
    fn creates_project_and_refuses_overwrite_by_default() {
        let dir = temp_dir("create");
        let spec = ScaffoldSpec::new(&dir, "hello_flutter");
        let created = create_flutter_project(&spec).unwrap();
        assert_eq!(created.len(), 6);

        let pubspec_text = std::fs::read_to_string(dir.join("pubspec.yaml")).unwrap();
        let parsed = parse_pubspec(&pubspec_text).unwrap();
        assert_eq!(parsed.name, "hello_flutter");
        assert!(parsed.is_flutter_project());
        assert!(parsed.flutter.uses_material_design);

        let main_text = std::fs::read_to_string(dir.join("lib/main.dart")).unwrap();
        assert!(main_text.contains("Hello Flutter"));
        let test_text = std::fs::read_to_string(dir.join("test/widget_test.dart")).unwrap();
        assert!(test_text.contains("package:hello_flutter/main.dart"));

        // Non-destructive: refuses overwrite when overwrite_existing == false
        std::fs::write(dir.join("README.md"), "USER CONTENT").unwrap();
        let err = create_flutter_project(&spec).unwrap_err();
        assert!(err.contains("refusing to overwrite"));
        assert_eq!(
            std::fs::read_to_string(dir.join("README.md")).unwrap(),
            "USER CONTENT"
        );

        // Explicit overwrite succeeds
        let mut overwrite_spec = spec;
        overwrite_spec.overwrite_existing = true;
        assert_eq!(create_flutter_project(&overwrite_spec).unwrap().len(), 6);
        assert!(std::fs::read_to_string(dir.join("README.md"))
            .unwrap()
            .contains("# hello_flutter"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn refuses_partial_write_when_one_file_conflicts() {
        let dir = temp_dir("partial");
        std::fs::create_dir_all(dir.join("lib")).unwrap();
        std::fs::write(dir.join("lib/main.dart"), "existing").unwrap();

        let spec = ScaffoldSpec::new(&dir, "safe_app");
        assert!(create_flutter_project(&spec).is_err());
        assert!(!dir.join("pubspec.yaml").exists());
        assert_eq!(
            std::fs::read_to_string(dir.join("lib/main.dart")).unwrap(),
            "existing"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn generates_android_runner_layout_and_is_idempotent() {
        let dir = temp_dir("android_runner");
        let spec = ScaffoldSpec::new(&dir, "my_cool_app").with_org("com.Acme");

        let written = generate_android_runner(&dir, &spec, false).unwrap();
        assert_eq!(written.len(), 7);

        let expected = [
            "android/settings.gradle.kts",
            "android/build.gradle.kts",
            "android/gradle.properties",
            "android/app/build.gradle.kts",
            "android/app/src/main/AndroidManifest.xml",
            "android/app/src/main/kotlin/com/acme/my_cool_app/MainActivity.kt",
            "android/app/src/main/res/values/styles.xml",
        ];
        for rel in expected {
            assert!(dir.join(rel).is_file(), "missing generated file {rel}");
        }

        let app_gradle = std::fs::read_to_string(dir.join("android/app/build.gradle.kts")).unwrap();
        assert!(app_gradle.contains("namespace = \"com.acme.my_cool_app\""));
        assert!(app_gradle.contains("applicationId = \"com.acme.my_cool_app\""));
        assert!(app_gradle.contains("dev.flutter.flutter-gradle-plugin"));

        let main_kt = std::fs::read_to_string(
            dir.join("android/app/src/main/kotlin/com/acme/my_cool_app/MainActivity.kt"),
        )
        .unwrap();
        assert!(main_kt.contains("package com.acme.my_cool_app"));
        assert!(main_kt.contains("class MainActivity : FlutterActivity()"));

        let manifest =
            std::fs::read_to_string(dir.join("android/app/src/main/AndroidManifest.xml")).unwrap();
        assert!(manifest.starts_with("<?xml version=\"1.0\" encoding=\"utf-8\"?>"));
        assert!(manifest.contains("xmlns:android=\"http://schemas.android.com/apk/res/android\""));
        assert!(manifest.contains("android:label=\"My Cool App\""));
        assert!(manifest.contains("android.intent.action.MAIN"));
        assert!(manifest.contains("android.intent.category.LAUNCHER"));
        assert!(manifest.contains("flutterEmbedding"));

        let styles =
            std::fs::read_to_string(dir.join("android/app/src/main/res/values/styles.xml"))
                .unwrap();
        assert!(styles.contains("LaunchTheme"));
        assert!(styles.contains("NormalTheme"));

        // Idempotent when overwrite == false: preserves edits and writes 0 files
        let props_path = dir.join("android/gradle.properties");
        std::fs::write(&props_path, "# custom user edits\n").unwrap();
        let second = generate_android_runner(&dir, &spec, false).unwrap();
        assert!(second.is_empty());
        assert_eq!(
            std::fs::read_to_string(&props_path).unwrap(),
            "# custom user edits\n"
        );

        // overwrite == true rewrites all 7 files
        let third = generate_android_runner(&dir, &spec, true).unwrap();
        assert_eq!(third.len(), 7);
        assert!(std::fs::read_to_string(&props_path)
            .unwrap()
            .contains("android.useAndroidX=true"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn android_runner_rejects_path_traversal_and_bad_org() {
        let dir = temp_dir("android_traversal");
        for bad_org in [
            "",
            "com..example",
            "../evil",
            "com/evil",
            "com\\evil",
            ".com.example",
            "com.example.",
            "1com.example",
            "com.exa-mple",
        ] {
            let spec = ScaffoldSpec::new(&dir, "valid_app").with_org(bad_org);
            let err = generate_android_runner(&dir, &spec, false).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidInput, "org={bad_org:?}");
        }

        let bad_pkg = ScaffoldSpec::new(&dir, "../escape");
        assert!(generate_android_runner(&dir, &bad_pkg, false).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
