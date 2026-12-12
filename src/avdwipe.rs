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
}
