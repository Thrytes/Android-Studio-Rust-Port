//! Preview surface dimensions, in dp.
//!
//! A Compose preview can pin its size in three ways: a full device spec
//! (`device = "spec:width=411dp,height=891dp"`), individual `widthDp`/`heightDp`
//! parameters, or nothing at all, in which case the selected device profile
//! decides. This module owns that precedence so the preview panel and the
//! annotation parser agree on one answer.

/// Parse a dp value such as `411dp`, `411` or `"411dp"`.
///
/// Quotes and the `dp` unit are tolerated because annotation values arrive as
/// raw source text; the unit is case-insensitive. Zero is rejected because a
/// preview with no width or height cannot be laid out, and garbage returns
/// `None` rather than a silently wrong size.
pub fn parse_dp(value: &str) -> Option<u32> {
    let value = unquote(value).trim();
    let digits = strip_dp_suffix(value).trim();
    let dp: u32 = digits.parse().ok()?;
    // A zero-sized surface is never a valid preview; treat it as missing.
    if dp == 0 {
        return None;
    }
    Some(dp)
}

/// Parse a device spec such as `spec:width=411dp,height=891dp`.
///
/// The `spec:` prefix is optional and the key order is free, because the
/// device string is hand-written in annotations. Both dimensions must be
/// present and valid; a half-specified spec is treated as absent so the
/// caller can fall back to the individual dp parameters.
pub fn parse_spec(spec: &str) -> Option<(u32, u32)> {
    let spec = unquote(spec).trim();
    let spec = match spec.get(..5) {
        Some(prefix) if prefix.eq_ignore_ascii_case("spec:") => &spec[5..],
        _ => spec,
    };

    let mut width = None;
    let mut height = None;
    for part in spec.split(',') {
        let Some((key, value)) = part.split_once('=') else {
            continue;
        };
        let key = key.trim();
        // Unknown keys (`dpi`, `isRound`, ...) are ignored: device specs carry
        // more than size and rejecting them would lose the dimensions.
        if key.eq_ignore_ascii_case("width") {
            if let Some(dp) = parse_dp(value) {
                width = Some(dp);
            }
        } else if key.eq_ignore_ascii_case("height") {
            if let Some(dp) = parse_dp(value) {
                height = Some(dp);
            }
        }
    }
    Some((width?, height?))
}

/// The final preview bounds in dp.
///
/// Precedence mirrors the Android preview tooling: the device spec (or the
/// profile) supplies the base size, then `widthDp`/`heightDp` override it one
/// dimension at a time. Explicit dp values are applied last, so pinning a size
/// works even when a device is also named.
pub fn of(params: &[(String, String)], profile: (u32, u32)) -> (u32, u32) {
    let (mut width, mut height) = param(params, "device")
        .and_then(parse_spec)
        .unwrap_or(profile);

    if let Some(dp) = param(params, "widthDp").and_then(parse_dp) {
        width = dp;
    }
    if let Some(dp) = param(params, "heightDp").and_then(parse_dp) {
        height = dp;
    }
    (width, height)
}

/// The size shown next to the preview, e.g. `411 x 891 dp`.
pub fn label(bounds: (u32, u32)) -> String {
    format!("{} x {} dp", bounds.0, bounds.1)
}

/// Width divided by height, for keeping the surface proportional.
///
/// A zero height has no meaningful ratio, so it reports `0.0` instead of
/// producing infinity or NaN.
pub fn aspect(bounds: (u32, u32)) -> f32 {
    if bounds.1 == 0 {
        0.0
    } else {
        bounds.0 as f32 / bounds.1 as f32
    }
}

/// Whether the annotation pins its own size instead of trusting the profile.
///
/// Presence is enough: even a malformed value counts as an explicit choice,
/// because the user should see that their parameter was noticed.
pub fn is_explicit(params: &[(String, String)]) -> bool {
    params
        .iter()
        .any(|(name, _)| matches!(name.as_str(), "device" | "widthDp" | "heightDp"))
}

/// The first value for `key`, matched exactly like annotation parameter names.
fn param<'a>(params: &'a [(String, String)], key: &str) -> Option<&'a str> {
    params
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value.as_str())
}

/// Strip one layer of matching quotes from a raw annotation value.
fn unquote(value: &str) -> &str {
    let value = value.trim();
    for quote in ['"', '\''] {
        if let Some(inner) = value
            .strip_prefix(quote)
            .and_then(|inner| inner.strip_suffix(quote))
        {
            return inner;
        }
    }
    value
}

/// Remove a trailing `dp` unit, if present, in any case.
fn strip_dp_suffix(value: &str) -> &str {
    match value.get(value.len().saturating_sub(2)..) {
        Some(suffix) if suffix.eq_ignore_ascii_case("dp") => &value[..value.len() - 2],
        _ => value,
    }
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
    fn parse_dp_accepts_unit_quotes_and_bare_numbers() {
        assert_eq!(parse_dp("411dp"), Some(411));
        assert_eq!(parse_dp("411"), Some(411));
        assert_eq!(parse_dp("411DP"), Some(411));
        assert_eq!(parse_dp(" 411 dp "), Some(411));
        assert_eq!(parse_dp("\"411dp\""), Some(411));
        assert_eq!(parse_dp("'891'"), Some(891));
    }

    #[test]
    fn parse_dp_rejects_zero_and_garbage() {
        assert_eq!(parse_dp("0"), None);
        assert_eq!(parse_dp("0dp"), None);
        assert_eq!(parse_dp(""), None);
        assert_eq!(parse_dp("dp"), None);
        assert_eq!(parse_dp("abc"), None);
        assert_eq!(parse_dp("411px"), None);
        assert_eq!(parse_dp("-1"), None);
        assert_eq!(parse_dp("4.5"), None);
        assert_eq!(parse_dp("99999999999"), None);
    }

    #[test]
    fn parse_spec_accepts_both_orders_and_spaces() {
        assert_eq!(
            parse_spec("spec:width=411dp,height=891dp"),
            Some((411, 891))
        );
        assert_eq!(
            parse_spec("spec:height=891dp,width=411dp"),
            Some((411, 891))
        );
        assert_eq!(
            parse_spec(" spec: width = 411dp , height = 891dp "),
            Some((411, 891))
        );
        assert_eq!(parse_spec("width=411,height=891"), Some((411, 891)));
        assert_eq!(
            parse_spec("\"spec:width=411dp,height=891dp\""),
            Some((411, 891))
        );
    }

    #[test]
    fn parse_spec_needs_both_valid_dimensions() {
        assert_eq!(parse_spec("spec:width=411dp"), None);
        assert_eq!(parse_spec("spec:height=891dp"), None);
        assert_eq!(parse_spec("spec:width=0,height=891dp"), None);
        assert_eq!(parse_spec("garbage"), None);
        assert_eq!(parse_spec(""), None);
    }

    #[test]
    fn of_applies_explicit_dp_over_the_device_spec() {
        let params = params(&[
            ("device", "spec:width=411dp,height=891dp"),
            ("widthDp", "320"),
            ("heightDp", "480"),
        ]);
        assert_eq!(of(&params, (360, 640)), (320, 480));
    }

    #[test]
    fn of_uses_the_device_spec_without_explicit_dp() {
        let params = params(&[("device", "spec:width=411dp,height=891dp")]);
        assert_eq!(of(&params, (360, 640)), (411, 891));
    }

    #[test]
    fn of_overrides_one_dimension_at_a_time() {
        let pinned_width = params(&[
            ("device", "spec:width=411dp,height=891dp"),
            ("widthDp", "320"),
        ]);
        assert_eq!(of(&pinned_width, (360, 640)), (320, 891));

        let pinned_height = params(&[
            ("device", "spec:width=411dp,height=891dp"),
            ("heightDp", "480"),
        ]);
        assert_eq!(of(&pinned_height, (360, 640)), (411, 480));
    }

    #[test]
    fn of_ignores_an_invalid_explicit_dp() {
        let params = params(&[
            ("device", "spec:width=411dp,height=891dp"),
            ("widthDp", "abc"),
        ]);
        assert_eq!(of(&params, (360, 640)), (411, 891));
    }

    #[test]
    fn of_prefers_width_dp_and_keeps_profile_height() {
        let params = params(&[("widthDp", "500")]);
        assert_eq!(of(&params, (360, 640)), (500, 640));
    }

    #[test]
    fn of_prefers_height_dp_and_keeps_profile_width() {
        let params = params(&[("heightDp", "800")]);
        assert_eq!(of(&params, (360, 640)), (360, 800));
    }

    #[test]
    fn of_falls_back_to_profile() {
        assert_eq!(of(&[], (360, 640)), (360, 640));
        assert_eq!(of(&params(&[("uiMode", "night")]), (360, 640)), (360, 640));
    }

    #[test]
    fn of_ignores_invalid_device_spec() {
        let params = params(&[("device", "spec:width=411dp"), ("widthDp", "320")]);
        assert_eq!(of(&params, (360, 640)), (320, 640));
    }

    #[test]
    fn label_reads_as_width_by_height() {
        assert_eq!(label((411, 891)), "411 x 891 dp");
    }

    #[test]
    fn aspect_is_width_over_height() {
        let ratio = aspect((411, 891));
        assert!((ratio - 411.0 / 891.0).abs() < f32::EPSILON);
        assert_eq!(aspect((100, 0)), 0.0);
    }

    #[test]
    fn is_explicit_detects_size_params() {
        assert!(!is_explicit(&[]));
        assert!(!is_explicit(&params(&[("uiMode", "night")])));
        assert!(is_explicit(&params(&[(
            "device",
            "spec:width=411dp,height=891dp"
        )])));
        assert!(is_explicit(&params(&[("widthDp", "411")])));
        assert!(is_explicit(&params(&[("heightDp", "891")])));
    }
}
