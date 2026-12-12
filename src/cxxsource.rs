//! Native C/C++ source scaffolding for the "Add C++ source file" action.
//!
//! The IDE only has to create the file and wire it into the build: this module
//! owns the file body and the CMake / Android.mk edits. Everything is std-only
//! string surgery, and no item references the rest of the crate, so the module
//! can be compiled on its own with `rustc --test`.

/// Extensions the scaffolder knows how to generate.
const KNOWN_EXTENSIONS: [&str; 6] = ["cpp", "cc", "cxx", "c", "h", "hpp"];
/// Header extensions; everything else is a translation unit.
const HEADER_EXTENSIONS: [&str; 2] = ["h", "hpp"];

/// Check that `name` is a bare file name with a supported C/C++ extension.
///
/// The stem must be an identifier (letters, digits, `_`) and the name must not
/// contain path separators: the caller picks the directory, so a separator
/// here could escape it.
pub fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("file name is empty".to_string());
    }
    // Check both separators: builds are shared between Windows and Unix.
    if name.contains('/') || name.contains('\\') {
        return Err(format!("`{name}` must not contain path separators"));
    }
    let (stem, extension) = name
        .rsplit_once('.')
        .ok_or_else(|| format!("`{name}` has no extension"))?;
    if stem.is_empty() || !stem.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err(format!("`{stem}` is not a valid identifier"));
    }
    if !KNOWN_EXTENSIONS.contains(&extension) {
        return Err(format!("unsupported extension `.{extension}`"));
    }
    Ok(())
}

/// Extension of `name` without the dot, or `""` when there is none.
fn extension(name: &str) -> &str {
    name.rsplit_once('.').map_or("", |(_, extension)| extension)
}

/// Whether `name` is a header rather than a translation unit.
fn is_header(name: &str) -> bool {
    HEADER_EXTENSIONS.contains(&extension(name))
}

/// Starter body for a new native file.
///
/// Sources get `jni.h` because the generated file is meant to expose a JNI
/// entry point; headers get `#pragma once` instead.
pub fn default_content(name: &str) -> String {
    let mut content = format!("// {name}\n\n");
    if is_header(name) {
        content.push_str("#pragma once\n");
    } else {
        // jni.h is valid C too, so .c gets the same include as C++ sources.
        content.push_str("#include <jni.h>\n");
    }
    content
}

/// Header body: `#pragma once` plus a name comment.
///
/// No include guard on purpose: `#pragma once` is supported by every NDK
/// toolchain and avoids a second name that can drift from the file name.
pub fn header_content(name: &str) -> String {
    format!("#pragma once\n\n// {name}\n")
}

/// Add `source` to the CMake target `target`.
///
/// When the target is declared with `add_library` or `add_executable`, the
/// source joins that argument list, also when the command spans several lines.
/// A target that is not declared in this file gets a `target_sources` line so
/// the caller can still wire the source into it.
pub fn attach_to_cmake(cmake: &str, target: &str, source: &str) -> String {
    let Some(open) = find_target_command(cmake, target) else {
        return append_line(cmake, &format!("target_sources({target} PRIVATE {source})"));
    };
    let Some(close) = closing_paren(cmake, open) else {
        // Malformed command: keep the build file usable instead of dropping
        // the source on the floor.
        return append_line(cmake, &format!("target_sources({target} PRIVATE {source})"));
    };
    let arguments = &cmake[open + 1..close];
    if arguments.split_whitespace().any(|argument| argument == source) {
        return cmake.to_string();
    }
    let (at, inserted) = cmake_insertion(cmake, close, source);
    let mut result = String::with_capacity(cmake.len() + inserted.len());
    result.push_str(&cmake[..at]);
    result.push_str(&inserted);
    result.push_str(&cmake[at..]);
    result
}

/// Byte index of the `(` of the first live `add_library(target` or
/// `add_executable(target` command, if any.
fn find_target_command(cmake: &str, target: &str) -> Option<usize> {
    for command in ["add_library", "add_executable"] {
        let needle = format!("{command}({target}");
        let mut from = 0;
        while let Some(offset) = cmake[from..].find(&needle) {
            let start = from + offset;
            let after = start + needle.len();
            // `add_library(native-lib-extra` must not match `native-lib`.
            let boundary = cmake[after..]
                .chars()
                .next()
                .map_or(true, |c| c.is_whitespace() || c == ')');
            if boundary && !is_commented(cmake, start) {
                return Some(start + command.len());
            }
            from = after;
        }
    }
    None
}

/// Whether `index` sits behind a `#` comment marker on its line.
fn is_commented(text: &str, index: usize) -> bool {
    let line_start = text[..index].rfind('\n').map_or(0, |newline| newline + 1);
    text[line_start..index].contains('#')
}

/// Byte index of the `)` matching the `(` at `open`, honouring quotes and
/// nested parentheses across lines.
fn closing_paren(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut quote = false;
    for (offset, character) in text[open..].char_indices() {
        if quote {
            if character == '"' {
                quote = false;
            }
            continue;
        }
        match character {
            '"' => quote = true,
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + offset);
                }
            }
            _ => {}
        }
    }
    None
}

/// Where to insert `source` inside an argument list and what to insert.
///
/// Single-line commands get ` source` before `)`. When `)` sits on its own
/// line the source gets its own line, indented four spaces past the closing
/// paren, so a hand-formatted block keeps its shape.
fn cmake_insertion(cmake: &str, close: usize, source: &str) -> (usize, String) {
    let line_start = cmake[..close].rfind('\n').map_or(0, |newline| newline + 1);
    let before_close = &cmake[line_start..close];
    if line_start > 0 && before_close.trim().is_empty() {
        let indent = format!("{}    ", before_close.trim_end_matches('\r'));
        let newline = newline_for(cmake);
        return (line_start, format!("{indent}{source}{newline}"));
    }
    (close, format!(" {source}"))
}

/// Dominant line ending of `text`, so inserted lines match the file.
fn newline_for(text: &str) -> &'static str {
    if text.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    }
}

/// Append `line` on its own line, adding a trailing newline if needed.
fn append_line(text: &str, line: &str) -> String {
    let newline = newline_for(text);
    let mut result = String::with_capacity(text.len() + line.len() + 2);
    result.push_str(text);
    if !text.is_empty() && !text.ends_with('\n') {
        result.push_str(newline);
    }
    result.push_str(line);
    result.push_str(newline);
    result
}

/// Add `source` to `LOCAL_SRC_FILES` in an Android.mk file.
///
/// The existing assignment is extended in place, keeping a trailing line
/// continuation intact; when no assignment exists one is created at the end.
pub fn attach_to_mk(mk: &str, source: &str) -> String {
    let mut result = String::with_capacity(mk.len() + source.len() + 24);
    let mut attached = false;
    for line in mk.split_inclusive('\n') {
        if !attached && is_src_files_line(line) {
            result.push_str(&append_to_mk_line(line, source));
            attached = true;
        } else {
            result.push_str(line);
        }
    }
    if !attached {
        let newline = newline_for(mk);
        if !result.is_empty() && !result.ends_with('\n') {
            result.push_str(newline);
        }
        result.push_str("LOCAL_SRC_FILES := ");
        result.push_str(source);
        result.push_str(newline);
    }
    result
}

/// Whether `line` assigns `LOCAL_SRC_FILES` (and not a longer variable name).
fn is_src_files_line(line: &str) -> bool {
    match line.trim_start().strip_prefix("LOCAL_SRC_FILES") {
        Some(rest) => {
            rest.starts_with(|c: char| c.is_whitespace() || c == ':' || c == '=' || c == '+')
        }
        None => false,
    }
}

/// Extend one `LOCAL_SRC_FILES` line with `source`, unless already listed.
fn append_to_mk_line(line: &str, source: &str) -> String {
    let (body, ending) = split_line_ending(line);
    if body.split_whitespace().any(|token| token == source) {
        return line.to_string();
    }
    let trimmed = body.trim_end();
    if let Some(head) = trimmed.strip_suffix('\\') {
        // Keep the continuation marker last: text after it would belong to
        // the next line.
        return format!("{} {} \\{ending}", head.trim_end(), source);
    }
    format!("{} {}{ending}", trimmed, source)
}

/// Split a line into its body and its `\n` / `\r\n` ending.
fn split_line_ending(line: &str) -> (&str, &str) {
    if let Some(body) = line.strip_suffix("\r\n") {
        (body, "\r\n")
    } else if let Some(body) = line.strip_suffix('\n') {
        (body, "\n")
    } else {
        (line, "")
    }
}

/// One-line description of a created source: `native-lib.cpp -> native-lib`.
pub fn summary(path: &str, target: &str) -> String {
    let file = path
        .rsplit(|c| c == '/' || c == '\\')
        .next()
        .unwrap_or(path);
    format!("{file} -> {target}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_source_and_header_names() {
        assert_eq!(validate_name("native_lib.cpp"), Ok(()));
        assert_eq!(validate_name("jni_bridge_2.cc"), Ok(()));
        assert_eq!(validate_name("native.h"), Ok(()));
        assert_eq!(validate_name("native.hpp"), Ok(()));
    }

    #[test]
    fn rejects_unknown_extensions() {
        assert!(validate_name("notes.txt").is_err());
        assert!(validate_name("Makefile").is_err());
    }

    #[test]
    fn rejects_path_separators() {
        assert!(validate_name("src/native.cpp").is_err());
        assert!(validate_name("src\\native.cpp").is_err());
    }

    #[test]
    fn builds_default_source_content() {
        assert_eq!(
            default_content("native-lib.cpp"),
            "// native-lib.cpp\n\n#include <jni.h>\n"
        );
    }

    #[test]
    fn builds_default_header_content() {
        assert_eq!(
            default_content("native-lib.h"),
            "// native-lib.h\n\n#pragma once\n"
        );
        assert_eq!(
            header_content("native-lib.hpp"),
            "#pragma once\n\n// native-lib.hpp\n"
        );
    }

    #[test]
    fn attaches_cmake_source_on_single_line() {
        let cmake = "add_library(native-lib SHARED native-lib.cpp)\n";
        assert_eq!(
            attach_to_cmake(cmake, "native-lib", "util.cpp"),
            "add_library(native-lib SHARED native-lib.cpp util.cpp)\n"
        );
    }

    #[test]
    fn attaches_cmake_source_across_lines() {
        let cmake = "add_library(native-lib SHARED\n    native-lib.cpp\n)\n";
        assert_eq!(
            attach_to_cmake(cmake, "native-lib", "util.cpp"),
            "add_library(native-lib SHARED\n    native-lib.cpp\n    util.cpp\n)\n"
        );
    }

    #[test]
    fn keeps_cmake_unchanged_when_source_is_listed() {
        let cmake = "add_executable(demo main.cpp util.cpp)\n";
        assert_eq!(attach_to_cmake(cmake, "demo", "util.cpp"), cmake);
    }

    #[test]
    fn falls_back_to_target_sources() {
        let cmake = "add_library(other STATIC other.cpp)\n";
        assert_eq!(
            attach_to_cmake(cmake, "native-lib", "util.cpp"),
            "add_library(other STATIC other.cpp)\ntarget_sources(native-lib PRIVATE util.cpp)\n"
        );
    }

    #[test]
    fn appends_to_existing_mk_line() {
        let mk = "LOCAL_SRC_FILES := native-lib.cpp\ninclude $(BUILD_SHARED_LIBRARY)\n";
        assert_eq!(
            attach_to_mk(mk, "util.cpp"),
            "LOCAL_SRC_FILES := native-lib.cpp util.cpp\ninclude $(BUILD_SHARED_LIBRARY)\n"
        );
    }

    #[test]
    fn creates_mk_line_when_absent() {
        let mk = "LOCAL_MODULE := native-lib\n";
        assert_eq!(
            attach_to_mk(mk, "util.cpp"),
            "LOCAL_MODULE := native-lib\nLOCAL_SRC_FILES := util.cpp\n"
        );
    }

    #[test]
    fn summarizes_source_and_target() {
        assert_eq!(
            summary("app/src/main/cpp/native-lib.cpp", "native-lib"),
            "native-lib.cpp -> native-lib"
        );
        assert_eq!(
            summary("src\\native-lib.cpp", "native-lib"),
            "native-lib.cpp -> native-lib"
        );
    }
}
