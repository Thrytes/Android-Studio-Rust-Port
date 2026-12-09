//! Wireless ADB pairing and connection helpers.
//!
//! `adb pair` reads the pairing code from stdin, so the code must never end up
//! in an argument vector or in a log line: other processes can read argv and
//! users paste logs into issues. Everything here is pure string handling so it
//! can be tested without a device, and nothing may panic on user input.

/// Host, port and code from Android's "Pair device with pairing code" dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairingInput {
    pub host: String,
    pub port: u16,
    pub code: String,
}

/// Where a wireless ADB operation stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairState {
    Idle,
    Pairing,
    Paired,
    Connecting,
    Connected,
    Failed(String),
}

/// Validate a pairing target and its code before running `adb pair`.
pub fn validate_pairing(input: &PairingInput) -> Result<(), String> {
    validate_host(&input.host)?;
    validate_port(input.port)?;
    validate_code(&input.code)
}

/// Validate a connect target before running `adb connect`.
pub fn validate_connect(host: &str, port: u16) -> Result<(), String> {
    validate_host(host)?;
    validate_port(port)
}

/// Read `adb pair` output.
///
/// Lines are judged in order, so the first decisive line wins. Within a line a
/// failure marker beats a success marker: text that mentions both must not be
/// reported as paired. Output with no recognised marker stays `Idle` rather
/// than pretending the pairing succeeded.
pub fn parse_pair_output(output: &str) -> PairState {
    for line in output.lines() {
        let lower = line.to_ascii_lowercase();
        if lower.contains("failed") || lower.contains("error") {
            return PairState::Failed(line.trim().to_string());
        }
        if lower.contains("successfully paired") {
            return PairState::Paired;
        }
    }
    PairState::Idle
}

/// Read `adb connect` output.
///
/// Failure markers win over "connected to" on the same line, and `offline` is
/// a failure: adb accepted the address but the device is not usable.
pub fn parse_connect_output(output: &str) -> PairState {
    for line in output.lines() {
        let lower = line.to_ascii_lowercase();
        if lower.contains("failed to connect")
            || lower.contains("cannot connect")
            || lower.contains("offline")
        {
            return PairState::Failed(line.trim().to_string());
        }
        if lower.contains("connected to") {
            return PairState::Connected;
        }
    }
    PairState::Idle
}

/// Human readable summary of a pairing target; the code is never included.
pub fn redact(input: &PairingInput) -> String {
    // The code is short-lived but still a credential: keep it out of logs,
    // clipboard history and crash reports.
    format!("{}:{} (code hidden)", input.host, input.port)
}

/// Arguments for `adb pair`; the code goes to stdin, never into argv.
///
/// Callers validate with [`validate_pairing`] first.
pub fn pair_args(input: &PairingInput) -> Vec<String> {
    vec![
        "pair".to_string(),
        format!("{}:{}", input.host, input.port),
    ]
}

/// Validate that `host` is a non-empty IPv4 address or hostname without spaces.
fn validate_host(host: &str) -> Result<(), String> {
    if host.is_empty() {
        return Err("host is empty".to_string());
    }
    // Whitespace around or inside the host is always a copy/paste mistake:
    // adb would treat " 192.168.1.5" as a different name.
    if host.chars().any(char::is_whitespace) {
        return Err(format!("host contains whitespace: {host:?}"));
    }
    if host.len() > 253 {
        return Err("host is longer than 253 bytes".to_string());
    }
    // All-digit dotted text is meant as an IPv4 address, so judge it as one
    // instead of quietly accepting 999.1.1.1 as a "hostname".
    if host.contains('.') && host.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return match parse_ipv4(host) {
            Some(_) => Ok(()),
            None => Err(format!("invalid IPv4 address: {host}")),
        };
    }
    if !valid_hostname(host) {
        return Err(format!("invalid hostname: {host}"));
    }
    Ok(())
}

/// Parse a dotted-quad IPv4 address; `None` when any octet is out of range.
fn parse_ipv4(host: &str) -> Option<[u8; 4]> {
    let mut octets = [0u8; 4];
    let mut parts = host.split('.');
    for octet in octets.iter_mut() {
        let part = parts.next()?;
        // `parse::<u8>` rejects non-digits and >255; the length check keeps
        // "0000000001" from sneaking through as 1.
        if part.is_empty() || part.len() > 3 {
            return None;
        }
        *octet = part.parse::<u8>().ok()?;
    }
    if parts.next().is_some() {
        return None;
    }
    Some(octets)
}

/// RFC 1123 style hostname: dot separated labels of letters, digits and
/// hyphens, each 1..=63 bytes, not starting or ending with a hyphen.
fn valid_hostname(host: &str) -> bool {
    host.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            && !label.starts_with('-')
            && !label.ends_with('-')
    })
}

/// A TCP port must be 1..=65535; `u16` already caps the upper end.
fn validate_port(port: u16) -> Result<(), String> {
    if port == 0 {
        return Err("port must be between 1 and 65535".to_string());
    }
    Ok(())
}

/// The pairing code is digits only. Errors never echo the code itself.
fn validate_code(code: &str) -> Result<(), String> {
    if code.is_empty() {
        return Err("pairing code is empty".to_string());
    }
    if !code.chars().all(|c| c.is_ascii_digit()) {
        return Err("pairing code must contain only digits".to_string());
    }
    // Android shows six digits today; a 4..=12 window keeps older and OEM
    // dialogs working without accepting obviously wrong input.
    let digits = code.chars().count();
    if !(4..=12).contains(&digits) {
        return Err(format!("pairing code must be 4 to 12 digits, got {digits}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairing(host: &str, port: u16, code: &str) -> PairingInput {
        PairingInput {
            host: host.to_string(),
            port,
            code: code.to_string(),
        }
    }

    #[test]
    fn accepts_valid_pairing_inputs() {
        assert!(validate_pairing(&pairing("192.168.1.5", 12345, "123456")).is_ok());
        assert!(validate_pairing(&pairing("localhost", 5555, "1234")).is_ok());
        assert!(validate_pairing(&pairing("my-phone.local", 65535, "123456789012")).is_ok());
    }

    #[test]
    fn rejects_invalid_pairing_inputs() {
        assert!(validate_pairing(&pairing("", 12345, "123456")).is_err());
        assert!(validate_pairing(&pairing(" 192.168.1.5", 12345, "123456")).is_err());
        assert!(validate_pairing(&pairing("192.168.1.5:5555", 12345, "123456")).is_err());
        assert!(validate_pairing(&pairing("999.1.1.1", 12345, "123456")).is_err());
        assert!(validate_pairing(&pairing("192.168.1.5", 0, "123456")).is_err());
        assert!(validate_pairing(&pairing("192.168.1.5", 12345, "")).is_err());
        assert!(validate_pairing(&pairing("192.168.1.5", 12345, "12ab56")).is_err());
        assert!(validate_pairing(&pairing("192.168.1.5", 12345, "123")).is_err());
        assert!(validate_pairing(&pairing("192.168.1.5", 12345, "1234567890123")).is_err());
    }

    #[test]
    fn accepts_and_rejects_connect_targets() {
        assert!(validate_connect("192.168.1.5", 5555).is_ok());
        assert!(validate_connect("phone.local", 1).is_ok());
        assert!(validate_connect("", 5555).is_err());
        assert!(validate_connect("bad host", 5555).is_err());
        assert!(validate_connect("192.168.1.5", 0).is_err());
    }

    #[test]
    fn parses_pair_success() {
        assert_eq!(
            parse_pair_output("Successfully paired to 192.168.1.5:12345"),
            PairState::Paired
        );
    }

    #[test]
    fn parses_pair_failure() {
        assert_eq!(
            parse_pair_output("  Failed: wrong pairing code  "),
            PairState::Failed("Failed: wrong pairing code".to_string())
        );
        assert_eq!(
            parse_pair_output("error: protocol fault"),
            PairState::Failed("error: protocol fault".to_string())
        );
    }

    #[test]
    fn parses_connect_success() {
        assert_eq!(
            parse_connect_output("connected to 192.168.1.5:5555"),
            PairState::Connected
        );
        assert_eq!(
            parse_connect_output("already connected to 192.168.1.5:5555"),
            PairState::Connected
        );
    }

    #[test]
    fn parses_connect_failure() {
        assert_eq!(
            parse_connect_output("failed to connect to 192.168.1.5:5555"),
            PairState::Failed("failed to connect to 192.168.1.5:5555".to_string())
        );
        assert_eq!(
            parse_connect_output("cannot connect to 192.168.1.5:5555"),
            PairState::Failed("cannot connect to 192.168.1.5:5555".to_string())
        );
        assert_eq!(
            parse_connect_output("device offline"),
            PairState::Failed("device offline".to_string())
        );
    }

    #[test]
    fn empty_output_stays_idle() {
        assert_eq!(parse_pair_output(""), PairState::Idle);
        assert_eq!(parse_connect_output(""), PairState::Idle);
    }

    #[test]
    fn redact_never_contains_the_pairing_code() {
        let input = pairing("192.168.1.5", 12345, "987654");
        let summary = redact(&input);
        assert_eq!(summary, "192.168.1.5:12345 (code hidden)");
        assert!(!summary.contains(&input.code));
    }

    #[test]
    fn pair_args_never_contain_the_pairing_code() {
        let input = pairing("192.168.1.5", 12345, "987654");
        let args = pair_args(&input);
        assert_eq!(
            args,
            vec!["pair".to_string(), "192.168.1.5:12345".to_string()]
        );
        assert!(args.iter().all(|arg| !arg.contains(&input.code)));
    }
}
