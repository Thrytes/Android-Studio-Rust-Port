//! The New Project wizard and its project generator.
//!
//! A small catalog of templates is supported: an Empty Activity, a Basic
//! Activity with a counter button, and a Jetpack Compose Activity. Every file
//! is written from scratch; nothing is copied from the user's existing
//! projects. The Gradle and manifest structure is shared by every template;
//! only the generated starter source changes.
//!
//! Wrapper provenance: `gradle-wrapper.jar`, `gradlew.bat` and the wrapper
//! properties are embedded from `fixtures/modules-app`, the fixture this
//! repository exercises against real Gradle 9.5.0 and AGP 9.3.1. The
//! distribution URL is the official Gradle 9.5.0 service URL.

use std::fs;
use std::path::{Path, PathBuf};

pub const TEMPLATE_NAME: &str = "Empty Views Activity";
pub const GRADLE_VERSION: &str = "9.5.0";
pub const AGP_VERSION: &str = "9.3.1";
pub const COMPILE_SDK: u32 = 36;
pub const DEFAULT_MIN_SDK: u32 = 24;
pub const MIN_SDKS: &[u32] = &[21, 24, 26, 30, 33, 36];

/// One entry of the New Project template catalog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Template {
    pub kind: TemplateKind,
    pub name: &'static str,
    pub description: &'static str,
}

/// The starter source a template generates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TemplateKind {
    EmptyActivity,
    BasicActivity,
    ComposeActivity,
}

static TEMPLATES: [Template; 3] = [
    Template {
        kind: TemplateKind::EmptyActivity,
        name: "Empty Activity",
        description: "One activity with a centered text view.",
    },
    Template {
        kind: TemplateKind::BasicActivity,
        name: "Basic Activity",
        description: "An activity with a button that updates a counter.",
    },
    Template {
        kind: TemplateKind::ComposeActivity,
        name: "Compose Activity",
        description: "A Jetpack Compose activity with a greeting.",
    },
];

/// The templates the generator supports, in catalog order.
pub fn templates() -> &'static [Template] {
    &TEMPLATES
}

const GRADLE_WRAPPER_JAR: &[u8] =
    include_bytes!("../fixtures/modules-app/gradle/wrapper/gradle-wrapper.jar");
const GRADLEW_BAT: &str = include_str!("../fixtures/modules-app/gradlew.bat");
const WRAPPER_PROPERTIES: &str =
    include_str!("../fixtures/modules-app/gradle/wrapper/gradle-wrapper.properties");

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Language {
    #[default]
    Java,
    Kotlin,
}

impl Language {
    pub fn label(self) -> &'static str {
        match self {
            Language::Java => "Java",
            Language::Kotlin => "Kotlin",
        }
    }
}

/// Only choices the wizard can honor are offered. Kotlin exists for the
/// Compose Activity through [`generate_with_template`]; the single-template
/// wizard flow still generates Java.
pub fn languages() -> &'static [Language] {
    &[Language::Java]
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WizardStep {
    #[default]
    Template,
    Configure,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Name,
    Package,
    Location,
}

/// Everything the generator needs, already validated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectSpec {
    pub app_name: String,
    pub package: String,
    /// Parent folder chosen by the user; the project goes into a new child.
    pub location: PathBuf,
    pub language: Language,
    pub min_sdk: u32,
}

impl ProjectSpec {
    pub fn destination(&self) -> PathBuf {
        self.location.join(&self.app_name)
    }

    pub fn package_path(&self) -> PathBuf {
        let mut path = PathBuf::new();
        for part in self.package.split('.') {
            path.push(part);
        }
        path
    }
}

#[derive(Clone, Debug)]
pub struct NewProjectWizard {
    pub step: WizardStep,
    pub app_name: String,
    pub package: String,
    pub location: String,
    pub language: Language,
    pub min_sdk: u32,
    pub error: Option<String>,
    pub focus: Option<Field>,
    /// Plugin template chosen on the template page; `None` keeps the
    /// built-in Empty Views Activity.
    pub plugin_template: Option<crate::pluginrun::Template>,
}

fn home_dir() -> Option<PathBuf> {
    std::env::var("USERPROFILE")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| {
            std::env::var("HOME")
                .ok()
                .filter(|value| !value.trim().is_empty())
        })
        .map(PathBuf::from)
}

/// First of the conventional project folders that already exists; `None` when
/// none of them does (or the home folder is missing).
fn pick_default_location(home: &Path) -> Option<PathBuf> {
    [
        home.join("AndroidProjects"),
        home.join("AndroidStudioProjects"),
        home.join("Documents"),
        home.to_path_buf(),
    ]
    .into_iter()
    .find(|path| path.is_dir())
}

/// The wizard's starting save location: always an existing folder, so the
/// default can be accepted with Finish without first choosing another folder.
fn default_location() -> PathBuf {
    home_dir()
        .and_then(|home| pick_default_location(&home))
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."))
}

impl Default for NewProjectWizard {
    fn default() -> Self {
        Self {
            step: WizardStep::Template,
            app_name: "My Application".to_string(),
            package: "com.example.myapplication".to_string(),
            location: default_location().display().to_string(),
            language: Language::Java,
            min_sdk: DEFAULT_MIN_SDK,
            error: None,
            focus: None,
            plugin_template: None,
        }
    }
}

impl NewProjectWizard {
    pub fn new() -> Self {
        Self::default()
    }

    /// Template page -> configuration page. Values already entered stay put.
    pub fn next(&mut self) {
        if self.step == WizardStep::Template {
            self.step = WizardStep::Configure;
            self.focus = Some(Field::Name);
            self.error = None;
        }
    }

    /// Configuration page -> template page, preserving every value.
    pub fn back(&mut self) {
        if self.step == WizardStep::Configure {
            self.step = WizardStep::Template;
            self.error = None;
        }
    }

    /// Validate every field. The destination is part of validation because a
    /// wizard page is exactly where that problem should be explained.
    pub fn spec(&self) -> Result<ProjectSpec, String> {
        let app_name = self.app_name.trim();
        if app_name.is_empty() {
            return Err("Enter an app name.".into());
        }
        if app_name == "."
            || app_name == ".."
            || app_name
                .chars()
                .any(|c| matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
            || app_name.ends_with('.')
        {
            return Err(format!(
                "\"{app_name}\" cannot be used as a folder name. Remove the reserved characters."
            ));
        }

        let package = self.package.trim();
        if package.is_empty() {
            return Err("Enter a package name.".into());
        }
        if !valid_package(package) {
            return Err(format!(
                "\"{package}\" is not a valid package name. Use at least one dot, and only letters, digits and underscores, with each part starting with a letter or underscore."
            ));
        }

        let location = self.location.trim();
        if location.is_empty() {
            return Err("Choose a save location.".into());
        }
        let location = PathBuf::from(location);
        if !location.is_dir() {
            return Err(format!(
                "Save location {} does not exist. Choose an existing folder.",
                location.display()
            ));
        }

        let spec = ProjectSpec {
            app_name: app_name.to_string(),
            package: package.to_string(),
            location,
            language: self.language,
            min_sdk: self.min_sdk,
        };

        let destination = spec.destination();
        if destination.exists() {
            if !destination.is_dir() {
                return Err(format!(
                    "{} already exists and is a file. Choose another name or location.",
                    destination.display()
                ));
            }
            let empty = fs::read_dir(&destination)
                .map(|mut entries| entries.next().is_none())
                .unwrap_or(false);
            if !empty {
                return Err(format!(
                    "{} already exists and is not empty. Choose another name or location.",
                    destination.display()
                ));
            }
        }

        Ok(spec)
    }

    /// Values a plugin template command is expanded with.
    ///
    /// `{org}` is the package without its last segment, `{name}` is the app
    /// name (it must already be a Dart package name), `{project}` is the
    /// destination and `{device}` stays empty - a template creates a project,
    /// it does not deploy one.
    pub fn template_values(&self) -> Result<Vec<(String, String)>, String> {
        let spec = self.spec()?;
        let (org, _) = spec
            .package
            .rsplit_once('.')
            .ok_or_else(|| "The package name needs at least two segments.".to_string())?;
        if !valid_dart_name(&spec.app_name) {
            return Err(format!(
                "\"{}\" is not a Flutter project name. Use lowercase letters, digits and underscores.",
                spec.app_name
            ));
        }
        Ok(vec![
            ("org".to_string(), org.to_string()),
            ("name".to_string(), spec.app_name.clone()),
            (
                "project".to_string(),
                spec.destination().display().to_string(),
            ),
            ("device".to_string(), String::new()),
        ])
    }

    /// The plugin template command with this wizard's values filled in.
    pub fn template_preview(
        &self,
        template: &crate::pluginrun::Template,
    ) -> Result<String, String> {
        let values = self.template_values()?;
        let borrowed: Vec<(&str, &str)> = values
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect();
        crate::pluginrun::expand(&template.command, &borrowed)
    }
}

/// Whether `name` is a legal Dart package name for `flutter create`.
fn valid_dart_name(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some(first) if first.is_ascii_lowercase() || first == '_')
        && chars.all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_')
}

pub fn valid_package(package: &str) -> bool {
    let parts: Vec<&str> = package.split('.').collect();
    if parts.len() < 2 {
        return false;
    }
    parts.iter().all(|part| {
        let mut chars = part.chars();
        match chars.next() {
            Some(first) if first.is_ascii_alphabetic() || first == '_' => {}
            _ => return false,
        }
        chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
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

fn kotlin_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '$' => out.push_str("\\$"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

fn properties_path(path: &Path) -> String {
    path.display()
        .to_string()
        .replace('\\', "\\\\")
        .replace(':', "\\:")
}

fn sdk_dir() -> Option<PathBuf> {
    for var in ["ANDROID_SDK_ROOT", "ANDROID_HOME"] {
        if let Ok(root) = std::env::var(var) {
            let candidate = PathBuf::from(root);
            if candidate.is_dir() {
                return Some(candidate);
            }
        }
    }
    let base = std::env::var("LOCALAPPDATA").ok()?;
    let candidate = PathBuf::from(base).join("Android").join("Sdk");
    candidate.is_dir().then_some(candidate)
}

fn settings_gradle(spec: &ProjectSpec) -> String {
    format!(
        "pluginManagement {{\n    repositories {{\n        google()\n        mavenCentral()\n        gradlePluginPortal()\n    }}\n}}\n\ndependencyResolutionManagement {{\n    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)\n    repositories {{\n        google()\n        mavenCentral()\n    }}\n}}\n\nrootProject.name = {}\ninclude(\":app\")\n",
        kotlin_string(&spec.app_name)
    )
}

fn root_build_gradle() -> String {
    format!(
        "plugins {{\n    id(\"com.android.application\") version \"{AGP_VERSION}\" apply false\n}}\n"
    )
}

fn app_build_gradle(spec: &ProjectSpec) -> String {
    format!(
        "plugins {{\n    id(\"com.android.application\")\n}}\n\nandroid {{\n    namespace = {}\n    compileSdk = {COMPILE_SDK}\n\n    defaultConfig {{\n        applicationId = {}\n        minSdk = {}\n        targetSdk = {COMPILE_SDK}\n        versionCode = 1\n        versionName = \"1.0\"\n    }}\n}}\n",
        kotlin_string(&spec.package),
        kotlin_string(&spec.package),
        spec.min_sdk
    )
}

fn manifest(app_name: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<manifest xmlns:android=\"http://schemas.android.com/apk/res/android\">\n\n    <application\n        android:allowBackup=\"true\"\n        android:label=\"{}\"\n        android:supportsRtl=\"true\"\n        android:theme=\"@android:style/Theme.Material.Light.NoActionBar\">\n        <activity\n            android:name=\".MainActivity\"\n            android:exported=\"true\">\n            <intent-filter>\n                <action android:name=\"android.intent.action.MAIN\" />\n                <category android:name=\"android.intent.category.LAUNCHER\" />\n            </intent-filter>\n        </activity>\n    </application>\n\n</manifest>\n",
        xml_escape(app_name)
    )
}

fn main_activity(package: &str) -> String {
    format!(
        "package {package};\n\nimport android.app.Activity;\nimport android.os.Bundle;\n\npublic class MainActivity extends Activity {{\n    @Override\n    protected void onCreate(Bundle savedInstanceState) {{\n        super.onCreate(savedInstanceState);\n        setContentView(R.layout.activity_main);\n    }}\n}}\n"
    )
}

fn activity_layout() -> &'static str {
    "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<LinearLayout xmlns:android=\"http://schemas.android.com/apk/res/android\"\n    android:layout_width=\"match_parent\"\n    android:layout_height=\"match_parent\"\n    android:gravity=\"center\"\n    android:orientation=\"vertical\">\n\n    <TextView\n        android:id=\"@+id/greeting\"\n        android:layout_width=\"wrap_content\"\n        android:layout_height=\"wrap_content\"\n        android:text=\"@string/greeting\"\n        android:textSize=\"20sp\" />\n\n</LinearLayout>\n"
}

fn counter_activity(package: &str) -> String {
    format!(
        "package {package};\n\nimport android.app.Activity;\nimport android.os.Bundle;\nimport android.view.View;\nimport android.widget.Button;\nimport android.widget.TextView;\n\npublic class MainActivity extends Activity {{\n    private int count = 0;\n\n    @Override\n    protected void onCreate(Bundle savedInstanceState) {{\n        super.onCreate(savedInstanceState);\n        setContentView(R.layout.activity_main);\n\n        TextView counter = findViewById(R.id.counter);\n        Button increment = findViewById(R.id.increment);\n        increment.setOnClickListener(new View.OnClickListener() {{\n            @Override\n            public void onClick(View view) {{\n                count++;\n                counter.setText(String.valueOf(count));\n            }}\n        }});\n    }}\n}}\n"
    )
}

fn counter_layout() -> &'static str {
    "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<LinearLayout xmlns:android=\"http://schemas.android.com/apk/res/android\"\n    android:layout_width=\"match_parent\"\n    android:layout_height=\"match_parent\"\n    android:gravity=\"center\"\n    android:orientation=\"vertical\">\n\n    <TextView\n        android:id=\"@+id/counter\"\n        android:layout_width=\"wrap_content\"\n        android:layout_height=\"wrap_content\"\n        android:text=\"@string/count\"\n        android:textSize=\"20sp\" />\n\n    <Button\n        android:id=\"@+id/increment\"\n        android:layout_width=\"wrap_content\"\n        android:layout_height=\"wrap_content\"\n        android:text=\"@string/increment\" />\n\n</LinearLayout>\n"
}

fn compose_main_activity(package: &str, app_name: &str) -> String {
    format!(
        "package {package}\n\nimport android.os.Bundle\nimport androidx.activity.ComponentActivity\nimport androidx.activity.compose.setContent\nimport androidx.compose.material3.Text\nimport androidx.compose.runtime.Composable\n\nclass MainActivity : ComponentActivity() {{\n    override fun onCreate(savedInstanceState: Bundle?) {{\n        super.onCreate(savedInstanceState)\n        setContent {{\n            Greeting()\n        }}\n    }}\n}}\n\n@Composable\nfun Greeting() {{\n    Text(text = {})\n}}\n",
        kotlin_string(&format!("Hello from {app_name}!"))
    )
}

fn strings_xml(app_name: &str, kind: TemplateKind) -> String {
    let app_name = xml_escape(app_name);
    match kind {
        TemplateKind::EmptyActivity | TemplateKind::ComposeActivity => format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<resources>\n    <string name=\"app_name\">{app_name}</string>\n    <string name=\"greeting\">Hello from {app_name}!</string>\n</resources>\n"
        ),
        TemplateKind::BasicActivity => format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<resources>\n    <string name=\"app_name\">{app_name}</string>\n    <string name=\"count\">0</string>\n    <string name=\"increment\">Count</string>\n</resources>\n"
        ),
    }
}

/// The stock wrapper assigns variables without quoting (`set NAME=%value%`).
/// In a project path containing `&`, cmd splits that line at the `&` before the
/// batch file can use it. Quoting every assignment keeps the wrapper working in
/// such folders.
fn safe_gradlew_bat() -> String {
    let mut out = String::with_capacity(GRADLEW_BAT.len());
    for line in GRADLEW_BAT.lines() {
        let trimmed = line.trim_start();
        let indent = &line[..line.len() - trimmed.len()];
        if let Some(rest) = trimmed.strip_prefix("set ") {
            if !rest.starts_with('"') {
                if let Some(eq) = rest.find('=') {
                    let (name, value) = rest.split_at(eq);
                    out.push_str(indent);
                    out.push_str("set \"");
                    out.push_str(name);
                    out.push('=');
                    out.push_str(&value[1..]);
                    out.push_str("\"\n");
                    continue;
                }
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// Generate the project with the Empty Activity template. Nothing outside the
/// destination is written, and a failure removes everything this call created.
pub fn generate(spec: &ProjectSpec) -> Result<(), String> {
    generate_with_template(spec, TemplateKind::EmptyActivity)
}

/// Generate the project with the selected template. Nothing outside the
/// destination is written, and a failure removes everything this call created.
pub fn generate_with_template(spec: &ProjectSpec, kind: TemplateKind) -> Result<(), String> {
    let destination = spec.destination();
    let parent = destination
        .parent()
        .ok_or_else(|| "The destination has no parent folder.".to_string())?;
    if !parent.is_dir() {
        return Err(format!(
            "The save location {} no longer exists.",
            parent.display()
        ));
    }
    if destination.exists() {
        let empty = destination.is_dir()
            && fs::read_dir(&destination)
                .map(|mut entries| entries.next().is_none())
                .unwrap_or(false);
        if !empty {
            return Err(format!(
                "{} already exists and is not empty. Nothing was changed.",
                destination.display()
            ));
        }
    }

    let staging = parent.join(format!(
        ".{}.rstudio-new-{}",
        spec.app_name,
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&staging);

    let result = write_project(spec, &staging, kind).and_then(|_| publish(&staging, &destination));
    if result.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    result
}

fn write_project(spec: &ProjectSpec, root: &Path, kind: TemplateKind) -> Result<(), String> {
    let app = root.join("app");
    let sources = app.join("src/main/java").join(spec.package_path());
    let layout = app.join("src/main/res/layout/activity_main.xml");

    let mut files: Vec<(PathBuf, Vec<u8>)> = vec![
        (
            root.join("settings.gradle.kts"),
            settings_gradle(spec).into_bytes(),
        ),
        (
            root.join("build.gradle.kts"),
            root_build_gradle().into_bytes(),
        ),
        (
            root.join("gradle.properties"),
            b"org.gradle.jvmargs=-Xmx2048m -Dfile.encoding=UTF-8\nandroid.useAndroidX=true\n"
                .to_vec(),
        ),
        (
            root.join("gradle/wrapper/gradle-wrapper.jar"),
            GRADLE_WRAPPER_JAR.to_vec(),
        ),
        (
            root.join("gradle/wrapper/gradle-wrapper.properties"),
            WRAPPER_PROPERTIES.as_bytes().to_vec(),
        ),
        (root.join("gradlew.bat"), safe_gradlew_bat().into_bytes()),
        (
            app.join("build.gradle.kts"),
            app_build_gradle(spec).into_bytes(),
        ),
        (
            app.join("src/main/AndroidManifest.xml"),
            manifest(&spec.app_name).into_bytes(),
        ),
    ];

    match kind {
        TemplateKind::EmptyActivity => {
            files.push((
                sources.join("MainActivity.java"),
                main_activity(&spec.package).into_bytes(),
            ));
            files.push((layout, activity_layout().as_bytes().to_vec()));
        }
        TemplateKind::BasicActivity => {
            files.push((
                sources.join("MainActivity.java"),
                counter_activity(&spec.package).into_bytes(),
            ));
            files.push((layout, counter_layout().as_bytes().to_vec()));
        }
        TemplateKind::ComposeActivity => match spec.language {
            Language::Kotlin => {
                files.push((
                    sources.join("MainActivity.kt"),
                    compose_main_activity(&spec.package, &spec.app_name).into_bytes(),
                ));
            }
            // Compose is Kotlin-only: Java gets the Empty Activity equivalent.
            Language::Java => {
                files.push((
                    sources.join("MainActivity.java"),
                    main_activity(&spec.package).into_bytes(),
                ));
                files.push((layout, activity_layout().as_bytes().to_vec()));
            }
        },
    }

    files.push((
        app.join("src/main/res/values/strings.xml"),
        strings_xml(&spec.app_name, kind).into_bytes(),
    ));

    for (path, bytes) in files {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)
                .map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
        }
        fs::write(&path, &bytes).map_err(|e| format!("Could not write {}: {e}", path.display()))?;
    }

    if let Some(sdk) = sdk_dir() {
        let local = root.join("local.properties");
        fs::write(
            &local,
            format!(
                "## Local SDK location. Do not commit this file.\nsdk.dir={}\n",
                properties_path(&sdk)
            ),
        )
        .map_err(|e| format!("Could not write {}: {e}", local.display()))?;
    }

    Ok(())
}

fn publish(staging: &Path, destination: &Path) -> Result<(), String> {
    if destination.exists() {
        // It was validated as an empty directory; remove just that empty shell.
        fs::remove_dir(destination).map_err(|e| {
            format!(
                "Could not use {}: {e}. Nothing was changed.",
                destination.display()
            )
        })?;
    }
    fs::rename(staging, destination).map_err(|e| {
        format!(
            "Could not create {}: {e}. The new files were removed.",
            destination.display()
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rstudio-new-{}-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst),
            name
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn spec(location: &Path, name: &str) -> ProjectSpec {
        ProjectSpec {
            app_name: name.to_string(),
            package: "com.example.greeting".to_string(),
            location: location.to_path_buf(),
            language: Language::Java,
            min_sdk: 24,
        }
    }

    #[test]
    fn defaults_match_the_reference_fields() {
        let wizard = NewProjectWizard::new();
        assert_eq!(wizard.step, WizardStep::Template);
        assert_eq!(wizard.app_name, "My Application");
        assert_eq!(wizard.package, "com.example.myapplication");
        assert_eq!(wizard.language, Language::Java);
        assert_eq!(wizard.min_sdk, DEFAULT_MIN_SDK);
        assert!(!wizard.location.is_empty());
        assert_eq!(languages(), &[Language::Java]);
        assert!(!TEMPLATE_NAME.is_empty());
    }

    #[test]
    fn default_location_prefers_existing_project_folders() {
        let root = scratch("default-location");
        let home = root.join("home");
        assert_eq!(
            pick_default_location(&home),
            None,
            "missing home has no default"
        );

        fs::create_dir_all(&home).unwrap();
        assert_eq!(pick_default_location(&home), Some(home.clone()));

        fs::create_dir_all(home.join("Documents")).unwrap();
        assert_eq!(
            pick_default_location(&home),
            Some(home.join("Documents")),
            "Documents is used when no project folder exists"
        );

        fs::create_dir_all(home.join("AndroidStudioProjects")).unwrap();
        assert_eq!(
            pick_default_location(&home),
            Some(home.join("AndroidStudioProjects")),
            "the Android Studio folder wins over Documents"
        );

        fs::create_dir_all(home.join("AndroidProjects")).unwrap();
        assert_eq!(
            pick_default_location(&home),
            Some(home.join("AndroidProjects")),
            "AndroidProjects is the preferred default"
        );

        assert!(
            default_location().is_dir(),
            "the wizard's default location must already exist"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn template_values_map_package_and_name() {
        let root = scratch("template-values");
        let mut wizard = NewProjectWizard::new();
        wizard.location = root.display().to_string();
        wizard.app_name = "flutter_app".into();
        wizard.package = "com.example.flutter_app".into();
        let values = wizard.template_values().unwrap();
        assert!(values.contains(&("org".to_string(), "com.example".to_string())));
        assert!(values.contains(&("name".to_string(), "flutter_app".to_string())));

        let template = crate::pluginrun::Template {
            plugin: "dart-flutter".to_string(),
            key: "flutter_app".to_string(),
            label: "Flutter App".to_string(),
            command: "flutter create --org {org} {name}".to_string(),
        };
        assert_eq!(
            wizard.template_preview(&template).unwrap(),
            "flutter create --org com.example flutter_app"
        );

        wizard.app_name = "My Application".into();
        assert!(wizard.template_values().unwrap_err().contains("lowercase"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn back_preserves_entered_values() {
        let mut wizard = NewProjectWizard::new();
        wizard.app_name = "Keep Me".into();
        wizard.next();
        assert_eq!(wizard.step, WizardStep::Configure);
        wizard.back();
        assert_eq!(wizard.step, WizardStep::Template);
        assert_eq!(wizard.app_name, "Keep Me");
        wizard.next();
        assert_eq!(wizard.app_name, "Keep Me");
    }

    #[test]
    fn validation_explains_bad_names_packages_and_destinations() {
        let root = scratch("validate");
        let mut wizard = NewProjectWizard::new();
        wizard.location = root.display().to_string();

        wizard.app_name = "   ".into();
        assert!(wizard.spec().unwrap_err().contains("app name"));

        wizard.app_name = "bad/name".into();
        assert!(wizard.spec().unwrap_err().contains("reserved"));

        wizard.app_name = "Good".into();
        wizard.package = "nodots".into();
        assert!(wizard.spec().unwrap_err().contains("package"));

        wizard.package = "com.example.greeting".into();
        fs::create_dir_all(root.join("Good")).unwrap();
        fs::write(root.join("Good/keep.txt"), "x").unwrap();
        let error = wizard.spec().unwrap_err();
        assert!(error.contains("not empty"), "{error}");
        assert_eq!(fs::read_to_string(root.join("Good/keep.txt")).unwrap(), "x");

        fs::remove_dir_all(root.join("Good")).unwrap();
        fs::write(root.join("Good"), "a file").unwrap();
        assert!(wizard.spec().unwrap_err().contains("is a file"));

        wizard.location = root.join("missing").display().to_string();
        assert!(wizard.spec().unwrap_err().contains("does not exist"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn generation_uses_entered_name_package_and_min_sdk() {
        let root = scratch("generate");
        let location = root.join("folder with spaces");
        fs::create_dir_all(&location).unwrap();
        let mut spec = spec(&location, "Rock & Roll Studio");
        spec.min_sdk = 26;

        generate(&spec).unwrap();
        let project = spec.destination();
        assert_eq!(
            project,
            location.join("Rock & Roll Studio"),
            "the project folder must live under a space-containing destination"
        );

        let strings =
            fs::read_to_string(project.join("app/src/main/res/values/strings.xml")).unwrap();
        assert!(
            strings.contains("<string name=\"app_name\">Rock &amp; Roll Studio</string>"),
            "{strings}"
        );
        assert!(
            strings.contains("Hello from Rock &amp; Roll Studio!"),
            "{strings}"
        );

        let manifest =
            fs::read_to_string(project.join("app/src/main/AndroidManifest.xml")).unwrap();
        assert!(manifest.contains("Rock &amp; Roll Studio"));

        let activity = fs::read_to_string(
            project.join("app/src/main/java/com/example/greeting/MainActivity.java"),
        )
        .unwrap();
        assert!(activity.contains("package com.example.greeting;"));
        assert!(activity.contains("setContentView(R.layout.activity_main)"));

        let layout =
            fs::read_to_string(project.join("app/src/main/res/layout/activity_main.xml")).unwrap();
        assert!(layout.contains("@+id/greeting"));
        assert!(layout.contains("@string/greeting"));

        let app_gradle = fs::read_to_string(project.join("app/build.gradle.kts")).unwrap();
        assert!(app_gradle.contains("minSdk = 26"));
        assert!(app_gradle.contains("applicationId = \"com.example.greeting\""));
        assert!(app_gradle.contains("compileSdk = 36"));

        let settings = fs::read_to_string(project.join("settings.gradle.kts")).unwrap();
        assert!(settings.contains("rootProject.name = \"Rock & Roll Studio\""));
        assert!(settings.contains("include(\":app\")"));

        assert!(
            project.join("gradlew.bat").is_file(),
            "a generated project needs its own wrapper"
        );
        let wrapper = fs::read_to_string(project.join("gradlew.bat")).unwrap();
        assert!(
            wrapper.contains("set \"CLASSPATH=%APP_HOME%\\gradle\\wrapper\\gradle-wrapper.jar\""),
            "wrapper assignments must be quoted for '&' in the project path:\n{wrapper}"
        );
        assert_eq!(
            fs::read(project.join("gradle/wrapper/gradle-wrapper.jar")).unwrap(),
            GRADLE_WRAPPER_JAR,
            "the wrapper jar must be the verified one, byte for byte"
        );
        let props =
            fs::read_to_string(project.join("gradle/wrapper/gradle-wrapper.properties")).unwrap();
        assert!(props.contains("gradle-9.5.0-all.zip"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn an_empty_destination_is_reused() {
        let root = scratch("empty-dest");
        let spec = spec(&root, "Reuse Me");
        fs::create_dir_all(spec.destination()).unwrap();
        generate(&spec).unwrap();
        assert!(spec
            .destination()
            .join("app/src/main/AndroidManifest.xml")
            .is_file());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn generation_failure_leaves_the_destination_untouched() {
        let root = scratch("generate-fail");
        let spec = spec(&root, "Taken");
        // Create the obstacle only after validation, as a race would.
        assert!(!spec.destination().is_dir());
        fs::write(spec.destination(), "existing file").unwrap();

        let error = generate(&spec).unwrap_err();
        assert!(
            error.contains("not empty") || error.contains("already exists"),
            "{error}"
        );
        assert_eq!(
            fs::read_to_string(spec.destination()).unwrap(),
            "existing file"
        );

        let leftovers: Vec<String> = fs::read_dir(&root)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.contains("rstudio-new-"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "staging was left behind: {leftovers:?}"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn template_catalog_lists_the_three_templates_in_order() {
        let catalog = templates();
        assert_eq!(
            catalog
                .iter()
                .map(|template| template.kind)
                .collect::<Vec<_>>(),
            vec![
                TemplateKind::EmptyActivity,
                TemplateKind::BasicActivity,
                TemplateKind::ComposeActivity
            ]
        );
        assert_eq!(catalog[0].name, "Empty Activity");
        assert_eq!(
            catalog[0].description,
            "One activity with a centered text view."
        );
        assert_eq!(catalog[1].name, "Basic Activity");
        assert_eq!(
            catalog[1].description,
            "An activity with a button that updates a counter."
        );
        assert_eq!(catalog[2].name, "Compose Activity");
        assert_eq!(
            catalog[2].description,
            "A Jetpack Compose activity with a greeting."
        );
    }

    #[test]
    fn empty_activity_template_is_the_existing_generator() {
        let root = scratch("empty-template");
        let project_spec = spec(&root, "Empty One");
        generate_with_template(&project_spec, TemplateKind::EmptyActivity).unwrap();
        let project = project_spec.destination();
        assert_eq!(
            fs::read_to_string(
                project.join("app/src/main/java/com/example/greeting/MainActivity.java")
            )
            .unwrap(),
            main_activity("com.example.greeting")
        );
        assert_eq!(
            fs::read_to_string(project.join("app/src/main/res/layout/activity_main.xml")).unwrap(),
            activity_layout()
        );

        // The legacy entry point still produces the very same project.
        let legacy_spec = spec(&root, "Legacy One");
        generate(&legacy_spec).unwrap();
        let legacy = legacy_spec.destination();
        assert_eq!(
            fs::read_to_string(
                legacy.join("app/src/main/java/com/example/greeting/MainActivity.java")
            )
            .unwrap(),
            main_activity("com.example.greeting")
        );
        assert_eq!(
            fs::read_to_string(legacy.join("app/src/main/res/layout/activity_main.xml")).unwrap(),
            activity_layout()
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn basic_activity_generates_a_counter_button() {
        let root = scratch("basic-template");
        let project_spec = spec(&root, "Counter App");
        generate_with_template(&project_spec, TemplateKind::BasicActivity).unwrap();
        let project = project_spec.destination();

        let activity = fs::read_to_string(
            project.join("app/src/main/java/com/example/greeting/MainActivity.java"),
        )
        .unwrap();
        assert!(
            activity.contains("package com.example.greeting;"),
            "{activity}"
        );
        assert!(
            activity.contains("findViewById(R.id.counter)"),
            "{activity}"
        );
        assert!(
            activity.contains("findViewById(R.id.increment)"),
            "{activity}"
        );
        assert!(activity.contains("setOnClickListener"), "{activity}");
        assert!(activity.contains("count++"), "{activity}");

        let layout =
            fs::read_to_string(project.join("app/src/main/res/layout/activity_main.xml")).unwrap();
        assert!(layout.contains("@+id/counter"), "{layout}");
        assert!(layout.contains("@+id/increment"), "{layout}");
        assert!(layout.contains("@string/increment"), "{layout}");

        let strings =
            fs::read_to_string(project.join("app/src/main/res/values/strings.xml")).unwrap();
        assert!(
            strings.contains("<string name=\"count\">0</string>"),
            "{strings}"
        );
        assert!(
            strings.contains("<string name=\"increment\">Count</string>"),
            "{strings}"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn compose_activity_in_kotlin_generates_compose_source() {
        let root = scratch("compose-kotlin");
        let mut project_spec = spec(&root, "Compose App");
        project_spec.language = Language::Kotlin;
        generate_with_template(&project_spec, TemplateKind::ComposeActivity).unwrap();
        let project = project_spec.destination();

        let activity = fs::read_to_string(
            project.join("app/src/main/java/com/example/greeting/MainActivity.kt"),
        )
        .unwrap();
        assert!(
            activity.contains("package com.example.greeting"),
            "{activity}"
        );
        assert!(
            activity.contains("class MainActivity : ComponentActivity()"),
            "{activity}"
        );
        assert!(activity.contains("setContent {"), "{activity}");
        assert!(
            activity.contains("import androidx.compose.runtime.Composable"),
            "{activity}"
        );
        assert!(activity.contains("@Composable"), "{activity}");
        assert!(activity.contains("fun Greeting()"), "{activity}");
        assert!(activity.contains("Hello from Compose App!"), "{activity}");
        assert!(
            !project
                .join("app/src/main/java/com/example/greeting/MainActivity.java")
                .exists(),
            "the Kotlin template must not also write a Java activity"
        );
        assert!(
            !project
                .join("app/src/main/res/layout/activity_main.xml")
                .exists(),
            "a Compose activity has no XML layout"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn compose_activity_in_java_falls_back_to_the_empty_activity() {
        let root = scratch("compose-java");
        let project_spec = spec(&root, "Compose Java");
        generate_with_template(&project_spec, TemplateKind::ComposeActivity).unwrap();
        let project = project_spec.destination();

        assert_eq!(
            fs::read_to_string(
                project.join("app/src/main/java/com/example/greeting/MainActivity.java")
            )
            .unwrap(),
            main_activity("com.example.greeting")
        );
        assert_eq!(
            fs::read_to_string(project.join("app/src/main/res/layout/activity_main.xml")).unwrap(),
            activity_layout()
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn every_template_keeps_the_gradle_and_manifest_structure() {
        let root = scratch("template-structure");
        let mut expected: Option<Vec<(String, String)>> = None;
        for (index, template) in templates().iter().enumerate() {
            let location = root.join(format!("run-{index}"));
            fs::create_dir_all(&location).unwrap();
            let project_spec = spec(&location, "Structure");
            generate_with_template(&project_spec, template.kind).unwrap();
            let project = project_spec.destination();
            let files: Vec<(String, String)> = [
                "settings.gradle.kts",
                "build.gradle.kts",
                "gradle.properties",
                "app/build.gradle.kts",
                "app/src/main/AndroidManifest.xml",
            ]
            .iter()
            .map(|path| {
                (
                    path.to_string(),
                    fs::read_to_string(project.join(path)).unwrap(),
                )
            })
            .collect();
            match &expected {
                None => expected = Some(files),
                Some(first) => assert_eq!(
                    &files, first,
                    "{} must not change the shared Gradle/manifest structure",
                    template.name
                ),
            }
        }
        let _ = fs::remove_dir_all(&root);
    }
}
