//! Parser for ProGuard/R8 configuration files.
//!
//! Android builds hand these files to R8, and the IDE shows them as structured
//! rules, so the parser has to survive hand-edited input: comments after
//! directives, blocks spanning several lines, and directives with missing
//! arguments. Everything here works on plain lines; [`Rule::line`] keeps the
//! 1-based source line so the editor can jump back to the original text.

/// One directive (and its optional member block) from a ProGuard-style file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    /// True for `-keep`, `-keepclassmembers` and `-keepnames`.
    pub keep: bool,
    /// Class patterns named by the directive, e.g. `com.foo.**`.
    pub classes: Vec<String>,
    /// Member lines inside `{ ... }`, trimmed, e.g. `void set*(...);`.
    pub members: Vec<String>,
    /// 1-based line where the directive starts.
    pub line: usize,
}

/// Directives that keep code. Only these set [`Rule::keep`].
const KEEP_DIRECTIVES: [&str; 3] = ["-keep", "-keepclassmembers", "-keepnames"];

/// True when `directive` is one of the keep directives.
fn is_keep(directive: &str) -> bool {
    KEEP_DIRECTIVES.contains(&directive)
}

/// Class-introducing keywords accepted before a class pattern.
fn is_class_keyword(token: &str) -> bool {
    matches!(token, "class" | "interface" | "enum" | "@interface")
}

/// Split a comma- or whitespace-separated pattern list, dropping empties.
fn split_patterns(text: &str) -> Vec<String> {
    text.split(|ch: char| ch.is_whitespace() || ch == ',')
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect()
}

/// Class patterns from the header of a directive.
///
/// A keep rule reads `[modifiers] class <pattern> [extends ...]`, so only the
/// tokens after the class keyword matter. Directives such as `-dontwarn` list
/// bare patterns, and those are split on commas and whitespace instead.
fn class_patterns(header: &str) -> Vec<String> {
    let tokens: Vec<&str> = header.split_whitespace().collect();
    let Some(start) = tokens.iter().position(|token| is_class_keyword(token)) else {
        return split_patterns(header);
    };
    let mut names = Vec::new();
    for token in &tokens[start + 1..] {
        // `extends`/`implements` start the superclass clause, not a class name.
        if *token == "extends" || *token == "implements" {
            break;
        }
        names.extend(split_patterns(token));
    }
    names
}

/// Code part of a line, before any `#` comment.
fn strip_comment(line: &str) -> &str {
    match line.find('#') {
        Some(at) => &line[..at],
        None => line,
    }
}

/// Split a directive line into its name (`-keep`) and argument text.
fn split_directive(line: &str) -> (&str, &str) {
    match line.find(char::is_whitespace) {
        Some(at) => (&line[..at], line[at..].trim()),
        None => (line, ""),
    }
}

/// Record one member line, ignoring empty leftovers such as a lone `}`.
fn push_member(rule: &mut Rule, member: &str) {
    let member = member.trim();
    if !member.is_empty() {
        rule.members.push(member.to_string());
    }
}

/// Parse into `(directive, rule)` pairs so `summarize` can classify each
/// directive without scanning the text a second time.
fn parse_rules(text: &str) -> Vec<(String, Rule)> {
    let mut rules = Vec::new();
    let mut open_block = false;

    for (index, raw) in text.lines().enumerate() {
        let number = index + 1;
        let line = strip_comment(raw).trim();
        if line.is_empty() {
            continue;
        }

        if open_block {
            // Inside `{ ... }` every line is a member until the closing brace.
            if let Some(close) = line.find('}') {
                if let Some((_, rule)) = rules.last_mut() {
                    push_member(rule, &line[..close]);
                }
                open_block = false;
                continue;
            }
            if !line.starts_with('-') {
                if let Some((_, rule)) = rules.last_mut() {
                    push_member(rule, line);
                }
                continue;
            }
            // Malformed input: a new directive before the block closed. End
            // the block and keep going so one bad rule cannot hide the rest.
            open_block = false;
        }

        if !line.starts_with('-') {
            // Stray text outside a block is ignored rather than rejected.
            continue;
        }

        let (directive, rest) = split_directive(line);
        let (header, block) = match rest.split_once('{') {
            Some((header, tail)) => (header.trim(), Some(tail)),
            None => (rest, None),
        };

        let mut rule = Rule {
            keep: is_keep(directive),
            classes: class_patterns(header),
            members: Vec::new(),
            line: number,
        };

        if let Some(tail) = block {
            match tail.find('}') {
                Some(close) => push_member(&mut rule, &tail[..close]),
                None => {
                    push_member(&mut rule, tail);
                    open_block = true;
                }
            }
        }

        rules.push((directive.to_string(), rule));
    }

    rules
}

/// Every directive in `text`, in source order.
pub fn parse(text: &str) -> Vec<Rule> {
    parse_rules(text)
        .into_iter()
        .map(|(_, rule)| rule)
        .collect()
}

/// Only the rules that keep code (`-keep`, `-keepclassmembers`, `-keepnames`).
pub fn keep_rules(text: &str) -> Vec<Rule> {
    parse(text).into_iter().filter(|rule| rule.keep).collect()
}

/// Count `(keep rules, dontwarn lines, other directive lines)`.
///
/// Member lines belong to their directive and are not counted separately.
pub fn summarize(text: &str) -> (usize, usize, usize) {
    let mut keep = 0;
    let mut dontwarn = 0;
    let mut other = 0;
    for (directive, _) in parse_rules(text) {
        if is_keep(&directive) {
            keep += 1;
        } else if directive == "-dontwarn" {
            dontwarn += 1;
        } else {
            other += 1;
        }
    }
    (keep, dontwarn, other)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keep_rule_with_inline_members() {
        let rules = parse("-keep class com.foo.** { *; }");
        assert_eq!(rules.len(), 1);
        assert!(rules[0].keep);
        assert_eq!(rules[0].classes, ["com.foo.**"]);
        assert_eq!(rules[0].members, ["*;"]);
        assert_eq!(rules[0].line, 1);
    }

    #[test]
    fn multi_line_block_collects_members() {
        let text = "\
-keepclassmembers class a.B {
    void set*(...);
    <init>(...);
}";
        let rules = parse(text);
        assert_eq!(rules.len(), 1);
        assert!(rules[0].keep);
        assert_eq!(rules[0].classes, ["a.B"]);
        assert_eq!(rules[0].members, ["void set*(...);", "<init>(...);"]);
    }

    #[test]
    fn dontwarn_is_not_a_keep_rule() {
        let rules = parse("-dontwarn com.foo.**,com.bar.**");
        assert_eq!(rules.len(), 1);
        assert!(!rules[0].keep);
        assert_eq!(rules[0].classes, ["com.foo.**", "com.bar.**"]);
        assert!(rules[0].members.is_empty());
    }

    #[test]
    fn comments_and_blank_lines_are_skipped() {
        let text = "# header\n\n-keep class a.B # trailing\n# footer\n";
        let rules = parse(text);
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].classes, ["a.B"]);
        assert_eq!(rules[0].line, 3);
    }

    #[test]
    fn summarize_counts_directives() {
        let text = "\
-keep class a.B { *; }
-keepclassmembers class a.B { void f(); }
-dontwarn a.**
-dontwarn b.**
-dontoptimize";
        assert_eq!(summarize(text), (2, 2, 1));
    }

    #[test]
    fn keep_rules_filters_other_directives() {
        let text = "-keep class a.B\n-dontwarn c.**\n-keepnames class d.E\n";
        let kept = keep_rules(text);
        assert_eq!(kept.len(), 2);
        assert!(kept.iter().all(|rule| rule.keep));
        assert_eq!(kept[0].classes, ["a.B"]);
        assert_eq!(kept[1].classes, ["d.E"]);
    }

    #[test]
    fn malformed_lines_are_tolerated() {
        // Missing class, stray text, and an unclosed block must not stop parsing.
        let text = "\
stray text
-keep
-keep class a.B {
    void f();
-keepnames class c.D";
        let rules = parse(text);
        assert_eq!(rules.len(), 3, "{rules:?}");
        assert!(rules[0].keep);
        assert!(rules[0].classes.is_empty());
        assert_eq!(rules[1].members, ["void f();"]);
        assert_eq!(rules[2].classes, ["c.D"]);
        assert_eq!(rules[2].line, 5);
    }
}
