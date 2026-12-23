//! Rename an AVD while keeping its data.
//!
//! An AVD is a `<name>.ini` pointer file next to a `<name>.avd` data directory.
//! Renaming moves both to the new name and rewrites the identity keys in the
//! ini files. The `.avd` directory is moved, never recreated, so snapshots,
//! saved state and SD card images survive.

use std::fs;
use std::path::Path;

/// Check that a name is safe to use as an AVD directory name.
pub fn validate_name(name: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("AVD name must not be empty".to_string());
    }
    if name.chars().count() > 64 {
        return Err("AVD name must be at most 64 characters".to_string());
    }
    // Windows paths are case-insensitive, so "Default" collides with the
    // reserved "default" AVD name just like the exact spelling does.
    if name.eq_ignore_ascii_case("default") {
        return Err("AVD name 'default' is reserved".to_string());
    }
    if let Some(bad) = name
        .chars()
        .find(|character| !is_name_character(*character))
    {
        return Err(format!(
            "AVD name contains unsupported character {bad:?}; use letters, digits, spaces, '.', '_' or '-'"
        ));
    }
    Ok(())
}

/// Characters an AVD name may use: the same set the Device Manager accepts.
fn is_name_character(character: char) -> bool {
    character.is_ascii_alphanumeric() || matches!(character, ' ' | '_' | '-' | '.')
}

/// Join an AVD home directory and a file name.
///
/// The separator style of `avd_home` is kept, so a Windows home stays a Windows
/// path and a Unix home stays a Unix path.
fn join_path(avd_home: &str, name: &str) -> String {
    let home = avd_home.trim_end_matches(['/', '\\']);
    if home.is_empty() {
        return name.to_string();
    }
    let separator = if home.contains('\\') && !home.contains('/') {
        '\\'
    } else {
        '/'
    };
    format!("{home}{separator}{name}")
}

/// Plan the file moves for renaming an AVD.
///
/// Both names are validated first so the caller never starts moving files for a
/// name the emulator would reject. Each returned pair is `(from, to)`.
pub fn rename_plan(avd_home: &str, old: &str, new: &str) -> Result<Vec<(String, String)>, String> {
    validate_name(old)?;
    validate_name(new)?;
    // Surrounding spaces pass validation, but they would make awkward directory
    // names (Windows drops trailing spaces), so the plan uses the trimmed form.
    let old = old.trim();
    let new = new.trim();

    Ok(vec![
        (
            join_path(avd_home, &format!("{old}.ini")),
            join_path(avd_home, &format!("{new}.ini")),
        ),
        (
            join_path(avd_home, &format!("{old}.avd")),
            join_path(avd_home, &format!("{new}.avd")),
        ),
    ])
}

/// Rewrite an AVD's `<name>.ini` pointer file for a rename.
///
/// The `path=` value keeps pointing at the moved `.avd` directory, and the
/// display name is replaced in place or appended when the file has none yet.
pub fn update_ini(text: &str, old: &str, new: &str) -> String {
    let old_segment = format!("{old}.avd");
    let new_segment = format!("{new}.avd");

    let mut out = String::with_capacity(text.len() + new.len());
    for line in text.split_inclusive('\n') {
        let (content, ending) = split_line_ending(line);
        if ini_key(content) == Some("path") {
            let value = content
                .split_once('=')
                .map(|(_, value)| value.trim())
                .unwrap_or("");
            out.push_str("path=");
            out.push_str(&replace_path_segment(value, &old_segment, &new_segment));
            out.push_str(ending);
        } else {
            out.push_str(line);
        }
    }

    set_ini_value(&out, "avd.ini.displayname", new)
}

/// Update the identity keys inside an AVD's `config.ini`.
pub fn update_config(text: &str, new: &str) -> String {
    let text = set_ini_value(text, "AvdId", new);
    set_ini_value(&text, "avd.ini.displayname", new)
}

/// One-line explanation shown before a rename is confirmed.
pub fn retain_data_note() -> &'static str {
    "The .avd directory is moved, not recreated, so snapshots, saved state and SD card images survive the rename."
}

/// Result of a rename that was written to disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenameOutcome {
    /// The moved `<new>.ini` pointer file.
    pub ini_path: String,
    /// The moved `<new>.avd` data directory.
    pub avd_path: String,
    /// Identity files rewritten with the new name.
    pub updated: Vec<String>,
}

/// Apply a rename to disk, keeping the AVD's data directory.
///
/// Both names must pass [`rename_plan`] and neither target may exist yet.
/// The `.avd` directory is moved first (never recreated), then the `.ini`
/// pointer, then the identity keys are rewritten. If any step fails the moves
/// already made are undone and the original ini texts are restored, so the AVD
/// stays usable under its old name.
pub fn apply(avd_home: &str, old: &str, new: &str) -> Result<RenameOutcome, String> {
    let plan = rename_plan(avd_home, old, new)?;
    let old = old.trim();
    let new = new.trim();
    let (old_ini, new_ini) = (&plan[0].0, &plan[0].1);
    let (old_avd, new_avd) = (&plan[1].0, &plan[1].1);

    for target in [new_ini.as_str(), new_avd.as_str()] {
        if Path::new(target).exists() {
            return Err(format!("{target} already exists"));
        }
    }

    let ini_text = fs::read_to_string(old_ini).map_err(|error| format!("{old_ini}: {error}"))?;
    let config_path = join_path(old_avd, "config.ini");
    let config_text = fs::read_to_string(&config_path).ok();

    fs::rename(old_avd, new_avd)
        .map_err(|error| format!("move {old_avd} -> {new_avd}: {error}"))?;
    if let Err(error) = fs::rename(old_ini, new_ini) {
        let _ = fs::rename(new_avd, old_avd);
        return Err(format!("move {old_ini} -> {new_ini}: {error}"));
    }

    let restore_config = config_text
        .as_deref()
        .map(|text| (config_path.as_str(), text));
    let mut updated = Vec::new();

    let rewritten = update_ini(&ini_text, old, new);
    if let Err(error) = fs::write(new_ini, &rewritten) {
        rollback(
            old_ini,
            new_ini,
            old_avd,
            new_avd,
            &ini_text,
            restore_config,
        );
        return Err(format!("write {new_ini}: {error}"));
    }
    updated.push(new_ini.clone());

    if let Some(text) = &config_text {
        let new_config = join_path(new_avd, "config.ini");
        let rewritten = update_config(text, new);
        if let Err(error) = fs::write(&new_config, rewritten) {
            rollback(
                old_ini,
                new_ini,
                old_avd,
                new_avd,
                &ini_text,
                restore_config,
            );
            return Err(format!("write {new_config}: {error}"));
        }
        updated.push(new_config);
    }

    Ok(RenameOutcome {
        ini_path: new_ini.clone(),
        avd_path: new_avd.clone(),
        updated,
    })
}

/// Undo the moves of a failed [`apply`] and restore the original ini texts.
fn rollback(
    old_ini: &str,
    new_ini: &str,
    old_avd: &str,
    new_avd: &str,
    ini_text: &str,
    config: Option<(&str, &str)>,
) {
    if Path::new(new_ini).exists() {
        let _ = fs::rename(new_ini, old_ini);
    }
    if Path::new(new_avd).exists() {
        let _ = fs::rename(new_avd, old_avd);
    }
    // A failed write may have truncated the file, so restore the known text.
    let _ = fs::write(old_ini, ini_text);
    if let Some((path, text)) = config {
        let _ = fs::write(path, text);
    }
}

/// Split a line into its content and its original line ending.
fn split_line_ending(line: &str) -> (&str, &str) {
    if let Some(content) = line.strip_suffix("\r\n") {
        (content, "\r\n")
    } else if let Some(content) = line.strip_suffix('\n') {
        (content, "\n")
    } else {
        (line, "")
    }
}

/// Key of a `key=value` line, ignoring indentation and a leading BOM.
fn ini_key(line: &str) -> Option<&str> {
    let line = line.strip_prefix('\u{FEFF}').unwrap_or(line);
    let (key, _) = line.split_once('=')?;
    Some(key.trim())
}

/// Set `key=value`, replacing every existing occurrence or appending the key.
///
/// Line endings are preserved because AVD files are often CRLF on Windows.
fn set_ini_value(text: &str, key: &str, value: &str) -> String {
    let mut out = String::with_capacity(text.len() + key.len() + value.len() + 2);
    let mut replaced = false;

    for line in text.split_inclusive('\n') {
        let (content, ending) = split_line_ending(line);
        if ini_key(content) == Some(key) {
            out.push_str(key);
            out.push('=');
            out.push_str(value);
            out.push_str(ending);
            replaced = true;
        } else {
            out.push_str(line);
        }
    }

    if !replaced {
        // Appending needs a line break first when the file had no final newline.
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(key);
        out.push('=');
        out.push_str(value);
        out.push('\n');
    }
    out
}

/// Replace `<old>.avd` inside a path value, but only at a path segment start.
///
/// The boundary check keeps a name like `7` from rewriting `Pixel_7.avd`.
fn replace_path_segment(path: &str, old: &str, new: &str) -> String {
    let mut out = String::with_capacity(path.len());
    let mut rest = path;
    while let Some(index) = rest.find(old) {
        let (before, after) = rest.split_at(index);
        let at_segment_start = before.is_empty() || before.ends_with('/') || before.ends_with('\\');
        out.push_str(before);
        if at_segment_start {
            out.push_str(new);
        } else {
            out.push_str(old);
        }
        rest = &after[old.len()..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_accept_spaces_and_reject_unsafe_values() {
        assert!(validate_name("Pixel 7 API 34").is_ok());
        assert!(validate_name("Pixel_7.avd-x").is_ok());
        assert!(validate_name(&"a".repeat(64)).is_ok());

        assert!(validate_name("").is_err());
        assert!(validate_name("   ").is_err());
        assert!(validate_name("Pixel/7").is_err());
        assert!(validate_name("default").is_err());
        assert!(validate_name(&"a".repeat(65)).is_err());
    }

    #[test]
    fn rename_plan_moves_the_ini_and_the_avd_directory() {
        let plan = rename_plan("/avd", "Pixel_7", "Pixel 8").unwrap();
        assert_eq!(
            plan,
            vec![
                (
                    "/avd/Pixel_7.ini".to_string(),
                    "/avd/Pixel 8.ini".to_string()
                ),
                (
                    "/avd/Pixel_7.avd".to_string(),
                    "/avd/Pixel 8.avd".to_string()
                ),
            ]
        );
    }

    #[test]
    fn rename_plan_rejects_an_invalid_name() {
        assert!(rename_plan("/avd", "Pixel_7", "bad/name").is_err());
        assert!(rename_plan("/avd", "bad/name", "Pixel_8").is_err());
    }

    #[test]
    fn update_ini_rewrites_path_and_appends_displayname() {
        let text = "path=C:\\avd\\Pixel_7.avd\nAvdId=Pixel_7\n";
        let updated = update_ini(text, "Pixel_7", "Pixel 8");

        assert!(updated.contains("path=C:\\avd\\Pixel 8.avd"));
        assert!(updated.contains("avd.ini.displayname=Pixel 8"));
        assert!(!updated.contains("Pixel_7.avd"));
    }

    #[test]
    fn update_ini_replaces_an_existing_displayname() {
        let text = "avd.ini.displayname=Pixel_7\npath=/avd/Pixel_7.avd\n";
        let updated = update_ini(text, "Pixel_7", "Pixel 8");

        assert_eq!(updated.matches("avd.ini.displayname=").count(), 1);
        assert!(updated.contains("avd.ini.displayname=Pixel 8"));
        assert!(!updated.contains("avd.ini.displayname=Pixel_7"));
    }

    #[test]
    fn update_config_sets_both_identity_keys() {
        let text = "AvdId=Pixel_7\navd.ini.displayname=Pixel_7\nhw.ramSize=2048\n";
        let updated = update_config(text, "Pixel 8");

        assert!(updated.contains("AvdId=Pixel 8"));
        assert!(updated.contains("avd.ini.displayname=Pixel 8"));
        assert!(updated.contains("hw.ramSize=2048"));
        assert!(!updated.contains("Pixel_7"));
    }

    #[test]
    fn retain_note_explains_that_data_is_moved() {
        let note = retain_data_note();
        assert!(!note.is_empty());
        assert!(!note.contains('\n'));
        assert!(note.contains("moved"));
    }

    /// Unique directory under the system temp dir, removed by the caller.
    fn temp_home(label: &str) -> String {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0);
        let home = std::env::temp_dir().join(format!(
            "rustudio-avdrename-{label}-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir_all(&home).unwrap();
        home.display().to_string()
    }

    #[test]
    fn apply_moves_the_avd_and_persists_the_display_name() {
        let home = temp_home("apply");
        let home_path = std::path::PathBuf::from(&home);
        let old_avd = home_path.join("Pixel_7.avd");
        let old_ini = home_path.join("Pixel_7.ini");
        fs::create_dir_all(old_avd.join("snapshots")).unwrap();
        fs::write(
            old_avd.join("snapshots").join("default_boot.pb"),
            b"snapshot-data",
        )
        .unwrap();
        fs::write(
            old_avd.join("config.ini"),
            "AvdId=Pixel_7\navd.ini.displayname=Pixel_7\nhw.ramSize=2048\n",
        )
        .unwrap();
        fs::write(
            &old_ini,
            format!("path={}\navd.ini.displayname=Pixel_7\n", old_avd.display()),
        )
        .unwrap();

        let outcome = apply(&home, "Pixel_7", "Pixel 8").expect("rename applies");
        assert!(!old_avd.exists());
        assert!(!old_ini.exists());
        let new_avd = home_path.join("Pixel 8.avd");
        let new_ini = home_path.join("Pixel 8.ini");
        assert!(new_avd.is_dir() && new_ini.is_file());
        assert_eq!(outcome.avd_path, new_avd.display().to_string());
        assert_eq!(outcome.ini_path, new_ini.display().to_string());
        assert_eq!(outcome.updated.len(), 2);

        // The data directory was moved, not recreated.
        assert_eq!(
            fs::read(new_avd.join("snapshots").join("default_boot.pb")).unwrap(),
            b"snapshot-data"
        );
        // Identity keys point at the new name in both files.
        let ini = fs::read_to_string(&new_ini).unwrap();
        assert!(ini.contains("avd.ini.displayname=Pixel 8"), "{ini}");
        assert!(ini.contains(&new_avd.display().to_string()), "{ini}");
        let config = fs::read_to_string(new_avd.join("config.ini")).unwrap();
        assert!(config.contains("AvdId=Pixel 8"), "{config}");
        assert!(config.contains("hw.ramSize=2048"), "{config}");

        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn apply_refuses_an_existing_target_and_leaves_the_old_avd() {
        let home = temp_home("target");
        let home_path = std::path::PathBuf::from(&home);
        fs::create_dir_all(home_path.join("Pixel_7.avd")).unwrap();
        fs::write(home_path.join("Pixel_7.ini"), "path=x\n").unwrap();
        fs::write(home_path.join("Pixel 8.ini"), "keep").unwrap();

        assert!(apply(&home, "Pixel_7", "Pixel 8").is_err());
        assert!(home_path.join("Pixel_7.avd").is_dir());
        assert_eq!(
            fs::read_to_string(home_path.join("Pixel 8.ini")).unwrap(),
            "keep"
        );
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn apply_rejects_a_bad_name_before_touching_disk() {
        let home = temp_home("bad");
        let home_path = std::path::PathBuf::from(&home);
        fs::create_dir_all(home_path.join("Pixel_7.avd")).unwrap();
        fs::write(home_path.join("Pixel_7.ini"), "path=x\n").unwrap();

        assert!(apply(&home, "Pixel_7", "bad/name").is_err());
        assert!(home_path.join("Pixel_7.avd").is_dir());
        assert!(home_path.join("Pixel_7.ini").is_file());
        let _ = fs::remove_dir_all(&home);
    }
}
