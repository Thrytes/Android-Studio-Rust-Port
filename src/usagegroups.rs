//! Group field usages by access type (parity item RS-457).
//!
//! Finding a mutable field's usages is only half the answer; a caller also
//! needs to know which of them read it and which write it. This module parses
//! `path:line code` records, classifies each line with [`is_write`], and groups
//! the results for display.
//!
//! Parsing is line based and string only; lines are 1-based. It uses only
//! `std`, so it compiles and tests as its own crate root.

/// One usage of a field: where it happened and whether it wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Usage {
    pub path: String,
    /// 1-based line number.
    pub line: usize,
    /// `true` when the line writes the field, `false` when it only reads it.
    pub write: bool,
}

/// Whether `line` writes something.
///
/// A write is an assignment (`x = 1`), a compound assignment (`x += 1`), an
/// increment or decrement (`x++`, `--x`), including an assignment inside a
/// setter body. Comparisons (`==`, `!=`, `<=`, `>=`) and `=>` are not writes.
/// Comments and string literals are ignored, so `// x = 1` and `"x = 1"` do
/// not count.
pub fn is_write(line: &str) -> bool {
    let code = code_only(line);
    if code.contains("++") || code.contains("--") {
        return true;
    }
    if code.contains("+=")
        || code.contains("-=")
        || code.contains("*=")
        || code.contains("/=")
    {
        return true;
    }
    has_assignment(&code)
}

/// Parse `path:line code` records for usages of `field`.
///
/// Only lines that mention `field` as a whole word are kept, so `x` does not
/// match `xy` or `_x`. The write flag comes from [`is_write`] applied to the
/// code after the location prefix. Results are sorted by path, then line.
pub fn parse(text: &str, field: &str) -> Vec<Usage> {
    let mut usages = Vec::new();
    for raw in text.lines() {
        let Some((path, line, code)) = split_location(raw) else {
            continue;
        };
        if !mentions(code, field) {
            continue;
        }
        usages.push(Usage {
            path: path.to_string(),
            line,
            write: is_write(code),
        });
    }
    usages.sort_by(|a, b| a.path.cmp(&b.path).then_with(|| a.line.cmp(&b.line)));
    usages
}

/// Usages that only read the field, in input order.
pub fn reads(usages: &[Usage]) -> Vec<&Usage> {
    usages.iter().filter(|usage| !usage.write).collect()
}

/// Usages that write the field, in input order.
pub fn writes(usages: &[Usage]) -> Vec<&Usage> {
    usages.iter().filter(|usage| usage.write).collect()
}

/// Usages grouped by access type: `reads` first, then `writes`.
///
/// Empty groups are omitted, and each group is sorted by path, then line, so
/// the output does not depend on the caller's input order.
pub fn group(usages: &[Usage]) -> Vec<(String, Vec<&Usage>)> {
    let mut groups = Vec::new();
    for (label, write) in [("reads", false), ("writes", true)] {
        let mut members: Vec<&Usage> = usages
            .iter()
            .filter(|usage| usage.write == write)
            .collect();
        if members.is_empty() {
            continue;
        }
        members.sort_by(|a, b| a.path.cmp(&b.path).then_with(|| a.line.cmp(&b.line)));
        groups.push((label.to_string(), members));
    }
    groups
}

/// One-line report, e.g. `12 usage(s): 9 read, 3 write`.
pub fn summary(usages: &[Usage]) -> String {
    let read = usages.iter().filter(|usage| !usage.write).count();
    let write = usages.len() - read;
    format!("{} usage(s): {} read, {} write", usages.len(), read, write)
}

/// Split `path:line code` into its three parts.
///
/// The separator is the first colon followed by digits and then whitespace or
/// the end of the line. That keeps Windows drive letters (`C:\src\Main.kt:12`)
/// inside the path and stops at the location even when the code itself has
/// colons (`val x: Int = 3`).
fn split_location(line: &str) -> Option<(&str, usize, &str)> {
    for (index, byte) in line.bytes().enumerate() {
        if byte != b':' {
            continue;
        }
        let rest = &line[index + 1..];
        let digits = rest
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .count();
        if digits == 0 {
            continue;
        }
        let after = &rest[digits..];
        if !after.is_empty() && !after.starts_with(|c: char| c.is_whitespace()) {
            continue;
        }
        let path = line[..index].trim();
        if path.is_empty() {
            continue;
        }
        let number = rest[..digits].parse().ok()?;
        return Some((path, number, after.trim_start()));
    }
    None
}

/// Whether `text` contains `field` bounded by non-word characters.
fn mentions(text: &str, field: &str) -> bool {
    if field.is_empty() {
        return false;
    }
    let mut start = 0;
    while let Some(offset) = text[start..].find(field) {
        let begin = start + offset;
        let end = begin + field.len();
        let before_ok = text[..begin]
            .chars()
            .next_back()
            .map_or(true, |c| !is_word(c));
        let after_ok = text[end..].chars().next().map_or(true, |c| !is_word(c));
        if before_ok && after_ok {
            return true;
        }
        // Advance past this match; overlapping matches cannot be whole words.
        start = end;
    }
    false
}

/// Whether `c` can be part of an identifier.
fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Whether `code` contains a single `=` that assigns rather than compares.
fn has_assignment(code: &str) -> bool {
    let chars: Vec<char> = code.chars().collect();
    for (index, &c) in chars.iter().enumerate() {
        if c != '=' {
            continue;
        }
        let prev = if index > 0 { chars[index - 1] } else { '\0' };
        let next = chars.get(index + 1).copied().unwrap_or('\0');
        // `==`, `!=`, `<=`, `>=` and `=>` are not writes.
        if prev == '=' || next == '=' || prev == '!' || prev == '<' || prev == '>' || next == '>' {
            continue;
        }
        return true;
    }
    false
}

/// `line` without comments or string and character literals.
///
/// Block comments and raw strings that span lines are not tracked across
/// lines: every line is classified on its own.
fn code_only(line: &str) -> String {
    let mut out = String::new();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '/' if chars.peek() == Some(&'/') => break,
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut prev = '\0';
                for c in chars.by_ref() {
                    if prev == '*' && c == '/' {
                        break;
                    }
                    prev = c;
                }
            }
            '"' => {
                // Kotlin raw strings use three quotes and have no escapes.
                if chars.peek() == Some(&'"') {
                    chars.next();
                    if chars.peek() == Some(&'"') {
                        chars.next();
                        let mut quotes = 0;
                        for c in chars.by_ref() {
                            if c == '"' {
                                quotes += 1;
                                if quotes == 3 {
                                    break;
                                }
                            } else {
                                quotes = 0;
                            }
                        }
                        continue;
                    }
                    // An empty string `""` is already closed.
                    continue;
                }
                let mut escaped = false;
                for c in chars.by_ref() {
                    if escaped {
                        escaped = false;
                    } else if c == '\\' {
                        escaped = true;
                    } else if c == '"' {
                        break;
                    }
                }
            }
            '\'' => {
                let mut escaped = false;
                for c in chars.by_ref() {
                    if escaped {
                        escaped = false;
                    } else if c == '\\' {
                        escaped = true;
                    } else if c == '\'' {
                        break;
                    }
                }
            }
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usage(path: &str, line: usize, write: bool) -> Usage {
        Usage {
            path: path.to_string(),
            line,
            write,
        }
    }

    #[test]
    fn assignment_is_a_write() {
        assert!(is_write("x = 3"));
        assert!(is_write("this.x = value"));
        assert!(is_write("count = count + 1"));
    }

    #[test]
    fn comparisons_are_not_writes() {
        assert!(!is_write("if (x == 3) return"));
        assert!(!is_write("x != 3"));
        assert!(!is_write("x <= 3 && x >= 1"));
        assert!(!is_write("when (x) { 1 => 2 }"));
    }

    #[test]
    fn compound_assignment_is_a_write() {
        assert!(is_write("x += 1"));
        assert!(is_write("x -= 1"));
        assert!(is_write("x *= 2"));
        assert!(is_write("x /= 2"));
    }

    #[test]
    fn increment_and_decrement_are_writes() {
        assert!(is_write("x++"));
        assert!(is_write("--x"));
        assert!(is_write("x--"));
    }

    #[test]
    fn plain_read_is_not_a_write() {
        assert!(!is_write("println(x)"));
        assert!(!is_write("return x + 1"));
        assert!(!is_write("foo(x, y)"));
    }

    #[test]
    fn comments_and_strings_do_not_count() {
        assert!(!is_write("// x = 3"));
        assert!(!is_write("println(\"x = 3\")"));
        assert!(!is_write("/* x = 3 */ println(x)"));
    }

    #[test]
    fn parse_filters_field() {
        let text = "Main.kt:12 x = 3\nMain.kt:13 y = 4\nMain.kt:14 println(x)\nMain.kt:15 xy = 5\n";
        let found = parse(text, "x");
        assert_eq!(found.len(), 2);
        assert!(found[0].write);
        assert!(!found[1].write);
    }

    #[test]
    fn parse_sorts_by_path_then_line() {
        let text = "B.kt:5 x = 1\nA.kt:9 println(x)\nA.kt:2 x += 1\n";
        let found = parse(text, "x");
        let keys: Vec<(&str, usize)> = found
            .iter()
            .map(|u| (u.path.as_str(), u.line))
            .collect();
        assert_eq!(keys, vec![("A.kt", 2), ("A.kt", 9), ("B.kt", 5)]);
        assert!(found[0].write);
        assert!(!found[1].write);
        assert!(found[2].write);
    }

    #[test]
    fn parse_keeps_drive_letters_and_code_colons() {
        let text = "C:\\src\\Main.kt:12 val x: Int = 3\n";
        let found = parse(text, "x");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].path, "C:\\src\\Main.kt");
        assert_eq!(found[0].line, 12);
        assert!(found[0].write);
    }

    #[test]
    fn reads_and_writes_split() {
        let usages = vec![
            usage("A.kt", 1, false),
            usage("A.kt", 2, true),
            usage("B.kt", 3, false),
        ];
        let read = reads(&usages);
        let write = writes(&usages);
        assert_eq!(read.len(), 2);
        assert_eq!(write.len(), 1);
        assert_eq!(write[0].line, 2);
        assert_eq!(read[0].line, 1);
        assert_eq!(read[1].line, 3);
    }

    #[test]
    fn group_orders_reads_before_writes_and_sorts_inside() {
        let usages = vec![
            usage("B.kt", 9, true),
            usage("A.kt", 5, false),
            usage("A.kt", 2, true),
            usage("B.kt", 1, false),
        ];
        let groups = group(&usages);
        let labels: Vec<&str> = groups.iter().map(|(label, _)| label.as_str()).collect();
        assert_eq!(labels, vec!["reads", "writes"]);
        let read_keys: Vec<(&str, usize)> = groups[0]
            .1
            .iter()
            .map(|u| (u.path.as_str(), u.line))
            .collect();
        assert_eq!(read_keys, vec![("A.kt", 5), ("B.kt", 1)]);
        let write_keys: Vec<(&str, usize)> = groups[1]
            .1
            .iter()
            .map(|u| (u.path.as_str(), u.line))
            .collect();
        assert_eq!(write_keys, vec![("A.kt", 2), ("B.kt", 9)]);
    }

    #[test]
    fn group_skips_empty_kinds() {
        let only_reads = vec![usage("A.kt", 1, false)];
        let groups = group(&only_reads);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].0, "reads");

        let only_writes = vec![usage("A.kt", 1, true)];
        let groups = group(&only_writes);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].0, "writes");
    }

    #[test]
    fn summary_counts_both_kinds() {
        let usages = vec![
            usage("A.kt", 1, false),
            usage("A.kt", 2, false),
            usage("A.kt", 3, true),
        ];
        assert_eq!(summary(&usages), "3 usage(s): 2 read, 1 write");
    }

    #[test]
    fn empty_inputs_stay_empty() {
        assert!(parse("", "x").is_empty());
        assert!(parse("Main.kt:1 y = 2\n", "x").is_empty());
        assert!(reads(&[]).is_empty());
        assert!(writes(&[]).is_empty());
        assert!(group(&[]).is_empty());
        assert_eq!(summary(&[]), "0 usage(s): 0 read, 0 write");
    }
}
