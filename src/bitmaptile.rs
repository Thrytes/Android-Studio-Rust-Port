//! Bitmap tiling drawables: wrap a bitmap in a tile-mode drawable and count
//! how often its pattern repeats on a larger surface.
//!
//! A `<bitmap>` drawable with `android:tileMode="repeat"` repeats its source
//! instead of stretching it, which is what a bitmap used as a background
//! wants. `clamp` and `disabled` still stretch (the last edge, or the whole
//! source), so [`stretches`] exposes that distinction for the preview.
//!
//! Everything is std only and free of crate references, so the file can be
//! compiled and tested on its own as a crate root.

/// Namespace every emitted drawable element declares.
const ANDROID_NS: &str = "http://schemas.android.com/apk/res/android";

/// Tile modes accepted by `BitmapDrawable`, in canonical lowercase form.
const TILE_MODES: [&str; 4] = ["repeat", "mirror", "clamp", "disabled"];

/// Wrap `src` in a bitmap drawable that repeats its pattern.
pub fn tile_xml(src: &str) -> String {
    drawable_wrap(src, "repeat")
}

/// Wrap `src` in a bitmap drawable with the given tile mode.
///
/// Valid modes are normalized to lowercase because that is the spelling aapt
/// expects; an unknown mode is kept verbatim so the emitted XML shows what
/// the caller asked for instead of silently changing it.
pub fn drawable_wrap(src: &str, tile_mode: &str) -> String {
    // A caller may pass the full reference; never emit it twice.
    let src = src.strip_prefix("@drawable/").unwrap_or(src);
    let mode = if validate_tilemode(tile_mode).is_ok() {
        tile_mode.to_ascii_lowercase()
    } else {
        tile_mode.to_string()
    };
    // One element, indented so it can be dropped into a parent drawable as-is.
    format!(
        "    <bitmap xmlns:android=\"{ANDROID_NS}\" android:src=\"@drawable/{src}\" android:tileMode=\"{mode}\"/>"
    )
}

/// Number of tiles needed to cover a `width` x `height` surface.
///
/// Counts round up per axis so a partially covered edge still gets a tile.
/// A zero tile size cannot cover anything and yields `(0, 0)`, as does a zero
/// surface.
pub fn tiles_at(width: u32, height: u32, tile: (u32, u32)) -> (u32, u32) {
    // Both axes must have a size: a zero-width or zero-height pattern has no
    // area to repeat, and division by zero would panic.
    if tile.0 == 0 || tile.1 == 0 {
        return (0, 0);
    }
    (width.div_ceil(tile.0), height.div_ceil(tile.1))
}

/// Check that `mode` is one of the four `BitmapDrawable` tile modes.
///
/// Matching is case-insensitive so UI text such as `Repeat` round-trips.
pub fn validate_tilemode(mode: &str) -> Result<(), String> {
    if TILE_MODES
        .iter()
        .any(|known| known.eq_ignore_ascii_case(mode))
    {
        Ok(())
    } else {
        Err(format!(
            "unknown tile mode `{mode}`; expected one of {}",
            TILE_MODES.join(", ")
        ))
    }
}

/// Whether `mode` stretches the bitmap instead of repeating it.
///
/// `clamp` stretches the last row/column across the rest of the surface and
/// `disabled` stretches the whole source to fit. `repeat` and `mirror` tile.
pub fn stretches(mode: &str) -> bool {
    mode.eq_ignore_ascii_case("clamp") || mode.eq_ignore_ascii_case("disabled")
}

/// One-line description of the bitmap drawable, for logs and tooltips.
///
/// Example: `bitmap @drawable/tile, tileMode repeat`. A missing source is
/// reported as `(none)` and a missing tile mode as `disabled`, which is the
/// platform default.
pub fn summary(xml: &str) -> String {
    let src = attribute(xml, "android:src").unwrap_or("(none)");
    let mode = attribute(xml, "android:tileMode").unwrap_or("disabled");
    format!("bitmap {src}, tileMode {mode}")
}

/// Value of the first `name="..."` attribute in `xml`.
///
/// A deliberately small scanner, not an XML parser: drawable descriptors are
/// machine-generated, so finding the attribute name followed by `=` and a
/// quoted value is enough. A match that is not followed by `=` (for example
/// `android:srcCompat`) is skipped rather than mistaken for `android:src`.
fn attribute<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let mut search = 0;
    while let Some(relative) = xml[search..].find(name) {
        let start = search + relative;
        let after = start + name.len();
        let rest = xml[after..].trim_start();
        let Some(rest) = rest.strip_prefix('=') else {
            search = after;
            continue;
        };
        let rest = rest.trim_start();
        let quote = rest.chars().next()?;
        if quote != '"' && quote != '\'' {
            return None;
        }
        let value = &rest[quote.len_utf8()..];
        let end = value.find(quote)?;
        return Some(&value[..end]);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tile_xml_contains_src_and_repeat() {
        let xml = tile_xml("tile");
        assert!(xml.contains("xmlns:android=\"http://schemas.android.com/apk/res/android\""));
        assert!(xml.contains("android:src=\"@drawable/tile\""));
        assert!(xml.contains("android:tileMode=\"repeat\""));
        // Exactly one element, and it is self-closing.
        assert_eq!(xml.matches("<bitmap").count(), 1);
        assert!(xml.trim_end().ends_with("/>"));
    }

    #[test]
    fn wrap_with_mirror() {
        let xml = drawable_wrap("tile", "mirror");
        assert!(xml.contains("android:src=\"@drawable/tile\""));
        assert!(xml.contains("android:tileMode=\"mirror\""));
        // Valid modes are canonicalized for aapt.
        assert!(drawable_wrap("tile", "MIRROR").contains("tileMode=\"mirror\""));
    }

    #[test]
    fn a_full_reference_is_not_doubled() {
        let xml = drawable_wrap("@drawable/tile", "repeat");
        assert!(xml.contains("android:src=\"@drawable/tile\""));
        assert!(!xml.contains("@drawable/@drawable"));
    }

    #[test]
    fn tiles_round_up_per_axis() {
        assert_eq!(tiles_at(100, 50, (30, 20)), (4, 3));
        // Exact multiples do not gain an extra tile.
        assert_eq!(tiles_at(100, 50, (25, 25)), (4, 2));
        // A surface smaller than one tile still needs one tile.
        assert_eq!(tiles_at(10, 10, (20, 20)), (1, 1));
        // A zero surface needs no tiles.
        assert_eq!(tiles_at(0, 0, (20, 20)), (0, 0));
    }

    #[test]
    fn tiles_zero_tile() {
        assert_eq!(tiles_at(100, 100, (0, 0)), (0, 0));
        assert_eq!(tiles_at(100, 100, (0, 10)), (0, 0));
        assert_eq!(tiles_at(100, 100, (10, 0)), (0, 0));
    }

    #[test]
    fn validate_each_mode() {
        for mode in ["repeat", "mirror", "clamp", "disabled"] {
            assert_eq!(validate_tilemode(mode), Ok(()));
            assert_eq!(validate_tilemode(&mode.to_ascii_uppercase()), Ok(()));
        }
    }

    #[test]
    fn validate_invalid_mode_is_err() {
        let err = validate_tilemode("stretch").unwrap_err();
        assert!(err.contains("stretch"), "{err}");
        assert!(validate_tilemode("").is_err());
    }

    #[test]
    fn stretches_clamp_true_and_repeat_false() {
        assert!(stretches("clamp"));
        assert!(stretches("CLAMP"));
        assert!(stretches("disabled"));
        assert!(!stretches("repeat"));
        assert!(!stretches("mirror"));
    }

    #[test]
    fn summary_reports_src_and_mode() {
        assert_eq!(
            summary(&tile_xml("tile")),
            "bitmap @drawable/tile, tileMode repeat"
        );
        assert_eq!(
            summary(&drawable_wrap("photo", "mirror")),
            "bitmap @drawable/photo, tileMode mirror"
        );
    }

    #[test]
    fn empty_input() {
        // An empty source still renders the element; the reference is empty.
        let xml = tile_xml("");
        assert!(xml.contains("android:src=\"@drawable/\""));
        assert!(xml.contains("android:tileMode=\"repeat\""));

        // Missing attributes fall back to explicit placeholders.
        assert_eq!(summary(""), "bitmap (none), tileMode disabled");
        assert!(validate_tilemode("").is_err());
        assert_eq!(tiles_at(0, 0, (0, 0)), (0, 0));
    }
}
