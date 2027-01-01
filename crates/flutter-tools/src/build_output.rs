//! Flutter build/run output parser, hot reload/restart commands, device
//! selection, and run-configuration helpers.

use std::path::PathBuf;

/// Structured event extracted from a single `flutter build` or `flutter run` line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuildOutputEvent {
    BuiltApk { path: String, size_hint: Option<String> },
    VmServiceUri { uri: String },
    DevToolsUri { uri: String },
    HotReloadComplete { elapsed_ms: Option<u64>, libraries: Option<u32> },
    HotRestartComplete { elapsed_ms: Option<u64> },
    Error { message: String },
    Warning { message: String },
    Stage { message: String },
}

/// Parse one line of `flutter run` / `flutter build apk` stdout/stderr.
pub fn parse_build_output_line(line: &str) -> Option<BuildOutputEvent> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }

    // e.g. "✓ Built build/app/outputs/flutter-apk/app-debug.apk (12.3MB)"
    if let Some(rest) = trimmed
        .strip_prefix("✓ Built ")
        .or_else(|| trimmed.strip_prefix("Built "))
    {
        let (path, size_hint) = if let Some((p, sz)) = rest.split_once(" (") {
            (p.trim().to_string(), Some(sz.trim_end_matches(')').trim().to_string()))
        } else {
            (rest.trim().to_string(), None)
        };
        if path.ends_with(".apk") || path.ends_with(".aab") || path.contains("outputs/") {
            return Some(BuildOutputEvent::BuiltApk { path, size_hint });
        }
    }

    // e.g. "A Dart VM Service on ... is available at: http://127.0.0.1:54321/abc=/"
    if let Some(pos) = trimmed.find("is available at:") {
        let uri = trimmed[pos + "is available at:".len()..].trim().to_string();
        if trimmed.contains("DevTools") {
            return Some(BuildOutputEvent::DevToolsUri { uri });
        }
        return Some(BuildOutputEvent::VmServiceUri { uri });
    }

    // e.g. "Reloaded 1 of 543 libraries in 312ms."
    if trimmed.starts_with("Reloaded ") && trimmed.contains("libraries") {
        let libraries = trimmed
            .split_whitespace()
            .nth(1)
            .and_then(|n| n.parse::<u32>().ok());
        let elapsed_ms = parse_ms_token(trimmed);
        return Some(BuildOutputEvent::HotReloadComplete {
            elapsed_ms,
            libraries,
        });
    }

    // e.g. "Restarted application in 1,234ms."
    if trimmed.starts_with("Restarted application") {
        let elapsed_ms = parse_ms_token(trimmed);
        return Some(BuildOutputEvent::HotRestartComplete { elapsed_ms });
    }

    if trimmed.starts_with("FAILURE:")
        || trimmed.starts_with("Error:")
        || trimmed.starts_with("error:")
        || trimmed.starts_with("Exception:")
        || trimmed.contains("Gradle task assemble") && trimmed.contains("failed")
    {
        return Some(BuildOutputEvent::Error {
            message: trimmed.to_string(),
        });
    }

    if trimmed.starts_with("Warning:") || trimmed.starts_with("warning:") {
        return Some(BuildOutputEvent::Warning {
            message: trimmed.to_string(),
        });
    }

    if trimmed.starts_with("Running Gradle task")
        || trimmed.starts_with("Launching ")
        || trimmed.starts_with("Syncing files to device")
    {
        return Some(BuildOutputEvent::Stage {
            message: trimmed.to_string(),
        });
    }

    None
}

fn parse_ms_token(s: &str) -> Option<u64> {
    let idx = s.find("ms")?;
    let prefix = &s[..idx];
    let digits: String = prefix
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit() || *c == ',')
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .filter(|c| c.is_ascii_digit())
        .collect();
    digits.parse::<u64>().ok()
}

/// Interactive `flutter run` stdin control command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlutterRunCommand {
    HotReload,
    HotRestart,
    Quit,
}

impl FlutterRunCommand {
    /// Raw byte sequence sent to a running `flutter run` child process stdin.
    pub fn as_stdin_bytes(self) -> &'static [u8] {
        match self {
            Self::HotReload => b"r",
            Self::HotRestart => b"R",
            Self::Quit => b"q",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::HotReload => "Hot Reload",
            Self::HotRestart => "Hot Restart",
            Self::Quit => "Stop",
        }
    }
}

/// Device discovered from `flutter devices` output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlutterDevice {
    pub name: String,
    pub id: String,
    pub platform: String,
    pub emulator: bool,
}

/// Parse bullet-separated lines from `flutter devices` stdout.
///
/// Expected format: `Name (mobile) • device_id • android-x64 • Android 14 (API 34) (emulator)`
pub fn parse_flutter_devices_output(stdout: &str) -> Vec<FlutterDevice> {
    let mut devices = Vec::new();
    for line in stdout.lines() {
        let parts: Vec<&str> = line.split('•').map(str::trim).collect();
        if parts.len() < 3 {
            continue;
        }
        let name = parts[0].to_string();
        let id = parts[1].to_string();
        let platform = parts[2].to_string();
        if name.is_empty() || id.is_empty() {
            continue;
        }
        let lower = line.to_ascii_lowercase();
        let emulator = lower.contains("emulator") || id.starts_with("emulator-");
        devices.push(FlutterDevice {
            name,
            id,
            platform,
            emulator,
        });
    }
    devices
}

/// Choose the best Android target device (preferring Android physical or emulator over desktop/web).
pub fn select_preferred_device(devices: &[FlutterDevice]) -> Option<&FlutterDevice> {
    devices
        .iter()
        .find(|d| d.platform.contains("android") && !d.emulator)
        .or_else(|| devices.iter().find(|d| d.platform.contains("android")))
        .or_else(|| devices.first())
}

/// Run configuration describing how to launch a Flutter project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlutterRunConfig {
    pub name: String,
    pub entrypoint: PathBuf,
    pub device_id: Option<String>,
    pub mode: crate::build_plan::BuildMode,
    pub dart_defines: Vec<(String, String)>,
}

impl FlutterRunConfig {
    pub fn debug(name: impl Into<String>, entrypoint: impl Into<PathBuf>) -> Self {
        Self {
            name: name.into(),
            entrypoint: entrypoint.into(),
            device_id: None,
            mode: crate::build_plan::BuildMode::Debug,
            dart_defines: Vec::new(),
        }
    }

    /// Convert this config into `flutter` CLI arguments.
    pub fn to_flutter_args(&self) -> Vec<String> {
        let mut args = vec!["run".to_string()];
        match self.mode {
            crate::build_plan::BuildMode::Debug => {}
            crate::build_plan::BuildMode::Profile => args.push("--profile".to_string()),
            crate::build_plan::BuildMode::Release => args.push("--release".to_string()),
        }
        args.push("-t".to_string());
        args.push(self.entrypoint.to_string_lossy().to_string());
        if let Some(ref dev) = self.device_id {
            if !dev.trim().is_empty() {
                args.push("-d".to_string());
                args.push(dev.clone());
            }
        }
        for (k, v) in &self.dart_defines {
            args.push(format!("--dart-define={k}={v}"));
        }
        args
    }
}

/// Generate a matching `Lockfile` and version-2 `PackageConfig` for a project's
/// resolved local `path:` dependencies.
pub fn generate_local_lock_and_package_config(
    package_name: &str,
    dart_language_version: &str,
    report: &crate::lockfile::PathDependencyReport,
) -> (crate::lockfile::Lockfile, crate::package_config::PackageConfig) {
    let mut lock = crate::lockfile::Lockfile::default();
    let mut entries = vec![crate::package_config::PackageConfigEntry {
        name: package_name.to_string(),
        root_uri: "../".to_string(),
        package_uri: "lib/".to_string(),
        language_version: Some(dart_language_version.to_string()),
    }];

    for dep in &report.resolved {
        let raw_version = dep
            .version
            .as_ref()
            .map(|v| v.to_string())
            .unwrap_or_else(|| "0.0.0".to_string());
        let dependency = match dep.section {
            crate::lockfile::DepSection::Dependencies => {
                crate::lockfile::DependencyKind::DirectMain
            }
            crate::lockfile::DepSection::DevDependencies => {
                crate::lockfile::DependencyKind::DirectDev
            }
            crate::lockfile::DepSection::DependencyOverrides => {
                crate::lockfile::DependencyKind::DirectOverridden
            }
            crate::lockfile::DepSection::Transitive => {
                crate::lockfile::DependencyKind::Transitive
            }
        };
        lock.packages.insert(
            dep.name.clone(),
            crate::lockfile::LockedPackage {
                name: dep.name.clone(),
                dependency,
                source: crate::lockfile::PackageSource::Path {
                    path: dep.resolved_dir.to_string_lossy().to_string(),
                    relative: false,
                },
                version: dep.version.clone(),
                raw_version,
            },
        );
        entries.push(crate::package_config::PackageConfigEntry {
            name: dep.name.clone(),
            root_uri: crate::package_config::path_to_file_uri(&dep.resolved_dir),
            package_uri: "lib/".to_string(),
            language_version: Some(dart_language_version.to_string()),
        });
    }

    let cfg = crate::package_config::PackageConfig::new(entries);
    (lock, cfg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_flutter_build_and_hot_reload_lines() {
        assert_eq!(
            parse_build_output_line("✓ Built build/app/outputs/flutter-apk/app-debug.apk (18.4MB)"),
            Some(BuildOutputEvent::BuiltApk {
                path: "build/app/outputs/flutter-apk/app-debug.apk".to_string(),
                size_hint: Some("18.4MB".to_string()),
            })
        );
        assert_eq!(
            parse_build_output_line("Reloaded 2 of 481 libraries in 245ms."),
            Some(BuildOutputEvent::HotReloadComplete {
                elapsed_ms: Some(245),
                libraries: Some(2),
            })
        );
        assert_eq!(
            parse_build_output_line("Restarted application in 1,120ms."),
            Some(BuildOutputEvent::HotRestartComplete {
                elapsed_ms: Some(1120),
            })
        );
        assert_eq!(
            parse_build_output_line("A Dart VM Service on sdk gphone is available at: http://127.0.0.1:12345/abc=/"),
            Some(BuildOutputEvent::VmServiceUri {
                uri: "http://127.0.0.1:12345/abc=/".to_string(),
            })
        );
        assert_eq!(FlutterRunCommand::HotReload.as_stdin_bytes(), b"r");
        assert_eq!(FlutterRunCommand::HotRestart.as_stdin_bytes(), b"R");
    }

    #[test]
    fn parses_and_selects_android_device() {
        let out = "
sdk gphone64 x86 64 (mobile) • emulator-5554 • android-x64 • Android 14 (API 34) (emulator)
Windows (desktop)            • windows       • windows-x64 • Microsoft Windows 11
Chrome (web)                 • chrome        • web-javascript
";
        let devs = parse_flutter_devices_output(out);
        assert_eq!(devs.len(), 3);
        let picked = select_preferred_device(&devs).unwrap();
        assert_eq!(picked.id, "emulator-5554");
        assert!(picked.emulator);
    }

    #[test]
    fn builds_flutter_run_args() {
        let mut cfg = FlutterRunConfig::debug("App", "lib/main.dart");
        cfg.device_id = Some("emulator-5554".to_string());
        cfg.dart_defines.push(("ENV".to_string(), "dev".to_string()));
        assert_eq!(
            cfg.to_flutter_args(),
            vec![
                "run",
                "-t",
                "lib/main.dart",
                "-d",
                "emulator-5554",
                "--dart-define=ENV=dev"
            ]
        );
    }
}
