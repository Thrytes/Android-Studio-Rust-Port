//! New resource file (`RS-110`): the checks and starter content behind
//! "New > Resource File" in the project tree.
//!
//! The dialog only needs four answers: is the selected directory a real
//! `res/<kind>` folder, is the typed name legal, what path will the file get,
//! and what should its first bytes be. Each answer is a pure function here so
//! the UI can validate while the user types without touching the filesystem;
//! writing the file is the caller's job.

/// Resource kinds Android accepts as the first segment of a `res/` folder.
///
/// Kept as a list because folders arrive as strings from the filesystem and
/// from the user; membership is the only operation needed. This mirrors the
/// kinds understood by `resname` without depending on it: the module must
/// also compile as its own crate root for the standalone test run.
const KINDS: &[&str] = &[
    "values",
    "layout",
    "drawable",
    "mipmap",
    "menu",
    "anim",
    "color",
    "xml",
    "raw",
    "font",
    "navigation",
    "transition",
];

/// Extensions the wizard offers; anything else would not be a resource file.
const EXTENSIONS: &[&str] = &["xml", "png", "webp", "jpg", "json", "txt"];

/// Names aapt reserves for other meanings, so a file resource may not use them.
const RESERVED_NAMES: &[&str] = &["class", "default", "null", "void"];

/// Longest name Android accepts for a resource file (an aapt limit).
const MAX_NAME_LEN: usize = 64;

/// Validate a resource directory such as `res/values-night`.
///
/// Backslashes are accepted because Windows directory pickers hand out
/// `res\values`; they are normalized to `/` before any check. Absolute paths
/// and `..` are rejected so the result is always a project-relative folder
/// that cannot escape the module it belongs to.
pub fn validate_dir(dir: &str) -> Result<(), String> {
    let normalized = dir.replace('\\', "/");
    if normalized.is_empty() {
        return Err("resource directory is empty".to_string());
    }
    if normalized.starts_with('/') || has_drive_prefix(&normalized) {
        return Err(format!(
            "resource directory '{dir}' must be relative to the project"
        ));
    }
    let segments: Vec<&str> = normalized
        .split('/')
        .filter(|segment| !segment.is_empty() && *segment != ".")
        .collect();
    if segments.iter().any(|segment| *segment == "..") {
        return Err(format!("resource directory '{dir}' must not contain '..'"));
    }
    let res = segments
        .iter()
        .position(|segment| *segment == "res")
        .ok_or_else(|| format!("resource directory '{dir}' is not under res/"))?;
    let folder = segments
        .get(res + 1)
        .ok_or_else(|| format!("resource directory '{dir}' has no folder after res/"))?;
    // The selected directory must be the resource folder itself, not an
    // ancestor or a folder inside it: the new file goes directly into it.
    if res + 2 != segments.len() {
        return Err(format!(
            "resource directory '{dir}' must be exactly res/<kind>[-qualifiers]"
        ));
    }
    validate_folder(folder)
}

/// Check one `res/` folder segment: known kind plus lowercase qualifiers.
///
/// An empty qualifier (`values-`) or an uppercase one (`values-NIGHT`) would
/// make aapt treat the folder as a different configuration than the user
/// meant, so both are reported instead of silently normalized.
fn validate_folder(folder: &str) -> Result<(), String> {
    let mut parts = folder.split('-');
    let kind = parts.next().unwrap_or("");
    if !KINDS.contains(&kind) {
        return Err(format!(
            "unknown resource kind '{kind}' in folder '{folder}'"
        ));
    }
    for qualifier in parts {
        if qualifier.is_empty() {
            return Err(format!("empty qualifier in folder '{folder}'"));
        }
        if let Some(bad) = qualifier
            .chars()
            .find(|c| !c.is_ascii_lowercase() && !c.is_ascii_digit())
        {
            return Err(format!(
                "qualifier '{qualifier}' in folder '{folder}' contains '{bad}'; qualifiers must be lowercase"
            ));
        }
    }
    Ok(())
}

/// Validate a resource file stem (the part before the dot).
///
/// Android turns the stem into a field of the generated `R` class, so it is
/// restricted to a lowercase identifier: `a-z`, `0-9` and `_`, not starting
/// with a digit. Reserved words are rejected because aapt gives them special
/// meaning in resource references.
pub fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("resource file name is empty".to_string());
    }
    if name.chars().count() > MAX_NAME_LEN {
        return Err(format!(
            "resource file name is longer than {MAX_NAME_LEN} characters"
        ));
    }
    if RESERVED_NAMES.contains(&name) {
        return Err(format!("'{name}' is a reserved resource name"));
    }
    if name.starts_with(|c: char| c.is_ascii_digit()) {
        return Err(format!(
            "resource file name '{name}' must not start with a digit"
        ));
    }
    if let Some(bad) = name
        .chars()
        .find(|c| !c.is_ascii_lowercase() && !c.is_ascii_digit() && *c != '_')
    {
        return Err(format!(
            "resource file name '{name}' contains '{bad}'; only a-z, 0-9 and _ are allowed"
        ));
    }
    Ok(())
}

/// Validate folder, name and extension, then return the file path.
///
/// The extension is matched case-insensitively (Windows dialogs like to hand
/// out `PNG`) but written lowercase, because aapt keys resource files off the
/// exact extension.
pub fn file_path(dir: &str, name: &str, extension: &str) -> Result<String, String> {
    validate_dir(dir)?;
    validate_name(name)?;
    let extension = extension.trim_start_matches('.').to_ascii_lowercase();
    if !EXTENSIONS.contains(&extension.as_str()) {
        return Err(format!(
            "unsupported resource extension '{extension}'; expected one of {}",
            EXTENSIONS.join(", ")
        ));
    }
    Ok(format!("{}/{}.{}", normalize_dir(dir), name, extension))
}

/// Starter content for a new file of `kind`.
///
/// Android parses `res/values*` as `<resources>` documents; the other kinds
/// have their own root element, so each gets the smallest valid skeleton
/// instead of one shared template.
pub fn initial_content(kind: &str, name: &str) -> String {
    match kind {
        "values" => format!("<resources>\n    <string name=\"{name}\"> </string>\n</resources>\n"),
        "layout" => format!(
            "<FrameLayout xmlns:android=\"http://schemas.android.com/apk/res/android\"\n    android:id=\"@+id/{name}\"\n    android:layout_width=\"match_parent\"\n    android:layout_height=\"match_parent\" />\n"
        ),
        "drawable" => "<vector xmlns:android=\"http://schemas.android.com/apk/res/android\"\n    android:width=\"24dp\"\n    android:height=\"24dp\"\n    android:viewportWidth=\"24\"\n    android:viewportHeight=\"24\">\n    <path\n        android:fillColor=\"#FF000000\"\n        android:pathData=\"M0,0h24v24h-24z\" />\n</vector>\n".to_string(),
        "menu" => "<menu xmlns:android=\"http://schemas.android.com/apk/res/android\">\n</menu>\n".to_string(),
        _ if is_values_like(kind) => "<resources>\n</resources>\n".to_string(),
        _ => String::new(),
    }
}

/// Plan a new resource file: its path and starter content.
///
/// The content depends on the directory's kind, so path validation and kind
/// lookup happen together here instead of leaving callers to pair them by hand.
pub fn create_plan(dir: &str, name: &str, extension: &str) -> Result<(String, String), String> {
    let path = file_path(dir, name, extension)?;
    let kind = kind_of(dir).ok_or_else(|| format!("resource directory '{dir}' has no kind"))?;
    Ok((path, initial_content(&kind, name)))
}

/// The resource kind of a directory: the first segment after `res`.
///
/// Qualifiers are dropped (`res/values-night` -> `values`) because the kind
/// selects the template; the configuration only narrows where the file goes.
/// `None` means the path has no `res/<folder>` pair at all.
pub fn kind_of(dir: &str) -> Option<String> {
    let normalized = dir.replace('\\', "/");
    let segments: Vec<&str> = normalized
        .split('/')
        .filter(|segment| !segment.is_empty() && *segment != ".")
        .collect();
    if segments.iter().any(|segment| *segment == "..") {
        return None;
    }
    let res = segments.iter().position(|segment| *segment == "res")?;
    let folder = *segments.get(res + 1)?;
    let kind = folder.split('-').next().unwrap_or(folder);
    if kind.is_empty() {
        None
    } else {
        Some(kind.to_string())
    }
}

/// Whether a kind is a values folder: `values` or a configuration of it.
///
/// The plain `values` case has its own string template; variants such as
/// `values-night` get an empty document the user can fill in.
fn is_values_like(kind: &str) -> bool {
    kind == "values" || kind.starts_with("values-")
}

/// Normalize a validated directory for use in a returned path.
fn normalize_dir(dir: &str) -> String {
    dir.replace('\\', "/")
        .split('/')
        .filter(|segment| !segment.is_empty() && *segment != ".")
        .collect::<Vec<_>>()
        .join("/")
}

/// Whether `path` starts with a Windows drive (`C:`).
fn has_drive_prefix(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_valid_dirs() {
        assert!(validate_dir("res/values").is_ok());
        assert!(validate_dir("res/values-night").is_ok());
        assert!(validate_dir("app/src/main/res/layout-land").is_ok());
        assert!(validate_dir(r"app\src\main\res\drawable-hdpi").is_ok());
    }

    #[test]
    fn rejects_bad_dirs() {
        assert!(validate_dir("res/values-NIGHT").is_err());
        assert!(validate_dir("values").is_err());
        assert!(validate_dir("res/../values").is_err());
        assert!(validate_dir("C:/project/res/values").is_err());
        assert!(validate_dir("res/valuse").is_err());
        assert!(validate_dir("res/values-").is_err());
        assert!(validate_dir("").is_err());
    }

    #[test]
    fn accepts_valid_names() {
        assert!(validate_name("strings").is_ok());
        assert!(validate_name("activity_main2").is_ok());
        assert!(validate_name("_private").is_ok());
        assert!(validate_name(&"a".repeat(MAX_NAME_LEN)).is_ok());
    }

    #[test]
    fn rejects_invalid_names() {
        assert!(validate_name("").is_err());
        assert!(validate_name("2fast").is_err());
        assert!(validate_name("Main").is_err());
        assert!(validate_name("with-dash").is_err());
        assert!(validate_name("with space").is_err());
        assert!(validate_name(&"a".repeat(MAX_NAME_LEN + 1)).is_err());
    }

    #[test]
    fn rejects_reserved_names() {
        for name in RESERVED_NAMES {
            assert!(validate_name(name).is_err(), "{name} should be reserved");
        }
    }

    #[test]
    fn builds_xml_and_png_paths() {
        assert_eq!(
            file_path("res/values", "strings", "xml").unwrap(),
            "res/values/strings.xml"
        );
        assert_eq!(
            file_path(r"res\drawable-hdpi", "icon", "png").unwrap(),
            "res/drawable-hdpi/icon.png"
        );
    }

    #[test]
    fn rejects_bad_extensions() {
        assert!(file_path("res/values", "strings", "exe").is_err());
        assert!(file_path("res/values", "strings", "").is_err());
        assert!(file_path("values", "strings", "xml").is_err());
    }

    #[test]
    fn values_content_is_a_string_resource() {
        assert_eq!(
            initial_content("values", "app_name"),
            "<resources>\n    <string name=\"app_name\"> </string>\n</resources>\n"
        );
    }

    #[test]
    fn layout_content_is_a_frame_layout() {
        let content = initial_content("layout", "activity_main");
        assert!(content.starts_with("<FrameLayout"));
        assert!(content.contains("xmlns:android=\"http://schemas.android.com/apk/res/android\""));
        assert!(content.contains("android:id=\"@+id/activity_main\""));
    }

    #[test]
    fn other_kinds_get_matching_skeletons() {
        assert!(initial_content("drawable", "ic_launcher").contains("<vector"));
        assert!(initial_content("menu", "main_menu").contains("<menu"));
        assert_eq!(
            initial_content("values-night", "colors"),
            "<resources>\n</resources>\n"
        );
        assert_eq!(initial_content("raw", "notes"), "");
    }

    #[test]
    fn plans_a_values_file() {
        let (path, content) = create_plan("res/values", "strings", "xml").unwrap();
        assert_eq!(path, "res/values/strings.xml");
        assert_eq!(content, initial_content("values", "strings"));
    }

    #[test]
    fn plan_rejects_bad_input() {
        assert!(create_plan("res/values", "Bad", "xml").is_err());
        assert!(create_plan("values", "strings", "xml").is_err());
        assert!(create_plan("res/values", "strings", "exe").is_err());
    }

    #[test]
    fn finds_the_kind_after_res() {
        assert_eq!(kind_of("res/values").as_deref(), Some("values"));
        assert_eq!(kind_of("res/values-night").as_deref(), Some("values"));
        assert_eq!(
            kind_of(r"app\src\main\res\layout-land").as_deref(),
            Some("layout")
        );
        assert_eq!(kind_of("src/main/java"), None);
        assert_eq!(kind_of("res"), None);
        assert_eq!(kind_of("res/../values"), None);
    }
}
