//! Watchpoints for the debugger.
//!
//! A watchpoint suspends execution when a chosen field is read or written.
//! The field is a dotted name such as `com.app.Model.count`, kept exactly as
//! the user typed it: the debugger evaluates that string against the running
//! VM, so normalising it here would break the match.

/// One watchpoint: which field to watch and which events suspend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Watchpoint {
    pub field: String,
    pub access: bool,
    pub modification: bool,
}

/// Parse a `watch` command.
///
/// `watch com.app.Model.count` watches both events; an `access`, `modify` or
/// `modification` word between `watch` and the field narrows it to one.
/// Returns `None` for anything else, including a missing field or extra
/// trailing words, so a typo cannot silently watch the wrong thing.
pub fn parse(text: &str) -> Option<Watchpoint> {
    let text = text.trim();
    let rest = text.strip_prefix("watch")?;
    // `watchfoo` is not a watch command.
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let mut words = rest.split_whitespace();
    let first = words.next()?;
    let (access, modification, field) = match first {
        "access" => (true, false, words.next()?),
        "modify" | "modification" => (false, true, words.next()?),
        _ => (true, true, first),
    };
    // A second field word means the name contains whitespace, which no real
    // field does; reject instead of keeping half of it.
    if words.next().is_some() {
        return None;
    }
    Some(Watchpoint {
        field: field.to_string(),
        access,
        modification,
    })
}

/// Check a watchpoint before it is handed to the debugger.
pub fn validate(watchpoint: &Watchpoint) -> Result<(), String> {
    if !watchpoint.field.contains('.') {
        return Err(format!(
            "field `{}` is not a dotted name",
            watchpoint.field
        ));
    }
    if watchpoint.field.chars().any(char::is_whitespace) {
        return Err(format!(
            "field `{}` contains whitespace",
            watchpoint.field
        ));
    }
    // A watchpoint with no mode would never suspend; that is always a bug.
    if !watchpoint.access && !watchpoint.modification {
        return Err("watchpoint needs access or modification".to_string());
    }
    Ok(())
}

/// Request arguments for the debugger protocol.
pub fn request_args(watchpoint: &Watchpoint) -> Vec<String> {
    vec![
        "field".to_string(),
        watchpoint.field.clone(),
        "access".to_string(),
        watchpoint.access.to_string(),
        "modification".to_string(),
        watchpoint.modification.to_string(),
    ]
}

/// Whether an event on `field` should suspend.
///
/// `modified` is true for a write and false for a read; the watchpoint's mode
/// for that event decides. Field names must match exactly.
pub fn matches(watchpoint: &Watchpoint, field: &str, modified: bool) -> bool {
    watchpoint.field == field
        && if modified {
            watchpoint.modification
        } else {
            watchpoint.access
        }
}

/// One-line description for the watchpoints list.
pub fn summary(watchpoint: &Watchpoint) -> String {
    let mode = match (watchpoint.access, watchpoint.modification) {
        (true, true) => "access+modify",
        (true, false) => "access",
        (false, true) => "modify",
        (false, false) => "none",
    };
    format!("{} [{}]", watchpoint.field, mode)
}

/// Flip the access mode, keeping at least one mode enabled.
pub fn toggle_access(watchpoint: &Watchpoint) -> Watchpoint {
    let mut toggled = watchpoint.clone();
    toggled.access = !toggled.access;
    // Turning off the last mode would make the watchpoint inert; fall back to
    // the other mode instead.
    if !toggled.access && !toggled.modification {
        toggled.modification = true;
    }
    toggled
}

/// Flip the modification mode, keeping at least one mode enabled.
pub fn toggle_modification(watchpoint: &Watchpoint) -> Watchpoint {
    let mut toggled = watchpoint.clone();
    toggled.modification = !toggled.modification;
    if !toggled.modification && !toggled.access {
        toggled.access = true;
    }
    toggled
}

/// Which field event a watchpoint asks the debugger for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchEvent {
    /// The VM read the watched field.
    Access,
    /// The VM wrote the watched field.
    Modification,
}

/// JDWP event kinds for field access and field modification.
const EVENT_FIELD_ACCESS: u8 = 10;
const EVENT_FIELD_MODIFICATION: u8 = 11;

/// JDWP `SuspendPolicy`: suspend every thread in the VM.
const SUSPEND_ALL: u8 = 2;

/// Modifier kinds from the `EventRequest.Set` modifier list.
const MODIFIER_FIELD_ONLY: u8 = 9;
const MODIFIER_INSTANCE_ONLY: u8 = 11;

impl WatchEvent {
    /// The JDWP event kind this event arrives as.
    pub fn kind(self) -> u8 {
        match self {
            WatchEvent::Access => EVENT_FIELD_ACCESS,
            WatchEvent::Modification => EVENT_FIELD_MODIFICATION,
        }
    }

    /// Decode a JDWP event kind, or `None` for any other event.
    pub fn from_kind(kind: u8) -> Option<Self> {
        match kind {
            EVENT_FIELD_ACCESS => Some(WatchEvent::Access),
            EVENT_FIELD_MODIFICATION => Some(WatchEvent::Modification),
            _ => None,
        }
    }

    /// Whether this event is a write (modification) rather than a read.
    pub fn is_modification(self) -> bool {
        self == WatchEvent::Modification
    }
}

/// The debugger-side identity of the watched field.
///
/// `class_id` and `field_id` name the field. `instance_id` narrows the
/// watchpoint to one object, so the same field of another instance does not
/// suspend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FieldTarget {
    pub class_id: u64,
    pub field_id: u64,
    pub instance_id: Option<u64>,
}

/// `EventRequest.Set` payloads for the events `watchpoint` asks for.
///
/// One payload per enabled mode, access before modification, matching the
/// order of [`WatchEvent`]. Validation runs first: an invalid watchpoint or an
/// id size the protocol does not define yields an error and no payload, so a
/// typo cannot install half a watchpoint.
pub fn event_requests(
    watchpoint: &Watchpoint,
    target: &FieldTarget,
    id_size: usize,
) -> Result<Vec<Vec<u8>>, String> {
    validate(watchpoint)?;
    if id_size != 4 && id_size != 8 {
        return Err(format!("unsupported id size {id_size}"));
    }
    let mut requests = Vec::new();
    for event in [WatchEvent::Access, WatchEvent::Modification] {
        if !suspends(watchpoint, event) {
            continue;
        }
        let modifiers = 1 + u32::from(target.instance_id.is_some());
        let mut data = Vec::with_capacity(2 + 4 + 1 + id_size * 2 + 1 + id_size);
        data.push(event.kind());
        data.push(SUSPEND_ALL);
        data.extend_from_slice(&modifiers.to_be_bytes());
        data.push(MODIFIER_FIELD_ONLY);
        push_id(&mut data, target.class_id, id_size);
        push_id(&mut data, target.field_id, id_size);
        if let Some(instance_id) = target.instance_id {
            data.push(MODIFIER_INSTANCE_ONLY);
            push_id(&mut data, instance_id, id_size);
        }
        requests.push(data);
    }
    Ok(requests)
}

/// One decoded field access or modification event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WatchHit {
    pub event: WatchEvent,
    pub thread: u64,
    pub field_id: u64,
    pub object_id: u64,
}

/// Decode the body of a FIELD_ACCESS or FIELD_MODIFICATION event.
///
/// Layout: `threadID`, `location` (`typeTag`, `classID`, `methodID`,
/// `index (8)`), `fieldID`, `objectID`. A modification event then carries the
/// new value, which is not needed to decide suspension and is left unread.
/// Returns `None` for a truncated body or an id size the protocol does not
/// define, so a damaged event cannot be mistaken for a hit.
pub fn parse_hit(event: WatchEvent, payload: &[u8], id_size: usize) -> Option<WatchHit> {
    if id_size != 4 && id_size != 8 {
        return None;
    }
    let mut offset = 0;
    let thread = read_id(payload, &mut offset, id_size)?;
    // location: type tag, class id, method id, index
    read_u1(payload, &mut offset)?;
    read_id(payload, &mut offset, id_size)?;
    read_id(payload, &mut offset, id_size)?;
    read_u64(payload, &mut offset)?;
    let field_id = read_id(payload, &mut offset, id_size)?;
    let object_id = read_id(payload, &mut offset, id_size)?;
    Some(WatchHit {
        event,
        thread,
        field_id,
        object_id,
    })
}

/// Whether the watchpoint asks to suspend for `event`.
pub fn suspends(watchpoint: &Watchpoint, event: WatchEvent) -> bool {
    if event.is_modification() {
        watchpoint.modification
    } else {
        watchpoint.access
    }
}

fn push_id(out: &mut Vec<u8>, value: u64, id_size: usize) {
    match id_size {
        4 => out.extend_from_slice(&(value as u32).to_be_bytes()),
        _ => out.extend_from_slice(&value.to_be_bytes()),
    }
}

fn read_u1(input: &[u8], offset: &mut usize) -> Option<u8> {
    let byte = *input.get(*offset)?;
    *offset += 1;
    Some(byte)
}

fn read_u64(input: &[u8], offset: &mut usize) -> Option<u64> {
    let end = offset.checked_add(8)?;
    let bytes = input.get(*offset..end)?;
    *offset = end;
    Some(u64::from_be_bytes(bytes.try_into().ok()?))
}

fn read_id(input: &[u8], offset: &mut usize, id_size: usize) -> Option<u64> {
    let end = offset.checked_add(id_size)?;
    let bytes = input.get(*offset..end)?;
    *offset = end;
    match id_size {
        4 => Some(u32::from_be_bytes(bytes.try_into().ok()?) as u64),
        8 => Some(u64::from_be_bytes(bytes.try_into().ok()?)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn watchpoint(field: &str, access: bool, modification: bool) -> Watchpoint {
        Watchpoint {
            field: field.to_string(),
            access,
            modification,
        }
    }

    #[test]
    fn parses_default_as_both_modes() {
        assert_eq!(
            parse("watch com.app.Model.count"),
            Some(watchpoint("com.app.Model.count", true, true))
        );
    }

    #[test]
    fn parses_access_only() {
        assert_eq!(
            parse("watch access com.app.Model.count"),
            Some(watchpoint("com.app.Model.count", true, false))
        );
    }

    #[test]
    fn parses_modify_and_modification() {
        let expected = Some(watchpoint("com.app.Model.count", false, true));
        assert_eq!(parse("watch modify com.app.Model.count"), expected);
        assert_eq!(parse("watch modification com.app.Model.count"), expected);
    }

    #[test]
    fn keeps_field_as_written() {
        let parsed = parse("  watch   access   com.app.Model.count  ").unwrap();
        assert_eq!(parsed.field, "com.app.Model.count");
    }

    #[test]
    fn rejects_malformed_commands() {
        assert_eq!(parse(""), None);
        assert_eq!(parse("watch"), None);
        assert_eq!(parse("watch access"), None);
        assert_eq!(parse("watch foo.bar baz.qux"), None);
        assert_eq!(parse("watchfoo com.app.Model.count"), None);
        assert_eq!(parse("break com.app.Model.count"), None);
    }

    #[test]
    fn validates_good_watchpoint() {
        assert_eq!(
            validate(&watchpoint("com.app.Model.count", true, false)),
            Ok(())
        );
    }

    #[test]
    fn rejects_field_without_dot() {
        assert!(validate(&watchpoint("count", true, true)).is_err());
    }

    #[test]
    fn rejects_watchpoint_without_mode() {
        assert!(validate(&watchpoint("com.app.Model.count", false, false)).is_err());
    }

    #[test]
    fn rejects_field_with_whitespace() {
        assert!(validate(&watchpoint("com.app Model.count", true, true)).is_err());
    }

    #[test]
    fn builds_request_args() {
        assert_eq!(
            request_args(&watchpoint("com.app.Model.count", true, false)),
            vec![
                "field",
                "com.app.Model.count",
                "access",
                "true",
                "modification",
                "false",
            ]
        );
    }

    #[test]
    fn matches_access_event() {
        let access = watchpoint("com.app.Model.count", true, false);
        assert!(matches(&access, "com.app.Model.count", false));
        assert!(!matches(&access, "com.app.Model.count", true));
        assert!(!matches(&access, "com.app.Model.other", false));
    }

    #[test]
    fn matches_modification_event() {
        let modify = watchpoint("com.app.Model.count", false, true);
        assert!(matches(&modify, "com.app.Model.count", true));
        assert!(!matches(&modify, "com.app.Model.count", false));
        assert!(!matches(&modify, "com.app.Model.other", true));
    }

    #[test]
    fn summarises_modes() {
        assert_eq!(
            summary(&watchpoint("com.app.Model.count", true, true)),
            "com.app.Model.count [access+modify]"
        );
        assert_eq!(
            summary(&watchpoint("com.app.Model.count", true, false)),
            "com.app.Model.count [access]"
        );
        assert_eq!(
            summary(&watchpoint("com.app.Model.count", false, true)),
            "com.app.Model.count [modify]"
        );
    }

    #[test]
    fn toggles_keep_one_mode() {
        let both = watchpoint("com.app.Model.count", true, true);
        let access_only = toggle_modification(&both);
        assert_eq!(access_only, watchpoint("com.app.Model.count", true, false));

        let modify_only = toggle_access(&both);
        assert_eq!(modify_only, watchpoint("com.app.Model.count", false, true));

        // Flipping the only remaining mode falls back to the other one.
        let still_modify = toggle_access(&access_only);
        assert_eq!(still_modify, watchpoint("com.app.Model.count", false, true));
        let still_access = toggle_modification(&modify_only);
        assert_eq!(still_access, watchpoint("com.app.Model.count", true, false));
    }

    fn target() -> FieldTarget {
        FieldTarget {
            class_id: 0x0102,
            field_id: 0x0304,
            instance_id: None,
        }
    }

    /// Event body as the VM sends it, before any modification value.
    fn hit_payload(id_size: usize, thread: u64, field: u64, object: u64) -> Vec<u8> {
        let mut out = Vec::new();
        push_id(&mut out, thread, id_size);
        out.push(1); // type tag: class
        push_id(&mut out, 0x22, id_size);
        push_id(&mut out, 0x33, id_size);
        out.extend_from_slice(&0x44u64.to_be_bytes());
        push_id(&mut out, field, id_size);
        push_id(&mut out, object, id_size);
        out
    }

    #[test]
    fn event_kinds_match_the_protocol() {
        assert_eq!(WatchEvent::Access.kind(), 10);
        assert_eq!(WatchEvent::Modification.kind(), 11);
        assert_eq!(WatchEvent::from_kind(10), Some(WatchEvent::Access));
        assert_eq!(WatchEvent::from_kind(11), Some(WatchEvent::Modification));
        assert_eq!(WatchEvent::from_kind(2), None);
        assert!(!WatchEvent::Access.is_modification());
        assert!(WatchEvent::Modification.is_modification());
    }

    #[test]
    fn builds_one_request_per_enabled_mode() {
        let both = watchpoint("com.app.Model.count", true, true);
        let requests = event_requests(&both, &target(), 4).unwrap();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0][0], 10);
        assert_eq!(requests[1][0], 11);

        let access = watchpoint("com.app.Model.count", true, false);
        let requests = event_requests(&access, &target(), 4).unwrap();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0][0], 10);

        let modify = watchpoint("com.app.Model.count", false, true);
        let requests = event_requests(&modify, &target(), 4).unwrap();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0][0], 11);
    }

    #[test]
    fn encodes_the_field_only_modifier() {
        let watch = watchpoint("com.app.Model.count", true, false);
        let request = &event_requests(&watch, &target(), 4).unwrap()[0];
        // event kind, suspend policy all
        assert_eq!(&request[..2], &[10, 2]);
        assert_eq!(u32::from_be_bytes(request[2..6].try_into().unwrap()), 1);
        assert_eq!(request[6], 9);
        assert_eq!(&request[7..11], &[0, 0, 1, 2]);
        assert_eq!(&request[11..15], &[0, 0, 3, 4]);
    }

    #[test]
    fn encodes_ids_at_the_negotiated_width() {
        let target = FieldTarget {
            class_id: 0x0102_0304_0506_0708,
            field_id: 0x1112_1314_1516_1718,
            instance_id: None,
        };
        let watch = watchpoint("com.app.Model.count", true, false);
        let request = &event_requests(&watch, &target, 8).unwrap()[0];
        assert_eq!(&request[7..15], &0x0102_0304_0506_0708u64.to_be_bytes());
        assert_eq!(&request[15..23], &0x1112_1314_1516_1718u64.to_be_bytes());
    }

    #[test]
    fn narrows_to_one_instance() {
        let target = FieldTarget {
            class_id: 1,
            field_id: 2,
            instance_id: Some(0x99),
        };
        let watch = watchpoint("com.app.Model.count", true, false);
        let request = &event_requests(&watch, &target, 4).unwrap()[0];
        assert_eq!(u32::from_be_bytes(request[2..6].try_into().unwrap()), 2);
        assert_eq!(request[15], 11);
        assert_eq!(&request[16..20], &[0, 0, 0, 0x99]);
    }

    #[test]
    fn refuses_invalid_watchpoint_or_id_size() {
        let no_mode = watchpoint("com.app.Model.count", false, false);
        assert!(event_requests(&no_mode, &target(), 4)
            .unwrap_err()
            .contains("access or modification"));
        let no_dot = watchpoint("count", true, true);
        assert!(event_requests(&no_dot, &target(), 4).is_err());
        let valid = watchpoint("com.app.Model.count", true, true);
        assert!(event_requests(&valid, &target(), 2)
            .unwrap_err()
            .contains("id size"));
    }

    #[test]
    fn parses_an_access_hit() {
        let payload = hit_payload(4, 7, 9, 11);
        assert_eq!(
            parse_hit(WatchEvent::Access, &payload, 4),
            Some(WatchHit {
                event: WatchEvent::Access,
                thread: 7,
                field_id: 9,
                object_id: 11,
            })
        );
    }

    #[test]
    fn parses_a_modification_hit_with_wide_ids() {
        let payload = hit_payload(8, 0x1_0000_0007, 9, 11);
        let hit = parse_hit(WatchEvent::Modification, &payload, 8).unwrap();
        assert_eq!(hit.thread, 0x1_0000_0007);
        assert_eq!(hit.field_id, 9);
        assert_eq!(hit.object_id, 11);
        assert!(hit.event.is_modification());
    }

    #[test]
    fn rejects_truncated_hits_and_other_id_sizes() {
        let payload = hit_payload(4, 7, 9, 11);
        for cut in 0..payload.len() {
            assert_eq!(
                parse_hit(WatchEvent::Access, &payload[..cut], 4),
                None,
                "cut at {cut}"
            );
        }
        assert_eq!(parse_hit(WatchEvent::Access, &payload, 2), None);
    }

    #[test]
    fn suspends_only_for_enabled_modes() {
        let access = watchpoint("com.app.Model.count", true, false);
        assert!(suspends(&access, WatchEvent::Access));
        assert!(!suspends(&access, WatchEvent::Modification));
        let modify = watchpoint("com.app.Model.count", false, true);
        assert!(!suspends(&modify, WatchEvent::Access));
        assert!(suspends(&modify, WatchEvent::Modification));
    }

    #[test]
    fn request_kind_round_trips_through_the_parser() {
        let both = watchpoint("com.app.Model.count", true, true);
        for request in event_requests(&both, &target(), 4).unwrap() {
            let event = WatchEvent::from_kind(request[0]).unwrap();
            let hit = parse_hit(event, &hit_payload(4, 1, 2, 3), 4).unwrap();
            assert_eq!(hit.event, event);
            assert!(suspends(&both, hit.event));
        }
    }
}
