//! Call hierarchy: who calls whom, from a deliberately simple source scan.
//!
//! Android Studio's Call Hierarchy expands a method into its callers or
//! callees. A full implementation asks a language server; this module keeps the
//! same tree shape from a line scanner so the tool window still works offline.
//! A function starts at a `fun name(`, `void name(` or `type name(` line and
//! ends when its brace block closes. Inside it, every `identifier(` that is not
//! a control keyword becomes a call site.

use std::collections::{HashSet, VecDeque};

/// One call from `caller` to `callee` at a 1-based line in `path`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallSite {
    pub caller: String,
    pub callee: String,
    pub path: String,
    pub line: usize,
}

/// Statement keywords that look like calls but are not callees.
const CONTROL: &[&str] = &[
    "if", "for", "while", "when", "switch", "catch", "return", "new",
];

/// Scan `text` for calls made from functions declared in it, tagging each one
/// with `path`. Lines are 1-based; comments and string bodies are ignored.
pub fn parse_calls(path: &str, text: &str) -> Vec<CallSite> {
    let mut out = Vec::new();
    let mut frames: Vec<Frame> = Vec::new();
    let mut depth: i32 = 0;
    let mut scan = ScanState::default();

    for (index, raw) in text.lines().enumerate() {
        let code = code_only(raw, &mut scan);
        if code.trim().is_empty() {
            continue;
        }

        let declaration = function_on(&code);
        if let Some(found) = &declaration {
            // Nested functions get their own frame; a call belongs to the
            // innermost function that encloses it.
            frames.push(Frame {
                name: found.name.clone(),
                base: depth,
                opened: false,
            });
        }

        if let Some(caller) = frames.last().map(|frame| frame.name.as_str()) {
            for callee in calls_on(&code, declaration.as_ref()) {
                out.push(CallSite {
                    caller: caller.to_string(),
                    callee,
                    path: path.to_string(),
                    line: index + 1,
                });
            }
        }

        depth += brace_delta(&code);
        close_frames(&mut frames, depth, code.contains('{'));
    }

    out
}

/// Direct callers of `callee`, deduplicated and sorted by name.
pub fn callers<'a>(sites: &'a [CallSite], callee: &str) -> Vec<&'a str> {
    let mut names: Vec<&str> = sites
        .iter()
        .filter(|site| site.callee == callee)
        .map(|site| site.caller.as_str())
        .collect();
    names.sort_unstable();
    names.dedup();
    names
}

/// Direct callees of `caller`, deduplicated in source order.
pub fn callees<'a>(sites: &'a [CallSite], caller: &str) -> Vec<&'a str> {
    let mut names = Vec::new();
    for site in sites {
        let callee = site.callee.as_str();
        if site.caller == caller && !names.contains(&callee) {
            names.push(callee);
        }
    }
    names
}

/// Every function that reaches `callee`, directly or through another caller.
/// The start symbol is never included, even when the graph has a cycle.
pub fn transitive_callers<'a>(sites: &'a [CallSite], callee: &str) -> Vec<&'a str> {
    transitive(sites, callee, false)
}

/// Every function reachable from `caller`, directly or through another callee.
/// The start symbol is never included, even when the graph has a cycle.
pub fn transitive_callees<'a>(sites: &'a [CallSite], caller: &str) -> Vec<&'a str> {
    transitive(sites, caller, true)
}

/// Breadth-first walk in first-seen order. `seen` makes cycles terminate.
fn transitive<'a>(sites: &'a [CallSite], start: &str, forward: bool) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();
    let mut queue: VecDeque<&str> = VecDeque::new();

    for site in sites {
        let (from, to) = edge(site, forward);
        if from == start && to != start && seen.insert(to) {
            out.push(to);
            queue.push_back(to);
        }
    }

    while let Some(name) = queue.pop_front() {
        for site in sites {
            let (from, to) = edge(site, forward);
            if from == name && to != start && seen.insert(to) {
                out.push(to);
                queue.push_back(to);
            }
        }
    }

    out
}

/// Pick the direction of one edge: caller -> callee, or callee -> caller.
fn edge<'a>(site: &'a CallSite, forward: bool) -> (&'a str, &'a str) {
    if forward {
        (&site.caller, &site.callee)
    } else {
        (&site.callee, &site.caller)
    }
}

/// One entry of a navigable call hierarchy: a function reached during a walk.
///
/// `depth` is the distance from the function the walk started at (its direct
/// neighbours have depth 1); `path` and `line` locate the call that reached it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub name: String,
    pub depth: usize,
    pub path: String,
    pub line: usize,
}

/// Callers of `callee` as a breadth-first tree, nearest first.
///
/// The start symbol is never returned, even when the graph has a cycle.
pub fn caller_tree(sites: &[CallSite], callee: &str) -> Vec<Node> {
    walk(sites, callee, false)
}

/// Callees of `caller` as a breadth-first tree, nearest first.
///
/// The start symbol is never returned, even when the graph has a cycle.
pub fn callee_tree(sites: &[CallSite], caller: &str) -> Vec<Node> {
    walk(sites, caller, true)
}

/// Breadth-first walk in first-seen order, recording depth and the call site
/// that reached each node. `seen` makes cycles terminate.
fn walk(sites: &[CallSite], start: &str, forward: bool) -> Vec<Node> {
    let mut out = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();
    let mut queue: VecDeque<(&str, usize)> = VecDeque::new();
    seen.insert(start);

    for site in sites {
        let (from, to) = edge(site, forward);
        if from == start && to != start && seen.insert(to) {
            out.push(Node {
                name: to.to_string(),
                depth: 1,
                path: site.path.clone(),
                line: site.line,
            });
            queue.push_back((to, 1));
        }
    }

    while let Some((name, depth)) = queue.pop_front() {
        for site in sites {
            let (from, to) = edge(site, forward);
            if from == name && to != start && seen.insert(to) {
                out.push(Node {
                    name: to.to_string(),
                    depth: depth + 1,
                    path: site.path.clone(),
                    line: site.line,
                });
                queue.push_back((to, depth + 1));
            }
        }
    }

    out
}

/// A function whose brace block is still open.
struct Frame {
    name: String,
    /// Brace depth just before the declaration line.
    base: i32,
    /// Whether the function's opening brace has been seen. A declaration and
    /// its `{` may sit on different lines.
    opened: bool,
}

/// Pop frames whose block has closed. An empty body such as `fun f() {}` has a
/// zero brace delta, so seeing `{` also counts as opening the frame.
fn close_frames(frames: &mut Vec<Frame>, depth: i32, saw_open: bool) {
    loop {
        let done = match frames.last_mut() {
            Some(frame) => {
                if !frame.opened && (saw_open || depth > frame.base) {
                    frame.opened = true;
                }
                frame.opened && depth <= frame.base
            }
            None => break,
        };
        if done {
            frames.pop();
        } else {
            break;
        }
    }
}

/// An identifier with its byte span in the line.
struct Word<'a> {
    start: usize,
    end: usize,
    text: &'a str,
}

/// Identifier words, in source order.
fn words(code: &str) -> Vec<Word<'_>> {
    let chars: Vec<(usize, char)> = code.char_indices().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let (start, ch) = chars[i];
        if ch.is_alphabetic() || ch == '_' {
            let mut next = i + 1;
            while next < chars.len() && (chars[next].1.is_alphanumeric() || chars[next].1 == '_') {
                next += 1;
            }
            let end = chars
                .get(next)
                .map(|(offset, _)| *offset)
                .unwrap_or(code.len());
            out.push(Word {
                start,
                end,
                text: &code[start..end],
            });
            i = next;
        } else {
            i += 1;
        }
    }
    out
}

/// A recognised function declaration and where its name starts.
struct Declaration {
    name: String,
    name_start: usize,
}

/// Find `fun name(`, `void name(` or `type name(` on a line.
fn function_on(code: &str) -> Option<Declaration> {
    let tokens = words(code);
    for keyword in &tokens {
        if !matches!(keyword.text, "fun" | "void" | "type") {
            continue;
        }
        let Some(relative) = code[keyword.end..].find('(') else {
            continue;
        };
        let open = keyword.end + relative;
        // The nearest identifier before the parameter list is the name. This
        // also handles `fun String.extension(`.
        let Some(name) = tokens
            .iter()
            .rev()
            .find(|word| word.start >= keyword.end && word.end <= open)
        else {
            continue;
        };
        return Some(Declaration {
            name: name.text.to_string(),
            name_start: name.start,
        });
    }
    None
}

/// Every `identifier(` on the line except control keywords and the function's
/// own declaration name.
fn calls_on(code: &str, declaration: Option<&Declaration>) -> Vec<String> {
    let mut out = Vec::new();
    for word in words(code) {
        if CONTROL.contains(&word.text) {
            continue;
        }
        if declaration.map_or(false, |decl| decl.name_start == word.start) {
            continue;
        }
        if code[word.end..].trim_start().starts_with('(') {
            out.push(word.text.to_string());
        }
    }
    out
}

/// Count `{` minus `}`, ignoring comments and string bodies (already blanked
/// by `code_only`).
fn brace_delta(code: &str) -> i32 {
    code.chars().fold(0, |delta, ch| match ch {
        '{' => delta + 1,
        '}' => delta - 1,
        _ => delta,
    })
}

/// What survives across lines while blanking comments and strings.
#[derive(Default)]
struct ScanState {
    block_comment: bool,
}

/// Blank out comments and string/char literal bodies. Block comments can span
/// lines, so the state is carried from one line to the next.
fn code_only(line: &str, state: &mut ScanState) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if state.block_comment {
            if ch == '*' && chars.get(i + 1) == Some(&'/') {
                state.block_comment = false;
                i += 2;
            } else {
                i += 1;
            }
            out.push(' ');
            continue;
        }
        if ch == '/' && chars.get(i + 1) == Some(&'/') {
            break;
        }
        if ch == '/' && chars.get(i + 1) == Some(&'*') {
            state.block_comment = true;
            i += 2;
            out.push(' ');
            continue;
        }
        if ch == '"' || ch == '\'' {
            let quote = ch;
            i += 1;
            while i < chars.len() {
                if chars[i] == '\\' {
                    i += 2;
                    continue;
                }
                if chars[i] == quote {
                    i += 1;
                    break;
                }
                i += 1;
            }
            out.push(' ');
            continue;
        }
        out.push(ch);
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_function_calling_another_is_recorded() {
        let source = "\
fun first() {
    second()
}

fun second() {
}
";
        let sites = parse_calls("Sample.kt", source);
        assert_eq!(sites.len(), 1);
        assert_eq!(sites[0].caller, "first");
        assert_eq!(sites[0].callee, "second");
        assert_eq!(sites[0].path, "Sample.kt");
        assert_eq!(sites[0].line, 2);
        assert_eq!(callers(&sites, "second"), vec!["first"]);
        assert_eq!(callees(&sites, "first"), vec!["second"]);
    }

    #[test]
    fn a_method_can_call_two_helpers() {
        let source = "\
class Screen {
    void show() {
        bind()
        draw()
    }
}
";
        let sites = parse_calls("Screen.java", source);
        assert_eq!(sites.len(), 2);
        assert_eq!(callees(&sites, "show"), vec!["bind", "draw"]);
        assert_eq!(callers(&sites, "draw"), vec!["show"]);
    }

    #[test]
    fn control_keywords_are_not_calls() {
        let source = "\
fun controls() {
    if (ready()) { for (item in items()) { use(item) } }
    while (waiting()) {}
    when (state()) {}
    switch (key()) {}
    try { } catch (problem()) {}
    return result()
    new Widget()
}
";
        let sites = parse_calls("Controls.kt", source);
        let names: Vec<&str> = sites.iter().map(|site| site.callee.as_str()).collect();
        for control in [
            "if", "for", "while", "when", "switch", "catch", "return", "new",
        ] {
            assert!(
                !names.contains(&control),
                "{control} is not a call: {names:?}"
            );
        }
        for call in [
            "ready", "items", "use", "waiting", "state", "key", "problem", "result", "Widget",
        ] {
            assert!(names.contains(&call), "{call} is missing: {names:?}");
        }
    }

    #[test]
    fn transitive_callers_walk_up_in_first_seen_order() {
        let sites = vec![call("a", "b"), call("b", "c"), call("d", "c")];
        assert_eq!(transitive_callers(&sites, "c"), vec!["b", "d", "a"]);
        assert_eq!(transitive_callees(&sites, "a"), vec!["b", "c"]);
    }

    #[test]
    fn a_cycle_terminates_and_does_not_repeat_the_start() {
        let sites = vec![call("a", "b"), call("b", "a")];
        assert_eq!(transitive_callers(&sites, "a"), vec!["b"]);
        assert_eq!(transitive_callees(&sites, "a"), vec!["b"]);
    }

    #[test]
    fn direct_neighbours_are_deduplicated() {
        let sites = vec![call("a", "b"), call("a", "b"), call("c", "b")];
        assert_eq!(callers(&sites, "b"), vec!["a", "c"]);
        assert_eq!(callees(&sites, "a"), vec!["b"]);
    }

    #[test]
    fn comment_lines_are_skipped() {
        let source = "\
fun work() {
    // hidden()
    /* also_hidden()
       still_hidden()
    */
    visible()
}
";
        let sites = parse_calls("Comments.kt", source);
        assert_eq!(sites.len(), 1);
        assert_eq!(sites[0].callee, "visible");
    }

    #[test]
    fn caller_tree_records_depth_and_call_site() {
        let sites = vec![
            site("a", "b", "A.kt", 3),
            site("b", "c", "B.kt", 7),
        ];

        let nodes = caller_tree(&sites, "c");
        assert_eq!(nodes.len(), 2);
        assert_eq!(nodes[0].name, "b");
        assert_eq!(nodes[0].depth, 1);
        assert_eq!(nodes[0].path, "B.kt");
        assert_eq!(nodes[0].line, 7);
        assert_eq!(nodes[1].name, "a");
        assert_eq!(nodes[1].depth, 2);
        assert_eq!(nodes[1].path, "A.kt");
        assert_eq!(nodes[1].line, 3);
    }

    #[test]
    fn callee_tree_records_depth_and_call_site() {
        let sites = vec![
            site("a", "b", "A.kt", 3),
            site("b", "c", "B.kt", 7),
        ];

        let nodes = callee_tree(&sites, "a");
        assert_eq!(nodes.len(), 2);
        assert_eq!(nodes[0].name, "b");
        assert_eq!(nodes[0].depth, 1);
        assert_eq!(nodes[0].path, "A.kt");
        assert_eq!(nodes[0].line, 3);
        assert_eq!(nodes[1].name, "c");
        assert_eq!(nodes[1].depth, 2);
        assert_eq!(nodes[1].path, "B.kt");
        assert_eq!(nodes[1].line, 7);
    }

    #[test]
    fn call_tree_cycle_does_not_repeat_the_start() {
        let sites = vec![call("a", "b"), call("b", "a")];

        assert_eq!(caller_tree(&sites, "a").len(), 1);
        assert_eq!(callee_tree(&sites, "a").len(), 1);
    }

    fn site(caller: &str, callee: &str, path: &str, line: usize) -> CallSite {
        CallSite {
            caller: caller.to_string(),
            callee: callee.to_string(),
            path: path.to_string(),
            line,
        }
    }

    fn call(caller: &str, callee: &str) -> CallSite {
        CallSite {
            caller: caller.to_string(),
            callee: callee.to_string(),
            path: "test".to_string(),
            line: 1,
        }
    }
}
