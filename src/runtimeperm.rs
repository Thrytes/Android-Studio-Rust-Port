//! Runtime permission management for a debug fixture.
//!
//! A fixture dump is one line per permission:
//! `com.app.permission.CAMERA granted=true policy=false`. The commands wrap
//! `adb shell pm grant|revoke`, and the comparison helpers prove that a revoked
//! permission is asked for again instead of being served from a cached grant.
//! `policy=true` marks a permission fixed by device policy, which `pm revoke`
//! cannot take away.
//!
//! The module is std only and stands alone as its own crate root.

/// One permission as reported by the fixture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Permission {
    pub name: String,
    pub granted: bool,
    /// True when device policy fixes the permission, so it cannot be revoked.
    pub policy: bool,
}

/// Parse a fixture dump, sorted by permission name.
///
/// Lines without a `granted=` field are skipped so headers such as
/// `Permissions:` do not become permissions with made-up defaults.
pub fn parse(text: &str) -> Vec<Permission> {
    let mut permissions: Vec<Permission> = text
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let name = fields.next()?;
            let mut granted = None;
            let mut policy = false;
            for field in fields {
                match field.split_once('=') {
                    Some(("granted", value)) => granted = Some(value == "true"),
                    Some(("policy", value)) => policy = value == "true",
                    _ => {}
                }
            }
            Some(Permission {
                name: name.to_string(),
                granted: granted?,
                policy,
            })
        })
        .collect();
    permissions.sort_by(|a, b| a.name.cmp(&b.name));
    permissions
}

/// The command that grants one permission to a package.
pub fn grant_command(package: &str, permission: &str) -> String {
    format!("adb shell pm grant {package} {permission}")
}

/// The command that revokes one permission from a package.
pub fn revoke_command(package: &str, permission: &str) -> String {
    format!("adb shell pm revoke {package} {permission}")
}

/// Whether a revoke would actually change anything: the permission must be
/// granted and not fixed by policy.
pub fn revokable(permission: &Permission) -> bool {
    permission.granted && !permission.policy
}

/// Permissions a revoke can actually take away, in dump order.
pub fn revoke_targets(permissions: &[Permission]) -> Vec<&Permission> {
    permissions.iter().filter(|p| revokable(p)).collect()
}

/// Commands that revoke every revokable permission.
pub fn revoke_commands(package: &str, permissions: &[Permission]) -> Vec<String> {
    revoke_targets(permissions)
        .into_iter()
        .map(|permission| revoke_command(package, &permission.name))
        .collect()
}

/// Granted permissions fixed by device policy: they cannot be tested by a
/// revoke, so the dialog lists them as blocked instead of pretending.
pub fn policy_blocked(permissions: &[Permission]) -> Vec<String> {
    permissions
        .iter()
        .filter(|p| p.granted && p.policy)
        .map(|p| p.name.clone())
        .collect()
}

/// Names granted before the revoke and not granted after it, sorted.
///
/// A permission missing from `after` counts as not granted: the fixture only
/// lists what the app still holds.
pub fn asks_again(before: &[Permission], after: &[Permission]) -> Vec<String> {
    let mut names: Vec<String> = before
        .iter()
        .filter(|p| p.granted)
        .filter(|p| !after.iter().any(|a| a.name == p.name && a.granted))
        .map(|p| p.name.clone())
        .collect();
    names.sort();
    names
}

/// One-line result of a revoke check, e.g. `3 permission(s): 1 revoked, 2 still granted`.
pub fn summary(before: &[Permission], after: &[Permission]) -> String {
    let total = before.len();
    let revoked = asks_again(before, after).len();
    // asks_again only reports permissions that were in `before`, so this cannot
    // underflow.
    format!(
        "{total} permission(s): {revoked} revoked, {} still granted",
        total - revoked
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn perm(name: &str, granted: bool, policy: bool) -> Permission {
        Permission {
            name: name.to_string(),
            granted,
            policy,
        }
    }

    const DUMP: &str = "\
com.app.permission.CONTACTS granted=true policy=false
com.app.permission.CAMERA granted=true policy=false
";

    #[test]
    fn parse_two_sorted_by_name() {
        let parsed = parse(DUMP);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].name, "com.app.permission.CAMERA");
        assert!(parsed[0].granted);
        assert!(!parsed[0].policy);
        assert_eq!(parsed[1].name, "com.app.permission.CONTACTS");
    }

    #[test]
    fn parse_reads_policy_and_granted_flags() {
        let parsed = parse("com.app.permission.CAMERA granted=false policy=true\n");
        assert_eq!(parsed, vec![perm("com.app.permission.CAMERA", false, true)]);
    }

    #[test]
    fn grant_command_names_package_and_permission() {
        assert_eq!(
            grant_command("dev.rstudio.fixture.free", "android.permission.CAMERA"),
            "adb shell pm grant dev.rstudio.fixture.free android.permission.CAMERA"
        );
    }

    #[test]
    fn revoke_command_names_package_and_permission() {
        assert_eq!(
            revoke_command("dev.rstudio.fixture.free", "android.permission.CAMERA"),
            "adb shell pm revoke dev.rstudio.fixture.free android.permission.CAMERA"
        );
    }

    #[test]
    fn granted_permission_is_revokable() {
        assert!(revokable(&perm("com.app.permission.CAMERA", true, false)));
    }

    #[test]
    fn policy_fixed_permission_is_not_revokable() {
        assert!(!revokable(&perm("com.app.permission.CAMERA", true, true)));
    }

    #[test]
    fn missing_grant_is_not_revokable() {
        assert!(!revokable(&perm("com.app.permission.CAMERA", false, false)));
    }

    #[test]
    fn revoked_permission_is_asked_again() {
        let before = vec![
            perm("com.app.permission.CAMERA", true, false),
            perm("com.app.permission.CONTACTS", true, false),
        ];
        let after = vec![
            perm("com.app.permission.CAMERA", false, false),
            perm("com.app.permission.CONTACTS", true, false),
        ];
        assert_eq!(
            asks_again(&before, &after),
            vec!["com.app.permission.CAMERA".to_string()]
        );
    }

    #[test]
    fn unchanged_permissions_ask_nothing() {
        let before = vec![perm("com.app.permission.CAMERA", true, false)];
        assert!(asks_again(&before, &before).is_empty());
    }

    #[test]
    fn summary_counts_revoked_and_still_granted() {
        let before = vec![
            perm("com.app.permission.CAMERA", true, false),
            perm("com.app.permission.CONTACTS", true, false),
            perm("com.app.permission.LOCATION", true, false),
        ];
        let after = vec![
            perm("com.app.permission.CAMERA", false, false),
            perm("com.app.permission.CONTACTS", true, false),
            perm("com.app.permission.LOCATION", true, false),
        ];
        assert_eq!(
            summary(&before, &after),
            "3 permission(s): 1 revoked, 2 still granted"
        );
    }

    #[test]
    fn empty_inputs_summarise_to_zero() {
        assert!(parse("").is_empty());
        assert!(asks_again(&[], &[]).is_empty());
        assert_eq!(
            summary(&[], &[]),
            "0 permission(s): 0 revoked, 0 still granted"
        );
        assert!(revoke_targets(&[]).is_empty());
        assert!(revoke_commands("pkg", &[]).is_empty());
        assert!(policy_blocked(&[]).is_empty());
    }

    #[test]
    fn revoke_plan_skips_policy_and_ungranted() {
        let permissions = vec![
            perm("com.app.permission.CAMERA", true, false),
            perm("com.app.permission.CONTACTS", true, true),
            perm("com.app.permission.LOCATION", false, false),
        ];
        let targets = revoke_targets(&permissions);
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].name, "com.app.permission.CAMERA");
        assert_eq!(
            revoke_commands("dev.rstudio.fixture.free", &permissions),
            vec![
                "adb shell pm revoke dev.rstudio.fixture.free com.app.permission.CAMERA"
                    .to_string()
            ]
        );
        assert_eq!(
            policy_blocked(&permissions),
            vec!["com.app.permission.CONTACTS".to_string()]
        );
    }
}
