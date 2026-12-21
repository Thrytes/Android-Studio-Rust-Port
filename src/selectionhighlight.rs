//! Highlight every occurrence of the identifier under the caret.
//!
//! Android Studio marks the word at the caret and all of its whole-word
//! twins in the editor. All offsets here are character offsets (what the
//! caret reports), never byte offsets, so multi-byte text cannot cause a
//! slice panic: the text is walked as chars throughout.

/// One highlighted span, as `[start, end)` character offsets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WordRange {
    pub start: usize,
    pub end: usize,
}

/// True for characters that can be part of an identifier.
///
/// Unicode alphanumerics are included so non-Latin identifiers participate;
/// `_` is the only punctuation Java/Kotlin allow inside a name.
fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// Expand the identifier around `offset`, as `[start, end)` character offsets.
///
/// `offset` must point at a character inside the word - the caret is always
/// on one. Whitespace, punctuation or an offset at/past the end yields `None`,
/// which is how the caller knows there is nothing to highlight.
pub fn word_at(text: &str, offset: usize) -> Option<(usize, usize)> {
    let chars: Vec<char> = text.chars().collect();
    // A stale caret past the end is "no word", not the last word, or clicking
    // after the final character would highlight it.
    let ch = *chars.get(offset)?;
    if !is_word_char(ch) {
        return None;
    }
    let mut start = offset;
    while start > 0 && is_word_char(chars[start - 1]) {
        start -= 1;
    }
    let mut end = offset + 1;
    while end < chars.len() && is_word_char(chars[end]) {
        end += 1;
    }
    Some((start, end))
}

/// Every whole-word occurrence of `word` in `text`, in order, capped at 1000.
///
/// A match only counts when the characters on both sides are not identifier
/// characters: `cat` must not match inside `concat` or `catalog`. The cap
/// keeps a pathological document (megabytes of one repeated name) from
/// producing an unbounded highlight list for the UI.
pub fn occurrences(text: &str, word: &str) -> Vec<WordRange> {
    const MAX_OCCURRENCES: usize = 1000;
    let needle: Vec<char> = word.chars().collect();
    if needle.is_empty() {
        // An empty word would "match" between every pair of characters; there
        // is nothing meaningful to highlight, so refuse it.
        return Vec::new();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut found = Vec::new();
    let mut i = 0;
    // Inclusive bound: a match may end exactly at the last character.
    while i + needle.len() <= chars.len() {
        if found.len() == MAX_OCCURRENCES {
            break;
        }
        let right = i + needle.len();
        let matches = chars[i..right] == needle[..];
        let left_ok = i == 0 || !is_word_char(chars[i - 1]);
        let right_ok = right == chars.len() || !is_word_char(chars[right]);
        if matches && left_ok && right_ok {
            found.push(WordRange {
                start: i,
                end: right,
            });
            // Whole-word matches of an identifier cannot overlap; skipping
            // past the match keeps the scan linear in the common case.
            i = right;
        } else {
            i += 1;
        }
    }
    found
}

/// The word at `offset` and every other occurrence of it.
///
/// This is the one call the editor makes when the caret moves: no word means
/// an empty list (clear the highlight), otherwise the caret's own range is
/// included because `occurrences` matches it too.
pub fn highlight_for(text: &str, offset: usize) -> Vec<WordRange> {
    let Some((start, end)) = word_at(text, offset) else {
        return Vec::new();
    };
    let word: String = text.chars().skip(start).take(end - start).collect();
    occurrences(text, &word)
}

// ---------------------------------------------------------------------------
// Scope-aware usage matching
// ---------------------------------------------------------------------------
//
// Whole-word matching alone cannot tell `count` in one function from `count`
// in another class. The helpers below build a tiny, declaration-only model of
// the document: which `class`/`object`/`fun` bodies enclose an offset and which
// `val`/`var` declarations are active there. A same-spelled occurrence only
// counts as a usage when it resolves to the same declaration (or is explicitly
// qualified with the owning scope); everything else is reported as unrelated.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TokenKind {
    Ident,
    OpenBrace,
    CloseBrace,
    OpenParen,
    CloseParen,
    Dot,
    Other,
}

#[derive(Debug, Clone, Copy)]
struct Token {
    kind: TokenKind,
    start: usize,
    end: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DeclKind {
    Type,
    Function,
    Property,
}

/// One named declaration and the char range where it is visible.
#[derive(Debug, Clone)]
struct Decl {
    name: String,
    kind: DeclKind,
    /// Enclosing `class`/`object`/`fun` chain, outermost first.
    scope: Vec<String>,
    name_start: usize,
    name_end: usize,
    body_start: Option<usize>,
    body_end: Option<usize>,
    active_start: usize,
    active_end: usize,
    /// Function or type whose visibility range this declaration inherits
    /// (parameters and primary-constructor properties).
    owner: Option<usize>,
}

impl Decl {
    /// True when `offset` is inside this declaration's body or its header
    /// (parameters, constructor clause, return type) after the declared name.
    fn contains(&self, offset: usize) -> bool {
        if let (Some(body_start), Some(body_end)) = (self.body_start, self.body_end) {
            if offset > body_start && offset < body_end {
                return true;
            }
            if offset >= self.name_end && offset < body_start {
                return true;
            }
        }
        false
    }

    /// True while the declared symbol is visible at `offset`.
    fn active(&self, offset: usize) -> bool {
        self.active_start <= offset && offset < self.active_end
    }
}

#[derive(Debug, Clone, Copy)]
struct Pending {
    decl: usize,
    /// Brace depth at which the declaration was created.
    depth: usize,
}

/// Split the text into identifier and punctuation tokens.
///
/// Comments and string/char literals are skipped (strings become opaque
/// tokens), so a `{` inside a comment or a string never opens a scope.
fn tokenize(chars: &[char]) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        if ch == '/' && i + 1 < chars.len() && chars[i + 1] == '/' {
            i += 2;
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if ch == '/' && i + 1 < chars.len() && chars[i + 1] == '*' {
            i += 2;
            let mut depth = 1usize;
            while i < chars.len() && depth > 0 {
                if i + 1 < chars.len() && chars[i] == '/' && chars[i + 1] == '*' {
                    depth += 1;
                    i += 2;
                } else if i + 1 < chars.len() && chars[i] == '*' && chars[i + 1] == '/' {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            continue;
        }
        if ch == '"' || ch == '\'' {
            let start = i;
            if ch == '"' && i + 2 < chars.len() && chars[i + 1] == '"' && chars[i + 2] == '"' {
                // Kotlin raw string: no escapes, closed by three quotes.
                i += 3;
                let mut closed = false;
                while i + 2 < chars.len() {
                    if chars[i] == '"' && chars[i + 1] == '"' && chars[i + 2] == '"' {
                        i += 3;
                        closed = true;
                        break;
                    }
                    i += 1;
                }
                if !closed {
                    i = chars.len();
                }
            } else {
                i += 1;
                while i < chars.len() {
                    if chars[i] == '\\' {
                        i = (i + 2).min(chars.len());
                        continue;
                    }
                    if chars[i] == ch {
                        i += 1;
                        break;
                    }
                    i += 1;
                }
            }
            tokens.push(Token {
                kind: TokenKind::Other,
                start,
                end: i,
            });
            continue;
        }
        if is_word_char(ch) {
            let start = i;
            i += 1;
            while i < chars.len() && is_word_char(chars[i]) {
                i += 1;
            }
            tokens.push(Token {
                kind: TokenKind::Ident,
                start,
                end: i,
            });
            continue;
        }
        let kind = match ch {
            '{' => TokenKind::OpenBrace,
            '}' => TokenKind::CloseBrace,
            '(' => TokenKind::OpenParen,
            ')' => TokenKind::CloseParen,
            '.' => TokenKind::Dot,
            _ => TokenKind::Other,
        };
        tokens.push(Token {
            kind,
            start: i,
            end: i + 1,
        });
        i += 1;
    }
    tokens
}

/// The `class`/`object`/`fun` name chain of the open brace frames.
fn stack_chain(stack: &[Option<usize>], decls: &[Decl]) -> Vec<String> {
    stack
        .iter()
        .filter_map(|entry| *entry)
        .filter_map(|index| {
            let decl = &decls[index];
            match decl.kind {
                DeclKind::Type | DeclKind::Function => Some(decl.name.clone()),
                DeclKind::Property => None,
            }
        })
        .collect()
}

fn first_paren(tokens: &[Token], from: usize) -> Option<usize> {
    let mut j = from;
    while j < tokens.len() {
        match tokens[j].kind {
            TokenKind::OpenParen => return Some(j),
            TokenKind::OpenBrace | TokenKind::CloseBrace => return None,
            _ => {}
        }
        j += 1;
    }
    None
}

/// Token index of the `)` matching the `(` at `open`.
fn matching_paren(tokens: &[Token], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (j, token) in tokens.iter().enumerate().skip(open) {
        match token.kind {
            TokenKind::OpenParen => depth += 1,
            TokenKind::CloseParen => {
                depth -= 1;
                if depth == 0 {
                    return Some(j);
                }
            }
            _ => {}
        }
    }
    None
}

/// The identifier naming one parameter segment, if any.
///
/// Kotlin writes `name: Type`, so the name is the last identifier before the
/// first colon at the segment's own nesting level. Java style `Type name` has
/// no colon and the name is simply the last identifier.
fn parameter_name(chars: &[char], tokens: &[Token], from: usize, to: usize) -> Option<Token> {
    let mut depth = 0i32;
    for (j, token) in tokens.iter().enumerate().take(to).skip(from) {
        match token.kind {
            TokenKind::OpenParen => depth += 1,
            TokenKind::CloseParen => depth -= 1,
            TokenKind::Other if depth == 0 && chars[token.start] == ':' => {
                return tokens[from..j]
                    .iter()
                    .rev()
                    .find(|token| token.kind == TokenKind::Ident)
                    .copied();
            }
            _ => {}
        }
    }
    tokens[from..to]
        .iter()
        .rev()
        .find(|token| token.kind == TokenKind::Ident)
        .copied()
}

/// Declare every parameter in token range `from..to` as a symbol owned by the
/// function at `owner`.
///
/// Parameters shadow member properties of the same spelling, so they must be
/// part of the declaration model even though they have no `val`/`var` keyword.
fn add_parameters(
    chars: &[char],
    tokens: &[Token],
    from: usize,
    to: usize,
    owner: usize,
    scope: &[String],
    decls: &mut Vec<Decl>,
) {
    // Split on commas that are not inside a nested call, lambda or generic
    // type. A default value resets the generic depth: `a < b` in an initializer
    // is a comparison, not an open type argument.
    let mut segments: Vec<(usize, usize)> = Vec::new();
    let mut seg_start = from;
    let mut paren = 0i32;
    let mut brace = 0i32;
    let mut angle = 0i32;
    let mut in_default = false;
    for j in from..to {
        match tokens[j].kind {
            TokenKind::OpenParen => paren += 1,
            TokenKind::CloseParen => paren -= 1,
            TokenKind::OpenBrace => brace += 1,
            TokenKind::CloseBrace => brace -= 1,
            TokenKind::Other if paren == 0 && brace == 0 => {
                let ch = chars[tokens[j].start];
                match ch {
                    '=' => {
                        in_default = true;
                        angle = 0;
                    }
                    '<' if !in_default => angle += 1,
                    '>' if !in_default => angle = (angle - 1).max(0),
                    ',' if angle == 0 => {
                        segments.push((seg_start, j));
                        seg_start = j + 1;
                        in_default = false;
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    segments.push((seg_start, to));
    for (start, end) in segments {
        let Some(name_tok) = parameter_name(chars, tokens, start, end) else {
            continue;
        };
        decls.push(Decl {
            name: chars[name_tok.start..name_tok.end].iter().collect(),
            kind: DeclKind::Property,
            scope: scope.to_vec(),
            name_start: name_tok.start,
            name_end: name_tok.end,
            body_start: None,
            body_end: None,
            active_start: name_tok.start,
            active_end: usize::MAX,
            owner: Some(owner),
        });
    }
}

/// End of an expression body (`fun f() = ...`), at a newline, `;` or the
/// enclosing closing brace.
fn expression_end(chars: &[char], from: usize) -> usize {
    let mut i = from;
    let mut paren = 0i32;
    let mut bracket = 0i32;
    let mut brace = 0i32;
    while i < chars.len() {
        match chars[i] {
            '(' => paren += 1,
            ')' => paren -= 1,
            '[' => bracket += 1,
            ']' => bracket -= 1,
            '{' => brace += 1,
            '}' => {
                if brace == 0 {
                    return i;
                }
                brace -= 1;
            }
            '\n' | ';' if paren <= 0 && bracket <= 0 && brace <= 0 => return i,
            _ => {}
        }
        i += 1;
    }
    i
}

/// Build the declaration model for `chars` in one linear pass.
fn parse_decls(chars: &[char]) -> Vec<Decl> {
    let tokens = tokenize(chars);
    let mut decls: Vec<Decl> = Vec::new();
    let mut stack: Vec<Option<usize>> = Vec::new();
    let mut frame_props: Vec<Vec<usize>> = Vec::new();
    let mut pending: Option<Pending> = None;
    let mut paren_depth = 0usize;
    // Primary-constructor state: the paren depth and brace frame the
    // constructor list started at, plus the `val`/`var` properties found
    // there. They join the class body frame once it opens.
    let mut ctor_paren: Option<(usize, usize)> = None;
    let mut ctor_props: Vec<usize> = Vec::new();
    let mut class_header_colon = false;
    let mut i = 0usize;

    while i < tokens.len() {
        let tok = tokens[i];
        match tok.kind {
            TokenKind::Ident => {
                let word: String = chars[tok.start..tok.end].iter().collect();
                match word.as_str() {
                    "class" | "interface" | "object" | "record" => {
                        if let Some(next) = tokens.get(i + 1) {
                            if next.kind == TokenKind::Ident {
                                let name: String = chars[next.start..next.end].iter().collect();
                                let scope = stack_chain(&stack, &decls);
                                let index = decls.len();
                                decls.push(Decl {
                                    name,
                                    kind: DeclKind::Type,
                                    scope,
                                    name_start: next.start,
                                    name_end: next.end,
                                    body_start: None,
                                    body_end: None,
                                    active_start: tok.start,
                                    active_end: usize::MAX,
                                    owner: None,
                                });
                                pending = Some(Pending {
                                    decl: index,
                                    depth: stack.len(),
                                });
                                ctor_paren = None;
                                ctor_props.clear();
                                class_header_colon = false;
                            }
                        }
                    }
                    "fun" => {
                        // `fun interface Foo` is a modifier, not a function.
                        let next_is_interface = tokens.get(i + 1).is_some_and(|next| {
                            next.kind == TokenKind::Ident
                                && chars[next.start..next.end]
                                    .iter()
                                    .copied()
                                    .eq("interface".chars())
                        });
                        if !next_is_interface {
                            if let Some(paren) = first_paren(&tokens, i + 1) {
                                let mut created_fun: Option<usize> = None;
                                let mut j = paren;
                                while j > i + 1 {
                                    j -= 1;
                                    if tokens[j].kind == TokenKind::Ident {
                                        let name: String =
                                            chars[tokens[j].start..tokens[j].end].iter().collect();
                                        let scope = stack_chain(&stack, &decls);
                                        let index = decls.len();
                                        decls.push(Decl {
                                            name,
                                            kind: DeclKind::Function,
                                            scope,
                                            name_start: tokens[j].start,
                                            name_end: tokens[j].end,
                                            body_start: None,
                                            body_end: None,
                                            active_start: tok.start,
                                            active_end: usize::MAX,
                                            owner: None,
                                        });
                                        pending = Some(Pending {
                                            decl: index,
                                            depth: stack.len(),
                                        });
                                        created_fun = Some(index);
                                        break;
                                    }
                                }
                                if let Some(func) = created_fun {
                                    if let Some(close) = matching_paren(&tokens, paren) {
                                        let mut scope = stack_chain(&stack, &decls);
                                        scope.push(decls[func].name.clone());
                                        add_parameters(
                                            chars,
                                            &tokens,
                                            paren + 1,
                                            close,
                                            func,
                                            &scope,
                                            &mut decls,
                                        );
                                    }
                                }
                            }
                        }
                    }
                    "val" | "var"
                        if paren_depth == 0 || ctor_paren == Some((paren_depth, stack.len())) =>
                    {
                        // `val x: Int = 1`, `var Foo.bar = 2`, `val y by lazy`.
                        let mut j = i + 1;
                        let destructuring = tokens
                            .get(j)
                            .is_some_and(|t| t.kind == TokenKind::OpenParen);
                        if !destructuring {
                            let mut first: Option<Token> = None;
                            let mut last: Option<Token> = None;
                            let mut last_index = 0usize;
                            let mut stopped = false;
                            while j < tokens.len() {
                                match tokens[j].kind {
                                    TokenKind::Ident => {
                                        if first.is_none() {
                                            first = Some(tokens[j]);
                                        }
                                        last = Some(tokens[j]);
                                        last_index = j;
                                    }
                                    TokenKind::Other
                                        if chars[tokens[j].start] == ':'
                                            || chars[tokens[j].start] == '=' =>
                                    {
                                        stopped = true;
                                        break;
                                    }
                                    TokenKind::OpenBrace | TokenKind::CloseBrace => break,
                                    _ => {}
                                }
                                j += 1;
                            }
                            // An extension property's name follows the dot;
                            // otherwise the first identifier is the name.
                            let name_tok = match (first, last, stopped) {
                                (Some(f), Some(l), true)
                                    if l.start > f.start
                                        && last_index > 0
                                        && tokens[last_index - 1].kind == TokenKind::Dot =>
                                {
                                    Some(l)
                                }
                                (Some(f), _, _) => Some(f),
                                _ => None,
                            };
                            if let Some(name_tok) = name_tok {
                                let is_ctor_prop = ctor_paren == Some((paren_depth, stack.len()));
                                let mut scope = stack_chain(&stack, &decls);
                                if let Some(p) = pending {
                                    let owner = &decls[p.decl];
                                    let include = match owner.kind {
                                        DeclKind::Type => is_ctor_prop,
                                        DeclKind::Function => true,
                                        DeclKind::Property => false,
                                    };
                                    if include {
                                        scope.push(owner.name.clone());
                                    }
                                }
                                let index = decls.len();
                                decls.push(Decl {
                                    name: chars[name_tok.start..name_tok.end].iter().collect(),
                                    kind: DeclKind::Property,
                                    scope,
                                    name_start: name_tok.start,
                                    name_end: name_tok.end,
                                    body_start: None,
                                    body_end: None,
                                    active_start: name_tok.start,
                                    active_end: usize::MAX,
                                    owner: if is_ctor_prop {
                                        pending.map(|p| p.decl)
                                    } else {
                                        None
                                    },
                                });
                                if is_ctor_prop {
                                    ctor_props.push(index);
                                } else if let Some(props) = frame_props.last_mut() {
                                    props.push(index);
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            TokenKind::OpenParen => {
                if ctor_paren.is_none() && !class_header_colon {
                    if let Some(p) = pending {
                        if decls[p.decl].kind == DeclKind::Type {
                            ctor_paren = Some((paren_depth + 1, stack.len()));
                        }
                    }
                }
                paren_depth += 1;
            }
            TokenKind::CloseParen => {
                paren_depth = paren_depth.saturating_sub(1);
                if ctor_paren.is_some_and(|(depth, _)| depth > paren_depth) {
                    ctor_paren = None;
                }
            }
            TokenKind::OpenBrace => {
                let decl = if paren_depth == 0 {
                    pending.take().map(|p| p.decl)
                } else {
                    None
                };
                if let Some(index) = decl {
                    decls[index].body_start = Some(tok.start);
                }
                stack.push(decl);
                frame_props.push(Vec::new());
                if let Some(index) = decl {
                    if decls[index].kind == DeclKind::Type && !ctor_props.is_empty() {
                        let props = std::mem::take(&mut ctor_props);
                        if let Some(frame) = frame_props.last_mut() {
                            frame.extend(props);
                        }
                    } else {
                        ctor_props.clear();
                    }
                    ctor_paren = None;
                    class_header_colon = false;
                }
            }
            TokenKind::CloseBrace => {
                let closing_depth = stack.len();
                if pending.is_some_and(|p| p.depth >= closing_depth) {
                    pending = None;
                }
                if let Some(decl) = stack.pop() {
                    if let Some(index) = decl {
                        decls[index].body_end = Some(tok.start);
                        decls[index].active_end = tok.start;
                    }
                    if let Some(props) = frame_props.pop() {
                        for prop in props {
                            if decls[prop].active_end == usize::MAX {
                                decls[prop].active_end = tok.start;
                            }
                        }
                    }
                }
            }
            TokenKind::Other => {
                let ch = chars[tok.start];
                if ch == ':'
                    && paren_depth == 0
                    && pending.is_some_and(|p| decls[p.decl].kind == DeclKind::Type)
                {
                    // A supertype clause means later parens are calls, not
                    // the primary constructor.
                    class_header_colon = true;
                }
                // `fun f() = ...`: an expression body instead of a block.
                if ch == '=' && paren_depth == 0 {
                    if let Some(p) = pending.take() {
                        let end = expression_end(chars, tok.start + 1);
                        decls[p.decl].body_start = Some(tok.start);
                        decls[p.decl].body_end = Some(end);
                        decls[p.decl].active_end = end;
                    }
                }
            }
            _ => {}
        }
        i += 1;
    }

    // Resolve real declarations first, then parameters and constructor
    // properties, which inherit the visibility range of their owner.
    for decl in decls.iter_mut() {
        if decl.owner.is_some() {
            continue;
        }
        if decl.body_start.is_none() && decl.kind != DeclKind::Property {
            // A bodyless declaration (abstract member, marker interface)
            // only owns its header.
            decl.active_end = decl.name_end;
        }
        if decl.active_end == usize::MAX {
            decl.active_end = chars.len();
        }
    }
    for index in 0..decls.len() {
        let Some(owner) = decls[index].owner else {
            continue;
        };
        let owner_end = decls[owner].active_end;
        decls[index].active_end = owner_end.max(decls[index].name_end);
    }
    decls
}

/// Enclosing `class`/`object`/`fun` name chain at `offset`, outermost first.
fn chain_at(decls: &[Decl], offset: usize) -> Vec<String> {
    let mut hits: Vec<&Decl> = decls
        .iter()
        .filter(|decl| {
            matches!(decl.kind, DeclKind::Type | DeclKind::Function) && decl.contains(offset)
        })
        .collect();
    hits.sort_by_key(|decl| (decl.scope.len(), decl.name_start));
    hits.iter().map(|decl| decl.name.clone()).collect()
}

/// Innermost declaration of `word` whose visibility range contains `offset`.
fn enclosing_decl(decls: &[Decl], offset: usize, word: &str) -> Option<usize> {
    decls
        .iter()
        .enumerate()
        .filter(|(_, decl)| decl.name == word && decl.active(offset))
        .max_by_key(|(_, decl)| (decl.scope.len(), decl.active_start))
        .map(|(index, _)| index)
}

enum Target {
    Decl(usize),
    Scope(Vec<String>),
}

/// Dotted qualifier segments before `start`, e.g. `a.b` in `a.b.word` or
/// `Service` in `Service().word`.
fn qualifier_segments(chars: &[char], start: usize) -> Vec<String> {
    let mut segments = Vec::new();
    let mut i = start;
    loop {
        let mut j = i;
        while j > 0 && chars[j - 1].is_whitespace() {
            j -= 1;
        }
        let separator = if j >= 2 && chars[j - 1] == ':' && chars[j - 2] == ':' {
            j - 2
        } else if j >= 1 && chars[j - 1] == '.' {
            j - 1
        } else {
            break;
        };
        i = separator;
        while i > 0 && chars[i - 1].is_whitespace() {
            i -= 1;
        }
        // `Service().word` / `items[0].word`: step over call and index groups.
        loop {
            if i > 0 && chars[i - 1] == ')' {
                i = skip_balanced_back(chars, i - 1, '(', ')');
            } else if i > 0 && chars[i - 1] == ']' {
                i = skip_balanced_back(chars, i - 1, '[', ']');
            } else {
                break;
            }
            while i > 0 && chars[i - 1].is_whitespace() {
                i -= 1;
            }
        }
        let end = i;
        while i > 0 && is_word_char(chars[i - 1]) {
            i -= 1;
        }
        if i == end {
            break;
        }
        segments.push(chars[i..end].iter().collect());
    }
    segments.reverse();
    segments
}

fn skip_balanced_back(chars: &[char], close_index: usize, open: char, close: char) -> usize {
    let mut depth = 0usize;
    let mut i = close_index + 1;
    while i > 0 {
        i -= 1;
        if chars[i] == close {
            depth += 1;
        } else if chars[i] == open {
            depth -= 1;
            if depth == 0 {
                return i;
            }
        }
    }
    0
}

fn resolve_target(chars: &[char], decls: &[Decl], offset: usize, word: &str) -> Target {
    if let Some(index) = enclosing_decl(decls, offset, word) {
        return Target::Decl(index);
    }
    let chain = chain_at(decls, offset);
    let qualifiers = qualifier_segments(chars, offset);
    if !qualifiers.is_empty() {
        let mut best: Option<usize> = None;
        for (index, decl) in decls.iter().enumerate() {
            if decl.name != word {
                continue;
            }
            if decl
                .scope
                .iter()
                .any(|segment| qualifiers.iter().any(|q| q.eq_ignore_ascii_case(segment)))
                && best.is_none_or(|b| decls[b].scope.len() < decl.scope.len())
            {
                best = Some(index);
            }
        }
        if let Some(index) = best {
            return Target::Decl(index);
        }
    }
    let mut best: Option<usize> = None;
    for (index, decl) in decls.iter().enumerate() {
        if decl.name != word {
            continue;
        }
        if chain.starts_with(&decl.scope)
            && best.is_none_or(|b| decls[b].scope.len() < decl.scope.len())
        {
            best = Some(index);
        }
    }
    if let Some(index) = best {
        return Target::Decl(index);
    }
    Target::Scope(chain)
}

fn qualified_matches(
    chars: &[char],
    start: usize,
    target_scope: &[String],
    occurrence_scope: &[String],
) -> bool {
    qualifier_segments(chars, start).iter().any(|q| {
        if q == "this" || q == "super" {
            return !target_scope.is_empty() && occurrence_scope.starts_with(target_scope);
        }
        target_scope
            .iter()
            .any(|segment| segment.eq_ignore_ascii_case(q))
    })
}

fn is_usage(
    chars: &[char],
    decls: &[Decl],
    target: &Target,
    word: &str,
    occurrence: WordRange,
) -> bool {
    let resolved = enclosing_decl(decls, occurrence.start, word);
    let occurrence_scope = chain_at(decls, occurrence.start);
    match target {
        Target::Decl(index) => {
            let target_decl = &decls[*index];
            if let Some(found) = resolved {
                // Shadows and same-spelled declarations in other scopes are
                // different symbols, however they are written.
                return found == *index;
            }
            if qualified_matches(
                chars,
                occurrence.start,
                &target_decl.scope,
                &occurrence_scope,
            ) {
                return true;
            }
            if target_decl.scope.is_empty() {
                // Top-level symbol with no closer declaration of that name.
                return true;
            }
            occurrence_scope.starts_with(&target_decl.scope)
        }
        Target::Scope(scope) => {
            if scope.is_empty() {
                return match resolved {
                    None => true,
                    Some(found) => decls[found].scope.is_empty(),
                };
            }
            if let Some(found) = resolved {
                let found_scope = &decls[found].scope;
                return found_scope == scope
                    || found_scope.starts_with(scope)
                    || scope.starts_with(found_scope);
            }
            if occurrence_scope == *scope || occurrence_scope.starts_with(scope) {
                return true;
            }
            qualified_matches(chars, occurrence.start, scope, &occurrence_scope)
        }
    }
}

fn classify(text: &str, offset: usize) -> (Vec<WordRange>, Vec<WordRange>) {
    let Some((start, end)) = word_at(text, offset) else {
        return (Vec::new(), Vec::new());
    };
    let chars: Vec<char> = text.chars().collect();
    let word: String = chars[start..end].iter().collect();
    let decls = parse_decls(&chars);
    let target = resolve_target(&chars, &decls, offset, &word);
    let mut usages = Vec::new();
    let mut excluded = Vec::new();
    for occurrence in occurrences(text, &word) {
        if is_usage(&chars, &decls, &target, &word, occurrence) {
            usages.push(occurrence);
        } else {
            excluded.push(occurrence);
        }
    }
    (usages, excluded)
}

/// Enclosing `class`/`object`/`fun` name chain at `offset`, joined by dots.
///
/// Returns an empty string at top level. Offsets inside a declaration header
/// (parameters, return type) belong to that declaration; an offset on the
/// declared name itself belongs to the enclosing chain.
pub fn scope_of(text: &str, offset: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    let decls = parse_decls(&chars);
    chain_at(&decls, offset).join(".")
}

/// Same-spelling occurrences that resolve to the symbol at `offset`.
///
/// Occurrences are limited to the symbol's own scope chain (plus explicitly
/// qualified uses such as `Owner.member`); raw occurrences of another scope
/// with the same spelling are not included.
pub fn symbol_usages(text: &str, offset: usize) -> Vec<WordRange> {
    classify(text, offset).0
}

/// Same-spelling occurrences excluded from [`symbol_usages`] because they
/// belong to an unrelated declaration or scope.
pub fn unrelated(text: &str, offset: usize) -> Vec<WordRange> {
    classify(text, offset).1
}

/// One-line status, e.g. `3 usage(s), 2 unrelated excluded`.
pub fn summary(text: &str, offset: usize) -> String {
    let (usages, excluded) = classify(text, offset);
    format!(
        "{} usage(s), {} unrelated excluded",
        usages.len(),
        excluded.len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_bounded_by_punctuation() {
        let text = "foo_bar(baz)";
        assert_eq!(word_at(text, 0), Some((0, 7)));
        assert_eq!(word_at(text, 3), Some((0, 7)));
        assert_eq!(word_at(text, 8), Some((8, 11)));
        // The parentheses themselves are not part of any word.
        assert_eq!(word_at(text, 7), None);
        assert_eq!(word_at(text, 11), None);
    }

    #[test]
    fn offset_inside_and_at_word_edges() {
        let text = "hello world";
        for offset in [0, 2, 4] {
            assert_eq!(word_at(text, offset), Some((0, 5)), "offset {offset}");
        }
        assert_eq!(word_at(text, 5), None); // space between words
        assert_eq!(word_at(text, 6), Some((6, 11)));
        assert_eq!(word_at(text, 10), Some((6, 11))); // last char
    }

    #[test]
    fn offset_past_end_is_none() {
        let text = "abc";
        // The end is a valid caret offset but not a word position.
        assert_eq!(word_at(text, 3), None);
        assert_eq!(word_at(text, 100), None);
        assert_eq!(highlight_for(text, 100), Vec::new());
    }

    #[test]
    fn substring_is_not_an_occurrence() {
        // `cat` sits inside `concat` and `catalog`, so neither is a whole word.
        assert!(occurrences("concat", "cat").is_empty());
        assert!(occurrences("catalog", "cat").is_empty());
        let found = occurrences("cat concat cat", "cat");
        assert_eq!(
            found,
            vec![
                WordRange { start: 0, end: 3 },
                WordRange { start: 11, end: 14 },
            ]
        );
    }

    #[test]
    fn occurrences_are_in_order() {
        let found = occurrences("aa bb aa bb aa", "aa");
        let starts: Vec<usize> = found.iter().map(|range| range.start).collect();
        assert_eq!(starts, vec![0, 6, 12]);
    }

    #[test]
    fn unicode_letters_are_identifier_chars() {
        let text = "héllo wörld héllo";
        // é is one char but two bytes: offsets must stay char-based.
        assert_eq!(word_at(text, 1), Some((0, 5)));
        let found = occurrences(text, "héllo");
        assert_eq!(found.len(), 2);
        assert_eq!(found[0], WordRange { start: 0, end: 5 });
        assert_eq!(found[1], WordRange { start: 12, end: 17 });
        // CJK characters are alphanumeric too.
        assert_eq!(word_at("日本語 x", 1), Some((0, 3)));
    }

    #[test]
    fn empty_word_matches_nothing() {
        assert!(occurrences("abc", "").is_empty());
        assert!(occurrences("", "").is_empty());
        assert_eq!(highlight_for("", 0), Vec::new());
    }

    #[test]
    fn underscore_is_part_of_the_word() {
        let text = "_tmp foo_tmp";
        assert_eq!(word_at(text, 0), Some((0, 4)));
        // Only the leading one counts: the `_tmp` suffix inside `foo_tmp` is
        // preceded by an identifier character, so it is not a whole word.
        assert_eq!(occurrences(text, "_tmp").len(), 1);
        assert!(occurrences("foo_tmp", "_tmp").is_empty());
        assert_eq!(occurrences("_tmp foo _tmp", "_tmp").len(), 2);
    }

    #[test]
    fn occurrences_are_capped() {
        // 1005 separated copies: the list stops at the cap, not at the end.
        let text = "x ".repeat(1005);
        assert_eq!(occurrences(&text, "x").len(), 1000);
    }

    #[test]
    fn highlight_for_returns_caret_word_and_twins() {
        let text = "let value = value + 1";
        let found = highlight_for(text, 5);
        assert_eq!(
            found,
            vec![
                WordRange { start: 4, end: 9 },
                WordRange { start: 12, end: 17 },
            ]
        );
        // No word under the caret: nothing to highlight.
        assert!(highlight_for(text, 3).is_empty());
    }

    /// Char offset of the first byte-match of `needle` (tests only).
    fn offset_of(text: &str, needle: &str) -> usize {
        let byte = text.find(needle).expect("needle present");
        text[..byte].chars().count()
    }

    #[test]
    fn scope_of_reports_the_enclosing_chain() {
        let text = "\
class Outer {
    object Inner {
        fun work() {
            val value = 1
        }
    }
}";
        let inside = offset_of(text, "val value") + 4;
        assert_eq!(scope_of(text, inside), "Outer.Inner.work");
        // On the function name itself only the enclosing chain applies.
        assert_eq!(scope_of(text, offset_of(text, "work")), "Outer.Inner");
        // Top level has no scope.
        assert_eq!(scope_of(text, 0), "");
    }

    #[test]
    fn sibling_scopes_do_not_share_usages() {
        let text = "\
class A {
    fun first() {
        val count = 1
        println(count)
    }
    fun second() {
        val count = 2
        println(count)
    }
}";
        let caret = offset_of(text, "val count") + 4;
        assert_eq!(symbol_usages(text, caret).len(), 2);
        assert_eq!(unrelated(text, caret).len(), 2);
        assert_eq!(summary(text, caret), "2 usage(s), 2 unrelated excluded");
    }

    #[test]
    fn member_property_is_shared_across_methods() {
        let text = "\
class Counter {
    var total = 0
    fun add() {
        total += 1
    }
    fun reset() {
        total = 0
    }
}";
        let caret = offset_of(text, "var total") + 4;
        assert_eq!(symbol_usages(text, caret).len(), 3);
        assert!(unrelated(text, caret).is_empty());
    }

    #[test]
    fn local_shadow_excludes_member_usages() {
        let text = "\
class Holder {
    var value = 0
    fun set() {
        val value = 1
        println(value)
    }
}";
        let member = offset_of(text, "var value") + 4;
        assert_eq!(symbol_usages(text, member).len(), 1);
        assert_eq!(unrelated(text, member).len(), 2);

        let local = offset_of(text, "val value") + 4;
        assert_eq!(symbol_usages(text, local).len(), 2);
        assert_eq!(unrelated(text, local).len(), 1);
    }

    #[test]
    fn qualified_use_of_a_member_is_matched() {
        let text = "\
class Service {
    fun ping() { }
}
fun caller() {
    Service().ping()
}";
        let caret = offset_of(text, "fun ping") + 4;
        assert_eq!(symbol_usages(text, caret).len(), 2);
        assert!(unrelated(text, caret).is_empty());
    }

    #[test]
    fn same_spelling_in_unrelated_types_is_excluded() {
        let text = "\
class A {
    fun run() { }
}
class B {
    fun run() { }
}";
        let caret = offset_of(text, "fun run") + 4;
        assert_eq!(symbol_usages(text, caret).len(), 1);
        assert_eq!(unrelated(text, caret).len(), 1);
    }

    #[test]
    fn top_level_function_uses_are_matched() {
        let text = "\
fun helper() { }
fun caller() {
    helper()
}";
        let caret = offset_of(text, "fun helper") + 4;
        assert_eq!(symbol_usages(text, caret).len(), 2);
        assert!(unrelated(text, caret).is_empty());
    }

    #[test]
    fn no_word_means_no_usages() {
        let text = "foo (bar)";
        let caret = offset_of(text, "(");
        assert!(symbol_usages(text, caret).is_empty());
        assert!(unrelated(text, caret).is_empty());
        assert_eq!(summary(text, caret), "0 usage(s), 0 unrelated excluded");
    }

    #[test]
    fn char_offsets_survive_multibyte_text() {
        let text = "\
// héllo
class A {
    fun f() {
        val x = 1
        println(x)
    }
}";
        let caret = offset_of(text, "val x") + 4;
        assert_eq!(scope_of(text, caret), "A.f");
        assert_eq!(symbol_usages(text, caret).len(), 2);
    }

    #[test]
    fn braces_in_comments_and_strings_do_not_open_scopes() {
        let text = "\
class A {
    // } fake
    fun f() {
        val text = \"{ not a scope }\"
        println(text)
    }
}";
        let caret = offset_of(text, "val text") + 4;
        assert_eq!(scope_of(text, caret), "A.f");
        assert_eq!(symbol_usages(text, caret).len(), 2);
    }

    #[test]
    fn parameter_shadows_member_property() {
        let text = "\
class C {
    val value = 0
    fun set(value: Int) {
        println(value)
    }
}";
        // The member is only its own declaration; the parameter and its use
        // are a different symbol despite the shared spelling.
        let member = offset_of(text, "val value") + 4;
        assert_eq!(symbol_usages(text, member).len(), 1);
        assert_eq!(unrelated(text, member).len(), 2);

        let parameter = offset_of(text, "fun set(value") + 8;
        assert_eq!(symbol_usages(text, parameter).len(), 2);
        assert_eq!(unrelated(text, parameter).len(), 1);
        assert_eq!(summary(text, parameter), "2 usage(s), 1 unrelated excluded");
    }

    #[test]
    fn same_named_parameters_in_different_functions_are_distinct() {
        let text = "\
fun first(count: Int) {
    println(count)
}
fun second(count: Int) {
    println(count)
}";
        let first = offset_of(text, "count: Int");
        assert_eq!(symbol_usages(text, first).len(), 2);
        assert_eq!(unrelated(text, first).len(), 2);
    }

    #[test]
    fn generic_parameter_types_do_not_split_the_parameter_list() {
        let text = "\
class C {
    val count = 0
    fun f(map: Map<String, Int>, count: Int) {
        println(count)
    }
}";
        // If the comma inside Map<...> split the list, `count` would not be a
        // parameter and the member property would win.
        let caret = offset_of(text, "count: Int");
        assert_eq!(symbol_usages(text, caret).len(), 2);
        assert_eq!(unrelated(text, caret).len(), 1);
    }

    #[test]
    fn lambda_defaults_do_not_hide_later_parameters() {
        let text = "\
class C {
    val count = 0
    fun f(cb: () -> Unit = { a, b -> a + b }, count: Int) {
        println(count)
    }
}";
        let caret = offset_of(text, "count: Int");
        assert_eq!(symbol_usages(text, caret).len(), 2);
        assert_eq!(unrelated(text, caret).len(), 1);
    }

    #[test]
    fn comparison_in_a_default_value_does_not_hide_later_parameters() {
        let text = "\
class C {
    val count = 0
    fun f(limit: Int = if (a < b) 1 else 2, count: Int) {
        println(count)
    }
}";
        let caret = offset_of(text, "count: Int");
        assert_eq!(symbol_usages(text, caret).len(), 2);
        assert_eq!(unrelated(text, caret).len(), 1);
    }

    #[test]
    fn constructor_property_is_a_member() {
        let text = "\
class Widget(val label: String) {
    fun show() {
        println(label)
    }
    fun hide() {
        val label = \"hidden\"
        println(label)
    }
}";
        // Header declaration and the use in show(); the local declaration and
        // its use in hide() are a different symbol.
        let member = offset_of(text, "val label") + 4;
        assert_eq!(symbol_usages(text, member).len(), 2);
        assert_eq!(unrelated(text, member).len(), 2);

        let local = offset_of(text, "val label = ") + 4;
        assert_eq!(symbol_usages(text, local).len(), 2);
        assert_eq!(unrelated(text, local).len(), 2);
    }

    #[test]
    fn constructor_property_survives_a_supertype_clause() {
        let text = "\
open class Base(value: Int)
class C(val value: Int) : Base(value) {
    fun show() = println(value)
}";
        let member = offset_of(text, "val value") + 4;
        // Declaration, the super constructor argument and show(); the Base
        // constructor parameter is a different symbol.
        assert_eq!(symbol_usages(text, member).len(), 3);
        assert_eq!(unrelated(text, member).len(), 1);
    }
}
