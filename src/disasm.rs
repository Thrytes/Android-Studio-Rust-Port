//! Disassembly view: inspect instructions around the current program counter
//! when source is unavailable.
//!
//! Debuggers regularly stop in code that has no matching source file: stripped
//! platform libraries, JIT output, native frames. Android Studio then falls
//! back to a disassembly listing. This module is the pure model half of that
//! view: parse a listing, locate the instruction at the PC, and take the window
//! the pane displays.

/// One decoded instruction from a disassembly listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instruction {
    pub address: u64,
    pub bytes: String,
    pub mnemonic: String,
    pub operands: String,
    pub symbol: Option<String>,
}

/// Parse a hexadecimal address, with or without a `0x` prefix.
///
/// Listings print addresses bare (`7fa0a2b3`) while users paste them with the
/// usual prefix (`0x7fa0a2b3`), so both forms are accepted.
pub fn parse_address(text: &str) -> Option<u64> {
    let text = text.trim();
    let digits = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))
        .unwrap_or(text);
    // Validate explicitly: `from_str_radix` would also accept a leading `+`
    // and would silently stop at nothing else, but "not hex" should mean the
    // whole token is rejected.
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    u64::from_str_radix(digits, 16).ok()
}

/// Parse a disassembly listing, keeping only well-formed lines.
///
/// Expected line shape:
/// `7fa0a2b3: f9400c00 ldr x0, [x1, #24] ; foo+12`
///
/// The result is sorted by address because every lookup in this module walks
/// the listing in address order.
pub fn parse(text: &str) -> Vec<Instruction> {
    let mut instructions: Vec<Instruction> = text.lines().filter_map(parse_line).collect();
    // Stable sort: two lines for the same address keep their listing order.
    instructions.sort_by_key(|instruction| instruction.address);
    instructions
}

/// Parse one listing line, or `None` when it is not a usable instruction.
fn parse_line(line: &str) -> Option<Instruction> {
    let (address_text, rest) = line.split_once(':')?;
    let address = parse_address(address_text)?;
    // The symbol comment may contain anything, so cut it off before
    // tokenizing the instruction itself.
    let (instruction_text, symbol_text) = match rest.split_once(';') {
        Some((instruction, symbol)) => (instruction, Some(symbol)),
        None => (rest, None),
    };
    let mut tokens = instruction_text.split_whitespace();
    let bytes = tokens.next()?;
    // Encoded instructions are printed as whole bytes, so the token must be
    // hex of even length. This keeps a bare mnemonic from being mistaken for
    // the byte column on a truncated line.
    if bytes.is_empty()
        || bytes.len() % 2 != 0
        || !bytes.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return None;
    }
    let mnemonic = tokens.next()?;
    let operands = tokens.collect::<Vec<_>>().join(" ");
    Some(Instruction {
        address,
        bytes: bytes.to_string(),
        mnemonic: mnemonic.to_string(),
        operands,
        symbol: symbol_text.and_then(strip_offset),
    })
}

/// `foo+12` becomes `foo`; a plain symbol is already the answer.
fn strip_offset(symbol: &str) -> Option<String> {
    let symbol = symbol.trim();
    if symbol.is_empty() {
        return None;
    }
    let name = match symbol.rfind(['+', '-']) {
        Some(index) if is_offset(symbol[index + 1..].trim()) => symbol[..index].trim_end(),
        _ => symbol,
    };
    // An offset with no name (`+12`) is not a symbol.
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

/// Whether `text` is a numeric offset such as `12` or `0x12`.
fn is_offset(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() || byte == b'x' || byte == b'X')
}

/// The instruction containing `pc`: the largest address at or below it.
///
/// Does not assume the slice is sorted; a filtered listing can arrive in any
/// order and the nearest instruction below the PC is still the right answer.
pub fn current(instructions: &[Instruction], pc: u64) -> Option<&Instruction> {
    instructions
        .iter()
        .filter(|instruction| instruction.address <= pc)
        .max_by_key(|instruction| instruction.address)
}

/// The window of instructions shown around `pc`: `radius` entries on each
/// side of the current instruction, clamped to the listing.
pub fn around(instructions: &[Instruction], pc: u64, radius: usize) -> Vec<&Instruction> {
    let Some(center) = current_index(instructions, pc) else {
        return Vec::new();
    };
    let start = center.saturating_sub(radius);
    let end = center
        .saturating_add(radius)
        .saturating_add(1)
        .min(instructions.len());
    instructions[start..end].iter().collect()
}

/// Index of the instruction `current` would return.
///
/// `parse` sorts by address, so the last entry at or below the PC is the
/// current one. A PC before the whole listing still shows the first window
/// instead of an empty pane, which is what the debugger view needs.
fn current_index(instructions: &[Instruction], pc: u64) -> Option<usize> {
    if instructions.is_empty() {
        return None;
    }
    Some(
        instructions
            .iter()
            .rposition(|instruction| instruction.address <= pc)
            .unwrap_or(0),
    )
}

/// The one-line explanation shown when no debug info maps the PC to source.
pub fn source_unavailable() -> &'static str {
    "No debug information maps this address to source; showing disassembly."
}

/// One-line listing summary:
/// `120 instruction(s), 3 symbol(s), 0x7fa0a2b3 - 0x7fa0b100`.
pub fn summary(instructions: &[Instruction]) -> String {
    let symbols = instructions
        .iter()
        .filter(|instruction| instruction.symbol.is_some())
        .count();
    // min/max rather than first/last so the range stays honest if a caller
    // hands us an unsorted slice.
    match (
        instructions
            .iter()
            .map(|instruction| instruction.address)
            .min(),
        instructions
            .iter()
            .map(|instruction| instruction.address)
            .max(),
    ) {
        (Some(first), Some(last)) => format!(
            "{} instruction(s), {} symbol(s), 0x{first:x} - 0x{last:x}",
            instructions.len(),
            symbols
        ),
        // An empty listing has no address range to report.
        _ => format!(
            "{} instruction(s), {} symbol(s)",
            instructions.len(),
            symbols
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Five real-looking ARM64 instructions, three of them with symbols.
    const LISTING: &str = "\
7fa0a2b3: f9400c00 ldr x0, [x1, #24] ; foo+12
7fa0a2b7: d503201f nop
7fa0a2bb: 91000421 add x1, x1, #1
7fa0a2bf: b4000040 cbz x0, 7fa0a2c7 ; bar
7fa0a2c3: d65f03c0 ret ; baz+4
";

    fn listing() -> Vec<Instruction> {
        parse(LISTING)
    }

    fn addresses(instructions: &[&Instruction]) -> Vec<u64> {
        instructions
            .iter()
            .map(|instruction| instruction.address)
            .collect()
    }

    #[test]
    fn addresses_parse_in_bare_and_prefixed_hex() {
        assert_eq!(parse_address("7fa0a2b3"), Some(0x7fa0_a2b3));
        assert_eq!(parse_address("0x7fa0a2b3"), Some(0x7fa0_a2b3));
        assert_eq!(parse_address("0XFF"), Some(0xff));
        assert_eq!(parse_address(" 10 "), Some(0x10));
    }

    #[test]
    fn malformed_addresses_are_rejected() {
        assert_eq!(parse_address(""), None);
        assert_eq!(parse_address("0x"), None);
        assert_eq!(parse_address("zz"), None);
        assert_eq!(parse_address("-1"), None);
        assert_eq!(parse_address("+1"), None);
        // More than 64 bits of hex cannot fit in a u64.
        assert_eq!(parse_address("10000000000000000"), None);
    }

    #[test]
    fn parse_reads_all_fields_and_strips_the_symbol_offset() {
        let instructions = parse(
            "7fa0a2b3: f9400c00 ldr x0, [x1, #24] ; foo+12\n\
             7fa0a2b7: d503201f nop\n",
        );
        assert_eq!(instructions.len(), 2);

        let first = &instructions[0];
        assert_eq!(first.address, 0x7fa0_a2b3);
        assert_eq!(first.bytes, "f9400c00");
        assert_eq!(first.mnemonic, "ldr");
        assert_eq!(first.operands, "x0, [x1, #24]");
        assert_eq!(first.symbol.as_deref(), Some("foo"));

        let second = &instructions[1];
        assert_eq!(second.mnemonic, "nop");
        assert_eq!(second.operands, "");
        assert_eq!(second.symbol, None);
    }

    #[test]
    fn malformed_lines_are_skipped() {
        let instructions = parse(
            "not an instruction\n\
             zzzz: 00000000 nop\n\
             7fa0a2b3:\n\
             7fa0a2b7: 00000000\n\
             7fa0a2bb: nothex nop\n\
             7fa0a2bf: d503201f nop\n",
        );
        assert_eq!(instructions.len(), 1);
        assert_eq!(instructions[0].address, 0x7fa0_a2bf);
    }

    #[test]
    fn parse_sorts_by_address() {
        let instructions = parse(
            "300: 00000000 c\n\
             100: 00000000 b\n\
             200: 00000000 a\n",
        );
        let addresses: Vec<u64> = instructions
            .iter()
            .map(|instruction| instruction.address)
            .collect();
        assert_eq!(addresses, vec![0x100, 0x200, 0x300]);
    }

    #[test]
    fn current_finds_exact_between_and_before_first() {
        let instructions = listing();
        assert_eq!(
            current(&instructions, 0x7fa0_a2bb).map(|instruction| instruction.address),
            Some(0x7fa0_a2bb)
        );
        // Between two instructions the PC still belongs to the one below it.
        assert_eq!(
            current(&instructions, 0x7fa0_a2bd).map(|instruction| instruction.address),
            Some(0x7fa0_a2bb)
        );
        assert_eq!(current(&instructions, 0x7fa0_a2b2), None);
        assert_eq!(current(&[], 0x7fa0_a2b3), None);
    }

    #[test]
    fn around_centers_on_the_current_instruction() {
        let instructions = listing();
        let window = around(&instructions, 0x7fa0_a2bb, 1);
        assert_eq!(
            addresses(&window),
            vec![0x7fa0_a2b7, 0x7fa0_a2bb, 0x7fa0_a2bf]
        );
    }

    #[test]
    fn around_clamps_at_both_ends() {
        let instructions = listing();
        // A PC before the listing clamps to the first instruction instead of
        // producing an empty pane.
        assert_eq!(
            addresses(&around(&instructions, 0, 2)),
            vec![0x7fa0_a2b3, 0x7fa0_a2b7, 0x7fa0_a2bb]
        );
        assert_eq!(
            addresses(&around(&instructions, u64::MAX, 2)),
            vec![0x7fa0_a2bb, 0x7fa0_a2bf, 0x7fa0_a2c3]
        );
        // A huge radius is clamped to the whole listing, without overflowing.
        assert_eq!(around(&instructions, 0x7fa0_a2bb, usize::MAX).len(), 5);
    }

    #[test]
    fn summary_counts_instructions_and_symbols_and_shows_the_range() {
        assert_eq!(
            summary(&listing()),
            "5 instruction(s), 3 symbol(s), 0x7fa0a2b3 - 0x7fa0a2c3"
        );
    }

    #[test]
    fn empty_input_is_handled_everywhere() {
        assert!(parse("").is_empty());
        assert!(parse("\n\n").is_empty());
        assert_eq!(current(&[], 0), None);
        assert!(around(&[], 0, 3).is_empty());
        assert_eq!(summary(&[]), "0 instruction(s), 0 symbol(s)");
    }

    #[test]
    fn source_unavailable_is_one_explanatory_line() {
        let text = source_unavailable();
        assert_eq!(text.lines().count(), 1);
        assert!(text.contains("source"));
        assert!(text.contains("disassembly"));
    }
}
