//! Native app template wizard (RS-354).
//!
//! Generates a starter JNI project: Kotlin `MainActivity` loading a C++
//! shared library that is built by CMake, plus the Gradle block wiring the
//! native build into the app module. The NDK is optional - when the wizard
//! knows which installed NDK to use it is pinned, otherwise Gradle falls back
//! to its default.
//!
//! Everything is `std` only so the module compiles and tests on its own:
//! `rustc --edition 2021 --test src/nativewizard.rs`.

/// CMake version the template pins in Gradle and in `CMakeLists.txt`.
pub const CMAKE_VERSION: &str = "3.22.1";

/// One generated native project: metadata plus every file's relative path and
/// text content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeProject {
    pub name: String,
    pub language: String,
    pub cmake_version: String,
    pub ndk_version: Option<String>,
    pub files: Vec<(String, String)>,
}

/// Build the starter project for `name` in `package`, optionally pinning `ndk`.
///
/// The module name doubles as the CMake target and the shared-library name, so
/// it must be a C/C++ identifier. The package becomes both the Kotlin package
/// statement and the `MainActivity.kt` directory path, so it must be a dotted
/// Java package without spaces.
pub fn generate(name: &str, package: &str, ndk: Option<&str>) -> Result<NativeProject, String> {
    validate_module(name)?;
    validate_package(package)?;

    // `None` means "let Gradle choose"; only a selected NDK is recorded.
    let ndk_version = ndk.map(str::to_string);

    // Project-relative paths always use `/`, even on Windows: these are entries
    // inside an Android project consumed by Gradle, not local filesystem paths.
    let files = vec![
        (
            "app/src/main/cpp/CMakeLists.txt".to_string(),
            cmake_lists(name, CMAKE_VERSION),
        ),
        (
            "app/src/main/cpp/native-lib.cpp".to_string(),
            jni_source(name),
        ),
        (
            format!(
                "app/src/main/java/{}/MainActivity.kt",
                package_path(package)
            ),
            main_activity(package, name),
        ),
        (
            "app/build.gradle.kts".to_string(),
            gradle_block(ndk_version.as_deref()),
        ),
    ];

    Ok(NativeProject {
        name: name.to_string(),
        language: "cpp".to_string(),
        cmake_version: CMAKE_VERSION.to_string(),
        ndk_version,
        files,
    })
}

/// Render `CMakeLists.txt` for a shared JNI library named `name`.
pub fn cmake_lists(name: &str, cmake_version: &str) -> String {
    // `log` is a system library on Android, so it is located at configure time
    // instead of being hard-coded to a path.
    format!(
        "cmake_minimum_required(VERSION {cmake_version})\n\
         project(\"{name}\")\n\
         \n\
         add_library({name} SHARED native-lib.cpp)\n\
         \n\
         find_library(log-lib log)\n\
         \n\
         target_link_libraries({name} ${{log-lib}})\n"
    )
}

/// Render `native-lib.cpp` with the `stringFromJNI` JNI entry point.
///
/// The JNI symbol encodes package, class and method. Only the module is known
/// here, so the template uses it as the symbol prefix; renaming the package
/// means renaming this symbol to match.
pub fn jni_source(module: &str) -> String {
    let mut text = format!(
        "#include <jni.h>\n\
         #include <string>\n\
         \n\
         extern \"C\" JNIEXPORT jstring JNICALL\n\
         Java_{module}_MainActivity_stringFromJNI(JNIEnv* env, jobject /* this */) {{\n"
    );
    text.push_str(&format!(
        "    std::string hello = \"Hello from {module}\";\n"
    ));
    text.push_str("    return env->NewStringUTF(hello.c_str());\n}\n");
    text
}

/// Render `MainActivity.kt` for `package`, loading the `module` library.
pub fn main_activity(package: &str, module: &str) -> String {
    let mut text = format!("package {package}\n\n");
    text.push_str(concat!(
        "import android.app.Activity\n",
        "import android.os.Bundle\n",
        "import android.widget.TextView\n",
        "\n",
        "class MainActivity : Activity() {\n",
        "    override fun onCreate(savedInstanceState: Bundle?) {\n",
        "        super.onCreate(savedInstanceState)\n",
        "        val text = TextView(this)\n",
        "        text.text = stringFromJNI()\n",
        "        setContentView(text)\n",
        "    }\n",
        "\n",
        "    external fun stringFromJNI(): String\n",
        "\n",
        "    companion object {\n",
        "        init {\n",
    ));
    text.push_str(&format!("            System.loadLibrary(\"{module}\")\n"));
    text.push_str(concat!("        }\n", "    }\n", "}\n"));
    text
}

/// Render the `android` block that wires CMake into the app module.
///
/// `ndkVersion` is emitted only when an NDK was selected: Gradle resolves its
/// own default otherwise, and pinning an empty value would break the build.
pub fn gradle_block(ndk: Option<&str>) -> String {
    let mut text = String::from("android {\n");
    if let Some(version) = ndk {
        text.push_str(&format!("    ndkVersion = \"{version}\"\n\n"));
    }
    text.push_str(concat!(
        "    defaultConfig {\n",
        "        externalNativeBuild {\n",
        "            cmake {\n",
        "                cppFlags += \"-std=c++17\"\n",
        "            }\n",
        "        }\n",
        "    }\n",
        "\n",
        "    externalNativeBuild {\n",
        "        cmake {\n",
        "            path = file(\"src/main/cpp/CMakeLists.txt\")\n",
    ));
    text.push_str(&format!("            version = \"{CMAKE_VERSION}\"\n"));
    text.push_str(concat!("        }\n", "    }\n", "}\n"));
    text
}

/// One line describing the generated project, e.g. for a wizard review page.
pub fn summary(project: &NativeProject) -> String {
    format!(
        "{} ({}), CMake {}, NDK {}, {} file(s)",
        project.name,
        project.language,
        project.cmake_version,
        project.ndk_version.as_deref().unwrap_or("none"),
        project.files.len()
    )
}

/// Package directories below `app/src/main/java`, joined with `/`.
fn package_path(package: &str) -> String {
    package.split('.').collect::<Vec<_>>().join("/")
}

/// A module name is a C/C++ identifier: letters, digits and `_`, not empty and
/// not starting with a digit.
fn validate_module(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("module name is required".to_string());
    }
    if name.starts_with(|c: char| c.is_ascii_digit()) {
        return Err(format!("module name cannot start with a digit: {name}"));
    }
    if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err(format!(
            "module name may only contain letters, digits and '_': {name}"
        ));
    }
    Ok(())
}

/// A package must be dotted and space free; it becomes a path and a Kotlin
/// package statement.
fn validate_package(package: &str) -> Result<(), String> {
    if package.contains(char::is_whitespace) {
        return Err(format!("package cannot contain whitespace: {package}"));
    }
    if !package.contains('.') {
        return Err(format!("package must contain a dot: {package}"));
    }
    // `com..example` and a trailing dot would produce empty path segments.
    if package.split('.').any(str::is_empty) {
        return Err(format!("package has an empty segment: {package}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> NativeProject {
        generate("myapp", "com.example.myapp", Some("25.2.9519653")).expect("valid template")
    }

    #[test]
    fn generate_writes_four_named_files() {
        let project = project();
        let names: Vec<&str> = project
            .files
            .iter()
            .map(|(path, _)| path.as_str())
            .collect();
        assert_eq!(
            names,
            vec![
                "app/src/main/cpp/CMakeLists.txt",
                "app/src/main/cpp/native-lib.cpp",
                "app/src/main/java/com/example/myapp/MainActivity.kt",
                "app/build.gradle.kts",
            ]
        );
        assert_eq!(project.language, "cpp");
        assert_eq!(project.cmake_version, "3.22.1");
        assert_eq!(project.ndk_version.as_deref(), Some("25.2.9519653"));
    }

    #[test]
    fn module_name_cannot_start_with_a_digit() {
        assert!(generate("9app", "com.example", None).is_err());
        assert!(generate("", "com.example", None).is_err());
    }

    #[test]
    fn package_needs_a_dot_and_no_spaces() {
        assert!(generate("myapp", "example", None).is_err());
        assert!(generate("myapp", "com example", None).is_err());
    }

    #[test]
    fn cmake_lists_declares_the_shared_target() {
        let text = cmake_lists("myapp", CMAKE_VERSION);
        assert!(text.contains("cmake_minimum_required(VERSION 3.22.1)"));
        assert!(text.contains("project(\"myapp\")"));
        assert!(text.contains("add_library(myapp SHARED native-lib.cpp)"));
        assert!(text.contains("find_library(log-lib log)"));
        assert!(text.contains("target_link_libraries(myapp ${log-lib})"));
    }

    #[test]
    fn jni_source_exports_the_greeting() {
        let text = jni_source("myapp");
        assert!(text.contains("extern \"C\" JNIEXPORT jstring JNICALL"));
        assert!(text.contains("stringFromJNI"));
        assert!(text.contains("\"Hello from myapp\""));
        assert!(text.contains("env->NewStringUTF"));
    }

    #[test]
    fn main_activity_loads_the_library() {
        let text = main_activity("com.example.myapp", "myapp");
        assert!(text.starts_with("package com.example.myapp\n"));
        assert!(text.contains("System.loadLibrary(\"myapp\")"));
        assert!(text.contains("external fun stringFromJNI(): String"));
    }

    #[test]
    fn gradle_block_pins_the_ndk_only_when_known() {
        let pinned = gradle_block(Some("25.2.9519653"));
        assert!(pinned.contains("ndkVersion = \"25.2.9519653\""));
        assert!(pinned.contains("path = file(\"src/main/cpp/CMakeLists.txt\")"));
        assert!(pinned.contains("version = \"3.22.1\""));

        let unpinned = gradle_block(None);
        assert!(!unpinned.contains("ndkVersion"));
        assert!(unpinned.contains("version = \"3.22.1\""));
    }

    #[test]
    fn summary_lists_every_choice() {
        assert_eq!(
            summary(&project()),
            "myapp (cpp), CMake 3.22.1, NDK 25.2.9519653, 4 file(s)"
        );
        let without_ndk = generate("myapp", "com.example.myapp", None).expect("valid template");
        assert_eq!(
            summary(&without_ndk),
            "myapp (cpp), CMake 3.22.1, NDK none, 4 file(s)"
        );
    }

    #[test]
    fn package_becomes_a_directory_path() {
        assert_eq!(package_path("com.example.myapp"), "com/example/myapp");
    }
}
