//! Reduce interface motion (RS-772).
//!
//! Settings and panel transitions share one small [`Motion`] value: whether
//! interface animations are enabled and how long a transition may take. The
//! parser accepts the settings text used by the app, and every transition
//! builder consults the same value so disabling motion also disables panel
//! animations.
//!
//! Everything is std only and free of crate references, so this file can be
//! compiled and tested on its own as a crate root.

/// Transition length used when the setting does not name one.
const DEFAULT_DURATION_MS: u32 = 200;

/// Interface motion settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Motion {
    /// Whether interface animations are enabled.
    pub animations: bool,
    /// Requested transition length, in milliseconds.
    pub duration_ms: u32,
}

/// Read a settings line such as `animations=off duration=200`.
///
/// Missing, unknown, or malformed entries keep their defaults so a settings
/// line can gain new keys without making older readers lose motion entirely.
pub fn parse(text: &str) -> Motion {
    let mut motion = Motion {
        animations: true,
        duration_ms: DEFAULT_DURATION_MS,
    };

    for token in text.split_whitespace() {
        let Some((key, value)) = token.split_once('=') else {
            continue;
        };
        match key {
            "animations" => match value {
                "on" => motion.animations = true,
                "off" => motion.animations = false,
                _ => {}
            },
            "duration" => {
                if let Ok(duration_ms) = value.parse::<u32>() {
                    motion.duration_ms = duration_ms;
                }
            }
            _ => {}
        }
    }

    motion
}

/// Apply the system "reduce motion" preference.
///
/// Reduced motion is not just a shorter animation: it turns animations off and
/// makes every transition take zero time.
pub fn respect(reduce: bool) -> Motion {
    if reduce {
        Motion {
            animations: false,
            duration_ms: 0,
        }
    } else {
        Motion {
            animations: true,
            duration_ms: DEFAULT_DURATION_MS,
        }
    }
}

/// Describe a panel transition such as `fade 200ms` or `fade 0ms (instant)`.
pub fn transition(kind: &str, motion: &Motion) -> String {
    if is_instant(motion) {
        format!("{kind} 0ms (instant)")
    } else {
        format!("{kind} {}ms", motion.duration_ms)
    }
}

/// One-line overview of the current motion setting.
pub fn summary(motion: &Motion) -> String {
    if motion.animations {
        format!("animations on, {} ms", motion.duration_ms)
    } else {
        "animations off".to_string()
    }
}

/// Whether a transition should render immediately.
pub fn is_instant(motion: &Motion) -> bool {
    // A zero-length transition is already instant, even if a hand-built value
    // left the animations flag on.
    !motion.animations || motion.duration_ms == 0
}

/// Settings text for `motion`, the inverse of [`parse`].
pub fn setting(motion: &Motion) -> String {
    format!(
        "animations={} duration={}",
        if motion.animations { "on" } else { "off" },
        motion.duration_ms
    )
}

/// Transition length in seconds for egui's `Style::animation_time`.
///
/// Disabled motion always yields zero, so panel transitions become instant
/// even when the saved duration is still non-zero.
pub fn animation_seconds(motion: &Motion) -> f32 {
    if is_instant(motion) {
        0.0
    } else {
        motion.duration_ms as f32 / 1000.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_turns_animations_off() {
        let motion = parse("animations=off");
        assert!(!motion.animations);
        assert_eq!(motion.duration_ms, DEFAULT_DURATION_MS);
    }

    #[test]
    fn parse_turns_animations_on() {
        let motion = parse("animations=on");
        assert!(motion.animations);
        assert_eq!(motion.duration_ms, DEFAULT_DURATION_MS);
    }

    #[test]
    fn parse_reads_duration() {
        let motion = parse("animations=on duration=350");
        assert!(motion.animations);
        assert_eq!(motion.duration_ms, 350);
    }

    #[test]
    fn parse_keeps_defaults_for_missing_or_bad_values() {
        assert_eq!(
            parse("unrelated=1 animations=maybe duration=soon"),
            Motion {
                animations: true,
                duration_ms: DEFAULT_DURATION_MS,
            }
        );
    }

    #[test]
    fn respect_reduced_motion_disables_animations() {
        assert_eq!(
            respect(true),
            Motion {
                animations: false,
                duration_ms: 0,
            }
        );
    }

    #[test]
    fn respect_full_motion_uses_default_duration() {
        assert_eq!(
            respect(false),
            Motion {
                animations: true,
                duration_ms: DEFAULT_DURATION_MS,
            }
        );
    }

    #[test]
    fn transition_animated_keeps_kind_and_duration() {
        let motion = Motion {
            animations: true,
            duration_ms: 200,
        };
        assert_eq!(transition("fade", &motion), "fade 200ms");
    }

    #[test]
    fn transition_instant_respects_disabled_animations() {
        // The duration is deliberately non-zero: disabling animations must
        // win over whatever length was left in the setting.
        let motion = Motion {
            animations: false,
            duration_ms: 200,
        };
        assert_eq!(transition("fade", &motion), "fade 0ms (instant)");
    }

    #[test]
    fn is_instant_checks_the_flag_and_the_duration() {
        assert!(!is_instant(&Motion {
            animations: true,
            duration_ms: 200,
        }));
        assert!(is_instant(&Motion {
            animations: false,
            duration_ms: 200,
        }));
        assert!(is_instant(&Motion {
            animations: true,
            duration_ms: 0,
        }));
    }

    #[test]
    fn summary_reports_both_states() {
        assert_eq!(
            summary(&Motion {
                animations: true,
                duration_ms: 200,
            }),
            "animations on, 200 ms"
        );
        assert_eq!(
            summary(&Motion {
                animations: false,
                duration_ms: 0,
            }),
            "animations off"
        );
    }

    #[test]
    fn empty_text_uses_defaults() {
        assert_eq!(
            parse(""),
            Motion {
                animations: true,
                duration_ms: DEFAULT_DURATION_MS,
            }
        );
    }

    #[test]
    fn setting_round_trips_through_parse() {
        for motion in [
            parse("animations=off"),
            parse("animations=on duration=350"),
            Motion {
                animations: true,
                duration_ms: 0,
            },
        ] {
            assert_eq!(parse(&setting(&motion)), motion);
        }
    }

    #[test]
    fn animation_seconds_is_zero_when_instant() {
        assert_eq!(
            animation_seconds(&Motion {
                animations: true,
                duration_ms: 200,
            }),
            0.2
        );
        assert_eq!(
            animation_seconds(&Motion {
                animations: false,
                duration_ms: 200,
            }),
            0.0
        );
        assert_eq!(
            animation_seconds(&Motion {
                animations: true,
                duration_ms: 0,
            }),
            0.0
        );
    }
}
