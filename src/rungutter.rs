//! Run-from-gutter markers for test methods and classes (parity item RS-230).
//!
//! The gutter run icon has to decide what to run from the line the user
//! clicked: a `fun testX(` line with `@Test` above it runs that method, a
//! `class FooTest` line runs the whole class. The editor only has the buffer
//! and the file's package, so the inference is local: read the clicked line,
//! look a few lines back for the annotation, and qualify the name with the
//! package Gradle's `--tests` filter expects.
//!
//! This module is std-only and self-contained so it can be compiled and tested
//! on its own (`rustc --test src/rungutter.rs`).

/// What a gutter click should run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestMarker {
    /// `"method"` or `"class"`.
    pub kind: String,
    /// Fully qualified target for Gradle's `--tests` filter.
    pub target: String,
}

/// Infer the run marker for the line at `clicked` (0-based).
///
/// Returns `None` when the line is not a test method or a test class: a
/// `fun testX(` without `@Test` nearby is just a helper, and a line that is
/// neither declaration has nothing to run.
pub fn infer(lines: &[String], clicked: usize, package: &str) -> Option<TestMarker> {
    let line = lines.get(clicked)?;

    // A class marker is self-contained: the declaration already names the
    // target, so no annotation or enclosing scope is needed.
    if let Some(class) = class_name(line) {
        return Some(TestMarker {
            kind: "class".to_string(),
            target: qualify(package, &class),
        });
    }

    let method = method_name(line)?;
    // `@Test` may sit up to three lines above `fun`, e.g. separated by a
    // blank line or another annotation.
    let start = clicked.saturating_sub(3);
    if !lines[start..clicked]
        .iter()
        .any(|line| has_test_annotation(line))
    {
        return None;
    }

    // A method target is `package.Class.method`; the nearest class
    // declaration above is the enclosing one in a well-formed file.
    let class = lines[..clicked]
        .iter()
        .rev()
        .find_map(|line| class_name(line))?;

    Some(TestMarker {
        kind: "method".to_string(),
        target: format!("{}.{}", qualify(package, &class), method),
    })
}

/// Parse a class declaration: `class FooTest`, `class FooTest : Bar`,
/// `open class FooTest<T> : Bar()`.
pub fn class_name(line: &str) -> Option<String> {
    let line = code_part(line);
    let mut words = line.split_whitespace();
    while let Some(word) = words.next() {
        if word != "class" {
            continue;
        }
        // Modifiers and annotations before `class` were skipped above; the
        // declaration name is the next word. `Foo::class` never matches
        // because it is one token, not a standalone `class`.
        if let Some(name) = words.next().and_then(identifier_prefix) {
            return Some(name);
        }
    }
    None
}

/// Parse a test method declaration: `fun testX()`, `@Test fun testX(a: Int)`.
pub fn method_name(line: &str) -> Option<String> {
    let line = code_part(line);
    let mut words = line.split_whitespace();
    while let Some(word) = words.next() {
        if word != "fun" {
            continue;
        }
        let remainder = words.collect::<Vec<_>>().join(" ");
        let rest = strip_type_parameters(&remainder);
        // Without a parameter list this is not a function (`fun interface`),
        // so there is no method name to show.
        if !rest.contains('(') {
            return None;
        }
        // The name is the last identifier before `(`; `rsplit('.')` drops an
        // extension receiver such as `String` in `fun String.testX()`.
        let before_params = rest.split('(').next().unwrap_or(rest);
        let name = before_params.rsplit('.').next().unwrap_or(before_params);
        return identifier_prefix(name);
    }
    None
}

/// Gutter icon for the marker: an arrow for a method, a play triangle for a
/// class (the whole suite is broader than one function).
pub fn gutter_icon(marker: &TestMarker) -> &'static str {
    match marker.kind.as_str() {
        "class" => "▶",
        _ => "→",
    }
}

/// Gradle arguments for the marker, e.g.
/// `:app:testDebugUnitTest --tests "com.app.FooTest.testBar"`.
pub fn run_selector(marker: &TestMarker, module: &str) -> String {
    let module = module.trim().trim_start_matches(':');
    // An empty module means the root project; Gradle still wants the leading
    // colon on the task path there.
    let task = if module.is_empty() {
        ":testDebugUnitTest".to_string()
    } else {
        format!(":{module}:testDebugUnitTest")
    };
    format!("{task} --tests \"{}\"", marker.target)
}

/// Human label for the gutter action, e.g. `Run com.app.FooTest.testBar`.
pub fn label(marker: &TestMarker) -> String {
    format!("Run {}", marker.target)
}

/// `package.Name`, or just `Name` for the default package.
fn qualify(package: &str, name: &str) -> String {
    let package = package.trim().trim_matches('.');
    if package.is_empty() {
        name.to_string()
    } else {
        format!("{package}.{name}")
    }
}

/// Whether the line carries a `@Test` annotation.
///
/// The boundary check keeps `@TestFactory` and `@Tested` from counting as
/// `@Test`.
fn has_test_annotation(line: &str) -> bool {
    let line = code_part(line).trim();
    match line.strip_prefix("@Test") {
        Some(rest) => !rest.starts_with(|ch: char| ch.is_alphanumeric() || ch == '_'),
        None => false,
    }
}

/// Part of the line before a `//` comment.
///
/// Keywords in comments would otherwise look like declarations.
fn code_part(line: &str) -> &str {
    line.split("//").next().unwrap_or(line)
}

/// Leading identifier of a token: `FooTest<T>:` and `FooTest(` both give
/// `FooTest`.
fn identifier_prefix(text: &str) -> Option<String> {
    let name: String = text
        .trim_start()
        .chars()
        .take_while(|ch| ch.is_alphanumeric() || *ch == '_')
        .collect();
    // Kotlin identifiers never start with a digit; a digit here means we
    // grabbed a number or a generic bound, not a name.
    match name.chars().next() {
        Some(first) if !first.is_ascii_digit() => Some(name),
        _ => None,
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(str::to_string).collect()
    }

    fn method_marker(target: &str) -> TestMarker {
        TestMarker {
            kind: "method".to_string(),
            target: target.to_string(),
        }
    }

    #[test]
    fn infer_method_with_annotation() {
        let source = lines(
            "package com.app\n\
             \n\
             class FooTest {\n\
             \x20   @Test\n\
             \x20   fun testBar() {\n\
             \x20   }\n\
             }",
        );
        assert_eq!(
            infer(&source, 4, "com.app"),
            Some(method_marker("com.app.FooTest.testBar"))
        );
    }

    #[test]
    fn infer_method_without_annotation_is_none() {
        let source = lines(
            "package com.app\n\
             class FooTest {\n\
             \x20   fun testBar() {\n\
             \x20   }\n\
             }",
        );
        assert_eq!(infer(&source, 2, "com.app"), None);
    }

    #[test]
    fn infer_method_annotation_too_far_above_is_none() {
        let source = lines(
            "class FooTest {\n\
             \x20   @Test\n\
             \x20   // one\n\
             \x20   // two\n\
             \x20   // three\n\
             \x20   fun testBar() {\n\
             }",
        );
        assert_eq!(infer(&source, 5, "com.app"), None);
    }

    #[test]
    fn infer_class() {
        let source = lines(
            "package com.app\n\
             class FooTest : Bar() {\n\
             \x20   @Test\n\
             \x20   fun testBar() {\n\
             }",
        );
        assert_eq!(
            infer(&source, 1, "com.app"),
            Some(TestMarker {
                kind: "class".to_string(),
                target: "com.app.FooTest".to_string(),
            })
        );
    }

    #[test]
    fn infer_class_in_default_package() {
        let source = lines("class FooTest");
        assert_eq!(
            infer(&source, 0, ""),
            Some(TestMarker {
                kind: "class".to_string(),
                target: "FooTest".to_string(),
            })
        );
    }

    #[test]
    fn class_name_with_supertype() {
        assert_eq!(
            class_name("class FooTest : Bar()"),
            Some("FooTest".to_string())
        );
        assert_eq!(
            class_name("open class FooTest<T> : Bar<T>() {"),
            Some("FooTest".to_string())
        );
        assert_eq!(class_name("class FooTest"), Some("FooTest".to_string()));
        assert_eq!(class_name("object Foo"), None);
        assert_eq!(class_name("val cls = Foo::class.java"), None);
    }

    #[test]
    fn method_name_parses_declarations() {
        assert_eq!(method_name("fun testX()"), Some("testX".to_string()));
        assert_eq!(
            method_name("    @Test fun testX(a: Int): Unit {"),
            Some("testX".to_string())
        );
        assert_eq!(method_name("fun <T> testX()"), Some("testX".to_string()));
        assert_eq!(method_name("fun String.testX()"), Some("testX".to_string()));
        assert_eq!(method_name("fun testX"), None);
        assert_eq!(method_name("val x = 1"), None);
    }

    #[test]
    fn gutter_icons() {
        assert_eq!(gutter_icon(&method_marker("com.app.FooTest.testBar")), "→");
        let class = TestMarker {
            kind: "class".to_string(),
            target: "com.app.FooTest".to_string(),
        };
        assert_eq!(gutter_icon(&class), "▶");
    }

    #[test]
    fn run_selector_quotes_target() {
        assert_eq!(
            run_selector(&method_marker("com.app.FooTest.testBar"), "app"),
            ":app:testDebugUnitTest --tests \"com.app.FooTest.testBar\""
        );
        // A leading colon is Gradle's project marker, not part of the module.
        assert_eq!(
            run_selector(&method_marker("com.app.FooTest.testBar"), ":app"),
            ":app:testDebugUnitTest --tests \"com.app.FooTest.testBar\""
        );
    }

    #[test]
    fn label_prefixes_run() {
        assert_eq!(
            label(&method_marker("com.app.FooTest.testBar")),
            "Run com.app.FooTest.testBar"
        );
    }

    #[test]
    fn empty_lines_have_no_marker() {
        assert_eq!(infer(&[], 0, "com.app"), None);
        assert_eq!(infer(&lines(""), 0, "com.app"), None);
        assert_eq!(infer(&lines("\n\n"), 1, "com.app"), None);
        assert_eq!(class_name(""), None);
        assert_eq!(method_name(""), None);
    }
}
