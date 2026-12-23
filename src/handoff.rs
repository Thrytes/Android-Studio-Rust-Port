//! Cross-device handoff testing (parity catalog RS-750).
//!
//! A handoff action starts on one device and must arrive on its paired
//! companion. This module parses fixture handoff lines, checks the pairing
//! table, builds the launch/verify plan, and reads the destination receipt log.
//! Everything is std only and free of crate references, so it also compiles as
//! its own crate root: `rustc --edition 2021 --test src/handoff.rs`.

/// One fixture action travelling from an origin to a destination device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Action {
    pub name: String,
    pub from: String,
    pub to: String,
}

/// Parse `handoff from=phone to=watch action=Play` fixture lines.
///
/// Blank, non-handoff and incomplete lines are skipped: the fixture file is
/// hand-edited, so one stray line must not poison the rest. Unknown key=value
/// tokens are ignored so newer fixtures can add metadata without breaking an
/// older reader. Actions are sorted by name to keep lists and generated
/// commands stable regardless of fixture order.
pub fn parse(text: &str) -> Vec<Action> {
    let mut actions = Vec::new();
    for line in text.lines() {
        let mut fields = line.split_whitespace();
        if fields.next() != Some("handoff") {
            continue;
        }

        let mut from = None;
        let mut to = None;
        let mut name = None;
        for field in fields {
            let Some((key, value)) = field.split_once('=') else {
                continue;
            };
            match key {
                "from" => from = Some(value),
                "to" => to = Some(value),
                "action" => name = Some(value),
                _ => {}
            }
        }

        let (Some(from), Some(to), Some(name)) = (from, to, name) else {
            continue;
        };
        // An empty value would generate a command with a missing device or
        // action, which is worse than dropping the malformed fixture row.
        if from.is_empty() || to.is_empty() || name.is_empty() {
            continue;
        }
        actions.push(Action {
            name: name.to_string(),
            from: from.to_string(),
            to: to.to_string(),
        });
    }
    actions.sort_by(|a, b| a.name.cmp(&b.name));
    actions
}

/// Whether the device table pairs `from` with `to`.
///
/// A pairing is symmetric even though each row is written as
/// `(device, companion)`, so either direction of the same pair counts.
pub fn paired(devices: &[(String, String)], from: &str, to: &str) -> bool {
    devices.iter().any(|(device, companion)| {
        (device == from && companion == to) || (device == to && companion == from)
    })
}

/// The two commands for one handoff run: launch on the origin, then read the
/// destination log that [`receipt`] checks.
///
/// `-s` pins each side when several devices are attached. The action name
/// travels as a string extra so the fixture can distinguish Play from Stop.
pub fn plan(action: &Action) -> Vec<String> {
    vec![
        format!(
            "adb -s {} shell am start -a android.intent.action.MAIN --es action {}",
            action.from, action.name
        ),
        format!("adb -s {} logcat -d", action.to),
    ]
}

/// Whether the destination log contains the fixture's `Received <action>` line.
///
/// An empty action is rejected: every log contains the empty string, so
/// accepting it would report a missing receipt as delivered.
pub fn receipt(log: &str, action: &str) -> bool {
    !action.is_empty() && log.contains(&format!("Received {action}"))
}

/// One-line UI summary: `2 handoff action(s): Play, Stop`.
pub fn summary(actions: &[Action]) -> String {
    let names: Vec<&str> = actions.iter().map(|action| action.name.as_str()).collect();
    if names.is_empty() {
        // No dangling ": " when there is nothing to list.
        return "0 handoff action(s):".to_string();
    }
    format!("{} handoff action(s): {}", names.len(), names.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn action(name: &str, from: &str, to: &str) -> Action {
        Action {
            name: name.to_string(),
            from: from.to_string(),
            to: to.to_string(),
        }
    }

    #[test]
    fn parse_reads_two_actions_sorted_by_name() {
        let text = "handoff from=phone to=watch action=Stop\n\
                    handoff action=Play to=phone from=tablet\n";
        assert_eq!(
            parse(text),
            vec![
                action("Play", "tablet", "phone"),
                action("Stop", "phone", "watch")
            ]
        );
    }

    #[test]
    fn parse_empty_text_is_empty() {
        assert!(parse("").is_empty());
        assert!(parse("handoff from=phone to=watch\n").is_empty());
    }

    #[test]
    fn paired_accepts_either_direction() {
        let devices = vec![("phone".to_string(), "watch".to_string())];
        assert!(paired(&devices, "phone", "watch"));
        assert!(paired(&devices, "watch", "phone"));
        assert!(!paired(&devices, "phone", "tablet"));
    }

    #[test]
    fn plan_launches_on_origin_then_reads_destination() {
        assert_eq!(
            plan(&action("Play", "phone", "watch")),
            vec![
                "adb -s phone shell am start -a android.intent.action.MAIN --es action Play"
                    .to_string(),
                "adb -s watch logcat -d".to_string(),
            ]
        );
    }

    #[test]
    fn receipt_matches_the_destination_line() {
        let log = "12-13 10:00:00.000  1234  1234 I Handoff: Received Play\n";
        assert!(receipt(log, "Play"));
        assert!(!receipt(log, "Stop"));
        assert!(!receipt(log, ""));
    }

    #[test]
    fn summary_lists_action_names() {
        let actions = [
            action("Play", "phone", "watch"),
            action("Stop", "watch", "phone"),
        ];
        assert_eq!(summary(&actions), "2 handoff action(s): Play, Stop");
    }

    #[test]
    fn summary_of_empty_catalog_has_no_dangling_separator() {
        assert_eq!(summary(&[]), "0 handoff action(s):");
    }
}
