//! Package enumeration by origin: parsing `pm list packages` output and
//! building the adb commands that target one device user.
//!
//! A package is either part of the system image or installed by the user
//! ("third-party"), and it may be disabled for the selected user. The
//! commands always pass `--user` so multi-user devices are handled
//! explicitly instead of relying on adb's default user.

/// Origin marker for packages that ship with the system image.
const SYSTEM: &str = "system";

/// Origin marker for packages installed by the user.
const THIRD_PARTY: &str = "third-party";

/// A package installed for one device user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Package {
    pub name: String,
    pub origin: String,
    pub disabled: bool,
}

/// Parse `pm list packages` output into packages sorted by name.
///
/// Each line is `package:<name>` optionally followed by an origin token
/// (`system` or `third-party`) and a `disabled` marker. A missing origin
/// defaults to third-party, since plain output only lists user-installed
/// apps; a missing `disabled` marker means enabled. Duplicate names keep the
/// first line, which is the most specific one when adb repeats a package.
pub fn parse(text: &str) -> Vec<Package> {
    let mut packages: Vec<Package> = text.lines().filter_map(parse_line).collect();
    packages.sort_by(|a, b| a.name.cmp(&b.name));
    packages.dedup_by(|a, b| a.name == b.name);
    packages
}

/// Parse one `package:` line, or `None` for chatter and malformed lines.
fn parse_line(line: &str) -> Option<Package> {
    // adb shell output can carry CRLF; the CR belongs to the line ending.
    let line = line.trim();
    let rest = line.strip_prefix("package:")?;
    let mut tokens = rest.split_whitespace();
    let name = tokens.next()?;

    let mut package = Package {
        name: name.to_string(),
        origin: THIRD_PARTY.to_string(),
        disabled: false,
    };
    for token in tokens {
        match token {
            SYSTEM => package.origin = SYSTEM.to_string(),
            THIRD_PARTY => package.origin = THIRD_PARTY.to_string(),
            "disabled" => package.disabled = true,
            // pm may add flags we do not model yet; ignoring them keeps the
            // rest of the line useful instead of dropping the package.
            _ => {}
        }
    }
    Some(package)
}

/// Packages whose origin equals `origin`, in input order.
pub fn by_origin<'a>(packages: &'a [Package], origin: &str) -> Vec<&'a Package> {
    packages.iter().filter(|p| p.origin == origin).collect()
}

/// Packages that are not disabled for the selected user.
pub fn enabled(packages: &[Package]) -> Vec<&Package> {
    packages.iter().filter(|p| !p.disabled).collect()
}

/// Command listing the packages installed for `user`.
pub fn user_command(user: u32) -> String {
    format!("adb shell pm list packages --user {user}")
}

/// Command uninstalling `package` for `user` only.
pub fn uninstall_command(package: &str, user: u32) -> String {
    format!("adb shell pm uninstall --user {user} {package}")
}

/// Command enabling `package` for `user` only.
pub fn enable_command(package: &str, user: u32) -> String {
    format!("adb shell pm enable --user {user} {package}")
}

/// Command disabling `package` for `user` only.
pub fn disable_command(package: &str, user: u32) -> String {
    format!("adb shell pm disable-user --user {user} {package}")
}

/// One display line per package: name, origin and enabled state.
pub fn rows(packages: &[Package]) -> Vec<String> {
    packages
        .iter()
        .map(|package| {
            format!(
                "{:<40} {:<12} {}",
                package.name,
                package.origin,
                if package.disabled {
                    "disabled"
                } else {
                    "enabled"
                }
            )
        })
        .collect()
}

/// Combined filter: optional origin and whether disabled packages are kept.
pub fn filter<'a>(
    packages: &'a [Package],
    origin: Option<&str>,
    include_disabled: bool,
) -> Vec<&'a Package> {
    packages
        .iter()
        .filter(|package| origin.is_none_or(|origin| package.origin == origin))
        .filter(|package| include_disabled || !package.disabled)
        .collect()
}

/// One-line overview, e.g.
/// `12 package(s): 8 system, 3 third-party, 1 disabled`.
///
/// A disabled package is counted both in its origin and in `disabled`.
pub fn summary(packages: &[Package]) -> String {
    let system = packages.iter().filter(|p| p.origin == SYSTEM).count();
    let third_party = packages.iter().filter(|p| p.origin == THIRD_PARTY).count();
    let disabled = packages.iter().filter(|p| p.disabled).count();
    format!(
        "{} package(s): {} system, {} third-party, {} disabled",
        packages.len(),
        system,
        third_party,
        disabled
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_two_lines_with_origin_and_disabled() {
        let text = "\
package:com.app system
package:com.other third-party disabled
";
        let packages = parse(text);
        assert_eq!(packages.len(), 2);
        assert_eq!(packages[0].name, "com.app");
        assert_eq!(packages[0].origin, "system");
        assert!(!packages[0].disabled);
        assert_eq!(packages[1].name, "com.other");
        assert_eq!(packages[1].origin, "third-party");
        assert!(packages[1].disabled);
    }

    #[test]
    fn plain_line_defaults_to_third_party_enabled() {
        let packages = parse("package:com.app\n");
        assert_eq!(packages.len(), 1);
        assert_eq!(packages[0].origin, "third-party");
        assert!(!packages[0].disabled);
    }

    #[test]
    fn dedupes_and_sorts_by_name() {
        let text = "\
package:com.z system
package:com.a
package:com.z third-party disabled
";
        let packages = parse(text);
        assert_eq!(packages.len(), 2);
        assert_eq!(packages[0].name, "com.a");
        // The first com.z line wins over the later duplicate.
        assert_eq!(packages[1].origin, "system");
        assert!(!packages[1].disabled);
    }

    #[test]
    fn filters_by_origin() {
        let packages = parse("package:com.sys system\npackage:com.user\n");
        let system = by_origin(&packages, "system");
        assert_eq!(system.len(), 1);
        assert_eq!(system[0].name, "com.sys");
        let third_party = by_origin(&packages, "third-party");
        assert_eq!(third_party.len(), 1);
        assert_eq!(third_party[0].name, "com.user");
        assert!(by_origin(&packages, "unknown").is_empty());
    }

    #[test]
    fn filters_enabled() {
        let packages = parse("package:com.on\npackage:com.off disabled\n");
        let enabled = enabled(&packages);
        assert_eq!(enabled.len(), 1);
        assert_eq!(enabled[0].name, "com.on");
    }

    #[test]
    fn builds_user_command() {
        assert_eq!(user_command(10), "adb shell pm list packages --user 10");
    }

    #[test]
    fn builds_uninstall_command() {
        assert_eq!(
            uninstall_command("com.app", 0),
            "adb shell pm uninstall --user 0 com.app"
        );
    }

    #[test]
    fn summarizes_counts() {
        let packages =
            parse("package:com.a system\npackage:com.b system disabled\npackage:com.c\n");
        assert_eq!(
            summary(&packages),
            "3 package(s): 2 system, 1 third-party, 1 disabled"
        );
    }

    #[test]
    fn handles_empty_input() {
        let packages = parse("");
        assert!(packages.is_empty());
        assert!(by_origin(&packages, "system").is_empty());
        assert!(enabled(&packages).is_empty());
        assert_eq!(
            summary(&packages),
            "0 package(s): 0 system, 0 third-party, 0 disabled"
        );
    }

    #[test]
    fn rows_mark_origin_and_state() {
        let packages = parse("package:com.a system\npackage:com.b disabled\n");
        let lines = rows(&packages);
        assert_eq!(lines.len(), 2);
        assert!(lines[0].starts_with("com.a"));
        assert!(lines[0].contains("system"));
        assert!(lines[0].ends_with("enabled"));
        assert!(lines[1].contains("third-party"));
        assert!(lines[1].ends_with("disabled"));
        assert!(rows(&[]).is_empty());
    }

    #[test]
    fn filter_combines_origin_and_disabled() {
        let packages =
            parse("package:com.sys1 system\npackage:com.sys2 system disabled\npackage:com.user\n");
        let system = filter(&packages, Some("system"), true);
        assert_eq!(system.len(), 2);
        let system_enabled = filter(&packages, Some("system"), false);
        assert_eq!(system_enabled.len(), 1);
        assert_eq!(system_enabled[0].name, "com.sys1");
        // No origin keeps every enabled package.
        assert_eq!(filter(&packages, None, false).len(), 2);
        assert_eq!(filter(&packages, Some("unknown"), true).len(), 0);
    }

    #[test]
    fn enable_and_disable_commands_name_user() {
        assert_eq!(
            enable_command("com.app", 10),
            "adb shell pm enable --user 10 com.app"
        );
        assert_eq!(
            disable_command("com.app", 10),
            "adb shell pm disable-user --user 10 com.app"
        );
    }
}
