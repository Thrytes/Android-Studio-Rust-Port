//! Follow the Windows light/dark appearance preference (RS-773).
//!
//! Android Studio can opt into the system appearance: when the Windows
//! "Choose your default app mode" setting changes, an opted-in IDE switches
//! between Darcula and IntelliJ Light. This module reads the registry-style
//! preference text, decides which theme to show, and reports whether the
//! preference changed.
//!
//! Everything is std only and free of crate references, so the file can be
//! compiled and tested on its own as a crate root.

/// Windows appearance preference, as far as the IDE cares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Appearance {
    /// True when Windows is in dark mode.
    pub dark: bool,
}

/// Read the appearance preference out of registry-style `key=value` text.
///
/// Windows stores the setting as `AppsUseLightTheme` under the Personalize
/// key, where 0 means dark and 1 means light; an exported dump or a test
/// fixture may also carry the simpler `dark=true|false` form. Anything
/// unrecognised - including empty text - falls back to light, which is the
/// Windows default and keeps the IDE readable.
pub fn parse(text: &str) -> Appearance {
    for line in text.lines() {
        let line = line.trim().trim_matches('"');
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim().trim_matches('"');
        let value = value.trim().trim_matches('"');
        if key.eq_ignore_ascii_case("AppsUseLightTheme") {
            if let Some(light) = flag(value) {
                return Appearance { dark: !light };
            }
        } else if key.eq_ignore_ascii_case("dark") {
            if let Some(dark) = boolean(value) {
                return Appearance { dark };
            }
        }
    }
    Appearance { dark: false }
}

/// Theme mode the IDE should use.
///
/// An IDE that has not opted in keeps its own default; otherwise it mirrors
/// the system preference.
pub fn follow(preference: Appearance, opted_in: bool) -> &'static str {
    if !opted_in {
        return "ide-default";
    }
    if preference.dark {
        "dark"
    } else {
        "light"
    }
}

/// Name of the editor theme for a mode.
pub fn theme_name(dark: bool) -> &'static str {
    if dark {
        "Darcula"
    } else {
        "IntelliJ Light"
    }
}

/// Whether the appearance preference moved between two reads.
///
/// The IDE only needs to repaint when the mode actually flipped.
pub fn changed(before: &Appearance, after: &Appearance) -> bool {
    before.dark != after.dark
}

/// Result of re-reading the appearance setting: the new mode, whether the IDE
/// must repaint, and the theme mode to use.
///
/// `before` is the appearance last applied. A poll that reads the same mode
/// returns `repaint == false`, so an idle IDE does not redraw on every tick.
pub fn refresh(
    before: &Appearance,
    text: &str,
    opted_in: bool,
) -> (Appearance, bool, &'static str) {
    let after = parse(text);
    let repaint = changed(before, &after);
    let mode = follow(after, opted_in);
    (after, repaint, mode)
}

/// Short status line for the appearance setting.
pub fn summary(preference: &Appearance, opted_in: bool) -> String {
    if !opted_in {
        return "not following the system".to_string();
    }
    let mode = follow(*preference, opted_in);
    format!("system {mode} -> {}", theme_name(preference.dark))
}

/// Read a registry DWORD flag such as `1` or `dword:00000001`.
///
/// Only 0 and 1 are meaningful for the appearance switch, but a `.reg` export
/// pads the value to eight hex digits, so parse it as a number.
fn flag(value: &str) -> Option<bool> {
    let digits = value.rsplit(':').next().unwrap_or(value);
    match u32::from_str_radix(digits, 16).ok()? {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

/// Read a textual boolean such as `true` or `false`.
fn boolean(value: &str) -> Option<bool> {
    if value.eq_ignore_ascii_case("true") {
        Some(true)
    } else if value.eq_ignore_ascii_case("false") {
        Some(false)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_reads_dark_registry_value() {
        assert_eq!(parse("AppsUseLightTheme=0"), Appearance { dark: true });
    }

    #[test]
    fn parse_reads_light_registry_value() {
        assert_eq!(parse("AppsUseLightTheme=1"), Appearance { dark: false });
    }

    #[test]
    fn parse_reads_dark_true() {
        assert_eq!(parse("dark=true"), Appearance { dark: true });
    }

    #[test]
    fn parse_defaults_to_light() {
        assert_eq!(parse("unrelated=1"), Appearance { dark: false });
    }

    #[test]
    fn parse_reads_empty_text_as_light() {
        assert_eq!(parse(""), Appearance { dark: false });
    }

    #[test]
    fn parse_reads_quoted_registry_dword() {
        assert_eq!(
            parse("\"AppsUseLightTheme\"=dword:00000000"),
            Appearance { dark: true }
        );
    }

    #[test]
    fn follow_opted_in_dark() {
        assert_eq!(follow(Appearance { dark: true }, true), "dark");
    }

    #[test]
    fn follow_opted_in_light() {
        assert_eq!(follow(Appearance { dark: false }, true), "light");
    }

    #[test]
    fn follow_not_opted_in_keeps_ide_default() {
        assert_eq!(follow(Appearance { dark: true }, false), "ide-default");
    }

    #[test]
    fn theme_names_match_the_ide_themes() {
        assert_eq!(theme_name(true), "Darcula");
        assert_eq!(theme_name(false), "IntelliJ Light");
    }

    #[test]
    fn changed_detects_a_flip() {
        assert!(changed(
            &Appearance { dark: false },
            &Appearance { dark: true }
        ));
    }

    #[test]
    fn changed_ignores_the_same_mode() {
        assert!(!changed(
            &Appearance { dark: true },
            &Appearance { dark: true }
        ));
    }

    #[test]
    fn refresh_reports_repaint_only_on_a_flip() {
        let light = Appearance { dark: false };
        assert_eq!(
            refresh(&light, "AppsUseLightTheme=0", true),
            (Appearance { dark: true }, true, "dark")
        );
        assert_eq!(
            refresh(&light, "AppsUseLightTheme=1", true),
            (light, false, "light")
        );
        // Not opted in: the system still flips, but the mode stays the default.
        let (after, repaint, mode) = refresh(&light, "dark=true", false);
        assert!(repaint);
        assert_eq!(after, Appearance { dark: true });
        assert_eq!(mode, "ide-default");
    }

    #[test]
    fn summary_reports_the_followed_theme() {
        assert_eq!(
            summary(&Appearance { dark: true }, true),
            "system dark -> Darcula"
        );
        assert_eq!(
            summary(&Appearance { dark: false }, true),
            "system light -> IntelliJ Light"
        );
    }

    #[test]
    fn summary_reports_when_not_following() {
        assert_eq!(
            summary(&Appearance { dark: true }, false),
            "not following the system"
        );
    }
}
