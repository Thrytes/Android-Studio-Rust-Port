//! Structural search templates, in the spirit of IntelliJ's Search Template.
//!
//! A template is plain text with `$name$` placeholders:
//!
//! - `$name$` matches one or more characters and binds them to `name`.
//! - `\$` is a literal dollar sign; every other character is literal.
//! - A name that occurs twice must match the same text both times.
//! - `$a$, $b$` (a placeholder, a comma, another placeholder) is an
//!   alternatives group: it matches text accepted by *any* member's
//!   constraint, and every member name is bound to the matched text.
//! - `$name:text=value$` only matches exactly `value`.
//! - `$name:regex=value$` only matches text fully accepted by a small
//!   regex-like matcher (literals, `.`, `\d`/`\w`/`\s` and their negations,
//!   `[...]` classes with ranges, `*`/`+`/`?` quantifiers, `|` alternation).
//!
//! Placeholders are greedy and backtrack: `$a$;` on `x ; y ;` takes
//! `x ; y ` so the literal `;` can match the last semicolon. Matching runs
//! both forwards from every start position ([`find_all`]) and inside the
//! regex constraints with a step budget, so pathological input always
//! terminates instead of hanging or overflowing the stack.
//!
//! All offsets in [`Match`] are CHARACTER offsets (`Vec<char>` indices),
//! matching the editor's cursor and selection coordinates. The module never
//! panics: malformed templates come back as `Err`, everything else is
//! best-effort matching.

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// A compiled structural search template. Build one with [`compile`].
#[derive(Clone, Debug)]
pub struct Pattern {
    nodes: Vec<Node>,
}

/// One match of a [`Pattern`], in character offsets. `end` is exclusive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    pub start: usize,
    pub end: usize,
    /// Variables bound by this match, in the order they were first bound.
    /// A variable that occurs several times appears once.
    pub bindings: Vec<(String, String)>,
}

/// Compile a template into a [`Pattern`].
///
/// Malformed templates are rejected: empty templates, unclosed `$`, empty or
/// invalid variable names, and unknown or broken constraints.
pub fn compile(template: &str) -> Result<Pattern, String> {
    let chars: Vec<char> = template.chars().collect();
    if chars.is_empty() {
        return Err("empty search template".to_string());
    }
    let mut nodes = Vec::new();
    let mut literal = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' && i + 1 < chars.len() && chars[i + 1] == '$' {
            literal.push('$');
            i += 2;
        } else if c == '$' {
            if !literal.is_empty() {
                nodes.push(Node::Literal(std::mem::take(&mut literal)));
            }
            let (variable, next) = parse_variable(&chars, i)?;
            let mut group = vec![variable];
            i = next;
            // `$a$, $b$` is one alternatives group. The comma only groups
            // when another placeholder follows it; otherwise it stays literal.
            loop {
                let mut comma = i;
                while comma < chars.len() && chars[comma] == ' ' {
                    comma += 1;
                }
                if comma >= chars.len() || chars[comma] != ',' {
                    break;
                }
                let mut next_var = comma + 1;
                while next_var < chars.len() && chars[next_var] == ' ' {
                    next_var += 1;
                }
                if next_var >= chars.len() || chars[next_var] != '$' {
                    break;
                }
                let (variable, next) = parse_variable(&chars, next_var)?;
                group.push(variable);
                i = next;
            }
            nodes.push(Node::Variables(group));
        } else {
            literal.push(c);
            i += 1;
        }
    }
    if !literal.is_empty() {
        nodes.push(Node::Literal(literal));
    }
    Ok(Pattern { nodes })
}

/// Find every non-overlapping match of `pattern` in `text`, left to right.
///
/// Matches are CHARACTER offsets. Each match is taken greedily (a placeholder
/// takes as much as the rest of the pattern allows), and scanning resumes at
/// the end of the previous match.
pub fn find_all(pattern: &Pattern, text: &str) -> Vec<Match> {
    let chars: Vec<char> = text.chars().collect();
    let mut matches = Vec::new();
    let mut start = 0;
    while start <= chars.len() {
        match pattern.match_at(&chars, start) {
            Some((end, bindings)) => {
                matches.push(Match {
                    start,
                    end,
                    bindings,
                });
                // A match always consumes at least one character, but guard
                // anyway so an empty match can never spin the scan forever.
                start = if end > start { end } else { start + 1 };
            }
            None => start += 1,
        }
    }
    matches
}

/// Substitute `$name$` placeholders in `replacement` with bound values.
///
/// `\$` stays a literal dollar. A placeholder with no binding is left as
/// written, so a typo is visible instead of silently deleting text.
pub fn render_replacement(replacement: &str, bindings: &[(String, String)]) -> String {
    let chars: Vec<char> = replacement.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '\\' && chars.get(i + 1) == Some(&'$') {
            out.push('$');
            i += 2;
            continue;
        }
        if chars[i] == '$' {
            if let Some(end) = chars[i + 1..].iter().position(|&c| c == '$') {
                let name: String = chars[i + 1..i + 1 + end].iter().collect();
                if let Some((_, value)) = bindings.iter().find(|(key, _)| key == &name) {
                    out.push_str(value);
                    i += end + 2;
                    continue;
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// Replace every match of `pattern` with `replacement`, returning the text and
/// how many matches were rewritten.
///
/// The replacement is rendered per match from its own bindings, so different
/// matches can produce different text. Matching is exactly [`find_all`].
pub fn replace_all(pattern: &Pattern, replacement: &str, text: &str) -> (String, usize) {
    let matches = find_all(pattern, text);
    if matches.is_empty() {
        return (text.to_string(), 0);
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out: Vec<char> = Vec::with_capacity(chars.len());
    let mut copied = 0;
    for found in &matches {
        out.extend(chars[copied..found.start].iter());
        out.extend(render_replacement(replacement, &found.bindings).chars());
        copied = found.end;
    }
    out.extend(chars[copied..].iter());
    (out.into_iter().collect(), matches.len())
}

// ---------------------------------------------------------------------------
// Template model
// ---------------------------------------------------------------------------

/// Upper bound on recursion steps per match attempt. Placeholder lengths are
/// tried by backtracking, which is exponential in the worst case; the budget
/// turns that into "no match" instead of a hang.
const MATCH_STEP_BUDGET: usize = 1_000_000;

/// Upper bound on steps per regex constraint attempt (see [`MATCH_STEP_BUDGET`]).
const REGEX_STEP_BUDGET: usize = 100_000;

#[derive(Clone, Debug)]
enum Node {
    /// Exact text.
    Literal(String),
    /// A placeholder, or the members of a `$a$, $b$` alternatives group.
    Variables(Vec<Variable>),
}

#[derive(Clone, Debug)]
struct Variable {
    name: String,
    constraint: Option<Constraint>,
}

#[derive(Clone, Debug)]
enum Constraint {
    /// `text=...`: the candidate must equal this string.
    Text(String),
    /// `regex=...`: the candidate must fully match this pattern.
    Regex(Regex),
}

impl Constraint {
    fn accepts(&self, candidate: &[char]) -> bool {
        match self {
            Constraint::Text(expected) => expected.chars().eq(candidate.iter().copied()),
            Constraint::Regex(regex) => regex.matches(candidate),
        }
    }
}

fn parse_variable(chars: &[char], start: usize) -> Result<(Variable, usize), String> {
    debug_assert_eq!(chars[start], '$');
    let mut i = start + 1;
    while i < chars.len() {
        if chars[i] == '\\' {
            // An escaped character (typically `\$`) is part of the content.
            i += 2;
            continue;
        }
        if chars[i] == '$' {
            break;
        }
        i += 1;
    }
    if i >= chars.len() {
        return Err(format!("unclosed placeholder starting at character {start}"));
    }
    let content: String = chars[start + 1..i].iter().collect();
    let end = i + 1;
    if content.is_empty() {
        return Err(format!("empty placeholder at character {start}"));
    }
    let (name, constraint) = match content.split_once(':') {
        Some((name, rest)) => (name.to_string(), Some(parse_constraint(rest)?)),
        None => (content, None),
    };
    if !valid_name(&name) {
        return Err(format!(
            "invalid placeholder name `{name}` (letters, digits and `_`, not starting with a digit)"
        ));
    }
    Ok((
        Variable {
            name,
            constraint,
        },
        end,
    ))
}

fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(c) if c.is_alphabetic() || c == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_alphanumeric() || c == '_')
}

fn parse_constraint(source: &str) -> Result<Constraint, String> {
    if let Some(text) = source.strip_prefix("text=") {
        Ok(Constraint::Text(unescape_text(text)))
    } else if let Some(regex) = source.strip_prefix("regex=") {
        if regex.is_empty() {
            return Err("empty regex constraint".to_string());
        }
        Ok(Constraint::Regex(parse_regex(regex)?))
    } else if source.is_empty() {
        Err("empty constraint".to_string())
    } else {
        Err(format!(
            "unknown constraint `{source}` (expected text=... or regex=...)"
        ))
    }
}

/// `text=` values are literal except that `\$` produces a dollar sign (the
/// template scanner needs the escape to find the closing `$`).
fn unescape_text(source: &str) -> String {
    let mut out = String::new();
    let mut chars = source.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('$') => out.push('$'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Matching
// ---------------------------------------------------------------------------

impl Pattern {
    fn match_at(&self, text: &[char], start: usize) -> Option<(usize, Vec<(String, String)>)> {
        let mut bindings = Vec::new();
        let mut budget = MATCH_STEP_BUDGET;
        let end = self.match_from(text, 0, start, &mut bindings, &mut budget)?;
        Some((end, bindings))
    }

    fn match_from(
        &self,
        text: &[char],
        node: usize,
        pos: usize,
        bindings: &mut Vec<(String, String)>,
        budget: &mut usize,
    ) -> Option<usize> {
        if node == self.nodes.len() {
            return Some(pos);
        }
        if *budget == 0 {
            return None;
        }
        *budget -= 1;
        match &self.nodes[node] {
            Node::Literal(literal) => {
                let mut at = pos;
                for expected in literal.chars() {
                    if at >= text.len() || text[at] != expected {
                        return None;
                    }
                    at += 1;
                }
                self.match_from(text, node + 1, at, bindings, budget)
            }
            Node::Variables(variables) => {
                // Greedy: try the longest candidate first, then backtrack.
                // Placeholders always consume at least one character.
                for len in (1..=text.len() - pos).rev() {
                    if *budget == 0 {
                        return None;
                    }
                    *budget -= 1;
                    let candidate: String = text[pos..pos + len].iter().collect();
                    if !variables_accept(variables, &candidate, bindings) {
                        continue;
                    }
                    let saved = bindings.len();
                    for variable in variables {
                        if !bindings.iter().any(|(name, _)| name == &variable.name) {
                            bindings.push((variable.name.clone(), candidate.clone()));
                        }
                    }
                    if let Some(end) = self.match_from(text, node + 1, pos + len, bindings, budget) {
                        return Some(end);
                    }
                    bindings.truncate(saved);
                }
                None
            }
        }
    }
}

/// Whether a candidate can be taken by one occurrence of a placeholder group.
///
/// Already-bound names force equality (the repeated-placeholder rule). If any
/// member carries a constraint, the candidate must satisfy at least one of
/// them, because the members are alternatives.
fn variables_accept(
    variables: &[Variable],
    candidate: &str,
    bindings: &[(String, String)],
) -> bool {
    for variable in variables {
        if let Some((_, bound)) = bindings.iter().find(|(name, _)| name == &variable.name) {
            if bound != candidate {
                return false;
            }
        }
    }
    let chars: Vec<char> = candidate.chars().collect();
    let mut constraints = variables
        .iter()
        .filter_map(|variable| variable.constraint.as_ref());
    match constraints.next() {
        None => true,
        Some(first) => {
            if first.accepts(&chars) {
                return true;
            }
            constraints.any(|constraint| constraint.accepts(&chars))
        }
    }
}

// ---------------------------------------------------------------------------
// Regex-ish constraint matcher
// ---------------------------------------------------------------------------

/// A parsed `regex=` constraint. Matching is always full-string: the whole
/// placeholder candidate must be accepted, like `Pattern.matches` in Java.
#[derive(Clone, Debug)]
struct Regex {
    alternatives: Vec<Vec<ReAtom>>,
}

#[derive(Clone, Debug)]
struct ReAtom {
    term: ReTerm,
    quantifier: Quantifier,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Quantifier {
    One,
    Optional,
    Star,
    Plus,
}

#[derive(Clone, Debug)]
enum ReTerm {
    Literal(char),
    Any,
    Class {
        negated: bool,
        items: Vec<ClassItem>,
    },
}

#[derive(Clone, Debug)]
enum ClassItem {
    Char(char),
    Range(char, char),
    /// `\d`, or `\D` when the flag is set.
    Digit(bool),
    /// `\w`, or `\W` when the flag is set.
    Word(bool),
    /// `\s`, or `\S` when the flag is set.
    Space(bool),
}

impl Regex {
    fn matches(&self, text: &[char]) -> bool {
        self.alternatives.iter().any(|sequence| {
            let mut budget = REGEX_STEP_BUDGET;
            match_sequence(sequence, 0, text, 0, &mut budget)
        })
    }
}

fn parse_regex(source: &str) -> Result<Regex, String> {
    let chars: Vec<char> = source.chars().collect();
    let mut pos = 0;
    let mut alternatives = Vec::new();
    loop {
        alternatives.push(parse_regex_sequence(&chars, &mut pos)?);
        if pos < chars.len() && chars[pos] == '|' {
            pos += 1;
        } else {
            break;
        }
    }
    if pos != chars.len() {
        return Err(format!(
            "unexpected `{}` in regex constraint",
            chars[pos]
        ));
    }
    Ok(Regex { alternatives })
}

fn parse_regex_sequence(chars: &[char], pos: &mut usize) -> Result<Vec<ReAtom>, String> {
    let mut atoms = Vec::new();
    while *pos < chars.len() && chars[*pos] != '|' {
        let term = parse_regex_term(chars, pos)?;
        let quantifier = if *pos < chars.len() {
            match chars[*pos] {
                '*' => {
                    *pos += 1;
                    Quantifier::Star
                }
                '+' => {
                    *pos += 1;
                    Quantifier::Plus
                }
                '?' => {
                    *pos += 1;
                    Quantifier::Optional
                }
                _ => Quantifier::One,
            }
        } else {
            Quantifier::One
        };
        atoms.push(ReAtom { term, quantifier });
    }
    Ok(atoms)
}

fn parse_regex_term(chars: &[char], pos: &mut usize) -> Result<ReTerm, String> {
    let c = chars[*pos];
    match c {
        '.' => {
            *pos += 1;
            Ok(ReTerm::Any)
        }
        '[' => parse_class(chars, pos),
        '\\' => {
            *pos += 1;
            parse_escape(chars, pos)
        }
        '*' | '+' | '?' => Err(format!("`{c}` has nothing to repeat")),
        _ => {
            *pos += 1;
            Ok(ReTerm::Literal(c))
        }
    }
}

fn parse_escape(chars: &[char], pos: &mut usize) -> Result<ReTerm, String> {
    if *pos >= chars.len() {
        return Err("trailing `\\` in regex constraint".to_string());
    }
    let c = chars[*pos];
    *pos += 1;
    Ok(match c {
        'd' => ReTerm::Class {
            negated: false,
            items: vec![ClassItem::Digit(false)],
        },
        'D' => ReTerm::Class {
            negated: false,
            items: vec![ClassItem::Digit(true)],
        },
        'w' => ReTerm::Class {
            negated: false,
            items: vec![ClassItem::Word(false)],
        },
        'W' => ReTerm::Class {
            negated: false,
            items: vec![ClassItem::Word(true)],
        },
        's' => ReTerm::Class {
            negated: false,
            items: vec![ClassItem::Space(false)],
        },
        'S' => ReTerm::Class {
            negated: false,
            items: vec![ClassItem::Space(true)],
        },
        'n' => ReTerm::Literal('\n'),
        't' => ReTerm::Literal('\t'),
        'r' => ReTerm::Literal('\r'),
        other => ReTerm::Literal(other),
    })
}

fn parse_class(chars: &[char], pos: &mut usize) -> Result<ReTerm, String> {
    *pos += 1; // '['
    let mut negated = false;
    if *pos < chars.len() && chars[*pos] == '^' {
        negated = true;
        *pos += 1;
    }
    let mut items = Vec::new();
    let mut first = true;
    while *pos < chars.len() {
        let c = chars[*pos];
        if c == ']' && !first {
            *pos += 1;
            return Ok(ReTerm::Class { negated, items });
        }
        first = false;
        let low = if c == '\\' {
            *pos += 1;
            if *pos >= chars.len() {
                return Err("trailing `\\` in character class".to_string());
            }
            let escaped = chars[*pos];
            *pos += 1;
            match escaped {
                'd' => {
                    items.push(ClassItem::Digit(false));
                    continue;
                }
                'D' => {
                    items.push(ClassItem::Digit(true));
                    continue;
                }
                'w' => {
                    items.push(ClassItem::Word(false));
                    continue;
                }
                'W' => {
                    items.push(ClassItem::Word(true));
                    continue;
                }
                's' => {
                    items.push(ClassItem::Space(false));
                    continue;
                }
                'S' => {
                    items.push(ClassItem::Space(true));
                    continue;
                }
                'n' => '\n',
                't' => '\t',
                'r' => '\r',
                other => other,
            }
        } else {
            *pos += 1;
            c
        };
        if *pos + 1 < chars.len() && chars[*pos] == '-' && chars[*pos + 1] != ']' {
            let high = chars[*pos + 1];
            *pos += 2;
            if high < low {
                return Err(format!("invalid character range `{low}-{high}`"));
            }
            items.push(ClassItem::Range(low, high));
        } else {
            items.push(ClassItem::Char(low));
        }
    }
    Err("unterminated character class".to_string())
}

/// Greedy backtracking match of `sequence[index..]` against `text[pos..]`.
fn match_sequence(
    sequence: &[ReAtom],
    index: usize,
    text: &[char],
    pos: usize,
    budget: &mut usize,
) -> bool {
    if index == sequence.len() {
        return pos == text.len();
    }
    if *budget == 0 {
        return false;
    }
    *budget -= 1;
    let atom = &sequence[index];
    let (min, max) = match atom.quantifier {
        Quantifier::One => (1, 1),
        Quantifier::Optional => (0, 1),
        Quantifier::Star => (0, usize::MAX),
        Quantifier::Plus => (1, usize::MAX),
    };
    let max = max.min(text.len() - pos);
    let mut count = 0;
    while count < max && term_matches(&atom.term, text[pos + count]) {
        count += 1;
    }
    if count < min {
        return false;
    }
    let mut take = count;
    loop {
        if match_sequence(sequence, index + 1, text, pos + take, budget) {
            return true;
        }
        if take == min {
            return false;
        }
        take -= 1;
    }
}

fn term_matches(term: &ReTerm, c: char) -> bool {
    match term {
        ReTerm::Literal(expected) => *expected == c,
        ReTerm::Any => true,
        ReTerm::Class { negated, items } => {
            let hit = items.iter().any(|item| class_item_matches(item, c));
            hit != *negated
        }
    }
}

fn class_item_matches(item: &ClassItem, c: char) -> bool {
    match item {
        ClassItem::Char(expected) => *expected == c,
        ClassItem::Range(low, high) => *low <= c && c <= *high,
        ClassItem::Digit(negated) => c.is_ascii_digit() != *negated,
        ClassItem::Word(negated) => (c.is_alphanumeric() || c == '_') != *negated,
        ClassItem::Space(negated) => c.is_whitespace() != *negated,
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn spans(pattern: &Pattern, text: &str) -> Vec<(usize, usize)> {
        find_all(pattern, text)
            .into_iter()
            .map(|m| (m.start, m.end))
            .collect()
    }

    fn pairs(values: &[(&str, &str)]) -> Vec<(String, String)> {
        values
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect()
    }

    #[test]
    fn placeholder_matches_nonempty_run() {
        let pattern = compile("let $x:regex=[a-z]+$ = 1;").unwrap();
        let matches = find_all(&pattern, "let a = 1; let b = 1;");
        assert_eq!(
            matches
                .iter()
                .map(|m| (m.start, m.end))
                .collect::<Vec<_>>(),
            vec![(0, 10), (11, 21)]
        );
        assert_eq!(matches[0].bindings, pairs(&[("x", "a")]));
        assert_eq!(matches[1].bindings, pairs(&[("x", "b")]));
    }

    #[test]
    fn placeholders_are_greedy_and_backtrack() {
        // Greedy: the semicolon literal binds to the LAST semicolon.
        let pattern = compile("$a$;").unwrap();
        let matches = find_all(&pattern, "x ; y ;");
        assert_eq!(
            matches
                .iter()
                .map(|m| (m.start, m.end))
                .collect::<Vec<_>>(),
            vec![(0, 7)]
        );
        assert_eq!(matches[0].bindings, pairs(&[("a", "x ; y ")]));

        // Backtracking: the first placeholder gives up one char so the
        // second placeholder still has something to match.
        let pattern = compile("$a$$b$").unwrap();
        let matches = find_all(&pattern, "xy");
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].bindings, pairs(&[("a", "x"), ("b", "y")]));
    }

    #[test]
    fn repeated_placeholder_must_bind_equal_text() {
        let pattern = compile("$x$ == $x$").unwrap();
        let matches = find_all(&pattern, "a == a b == c");
        assert_eq!(
            matches
                .iter()
                .map(|m| (m.start, m.end))
                .collect::<Vec<_>>(),
            vec![(0, 6)]
        );
        assert_eq!(matches[0].bindings, pairs(&[("x", "a")]));
    }

    #[test]
    fn text_constraint_matches_exactly() {
        let pattern = compile("$kw:text=fn$ $name:regex=[a-z]+$").unwrap();
        let matches = find_all(&pattern, "fn abc let def fn ghi");
        assert_eq!(
            matches
                .iter()
                .map(|m| (m.start, m.end))
                .collect::<Vec<_>>(),
            vec![(0, 6), (15, 21)]
        );
        assert_eq!(matches[1].bindings, pairs(&[("kw", "fn"), ("name", "ghi")]));
    }

    #[test]
    fn regex_constraint_matches_whole_candidate() {
        let pattern = compile("$n:regex=\\d+$ items").unwrap();
        assert_eq!(
            spans(&pattern, "12 items x items 7 items"),
            vec![(0, 8), (17, 24)]
        );
    }

    #[test]
    fn regex_constraint_supports_classes_alternation_and_shorthand() {
        let pattern = compile("$v:regex=[A-Z][a-z]+|\\d+$").unwrap();
        let matches = find_all(&pattern, "Foo foo 42");
        assert_eq!(
            matches
                .iter()
                .map(|m| (m.start, m.end))
                .collect::<Vec<_>>(),
            vec![(0, 3), (8, 10)]
        );
        assert_eq!(matches[0].bindings, pairs(&[("v", "Foo")]));
        assert_eq!(matches[1].bindings, pairs(&[("v", "42")]));
    }

    #[test]
    fn alternatives_group_matches_any_member() {
        let pattern = compile("$num:regex=\\d+$, $word:regex=[a-z]+$!").unwrap();
        let matches = find_all(&pattern, "12! ab! !! 7!");
        assert_eq!(
            matches
                .iter()
                .map(|m| (m.start, m.end))
                .collect::<Vec<_>>(),
            vec![(0, 3), (4, 7), (11, 13)]
        );
        // Every member name binds to the same matched text.
        assert_eq!(
            matches[0].bindings,
            pairs(&[("num", "12"), ("word", "12")])
        );
        assert_eq!(
            matches[1].bindings,
            pairs(&[("num", "ab"), ("word", "ab")])
        );
    }

    #[test]
    fn unicode_offsets_are_character_offsets() {
        let pattern = compile("«$inner$»").unwrap();
        let matches = find_all(&pattern, "x «héllo» y");
        assert_eq!(
            matches
                .iter()
                .map(|m| (m.start, m.end))
                .collect::<Vec<_>>(),
            vec![(2, 9)]
        );
        assert_eq!(matches[0].bindings, pairs(&[("inner", "héllo")]));

        // Byte offsets would differ after the two-byte « and é.
        let pattern = compile("«$inner:regex=\\w+$»").unwrap();
        assert_eq!(spans(&pattern, "«é» «ab»"), vec![(0, 3), (4, 8)]);
    }

    #[test]
    fn escaped_dollar_is_literal() {
        let pattern = compile("cost: \\$5").unwrap();
        assert_eq!(
            spans(&pattern, "cost: $5 and cost: $5 again"),
            vec![(0, 8), (13, 21)]
        );

        // `\$` inside a constraint is unescaped for text matching.
        let pattern = compile("$price:text=\\$5$").unwrap();
        let matches = find_all(&pattern, "cost $5 or $6");
        assert_eq!(
            matches
                .iter()
                .map(|m| (m.start, m.end))
                .collect::<Vec<_>>(),
            vec![(5, 7)]
        );
    }

    #[test]
    fn multiple_matches_are_non_overlapping() {
        let pattern = compile("$w:regex=\\w+$").unwrap();
        let matches = find_all(&pattern, "héllo wörld");
        assert_eq!(
            matches
                .iter()
                .map(|m| (m.start, m.end))
                .collect::<Vec<_>>(),
            vec![(0, 5), (6, 11)]
        );
        assert_eq!(matches[0].bindings, pairs(&[("w", "héllo")]));
    }

    #[test]
    fn malformed_templates_are_errors() {
        assert!(compile("").is_err());
        assert!(compile("$").is_err());
        assert!(compile("$abc").is_err());
        assert!(compile("$ $").is_err());
        assert!(compile("$1a$").is_err());
        assert!(compile("$a:$").is_err());
        assert!(compile("$a:bogus=x$").is_err());
        assert!(compile("$a:regex=*x$").is_err());
        assert!(compile("$a:regex=[abc$").is_err());
        assert!(compile("$a$, $").is_err());
        // A comma with no placeholder after it is just literal text.
        assert!(compile("$a$,").is_ok());
    }

    #[test]
    fn empty_regex_constraint_is_an_error() {
        assert!(compile("$a:regex=$").is_err());
        assert!(compile("$a:text=any$").is_ok());
    }

    #[test]
    fn odd_input_never_panics() {
        let templates = [
            "$",
            "$a",
            "$a$",
            "$a:$",
            "\\$",
            "$a:regex=[$",
            "$a:text=\\$",
            "$$",
            "$a$$b$",
            "$a$, $b$",
        ];
        let texts = ["", "$", "\\", "é", "a b", "$a$", "«»"];
        for template in templates {
            if let Ok(pattern) = compile(template) {
                for text in texts {
                    let _ = find_all(&pattern, text);
                }
            }
        }
    }

    #[test]
    fn placeholder_needs_at_least_one_character() {
        let pattern = compile("$a$").unwrap();
        assert!(find_all(&pattern, "").is_empty());
        assert_eq!(spans(&pattern, "x"), vec![(0, 1)]);
    }

    #[test]
    fn regex_edge_constructs() {
        // A leading `]` inside a class is a literal, and the class is negated.
        let pattern = compile("$a:regex=[^]]+$").unwrap();
        assert_eq!(spans(&pattern, "abc ]"), vec![(0, 4)]);
        // Ranges, escapes and quantifiers together.
        let pattern = compile("$a:regex=[a-c]\\d+$").unwrap();
        assert_eq!(spans(&pattern, "b12 c3 d4 a"), vec![(0, 3), (4, 6)]);
        // `\$` inside the constraint matches a literal dollar sign.
        let pattern = compile("$a:regex=\\$$").unwrap();
        assert_eq!(spans(&pattern, "$ x $"), vec![(0, 1), (4, 5)]);
        // An empty alternative matches only the empty candidate, and
        // placeholders never take an empty candidate.
        let pattern = compile("$a:regex=x|$").unwrap();
        assert!(find_all(&pattern, "").is_empty());
        assert_eq!(spans(&pattern, "x"), vec![(0, 1)]);
        // Invalid range and unterminated class are compile errors.
        assert!(compile("$a:regex=[z-a]$").is_err());
        assert!(compile("$a:regex=[ab$").is_err());
    }

    #[test]
    fn multibyte_template_and_text_round_trip() {
        let pattern = compile("日本$語$。").unwrap();
        let matches = find_all(&pattern, "x日本ご語。y");
        assert_eq!(matches.len(), 1);
        // Greedy: the placeholder takes as much as the trailing 。 allows.
        assert_eq!(matches[0].bindings, pairs(&[("語", "ご語")]));
        // Character offsets, not bytes: 日本 is two chars, ご語 two more.
        assert_eq!((matches[0].start, matches[0].end), (1, 6));
    }

    #[test]
    fn unicode_names_classes_and_negated_shorthand() {
        // Placeholder names may be alphabetic in any script.
        let pattern = compile("$名前$!").unwrap();
        let matches = find_all(&pattern, "ab!");
        assert_eq!(matches[0].bindings, pairs(&[("名前", "ab")]));

        // Unicode range class.
        let pattern = compile("$g:regex=[α-ω]+$").unwrap();
        assert_eq!(spans(&pattern, "αβγ xδ"), vec![(0, 3), (5, 6)]);

        // Negated shorthands inside and outside classes.
        let pattern = compile("$a:regex=\\D+$").unwrap();
        assert_eq!(spans(&pattern, "ab12"), vec![(0, 2)]);
        let pattern = compile("$a:regex=[^\\d]+$").unwrap();
        assert_eq!(spans(&pattern, "ab12"), vec![(0, 2)]);
    }

    #[test]
    fn text_constraint_handles_unicode_and_escapes() {
        let pattern = compile("$v:text=hé\\$llo$!").unwrap();
        let matches = find_all(&pattern, "x hé$llo! y");
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].bindings, pairs(&[("v", "hé$llo")]));
    }

    /// Deterministic linear congruential generator, so the fuzz tests replay
    /// the exact same mutations on every run.
    struct Lcg(u64);

    impl Lcg {
        fn new(seed: u64) -> Self {
            Self(seed)
        }

        fn next(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            self.0
        }

        fn below(&mut self, bound: usize) -> usize {
            (self.next() >> 33) as usize % bound.max(1)
        }
    }

    /// Apply pseudo-random char mutations: replacement, insertion, deletion
    /// and truncation.
    fn mutate(sample: &str, rng: &mut Lcg, rounds: usize) -> String {
        let mut chars: Vec<char> = sample.chars().collect();
        let alphabet: Vec<char> = "$\\:text=regex[]()*+?|.-^dDsSwW abc123,é«»\t".chars().collect();
        for _ in 0..rounds {
            match rng.below(5) {
                0 if !chars.is_empty() => {
                    let index = rng.below(chars.len());
                    chars[index] = alphabet[rng.below(alphabet.len())];
                }
                1 => {
                    let index = rng.below(chars.len() + 1);
                    chars.insert(index, alphabet[rng.below(alphabet.len())]);
                }
                2 if !chars.is_empty() => {
                    let index = rng.below(chars.len());
                    chars.remove(index);
                }
                3 => {
                    let keep = rng.below(chars.len() + 1);
                    chars.truncate(keep);
                }
                _ if !chars.is_empty() => {
                    let index = rng.below(chars.len());
                    let len = rng.below(6).min(chars.len() - index);
                    let value = alphabet[rng.below(alphabet.len())];
                    for slot in &mut chars[index..index + len] {
                        *slot = value;
                    }
                }
                _ => {}
            }
        }
        chars.into_iter().collect()
    }

    #[test]
    fn fuzz_mutated_templates_never_panic() {
        let template = "$a:regex=[a-z]+$, $b:text=xy$|\\d*$ \\$$";
        let texts = ["", "é", "ab xy", "$a$ «»", "aaaaaaaa", "1 2 3 4 5 6"];
        let mut rng = Lcg::new(0xF00D);
        for text in texts {
            for _ in 0..800 {
                let rounds = 1 + rng.below(6);
                let mutated = mutate(template, &mut rng, rounds);
                if let Ok(pattern) = compile(&mutated) {
                    // Any match list is fine; a panic or a hang is the bug.
                    let _ = find_all(&pattern, text);
                }
            }
        }
    }

    #[test]
    fn fuzz_random_templates_never_panic() {
        let alphabet: Vec<char> =
            "$\\:text=regex[]()*+?|.-^dDsSwW abc123,é".chars().collect();
        let mut rng = Lcg::new(42);
        for _ in 0..3000 {
            let len = rng.below(24);
            let template: String = (0..len).map(|_| alphabet[rng.below(alphabet.len())]).collect();
            if let Ok(pattern) = compile(&template) {
                let text_len = rng.below(12);
                let text: String = (0..text_len)
                    .map(|_| alphabet[rng.below(alphabet.len())])
                    .collect();
                let _ = find_all(&pattern, &text);
            }
        }
    }

    #[test]
    fn replace_all_rewrites_each_match_with_its_bindings() {
        // `\w+` keeps the greedy placeholder on one identifier instead of
        // swallowing the newline up to the last ` = 1`.
        let pattern = compile("val $name:regex=\\w+$ = 1").unwrap();
        let (text, count) = replace_all(&pattern, "var $name$ = 1", "val a = 1\nval b = 1\n");
        assert_eq!(count, 2);
        assert_eq!(text, "var a = 1\nvar b = 1\n");
    }

    #[test]
    fn replacement_keeps_unknown_placeholders_and_escaped_dollar() {
        let pattern = compile("foo($x$)").unwrap();
        let (text, count) = replace_all(&pattern, "bar($x$, $missing$) \\$", "foo(1)");
        assert_eq!(count, 1);
        assert_eq!(text, "bar(1, $missing$) $");
    }

    #[test]
    fn replace_all_without_matches_keeps_the_text() {
        let pattern = compile("nothing$here$").unwrap();
        assert_eq!(
            replace_all(&pattern, "x", "abc"),
            ("abc".to_string(), 0)
        );
    }
}
