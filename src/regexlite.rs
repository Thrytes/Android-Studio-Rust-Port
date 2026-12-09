//! A tiny backtracking regular-expression engine for the find bar.
//!
//! The editor's regex toggle only needs a small, predictable subset of the
//! usual syntax: literals, `.`, classes, anchors, the three quantifiers,
//! groups and alternation. Pulling a full regex crate into the IDE for that
//! would be overkill, so this module parses the pattern itself and runs it on
//! a small bytecode program with an explicit backtracking stack.
//!
//! All offsets are CHARACTER offsets (`Vec<char>` indices), matching the
//! editor's cursor and selection coordinates. The engine never panics:
//! malformed patterns come back as `Err`, and runaway backtracking is cut off
//! by a step budget instead of looping forever.

use std::collections::HashSet;

/// A matched range in character offsets. `end` is exclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Match {
    pub start: usize,
    pub end: usize,
}

/// Upper bound on VM instructions per match attempt. Guards against
/// catastrophic backtracking and empty repetition bodies (`(a?)*`).
const STEP_BUDGET: usize = 1_000_000;

/// Find every non-overlapping match of `pattern` in `text`, in order.
///
/// `case_insensitive` folds case per character, the same char-based rule the
/// plain-text search uses. An empty match advances by one character so the
/// scan always terminates.
pub fn find_all(pattern: &str, text: &str, case_insensitive: bool) -> Result<Vec<Match>, String> {
    let program = compile_pattern(pattern)?;
    let chars: Vec<char> = text.chars().collect();
    let vm = Vm {
        chars: &chars,
        case_insensitive,
    };
    let mut matches = Vec::new();
    let mut start = 0;
    while start <= chars.len() {
        match vm.run(&program, start) {
            Some(end) => {
                matches.push(Match { start, end });
                // Empty matches must move forward or the scan would never end.
                start = if end > start { end } else { start + 1 };
            }
            None => start += 1,
        }
    }
    Ok(matches)
}

/// Whether `pattern` matches anywhere in `text`.
pub fn is_match(pattern: &str, text: &str) -> Result<bool, String> {
    let program = compile_pattern(pattern)?;
    let chars: Vec<char> = text.chars().collect();
    let vm = Vm {
        chars: &chars,
        case_insensitive: false,
    };
    Ok((0..=chars.len()).any(|start| vm.run(&program, start).is_some()))
}

fn compile_pattern(pattern: &str) -> Result<Vec<Inst>, String> {
    let node = Parser::new(pattern).parse()?;
    let mut program = Vec::new();
    compile_node(&node, &mut program);
    program.push(Inst::Match);
    Ok(program)
}

/// Compare two characters, optionally folding case.
fn chars_eq(left: char, right: char, case_insensitive: bool) -> bool {
    if !case_insensitive {
        return left == right;
    }
    // The common ASCII path avoids allocating lowercase expansions.
    if left.is_ascii() && right.is_ascii() {
        left.eq_ignore_ascii_case(&right)
    } else {
        left.to_lowercase().eq(right.to_lowercase())
    }
}

// ---------------------------------------------------------------------------
// Parsing
// ---------------------------------------------------------------------------

/// Parsed pattern. Concat/Alt with a single child are collapsed at build time.
#[derive(Clone, Debug)]
enum Node {
    Literal(char),
    Any,
    Class(Class),
    Start,
    End,
    Concat(Vec<Node>),
    Alt(Vec<Node>),
    Repeat {
        node: Box<Node>,
        min: usize,
        max: Option<usize>,
    },
}

/// A character class: a union of terms, optionally negated.
#[derive(Clone, Debug)]
struct Class {
    negated: bool,
    terms: Vec<ClassTerm>,
}

/// One member of a class union. `Digit(true)` is `\D`, and so on.
#[derive(Clone, Debug)]
enum ClassTerm {
    Range(u32, u32),
    Digit(bool),
    Word(bool),
    Space(bool),
}

impl Class {
    fn matches(&self, c: char, case_insensitive: bool) -> bool {
        let mut hit = self.terms.iter().any(|term| term.matches(c));
        if !hit && case_insensitive {
            // A range like [a-z] must still catch 'A' when folding case.
            hit = c
                .to_lowercase()
                .any(|folded| self.terms.iter().any(|term| term.matches(folded)))
                || c.to_uppercase()
                    .any(|folded| self.terms.iter().any(|term| term.matches(folded)));
        }
        hit != self.negated
    }
}

impl ClassTerm {
    fn matches(&self, c: char) -> bool {
        match self {
            ClassTerm::Range(low, high) => {
                let code = c as u32;
                *low <= code && code <= *high
            }
            // `\d`, `\w`, `\s` and their negations. Unicode-aware through the
            // std char predicates rather than hard-coded ASCII tables.
            ClassTerm::Digit(negated) => c.is_numeric() != *negated,
            ClassTerm::Word(negated) => (c.is_alphanumeric() || c == '_') != *negated,
            ClassTerm::Space(negated) => c.is_whitespace() != *negated,
        }
    }
}

/// One element inside a class: a literal char or an expanded shorthand.
enum ClassItem {
    Char(char),
    Terms(Vec<ClassTerm>),
}

/// Recursive-descent parser over the pattern characters.
struct Parser {
    chars: Vec<char>,
    pos: usize,
}

impl Parser {
    fn new(pattern: &str) -> Self {
        Self {
            chars: pattern.chars().collect(),
            pos: 0,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn next(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += 1;
        Some(c)
    }

    fn eat(&mut self, expected: char) -> bool {
        if self.peek() == Some(expected) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn parse(mut self) -> Result<Node, String> {
        let node = self.parse_alt()?;
        match self.peek() {
            None => Ok(node),
            Some(')') => Err("unbalanced ')' in pattern".to_string()),
            Some(c) => Err(format!("unexpected '{c}' in pattern")),
        }
    }

    /// `alt := concat ('|' concat)*`
    fn parse_alt(&mut self) -> Result<Node, String> {
        let mut branches = vec![self.parse_concat()?];
        while self.eat('|') {
            branches.push(self.parse_concat()?);
        }
        if branches.len() == 1 {
            Ok(branches.remove(0))
        } else {
            Ok(Node::Alt(branches))
        }
    }

    /// `concat := repeat*` - stops at the group and alternation delimiters.
    fn parse_concat(&mut self) -> Result<Node, String> {
        let mut items = Vec::new();
        while let Some(c) = self.peek() {
            if c == ')' || c == '|' {
                break;
            }
            items.push(self.parse_repeat()?);
        }
        if items.len() == 1 {
            Ok(items.remove(0))
        } else {
            Ok(Node::Concat(items))
        }
    }

    /// `repeat := atom ('*' | '+' | '?')?`
    fn parse_repeat(&mut self) -> Result<Node, String> {
        let atom = self.parse_atom()?;
        let (min, max) = match self.peek() {
            Some('*') => (0, None),
            Some('+') => (1, None),
            Some('?') => (0, Some(1)),
            _ => return Ok(atom),
        };
        self.pos += 1;
        // Anchors are zero-width; quantifying them is meaningless.
        if matches!(&atom, Node::Start | Node::End) {
            return Err("quantifier after an anchor".to_string());
        }
        // A second quantifier (`a**`, `a*?`) has nothing left to repeat.
        if matches!(self.peek(), Some('*' | '+' | '?')) {
            return Err("quantifier has nothing to repeat".to_string());
        }
        Ok(Node::Repeat {
            node: Box::new(atom),
            min,
            max,
        })
    }

    fn parse_atom(&mut self) -> Result<Node, String> {
        let c = self
            .next()
            .ok_or_else(|| "unexpected end of pattern".to_string())?;
        match c {
            '(' => {
                if self.peek() == Some('?') {
                    return Err("group modifiers like '(?:' are not supported".to_string());
                }
                let inner = self.parse_alt()?;
                if !self.eat(')') {
                    return Err("unbalanced '(' in pattern".to_string());
                }
                Ok(inner)
            }
            '[' => self.parse_class(),
            '.' => Ok(Node::Any),
            '^' => Ok(Node::Start),
            '$' => Ok(Node::End),
            '\\' => self.parse_escape(),
            '*' | '+' | '?' => Err(format!("quantifier '{c}' has nothing to repeat")),
            ')' => Err("unbalanced ')' in pattern".to_string()),
            other => Ok(Node::Literal(other)),
        }
    }

    /// An escape outside a class: shorthand classes or a literal character.
    fn parse_escape(&mut self) -> Result<Node, String> {
        let c = self
            .next()
            .ok_or_else(|| "dangling '\\' at end of pattern".to_string())?;
        Ok(match c {
            'd' => Node::Class(Class {
                negated: false,
                terms: vec![ClassTerm::Digit(false)],
            }),
            'D' => Node::Class(Class {
                negated: false,
                terms: vec![ClassTerm::Digit(true)],
            }),
            'w' => Node::Class(Class {
                negated: false,
                terms: vec![ClassTerm::Word(false)],
            }),
            'W' => Node::Class(Class {
                negated: false,
                terms: vec![ClassTerm::Word(true)],
            }),
            's' => Node::Class(Class {
                negated: false,
                terms: vec![ClassTerm::Space(false)],
            }),
            'S' => Node::Class(Class {
                negated: false,
                terms: vec![ClassTerm::Space(true)],
            }),
            'n' => Node::Literal('\n'),
            't' => Node::Literal('\t'),
            'r' => Node::Literal('\r'),
            // Any other escaped character is that literal character.
            other => Node::Literal(other),
        })
    }

    /// `class := '[' '^'? item+ ']'`
    fn parse_class(&mut self) -> Result<Node, String> {
        let negated = self.eat('^');
        let mut terms = Vec::new();
        let mut first = true;
        loop {
            match self.peek() {
                None => return Err("unterminated character class '['".to_string()),
                // A ']' right after '[' (or '[^') is a literal, as usual.
                Some(']') if !first => {
                    self.pos += 1;
                    break;
                }
                _ => {}
            }
            first = false;
            match self.parse_class_item()? {
                ClassItem::Char(low) => {
                    // '-' starts a range only when a real character follows.
                    let range_end = self.peek() == Some('-')
                        && self
                            .chars
                            .get(self.pos + 1)
                            .copied()
                            .map_or(false, |next| next != ']');
                    if range_end {
                        self.pos += 1;
                        match self.parse_class_item()? {
                            ClassItem::Char(high) if high >= low => {
                                terms.push(ClassTerm::Range(low as u32, high as u32));
                            }
                            ClassItem::Char(_) => {
                                return Err("invalid character range".to_string())
                            }
                            ClassItem::Terms(mut extra) => {
                                // `[a-\d]`: '-' is literal and the escape expands.
                                terms.push(ClassTerm::Range(low as u32, low as u32));
                                terms.push(ClassTerm::Range('-' as u32, '-' as u32));
                                terms.append(&mut extra);
                            }
                        }
                    } else {
                        terms.push(ClassTerm::Range(low as u32, low as u32));
                    }
                }
                ClassItem::Terms(mut extra) => terms.append(&mut extra),
            }
        }
        Ok(Node::Class(Class { negated, terms }))
    }

    fn parse_class_item(&mut self) -> Result<ClassItem, String> {
        let c = self
            .next()
            .ok_or_else(|| "unterminated character class '['".to_string())?;
        if c != '\\' {
            return Ok(ClassItem::Char(c));
        }
        let escaped = self
            .next()
            .ok_or_else(|| "dangling '\\' in character class".to_string())?;
        Ok(match escaped {
            'd' => ClassItem::Terms(vec![ClassTerm::Digit(false)]),
            'D' => ClassItem::Terms(vec![ClassTerm::Digit(true)]),
            'w' => ClassItem::Terms(vec![ClassTerm::Word(false)]),
            'W' => ClassItem::Terms(vec![ClassTerm::Word(true)]),
            's' => ClassItem::Terms(vec![ClassTerm::Space(false)]),
            'S' => ClassItem::Terms(vec![ClassTerm::Space(true)]),
            'n' => ClassItem::Char('\n'),
            't' => ClassItem::Char('\t'),
            'r' => ClassItem::Char('\r'),
            other => ClassItem::Char(other),
        })
    }
}

// ---------------------------------------------------------------------------
// Compilation to a backtracking program
// ---------------------------------------------------------------------------

/// Compiled instruction. The VM walks this with an explicit backtrack stack,
/// so no pattern can overflow the call stack.
#[derive(Clone, Debug)]
enum Inst {
    Char(char),
    Any,
    Class(Class),
    Start,
    End,
    /// Try the first target; remember the second for backtracking.
    Split(usize, usize),
    Jmp(usize),
    Match,
}

fn compile_node(node: &Node, program: &mut Vec<Inst>) {
    match node {
        Node::Literal(c) => program.push(Inst::Char(*c)),
        Node::Any => program.push(Inst::Any),
        Node::Class(class) => program.push(Inst::Class(class.clone())),
        Node::Start => program.push(Inst::Start),
        Node::End => program.push(Inst::End),
        Node::Concat(items) => {
            for item in items {
                compile_node(item, program);
            }
        }
        Node::Alt(branches) => compile_alt(branches, program),
        Node::Repeat { node, min, max } => compile_repeat(node, *min, *max, program),
    }
}

/// Alternation: each non-final branch becomes `Split(body, next)`, with a
/// `Jmp` past the remaining branches after its body.
fn compile_alt(branches: &[Node], program: &mut Vec<Inst>) {
    let mut jumps = Vec::new();
    for (index, branch) in branches.iter().enumerate() {
        if index + 1 < branches.len() {
            let split = program.len();
            program.push(Inst::Split(0, 0));
            let body = program.len();
            compile_node(branch, program);
            jumps.push(program.len());
            program.push(Inst::Jmp(0));
            let next = program.len();
            program[split] = Inst::Split(body, next);
        } else {
            compile_node(branch, program);
        }
    }
    let end = program.len();
    for jump in jumps {
        program[jump] = Inst::Jmp(end);
    }
}

fn compile_repeat(node: &Node, min: usize, max: Option<usize>, program: &mut Vec<Inst>) {
    for _ in 0..min {
        compile_node(node, program);
    }
    match max {
        // Greedy star: prefer the loop body, fall back to leaving it.
        None => {
            let split = program.len();
            program.push(Inst::Split(0, 0));
            let body = program.len();
            compile_node(node, program);
            program.push(Inst::Jmp(split));
            let end = program.len();
            program[split] = Inst::Split(body, end);
        }
        // `?`: one Split per optional copy, all falling through to the end.
        Some(max) => {
            let mut splits = Vec::new();
            for _ in min..max {
                let split = program.len();
                program.push(Inst::Split(0, 0));
                splits.push(split);
                compile_node(node, program);
            }
            let end = program.len();
            for split in splits {
                program[split] = Inst::Split(split + 1, end);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Virtual machine
// ---------------------------------------------------------------------------

/// Backtracking matcher over the compiled program.
struct Vm<'a> {
    chars: &'a [char],
    case_insensitive: bool,
}

impl Vm<'_> {
    /// Run the program anchored at `start`; returns the preferred end position.
    fn run(&self, program: &[Inst], start: usize) -> Option<usize> {
        // (pc, pos) alternatives remembered for backtracking; LIFO keeps the
        // regex engine's preference order (greedy first, then alternatives).
        let mut stack = vec![(0, start)];
        // States already expanded in this attempt. Expanding a state twice
        // cannot discover anything new, and revisiting one is exactly what an
        // empty loop body (`(a?)*`) does forever - so skip the repeat and let
        // the exit alternative on the stack take over.
        let mut visited: HashSet<(usize, usize)> = HashSet::new();
        let mut steps = STEP_BUDGET;
        while let Some((mut pc, mut pos)) = stack.pop() {
            loop {
                if steps == 0 {
                    // Runaway backtracking: give up rather than hang the editor.
                    return None;
                }
                steps -= 1;
                if !visited.insert((pc, pos)) {
                    break;
                }
                match &program[pc] {
                    Inst::Char(expected) => {
                        if pos < self.chars.len()
                            && chars_eq(self.chars[pos], *expected, self.case_insensitive)
                        {
                            pos += 1;
                            pc += 1;
                        } else {
                            break;
                        }
                    }
                    Inst::Any => {
                        // '.' never crosses a line break.
                        if pos < self.chars.len() && self.chars[pos] != '\n' {
                            pos += 1;
                            pc += 1;
                        } else {
                            break;
                        }
                    }
                    Inst::Class(class) => {
                        if pos < self.chars.len()
                            && class.matches(self.chars[pos], self.case_insensitive)
                        {
                            pos += 1;
                            pc += 1;
                        } else {
                            break;
                        }
                    }
                    Inst::Start => {
                        if pos == 0 {
                            pc += 1;
                        } else {
                            break;
                        }
                    }
                    Inst::End => {
                        if pos == self.chars.len() {
                            pc += 1;
                        } else {
                            break;
                        }
                    }
                    Inst::Split(first, second) => {
                        stack.push((*second, pos));
                        pc = *first;
                    }
                    Inst::Jmp(target) => pc = *target,
                    Inst::Match => return Some(pos),
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ranges(pattern: &str, text: &str) -> Vec<(usize, usize)> {
        find_all(pattern, text, false)
            .unwrap()
            .into_iter()
            .map(|m| (m.start, m.end))
            .collect()
    }

    #[test]
    fn literals_match_exactly() {
        assert_eq!(
            ranges("cat", "cat scatter cat"),
            vec![(0, 3), (5, 8), (12, 15)]
        );
    }

    #[test]
    fn dot_matches_any_char_but_newline() {
        assert_eq!(ranges("a.c", "abc a c a\nc"), vec![(0, 3), (4, 7)]);
    }

    #[test]
    fn star_is_greedy() {
        assert_eq!(
            ranges("ab*c", "ac abc abbc axc"),
            vec![(0, 2), (3, 6), (7, 11)]
        );
    }

    #[test]
    fn plus_requires_one_repeat() {
        assert_eq!(ranges("ab+c", "ac abc abbc"), vec![(3, 6), (7, 11)]);
    }

    #[test]
    fn question_makes_one_optional() {
        assert_eq!(ranges("ab?c", "ac abc abbc"), vec![(0, 2), (3, 6)]);
    }

    #[test]
    fn class_matches_members_and_ranges() {
        assert_eq!(ranges("[a-c]+", "abc xyz cab"), vec![(0, 3), (8, 11)]);
        assert_eq!(ranges("[0-9]+", "a12b345"), vec![(1, 3), (4, 7)]);
    }

    #[test]
    fn negated_class_excludes_members() {
        assert_eq!(ranges("[^0-9 ]+", "ab 12 cd"), vec![(0, 2), (6, 8)]);
    }

    #[test]
    fn anchors_match_text_boundaries() {
        assert_eq!(ranges("^abc", "abcabc"), vec![(0, 3)]);
        assert_eq!(ranges("abc$", "abcabc"), vec![(3, 6)]);
        assert_eq!(ranges("^abc$", "abc"), vec![(0, 3)]);
        assert!(ranges("^abc$", "xabc").is_empty());
        assert_eq!(ranges("^", "ab"), vec![(0, 0)]);
        assert_eq!(ranges("$", "ab"), vec![(2, 2)]);
    }

    #[test]
    fn alternation_tries_branches_in_order() {
        assert_eq!(ranges("cat|dog", "cat dog cow"), vec![(0, 3), (4, 7)]);
        // Leftmost-first: the first branch wins over a longer second one.
        assert_eq!(ranges("a|ab", "ab"), vec![(0, 1)]);
    }

    #[test]
    fn groups_repeat_as_a_unit() {
        assert_eq!(ranges("(ab)+", "ababab x ab"), vec![(0, 6), (9, 11)]);
        assert_eq!(ranges("(cat|dog)s?", "cats dog"), vec![(0, 4), (5, 8)]);
    }

    #[test]
    fn escapes_match_shorthand_classes_and_literals() {
        assert_eq!(ranges("\\d+", "abc 123"), vec![(4, 7)]);
        assert_eq!(ranges("\\w+", "héllo wörld"), vec![(0, 5), (6, 11)]);
        assert_eq!(ranges("\\s+", "a  b\tc"), vec![(1, 3), (4, 5)]);
        assert_eq!(ranges("\\S+", "a  b"), vec![(0, 1), (3, 4)]);
        assert_eq!(ranges("\\.", "a.b"), vec![(1, 2)]);
        assert_eq!(ranges("\\\\", "a\\b"), vec![(1, 2)]);
    }

    #[test]
    fn case_insensitive_folds_case() {
        assert_eq!(
            find_all("hello", "Hello HELLO hello", true).unwrap().len(),
            3
        );
        assert_eq!(
            find_all("hello", "Hello HELLO hello", false)
                .unwrap()
                .len(),
            1
        );
        assert!(ranges("[a-z]+", "ABC").is_empty());
        assert_eq!(
            find_all("[a-z]+", "ABC", true).unwrap(),
            vec![Match { start: 0, end: 3 }]
        );
    }

    #[test]
    fn unicode_offsets_are_character_offsets() {
        assert_eq!(ranges("[éü]+", "héllo ünïcode"), vec![(1, 2), (6, 7)]);
        assert_eq!(ranges(".", "é"), vec![(0, 1)]);
        assert_eq!(
            find_all("héllo", "HÉLLO", true).unwrap(),
            vec![Match { start: 0, end: 5 }]
        );
    }

    #[test]
    fn empty_matches_advance_and_terminate() {
        assert_eq!(ranges("a*", "ba"), vec![(0, 0), (1, 2), (2, 2)]);
        // Nested optional repetition could loop forever; the scan must end.
        assert!(!find_all("(a?)*", "aaa", false).unwrap().is_empty());
    }

    #[test]
    fn is_match_checks_anywhere() {
        assert!(is_match("^\\d+$", "123").unwrap());
        assert!(!is_match("^\\d+$", "12a").unwrap());
        assert!(is_match("dog", "hotdog").unwrap());
    }

    #[test]
    fn invalid_patterns_are_errors() {
        assert!(find_all("(abc", "abc", false).is_err());
        assert!(find_all("[abc", "abc", false).is_err());
        assert!(find_all("abc\\", "abc", false).is_err());
        assert!(find_all("*abc", "abc", false).is_err());
    }
}
