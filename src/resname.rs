//! Android resource folder and name parsing (`res/values-night/strings.xml`).
//!
//! A `res/` subfolder encodes two things in one segment: the resource kind and
//! the configuration qualifiers, e.g. `values-night-sw600dp`. The project tree,
//! the resource resolver and the file templates all need the same split, so it
//! lives here once instead of being re-derived with string arithmetic.

/// One file under `res/`: its kind, file stem and the folder's qualifiers.
///
/// `res/values-night/strings.xml` becomes kind `values`, name `strings`,
/// qualifiers `["night"]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceName {
    pub kind: String,
    pub name: String,
    pub qualifiers: Vec<String>,
}

/// Resource kinds Android accepts as the first segment of a `res/` folder.
///
/// Kept as a list (not an enum) because folders arrive as strings from the
/// filesystem and from user input; membership is the only operation needed.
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

/// Parse a project-relative path such as `res/values-night/strings.xml`.
///
/// Both `/` and `\` are accepted because paths reach this module from Gradle
/// (forward slashes) as well as from Windows file dialogs (backslashes). A path
/// without a `res` directory is not a resource path; it returns `None` rather
/// than guessing a kind from an unrelated folder name.
pub fn parse_path(relative: &str) -> Option<ResourceName> {
    let segments: Vec<&str> = relative
        .split(['/', '\\'])
        .filter(|segment| !segment.is_empty() && *segment != ".")
        .collect();
    let res = segments.iter().position(|segment| *segment == "res")?;
    let folder = *segments.get(res + 1)?;
    let file = *segments.get(res + 2)?;
    // A resource file sits directly in its type folder. Deeper nesting means
    // this is some other kind of path that merely contains a `res` segment.
    if segments.len() != res + 3 {
        return None;
    }
    let stem = match file.rsplit_once('.') {
        Some((stem, _extension)) if !stem.is_empty() => stem,
        Some(_) => return None,
        None => file,
    };
    if stem.is_empty() {
        return None;
    }
    Some(ResourceName {
        kind: kind_of(folder).to_string(),
        name: stem.to_string(),
        qualifiers: qualifiers(folder),
    })
}

/// The kind part of a folder: the text before the first `-`.
fn kind_of(folder: &str) -> &str {
    folder.split('-').next().unwrap_or(folder)
}

/// Configuration qualifiers of a folder: everything after the kind.
///
/// `values-night-sw600dp` -> `["night", "sw600dp"]`. Empty parts (a trailing or
/// doubled `-`) are dropped here; [`validate_folder`] reports them as errors.
pub fn qualifiers(folder: &str) -> Vec<String> {
    folder
        .split('-')
        .skip(1)
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect()
}

/// Android resource names are lowercase identifiers: `a-z`, `0-9` and `_`.
///
/// They may not start with a digit because the name becomes a field of the
/// generated `R` class, and a Java/Kotlin identifier cannot start with one.
pub fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("resource name is empty".to_string());
    }
    if name.starts_with(|c: char| c.is_ascii_digit()) {
        return Err(format!(
            "resource name '{name}' must not start with a digit"
        ));
    }
    if let Some(bad) = name
        .chars()
        .find(|c| !c.is_ascii_lowercase() && !c.is_ascii_digit() && *c != '_')
    {
        return Err(format!(
            "resource name '{name}' contains '{bad}'; only a-z, 0-9 and _ are allowed"
        ));
    }
    Ok(())
}

/// Validate a `res/` subfolder: a known kind plus optional qualifiers.
///
/// Qualifiers must be non-empty and lowercase; `values-NIGHT` or `values-` is
/// rejected because aapt would treat the folder as a different configuration
/// than the one the user meant.
pub fn validate_folder(folder: &str) -> Result<(), String> {
    let kind = kind_of(folder);
    if !KINDS.contains(&kind) {
        return Err(format!(
            "unknown resource kind '{kind}' in folder '{folder}'"
        ));
    }
    for qualifier in folder.split('-').skip(1) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_qualified_values_path() {
        let parsed = parse_path("res/values-night/strings.xml").unwrap();
        assert_eq!(parsed.kind, "values");
        assert_eq!(parsed.name, "strings");
        assert_eq!(parsed.qualifiers, vec!["night"]);
    }

    #[test]
    fn parses_unqualified_layout_path() {
        let parsed = parse_path("res/layout/activity_main.xml").unwrap();
        assert_eq!(parsed.kind, "layout");
        assert_eq!(parsed.name, "activity_main");
        assert!(parsed.qualifiers.is_empty());
    }

    #[test]
    fn parses_windows_backslash_path() {
        let parsed = parse_path(r"app\src\main\res\values-sw600dp\dimens.xml").unwrap();
        assert_eq!(parsed.kind, "values");
        assert_eq!(parsed.name, "dimens");
        assert_eq!(parsed.qualifiers, vec!["sw600dp"]);
    }

    #[test]
    fn rejects_paths_outside_res() {
        assert!(parse_path("src/main/java/Main.kt").is_none());
        assert!(parse_path("res/values").is_none());
        assert!(parse_path("").is_none());
    }

    #[test]
    fn splits_qualifiers_after_the_kind() {
        assert_eq!(qualifiers("values-night-sw600dp"), vec!["night", "sw600dp"]);
        assert_eq!(qualifiers("drawable"), Vec::<String>::new());
        assert_eq!(qualifiers("layout-land"), vec!["land"]);
    }

    #[test]
    fn accepts_valid_names() {
        assert!(validate_name("strings").is_ok());
        assert!(validate_name("activity_main2").is_ok());
        assert!(validate_name("_private").is_ok());
    }

    #[test]
    fn rejects_invalid_names() {
        assert!(validate_name("").is_err());
        assert!(validate_name("2fast").is_err());
        assert!(validate_name("Main").is_err());
        assert!(validate_name("with-dash").is_err());
        assert!(validate_name("with space").is_err());
    }

    #[test]
    fn accepts_valid_folders() {
        assert!(validate_folder("values").is_ok());
        assert!(validate_folder("values-night").is_ok());
        assert!(validate_folder("drawable-hdpi").is_ok());
        assert!(validate_folder("layout-sw600dp-land").is_ok());
    }

    #[test]
    fn rejects_invalid_folders() {
        assert!(validate_folder("").is_err());
        assert!(validate_folder("valuse").is_err());
        assert!(validate_folder("values-NIGHT").is_err());
        assert!(validate_folder("values-night-").is_err());
    }
}
