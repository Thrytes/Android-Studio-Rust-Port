//! Repeatable Android-like project fixtures for large-project benchmarks.
//!
//! The fixtures live under an ignored directory (default `target/bench-fixtures`)
//! and are never part of tracked source. Generation is deterministic for a
//! given file count. Each fixture mixes Kotlin, Java, XML, Gradle, C++, Dart,
//! nested modules, resources and generated (`build/`, `.gradle/`) files so the
//! measured project looks like a real multi-module Android tree.

use std::io;
use std::path::{Path, PathBuf};

/// Directory names that behave like generated/build output and are skipped by
/// the indexer and search.
pub const GENERATED_DIRS: &[&str] = &[
    "build",
    ".gradle",
    ".idea",
    ".git",
    ".cxx",
    "node_modules",
    "target",
];

const MODULES: &[&str] = &[
    "app",
    "core",
    "feature-home",
    "feature-detail",
    "data",
    "domain",
];

fn marker(root: &Path, files: usize) -> PathBuf {
    root.join(format!(".fixture-ok-{files}"))
}

/// One generated file description: relative path and text content.
fn describe_file(index: usize, total: usize) -> (String, String) {
    let generated_count = (total / 20).max(if total >= 40 { 4 } else { 0 }).min(total);
    if index < generated_count {
        // Generated output: half under build/, half under .gradle/.cxx caches.
        let (dir, ext, body) = match index % 4 {
            0 => (
                "build/generated/source/kapt/debug/com/example/generated",
                "kt",
                format!(
                    "package com.example.generated\n\nclass GeneratedBinding{index} {{\n    fun bind(value: Int): Int = value + {index}\n}}\n"
                ),
            ),
            1 => (
                "build/generated/ap_generated_sources/debug/out/com/example/generated",
                "java",
                format!(
                    "package com.example.generated;\n\npublic final class GeneratedFactory{index} {{\n    public static int id() {{ return {index}; }}\n}}\n"
                ),
            ),
            2 => (
                "build/intermediates/merged_res/debug",
                "xml",
                format!("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<resources><string name=\"generated_{index}\">Generated {index}</string></resources>\n"),
            ),
            _ => (
                ".gradle/caches/transforms/generated",
                "kt",
                format!("internal object GradleCacheEntry{index} {{ const val KEY = \"cache-{index}\" }}\n"),
            ),
        };
        return (format!("{dir}/Generated{index}.{ext}"), body);
    }

    let source_index = index - generated_count;
    let module = MODULES[source_index % MODULES.len()];
    let nested = source_index % 37;
    let base = format!("{module}/src/main");
    match source_index % 20 {
        0..=7 => {
            // Kotlin feature files with a class, methods and constants.
            let name = format!("Feature{source_index}ViewModel");
            let repo_index = source_index % 97;
            let body = format!(
                "package com.example.{module}.feature{nested}\n\nimport kotlinx.coroutines.flow.Flow\n\nclass {name}(private val repository: Repository{repo_index}) {{\n    val state: Flow<UiState> = repository.state\n\n    fun load{source_index}(query: String): Int {{\n        val label = \"Feature {source_index} query: $query\"\n        return label.length\n    }}\n\n    fun clear{source_index}() = repository.clear()\n}}\n\nsealed interface UiState {{\n    data object Loading : UiState\n    data class Ready(val items: List<String>) : UiState\n}}\n",
            );
            (
                format!("{base}/kotlin/com/example/{module}/feature{nested}/{name}.kt"),
                body,
            )
        }
        8..=12 => {
            // Java activity/adapter files.
            let name = format!("Screen{source_index}Activity");
            let body = format!(
                "package com.example.{module}.feature{nested};\n\nimport android.os.Bundle;\n\npublic class {name} extends BaseActivity {{\n    private static final String TAG = \"{name}\";\n    private int count = {source_index};\n\n    @Override\n    protected void onCreate(Bundle savedInstanceState) {{\n        super.onCreate(savedInstanceState);\n        setContentView(R.layout.screen_{source_index});\n    }}\n\n    public int increment(int delta) {{\n        count += delta;\n        return count;\n    }}\n}}\n",
            );
            (
                format!("{base}/java/com/example/{module}/feature{nested}/{name}.java"),
                body,
            )
        }
        13..=15 => {
            // XML resources (layouts and values).
            if source_index % 2 == 0 {
                let body = format!(
                    "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<LinearLayout xmlns:android=\"http://schemas.android.com/apk/res/android\"\n    android:layout_width=\"match_parent\"\n    android:layout_height=\"match_parent\"\n    android:orientation=\"vertical\">\n    <TextView android:id=\"@+id/title_{source_index}\" android:layout_width=\"wrap_content\" android:layout_height=\"wrap_content\" android:text=\"@string/screen_{source_index}\" />\n    <Button android:id=\"@+id/action_{source_index}\" android:layout_width=\"wrap_content\" android:layout_height=\"wrap_content\" android:text=\"Action {source_index}\" />\n</LinearLayout>\n",
                );
                (format!("{base}/res/layout/screen_{source_index}.xml"), body)
            } else {
                let body = format!(
                    "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<resources>\n    <string name=\"screen_{source_index}\">Screen {source_index}</string>\n    <color name=\"color_{source_index}\">#FF{source_index:06X}</color>\n</resources>\n",
                );
                (
                    format!("{base}/res/values/strings_{source_index}.xml"),
                    body,
                )
            }
        }
        16 => {
            // Gradle build script for a module.
            let body = format!(
                "plugins {{\n    id(\"com.android.library\") version \"9.3.1\"\n}}\n\nandroid {{\n    namespace = \"com.example.{module}\"\n    compileSdk = 36\n\n    defaultConfig {{\n        minSdk = 24\n    }}\n}}\n\ndependencies {{\n    implementation(project(\":core\"))\n}}\n",
            );
            (
                if source_index % 3 == 0 {
                    format!("{module}/build.gradle.kts")
                } else {
                    format!("{base}/gradle/feature_{source_index}.gradle.kts")
                },
                body,
            )
        }
        17..=18 => {
            // C++ / JNI native sources.
            let body = format!(
                "#include <jni.h>\n#include <string>\n\nnamespace feature_{source_index} {{\n\nstatic const int kFactor = {source_index};\n\nint compute(int value) {{\n    return value * kFactor + {source_index};\n}}\n\nextern \"C\" JNIEXPORT jint JNICALL Java_com_example_Native_nativeCompute(JNIEnv*, jobject, jint value) {{\n    return compute(value);\n}}\n\n}}  // namespace feature_{source_index}\n",
            );
            if source_index % 2 == 0 {
                (
                    format!("{module}/src/main/cpp/native_{source_index}.cpp"),
                    body,
                )
            } else {
                (
                    format!("{module}/src/main/cpp/include/native_{source_index}.h"),
                    format!("#pragma once\nnamespace feature_{source_index} {{\nint compute(int value);\n}}\n"),
                )
            }
        }
        _ => {
            // Dart / Flutter feature files.
            let name = format!("feature_{source_index}");
            let body = format!(
                "import 'package:flutter/material.dart';\n\nclass {name} extends StatefulWidget {{\n  const {name}({{super.key}});\n\n  @override\n  State<{name}> createState() => _FeatureState();\n}}\n\nclass _FeatureState extends State<{name}> {{\n  int counter = {source_index};\n\n  void increment() => setState(() {{ counter += 1; }});\n\n  @override\n  Widget build(BuildContext context) {{\n    return Scaffold(appBar: AppBar(title: const Text('Feature {source_index}')), body: Center(child: Text('$counter')));\n  }}\n}}\n",
            );
            (format!("{module}/lib/src/features/{name}.dart"), body)
        }
    }
}

fn write_if_missing(path: &Path, text: &str) -> io::Result<()> {
    if path.is_file() {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, text)
}

fn write_chunk(root: &Path, range: std::ops::Range<usize>, total: usize) -> io::Result<()> {
    for index in range {
        let (relative, text) = describe_file(index, total);
        write_if_missing(&root.join(relative), &text)?;
    }
    Ok(())
}

/// Ensure a deterministic fixture with exactly `files` files exists at `root`.
///
/// Generation uses a small bounded worker pool (never more than 8 threads).
/// An existing complete fixture is reused without rewriting files.
pub fn ensure_fixture(root: &Path, files: usize) -> io::Result<PathBuf> {
    let root = std::path::absolute(root)?;
    let done = marker(&root, files);
    if done.is_file() {
        return Ok(root);
    }
    std::fs::create_dir_all(&root)?;
    // Root Gradle files.
    write_if_missing(
        &root.join("settings.gradle.kts"),
        &format!(
            "pluginManagement {{ repositories {{ google(); mavenCentral(); gradlePluginPortal() }} }}\nrootProject.name = \"benchmark-android\"\ninclude({})\n",
            MODULES
                .iter()
                .map(|m| format!("\":{m}\""))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    )?;
    write_if_missing(
        &root.join("build.gradle.kts"),
        "plugins {\n    id(\"com.android.application\") version \"9.3.1\" apply false\n}\n",
    )?;
    write_if_missing(
        &root.join("gradle.properties"),
        "org.gradle.jvmargs=-Xmx4g\nandroid.useAndroidX=true\n",
    )?;
    for module in MODULES {
        write_if_missing(
            &root.join(module).join("build.gradle.kts"),
            &format!("plugins {{ id(\"com.android.application\") }}\n\nandroid {{ namespace = \"com.example.{module}\" }}\n"),
        )?;
        write_if_missing(
            &root.join(module).join("src/main/AndroidManifest.xml"),
            &format!("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<manifest xmlns:android=\"http://schemas.android.com/apk/res/android\"><application android:label=\"{module}\" /></manifest>\n"),
        )?;
    }

    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .clamp(1, 8);
    let chunk = (files + workers - 1) / workers;
    let mut error: Option<io::Error> = None;
    std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for worker in 0..workers {
            let start = worker * chunk;
            if start >= files {
                break;
            }
            let end = (start + chunk).min(files);
            let root = root.clone();
            handles.push(scope.spawn(move || write_chunk(&root, start..end, files)));
        }
        for handle in handles {
            match handle.join() {
                Ok(Ok(())) => {}
                Ok(Err(err)) => {
                    if error.is_none() {
                        error = Some(err);
                    }
                }
                Err(_) => {
                    if error.is_none() {
                        error = Some(io::Error::new(
                            io::ErrorKind::Other,
                            "fixture worker panicked",
                        ));
                    }
                }
            }
        }
    });
    if let Some(err) = error {
        return Err(err);
    }
    std::fs::write(&done, format!("files={files}\n"))?;
    Ok(root)
}

/// Read every non-generated text file of the fixture into memory as
/// `(path, text)`, sorted by path.
pub fn read_source_files(root: &Path) -> Vec<(String, String)> {
    fn walk(dir: &Path, out: &mut Vec<(String, String)>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
        paths.sort();
        for path in paths {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            if path.is_dir() {
                if GENERATED_DIRS.contains(&name.as_str()) {
                    continue;
                }
                walk(&path, out);
            } else if path.is_file() {
                if let Ok(text) = std::fs::read_to_string(&path) {
                    out.push((path.to_string_lossy().into_owned(), text));
                }
            }
        }
    }
    let mut files = Vec::new();
    walk(root, &mut files);
    files
}
