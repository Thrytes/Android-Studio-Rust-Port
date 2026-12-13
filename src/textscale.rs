//! Interface text scale (parity item RS-771).
//!
//! Android Studio scales the interface text independently of the source
//! editor: menus, tool windows and other UI chrome can grow while code stays at
//! its configured font size. Roles are held as `name=size` pairs, and an
//! `interface` request fans out to every UI role without ever touching the
//! editor font.
//!
//! Everything is std only and free of crate references, so the file compiles
//! and tests on its own as a crate root.

/// Smallest interface scale that still leaves controls usable.
const MIN_FACTOR: f32 = 0.5;

/// Largest interface scale before menus stop fitting on ordinary screens.
const MAX_FACTOR: f32 = 2.0;

/// The source editor is deliberately not a UI role.
const EDITOR_ROLE: &str = "editor";

/// Roles that make up the interface chrome.
const UI_ROLES: [&str; 3] = ["interface", "menus", "tool-panel"];

/// Scale `base` by `factor`, rounded to one decimal.
///
/// `factor` is clamped to [0.5, 2.0] because values outside that range either
/// make text unreadable or push panels off-screen. A NaN factor would survive
/// `clamp`, so it falls back to 1.0 (no change) instead of poisoning the size.
pub fn scale(base: f32, factor: f32) -> f32 {
    let factor = if factor.is_nan() {
        1.0
    } else {
        factor.clamp(MIN_FACTOR, MAX_FACTOR)
    };
    round1(base * factor)
}

/// Parse `editor.font=14 interface=12` into role/size pairs, sorted by role.
///
/// Tokens without `=`, an empty role, or a non-numeric or non-finite size are
/// ignored. Sorting makes the result stable for display and comparison even
/// when the input settings arrive in a different order.
pub fn parse(text: &str) -> Vec<(String, f32)> {
    let mut roles = Vec::new();
    for token in text.split_whitespace() {
        let Some((role, value)) = token.split_once('=') else {
            continue;
        };
        let role = role.trim();
        if role.is_empty() {
            continue;
        }
        let Ok(value) = value.trim().parse::<f32>() else {
            continue;
        };
        // A font size must be a real number; `NaN` and infinities would break
        // every downstream layout calculation.
        if value.is_finite() {
            roles.push((role.to_string(), value));
        }
    }
    roles.sort_by(|left, right| left.0.cmp(&right.0));
    roles
}

/// Rescale one role (or the whole interface) in `roles`.
///
/// A request for `interface` targets every UI role, while any other request
/// targets exactly the named role. The editor font is explicitly excluded
/// from an `interface` request even if a caller passes it as a UI role.
pub fn apply(roles: &[(String, f32)], factor: f32, role: &str) -> Vec<(String, f32)> {
    roles
        .iter()
        .map(|(name, value)| {
            let targeted = if role == "interface" {
                name != EDITOR_ROLE && ui_roles().contains(&name.as_str())
            } else {
                name == role
            };
            if targeted {
                (name.clone(), scale(*value, factor))
            } else {
                (name.clone(), *value)
            }
        })
        .collect()
}

/// Roles whose text belongs to the interface rather than the editor.
pub fn ui_roles() -> &'static [&'static str] {
    &UI_ROLES
}

/// One-line overview such as `3 role(s): editor 14.0, interface 12.0, menus 12.0`.
pub fn summary(roles: &[(String, f32)]) -> String {
    let mut summary = format!("{} role(s):", roles.len());
    for (index, (role, value)) in roles.iter().enumerate() {
        if index > 0 {
            summary.push(',');
        }
        summary.push_str(&format!(" {role} {value:.1}"));
    }
    summary
}

/// Round to one decimal, the precision the settings UI displays.
fn round1(value: f32) -> f32 {
    (value * 10.0).round() / 10.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn role(name: &str, size: f32) -> (String, f32) {
        (name.to_string(), size)
    }

    #[test]
    fn scales_to_one_decimal() {
        assert_eq!(scale(14.0, 1.5), 21.0);
        assert_eq!(scale(12.0, 1.25), 15.0);
        assert_eq!(scale(13.0, 1.0), 13.0);
    }

    #[test]
    fn clamps_scale_factor() {
        assert_eq!(scale(10.0, 0.1), 5.0);
        assert_eq!(scale(10.0, 5.0), 20.0);
        // NaN cannot be clamped, so it means "leave the size alone".
        assert_eq!(scale(10.0, f32::NAN), 10.0);
    }

    #[test]
    fn parses_pairs_sorted_by_role() {
        assert_eq!(
            parse("menus=12 editor.font=14 interface=12"),
            vec![
                role("editor.font", 14.0),
                role("interface", 12.0),
                role("menus", 12.0),
            ]
        );
        assert_eq!(
            parse(" tool-panel=11  broken  interface=abc menus=12.5 "),
            vec![role("menus", 12.5), role("tool-panel", 11.0)]
        );
    }

    #[test]
    fn interface_request_rescales_ui_roles() {
        let roles = vec![
            role("editor", 14.0),
            role("interface", 12.0),
            role("menus", 12.0),
            role("tool-panel", 11.0),
        ];
        assert_eq!(
            apply(&roles, 1.5, "interface"),
            vec![
                role("editor", 14.0),
                role("interface", 18.0),
                role("menus", 18.0),
                role("tool-panel", 16.5),
            ]
        );
    }

    #[test]
    fn interface_request_leaves_editor_alone() {
        let roles = vec![role("editor", 14.0), role("interface", 12.0)];
        let scaled = apply(&roles, 2.0, "interface");
        assert_eq!(scaled[0], role("editor", 14.0));
        assert_eq!(scaled[1], role("interface", 24.0));
    }

    #[test]
    fn menus_request_touches_only_menus() {
        let roles = vec![
            role("editor", 14.0),
            role("interface", 12.0),
            role("menus", 12.0),
        ];
        assert_eq!(
            apply(&roles, 2.0, "menus"),
            vec![
                role("editor", 14.0),
                role("interface", 12.0),
                role("menus", 24.0),
            ]
        );
    }

    #[test]
    fn summary_lists_each_role_at_one_decimal() {
        let roles = vec![
            role("editor", 14.0),
            role("interface", 12.0),
            role("menus", 12.0),
        ];
        assert_eq!(
            summary(&roles),
            "3 role(s): editor 14.0, interface 12.0, menus 12.0"
        );
        assert_eq!(summary(&[]), "0 role(s):");
    }

    #[test]
    fn empty_text_parses_to_no_roles() {
        assert!(parse("").is_empty());
        assert!(parse("   ").is_empty());
    }

    #[test]
    fn ui_roles_are_the_interface_chrome() {
        assert_eq!(ui_roles(), ["interface", "menus", "tool-panel"]);
    }
}
