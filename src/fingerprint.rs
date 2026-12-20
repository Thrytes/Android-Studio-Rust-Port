//! Fingerprint event simulation for the emulator.
//!
//! The emulator exposes one virtual finger through `adb emu finger touch`:
//! `1` is a touch the platform accepts as an enrolled finger, `0` is rejected.
//! The helpers here keep the enrolled-finger list, the touch command and the
//! resulting authentication callback in one place, so a simulated touch is
//! described by the same data the device reports.

/// One finger enrolled on the simulated device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnrolledFinger {
    pub id: u32,
    pub name: String,
}

/// Read `Finger 1: thumb` lines into enrolled fingers, sorted by id.
///
/// Lines without a numeric `Finger N` key and a non-empty name are ignored:
/// `dumpsys fingerprint` output also contains headers and section titles.
pub fn parse_enrolled(text: &str) -> Vec<EnrolledFinger> {
    let mut fingers = Vec::new();
    for line in text.lines() {
        let Some((key, name)) = line.trim().split_once(':') else {
            continue;
        };
        let Some(id) = key.trim().strip_prefix("Finger ") else {
            continue;
        };
        let Ok(id) = id.trim().parse::<u32>() else {
            continue;
        };
        let name = name.trim();
        if name.is_empty() {
            continue;
        }
        fingers.push(EnrolledFinger {
            id,
            name: name.to_string(),
        });
    }
    // The device lists fingers in enrollment order; callers expect id order.
    fingers.sort_by_key(|finger| finger.id);
    fingers
}

/// Authenticate a touch against the enrolled fingers.
///
/// An unknown id is an error rather than a failed match: the platform never
/// starts a crypto session for a finger it has no template for.
pub fn authenticate(fingers: &[EnrolledFinger], id: u32) -> Result<String, String> {
    match fingers.iter().find(|finger| finger.id == id) {
        Some(finger) => Ok(format!("authenticated {}", finger.name)),
        None => Err(format!("finger {id} not enrolled")),
    }
}

/// Emulator console command that injects a finger touch.
///
/// `accept` selects the accepted (`1`) or rejected (`0`) touch; the emulator
/// only distinguishes those two, not the individual enrolled fingers.
pub fn command(serial: &str, accept: bool) -> String {
    format!("adb -s {serial} emu finger touch {}", u8::from(accept))
}

/// Map a simulated touch result to the Android authentication callback name.
///
/// Unknown results fall through to the error callback: an unrecognized
/// outcome must never be reported as a successful authentication.
pub fn callback(result: &str) -> &'static str {
    match result {
        "succeeded" | "success" => "onAuthenticationSucceeded",
        "failed" | "failure" => "onAuthenticationFailed",
        _ => "onAuthenticationError",
    }
}

/// One simulated fingerprint touch prepared for the emulator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TouchPlan {
    /// Emulator console command.
    pub command: String,
    /// Authentication result, or the not-enrolled error.
    pub result: Result<String, String>,
    /// Callback the fixture should log.
    pub callback: &'static str,
}

/// Prepare a touch for finger `id` on `serial`.
///
/// The emulator only distinguishes accepted/rejected touches, so an
/// unregistered finger is sent as a reject (`0`) and reported as an error
/// instead of pretending the touch was accepted.
pub fn touch_plan(fingers: &[EnrolledFinger], serial: &str, id: u32) -> TouchPlan {
    let result = authenticate(fingers, id);
    let accept = result.is_ok();
    TouchPlan {
        command: command(serial, accept),
        callback: callback(if accept { "succeeded" } else { "error" }),
        result,
    }
}

/// One-line inventory, for example `2 enrolled finger(s): thumb, index`.
pub fn summary(fingers: &[EnrolledFinger]) -> String {
    if fingers.is_empty() {
        return "0 enrolled finger(s)".to_string();
    }
    let names: Vec<&str> = fingers
        .iter()
        .map(|finger| finger.name.as_str())
        .collect();
    format!(
        "{} enrolled finger(s): {}",
        fingers.len(),
        names.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn two_fingers() -> Vec<EnrolledFinger> {
        parse_enrolled("Finger 2: index\nFinger 1: thumb\n")
    }

    #[test]
    fn parses_two_fingers_sorted_by_id() {
        let fingers = two_fingers();
        assert_eq!(
            fingers,
            vec![
                EnrolledFinger {
                    id: 1,
                    name: "thumb".to_string(),
                },
                EnrolledFinger {
                    id: 2,
                    name: "index".to_string(),
                },
            ]
        );
    }

    #[test]
    fn parses_empty_text() {
        assert!(parse_enrolled("").is_empty());
        // Headers and malformed ids are not fingers.
        assert!(parse_enrolled("Fingerprint service:\nFinger x: thumb\nFinger 3:\n").is_empty());
    }

    #[test]
    fn authenticates_enrolled_finger() {
        assert_eq!(
            authenticate(&two_fingers(), 1),
            Ok("authenticated thumb".to_string())
        );
    }

    #[test]
    fn rejects_unregistered_finger() {
        assert_eq!(
            authenticate(&two_fingers(), 7),
            Err("finger 7 not enrolled".to_string())
        );
    }

    #[test]
    fn command_accepts_and_rejects() {
        assert_eq!(
            command("emulator-5554", true),
            "adb -s emulator-5554 emu finger touch 1"
        );
        assert_eq!(
            command("emulator-5554", false),
            "adb -s emulator-5554 emu finger touch 0"
        );
    }

    #[test]
    fn maps_callbacks() {
        assert_eq!(callback("succeeded"), "onAuthenticationSucceeded");
        assert_eq!(callback("failed"), "onAuthenticationFailed");
        assert_eq!(callback("error"), "onAuthenticationError");
        // Unknown results are errors, never silent successes.
        assert_eq!(callback("typo"), "onAuthenticationError");
    }

    #[test]
    fn summarizes_enrolled_fingers() {
        assert_eq!(summary(&two_fingers()), "2 enrolled finger(s): thumb, index");
    }

    #[test]
    fn summarizes_empty_list() {
        assert_eq!(summary(&[]), "0 enrolled finger(s)");
    }

    #[test]
    fn touch_plan_accepts_an_enrolled_finger() {
        let plan = touch_plan(&two_fingers(), "emulator-5554", 1);
        assert_eq!(
            plan.command,
            "adb -s emulator-5554 emu finger touch 1"
        );
        assert_eq!(plan.result, Ok("authenticated thumb".to_string()));
        assert_eq!(plan.callback, "onAuthenticationSucceeded");
    }

    #[test]
    fn touch_plan_rejects_an_unregistered_finger() {
        let plan = touch_plan(&two_fingers(), "emulator-5554", 9);
        assert_eq!(
            plan.command,
            "adb -s emulator-5554 emu finger touch 0"
        );
        assert_eq!(plan.result, Err("finger 9 not enrolled".to_string()));
        assert_eq!(plan.callback, "onAuthenticationError");

        let empty = touch_plan(&[], "serial", 1);
        assert_eq!(empty.command, "adb -s serial emu finger touch 0");
        assert!(empty.result.is_err());
    }
}
