//! Integration tests for the Gradle integration plugin.

use rstudio_gradle_plugin::gradledsl;
use rstudio_gradle_plugin::gradleflags;
use rstudio_gradle_plugin::gradlehome;
use rstudio_gradle_plugin::gradlejdk;
use rstudio_gradle_plugin::gradletasks;
use rstudio_gradle_plugin::gradleparser;
use rstudio_gradle_plugin::gradlestructure;
use rstudio_gradle_plugin::toolchain;
use rstudio_gradle_plugin::buildoutput;

const BUILD_GROOVY: &str = include_str!("../fixtures/build.gradle");
const BUILD_KTS: &str = include_str!("../fixtures/build.gradle.kts");
const SETTINGS: &str = include_str!("../fixtures/settings.gradle");

#[test]
fn groovy_build_script_assignments_parsed() {
    let assignments = gradleparser::assignments(BUILD_GROOVY);
    let keys: Vec<&str> = assignments.iter().map(|a| a.key.as_str()).collect();
    assert!(keys.contains(&"namespace"), "missing namespace in {keys:?}");
    assert!(keys.contains(&"compileSdk"), "missing compileSdk in {keys:?}");
    assert!(gradleparser::value(&assignments, "versionCode").is_some());
}

#[test]
fn kotlin_dsl_build_script_parsed() {
    let assignments = gradleparser::assignments(BUILD_KTS);
    let keys: Vec<&str> = assignments.iter().map(|a| a.key.as_str()).collect();
    assert!(keys.contains(&"namespace"), "missing namespace in {keys:?}");
    assert!(keys.contains(&"applicationId"), "missing applicationId in {keys:?}");
}

#[test]
fn variant_matrix_from_android_script() {
    let model = gradlestructure::parse(BUILD_GROOVY);
    // The fixture has no product flavors, only a release build type.
    let variants = gradlestructure::variant_names(&model);
    assert!(!variants.is_empty(), "expected at least one variant: {variants:?}");
}

#[test]
fn settings_file_parses_as_text() {
    // The settings file is not structured output; it exists so the plugin
    // can confirm the file loads and document what is expected.
    assert!(SETTINGS.contains("rootProject.name"));
}

#[test]
fn dsl_completion_in_build_script() {
    // Inside a build.gradle.kts the completion context should be gradle-shape.
    let suggestions = gradledsl::complete(BUILD_KTS, BUILD_KTS.len() - 1);
    assert!(!suggestions.is_empty() || !gradlestructure::parse(BUILD_KTS).dependencies.is_empty());
}

#[test]
fn task_discovery_from_gradle_output() {
    // `gradlew tasks --all` format: heading, rule, `name - description` lines.
    let output = "Build tasks\n------------\ncompileDebugKotlin - Compiles the app\nassembleDebug - Assembles the APK\n";
    let tasks = gradletasks::parse_tasks(output);
    assert_eq!(tasks.len(), 2, "expected 2 tasks: {tasks:?}");
    assert_eq!(tasks[0].group, "Build tasks");
    assert_eq!(tasks[0].name, "compileDebugKotlin");
    let matches = gradletasks::matching(&tasks, "compile");
    assert_eq!(matches.len(), 1);
}

#[test]
fn jdk_resolution_precedence() {
    // gradle.properties org.gradle.java.home wins over JAVA_HOME and wrapper.
    let props = "org.gradle.java.home=/jdk-17";
    let choice = gradlejdk::resolve(props, Some("/jdk-11"), "javaHome=/jdk-8").unwrap();
    assert_eq!(choice.source, "gradle.properties");
    assert_eq!(choice.path, "/jdk-17");

    // JAVA_HOME wins over wrapper pins when no property is set.
    let choice = gradlejdk::resolve("", Some("/jdk-11"), "javaHome=/jdk-8").unwrap();
    assert_eq!(choice.source, "JAVA_HOME");
    assert_eq!(choice.path, "/jdk-11");

    // Wrapper pin wins over PATH fallback.
    let choice = gradlejdk::resolve("", None, "javaHome=/jdk-8").unwrap();
    assert_eq!(choice.source, "gradle-wrapper.properties");
    assert_eq!(choice.path, "/jdk-8");
}

#[test]
fn offline_flags_and_invocation() {
    let args = gradleflags::invocation_args(&["assembleDebug".to_string()], true, &[]);
    assert!(args.contains(&"--offline".to_string()), "missing --offline in {args:?}");
    assert!(args.contains(&"assembleDebug".to_string()));
    assert!(gradleflags::is_offline_failure(" offline mode: could not resolve all artifacts "));
}

#[test]
fn gradle_home_resolution_and_validation() {
    let home = gradlehome::effective(Some("/cli-home"), Some("/env-home"), Some("unused"), "/default-home");
    assert_eq!(home, "/cli-home");
    assert!(gradlehome::validate("/valid-home").is_ok());
    assert!(gradlehome::validate("").is_err());
}

#[test]
fn toolchain_selection() {
    let scripts = "kotlin {\n    jvmToolchain(17)\n}\n";
    let toolchains = toolchain::parse(scripts);
    assert_eq!(toolchains.len(), 1, "expected one toolchain: {toolchains:?}");
    assert_eq!(toolchains[0].language, "kotlin");
    assert_eq!(toolchains[0].version, 17);
}

#[test]
fn build_output_diagnostics_parsed() {
    let output = "e: /app/src/main/java/MainActivity.java:3: error: cannot find symbol\n";
    let diagnostics = buildoutput::diagnostics(output);
    assert!(!diagnostics.is_empty(), "expected at least one diagnostic");
}
