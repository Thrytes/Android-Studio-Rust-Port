//! Send test broadcast (RS-597).
//!
//! Builds the `am broadcast` command for a documented custom intent, parses the
//! same intent back from a compact `action=... extra.key=value` form, and reads
//! the payload a fixture receiver logs. Typed extras are split into `--es` and
//! `--ei` so a receiver sees the same value type the adb command declares.
//! Everything is std only and free of crate references, so this file compiles
//! and tests on its own as a crate root.

/// A custom broadcast: the intent action plus ordered string extras.
pub struct Broadcast {
    pub action: String,
    pub extras: Vec<(String, String)>,
}

/// adb command that delivers `broadcast` to the device `serial`.
///
/// The extras come from [`extra_flags`], so an integer value reaches the
/// receiver as an int and a spaced value stays one shell word.
pub fn command(serial: &str, broadcast: &Broadcast) -> String {
    let mut command = format!("adb -s {serial} shell am broadcast -a {}", broadcast.action);
    let flags = extra_flags(&broadcast.extras);
    if !flags.is_empty() {
        command.push(' ');
        command.push_str(&flags);
    }
    command
}

/// Compact form parsed by [`parse`]: `action=... extra.key=value ...`.
///
/// Tokens without a known prefix are ignored so pasted notes around the intent
/// do not break parsing. No action means there is nothing to broadcast, so the
/// extras are dropped and `None` is returned.
pub fn parse(text: &str) -> Option<Broadcast> {
    let mut action = None;
    let mut extras = Vec::new();
    for token in text.split_whitespace() {
        if let Some(value) = token.strip_prefix("action=") {
            if !value.is_empty() {
                action = Some(value.to_string());
            }
        } else if let Some(rest) = token.strip_prefix("extra.") {
            if let Some((key, value)) = rest.split_once('=') {
                if !key.is_empty() {
                    extras.push((key.to_string(), value.to_string()));
                }
            }
        }
    }
    Some(Broadcast {
        action: action?,
        extras,
    })
}

/// `am` extra flags for `extras`, joined with spaces.
///
/// Integer values use `--ei` so the receiver gets an int instead of a string;
/// everything else stays a string extra via `--es`.
pub fn extra_flags(extras: &[(String, String)]) -> String {
    extras
        .iter()
        .map(|(key, value)| {
            let flag = if value.parse::<i64>().is_ok() {
                "--ei"
            } else {
                "--es"
            };
            // `am` splits extras on whitespace, so a spaced value must stay
            // one shell word or the receiver only sees the first word.
            format!("{flag} {key} {}", shell_value(value))
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Action and extras from a fixture receiver log line.
///
/// The payload starts at `BroadcastReceiver:` and looks like
/// `action=com.app.TEST extras={count=3, name=hi}`; a logcat timestamp before
/// the marker is ignored. A missing action, an unclosed extras block, or a pair
/// without `=` is treated as malformed and returns `None`. Commas inside a
/// value are not supported, matching what the fixture receiver prints.
pub fn parse_receiver_log(text: &str) -> Option<(String, Vec<(String, String)>)> {
    const MARKER: &str = "BroadcastReceiver:";
    let rest = text.split_once(MARKER)?.1.trim_start();

    // The action is the first field; extras may contain spaces after commas.
    let action: String = rest.chars().take_while(|c| !c.is_whitespace()).collect();
    let action = action.strip_prefix("action=")?;
    if action.is_empty() {
        return None;
    }

    let extras_start = rest.find("extras={")? + "extras={".len();
    let extras_end = rest[extras_start..].find('}')? + extras_start;
    let mut extras = Vec::new();
    for pair in rest[extras_start..extras_end].split(',') {
        let pair = pair.trim();
        if pair.is_empty() {
            continue;
        }
        let (key, value) = pair.split_once('=')?;
        let key = key.trim();
        if key.is_empty() {
            return None;
        }
        extras.push((key.to_string(), value.trim().to_string()));
    }
    Some((action.to_string(), extras))
}

/// One-line description: action and how many extras it carries.
pub fn summary(broadcast: &Broadcast) -> String {
    format!("{} ({} extra(s))", broadcast.action, broadcast.extras.len())
}

/// Differences between what was sent and what the receiver logged.
///
/// An empty list means the payload arrived exactly. A malformed or missing
/// log is one explicit problem, never an empty "success".
pub fn mismatches(sent: &Broadcast, logged: &str) -> Vec<String> {
    let Some((action, received)) = parse_receiver_log(logged) else {
        return vec!["no receiver payload in the log".to_string()];
    };
    let mut out = Vec::new();
    if action != sent.action {
        out.push(format!("action: sent {}, received {action}", sent.action));
    }
    for (key, value) in &sent.extras {
        match received
            .iter()
            .find(|(received_key, _)| received_key == key)
        {
            Some((_, got)) if got == value => {}
            Some((_, got)) => out.push(format!("{key}: sent {value}, received {got}")),
            None => out.push(format!("{key}: missing in the receiver log")),
        }
    }
    for (key, value) in &received {
        if !sent.extras.iter().any(|(sent_key, _)| sent_key == key) {
            out.push(format!("{key}: unexpected {value}"));
        }
    }
    out
}

fn shell_value(value: &str) -> String {
    if value.chars().any(char::is_whitespace) {
        format!("\"{value}\"")
    } else {
        value.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(key: &str, value: &str) -> (String, String) {
        (key.to_string(), value.to_string())
    }

    fn broadcast(action: &str, extras: &[(&str, &str)]) -> Broadcast {
        Broadcast {
            action: action.to_string(),
            extras: extras.iter().map(|(k, v)| pair(k, v)).collect(),
        }
    }

    #[test]
    fn command_builds_adb_broadcast() {
        let intent = broadcast("com.app.TEST", &[("count", "3"), ("name", "hi")]);
        assert_eq!(
            command("emulator-5554", &intent),
            "adb -s emulator-5554 shell am broadcast -a com.app.TEST --ei count 3 --es name hi"
        );
    }

    #[test]
    fn command_quotes_spaced_value() {
        let intent = broadcast("com.app.TEST", &[("message", "hello world")]);
        assert_eq!(
            command("serial", &intent),
            "adb -s serial shell am broadcast -a com.app.TEST --es message \"hello world\""
        );
    }

    #[test]
    fn parse_reads_action_and_extras() {
        let parsed = parse("action=com.app.TEST extra.count=3 extra.name=hi").unwrap();
        assert_eq!(parsed.action, "com.app.TEST");
        assert_eq!(parsed.extras, vec![pair("count", "3"), pair("name", "hi")]);
    }

    #[test]
    fn parse_without_action_is_none() {
        assert!(parse("extra.count=3").is_none());
        assert!(parse("action= extra.count=3").is_none());
        assert!(parse("").is_none());
    }

    #[test]
    fn extra_flags_mix_strings_and_integers() {
        let extras = vec![pair("count", "3"), pair("name", "hi"), pair("delta", "-2")];
        assert_eq!(
            extra_flags(&extras),
            "--ei count 3 --es name hi --ei delta -2"
        );
    }

    #[test]
    fn parse_receiver_log_reads_payload() {
        let line = "12-05 10:00:00.000  1234  1234 I BroadcastReceiver: \
                    action=com.app.TEST extras={count=3, name=hi}";
        let (action, extras) = parse_receiver_log(line).unwrap();
        assert_eq!(action, "com.app.TEST");
        assert_eq!(extras, vec![pair("count", "3"), pair("name", "hi")]);
    }

    #[test]
    fn parse_receiver_log_malformed_is_none() {
        assert!(parse_receiver_log("unrelated log line").is_none());
        assert!(parse_receiver_log("BroadcastReceiver: extras={count=3}").is_none());
        assert!(
            parse_receiver_log("BroadcastReceiver: action=com.app.TEST extras={count}").is_none()
        );
        assert!(
            parse_receiver_log("BroadcastReceiver: action=com.app.TEST extras={count=3").is_none()
        );
    }

    #[test]
    fn summary_counts_extras() {
        let intent = broadcast("com.app.TEST", &[("count", "3"), ("name", "hi")]);
        assert_eq!(summary(&intent), "com.app.TEST (2 extra(s))");
    }

    #[test]
    fn empty_inputs_are_handled() {
        let empty = broadcast("", &[]);
        assert_eq!(extra_flags(&[]), "");
        assert_eq!(summary(&empty), " (0 extra(s))");
        assert!(parse("").is_none());
        assert!(parse_receiver_log("").is_none());
        assert_eq!(
            command("serial", &broadcast("com.app.TEST", &[])),
            "adb -s serial shell am broadcast -a com.app.TEST"
        );
        assert_eq!(
            mismatches(&broadcast("", &[]), ""),
            vec!["no receiver payload in the log".to_string()]
        );
    }

    #[test]
    fn command_uses_the_typed_extra_flags() {
        let intent = broadcast("com.app.TEST", &[("count", "3"), ("name", "hi")]);
        assert_eq!(
            command("serial", &intent),
            "adb -s serial shell am broadcast -a com.app.TEST --ei count 3 --es name hi"
        );
    }

    #[test]
    fn mismatches_is_empty_for_the_exact_payload() {
        let sent = broadcast("com.app.TEST", &[("count", "3"), ("name", "hi")]);
        let logged = "I BroadcastReceiver: action=com.app.TEST extras={count=3, name=hi}";
        assert!(mismatches(&sent, logged).is_empty());
    }

    #[test]
    fn mismatches_reports_each_difference() {
        let sent = broadcast("com.app.TEST", &[("count", "3"), ("name", "hi")]);
        let logged = "BroadcastReceiver: action=com.app.OTHER extras={count=4, extra=x}";
        let problems = mismatches(&sent, logged);
        assert!(problems.iter().any(|line| line.starts_with("action:")));
        assert!(problems.contains(&"count: sent 3, received 4".to_string()));
        assert!(problems.contains(&"name: missing in the receiver log".to_string()));
        assert!(problems.contains(&"extra: unexpected x".to_string()));
    }
}
