//! DEX disassembly export: one selected class in textual instruction form.
//!
//! DEX dumps are text, but tools shape that text differently: baksmali writes
//! `0000: const/4 v0, #int 0 // #0`, while dexdump groups the same instructions
//! under `name : 'onCreate'` headers. This module parses both shapes line by
//! line, re-exports a class as clean instruction lines and locates a known
//! constant by value. It is std only and treats the dump as untrusted text -
//! malformed lines are skipped, never a panic.

/// One decoded instruction line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instruction {
    pub address: u32,
    pub mnemonic: String,
    pub operands: String,
}

/// Parse one disassembly line, or `None` when it is not an instruction.
///
/// The address is hexadecimal and everything after the first `:` is mnemonic
/// plus operands. A trailing `// ...` comment is dropped because it only
/// repeats what the operands already say.
pub fn parse_instruction(line: &str) -> Option<Instruction> {
    let line = line.trim();
    let (address, rest) = line.split_once(':')?;
    let address = u32::from_str_radix(address.trim(), 16).ok()?;

    // Comments come last, so cutting at the first `//` keeps the operands.
    let rest = match rest.split_once("//") {
        Some((code, _)) => code,
        None => rest,
    };
    let rest = rest.trim();
    let (mnemonic, operands) = match rest.split_once(char::is_whitespace) {
        Some((mnemonic, operands)) => (mnemonic, operands.trim()),
        None => (rest, ""),
    };
    if mnemonic.is_empty() {
        return None;
    }
    Some(Instruction {
        address,
        mnemonic: mnemonic.to_string(),
        operands: operands.to_string(),
    })
}

/// Parse the `name : 'method'` blocks of a class dump.
///
/// Every header starts a block and the instruction lines that follow belong
/// to it; other dump lines (registers, access flags, ...) are ignored. The
/// result is sorted by method name so exports stay stable across dumps.
pub fn parse_class(text: &str) -> Vec<(String, Vec<Instruction>)> {
    let mut methods: Vec<(String, Vec<Instruction>)> = Vec::new();
    let mut current: Option<usize> = None;
    for line in text.lines() {
        if let Some(name) = method_name(line) {
            methods.push((name.to_string(), Vec::new()));
            current = Some(methods.len() - 1);
        } else if let Some(index) = current {
            if let Some(instruction) = parse_instruction(line) {
                methods[index].1.push(instruction);
            }
        }
    }
    methods.sort_by(|a, b| a.0.cmp(&b.0));
    methods
}

/// Extract the quoted name from a `name : 'onCreate'` header or a baksmali
/// `.method` line.
fn method_name(line: &str) -> Option<&str> {
    let line = line.trim();
    if let Some(rest) = line.strip_prefix(".method") {
        // `.method public static onCreate(Landroid/os/Bundle;)V`
        let signature = rest.split_whitespace().last()?;
        let name = signature.split('(').next()?;
        if name.is_empty() {
            return None;
        }
        return Some(name);
    }
    let rest = line.strip_prefix("name")?.trim_start();
    let rest = rest.strip_prefix(':')?.trim_start();
    let rest = rest.strip_prefix('\'')?;
    let end = rest.find('\'')?;
    Some(&rest[..end])
}

/// Render instructions back to `0000: mnemonic operands` lines.
pub fn export(instructions: &[Instruction]) -> String {
    instructions
        .iter()
        .map(format_instruction)
        .collect::<Vec<_>>()
        .join("\n")
}

/// One instruction in export form; empty operands leave no trailing space.
fn format_instruction(instruction: &Instruction) -> String {
    if instruction.operands.is_empty() {
        format!("{:04x}: {}", instruction.address, instruction.mnemonic)
    } else {
        format!(
            "{:04x}: {} {}",
            instruction.address, instruction.mnemonic, instruction.operands
        )
    }
}

/// Parse the last numeric literal in operands: `#int 0`, `#5`, `0x1f`.
///
/// Registers (`v0`, `p1`) and type names (`#int`) also contain characters
/// that look numeric, so each whitespace/comma token is parsed as a whole
/// number and the last success wins - the constant is the final operand in
/// the const family.
pub fn constant_value(operands: &str) -> Option<i64> {
    operands
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter_map(parse_number)
        .next_back()
}

/// Parse one token as decimal or `0x` hexadecimal, with an optional `#`.
fn parse_number(token: &str) -> Option<i64> {
    let token = token.trim_start_matches('#');
    let (negative, digits) = match token.strip_prefix('-') {
        Some(digits) => (true, digits),
        None => (false, token),
    };
    let magnitude = match digits
        .strip_prefix("0x")
        .or_else(|| digits.strip_prefix("0X"))
    {
        Some(hex) => i64::from_str_radix(hex, 16).ok()?,
        None => digits.parse::<i64>().ok()?,
    };
    Some(if negative { -magnitude } else { magnitude })
}

/// Index of the first const-family instruction carrying `value`.
pub fn find_constant(instructions: &[Instruction], value: i64) -> Option<usize> {
    instructions.iter().position(|instruction| {
        instruction.mnemonic.starts_with("const")
            && constant_value(&instruction.operands) == Some(value)
    })
}

/// One-line count: `3 method(s), 40 instruction(s)`.
pub fn summary(methods: &[(String, Vec<Instruction>)]) -> String {
    let instructions: usize = methods
        .iter()
        .map(|(_, instructions)| instructions.len())
        .sum();
    format!(
        "{} method(s), {} instruction(s)",
        methods.len(),
        instructions
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn instruction(address: u32, mnemonic: &str, operands: &str) -> Instruction {
        Instruction {
            address,
            mnemonic: mnemonic.to_string(),
            operands: operands.to_string(),
        }
    }

    #[test]
    fn parses_instruction_line() {
        let parsed = parse_instruction("0000: const/4 v0, #int 0").unwrap();
        assert_eq!(parsed.address, 0);
        assert_eq!(parsed.mnemonic, "const/4");
        assert_eq!(parsed.operands, "v0, #int 0");
    }

    #[test]
    fn strips_trailing_comment() {
        let parsed = parse_instruction("0000: const/4 v0, #int 0 // #0").unwrap();
        assert_eq!(parsed.operands, "v0, #int 0");
    }

    #[test]
    fn rejects_malformed_lines() {
        assert_eq!(parse_instruction(""), None);
        assert_eq!(parse_instruction("no address here"), None);
        assert_eq!(parse_instruction("zzzz: nop"), None);
        assert_eq!(parse_instruction("0000:"), None);
    }

    #[test]
    fn parses_methods_sorted_by_name() {
        let text = "\
name : 'onDestroy'
0004: return-void
name : 'onCreate'
0000: const/4 v0, #int 0
0002: return-void
";
        let methods = parse_class(text);
        let names: Vec<&str> = methods.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["onCreate", "onDestroy"]);
        assert_eq!(methods[0].1.len(), 2);
        assert_eq!(methods[1].1.len(), 1);
    }

    #[test]
    fn export_round_trips_parsed_lines() {
        let lines = ["0000: const/4 v0, #int 0", "0002: nop", "0004: return-void"];
        let instructions: Vec<Instruction> = lines
            .iter()
            .filter_map(|line| parse_instruction(line))
            .collect();
        let exported = export(&instructions);
        assert_eq!(exported, lines.join("\n"));
        let reparsed: Vec<Instruction> = exported.lines().filter_map(parse_instruction).collect();
        assert_eq!(reparsed, instructions);
    }

    #[test]
    fn finds_first_matching_constant() {
        let instructions = vec![
            instruction(0, "const/4", "v0, #int 0"),
            instruction(
                2,
                "invoke-virtual",
                "{v0}, Landroid/app/Activity;->onCreate(Landroid/os/Bundle;)V",
            ),
            instruction(4, "const/16", "v0, #5"),
        ];
        assert_eq!(find_constant(&instructions, 0), Some(0));
        assert_eq!(find_constant(&instructions, 5), Some(2));
    }

    #[test]
    fn finds_no_constant_when_absent() {
        assert_eq!(find_constant(&[], 0), None);
        let instructions = vec![
            instruction(0, "const/4", "v0, #int 0"),
            // Same operand, but not a const-family mnemonic.
            instruction(2, "add-int", "v0, v1, #0"),
        ];
        assert_eq!(find_constant(&instructions, 7), None);
        assert_eq!(find_constant(&instructions, 0), Some(0));
    }

    #[test]
    fn parses_hex_constants() {
        assert_eq!(constant_value("v0, 0x1f"), Some(31));
        assert_eq!(constant_value("v0, #0x10"), Some(16));
        assert_eq!(constant_value("v0, #int 0"), Some(0));
        assert_eq!(constant_value("v0, #-1"), Some(-1));
        assert_eq!(constant_value("v0, v1"), None);
    }

    #[test]
    fn summarizes_methods_and_instructions() {
        let methods = vec![
            ("a".to_string(), vec![instruction(0, "nop", "")]),
            (
                "b".to_string(),
                vec![instruction(2, "nop", ""), instruction(4, "nop", "")],
            ),
        ];
        assert_eq!(summary(&methods), "2 method(s), 3 instruction(s)");
    }

    #[test]
    fn handles_empty_input() {
        assert!(parse_class("").is_empty());
        assert_eq!(export(&[]), "");
        assert_eq!(summary(&[]), "0 method(s), 0 instruction(s)");
        assert_eq!(constant_value(""), None);
        assert_eq!(find_constant(&[], 42), None);
    }

    #[test]
    fn parses_baksmali_method_headers() {
        let text = "\
.method public onCreate(Landroid/os/Bundle;)V
    0000: const/4 v0, #int 0
    return-void
.end method
.method private static <init>()V
    0004: nop
.end method
";
        let methods = parse_class(text);
        let names: Vec<&str> = methods.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["<init>", "onCreate"]);
        assert_eq!(methods[0].1.len(), 1);
        assert_eq!(methods[1].1.len(), 1);
        assert_eq!(methods[1].1[0].mnemonic, "const/4");
    }
}
