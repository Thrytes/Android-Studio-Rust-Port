//! Emulator network throughput profiles.
//!
//! The emulator console throttles a running device with
//! `network speed <down>:<up>`. These helpers parse the bandwidth spellings
//! used by the IDE and the console, build the `adb emu` command, and estimate
//! how long a fixture payload takes so a slower profile can be observed
//! instead of guessed.

/// Downstream and upstream limits in kilobits per second.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bandwidth {
    pub down_kbps: u32,
    pub up_kbps: u32,
}

/// Parse a bandwidth description.
///
/// Accepted spellings:
/// - `down=8000 up=2000` (keys in any order, separated by spaces, commas or
///   semicolons; values may carry a `kbps` or `Mbps` suffix)
/// - `8Mbps` (a single rate applies to both directions)
/// - `8000:2000` (downstream:upstream)
///
/// Returns `None` unless both directions are named, so a typo cannot silently
/// apply a half-configured profile.
pub fn parse(text: &str) -> Option<Bandwidth> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    if text.contains('=') {
        let mut down = None;
        let mut up = None;
        for token in text.split(|c: char| c.is_whitespace() || c == ',' || c == ';') {
            if token.is_empty() {
                continue;
            }
            let (key, value) = token.split_once('=')?;
            let kbps = parse_rate(value)?;
            match key.trim().to_ascii_lowercase().as_str() {
                "down" => down = Some(kbps),
                "up" => up = Some(kbps),
                _ => return None,
            }
        }
        return Some(Bandwidth {
            down_kbps: down?,
            up_kbps: up?,
        });
    }
    if let Some((down, up)) = text.split_once(':') {
        return Some(Bandwidth {
            down_kbps: parse_rate(down)?,
            up_kbps: parse_rate(up)?,
        });
    }
    // A lone rate has no direction, so treat it as symmetric rather than
    // rejecting an otherwise usable number.
    let kbps = parse_rate(text)?;
    Some(Bandwidth {
        down_kbps: kbps,
        up_kbps: kbps,
    })
}

/// Build the console command that applies `bandwidth` to `serial`.
pub fn command(serial: &str, bandwidth: &Bandwidth) -> String {
    format!(
        "adb -s {} emu network speed {}:{}",
        serial, bandwidth.down_kbps, bandwidth.up_kbps
    )
}

/// Seconds needed to move `bytes` at `kbps`, rounded to two decimals.
///
/// A zero rate cannot move anything; report `0.0` instead of infinity so
/// callers can render the value without a special case.
pub fn transfer_seconds(bytes: u64, kbps: u32) -> f64 {
    if kbps == 0 {
        return 0.0;
    }
    round2(bytes as f64 * 8.0 / (kbps as f64 * 1000.0))
}

/// Whether `after` transfers more slowly than `before`.
pub fn slower(before: u32, after: u32) -> bool {
    after < before
}

/// Effective payload rate in kbps for `bytes` moved in `seconds`, two decimals.
///
/// Zero (or negative) elapsed time has no meaningful rate; report `0.0`.
pub fn payload_rate(bytes: u64, seconds: f64) -> f64 {
    if seconds <= 0.0 {
        return 0.0;
    }
    round2(bytes as f64 * 8.0 / seconds / 1000.0)
}

/// Named emulator profiles, sorted by name so menus and tests stay stable.
pub fn profiles() -> Vec<(String, Bandwidth)> {
    vec![
        (
            "edge".to_string(),
            Bandwidth {
                down_kbps: 217,
                up_kbps: 106,
            },
        ),
        (
            "full".to_string(),
            Bandwidth {
                down_kbps: 100000,
                up_kbps: 100000,
            },
        ),
        (
            "gprs".to_string(),
            Bandwidth {
                down_kbps: 80,
                up_kbps: 40,
            },
        ),
        (
            "gsm".to_string(),
            Bandwidth {
                down_kbps: 14,
                up_kbps: 5,
            },
        ),
        (
            "hscsd".to_string(),
            Bandwidth {
                down_kbps: 43,
                up_kbps: 14,
            },
        ),
        (
            "hsdpa".to_string(),
            Bandwidth {
                down_kbps: 18000,
                up_kbps: 18000,
            },
        ),
        (
            "umts".to_string(),
            Bandwidth {
                down_kbps: 384,
                up_kbps: 128,
            },
        ),
    ]
}

/// Measured effect of a bandwidth profile on one payload.
#[derive(Debug, Clone, PartialEq)]
pub struct Transfer {
    pub bandwidth: Bandwidth,
    pub bytes: u64,
    /// Seconds at the baseline rate.
    pub before_seconds: f64,
    /// Seconds at the throttled rate.
    pub after_seconds: f64,
    /// Observed seconds after the profile, when measured.
    pub measured_seconds: Option<f64>,
    /// Effective rate of the measured transfer.
    pub measured_kbps: Option<f64>,
    /// True when the expected transfer time got larger.
    pub slower: bool,
    /// One-line description.
    pub summary: String,
}

/// Compare a payload transfer before and after applying `bandwidth`.
///
/// `before_kbps` is the unthrottled downstream rate; `measured_seconds` is
/// the observed time after the profile (optional). The verdict only claims
/// "slower" when the expected time actually got larger.
pub fn transfer(
    bandwidth: &Bandwidth,
    bytes: u64,
    before_kbps: u32,
    measured_seconds: Option<f64>,
) -> Transfer {
    let before_seconds = transfer_seconds(bytes, before_kbps);
    let after_seconds = transfer_seconds(bytes, bandwidth.down_kbps);
    Transfer {
        bandwidth: *bandwidth,
        bytes,
        before_seconds,
        after_seconds,
        measured_seconds,
        measured_kbps: measured_seconds.map(|seconds| payload_rate(bytes, seconds)),
        slower: after_seconds > before_seconds,
        summary: format!(
            "{bytes} B: {before_seconds:.2} s -> {after_seconds:.2} s ({})",
            summary(bandwidth)
        ),
    }
}

/// One-line description for logs and labels.
pub fn summary(bandwidth: &Bandwidth) -> String {
    format!(
        "down {} kbps, up {} kbps",
        bandwidth.down_kbps, bandwidth.up_kbps
    )
}

/// Parse one rate such as `8000`, `8000kbps` or `8Mbps` into kbps.
///
/// `Mbps` is decimal megabits (1000 kbps), the unit the emulator console uses,
/// not binary mebibits.
fn parse_rate(text: &str) -> Option<u32> {
    let lower = text.trim().to_ascii_lowercase();
    let (number, scale) = if let Some(number) = lower.strip_suffix("mbps") {
        (number, 1000u32)
    } else if let Some(number) = lower.strip_suffix("kbps") {
        (number, 1u32)
    } else {
        (lower.as_str(), 1u32)
    };
    let value: u32 = number.trim().parse().ok()?;
    value.checked_mul(scale)
}

/// Keep computed rates at the two decimals the UI displays.
fn round2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_key_value_bandwidth() {
        assert_eq!(
            parse("down=8000 up=2000"),
            Some(Bandwidth {
                down_kbps: 8000,
                up_kbps: 2000
            })
        );
        // Keys are case-insensitive and may arrive comma separated.
        assert_eq!(
            parse("UP=2000,DOWN=8000"),
            Some(Bandwidth {
                down_kbps: 8000,
                up_kbps: 2000
            })
        );
    }

    #[test]
    fn parses_mbps_bandwidth() {
        assert_eq!(
            parse("8Mbps"),
            Some(Bandwidth {
                down_kbps: 8000,
                up_kbps: 8000
            })
        );
        assert_eq!(
            parse("down=8Mbps up=2Mbps"),
            Some(Bandwidth {
                down_kbps: 8000,
                up_kbps: 2000
            })
        );
    }

    #[test]
    fn parses_colon_bandwidth() {
        assert_eq!(
            parse("8000:2000"),
            Some(Bandwidth {
                down_kbps: 8000,
                up_kbps: 2000
            })
        );
    }

    #[test]
    fn rejects_invalid_bandwidth() {
        assert_eq!(parse("fast"), None);
        assert_eq!(parse("down=8000"), None); // missing upstream
        assert_eq!(parse("down=8000 up=fast"), None);
        assert_eq!(parse("8000:"), None);
        assert_eq!(parse("down=8000 up=2000 extra=1"), None);
    }

    #[test]
    fn builds_console_command() {
        let bandwidth = Bandwidth {
            down_kbps: 8000,
            up_kbps: 2000,
        };
        assert_eq!(
            command("emulator-5554", &bandwidth),
            "adb -s emulator-5554 emu network speed 8000:2000"
        );
    }

    #[test]
    fn computes_transfer_seconds() {
        // 1 MB at 8000 kbps is exactly one second: 8 Mbit over 8 Mbit/s.
        assert_eq!(transfer_seconds(1_000_000, 8000), 1.0);
        assert_eq!(transfer_seconds(1_234_567, 2000), 4.94);
    }

    #[test]
    fn zero_rate_transfers_in_zero_seconds() {
        assert_eq!(transfer_seconds(1_000_000, 0), 0.0);
    }

    #[test]
    fn detects_slower_profile() {
        assert!(slower(8000, 2000));
        assert!(!slower(2000, 8000));
        assert!(!slower(8000, 8000));
    }

    #[test]
    fn computes_payload_rate() {
        assert_eq!(payload_rate(1_000_000, 1.0), 8000.0);
        assert_eq!(payload_rate(500_000, 2.0), 2000.0);
        assert_eq!(payload_rate(1_000_000, 0.0), 0.0);
    }

    #[test]
    fn profiles_are_sorted_by_name() {
        let profiles = profiles();
        let names: Vec<String> = profiles.iter().map(|(name, _)| name.clone()).collect();
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names, sorted);
        assert!(profiles.contains(&(
            "edge".to_string(),
            Bandwidth {
                down_kbps: 217,
                up_kbps: 106
            }
        )));
        assert!(profiles.contains(&(
            "full".to_string(),
            Bandwidth {
                down_kbps: 100000,
                up_kbps: 100000
            }
        )));
    }

    #[test]
    fn slower_profile_takes_longer_for_same_payload() {
        let payload = 100_000u64;
        let fast = transfer_seconds(payload, 100000);
        let slow = transfer_seconds(payload, 14);
        assert!(slower(100000, 14));
        assert!(slow > fast);
    }

    #[test]
    fn summarizes_bandwidth() {
        assert_eq!(
            summary(&Bandwidth {
                down_kbps: 8000,
                up_kbps: 2000
            }),
            "down 8000 kbps, up 2000 kbps"
        );
    }

    #[test]
    fn empty_text_is_invalid() {
        assert_eq!(parse(""), None);
        assert_eq!(parse("   "), None);
    }

    #[test]
    fn transfer_shows_the_throttled_time() {
        let gprs = Bandwidth {
            down_kbps: 80,
            up_kbps: 40,
        };
        let throttled = transfer(&gprs, 1_000_000, 100_000, Some(100.0));
        // 8 Mbit at 80 kbps is 100 s; the baseline is 0.08 s.
        assert_eq!(throttled.after_seconds, 100.0);
        assert_eq!(throttled.before_seconds, 0.08);
        assert!(throttled.slower);
        assert_eq!(throttled.measured_kbps, Some(80.0));
        assert!(throttled.summary.contains("down 80 kbps, up 40 kbps"));

        // The same rate is not slower, and no measurement means no rate.
        let full = Bandwidth {
            down_kbps: 100_000,
            up_kbps: 100_000,
        };
        let same = transfer(&full, 1_000_000, 100_000, None);
        assert!(!same.slower);
        assert_eq!(same.measured_kbps, None);
        // A zero rate is reported as 0 s by transfer_seconds, never slower.
        let zero = Bandwidth {
            down_kbps: 0,
            up_kbps: 0,
        };
        assert!(!transfer(&zero, 1000, 100_000, None).slower);
    }
}
