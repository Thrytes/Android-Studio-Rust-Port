//! Project import for an unfamiliar checkout (catalog RS-001).
//!
//! Android Studio's *Import Project* flow accepts a Gradle, Eclipse/legacy or
//! APK input and ends with an editable Android module open in the IDE. The
//! acceptance check is "open an unfamiliar checkout and reach an editable
//! Android module without moving its files".
//!
//! This module is the pure decision layer of that flow. It reads a
//! [`Checkout`] snapshot, detects the [`ProjectKind`], resolves the Gradle
//! `include` graph to directories that actually exist, lists the Android
//! source roots that are already on disk and returns an ordered
//! [`ImportPlan`] together with [`Warning`]s. Nothing here renames, moves or
//! copies a file, and nothing runs Gradle: the UI shows the plan, then
//! registers the content and source roots it lists.
//!
//! # Input format
//!
//! ## Checkout paths
//!
//! A [`Checkout`] is a set of file paths relative to the project root,
//! separated by `/` (a Windows `\` is accepted and folded), with the text of
//! the small marker files the importer reads. `.` segments are dropped and
//! `..` is resolved; a path that would climb above the root, or an absolute
//! path, is rejected rather than stored. [`Checkout::scan`] builds one from a
//! real directory, skipping output and VCS directories (`build`, `.gradle`,
//! `.git`, `.idea`, `target`, `node_modules`, ...) and capturing at most
//! [`MAX_TEXT_BYTES`] of each marker file.
//!
//! ## Gradle settings
//!
//! Modules are declared in `settings.gradle` (Groovy) or `settings.gradle.kts`
//! (Kotlin DSL):
//!
//! ```text
//! rootProject.name = "Demo"
//! include ':app', ':shared:core'
//! project(':shared:core').projectDir = file('libs/core')
//! includeBuild('build-logic')
//! ```
//!
//! ```text
//! rootProject.name = "Demo"
//! include(":app", ":shared:core")
//! project(":shared:core") { projectDir = file("libs/core") }
//! includeBuild("build-logic")
//! ```
//!
//! [`parse_includes`] understands both spellings, single and double quotes,
//! several arguments per call, calls spread over lines after a comma, and
//! `projectDir` overrides written as `file(...)`, a bare string or
//! `new File(rootDir, ...)`. Comments are stripped first, so a commented-out
//! module never appears. `includeBuild` is a composite build, not a module,
//! and is ignored here. A call whose argument is a variable is skipped: its
//! value is only known while Gradle configures the build.
//!
//! ## Android module layout
//!
//! A module directory is the directory of its Gradle project path
//! (`:shared:core` is `shared/core`) unless a `projectDir` override says
//! otherwise. Inside it the importer recognises:
//!
//! ```text
//! AndroidManifest.xml            legacy manifest location
//! src/main/AndroidManifest.xml   Android Gradle plugin location
//! src/main/java, src/main/kotlin, src/main/res, src/main/assets
//! src/test/java, src/test/kotlin
//! src/androidTest/java, src/androidTest/kotlin
//! ```
//!
//! ## SDK
//!
//! [`sdk_dir`] reads `sdk.dir` from `local.properties` (the Java-properties
//! escapes `\\` and `\:` are unescaped, other escapes keep the escaped
//! character) and falls back to the location passed in from the environment.
//!
//! # Plan output
//!
//! [`plan`] returns [`ImportPlan`]. Its [`ImportPlan::steps`] are ordered and
//! non-destructive by construction: there is no step that moves or deletes
//! anything. [`ImportPlan::summary`] renders the same information as text:
//!
//! ```text
//! Gradle project (Kotlin DSL) "Demo"
//!   :app -> app (3 source root(s))
//!   :shared:core -> libs/core (1 source root(s))
//!   sdk: C:/Users/me/AppData/Local/Android/Sdk
//!   warning unlisted-android-module: feature has Android sources but is not included by settings.gradle
//! ```

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::Path;

/// Deepest directory level [`Checkout::scan`] descends into.
pub const MAX_SCAN_DEPTH: usize = 16;

/// Upper bound on the number of files [`Checkout::scan`] records.
pub const MAX_SCAN_FILES: usize = 200_000;

/// Upper bound on the bytes [`Checkout::scan`] keeps from one marker file.
pub const MAX_TEXT_BYTES: usize = 512 * 1024;

/// Directories never walked by [`Checkout::scan`]: build output, caches and
/// version-control data are not project sources.
const SKIP_DIRS: &[&str] = &[
    ".git",
    ".gradle",
    ".idea",
    ".kotlin",
    ".cxx",
    ".venv",
    "__pycache__",
    "build",
    "node_modules",
    "out",
    "target",
];

/// Files whose text the importer needs; everything else is recorded by path.
const MARKER_FILES: &[&str] = &[
    "settings.gradle",
    "settings.gradle.kts",
    "build.gradle",
    "build.gradle.kts",
    "local.properties",
    "gradle.properties",
    "gradle-wrapper.properties",
    "pom.xml",
    ".classpath",
    ".project",
];

/// One directory under a module and the role its files play.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    MainJava,
    MainKotlin,
    MainResources,
    Assets,
    UnitTestJava,
    UnitTestKotlin,
    AndroidTestJava,
    AndroidTestKotlin,
}

impl SourceKind {
    /// Short human-readable role, used in step details.
    pub fn label(self) -> &'static str {
        match self {
            SourceKind::MainJava => "Java sources",
            SourceKind::MainKotlin => "Kotlin sources",
            SourceKind::MainResources => "resources",
            SourceKind::Assets => "assets",
            SourceKind::UnitTestJava => "unit-test Java",
            SourceKind::UnitTestKotlin => "unit-test Kotlin",
            SourceKind::AndroidTestJava => "instrumented-test Java",
            SourceKind::AndroidTestKotlin => "instrumented-test Kotlin",
        }
    }
}

/// Conventional source directories, in the order they are reported.
const SOURCE_DIRS: [(&str, SourceKind); 8] = [
    ("src/main/java", SourceKind::MainJava),
    ("src/main/kotlin", SourceKind::MainKotlin),
    ("src/main/res", SourceKind::MainResources),
    ("src/main/assets", SourceKind::Assets),
    ("src/test/java", SourceKind::UnitTestJava),
    ("src/test/kotlin", SourceKind::UnitTestKotlin),
    ("src/androidTest/java", SourceKind::AndroidTestJava),
    ("src/androidTest/kotlin", SourceKind::AndroidTestKotlin),
];

/// One existing source directory of a module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceRoot {
    pub kind: SourceKind,
    /// Path relative to the project root, `/`-separated.
    pub path: String,
}

/// One Gradle module reachable from the imported checkout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Module {
    /// Gradle project path, e.g. `:app` or `:shared:core`; `:` is the root.
    pub name: String,
    /// Content root, relative to the project root; empty means the root.
    pub dir: String,
    /// Manifest found on disk, if any (legacy or `src/main`).
    pub manifest: Option<String>,
    /// Source directories that already exist.
    pub source_roots: Vec<SourceRoot>,
    /// True when the content root exists in the checkout.
    pub editable: bool,
}

/// What kind of checkout was detected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectKind {
    GradleKotlinDsl,
    GradleGroovy,
    Maven,
    Eclipse,
    /// A standalone `.apk` imported for binary analysis.
    Apk,
    /// An Android source tree without a recognised build system.
    PlainAndroid,
    Unknown,
}

impl ProjectKind {
    /// Name used in the plan summary.
    pub fn label(self) -> &'static str {
        match self {
            ProjectKind::GradleKotlinDsl => "Gradle project (Kotlin DSL)",
            ProjectKind::GradleGroovy => "Gradle project (Groovy DSL)",
            ProjectKind::Maven => "Maven project",
            ProjectKind::Eclipse => "Eclipse project",
            ProjectKind::Apk => "APK",
            ProjectKind::PlainAndroid => "Android source tree",
            ProjectKind::Unknown => "Unknown project",
        }
    }
}

/// One `include` declaration, with its `projectDir` override when written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Include {
    /// Normalized Gradle project path, e.g. `:app`.
    pub name: String,
    /// Directory written by a `projectDir` assignment, separators as `/`.
    pub dir_override: Option<String>,
    /// 1-based line of the `include` keyword.
    pub line: usize,
}

/// What an import warning is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WarningCode {
    /// The checkout has no files at all.
    EmptyCheckout,
    /// No marker file identified a project type.
    UnknownProject,
    /// A Gradle project has no settings file.
    NoSettingsFile,
    /// An included module's directory is not in the checkout.
    MissingModuleDir,
    /// A directory with Android sources is not included by settings.
    UnlistedAndroidModule,
    /// The same module path is included twice.
    DuplicateInclude,
    /// A `projectDir` override points outside the checkout.
    ProjectDirOutsideRoot,
    /// No Android SDK was configured or passed in.
    NoSdk,
    /// A Gradle project resolved to zero modules.
    NoModules,
}

impl WarningCode {
    /// Stable machine-readable name used by the summary.
    pub fn label(self) -> &'static str {
        match self {
            WarningCode::EmptyCheckout => "empty-checkout",
            WarningCode::UnknownProject => "unknown-project",
            WarningCode::NoSettingsFile => "no-settings-file",
            WarningCode::MissingModuleDir => "missing-module-dir",
            WarningCode::UnlistedAndroidModule => "unlisted-android-module",
            WarningCode::DuplicateInclude => "duplicate-include",
            WarningCode::ProjectDirOutsideRoot => "project-dir-outside-root",
            WarningCode::NoSdk => "no-sdk",
            WarningCode::NoModules => "no-modules",
        }
    }
}

/// Something the import could not do silently.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warning {
    pub code: WarningCode,
    /// Path or module the warning is about, when there is one.
    pub path: Option<String>,
    pub message: String,
}

impl Warning {
    fn new(code: WarningCode, path: Option<String>, message: impl Into<String>) -> Self {
        Warning {
            code,
            path,
            message: message.into(),
        }
    }
}

/// One action of an import plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepAction {
    /// Identify the project type.
    Detect,
    /// Register a module directory as a content root.
    RegisterContentRoot,
    /// Register one existing source directory.
    RegisterSourceRoot,
    /// Attach the Android SDK.
    AttachSdk,
    /// Import a build artifact instead of a source tree.
    ImportBuild,
    /// Open the workspace.
    OpenWorkspace,
}

impl StepAction {
    /// Short name used in tests and logs.
    pub fn label(self) -> &'static str {
        match self {
            StepAction::Detect => "detect",
            StepAction::RegisterContentRoot => "content-root",
            StepAction::RegisterSourceRoot => "source-root",
            StepAction::AttachSdk => "attach-sdk",
            StepAction::ImportBuild => "import-build",
            StepAction::OpenWorkspace => "open-workspace",
        }
    }
}

/// One ordered, non-destructive step of an import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportStep {
    pub action: StepAction,
    pub detail: String,
}

/// The result of planning an import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportPlan {
    pub kind: ProjectKind,
    /// `rootProject.name` when the settings file declares it.
    pub root_name: Option<String>,
    pub modules: Vec<Module>,
    pub sdk: Option<String>,
    pub warnings: Vec<Warning>,
    pub steps: Vec<ImportStep>,
}

impl ImportPlan {
    /// Module by its Gradle path.
    pub fn module(&self, name: &str) -> Option<&Module> {
        self.modules.iter().find(|module| module.name == name)
    }

    /// Modules whose content root exists.
    pub fn editable_modules(&self) -> Vec<&Module> {
        self.modules.iter().filter(|module| module.editable).collect()
    }

    pub fn has_warnings(&self) -> bool {
        !self.warnings.is_empty()
    }

    /// Human-readable rendering of the plan; one line per module, SDK and
    /// warning. Deterministic for a given plan.
    pub fn summary(&self) -> String {
        let mut lines = Vec::new();
        match &self.root_name {
            Some(name) => lines.push(format!("{} \"{}\"", self.kind.label(), name)),
            None => lines.push(self.kind.label().to_string()),
        }
        for module in &self.modules {
            lines.push(format!(
                "  {} -> {} ({} source root(s){})",
                module.name,
                dir_label(&module.dir),
                module.source_roots.len(),
                if module.editable { "" } else { ", missing" }
            ));
        }
        if let Some(sdk) = &self.sdk {
            lines.push(format!("  sdk: {sdk}"));
        }
        for warning in &self.warnings {
            lines.push(format!(
                "  warning {}: {}",
                warning.code.label(),
                warning.message
            ));
        }
        lines.join("\n")
    }
}

/// A snapshot of a checkout: relative file paths plus the text of markers.
///
/// See the module documentation for the accepted path format. Ordering is by
/// path, so iteration and summaries are deterministic.
#[derive(Debug, Clone, Default)]
pub struct Checkout {
    entries: BTreeMap<String, Option<String>>,
}

impl Checkout {
    pub fn new() -> Self {
        Checkout::default()
    }

    /// Record a file with no captured text.
    ///
    /// Returns false when the path is absolute, escapes the root or is empty.
    pub fn add_file(&mut self, path: &str) -> bool {
        let Some(path) = clean_relative(path) else {
            return false;
        };
        if path.is_empty() {
            return false;
        }
        self.entries.entry(path).or_insert(None);
        true
    }

    /// Record a file together with its text content.
    ///
    /// Returns false when the path is absolute, escapes the root or is empty.
    pub fn add_text_file(&mut self, path: &str, text: &str) -> bool {
        let Some(path) = clean_relative(path) else {
            return false;
        };
        if path.is_empty() {
            return false;
        }
        self.entries.insert(path, Some(text.to_string()));
        true
    }

    /// True when exactly this file path was recorded.
    pub fn contains(&self, path: &str) -> bool {
        match clean_relative(path) {
            Some(path) => self.entries.contains_key(&path),
            None => false,
        }
    }

    /// Captured text of a recorded file, if any.
    pub fn text(&self, path: &str) -> Option<&str> {
        let path = clean_relative(path)?;
        self.entries.get(&path).and_then(|text| text.as_deref())
    }

    /// True when any recorded file lives at or below `dir`.
    ///
    /// Matching is on whole path segments, so `app` matches
    /// `app/src/Main.kt` but not `application/x.txt`. The root (`""`) always
    /// exists.
    pub fn has_dir(&self, dir: &str) -> bool {
        let Some(dir) = clean_relative(dir) else {
            return false;
        };
        if dir.is_empty() {
            return true;
        }
        let prefix = format!("{dir}/");
        self.entries
            .keys()
            .any(|path| path == &dir || path.starts_with(&prefix))
    }

    /// Every recorded path, sorted.
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.entries.keys().map(|path| path.as_str())
    }

    /// Walk a real directory into a checkout snapshot.
    ///
    /// Skips [`SKIP_DIRS`], symlinks and anything deeper than
    /// [`MAX_SCAN_DEPTH`], records at most [`MAX_SCAN_FILES`] files and keeps
    /// the text of [`MARKER_FILES`] (lossily decoded, at most
    /// [`MAX_TEXT_BYTES`] each). Unreadable subdirectories and files are
    /// skipped; only an unreadable root is an error.
    pub fn scan(root: &Path) -> io::Result<Self> {
        let mut checkout = Checkout::new();
        let mut remaining = MAX_SCAN_FILES;
        scan_dir(root, "", 0, &mut checkout, &mut remaining)?;
        Ok(checkout)
    }
}

/// Recursive half of [`Checkout::scan`].
fn scan_dir(
    root: &Path,
    relative: &str,
    depth: usize,
    checkout: &mut Checkout,
    remaining: &mut usize,
) -> io::Result<()> {
    if depth > MAX_SCAN_DEPTH || *remaining == 0 {
        return Ok(());
    }
    let directory = if relative.is_empty() {
        root.to_path_buf()
    } else {
        root.join(relative)
    };
    let entries = if depth == 0 {
        fs::read_dir(&directory)?
    } else {
        match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(_) => return Ok(()),
        }
    };
    for entry in entries.flatten() {
        if *remaining == 0 {
            break;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let file_name = entry.file_name();
        let name = file_name.to_string_lossy();
        let child = if relative.is_empty() {
            name.to_string()
        } else {
            format!("{relative}/{name}")
        };
        if file_type.is_dir() {
            if SKIP_DIRS.contains(&name.as_ref()) {
                continue;
            }
            scan_dir(root, &child, depth + 1, checkout, remaining)?;
        } else if file_type.is_file() {
            *remaining = remaining.saturating_sub(1);
            if MARKER_FILES.contains(&name.as_ref()) {
                match fs::read(entry.path()) {
                    Ok(bytes) => {
                        let end = bytes.len().min(MAX_TEXT_BYTES);
                        let text = String::from_utf8_lossy(&bytes[..end]);
                        checkout.add_text_file(&child, &text);
                    }
                    Err(_) => {
                        checkout.add_file(&child);
                    }
                }
            } else {
                checkout.add_file(&child);
            }
        }
        // Symlinks and special files are skipped: following them could loop.
    }
    Ok(())
}

/// Detect the project type from marker files.
///
/// Gradle wins over every other marker because an Android Gradle project also
/// contains a manifest. An APK at the root wins over a plain manifest tree.
pub fn detect_kind(checkout: &Checkout) -> ProjectKind {
    if checkout.contains("settings.gradle.kts") || checkout.contains("build.gradle.kts") {
        return ProjectKind::GradleKotlinDsl;
    }
    if checkout.contains("settings.gradle") || checkout.contains("build.gradle") {
        return ProjectKind::GradleGroovy;
    }
    if checkout.contains("pom.xml") {
        return ProjectKind::Maven;
    }
    if checkout.contains(".project") || checkout.contains(".classpath") {
        return ProjectKind::Eclipse;
    }
    if checkout
        .paths()
        .any(|path| !path.contains('/') && path.ends_with(".apk"))
    {
        return ProjectKind::Apk;
    }
    if checkout.paths().any(is_manifest) {
        return ProjectKind::PlainAndroid;
    }
    ProjectKind::Unknown
}

/// True for a manifest path at any depth.
fn is_manifest(path: &str) -> bool {
    path == "AndroidManifest.xml" || path.ends_with("/AndroidManifest.xml")
}

/// Parse the `include` calls of a settings file.
///
/// See the module documentation for the accepted syntax. Comments are
/// ignored, malformed calls yield whatever arguments could be read, and an
/// unterminated string simply ends the call - the parser never panics.
pub fn parse_includes(settings: &str) -> Vec<Include> {
    let cleaned = strip_comments(settings);
    let overrides = project_dir_overrides(&cleaned);
    let mut includes = Vec::new();
    for start in keyword_positions(&cleaned, "include") {
        if cleaned[..start]
            .chars()
            .next_back()
            .map_or(false, is_ident)
        {
            continue;
        }
        let after = start + "include".len();
        if cleaned[after..].chars().next().map_or(false, is_ident) {
            // includeBuild / includeAll are different Gradle calls.
            continue;
        }
        let next = skip_whitespace(&cleaned, after);
        let Some(first) = cleaned[next..].chars().next() else {
            continue;
        };
        if first != '(' && first != '"' && first != '\'' {
            // A variable assignment (`include = ...`) or a non-literal call.
            continue;
        }
        let line = cleaned[..start].matches('\n').count() + 1;
        for raw in include_arguments(&cleaned, after) {
            let Some(name) = include_name(&raw) else {
                continue;
            };
            let dir_override = overrides
                .iter()
                .rev()
                .find(|(project, _)| *project == name)
                .map(|(_, dir)| dir.clone());
            includes.push(Include {
                name,
                dir_override,
                line,
            });
        }
    }
    includes
}

/// Normalize a Gradle project path from an `include` argument.
///
/// `app` and `:app` both mean the module `:app`; repeated separators are
/// collapsed and an argument with no real segment (empty or just `:`) is
/// rejected.
pub fn include_name(raw: &str) -> Option<String> {
    let segments: Vec<&str> = raw
        .split(':')
        .map(str::trim)
        .filter(|segment| !segment.is_empty())
        .collect();
    if segments.is_empty() {
        None
    } else {
        Some(format!(":{}", segments.join(":")))
    }
}

/// Directory of a Gradle project path: `:shared:core` is `shared/core`.
///
/// The root project `:` maps to the empty string.
pub fn module_dir(name: &str) -> String {
    name.split(':')
        .filter(|segment| !segment.is_empty())
        .collect::<Vec<_>>()
        .join("/")
}

/// Join `written` under `base` and resolve `.`/`..`, both `/`-separated.
///
/// Returns None when the result would leave the checkout: an absolute path
/// (`/x`, `C:/x` or `C:x`) or a `..` that climbs above the root. Used for
/// `projectDir` overrides so an import can never relocate a module outside
/// the project it is importing.
pub fn resolve_dir(base: &str, written: &str) -> Option<String> {
    let written = written.replace('\\', "/");
    if written.starts_with('/') || has_drive(&written) {
        return None;
    }
    let base = clean_relative(base)?;
    if base.is_empty() {
        clean_relative(&written)
    } else {
        clean_relative(&format!("{base}/{written}"))
    }
}

/// `rootProject.name` from a settings file, if declared.
pub fn root_project_name(settings: &str) -> Option<String> {
    let cleaned = strip_comments(settings);
    for start in keyword_positions(&cleaned, "rootProject") {
        if cleaned[..start]
            .chars()
            .next_back()
            .map_or(false, is_ident)
        {
            continue;
        }
        let mut cursor = skip_whitespace(&cleaned, start + "rootProject".len());
        if !cleaned[cursor..].starts_with('.') {
            continue;
        }
        cursor = skip_whitespace(&cleaned, cursor + 1);
        if !cleaned[cursor..].starts_with("name") {
            continue;
        }
        cursor = skip_whitespace(&cleaned, cursor + "name".len());
        if cleaned[cursor..].starts_with('=') {
            cursor = skip_whitespace(&cleaned, cursor + 1);
        }
        if let Some((value, _)) = read_string(&cleaned, cursor) {
            if !value.is_empty() {
                return Some(value);
            }
        }
    }
    None
}

/// Android SDK directory: `sdk.dir` from `local.properties`, else the
/// environment value. Separators are normalized to `/`.
pub fn sdk_dir(checkout: &Checkout, env_sdk: Option<&str>) -> Option<String> {
    if let Some(text) = checkout.text("local.properties") {
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with('!') {
                continue;
            }
            if let Some((key, value)) = line.split_once('=') {
                if key.trim() == "sdk.dir" {
                    let value = unescape_property(value.trim());
                    if !value.is_empty() {
                        return Some(normalize_separators(&value));
                    }
                }
            }
        }
    }
    env_sdk
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(normalize_separators)
}

/// Plan an import of `checkout`.
///
/// `env_sdk` is the Android SDK location from the environment, used when
/// `local.properties` does not name one. The resulting plan never contains a
/// step that moves, renames or deletes a file.
pub fn plan(checkout: &Checkout, env_sdk: Option<&str>) -> ImportPlan {
    let kind = detect_kind(checkout);
    let mut warnings = Vec::new();
    let mut modules: Vec<Module> = Vec::new();
    let mut steps: Vec<ImportStep> = Vec::new();
    let mut root_name = None;

    if checkout.paths().next().is_none() {
        warnings.push(Warning::new(
            WarningCode::EmptyCheckout,
            None,
            "the checkout has no files",
        ));
    }

    steps.push(ImportStep {
        action: StepAction::Detect,
        detail: format!("detected {}", kind.label()),
    });

    match kind {
        ProjectKind::GradleKotlinDsl | ProjectKind::GradleGroovy => {
            let settings_path = if checkout.contains("settings.gradle.kts") {
                Some("settings.gradle.kts")
            } else if checkout.contains("settings.gradle") {
                Some("settings.gradle")
            } else {
                None
            };
            let settings = settings_path
                .and_then(|path| checkout.text(path))
                .unwrap_or("");
            root_name = root_project_name(settings);
            if settings_path.is_none() {
                warnings.push(Warning::new(
                    WarningCode::NoSettingsFile,
                    None,
                    "no settings.gradle(.kts); the root project is imported on its own",
                ));
            }
            let mut seen: BTreeSet<String> = BTreeSet::new();
            for include in parse_includes(settings) {
                if !seen.insert(include.name.clone()) {
                    warnings.push(Warning::new(
                        WarningCode::DuplicateInclude,
                        Some(include.name.clone()),
                        format!("{} is included more than once", include.name),
                    ));
                    continue;
                }
                let written = include
                    .dir_override
                    .clone()
                    .unwrap_or_else(|| module_dir(&include.name));
                let dir = match resolve_dir("", &written) {
                    Some(dir) => dir,
                    None => {
                        let fallback = module_dir(&include.name);
                        warnings.push(Warning::new(
                            WarningCode::ProjectDirOutsideRoot,
                            Some(written.clone()),
                            format!(
                                "{} points outside the checkout; using {}",
                                written,
                                dir_label(&fallback)
                            ),
                        ));
                        fallback
                    }
                };
                if !dir.is_empty() && !checkout.has_dir(&dir) {
                    warnings.push(Warning::new(
                        WarningCode::MissingModuleDir,
                        Some(dir.clone()),
                        format!(
                            "module {} directory {} is missing",
                            include.name,
                            dir_label(&dir)
                        ),
                    ));
                }
                modules.push(build_module(checkout, &include.name, &dir));
            }
            if modules.is_empty() && has_android_content(checkout, "") {
                modules.push(build_module(checkout, ":", ""));
            }
            if modules.is_empty() {
                warnings.push(Warning::new(
                    WarningCode::NoModules,
                    None,
                    "no Gradle modules were found",
                ));
            }
            for dir in unlisted_android_modules(checkout, &modules) {
                warnings.push(Warning::new(
                    WarningCode::UnlistedAndroidModule,
                    Some(dir.clone()),
                    format!(
                        "{} has Android sources but is not included by settings.gradle",
                        dir
                    ),
                ));
            }
        }
        ProjectKind::Maven | ProjectKind::Eclipse | ProjectKind::PlainAndroid => {
            let mut dirs: Vec<String> = Vec::new();
            for path in checkout.paths().filter(|path| is_manifest(path)) {
                let parent = path.rsplit_once('/').map_or("", |(parent, _)| parent);
                let dir = parent.strip_suffix("/src/main").unwrap_or(parent);
                if !dirs.iter().any(|known| known == dir) {
                    dirs.push(dir.to_string());
                }
            }
            if dirs.is_empty() {
                dirs.push(String::new());
            }
            dirs.sort();
            for dir in dirs {
                let name = if dir.is_empty() {
                    ":".to_string()
                } else {
                    format!(":{}", dir.replace('/', ":"))
                };
                modules.push(build_module(checkout, &name, &dir));
            }
        }
        ProjectKind::Apk => {
            steps.push(ImportStep {
                action: StepAction::ImportBuild,
                detail: "import the APK as a binary project".to_string(),
            });
        }
        ProjectKind::Unknown => {
            warnings.push(Warning::new(
                WarningCode::UnknownProject,
                None,
                "no Gradle, Maven, Eclipse, APK or Android marker was found",
            ));
        }
    }

    for module in &modules {
        steps.push(ImportStep {
            action: StepAction::RegisterContentRoot,
            detail: format!("register content root {}", dir_label(&module.dir)),
        });
        for root in &module.source_roots {
            steps.push(ImportStep {
                action: StepAction::RegisterSourceRoot,
                detail: format!("register {} at {}", root.kind.label(), root.path),
            });
        }
    }

    let sdk = if kind == ProjectKind::Apk {
        None
    } else {
        let sdk = sdk_dir(checkout, env_sdk);
        match &sdk {
            Some(path) => steps.push(ImportStep {
                action: StepAction::AttachSdk,
                detail: format!("attach Android SDK at {path}"),
            }),
            None => warnings.push(Warning::new(
                WarningCode::NoSdk,
                None,
                "no Android SDK in local.properties or the environment",
            )),
        }
        sdk
    };

    steps.push(ImportStep {
        action: StepAction::OpenWorkspace,
        detail: if kind == ProjectKind::Apk {
            "open the APK in the analyzer (no files are moved)".to_string()
        } else {
            "open the checkout in place (no files are moved)".to_string()
        },
    });

    ImportPlan {
        kind,
        root_name,
        modules,
        sdk,
        warnings,
        steps,
    }
}

/// Build a module from what exists under `dir`; nothing is invented.
fn build_module(checkout: &Checkout, name: &str, dir: &str) -> Module {
    let manifest = ["AndroidManifest.xml", "src/main/AndroidManifest.xml"]
        .iter()
        .map(|rel| at(dir, rel))
        .find(|path| checkout.contains(path));
    let mut source_roots = Vec::new();
    for (rel, kind) in SOURCE_DIRS {
        let path = at(dir, rel);
        if checkout.has_dir(&path) {
            source_roots.push(SourceRoot { kind, path });
        }
    }
    Module {
        name: name.to_string(),
        dir: dir.to_string(),
        manifest,
        source_roots,
        editable: checkout.has_dir(dir),
    }
}

/// True when `dir` looks like an Android module root.
fn has_android_content(checkout: &Checkout, dir: &str) -> bool {
    checkout.contains(&at(dir, "AndroidManifest.xml"))
        || checkout.contains(&at(dir, "src/main/AndroidManifest.xml"))
        || checkout.has_dir(&at(dir, "src"))
        || checkout.contains(&at(dir, "build.gradle"))
        || checkout.contains(&at(dir, "build.gradle.kts"))
}

/// Directories with their own build script and Android sources that no
/// `include` reached. Pure JVM composite builds (no Android content) are not
/// reported.
fn unlisted_android_modules(checkout: &Checkout, modules: &[Module]) -> Vec<String> {
    let known: Vec<&str> = modules
        .iter()
        .map(|module| module.dir.as_str())
        .filter(|dir| !dir.is_empty())
        .collect();
    let mut unlisted = Vec::new();
    for path in checkout.paths() {
        let dir = if let Some(dir) = path.strip_suffix("/build.gradle") {
            dir
        } else if let Some(dir) = path.strip_suffix("/build.gradle.kts") {
            dir
        } else {
            continue;
        };
        if dir.is_empty() || known.contains(&dir) {
            continue;
        }
        if known.iter().any(|module| dir.starts_with(&format!("{module}/"))) {
            continue;
        }
        let android = checkout.contains(&at(dir, "AndroidManifest.xml"))
            || checkout.contains(&at(dir, "src/main/AndroidManifest.xml"))
            || checkout.has_dir(&at(dir, "src/main"));
        if android && !unlisted.iter().any(|seen| seen == dir) {
            unlisted.push(dir.to_string());
        }
    }
    unlisted
}

/// `dir/rel`, or `rel` at the root.
fn at(dir: &str, rel: &str) -> String {
    if dir.is_empty() {
        rel.to_string()
    } else {
        format!("{dir}/{rel}")
    }
}

/// Human label for a content root path.
fn dir_label(dir: &str) -> &str {
    if dir.is_empty() {
        "<root>"
    } else {
        dir
    }
}

/// Relative, `/`-separated path with `.` dropped and `..` resolved.
///
/// None for an absolute path or one that escapes the root. The empty string
/// is the root itself.
fn clean_relative(path: &str) -> Option<String> {
    let path = path.replace('\\', "/");
    if path.starts_with('/') || has_drive(&path) {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    Some(parts.join("/"))
}

/// True for `C:` / `C:rest`: drive-qualified and therefore not relative.
fn has_drive(path: &str) -> bool {
    matches!(path.as_bytes(), [drive, b':', ..] if drive.is_ascii_alphabetic())
}

/// Forward slashes, no repeated or trailing separator.
fn normalize_separators(path: &str) -> String {
    let path = path.replace('\\', "/");
    let trimmed = path.trim_end_matches('/');
    let mut out = String::with_capacity(trimmed.len());
    for (index, part) in trimmed.split('/').enumerate() {
        if part.is_empty() && index > 0 {
            continue;
        }
        if index > 0 {
            out.push('/');
        }
        out.push_str(part);
    }
    if out.is_empty() {
        "/".to_string()
    } else {
        out
    }
}

/// Minimal Java-properties unescape for a path value.
///
/// A backslash makes the next character literal (`\\` and `\:` are the ones
/// that appear in `sdk.dir`); a trailing backslash is kept.
fn unescape_property(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(current) = chars.next() {
        if current == '\\' {
            match chars.next() {
                Some(next) => out.push(next),
                None => out.push('\\'),
            }
        } else {
            out.push(current);
        }
    }
    out
}

/// Identifier character, used for word boundaries around Gradle keywords.
fn is_ident(current: char) -> bool {
    current.is_alphanumeric() || current == '_'
}

/// Byte index of the first non-whitespace character at or after `start`.
fn skip_whitespace(text: &str, mut start: usize) -> usize {
    while let Some(current) = text[start..].chars().next() {
        if !current.is_whitespace() {
            break;
        }
        start += current.len_utf8();
    }
    start
}

/// Byte indexes where `keyword` occurs outside string literals.
///
/// Comments must already be stripped. Escaped quotes inside a string do not
/// end it, so a keyword that only appears inside a literal is never returned.
fn keyword_positions(text: &str, keyword: &str) -> Vec<usize> {
    let mut positions = Vec::new();
    let mut index = 0;
    let mut quote: Option<char> = None;
    while index < text.len() {
        let current = text[index..].chars().next().unwrap_or('\0');
        if let Some(delimiter) = quote {
            if current == '\\' {
                index += current.len_utf8();
                if let Some(escaped) = text[index..].chars().next() {
                    index += escaped.len_utf8();
                }
                continue;
            }
            if current == delimiter {
                quote = None;
            }
            index += current.len_utf8();
            continue;
        }
        if current == '"' || current == '\'' {
            quote = Some(current);
            index += current.len_utf8();
            continue;
        }
        if text[index..].starts_with(keyword) {
            positions.push(index);
            index += keyword.len();
            continue;
        }
        index += current.len_utf8();
    }
    positions
}

/// Remove `//` and `/* ... */` comments, preserving strings and newlines.
///
/// Newlines survive even inside block comments so line numbers in the result
/// still address the original settings text.
fn strip_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut quote: Option<char> = None;
    while let Some(current) = chars.next() {
        if let Some(delimiter) = quote {
            out.push(current);
            if current == '\\' {
                if let Some(escaped) = chars.next() {
                    out.push(escaped);
                }
            } else if current == delimiter {
                quote = None;
            }
            continue;
        }
        match current {
            '"' | '\'' => {
                quote = Some(current);
                out.push(current);
            }
            '/' if chars.peek() == Some(&'/') => {
                chars.next();
                out.push_str("  ");
                for comment in chars.by_ref() {
                    if comment == '\n' {
                        out.push('\n');
                        break;
                    }
                    out.push(' ');
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                out.push_str("  ");
                let mut after_star = false;
                for comment in chars.by_ref() {
                    if after_star && comment == '/' {
                        out.push_str("  ");
                        break;
                    }
                    if comment == '\n' {
                        out.push('\n');
                    } else {
                        out.push(' ');
                    }
                    after_star = comment == '*';
                }
            }
            _ => out.push(current),
        }
    }
    out
}

/// Read one quoted string starting at `start` (which must be the quote).
///
/// Returns the unescaped value and the byte index after the closing quote.
/// None when there is no string or it is unterminated.
fn read_string(text: &str, start: usize) -> Option<(String, usize)> {
    let quote = text[start..].chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let mut value = String::new();
    let mut chars = text[start + 1..].char_indices();
    while let Some((offset, current)) = chars.next() {
        if current == '\\' {
            match chars.next() {
                Some((_, '\\')) => value.push('\\'),
                Some((_, escaped @ ('"' | '\''))) => value.push(escaped),
                Some((_, 'n')) => value.push('\n'),
                Some((_, 't')) => value.push('\t'),
                Some((_, other)) => {
                    value.push('\\');
                    value.push(other);
                }
                None => value.push('\\'),
            }
            continue;
        }
        if current == quote {
            let end = start + 1 + offset + current.len_utf8();
            return Some((value, end));
        }
        value.push(current);
    }
    None
}

/// String arguments of an `include` call, after the keyword.
///
/// Handles both `include(":a", ":b")` and `include ':a', ':b'`. Stops at the
/// first token that is not a string after a comma (a variable, a closing
/// parenthesis, a newline), so a variable argument never becomes a module.
fn include_arguments(text: &str, start: usize) -> Vec<String> {
    let mut names = Vec::new();
    let mut index = skip_whitespace(text, start);
    if text[index..].starts_with('(') {
        index = skip_whitespace(text, index + 1);
    }
    while let Some((name, after)) = read_string(text, index) {
        names.push(name);
        index = skip_whitespace(text, after);
        if text[index..].starts_with(',') {
            index = skip_whitespace(text, index + 1);
        } else {
            break;
        }
    }
    names
}

/// `projectDir` assignments as `(normalized project name, directory)`.
///
/// Understands the chained form `project(":x").projectDir = file("dir")` and
/// the block form `project(":x") { projectDir = file("dir") }`, plus any
/// expression after `=` whose first string literal is the directory
/// (`new File(rootDir, "dir")`). Later assignments for the same project win,
/// matching Gradle.
fn project_dir_overrides(text: &str) -> Vec<(String, String)> {
    let mut overrides = Vec::new();
    for start in keyword_positions(text, "project") {
        if text[..start].chars().next_back().map_or(false, is_ident) {
            continue;
        }
        let after = start + "project".len();
        if text[after..].chars().next().map_or(false, is_ident) {
            // projectDir or another longer identifier.
            continue;
        }
        let open = skip_whitespace(text, after);
        if !text[open..].starts_with('(') {
            continue;
        }
        let mut cursor = skip_whitespace(text, open + 1);
        let Some((raw_name, after_name)) = read_string(text, cursor) else {
            continue;
        };
        cursor = skip_whitespace(text, after_name);
        if !text[cursor..].starts_with(')') {
            continue;
        }
        cursor = skip_whitespace(text, cursor + 1);
        let scope_end = if text[cursor..].starts_with('{') {
            matching_brace(text, cursor).unwrap_or(text.len())
        } else {
            text[cursor..]
                .find('\n')
                .map_or(text.len(), |offset| cursor + offset)
        };
        let scope = &text[cursor..scope_end];
        let positions = keyword_positions(scope, "projectDir");
        let Some(position) = positions.first().copied() else {
            continue;
        };
        if scope[..position].chars().next_back().map_or(false, is_ident) {
            continue;
        }
        let after_key = position + "projectDir".len();
        if scope[after_key..]
            .chars()
            .next()
            .map_or(false, is_ident)
        {
            continue;
        }
        let Some(equals) = scope[after_key..].find('=') else {
            continue;
        };
        let value_from = after_key + equals + 1;
        let Some(quote) = scope[value_from..].find(|c| c == '"' || c == '\'') else {
            continue;
        };
        if let Some((dir, _)) = read_string(scope, value_from + quote) {
            if let Some(name) = include_name(&raw_name) {
                overrides.push((name, dir.replace('\\', "/")));
            }
        }
    }
    overrides
}

/// Byte index of the `}` closing the `{` at `open`, string-aware.
fn matching_brace(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut index = open;
    while index < text.len() {
        let current = text[index..].chars().next()?;
        if current == '"' || current == '\'' {
            let (_, after) = read_string(text, index)?;
            index = after;
            continue;
        }
        match current {
            '{' => depth += 1,
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
        index += current.len_utf8();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    /// A realistic Kotlin-DSL Android checkout with two modules.
    fn android_checkout() -> Checkout {
        let mut checkout = Checkout::new();
        checkout.add_text_file(
            "settings.gradle.kts",
            concat!(
                "pluginManagement {\n",
                "    repositories { google(); mavenCentral() }\n",
                "}\n",
                "rootProject.name = \"Demo App\"\n",
                "include(\":app\", \":shared:core\")\n",
                "project(\":shared:core\").projectDir = file(\"libs/core\")\n",
                "includeBuild(\"build-logic\")\n",
            ),
        );
        checkout.add_file("build.gradle.kts");
        checkout.add_file("gradlew");
        checkout.add_file("app/build.gradle.kts");
        checkout.add_file("app/src/main/AndroidManifest.xml");
        checkout.add_file("app/src/main/java/com/example/MainActivity.kt");
        checkout.add_file("app/src/main/kotlin/com/example/Util.kt");
        checkout.add_file("app/src/main/res/values/strings.xml");
        checkout.add_file("app/src/test/java/com/example/UtilTest.kt");
        checkout.add_file("build-logic/build.gradle.kts");
        checkout.add_file("libs/core/build.gradle.kts");
        checkout.add_file("libs/core/src/main/AndroidManifest.xml");
        checkout.add_file("libs/core/src/main/java/com/example/core/Core.kt");
        checkout.add_text_file(
            "local.properties",
            "sdk.dir=C\\:\\\\Users\\\\me\\\\AppData\\\\Local\\\\Android\\\\Sdk\n",
        );
        checkout
    }

    fn warning_codes(plan: &ImportPlan) -> Vec<WarningCode> {
        plan.warnings.iter().map(|warning| warning.code).collect()
    }

    #[test]
    fn add_file_normalizes_separators_and_dot_segments() {
        let mut checkout = Checkout::new();
        assert!(checkout.add_file("app\\src\\main\\AndroidManifest.xml"));
        assert!(checkout.contains("app/src/main/AndroidManifest.xml"));
        assert!(checkout.add_file("app/./src/main/../main/res/values.xml"));
        assert!(checkout.contains("app/src/main/res/values.xml"));
    }

    #[test]
    fn add_file_rejects_absolute_and_escaping_paths() {
        let mut checkout = Checkout::new();
        assert!(!checkout.add_file("/absolute.txt"));
        assert!(!checkout.add_file("C:\\Users\\me\\file.txt"));
        assert!(!checkout.add_file("C:relative.txt"));
        assert!(!checkout.add_file("../outside.txt"));
        assert!(!checkout.add_file("app/../../outside.txt"));
        assert!(!checkout.add_file(""));
        assert!(checkout.paths().next().is_none());
    }

    #[test]
    fn has_dir_uses_segment_boundaries() {
        let mut checkout = Checkout::new();
        checkout.add_file("app/src/main/java/A.kt");
        assert!(checkout.has_dir(""));
        assert!(checkout.has_dir("app"));
        assert!(checkout.has_dir("app/src"));
        assert!(checkout.has_dir("app/src/main/java"));
        assert!(checkout.has_dir("app\\src"));
        assert!(!checkout.has_dir("ap"));
        assert!(!checkout.has_dir("app/src/main/jav"));
    }

    #[test]
    fn text_returns_captured_content() {
        let mut checkout = Checkout::new();
        checkout.add_text_file("settings.gradle", "include ':app'\n");
        checkout.add_file("gradlew");
        assert_eq!(checkout.text("settings.gradle"), Some("include ':app'\n"));
        assert_eq!(checkout.text("gradlew"), None);
        assert_eq!(checkout.text("missing.txt"), None);
    }

    #[test]
    fn scan_reads_markers_and_skips_build_dirs() {
        let unique = format!(
            "projectimport_scan_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let root = std::env::temp_dir().join(unique);
        fs::create_dir_all(root.join("app/src/main")).unwrap();
        fs::create_dir_all(root.join("build")).unwrap();
        fs::create_dir_all(root.join(".git")).unwrap();
        fs::write(root.join("settings.gradle.kts"), "include(\":app\")\n").unwrap();
        fs::write(root.join("app/src/main/AndroidManifest.xml"), "<manifest/>").unwrap();
        fs::write(root.join("build/ignored.txt"), "x").unwrap();
        fs::write(root.join(".git/config"), "x").unwrap();

        let checkout = Checkout::scan(&root).unwrap();
        assert!(checkout.contains("settings.gradle.kts"));
        assert!(checkout.contains("app/src/main/AndroidManifest.xml"));
        assert!(!checkout.contains("build/ignored.txt"));
        assert!(!checkout.contains(".git/config"));
        assert_eq!(
            checkout.text("settings.gradle.kts"),
            Some("include(\":app\")\n")
        );
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn parses_kotlin_dsl_includes() {
        let includes = parse_includes("include(\":app\", \":lib\")\ninclude(\":feature\")\n");
        let names: Vec<&str> = includes.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, vec![":app", ":lib", ":feature"]);
        assert_eq!(includes[0].line, 1);
        assert_eq!(includes[2].line, 2);
        assert!(includes.iter().all(|i| i.dir_override.is_none()));
    }

    #[test]
    fn parses_groovy_includes() {
        let includes = parse_includes("include ':app', ':shared:core'\ninclude ':feature'\n");
        let names: Vec<&str> = includes.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, vec![":app", ":shared:core", ":feature"]);
        // A bare name is the same as a colon-prefixed one.
        let bare = parse_includes("include 'app'\n");
        assert_eq!(bare[0].name, ":app");
    }

    #[test]
    fn parses_multiline_groovy_include() {
        let text = "include ':app',\n        ':lib',\n        ':core'\napply plugin: 'x'\n";
        let includes = parse_includes(text);
        let names: Vec<&str> = includes.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, vec![":app", ":lib", ":core"]);
        assert_eq!(includes[0].line, 1);
    }

    #[test]
    fn ignores_include_build() {
        let includes = parse_includes("includeBuild('build-logic')\ninclude ':app'\n");
        assert_eq!(includes.len(), 1);
        assert_eq!(includes[0].name, ":app");
    }

    #[test]
    fn ignores_commented_includes() {
        let text = concat!(
            "// include ':old'\n",
            "/* include ':gone'\n",
            "   include ':also-gone' */\n",
            "include ':kept' // trailing include ':no'\n",
        );
        let includes = parse_includes(text);
        assert_eq!(includes.len(), 1);
        assert_eq!(includes[0].name, ":kept");
        assert_eq!(includes[0].line, 4);
    }

    #[test]
    fn unclosed_string_is_tolerated() {
        assert!(parse_includes("include(\":app").is_empty());
        assert!(parse_includes("include(':app").is_empty());
        assert_eq!(root_project_name("rootProject.name = \"Demo"), None);
    }

    #[test]
    fn project_dir_override_same_line() {
        let text = "include ':lib'\nproject(':lib').projectDir = file('libs/lib')\n";
        let includes = parse_includes(text);
        assert_eq!(includes.len(), 1);
        assert_eq!(includes[0].dir_override.as_deref(), Some("libs/lib"));
    }

    #[test]
    fn project_dir_override_block_and_expression() {
        let block = "include(\":a\")\nproject(\":a\") {\n    projectDir = file(\"custom/a\")\n}\n";
        assert_eq!(
            parse_includes(block)[0].dir_override.as_deref(),
            Some("custom/a")
        );
        let expression =
            "include ':b'\nproject(':b').projectDir = new File(rootDir, 'custom/b')\n";
        assert_eq!(
            parse_includes(expression)[0].dir_override.as_deref(),
            Some("custom/b")
        );
    }

    #[test]
    fn project_dir_backslashes_are_normalized() {
        let text = "include ':c'\nproject(':c').projectDir = file('libs\\\\c')\n";
        assert_eq!(parse_includes(text)[0].dir_override.as_deref(), Some("libs/c"));
    }

    #[test]
    fn malformed_settings_never_panic() {
        let samples = [
            "",
            "include",
            "include(",
            "include(\"",
            "include(':a',, ':b')",
            "project(",
            "project(':x').projectDir =",
            "project(':x') { projectDir = file(",
            "/* unterminated",
            "\u{feff}include(\":app\")\r\n",
            "include(\":\u{1F600}\")",
            "rootProject.name =",
            "}}} include {{{",
        ];
        for sample in samples {
            let _ = parse_includes(sample);
            let _ = root_project_name(sample);
            let mut checkout = Checkout::new();
            checkout.add_text_file("settings.gradle", sample);
            checkout.add_file("weird/AndroidManifest.xml");
            let _ = plan(&checkout, None);
        }
    }

    #[test]
    fn module_dir_and_include_name_agree() {
        assert_eq!(module_dir(":shared:core"), "shared/core");
        assert_eq!(module_dir(":app"), "app");
        assert_eq!(module_dir(":"), "");
        assert_eq!(include_name("app").as_deref(), Some(":app"));
        assert_eq!(include_name(":shared:core").as_deref(), Some(":shared:core"));
        assert_eq!(include_name(""), None);
        assert_eq!(include_name("::"), None);
    }

    #[test]
    fn resolve_dir_stays_inside_root() {
        assert_eq!(resolve_dir("", "app"), Some("app".to_string()));
        assert_eq!(resolve_dir("app", "../lib"), Some("lib".to_string()));
        assert_eq!(resolve_dir("app", "lib/./x"), Some("app/lib/x".to_string()));
        assert_eq!(resolve_dir("app/sub", "..\\lib"), Some("app/lib".to_string()));
        assert_eq!(resolve_dir("app", "..\\..\\lib"), None);
        assert_eq!(resolve_dir("", "../outside"), None);
        assert_eq!(resolve_dir("", "C:/outside"), None);
        assert_eq!(resolve_dir("", "/outside"), None);
    }

    #[test]
    fn imports_gradle_project_in_place() {
        let checkout = android_checkout();
        let plan = plan(&checkout, None);
        assert_eq!(plan.kind, ProjectKind::GradleKotlinDsl);
        assert_eq!(plan.root_name.as_deref(), Some("Demo App"));
        assert_eq!(plan.modules.len(), 2);
        let app = plan.module(":app").unwrap();
        assert_eq!(app.dir, "app");
        assert_eq!(
            app.manifest.as_deref(),
            Some("app/src/main/AndroidManifest.xml")
        );
        let kinds: Vec<SourceKind> = app.source_roots.iter().map(|r| r.kind).collect();
        assert_eq!(
            kinds,
            vec![
                SourceKind::MainJava,
                SourceKind::MainKotlin,
                SourceKind::MainResources,
                SourceKind::UnitTestJava
            ]
        );
        assert!(app.editable);
        let core = plan.module(":shared:core").unwrap();
        assert_eq!(core.dir, "libs/core");
        assert!(core.editable);
        assert_eq!(
            plan.sdk.as_deref(),
            Some("C:/Users/me/AppData/Local/Android/Sdk")
        );
        assert!(!plan.has_warnings(), "{:?}", plan.warnings);
        assert_eq!(plan.steps.first().unwrap().action, StepAction::Detect);
        assert!(plan
            .steps
            .iter()
            .any(|step| step.action == StepAction::RegisterSourceRoot));
        let last = plan.steps.last().unwrap();
        assert_eq!(last.action, StepAction::OpenWorkspace);
        assert!(last.detail.contains("no files are moved"));
    }

    #[test]
    fn missing_module_dir_is_warned() {
        let mut checkout = Checkout::new();
        checkout.add_text_file("settings.gradle", "include ':app', ':ghost'\n");
        checkout.add_file("app/src/main/AndroidManifest.xml");
        let plan = plan(&checkout, Some("C:/Sdk"));
        assert_eq!(warning_codes(&plan), vec![WarningCode::MissingModuleDir]);
        let ghost = plan.module(":ghost").unwrap();
        assert_eq!(ghost.dir, "ghost");
        assert!(!ghost.editable);
        assert_eq!(plan.editable_modules().len(), 1);
    }

    #[test]
    fn unlisted_android_module_is_warned() {
        let mut checkout = Checkout::new();
        checkout.add_text_file("settings.gradle", "include ':app'\n");
        checkout.add_file("app/src/main/AndroidManifest.xml");
        checkout.add_file("feature/build.gradle");
        checkout.add_file("feature/src/main/AndroidManifest.xml");
        // A composite build with no Android content must not be reported.
        checkout.add_file("build-logic/build.gradle.kts");
        let plan = plan(&checkout, Some("C:/Sdk"));
        assert_eq!(
            warning_codes(&plan),
            vec![WarningCode::UnlistedAndroidModule]
        );
        assert_eq!(plan.warnings[0].path.as_deref(), Some("feature"));
    }

    #[test]
    fn project_dir_outside_root_falls_back() {
        let mut checkout = Checkout::new();
        checkout.add_text_file(
            "settings.gradle",
            "include ':lib'\nproject(':lib').projectDir = file('../shared')\n",
        );
        checkout.add_file("lib/src/main/AndroidManifest.xml");
        let plan = plan(&checkout, Some("C:/Sdk"));
        assert_eq!(
            warning_codes(&plan),
            vec![WarningCode::ProjectDirOutsideRoot]
        );
        assert_eq!(plan.module(":lib").unwrap().dir, "lib");
    }

    #[test]
    fn plain_android_tree_discovers_manifest_modules() {
        let mut checkout = Checkout::new();
        checkout.add_file("app/AndroidManifest.xml");
        checkout.add_file("app/src/main/java/A.java");
        checkout.add_file("wear/src/main/AndroidManifest.xml");
        checkout.add_file("wear/src/main/res/values.xml");
        let plan = plan(&checkout, Some("C:/Sdk"));
        assert_eq!(plan.kind, ProjectKind::PlainAndroid);
        let names: Vec<&str> = plan.modules.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, vec![":app", ":wear"]);
        assert_eq!(plan.module(":wear").unwrap().dir, "wear");
    }

    #[test]
    fn apk_checkout_is_an_apk_import() {
        let mut checkout = Checkout::new();
        checkout.add_file("demo.apk");
        let plan = plan(&checkout, None);
        assert_eq!(plan.kind, ProjectKind::Apk);
        assert!(plan.modules.is_empty());
        assert!(plan
            .steps
            .iter()
            .any(|step| step.action == StepAction::ImportBuild));
        // An APK import needs no SDK and must not warn about one.
        assert!(!warning_codes(&plan).contains(&WarningCode::NoSdk));
        assert_eq!(plan.sdk, None);
    }

    #[test]
    fn maven_and_eclipse_markers_detect_kind() {
        let mut maven = Checkout::new();
        maven.add_file("pom.xml");
        maven.add_file("app/src/main/AndroidManifest.xml");
        assert_eq!(detect_kind(&maven), ProjectKind::Maven);
        assert_eq!(plan(&maven, Some("C:/Sdk")).kind, ProjectKind::Maven);

        let mut eclipse = Checkout::new();
        eclipse.add_file(".project");
        eclipse.add_file(".classpath");
        assert_eq!(detect_kind(&eclipse), ProjectKind::Eclipse);

        // Gradle wins over the manifest and Maven markers around it.
        let mut gradle = Checkout::new();
        gradle.add_file("settings.gradle.kts");
        gradle.add_file("pom.xml");
        gradle.add_file("AndroidManifest.xml");
        assert_eq!(detect_kind(&gradle), ProjectKind::GradleKotlinDsl);
    }

    #[test]
    fn empty_checkout_is_unknown_without_panic() {
        let checkout = Checkout::new();
        let plan = plan(&checkout, None);
        assert_eq!(plan.kind, ProjectKind::Unknown);
        assert!(plan.modules.is_empty());
        assert_eq!(
            warning_codes(&plan),
            vec![
                WarningCode::EmptyCheckout,
                WarningCode::UnknownProject,
                WarningCode::NoSdk
            ]
        );
        assert_eq!(plan.steps.len(), 2);
    }

    #[test]
    fn sdk_prefers_local_properties_then_environment() {
        let mut checkout = Checkout::new();
        checkout.add_text_file(
            "local.properties",
            "# comment\nsdk.dir=C\\:\\\\Android\\\\Sdk\n",
        );
        assert_eq!(
            sdk_dir(&checkout, Some("D:/EnvSdk")).as_deref(),
            Some("C:/Android/Sdk")
        );

        let empty = Checkout::new();
        assert_eq!(sdk_dir(&empty, Some("D:\\EnvSdk\\")).as_deref(), Some("D:/EnvSdk"));
        assert_eq!(sdk_dir(&empty, None), None);
        assert_eq!(sdk_dir(&empty, Some("   ")), None);

        let plan = plan(&empty, None);
        assert!(warning_codes(&plan).contains(&WarningCode::NoSdk));
    }

    #[test]
    fn duplicate_include_is_deduplicated() {
        let mut checkout = Checkout::new();
        checkout.add_text_file("settings.gradle", "include ':app'\ninclude ':app'\n");
        checkout.add_file("app/src/main/AndroidManifest.xml");
        let plan = plan(&checkout, Some("C:/Sdk"));
        assert_eq!(plan.modules.len(), 1);
        assert_eq!(warning_codes(&plan), vec![WarningCode::DuplicateInclude]);
    }

    #[test]
    fn root_project_name_is_parsed() {
        assert_eq!(
            root_project_name("rootProject.name = \"Demo\"\n").as_deref(),
            Some("Demo")
        );
        assert_eq!(
            root_project_name("rootProject.name = 'Single'\n").as_deref(),
            Some("Single")
        );
        assert_eq!(
            root_project_name("// rootProject.name = \"Old\"\nrootProject.name = \"New\"\n")
                .as_deref(),
            Some("New")
        );
        assert_eq!(root_project_name("include ':app'\n"), None);
    }

    #[test]
    fn summary_lists_modules_and_warnings() {
        let mut checkout = Checkout::new();
        checkout.add_text_file(
            "settings.gradle.kts",
            "rootProject.name = \"Small\"\ninclude(\":app\", \":ghost\")\n",
        );
        checkout.add_file("app/src/main/AndroidManifest.xml");
        let plan = plan(&checkout, Some("C:/Sdk"));
        let summary = plan.summary();
        assert!(summary.starts_with("Gradle project (Kotlin DSL) \"Small\""), "{summary}");
        assert!(summary.contains(":app -> app (0 source root(s))"), "{summary}");
        assert!(summary.contains(":ghost -> ghost (0 source root(s), missing)"), "{summary}");
        assert!(summary.contains("sdk: C:/Sdk"), "{summary}");
        assert!(summary.contains("warning missing-module-dir:"), "{summary}");
    }

    #[test]
    fn root_module_imports_when_no_includes() {
        let mut checkout = Checkout::new();
        checkout.add_file("build.gradle");
        checkout.add_file("src/main/AndroidManifest.xml");
        checkout.add_file("src/main/java/A.java");
        let plan = plan(&checkout, Some("C:/Sdk"));
        assert_eq!(plan.modules.len(), 1);
        let root = plan.module(":").unwrap();
        assert_eq!(root.dir, "");
        assert_eq!(root.manifest.as_deref(), Some("src/main/AndroidManifest.xml"));
        assert_eq!(root.source_roots[0].path, "src/main/java");
        assert!(!warning_codes(&plan).contains(&WarningCode::NoModules));
    }

    #[test]
    fn no_settings_file_warns_but_keeps_the_root() {
        let mut checkout = Checkout::new();
        checkout.add_file("build.gradle");
        checkout.add_file("AndroidManifest.xml");
        let plan = plan(&checkout, Some("C:/Sdk"));
        assert_eq!(plan.kind, ProjectKind::GradleGroovy);
        assert!(warning_codes(&plan).contains(&WarningCode::NoSettingsFile));
        assert_eq!(plan.modules.len(), 1);
    }
}
