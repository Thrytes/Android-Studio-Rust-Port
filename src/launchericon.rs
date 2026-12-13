//! Adaptive launcher icon generation.
//!
//! Android 8.0+ launchers mask an adaptive icon: a background layer and a
//! foreground layer are composited, then the launcher applies its own shape.
//! This module renders the small set of XML resources a project needs for
//! that - the `mipmap-anydpi-v26` descriptors and the background color - and
//! exposes the density table so raster fallbacks can be sized consistently.
//! Everything is plain text; writing the files is left to the caller.

/// One generated resource: a path relative to `res/` and its XML content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IconFile {
    pub path: String,
    pub content: String,
}

/// The adaptive icon descriptor for `mipmap-anydpi-v26/ic_launcher.xml`.
///
/// `foreground` and `background` are resource names, not file paths: the
/// drawable is referenced as `@drawable/<foreground>` and the color as
/// `@color/<background>`.
pub fn adaptive_icon(foreground: &str, background: &str) -> String {
    let mut out = String::new();
    out.push_str("<adaptive-icon xmlns:android=\"http://schemas.android.com/apk/res/android\">");
    out.push_str(&format!(
        "<background android:drawable=\"@color/{}\"/>",
        background
    ));
    out.push_str(&format!(
        "<foreground android:drawable=\"@drawable/{}\"/>",
        foreground
    ));
    out.push_str("</adaptive-icon>");
    out
}

/// The round variant for `mipmap-anydpi-v26/ic_launcher_round.xml`.
///
/// Round and square launchers consume the same adaptive-icon grammar; only
/// the file name differs, so this is the same document as [`adaptive_icon`].
pub fn adaptive_icon_round(foreground: &str, background: &str) -> String {
    adaptive_icon(foreground, background)
}

/// The `values/ic_launcher_background.xml` color resource.
///
/// The color must be `#RRGGBB`; anything else falls back to white so a typo
/// cannot produce an unparseable resource.
pub fn background_xml(color: &str) -> String {
    let color = if valid_color(color) { color } else { "#FFFFFF" };
    format!(
        "<resources><color name=\"ic_launcher_background\">{}</color></resources>",
        color
    )
}

/// True for exactly `#RRGGBB` with six hex digits.
fn valid_color(color: &str) -> bool {
    let Some(hex) = color.strip_prefix('#') else {
        return false;
    };
    hex.len() == 6 && hex.chars().all(|ch| ch.is_ascii_hexdigit())
}

/// Launcher raster buckets and their nominal icon size in pixels.
///
/// These are the legacy launcher sizes; adaptive icons are 108dp overall,
/// with the foreground and background art sized 72dp inside them.
pub fn densities() -> &'static [(&'static str, u32)] {
    &[
        ("mdpi", 48),
        ("hdpi", 72),
        ("xhdpi", 96),
        ("xxhdpi", 144),
        ("xxxhdpi", 192),
    ]
}

/// Scale `base` (a pixel size measured at mdpi) into every density bucket.
pub fn density_sizes(base: u32) -> Vec<(&'static str, u32)> {
    densities()
        .iter()
        .map(|&(name, size)| (name, scale(base, size)))
        .collect()
}

/// Round `base * size / 48` half up without floating point.
///
/// 48 is the mdpi size and 24 is half of it, so adding 24 before the integer
/// division rounds to nearest. A saturating conversion keeps absurd inputs
/// from wrapping.
fn scale(base: u32, size: u32) -> u32 {
    let scaled = (u64::from(base) * u64::from(size) + 24) / 48;
    u32::try_from(scaled).unwrap_or(u32::MAX)
}

/// Every resource file for an adaptive launcher icon.
///
/// Always emits the adaptive descriptor and the background color; `round`
/// adds the `ic_launcher_round` variant that launchers with round masks
/// request. Density rasters are not emitted here - the caller sizes them
/// with [`density_sizes`].
pub fn plan(foreground: &str, background: &str, color: &str, round: bool) -> Vec<IconFile> {
    let mut files = Vec::with_capacity(if round { 3 } else { 2 });
    files.push(IconFile {
        path: "res/mipmap-anydpi-v26/ic_launcher.xml".to_string(),
        content: adaptive_icon(foreground, background),
    });
    if round {
        files.push(IconFile {
            path: "res/mipmap-anydpi-v26/ic_launcher_round.xml".to_string(),
            content: adaptive_icon_round(foreground, background),
        });
    }
    files.push(IconFile {
        path: "res/values/ic_launcher_background.xml".to_string(),
        content: background_xml(color),
    });
    files
}

/// Legacy launcher buckets, lowest density first.
///
/// These are the `mipmap-*` qualifiers pre-adaptive launchers read; the
/// names match [`densities`].
pub fn density_suffixes() -> &'static [&'static str] {
    &["mdpi", "hdpi", "xhdpi", "xxhdpi", "xxxhdpi"]
}

/// A legacy (pre-Android 8.0) launcher icon as a layer list.
///
/// The background layer references the color resource and the foreground
/// layer the drawable, so adaptive and legacy launchers share one set of
/// assets. The `android` namespace is declared on the root element because
/// `android:drawable` cannot resolve without it.
pub fn legacy_xml(foreground: &str, background: &str) -> String {
    let mut out = String::new();
    out.push_str("<layer-list xmlns:android=\"http://schemas.android.com/apk/res/android\">");
    out.push_str(&format!(
        "<item android:drawable=\"@color/{}\"/>",
        background
    ));
    out.push_str(&format!(
        "<item android:drawable=\"@drawable/{}\"/>",
        foreground
    ));
    out.push_str("</layer-list>");
    out
}

/// Legacy layer-list icons for every density bucket.
///
/// Emits `mipmap-<density>/ic_launcher.xml` for each entry in
/// [`density_suffixes`], plus the `ic_launcher_round.xml` variant when
/// `round` is set. The XML is identical in every bucket; only the resource
/// directory differs, which is how the platform picks a raster fallback.
pub fn legacy_icons(foreground: &str, background: &str, round: bool) -> Vec<IconFile> {
    let suffixes = density_suffixes();
    let mut files = Vec::with_capacity(suffixes.len() * if round { 2 } else { 1 });
    let content = legacy_xml(foreground, background);
    for suffix in suffixes {
        files.push(IconFile {
            path: format!("res/mipmap-{suffix}/ic_launcher.xml"),
            content: content.clone(),
        });
        if round {
            files.push(IconFile {
                path: format!("res/mipmap-{suffix}/ic_launcher_round.xml"),
                content: content.clone(),
            });
        }
    }
    files
}

/// [`plan`] plus the legacy density icons, deduplicated by path.
///
/// The adaptive descriptor is emitted first; a legacy file only survives if
/// no earlier file already claimed its path.
pub fn plan_with_legacy(
    foreground: &str,
    background: &str,
    color: &str,
    round: bool,
) -> Vec<IconFile> {
    let mut files = plan(foreground, background, color, round);
    for file in legacy_icons(foreground, background, round) {
        if !files.iter().any(|existing| existing.path == file.path) {
            files.push(file);
        }
    }
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adaptive_icon_references_foreground_and_background() {
        let xml = adaptive_icon("ic_launcher_foreground", "ic_launcher_background");
        assert!(xml.starts_with("<adaptive-icon"));
        assert!(xml.ends_with("</adaptive-icon>"));
        assert!(xml.contains("xmlns:android=\"http://schemas.android.com/apk/res/android\""));
        assert!(xml.contains("<background android:drawable=\"@color/ic_launcher_background\"/>"));
        assert!(xml.contains("<foreground android:drawable=\"@drawable/ic_launcher_foreground\"/>"));
    }

    #[test]
    fn round_icon_has_same_structure() {
        let round = adaptive_icon_round("fg", "bg");
        assert_eq!(round, adaptive_icon("fg", "bg"));
        assert!(round.contains("@color/bg"));
        assert!(round.contains("@drawable/fg"));
    }

    #[test]
    fn background_xml_keeps_a_valid_color() {
        let xml = background_xml("#336699");
        assert!(xml.contains("<color name=\"ic_launcher_background\">#336699</color>"));
    }

    #[test]
    fn background_xml_falls_back_to_white() {
        for bad in ["", "red", "#fff", "#12345", "#GGGGGG", "336699"] {
            assert!(
                background_xml(bad).contains(">#FFFFFF</color>"),
                "color {bad:?} should fall back"
            );
        }
    }

    #[test]
    fn densities_are_the_launcher_buckets() {
        assert_eq!(
            densities(),
            &[
                ("mdpi", 48),
                ("hdpi", 72),
                ("xhdpi", 96),
                ("xxhdpi", 144),
                ("xxxhdpi", 192)
            ]
        );
    }

    #[test]
    fn density_sizes_scale_from_48() {
        assert_eq!(
            density_sizes(48),
            vec![
                ("mdpi", 48),
                ("hdpi", 72),
                ("xhdpi", 96),
                ("xxhdpi", 144),
                ("xxxhdpi", 192)
            ]
        );
        assert_eq!(
            density_sizes(108),
            vec![
                ("mdpi", 108),
                ("hdpi", 162),
                ("xhdpi", 216),
                ("xxhdpi", 324),
                ("xxxhdpi", 432)
            ]
        );
    }

    #[test]
    fn density_sizes_round_half_up() {
        // 1dp at mdpi scales to 1.5px at hdpi, which rounds up to 2.
        assert_eq!(density_sizes(1)[1], ("hdpi", 2));
    }

    #[test]
    fn plan_without_round_has_two_files() {
        let files = plan(
            "ic_launcher_foreground",
            "ic_launcher_background",
            "#FF0000",
            false,
        );
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].path, "res/mipmap-anydpi-v26/ic_launcher.xml");
        assert_eq!(files[1].path, "res/values/ic_launcher_background.xml");
        assert!(files[1].content.contains("#FF0000"));
    }

    #[test]
    fn plan_with_round_has_three_files() {
        let files = plan("fg", "bg", "#00FF00", true);
        assert_eq!(files.len(), 3);
        assert!(files
            .iter()
            .any(|file| file.path == "res/mipmap-anydpi-v26/ic_launcher_round.xml"));
    }

    #[test]
    fn plan_paths_are_relative_and_under_res() {
        for round in [false, true] {
            for file in plan("fg", "bg", "#123456", round) {
                assert!(file.path.starts_with("res/"), "{}", file.path);
                assert!(!file.path.starts_with('/'), "{}", file.path);
                assert!(!file.path.contains('\\'), "{}", file.path);
            }
        }
    }

    #[test]
    fn density_suffixes_match_densities() {
        let names: Vec<&str> = densities().iter().map(|&(name, _)| name).collect();
        assert_eq!(density_suffixes(), names.as_slice());
    }

    #[test]
    fn legacy_xml_stacks_background_then_foreground() {
        let xml = legacy_xml("ic_launcher_foreground", "ic_launcher_background");
        assert!(xml.starts_with("<layer-list"));
        assert!(xml.ends_with("</layer-list>"));
        assert!(xml.contains("<item android:drawable=\"@color/ic_launcher_background\"/>"));
        assert!(xml.contains("<item android:drawable=\"@drawable/ic_launcher_foreground\"/>"));
        let color = xml.find("@color/").unwrap();
        let drawable = xml.find("@drawable/").unwrap();
        assert!(color < drawable, "background layer must come first");
    }

    #[test]
    fn legacy_icons_cover_every_density() {
        let files = legacy_icons("fg", "bg", false);
        assert_eq!(files.len(), density_suffixes().len());
        for (file, suffix) in files.iter().zip(density_suffixes()) {
            assert_eq!(file.path, format!("res/mipmap-{suffix}/ic_launcher.xml"));
            assert_eq!(file.content, legacy_xml("fg", "bg"));
            assert!(file.path.starts_with("res/"));
            assert!(!file.path.contains('\\'));
        }
    }

    #[test]
    fn legacy_icons_add_round_variant() {
        let files = legacy_icons("fg", "bg", true);
        assert_eq!(files.len(), density_suffixes().len() * 2);
        for suffix in density_suffixes() {
            assert!(files
                .iter()
                .any(|file| file.path == format!("res/mipmap-{suffix}/ic_launcher.xml")));
            assert!(files
                .iter()
                .any(|file| file.path == format!("res/mipmap-{suffix}/ic_launcher_round.xml")));
        }
        assert!(files
            .iter()
            .all(|file| file.content == legacy_xml("fg", "bg")));
    }

    #[test]
    fn plan_with_legacy_is_the_union_deduped() {
        for round in [false, true] {
            let base = plan("fg", "bg", "#123456", round);
            let legacy = legacy_icons("fg", "bg", round);
            let combined = plan_with_legacy("fg", "bg", "#123456", round);

            assert_eq!(combined.len(), base.len() + legacy.len());
            assert_eq!(&combined[..base.len()], base.as_slice());
            for file in base.iter().chain(legacy.iter()) {
                assert!(
                    combined.iter().any(|entry| entry.path == file.path),
                    "missing {}",
                    file.path
                );
            }

            let mut paths: Vec<&str> = combined.iter().map(|file| file.path.as_str()).collect();
            paths.sort_unstable();
            let total = paths.len();
            paths.dedup();
            assert_eq!(paths.len(), total, "duplicate paths in the plan");
        }
    }
}
