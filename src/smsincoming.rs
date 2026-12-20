//! Simulate an incoming SMS and verify what the messaging app received.
//!
//! The emulator console injects a text message (`emu sms send`) and the
//! platform reports each delivery through `SmsReceiver`. This module builds
//! the injection command, escapes the body for the shell, parses the delivery
//! line back into a [`Message`] and rolls many messages up into a per-sender
//! thread view. Everything is plain string work. This file compiles on its own
//! with `rustc --edition 2021 --test src/smsincoming.rs`.

use std::collections::BTreeMap;

/// One text message as sent to or reported by the device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    /// Sender address, normally a phone number such as `+12345`.
    pub from: String,
    /// Message text exactly as delivered.
    pub body: String,
}

/// adb command that delivers `message` to the emulator.
///
/// The body is quoted and escaped because the emulator console splits the
/// command on whitespace; the sender is passed through unchanged.
pub fn send_command(serial: &str, message: &Message) -> String {
    format!(
        "adb -s {serial} emu sms send {} \"{}\"",
        message.from,
        escape(&message.body)
    )
}

/// Escape a body for the emulator console's quoted argument.
///
/// Backslash is replaced first so the backslashes added for quotes are not
/// doubled a second time.
pub fn escape(body: &str) -> String {
    body.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Parse a delivered message from a display line or a logcat line.
///
/// Two shapes are understood:
/// - `+12345: Hello world` (the messaging app's thread row)
/// - `SmsReceiver: address=+12345 body=Hello world` (the platform log)
///
/// Lines carrying `address=`/`body=` are treated as logcat only, so a log
/// entry missing its body is rejected instead of being misread as a colon
/// line. Returns `None` when either half is missing or empty.
pub fn parse_delivery(text: &str) -> Option<Message> {
    if text.contains("address=") || text.contains("body=") {
        return parse_logcat(text);
    }
    parse_colon(text)
}

/// Parse the `address=... body=...` logcat form.
///
/// The address ends at the first ` body=` marker; everything after it is the
/// body, spaces included.
fn parse_logcat(text: &str) -> Option<Message> {
    let address_at = text.find("address=")? + "address=".len();
    let rest = &text[address_at..];
    let body_at = rest.find(" body=")?;
    let from = rest[..body_at].trim();
    let body = rest[body_at + " body=".len()..].trim();
    message(from, body)
}

/// Parse the `sender: body` display form.
///
/// `split_once` keeps any further colons inside the body.
fn parse_colon(text: &str) -> Option<Message> {
    let (from, body) = text.split_once(':')?;
    message(from.trim(), body.trim())
}

/// Build a message, rejecting empty halves so callers only see complete rows.
fn message(from: &str, body: &str) -> Option<Message> {
    if from.is_empty() || body.is_empty() {
        return None;
    }
    Some(Message {
        from: from.to_string(),
        body: body.to_string(),
    })
}

/// Check that a message can be sent: a plausible sender and a non-empty body.
///
/// The sender may only contain digits, `+`, `-` and spaces, which covers
/// international numbers and short codes while rejecting text that would
/// break the console command.
pub fn validate(message: &Message) -> Result<(), String> {
    if message.from.is_empty() {
        return Err("sender is empty".to_string());
    }
    if !message
        .from
        .chars()
        .all(|ch| ch.is_ascii_digit() || matches!(ch, '+' | '-' | ' '))
    {
        return Err(format!("sender has invalid characters: {}", message.from));
    }
    if message.body.is_empty() {
        return Err("body is empty".to_string());
    }
    Ok(())
}

/// One message prepared for injection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delivery {
    pub message: Message,
    /// adb command that injects it.
    pub command: String,
    /// What the colon-form parser should read back.
    pub expected: Option<Message>,
    /// Whether `expected` equals the sent message (a quoting round-trip).
    pub matches: bool,
}

/// Prepare an injection; a bad sender or empty body never reaches the console.
pub fn delivery(serial: &str, message: &Message) -> Result<Delivery, String> {
    validate(message)?;
    let command = send_command(serial, message);
    let expected = parse_delivery(&format!("{}: {}", message.from, message.body));
    Ok(Delivery {
        matches: expected.as_ref() == Some(message),
        expected,
        command,
        message: message.clone(),
    })
}

/// Check that the delivered text is the message that was sent.
///
/// Errors name which half differs, so a truncated or re-encoded body is
/// visible instead of a generic mismatch.
pub fn verify(sent: &Message, delivered: &str) -> Result<Message, String> {
    let Some(received) = parse_delivery(delivered) else {
        return Err("no delivered message in the log line".to_string());
    };
    if received.from != sent.from {
        return Err(format!(
            "sender: sent {}, received {}",
            sent.from, received.from
        ));
    }
    if received.body != sent.body {
        return Err(format!(
            "body: sent {:?}, received {:?}",
            sent.body, received.body
        ));
    }
    Ok(received)
}

/// Count messages per sender, sorted by sender.
///
/// `BTreeMap` provides the ordering, so equal inputs always produce the same
/// thread view.
pub fn thread(messages: &[Message]) -> Vec<(String, usize)> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for message in messages {
        *counts.entry(message.from.clone()).or_insert(0) += 1;
    }
    counts.into_iter().collect()
}

/// One-line roll-up, for example `3 message(s) from 2 sender(s)`.
pub fn summary(messages: &[Message]) -> String {
    format!(
        "{} message(s) from {} sender(s)",
        messages.len(),
        thread(messages).len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(from: &str, body: &str) -> Message {
        Message {
            from: from.to_string(),
            body: body.to_string(),
        }
    }

    #[test]
    fn parses_colon_form() {
        assert_eq!(
            parse_delivery("+12345: Hello world"),
            Some(msg("+12345", "Hello world"))
        );
        // A colon inside the body stays part of the body.
        assert_eq!(
            parse_delivery("+12345: a: b"),
            Some(msg("+12345", "a: b"))
        );
    }

    #[test]
    fn parses_logcat_form() {
        assert_eq!(
            parse_delivery("SmsReceiver: address=+12345 body=Hello world"),
            Some(msg("+12345", "Hello world"))
        );
    }

    #[test]
    fn parses_invalid_as_none() {
        assert_eq!(parse_delivery("no separator here"), None);
        assert_eq!(parse_delivery("+12345: "), None);
        assert_eq!(parse_delivery(": Hello"), None);
        assert_eq!(parse_delivery("SmsReceiver: address=+12345"), None);
        assert_eq!(parse_delivery("SmsReceiver: address= body=Hello"), None);
    }

    #[test]
    fn validates_good_message() {
        assert_eq!(validate(&msg("+1 234-567", "Hello")), Ok(()));
    }

    #[test]
    fn rejects_bad_sender() {
        assert!(validate(&msg("", "Hello")).is_err());
        assert!(validate(&msg("caller", "Hello")).is_err());
    }

    #[test]
    fn rejects_empty_body() {
        assert!(validate(&msg("+12345", "")).is_err());
    }

    #[test]
    fn send_command_quotes_body() {
        let command = send_command("emulator-5554", &msg("+12345", "Hello world"));
        assert_eq!(
            command,
            "adb -s emulator-5554 emu sms send +12345 \"Hello world\""
        );
        assert!(command.contains("\"Hello world\""));
    }

    #[test]
    fn escapes_quote_and_backslash() {
        assert_eq!(escape(r#"say "hi""#), r#"say \"hi\""#);
        assert_eq!(escape(r"C:\temp"), r"C:\\temp");
    }

    #[test]
    fn thread_groups_and_sorts_senders() {
        let messages = vec![
            msg("+222", "b1"),
            msg("+111", "a1"),
            msg("+222", "b2"),
            msg("+111", "a2"),
            msg("+222", "b3"),
        ];
        assert_eq!(
            thread(&messages),
            vec![("+111".to_string(), 2), ("+222".to_string(), 3)]
        );
    }

    #[test]
    fn summary_counts_messages_and_senders() {
        let messages = vec![
            msg("+111", "a1"),
            msg("+222", "b1"),
            msg("+111", "a2"),
        ];
        assert_eq!(summary(&messages), "3 message(s) from 2 sender(s)");
    }

    #[test]
    fn empty_input_is_empty() {
        assert_eq!(parse_delivery(""), None);
        assert!(thread(&[]).is_empty());
        assert_eq!(summary(&[]), "0 message(s) from 0 sender(s)");
        assert!(delivery("serial", &msg("", "body")).is_err());
        assert!(delivery("serial", &msg("+1", "")).is_err());
        assert!(verify(&msg("+1", "x"), "").is_err());
    }

    #[test]
    fn delivery_validates_and_round_trips() {
        let sent = msg("+12345", "Hello world");
        let prepared = delivery("emulator-5554", &sent).unwrap();
        assert_eq!(
            prepared.command,
            "adb -s emulator-5554 emu sms send +12345 \"Hello world\""
        );
        assert_eq!(prepared.expected, Some(sent.clone()));
        assert!(prepared.matches);
        // An invalid sender is refused before a command is built.
        assert!(delivery("serial", &msg("bad name", "x")).is_err());
    }

    #[test]
    fn verify_names_the_mismatching_half() {
        let sent = msg("+12345", "Hello world");
        assert_eq!(
            verify(&sent, "SmsReceiver: address=+12345 body=Hello world"),
            Ok(sent.clone())
        );
        let wrong_sender = verify(&sent, "+99999: Hello world").unwrap_err();
        assert!(wrong_sender.contains("sender"), "{wrong_sender}");
        let wrong_body = verify(&sent, "+12345: Hello").unwrap_err();
        assert!(wrong_body.contains("body"), "{wrong_body}");
        assert!(verify(&sent, "no delivery here").is_err());
    }
}
