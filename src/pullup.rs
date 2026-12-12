//! Pull Members Up refactoring (parity catalog RS-466).
//!
//! Moves members that a child class shares with - or overrides from - its
//! parent into the parent, then reports what is left inherited. This is a
//! heuristic, not a parser: it scans characters, respects braces and
//! parentheses outside strings and comments, and keeps each member's full
//! block text.
//!
//! Line numbers are 1-based, matching the editor.

use std::collections::BTreeSet;

/// One declaration block inside a class body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    /// `field`, `method` or `property`.
    pub kind: String,
    /// Declared identifier.
    pub name: String,
    /// First line of the block, 1-based.
    pub line: usize,
    /// Full brace-balanced block text, including its indentation.
    pub block: String,
}

/// One member together with the lines it occupies.
struct Placed {
    member: Member,
    /// First line of the block, 1-based.
    start_line: usize,
    /// Last line of the block, 1-based.
    end_line: usize,
}

/// Character offsets of the first class declaration's body braces.
struct ClassBody {
    /// Offset of the body's opening brace.
    open: usize,
    /// Offset of the matching closing brace.
    close: usize,
}

/// Collect the members of the first class body in `text`.
pub fn parse(text: &str) -> Vec<Member> {
    let chars: Vec<char> = text.chars().collect();
    let mask = code_mask(&chars);
    let Some(body) = class_body(&chars, &mask) else {
        return Vec::new();
    };
    placed_members(&chars, &mask, &body)
        .into_iter()
        .map(|placed| placed.member)
        .collect()
}

/// Member names present in both sides, sorted.
pub fn common(child: &[Member], parent: &[Member]) -> Vec<String> {
    let child_names: BTreeSet<&str> = child.iter().map(|member| member.name.as_str()).collect();
    let parent_names: BTreeSet<&str> = parent.iter().map(|member| member.name.as_str()).collect();
    child_names
        .intersection(&parent_names)
        .map(|name| name.to_string())
        .collect()
}

/// Names whose block text differs between the parent and the child.
///
/// A name missing from either side is not a conflict: there is nothing to
/// compare. Names keep the caller's order and are reported at most once.
pub fn conflicts(parent: &[Member], child: &[Member], names: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for name in names {
        if out.contains(name) {
            continue;
        }
        let parent_block = parent
            .iter()
            .find(|member| &member.name == name)
            .map(|member| member.block.as_str());
        let child_block = child
            .iter()
            .find(|member| &member.name == name)
            .map(|member| member.block.as_str());
        if let (Some(parent_block), Some(child_block)) = (parent_block, child_block) {
            if parent_block != child_block {
                out.push(name.clone());
            }
        }
    }
    out
}

/// Move the named members from the child into the parent.
///
/// Returns `(new parent, new child)`. Moved blocks keep their own text and
/// indentation; they are inserted before the parent's closing brace in child
/// source order and their lines are removed from the child. `None` when
/// either text has no class or a name is not declared in the child.
pub fn pull_up(parent_text: &str, child_text: &str, names: &[String]) -> Option<(String, String)> {
    let parent_chars: Vec<char> = parent_text.chars().collect();
    let parent_mask = code_mask(&parent_chars);
    let parent_body = class_body(&parent_chars, &parent_mask)?;

    let child_chars: Vec<char> = child_text.chars().collect();
    let child_mask = code_mask(&child_chars);
    let child_body = class_body(&child_chars, &child_mask)?;
    let child_placed = placed_members(&child_chars, &child_mask, &child_body);

    // Match names to child members; each member moves at most once.
    let mut chosen = vec![false; child_placed.len()];
    for name in names {
        let found = child_placed
            .iter()
            .enumerate()
            .find(|(index, placed)| !chosen[*index] && &placed.member.name == name)
            .map(|(index, _)| index)?;
        chosen[found] = true;
    }

    let mut moved = String::new();
    for (placed, &is_chosen) in child_placed.iter().zip(&chosen) {
        if is_chosen {
            moved.push_str(placed.member.block.trim_end());
            moved.push('\n');
        }
    }
    // No names (or an empty list) is a no-op, not a rewrite of both files.
    if moved.is_empty() {
        return Some((parent_text.to_string(), child_text.to_string()));
    }

    // The child keeps every line the moved blocks did not occupy.
    let lines: Vec<&str> = child_text.split_inclusive('\n').collect();
    let mut removed = vec![false; lines.len()];
    for (placed, &is_chosen) in child_placed.iter().zip(&chosen) {
        if is_chosen {
            for line in placed.start_line..=placed.end_line {
                if let Some(slot) = removed.get_mut(line - 1) {
                    *slot = true;
                }
            }
        }
    }
    let mut kept = String::new();
    for (index, line) in lines.iter().enumerate() {
        if !removed[index] {
            kept.push_str(line);
        }
    }

    Some((
        insert_before_brace(&parent_chars, parent_body.close, &moved),
        tidy(&kept),
    ))
}

/// Child methods whose name now resolves to the parent, sorted.
///
/// After a pull-up the child no longer declares them, so dispatch finds the
/// parent implementation with the same name.
pub fn inherited_dispatch(child_methods: &[String], parent_methods: &[String]) -> Vec<String> {
    let child: BTreeSet<&str> = child_methods.iter().map(String::as_str).collect();
    let parent: BTreeSet<&str> = parent_methods.iter().map(String::as_str).collect();
    child
        .intersection(&parent)
        .map(|name| name.to_string())
        .collect()
}

/// One-line count such as `moved 2 member(s), parent 8 member(s), child 4 member(s)`.
pub fn summary(parent: &str, child: &str, moved: usize) -> String {
    format!(
        "moved {moved} member(s), parent {} member(s), child {} member(s)",
        parse(parent).len(),
        parse(child).len()
    )
}

/// Insert `block` just before `close`, keeping the closing brace on its line.
fn insert_before_brace(chars: &[char], close: usize, block: &str) -> String {
    let block = block.trim_end();
    let line_begin = line_start(chars, close);
    let indent_only = chars[line_begin..close]
        .iter()
        .all(|ch| ch.is_whitespace());
    if indent_only {
        // The brace sits alone on its line: insert at the start of that line.
        let mut out: String = chars[..line_begin].iter().collect();
        out.push_str(block);
        out.push('\n');
        out.extend(chars[line_begin..].iter());
        out
    } else {
        // `class Foo {}`: give the member and the brace their own lines.
        let mut out: String = chars[..close].iter().collect();
        out.push('\n');
        out.push_str(block);
        out.push('\n');
        out.extend(chars[close..].iter());
        out
    }
}

/// Collapse blank paragraphs left behind by removed members.
fn tidy(text: &str) -> String {
    let mut out = text.to_string();
    while out.contains("\n\n\n") {
        out = out.replace("\n\n\n", "\n\n");
    }
    while out.contains("\r\n\r\n\r\n") {
        out = out.replace("\r\n\r\n\r\n", "\r\n\r\n");
    }
    out.replace("\n\n}", "\n}")
        .replace("\r\n\r\n}", "\r\n}")
}

/// Find the first class declaration and the span of its body.
fn class_body(chars: &[char], mask: &[bool]) -> Option<ClassBody> {
    let keyword = find_class_keyword(chars, mask, 0)?;
    let mut paren = 0i32;
    let mut bracket = 0i32;
    let mut open = None;
    for i in keyword..chars.len() {
        if !mask[i] {
            continue;
        }
        match chars[i] {
            '(' => paren += 1,
            ')' => paren = (paren - 1).max(0),
            '[' => bracket += 1,
            ']' => bracket = (bracket - 1).max(0),
            '{' if paren == 0 && bracket == 0 => {
                open = Some(i);
                break;
            }
            ';' if paren == 0 && bracket == 0 => break,
            _ => {}
        }
    }
    let open = open?;
    let close = matching_brace(chars, mask, open)?;
    Some(ClassBody { open, close })
}

/// Split the class body into member blocks, in source order.
fn placed_members(chars: &[char], mask: &[bool], body: &ClassBody) -> Vec<Placed> {
    let mut placed = Vec::new();
    let mut i = body.open + 1;
    while i < body.close {
        // Whitespace, comments and blank lines between members.
        if chars[i].is_whitespace() || !mask[i] {
            i += 1;
            continue;
        }
        let start = line_start(chars, i);
        let end = member_end(chars, mask, i, body.close);
        if end <= i {
            i += 1;
            continue;
        }
        let block: String = chars[start..end].iter().collect();
        let block = block.trim_end().to_string();
        if block.is_empty() {
            i = end;
            continue;
        }
        let (kind, name) = classify(&block);
        let start_line = 1 + chars[..start].iter().filter(|&&ch| ch == '\n').count();
        let end_line = 1 + chars[..end].iter().filter(|&&ch| ch == '\n').count();
        placed.push(Placed {
            member: Member {
                kind: kind.to_string(),
                name,
                line: start_line,
                block,
            },
            start_line,
            end_line,
        });
        i = end;
    }
    placed
}

/// End offset of the member starting at `start`, excluding the final newline.
///
/// A declaration ends at a newline when braces, parentheses and brackets are
/// balanced, unless the line obviously continues (`=`, a comma, an operator)
/// or the next line is a property accessor.
fn member_end(chars: &[char], mask: &[bool], start: usize, limit: usize) -> usize {
    let accessor_ok = is_property_start(chars, mask, start);
    let mut brace = 0i32;
    let mut paren = 0i32;
    let mut bracket = 0i32;
    let mut i = start;
    while i < limit {
        if mask[i] {
            match chars[i] {
                '{' => brace += 1,
                '}' => brace = (brace - 1).max(0),
                '(' => paren += 1,
                ')' => paren = (paren - 1).max(0),
                '[' => bracket += 1,
                ']' => bracket = (bracket - 1).max(0),
                '\n' if brace == 0 && paren == 0 && bracket == 0 => {
                    let line_begin = line_start(chars, i);
                    let continues = line_continues(chars, line_begin, i);
                    let accessor = accessor_ok && starts_accessor(chars, mask, i + 1, limit);
                    if !continues && !accessor {
                        return i;
                    }
                }
                _ => {}
            }
        }
        i += 1;
    }
    limit
}

/// Whether this member's first line declares a `val`/`var`, so a following
/// `get`/`set` line belongs to it.
fn is_property_start(chars: &[char], mask: &[bool], start: usize) -> bool {
    let end = line_end(chars, start);
    find_word(chars, mask, start, end, "val").is_some()
        || find_word(chars, mask, start, end, "var").is_some()
}

/// Whether the line fragment ends in a token that cannot finish a statement.
fn line_continues(chars: &[char], from: usize, to: usize) -> bool {
    let line: String = chars[from..to].iter().collect();
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return false;
    }
    // An annotation line belongs to the declaration below it.
    if trimmed.starts_with('@') {
        return true;
    }
    matches!(
        trimmed.chars().last(),
        Some('=' | ',' | '.' | '+' | '-' | '*' | '/' | ':' | '&' | '|' | '(' | '[' | '<')
    )
}

/// Whether the next non-blank line is `get`/`set`, possibly with a modifier.
fn starts_accessor(chars: &[char], mask: &[bool], from: usize, limit: usize) -> bool {
    let mut i = from;
    while i < limit && chars[i].is_whitespace() {
        i += 1;
    }
    if i >= limit || !mask[i] {
        return false;
    }
    let word = word_at(chars, mask, i);
    match word.as_str() {
        "get" | "set" => true,
        "private" | "protected" | "internal" | "public" => {
            let mut j = i + word.chars().count();
            while j < limit && chars[j].is_whitespace() && chars[j] != '\n' {
                j += 1;
            }
            matches!(word_at(chars, mask, j).as_str(), "get" | "set")
        }
        _ => false,
    }
}

/// Kind and declared name of one member block.
fn classify(block: &str) -> (&'static str, String) {
    let chars: Vec<char> = block.chars().collect();
    let mask = code_mask(&chars);
    if let Some(fun_at) = find_word(&chars, &mask, 0, chars.len(), "fun") {
        return ("method", fun_name(&chars, &mask, fun_at));
    }
    let property = find_word(&chars, &mask, 0, chars.len(), "val")
        .or_else(|| find_word(&chars, &mask, 0, chars.len(), "var"));
    if let Some(at) = property {
        return ("property", name_after_keyword(&chars, &mask, at));
    }
    // Java-style declaration: a parameter list before `=`/`;`/`{` is a method.
    if let Some(paren) = first_top_level_paren(&chars, &mask) {
        return ("method", word_before(&chars, paren));
    }
    if find_word(&chars, &mask, 0, chars.len(), "init").is_some() {
        return ("method", "init".to_string());
    }
    ("field", last_identifier(&chars, &mask))
}

/// Name of a Kotlin function: the identifier in front of its parameter list.
fn fun_name(chars: &[char], mask: &[bool], fun_at: usize) -> String {
    let mut i = fun_at + "fun".len();
    while i < chars.len() && chars[i].is_whitespace() {
        i += 1;
    }
    // `fun <T> foo()`: the type parameters are not the name.
    if i < chars.len() && mask[i] && chars[i] == '<' {
        let mut depth = 0i32;
        while i < chars.len() {
            if mask[i] {
                match chars[i] {
                    '<' => depth += 1,
                    '>' => {
                        depth -= 1;
                        if depth == 0 {
                            i += 1;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            i += 1;
        }
    }
    // A receiver (`String.foo`) means the last identifier before `(` wins.
    let mut last = String::new();
    while i < chars.len() {
        if mask[i] && chars[i] == '(' {
            break;
        }
        if mask[i] && is_ident_start(chars[i]) {
            let begin = i;
            while i < chars.len() && mask[i] && is_ident_part(chars[i]) {
                i += 1;
            }
            last = chars[begin..i].iter().collect();
        } else {
            i += 1;
        }
    }
    if last.is_empty() {
        "method".to_string()
    } else {
        last
    }
}

/// Identifier declared right after `val`/`var`.
fn name_after_keyword(chars: &[char], mask: &[bool], at: usize) -> String {
    let mut i = at;
    while i < chars.len() && is_ident_part(chars[i]) {
        i += 1;
    }
    while i < chars.len() && chars[i].is_whitespace() {
        i += 1;
    }
    let begin = i;
    while i < chars.len() && mask[i] && is_ident_part(chars[i]) {
        i += 1;
    }
    if begin == i {
        "value".to_string()
    } else {
        chars[begin..i].iter().collect()
    }
}

/// First `(` before any `=`, `;` or `{`.
fn first_top_level_paren(chars: &[char], mask: &[bool]) -> Option<usize> {
    for i in 0..chars.len() {
        if !mask[i] {
            continue;
        }
        match chars[i] {
            '(' => return Some(i),
            '=' | ';' | '{' => return None,
            _ => {}
        }
    }
    None
}

/// Identifier immediately before `at`, ignoring whitespace.
fn word_before(chars: &[char], at: usize) -> String {
    let mut end = at;
    while end > 0 && chars[end - 1].is_whitespace() {
        end -= 1;
    }
    let mut begin = end;
    while begin > 0 && is_ident_part(chars[begin - 1]) {
        begin -= 1;
    }
    if begin == end {
        "member".to_string()
    } else {
        chars[begin..end].iter().collect()
    }
}

/// Last identifier of a field declaration, before any initializer.
fn last_identifier(chars: &[char], mask: &[bool]) -> String {
    let mut last = String::new();
    let mut i = 0;
    while i < chars.len() {
        if mask[i] && matches!(chars[i], '=' | ';' | '{') {
            break;
        }
        if mask[i] && is_ident_start(chars[i]) {
            let begin = i;
            while i < chars.len() && mask[i] && is_ident_part(chars[i]) {
                i += 1;
            }
            last = chars[begin..i].iter().collect();
        } else {
            i += 1;
        }
    }
    if last.is_empty() {
        "field".to_string()
    } else {
        last
    }
}

/// Which characters are code, not string or comment content.
fn code_mask(chars: &[char]) -> Vec<bool> {
    let mut mask = vec![true; chars.len()];
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '/' if chars.get(i + 1) == Some(&'/') => {
                while i < chars.len() && chars[i] != '\n' {
                    mask[i] = false;
                    i += 1;
                }
            }
            '/' if chars.get(i + 1) == Some(&'*') => {
                // Kotlin block comments nest, so track depth.
                let mut depth = 0usize;
                while i < chars.len() {
                    if chars[i] == '/' && chars.get(i + 1) == Some(&'*') {
                        depth += 1;
                        mask[i] = false;
                        mask[i + 1] = false;
                        i += 2;
                    } else if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                        depth -= 1;
                        mask[i] = false;
                        mask[i + 1] = false;
                        i += 2;
                        if depth == 0 {
                            break;
                        }
                    } else {
                        mask[i] = false;
                        i += 1;
                    }
                }
            }
            '"' if chars.get(i + 1) == Some(&'"') && chars.get(i + 2) == Some(&'"') => {
                mask[i] = false;
                mask[i + 1] = false;
                mask[i + 2] = false;
                i += 3;
                while i < chars.len() {
                    if chars[i] == '"'
                        && chars.get(i + 1) == Some(&'"')
                        && chars.get(i + 2) == Some(&'"')
                    {
                        mask[i] = false;
                        mask[i + 1] = false;
                        mask[i + 2] = false;
                        i += 3;
                        break;
                    }
                    mask[i] = false;
                    i += 1;
                }
            }
            '"' => {
                mask[i] = false;
                i += 1;
                while i < chars.len() {
                    let ch = chars[i];
                    mask[i] = false;
                    i += 1;
                    if ch == '\\' && i < chars.len() {
                        mask[i] = false;
                        i += 1;
                    } else if ch == '"' {
                        break;
                    }
                }
            }
            '\'' => {
                mask[i] = false;
                i += 1;
                while i < chars.len() {
                    let ch = chars[i];
                    mask[i] = false;
                    i += 1;
                    if ch == '\\' && i < chars.len() {
                        mask[i] = false;
                        i += 1;
                    } else if ch == '\'' {
                        break;
                    }
                }
            }
            _ => i += 1,
        }
    }
    mask
}

/// Matching delimiter for `open`, ignoring strings and comments.
fn matching_delimiter(
    chars: &[char],
    mask: &[bool],
    open: usize,
    opener: char,
    closer: char,
) -> Option<usize> {
    let mut depth = 0usize;
    for i in open..chars.len() {
        if !mask[i] {
            continue;
        }
        if chars[i] == opener {
            depth += 1;
        } else if chars[i] == closer {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
    }
    None
}

fn matching_brace(chars: &[char], mask: &[bool], open: usize) -> Option<usize> {
    matching_delimiter(chars, mask, open, '{', '}')
}

/// First `class` declaration keyword, skipping `Foo::class` literals.
fn find_class_keyword(chars: &[char], mask: &[bool], from: usize) -> Option<usize> {
    let mut at = from;
    while let Some(found) = find_word(chars, mask, at, chars.len(), "class") {
        let mut before = found;
        while before > 0 && chars[before - 1].is_whitespace() {
            before -= 1;
        }
        if before >= 2 && chars[before - 1] == ':' && chars[before - 2] == ':' {
            at = found + "class".len();
            continue;
        }
        return Some(found);
    }
    None
}

/// Offset of `word` in `[from, to)` at an identifier boundary.
fn find_word(
    chars: &[char],
    mask: &[bool],
    from: usize,
    to: usize,
    word: &str,
) -> Option<usize> {
    let mut i = from;
    while i < to {
        if mask[i] && is_ident_start(chars[i]) {
            let begin = i;
            while i < to && mask[i] && is_ident_part(chars[i]) {
                i += 1;
            }
            if chars[begin..i].iter().copied().eq(word.chars()) {
                return Some(begin);
            }
        } else {
            i += 1;
        }
    }
    None
}

/// Identifier starting at `at`, empty when there is none.
fn word_at(chars: &[char], mask: &[bool], at: usize) -> String {
    let mut i = at;
    if i >= chars.len() || !mask[i] || !is_ident_start(chars[i]) {
        return String::new();
    }
    while i < chars.len() && mask[i] && is_ident_part(chars[i]) {
        i += 1;
    }
    chars[at..i].iter().collect()
}

fn is_ident_start(ch: char) -> bool {
    ch.is_alphabetic() || ch == '_'
}

fn is_ident_part(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// Offset just past the newline ending the line that contains `offset`.
fn line_end(chars: &[char], offset: usize) -> usize {
    let mut i = offset.min(chars.len());
    while i < chars.len() && chars[i] != '\n' {
        i += 1;
    }
    if i < chars.len() {
        i + 1
    } else {
        i
    }
}

/// Offset of the first character of the line containing `offset`.
fn line_start(chars: &[char], offset: usize) -> usize {
    let mut i = offset.min(chars.len());
    while i > 0 && chars[i - 1] != '\n' {
        i -= 1;
    }
    i
}

#[cfg(test)]
mod tests {
    use super::*;

    const PARENT: &str = "open class Animal {\n    fun speak() {\n        println(\"...\")\n    }\n\n    fun eat() {\n        println(\"eat\")\n    }\n}\n";

    const CHILD: &str = "class Dog : Animal() {\n    override fun speak() {\n        println(\"woof\")\n    }\n\n    fun fetch() {\n        println(\"fetch\")\n    }\n}\n";

    fn names(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn parse_two_members() {
        let members = parse(CHILD);
        assert_eq!(members.len(), 2);
        assert_eq!(members[0].kind, "method");
        assert_eq!(members[0].name, "speak");
        assert_eq!(members[0].line, 2);
        assert_eq!(members[1].kind, "method");
        assert_eq!(members[1].name, "fetch");
        assert_eq!(members[1].line, 6);
    }

    #[test]
    fn multi_line_method_block() {
        let members = parse(CHILD);
        assert_eq!(
            members[0].block,
            "    override fun speak() {\n        println(\"woof\")\n    }"
        );
    }

    #[test]
    fn common_names() {
        assert_eq!(common(&parse(CHILD), &parse(PARENT)), names(&["speak"]));
    }

    #[test]
    fn no_common_names() {
        let other = "class Other {\n    fun run() {}\n}\n";
        assert!(common(&parse(CHILD), &parse(other)).is_empty());
    }

    #[test]
    fn conflicts_detects_different_bodies() {
        let differing = conflicts(&parse(PARENT), &parse(CHILD), &names(&["speak", "eat"]));
        assert_eq!(differing, names(&["speak"]));
    }

    #[test]
    fn no_conflict_same_body() {
        let same = conflicts(&parse(PARENT), &parse(PARENT), &names(&["speak", "eat"]));
        assert!(same.is_empty());
    }

    #[test]
    fn pull_moves_member_and_removes_from_child() {
        let (parent, child) = pull_up(PARENT, CHILD, &names(&["fetch"])).expect("pull up");
        assert!(parent.contains("fun fetch"));
        assert!(parent.contains("fun eat"));
        assert!(!child.contains("fun fetch"));
        assert!(child.contains("override fun speak"));
        // The moved block goes inside the parent, before its closing brace.
        let fetch = parent.find("fun fetch").expect("fetch");
        let close = parent.rfind('}').expect("close");
        assert!(fetch < close);
    }

    #[test]
    fn pull_missing_name_is_none() {
        assert!(pull_up(PARENT, CHILD, &names(&["missing"])).is_none());
        assert!(pull_up("fun main() {}\n", CHILD, &names(&["fetch"])).is_none());
        assert!(pull_up(PARENT, "fun main() {}\n", &names(&["fetch"])).is_none());
    }

    #[test]
    fn inherited_dispatch_resolves_to_parent() {
        let child = names(&["speak", "fetch", "bark"]);
        let parent = names(&["speak", "eat", "bark"]);
        assert_eq!(
            inherited_dispatch(&child, &parent),
            names(&["bark", "speak"])
        );
    }

    #[test]
    fn summary_counts_each_side() {
        assert_eq!(
            summary(PARENT, CHILD, 2),
            "moved 2 member(s), parent 2 member(s), child 2 member(s)"
        );
    }
}
