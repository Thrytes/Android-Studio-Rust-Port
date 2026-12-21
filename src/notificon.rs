//! Notification icon asset planning, mirroring Android Studio's Image Asset
//! Studio for notification icons.
//!
//! A notification icon is a single-colour (white) silhouette on a transparent
//! background. This module plans the five density variants of one source
//! image, validates the resource name, and runs cheap sanity checks on the
//! raw pixels so a bad asset is caught before it is written to `res/`.

/// One planned density variant of a notification icon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotifIcon {
    /// Resource name without extension, e.g. `ic_stat_note`.
    pub name: String,
    /// Density bucket, e.g. `xhdpi`.
    pub density: String,
    /// Edge length in pixels for a 24dp icon at this density.
    pub size: u32,
    /// Output path relative to `res/`, e.g. `drawable-xhdpi/ic_stat_note.png`.
    pub path: String,
}

/// Density buckets and their pixel size for a 24dp notification icon.
///
/// Notification icons are 24dp, so each bucket is `24 * scale`. Kept as a
/// static array so `densities()` can hand out a `'static` slice without
/// allocating.
static DENSITIES: [(&str, u32); 5] = [
    ("mdpi", 24),
    ("hdpi", 36),
    ("xhdpi", 48),
    ("xxhdpi", 72),
    ("xxxhdpi", 96),
];

/// All supported density buckets, in increasing order of size.
pub fn densities() -> &'static [(&'static str, u32)] {
    &DENSITIES
}

/// Check that `name` is a valid Android resource name for a drawable.
///
/// Only lowercase letters, digits and `_` are allowed, the name must not be
/// empty and must not start with a digit: `aapt` rejects anything else, so
/// failing here gives a better message than a later build error.
pub fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("name must not be empty".to_string());
    }
    if name.starts_with(|c: char| c.is_ascii_digit()) {
        return Err(format!("name {name:?} must not start with a digit"));
    }
    if let Some(bad) = name
        .chars()
        .find(|&c| !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'))
    {
        return Err(format!(
            "name {name:?} contains {bad:?}; use lowercase letters, digits or '_'"
        ));
    }
    Ok(())
}

/// Plan one icon per density bucket for `name`.
///
/// Paths are relative to `res/` and use the standard `drawable-<density>`
/// folder layout, so the caller can join them with the resource root.
pub fn plan(name: &str) -> Result<Vec<NotifIcon>, String> {
    validate_name(name)?;
    Ok(densities()
        .iter()
        .map(|&(density, size)| NotifIcon {
            name: name.to_string(),
            density: density.to_string(),
            size,
            path: format!("drawable-{density}/{name}.png"),
        })
        .collect())
}

/// True when every non-transparent RGBA pixel is pure white.
///
/// Notification icons are tinted by the system, so only their alpha mask is
/// meaningful; coloured pixels mean the source image was not a silhouette.
/// Fully transparent pixels are ignored whatever their RGB values. An empty
/// buffer is rejected because it contains no icon at all.
pub fn white_only(rgba: &[u8]) -> bool {
    if rgba.is_empty() {
        return false;
    }
    // Only whole 4-byte pixels count; a trailing partial pixel is ignored.
    rgba.as_chunks::<4>().0.iter().all(|px| {
        let (r, g, b, a) = (px[0], px[1], px[2], px[3]);
        // Alpha 0 is invisible, so its colour never reaches the screen.
        a == 0 || (r == 255 && g == 255 && b == 255)
    })
}

/// Report problems with an icon's alpha mask.
///
/// The mask must be a square, non-empty image with a transparent background;
/// an all-opaque mask means the icon would render as a solid block. An empty
/// result means the mask looks usable.
pub fn silhouette_check(alpha: &[u8], width: u32, height: u32) -> Vec<String> {
    let mut issues = Vec::new();
    // Skip the all-alpha checks for an empty mask: `all` would be vacuously
    // true and report both "empty" and "opaque background" at once.
    if !alpha.is_empty() {
        if alpha.iter().all(|&a| a == 0) {
            issues.push("empty".to_string());
        } else if alpha.iter().all(|&a| a == 255) {
            issues.push("opaque background".to_string());
        }
    }
    // Multiply as u64 so huge dimensions cannot overflow u32.
    let expected = u64::from(width) * u64::from(height);
    if expected != alpha.len() as u64 {
        issues.push("wrong size".to_string());
    }
    if width != height {
        issues.push("not square".to_string());
    }
    issues
}

/// One-line description such as `5 icon(s): mdpi 24, hdpi 36, ...`.
pub fn summary(icons: &[NotifIcon]) -> String {
    if icons.is_empty() {
        return "0 icon(s)".to_string();
    }
    let entries: Vec<String> = icons
        .iter()
        .map(|icon| format!("{} {}", icon.density, icon.size))
        .collect();
    format!("{} icon(s): {}", icons.len(), entries.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn densities_cover_all_buckets() {
        let all = densities();
        assert_eq!(all.len(), 5);
        assert_eq!(
            all,
            &[
                ("mdpi", 24),
                ("hdpi", 36),
                ("xhdpi", 48),
                ("xxhdpi", 72),
                ("xxxhdpi", 96),
            ]
        );
    }

    #[test]
    fn validate_accepts_good_names() {
        for name in ["ic_stat_note", "note", "note_2", "_private"] {
            assert_eq!(validate_name(name), Ok(()), "{name:?}");
        }
    }

    #[test]
    fn validate_rejects_bad_names() {
        for name in ["", "Note", "ic-stat", "2note", "note!", "note icon"] {
            assert!(validate_name(name).is_err(), "{name:?}");
        }
    }

    #[test]
    fn plan_has_one_icon_per_density() {
        let icons = plan("ic_stat_note").expect("valid name");
        assert_eq!(icons.len(), 5);
        assert_eq!(icons[0].name, "ic_stat_note");
        assert_eq!(icons[0].density, "mdpi");
        assert_eq!(icons[0].size, 24);
        assert_eq!(icons[0].path, "drawable-mdpi/ic_stat_note.png");
        assert_eq!(icons[4].density, "xxxhdpi");
        assert_eq!(icons[4].size, 96);
        assert_eq!(icons[4].path, "drawable-xxxhdpi/ic_stat_note.png");
    }

    #[test]
    fn plan_rejects_bad_name() {
        assert!(plan("Bad-Name").is_err());
    }

    #[test]
    fn white_only_accepts_white_and_transparent() {
        // Transparent pixels may carry any RGB value.
        assert!(white_only(&[255, 255, 255, 255, 0, 0, 0, 0]));
        assert!(white_only(&[255, 255, 255, 128]));
    }

    #[test]
    fn white_only_rejects_colored_pixel() {
        assert!(!white_only(&[255, 255, 255, 255, 255, 0, 0, 255]));
    }

    #[test]
    fn white_only_rejects_empty() {
        assert!(!white_only(&[]));
    }

    #[test]
    fn silhouette_flags_empty_mask() {
        let alpha = vec![0u8; 24 * 24];
        assert_eq!(silhouette_check(&alpha, 24, 24), vec!["empty"]);
    }

    #[test]
    fn silhouette_flags_opaque_background() {
        let alpha = vec![255u8; 24 * 24];
        assert_eq!(silhouette_check(&alpha, 24, 24), vec!["opaque background"]);
    }

    #[test]
    fn silhouette_flags_size_mismatch() {
        // Square dimensions, wrong buffer length: only the size is wrong.
        assert_eq!(
            silhouette_check(&[0, 128, 128, 128, 128], 2, 2),
            vec!["wrong size"]
        );
    }

    #[test]
    fn silhouette_flags_not_square() {
        assert_eq!(
            silhouette_check(&[0, 128, 128, 128, 128, 128], 2, 3),
            vec!["not square"]
        );
    }

    #[test]
    fn silhouette_accepts_good_mask() {
        let alpha = vec![128u8; 24 * 24];
        assert!(silhouette_check(&alpha, 24, 24).is_empty());
    }

    #[test]
    fn summary_lists_density_and_size() {
        let icons = plan("ic_stat_note").expect("valid name");
        assert_eq!(
            summary(&icons),
            "5 icon(s): mdpi 24, hdpi 36, xhdpi 48, xxhdpi 72, xxxhdpi 96"
        );
        assert_eq!(summary(&[]), "0 icon(s)");
    }
}
