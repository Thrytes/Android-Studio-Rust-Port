//! Android SDK discovery and package inventory for the Device Manager.
//!
//! The SDK root is found from an explicit path or the usual environment
//! variables, then the tools the IDE shells out to are resolved inside it.
//! Every filesystem probe tolerates a missing directory: a half-installed SDK
//! is reported as "no package", never as a panic.

use std::fs;
use std::path::{Path, PathBuf};

/// SDK root plus the tools that were actually found inside it.
///
/// A tool path is `None` when the component is not installed; the Device
/// Manager disables the matching action instead of guessing a path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SdkLocation {
    pub root: PathBuf,
    pub adb: Option<PathBuf>,
    pub emulator: Option<PathBuf>,
    pub avdmanager: Option<PathBuf>,
    pub sdkmanager: Option<PathBuf>,
}

/// One installed SDK package, identified by its path relative to the SDK root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledPackage {
    pub path: String,
    pub version: Option<String>,
}

/// Locate the SDK and the tools inside it.
///
/// An explicit path is authoritative: if it is not an SDK root the call fails
/// instead of silently using a different SDK, because the user named it on
/// purpose. Without one, `ANDROID_SDK_ROOT`, `ANDROID_HOME` and
/// `%LOCALAPPDATA%\Android\Sdk` are tried in that order.
pub fn discover(explicit: Option<&Path>) -> Result<SdkLocation, String> {
    let root = resolve_root(explicit, environment_roots())?;
    Ok(location(root))
}

/// Pick the SDK root from an explicit path or the environment candidates.
fn resolve_root(
    explicit: Option<&Path>,
    candidates: Vec<(String, PathBuf)>,
) -> Result<PathBuf, String> {
    if let Some(path) = explicit {
        if looks_like_sdk(path) {
            return Ok(path.to_path_buf());
        }
        return Err(format!(
            "{} is not an Android SDK root: expected `platform-tools` or `emulator` inside it. \
             Pass the SDK root explicitly or set ANDROID_SDK_ROOT.",
            path.display()
        ));
    }

    // Keep the labels before consuming the candidates so the error can say
    // exactly what was tried.
    let tried: Vec<String> = candidates.iter().map(|(label, _)| label.clone()).collect();
    for (_, root) in candidates {
        if looks_like_sdk(&root) {
            return Ok(root);
        }
    }

    let tried = if tried.is_empty() {
        String::new()
    } else {
        format!(" (tried {})", tried.join(", "))
    };
    Err(format!(
        "could not find the Android SDK: no `platform-tools` or `emulator` directory{tried}. \
         Set ANDROID_SDK_ROOT (or ANDROID_HOME) to the SDK root, e.g. %LOCALAPPDATA%\\Android\\Sdk."
    ))
}

/// An SDK root is recognised by the components that make it usable; a random
/// directory named `Sdk` is not accepted.
fn looks_like_sdk(root: &Path) -> bool {
    root.join("platform-tools").is_dir() || root.join("emulator").is_dir()
}

/// Environment-provided SDK roots in priority order, labelled for error text.
fn environment_roots() -> Vec<(String, PathBuf)> {
    let mut roots = Vec::new();
    for var in ["ANDROID_SDK_ROOT", "ANDROID_HOME"] {
        if let Ok(value) = std::env::var(var) {
            if !value.trim().is_empty() {
                roots.push((var.to_string(), PathBuf::from(value)));
            }
        }
    }
    if let Ok(base) = std::env::var("LOCALAPPDATA") {
        if !base.trim().is_empty() {
            roots.push((
                "%LOCALAPPDATA%\\Android\\Sdk".to_string(),
                PathBuf::from(base).join("Android").join("Sdk"),
            ));
        }
    }
    roots
}

fn location(root: PathBuf) -> SdkLocation {
    let adb = existing_file(&root, &["platform-tools", "adb.exe"]);
    let emulator = existing_file(&root, &["emulator", "emulator.exe"]);
    let avdmanager = cmdline_tool(&root, "avdmanager");
    let sdkmanager = cmdline_tool(&root, "sdkmanager");
    SdkLocation {
        root,
        adb,
        emulator,
        avdmanager,
        sdkmanager,
    }
}

fn existing_file(root: &Path, parts: &[&str]) -> Option<PathBuf> {
    let mut path = root.to_path_buf();
    for part in parts {
        path.push(part);
    }
    if path.is_file() {
        Some(path)
    } else {
        None
    }
}

/// `sdkmanager`/`avdmanager` live under `cmdline-tools/<version>/bin`; `latest`
/// is the layout the SDK manager itself maintains, so it wins over old copies.
fn cmdline_tool(root: &Path, tool: &str) -> Option<PathBuf> {
    let base = root.join("cmdline-tools");
    let mut versions = subdir_names(&base);
    versions.sort_by_key(|name| (name != "latest", name.clone()));

    for version in versions {
        let bin = base.join(&version).join("bin");
        // `.bat` is what Windows ships; the extensionless wrapper keeps this
        // usable when the SDK was copied from another platform.
        for name in [format!("{tool}.bat"), tool.to_string()] {
            let candidate = bin.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Sorted child directory names; an unreadable or missing directory is empty.
fn subdir_names(directory: &Path) -> Vec<String> {
    let mut names = Vec::new();
    let Ok(entries) = fs::read_dir(directory) else {
        return names;
    };
    for entry in entries.flatten() {
        if entry.path().is_dir() {
            names.push(entry.file_name().to_string_lossy().to_string());
        }
    }
    names.sort();
    names
}

/// Inventory of installed SDK packages, sorted by path.
///
/// The scanned layouts are the ones the SDK manager installs: platforms,
/// build-tools, system images (API level / tag / ABI), platform-tools,
/// emulator and NDK side-by-sides.
pub fn installed(sdk: &Path) -> Vec<InstalledPackage> {
    let mut packages = Vec::new();

    for name in subdir_names(&sdk.join("platforms")) {
        if name.starts_with("android-") {
            push_package(&mut packages, sdk, Path::new("platforms").join(name));
        }
    }
    for name in subdir_names(&sdk.join("build-tools")) {
        push_package(&mut packages, sdk, Path::new("build-tools").join(name));
    }
    let images = sdk.join("system-images");
    for api in subdir_names(&images) {
        let api_dir = images.join(&api);
        for tag in subdir_names(&api_dir) {
            let tag_dir = api_dir.join(&tag);
            for abi in subdir_names(&tag_dir) {
                push_package(
                    &mut packages,
                    sdk,
                    Path::new("system-images")
                        .join(&api)
                        .join(&tag)
                        .join(&abi),
                );
            }
        }
    }
    for name in ["platform-tools", "emulator"] {
        if sdk.join(name).is_dir() {
            push_package(&mut packages, sdk, PathBuf::from(name));
        }
    }
    for name in subdir_names(&sdk.join("ndk")) {
        push_package(&mut packages, sdk, Path::new("ndk").join(name));
    }

    packages.sort_by(|left, right| left.path.cmp(&right.path));
    packages
}

fn push_package(packages: &mut Vec<InstalledPackage>, sdk: &Path, relative: PathBuf) {
    let directory = sdk.join(&relative);
    if directory.is_dir() {
        packages.push(InstalledPackage {
            path: package_path(&relative),
            version: revision(&directory),
        });
    }
}

/// Package id shown in the UI: forward slashes so it is stable across platforms.
fn package_path(relative: &Path) -> String {
    relative
        .components()
        .map(|component| component.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// `Pkg.Revision` from a package's `source.properties`, if the file is readable.
fn revision(directory: &Path) -> Option<String> {
    let text = fs::read_to_string(directory.join("source.properties")).ok()?;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with('!') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() == "Pkg.Revision" {
            let value = value.trim();
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

/// File names under `<sdk>/licenses`.
///
/// The caller only needs to know which licenses were accepted, not their
/// contents, so this deliberately returns names instead of hashes.
pub fn license_files(sdk: &Path) -> Vec<String> {
    let mut names = Vec::new();
    let Ok(entries) = fs::read_dir(sdk.join("licenses")) else {
        return names;
    };
    for entry in entries.flatten() {
        if entry.path().is_file() {
            names.push(entry.file_name().to_string_lossy().to_string());
        }
    }
    names.sort();
    names
}

/// True when `required_bytes` plus 10% headroom fits in `available_bytes`.
///
/// The headroom covers the SDK manager's temporary downloads. Overflow means
/// the requirement cannot be proven to fit, so it is reported as not enough.
pub fn disk_space_ok(required_bytes: u64, available_bytes: u64) -> bool {
    let headroom = required_bytes / 10;
    match required_bytes.checked_add(headroom) {
        Some(needed) => needed <= available_bytes,
        None => false,
    }
}

/// Arguments for installing exactly one package with `sdkmanager`.
///
/// Licenses are deliberately not accepted here: `--licenses` or an automatic
/// `yes` would make the IDE agree to legal terms on the user's behalf, so the
/// user has to accept them once in the terminal.
pub fn install_args(package: &str) -> Vec<String> {
    vec!["--install".to_string(), package.to_string()]
}

/// What an install request would do to the SDK.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallAction {
    /// The package is not installed yet.
    Install,
    /// The package is installed at another revision.
    Update,
    /// The requested revision is already installed.
    UpToDate,
}

/// Decision for one `sdkmanager` package request.
///
/// Combines the installed inventory, license acceptance and disk space so the
/// Device Manager can explain why an install cannot run instead of starting it
/// and failing halfway.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallPlan {
    pub package: String,
    pub action: InstallAction,
    pub installed_version: Option<String>,
    pub requested_version: Option<String>,
    /// `sdkmanager` arguments; empty when the package is up to date.
    pub args: Vec<String>,
    pub licensed: bool,
    pub disk_ok: bool,
    /// Reasons the install cannot run, in check order.
    pub blockers: Vec<String>,
}

/// Plan installing or updating `package`, e.g. `platforms;android-34`.
///
/// The package id uses `sdkmanager`'s semicolon form while the inventory uses
/// slashes, so the two are matched after replacing `;` with `/`. A requested
/// version that differs from the installed revision means an update. The
/// license check needs the base `android-sdk-license` file; package-specific
/// licenses are still prompted by `sdkmanager` itself. `available_bytes` is
/// supplied by the caller because std cannot query free disk space portably.
pub fn plan_install(
    sdk: &Path,
    package: &str,
    requested_version: Option<&str>,
    required_bytes: u64,
    available_bytes: u64,
) -> InstallPlan {
    let installed_path = package.replace(';', "/");
    let entry = installed(sdk)
        .into_iter()
        .find(|item| item.path == installed_path);
    let installed_version = entry.as_ref().and_then(|item| item.version.clone());
    let action = match &entry {
        None => InstallAction::Install,
        Some(_) => match requested_version {
            Some(requested) if installed_version.as_deref() != Some(requested) => {
                InstallAction::Update
            }
            _ => InstallAction::UpToDate,
        },
    };
    let licensed = license_files(sdk)
        .iter()
        .any(|name| name == "android-sdk-license");
    let disk_ok = disk_space_ok(required_bytes, available_bytes);
    let mut blockers = Vec::new();
    if action != InstallAction::UpToDate {
        if !licensed {
            blockers.push("license not accepted: run sdkmanager --licenses".to_string());
        }
        if !disk_ok {
            blockers.push(format!(
                "not enough disk space: {required_bytes} bytes required, {available_bytes} available"
            ));
        }
    }
    InstallPlan {
        package: package.to_string(),
        action,
        installed_version,
        requested_version: requested_version.map(str::to_string),
        args: if action == InstallAction::UpToDate {
            Vec::new()
        } else {
            install_args(package)
        },
        licensed,
        disk_ok,
        blockers,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT_TEMP: AtomicUsize = AtomicUsize::new(0);

    /// Temporary SDK tree that removes itself even when an assertion fails.
    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let unique = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "rstudio-sdk-test-{}-{}-{}",
                std::process::id(),
                unique,
                label
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("create temp dir");
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }

        fn dir(&self, relative: &str) -> PathBuf {
            let path = self.path.join(relative);
            fs::create_dir_all(&path).expect("create temp subdir");
            path
        }

        fn file(&self, relative: &str, contents: &str) -> PathBuf {
            let path = self.path.join(relative);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).expect("create file parent");
            }
            fs::write(&path, contents).expect("write temp file");
            path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn explicit_sdk_resolves_known_tools() {
        let temp = TempDir::new("explicit");
        let adb = temp.file("platform-tools/adb.exe", "");
        let emulator = temp.file("emulator/emulator.exe", "");
        let avdmanager = temp.file("cmdline-tools/latest/bin/avdmanager.bat", "");
        let sdkmanager = temp.file("cmdline-tools/latest/bin/sdkmanager.bat", "");

        let located = discover(Some(temp.path())).expect("explicit SDK root");

        assert_eq!(located.root, temp.path().to_path_buf());
        assert_eq!(located.adb, Some(adb));
        assert_eq!(located.emulator, Some(emulator));
        assert_eq!(located.avdmanager, Some(avdmanager));
        assert_eq!(located.sdkmanager, Some(sdkmanager));
    }

    #[test]
    fn explicit_sdk_may_only_have_the_emulator() {
        let temp = TempDir::new("emulator-only");
        let emulator = temp.file("emulator/emulator.exe", "");

        let located = discover(Some(temp.path())).expect("emulator-only SDK");

        assert_eq!(located.adb, None);
        assert_eq!(located.emulator, Some(emulator));
        assert_eq!(located.sdkmanager, None);
    }

    #[test]
    fn versioned_cmdline_tools_are_found_when_latest_is_missing() {
        let temp = TempDir::new("cmdline-versioned");
        temp.dir("platform-tools");
        let sdkmanager = temp.file("cmdline-tools/12.0/bin/sdkmanager.bat", "");

        let located = discover(Some(temp.path())).expect("SDK with versioned cmdline-tools");

        assert_eq!(located.sdkmanager, Some(sdkmanager));
        assert_eq!(located.avdmanager, None);
    }

    #[test]
    fn explicit_non_sdk_directory_is_rejected_with_guidance() {
        let temp = TempDir::new("bad-explicit");
        temp.dir("platforms/android-34");

        let err = discover(Some(temp.path())).expect_err("not an SDK root");

        assert!(err.contains("platform-tools"), "{err}");
        assert!(err.contains("emulator"), "{err}");
        assert!(err.contains("ANDROID_SDK_ROOT"), "{err}");
    }

    #[test]
    fn env_style_root_is_used_when_it_looks_like_an_sdk() {
        let temp = TempDir::new("env-style");
        temp.dir("platform-tools");

        let root = resolve_root(
            None,
            vec![("ANDROID_SDK_ROOT".to_string(), temp.path().to_path_buf())],
        )
        .expect("env root");

        assert_eq!(root, temp.path().to_path_buf());
    }

    #[test]
    fn env_candidate_without_tools_is_skipped() {
        let empty = TempDir::new("env-empty");
        let sdk = TempDir::new("env-sdk");
        sdk.dir("emulator");

        let root = resolve_root(
            None,
            vec![
                ("ANDROID_SDK_ROOT".to_string(), empty.path().to_path_buf()),
                ("ANDROID_HOME".to_string(), sdk.path().to_path_buf()),
            ],
        )
        .expect("second candidate");

        assert_eq!(root, sdk.path().to_path_buf());
    }

    #[test]
    fn missing_sdk_error_names_what_to_set() {
        let err = resolve_root(None, Vec::new()).expect_err("no SDK");

        assert!(err.contains("ANDROID_SDK_ROOT"), "{err}");
        assert!(err.contains("platform-tools"), "{err}");
    }

    #[test]
    fn installed_scan_reads_source_properties() {
        let temp = TempDir::new("installed");
        temp.file(
            "platforms/android-34/source.properties",
            "Pkg.Desc=Android SDK Platform 34\nPkg.Revision=3\n",
        );
        temp.dir("platforms/android-33");
        temp.dir("platforms/not-a-platform");
        temp.file(
            "build-tools/34.0.0/source.properties",
            "Pkg.Revision=34.0.0\n",
        );
        temp.file(
            "system-images/android-34/google_apis/x86_64/source.properties",
            "Pkg.Revision=7\n",
        );
        temp.file("platform-tools/source.properties", "Pkg.Revision=35.0.1\n");
        temp.dir("emulator");
        temp.file(
            "ndk/26.1.10909125/source.properties",
            "Pkg.Revision=26.1.10909125\n",
        );

        let packages = installed(temp.path());
        let find = |path: &str| packages.iter().find(|package| package.path == path);

        assert_eq!(
            find("platforms/android-34").and_then(|package| package.version.as_deref()),
            Some("3")
        );
        assert_eq!(
            find("platforms/android-33").and_then(|package| package.version.as_deref()),
            None
        );
        assert!(find("platforms/not-a-platform").is_none());
        assert_eq!(
            find("build-tools/34.0.0").and_then(|package| package.version.as_deref()),
            Some("34.0.0")
        );
        assert_eq!(
            find("system-images/android-34/google_apis/x86_64")
                .and_then(|package| package.version.as_deref()),
            Some("7")
        );
        assert_eq!(
            find("platform-tools").and_then(|package| package.version.as_deref()),
            Some("35.0.1")
        );
        assert!(find("emulator").is_some());
        assert!(find("ndk/26.1.10909125").is_some());

        let paths: Vec<&str> = packages.iter().map(|package| package.path.as_str()).collect();
        let mut sorted = paths.clone();
        sorted.sort();
        assert_eq!(paths, sorted);
    }

    #[test]
    fn installed_scan_tolerates_missing_sdk() {
        let unique = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let missing = std::env::temp_dir().join(format!(
            "rstudio-sdk-missing-{}-{}",
            std::process::id(),
            unique
        ));

        assert!(installed(&missing).is_empty());
        assert!(license_files(&missing).is_empty());
    }

    #[test]
    fn license_files_are_listed_and_sorted() {
        let temp = TempDir::new("licenses");
        temp.file("licenses/android-sdk-preview-license", "hash");
        temp.file("licenses/android-sdk-license", "hash");
        temp.dir("licenses/not-a-license");

        assert_eq!(
            license_files(temp.path()).join(","),
            "android-sdk-license,android-sdk-preview-license"
        );
    }

    #[test]
    fn disk_space_requires_ten_percent_headroom() {
        assert!(disk_space_ok(1_000, 1_100));
        assert!(!disk_space_ok(1_000, 1_099));
        assert!(disk_space_ok(0, 0));
        // The headroom cannot even be represented, so it is not a proven fit.
        assert!(!disk_space_ok(u64::MAX, u64::MAX));
    }

    #[test]
    fn install_args_never_auto_accept_licenses() {
        let args = install_args("platforms;android-34");

        assert!(args.iter().any(|arg| arg == "platforms;android-34"));
        assert!(!args.iter().any(|arg| arg == "--licenses"));
        assert!(!args.iter().any(|arg| arg == "yes" || arg == "--yes"));
    }

    #[test]
    fn plan_installs_a_missing_package() {
        let temp = TempDir::new("plan-install");
        temp.file("licenses/android-sdk-license", "hash");

        let plan = plan_install(
            temp.path(),
            "platforms;android-34",
            Some("3"),
            1_000,
            10_000,
        );

        assert_eq!(plan.action, InstallAction::Install);
        assert_eq!(plan.installed_version, None);
        assert_eq!(
            plan.args,
            vec!["--install".to_string(), "platforms;android-34".to_string()]
        );
        assert!(plan.licensed);
        assert!(plan.disk_ok);
        assert!(plan.blockers.is_empty());
    }

    #[test]
    fn plan_updates_an_older_revision_and_skips_up_to_date() {
        let temp = TempDir::new("plan-update");
        temp.file("licenses/android-sdk-license", "hash");
        temp.file("platforms/android-34/source.properties", "Pkg.Revision=2\n");

        let update = plan_install(
            temp.path(),
            "platforms;android-34",
            Some("3"),
            1_000,
            10_000,
        );
        assert_eq!(update.action, InstallAction::Update);
        assert_eq!(update.installed_version.as_deref(), Some("2"));
        assert!(!update.args.is_empty());

        let current = plan_install(
            temp.path(),
            "platforms;android-34",
            Some("2"),
            1_000,
            10_000,
        );
        assert_eq!(current.action, InstallAction::UpToDate);
        assert!(current.args.is_empty());
        assert!(current.blockers.is_empty());
    }

    #[test]
    fn plan_matches_system_image_ids_to_the_inventory() {
        let temp = TempDir::new("plan-image");
        temp.file("licenses/android-sdk-license", "hash");
        temp.file(
            "system-images/android-34/google_apis/x86_64/source.properties",
            "Pkg.Revision=7\n",
        );

        let plan = plan_install(
            temp.path(),
            "system-images;android-34;google_apis;x86_64",
            Some("8"),
            1_000,
            10_000,
        );

        assert_eq!(plan.action, InstallAction::Update);
        assert_eq!(plan.installed_version.as_deref(), Some("7"));
    }

    #[test]
    fn plan_reports_license_and_disk_blockers_in_order() {
        let temp = TempDir::new("plan-blocked");

        let plan = plan_install(temp.path(), "platforms;android-34", None, 1_000, 1_000);

        assert!(!plan.licensed);
        assert!(!plan.disk_ok);
        assert_eq!(plan.blockers.len(), 2);
        assert!(plan.blockers[0].contains("license"), "{:?}", plan.blockers);
        assert!(
            plan.blockers[1].contains("disk space"),
            "{:?}",
            plan.blockers
        );
    }
}
