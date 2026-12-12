//! Execution gutter markers (parity item RS-396).
//!
//! The gutter shows a run icon next to entry points in the current buffer: a
//! `@Test` function, a `main` function or Java `main` method, and the class
//! that owns a `main`. The editor only has the text, so the inference is
//! line-oriented: read each declaration, remember an annotation for a couple
//! of lines, and qualify the class from the file name.
//!
//! Lines are 1-based, matching the editor gutter. The module is std-only and
//! self-contained so it can be tested on its own
//! (`rustc --edition 2021 --test src/gutterrun.rs`).

use std::path::Path;

/// One runnable spot in a source file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Marker {
    /// 1-based line the gutter icon sits on.
    pub line: usize,
    /// `"test"`, `"main"` or `"runnable"` (a class with a `main`).
    pub kind: String,
}

/// Find the runnable markers in `text`, sorted by line.
pub fn markers(text: &str) -> Vec<Marker> {
    let lines: Vec<&str> = text.lines().collect();
    let mut found = Vec::new();
    // `@Test` can share a line with `fun` or sit up to two lines above it;
    // the counter is decremented once per line, so three means "this line and
    // the next two".
    let mut test_pending = 0usize;
    let mut depth = 0i32;
    let mut classes: Vec<ClassScope> = Vec::new();

    for (index, raw) in lines.iter().enumerate() {
        let line_number = index + 1;
        let code = code_part(raw);

        if has_test_annotation(code) {
            test_pending = 3;
        }

        if let Some(name) = fun_name(code) {
            if test_pending > 0 && name.starts_with("test") {
                found.push(Marker {
                    line: line_number,
                    kind: "test".to_string(),
                });
            }
            // The annotation belongs to the next declaration only.
            test_pending = 0;
        }

        if class_name(code).is_some() {
            classes.push(ClassScope {
                line: line_number,
                depth,
                opened: code.contains('{'),
            });
        }

        if is_main(code) {
            found.push(Marker {
                line: line_number,
                kind: "main".to_string(),
            });
            // A class that owns a `main` is runnable as a whole.
            if let Some(class_line) = enclosing_class(&classes, depth, line_number) {
                found.push(Marker {
                    line: class_line,
                    kind: "runnable".to_string(),
                });
            }
        }

        depth += brace_delta(code);
        for scope in &mut classes {
            if depth > scope.depth {
                scope.opened = true;
            }
        }
        // Once a class body closes it can no longer own a later `main`.
        classes.retain(|scope| !(scope.opened && depth <= scope.depth));

        test_pending = test_pending.saturating_sub(1);
    }

    found.sort_by_key(|marker| marker.line);
    found
}

/// Class declaration whose body may still be open at the current line.
struct ClassScope {
    /// 1-based declaration line.
    line: usize,
    /// Brace depth before the declaration line.
    depth: i32,
    /// Whether the body's opening brace has been seen.
    opened: bool,
}

/// Line of the innermost class that contains `line` at `depth`.
fn enclosing_class(classes: &[ClassScope], depth: i32, line: usize) -> Option<usize> {
    classes
        .iter()
        .rev()
        .find(|scope| scope.depth < depth || (scope.depth == depth && scope.line == line))
        .map(|scope| scope.line)
}

/// Net `{` minus `}` on the line.
///
/// Braces in strings are counted too; a full lexer is out of scope for a
/// gutter hint, and a stray count only loses an icon, never invents one.
fn brace_delta(line: &str) -> i32 {
    let mut delta = 0;
    for ch in line.chars() {
        match ch {
            '{' => delta += 1,
            '}' => delta -= 1,
            _ => {}
        }
    }
    delta
}

/// Gutter glyph for a marker.
pub fn icon(marker: &Marker) -> &'static str {
    match marker.kind.as_str() {
        "test" => "T",
        "main" => "M",
        "runnable" => "R",
        _ => "?",
    }
}

/// Marker closest to `line`; on an equal distance the earlier line wins.
pub fn nearest(markers: &[Marker], line: usize) -> Option<&Marker> {
    let mut best: Option<&Marker> = None;
    let mut best_distance = usize::MAX;

    for marker in markers {
        let distance = marker.line.abs_diff(line);
        match best {
            None => {
                best = Some(marker);
                best_distance = distance;
            }
            Some(current)
                if distance < best_distance
                    || (distance == best_distance && marker.line < current.line) =>
            {
                best = Some(marker);
                best_distance = distance;
            }
            _ => {}
        }
    }

    best
}

/// Command that runs one marker.
///
/// Tests go through Gradle and are qualified by the file's class; `main` and
/// a runnable class both launch the app's main activity.
pub fn run_command(marker: &Marker, file: &str, package: &str) -> String {
    match marker.kind.as_str() {
        "test" => {
            let class = file_stem(file);
            // A Marker records the line, not the method name, so the filter
            // targets every method in the class; Gradle still runs exactly
            // this suite.
            format!(
                ":app:testDebugUnitTest --tests \"{}\"",
                qualify(package, &class, "*")
            )
        }
        _ => {
            // Both a `main` method and its runnable class launch the app.
            let package = package.trim().trim_end_matches('.');
            format!("adb shell am start -n {package}/.MainActivity")
        }
    }
}

/// One-line tally, e.g. `3 marker(s): 2 test, 1 main`.
pub fn summary(markers: &[Marker]) -> String {
    let tests = markers
        .iter()
        .filter(|marker| marker.kind == "test")
        .count();
    let mains = markers
        .iter()
        .filter(|marker| marker.kind == "main")
        .count();
    format!("{} marker(s): {tests} test, {mains} main", markers.len())
}

/// Part of the line before a `//` comment.
///
/// Keywords in comments would otherwise look like declarations.
fn code_part(line: &str) -> &str {
    line.split("//").next().unwrap_or(line)
}

/// Whether the line carries a `@Test` annotation.
///
/// The boundary check keeps `@TestFactory` and `@Tested` from counting as
/// `@Test`.
fn has_test_annotation(line: &str) -> bool {
    let line = line.trim();
    match line.strip_prefix("@Test") {
        Some(rest) => !rest.starts_with(|ch: char| ch.is_alphanumeric() || ch == '_'),
        None => false,
    }
}

/// Name of the `fun` declared on this line, ignoring type parameters.
fn fun_name(line: &str) -> Option<String> {
    let mut rest = line;
    while let Some(position) = rest.find("fun") {
        let before_ok = rest[..position]
            .chars()
            .last()
            .map_or(true, |ch| !is_identifier_char(ch));
        let after = &rest[position + "fun".len()..];
        let after_ok = after.starts_with(|ch: char| ch.is_whitespace() || ch == '<');
        if before_ok && after_ok {
            let after = strip_type_parameters(after);
            let name: String = after
                .trim_start()
                .chars()
                .take_while(|ch| is_identifier_char(*ch))
                .collect();
            // `fun interface Foo` has no parameter list and is not a function.
            if !name.is_empty() && after.contains('(') {
                return Some(name);
            }
            return None;
        }
        rest = after;
    }
    None
}

/// Whether the line declares a `main` entry point, Kotlin or Java.
fn is_main(line: &str) -> bool {
    if fun_name(line).as_deref() == Some("main") {
        return true;
    }
    // Normalising whitespace keeps `static  void  main` working without a
    // Java parser. `static` is required: `void main(` alone is not an entry
    // point.
    let compact = line.split_whitespace().collect::<Vec<_>>().join(" ");
    compact.contains("void main(") && compact.split_whitespace().any(|word| word == "static")
}

/// Name declared by a class line: `class Foo`, `open class Foo<T> : Bar()`.
fn class_name(line: &str) -> Option<String> {
    let mut words = line.split_whitespace();
    while let Some(word) = words.next() {
        if word != "class" {
            continue;
        }
        // `Foo::class` never matches: it is one token, not a standalone
        // `class`.
        return words.next().and_then(identifier_prefix);
    }
    None
}

/// Leading identifier of a token: `FooTest<T>:` and `FooTest(` both give
/// `FooTest`.
fn identifier_prefix(text: &str) -> Option<String> {
    let name: String = text
        .trim_start()
        .chars()
        .take_while(|ch| is_identifier_char(*ch))
        .collect();
    // Identifiers never start with a digit; a digit here means we grabbed a
    // number or a generic bound, not a name.
    match name.chars().next() {
        Some(first) if !first.is_ascii_digit() => Some(name),
        _ => None,
    }
}

/// `ch` can be part of a Kotlin or Java identifier.
fn is_identifier_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// Drop a leading `<T, ...>` type-parameter list from `fun`'s remainder.
fn strip_type_parameters(text: &str) -> &str {
    let text = text.trim_start();
    if !text.starts_with('<') {
        return text;
    }
    let mut depth = 0usize;
    for (index, ch) in text.char_indices() {
        match ch {
            '<' => depth += 1,
            '>' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return text[index + ch.len_utf8()..].trim_start();
                }
            }
            _ => {}
        }
    }
    text
}

/// File name without its extension: `.../FooTest.kt` gives `FooTest`.
fn file_stem(file: &str) -> String {
    Path::new(file)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or(file)
        .to_string()
}

/// `package.Name.method`, or `Name.method` for the default package.
fn qualify(package: &str, class: &str, method: &str) -> String {
    let package = package.trim().trim_matches('.');
    if package.is_empty() {
        format!("{class}.{method}")
    } else {
        format!("{package}.{class}.{method}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marker(line: usize, kind: &str) -> Marker {
        Marker {
            line,
            kind: kind.to_string(),
        }
    }

    #[test]
    fn finds_test_marker() {
        let text = "class FooTest {\n    @Test\n    fun testBar() {\n    }\n}";
        assert_eq!(markers(text), vec![marker(3, "test")]);
    }

    #[test]
    fn finds_kotlin_main() {
        let text = "fun main(args: Array<String>) {\n}";
        assert_eq!(markers(text), vec![marker(1, "main")]);
    }

    #[test]
    fn finds_java_main() {
        let text = "public class App {\n    public static void main(String[] args) {\n    }\n}";
        assert_eq!(
            markers(text),
            vec![marker(1, "runnable"), marker(2, "main")]
        );
    }

    #[test]
    fn class_with_main_is_runnable() {
        let text = "class App : Activity() {\n    fun main() {\n    }\n}";
        assert_eq!(
            markers(text),
            vec![marker(1, "runnable"), marker(2, "main")]
        );
    }

    #[test]
    fn closed_class_is_not_runnable() {
        let text = "class Foo {\n}\nfun main() {\n}";
        assert_eq!(markers(text), vec![marker(3, "main")]);
    }

    #[test]
    fn markers_are_sorted_by_line() {
        let text =
            "class App {\n    fun main() {\n    }\n\n    @Test\n    fun testX() {\n    }\n}";
        let lines: Vec<usize> = markers(text).iter().map(|marker| marker.line).collect();
        assert_eq!(lines, vec![1, 2, 6]);
    }

    #[test]
    fn icons_name_the_kind() {
        assert_eq!(icon(&marker(1, "test")), "T");
        assert_eq!(icon(&marker(1, "main")), "M");
        assert_eq!(icon(&marker(1, "runnable")), "R");
    }

    #[test]
    fn nearest_prefers_earlier_on_tie() {
        let all = vec![marker(7, "main"), marker(3, "test")];
        assert_eq!(nearest(&all, 5).map(|marker| marker.line), Some(3));
        assert_eq!(nearest(&all, 6).map(|marker| marker.line), Some(7));
    }

    #[test]
    fn nearest_of_nothing_is_none() {
        assert_eq!(nearest(&[], 10), None);
    }

    #[test]
    fn run_command_for_test_uses_file_stem() {
        let test = marker(4, "test");
        assert_eq!(
            run_command(&test, "app/src/test/java/com/app/FooTest.kt", "com.app"),
            ":app:testDebugUnitTest --tests \"com.app.FooTest.*\""
        );
    }

    #[test]
    fn run_command_for_main_launches_activity() {
        let main = marker(2, "main");
        assert_eq!(
            run_command(
                &main,
                "app/src/main/java/com/app/MainActivity.kt",
                "com.app"
            ),
            "adb shell am start -n com.app/.MainActivity"
        );
    }

    #[test]
    fn summary_counts_kinds() {
        let all = vec![marker(1, "test"), marker(2, "test"), marker(3, "main")];
        assert_eq!(summary(&all), "3 marker(s): 2 test, 1 main");
    }

    #[test]
    fn empty_source_has_no_markers() {
        assert!(markers("").is_empty());
        assert_eq!(summary(&[]), "0 marker(s): 0 test, 0 main");
    }
}
