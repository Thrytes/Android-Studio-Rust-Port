//! Variant-correct deployment checks for the Run action.
//!
//! Building an APK is not the same as running the variant the user selected.
//! Between the two sit three questions this module answers as a pure model
//! (std only, no egui, no crate references):
//!
//! 1. Does the selected variant produce an artifact this device can install?
//!    An ABI split is preferred, a universal APK is the fallback, and a device
//!    below the variant's `minSdk` is rejected before Gradle runs.
//! 2. Does the launcher activity belong to the variant's application id? A
//!    leftover activity from another module would start the wrong app even
//!    after a successful install.
//! 3. After the install, is the package on the device the one that was just
//!    built? The installed `versionCode` and ABI split are compared with the
//!    variant, so a stale or partial install is reported instead of
//!    "run succeeded".
//!
//! # `dumpsys package` format
//!
//! `adb shell dumpsys package <id>` prints one block per package. The fields
//! this module reads are:
//!
//! ```text
//! Package [com.example.free] (5f2a1b0):
//!     userId=10123
//!     codePath=/data/app/~~Q2x==/com.example.free-Rk9==/base.apk
//!     versionCode=12 minSdk=24 targetSdk=34
//!     versionName=1.2
//!     splits=[base, config.arm64_v8a]
//! ```
//!
//! A block starts at `Package [<id>]`. `versionCode` may be followed by other
//! `key=value` fields on the same line, so only its first token is a number.
//! `splits` is a bracketed comma list; a device that installed a single APK
//! reports none. Unknown lines are ignored and a block with no readable fields
//! keeps `None` values - device output differs by Android version and vendor,
//! and malformed input must never panic.
//!
//! Split APK names are the ABI with dashes replaced by underscores, prefixed
//! with `config.`: `arm64-v8a` installs as `config.arm64_v8a`.

use std::fmt;

/// State of the selected device, as `adb devices` reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceState {
    /// Ready for install and shell commands.
    Online,
    /// Connected but not answering.
    Offline,
    /// Connected but the RSA key has not been accepted on the device.
    Unauthorized,
}

impl DeviceState {
    /// Can the Run action talk to the device in this state?
    pub fn is_usable(self) -> bool {
        matches!(self, DeviceState::Online)
    }

    /// Lowercase word used in messages (`online`, `offline`, `unauthorized`).
    pub fn label(self) -> &'static str {
        match self {
            DeviceState::Online => "online",
            DeviceState::Offline => "offline",
            DeviceState::Unauthorized => "unauthorized",
        }
    }
}

/// The deployment target: one device with the facts that decide
/// compatibility.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    /// `adb` serial, e.g. `emulator-5554` or `R58M12345`.
    pub serial: String,
    /// `ro.build.version.sdk`.
    pub api_level: u32,
    /// Primary ABI, e.g. `arm64-v8a`.
    pub abi: String,
    pub state: DeviceState,
}

impl Device {
    /// A ready device (`DeviceState::Online`).
    pub fn new(serial: &str, api_level: u32, abi: &str) -> Self {
        Self {
            serial: serial.to_string(),
            api_level,
            abi: abi.to_string(),
            state: DeviceState::Online,
        }
    }

    /// Replace the connection state, e.g. after `adb devices` reports it.
    pub fn with_state(mut self, state: DeviceState) -> Self {
        self.state = state;
        self
    }
}

/// One installable file produced by a variant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Artifact {
    /// Path to the APK on the build machine.
    pub path: String,
    /// ABI this split targets; `None` for a universal APK.
    pub abi: Option<String>,
}

impl Artifact {
    /// A single APK that runs on every ABI.
    pub fn universal(path: &str) -> Self {
        Self {
            path: path.to_string(),
            abi: None,
        }
    }

    /// A split APK for one ABI.
    pub fn for_abi(path: &str, abi: &str) -> Self {
        Self {
            path: path.to_string(),
            abi: Some(abi.to_string()),
        }
    }
}

/// A synced application variant, as Gradle and the merged manifest describe
/// it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Variant {
    /// Variant name, e.g. `freeDebug`.
    pub name: String,
    /// Gradle task path that assembles it, e.g. `:app:assembleFreeDebug`.
    ///
    /// Supplied by the synced project model instead of re-derived here, so
    /// this module cannot disagree with the build system about task naming.
    pub build_task: String,
    /// Application id actually installed, e.g. `com.example.free`.
    pub application_id: String,
    /// `minSdk` from the merged manifest.
    pub min_sdk: u32,
    /// `versionCode` that the built APK carries.
    pub version_code: u64,
    /// Installable outputs: one per ABI split plus optionally a universal APK.
    pub artifacts: Vec<Artifact>,
    /// Fully qualified launcher component (`package/activity`) from the
    /// merged manifest, or `None` when the variant has no launcher.
    pub launcher: Option<String>,
}

/// Why a variant cannot be deployed to a device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeployError {
    /// The application id is blank, so no install or launch target exists.
    EmptyApplicationId,
    /// No Gradle task path was synced for the variant.
    EmptyBuildTask,
    /// The variant has no launcher activity to start.
    NoLauncherActivity,
    /// The launcher belongs to a different package than the variant.
    LauncherMismatch {
        launcher: String,
        application_id: String,
    },
    /// The device is offline or unauthorized.
    DeviceNotOnline {
        serial: String,
        state: DeviceState,
    },
    /// The device runs an older Android than the variant supports.
    ApiTooLow {
        min_sdk: u32,
        device_api: u32,
    },
    /// No ABI split matches the device and there is no universal APK.
    NoCompatibleApk {
        abi: String,
    },
}

impl fmt::Display for DeployError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DeployError::EmptyApplicationId => {
                write!(f, "the variant's application id is empty")
            }
            DeployError::EmptyBuildTask => write!(f, "the variant has no Gradle assemble task"),
            DeployError::NoLauncherActivity => {
                write!(f, "the variant has no launcher activity to start")
            }
            DeployError::LauncherMismatch {
                launcher,
                application_id,
            } => write!(
                f,
                "launcher {launcher} does not belong to application id {application_id}"
            ),
            DeployError::DeviceNotOnline { serial, state } => write!(
                f,
                "device {serial} is {}; Run needs an online device",
                state.label()
            ),
            DeployError::ApiTooLow {
                min_sdk,
                device_api,
            } => write!(
                f,
                "the variant needs API {min_sdk} but the device runs API {device_api}"
            ),
            DeployError::NoCompatibleApk { abi } => write!(
                f,
                "the variant has no APK for {abi} and no universal APK"
            ),
        }
    }
}

impl std::error::Error for DeployError {}

/// The ordered Run plan once the variant and device agree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeployPlan {
    /// Gradle task path, copied from [`Variant::build_task`].
    pub build_task: String,
    /// APK selected for this device.
    pub apk: String,
    /// Package that will be installed and launched.
    pub application_id: String,
    /// Launcher component passed to `am start -n`.
    pub component: String,
    /// Shell commands in execution order: build, install, launch, verify.
    pub steps: Vec<String>,
}

/// Package part of a `package/activity` component, if the component has one.
///
/// `am start -n` needs the slash form; a bare package is not a component, so
/// it returns `None` rather than pretending the package is an activity.
fn launcher_package(component: &str) -> Option<&str> {
    component
        .split_once('/')
        .map(|(package, _activity)| package)
        .filter(|package| !package.is_empty())
}

/// Split APK name for an ABI: `arm64-v8a` becomes `config.arm64_v8a`.
///
/// The device reports splits with this name, and dashes are not valid in it.
pub fn split_name(abi: &str) -> String {
    format!("config.{}", abi.replace('-', "_"))
}

/// Pick the APK to install for `abi`.
///
/// An exact ABI split wins because it is the smallest download; a universal
/// APK is accepted when the variant has no split for this ABI. Both missing
/// is an error: installing an APK for another ABI would fail at `adb install`
/// with a less useful message.
pub fn select_apk<'a>(variant: &'a Variant, abi: &str) -> Result<&'a Artifact, DeployError> {
    if let Some(artifact) = variant
        .artifacts
        .iter()
        .find(|artifact| artifact.abi.as_deref() == Some(abi))
    {
        return Ok(artifact);
    }
    if let Some(artifact) = variant
        .artifacts
        .iter()
        .find(|artifact| artifact.abi.is_none())
    {
        return Ok(artifact);
    }
    Err(DeployError::NoCompatibleApk {
        abi: abi.to_string(),
    })
}

/// Plan a Run of `variant` on `device`.
///
/// Validation order is variant first, then device, then artifact: a broken
/// application id or launcher is reported even when the device is also
/// unavailable, because it has to be fixed regardless of which device is
/// selected. The launcher must be the `package/activity` form and its package
/// must equal the application id.
pub fn plan(variant: &Variant, device: &Device) -> Result<DeployPlan, DeployError> {
    if variant.application_id.trim().is_empty() {
        return Err(DeployError::EmptyApplicationId);
    }
    if variant.build_task.trim().is_empty() {
        return Err(DeployError::EmptyBuildTask);
    }
    let launcher = variant
        .launcher
        .as_deref()
        .ok_or(DeployError::NoLauncherActivity)?;
    match launcher_package(launcher) {
        Some(package) if package == variant.application_id => {}
        _ => {
            return Err(DeployError::LauncherMismatch {
                launcher: launcher.to_string(),
                application_id: variant.application_id.clone(),
            })
        }
    }
    if !device.state.is_usable() {
        return Err(DeployError::DeviceNotOnline {
            serial: device.serial.clone(),
            state: device.state,
        });
    }
    if device.api_level < variant.min_sdk {
        return Err(DeployError::ApiTooLow {
            min_sdk: variant.min_sdk,
            device_api: device.api_level,
        });
    }
    let artifact = select_apk(variant, &device.abi)?;
    let serial = &device.serial;
    let application_id = &variant.application_id;
    let steps = vec![
        format!("gradlew {}", variant.build_task),
        format!("adb -s {serial} install -r {}", artifact.path),
        format!("adb -s {serial} shell am start -n {launcher}"),
        format!("adb -s {serial} shell dumpsys package {application_id}"),
    ];
    Ok(DeployPlan {
        build_task: variant.build_task.clone(),
        apk: artifact.path.clone(),
        application_id: application_id.clone(),
        component: launcher.to_string(),
        steps,
    })
}

/// One installed package as `dumpsys package` describes it.
///
/// Fields are optional because device output is not guaranteed to contain
/// them; an unreadable value is `None`, never a made-up zero.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InstalledPackage {
    /// Package id from `Package [<id>]`.
    pub package: String,
    pub version_code: Option<u64>,
    pub version_name: Option<String>,
    /// Base APK path (`codePath=`).
    pub code_path: Option<String>,
    /// Installed split names, e.g. `config.arm64_v8a`.
    pub splits: Vec<String>,
}

impl InstalledPackage {
    /// Is `split` reported as installed?
    pub fn has_split(&self, split: &str) -> bool {
        self.splits.iter().any(|installed| installed == split)
    }
}

/// Parse every package block from `dumpsys package` output.
///
/// Lines before the first `Package [` header are ignored. Within a block the
/// last value of a repeated field wins, which matches how dumpsys prints the
/// effective value after historical ones. Unparseable numbers stay `None`.
pub fn parse_packages(dumpsys: &str) -> Vec<InstalledPackage> {
    let mut packages: Vec<InstalledPackage> = Vec::new();
    for line in dumpsys.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("Package [") {
            let name = rest.split(']').next().unwrap_or("").trim();
            packages.push(InstalledPackage {
                package: name.to_string(),
                ..InstalledPackage::default()
            });
            continue;
        }
        let Some(current) = packages.last_mut() else {
            continue;
        };
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "versionCode" => {
                // `versionCode=12 minSdk=24 targetSdk=34`: only the first
                // token belongs to versionCode.
                current.version_code = value
                    .split_whitespace()
                    .next()
                    .and_then(|code| code.parse().ok());
            }
            "versionName" => current.version_name = Some(value.to_string()),
            "codePath" => current.code_path = Some(value.to_string()),
            "splits" => current.splits = parse_splits(value),
            _ => {}
        }
    }
    packages
}

/// Parse `[base, config.arm64_v8a]` (or a bare `base`) into split names.
fn parse_splits(value: &str) -> Vec<String> {
    let inner = value
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap_or(value);
    inner
        .split(',')
        .map(str::trim)
        .filter(|split| !split.is_empty() && *split != "null")
        .map(str::to_string)
        .collect()
}

/// Why an installed package does not match the selected variant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mismatch {
    /// The application id is not installed at all.
    NotInstalled { package: String },
    /// The installed version code differs from (or is unknown against) the
    /// built variant.
    Version {
        expected: u64,
        actual: Option<u64>,
    },
    /// The package is installed but the ABI split is missing, e.g. after a
    /// partial install or a universal APK overwriting a split install.
    MissingSplit { abi: String, split: String },
}

impl fmt::Display for Mismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Mismatch::NotInstalled { package } => {
                write!(f, "{package} is not installed on the device")
            }
            Mismatch::Version { expected, actual } => match actual {
                Some(actual) => write!(
                    f,
                    "installed versionCode {actual} does not match the built variant's {expected}"
                ),
                None => write!(
                    f,
                    "the installed versionCode is unknown; the built variant is {expected}"
                ),
            },
            Mismatch::MissingSplit { abi, split } => write!(
                f,
                "the installed package is missing the {abi} split ({split})"
            ),
        }
    }
}

impl std::error::Error for Mismatch {}

/// Check that the variant is really installed on the device.
///
/// The package must be present under the variant's application id, its
/// `versionCode` must equal the built one, and - when the variant ships a
/// split for the device ABI and the install reports splits at all - that ABI
/// split must be installed. Devices that installed a single APK report no
/// splits, so they are not failed for it.
pub fn verify(
    variant: &Variant,
    device: &Device,
    installed: &[InstalledPackage],
) -> Result<(), Mismatch> {
    let package = installed
        .iter()
        .find(|package| package.package == variant.application_id)
        .ok_or_else(|| Mismatch::NotInstalled {
            package: variant.application_id.clone(),
        })?;
    if package.version_code != Some(variant.version_code) {
        return Err(Mismatch::Version {
            expected: variant.version_code,
            actual: package.version_code,
        });
    }
    let has_abi_split = variant
        .artifacts
        .iter()
        .any(|artifact| artifact.abi.as_deref() == Some(device.abi.as_str()));
    if has_abi_split && !package.splits.is_empty() {
        let split = split_name(&device.abi);
        if !package.has_split(&split) {
            return Err(Mismatch::MissingSplit {
                abi: device.abi.clone(),
                split,
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn variant() -> Variant {
        Variant {
            name: "freeDebug".to_string(),
            build_task: ":app:assembleFreeDebug".to_string(),
            application_id: "com.example.free".to_string(),
            min_sdk: 24,
            version_code: 12,
            artifacts: vec![
                Artifact::for_abi("/build/free-arm64.apk", "arm64-v8a"),
                Artifact::for_abi("/build/free-x86.apk", "x86"),
                Artifact::universal("/build/free-universal.apk"),
            ],
            launcher: Some("com.example.free/.MainActivity".to_string()),
        }
    }

    fn device() -> Device {
        Device::new("emulator-5554", 34, "arm64-v8a")
    }

    fn installed() -> InstalledPackage {
        InstalledPackage {
            package: "com.example.free".to_string(),
            version_code: Some(12),
            version_name: Some("1.2".to_string()),
            code_path: Some("/data/app/base.apk".to_string()),
            splits: vec!["base".to_string(), "config.arm64_v8a".to_string()],
        }
    }

    const DUMPSYS: &str = "\
Packages:
  Package [com.example.free] (5f2a1b0):
    userId=10123
    pkg=Package{8a1c2 com.example.free}
    codePath=/data/app/~~Q2x==/com.example.free-Rk9==/base.apk
    versionCode=12 minSdk=24 targetSdk=34
    versionName=1.2
    splits=[base, config.arm64_v8a]
";

    #[test]
    fn device_state_knows_which_states_are_usable() {
        assert!(DeviceState::Online.is_usable());
        assert!(!DeviceState::Offline.is_usable());
        assert!(!DeviceState::Unauthorized.is_usable());
        assert_eq!(DeviceState::Unauthorized.label(), "unauthorized");
    }

    #[test]
    fn device_builder_defaults_to_online() {
        assert_eq!(device().state, DeviceState::Online);
        assert_eq!(
            device().with_state(DeviceState::Offline).state,
            DeviceState::Offline
        );
    }

    #[test]
    fn artifact_constructors_set_the_abi() {
        assert_eq!(Artifact::universal("/a.apk").abi, None);
        assert_eq!(
            Artifact::for_abi("/a.apk", "x86").abi.as_deref(),
            Some("x86")
        );
    }

    #[test]
    fn select_apk_prefers_the_matching_abi_split() {
        let variant = variant();
        let chosen = select_apk(&variant, "arm64-v8a").unwrap();
        assert_eq!(chosen.path, "/build/free-arm64.apk");
    }

    #[test]
    fn select_apk_falls_back_to_the_universal_apk() {
        let variant = variant();
        let chosen = select_apk(&variant, "x86_64").unwrap();
        assert_eq!(chosen.path, "/build/free-universal.apk");
    }

    #[test]
    fn select_apk_rejects_an_unsupported_abi() {
        let mut variant = variant();
        variant.artifacts.retain(|artifact| artifact.abi.is_some());
        let error = select_apk(&variant, "x86_64").unwrap_err();
        assert_eq!(
            error,
            DeployError::NoCompatibleApk {
                abi: "x86_64".to_string()
            }
        );
    }

    #[test]
    fn plan_lists_build_install_launch_and_verify() {
        let plan = plan(&variant(), &device()).unwrap();
        assert_eq!(plan.build_task, ":app:assembleFreeDebug");
        assert_eq!(plan.apk, "/build/free-arm64.apk");
        assert_eq!(plan.application_id, "com.example.free");
        assert_eq!(plan.component, "com.example.free/.MainActivity");
        assert_eq!(
            plan.steps,
            vec![
                "gradlew :app:assembleFreeDebug".to_string(),
                "adb -s emulator-5554 install -r /build/free-arm64.apk".to_string(),
                "adb -s emulator-5554 shell am start -n com.example.free/.MainActivity"
                    .to_string(),
                "adb -s emulator-5554 shell dumpsys package com.example.free".to_string(),
            ]
        );
    }

    #[test]
    fn plan_rejects_an_empty_application_id() {
        let mut variant = variant();
        variant.application_id = "   ".to_string();
        assert_eq!(
            plan(&variant, &device()).unwrap_err(),
            DeployError::EmptyApplicationId
        );
    }

    #[test]
    fn plan_rejects_a_missing_build_task() {
        let mut variant = variant();
        variant.build_task = String::new();
        assert_eq!(
            plan(&variant, &device()).unwrap_err(),
            DeployError::EmptyBuildTask
        );
    }

    #[test]
    fn plan_rejects_a_variant_without_a_launcher() {
        let mut variant = variant();
        variant.launcher = None;
        assert_eq!(
            plan(&variant, &device()).unwrap_err(),
            DeployError::NoLauncherActivity
        );
    }

    #[test]
    fn plan_rejects_a_launcher_from_another_package() {
        let mut variant = variant();
        variant.launcher = Some("com.other/.MainActivity".to_string());
        assert_eq!(
            plan(&variant, &device()).unwrap_err(),
            DeployError::LauncherMismatch {
                launcher: "com.other/.MainActivity".to_string(),
                application_id: "com.example.free".to_string(),
            }
        );
    }

    #[test]
    fn plan_rejects_a_launcher_without_an_activity() {
        let mut variant = variant();
        // A bare package is not an `am start -n` component.
        variant.launcher = Some("com.example.free".to_string());
        assert!(matches!(
            plan(&variant, &device()).unwrap_err(),
            DeployError::LauncherMismatch { .. }
        ));
    }

    #[test]
    fn plan_rejects_an_unauthorized_device() {
        let device = device().with_state(DeviceState::Unauthorized);
        assert_eq!(
            plan(&variant(), &device).unwrap_err(),
            DeployError::DeviceNotOnline {
                serial: "emulator-5554".to_string(),
                state: DeviceState::Unauthorized,
            }
        );
    }

    #[test]
    fn plan_rejects_a_device_below_min_sdk() {
        let device = Device::new("emulator-5554", 21, "arm64-v8a");
        assert_eq!(
            plan(&variant(), &device).unwrap_err(),
            DeployError::ApiTooLow {
                min_sdk: 24,
                device_api: 21,
            }
        );
    }

    #[test]
    fn plan_reports_variant_problems_before_device_problems() {
        let mut variant = variant();
        variant.application_id = String::new();
        let device = device().with_state(DeviceState::Offline);
        assert_eq!(
            plan(&variant, &device).unwrap_err(),
            DeployError::EmptyApplicationId
        );
    }

    #[test]
    fn split_name_maps_dashes_to_underscores() {
        assert_eq!(split_name("arm64-v8a"), "config.arm64_v8a");
        assert_eq!(split_name("armeabi-v7a"), "config.armeabi_v7a");
        assert_eq!(split_name("x86"), "config.x86");
    }

    #[test]
    fn parse_packages_reads_one_realistic_block() {
        let packages = parse_packages(DUMPSYS);
        assert_eq!(packages.len(), 1);
        let package = &packages[0];
        assert_eq!(package.package, "com.example.free");
        assert_eq!(package.version_code, Some(12));
        assert_eq!(package.version_name.as_deref(), Some("1.2"));
        assert_eq!(
            package.code_path.as_deref(),
            Some("/data/app/~~Q2x==/com.example.free-Rk9==/base.apk")
        );
        assert_eq!(package.splits, vec!["base", "config.arm64_v8a"]);
        assert!(package.has_split("config.arm64_v8a"));
        assert!(!package.has_split("config.x86"));
    }

    #[test]
    fn parse_packages_reads_multiple_blocks() {
        let text = format!(
            "{DUMPSYS}  Package [com.example.free.test] (1a2b3c):\n    versionCode=3\n    versionName=1.2-test\n"
        );
        let packages = parse_packages(&text);
        assert_eq!(packages.len(), 2);
        assert_eq!(packages[1].package, "com.example.free.test");
        assert_eq!(packages[1].version_code, Some(3));
        assert!(packages[1].splits.is_empty());
    }

    #[test]
    fn parse_packages_keeps_missing_values_as_none() {
        let packages = parse_packages("Package [com.example.bare] (abc):\n    userId=10123\n");
        assert_eq!(packages.len(), 1);
        assert_eq!(packages[0].version_code, None);
        assert_eq!(packages[0].version_name, None);
        assert_eq!(packages[0].code_path, None);
        assert!(packages[0].splits.is_empty());
    }

    #[test]
    fn parse_packages_ignores_text_before_the_first_header() {
        let packages = parse_packages("versionCode=99\nrandom\n");
        assert!(packages.is_empty());
    }

    #[test]
    fn parse_packages_survives_malformed_input() {
        let text = "\
Package [
versionCode=not-a-number
versionCode=999999999999999999999999999999
splits=[, , null]
Package [ok] (x):
    splits=base
";
        let packages = parse_packages(text);
        // The header without a closing bracket still yields a block named by
        // whatever text followed, and overflow / garbage numbers are dropped.
        assert_eq!(packages[0].version_code, None);
        assert!(packages[0].splits.is_empty());
        assert_eq!(packages[1].package, "ok");
        assert_eq!(packages[1].splits, vec!["base"]);
    }

    #[test]
    fn parse_packages_handles_crlf_and_blank_lines() {
        let text = "Package [com.example.free] (x):\r\n\r\n    versionCode=12\r\n    splits=[base]\r\n";
        let packages = parse_packages(text);
        assert_eq!(packages.len(), 1);
        assert_eq!(packages[0].version_code, Some(12));
        assert_eq!(packages[0].splits, vec!["base"]);
    }

    #[test]
    fn parse_packages_parses_an_empty_split_list() {
        let packages = parse_packages("Package [p] (x):\n    splits=[]\n");
        assert!(packages[0].splits.is_empty());
    }

    #[test]
    fn verify_accepts_the_installed_variant() {
        assert_eq!(verify(&variant(), &device(), &[installed()]), Ok(()));
    }

    #[test]
    fn verify_reports_a_missing_install() {
        assert_eq!(
            verify(&variant(), &device(), &[]),
            Err(Mismatch::NotInstalled {
                package: "com.example.free".to_string()
            })
        );
    }

    #[test]
    fn verify_reports_a_stale_version() {
        let mut installed = installed();
        installed.version_code = Some(11);
        assert_eq!(
            verify(&variant(), &device(), &[installed]),
            Err(Mismatch::Version {
                expected: 12,
                actual: Some(11)
            })
        );
    }

    #[test]
    fn verify_reports_an_unknown_version() {
        let mut installed = installed();
        installed.version_code = None;
        assert_eq!(
            verify(&variant(), &device(), &[installed]),
            Err(Mismatch::Version {
                expected: 12,
                actual: None
            })
        );
    }

    #[test]
    fn verify_reports_a_missing_abi_split() {
        let mut installed = installed();
        installed.splits = vec!["base".to_string()];
        assert_eq!(
            verify(&variant(), &device(), &[installed]),
            Err(Mismatch::MissingSplit {
                abi: "arm64-v8a".to_string(),
                split: "config.arm64_v8a".to_string(),
            })
        );
    }

    #[test]
    fn verify_skips_the_split_check_for_a_universal_apk() {
        let mut variant = variant();
        variant.artifacts = vec![Artifact::universal("/build/app-universal.apk")];
        let mut installed = installed();
        installed.splits = vec!["base".to_string()];
        assert_eq!(verify(&variant, &device(), &[installed]), Ok(()));
    }

    #[test]
    fn verify_skips_the_split_check_when_splits_are_not_reported() {
        let mut installed = installed();
        installed.splits.clear();
        assert_eq!(verify(&variant(), &device(), &[installed]), Ok(()));
    }

    #[test]
    fn error_messages_name_the_expected_value() {
        assert_eq!(
            DeployError::ApiTooLow {
                min_sdk: 26,
                device_api: 24
            }
            .to_string(),
            "the variant needs API 26 but the device runs API 24"
        );
        assert_eq!(
            DeployError::NoCompatibleApk {
                abi: "mips".to_string()
            }
            .to_string(),
            "the variant has no APK for mips and no universal APK"
        );
    }

    #[test]
    fn mismatch_messages_name_the_expected_value() {
        assert_eq!(
            Mismatch::Version {
                expected: 12,
                actual: Some(11)
            }
            .to_string(),
            "installed versionCode 11 does not match the built variant's 12"
        );
        assert_eq!(
            Mismatch::MissingSplit {
                abi: "arm64-v8a".to_string(),
                split: "config.arm64_v8a".to_string(),
            }
            .to_string(),
            "the installed package is missing the arm64-v8a split (config.arm64_v8a)"
        );
    }
}
