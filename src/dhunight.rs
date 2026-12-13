//! Toggle the desktop head unit (DHU) between day and night (RS-759).
//!
//! The DHU mirrors a car head unit. Requesting night mode from the unit flips
//! the fixture's car theme between `CarTheme.Light` and `CarTheme.Dark`, and
//! the fixture observes the switch through `onConfigurationChanged`. This
//! module builds the adb command, reads the mode back out of a `dumpsys` dump,
//! and names the theme and callback the fixture should see.
//!
//! Everything is std only and free of crate references, so the file can be
//! compiled and tested on its own as a crate root.

/// adb command that requests night (`true`) or day (`false`) mode.
///
/// `cmd uimode night` takes `yes`/`no`, not a boolean, so the flag is spelled
/// out here instead of being pushed onto the caller.
pub fn command(serial: &str, night: bool) -> String {
    let mode = if night { "yes" } else { "no" };
    format!("adb -s {serial} shell cmd uimode night {mode}")
}

/// Mode reported by a `dumpsys` dump: `night`, `day` or `unknown`.
///
/// The dump carries either the word `night`/`notnight` or a raw `uiMode`
/// bitfield where 32 is night and 16 is not-night. `notnight` contains
/// `night`, so the day markers have to be checked first. Matching is
/// case-insensitive because dumps mix `uiMode` with `Night mode`.
pub fn parse(text: &str) -> &'static str {
    let lower = text.to_ascii_lowercase();
    if lower.contains("notnight") || lower.contains("uimode=16") {
        return "day";
    }
    if lower.contains("night") || lower.contains("uimode=32") {
        return "night";
    }
    "unknown"
}

/// Car theme the fixture shows in the requested mode.
pub fn theme(night: bool) -> &'static str {
    if night {
        "CarTheme.Dark"
    } else {
        "CarTheme.Light"
    }
}

/// Configuration callback the fixture receives after the switch.
///
/// Day and night both arrive through the same callback, so `night` only
/// documents which direction happened at the call site.
pub fn callback(_night: bool) -> &'static str {
    "onConfigurationChanged"
}

/// One-line overview such as `night mode: CarTheme.Dark`.
pub fn summary(night: bool) -> String {
    format!("night mode: {}", theme(night))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_requests_night() {
        assert_eq!(
            command("emulator-5554", true),
            "adb -s emulator-5554 shell cmd uimode night yes"
        );
    }

    #[test]
    fn command_requests_day() {
        assert_eq!(
            command("emulator-5554", false),
            "adb -s emulator-5554 shell cmd uimode night no"
        );
    }

    #[test]
    fn parse_night_from_word_and_bitfield() {
        assert_eq!(parse("Night mode: yes"), "night");
        assert_eq!(parse("uiMode=32"), "night");
    }

    #[test]
    fn parse_day_from_notnight_and_bitfield() {
        assert_eq!(parse("notnight"), "day");
        assert_eq!(parse("uiMode=16"), "day");
    }

    #[test]
    fn parse_unknown() {
        assert_eq!(parse("uiMode=0"), "unknown");
    }

    #[test]
    fn theme_names_the_car_theme() {
        assert_eq!(theme(true), "CarTheme.Dark");
        assert_eq!(theme(false), "CarTheme.Light");
    }

    #[test]
    fn callback_is_the_config_change() {
        assert_eq!(callback(true), "onConfigurationChanged");
        assert_eq!(callback(false), "onConfigurationChanged");
    }

    #[test]
    fn summary_names_the_mode() {
        assert_eq!(summary(true), "night mode: CarTheme.Dark");
        assert_eq!(summary(false), "night mode: CarTheme.Light");
    }

    #[test]
    fn empty_text_is_unknown() {
        assert_eq!(parse(""), "unknown");
    }
}
