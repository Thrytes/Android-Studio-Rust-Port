//! Android resource directory qualifiers.
//!
//! A resource directory name encodes a type plus configuration qualifiers:
//! `values-night`, `drawable-hdpi`, `mipmap-anydpi-v26`. Qualifier order is
//! significant to `aapt2` — it walks a fixed priority list, so
//! `drawable-night-hdpi` is valid while `drawable-hdpi-night` is not. These
//! helpers parse an existing folder name, validate and order qualifiers when
//! creating a new directory, and build the paths inside it.
//!
//! Everything is std only and free of crate references, so the file can be
//! compiled and tested on its own as a crate root.

/// Resource folder types that can carry qualifiers.
const KINDS: &[&str] = &[
    "values",
    "layout",
    "drawable",
    "mipmap",
    "xml",
    "anim",
    "color",
    "menu",
    "raw",
    "font",
    "navigation",
];

/// Extensions aapt accepts for a resource file.
const EXTENSIONS: &[&str] = &["xml", "png", "webp", "jpg", "json", "txt"];

/// Names aapt reserves for other meanings.
const RESERVED_NAMES: &[&str] = &["class", "default", "null", "void"];

/// Longest resource file name aapt accepts.
const MAX_NAME_LEN: usize = 64;

// Canonical qualifier ranks, low sorts first. The numbering mirrors `aapt2`'s
// priority list and leaves gaps for categories without a known qualifier here:
// locale (language, region), layout direction, smallest width, width, height,
// size, aspect, round, wide gamut, orientation, ui mode, night mode, density,
// touchscreen, keyboard, navigation, api level.
const RANK_LOCALE_LANGUAGE: u8 = 10;
const RANK_LOCALE_REGION: u8 = 11;
const RANK_SMALLEST_WIDTH: u8 = 30;
const RANK_WIDTH: u8 = 40;
const RANK_HEIGHT: u8 = 50;
const RANK_ORIENTATION: u8 = 100;
const RANK_UI_MODE: u8 = 110;
const RANK_NIGHT: u8 = 120;
const RANK_DENSITY: u8 = 130;
const RANK_API_LEVEL: u8 = 170;

/// A parsed resource folder name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QualifiedDir {
    /// The folder name as given, e.g. `values-night`.
    pub folder: String,
    /// The resource type, e.g. `values`.
    pub kind: String,
    /// Qualifiers after the type, in their original order.
    pub qualifiers: Vec<String>,
}

/// Split a resource folder name into its kind and qualifiers.
///
/// Returns `None` when the first segment is not a known resource kind. The
/// qualifiers are not validated here: parsing preserves what is on disk, while
/// [`create_dir`] is the place that enforces correctness.
pub fn parse_folder(folder: &str) -> Option<QualifiedDir> {
    let mut segments = folder.split('-');
    let kind = segments.next()?;
    if !known_kind(kind) {
        return None;
    }
    Some(QualifiedDir {
        folder: folder.to_string(),
        kind: kind.to_string(),
        qualifiers: segments.map(str::to_string).collect(),
    })
}

/// Whether `kind` is a resource folder type this module understands.
pub fn known_kind(kind: &str) -> bool {
    KINDS.contains(&kind)
}

/// Whether `qualifier` is a configuration qualifier we can place in order.
///
/// Exact names cover the common enum-like qualifiers; language, region,
/// screen-size dp and API level are recognized by their documented shapes
/// (`de`, `rDE`, `sw600dp`, `w600dp`, `h720dp`, `v26`).
pub fn known_qualifier(qualifier: &str) -> bool {
    match qualifier {
        "night" | "notnight" | "land" | "port" | "hdpi" | "mdpi" | "xhdpi" | "xxhdpi"
        | "xxxhdpi" | "anydpi" | "car" | "desk" | "watch" | "te" => true,
        _ => {
            is_language(qualifier)
                || is_region(qualifier)
                || is_dp(qualifier, "sw")
                || is_dp(qualifier, "w")
                || is_dp(qualifier, "h")
                || is_version(qualifier)
        }
    }
}

/// Create a resource folder name from a kind and qualifiers.
///
/// Validates the kind and every qualifier, rejects duplicates, then sorts into
/// `aapt2`'s canonical order. Returns `kind-q1-q2`, or just `kind` when there
/// are no qualifiers.
pub fn create_dir(kind: &str, qualifiers: &[&str]) -> Result<String, String> {
    if !known_kind(kind) {
        return Err(format!("unknown resource kind: {kind}"));
    }
    let mut checked: Vec<&str> = Vec::with_capacity(qualifiers.len());
    for &qualifier in qualifiers {
        if !known_qualifier(qualifier) {
            return Err(format!("unknown resource qualifier: {qualifier}"));
        }
        if checked.contains(&qualifier) {
            return Err(format!("duplicate resource qualifier: {qualifier}"));
        }
        checked.push(qualifier);
    }
    // Stable sort: qualifiers of one category keep their given order, which
    // matters for locale pairs such as `de-rDE`.
    checked.sort_by_key(|qualifier| qualifier_rank(qualifier));
    let mut folder = kind.to_string();
    for qualifier in checked {
        folder.push('-');
        folder.push_str(qualifier);
    }
    Ok(folder)
}

/// File path for a resource inside a qualified directory.
///
/// `target_file("values-night", "colors", "xml")` is
/// `values-night/colors.xml`. Android resource paths always use `/`, and the
/// extension is written lowercase because aapt keys resource files off its
/// exact spelling. Validate the inputs with [`validate_file`] first.
pub fn target_file(dir: &str, name: &str, extension: &str) -> String {
    let extension = extension
        .strip_prefix('.')
        .unwrap_or(extension)
        .to_ascii_lowercase();
    if extension.is_empty() {
        format!("{dir}/{name}")
    } else {
        format!("{dir}/{name}.{extension}")
    }
}

/// Validate the file name and extension of a resource inside a qualified
/// directory.
///
/// The name becomes a field of the generated `R` class, so it is a lowercase
/// identifier: `a-z`, `0-9` and `_`, not starting with a digit, at most 64
/// characters and not one of the words aapt reserves. The extension must be
/// one aapt can package. Called before writing so the dialog can explain the
/// problem instead of creating a file Android cannot index.
pub fn validate_file(name: &str, extension: &str) -> Result<(), String> {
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
    let extension = extension.trim_start_matches('.').to_ascii_lowercase();
    if !EXTENSIONS.contains(&extension.as_str()) {
        return Err(format!(
            "unsupported resource extension '{extension}'; expected one of {}",
            EXTENSIONS.join(", ")
        ));
    }
    Ok(())
}

/// Starter content for a resource file in `dir`.
///
/// A values file must have a root element to be valid XML, so it starts as an
/// empty `<resources>` block; every other resource type is authored as-is
/// (layout XML, drawable, bitmap) and starts empty.
pub fn initial_content(dir: &str) -> String {
    match dir.split('-').next() {
        Some("values") => "<resources>\n</resources>\n".to_string(),
        _ => String::new(),
    }
}

/// Two lowercase ASCII letters, Android's language code shape.
fn is_language(qualifier: &str) -> bool {
    qualifier.len() == 2 && qualifier.bytes().all(|byte| byte.is_ascii_lowercase())
}

/// `r` plus a two-letter uppercase region, e.g. `rDE`.
fn is_region(qualifier: &str) -> bool {
    let bytes = qualifier.as_bytes();
    bytes.len() == 3
        && bytes[0] == b'r'
        && bytes[1].is_ascii_uppercase()
        && bytes[2].is_ascii_uppercase()
}

/// `<prefix><digits>dp`, e.g. `sw600dp`, `w600dp`, `h720dp`.
fn is_dp(qualifier: &str, prefix: &str) -> bool {
    let Some(rest) = qualifier.strip_prefix(prefix) else {
        return false;
    };
    let Some(digits) = rest.strip_suffix("dp") else {
        return false;
    };
    !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
}

/// `v` plus digits, e.g. `v26`.
fn is_version(qualifier: &str) -> bool {
    let Some(digits) = qualifier.strip_prefix('v') else {
        return false;
    };
    !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
}

/// Sort rank for a validated qualifier.
fn qualifier_rank(qualifier: &str) -> u8 {
    match qualifier {
        "night" | "notnight" => RANK_NIGHT,
        "land" | "port" => RANK_ORIENTATION,
        "car" | "desk" | "watch" => RANK_UI_MODE,
        "hdpi" | "mdpi" | "xhdpi" | "xxhdpi" | "xxxhdpi" | "anydpi" => RANK_DENSITY,
        _ if is_language(qualifier) => RANK_LOCALE_LANGUAGE,
        _ if is_region(qualifier) => RANK_LOCALE_REGION,
        _ if qualifier.starts_with("sw") => RANK_SMALLEST_WIDTH,
        _ if qualifier.starts_with('w') => RANK_WIDTH,
        _ if qualifier.starts_with('h') => RANK_HEIGHT,
        _ if is_version(qualifier) => RANK_API_LEVEL,
        // Only reachable for qualifiers that skipped validation; sort them
        // last instead of panicking.
        _ => u8::MAX,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_night_folder() {
        let dir = parse_folder("values-night").expect("values is a known kind");
        assert_eq!(dir.folder, "values-night");
        assert_eq!(dir.kind, "values");
        assert_eq!(dir.qualifiers, vec!["night".to_string()]);
    }

    #[test]
    fn parses_density_folder() {
        let dir = parse_folder("drawable-hdpi").expect("drawable is a known kind");
        assert_eq!(dir.kind, "drawable");
        assert_eq!(dir.qualifiers, vec!["hdpi".to_string()]);
    }

    #[test]
    fn parses_locale_folder() {
        let dir = parse_folder("values-de-rDE").expect("values is a known kind");
        assert_eq!(dir.kind, "values");
        assert_eq!(dir.qualifiers, vec!["de".to_string(), "rDE".to_string()]);
    }

    #[test]
    fn parses_multi_qualifier_folder() {
        let dir = parse_folder("mipmap-anydpi-v26").expect("mipmap is a known kind");
        assert_eq!(dir.kind, "mipmap");
        assert_eq!(
            dir.qualifiers,
            vec!["anydpi".to_string(), "v26".to_string()]
        );
    }

    #[test]
    fn bare_values_has_no_qualifiers() {
        let dir = parse_folder("values").expect("values is a known kind");
        assert_eq!(dir.kind, "values");
        assert!(dir.qualifiers.is_empty());
    }

    #[test]
    fn unknown_kind_is_none() {
        assert!(parse_folder("foo-night").is_none());
        assert!(parse_folder("").is_none());
    }

    #[test]
    fn known_qualifiers() {
        for qualifier in [
            "night", "notnight", "land", "port", "hdpi", "mdpi", "xhdpi", "xxhdpi", "xxxhdpi",
            "anydpi", "de", "en", "te", "rDE", "sw600dp", "w600dp", "h720dp", "v26", "car", "desk",
            "watch",
        ] {
            assert!(known_qualifier(qualifier), "{qualifier} should be known");
        }
        for qualifier in ["bogus", "rde", "swdp", "w", "v", "night-mode", "DE"] {
            assert!(!known_qualifier(qualifier), "{qualifier} should be unknown");
        }
    }

    #[test]
    fn create_dir_sorts_canonically() {
        // Night mode outranks density.
        assert_eq!(
            create_dir("drawable", &["hdpi", "night"]).unwrap(),
            "drawable-night-hdpi"
        );
        // Locale comes first, smallest width before orientation before API.
        assert_eq!(
            create_dir("values", &["night", "de"]).unwrap(),
            "values-de-night"
        );
        assert_eq!(
            create_dir("layout", &["v26", "land", "sw600dp"]).unwrap(),
            "layout-sw600dp-land-v26"
        );
        // Region follows its language even when given first.
        assert_eq!(
            create_dir("values", &["rDE", "de"]).unwrap(),
            "values-de-rDE"
        );
        assert_eq!(create_dir("values", &[]).unwrap(), "values");
    }

    #[test]
    fn create_dir_rejects_duplicate_qualifier() {
        let error = create_dir("values", &["night", "night"]).unwrap_err();
        assert!(error.contains("duplicate"));
    }

    #[test]
    fn create_dir_rejects_unknown_qualifier() {
        let error = create_dir("values", &["bogus"]).unwrap_err();
        assert!(error.contains("bogus"));
    }

    #[test]
    fn create_dir_rejects_unknown_kind() {
        let error = create_dir("bogus", &[]).unwrap_err();
        assert!(error.contains("bogus"));
    }

    #[test]
    fn builds_target_file() {
        assert_eq!(
            target_file("values-night", "colors", "xml"),
            "values-night/colors.xml"
        );
        assert_eq!(
            target_file("drawable-hdpi", "icon", "png"),
            "drawable-hdpi/icon.png"
        );
        // Windows dialogs hand out uppercase extensions; aapt needs lowercase.
        assert_eq!(
            target_file("drawable-hdpi", "icon", ".PNG"),
            "drawable-hdpi/icon.png"
        );
    }

    #[test]
    fn validate_file_accepts_android_names() {
        assert!(validate_file("colors", "xml").is_ok());
        assert!(validate_file("icon_2x", "webp").is_ok());
        assert!(validate_file("_private", ".json").is_ok());
        assert!(validate_file(&"a".repeat(MAX_NAME_LEN), "xml").is_ok());
    }

    #[test]
    fn validate_file_explains_bad_names() {
        assert!(validate_file("", "xml").is_err());
        assert!(validate_file("Main", "xml").is_err());
        assert!(validate_file("2fast", "xml").is_err());
        assert!(validate_file("with-dash", "xml").is_err());
        assert!(validate_file("with space", "xml").is_err());
        assert!(validate_file("class", "xml").is_err());
        assert!(validate_file(&"a".repeat(MAX_NAME_LEN + 1), "xml").is_err());
    }

    #[test]
    fn validate_file_explains_bad_extensions() {
        assert!(validate_file("colors", "exe").is_err());
        assert!(validate_file("colors", "").is_err());
    }

    #[test]
    fn initial_content_for_values_only() {
        assert_eq!(
            initial_content("values-night"),
            "<resources>\n</resources>\n"
        );
        assert_eq!(initial_content("values"), "<resources>\n</resources>\n");
        assert_eq!(initial_content("drawable-hdpi"), "");
        assert_eq!(initial_content("layout-land"), "");
    }
}
