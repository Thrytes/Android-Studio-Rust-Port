//! CPU registers of a stopped native thread.
//!
//! `lldb register read` prints `name = value` pairs, often several per line.
//! The debugger panel needs a flat, stable list, so this module parses that
//! text, orders registers the way the native debugger shows them, and offers
//! lookup, editing, diffing and a one-line summary. Everything is plain text
//! handling, which keeps it testable without a live LLDB session.

use std::cmp::Ordering;
use std::collections::BTreeMap;

/// One register and its current value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Register {
    pub name: String,
    pub value: u64,
}

/// Parse LLDB `register read` output.
///
/// Every `name = value` pair is accepted, including several pairs on one line
/// and both `x0 = 0x1` and `x0=0x1`. A repeated name keeps its last value: the
/// later dump is the fresher one. The result uses the debugger's order -
/// `x0`..`x30`, `sp`, `pc`, `lr`, then any other register alphabetically.
pub fn parse(text: &str) -> Vec<Register> {
    // Inserting into a map is also the dedupe step: a later pair overwrites an
    // earlier one with the same name.
    let mut by_name = BTreeMap::new();
    for line in text.lines() {
        for (name, value) in line_pairs(line) {
            by_name.insert(name, value);
        }
    }

    let mut registers: Vec<Register> = by_name
        .into_iter()
        .map(|(name, value)| Register { name, value })
        .collect();
    sort_registers(&mut registers);
    registers
}

/// Value of `name`, or `None` when the register is not in the list.
pub fn get(registers: &[Register], name: &str) -> Option<u64> {
    registers
        .iter()
        .find(|register| register.name == name)
        .map(|register| register.value)
}

/// Replace `name` with `value`, or append it when absent.
///
/// The result is sorted again because a new register can belong in the middle
/// of the list (`sp` sits between `x30` and `pc`).
pub fn set(registers: &[Register], name: &str, value: u64) -> Vec<Register> {
    let mut updated = registers.to_vec();
    match updated.iter_mut().find(|register| register.name == name) {
        Some(register) => register.value = value,
        None => updated.push(Register {
            name: name.to_string(),
            value,
        }),
    }
    sort_registers(&mut updated);
    updated
}

/// Program counter, if the stopped thread reported one.
pub fn pc(registers: &[Register]) -> Option<u64> {
    get(registers, "pc")
}

/// One line per changed, added or removed register, in register order.
///
/// Changed values use `name: old -> new`; a missing side is spelled out as
/// `removed` or `added` so the line cannot be mistaken for a real value.
pub fn diff(a: &[Register], b: &[Register]) -> Vec<String> {
    // Collect each name once, then sort with the same order as the panel.
    let mut names: Vec<&str> = a
        .iter()
        .chain(b.iter())
        .map(|register| register.name.as_str())
        .collect();
    names.sort_by(|left, right| compare_names(left, right));
    names.dedup();

    let mut lines = Vec::new();
    for name in names {
        match (get(a, name), get(b, name)) {
            (Some(old), Some(new)) if old != new => {
                lines.push(format!("{name}: 0x{old:x} -> 0x{new:x}"));
            }
            (Some(old), None) => lines.push(format!("{name}: 0x{old:x} -> removed")),
            (None, Some(new)) => lines.push(format!("{name}: added -> 0x{new:x}")),
            // Unchanged, and the impossible both-missing case.
            _ => {}
        }
    }
    lines
}

/// One-line count with the program counter when it is available:
/// `33 register(s), pc 0x7fa0a2b3`.
pub fn summary(registers: &[Register]) -> String {
    let mut text = format!("{} register(s)", registers.len());
    if let Some(pc) = pc(registers) {
        text.push_str(&format!(", pc 0x{pc:x}"));
    }
    text
}

/// Rank of a register in the debugger's preferred order.
///
/// Only the well-known names get a rank; everything else falls back to
/// alphabetical order after them.
fn known_rank(name: &str) -> Option<usize> {
    if let Some(index) = name.strip_prefix('x') {
        if let Ok(index) = index.parse::<usize>() {
            if index <= 30 {
                return Some(index);
            }
        }
    }
    match name {
        "sp" => Some(31),
        "pc" => Some(32),
        "lr" => Some(33),
        _ => None,
    }
}

fn compare_names(left: &str, right: &str) -> Ordering {
    match (known_rank(left), known_rank(right)) {
        (Some(left), Some(right)) => left.cmp(&right),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => left.cmp(right),
    }
}

fn sort_registers(registers: &mut [Register]) {
    registers.sort_by(|left, right| compare_names(&left.name, &right.name));
}

/// Extract every `name = value` pair from one line.
fn line_pairs(line: &str) -> Vec<(String, u64)> {
    let tokens: Vec<&str> = line.split_whitespace().collect();
    let mut pairs = Vec::new();
    let mut index = 0;

    while index < tokens.len() {
        let token = tokens[index];
        if let Some((name, value)) = token.split_once('=') {
            // `x0=` leaves the value in the next token; `x0=0x1` has it here.
            let (value, consumed) = if value.is_empty() {
                (tokens.get(index + 1).copied(), 2)
            } else {
                (Some(value), 1)
            };
            if !name.is_empty() {
                if let Some(value) = value.and_then(parse_value) {
                    pairs.push((name.to_string(), value));
                }
            }
            index += consumed;
        } else if tokens.get(index + 1).copied() == Some("=") {
            if let Some(value) = tokens.get(index + 2).and_then(|text| parse_value(text)) {
                pairs.push((token.to_string(), value));
            }
            index += 3;
        } else {
            index += 1;
        }
    }
    pairs
}

/// Parse an LLDB register value.
///
/// LLDB normally prints `0x`-prefixed hex; a plain decimal value is accepted
/// too because it is unambiguous. A trailing column separator is dropped.
fn parse_value(text: &str) -> Option<u64> {
    let text = text
        .trim()
        .trim_end_matches(|character| character == ',' || character == ';');
    match text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))
    {
        Some(digits) if !digits.is_empty() => u64::from_str_radix(digits, 16).ok(),
        Some(_) => None,
        None => text.parse::<u64>().ok(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn register(name: &str, value: u64) -> Register {
        Register {
            name: name.to_string(),
            value,
        }
    }

    #[test]
    fn parses_two_registers() {
        let registers = parse("x0 = 0x0000000000000001\nx1 = 0x0000000000000002");
        assert_eq!(registers, vec![register("x0", 1), register("x1", 2)]);
    }

    #[test]
    fn parses_multiple_columns_on_one_line() {
        let registers = parse("x0 = 0x1   x1 = 0x2\nsp = 0x7ffd1234 pc = 0x1000");
        assert_eq!(
            registers,
            vec![
                register("x0", 1),
                register("x1", 2),
                register("sp", 0x7ffd1234),
                register("pc", 0x1000),
            ]
        );
    }

    #[test]
    fn duplicate_names_keep_the_last_value() {
        let registers = parse("x0 = 0x1 x0 = 0x2");
        assert_eq!(registers, vec![register("x0", 2)]);
    }

    #[test]
    fn known_registers_come_first_in_debugger_order() {
        let registers = parse(
            "zz = 0x9\nlr = 0x4\npc = 0x3\nsp = 0x2\nx30 = 0x1\nx2 = 0x8\nx0 = 0x7\naa = 0x6",
        );
        let names: Vec<&str> = registers
            .iter()
            .map(|register| register.name.as_str())
            .collect();
        assert_eq!(
            names,
            vec!["x0", "x2", "x30", "sp", "pc", "lr", "aa", "zz"]
        );
    }

    #[test]
    fn get_finds_a_register_or_returns_none() {
        let registers = parse("x0 = 0x2a pc = 0x1000");
        assert_eq!(get(&registers, "x0"), Some(0x2a));
        assert_eq!(get(&registers, "missing"), None);
    }

    #[test]
    fn set_replaces_an_existing_register() {
        let registers = parse("x0 = 0x1 pc = 0x2");
        let updated = set(&registers, "x0", 0xa);
        assert_eq!(get(&updated, "x0"), Some(0xa));
        assert_eq!(get(&updated, "pc"), Some(0x2));
    }

    #[test]
    fn set_appends_and_resorts_a_new_register() {
        let registers = parse("x0 = 0x1 pc = 0x2");
        let updated = set(&registers, "sp", 0x3);
        let names: Vec<&str> = updated
            .iter()
            .map(|register| register.name.as_str())
            .collect();
        assert_eq!(names, vec!["x0", "sp", "pc"]);
        assert_eq!(get(&updated, "sp"), Some(0x3));
    }

    #[test]
    fn pc_returns_the_program_counter() {
        assert_eq!(pc(&parse("pc = 0x7fa0a2b3")), Some(0x7fa0a2b3));
        assert_eq!(pc(&parse("x0 = 0x1")), None);
    }

    #[test]
    fn diff_reports_changed_and_removed_registers() {
        let before = parse("x1 = 0x1 x2 = 0x2 x3 = 0x3");
        let after = parse("x1 = 0x2 x2 = 0x2");
        assert_eq!(
            diff(&before, &after),
            vec!["x1: 0x1 -> 0x2", "x3: 0x3 -> removed"]
        );
    }

    #[test]
    fn diff_reports_added_registers() {
        let before = parse("x1 = 0x1");
        let after = parse("x1 = 0x1 x4 = 0x4");
        assert_eq!(diff(&before, &after), vec!["x4: added -> 0x4"]);
    }

    #[test]
    fn summary_includes_the_count_and_pc() {
        let registers = parse("x0 = 0x1 pc = 0x7fa0a2b3");
        assert_eq!(summary(&registers), "2 register(s), pc 0x7fa0a2b3");
    }

    #[test]
    fn empty_input_has_no_registers() {
        let registers = parse("");
        assert!(registers.is_empty());
        assert_eq!(get(&registers, "pc"), None);
        assert_eq!(pc(&registers), None);
        assert!(diff(&registers, &[]).is_empty());
        assert_eq!(summary(&registers), "0 register(s)");
    }
}
