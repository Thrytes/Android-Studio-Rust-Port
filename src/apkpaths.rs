//! Locate installed APK paths for a package on a selected device serial.
//!
//! `adb shell pm path <package>` prints one line per installed APK: the base
//! APK plus any split APKs (ABI, density, language, feature modules). This
//! module parses that output and builds the matching `adb pull` commands so
//! the whole install can be copied off the device.

/// Base and split APK paths for one installed package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    pub base: String,
    pub splits: Vec<String>,
}

/// One package's installed APK paths on one device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Located {
    pub serial: String,
    pub package: String,
    pub paths: Paths,
    /// `adb pull` commands for the base and every split.
    pub pull: Vec<String>,
    /// `summary` of `paths`.
    pub summary: String,
}

/// Parse `pm path` output for `package` on `serial` and prepare the pulls.
pub fn locate(serial: &str, package: &str, output: &str) -> Located {
    let paths = parse(output);
    Located {
        pull: pull_commands(&paths),
        summary: summary(&paths),
        serial: serial.to_string(),
        package: package.to_string(),
        paths,
    }
}

/// Parse `pm path` output into base and split APK paths.
///
/// Accepts both `package:<path>` and `path: <path>` lines. The first
/// non-split APK becomes the base; splits are sorted so the result is stable
/// regardless of the order the device printed them in. When no base APK is
/// listed, `base` is empty.
pub fn parse(text: &str) -> Paths {
    let mut base = String::new();
    let mut splits = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        // Devices prefix each entry with `package:`; some tooling uses
        // `path:` instead. Lines with neither prefix are not APK paths.
        let path = match line
            .strip_prefix("package:")
            .or_else(|| line.strip_prefix("path:"))
        {
            Some(path) => path.trim(),
            None => continue,
        };
        if path.is_empty() {
            continue;
        }
        if is_split(path) {
            splits.push(path.to_string());
        } else if base.is_empty() {
            // Only the first non-split APK is the base; anything after it is
            // not part of the standard pm path output and is ignored.
            base = path.to_string();
        }
    }
    splits.sort();
    Paths { base, splits }
}

/// `pm path` command for a package on a specific device serial.
pub fn command(serial: &str, package: &str) -> String {
    format!("adb -s {serial} shell pm path {package}")
}

/// Build `adb pull` commands, base APK first, then splits.
///
/// Each APK is pulled to its own file name in the current directory.
pub fn pull_commands(paths: &Paths) -> Vec<String> {
    let mut commands = Vec::new();
    for path in std::iter::once(&paths.base).chain(paths.splits.iter()) {
        if path.is_empty() {
            continue;
        }
        commands.push(format!("adb pull {path} {}", file_name(path)));
    }
    commands
}

/// Whether an APK is a split rather than the base APK.
pub fn is_split(path: &str) -> bool {
    // Only the file name matters: directory names may contain "split" too.
    let name = file_name(path);
    name.starts_with("split_") || name.contains("split_config")
}

/// Short human-readable count, e.g. `1 base, 2 split(s)`.
pub fn summary(paths: &Paths) -> String {
    let base = usize::from(!paths.base.is_empty());
    format!("{base} base, {} split(s)", paths.splits.len())
}

/// Last segment of a device path, used as the local file name for `adb pull`.
///
/// Device paths are always POSIX-style, so splitting on `/` is correct even
/// when the host is Windows.
fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "/data/app/~~k1==/com.example.app-~~k2==/base.apk";
    const SPLIT_ARM: &str = "/data/app/~~k1==/com.example.app-~~k2==/split_config.arm64_v8a.apk";
    const SPLIT_DPI: &str = "/data/app/~~k1==/com.example.app-~~k2==/split_config.xxhdpi.apk";

    #[test]
    fn parses_base_only() {
        let paths = parse(&format!("package:{BASE}\n"));
        assert_eq!(paths.base, BASE);
        assert!(paths.splits.is_empty());
    }

    #[test]
    fn parses_base_and_splits() {
        let text = format!("package:{SPLIT_DPI}\npackage:{BASE}\npackage:{SPLIT_ARM}\n");
        let paths = parse(&text);
        assert_eq!(paths.base, BASE);
        assert_eq!(
            paths.splits,
            vec![SPLIT_ARM.to_string(), SPLIT_DPI.to_string()]
        );
    }

    #[test]
    fn parses_path_prefix_form() {
        let text = format!("path: {BASE}\npath: {SPLIT_ARM}\n");
        let paths = parse(&text);
        assert_eq!(paths.base, BASE);
        assert_eq!(paths.splits, vec![SPLIT_ARM.to_string()]);
    }

    #[test]
    fn sorts_splits() {
        let text = format!("package:{SPLIT_DPI}\npackage:{SPLIT_ARM}\n");
        let paths = parse(&text);
        assert_eq!(
            paths.splits,
            vec![SPLIT_ARM.to_string(), SPLIT_DPI.to_string()]
        );
    }

    #[test]
    fn missing_base_is_empty() {
        let paths = parse(&format!("package:{SPLIT_ARM}\n"));
        assert_eq!(paths.base, "");
        assert_eq!(paths.splits.len(), 1);
    }

    #[test]
    fn detects_split_apks() {
        assert!(is_split(SPLIT_ARM));
        assert!(is_split("/tmp/split_feature.apk"));
        assert!(is_split("/tmp/my_split_config.apk"));
        assert!(!is_split(BASE));
        assert!(!is_split("/tmp/app.apk"));
    }

    #[test]
    fn builds_pm_path_command() {
        assert_eq!(
            command("emulator-5554", "com.example.app"),
            "adb -s emulator-5554 shell pm path com.example.app"
        );
    }

    #[test]
    fn pull_commands_base_first_with_file_names() {
        let paths = Paths {
            base: BASE.to_string(),
            splits: vec![SPLIT_ARM.to_string(), SPLIT_DPI.to_string()],
        };
        assert_eq!(
            pull_commands(&paths),
            vec![
                format!("adb pull {BASE} base.apk"),
                format!("adb pull {SPLIT_ARM} split_config.arm64_v8a.apk"),
                format!("adb pull {SPLIT_DPI} split_config.xxhdpi.apk"),
            ]
        );
    }

    #[test]
    fn summarizes_counts() {
        let paths = parse(&format!(
            "package:{BASE}\npackage:{SPLIT_ARM}\npackage:{SPLIT_DPI}\n"
        ));
        assert_eq!(summary(&paths), "1 base, 2 split(s)");
        assert_eq!(summary(&parse("")), "0 base, 0 split(s)");
    }

    #[test]
    fn empty_text_has_no_paths() {
        let paths = parse("");
        assert_eq!(paths.base, "");
        assert!(paths.splits.is_empty());
        assert!(pull_commands(&paths).is_empty());
        let located = locate("emulator-5554", "com.example.app", "");
        assert_eq!(located.pull.len(), 0);
        assert_eq!(located.summary, "0 base, 0 split(s)");
    }

    #[test]
    fn locate_keeps_base_and_splits_with_their_pulls() {
        let text = format!("package:{SPLIT_ARM}\npackage:{BASE}\n");
        let located = locate("emulator-5554", "com.example.app", &text);
        assert_eq!(located.serial, "emulator-5554");
        assert_eq!(located.package, "com.example.app");
        assert_eq!(located.paths.base, BASE);
        assert_eq!(located.paths.splits, vec![SPLIT_ARM.to_string()]);
        assert_eq!(
            located.pull,
            vec![
                format!("adb pull {BASE} base.apk"),
                format!("adb pull {SPLIT_ARM} split_config.arm64_v8a.apk"),
            ]
        );
        assert_eq!(located.summary, "1 base, 1 split(s)");
    }
}
