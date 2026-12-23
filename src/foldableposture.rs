//! Foldable emulator postures for the Device Manager.
//!
//! A foldable AVD has a hinge and a screen size that depends on how far the
//! hinge is opened. This module keeps that small model in one place so the UI
//! can cycle through the supported postures, show the resulting configuration,
//! and send the matching `adb emu fold` command. Nothing here spawns a process;
//! callers run the rendered command.

/// One hinge posture and the screen bounds it produces.
///
/// `screen` is `(width, height)` in physical pixels, matching the emulator's
/// reported display size for the posture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Posture {
    pub name: String,
    pub hinge_angle: u32,
    pub screen: (u32, u32),
}

/// The built-in posture list, ordered from closed to fully open.
///
/// The two 90 degree entries differ only in screen size: a half-open device is
/// tall, while tabletop mode leaves room for a stand-like lower half. The two
/// 180 degree entries differ because a book posture keeps the tall inner
/// display, while flat exposes the wider outer display.
pub fn postures() -> Vec<Posture> {
    vec![
        posture("Closed", 0, 832, 2268),
        posture("Half-open", 90, 832, 1200),
        posture("Tabletop", 90, 832, 1104),
        posture("Book", 180, 1400, 1200),
        posture("Flat", 180, 2208, 1840),
    ]
}

/// Find a posture by name, ignoring ASCII case.
///
/// The match is exact apart from case: a partial name could silently pick a
/// different hinge state, which would change the emulator configuration.
pub fn by_name(name: &str) -> Option<Posture> {
    postures()
        .into_iter()
        .find(|posture| posture.name.eq_ignore_ascii_case(name))
}

/// The name of the posture after `current`, wrapping to the first.
///
/// An unknown name starts at the first posture, so cycling after the list
/// changed under a saved selection still lands on a valid entry.
pub fn cycle(current: &str) -> String {
    let all = postures();
    let next = all
        .iter()
        .position(|posture| posture.name.eq_ignore_ascii_case(current))
        .map(|index| (index + 1) % all.len())
        .unwrap_or(0);
    // The list is a built-in constant, but keep the empty fallback harmless.
    all.get(next)
        .map(|posture| posture.name.clone())
        .unwrap_or_default()
}

/// The ADB command that changes the emulator to `posture`.
///
/// The comment line names the posture because the hinge angle alone is
/// ambiguous: both Half-open and Tabletop use 90 degrees.
pub fn apply_command(serial: &str, posture: &Posture) -> String {
    format!(
        "adb -s {serial} emu fold {}\n# {}",
        posture.hinge_angle, posture.name
    )
}

/// A one-line summary such as `Tabletop: hinge 90 deg, 832x1104`.
pub fn config_description(posture: &Posture) -> String {
    format!(
        "{}: hinge {} deg, {}x{}",
        posture.name, posture.hinge_angle, posture.screen.0, posture.screen.1
    )
}

/// Whether a device profile can use fold postures.
///
/// Fold and flip are the two hinge families the emulator exposes; a substring
/// match covers marketing names such as `Pixel Fold` and `Galaxy Z Flip`.
pub fn is_supported(profile: &str) -> bool {
    let profile = profile.to_ascii_lowercase();
    profile.contains("fold") || profile.contains("flip")
}

/// The screen-size change from `a` to `b`, as `(width, height)`.
///
/// The result is signed so a posture that shrinks one dimension reports a
/// negative delta instead of wrapping around like `u32` subtraction.
pub fn screen_delta(a: &Posture, b: &Posture) -> (i64, i64) {
    (
        b.screen.0 as i64 - a.screen.0 as i64,
        b.screen.1 as i64 - a.screen.1 as i64,
    )
}

/// The next posture for `profile`, or `None` when the profile has no hinge.
///
/// Cycling is only meaningful on a foldable: a phone would be sent a fold
/// command it cannot honour, so the supported-profile check comes first.
pub fn next_posture(profile: &str, current: &str) -> Option<String> {
    if !is_supported(profile) {
        return None;
    }
    Some(cycle(current))
}

/// Screen size reported by `adb shell wm size`.
///
/// Accepts `Physical size: 832x1104` and `Override size: 720x1280`; the
/// override is what the guest actually shows, so it wins when both lines are
/// present. Malformed lines and zero dimensions are ignored.
pub fn parse_wm_size(output: &str) -> Option<(u32, u32)> {
    let mut physical = None;
    let mut overridden = None;
    for line in output.lines() {
        let Some((label, size)) = line.trim().split_once(':') else {
            continue;
        };
        let Some((width, height)) = size.trim().split_once('x') else {
            continue;
        };
        let (Ok(width), Ok(height)) = (width.trim().parse::<u32>(), height.trim().parse::<u32>())
        else {
            continue;
        };
        if width == 0 || height == 0 {
            continue;
        }
        match label.trim().to_ascii_lowercase().as_str() {
            "physical size" => physical = Some((width, height)),
            "override size" => overridden = Some((width, height)),
            _ => {}
        }
    }
    overridden.or(physical)
}

/// The posture matching a reported screen size, if any.
///
/// An exact match wins; a rotated device reports the swapped dimensions, so
/// that orientation is tried second.
pub fn posture_for_screen(screen: (u32, u32)) -> Option<Posture> {
    let all = postures();
    if let Some(exact) = all.iter().find(|posture| posture.screen == screen) {
        return Some(exact.clone());
    }
    all.into_iter()
        .find(|posture| posture.screen == (screen.1, screen.0))
}

/// Whether the guest reports the screen size of `posture`.
///
/// `None` when the output has no size line (the command produced no answer),
/// `Some(false)` when the size belongs to a different posture.
pub fn guest_confirms(posture: &Posture, wm_size_output: &str) -> Option<bool> {
    let screen = parse_wm_size(wm_size_output)?;
    Some(posture_for_screen(screen).is_some_and(|observed| observed.name == posture.name))
}

fn posture(name: &str, hinge_angle: u32, width: u32, height: u32) -> Posture {
    Posture {
        name: name.to_string(),
        hinge_angle,
        screen: (width, height),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn postures_are_non_empty_and_named_uniquely() {
        let list = postures();
        assert!(list.len() >= 5, "expected the built-in posture list");

        let mut names: Vec<&str> = list.iter().map(|posture| posture.name.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), list.len(), "posture names must be distinct");
    }

    #[test]
    fn by_name_matches_exactly_ignoring_case() {
        assert_eq!(
            by_name("Tabletop").map(|posture| posture.hinge_angle),
            Some(90)
        );
        assert_eq!(
            by_name("tAbLeToP").map(|posture| posture.screen),
            Some((832, 1104))
        );
        assert_eq!(
            by_name("Half-open").map(|posture| posture.screen),
            Some((832, 1200))
        );
    }

    #[test]
    fn by_name_rejects_partial_and_missing_names() {
        assert_eq!(by_name("Table"), None);
        assert_eq!(by_name("Unknown posture"), None);
        assert_eq!(by_name(""), None);
    }

    #[test]
    fn cycle_advances_wraps_and_recovers_from_unknown() {
        assert_eq!(cycle("Closed"), "Half-open");
        assert_eq!(cycle("Tabletop"), "Book");
        assert_eq!(cycle("Flat"), "Closed");
        assert_eq!(cycle("unknown posture"), "Closed");
    }

    #[test]
    fn apply_command_contains_the_hinge_angle_and_name() {
        let posture = by_name("Half-open").expect("Half-open is a built-in posture");
        let command = apply_command("emulator-5554", &posture);

        assert!(command.starts_with("adb -s emulator-5554 emu fold 90"));
        assert!(command.contains("# Half-open"));
        assert_eq!(command.lines().count(), 2);
    }

    #[test]
    fn config_description_reads_as_name_hinge_and_screen() {
        let posture = by_name("Tabletop").expect("Tabletop is a built-in posture");
        assert_eq!(
            config_description(&posture),
            "Tabletop: hinge 90 deg, 832x1104"
        );
    }

    #[test]
    fn supported_profiles_are_fold_or_flip_devices() {
        assert!(is_supported("Pixel Fold"));
        assert!(is_supported("galaxy z flip"));
        assert!(is_supported("FOLDABLE"));
        assert!(!is_supported("Pixel 7"));
        assert!(!is_supported(""));
    }

    #[test]
    fn screen_delta_is_signed_and_directional() {
        let closed = by_name("Closed").expect("Closed is a built-in posture");
        let flat = by_name("Flat").expect("Flat is a built-in posture");

        assert_eq!(screen_delta(&closed, &flat), (1376, -428));
        assert_eq!(screen_delta(&flat, &closed), (-1376, 428));
        assert_eq!(screen_delta(&closed, &closed), (0, 0));
    }

    #[test]
    fn next_posture_only_cycles_on_hinged_profiles() {
        assert_eq!(
            next_posture("Pixel Fold", "Closed"),
            Some("Half-open".to_string())
        );
        assert_eq!(
            next_posture("Galaxy Z Flip", "Flat"),
            Some("Closed".to_string())
        );
        assert_eq!(next_posture("Pixel 7", "Closed"), None);
    }

    #[test]
    fn parse_wm_size_prefers_the_override() {
        assert_eq!(
            parse_wm_size("Physical size: 832x1104\n"),
            Some((832, 1104))
        );
        assert_eq!(
            parse_wm_size("Physical size: 832x1104\nOverride size: 720x1280\n"),
            Some((720, 1280))
        );
        assert_eq!(parse_wm_size("garbage"), None);
        assert_eq!(parse_wm_size("Physical size: 0x10"), None);
    }

    #[test]
    fn posture_for_screen_matches_exact_then_rotated() {
        assert_eq!(
            posture_for_screen((832, 1104)).map(|posture| posture.name),
            Some("Tabletop".to_string())
        );
        // A rotated device reports the swapped dimensions.
        assert_eq!(
            posture_for_screen((1104, 832)).map(|posture| posture.name),
            Some("Tabletop".to_string())
        );
        assert_eq!(posture_for_screen((1, 2)), None);
    }

    #[test]
    fn guest_confirms_observes_the_new_configuration() {
        let tabletop = by_name("Tabletop").expect("Tabletop is a built-in posture");
        assert_eq!(
            guest_confirms(&tabletop, "Physical size: 832x1104"),
            Some(true)
        );
        assert_eq!(
            guest_confirms(&tabletop, "Physical size: 832x1200"),
            Some(false)
        );
        // No guest answer at all.
        assert_eq!(guest_confirms(&tabletop, ""), None);
    }
}
