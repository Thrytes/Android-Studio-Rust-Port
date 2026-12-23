//! Guest screen rotation for the emulator device controls (RS-177).
//!
//! Rotating an emulator is not just a window resize: Android owns the
//! orientation, so the device controls flip the two settings that pin it, and
//! restore hands control back to the accelerometer. The bounds helpers mirror
//! what `dumpsys display` reports so a rotated screenshot can be interpreted
//! with the same numbers the guest used.
//!
//! Everything is std only and free of crate references, so the file can be
//! compiled and tested on its own as a crate root.

/// The four orientations Android accepts in the `user_rotation` setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rotation {
    /// Natural orientation, 0 degrees.
    Portrait,
    /// Rotated 90 degrees clockwise.
    Landscape,
    /// Rotated 180 degrees.
    ReversePortrait,
    /// Rotated 270 degrees clockwise.
    ReverseLandscape,
}

/// The next orientation in enum order, wrapping after the last one.
///
/// The device controls advance one step per click, so the order is fixed:
/// portrait, landscape, reverse portrait, reverse landscape.
pub fn next(rotation: Rotation) -> Rotation {
    match rotation {
        Rotation::Portrait => Rotation::Landscape,
        Rotation::Landscape => Rotation::ReversePortrait,
        Rotation::ReversePortrait => Rotation::ReverseLandscape,
        Rotation::ReverseLandscape => Rotation::Portrait,
    }
}

/// The numeric value Android stores in `user_rotation`.
pub fn user_rotation(rotation: Rotation) -> u32 {
    match rotation {
        Rotation::Portrait => 0,
        Rotation::Landscape => 1,
        Rotation::ReversePortrait => 2,
        Rotation::ReverseLandscape => 3,
    }
}

/// Human-readable name for menu items and status text.
pub fn label(rotation: Rotation) -> &'static str {
    match rotation {
        Rotation::Portrait => "Portrait",
        Rotation::Landscape => "Landscape",
        Rotation::ReversePortrait => "Reverse portrait",
        Rotation::ReverseLandscape => "Reverse landscape",
    }
}

/// adb command that pins the guest to `rotation`.
///
/// `accelerometer_rotation 0` disables the sensor first; without it the
/// `user_rotation` write is ignored as soon as the device is moved.
pub fn command(serial: &str, rotation: Rotation) -> String {
    let pin = format!("adb -s {serial} shell settings put system accelerometer_rotation 0");
    let set = format!(
        "adb -s {serial} shell settings put system user_rotation {}",
        user_rotation(rotation)
    );
    // Both writes must run in one invocation: splitting them would let the
    // device settle on a sensor-derived angle between the two commands.
    format!("{pin} && {set}")
}

/// adb command that gives orientation control back to the accelerometer.
pub fn restore_command(serial: &str) -> String {
    format!("adb -s {serial} shell settings put system accelerometer_rotation 1")
}

/// adb command that prints the pinned rotation, as [`parse_user_rotation`] reads.
pub fn query_command(serial: &str) -> String {
    format!("adb -s {serial} shell settings get system user_rotation")
}

/// adb command that prints whether the orientation sensor owns rotation.
pub fn sensor_query_command(serial: &str) -> String {
    format!("adb -s {serial} shell settings get accelerometer_rotation")
}

/// adb command that prints display info for [`parse_bounds`].
pub fn display_query_command(serial: &str) -> String {
    format!("adb -s {serial} shell dumpsys display")
}

/// First `init=<w>x<h>` or `cur=<w>x<h>` size in `dumpsys display` output.
///
/// Older releases print only `init=`, newer ones also print `cur=`, and the
/// two can differ while an app forces a size. Whichever appears first in the
/// text wins, so the caller sees the display's own ordering.
pub fn parse_bounds(dumpsys: &str) -> Option<(u32, u32)> {
    // Walk the text left to right: a malformed marker is skipped rather than
    // hiding a valid size printed later.
    let mut rest = dumpsys;
    loop {
        let init = rest.find("init=").map(|at| (at, "init=".len()));
        let cur = rest.find("cur=").map(|at| (at, "cur=".len()));
        let (at, len) = match (init, cur) {
            (Some(init), Some(cur)) => {
                if init.0 <= cur.0 {
                    init
                } else {
                    cur
                }
            }
            (Some(init), None) => init,
            (None, Some(cur)) => cur,
            (None, None) => return None,
        };
        let after = &rest[at + len..];
        if let Some(bounds) = parse_size(after) {
            return Some(bounds);
        }
        rest = after;
    }
}

/// Read a leading `<w>x<h>` pair, ignoring anything after it (dpi, fps, ...).
fn parse_size(text: &str) -> Option<(u32, u32)> {
    let (width, rest) = leading_number(text)?;
    let rest = rest.strip_prefix('x')?;
    let (height, _) = leading_number(rest)?;
    Some((width, height))
}

/// Split a leading run of ASCII digits into its value and the remainder.
fn leading_number(text: &str) -> Option<(u32, &str)> {
    let digits = text
        .bytes()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if digits == 0 {
        return None;
    }
    let value = text[..digits].parse().ok()?;
    Some((value, &text[digits..]))
}

/// Bounds as they appear once the guest is rotated.
///
/// Landscape orientations swap width and height; the reverse ones only flip
/// the direction, so the aspect stays the same.
pub fn rotated_bounds(bounds: (u32, u32), rotation: Rotation) -> (u32, u32) {
    match rotation {
        Rotation::Portrait | Rotation::ReversePortrait => bounds,
        Rotation::Landscape | Rotation::ReverseLandscape => (bounds.1, bounds.0),
    }
}

/// The orientation stored in `user_rotation`.
///
/// `settings get system user_rotation` prints one number; anything else
/// (empty, `null`, out of range) is `None`.
pub fn parse_user_rotation(output: &str) -> Option<Rotation> {
    match output.trim().parse::<u32>().ok()? {
        0 => Some(Rotation::Portrait),
        1 => Some(Rotation::Landscape),
        2 => Some(Rotation::ReversePortrait),
        3 => Some(Rotation::ReverseLandscape),
        _ => None,
    }
}

/// Whether the guest reports `rotation`, after [`command`] was sent.
///
/// `None` when the setting could not be read; `Some(false)` when the guest is
/// still at another orientation.
pub fn confirms(rotation: Rotation, user_rotation_output: &str) -> Option<bool> {
    Some(parse_user_rotation(user_rotation_output)? == rotation)
}

/// Whether the accelerometer is disabled, as [`command`] requires.
///
/// `settings get system accelerometer_rotation` prints `0` when pinned and
/// `1` when the sensor owns the orientation.
pub fn sensor_pinned(accelerometer_output: &str) -> Option<bool> {
    match accelerometer_output.trim() {
        "0" => Some(true),
        "1" => Some(false),
        _ => None,
    }
}

/// Whether `dumpsys` reports the bounds expected at `rotation`.
///
/// `bounds` is the natural (portrait) display size; landscape orientations
/// swap it, so the guest's own report can be checked against [`rotated_bounds`].
pub fn bounds_confirm(bounds: (u32, u32), rotation: Rotation, dumpsys: &str) -> Option<bool> {
    Some(parse_bounds(dumpsys)? == rotated_bounds(bounds, rotation))
}

/// Guest output after [`command`] ran: the three reads that prove it took.
#[derive(Debug, Clone, Copy)]
pub struct GuestReport<'a> {
    /// `settings get system user_rotation` output.
    pub user_rotation: &'a str,
    /// `settings get system accelerometer_rotation` output.
    pub accelerometer: &'a str,
    /// `dumpsys display` output.
    pub dumpsys: &'a str,
}

/// Check a [`GuestReport`] against the requested `rotation` and the natural
/// (portrait) `bounds`, so a change that was not accepted is reported instead
/// of silently keeping the old orientation.
pub fn applied(
    report: &GuestReport<'_>,
    rotation: Rotation,
    bounds: (u32, u32),
) -> Result<(), String> {
    match sensor_pinned(report.accelerometer) {
        Some(true) => {}
        Some(false) => {
            return Err("The orientation sensor still owns rotation; pin it first.".to_string())
        }
        None => return Err("Could not read accelerometer_rotation.".to_string()),
    }
    match confirms(rotation, report.user_rotation) {
        Some(true) => {}
        Some(false) => {
            let actual = parse_user_rotation(report.user_rotation)
                .map(label)
                .unwrap_or("an unknown rotation");
            return Err(format!(
                "The guest is at {actual} instead of {}.",
                label(rotation)
            ));
        }
        None => return Err("Could not read user_rotation.".to_string()),
    }
    match bounds_confirm(bounds, rotation, report.dumpsys) {
        Some(true) => Ok(()),
        Some(false) => {
            let expected = rotated_bounds(bounds, rotation);
            let shown = parse_bounds(report.dumpsys)
                .map(|(width, height)| format!("{width}x{height}"))
                .unwrap_or_else(|| "no size".to_string());
            Err(format!(
                "The display reports {shown} instead of {}x{}.",
                expected.0, expected.1
            ))
        }
        None => Err("Could not read display bounds.".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_cycles_all_four() {
        assert_eq!(next(Rotation::Portrait), Rotation::Landscape);
        assert_eq!(next(Rotation::Landscape), Rotation::ReversePortrait);
        assert_eq!(next(Rotation::ReversePortrait), Rotation::ReverseLandscape);
        assert_eq!(next(Rotation::ReverseLandscape), Rotation::Portrait);
    }

    #[test]
    fn user_rotation_matches_android_values() {
        assert_eq!(user_rotation(Rotation::Portrait), 0);
        assert_eq!(user_rotation(Rotation::Landscape), 1);
        assert_eq!(user_rotation(Rotation::ReversePortrait), 2);
        assert_eq!(user_rotation(Rotation::ReverseLandscape), 3);
    }

    #[test]
    fn labels_are_human_readable() {
        assert_eq!(label(Rotation::Portrait), "Portrait");
        assert_eq!(label(Rotation::Landscape), "Landscape");
        assert_eq!(label(Rotation::ReversePortrait), "Reverse portrait");
        assert_eq!(label(Rotation::ReverseLandscape), "Reverse landscape");
    }

    #[test]
    fn command_pins_sensor_and_rotation() {
        let command = command("emulator-5554", Rotation::Landscape);
        assert!(command.contains("adb -s emulator-5554"));
        assert!(command.contains("settings put system accelerometer_rotation 0"));
        assert!(command.contains("settings put system user_rotation 1"));
        assert!(command.contains(" && "));
    }

    #[test]
    fn restore_command_reenables_sensor() {
        assert_eq!(
            restore_command("emulator-5554"),
            "adb -s emulator-5554 shell settings put system accelerometer_rotation 1"
        );
    }

    #[test]
    fn parses_init_bounds() {
        let text = "DisplayDeviceInfo{\"Built-in screen\": ... init=1080x1920 420dpi}";
        assert_eq!(parse_bounds(text), Some((1080, 1920)));
    }

    #[test]
    fn parses_cur_bounds() {
        let text = "mCurrentDisplayRect=Rect(0, 0 - 1080, 1920) cur=1080x1920 app=1080x1794";
        assert_eq!(parse_bounds(text), Some((1080, 1920)));
    }

    #[test]
    fn parses_first_bounds_in_text() {
        assert_eq!(
            parse_bounds("cur=720x1280 init=1080x1920"),
            Some((720, 1280))
        );
        assert_eq!(
            parse_bounds("init=1080x1920 cur=720x1280"),
            Some((1080, 1920))
        );
    }

    #[test]
    fn parses_none_without_size() {
        assert_eq!(parse_bounds(""), None);
        assert_eq!(parse_bounds("no display information here"), None);
        assert_eq!(parse_bounds("init=broken cur=also-broken"), None);
    }

    #[test]
    fn rotated_bounds_swap_only_landscape() {
        assert_eq!(
            rotated_bounds((1080, 1920), Rotation::Portrait),
            (1080, 1920)
        );
        assert_eq!(
            rotated_bounds((1080, 1920), Rotation::Landscape),
            (1920, 1080)
        );
        assert_eq!(
            rotated_bounds((1080, 1920), Rotation::ReversePortrait),
            (1080, 1920)
        );
        assert_eq!(
            rotated_bounds((1080, 1920), Rotation::ReverseLandscape),
            (1920, 1080)
        );
    }

    #[test]
    fn parse_user_rotation_reads_the_setting() {
        assert_eq!(parse_user_rotation("0\n"), Some(Rotation::Portrait));
        assert_eq!(parse_user_rotation(" 3 "), Some(Rotation::ReverseLandscape));
        assert_eq!(parse_user_rotation("4"), None);
        assert_eq!(parse_user_rotation("null"), None);
        assert_eq!(parse_user_rotation(""), None);
    }

    #[test]
    fn confirms_compares_the_requested_orientation() {
        assert_eq!(confirms(Rotation::Landscape, "1"), Some(true));
        assert_eq!(confirms(Rotation::Portrait, "1"), Some(false));
        assert_eq!(confirms(Rotation::Landscape, "garbage"), None);
    }

    #[test]
    fn sensor_pinned_reads_the_accelerometer_setting() {
        assert_eq!(sensor_pinned("0"), Some(true));
        assert_eq!(sensor_pinned("1"), Some(false));
        assert_eq!(sensor_pinned("null"), None);
    }

    #[test]
    fn bounds_confirm_matches_the_rotated_size() {
        let portrait = "init=1080x1920 420dpi";
        assert_eq!(
            bounds_confirm((1080, 1920), Rotation::Portrait, portrait),
            Some(true)
        );
        assert_eq!(
            bounds_confirm((1080, 1920), Rotation::Landscape, portrait),
            Some(false)
        );
        let landscape = "init=1920x1080 420dpi";
        assert_eq!(
            bounds_confirm((1080, 1920), Rotation::Landscape, landscape),
            Some(true)
        );
        assert_eq!(
            bounds_confirm((1080, 1920), Rotation::Landscape, "no display"),
            None
        );
    }

    #[test]
    fn query_commands_read_back_the_three_settings() {
        assert_eq!(
            query_command("emulator-5554"),
            "adb -s emulator-5554 shell settings get system user_rotation"
        );
        assert_eq!(
            sensor_query_command("emulator-5554"),
            "adb -s emulator-5554 shell settings get accelerometer_rotation"
        );
        assert_eq!(
            display_query_command("emulator-5554"),
            "adb -s emulator-5554 shell dumpsys display"
        );
    }

    #[test]
    fn applied_accepts_a_confirmed_rotation() {
        let report = GuestReport {
            user_rotation: "1\n",
            accelerometer: "0\n",
            dumpsys: "init=1920x1080 420dpi",
        };
        assert_eq!(applied(&report, Rotation::Landscape, (1080, 1920)), Ok(()));
    }

    #[test]
    fn applied_reports_each_unconfirmed_part() {
        let still_portrait = GuestReport {
            user_rotation: "0",
            accelerometer: "0",
            dumpsys: "init=1080x1920",
        };
        let error = applied(&still_portrait, Rotation::Landscape, (1080, 1920)).unwrap_err();
        assert!(error.contains("Portrait"), "{error}");

        let sensor_on = GuestReport {
            user_rotation: "1",
            accelerometer: "1",
            dumpsys: "init=1920x1080",
        };
        let error = applied(&sensor_on, Rotation::Landscape, (1080, 1920)).unwrap_err();
        assert!(error.contains("sensor"), "{error}");

        let wrong_bounds = GuestReport {
            user_rotation: "1",
            accelerometer: "0",
            dumpsys: "init=1080x1920",
        };
        let error = applied(&wrong_bounds, Rotation::Landscape, (1080, 1920)).unwrap_err();
        assert!(error.contains("1080x1920"), "{error}");
        assert!(error.contains("1920x1080"), "{error}");

        let unreadable = GuestReport {
            user_rotation: "null",
            accelerometer: "null",
            dumpsys: "",
        };
        assert!(applied(&unreadable, Rotation::Portrait, (1080, 1920)).is_err());
    }
}
