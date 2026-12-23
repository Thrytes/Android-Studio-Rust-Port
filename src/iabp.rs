//! Instruction-address breakpoints.
//!
//! An instruction breakpoint targets one exact address inside a loaded
//! library. Because shared libraries are relocated at load time, the useful
//! form is `module + offset`: the offset is stable across runs while the final
//! address is `base + offset`, where `base` is where the loader mapped the
//! module. A fully resolved address can also be given directly, which is handy
//! when pasting a value from a crash log.
//!
//! The text format is one breakpoint per line:
//!
//! ```text
//! libfoo.so+0x1234
//! 0x7f8abc1234 libfoo.so
//! ```
//!
//! Parsed breakpoints are sorted by module then offset so lists are stable and
//! easy to diff between sessions.

/// One instruction breakpoint.
///
/// `address` is 0 when the breakpoint was given as `module+offset`; `offset`
/// is 0 when only an absolute `address` was given. Keeping both fields lets
/// [`resolve`] handle either form without re-parsing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Breakpoint {
    pub address: u64,
    pub module: String,
    pub offset: u64,
}

/// Parse instruction breakpoints, one per line.
///
/// Accepts `module+offset` and `address module` lines. Blank lines and lines
/// that do not match either form are skipped: a debugger list must not gain a
/// bogus breakpoint because of a stray comment or typo.
pub fn parse(text: &str) -> Vec<Breakpoint> {
    let mut breakpoints: Vec<Breakpoint> = text.lines().filter_map(parse_line).collect();
    // Sort by module then offset: the module is the identity users scan for,
    // and offset is the only stable position within it.
    breakpoints.sort_by(|a, b| a.module.cmp(&b.module).then(a.offset.cmp(&b.offset)));
    breakpoints
}

/// One line of the breakpoint text format, or `None` if it is not one.
fn parse_line(line: &str) -> Option<Breakpoint> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    // `address module` form: the address comes first, the module second.
    if let Some((first, rest)) = line.split_once(char::is_whitespace) {
        let rest = rest.trim();
        if let Some(address) = parse_address(first) {
            if !rest.is_empty() {
                return Some(Breakpoint {
                    address,
                    module: rest.to_string(),
                    offset: 0,
                });
            }
        }
    }
    // `module+offset` form. rsplit_once keeps modules that contain `+` intact.
    let (module, offset) = line.rsplit_once('+')?;
    let module = module.trim();
    if module.is_empty() {
        return None;
    }
    let offset = parse_address(offset.trim())?;
    Some(Breakpoint {
        address: 0,
        module: module.to_string(),
        offset,
    })
}

/// Parse a number written as `0x` hex or plain decimal.
///
/// Returns `None` for empty or malformed text so callers can skip a bad line
/// instead of silently treating it as address 0.
pub fn parse_address(text: &str) -> Option<u64> {
    let text = text.trim();
    if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16).ok()
    } else {
        text.parse::<u64>().ok()
    }
}

/// Final runtime address of `breakpoint` given the module's load `base`.
///
/// An explicit address wins: it was already relocated by the source that
/// produced it, so adding a base again would point at the wrong instruction.
pub fn resolve(breakpoint: &Breakpoint, base: u64) -> u64 {
    if breakpoint.address != 0 {
        breakpoint.address
    } else {
        base.wrapping_add(breakpoint.offset)
    }
}

/// Debugger command that sets the breakpoint, e.g.
/// `breakpoint set -s libfoo.so -o 0x1234`.
pub fn command(module: &str, offset: u64) -> String {
    format!("breakpoint set -s {module} -o 0x{offset:x}")
}

/// True when the debugger stopped at the address the breakpoint expected.
///
/// The debugger may report a nearby address (for example after a step), so
/// callers use this to decide whether the stop belongs to this breakpoint.
pub fn verify(address: u64, expected: u64) -> bool {
    address == expected
}

/// One-line count and list, e.g.
/// `2 breakpoint(s): libfoo.so+0x1234, libbar.so+0x10`.
pub fn summary(breakpoints: &[Breakpoint]) -> String {
    if breakpoints.is_empty() {
        // Nothing to list: a dangling colon would only look like a bug.
        return "0 breakpoint(s)".to_string();
    }
    let listed: Vec<String> = breakpoints
        .iter()
        .map(|breakpoint| format!("{}+0x{:x}", breakpoint.module, breakpoint.offset))
        .collect();
    format!("{} breakpoint(s): {}", breakpoints.len(), listed.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bp(module: &str, offset: u64) -> Breakpoint {
        Breakpoint {
            address: 0,
            module: module.to_string(),
            offset,
        }
    }

    #[test]
    fn parse_offset_form() {
        assert_eq!(parse("libfoo.so+0x1234"), vec![bp("libfoo.so", 0x1234)]);
    }

    #[test]
    fn parse_address_form() {
        assert_eq!(
            parse("0x7f8abc1234 libfoo.so"),
            vec![Breakpoint {
                address: 0x7f8abc1234,
                module: "libfoo.so".to_string(),
                offset: 0,
            }]
        );
    }

    #[test]
    fn parse_sorts_by_module_then_offset() {
        let parsed = parse("zeta.so+0x20\nalpha.so+0x30\nalpha.so+0x10");
        assert_eq!(
            parsed,
            vec![
                bp("alpha.so", 0x10),
                bp("alpha.so", 0x30),
                bp("zeta.so", 0x20)
            ]
        );
    }

    #[test]
    fn parse_address_hex_decimal_and_none() {
        assert_eq!(parse_address("0x1234"), Some(0x1234));
        assert_eq!(parse_address("0XFF"), Some(0xff));
        assert_eq!(parse_address("4660"), Some(4660));
        assert_eq!(parse_address(""), None);
        assert_eq!(parse_address("0xzz"), None);
        assert_eq!(parse_address("nope"), None);
    }

    #[test]
    fn resolve_with_base() {
        assert_eq!(
            resolve(&bp("libfoo.so", 0x1234), 0x7f00000000),
            0x7f00001234
        );
    }

    #[test]
    fn resolve_explicit_address_ignores_base() {
        let explicit = Breakpoint {
            address: 0x7f8abc1234,
            module: "libfoo.so".to_string(),
            offset: 0x10,
        };
        assert_eq!(resolve(&explicit, 0x1000), 0x7f8abc1234);
    }

    #[test]
    fn command_text() {
        assert_eq!(
            command("libfoo.so", 0x1234),
            "breakpoint set -s libfoo.so -o 0x1234"
        );
    }

    #[test]
    fn verify_matches_exact_address() {
        assert!(verify(0x1234, 0x1234));
        assert!(!verify(0x1234, 0x1235));
    }

    #[test]
    fn summary_lists_entries() {
        let breakpoints = vec![bp("libfoo.so", 0x1234), bp("libbar.so", 0x10)];
        assert_eq!(
            summary(&breakpoints),
            "2 breakpoint(s): libfoo.so+0x1234, libbar.so+0x10"
        );
    }

    #[test]
    fn empty_input() {
        assert!(parse("").is_empty());
        assert_eq!(summary(&[]), "0 breakpoint(s)");
    }
}
