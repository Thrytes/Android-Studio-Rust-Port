//! Native C/C++ code intelligence.
//!
//! Completion and go-to-definition for native sources are only as good as the
//! compilation flags used to build them: an include path that differs from the
//! real target hides headers, and a missing define changes which branch of the
//! code is visible. This module keeps that flag data small and parseable, reads
//! the `compile_commands.json` shape emitted by CMake/Ninja, and answers the
//! editor questions that need it (include completion, member completion,
//! definition lookup).
//!
//! Offsets are character offsets, matching the editor's caret model.

/// Include paths, preprocessor defines and the language standard for one file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CompileFlags {
    pub includes: Vec<String>,
    pub defines: Vec<String>,
    pub std: Option<String>,
}

/// Parse the flag subset that matters for native intelligence.
///
/// Both the separated (`-I dir`, `-D FOO`) and joined (`-Iinc`, `-DFOO`) spellings
/// occur in real build commands, so both are accepted. Results are sorted and
/// deduplicated: the same `-I` is often repeated by nested build systems, and a
/// stable order keeps completion candidates deterministic.
pub fn parse_flags(text: &str) -> CompileFlags {
    let tokens: Vec<&str> = text.split_whitespace().collect();
    let mut includes = Vec::new();
    let mut defines = Vec::new();
    let mut std = None;

    let mut index = 0;
    while index < tokens.len() {
        let token = tokens[index];
        if token == "-I" || token == "-isystem" {
            // Separated form: the value is the next token.
            if let Some(value) = tokens.get(index + 1) {
                includes.push((*value).to_string());
                index += 2;
                continue;
            }
        } else if let Some(value) = token.strip_prefix("-I") {
            // Joined form, e.g. -Iinc. A bare -I was handled above.
            if !value.is_empty() {
                includes.push(value.to_string());
            }
        } else if token == "-D" {
            if let Some(value) = tokens.get(index + 1) {
                defines.push((*value).to_string());
                index += 2;
                continue;
            }
        } else if let Some(value) = token.strip_prefix("-D") {
            if !value.is_empty() {
                defines.push(value.to_string());
            }
        } else if let Some(value) = token.strip_prefix("-std=") {
            // Last wins, mirroring how a compiler applies a later -std flag.
            std = Some(value.to_string());
        }
        index += 1;
    }

    includes.sort();
    includes.dedup();
    defines.sort();
    defines.dedup();

    CompileFlags {
        includes,
        defines,
        std,
    }
}

/// Read the `compile_commands.json` subset with `"file"` and `"command"` keys.
///
/// This is deliberately a scanner rather than a JSON dependency: only two keys
/// and their string values are needed, and strings may contain escaped quotes or
/// backslashes (common in Windows paths). Entries are sorted by file so callers
/// get a stable index regardless of the order the build system wrote them.
pub fn parse_compile_commands(text: &str) -> Vec<(String, CompileFlags)> {
    let chars: Vec<char> = text.chars().collect();
    let mut entries = Vec::new();
    let mut file: Option<String> = None;
    let mut command: Option<String> = None;
    let mut depth = 0usize;
    let mut index = 0;

    while index < chars.len() {
        match chars[index] {
            '{' => {
                depth += 1;
                // Each top-level object is one compilation unit.
                if depth == 1 {
                    file = None;
                    command = None;
                }
                index += 1;
            }
            '}' => {
                if depth == 1 {
                    if let (Some(file), Some(command)) = (file.take(), command.take()) {
                        entries.push((file, parse_flags(&command)));
                    }
                }
                depth = depth.saturating_sub(1);
                index += 1;
            }
            '"' => {
                let Some((key, next)) = parse_json_string(&chars, index) else {
                    break;
                };
                index = next;
                // Only keys directly inside a compilation object matter; a
                // string inside an "arguments" array is not a key.
                if depth == 1 {
                    let mut colon = index;
                    while chars.get(colon).is_some_and(|ch| ch.is_whitespace()) {
                        colon += 1;
                    }
                    if chars.get(colon) == Some(&':') {
                        colon += 1;
                        while chars.get(colon).is_some_and(|ch| ch.is_whitespace()) {
                            colon += 1;
                        }
                        if chars.get(colon) == Some(&'"') {
                            if let Some((value, after)) = parse_json_string(&chars, colon) {
                                match key.as_str() {
                                    "file" => file = Some(value),
                                    "command" => command = Some(value),
                                    _ => {}
                                }
                                index = after;
                            }
                        }
                    }
                }
            }
            _ => index += 1,
        }
    }

    // A truncated final object should still contribute when both keys were seen.
    if let (Some(file), Some(command)) = (file, command) {
        entries.push((file, parse_flags(&command)));
    }
    entries.sort_by(|left, right| left.0.cmp(&right.0));
    entries
}

/// Decode one JSON string starting at `start` (which must point at `"`).
///
/// Returns the decoded text and the index just past the closing quote. Unknown
/// escapes are kept literally instead of failing the whole scan, because a
/// single odd command should not hide every other entry.
fn parse_json_string(chars: &[char], start: usize) -> Option<(String, usize)> {
    let mut out = String::new();
    let mut index = start + 1;
    while index < chars.len() {
        match chars[index] {
            '"' => return Some((out, index + 1)),
            '\\' => {
                index += 1;
                let escaped = *chars.get(index)?;
                match escaped {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    '/' => out.push('/'),
                    'b' => out.push('\u{0008}'),
                    'f' => out.push('\u{000C}'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    'u' => {
                        let (ch, after) = parse_unicode_escape(chars, index + 1);
                        out.push(ch);
                        index = after.saturating_sub(1);
                    }
                    other => out.push(other),
                }
            }
            ch => out.push(ch),
        }
        index += 1;
    }
    None
}

/// Decode `\uXXXX`, combining a surrogate pair when the next escape is present.
fn parse_unicode_escape(chars: &[char], start: usize) -> (char, usize) {
    let Some(first) = hex4(chars, start) else {
        return ('\u{FFFD}', start);
    };
    let after_first = start + 4;
    if (0xD800..=0xDBFF).contains(&first)
        && chars.get(after_first) == Some(&'\\')
        && chars.get(after_first + 1) == Some(&'u')
    {
        if let Some(second) = hex4(chars, after_first + 2) {
            if (0xDC00..=0xDFFF).contains(&second) {
                let code = 0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00);
                if let Some(ch) = char::from_u32(code) {
                    return (ch, after_first + 6);
                }
            }
        }
    }
    (
        char::from_u32(first).unwrap_or('\u{FFFD}'),
        after_first,
    )
}

/// Read exactly four hex digits as a code unit.
fn hex4(chars: &[char], start: usize) -> Option<u32> {
    let mut value = 0u32;
    for offset in 0..4 {
        let digit = chars.get(start + offset)?.to_digit(16)?;
        value = value * 16 + digit;
    }
    Some(value)
}

/// What kind of completion the caret is asking for.
///
/// The prefix before the caret is all that matters; text after it is the user's
/// unfinished word. Character offsets keep this correct after multi-byte text.
pub fn completion_context(line: &str, offset: usize) -> &'static str {
    let prefix: String = line.chars().take(offset).collect();
    if inside_include(&prefix) {
        "include"
    } else if prefix.ends_with('.') || prefix.ends_with("->") || prefix.ends_with("::") {
        "member"
    } else {
        "keyword"
    }
}

/// Whether the caret sits inside the quoted header of an `#include` directive.
fn inside_include(prefix: &str) -> bool {
    let trimmed = prefix.trim_start();
    let Some(rest) = trimmed.strip_prefix("#include") else {
        return false;
    };
    // Reject lookalikes such as #include_next by requiring a directive boundary.
    if !rest.is_empty()
        && !rest.starts_with(|ch: char| ch.is_whitespace() || ch == '"' || ch == '<')
    {
        return false;
    }
    // An odd number of unescaped quotes means the closing quote is still ahead.
    let mut open = false;
    let mut escaped = false;
    for ch in rest.chars() {
        if escaped {
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == '"' {
            open = !open;
        }
    }
    open
}

/// Resolve `header` against every include directory, keeping paths that exist.
///
/// Paths are rendered with forward slashes because they double as editor labels
/// and as keys in the header index. The `exists` callback keeps this testable
/// without touching the filesystem.
pub fn include_candidates(
    flags: &CompileFlags,
    header: &str,
    exists: impl Fn(&str) -> bool,
) -> Vec<String> {
    let header = header.replace('\\', "/");
    let mut candidates = Vec::new();
    for directory in &flags.includes {
        let directory = directory.replace('\\', "/");
        let directory = directory.trim_end_matches('/');
        let candidate = if directory.is_empty() {
            header.clone()
        } else {
            format!("{directory}/{header}")
        };
        if exists(&candidate) {
            candidates.push(candidate);
        }
    }
    candidates.sort();
    candidates.dedup();
    candidates
}

/// First definition recorded for `symbol`, as `(file, line)`.
///
/// The index is expected to be ordered by the caller's preference (for example
/// a declaration before an out-of-line definition); the first match wins.
pub fn definition_hint(symbol: &str, index: &[(String, String, usize)]) -> Option<(String, usize)> {
    index
        .iter()
        .find(|(name, _, _)| name == symbol)
        .map(|(_, file, line)| (file.clone(), *line))
}

/// Compilation flags for `file` from a compile-commands index.
///
/// The exact path wins; otherwise a suffix match on the normalized path is
/// tried, because the build often writes absolute paths while the editor
/// holds a project-relative one (or the reverse). `None` means no compilation
/// unit is known for the file, so intelligence must stay textual rather than
/// pretend to know the target's flags.
pub fn flags_for_file<'a>(
    entries: &'a [(String, CompileFlags)],
    file: &str,
) -> Option<&'a CompileFlags> {
    let wanted = file.replace('\\', "/");
    let normalized = |path: &str| path.replace('\\', "/");
    entries
        .iter()
        .find(|(path, _)| normalized(path) == wanted)
        .or_else(|| {
            entries.iter().find(|(path, _)| {
                let path = normalized(path);
                ends_with_segment(&path, &wanted) || ends_with_segment(&wanted, &path)
            })
        })
        .map(|(_, flags)| flags)
}

/// Whether `path` ends with `suffix` at a path-segment boundary.
fn ends_with_segment(path: &str, suffix: &str) -> bool {
    path == suffix
        || path
            .strip_suffix(suffix)
            .map_or(false, |head| head.ends_with('/'))
}

/// One-line status for the native-intelligence UI.
pub fn summary(flags: &CompileFlags) -> String {
    let base = format!(
        "{} include dir(s), {} define(s)",
        flags.includes.len(),
        flags.defines.len()
    );
    match &flags.std {
        Some(std) => format!("{base}, {}", std.to_uppercase()),
        None => base,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn parses_every_supported_flag_form() {
        let flags = parse_flags("-I inc -Iinc2 -isystem sys -D FOO=1 -DBAR -std=c++17");
        assert_eq!(flags.includes, strings(&["inc", "inc2", "sys"]));
        assert_eq!(flags.defines, strings(&["BAR", "FOO=1"]));
        assert_eq!(flags.std.as_deref(), Some("c++17"));
    }

    #[test]
    fn deduplicates_and_sorts_flags() {
        let flags = parse_flags("-I z -I a -Ia -D Z=1 -D A -DA -std=c++20");
        assert_eq!(flags.includes, strings(&["a", "z"]));
        assert_eq!(flags.defines, strings(&["A", "Z=1"]));
        assert_eq!(flags.std.as_deref(), Some("c++20"));
    }

    #[test]
    fn parses_two_compile_commands_entries_sorted_by_file() {
        let text = r#"[
            {"directory": "/work", "file": "src/b.cpp", "command": "clang++ -Iinc -DB=1 -std=c++17"},
            {"file": "src/a.c", "command": "gcc -Iinclude -DA"}
        ]"#;
        let entries = parse_compile_commands(text);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].0, "src/a.c");
        assert_eq!(entries[0].1.includes, strings(&["include"]));
        assert_eq!(entries[0].1.defines, strings(&["A"]));
        assert_eq!(entries[1].0, "src/b.cpp");
        assert_eq!(entries[1].1.includes, strings(&["inc"]));
        assert_eq!(entries[1].1.defines, strings(&["B=1"]));
        assert_eq!(entries[1].1.std.as_deref(), Some("c++17"));
    }

    #[test]
    fn unescapes_compile_command_strings() {
        let text = r#"[
            {"file": "src/esc.cpp", "command": "clang++ -I\/opt\/inc -DNAME=\"value\""}
        ]"#;
        let entries = parse_compile_commands(text);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].0, "src/esc.cpp");
        assert_eq!(entries[0].1.includes, strings(&["/opt/inc"]));
        assert_eq!(entries[0].1.defines, strings(&["NAME=\"value\""]));
    }

    #[test]
    fn completion_contexts_follow_the_caret_prefix() {
        assert_eq!(completion_context("#include \"vec", 13), "include");
        assert_eq!(completion_context("#include \"vec\"", 14), "keyword");
        assert_eq!(completion_context("object.", 7), "member");
        assert_eq!(completion_context("object->", 8), "member");
        assert_eq!(completion_context("namespace::", 11), "member");
        assert_eq!(completion_context("int value", 9), "keyword");
        // Character offsets, not byte offsets: "é." is two characters.
        assert_eq!(completion_context("é.", 2), "member");
    }

    #[test]
    fn include_candidates_keep_only_existing_paths() {
        let flags = CompileFlags {
            includes: strings(&["C:\\project\\inc", "C:/sdk/inc"]),
            ..CompileFlags::default()
        };
        let found = include_candidates(&flags, "foo/bar.h", |path| {
            path == "C:/sdk/inc/foo/bar.h"
        });
        assert_eq!(found, strings(&["C:/sdk/inc/foo/bar.h"]));
    }

    #[test]
    fn include_candidates_is_empty_when_nothing_exists() {
        let flags = CompileFlags {
            includes: strings(&["inc", "sdk"]),
            ..CompileFlags::default()
        };
        assert!(include_candidates(&flags, "missing.h", |_| false).is_empty());
    }

    #[test]
    fn definition_hint_returns_the_first_match() {
        let index = vec![
            ("symbol".to_string(), "first.cpp".to_string(), 10),
            ("symbol".to_string(), "second.cpp".to_string(), 20),
            ("other".to_string(), "other.cpp".to_string(), 30),
        ];
        assert_eq!(
            definition_hint("symbol", &index),
            Some(("first.cpp".to_string(), 10))
        );
        assert_eq!(definition_hint("absent", &index), None);
    }

    #[test]
    fn summary_includes_std_when_present() {
        let flags = CompileFlags {
            includes: strings(&["a", "b"]),
            defines: strings(&["X", "Y", "Z"]),
            std: Some("c++17".to_string()),
        };
        assert_eq!(summary(&flags), "2 include dir(s), 3 define(s), C++17");
    }

    #[test]
    fn summary_omits_std_when_absent() {
        let flags = CompileFlags {
            includes: strings(&["a", "b"]),
            defines: strings(&["X", "Y", "Z"]),
            std: None,
        };
        assert_eq!(summary(&flags), "2 include dir(s), 3 define(s)");
    }

    #[test]
    fn empty_inputs_stay_empty() {
        let flags = parse_flags("");
        assert!(flags.includes.is_empty());
        assert!(flags.defines.is_empty());
        assert_eq!(flags.std, None);
        assert_eq!(summary(&flags), "0 include dir(s), 0 define(s)");
        assert!(parse_compile_commands("").is_empty());
    }

    #[test]
    fn flags_for_file_matches_exact_then_suffix() {
        let text = r#"[
            {"file": "D:/work/src/a.c", "command": "gcc -Iabs -DA"},
            {"file": "src/b.cpp", "command": "clang++ -Irel -DB -std=c++17"}
        ]"#;
        let entries = parse_compile_commands(text);
        // Exact path.
        let flags = flags_for_file(&entries, "D:\\work\\src\\a.c").expect("exact");
        assert_eq!(flags.includes, strings(&["abs"]));
        // Project-relative query against the absolute entry (and backslash
        // separators) still finds the unit.
        let flags = flags_for_file(&entries, "src\\a.c").expect("suffix");
        assert_eq!(flags.defines, strings(&["A"]));
        let flags = flags_for_file(&entries, "D:/work/src/b.cpp").expect("absolute query");
        assert_eq!(flags.std.as_deref(), Some("c++17"));
        // Segment boundary: `rc/b.cpp` is not `src/b.cpp`.
        assert!(flags_for_file(&entries, "rc/b.cpp").is_none());
        assert!(flags_for_file(&entries, "missing.c").is_none());
    }
}
