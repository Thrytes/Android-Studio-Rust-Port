//! Inactive preprocessor regions for the editor.
//!
//! Changing a compile definition can switch off a whole branch of an
//! `#if`/`#ifdef`/`#ifndef` block. The editor greys such branches out, so this
//! module turns a document into `Region`s: one region per branch, including
//! `#else`, with the branch condition and whether it is currently active.
//!
//! Lines are 1-based and a region is inclusive: it starts at its directive
//! line and ends at the last line before the next directive of the same
//! conditional. Activity is evaluated against the `#define`s found in the same
//! document, and a branch is active only when every enclosing branch is active
//! too - hence the stack kept by `scan`.

/// One branch of a preprocessor conditional.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Region {
    /// 1-based line of the branch directive (`#if`, `#ifdef`, `#else`, ...).
    pub start_line: usize,
    /// 1-based last line of the branch body, inclusive.
    pub end_line: usize,
    /// Normalized condition text; an `#else` branch carries `!(...)`.
    pub condition: String,
    /// Whether the branch is compiled with the document's defines.
    pub active: bool,
}

/// Every conditionally compiled branch in `text`, with `active` set.
///
/// The defines come from the document itself (see `defines`), which is what
/// makes changing a `#define` flip the indicated branch.
pub fn active_regions(text: &str) -> Vec<Region> {
    let known = defines(text);
    scan(text, &known)
}

/// Every conditionally compiled branch in `text`.
///
/// Activity is computed by `active_regions`, so `parse` and `active_regions`
/// return the same annotated regions.
pub fn parse(text: &str) -> Vec<Region> {
    active_regions(text)
}

/// Names defined with `#define`, sorted and deduplicated.
///
/// A function-like macro (`#define MAX(a, b) ...`) defines its bare name
/// (`MAX`), because only the name matters for `defined(...)` tests.
pub fn defines(text: &str) -> Vec<String> {
    let mut names = Vec::new();
    for line in text.lines() {
        let Some((directive, rest)) = directive(line) else {
            continue;
        };
        if directive != "define" {
            continue;
        }
        if let Some(name) = identifier(rest) {
            names.push(name.to_string());
        }
    }
    names.sort();
    names.dedup();
    names
}

/// Evaluate a preprocessor condition against the defined names.
///
/// Supports `defined(X)`, bare `X`, `!X`, `X && Y`, `X || Y`, parentheses and
/// numeric literals (`0` is false, anything else true). An identifier that is
/// not in `defines` is false, which is also how unknown macro names behave in
/// the C preprocessor.
pub fn evaluate(condition: &str, defines: &[String]) -> bool {
    let tokens = tokenize(condition);
    let mut parser = Parser {
        tokens: &tokens,
        position: 0,
        defines,
    };
    parser.or_expression()
}

/// Lines strictly inside an inactive region.
///
/// The directive line itself stays visible in the editor, so only the body
/// (`start_line + 1 ..= end_line`) is reported. Overlapping inactive regions -
/// a branch inside another inactive branch - are merged into one sorted list.
pub fn inactive_lines(text: &str) -> Vec<usize> {
    let mut lines = Vec::new();
    for region in active_regions(text) {
        if region.active {
            continue;
        }
        lines.extend(region.start_line + 1..=region.end_line);
    }
    lines.sort_unstable();
    lines.dedup();
    lines
}

/// One-line description such as `3 region(s): 2 active, 1 inactive`.
pub fn summary(text: &str) -> String {
    let regions = active_regions(text);
    let active = regions.iter().filter(|region| region.active).count();
    format!(
        "{} region(s): {} active, {} inactive",
        regions.len(),
        active,
        regions.len() - active
    )
}

/// One open conditional while scanning.
struct Block {
    /// Activity of the branch that encloses this conditional.
    parent_active: bool,
    /// Condition that is true when any branch of this conditional was taken.
    chain: String,
    /// Activity of the branch currently open inside this conditional.
    active: bool,
    /// Index of the current branch in the result vector.
    region: usize,
}

/// Parse every branch and compute its activity from `defines`.
fn scan(text: &str, defines: &[String]) -> Vec<Region> {
    let mut regions: Vec<Region> = Vec::new();
    let mut blocks: Vec<Block> = Vec::new();
    let mut last_line = 0;
    for (index, line) in text.lines().enumerate() {
        let number = index + 1;
        last_line = number;
        let Some((word, rest)) = directive(line) else {
            continue;
        };
        match word {
            "if" | "ifdef" | "ifndef" => {
                let condition = condition_text(word, rest);
                // Why: a branch nested in an inactive branch is inactive even
                // when its own condition happens to be true.
                let parent_active = blocks.last().map(|block| block.active).unwrap_or(true);
                let active = parent_active && evaluate(&condition, defines);
                regions.push(Region {
                    start_line: number,
                    end_line: number,
                    condition: condition.clone(),
                    active,
                });
                blocks.push(Block {
                    parent_active,
                    chain: condition,
                    active,
                    region: regions.len() - 1,
                });
            }
            "elif" => {
                let Some(block) = blocks.last_mut() else {
                    continue;
                };
                close(&mut regions, block, number);
                let branch = condition_text("if", rest);
                // Why: an elif is taken only when no earlier branch was.
                let condition = format!("!({}) && ({})", block.chain, branch);
                let active = block.parent_active && evaluate(&condition, defines);
                block.chain = format!("({}) || ({})", block.chain, branch);
                block.active = active;
                regions.push(Region {
                    start_line: number,
                    end_line: number,
                    condition,
                    active,
                });
                block.region = regions.len() - 1;
            }
            "else" => {
                let Some(block) = blocks.last_mut() else {
                    continue;
                };
                close(&mut regions, block, number);
                let condition = format!("!({})", block.chain);
                let active = block.parent_active && evaluate(&condition, defines);
                block.active = active;
                regions.push(Region {
                    start_line: number,
                    end_line: number,
                    condition,
                    active,
                });
                block.region = regions.len() - 1;
            }
            "endif" => {
                if let Some(block) = blocks.pop() {
                    close(&mut regions, &block, number);
                }
            }
            _ => {}
        }
    }
    // Why: a conditional missing its #endif still greys its branch to the end
    // of the document instead of being dropped.
    for block in &blocks {
        let region = &mut regions[block.region];
        region.end_line = last_line.max(region.start_line);
    }
    regions
}

/// Finish the branch at `block.region`, which ends just before `directive_line`.
fn close(regions: &mut [Region], block: &Block, directive_line: usize) {
    let region = &mut regions[block.region];
    region.end_line = directive_line.saturating_sub(1).max(region.start_line);
}

/// Split a preprocessor line into its directive word and the remaining text.
fn directive(line: &str) -> Option<(&str, &str)> {
    let rest = line.trim_start().strip_prefix('#')?.trim_start();
    let end = rest
        .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
        .unwrap_or(rest.len());
    if end == 0 {
        return None;
    }
    Some((&rest[..end], rest[end..].trim()))
}

/// The first identifier in `text`, if it starts with a valid name character.
fn identifier(text: &str) -> Option<&str> {
    let text = text.trim_start();
    let end = text
        .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
        .unwrap_or(text.len());
    let name = &text[..end];
    let first = name.chars().next()?;
    if first.is_ascii_alphabetic() || first == '_' {
        Some(name)
    } else {
        None
    }
}

/// Normalized condition text for a branch directive.
fn condition_text(directive: &str, rest: &str) -> String {
    let rest = strip_comment(rest).trim();
    match directive {
        "ifdef" => format!("defined({})", identifier(rest).unwrap_or("")),
        "ifndef" => format!("!defined({})", identifier(rest).unwrap_or("")),
        _ => {
            // Why: an empty `#if` is invalid C and must not become `true`.
            if rest.is_empty() {
                "0".to_string()
            } else {
                rest.to_string()
            }
        }
    }
}

/// Drop a trailing `//` or `/*` comment from a directive tail.
///
/// Conditions live on one line, so a block comment is treated as running to
/// the end of that line.
fn strip_comment(text: &str) -> &str {
    let line = text.find("//").unwrap_or(text.len());
    let block = text.find("/*").unwrap_or(text.len());
    &text[..line.min(block)]
}

/// One lexical item of a condition.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Ident(String),
    Number(u64),
    Not,
    And,
    Or,
    Open,
    Close,
}

/// Split a condition into tokens, ignoring unknown punctuation.
fn tokenize(text: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            ch if ch.is_whitespace() => {}
            '!' => tokens.push(Token::Not),
            '(' => tokens.push(Token::Open),
            ')' => tokens.push(Token::Close),
            '&' => {
                if chars.peek() == Some(&'&') {
                    chars.next();
                }
                tokens.push(Token::And);
            }
            '|' => {
                if chars.peek() == Some(&'|') {
                    chars.next();
                }
                tokens.push(Token::Or);
            }
            ch if ch.is_ascii_digit() => {
                let mut value = ch.to_digit(10).unwrap_or(0) as u64;
                while let Some(next) = chars.peek().and_then(|ch| ch.to_digit(10)) {
                    value = value.saturating_mul(10).saturating_add(next as u64);
                    chars.next();
                }
                tokens.push(Token::Number(value));
            }
            ch if ch.is_ascii_alphabetic() || ch == '_' => {
                let mut name = String::new();
                name.push(ch);
                while let Some(&next) = chars.peek() {
                    if next.is_ascii_alphanumeric() || next == '_' {
                        name.push(next);
                        chars.next();
                    } else {
                        break;
                    }
                }
                tokens.push(Token::Ident(name));
            }
            // Why: stray punctuation (for example an unparsed comment) should
            // not make a define lookup panic; it is simply not part of a name.
            _ => {}
        }
    }
    tokens
}

/// Recursive-descent evaluator over `tokens`.
struct Parser<'a> {
    tokens: &'a [Token],
    position: usize,
    defines: &'a [String],
}

impl<'a> Parser<'a> {
    /// `||` has the lowest precedence.
    fn or_expression(&mut self) -> bool {
        let mut value = self.and_expression();
        while self.eat(&Token::Or) {
            // Why: both sides are pure lookups, so evaluating both is harmless
            // and keeps the parser loop simple.
            let right = self.and_expression();
            value = value || right;
        }
        value
    }

    /// `&&` binds tighter than `||`.
    fn and_expression(&mut self) -> bool {
        let mut value = self.unary_expression();
        while self.eat(&Token::And) {
            let right = self.unary_expression();
            value = value && right;
        }
        value
    }

    /// `!` binds tighter than `&&`.
    fn unary_expression(&mut self) -> bool {
        if self.eat(&Token::Not) {
            return !self.unary_expression();
        }
        self.primary()
    }

    fn primary(&mut self) -> bool {
        match self.next() {
            Some(Token::Open) => {
                let value = self.or_expression();
                self.eat(&Token::Close);
                value
            }
            Some(Token::Number(number)) => number != 0,
            Some(Token::Ident(name)) if name == "defined" => self.defined(),
            Some(Token::Ident(name)) => self.is_defined(&name),
            _ => false,
        }
    }

    /// Parse the operand of `defined`, with or without parentheses.
    fn defined(&mut self) -> bool {
        let parenthesized = self.eat(&Token::Open);
        let Some(Token::Ident(name)) = self.next() else {
            return false;
        };
        if parenthesized {
            self.eat(&Token::Close);
        }
        self.is_defined(&name)
    }

    fn is_defined(&self, name: &str) -> bool {
        self.defines.iter().any(|define| define.as_str() == name)
    }

    fn next(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.position)?.clone();
        self.position += 1;
        Some(token)
    }

    fn eat(&mut self, token: &Token) -> bool {
        if self.tokens.get(self.position) == Some(token) {
            self.position += 1;
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_splits_if_and_else() {
        let text = "#define DEBUG\n#if DEBUG\nlet x = 1;\n#else\nlet x = 2;\n#endif\n";
        let regions = parse(text);
        assert_eq!(regions.len(), 2);
        assert_eq!((regions[0].start_line, regions[0].end_line), (2, 3));
        assert_eq!(regions[0].condition, "DEBUG");
        assert!(regions[0].active);
        assert_eq!((regions[1].start_line, regions[1].end_line), (4, 5));
        assert_eq!(regions[1].condition, "!(DEBUG)");
        assert!(!regions[1].active);
    }

    #[test]
    fn parse_ifdef() {
        let text = "#define FEATURE\n#ifdef FEATURE\ncode\n#endif\n";
        let regions = parse(text);
        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].condition, "defined(FEATURE)");
        assert!(regions[0].active);
    }

    #[test]
    fn parse_ifndef() {
        let regions = parse("#ifndef MISSING\ncode\n#endif\n");
        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].condition, "!defined(MISSING)");
        assert!(regions[0].active);
    }

    #[test]
    fn nested_regions_need_every_enclosing_branch() {
        let text = "#define A\n#if A\n#if B\nx\n#else\ny\n#endif\n#endif\n";
        let regions = parse(text);
        assert_eq!(regions.len(), 3);
        assert!(regions[0].active);
        assert!(!regions[1].active);
        // The else of B is reached because A is active and B is not defined.
        assert!(regions[2].active);
        assert_eq!(regions[2].condition, "!(B)");
    }

    #[test]
    fn evaluate_defined() {
        let defines = vec!["FOO".to_string()];
        assert!(evaluate("defined(FOO)", &defines));
        assert!(!evaluate("defined(BAR)", &defines));
    }

    #[test]
    fn evaluate_not() {
        let defines = vec!["FOO".to_string()];
        assert!(!evaluate("!FOO", &defines));
        assert!(evaluate("!BAR", &defines));
        assert!(evaluate("!!FOO", &defines));
    }

    #[test]
    fn evaluate_and() {
        let defines = vec!["FOO".to_string(), "BAR".to_string()];
        assert!(evaluate("FOO && BAR", &defines));
        assert!(!evaluate("FOO && BAZ", &defines));
        assert!(evaluate("BAZ || FOO", &defines));
        assert!(evaluate("(FOO || BAZ) && BAR", &defines));
    }

    #[test]
    fn evaluate_unknown_identifier_is_false() {
        assert!(!evaluate("NOPE", &[]));
        assert!(!evaluate("NOPE && FOO", &["FOO".to_string()]));
        assert!(evaluate("1", &[]));
        assert!(!evaluate("0", &[]));
    }

    #[test]
    fn inactive_lines_skip_directives() {
        let text = "#if DEBUG\nkept out\n#else\nshown\n#endif\n";
        // DEBUG is not defined: line 2 is inactive, line 4 is the else body.
        assert_eq!(inactive_lines(text), vec![2]);
    }

    #[test]
    fn inactive_lines_merge_nested_regions() {
        let text = "#if A\n#if B\nx\n#endif\n#endif\n";
        // The inner directive lines are inside the inactive outer branch too.
        assert_eq!(inactive_lines(text), vec![2, 3, 4]);
    }

    #[test]
    fn summary_counts_regions() {
        let text = "#define A\n#if A\n#ifdef A\nx\n#endif\n#else\ny\n#endif\n";
        assert_eq!(summary(text), "3 region(s): 2 active, 1 inactive");
    }

    #[test]
    fn empty_text_has_nothing() {
        assert!(parse("").is_empty());
        assert!(active_regions("").is_empty());
        assert!(inactive_lines("").is_empty());
        assert!(defines("").is_empty());
        assert!(!evaluate("", &[]));
        assert_eq!(summary(""), "0 region(s): 0 active, 0 inactive");
    }

    #[test]
    fn defines_are_sorted_and_deduplicated() {
        let text = "#define B 1\n#define A\n#define B 2\n";
        assert_eq!(defines(text), vec!["A", "B"]);
    }

    #[test]
    fn unterminated_region_reaches_the_last_line() {
        let regions = parse("#if A\nx\ny\n");
        assert_eq!(regions.len(), 1);
        assert_eq!((regions[0].start_line, regions[0].end_line), (1, 3));
        assert!(!regions[0].active);
    }
}
