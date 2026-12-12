//! Remote device streaming: reserve and release a hosted device through a
//! supported provider and account.
//!
//! A hosted device is addressed by an opaque id, not by USB or a local
//! emulator port. Everything here is pure string handling so the workflow can
//! be tested without an account: validation, deterministic ids, listing
//! parsing and the adb commands the IDE shows to the user.

/// A device reserved from a hosting provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteDevice {
    pub id: String,
    pub model: String,
    pub provider: String,
    pub state: String,
}

/// Providers this build knows how to talk to.
///
/// Kept as one list so validation, the picker and error messages cannot drift.
const PROVIDERS: &[&str] = &["firebase", "awt"];

pub fn providers() -> &'static [&'static str] {
    PROVIDERS
}

/// Check a reservation request before it reaches a provider.
///
/// `ticket` is the account credential; a blank ticket means the user is not
/// signed in, so it is rejected here instead of failing remotely.
pub fn validate(provider: &str, model: &str, ticket: &str) -> Result<(), String> {
    if !providers().contains(&provider) {
        return Err(format!("unknown provider: {provider}"));
    }
    if model.trim().is_empty() {
        return Err("model is empty".to_string());
    }
    if ticket.trim().is_empty() {
        return Err("ticket is empty".to_string());
    }
    Ok(())
}

/// Reserve a hosted device.
///
/// The id is derived from the request instead of a random number: the same
/// provider, model and ticket always produce the same id, so a retried
/// reservation is recognisable and a listing can be matched back to it.
pub fn reserve(provider: &str, model: &str, ticket: &str) -> Result<RemoteDevice, String> {
    validate(provider, model, ticket)?;
    Ok(RemoteDevice {
        id: format!("{provider}-{}-{}", slug(model), ticket_tag(ticket)),
        model: model.trim().to_string(),
        provider: provider.to_string(),
        state: "reserved".to_string(),
    })
}

/// Parse a provider listing: one `id|model|provider|state` device per line.
///
/// Headers, separator rows, blanks and malformed lines are skipped, because
/// listings are produced by remote services and must never make the IDE
/// crash or show a half-filled device.
pub fn parse_listing(text: &str) -> Vec<RemoteDevice> {
    let mut devices = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let fields: Vec<&str> = line.split('|').map(str::trim).collect();
        if fields.len() != 4 {
            continue;
        }
        let (id, model, provider, state) = (fields[0], fields[1], fields[2], fields[3]);
        if id.is_empty() || model.is_empty() || provider.is_empty() || state.is_empty() {
            continue;
        }
        // The header row repeats the column names; a dashed row is a visual
        // separator. Neither is a device.
        if id.eq_ignore_ascii_case("id") || id.chars().all(|c| c == '-') {
            continue;
        }
        devices.push(RemoteDevice {
            id: id.to_string(),
            model: model.to_string(),
            provider: provider.to_string(),
            state: state.to_string(),
        });
    }
    devices
}

/// Command that gives a reserved device back to the provider.
pub fn release_command(device: &RemoteDevice) -> String {
    format!("release {} --provider {}", device.id, device.provider)
}

/// Instructions for attaching adb to a reserved device.
///
/// The provider terminates the connection, so the device id is the whole
/// address the user needs; there is no local port to discover.
pub fn connect_hint(device: &RemoteDevice) -> String {
    format!(
        "adb connect {}\n{} forwards the device port, so no local USB connection is needed.",
        device.id, device.provider
    )
}

/// Whether the user still has to sign in before reserving anything.
pub fn account_required(ticket: &str) -> bool {
    ticket.trim().is_empty()
}

/// One-line label for a device row.
pub fn display(device: &RemoteDevice) -> String {
    format!("{} ({}) {}", device.model, device.provider, device.state)
}

/// Lowercase file-safe form of a model name: runs of anything that is not
/// ASCII alphanumeric collapse to a single dash.
fn slug(model: &str) -> String {
    let mut out = String::new();
    for c in model.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    // A model made only of separators would otherwise leave a dangling dash
    // in the id; keep the id shape stable instead.
    if out.is_empty() {
        out.push_str("device");
    }
    out
}

/// 64-bit FNV-1a over the bytes of `text`.
///
/// FNV is used because it is a few lines of std-only code with no state and no
/// random seed; the id only has to be stable and collision-resistant enough
/// for display, not a security token.
fn fnv1a(text: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// First six hex digits of the ticket hash, the short tag in a device id.
fn ticket_tag(ticket: &str) -> String {
    // The full 64-bit hash is always 16 hex digits, so slicing six is safe;
    // padding keeps the tag stable when the hash has leading zeroes.
    let hex = format!("{:016x}", fnv1a(ticket));
    hex[..6].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device() -> RemoteDevice {
        RemoteDevice {
            id: "firebase-pixel-7-a1b2c3".to_string(),
            model: "Pixel 7".to_string(),
            provider: "firebase".to_string(),
            state: "reserved".to_string(),
        }
    }

    #[test]
    fn validate_rejects_unknown_provider() {
        assert!(validate("nope", "Pixel 7", "ticket").is_err());
        assert!(validate("firebase", "Pixel 7", "ticket").is_ok());
        assert!(validate("awt", "Pixel 7", "ticket").is_ok());
    }

    #[test]
    fn validate_rejects_empty_model() {
        assert!(validate("firebase", "", "ticket").is_err());
        assert!(validate("firebase", "   ", "ticket").is_err());
    }

    #[test]
    fn validate_rejects_empty_ticket() {
        assert!(validate("firebase", "Pixel 7", "").is_err());
        assert!(validate("firebase", "Pixel 7", "  ").is_err());
    }

    #[test]
    fn reserve_is_deterministic() {
        let first = reserve("firebase", "Pixel 7", "ticket-123").unwrap();
        let second = reserve("firebase", "Pixel 7", "ticket-123").unwrap();
        assert_eq!(first, second);
        assert!(first.id.starts_with("firebase-pixel-7-"));
        let tag = first.id.rsplit('-').next().unwrap();
        assert_eq!(tag.len(), 6);
        assert!(tag.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(first.state, "reserved");
        // Different tickets must not collapse onto the same tag.
        let other = reserve("firebase", "Pixel 7", "ticket-456").unwrap();
        assert_ne!(first.id, other.id);
    }

    #[test]
    fn reserve_id_differs_per_provider() {
        let firebase = reserve("firebase", "Pixel 7", "ticket-123").unwrap();
        let awt = reserve("awt", "Pixel 7", "ticket-123").unwrap();
        assert_ne!(firebase.id, awt.id);
        assert!(firebase.id.starts_with("firebase-"));
        assert!(awt.id.starts_with("awt-"));
    }

    #[test]
    fn fnv_matches_known_vectors() {
        assert_eq!(fnv1a(""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a("a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(fnv1a("foobar"), 0x8594_4171_f739_67e8);
    }

    #[test]
    fn parse_listing_skips_headers_and_blanks() {
        let text = "\
id|model|provider|state
---|---|---|---
firebase-pixel-7-a1b2c3|Pixel 7|firebase|reserved

awt-pixel-8-d4e5f6 | Pixel 8 | awt | in use
broken line without pipes
only|three|fields";
        let devices = parse_listing(text);
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0], device());
        assert_eq!(devices[1].id, "awt-pixel-8-d4e5f6");
        assert_eq!(devices[1].model, "Pixel 8");
        assert_eq!(devices[1].provider, "awt");
        assert_eq!(devices[1].state, "in use");
    }

    #[test]
    fn parse_listing_empty_text_has_no_devices() {
        assert!(parse_listing("").is_empty());
        assert!(parse_listing("id|model|provider|state").is_empty());
    }

    #[test]
    fn release_command_names_device_and_provider() {
        assert_eq!(
            release_command(&device()),
            "release firebase-pixel-7-a1b2c3 --provider firebase"
        );
    }

    #[test]
    fn connect_hint_uses_adb_and_mentions_forwarding() {
        let hint = connect_hint(&device());
        assert!(hint.starts_with("adb connect firebase-pixel-7-a1b2c3"));
        assert!(hint.contains("firebase"));
        assert!(hint.contains("forwards"));
    }

    #[test]
    fn account_required_only_when_ticket_is_blank() {
        assert!(account_required(""));
        assert!(account_required("   "));
        assert!(!account_required("ticket-123"));
    }

    #[test]
    fn display_is_model_provider_state() {
        assert_eq!(display(&device()), "Pixel 7 (firebase) reserved");
    }
}
