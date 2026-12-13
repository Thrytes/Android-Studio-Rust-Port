//! CMake target model: resolve a native library to its target, sources and links.
//!
//! Build files are read as text before CMake runs, so this module records only
//! what the declarations literally say. Commands may span lines, a target may
//! be declared more than once, and a link may name a target from another
//! directory or a system library such as `log`; all of those are kept as-is.

use std::collections::VecDeque;

/// One CMake target and the source/link edges declared for it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Target {
    pub name: String,
    pub sources: Vec<String>,
    pub links: Vec<String>,
}

/// Keywords that describe a target declaration rather than a source file.
const DECLARATION_KEYWORDS: &[&str] = &["EXCLUDE_FROM_ALL", "IMPORTED", "GLOBAL", "ALIAS"];
/// Library kinds accepted by `add_library`.
const LIBRARY_KEYWORDS: &[&str] =
    &["STATIC", "SHARED", "MODULE", "OBJECT", "INTERFACE", "UNKNOWN"];
/// Executable flags accepted by `add_executable`.
const EXECUTABLE_KEYWORDS: &[&str] = &["WIN32", "MACOSX_BUNDLE"];
/// Visibility and debug/optimized markers accepted by `target_link_libraries`.
const LINK_KEYWORDS: &[&str] = &[
    "PUBLIC",
    "PRIVATE",
    "INTERFACE",
    "LINK_PUBLIC",
    "LINK_PRIVATE",
    "LINK_INTERFACE_LIBRARIES",
    "debug",
    "optimized",
    "general",
];

/// Parse target declarations and link edges out of CMake text.
///
/// Repeated declarations of the same target are merged, then each list is
/// sorted and deduplicated. Targets are sorted by name so callers can compare
/// two build files without depending on declaration order.
pub fn parse(text: &str) -> Vec<Target> {
    let mut targets = Vec::new();
    for (command, arguments) in commands(text) {
        match command.as_str() {
            "add_library" => declare_target(&mut targets, &arguments, false),
            "add_executable" => declare_target(&mut targets, &arguments, true),
            "target_link_libraries" => link_target(&mut targets, &arguments),
            _ => {}
        }
    }
    for target in &mut targets {
        sort_dedupe(&mut target.sources);
        sort_dedupe(&mut target.links);
    }
    targets.sort_by(|left, right| left.name.cmp(&right.name));
    targets
}

/// Sources compiled into `name`, in the target's stored order.
pub fn sources_of<'a>(targets: &'a [Target], name: &str) -> Vec<&'a str> {
    targets
        .iter()
        .filter(|target| target.name == name)
        .flat_map(|target| target.sources.iter().map(String::as_str))
        .collect()
}

/// Link dependencies declared by `name`, in the target's stored order.
pub fn links_of<'a>(targets: &'a [Target], name: &str) -> Vec<&'a str> {
    targets
        .iter()
        .filter(|target| target.name == name)
        .flat_map(|target| target.links.iter().map(String::as_str))
        .collect()
}

/// Target that compiles `source`, or `None` when no declaration lists it.
///
/// Source names are compared exactly: no configure step has expanded paths or
/// variables, so guessing at normalization here would hide real differences.
pub fn defining_target<'a>(targets: &'a [Target], source: &str) -> Option<&'a Target> {
    targets
        .iter()
        .find(|target| target.sources.iter().any(|listed| listed == source))
}

/// Transitive link dependencies of `name`, excluding `name` itself.
///
/// Traversal is breadth-first so the result is in first-seen order: direct
/// links first, then their links. A target already seen is never expanded
/// again, which makes cycles terminate.
pub fn link_closure(targets: &[Target], name: &str) -> Vec<String> {
    let mut seen = vec![name.to_string()];
    let mut queue = VecDeque::new();
    queue.push_back(name.to_string());
    let mut closure = Vec::new();
    while let Some(current) = queue.pop_front() {
        let Some(target) = targets.iter().find(|target| target.name == current) else {
            continue;
        };
        for link in &target.links {
            if seen.iter().any(|entry| entry == link) {
                continue;
            }
            seen.push(link.clone());
            closure.push(link.clone());
            queue.push_back(link.clone());
        }
    }
    closure
}

/// One-line count of targets, libraries and source entries.
///
/// A library is a declared target that another target links to. Link names
/// that are only system libraries, such as `log`, are not counted because no
/// target declares them.
pub fn summary(targets: &[Target]) -> String {
    let libraries = targets
        .iter()
        .filter(|target| {
            targets.iter().any(|other| {
                other.name != target.name
                    && other.links.iter().any(|link| link == &target.name)
            })
        })
        .count();
    let sources: usize = targets.iter().map(|target| target.sources.len()).sum();
    format!(
        "{} target(s), {} librar(ies), {} source(s)",
        targets.len(),
        libraries,
        sources
    )
}

/// Add a declaration's sources to a target, creating it on first sight.
fn declare_target(targets: &mut Vec<Target>, arguments: &[String], executable: bool) {
    let Some((name, rest)) = arguments.split_first() else {
        return;
    };
    // An ALIAS is another name for an existing target, not a buildable one.
    if matches!(rest.first(), Some(argument) if argument.eq_ignore_ascii_case("ALIAS")) {
        return;
    }
    let target = target_mut(targets, name);
    for argument in rest {
        if !is_declaration_keyword(argument, executable) {
            target.sources.push(argument.clone());
        }
    }
}

/// Add link edges to a target, creating a placeholder if it is linked before
/// its declaration is seen.
fn link_target(targets: &mut Vec<Target>, arguments: &[String]) {
    let Some((name, rest)) = arguments.split_first() else {
        return;
    };
    let links = rest.iter().filter(|argument| !is_link_keyword(argument));
    let target = target_mut(targets, name);
    target.links.extend(links.cloned());
}

fn is_declaration_keyword(argument: &str, executable: bool) -> bool {
    let kind_keywords = if executable {
        EXECUTABLE_KEYWORDS
    } else {
        LIBRARY_KEYWORDS
    };
    DECLARATION_KEYWORDS
        .iter()
        .chain(kind_keywords)
        .any(|keyword| argument.eq_ignore_ascii_case(keyword))
}

fn is_link_keyword(argument: &str) -> bool {
    LINK_KEYWORDS
        .iter()
        .any(|keyword| argument.eq_ignore_ascii_case(keyword))
}

/// Mutable target by name, appending a fresh entry when none exists yet.
fn target_mut<'a>(targets: &'a mut Vec<Target>, name: &str) -> &'a mut Target {
    if let Some(index) = targets.iter().position(|target| target.name == name) {
        return &mut targets[index];
    }
    let index = targets.len();
    targets.push(Target {
        name: name.to_string(),
        sources: Vec::new(),
        links: Vec::new(),
    });
    &mut targets[index]
}

/// Sort and remove duplicates, keeping the lists stable for comparisons.
fn sort_dedupe(values: &mut Vec<String>) {
    values.sort();
    values.dedup();
}

/// Command name (lowercased) and its tokenized arguments, in source order.
///
/// Scanning for commands instead of lines is what lets an argument list span
/// several lines; comments and quoted text are skipped while finding the
/// matching closing parenthesis.
fn commands(text: &str) -> Vec<(String, Vec<String>)> {
    let mut result = Vec::new();
    let mut index = 0;
    while index < text.len() {
        let Some(ch) = text[index..].chars().next() else {
            break;
        };
        if ch.is_whitespace() {
            index += ch.len_utf8();
            continue;
        }
        if ch == '#' {
            index = skip_comment(text, index);
            continue;
        }
        if !is_command_start(ch) {
            index += ch.len_utf8();
            continue;
        }
        let start = index;
        index += ch.len_utf8();
        while index < text.len() {
            let Some(next) = text[index..].chars().next() else {
                break;
            };
            if is_command_char(next) {
                index += next.len_utf8();
            } else {
                break;
            }
        }
        let command = &text[start..index];
        // CMake allows whitespace, and even comments, before the `(`.
        let open = skip_trivia(text, index);
        if open < text.len() && text[open..].starts_with('(') {
            let (body, end) = command_body(text, open + 1);
            result.push((command.to_ascii_lowercase(), tokenize(body)));
            index = end;
        } else {
            index = open;
        }
    }
    result
}

fn is_command_start(ch: char) -> bool {
    ch.is_ascii_alphabetic() || ch == '_'
}

fn is_command_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

fn skip_trivia(text: &str, mut index: usize) -> usize {
    while index < text.len() {
        let Some(ch) = text[index..].chars().next() else {
            break;
        };
        if ch.is_whitespace() {
            index += ch.len_utf8();
        } else if ch == '#' {
            index = skip_comment(text, index);
        } else {
            break;
        }
    }
    index
}

/// Command body starting just after `(`, plus the index after its `)`.
fn command_body(text: &str, start: usize) -> (&str, usize) {
    let mut depth = 1usize;
    let mut index = start;
    while index < text.len() {
        let Some(ch) = text[index..].chars().next() else {
            break;
        };
        match ch {
            '"' => index = skip_quoted(text, index),
            '#' => index = skip_comment(text, index),
            '[' if bracket_open_len(&text[index..]).is_some() => {
                index = skip_bracket(text, index)
            }
            '(' => {
                depth += 1;
                index += 1;
            }
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return (&text[start..index], index + 1);
                }
                index += 1;
            }
            _ => index += ch.len_utf8(),
        }
    }
    (&text[start..], text.len())
}

fn skip_quoted(text: &str, start: usize) -> usize {
    let mut index = start + 1;
    while index < text.len() {
        let Some(ch) = text[index..].chars().next() else {
            break;
        };
        if ch == '\\' {
            index += 1;
            if let Some(escaped) = text[index..].chars().next() {
                index += escaped.len_utf8();
            }
        } else if ch == '"' {
            return index + 1;
        } else {
            index += ch.len_utf8();
        }
    }
    text.len()
}

fn skip_comment(text: &str, start: usize) -> usize {
    let after = &text[start + 1..];
    if let Some(open) = bracket_open_len(after) {
        let close = bracket_close(open);
        let body = start + 1 + open;
        if let Some(offset) = text[body..].find(&close) {
            return body + offset + close.len();
        }
        return text.len();
    }
    text[start..]
        .find('\n')
        .map_or(text.len(), |offset| start + offset + 1)
}

/// Length of a `[[`, `[=[`, ... opener, or `None` when `text` is not one.
fn bracket_open_len(text: &str) -> Option<usize> {
    let mut chars = text.chars();
    if chars.next()? != '[' {
        return None;
    }
    let mut equals = 0;
    for ch in chars {
        match ch {
            '=' => equals += 1,
            '[' => return Some(equals + 2),
            _ => return None,
        }
    }
    None
}

fn bracket_close(open_len: usize) -> String {
    let mut close = String::with_capacity(open_len);
    close.push(']');
    for _ in 0..open_len.saturating_sub(2) {
        close.push('=');
    }
    close.push(']');
    close
}

fn skip_bracket(text: &str, start: usize) -> usize {
    let Some(open) = bracket_open_len(&text[start..]) else {
        return start + 1;
    };
    let close = bracket_close(open);
    let body = start + open;
    text[body..]
        .find(&close)
        .map_or(text.len(), |offset| body + offset + close.len())
}

/// Split command arguments, dropping comments and unquoting values.
fn tokenize(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut index = 0;
    while index < text.len() {
        let Some(ch) = text[index..].chars().next() else {
            break;
        };
        if ch.is_whitespace() {
            index += ch.len_utf8();
            continue;
        }
        if ch == '#' {
            index = skip_comment(text, index);
            continue;
        }
        if ch == '"' {
            let (value, end) = quoted_value(text, index);
            if !value.is_empty() {
                tokens.push(value);
            }
            index = end;
            continue;
        }
        if ch == '[' {
            if let Some(open) = bracket_open_len(&text[index..]) {
                let close = bracket_close(open);
                let body = index + open;
                if let Some(offset) = text[body..].find(&close) {
                    let value = &text[body..body + offset];
                    if !value.is_empty() {
                        tokens.push(value.to_string());
                    }
                    index = body + offset + close.len();
                } else {
                    let value = &text[body..];
                    if !value.is_empty() {
                        tokens.push(value.to_string());
                    }
                    index = text.len();
                }
                continue;
            }
        }
        let (parts, end) = unquoted_parts(text, index);
        tokens.extend(parts);
        index = end;
    }
    tokens
}

fn quoted_value(text: &str, start: usize) -> (String, usize) {
    let mut value = String::new();
    let mut index = start + 1;
    while index < text.len() {
        let Some(ch) = text[index..].chars().next() else {
            break;
        };
        match ch {
            '\\' => {
                index += 1;
                if let Some(escaped) = text[index..].chars().next() {
                    value.push(unescape(escaped));
                    index += escaped.len_utf8();
                }
            }
            '"' => return (value, index + 1),
            _ => {
                value.push(ch);
                index += ch.len_utf8();
            }
        }
    }
    (value, text.len())
}

/// Read an unquoted argument, splitting it on CMake's `;` list separator.
fn unquoted_parts(text: &str, start: usize) -> (Vec<String>, usize) {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut index = start;
    while index < text.len() {
        let Some(ch) = text[index..].chars().next() else {
            break;
        };
        if ch.is_whitespace() || ch == '#' {
            break;
        }
        if ch == '\\' {
            index += 1;
            if let Some(escaped) = text[index..].chars().next() {
                current.push(unescape(escaped));
                index += escaped.len_utf8();
            }
            continue;
        }
        if ch == ';' {
            if !current.is_empty() {
                parts.push(std::mem::take(&mut current));
            }
            index += 1;
            continue;
        }
        current.push(ch);
        index += ch.len_utf8();
    }
    if !current.is_empty() {
        parts.push(current);
    }
    (parts, index)
}

fn unescape(ch: char) -> char {
    match ch {
        'n' => '\n',
        't' => '\t',
        'r' => '\r',
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target_names(targets: &[Target]) -> Vec<&str> {
        targets.iter().map(|target| target.name.as_str()).collect()
    }

    #[test]
    fn parses_library_targets() {
        let targets = parse(
            "add_library(native SHARED native.cpp util.cpp)\n\
             add_library(core STATIC core.cpp)\n",
        );
        assert_eq!(target_names(&targets), ["core", "native"]);
        assert_eq!(targets[1].sources, ["native.cpp", "util.cpp"]);
    }

    #[test]
    fn parses_executable_targets() {
        let targets = parse("add_executable(app WIN32 main.cpp)\n");
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].name, "app");
        assert_eq!(targets[0].sources, ["main.cpp"]);
    }

    #[test]
    fn parses_links() {
        let targets = parse(
            "add_library(native SHARED native.cpp)\n\
             target_link_libraries(native PRIVATE log PUBLIC android)\n",
        );
        assert_eq!(links_of(&targets, "native"), ["android", "log"]);
    }

    #[test]
    fn merges_repeated_declarations() {
        let targets = parse(
            "add_library(native SHARED a.cpp)\n\
             add_library(native STATIC b.cpp a.cpp)\n\
             target_link_libraries(native log)\n\
             target_link_libraries(native android log)\n",
        );
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].sources, ["a.cpp", "b.cpp"]);
        assert_eq!(targets[0].links, ["android", "log"]);
    }

    #[test]
    fn sorts_targets_and_their_lists() {
        let targets = parse(
            "add_library(zeta SHARED z.cpp)\n\
             add_library(alpha SHARED b.cpp a.cpp)\n\
             target_link_libraries(alpha zeta)\n",
        );
        assert_eq!(target_names(&targets), ["alpha", "zeta"]);
        assert_eq!(targets[0].sources, ["a.cpp", "b.cpp"]);
        assert_eq!(targets[0].links, ["zeta"]);
    }

    #[test]
    fn returns_sources_of_a_target() {
        let targets = parse(
            "add_library(native SHARED b.cpp a.cpp)\n\
             add_executable(app main.cpp)\n",
        );
        assert_eq!(sources_of(&targets, "native"), ["a.cpp", "b.cpp"]);
        assert!(sources_of(&targets, "missing").is_empty());
    }

    #[test]
    fn returns_links_of_a_target() {
        let targets = parse(
            "add_library(native SHARED native.cpp)\n\
             target_link_libraries(native android log)\n",
        );
        assert_eq!(links_of(&targets, "native"), ["android", "log"]);
        assert!(links_of(&targets, "missing").is_empty());
    }

    #[test]
    fn finds_defining_target_and_reports_missing() {
        let targets = parse(
            "add_library(native SHARED native.cpp)\n\
             add_executable(app main.cpp)\n",
        );
        assert_eq!(
            defining_target(&targets, "main.cpp").map(|target| target.name.as_str()),
            Some("app")
        );
        assert!(defining_target(&targets, "ghost.cpp").is_none());
    }

    #[test]
    fn closure_is_transitive_and_cycle_safe() {
        let targets = parse(
            "add_library(a SHARED a.cpp)\n\
             add_library(b SHARED b.cpp)\n\
             add_library(c SHARED c.cpp)\n\
             add_library(d SHARED d.cpp)\n\
             target_link_libraries(a b c)\n\
             target_link_libraries(b d)\n\
             target_link_libraries(c b)\n\
             target_link_libraries(d a)\n",
        );
        assert_eq!(link_closure(&targets, "a"), ["b", "c", "d"]);
        assert!(!link_closure(&targets, "a").contains(&"a".to_string()));
    }

    #[test]
    fn summarizes_targets_libraries_and_sources() {
        let targets = parse(
            "add_library(native SHARED native.cpp util.cpp)\n\
             add_library(core STATIC core.cpp extra.cpp)\n\
             add_executable(app main.cpp)\n\
             target_link_libraries(native core)\n\
             target_link_libraries(app native)\n",
        );
        assert_eq!(summary(&targets), "3 target(s), 2 librar(ies), 5 source(s)");
    }

    #[test]
    fn parses_empty_text() {
        let targets = parse("");
        assert!(targets.is_empty());
        assert!(sources_of(&targets, "missing").is_empty());
        assert_eq!(link_closure(&targets, "missing"), Vec::<String>::new());
        assert_eq!(summary(&targets), "0 target(s), 0 librar(ies), 0 source(s)");
    }

    #[test]
    fn reads_commands_across_lines_and_skips_comments() {
        let targets = parse(
            "# add_library(ghost SHARED ghost.cpp)\n\
             add_library(native SHARED\n\
                 a.cpp # first source\n\
                 b.cpp)\n\
             target_link_libraries(native\n\
                 PRIVATE log)\n",
        );
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].sources, ["a.cpp", "b.cpp"]);
        assert_eq!(targets[0].links, ["log"]);
    }
}
