//! LLDB watchpoint (data breakpoint) parsing and command building.
//!
//! The debugger drives LLDB and reads its plain-text console output. This
//! module turns `watchpoint list` lines and hit notifications into small
//! values the UI can display, and builds the commands that set and delete a
//! watchpoint.
//!
//! Only the standard library is used, so the module compiles standalone.

/// One LLDB watchpoint: where it watches and how often it fired.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Watchpoint {
    /// Watchpoint number as printed by LLDB, used to delete or re-set it.
    pub id: u32,
    /// Watched memory address.
    pub address: u64,
    /// Number of bytes watched, as given to `watchpoint set`.
    pub size: u32,
    /// How many times the watched location was written.
    pub hits: u32,
    /// Whether LLDB currently checks this location.
    pub enabled: bool,
}

/// Parse the output of `watchpoint list`.
///
/// Each line looks like
/// `1: addr = 0x0000abcdef size = 4 state = enabled type = w hits = 2`:
/// field order is free, unknown fields such as `type` are ignored, and a line
/// without a usable id or address is skipped. When the same id appears twice
/// the last line wins, because LLDB repeats an id after a watchpoint is re-set
/// and the later line is the current state. The result is sorted by id.
pub fn parse(text: &str) -> Vec<Watchpoint> {
    let mut watchpoints: Vec<Watchpoint> = Vec::new();
    for line in text.lines() {
        let watchpoint = match parse_line(line) {
            Some(watchpoint) => watchpoint,
            None => continue,
        };
        match watchpoints
            .iter_mut()
            .find(|existing| existing.id == watchpoint.id)
        {
            Some(existing) => *existing = watchpoint,
            None => watchpoints.push(watchpoint),
        }
    }
    watchpoints.sort_by_key(|watchpoint| watchpoint.id);
    watchpoints
}

/// Parse one `watchpoint list` line, or return `None` for anything else.
fn parse_line(line: &str) -> Option<Watchpoint> {
    let (id, rest) = line.split_once(':')?;
    let id: u32 = id.trim().parse().ok()?;
    let mut address = None;
    let mut size = 0;
    let mut hits = 0;
    let mut enabled = true;
    let mut words = rest.split_whitespace();
    while let Some(key) = words.next() {
        // LLDB prints `key = value` triples; a malformed pair is skipped
        // instead of treating the next token as a value.
        if words.next() != Some("=") {
            continue;
        }
        let value = match words.next() {
            Some(value) => value,
            None => break,
        };
        match key {
            "addr" => address = parse_address(value),
            "size" => size = value.parse().unwrap_or(0),
            "state" => enabled = value != "disabled",
            "hits" => hits = value.parse().unwrap_or(0),
            // `type = w` and any field LLDB adds later do not affect us.
            _ => {}
        }
    }
    Some(Watchpoint {
        id,
        // A line without an address cannot identify a memory location.
        address: address?,
        size,
        hits,
        enabled,
    })
}

/// Parse an address as printed by LLDB.
///
/// LLDB normally prints hex with a `0x` prefix; a bare number is accepted as
/// decimal so hand-written output and tests read naturally.
fn parse_address(text: &str) -> Option<u64> {
    let text = text.trim();
    match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        Some(hex) => u64::from_str_radix(hex, 16).ok(),
        None => text.parse().ok(),
    }
}

/// Build the command that watches `size` bytes at `address`.
pub fn set_command(address: u64, size: u32) -> String {
    format!("watchpoint set expression -s {} -- 0x{:x}", size, address)
}

/// Parse a hit notification.
///
/// `Watchpoint 1 hit: old value: 0 new value: 5 at address 0x7ffd1234`
/// yields the watchpoint id and the address that was written. Other
/// watchpoint messages, such as a deletion notice, yield `None`.
pub fn parse_hit(text: &str) -> Option<(u32, u64)> {
    let rest = text.trim().strip_prefix("Watchpoint ")?;
    let (id, rest) = rest.split_once(' ')?;
    let id: u32 = id.parse().ok()?;
    // Only a hit line carries values and an address.
    if !rest.starts_with("hit") {
        return None;
    }
    // The address is the last clause, so split from the right in case an old
    // or new value ever contains the same words.
    let address = rest.rsplit_once(" at address ")?.1.trim();
    Some((id, parse_address(address)?))
}

/// Build the command that removes watchpoint `id`.
pub fn delete_command(id: u32) -> String {
    format!("watchpoint delete {}", id)
}

/// One-line overview of a watchpoint list.
pub fn summary(watchpoints: &[Watchpoint]) -> String {
    let enabled = watchpoints
        .iter()
        .filter(|watchpoint| watchpoint.enabled)
        .count();
    let hits: u32 = watchpoints.iter().map(|watchpoint| watchpoint.hits).sum();
    format!(
        "{} watchpoint(s), {} enabled, {} hit(s)",
        watchpoints.len(),
        enabled,
        hits
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = "\
1: addr = 0x0000abcdef size = 4 state = enabled type = w hits = 2
2: addr = 0x0000123456 size = 8 state = disabled type = w hits = 0
";

    fn watchpoint(id: u32, enabled: bool, hits: u32) -> Watchpoint {
        Watchpoint {
            id,
            address: 0x1000 + u64::from(id),
            size: 4,
            hits,
            enabled,
        }
    }

    #[test]
    fn parses_two_lines() {
        let watchpoints = parse(LIST);
        assert_eq!(watchpoints.len(), 2);
        assert_eq!(watchpoints[0].id, 1);
        assert_eq!(watchpoints[0].address, 0xabcdef);
        assert_eq!(watchpoints[0].size, 4);
        assert_eq!(watchpoints[0].hits, 2);
        assert!(watchpoints[0].enabled);
        assert_eq!(watchpoints[1].id, 2);
        assert_eq!(watchpoints[1].address, 0x123456);
        assert_eq!(watchpoints[1].size, 8);
    }

    #[test]
    fn field_order_is_free() {
        let watchpoints = parse("7: hits = 3 state = enabled size = 2 addr = 0x1000 type = w");
        assert_eq!(watchpoints.len(), 1);
        assert_eq!(watchpoints[0].id, 7);
        assert_eq!(watchpoints[0].address, 0x1000);
        assert_eq!(watchpoints[0].size, 2);
        assert_eq!(watchpoints[0].hits, 3);
        assert!(watchpoints[0].enabled);
    }

    #[test]
    fn disabled_state_is_parsed() {
        let watchpoints = parse(LIST);
        assert!(!watchpoints[1].enabled);
    }

    #[test]
    fn duplicate_id_keeps_last() {
        let watchpoints = parse(
            "1: addr = 0x10 size = 4 state = enabled hits = 0\n\
             1: addr = 0x20 size = 4 state = disabled hits = 1\n",
        );
        assert_eq!(watchpoints.len(), 1);
        assert_eq!(watchpoints[0].address, 0x20);
        assert!(!watchpoints[0].enabled);
        assert_eq!(watchpoints[0].hits, 1);
    }

    #[test]
    fn result_is_sorted_by_id() {
        let watchpoints = parse(
            "3: addr = 0x30 size = 4 state = enabled hits = 0\n\
             1: addr = 0x10 size = 4 state = enabled hits = 0\n",
        );
        let ids: Vec<u32> = watchpoints.iter().map(|watchpoint| watchpoint.id).collect();
        assert_eq!(ids, vec![1, 3]);
    }

    #[test]
    fn set_command_formats_address_and_size() {
        assert_eq!(
            set_command(0xabcdef, 4),
            "watchpoint set expression -s 4 -- 0xabcdef"
        );
    }

    #[test]
    fn parses_hit_notification() {
        assert_eq!(
            parse_hit("Watchpoint 1 hit: old value: 0 new value: 5 at address 0x7ffd1234"),
            Some((1, 0x7ffd1234))
        );
    }

    #[test]
    fn non_hit_lines_are_ignored() {
        assert_eq!(parse_hit("Watchpoint 1 deleted"), None);
        assert_eq!(parse_hit("Process 1234 stopped"), None);
        assert_eq!(parse_hit(""), None);
    }

    #[test]
    fn delete_command_uses_id() {
        assert_eq!(delete_command(12), "watchpoint delete 12");
    }

    #[test]
    fn summary_counts_enabled_and_hits() {
        let watchpoints = parse(LIST);
        assert_eq!(
            summary(&watchpoints),
            "2 watchpoint(s), 1 enabled, 2 hit(s)"
        );
    }

    #[test]
    fn summary_matches_example() {
        let watchpoints = vec![
            watchpoint(1, true, 2),
            watchpoint(2, true, 3),
            watchpoint(3, false, 0),
        ];
        assert_eq!(
            summary(&watchpoints),
            "3 watchpoint(s), 2 enabled, 5 hit(s)"
        );
    }

    #[test]
    fn empty_input() {
        assert!(parse("").is_empty());
        assert_eq!(summary(&[]), "0 watchpoint(s), 0 enabled, 0 hit(s)");
    }
}
