//! The New Module wizard: validation and the file plan it produces.
//!
//! Creating a module is two separate jobs: deciding whether the entered values
//! are usable, and describing exactly which files Android Studio would write.
//! Both live here, with no filesystem access at all - the wizard and its tests
//! share one answer, and the app stays the only thing that writes to disk.
//! Every path in a plan is relative to [`module_dir`].

/// Everything the module wizard needs, already entered by the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModuleSpec {
    pub name: String,
    pub namespace: String,
    pub min_sdk: u32,
}

/// Check the wizard fields before anything is planned.
///
/// The name becomes a Gradle path and a Kotlin class, the namespace becomes a
/// package and a folder path, and minSdk is written into the build file; each
/// rule here prevents a module that would not build.
pub fn validate(spec: &ModuleSpec) -> Result<(), String> {
    if spec.name.is_empty() {
        return Err("Enter a module name.".into());
    }
    if !valid_module_name(&spec.name) {
        return Err(format!(
            "\"{}\" is not a valid module name. Use lowercase letters, digits and underscores, starting with a letter.",
            spec.name
        ));
    }
    if !valid_namespace(&spec.namespace) {
        return Err(format!(
            "\"{}\" is not a valid namespace. Use dot-separated Java identifiers, for example com.example.mylib.",
            spec.namespace
        ));
    }
    if !(1..=99).contains(&spec.min_sdk) {
        return Err(format!(
            "minSdk {} is out of range. Choose a value from 1 to 99.",
            spec.min_sdk
        ));
    }
    Ok(())
}

/// Lowercase identifier: a letter first, then letters, digits or underscores.
fn valid_module_name(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) if first.is_ascii_lowercase() => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// One or more dot-separated Java identifiers, e.g. `com.example.mylib`.
fn valid_namespace(namespace: &str) -> bool {
    !namespace.is_empty() && namespace.split('.').all(valid_java_identifier)
}

fn valid_java_identifier(part: &str) -> bool {
    let mut chars = part.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphabetic() || first == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// One file the wizard will create, relative to the module directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlannedFile {
    pub relative_path: String,
    pub content: String,
}

/// Platform the generated library compiles against. Kept in step with the app
/// template so a module and the app that consumes it never disagree.
const COMPILE_SDK: u32 = 36;

/// Describe an Android library module: Gradle script, manifest, one Kotlin
/// class, and the two ProGuard rule files.
///
/// The plan is pure data - the caller joins each [`PlannedFile::relative_path`]
/// with [`module_dir`] and writes it. The namespace decides both the Kotlin
/// package line and the source folder, so they cannot drift apart.
pub fn plan(spec: &ModuleSpec) -> Vec<PlannedFile> {
    let class = pascal_case(&spec.name);
    vec![
        planned("build.gradle.kts", build_gradle(spec)),
        planned("src/main/AndroidManifest.xml", manifest()),
        planned(
            &format!(
                "src/main/kotlin/{}/{class}.kt",
                namespace_path(&spec.namespace)
            ),
            kotlin_source(spec),
        ),
        planned("proguard-rules.pro", proguard_rules()),
        planned("consumer-rules.pro", consumer_rules()),
    ]
}

fn planned(relative_path: &str, content: String) -> PlannedFile {
    PlannedFile {
        relative_path: relative_path.to_string(),
        content,
    }
}

/// Kotlin DSL build script for an Android library.
fn build_gradle(spec: &ModuleSpec) -> String {
    format!(
        "plugins {{\n    id(\"com.android.library\")\n    id(\"org.jetbrains.kotlin.android\")\n}}\n\nandroid {{\n    namespace = \"{namespace}\"\n    compileSdk = {compile_sdk}\n\n    defaultConfig {{\n        minSdk = {min_sdk}\n        consumerProguardFiles(\"consumer-rules.pro\")\n    }}\n\n    buildTypes {{\n        debug {{\n            isMinifyEnabled = false\n        }}\n        release {{\n            isMinifyEnabled = false\n            proguardFiles(\n                getDefaultProguardFile(\"proguard-android-optimize.txt\"),\n                \"proguard-rules.pro\"\n            )\n        }}\n    }}\n\n    compileOptions {{\n        sourceCompatibility = JavaVersion.VERSION_17\n        targetCompatibility = JavaVersion.VERSION_17\n    }}\n\n    kotlinOptions {{\n        jvmTarget = \"17\"\n    }}\n}}\n",
        namespace = &spec.namespace,
        compile_sdk = COMPILE_SDK,
        min_sdk = spec.min_sdk
    )
}

/// A library manifest has no package attribute: the Gradle namespace owns it.
fn manifest() -> String {
    "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<manifest xmlns:android=\"http://schemas.android.com/apk/res/android\">\n\n</manifest>\n".to_string()
}

/// The module's entry-point class, in the package derived from the namespace.
fn kotlin_source(spec: &ModuleSpec) -> String {
    let class = pascal_case(&spec.name);
    format!(
        "package {}\n\n/** Entry point for the {class} library. */\nclass {class}\n",
        spec.namespace
    )
}

fn proguard_rules() -> String {
    "# Add project-specific ProGuard rules here.\n# These rules apply when this module is shrunk.\n".to_string()
}

fn consumer_rules() -> String {
    "# Rules here are packaged with the library and applied to the apps that consume it.\n".to_string()
}

/// `my_lib` -> `MyLib`: the class name the wizard puts in the Kotlin file.
fn pascal_case(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for word in name.split('_').filter(|word| !word.is_empty()) {
        let mut chars = word.chars();
        if let Some(first) = chars.next() {
            out.extend(first.to_uppercase());
            out.push_str(chars.as_str());
        }
    }
    out
}

/// `com.example.mylib` -> `com/example/mylib` for the source folder.
fn namespace_path(namespace: &str) -> String {
    namespace.replace('.', "/")
}

/// Add a module to `settings.gradle(.kts)` without touching the rest.
///
/// The file's DSL is inferred from an existing `include("` call: Kotlin DSL
/// uses `include(":name")`, Groovy uses `include ':name'`. The line goes before
/// the first include so the root project stays first, and an existing line is
/// left alone so running the wizard twice cannot duplicate it.
pub fn add_include(settings: &str, name: &str) -> String {
    let line = if settings.contains("include(\"") {
        format!("include(\":{name}\")")
    } else {
        format!("include ':{name}'")
    };
    if settings.contains(&line) {
        return settings.to_string();
    }
    match insert_before_first_include(settings, &line) {
        Some(updated) => updated,
        None => append_line(settings, &line),
    }
}

/// Insert `line` ahead of the first include, keeping that line's indentation.
fn insert_before_first_include(settings: &str, line: &str) -> Option<String> {
    let newline = newline_of(settings);
    let mut offset = 0;
    for raw in settings.split_inclusive('\n') {
        let trimmed = raw.trim_start();
        if is_include_line(trimmed) {
            let indent = &raw[..raw.len() - trimmed.len()];
            let mut out = String::with_capacity(settings.len() + line.len() + newline.len());
            out.push_str(&settings[..offset]);
            out.push_str(indent);
            out.push_str(line);
            out.push_str(newline);
            out.push_str(&settings[offset..]);
            return Some(out);
        }
        offset += raw.len();
    }
    None
}

/// Append `line` as its own line, keeping the file's newline style.
fn append_line(settings: &str, line: &str) -> String {
    let newline = newline_of(settings);
    let mut out = String::with_capacity(settings.len() + line.len() + 2 * newline.len());
    out.push_str(settings);
    if !settings.is_empty() && !settings.ends_with('\n') {
        out.push_str(newline);
    }
    out.push_str(line);
    out.push_str(newline);
    out
}

/// `include(...)`, `include '...'` and `include "..."`, but not `includeBuild`.
fn is_include_line(line: &str) -> bool {
    match line.strip_prefix("include") {
        Some(rest) => match rest.chars().next() {
            Some(next) => next == '(' || next == '\'' || next == '"' || next.is_whitespace(),
            None => false,
        },
        None => false,
    }
}

/// Match the file's own line endings; Windows checkouts are usually CRLF.
fn newline_of(text: &str) -> &'static str {
    if text.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    }
}

/// Folder that holds the module. Modules are included at the project root, so
/// the folder is the module name itself.
pub fn module_dir(name: &str) -> String {
    name.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> ModuleSpec {
        ModuleSpec {
            name: "my_lib".to_string(),
            namespace: "com.example.mylib".to_string(),
            min_sdk: 24,
        }
    }

    fn content<'a>(files: &'a [PlannedFile], path: &str) -> &'a str {
        files
            .iter()
            .find(|file| file.relative_path == path)
            .map(|file| file.content.as_str())
            .unwrap_or_else(|| panic!("missing planned file: {path}"))
    }

    #[test]
    fn a_complete_spec_is_valid() {
        assert_eq!(validate(&spec()), Ok(()));
        // A single-segment namespace is still a legal Java package.
        let single = ModuleSpec {
            namespace: "mylib".into(),
            ..spec()
        };
        assert_eq!(validate(&single), Ok(()));
    }

    #[test]
    fn bad_names_are_rejected() {
        for name in ["", "MyLib", "1lib", "my-lib", "my lib", "my.lib"] {
            let bad = ModuleSpec {
                name: name.into(),
                ..spec()
            };
            assert!(validate(&bad).is_err(), "{name:?} should be invalid");
        }
    }

    #[test]
    fn bad_namespaces_are_rejected() {
        for namespace in [
            "",
            ".com.example",
            "com..example",
            "com.1example",
            "com.ex-ample",
            "com.example.",
        ] {
            let bad = ModuleSpec {
                namespace: namespace.into(),
                ..spec()
            };
            assert!(
                validate(&bad).is_err(),
                "{namespace:?} should be invalid"
            );
        }
    }

    #[test]
    fn min_sdk_must_fit_the_supported_range() {
        for min_sdk in [0, 100, u32::MAX] {
            let bad = ModuleSpec { min_sdk, ..spec() };
            assert!(validate(&bad).is_err(), "minSdk {min_sdk} should be invalid");
        }
        for min_sdk in [1, 24, 99] {
            let good = ModuleSpec { min_sdk, ..spec() };
            assert_eq!(validate(&good), Ok(()));
        }
    }

    #[test]
    fn plan_lays_out_an_android_library_module() {
        let files = plan(&spec());
        let paths: Vec<&str> = files
            .iter()
            .map(|file| file.relative_path.as_str())
            .collect();
        assert_eq!(
            paths,
            [
                "build.gradle.kts",
                "src/main/AndroidManifest.xml",
                "src/main/kotlin/com/example/mylib/MyLib.kt",
                "proguard-rules.pro",
                "consumer-rules.pro",
            ]
        );

        let gradle = content(&files, "build.gradle.kts");
        assert!(
            gradle.contains("id(\"com.android.library\")"),
            "{gradle}"
        );
        assert!(
            gradle.contains("id(\"org.jetbrains.kotlin.android\")"),
            "{gradle}"
        );
        assert!(
            gradle.contains("namespace = \"com.example.mylib\""),
            "{gradle}"
        );
        assert!(gradle.contains("compileSdk = 36"), "{gradle}");
        assert!(gradle.contains("minSdk = 24"), "{gradle}");
        assert!(gradle.contains("debug {"), "{gradle}");
        assert!(gradle.contains("release {"), "{gradle}");

        let kotlin = content(&files, "src/main/kotlin/com/example/mylib/MyLib.kt");
        assert!(kotlin.contains("package com.example.mylib"), "{kotlin}");
        assert!(kotlin.contains("class MyLib"), "{kotlin}");

        let manifest = content(&files, "src/main/AndroidManifest.xml");
        assert!(manifest.contains("<manifest"), "{manifest}");
        assert!(
            !manifest.contains("package="),
            "the Gradle namespace owns the package: {manifest}"
        );
    }

    #[test]
    fn include_uses_the_kotlin_dsl_and_goes_before_the_first_include() {
        let settings = "rootProject.name = \"demo\"\ninclude(\":app\")\n";
        assert_eq!(
            add_include(settings, "mylib"),
            "rootProject.name = \"demo\"\ninclude(\":mylib\")\ninclude(\":app\")\n"
        );
    }

    #[test]
    fn include_uses_the_groovy_dsl_when_no_kotlin_include_exists() {
        let settings = "rootProject.name = 'demo'\ninclude ':app'\n";
        assert_eq!(
            add_include(settings, "mylib"),
            "rootProject.name = 'demo'\ninclude ':mylib'\ninclude ':app'\n"
        );
    }

    #[test]
    fn include_is_appended_when_there_is_nothing_to_insert_before() {
        assert_eq!(
            add_include("rootProject.name = \"demo\"\n", "mylib"),
            "rootProject.name = \"demo\"\ninclude ':mylib'\n"
        );
        assert_eq!(add_include("", "mylib"), "include ':mylib'\n");
    }

    #[test]
    fn adding_the_same_include_twice_changes_nothing() {
        for settings in ["include(\":app\")\n", "include ':app'\n"] {
            let once = add_include(settings, "mylib");
            assert_eq!(add_include(&once, "mylib"), once);
        }
    }

    #[test]
    fn pascal_case_builds_the_class_name_from_snake_case() {
        assert_eq!(pascal_case("my_lib"), "MyLib");
        assert_eq!(pascal_case("smart_medicine_box"), "SmartMedicineBox");
        assert_eq!(pascal_case("lib2"), "Lib2");
    }

    #[test]
    fn module_dir_is_the_name_at_the_project_root() {
        assert_eq!(module_dir("mylib"), "mylib");
    }
}
