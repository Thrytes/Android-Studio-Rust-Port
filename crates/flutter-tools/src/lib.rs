//! Rust-native Flutter/Dart project tooling.
//!
//! Pure `std` implementation covering:
//! - SemVer 2.0.0 versions and Dart Pub constraints ([`semver`])
//! - `pubspec.yaml` parsing ([`pubspec`])
//! - `pubspec.lock` parsing and local `path:` dependency resolution ([`lockfile`])
//! - `.dart_tool/package_config.json` (version 2) parsing and writing ([`package_config`])
//! - Project, asset, font, Android module, and host toolchain discovery ([`project`])
//! - Non-destructive Flutter project scaffolding ([`scaffold`])
//! - Honest 8-stage Android APK build planning ([`build_plan`])

pub mod build_output;
pub mod build_plan;
pub mod lockfile;
pub mod package_config;
pub mod project;
pub mod pubspec;
pub mod scaffold;
pub mod semver;

pub use build_output::{
    generate_local_lock_and_package_config, parse_build_output_line, parse_flutter_devices_output,
    select_preferred_device, BuildOutputEvent, FlutterDevice, FlutterRunCommand, FlutterRunConfig,
};
pub use build_plan::{
    plan_android_build, AndroidBuildPlan, BuildMode, BuildStage, StageBackend, StageReadiness,
};
pub use lockfile::{
    parse_lockfile, resolve_path_dependencies, DepSection, DependencyKind, LockedPackage, Lockfile,
    LockfileError, PackageSource, PathDependencyIssue, PathDependencyReport,
    ResolvedPathDependency,
};
pub use package_config::{
    parse_package_config, path_to_file_uri, uri_to_path, PackageConfig, PackageConfigEntry,
    PackageConfigError,
};
pub use project::{
    detect_toolchain, discover_assets, discover_fonts, AndroidModuleInfo, AssetReport,
    DiscoveredAsset, DiscoveredFontAsset, FlutterProject, FontReport, ToolStatus, ToolchainReport,
};
pub use pubspec::{
    parse_pubspec, validate_pubspec, DependencySpec, Environment, FlutterSection, FontAsset,
    FontFamily, Pubspec, PubspecDiagnostic, PubspecError, PubspecSeverity,
};
pub use scaffold::{
    create_flutter_project, generate_android_runner, validate_package_name, ScaffoldSpec,
};
pub use semver::{
    matches, parse_constraint, parse_version, select_best, ComparatorOp, PrereleaseId, SemverError,
    Version, VersionConstraint, VersionRange,
};
