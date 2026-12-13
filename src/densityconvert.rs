//! dp/px conversion for a named density bucket (parity item RS-534).
//!
//! Resource qualifiers name a density bucket such as `xhdpi`, not a dpi
//! number, so `24dp at xhdpi` has to resolve the bucket scale before the dp
//! value can become physical pixels. Requests accept the spellings used by
//! the resource tooling: `24dp @xhdpi`, `24 @xhdpi`, `24dp xhdpi` and the
//! `at` form shown in the converter UI.
//!
//! Everything is std only and free of crate references, so the file compiles
//! and tests on its own as a crate root.

/// Scale factor for a density bucket name: physical pixels per dp.
///
/// Matching is case-insensitive and ignores surrounding dashes because the
/// same names appear in qualifier notation such as `-xhdpi`. Unknown buckets,
/// including density-independent ones, have no scale.
pub fn parse_density(name: &str) -> Option<f32> {
    let name = name.trim().trim_matches('-');
    if name.eq_ignore_ascii_case("mdpi") {
        Some(1.0)
    } else if name.eq_ignore_ascii_case("hdpi") {
        Some(1.5)
    } else if name.eq_ignore_ascii_case("xhdpi") {
        Some(2.0)
    } else if name.eq_ignore_ascii_case("xxhdpi") {
        Some(3.0)
    } else if name.eq_ignore_ascii_case("xxxhdpi") {
        Some(4.0)
    } else {
        None
    }
}

/// Convert dp to physical pixels at `scale`, rounded to the nearest pixel.
///
/// A missing or non-positive scale cannot describe a pixel size, so it
/// returns 0 instead of producing a nonsensical value.
pub fn dp_to_px(dp: f32, scale: f32) -> u32 {
    if !(scale > 0.0) || !scale.is_finite() {
        return 0;
    }
    (dp * scale).round() as u32
}

/// Convert physical pixels to dp at `scale`, rounded to one decimal.
///
/// Non-positive scales return 0.0 for the same reason as [`dp_to_px`].
pub fn px_to_dp(px: u32, scale: f32) -> f32 {
    if !(scale > 0.0) || !scale.is_finite() {
        return 0.0;
    }
    round1(px as f32 / scale)
}

/// Parse a conversion request into its dp amount and density name.
///
/// The amount may carry a `dp` suffix in any case and the density may be
/// prefixed with `@`; standalone `dp` and `at` tokens are ignored so
/// `24 dp at xhdpi` works too. The density is lowercased but not validated:
/// [`convert`] decides whether it names a real bucket.
pub fn parse_request(text: &str) -> Option<(f32, String)> {
    let mut amount = None;
    let mut density = None;
    for token in text.split_whitespace() {
        if token.eq_ignore_ascii_case("at") || token.eq_ignore_ascii_case("dp") {
            continue;
        }
        if amount.is_none() {
            let value: f32 = strip_dp(token).parse().ok()?;
            if !value.is_finite() {
                return None;
            }
            amount = Some(value);
        } else if density.is_none() {
            let name = token
                .strip_prefix('@')
                .unwrap_or(token)
                .trim_matches('-');
            if name.is_empty() {
                return None;
            }
            density = Some(name.to_ascii_lowercase());
        } else {
            // A third value makes the request ambiguous, not convertible.
            return None;
        }
    }
    Some((amount?, density?))
}

/// Convert a request into a display line such as `24dp at xhdpi = 48px`.
///
/// Unknown density names and malformed amounts return `None`, so callers can
/// count them as invalid instead of showing a bogus conversion.
pub fn convert(request: &str) -> Option<String> {
    let (dp, density) = parse_request(request)?;
    let scale = parse_density(&density)?;
    let px = dp_to_px(dp, scale);
    Some(format!("{dp}dp at {density} = {px}px"))
}

/// One-line overview of a batch, e.g. `3 conversion(s), 1 invalid`.
///
/// The first count is every request in the batch, matching the per-item
/// listing; the second count is the requests [`convert`] rejects.
pub fn summary(requests: &[String]) -> String {
    let invalid = requests
        .iter()
        .filter(|request| convert(request).is_none())
        .count();
    format!("{} conversion(s), {} invalid", requests.len(), invalid)
}

/// Strip a case-insensitive `dp` suffix from `token`.
///
/// `get` keeps the slice on a character boundary, so a token ending in a
/// multi-byte character is returned unchanged instead of panicking.
fn strip_dp(token: &str) -> &str {
    match token.get(token.len().saturating_sub(2)..) {
        Some(suffix) if suffix.eq_ignore_ascii_case("dp") => &token[..token.len() - 2],
        _ => token,
    }
}

/// Round to one decimal, the precision the converter displays.
fn round1(value: f32) -> f32 {
    (value * 10.0).round() / 10.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_each_density_and_rejects_unknown_names() {
        assert_eq!(parse_density("mdpi"), Some(1.0));
        assert_eq!(parse_density("hdpi"), Some(1.5));
        assert_eq!(parse_density("xhdpi"), Some(2.0));
        assert_eq!(parse_density("xxhdpi"), Some(3.0));
        assert_eq!(parse_density("xxxhdpi"), Some(4.0));
        assert_eq!(parse_density("HDPI"), Some(1.5));
        assert_eq!(parse_density("-xhdpi"), Some(2.0));
        assert_eq!(parse_density(" -XXHDPI "), Some(3.0));
        assert_eq!(parse_density("nodpi"), None);
        assert_eq!(parse_density("drawable-hdpi"), None);
        assert_eq!(parse_density(""), None);
    }

    #[test]
    fn converts_dp_to_px_with_rounding() {
        assert_eq!(dp_to_px(24.0, 2.0), 48);
        assert_eq!(dp_to_px(16.0, 1.5), 24);
        // 1.5 dp at hdpi is 2.25 px, which rounds down to 2.
        assert_eq!(dp_to_px(1.5, 1.5), 2);
        // 1 dp at hdpi is exactly 1.5 px, and half rounds away from zero.
        assert_eq!(dp_to_px(1.0, 1.5), 2);
        assert_eq!(dp_to_px(0.0, 3.0), 0);
    }

    #[test]
    fn converts_px_to_dp_at_one_decimal() {
        assert_eq!(px_to_dp(48, 2.0), 24.0);
        assert_eq!(px_to_dp(64, 2.0), 32.0);
        assert_eq!(px_to_dp(1, 3.0), 0.3);
        assert_eq!(px_to_dp(45, 2.0), 22.5);
        assert_eq!(px_to_dp(0, 2.0), 0.0);
    }

    #[test]
    fn zero_scale_converts_to_zero() {
        assert_eq!(dp_to_px(24.0, 0.0), 0);
        assert_eq!(dp_to_px(24.0, -2.0), 0);
        assert_eq!(dp_to_px(24.0, f32::NAN), 0);

        assert_eq!(px_to_dp(48, 0.0), 0.0);
        assert_eq!(px_to_dp(48, -2.0), 0.0);
        assert_eq!(px_to_dp(48, f32::NAN), 0.0);
    }

    #[test]
    fn parses_request_forms() {
        assert_eq!(
            parse_request("24dp @xhdpi"),
            Some((24.0, "xhdpi".to_string()))
        );
        assert_eq!(
            parse_request("24 @xhdpi"),
            Some((24.0, "xhdpi".to_string()))
        );
        assert_eq!(
            parse_request("24dp xhdpi"),
            Some((24.0, "xhdpi".to_string()))
        );
        assert_eq!(
            parse_request("24 dp at XHDPI"),
            Some((24.0, "xhdpi".to_string()))
        );
        assert_eq!(
            parse_request(" 8.5DP  hdpi "),
            Some((8.5, "hdpi".to_string()))
        );
    }

    #[test]
    fn rejects_malformed_requests() {
        assert_eq!(parse_request(""), None);
        assert_eq!(parse_request("dp xhdpi"), None);
        assert_eq!(parse_request("24dp"), None);
        assert_eq!(parse_request("xhdpi 24dp"), None);
        assert_eq!(parse_request("24dp xhdpi extra"), None);
        assert_eq!(parse_request("NaNdp xhdpi"), None);
    }

    #[test]
    fn converts_valid_requests_to_a_display_line() {
        assert_eq!(
            convert("24dp at xhdpi"),
            Some("24dp at xhdpi = 48px".to_string())
        );
        assert_eq!(
            convert("24 @xhdpi"),
            Some("24dp at xhdpi = 48px".to_string())
        );
        assert_eq!(
            convert("16dp mdpi"),
            Some("16dp at mdpi = 16px".to_string())
        );
    }

    #[test]
    fn rejects_unknown_density_or_amount() {
        assert_eq!(convert("24dp at nodpi"), None);
        assert_eq!(convert("24dp at xhdpi extra"), None);
        assert_eq!(convert("abc at xhdpi"), None);
        assert_eq!(convert(""), None);
    }

    #[test]
    fn summarizes_conversions_and_invalid_requests() {
        let requests = vec![
            "24dp at xhdpi".to_string(),
            "16dp mdpi".to_string(),
            "24dp at nodpi".to_string(),
        ];
        assert_eq!(summary(&requests), "3 conversion(s), 1 invalid");
    }

    #[test]
    fn empty_batch_has_nothing_to_convert() {
        assert_eq!(summary(&[]), "0 conversion(s), 0 invalid");
    }
}
