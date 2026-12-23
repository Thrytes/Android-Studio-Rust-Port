//! Uninstall for one device user: parsing per-user install lists and removing
//! a package from a secondary user without touching the owner.
//!
//! `pm` prints installs grouped under `User <id>:` headers on multi-user
//! devices. Uninstalling with `--user <id>` only removes the package for that
//! user, so the owner's copy must still be there afterwards; these helpers
//! model that list and answer the question directly.

/// One package installed for one device user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    pub user: u32,
    pub package: String,
}

/// Parse per-user `pm` output into installs sorted by user, then package.
///
/// Each `User <id>:` header selects the user for the `package:<name>` lines
/// that follow it. Lines before the first header, chatter and malformed
/// headers are ignored. Duplicates are collapsed because adb can repeat a
/// package when several flags match the same install.
pub fn parse(text: &str) -> Vec<Installed> {
    let mut entries: Vec<Installed> = Vec::new();
    let mut user: Option<u32> = None;
    for line in text.lines() {
        // adb shell output can carry CRLF; the CR belongs to the line ending.
        let line = line.trim();
        if let Some(id) = parse_user_header(line) {
            user = Some(id);
        } else if let Some(package) = line.strip_prefix("package:") {
            // A package line is only meaningful once a header set the user.
            if let (Some(user), false) = (user, package.is_empty()) {
                entries.push(Installed {
                    user,
                    package: package.to_string(),
                });
            }
        }
    }
    entries.sort_by(|a, b| a.user.cmp(&b.user).then_with(|| a.package.cmp(&b.package)));
    entries.dedup_by(|a, b| a.user == b.user && a.package == b.package);
    entries
}

/// Parse a `User <id>:` header, or `None` for any other line.
fn parse_user_header(line: &str) -> Option<u32> {
    let rest = line.strip_prefix("User ")?;
    let id = rest.strip_suffix(':')?.trim();
    id.parse().ok()
}

/// Command uninstalling `package` for `user` only.
pub fn uninstall_command(package: &str, user: u32) -> String {
    format!("adb shell pm uninstall --user {user} {package}")
}

/// Whether `package` is installed for `user`.
pub fn installed_for(entries: &[Installed], package: &str, user: u32) -> bool {
    entries
        .iter()
        .any(|entry| entry.user == user && entry.package == package)
}

/// Whether `package` is still installed for the owner (user 0).
pub fn remains_for_owner(entries: &[Installed], package: &str) -> bool {
    installed_for(entries, package, 0)
}

/// Entries without `package` for `user`; every other install is kept.
///
/// The input is expected to be sorted, so filtering preserves that order.
pub fn remove(entries: &[Installed], package: &str, user: u32) -> Vec<Installed> {
    entries
        .iter()
        .filter(|entry| !(entry.user == user && entry.package == package))
        .cloned()
        .collect()
}

/// Distinct user ids, sorted, for a user picker.
pub fn users(entries: &[Installed]) -> Vec<u32> {
    let mut users: Vec<u32> = entries.iter().map(|entry| entry.user).collect();
    users.sort_unstable();
    users.dedup();
    users
}

/// Packages installed for `user`, sorted.
pub fn packages_for(entries: &[Installed], user: u32) -> Vec<&str> {
    let mut packages: Vec<&str> = entries
        .iter()
        .filter(|entry| entry.user == user)
        .map(|entry| entry.package.as_str())
        .collect();
    packages.sort_unstable();
    packages.dedup();
    packages
}

/// Check the list after uninstalling `package` from `user`.
///
/// The package must be gone for that user, the owner's copy must not have
/// disappeared, and no other install may be lost: an uninstall that also
/// removed something else is a failure even when the target is gone.
pub fn verify_removal(
    before: &[Installed],
    after: &[Installed],
    package: &str,
    user: u32,
) -> Result<(), String> {
    if installed_for(after, package, user) {
        return Err(format!("{package} is still installed for user {user}"));
    }
    if remains_for_owner(before, package) && !remains_for_owner(after, package) {
        return Err(format!("owner copy of {package} disappeared"));
    }
    for entry in before {
        if entry.user == user && entry.package == package {
            continue;
        }
        if !installed_for(after, &entry.package, entry.user) {
            return Err(format!(
                "{} for user {} disappeared",
                entry.package, entry.user
            ));
        }
    }
    Ok(())
}

/// One-line overview, e.g.
/// `6 install(s) for 3 package(s) across 2 user(s)`.
///
/// A package installed for two users counts once in the package total but
/// twice in the install total.
pub fn summary(entries: &[Installed]) -> String {
    let mut packages: Vec<&str> = entries.iter().map(|entry| entry.package.as_str()).collect();
    packages.sort_unstable();
    packages.dedup();
    let mut users: Vec<u32> = entries.iter().map(|entry| entry.user).collect();
    users.sort_unstable();
    users.dedup();
    format!(
        "{} install(s) for {} package(s) across {} user(s)",
        entries.len(),
        packages.len(),
        users.len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const TWO_USERS: &str = "\
User 0:
  package:com.owner
  package:com.shared
User 10:
  package:com.shared
  package:com.secondary
";

    #[test]
    fn parses_two_users_sorted_by_user_then_package() {
        let entries = parse(TWO_USERS);
        assert_eq!(entries.len(), 4);
        assert_eq!(
            entries[0],
            Installed {
                user: 0,
                package: "com.owner".to_string()
            }
        );
        assert_eq!(entries[1].package, "com.shared");
        assert_eq!(entries[2].user, 10);
        assert_eq!(entries[2].package, "com.secondary");
        assert_eq!(entries[3].package, "com.shared");
    }

    #[test]
    fn dedupes_repeated_installs() {
        let entries =
            parse("User 0:\npackage:com.app\npackage:com.app\nUser 10:\npackage:com.app\n");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].user, 0);
        assert_eq!(entries[1].user, 10);
    }

    #[test]
    fn finds_installed_and_missing() {
        let entries = parse(TWO_USERS);
        assert!(installed_for(&entries, "com.shared", 10));
        assert!(!installed_for(&entries, "com.owner", 10));
        assert!(!installed_for(&entries, "com.absent", 0));
    }

    #[test]
    fn remains_for_owner_true_and_false() {
        let entries = parse(TWO_USERS);
        assert!(remains_for_owner(&entries, "com.shared"));
        assert!(!remains_for_owner(&entries, "com.secondary"));
    }

    #[test]
    fn remove_keeps_owner_copy() {
        let entries = parse(TWO_USERS);
        let left = remove(&entries, "com.shared", 10);
        assert!(!installed_for(&left, "com.shared", 10));
        assert!(remains_for_owner(&left, "com.shared"));
        // Unrelated installs for the same user survive.
        assert!(installed_for(&left, "com.secondary", 10));
        assert_eq!(left.len(), 3);
    }

    #[test]
    fn builds_uninstall_command() {
        assert_eq!(
            uninstall_command("com.app", 10),
            "adb shell pm uninstall --user 10 com.app"
        );
    }

    #[test]
    fn summarizes_installs_packages_and_users() {
        let entries = parse(
            "User 0:\npackage:com.a\npackage:com.b\nUser 10:\npackage:com.a\n\
             package:com.c\nUser 11:\npackage:com.a\npackage:com.d\n",
        );
        assert_eq!(
            summary(&entries),
            "6 install(s) for 4 package(s) across 3 user(s)"
        );
    }

    #[test]
    fn users_and_packages_for_one_user() {
        let entries = parse(TWO_USERS);
        assert_eq!(users(&entries), vec![0, 10]);
        assert_eq!(
            packages_for(&entries, 10),
            vec!["com.secondary", "com.shared"]
        );
        assert!(packages_for(&entries, 99).is_empty());
        assert!(users(&[]).is_empty());
    }

    #[test]
    fn verify_removal_accepts_a_clean_secondary_uninstall() {
        let before = parse(TWO_USERS);
        let after = remove(&before, "com.shared", 10);
        assert_eq!(verify_removal(&before, &after, "com.shared", 10), Ok(()));
    }

    #[test]
    fn verify_removal_rejects_side_effects() {
        let before = parse(TWO_USERS);
        // Still there for the secondary user.
        let unchanged = before.clone();
        assert!(verify_removal(&before, &unchanged, "com.shared", 10)
            .unwrap_err()
            .contains("still installed"));
        // The owner copy vanished too.
        let owner_gone = remove(&remove(&before, "com.shared", 10), "com.shared", 0);
        assert!(verify_removal(&before, &owner_gone, "com.shared", 10)
            .unwrap_err()
            .contains("owner copy"));
        // An unrelated install disappeared.
        let collateral = remove(&remove(&before, "com.shared", 10), "com.secondary", 10);
        assert!(verify_removal(&before, &collateral, "com.shared", 10)
            .unwrap_err()
            .contains("com.secondary"));
    }

    #[test]
    fn handles_empty_input() {
        let entries = parse("");
        assert!(entries.is_empty());
        assert!(!installed_for(&entries, "com.app", 0));
        assert!(!remains_for_owner(&entries, "com.app"));
        assert!(remove(&entries, "com.app", 0).is_empty());
        assert_eq!(
            summary(&entries),
            "0 install(s) for 0 package(s) across 0 user(s)"
        );
    }
}
