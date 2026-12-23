//! Single-step model: one machine instruction executed by the debugger, with
//! the program counter before and after it.
//!
//! "Step into" stops after exactly one instruction. To trust that stop, the
//! model pairs the PC transition with the disassembly text of the instruction
//! that ran: the PC must advance by the instruction size and the text at
//! `pc_before` must match what was executed. Keeping this pure makes the
//! stepping view testable without a device.

/// Size in bytes of one ARM64 instruction; the encoding is fixed-width.
const ARM64_INSTRUCTION_SIZE: u64 = 4;

/// One executed machine instruction and the PC transition it caused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    /// Program counter before the instruction executed.
    pub pc_before: u64,
    /// Program counter after the instruction executed.
    pub pc_after: u64,
    /// Disassembly text of the executed instruction.
    pub instruction: String,
}

/// Parse step records, one per line: `0x1000 -> 0x1004: add x0, x1, x2`.
///
/// Malformed lines are skipped instead of failing the whole trace: a log may
/// interleave headers or annotations with the steps. The result is sorted by
/// `pc_before` so callers see trace order even when the input was shuffled.
pub fn parse(text: &str) -> Vec<Step> {
    let mut steps: Vec<Step> = text.lines().filter_map(parse_line).collect();
    // Stable sort keeps the original order of steps that share a PC.
    steps.sort_by_key(|step| step.pc_before);
    steps
}

/// Parse one step line, or `None` when it is not a usable record.
fn parse_line(line: &str) -> Option<Step> {
    let (pcs, instruction) = line.split_once(':')?;
    let (before, after) = pcs.split_once("->")?;
    let instruction = instruction.trim();
    // A step without instruction text cannot be checked against disassembly.
    if instruction.is_empty() {
        return None;
    }
    Some(Step {
        pc_before: parse_hex(before)?,
        pc_after: parse_hex(after)?,
        instruction: instruction.to_string(),
    })
}

/// Parse a hexadecimal address, with or without a `0x` prefix.
fn parse_hex(text: &str) -> Option<u64> {
    let text = text.trim();
    let digits = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))
        .unwrap_or(text);
    // Reject empty or partially-hex tokens: `from_str_radix` alone would also
    // accept a leading `+`, and only plain hex addresses belong here.
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    u64::from_str_radix(digits, 16).ok()
}

/// Whether the PC advanced by exactly `expected_size` bytes.
///
/// Saturating subtraction keeps a backwards or wrapped PC transition a plain
/// `false` instead of a panic in debug builds.
pub fn validate(step: &Step, expected_size: u64) -> bool {
    step.pc_after.saturating_sub(step.pc_before) == expected_size
}

/// Program counter where execution resumes after this step.
pub fn next_pc(step: &Step) -> u64 {
    step.pc_after
}

/// Whether the disassembly listing has this step's instruction at `pc_before`.
///
/// The listing is `(address, instruction text)` pairs. A missing address is a
/// mismatch, not an error: the trace may reference code the listing does not
/// cover. Text is compared trimmed because disassemblers pad mnemonics.
pub fn disassembly_match(step: &Step, disassembly: &[(u64, String)]) -> bool {
    disassembly
        .iter()
        .find(|(address, _)| *address == step.pc_before)
        .is_some_and(|(_, text)| text.trim() == step.instruction.trim())
}

/// One-line report: `3 step(s), 2 valid`, counting ARM64-sized steps as valid.
pub fn summary(steps: &[Step]) -> String {
    let valid = steps
        .iter()
        .filter(|step| validate(step, ARM64_INSTRUCTION_SIZE))
        .count();
    format!("{} step(s), {} valid", steps.len(), valid)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(pc_before: u64, pc_after: u64, instruction: &str) -> Step {
        Step {
            pc_before,
            pc_after,
            instruction: instruction.to_string(),
        }
    }

    #[test]
    fn parse_reads_two_steps_in_pc_order() {
        let text = "\
            0x1004 -> 0x1008: sub x3, x4, x5\n\
            0x1000 -> 0x1004: add x0, x1, x2\n";
        let steps = parse(text);
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0], step(0x1000, 0x1004, "add x0, x1, x2"));
        assert_eq!(steps[1], step(0x1004, 0x1008, "sub x3, x4, x5"));
    }

    #[test]
    fn parse_skips_malformed_lines() {
        let text = "\
            not a step\n\
            0x1000 -> 0x1004: nop\n\
            0x1008 -> 0x100c:\n";
        let steps = parse(text);
        assert_eq!(steps, vec![step(0x1000, 0x1004, "nop")]);
    }

    #[test]
    fn validate_accepts_the_expected_size() {
        assert!(validate(
            &step(0x1000, 0x1004, "nop"),
            ARM64_INSTRUCTION_SIZE
        ));
    }

    #[test]
    fn validate_rejects_a_wrong_size() {
        assert!(!validate(
            &step(0x1000, 0x1008, "b #8"),
            ARM64_INSTRUCTION_SIZE
        ));
    }

    #[test]
    fn validate_rejects_a_backwards_pc() {
        // Saturating subtraction: a backwards step can never equal a size.
        assert!(!validate(
            &step(0x1004, 0x1000, "b #-4"),
            ARM64_INSTRUCTION_SIZE
        ));
    }

    #[test]
    fn next_pc_is_pc_after() {
        assert_eq!(next_pc(&step(0x1000, 0x1004, "nop")), 0x1004);
    }

    #[test]
    fn disassembly_match_finds_the_instruction_at_pc() {
        let listing = vec![(0x1000, "add x0, x1, x2".to_string())];
        assert!(disassembly_match(
            &step(0x1000, 0x1004, "add x0, x1, x2"),
            &listing
        ));
    }

    #[test]
    fn disassembly_match_rejects_different_text() {
        let listing = vec![(0x1000, "sub x0, x1, x2".to_string())];
        assert!(!disassembly_match(
            &step(0x1000, 0x1004, "add x0, x1, x2"),
            &listing
        ));
    }

    #[test]
    fn disassembly_match_rejects_a_missing_pc() {
        let listing = vec![(0x2000, "add x0, x1, x2".to_string())];
        assert!(!disassembly_match(
            &step(0x1000, 0x1004, "add x0, x1, x2"),
            &listing
        ));
    }

    #[test]
    fn summary_counts_valid_steps() {
        let steps = vec![
            step(0x1000, 0x1004, "add x0, x1, x2"),
            step(0x1004, 0x1008, "sub x3, x4, x5"),
            step(0x1010, 0x1020, "b #16"),
        ];
        assert_eq!(summary(&steps), "3 step(s), 2 valid");
    }

    #[test]
    fn empty_input_is_handled() {
        assert!(parse("").is_empty());
        assert_eq!(summary(&[]), "0 step(s), 0 valid");
    }
}
