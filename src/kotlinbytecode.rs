//! Kotlin bytecode inspection: compile a selected Kotlin file and locate the
//! JVM instructions for a chosen function.
//!
//! The compiling half lives outside this module (it drives `kotlinc`); this is
//! the pure text half. It reads a javap-style listing and answers the questions
//! the bytecode pane asks: what does this method contain, which opcodes does it
//! use, and where do its branches jump?

/// One decoded instruction from a javap listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instruction {
    pub offset: u32,
    pub opcode: String,
    pub operand: String,
}

/// Parse one instruction line, or `None` when the line is not an instruction.
///
/// Expected shape: `12: invokevirtual #5 // Method bar:()V`.
/// The operand keeps everything after the opcode (comments included) because
/// the bytecode pane shows it verbatim.
pub fn parse_instruction(line: &str) -> Option<Instruction> {
    let line = line.trim();
    let (offset_text, rest) = line.split_once(':')?;
    // javap puts the bytecode offset before the first colon. Labels, table
    // rows and prose ("Code:", "line 5: 0") do not start with a plain number.
    if offset_text.is_empty() || !offset_text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let offset = offset_text.parse().ok()?;
    let rest = rest.trim();
    let (opcode, operand) = match rest.split_once(char::is_whitespace) {
        Some((opcode, operand)) => (opcode, operand.trim()),
        // Opcodes such as `return` take no operand.
        None => (rest, ""),
    };
    if opcode.is_empty() {
        return None;
    }
    Some(Instruction {
        offset,
        opcode: opcode.to_string(),
        operand: operand.to_string(),
    })
}

/// Parse a javap listing into `(method name, instructions)` pairs, sorted by
/// method name.
///
/// Method headers are either javap's Java form (`public final void foo();`)
/// or the Kotlin form (`fun foo(): void`). Every instruction line after a
/// header belongs to that method until the next header; other lines (Code:,
/// LineNumberTable:, exception tables) are skipped.
pub fn parse_javap(text: &str) -> Vec<(String, Vec<Instruction>)> {
    let mut methods: Vec<(String, Vec<Instruction>)> = Vec::new();
    for line in text.lines() {
        if let Some(name) = method_header(line) {
            methods.push((name, Vec::new()));
            continue;
        }
        if let Some(instruction) = parse_instruction(line) {
            // An instruction before the first header (a snippet pasted
            // without its declaration) has no method to belong to.
            if let Some((_, instructions)) = methods.last_mut() {
                instructions.push(instruction);
            }
        }
    }
    methods.sort_by(|left, right| left.0.cmp(&right.0));
    methods
}

/// The method name when `line` is a method header, or `None`.
fn method_header(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if let Some(rest) = trimmed.strip_prefix("fun ") {
        // Kotlin declarations may carry generics or a receiver before the
        // name; the name is the last word before the parameter list.
        let before = rest.split('(').next()?.trim();
        let name = before.split_whitespace().last()?;
        return (!name.is_empty()).then(|| name.to_string());
    }
    // javap prints Java-style headers flush left. Indented lines with
    // parentheses are descriptors or code, not declarations.
    if line.trim_start().len() != line.len() || !trimmed.ends_with(';') {
        return None;
    }
    let before = trimmed.split('(').next()?;
    // `static {};` and similar have no parameter list at all.
    if before == trimmed {
        return None;
    }
    let name = before.split_whitespace().last()?;
    if name.is_empty() {
        return None;
    }
    Some(name.to_string())
}

/// Instructions of one function. `method` may be given with parentheses
/// (`run()`); matching stops at the `(`.
pub fn method_instructions(text: &str, method: &str) -> Vec<Instruction> {
    let wanted = method.split('(').next().unwrap_or(method).trim();
    parse_javap(text)
        .into_iter()
        .find(|(name, _)| name == wanted)
        .map(|(_, instructions)| instructions)
        .unwrap_or_default()
}

/// Distinct opcodes used, sorted.
pub fn opcodes(instructions: &[Instruction]) -> Vec<String> {
    let mut names: Vec<String> = instructions
        .iter()
        .map(|instruction| instruction.opcode.clone())
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Branch targets of `goto`/`if*` instructions, sorted.
///
/// Only the leading number of the operand is read, so a trailing comment
/// (`24 // loop head`) does not stop the jump from being recognised.
pub fn jump_targets(instructions: &[Instruction]) -> Vec<u32> {
    let mut targets: Vec<u32> = instructions
        .iter()
        .filter(|instruction| is_jump(&instruction.opcode))
        .filter_map(|instruction| instruction.operand.split_whitespace().next()?.parse().ok())
        .collect();
    targets.sort();
    targets
}

/// Whether an opcode transfers control to a bytecode offset.
fn is_jump(opcode: &str) -> bool {
    opcode == "goto" || opcode.starts_with("if")
}

/// One-line listing summary: `3 method(s), 40 instruction(s)`.
pub fn summary(methods: &[(String, Vec<Instruction>)]) -> String {
    let instruction_count: usize = methods
        .iter()
        .map(|(_, instructions)| instructions.len())
        .sum();
    format!(
        "{} method(s), {} instruction(s)",
        methods.len(),
        instruction_count
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two javap methods: `run` branches, `bar` does not.
    const JAVAP: &str = "\
public final void run();
  Code:
     0: aload_0
     1: invokevirtual #5 // Method bar:()V
     4: ifeq 12
     7: goto 0
    10: return
    12: return

public final void bar();
  Code:
     0: return
";

    #[test]
    fn parses_an_instruction_line() {
        let instruction = parse_instruction("  12: invokevirtual #5 // Method bar:()V").unwrap();
        assert_eq!(instruction.offset, 12);
        assert_eq!(instruction.opcode, "invokevirtual");
        assert_eq!(instruction.operand, "#5 // Method bar:()V");
    }

    #[test]
    fn malformed_lines_are_rejected() {
        assert_eq!(parse_instruction(""), None);
        assert_eq!(parse_instruction("no offset here"), None);
        assert_eq!(parse_instruction("Code:"), None);
        assert_eq!(parse_instruction("12:"), None);
        // LineNumberTable rows also use a colon but are not instructions.
        assert_eq!(parse_instruction("line 5: 0"), None);
    }

    #[test]
    fn parses_two_methods() {
        let methods = parse_javap(JAVAP);
        assert_eq!(methods.len(), 2);
        assert_eq!(methods[0].0, "bar");
        assert_eq!(methods[0].1.len(), 1);
        assert_eq!(methods[1].0, "run");
        assert_eq!(methods[1].1.len(), 6);
    }

    #[test]
    fn methods_are_sorted_by_name() {
        let methods =
            parse_javap("public void zebra();\n  0: return\npublic void alpha();\n  0: return\n");
        let names: Vec<&str> = methods.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, vec!["alpha", "zebra"]);
    }

    #[test]
    fn parses_kotlin_style_headers() {
        let methods = parse_javap("fun greet(): void\n  0: return\n");
        assert_eq!(methods.len(), 1);
        assert_eq!(methods[0].0, "greet");
        assert_eq!(methods[0].1.len(), 1);
    }

    #[test]
    fn selects_instructions_of_one_method() {
        let instructions = method_instructions(JAVAP, "run");
        let offsets: Vec<u32> = instructions.iter().map(|i| i.offset).collect();
        assert_eq!(offsets, vec![0, 1, 4, 7, 10, 12]);
        // Call-style names match up to the `(`.
        assert_eq!(method_instructions(JAVAP, "run()").len(), 6);
        assert!(method_instructions(JAVAP, "missing").is_empty());
    }

    #[test]
    fn opcodes_are_unique_and_sorted() {
        let instructions = method_instructions(JAVAP, "run");
        assert_eq!(
            opcodes(&instructions),
            vec!["aload_0", "goto", "ifeq", "invokevirtual", "return"]
        );
    }

    #[test]
    fn collects_jump_targets() {
        let instructions = method_instructions(JAVAP, "run");
        assert_eq!(jump_targets(&instructions), vec![0, 12]);
    }

    #[test]
    fn non_jump_opcodes_are_ignored() {
        let instructions = vec![
            Instruction {
                offset: 0,
                opcode: "return".to_string(),
                operand: String::new(),
            },
            Instruction {
                offset: 1,
                opcode: "invokevirtual".to_string(),
                operand: "#5".to_string(),
            },
            Instruction {
                offset: 2,
                opcode: "goto".to_string(),
                operand: "8".to_string(),
            },
        ];
        assert_eq!(jump_targets(&instructions), vec![8]);
    }

    #[test]
    fn summary_counts_methods_and_instructions() {
        assert_eq!(
            summary(&parse_javap(JAVAP)),
            "2 method(s), 7 instruction(s)"
        );
    }

    #[test]
    fn empty_input_is_handled() {
        assert!(parse_javap("").is_empty());
        assert!(method_instructions("", "foo").is_empty());
        assert!(opcodes(&[]).is_empty());
        assert!(jump_targets(&[]).is_empty());
        assert_eq!(summary(&[]), "0 method(s), 0 instruction(s)");
    }
}
