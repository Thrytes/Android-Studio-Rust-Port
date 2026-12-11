//! Preview device profiles and the screen bounds they select.
//!
//! The Compose preview picker offers a fixed list of device profiles. Choosing
//! one only changes how the preview is measured: the composable itself is not
//! re-inflated. Sizes are kept in physical pixels plus a dpi, the same pair the
//! Android preview panel uses, so density-dependent layout behaves exactly as
//! it would on that device.

/// One selectable preview device.
///
/// `width` and `height` are physical pixels in portrait orientation; `dpi` is
/// the screen density, where 160 dpi means one dp equals one pixel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceProfile {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub dpi: u32,
}

/// The built-in profile list, ordered roughly from phone to tablet.
///
/// Values are the real screen resolutions and densities reported by these
/// devices (or their closest emulator definitions), so a preview sized here
/// matches what the running app would see.
pub fn profiles() -> Vec<DeviceProfile> {
    vec![
        profile("Pixel 7", 1080, 2400, 420),
        profile("Pixel 10a", 1080, 2424, 420),
        profile("Pixel Tablet", 2560, 1600, 320),
        profile("Nexus 5X", 1080, 1920, 420),
        profile("Galaxy S23", 1080, 2340, 425),
        profile("Generic 7in tablet", 800, 1280, 213),
    ]
}

/// Look up a profile by name.
///
/// Matching is case-insensitive but exact: "pixel 7" finds Pixel 7, while a
/// partial name does not, because a silent substring match could select a
/// different device than the one the user typed.
pub fn find(profile_list: &[DeviceProfile], name: &str) -> Option<DeviceProfile> {
    profile_list
        .iter()
        .find(|profile| profile.name.eq_ignore_ascii_case(name))
        .cloned()
}

/// The available screen bounds in pixels, as (width, height).
pub fn bounds(profile: &DeviceProfile) -> (u32, u32) {
    (profile.width, profile.height)
}

/// The available screen bounds in density-independent pixels.
///
/// One dp is 1/160 inch, so the scale factor is `dpi / 160`. The result is
/// rounded to one decimal because the preview size field shows one decimal and
/// an unrounded f32 would display misleading digits.
pub fn dp(profile: &DeviceProfile) -> (f32, f32) {
    let scale = profile.dpi as f32 / 160.0;
    (
        round_one_decimal(profile.width as f32 / scale),
        round_one_decimal(profile.height as f32 / scale),
    )
}

/// The name of the profile after `current`, wrapping to the first.
///
/// An unknown name starts from the first entry, so pressing "next" always
/// lands somewhere valid even after the list changed under a saved selection.
pub fn next(profile_list: &[DeviceProfile], current: &str) -> String {
    match position(profile_list, current) {
        Some(index) => profile_list[(index + 1) % profile_list.len()].name.clone(),
        None => first_name(profile_list),
    }
}

/// The name of the profile before `current`, wrapping to the last.
pub fn previous(profile_list: &[DeviceProfile], current: &str) -> String {
    match position(profile_list, current) {
        Some(index) => {
            let wrapped = (index + profile_list.len() - 1) % profile_list.len();
            profile_list[wrapped].name.clone()
        }
        None => first_name(profile_list),
    }
}

/// A one-line description for the preview header and device menus.
pub fn label(profile: &DeviceProfile) -> String {
    format!(
        "{} - {}x{} @ {}dpi",
        profile.name, profile.width, profile.height, profile.dpi
    )
}

/// Build a profile from a name and its pixel size.
fn profile(name: &str, width: u32, height: u32, dpi: u32) -> DeviceProfile {
    DeviceProfile {
        name: name.to_string(),
        width,
        height,
        dpi,
    }
}

/// Round to the single decimal place the UI displays.
fn round_one_decimal(value: f32) -> f32 {
    (value * 10.0).round() / 10.0
}

/// Index of `current` in the list, matched the same way as [`find`].
fn position(profile_list: &[DeviceProfile], current: &str) -> Option<usize> {
    profile_list
        .iter()
        .position(|profile| profile.name.eq_ignore_ascii_case(current))
}

/// The first name, or an empty string when the list is empty.
fn first_name(profile_list: &[DeviceProfile]) -> String {
    profile_list
        .first()
        .map(|profile| profile.name.clone())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixel_7() -> DeviceProfile {
        find(&profiles(), "Pixel 7").expect("Pixel 7 is a built-in profile")
    }

    #[test]
    fn profiles_are_offered_with_distinct_names() {
        let list = profiles();
        assert!(list.len() >= 6, "expected at least 6 profiles");

        let mut names: Vec<&str> = list.iter().map(|profile| profile.name.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), list.len(), "profile names must be distinct");

        for profile in &list {
            assert!(profile.width > 0, "{} has no width", profile.name);
            assert!(profile.height > 0, "{} has no height", profile.name);
            assert!(profile.dpi > 0, "{} has no dpi", profile.name);
        }
    }

    #[test]
    fn find_matches_exact_name() {
        assert_eq!(find(&profiles(), "Pixel 7").map(|p| p.width), Some(1080));
    }

    #[test]
    fn find_is_case_insensitive() {
        let list = profiles();
        assert_eq!(
            find(&list, "pixel 7").map(|p| p.name),
            Some("Pixel 7".to_string())
        );
        assert_eq!(
            find(&list, "GALAXY S23").map(|p| p.name),
            Some("Galaxy S23".to_string())
        );
    }

    #[test]
    fn find_returns_none_for_missing_name() {
        let list = profiles();
        assert_eq!(find(&list, "Pixel"), None);
        assert_eq!(find(&list, "Pixel 7 Pro"), None);
        assert_eq!(find(&list, ""), None);
    }

    #[test]
    fn bounds_are_width_and_height() {
        let profile = pixel_7();
        assert_eq!(bounds(&profile), (1080, 2400));
    }

    #[test]
    fn dp_divides_by_density_scale() {
        // 1080 / (420 / 160) = 411.428... and 2400 / 2.625 = 914.285..., each
        // rounded to the one decimal the UI shows.
        assert_eq!(dp(&pixel_7()), (411.4, 914.3));

        let tablet = find(&profiles(), "Pixel Tablet").unwrap();
        assert_eq!(dp(&tablet), (1280.0, 800.0));
    }

    #[test]
    fn next_wraps_to_the_first_profile() {
        let list = profiles();
        let last = list.last().unwrap().name.clone();
        assert_eq!(next(&list, &last), list[0].name);
        assert_eq!(next(&list, &list[0].name), list[1].name);
    }

    #[test]
    fn previous_wraps_to_the_last_profile() {
        let list = profiles();
        let last = list.last().unwrap().name.clone();
        assert_eq!(previous(&list, &list[0].name), last);
        assert_eq!(previous(&list, &list[1].name), list[0].name);
    }

    #[test]
    fn next_from_unknown_starts_at_the_first() {
        let list = profiles();
        assert_eq!(next(&list, "Unknown device"), list[0].name);
        assert_eq!(next(&[], "Unknown device"), "");
    }

    #[test]
    fn label_reads_as_name_size_and_density() {
        assert_eq!(label(&pixel_7()), "Pixel 7 - 1080x2400 @ 420dpi");
    }
}
