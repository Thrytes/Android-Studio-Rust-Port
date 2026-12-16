//! Project discovery through the project's own Gradle wrapper.
//!
//! Opening a project stays instant: this module is only called from an explicit
//! Sync (on a worker thread), never from `load_project`. Discovery asks Gradle
//! for the configured Android modules and their variants using the Android
//! Components API, so it works on a clean checkout with no APKs, and it does not
//! assume a module called `app` or a folder matching the module name.
//!
//! The Gradle side is a small init script written to the temp directory (nothing
//! is added to the project). It prints a versioned JSON document between markers;
//! Rust owns the project model, the process and the error reporting.

use std::collections::{BTreeSet, HashSet};
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Bump when the JSON shape changes; Rust rejects anything else.
pub const SCHEMA: u64 = 1;

const BEGIN: &str = "RUST_STUDIO_SYNC_BEGIN";
const END: &str = "RUST_STUDIO_SYNC_END";
const TIMEOUT: Duration = Duration::from_secs(240);

/// One runnable application variant, as Gradle reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Variant {
    pub module_path: String,
    pub module_name: String,
    pub module_dir: PathBuf,
    pub name: String,
    pub build_type: String,
    pub flavors: Vec<String>,
    pub application_id: String,
    /// Resource roots in AGP overlay order (highest priority first).
    pub resource_dirs: Vec<PathBuf>,
    /// Java/Kotlin source roots in the same order.
    pub java_dirs: Vec<PathBuf>,
    /// Manifests contributed by the variant's source sets, highest first.
    pub manifests: Vec<PathBuf>,
}

impl Variant {
    /// The exact assemble task for this variant, module-qualified.
    pub fn task(&self) -> String {
        format!(
            "{}:assemble{}",
            self.module_path,
            capitalize_first(&self.name)
        )
    }

    /// What a developer recognises, e.g. `mobile · demoDebug`.
    pub fn label(&self) -> String {
        format!("{} · {}", self.module_name, self.name)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectModel {
    pub gradle: String,
    pub agp: Option<String>,
    pub variants: Vec<Variant>,
    pub library_modules: Vec<String>,
}

impl ProjectModel {
    /// Files that invalidate a sync when they change after it ran.
    pub fn watch_files(&self, project: &Path) -> Vec<PathBuf> {
        let mut files = Vec::new();
        for name in [
            "settings.gradle",
            "settings.gradle.kts",
            "build.gradle",
            "build.gradle.kts",
            "gradle/libs.versions.toml",
        ] {
            files.push(project.join(name));
        }
        for variant in &self.variants {
            for name in ["build.gradle", "build.gradle.kts"] {
                files.push(variant.module_dir.join(name));
            }
        }
        files.sort();
        files.dedup();
        files
    }
}

/// One declared dependency of a synced module.
///
/// Project dependencies point at another module of the same build
/// (`:shared`); external ones are Maven coordinates
/// (`group:artifact:version`, version omitted when a platform manages it).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Dependency {
    /// Module path that declares it, e.g. `:mobile`.
    pub owner: String,
    /// Project path (`:shared`) or Maven coordinate.
    pub target: String,
    /// `true` when `target` is a module of this build.
    pub project: bool,
}

impl Dependency {
    /// What a developer recognises, e.g. `:mobile -> :shared`.
    pub fn label(&self) -> String {
        format!("{} -> {}", self.owner, self.target)
    }
}

/// One sync: the runnable project model plus the declared dependency graph.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncReport {
    pub model: ProjectModel,
    pub dependencies: Vec<Dependency>,
}

fn capitalize_first(name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// Simple module name from a Gradle project path (`:a:b` -> `b`).
fn module_name_of(path: &str) -> Option<&str> {
    let name = path.rsplit(':').next().unwrap_or(path);
    if name.is_empty() {
        None
    } else {
        Some(name)
    }
}

/// The init script. Kept intentionally small; it only collects identifiers that
/// Gradle/AGP already computed and prints them as JSON.
const INIT_SCRIPT: &str = r#"
import groovy.json.JsonOutput

gradle.beforeProject { project ->
    project.plugins.withId('com.android.application') {
        project.extensions.extraProperties.set('rustStudioKind', 'application')
        def components = project.extensions.findByName('androidComponents')
        if (components == null) {
            project.extensions.extraProperties.set('rustStudioError',
                'This Android Gradle Plugin does not expose the Android Components API')
            return
        }
        def variants = []
        project.extensions.extraProperties.set('rustStudioVariants', variants)
        components.onVariants(components.selector().all()) { variant ->
            def appId = null
            try { appId = variant.applicationId.orNull } catch (ignored) { }
            def buildType = ''
            try { buildType = variant.buildType ?: '' } catch (ignored) { }
            def flavors = []
            try {
                variant.productFlavors.each { pair -> flavors.add(pair.second) }
            } catch (ignored) { }
            variants.add([
                name: variant.name,
                applicationId: appId,
                buildType: buildType,
                flavors: flavors
            ])
        }
    }
    project.plugins.withId('com.android.library') {
        project.extensions.extraProperties.set('rustStudioKind', 'library')
    }
}

gradle.projectsEvaluated {
    def modules = []
    def errors = []
    def agp = null
    gradle.rootProject.allprojects { p ->
        def props = p.extensions.extraProperties
        def kind = props.has('rustStudioKind') ? props.get('rustStudioKind') : null
        if (kind == null) {
            return
        }
        if (agp == null && kind == 'application') {
            // The init script classloader does not see AGP classes; the plugin's
            // own classloader does.
            try {
                def android = p.extensions.findByName('android')
                if (android != null) {
                    agp = android.class.classLoader
                        .loadClass('com.android.Version')
                        .getField('ANDROID_GRADLE_PLUGIN_VERSION')
                        .get(null)
                }
            } catch (ignored) { }
        }
        if (props.has('rustStudioError')) {
            errors.add(p.path + ': ' + props.get('rustStudioError'))
        }
        def variants = props.has('rustStudioVariants') ? props.get('rustStudioVariants') : []
        def projectDeps = []
        def externalDeps = []
        try {
            p.configurations.each { config ->
                try {
                    config.dependencies.each { dep ->
                        if (dep instanceof org.gradle.api.artifacts.ProjectDependency) {
                            projectDeps.add(dep.dependencyProject.path)
                        } else if (dep instanceof org.gradle.api.artifacts.ExternalModuleDependency) {
                            def parts = []
                            if (dep.group != null) { parts.add(dep.group) }
                            parts.add(dep.name)
                            if (dep.version != null) { parts.add(dep.version) }
                            externalDeps.add(parts.join(':'))
                        }
                    }
                } catch (ignored) { }
            }
        } catch (ignored) { }
        def android = p.extensions.findByName('android')
        def sourceSets = null
        try { sourceSets = android?.sourceSets } catch (ignored) { }
        def withSources = []
        variants.each { v ->
            def order = []
            if (v.name) { order.add(v.name) }
            if (v.buildType) { order.add(v.buildType) }
            v.flavors.each { order.add(it) }
            order.add('main')
            def resDirs = []
            def javaDirs = []
            def manifests = []
            order.each { setName ->
                def ss = null
                try { ss = sourceSets?.findByName(setName) } catch (ignored) { }
                if (ss != null) {
                    try { ss.res.srcDirs.each { f -> if (f != null) resDirs.add(f.absolutePath) } } catch (ignored) { }
                    try { ss.java.srcDirs.each { f -> if (f != null) javaDirs.add(f.absolutePath) } } catch (ignored) { }
                    try { ss.kotlin.srcDirs.each { f -> if (f != null) javaDirs.add(f.absolutePath) } } catch (ignored) { }
                    try {
                        def m = ss.manifest.srcFile
                        if (m != null) { manifests.add(m.absolutePath) }
                    } catch (ignored) { }
                }
            }
            def copy = new LinkedHashMap(v)
            copy.resDirs = resDirs.unique()
            copy.javaDirs = javaDirs.unique()
            copy.manifests = manifests.unique()
            withSources.add(copy)
        }
        modules.add([
            path: p.path,
            name: p.name,
            dir: p.projectDir.absolutePath,
            kind: kind,
            dependencies: projectDeps.unique(),
            externalDependencies: externalDeps.unique(),
            variants: withSources
        ])
    }
    println 'RUST_STUDIO_SYNC_BEGIN'
    println JsonOutput.toJson([
        schema: 1,
        gradle: gradle.gradleVersion,
        agp: agp,
        modules: modules,
        errors: errors
    ])
    println 'RUST_STUDIO_SYNC_END'
}
"#;

/// Run discovery synchronously. Call this from a worker thread; it can take as
/// long as a Gradle configuration pass.
pub fn sync_project(project: &Path) -> Result<ProjectModel, String> {
    parse_model(&sync_json(project)?)
}

/// Like [`sync_project`], keeping the declared dependency graph as well.
pub fn sync_project_report(project: &Path) -> Result<SyncReport, String> {
    parse_report(&sync_json(project)?)
}

fn sync_json(project: &Path) -> Result<String, String> {
    if !project.is_dir() {
        return Err(format!("Not a directory: {}", project.display()));
    }
    let gradlew = project.join("gradlew.bat");
    #[cfg(not(windows))]
    let gradlew = project.join("gradlew");
    if !gradlew.is_file() {
        return Err(format!(
            "No Gradle wrapper at {} — a project needs gradlew to sync.",
            gradlew.display()
        ));
    }

    let script = temp_script_path(project);
    std::fs::write(&script, INIT_SCRIPT)
        .map_err(|e| format!("Could not write the Gradle helper: {e}"))?;

    let output = run_gradle(project, &gradlew, &script);
    let _ = std::fs::remove_file(&script);
    let lines = output?;

    extract_json(&lines).ok_or_else(|| {
        let tail = lines
            .iter()
            .rev()
            .take(25)
            .cloned()
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join("\n");
        format!("Gradle did not return a project model.\n{tail}")
    })
}

fn temp_script_path(project: &Path) -> PathBuf {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    project.hash(&mut hasher);
    std::process::id().hash(&mut hasher);
    std::env::temp_dir().join(format!(
        "rust-studio-sync-{:x}.gradle",
        hasher.finish()
    ))
}

fn run_gradle(project: &Path, gradlew: &Path, script: &Path) -> Result<Vec<String>, String> {
    let mut command = wrapper_command(gradlew, script);
    let mut child = command
        .current_dir(project)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Could not start the Gradle wrapper: {e}"))?;

    let (tx, rx) = mpsc::channel::<String>();
    let mut readers = Vec::new();
    if let Some(stdout) = child.stdout.take() {
        let tx = tx.clone();
        readers.push(std::thread::spawn(move || {
            for line in crate::lines::lossy_lines(BufReader::new(stdout)) {
                match line {
                    Ok(line) => {
                        if tx.send(line).is_err() {
                            break;
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(format!("[rstudio] {}", crate::lines::stream_error(&e)));
                        break;
                    }
                }
            }
        }));
    }
    if let Some(stderr) = child.stderr.take() {
        let tx = tx.clone();
        readers.push(std::thread::spawn(move || {
            for line in crate::lines::lossy_lines(BufReader::new(stderr)) {
                match line {
                    Ok(line) => {
                        if tx.send(line).is_err() {
                            break;
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(format!("[rstudio] {}", crate::lines::stream_error(&e)));
                        break;
                    }
                }
            }
        }));
    }
    drop(tx);

    let started = Instant::now();
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if started.elapsed() > TIMEOUT {
                    let _ = child.kill();
                    timed_out = true;
                    break child.wait().ok();
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(_) => break None,
        }
    };
    for reader in readers {
        let _ = reader.join();
    }
    let mut lines = Vec::new();
    while let Ok(line) = rx.try_recv() {
        lines.push(line);
    }

    if timed_out {
        return Err(format!(
            "Gradle sync timed out after {} seconds.",
            TIMEOUT.as_secs()
        ));
    }
    match status {
        Some(status) if status.success() => Ok(lines),
        Some(status) => {
            let tail = lines
                .iter()
                .rev()
                .take(25)
                .cloned()
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<Vec<_>>()
                .join("\n");
            Err(format!(
                "Gradle sync failed ({}).\n{tail}",
                match status.code() {
                    Some(code) => format!("exit code {code}"),
                    None => "terminated".to_string(),
                }
            ))
        }
        None => Err("Could not read the Gradle process status.".to_string()),
    }
}

#[cfg(windows)]
fn wrapper_command(_gradlew: &Path, script: &Path) -> Command {
    // Run the wrapper by its relative name from the project directory. Passing
    // the absolute path through `cmd /C` breaks on `&` in a folder name (cmd
    // treats it as a command separator even inside the quoting trick), and a
    // relative name also avoids the quoting dance entirely.
    let mut command = Command::new("cmd.exe");
    command
        .arg("/C")
        .arg(".\\gradlew.bat")
        .arg("--console=plain")
        .arg("-q")
        .arg("--init-script")
        .arg(script)
        .arg("help");
    crate::processext::hide_window(&mut command);
    command
}

#[cfg(not(windows))]
fn wrapper_command(gradlew: &Path, script: &Path) -> Command {
    let mut command = Command::new(gradlew);
    command
        .arg("--console=plain")
        .arg("-q")
        .arg("--init-script")
        .arg(script)
        .arg("help");
    crate::processext::hide_window(&mut command);
    command
}

fn extract_json(lines: &[String]) -> Option<String> {
    let start = lines.iter().position(|line| line.trim() == BEGIN)?;
    let end = lines
        .iter()
        .position(|line| line.trim() == END)
        .filter(|end| *end > start)?;
    Some(lines[start + 1..end].join("\n"))
}

fn parse_model(json: &str) -> Result<ProjectModel, String> {
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|e| format!("Invalid sync JSON: {e}"))?;
    let schema = value.get("schema").and_then(|v| v.as_u64()).unwrap_or(0);
    if schema != SCHEMA {
        return Err(format!(
            "Unsupported sync schema {schema} (this build expects {SCHEMA})."
        ));
    }
    if let Some(errors) = value.get("errors").and_then(|v| v.as_array()) {
        if !errors.is_empty() {
            let list = errors
                .iter()
                .filter_map(|v| v.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            return Err(format!("Gradle reported a project problem:\n{list}"));
        }
    }

    let gradle = value
        .get("gradle")
        .and_then(|v| v.as_str())
        .unwrap_or("unknown")
        .to_string();
    let agp = value
        .get("agp")
        .and_then(|v| v.as_str())
        .map(str::to_string);

    let mut variants = Vec::new();
    let mut library_modules = Vec::new();
    let mut known_modules = HashSet::new();
    let mut project_dependencies = Vec::new();
    let modules = value
        .get("modules")
        .and_then(|v| v.as_array())
        .ok_or("Sync JSON has no modules array")?;
    for module in modules {
        let path = module
            .get("path")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let name = module
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let dir = PathBuf::from(
            module
                .get("dir")
                .and_then(|v| v.as_str())
                .unwrap_or_default(),
        );
        let kind = module
            .get("kind")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        known_modules.insert(name.clone());
        for dependency in module
            .get("dependencies")
            .and_then(|v| v.as_array())
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            if let Some(target) = dependency.as_str().and_then(module_name_of) {
                project_dependencies.push(target.to_string());
            }
        }
        if kind == "library" {
            library_modules.push(name);
            continue;
        }
        if kind != "application" {
            continue;
        }
        for variant in module
            .get("variants")
            .and_then(|v| v.as_array())
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            let variant_name = variant
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let application_id = variant
                .get("applicationId")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            if variant_name.is_empty() || application_id.is_empty() {
                // Not installable: nothing to run.
                continue;
            }
            let build_type = variant
                .get("buildType")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let flavors = variant
                .get("flavors")
                .and_then(|v| v.as_array())
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let paths = |key: &str| -> Vec<PathBuf> {
                variant
                    .get(key)
                    .and_then(|v| v.as_array())
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|v| v.as_str())
                            .filter(|s| !s.is_empty())
                            .map(PathBuf::from)
                            .collect()
                    })
                    .unwrap_or_default()
            };
            variants.push(Variant {
                module_path: path.clone(),
                module_name: name.clone(),
                module_dir: dir.clone(),
                name: variant_name,
                build_type,
                flavors,
                application_id,
                resource_dirs: paths("resDirs"),
                java_dirs: paths("javaDirs"),
                manifests: paths("manifests"),
            });
        }
    }

    // Modules the Android modules depend on but that do not apply an Android
    // plugin (pure Kotlin/Java libraries) still belong to the project model.
    for module_name in project_dependencies {
        if !known_modules.contains(&module_name) && !library_modules.contains(&module_name) {
            library_modules.push(module_name);
        }
    }

    if variants.is_empty() {
        return Err(
            "No runnable Android application variants were found in this project.".to_string(),
        );
    }
    variants.sort_by(|a, b| {
        (&a.module_path, &a.name).cmp(&(&b.module_path, &b.name))
    });
    Ok(ProjectModel {
        gradle,
        agp,
        variants,
        library_modules,
    })
}

fn parse_report(json: &str) -> Result<SyncReport, String> {
    let model = parse_model(json)?;
    let dependencies = parse_dependencies(json)?;
    Ok(SyncReport { model, dependencies })
}

/// Declared project and external dependencies, deduped and sorted.
fn parse_dependencies(json: &str) -> Result<Vec<Dependency>, String> {
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|e| format!("Invalid sync JSON: {e}"))?;
    let mut out = BTreeSet::new();
    for module in value
        .get("modules")
        .and_then(|v| v.as_array())
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        let owner = module
            .get("path")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        for (key, project) in [("dependencies", true), ("externalDependencies", false)] {
            for target in module
                .get(key)
                .and_then(|v| v.as_array())
                .map(Vec::as_slice)
                .unwrap_or_default()
                .iter()
                .filter_map(|v| v.as_str())
                .filter(|target| !target.is_empty())
            {
                out.insert(Dependency {
                    owner: owner.clone(),
                    target: target.to_string(),
                    project,
                });
            }
        }
    }
    Ok(out.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_json() -> String {
        r#"{
            "schema": 1,
            "gradle": "9.5.0",
            "agp": "9.3.1",
            "errors": [],
            "modules": [
                {
                    "path": ":mobile",
                    "name": "mobile",
                    "dir": "C:/fixture/products/android-client",
                    "kind": "application",
                    "variants": [
                        {"name": "demoDebug", "applicationId": "com.example.demo", "buildType": "debug", "flavors": ["demo"]},
                        {"name": "fullDebug", "applicationId": "com.example.full", "buildType": "debug", "flavors": ["full"]}
                    ]
                },
                {
                    "path": ":shared",
                    "name": "shared",
                    "dir": "C:/fixture/shared",
                    "kind": "library",
                    "variants": []
                }
            ]
        }"#
        .to_string()
    }

    #[test]
    fn parses_application_variants_and_excludes_libraries() {
        let model = parse_model(&sample_json()).unwrap();
        assert_eq!(model.gradle, "9.5.0");
        assert_eq!(model.agp.as_deref(), Some("9.3.1"));
        assert_eq!(model.library_modules, vec!["shared"]);
        assert_eq!(model.variants.len(), 2);

        let demo = &model.variants[0];
        assert_eq!(demo.module_name, "mobile");
        assert_eq!(demo.module_path, ":mobile");
        assert_eq!(demo.application_id, "com.example.demo");
        assert_eq!(demo.task(), ":mobile:assembleDemoDebug");
        assert_eq!(demo.label(), "mobile · demoDebug");
        assert_eq!(
            demo.module_dir,
            PathBuf::from("C:/fixture/products/android-client")
        );
    }

    #[test]
    fn a_library_only_project_is_an_error_not_a_fake_run_option() {
        let json = r#"{"schema":1,"gradle":"9.5","modules":[
            {"path":":shared","name":"shared","dir":"/tmp/shared","kind":"library","variants":[]}]}"#;
        assert!(parse_model(json).unwrap_err().contains("No runnable"));
    }

    #[test]
    fn rejects_a_future_schema() {
        let json = r#"{"schema":99,"modules":[]}"#;
        assert!(parse_model(json).unwrap_err().contains("schema 99"));
    }

    #[test]
    fn gradle_errors_are_surfaced() {
        let json = r#"{"schema":1,"gradle":"9.5","errors":[":mobile: broken build file"],"modules":[]}"#;
        let error = parse_model(json).unwrap_err();
        assert!(error.contains(":mobile: broken build file"), "{error}");
    }

    #[test]
    fn finds_json_between_markers_only() {
        let lines = vec![
            "noise".to_string(),
            BEGIN.to_string(),
            "{\"schema\":1}".to_string(),
            END.to_string(),
            "more noise".to_string(),
        ];
        assert_eq!(
            extract_json(&lines).as_deref(),
            Some("{\"schema\":1}")
        );
        assert!(extract_json(&["nothing".to_string()]).is_none());
    }

    fn multi_module_json() -> String {
        r#"{
            "schema": 1,
            "gradle": "9.5.0",
            "agp": "9.3.1",
            "errors": [],
            "modules": [
                {
                    "path": ":mobile",
                    "name": "mobile",
                    "dir": "C:/fixture/products/android-client",
                    "kind": "application",
                    "dependencies": [":shared", ":core"],
                    "externalDependencies": ["androidx.core:core:1.13.1", "com.example:no-version"],
                    "variants": [
                        {
                            "name": "demoDebug",
                            "applicationId": "com.example.demo",
                            "buildType": "debug",
                            "flavors": ["demo"],
                            "resDirs": [
                                "C:/fixture/mobile/src/demoDebug/res",
                                "C:/fixture/mobile/src/main/res"
                            ],
                            "javaDirs": [
                                "C:/fixture/mobile/src/main/java",
                                "C:/fixture/mobile/src/main/kotlin"
                            ],
                            "manifests": [
                                "C:/fixture/mobile/src/demoDebug/AndroidManifest.xml",
                                "C:/fixture/mobile/src/main/AndroidManifest.xml"
                            ]
                        }
                    ]
                },
                {
                    "path": ":shared",
                    "name": "shared",
                    "dir": "C:/fixture/shared",
                    "kind": "library",
                    "dependencies": [":core"],
                    "externalDependencies": [],
                    "variants": []
                }
            ]
        }"#
        .to_string()
    }

    #[test]
    fn imports_module_locations_source_sets_variants_and_dependencies() {
        let report = parse_report(&multi_module_json()).unwrap();
        let mobile = &report.model.variants[0];
        assert_eq!(mobile.module_path, ":mobile");
        assert_eq!(
            mobile.module_dir,
            PathBuf::from("C:/fixture/products/android-client")
        );
        // Overlay order is kept verbatim: highest priority first.
        assert_eq!(
            mobile.resource_dirs,
            vec![
                PathBuf::from("C:/fixture/mobile/src/demoDebug/res"),
                PathBuf::from("C:/fixture/mobile/src/main/res"),
            ]
        );
        assert!(
            mobile
                .java_dirs
                .contains(&PathBuf::from("C:/fixture/mobile/src/main/kotlin")),
            "Kotlin source roots are Java roots to the model"
        );
        assert_eq!(mobile.manifests.len(), 2);

        // `:core` applies no Android plugin, so it only reaches the model
        // through the dependency graph; `shared` is a real library module.
        assert_eq!(report.model.library_modules, vec!["shared", "core"]);

        let shared = Dependency {
            owner: ":mobile".to_string(),
            target: ":shared".to_string(),
            project: true,
        };
        assert!(report.dependencies.contains(&shared));
        assert_eq!(shared.label(), ":mobile -> :shared");
        assert!(report.dependencies.iter().any(|dependency| {
            dependency.owner == ":mobile"
                && dependency.target == "androidx.core:core:1.13.1"
                && !dependency.project
        }));
        // The same project dependency declared by two modules is two edges,
        // and a repeated edge is collapsed.
        assert_eq!(
            report
                .dependencies
                .iter()
                .filter(|dependency| dependency.target == ":core")
                .count(),
            2
        );
    }

    #[test]
    fn missing_dependency_and_source_lists_are_empty() {
        let json = r#"{"schema":1,"gradle":"9.5","modules":[
            {"path":":app","name":"app","dir":"/tmp/app","kind":"application",
             "variants":[{"name":"debug","applicationId":"a.b"}]}]}"#;
        let report = parse_report(json).unwrap();
        assert!(report.dependencies.is_empty());
        assert!(report.model.library_modules.is_empty());
        let variant = &report.model.variants[0];
        assert!(variant.resource_dirs.is_empty());
        assert!(variant.java_dirs.is_empty());
        assert!(variant.manifests.is_empty());
        assert_eq!(variant.task(), ":app:assembleDebug");
    }

    #[test]
    fn root_project_dependency_is_not_a_module_name() {
        let json = r#"{"schema":1,"gradle":"9.5","modules":[
            {"path":":app","name":"app","dir":"/tmp/app","kind":"application",
             "dependencies":[":"],
             "variants":[{"name":"debug","applicationId":"a.b"}]}]}"#;
        let model = parse_model(json).unwrap();
        assert!(model.library_modules.is_empty());
    }

    #[test]
    fn parse_report_keeps_model_errors() {
        let json = r#"{"schema":99,"modules":[]}"#;
        assert!(parse_report(json).unwrap_err().contains("schema 99"));
        assert!(parse_report("not json").unwrap_err().contains("Invalid sync JSON"));
    }
}
