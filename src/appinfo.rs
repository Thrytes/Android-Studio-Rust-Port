//! Application info screen for the Device Manager (RS-593).
//!
//! Opening an installed app's system details page is one adb intent, but the
//! surrounding checks matter: the package name is embedded in a shell command,
//! so it is validated first, and the dumped package block is parsed to confirm
//! which build the page will show. Everything is std only and free of crate
//! references, so the file can be compiled and tested on its own as a crate
//! root.

/// Intent action that opens the per-package details page in system settings.
const DETAILS_ACTION: &str = "android.settings.APPLICATION_DETAILS_SETTINGS";

/// Markers used by `dumpsys package` and package listings.
const PACKAGE_PREFIX: &str = "Package [";
const FLAGS_PREFIX: &str = "pkgFlags=[";
const SYSTEM_MARKER: &str = "System package";

/// adb command that opens system settings directly on `package`'s details.
pub fn command(serial: &str, package: &str) -> String {
    format!("adb -s {serial} shell am start -a {DETAILS_ACTION} -d package:{package}")
}

/// Parse (package, versionName) from a dumped package block.
///
/// A dump can list several packages, so the header is tracked while scanning:
/// a `versionName=` line is only paired with the `Package [name]` block it
/// appears in, never with an earlier package.
pub fn parse(text: &str) -> Option<(String, String)> {
    let mut package: Option<String> = None;

    for line in text.lines() {
        let line = line.trim();

        if let Some(rest) = line.strip_prefix(PACKAGE_PREFIX) {
            // The header may continue with a hash or user id after `]`; only
            // the bracketed name is the package identifier.
            if let Some((name, _)) = rest.split_once(']') {
                let name = name.trim();
                package = (!name.is_empty()).then(|| name.to_string());
            }
        } else if let Some(version) = line.strip_prefix("versionName=") {
            if let Some(package) = &package {
                let version = version.trim();
                if !version.is_empty() {
                    return Some((package.clone(), version.to_string()));
                }
            }
        }
    }

    None
}

/// Whether `package` is a dotted Android identifier.
///
/// Android requires at least two segments and each segment to start with a
/// letter, followed only by letters, digits or underscores. Checking this
/// before building a command keeps separators and shell metacharacters out of
/// the adb invocation.
pub fn validate(package: &str) -> bool {
    if !package.contains('.') {
        return false;
    }

    package.split('.').all(|segment| {
        let mut chars = segment.chars();
        matches!(chars.next(), Some(first) if first.is_ascii_alphabetic())
            && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

/// One-line label for the details action.
pub fn summary(package: &str) -> String {
    format!("details for {package}")
}

/// What opening the details page will do for one package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenPlan {
    pub package: String,
    /// Intent command.
    pub command: String,
    /// Package and version read from the dump, when present.
    pub installed: Option<(String, String)>,
    /// True when the dump marks the package as preinstalled.
    pub system: bool,
    /// One-line state for the dialog.
    pub summary: String,
}

/// Prepare the details intent for `package` against a `dumpsys package` dump.
///
/// An invalid identifier is refused before any command is built. A package
/// the dump does not contain is still planned - the intent would open an
/// error page on the device - but the summary says it was not found instead
/// of pretending it is installed.
pub fn open_plan(serial: &str, package: &str, dump: &str) -> Result<OpenPlan, String> {
    let package = package.trim();
    if !validate(package) {
        return Err(format!("invalid package name: {package:?}"));
    }
    let installed = parse(dump);
    let system = is_system(dump);
    let summary = match &installed {
        Some((name, version)) if name == package => format!(
            "{package} {version}{}",
            if system { " (system)" } else { "" }
        ),
        Some((name, version)) => format!("{package}: dump shows {name} {version}"),
        None => format!("{package}: not found in the dump"),
    };
    Ok(OpenPlan {
        command: command(serial, package),
        installed,
        system,
        summary,
        package: package.to_string(),
    })
}

/// Whether the dump describes a system (preinstalled) package.
///
/// Two spellings appear across Android releases: the `SYSTEM` token inside the
/// `pkgFlags=[ ... ]` list, and the prose `System package` marker. The flag
/// list is token-matched because `SYSTEM` shares the brackets with other flags.
pub fn is_system(text: &str) -> bool {
    text.contains(SYSTEM_MARKER)
        || text.lines().any(|line| {
            let Some((_, rest)) = line.split_once(FLAGS_PREFIX) else {
                return false;
            };
            let Some((flags, _)) = rest.split_once(']') else {
                return false;
            };
            flags.split_whitespace().any(|flag| flag == "SYSTEM")
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const DUMP: &str = "\
Packages:
  Package [com.example.app] (abc123):
    userId=10123
    versionName=1.4.2
    pkgFlags=[ HAS_CODE ALLOW_CLEAR_USER_DATA ]
";

    #[test]
    fn command_targets_the_serial_and_package() {
        assert_eq!(
            command("emulator-5554", "com.example.app"),
            "adb -s emulator-5554 shell am start -a android.settings.APPLICATION_DETAILS_SETTINGS -d package:com.example.app"
        );
    }

    #[test]
    fn parse_reads_the_package_and_version() {
        assert_eq!(
            parse(DUMP),
            Some(("com.example.app".to_string(), "1.4.2".to_string()))
        );
    }

    #[test]
    fn parse_returns_none_without_a_package_block() {
        assert_eq!(parse("versionName=1.4.2"), None);
    }

    #[test]
    fn validate_accepts_a_dotted_identifier() {
        assert!(validate("com.example.app"));
        assert!(validate("com.example_app2"));
    }

    #[test]
    fn validate_rejects_a_single_segment() {
        assert!(!validate("example"));
    }

    #[test]
    fn validate_rejects_empty_and_malformed_identifiers() {
        assert!(!validate(""));
        assert!(!validate("com..app"));
        assert!(!validate("com.app."));
        assert!(!validate("com.1app"));
    }

    #[test]
    fn summary_names_the_package() {
        assert_eq!(summary("com.example.app"), "details for com.example.app");
    }

    #[test]
    fn is_system_reads_the_flag_list() {
        assert!(is_system("    pkgFlags=[ SYSTEM ]"));
    }

    #[test]
    fn is_system_reads_the_prose_marker() {
        assert!(is_system("System package"));
    }

    #[test]
    fn is_system_is_false_for_user_packages() {
        assert!(!is_system("    pkgFlags=[ HAS_CODE ALLOW_CLEAR_USER_DATA ]"));
    }

    #[test]
    fn empty_text_yields_no_findings() {
        assert_eq!(parse(""), None);
        assert!(!is_system(""));
        assert!(!validate(""));
        assert!(open_plan("emulator-5554", "", "").is_err());
    }

    #[test]
    fn open_plan_names_the_installed_version() {
        let plan = open_plan("emulator-5554", "com.example.app", DUMP).unwrap();
        assert_eq!(
            plan.command,
            command("emulator-5554", "com.example.app")
        );
        assert_eq!(
            plan.installed,
            Some(("com.example.app".to_string(), "1.4.2".to_string()))
        );
        assert!(!plan.system);
        assert_eq!(plan.summary, "com.example.app 1.4.2");
    }

    #[test]
    fn open_plan_flags_system_and_missing_packages() {
        let system = format!("{DUMP}    pkgFlags=[ SYSTEM HAS_CODE ]\n");
        let plan = open_plan("serial", "com.example.app", &system).unwrap();
        assert!(plan.system);
        assert!(plan.summary.ends_with("(system)"));

        let missing = open_plan("serial", "com.other.app", DUMP).unwrap();
        assert_eq!(missing.installed.unwrap().0, "com.example.app");
        assert!(missing.summary.contains("dump shows com.example.app"));

        let absent = open_plan("serial", "com.other.app", "").unwrap();
        assert!(absent.installed.is_none());
        assert!(absent.summary.ends_with("not found in the dump"));
    }
}
