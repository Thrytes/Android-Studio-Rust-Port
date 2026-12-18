//! Wipe AVD user data for the Device Manager (RS-175).
//!
//! A disposable emulator can be returned to factory state in two ways: restart
//! it with `-wipe-data`, or ask a running emulator's console through adb to wipe
//! its data. Both paths remove the writable images and snapshots, so this module
//! also builds the confirmation text and the list of files the user is about to
//! lose. Everything is std only and free of crate references, so the file can be
//! compiled and tested on its own as a crate root.

use std::path::Path;

/// Writable AVD state that a data wipe removes.
const USERDATA_ENTRIES: &[&str] = &[
    "userdata.img",
    "userdata-qemu.img",
    "userdata-qemu.img.qcow2",
    "cache.img",
    "cache.img.qcow2",
    "snapshots",
];

/// Check that `avd` is a plain AVD name, not a path.
///
/// AVD names become directory names below the user's `.android/avd` folder, so
/// separators and `..` would let the wipe escape the chosen device's directory.
pub fn validate(avd: &str) -> Result<(), String> {
    if avd.is_empty() {
        return Err("AVD name must not be empty.".to_string());
    }
    if avd.chars().count() > 64 {
        return Err("AVD name must be at most 64 characters.".to_string());
    }
    if avd.contains("..") {
        return Err("AVD name must not contain '..'.".to_string());
    }
    if avd.contains('/') || avd.contains('\\') {
        return Err("AVD name must not contain a path separator.".to_string());
    }
    Ok(())
}

/// Confirmation shown before a wipe; the operation cannot be undone.
pub fn confirm_prompt(avd: &str) -> String {
    format!("Wipe all user data of \"{avd}\"? This cannot be undone.")
}

/// Emulator arguments that start `avd` with a fresh data partition.
pub fn emulator_args(avd: &str) -> Vec<String> {
    vec![
        "-avd".to_string(),
        avd.to_string(),
        "-wipe-data".to_string(),
    ]
}

/// adb command for wiping a running emulator's data through its console.
pub fn adb_command(serial: &str) -> String {
    format!("adb -s {serial} emu avd data wipe")
}

/// Files and directories deleted from `avd_dir` by a wipe, sorted.
pub fn userdata_files(avd_dir: &str) -> Vec<String> {
    let directory = Path::new(avd_dir);
    let mut files: Vec<String> = USERDATA_ENTRIES
        .iter()
        .map(|entry| directory.join(entry).to_string_lossy().into_owned())
        .collect();
    // The caller shows this list in a confirmation dialog; a stable order makes
    // the preview comparable between runs and platforms.
    files.sort();
    files
}

/// A running emulator locks its userdata images, so it must be stopped first.
pub fn requires_stopped(running: bool) -> Result<(), String> {
    if running {
        Err("Stop the emulator before wiping its data.".to_string())
    } else {
        Ok(())
    }
}

/// One-line confirmation summary for the chosen AVD and its doomed files.
pub fn summary(avd: &str, files: &[String]) -> String {
    format!("{avd}: {} file(s) will be deleted", files.len())
}

/// Check the typed confirmation against the chosen AVD.
///
/// A destructive wipe needs an explicit acknowledgement of the exact device:
/// repeating the AVD name prevents wiping a different emulator that happened
/// to become selected after the dialog opened. The name comparison is exact
/// (apart from surrounding whitespace) because AVD directory names are
/// case-sensitive.
pub fn confirm(avd: &str, typed: &str) -> Result<(), String> {
    validate(avd)?;
    if typed.trim() != avd {
        return Err(format!("Type {avd} to confirm the wipe."));
    }
    Ok(())
}

/// Preflight a wipe: valid name, stopped emulator, files at risk.
///
/// Combines the three checks the dialog needs before it may execute the
/// command, so a caller cannot forget one of them.
pub fn prepare(avd: &str, avd_dir: &str, running: bool) -> Result<Vec<String>, String> {
    validate(avd)?;
    requires_stopped(running)?;
    Ok(userdata_files(avd_dir))
}

/// Wipe entries still present under `avd_dir`, sorted.
///
/// This is the post-wipe check: a completed wipe leaves none of the writable
/// images or snapshots behind. A missing directory counts as nothing left.
pub fn remaining_files(avd_dir: &Path) -> Vec<String> {
    let mut remaining: Vec<String> = USERDATA_ENTRIES
        .iter()
        .map(|entry| avd_dir.join(entry))
        .filter(|path| path.exists())
        .map(|path| path.to_string_lossy().into_owned())
        .collect();
    remaining.sort();
    remaining
}

/// Whether the wipe left no userdata behind; see [`remaining_files`].
pub fn wipe_verified(avd_dir: &Path) -> bool {
    remaining_files(avd_dir).is_empty()
}

/// Whether `avd_dir` is an AVD data directory (`*.avd`).
///
/// The wipe is destructive, so the one directory it may touch is checked by
/// name; a plain folder that happens to contain `snapshots` is refused.
fn is_avd_dir(avd_dir: &Path) -> bool {
    avd_dir
        .extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| extension.eq_ignore_ascii_case("avd"))
        .unwrap_or(false)
}

/// Delete the writable images and snapshots under `avd_dir`.
///
/// Only entries listed in `USERDATA_ENTRIES` are touched - never the
/// directory itself, `config.ini` or anything else the AVD owns. Missing
/// entries are skipped, so a wipe is idempotent. Returns how many entries were
/// removed; an error names the path that could not be deleted.
pub fn execute(avd_dir: &Path) -> Result<usize, String> {
    if !is_avd_dir(avd_dir) {
        return Err(format!(
            "{} is not an AVD data directory.",
            avd_dir.display()
        ));
    }
    let mut removed = 0;
    for entry in USERDATA_ENTRIES {
        let path = avd_dir.join(entry);
        if !path.exists() {
            continue;
        }
        let result = if path.is_dir() {
            std::fs::remove_dir_all(&path)
        } else {
            std::fs::remove_file(&path)
        };
        result.map_err(|error| format!("{}: {error}", path.display()))?;
        removed += 1;
    }
    Ok(removed)
}

/// What a completed wipe did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WipeOutcome {
    /// Entries actually deleted.
    pub removed: usize,
    /// True when the post-wipe check finds nothing left.
    pub verified: bool,
}

/// Prepare, execute and verify one wipe.
///
/// Runs the same preflight as [`prepare`] (valid name, stopped emulator),
/// deletes only the known writable state and re-checks the directory. A
/// `verified: false` outcome means leftovers remain and the caller should
/// show [`remaining_files`].
pub fn wipe(avd: &str, avd_dir: &Path, running: bool) -> Result<WipeOutcome, String> {
    prepare(avd, &avd_dir.to_string_lossy(), running)?;
    let removed = execute(avd_dir)?;
    Ok(WipeOutcome {
        removed,
        verified: wipe_verified(avd_dir),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_accepts_a_plain_avd_name() {
        assert!(validate("Pixel_10a").is_ok());
    }

    #[test]
    fn validate_rejects_empty_names() {
        assert!(validate("").is_err());
    }

    #[test]
    fn validate_rejects_path_separators() {
        assert!(validate("Pixel/10a").is_err());
        assert!(validate("Pixel\\10a").is_err());
    }

    #[test]
    fn validate_rejects_parent_directory_components() {
        assert!(validate("Pixel..10a").is_err());
    }

    #[test]
    fn validate_rejects_names_longer_than_64_characters() {
        assert!(validate(&"a".repeat(64)).is_ok());
        assert!(validate(&"a".repeat(65)).is_err());
    }

    #[test]
    fn confirm_prompt_names_the_avd_and_warns() {
        assert_eq!(
            confirm_prompt("Pixel_10a"),
            "Wipe all user data of \"Pixel_10a\"? This cannot be undone."
        );
    }

    #[test]
    fn emulator_args_start_the_named_avd_with_wiped_data() {
        assert_eq!(
            emulator_args("Pixel_10a"),
            vec![
                "-avd".to_string(),
                "Pixel_10a".to_string(),
                "-wipe-data".to_string()
            ]
        );
    }

    #[test]
    fn adb_command_targets_the_running_emulator() {
        assert_eq!(
            adb_command("emulator-5554"),
            "adb -s emulator-5554 emu avd data wipe"
        );
    }

    #[test]
    fn userdata_files_joins_the_avd_directory_and_sorts() {
        let dir = "C:\\avd\\Pixel_10a.avd";
        let files = userdata_files(dir);
        let expected: Vec<String> = [
            "cache.img",
            "cache.img.qcow2",
            "snapshots",
            "userdata-qemu.img",
            "userdata-qemu.img.qcow2",
            "userdata.img",
        ]
        .iter()
        .map(|name| {
            std::path::Path::new(dir)
                .join(name)
                .to_string_lossy()
                .into_owned()
        })
        .collect();

        assert_eq!(files.len(), 6);
        assert_eq!(files, expected);
    }

    #[test]
    fn requires_stopped_accepts_a_stopped_emulator() {
        assert_eq!(requires_stopped(false), Ok(()));
    }

    #[test]
    fn requires_stopped_rejects_a_running_emulator() {
        assert_eq!(
            requires_stopped(true),
            Err("Stop the emulator before wiping its data.".to_string())
        );
    }

    #[test]
    fn summary_counts_the_files_to_delete() {
        let files = vec!["file".to_string(); 6];
        assert_eq!(
            summary("Pixel_10a", &files),
            "Pixel_10a: 6 file(s) will be deleted"
        );
    }

    #[test]
    fn confirm_requires_the_exact_avd_name() {
        assert_eq!(confirm("Pixel_10a", " Pixel_10a "), Ok(()));
        assert!(confirm("Pixel_10a", "").is_err());
        assert!(confirm("Pixel_10a", "Pixel_10b").is_err());
        assert!(confirm("Pixel_10a", "pixel_10a").is_err());
        // Invalid AVD names fail before the confirmation is looked at.
        assert!(confirm("../escape", "../escape").is_err());
    }

    #[test]
    fn prepare_checks_name_and_running_state() {
        let files = prepare("Pixel_10a", "C:\\avd\\Pixel_10a.avd", false).unwrap();
        assert_eq!(files.len(), 6);
        assert!(prepare("Pixel_10a", "C:\\avd\\Pixel_10a.avd", true).is_err());
        assert!(prepare("", "C:\\avd\\x.avd", false).is_err());
    }

    #[test]
    fn post_wipe_check_reports_leftovers_until_they_are_gone() {
        let dir = std::env::temp_dir().join(format!(
            "rstudio-wipe-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // An empty directory has nothing left.
        assert!(wipe_verified(&dir));
        std::fs::write(dir.join("userdata-qemu.img"), b"x").unwrap();
        std::fs::create_dir_all(dir.join("snapshots")).unwrap();

        let remaining = remaining_files(&dir);
        assert_eq!(remaining.len(), 2);
        assert!(remaining[0].ends_with("snapshots"), "{remaining:?}");
        assert!(remaining[1].ends_with("userdata-qemu.img"), "{remaining:?}");
        assert!(!wipe_verified(&dir));

        std::fs::remove_file(dir.join("userdata-qemu.img")).unwrap();
        std::fs::remove_dir_all(dir.join("snapshots")).unwrap();
        assert!(wipe_verified(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Unique `*.avd` directory under the system temp dir.
    fn temp_avd(label: &str) -> std::path::PathBuf {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "rstudio-wipe-{label}-{}-{unique}.avd",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn execute_removes_only_the_writable_state() {
        let dir = temp_avd("execute");
        std::fs::write(dir.join("userdata-qemu.img"), b"x").unwrap();
        std::fs::write(dir.join("config.ini"), b"keep").unwrap();
        std::fs::write(dir.join("unrelated.txt"), b"keep").unwrap();
        std::fs::create_dir_all(dir.join("snapshots").join("default_boot")).unwrap();
        std::fs::write(
            dir.join("snapshots").join("default_boot").join("snap.pb"),
            b"y",
        )
        .unwrap();

        assert_eq!(execute(&dir), Ok(2));
        assert!(!dir.join("userdata-qemu.img").exists());
        assert!(!dir.join("snapshots").exists());
        // The AVD itself survives: only user data is wiped.
        assert!(dir.join("config.ini").exists());
        assert!(dir.join("unrelated.txt").exists());
        // Idempotent: nothing left to remove.
        assert_eq!(execute(&dir), Ok(0));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn execute_refuses_a_directory_that_is_not_an_avd() {
        let dir = temp_avd("refuse");
        let plain = dir.with_extension("plain");
        std::fs::rename(&dir, &plain).unwrap();
        std::fs::write(plain.join("userdata.img"), b"x").unwrap();

        assert!(execute(&plain).is_err());
        assert!(plain.join("userdata.img").exists());

        let _ = std::fs::remove_dir_all(&plain);
    }

    #[test]
    fn wipe_prepares_executes_and_verifies() {
        let dir = temp_avd("full");
        std::fs::write(dir.join("cache.img"), b"x").unwrap();

        assert_eq!(
            wipe("Pixel_10a", &dir, false),
            Ok(WipeOutcome {
                removed: 1,
                verified: true
            })
        );

        // A running emulator blocks before anything is deleted.
        std::fs::write(dir.join("cache.img"), b"x").unwrap();
        assert!(wipe("Pixel_10a", &dir, true).is_err());
        assert!(dir.join("cache.img").exists());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
