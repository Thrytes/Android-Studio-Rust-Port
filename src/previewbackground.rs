//! Preview backgrounds: the `showBackground` flag and `backgroundColor`
//! parameter of a Compose preview annotation (catalog item RS-158).
//!
//! A preview paints a background only when the annotation asks for one, and
//! the colour may be a literal (`#FF0000`, `0xFF0000`) or a resource reference
//! (`@color/red`). This module decides whether the background is visible,
//! parses literal colours and picks readable text for a given background.
//! Nothing is rendered here.
//!
//! Everything is std-only and self-contained: the module is also compiled on
//! its own as a crate root, so it never reaches into the rest of the crate.

/// Whether the preview draws a background at all.
///
/// `showBackground = true` turns it on; the annotation default is off, so an
/// absent (or non-`true`) parameter means no background.
pub fn visible(params: &[(String, String)]) -> bool {
    param_value(params, "showBackground")
        .map(|value| value.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
}

/// The declared `backgroundColor` value, quotes stripped.
///
/// The value is kept as written (`#FF0000`, `0xFF0000`, `@color/red`) because
/// resolving a resource reference needs the resource table. An absent or
/// empty parameter is `None`.
pub fn of(params: &[(String, String)]) -> Option<String> {
    param_value(params, "backgroundColor")
}

/// Parse a literal colour into red, green and blue.
///
/// Accepts `#RGB`, `#RRGGBB`, `#AARRGGBB` (alpha ignored) and `0xRRGGBB`.
/// Resource references such as `@color/red` are `None`: this module has no
/// resource table to resolve them against.
pub fn parse_color(value: &str) -> Option<(u8, u8, u8)> {
    let value = value.trim();
    if let Some(hex) = value.strip_prefix('#') {
        return parse_hex(hex);
    }
    // `0x` is the Kotlin integer literal form; unlike `#` it carries no alpha.
    if let Some(hex) = value
        .strip_prefix("0x")
        .or_else(|| value.strip_prefix("0X"))
    {
        if hex.len() != 6 {
            return None;
        }
        return parse_hex(hex);
    }
    None
}

/// Readable text colour for `background`: `"black"` on light backgrounds,
/// `"white"` on dark ones.
pub fn contrast_text(background: (u8, u8, u8)) -> &'static str {
    let (red, green, blue) = background;
    // Rec. 601 perceived brightness: the eye weighs green far more than blue,
    // so a plain channel average would misjudge saturated colours.
    let luminance =
        (0.299 * f64::from(red) + 0.587 * f64::from(green) + 0.114 * f64::from(blue)) / 255.0;
    // Light backgrounds need dark text, dark backgrounds need light text.
    if luminance > 0.5 {
        "black"
    } else {
        "white"
    }
}

/// The colour actually painted behind the preview.
///
/// Nothing is painted unless the annotation asked for a background
/// (`showBackground = true`), matching the Compose preview. Then an explicit
/// literal `backgroundColor` wins and the theme background shows through
/// otherwise.
pub fn effective(
    params: &[(String, String)],
    theme_background: Option<(u8, u8, u8)>,
) -> Option<(u8, u8, u8)> {
    effective_with(params, &[], theme_background)
}

/// [`effective`] with `@color/...` references resolved from `colors`.
///
/// `colors` holds `(name, value)` pairs such as the entries of a values XML
/// file. An unknown reference falls back to the theme background.
pub fn effective_with(
    params: &[(String, String)],
    colors: &[(String, String)],
    theme_background: Option<(u8, u8, u8)>,
) -> Option<(u8, u8, u8)> {
    if !visible(params) {
        return None;
    }
    if let Some(value) = of(params) {
        if let Some(color) = parse_color(&value) {
            return Some(color);
        }
        if let Some(name) = value.strip_prefix("@color/") {
            if let Some((_, value)) = colors.iter().find(|(color, _)| color == name) {
                if let Some(color) = parse_color(value) {
                    return Some(color);
                }
            }
        }
    }
    theme_background
}

/// One-line background summary: `background: #FF0000` when a colour is
/// declared, `background: hidden` otherwise.
pub fn label(params: &[(String, String)]) -> String {
    match of(params) {
        Some(color) => format!("background: {color}"),
        None => "background: hidden".to_string(),
    }
}

/// The first value for `key`, trimmed with one pair of surrounding quotes
/// removed. Annotation values arrive raw from the parser, quotes included.
fn param_value(params: &[(String, String)], key: &str) -> Option<String> {
    params
        .iter()
        .find(|(name, _)| name.trim() == key)
        .map(|(_, value)| unquote(value))
        .filter(|value| !value.is_empty())
}

/// Strip one matching pair of surrounding quotes, keeping the inner text.
fn unquote(value: &str) -> String {
    let value = value.trim();
    let first = value.chars().next();
    let last = value.chars().last();
    match (first, last) {
        // Quotes are ASCII, so slicing after the first and before the last
        // byte is always on a char boundary.
        (Some(first), Some(last))
            if first == last && (first == '"' || first == '\'') && value.len() >= 2 =>
        {
            value[1..value.len() - 1].trim().to_string()
        }
        _ => value.to_string(),
    }
}

/// Parse the digits after a `#` or `0x` prefix.
fn parse_hex(hex: &str) -> Option<(u8, u8, u8)> {
    // Hex digits are ASCII, so this check also keeps the slices below on char
    // boundaries for arbitrary (possibly multi-byte) input.
    if !hex.chars().all(|ch| ch.is_ascii_hexdigit()) {
        return None;
    }
    match hex.len() {
        // Short form: one digit per channel, repeated to fill the byte.
        3 => Some((
            byte(&hex[0..1])? * 17,
            byte(&hex[1..2])? * 17,
            byte(&hex[2..3])? * 17,
        )),
        6 => Some((byte(&hex[0..2])?, byte(&hex[2..4])?, byte(&hex[4..6])?)),
        // Android writes `#AARRGGBB`; alpha is dropped because a preview
        // background is painted opaque.
        8 => Some((byte(&hex[2..4])?, byte(&hex[4..6])?, byte(&hex[6..8])?)),
        _ => None,
    }
}

/// One hex byte, e.g. `"FF"` -> 255.
fn byte(pair: &str) -> Option<u8> {
    u8::from_str_radix(pair, 16).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
    }

    #[test]
    fn visible_reads_the_flag() {
        assert!(visible(&params(&[("showBackground", "true")])));
        assert!(!visible(&params(&[("showBackground", "false")])));
    }

    #[test]
    fn visible_defaults_to_false() {
        assert!(!visible(&[]));
        assert!(!visible(&params(&[("backgroundColor", "\"#FF0000\"")])));
    }

    #[test]
    fn of_strips_quotes() {
        assert_eq!(
            of(&params(&[("backgroundColor", "\"#FF0000\"")])),
            Some("#FF0000".to_string())
        );
    }

    #[test]
    fn of_keeps_literal_forms() {
        assert_eq!(
            of(&params(&[("backgroundColor", "0xFF0000")])),
            Some("0xFF0000".to_string())
        );
        assert_eq!(
            of(&params(&[("backgroundColor", "@color/red")])),
            Some("@color/red".to_string())
        );
    }

    #[test]
    fn of_absent_or_empty_is_none() {
        assert_eq!(of(&[]), None);
        assert_eq!(of(&params(&[("backgroundColor", "\"\"")])), None);
        assert_eq!(of(&params(&[("showBackground", "true")])), None);
    }

    #[test]
    fn parse_short_hex_expands_each_digit() {
        assert_eq!(parse_color("#F00"), Some((255, 0, 0)));
        assert_eq!(parse_color("#0f8"), Some((0, 255, 136)));
    }

    #[test]
    fn parse_long_hex() {
        assert_eq!(parse_color("#FF0000"), Some((255, 0, 0)));
        assert_eq!(parse_color("#12AB34"), Some((0x12, 0xAB, 0x34)));
    }

    #[test]
    fn parse_alpha_hex_ignores_alpha() {
        assert_eq!(parse_color("#80FF0000"), Some((255, 0, 0)));
        assert_eq!(parse_color("#0012AB34"), Some((0x12, 0xAB, 0x34)));
    }

    #[test]
    fn parse_kotlin_hex_literal() {
        assert_eq!(parse_color("0xFF0000"), Some((255, 0, 0)));
        assert_eq!(parse_color("0X00FF00"), Some((0, 255, 0)));
    }

    #[test]
    fn parse_resource_reference_is_none() {
        assert_eq!(parse_color("@color/red"), None);
    }

    #[test]
    fn parse_malformed_is_none() {
        assert_eq!(parse_color(""), None);
        assert_eq!(parse_color("#"), None);
        assert_eq!(parse_color("#FFF00"), None);
        assert_eq!(parse_color("#GG0000"), None);
        assert_eq!(parse_color("0xFFF"), None);
        assert_eq!(parse_color("red"), None);
        // Multi-byte text must not panic while slicing.
        assert_eq!(parse_color("#ééé"), None);
    }

    #[test]
    fn contrast_is_black_on_light_backgrounds() {
        assert_eq!(contrast_text((255, 255, 255)), "black");
        assert_eq!(contrast_text((255, 255, 0)), "black");
    }

    #[test]
    fn contrast_is_white_on_dark_backgrounds() {
        assert_eq!(contrast_text((0, 0, 0)), "white");
        assert_eq!(contrast_text((0, 0, 255)), "white");
    }

    #[test]
    fn effective_prefers_the_explicit_colour() {
        let declared = params(&[
            ("showBackground", "true"),
            ("backgroundColor", "\"#FF0000\""),
        ]);
        assert_eq!(effective(&declared, Some((0, 0, 0))), Some((255, 0, 0)));
    }

    #[test]
    fn effective_requires_the_background_flag() {
        // A colour alone paints nothing: the Compose preview background is
        // off unless showBackground is true.
        assert_eq!(
            effective(
                &params(&[("backgroundColor", "\"#FF0000\"")]),
                Some((1, 2, 3))
            ),
            None
        );
        assert_eq!(
            effective(
                &params(&[
                    ("showBackground", "true"),
                    ("backgroundColor", "\"#FF0000\"")
                ]),
                Some((1, 2, 3))
            ),
            Some((255, 0, 0))
        );
    }

    #[test]
    fn effective_with_resolves_color_references() {
        let declared = params(&[
            ("showBackground", "true"),
            ("backgroundColor", "@color/brand"),
        ]);
        let colors = vec![("brand".to_string(), "#336699".to_string())];
        assert_eq!(
            effective_with(&declared, &colors, None),
            Some((0x33, 0x66, 0x99))
        );
        // An unknown reference falls back to the theme background.
        assert_eq!(
            effective_with(&declared, &[], Some((1, 2, 3))),
            Some((1, 2, 3))
        );
        // The flag still gates a resource reference.
        let hidden = params(&[("backgroundColor", "@color/brand")]);
        assert_eq!(effective_with(&hidden, &colors, Some((1, 2, 3))), None);
    }

    #[test]
    fn effective_uses_the_theme_only_when_visible() {
        let theme = Some((10, 20, 30));
        assert_eq!(
            effective(&params(&[("showBackground", "true")]), theme),
            theme
        );
        assert_eq!(effective(&[], theme), None);
        assert_eq!(
            effective(&params(&[("showBackground", "false")]), theme),
            None
        );
    }

    #[test]
    fn effective_theme_is_none_without_a_theme() {
        assert_eq!(
            effective(&params(&[("showBackground", "true")]), None),
            None
        );
    }

    #[test]
    fn label_shows_the_declared_colour() {
        assert_eq!(
            label(&params(&[("backgroundColor", "\"#FF0000\"")])),
            "background: #FF0000"
        );
        assert_eq!(
            label(&params(&[("backgroundColor", "0xFF0000")])),
            "background: 0xFF0000"
        );
    }

    #[test]
    fn label_without_a_colour_is_hidden() {
        assert_eq!(label(&[]), "background: hidden");
        assert_eq!(
            label(&params(&[("showBackground", "true")])),
            "background: hidden"
        );
    }
}
