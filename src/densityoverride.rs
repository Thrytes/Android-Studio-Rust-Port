//! Display density override for a device (parity item RS-588).
//!
//! `wm density` reports the panel's physical density and, when a developer has
//! changed it, the override that is currently active. This module parses that
//! output, builds the adb commands that set or clear the override, and knows
//! that the setting is transient: a reboot drops it, so a test that changes the
//! density has to restore it itself.
//!
//! Everything is std only and free of crate references, so the file compiles
//! and tests on its own as a crate root.

/// Lowest density Android accepts for an override (ldpi).
const MIN_DENSITY: u32 = 120;

/// Highest density Android accepts for an override (well past xxxhdpi).
const MAX_DENSITY: u32 = 640;

/// Parsed `wm density` state.
///
/// `density` is the density in effect (the override when one is active), and
/// `original` is the physical density to go back to. `original` is `None` when
/// no override line was printed, because then there is nothing to undo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Override {
    pub density: u32,
    pub original: Option<u32>,
}

/// Parse `wm density` output such as:
///
/// ```text
/// Physical density: 440
/// Override density: 420
/// ```
///
/// The physical line is required: without it there is no baseline to report or
/// restore. A malformed density on any recognized line returns `None` rather
/// than inventing a value.
pub fn parse(text: &str) -> Option<Override> {
    let mut physical = None;
    let mut override_density = None;

    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        match key.trim() {
            "Physical density" => physical = Some(value.trim().parse().ok()?),
            "Override density" => override_density = Some(value.trim().parse().ok()?),
            _ => {}
        }
    }

    let physical: u32 = physical?;
    Some(Override {
        // The override wins when present: it is what the display uses.
        density: override_density.unwrap_or(physical),
        original: override_density.map(|_| physical),
    })
}

/// adb command that sets the density override on `serial`.
pub fn apply_command(serial: &str, density: u32) -> String {
    format!("adb -s {serial} shell {}", set_density(density))
}

/// adb command that drops the override and returns to the physical density.
pub fn reset_command(serial: &str) -> String {
    format!("adb -s {serial} shell wm density reset")
}

/// Shell fragment that restores the density to `original`.
///
/// When `current` already equals `original` there is no value to write back;
/// `reset` is used instead so an override that merely matches the physical
/// density is removed rather than pinned in place.
pub fn restore(current: u32, original: u32) -> String {
    if current == original {
        "wm density reset".to_string()
    } else {
        set_density(original)
    }
}

/// What to run to apply a density and what to run to get back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// adb command setting the requested density.
    pub apply: String,
    /// adb command returning to the original state.
    pub restore: String,
    /// One-line state before the change.
    pub before: String,
    /// One-line state after the change.
    pub after: String,
}

/// Plan a density change from the parsed device state.
///
/// The restore command is derived from the physical density, not from the
/// requested one, so undo still works after several changes in a row.
pub fn plan(serial: &str, state: &Override, target: u32) -> Result<Plan, String> {
    validate(target)?;
    let physical = state.original.unwrap_or(state.density);
    Ok(Plan {
        apply: apply_command(serial, target),
        restore: format!("adb -s {serial} shell {}", restore(state.density, physical)),
        before: summary(state),
        after: summary(&Override {
            density: target,
            original: Some(physical),
        }),
    })
}

/// Whether a density override survives a reboot.
///
/// It never does: `wm density` writes to transient window-manager settings,
/// not to persistent storage. Tests that change the density must restore the
/// original value before they finish.
pub fn survives_reboot() -> bool {
    false
}

/// Check that `density` is inside the range Android accepts for an override.
pub fn validate(density: u32) -> Result<(), String> {
    if (MIN_DENSITY..=MAX_DENSITY).contains(&density) {
        Ok(())
    } else {
        Err(format!(
            "density {density} outside {MIN_DENSITY}..={MAX_DENSITY}"
        ))
    }
}

/// One-line state for logs and status bars, e.g. `density 420 (physical 440)`.
pub fn summary(override_state: &Override) -> String {
    // Without an override the effective density *is* the physical one.
    let physical = override_state.original.unwrap_or(override_state.density);
    format!(
        "density {} (physical {physical})",
        override_state.density
    )
}

/// Shell fragment shared by the command builders.
fn set_density(density: u32) -> String {
    format!("wm density {density}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_with_override() {
        let state = parse("Physical density: 440\nOverride density: 420\n").unwrap();
        assert_eq!(
            state,
            Override {
                density: 420,
                original: Some(440),
            }
        );
    }

    #[test]
    fn parses_without_override() {
        let state = parse("Physical density: 440\n").unwrap();
        assert_eq!(
            state,
            Override {
                density: 440,
                original: None,
            }
        );
    }

    #[test]
    fn parses_invalid_as_none() {
        // No physical line: nothing to report or restore.
        assert_eq!(parse("Override density: 420"), None);
        // Non-numeric and negative values are not densities.
        assert_eq!(parse("Physical density: abc"), None);
        assert_eq!(parse("Physical density: -440"), None);
        assert_eq!(parse("Physical density: 440\nOverride density: x"), None);
        assert_eq!(parse("garbage"), None);
    }

    #[test]
    fn empty_text_is_none() {
        assert_eq!(parse(""), None);
        assert_eq!(parse("   \n  "), None);
    }

    #[test]
    fn builds_apply_command() {
        assert_eq!(
            apply_command("emulator-5554", 420),
            "adb -s emulator-5554 shell wm density 420"
        );
        assert_eq!(
            apply_command("R58M123ABC", 320),
            "adb -s R58M123ABC shell wm density 320"
        );
    }

    #[test]
    fn builds_reset_command() {
        assert_eq!(
            reset_command("emulator-5554"),
            "adb -s emulator-5554 shell wm density reset"
        );
    }

    #[test]
    fn restores_original_density() {
        // An active override is written back to the physical value.
        assert_eq!(restore(420, 440), "wm density 440");
        // No difference left: clear the setting instead of re-pinning it.
        assert_eq!(restore(440, 440), "wm density reset");
    }

    #[test]
    fn does_not_survive_reboot() {
        assert!(!survives_reboot());
    }

    #[test]
    fn validates_accepted_range() {
        assert_eq!(validate(120), Ok(()));
        assert_eq!(validate(420), Ok(()));
        assert_eq!(validate(640), Ok(()));
    }

    #[test]
    fn rejects_out_of_range_density() {
        assert!(validate(119).is_err());
        assert!(validate(0).is_err());
        assert!(validate(641).is_err());
    }

    #[test]
    fn plan_applies_and_restores_the_physical_density() {
        let state = parse("Physical density: 440\nOverride density: 420\n").unwrap();
        let plan = plan("emulator-5554", &state, 320).unwrap();
        assert_eq!(plan.apply, "adb -s emulator-5554 shell wm density 320");
        assert_eq!(plan.restore, "adb -s emulator-5554 shell wm density 440");
        assert_eq!(plan.before, "density 420 (physical 440)");
        assert_eq!(plan.after, "density 320 (physical 440)");
    }

    #[test]
    fn plan_without_an_override_restores_with_reset() {
        let state = parse("Physical density: 440\n").unwrap();
        let plan = plan("phone", &state, 420).unwrap();
        // Nothing was overridden before, so the undo clears the setting.
        assert_eq!(plan.restore, "adb -s phone shell wm density reset");
    }

    #[test]
    fn plan_restores_physical_after_several_changes() {
        let state = parse("Physical density: 440\nOverride density: 320\n").unwrap();
        let plan = plan("phone", &state, 480).unwrap();
        assert_eq!(plan.restore, "adb -s phone shell wm density 440");
    }

    #[test]
    fn plan_rejects_out_of_range_density() {
        let state = parse("Physical density: 440\n").unwrap();
        assert!(plan("phone", &state, 700).is_err());
    }

    #[test]
    fn summarizes_override_state() {
        let with_override = Override {
            density: 420,
            original: Some(440),
        };
        assert_eq!(summary(&with_override), "density 420 (physical 440)");

        let without_override = Override {
            density: 440,
            original: None,
        };
        assert_eq!(summary(&without_override), "density 440 (physical 440)");
    }
}
