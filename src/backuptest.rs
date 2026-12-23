//! Application backup and restore testing (RS-582).
//!
//! Exercises a supported Android backup transport against a disposable
//! fixture: the helpers build the `bmgr backupnow` / `bmgr restore` commands,
//! read the transport set tokens printed by `bmgr list sets`, check the backup
//! file header magic, and compare the SharedPreferences snapshot taken after a
//! reinstall with the one taken before. Everything is std only and free of
//! crate references, so the file can be compiled and tested on its own as a
//! crate root.

/// Front magic of an Android backup file.
const BACKUP_MAGIC: &[u8] = b"ANDROID BACKUP";

/// Label reported for a recognized backup header.
const SUPPORTED_VERSION: &str = "Android backup v1";

/// adb command that starts an incremental backup of `package`.
pub fn backup_command(package: &str) -> String {
    format!("adb shell bmgr backupnow {package}")
}

/// adb command that restores `package` from the transport set `token`.
pub fn restore_command(package: &str, token: u64) -> String {
    format!("adb shell bmgr restore {token} {package}")
}

/// Transport set tokens from `bmgr list sets` output.
///
/// Each line looks like `1 : com.app (backup)`; the number before the colon is
/// the token that `bmgr restore` takes, and the first word after it is the
/// package. Lines without a numeric token and a package (headers, blank lines)
/// are ignored. The result is sorted so callers see a stable order regardless
/// of how the device prints the sets.
pub fn parse_tokens(text: &str) -> Vec<(u64, String)> {
    let mut sets = Vec::new();
    for line in text.lines() {
        let Some((token, rest)) = line.split_once(':') else {
            continue;
        };
        let Ok(token) = token.trim().parse::<u64>() else {
            continue;
        };
        // The package name ends at the first space or at the transport
        // annotation in parentheses, e.g. `com.app (backup)`.
        let package: String = rest
            .trim_start()
            .chars()
            .take_while(|c| !c.is_whitespace() && *c != '(')
            .collect();
        if !package.is_empty() {
            sets.push((token, package));
        }
    }
    sets.sort();
    sets
}

/// Version label for a backup file header.
///
/// The file starts with the ASCII magic `ANDROID BACKUP`; anything else is not
/// an Android backup and is rejected before a restore is attempted. This port
/// targets the v1 transport, so a recognized magic reports that version.
pub fn parse_backup_header(magic: &[u8]) -> Result<String, String> {
    let rest = magic.strip_prefix(BACKUP_MAGIC);
    match rest {
        // The magic may stand alone or be followed by the header line break.
        Some(rest) if rest.is_empty() || rest[0] == b'\n' || rest[0] == b'\r' => {
            Ok(SUPPORTED_VERSION.to_string())
        }
        _ => Err("not an Android backup: expected ANDROID BACKUP magic".to_string()),
    }
}

/// Whether every preference kept its value across the reinstall.
///
/// SharedPreferences are keyed, so order is irrelevant and both snapshots are
/// compared as sorted pairs. Extra keys after the restore also fail the check,
/// because a restore should reproduce the snapshot exactly.
pub fn prefs_restored(before: &[(String, String)], after: &[(String, String)]) -> bool {
    sorted(before) == sorted(after)
}

/// Human-readable differences between the two snapshots, sorted.
///
/// One line per key: a changed value shows both sides, a key that vanished is
/// reported as missing, and a key that only exists after the restore is added.
pub fn diff_prefs(before: &[(String, String)], after: &[(String, String)]) -> Vec<String> {
    let mut lines = Vec::new();
    for (key, old) in before {
        match after.iter().find(|(after_key, _)| after_key == key) {
            Some((_, new)) if new == old => {}
            Some((_, new)) => lines.push(format!("{key}: {old} -> {new}")),
            None => lines.push(format!("{key}: missing after restore")),
        }
    }
    for (key, _) in after {
        if !before.iter().any(|(before_key, _)| before_key == key) {
            lines.push(format!("{key}: added"));
        }
    }
    lines.sort();
    lines
}

/// One-line restore verdict: total preferences, restored and changed counts.
///
/// The baseline is the snapshot taken before the reinstall, so
/// `restored + changed` always equals the reported total. A preference that is
/// gone after the restore was not restored and therefore counts as changed.
pub fn summary(before: &[(String, String)], after: &[(String, String)]) -> String {
    let total = before.len();
    let restored = before
        .iter()
        .filter(|(key, value)| {
            after
                .iter()
                .any(|(after_key, after_value)| after_key == key && after_value == value)
        })
        .count();
    let changed = total - restored;
    format!("{total} preference(s): {restored} restored, {changed} changed")
}

/// One prepared restore check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestorePlan {
    /// Token `bmgr restore` takes.
    pub token: u64,
    /// `bmgr restore` command.
    pub command: String,
    /// Preferences that will not match after the restore.
    pub differences: Vec<String>,
    /// True when the snapshots match exactly.
    pub restored: bool,
    /// One-line verdict.
    pub summary: String,
}

/// Prepare a restore for `package` from `bmgr list sets` output.
///
/// The backup header is checked first: a non-Android file must never reach a
/// restore. Errors when no transport set belongs to the package, so a restore
/// is never sent with a wrong or missing token.
pub fn restore_plan(
    sets: &str,
    package: &str,
    backup_header: &[u8],
    before: &[(String, String)],
    after: &[(String, String)],
) -> Result<RestorePlan, String> {
    parse_backup_header(backup_header)?;
    let token = parse_tokens(sets)
        .into_iter()
        .find(|(_, name)| name == package)
        .map(|(token, _)| token)
        .ok_or_else(|| format!("no backup set for {package}"))?;
    Ok(RestorePlan {
        token,
        command: restore_command(package, token),
        differences: diff_prefs(before, after),
        restored: prefs_restored(before, after),
        summary: summary(before, after),
    })
}

fn sorted(prefs: &[(String, String)]) -> Vec<(String, String)> {
    let mut sorted = prefs.to_vec();
    sorted.sort();
    sorted
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(key: &str, value: &str) -> (String, String) {
        (key.to_string(), value.to_string())
    }

    #[test]
    fn backup_command_uses_bmgr_backupnow() {
        assert_eq!(
            backup_command("com.example.app"),
            "adb shell bmgr backupnow com.example.app"
        );
    }

    #[test]
    fn restore_command_passes_the_token_and_package() {
        assert_eq!(
            restore_command("com.example.app", 42),
            "adb shell bmgr restore 42 com.example.app"
        );
    }

    #[test]
    fn parse_tokens_reads_sets_sorted() {
        let text = "2 : com.beta (backup)\n\
                    not a set line\n\
                    1 : com.alpha (backup)\n\
                    \n\
                    10: com.gamma\n";
        assert_eq!(
            parse_tokens(text),
            vec![
                (1, "com.alpha".to_string()),
                (2, "com.beta".to_string()),
                (10, "com.gamma".to_string()),
            ]
        );
    }

    #[test]
    fn parse_backup_header_accepts_the_android_magic() {
        assert_eq!(
            parse_backup_header(b"ANDROID BACKUP"),
            Ok("Android backup v1".to_string())
        );
        assert_eq!(
            parse_backup_header(b"ANDROID BACKUP\n1\n1\nnone\n"),
            Ok("Android backup v1".to_string())
        );
    }

    #[test]
    fn parse_backup_header_rejects_foreign_files() {
        assert!(parse_backup_header(b"PK\x03\x04").is_err());
        assert!(parse_backup_header(b"ANDROID BACKUPX").is_err());
        assert!(parse_backup_header(b"").is_err());
    }

    #[test]
    fn prefs_restored_compares_keys_and_values() {
        let before = vec![pair("theme", "dark"), pair("lang", "en")];
        let after = vec![pair("lang", "en"), pair("theme", "dark")];
        assert!(prefs_restored(&before, &after));
    }

    #[test]
    fn prefs_restored_rejects_changed_missing_or_added() {
        let before = vec![pair("theme", "dark"), pair("lang", "en")];
        assert!(!prefs_restored(
            &before,
            &[pair("theme", "light"), pair("lang", "en")]
        ));
        assert!(!prefs_restored(&before, &[pair("theme", "dark")]));
        assert!(!prefs_restored(
            &before,
            &[pair("theme", "dark"), pair("lang", "en"), pair("new", "x")]
        ));
    }

    #[test]
    fn diff_prefs_reports_changed_missing_and_added() {
        let before = vec![pair("a", "1"), pair("b", "2"), pair("c", "3")];
        let after = vec![pair("a", "1"), pair("b", "20"), pair("d", "4")];
        assert_eq!(
            diff_prefs(&before, &after),
            vec![
                "b: 2 -> 20".to_string(),
                "c: missing after restore".to_string(),
                "d: added".to_string(),
            ]
        );
    }

    #[test]
    fn summary_counts_restored_and_changed() {
        let before = vec![pair("a", "1"), pair("b", "2"), pair("c", "3")];
        let after = vec![pair("a", "1"), pair("b", "2"), pair("c", "30")];
        assert_eq!(
            summary(&before, &after),
            "3 preference(s): 2 restored, 1 changed"
        );
    }

    #[test]
    fn empty_input_is_handled() {
        assert!(parse_tokens("").is_empty());
        assert!(prefs_restored(&[], &[]));
        assert!(diff_prefs(&[], &[]).is_empty());
        assert_eq!(summary(&[], &[]), "0 preference(s): 0 restored, 0 changed");
    }

    #[test]
    fn restore_plan_finds_the_package_token() {
        let sets = "1 : com.other (backup)\n7 : com.example.app (backup)\n";
        let before = vec![pair("theme", "dark"), pair("n", "1")];
        let after = vec![pair("n", "1"), pair("theme", "dark")];
        let plan = restore_plan(
            sets,
            "com.example.app",
            b"ANDROID BACKUP\n5\n",
            &before,
            &after,
        )
        .unwrap();
        assert_eq!(plan.token, 7);
        assert_eq!(plan.command, "adb shell bmgr restore 7 com.example.app");
        assert!(plan.restored);
        assert!(plan.differences.is_empty());
        assert_eq!(plan.summary, "2 preference(s): 2 restored, 0 changed");
    }

    #[test]
    fn restore_plan_refuses_a_bad_header_or_missing_set() {
        assert!(restore_plan("", "com.example.app", b"PK\x03\x04", &[], &[]).is_err());
        assert!(restore_plan(
            "1 : com.other",
            "com.example.app",
            b"ANDROID BACKUP",
            &[],
            &[]
        )
        .is_err());
    }

    #[test]
    fn restore_plan_reports_changed_preferences() {
        let plan = restore_plan(
            "3 : com.example.app",
            "com.example.app",
            b"ANDROID BACKUP",
            &[pair("a", "1"), pair("b", "2")],
            &[pair("a", "9")],
        )
        .unwrap();
        assert!(!plan.restored);
        assert_eq!(plan.summary, "2 preference(s): 0 restored, 2 changed");
        assert!(plan.differences.contains(&"a: 1 -> 9".to_string()));
        assert!(plan
            .differences
            .contains(&"b: missing after restore".to_string()));
    }
}
