//! Android key-code names shared by device input and the remote-control UI.
//!
//! Android has more than one code for some names: `DEL` is both 67 and 112,
//! and `MEDIA_PLAY_PAUSE` is both 85 and 122. A name can only invert to one
//! code, so `all()` lists the canonical pair for each name. `name()` still
//! resolves the duplicate codes, and `code("FORWARD_DEL")` reaches the
//! alternate delete.

/// Text returned when Android has no name for a code.
const UNKNOWN: &str = "UNKNOWN";

/// Prefix Android accepts in `input keyevent` commands.
const PREFIX: &str = "KEYCODE_";

/// Canonical code for every name, sorted by code.
///
/// Duplicate codes live in `ALIASES` so every entry here round trips through
/// both `name()` and `code()`.
static KEYS: [(u16, &str); 16] = [
    (3, "HOME"),
    (4, "BACK"),
    (19, "DPAD_UP"),
    (20, "DPAD_DOWN"),
    (21, "DPAD_LEFT"),
    (22, "DPAD_RIGHT"),
    (23, "DPAD_CENTER"),
    (24, "VOLUME_UP"),
    (25, "VOLUME_DOWN"),
    (26, "POWER"),
    (66, "ENTER"),
    (67, "DEL"),
    (82, "MENU"),
    (84, "SEARCH"),
    (85, "MEDIA_PLAY_PAUSE"),
    (187, "APP_SWITCH"),
];

/// Extra codes that share a canonical name.
static ALIASES: [(u16, &str); 2] = [(112, "DEL"), (122, "MEDIA_PLAY_PAUSE")];

/// Alternate names accepted by `code()` but not returned by `name()`.
static EXTRA_NAMES: [(&str, u16); 1] = [("FORWARD_DEL", 112)];

/// Android name for `code`, or `"UNKNOWN"`.
pub fn name(code: u16) -> &'static str {
    KEYS.iter()
        .chain(ALIASES.iter())
        .find(|entry| entry.0 == code)
        .map(|entry| entry.1)
        .unwrap_or(UNKNOWN)
}

/// Android code for `name`, case-insensitively and with an optional
/// `KEYCODE_` prefix.
pub fn code(name: &str) -> Option<u16> {
    let name = without_prefix(name);
    KEYS.iter()
        .chain(ALIASES.iter())
        .find(|entry| entry.1.eq_ignore_ascii_case(name))
        .map(|entry| entry.0)
        .or_else(|| {
            EXTRA_NAMES
                .iter()
                .find(|entry| entry.0.eq_ignore_ascii_case(name))
                .map(|entry| entry.1)
        })
}

/// Every canonical code/name pair.
///
/// Codes that only share another entry's name are deliberately omitted: the
/// table stays invertible, which is what callers use it for.
pub fn all() -> &'static [(u16, &'static str)] {
    &KEYS
}

/// Drop a leading `KEYCODE_` prefix, case-insensitively.
fn without_prefix(name: &str) -> &str {
    // Slice by byte length only when the cut is on a char boundary, so
    // non-ASCII names can never panic.
    match name.get(..PREFIX.len()) {
        Some(prefix) if prefix.eq_ignore_ascii_case(PREFIX) => &name[PREFIX.len()..],
        _ => name,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_every_known_code() {
        let cases = [
            (3, "HOME"),
            (4, "BACK"),
            (24, "VOLUME_UP"),
            (25, "VOLUME_DOWN"),
            (26, "POWER"),
            (66, "ENTER"),
            (67, "DEL"),
            (112, "DEL"),
            (82, "MENU"),
            (84, "SEARCH"),
            (187, "APP_SWITCH"),
            (122, "MEDIA_PLAY_PAUSE"),
            (85, "MEDIA_PLAY_PAUSE"),
            (19, "DPAD_UP"),
            (20, "DPAD_DOWN"),
            (21, "DPAD_LEFT"),
            (22, "DPAD_RIGHT"),
            (23, "DPAD_CENTER"),
        ];
        for (key, expected) in cases {
            assert_eq!(name(key), expected, "code {key}");
        }
    }

    #[test]
    fn unknown_codes_have_a_name() {
        assert_eq!(name(0), "UNKNOWN");
        assert_eq!(name(9999), "UNKNOWN");
    }

    #[test]
    fn lookup_accepts_prefix_and_any_case() {
        assert_eq!(code("HOME"), Some(3));
        assert_eq!(code("home"), Some(3));
        assert_eq!(code("KEYCODE_HOME"), Some(3));
        assert_eq!(code("keycode_Home"), Some(3));
        assert_eq!(code("KEYCODE_DPAD_CENTER"), Some(23));
    }

    #[test]
    fn every_entry_round_trips() {
        for &(key, label) in all() {
            assert_eq!(code(label), Some(key), "{label}");
            assert_eq!(name(key), label, "{key}");
        }
    }

    #[test]
    fn duplicate_codes_still_resolve() {
        assert_eq!(name(112), "DEL");
        assert_eq!(name(122), "MEDIA_PLAY_PAUSE");
        // The canonical code wins when one name has two codes.
        assert_eq!(code("DEL"), Some(67));
        assert_eq!(code("MEDIA_PLAY_PAUSE"), Some(85));
        assert_eq!(code("FORWARD_DEL"), Some(112));
        assert_eq!(code("KEYCODE_FORWARD_DEL"), Some(112));
    }

    #[test]
    fn unknown_names_have_no_code() {
        assert_eq!(code("NOPE"), None);
        assert_eq!(code("KEYCODE_"), None);
        assert_eq!(code(""), None);
    }
}
