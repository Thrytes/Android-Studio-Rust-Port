//! CMake target navigation: from a target reference to its declaration.
//!
//! A target is declared once by `add_library` or `add_executable` but may be
//! referenced from many lines. Declarations are recorded with 1-based line
//! numbers so an editor can open the exact declaration line, and references
//! are matched as whole words so `core` does not match `core_extra`.

/// One `add_library`/`add_executable` declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetDef {
    pub name: String,
    /// `"library"` for `add_library`, `"executable"` for `add_executable`.
    pub kind: String,
    /// 1-based line of the declaration.
    pub line: usize,
    /// File containing the declaration; empty until `in_file` sets it.
    pub path: String,
}

/// Declaring commands paired with the kind they produce.
const DECLARATIONS: &[(&str, &str)] =
    &[("add_library", "library"), ("add_executable", "executable")];

/// Parse target declarations out of CMake text.
///
/// Declarations are sorted by name, then line, so callers get a deterministic
/// order and `find` returns the earliest declaration of a repeated target.
pub fn parse(text: &str) -> Vec<TargetDef> {
    let mut defs = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        // A commented-out declaration is not a declaration.
        let line = strip_comment(raw);
        for (command, kind) in DECLARATIONS {
            let Some(name) = declaration_name(line, command) else {
                continue;
            };
            defs.push(TargetDef {
                name,
                kind: (*kind).to_string(),
                line: index + 1,
                path: String::new(),
            });
        }
    }
    defs.sort_by(|left, right| left.name.cmp(&right.name).then(left.line.cmp(&right.line)));
    defs
}

/// Parse `text` and record `path` on every declaration.
pub fn in_file(path: &str, text: &str) -> Vec<TargetDef> {
    let mut defs = parse(text);
    for def in &mut defs {
        def.path = path.to_string();
    }
    defs
}

/// First declaration of `name`, or `None` when the target is not declared.
pub fn find<'a>(defs: &'a [TargetDef], name: &str) -> Option<&'a TargetDef> {
    defs.iter().find(|def| def.name == name)
}

/// 1-based lines that mention `name` as a whole word, sorted and unique.
pub fn references(text: &str, name: &str) -> Vec<usize> {
    if name.is_empty() {
        return Vec::new();
    }
    let mut lines = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if contains_word(line, name) {
            lines.push(index + 1);
        }
    }
    lines
}

/// Location string an editor can open: `<path>:<line>`.
pub fn open_target(def: &TargetDef) -> String {
    format!("{}:{}", def.path, def.line)
}

/// One-line count of declarations by kind.
pub fn summary(defs: &[TargetDef]) -> String {
    let libraries = defs.iter().filter(|def| def.kind == "library").count();
    let executables = defs.iter().filter(|def| def.kind == "executable").count();
    format!(
        "{} target(s): {} library, {} executable",
        defs.len(),
        libraries,
        executables
    )
}

/// Name declared by `command(...)` on one line, if it appears there.
///
/// CMake commands are case-insensitive, so the line is folded with
/// `to_ascii_lowercase`, which preserves byte offsets for slicing.
fn declaration_name(line: &str, command: &str) -> Option<String> {
    let lower = line.to_ascii_lowercase();
    let mut search = 0;
    while let Some(offset) = lower[search..].find(command) {
        let start = search + offset;
        let end = start + command.len();
        search = end;
        // `not_add_library` must not match `add_library`.
        if line[..start]
            .chars()
            .next_back()
            .is_some_and(is_word_char)
        {
            continue;
        }
        let rest = line[end..].trim_start();
        let Some(arguments) = rest.strip_prefix('(') else {
            continue;
        };
        return first_argument(arguments).map(str::to_string);
    }
    None
}

/// First argument of a declaration, unquoted, up to whitespace or `)`.
fn first_argument(arguments: &str) -> Option<&str> {
    let trimmed = arguments.trim_start();
    let end = trimmed
        .find(|ch: char| ch.is_whitespace() || ch == ')' || ch == '(')
        .unwrap_or(trimmed.len());
    let name = trimmed[..end].trim_matches('"');
    (!name.is_empty()).then_some(name)
}

/// Line with its `#` comment removed.
fn strip_comment(line: &str) -> &str {
    match line.find('#') {
        Some(index) => &line[..index],
        None => line,
    }
}

/// Whether `name` occurs in `haystack` with non-identifier characters around it.
fn contains_word(haystack: &str, name: &str) -> bool {
    let mut search = 0;
    while let Some(offset) = haystack[search..].find(name) {
        let start = search + offset;
        let end = start + name.len();
        let before = haystack[..start].chars().next_back();
        let after = haystack[end..].chars().next();
        if before.is_none_or(|ch| !is_word_char(ch)) && after.is_none_or(|ch| !is_word_char(ch)) {
            return true;
        }
        search = end;
    }
    false
}

/// Characters that continue a target name, so they also break a whole word.
fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUILD: &str = "add_library(core STATIC core.cpp)\n\
                         add_executable(app main.cpp)\n\
                         add_library(native SHARED native.cpp)\n";

    #[test]
    fn parses_declarations_sorted_by_name() {
        let defs = parse(BUILD);
        let names: Vec<&str> = defs.iter().map(|def| def.name.as_str()).collect();
        assert_eq!(names, ["app", "core", "native"]);
        assert_eq!(defs[1].line, 1);
    }

    #[test]
    fn detects_declaration_kind() {
        let defs = parse(BUILD);
        assert_eq!(find(&defs, "core").unwrap().kind, "library");
        assert_eq!(find(&defs, "app").unwrap().kind, "executable");
    }

    #[test]
    fn finds_declaration_and_reports_missing() {
        let defs = parse(BUILD);
        assert_eq!(find(&defs, "native").map(|def| def.line), Some(3));
        assert!(find(&defs, "ghost").is_none());
    }

    #[test]
    fn finds_whole_word_references() {
        let text = "add_library(core STATIC core.cpp)\n\
                    target_link_libraries(app PRIVATE core)\n\
                    # core is mentioned in a comment too\n\
                    target_link_libraries(app PRIVATE core_extra)\n\
                    set(core_flags -Wall)\n";
        assert_eq!(references(text, "core"), [1, 2, 3]);
        assert!(references(text, "cor").is_empty());
    }

    #[test]
    fn opens_declaration_at_path_and_line() {
        let defs = in_file("app/src/CMakeLists.txt", BUILD);
        assert_eq!(open_target(&defs[0]), "app/src/CMakeLists.txt:2");
    }

    #[test]
    fn sets_path_for_every_declaration() {
        let defs = in_file("CMakeLists.txt", BUILD);
        assert_eq!(defs.len(), 3);
        assert!(defs.iter().all(|def| def.path == "CMakeLists.txt"));
    }

    #[test]
    fn summarizes_target_kinds() {
        assert_eq!(
            summary(&parse(BUILD)),
            "3 target(s): 2 library, 1 executable"
        );
    }

    #[test]
    fn handles_empty_text() {
        let defs = parse("");
        assert!(defs.is_empty());
        assert!(references("", "core").is_empty());
        assert_eq!(summary(&defs), "0 target(s): 0 library, 0 executable");
    }

    #[test]
    fn ignores_commented_out_declarations() {
        let defs = parse("  # add_library(ghost STATIC ghost.cpp)\n  add_executable(app main.cpp)\n");
        assert_eq!(defs.len(), 1);
        assert_eq!(defs[0].name, "app");
        assert_eq!(defs[0].line, 2);
    }
}
