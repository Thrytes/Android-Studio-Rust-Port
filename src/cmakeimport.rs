//! CMake Android project import: targets, ABIs and build types.
//!
//! Import runs before CMake or the NDK is necessarily installed, so the
//! project is read as text and resolved through the Android model instead of
//! executing a build. The same facts appear twice: CMake carries them as
//! commands and `-D` arguments (`add_library`, `-DANDROID_ABI=...`), while the
//! Gradle wrapper repeats them as `abiFilters` and `buildTypes` blocks.

/// Targets, ABIs and build types read from CMake/Gradle text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CmakeModel {
    pub targets: Vec<String>,
    pub abis: Vec<String>,
    pub build_types: Vec<String>,
}

/// CMake argument prefix that selects an ABI.
const ABI_ARGUMENT: &str = "-DANDROID_ABI=";
/// CMake argument prefix that selects the build type.
const BUILD_TYPE_ARGUMENT: &str = "-DCMAKE_BUILD_TYPE=";

/// Read targets, ABIs and build types out of `text`.
///
/// Comments are dropped first, then each line is scanned independently: CMake
/// commands are line oriented and Gradle blocks are tracked with a brace
/// counter. Results are deduplicated and sorted so callers can compare models
/// without caring about declaration order.
pub fn parse(text: &str) -> CmakeModel {
    let mut model = CmakeModel::default();
    // Depth inside a `buildTypes { ... }` block; 0 means outside.
    let mut build_types_depth = 0i32;
    for raw in text.lines() {
        let line = strip_comment(raw);
        if let Some(target) = target_from_line(&line) {
            model.targets.push(target);
        }
        model.abis.extend(abi_arguments(&line));
        model.abis.extend(abi_filters(&line));
        if let Some(build_type) = build_type_argument(&line) {
            model.build_types.push(build_type);
        }
        if build_types_depth > 0 {
            model
                .build_types
                .extend(build_type_entries(&line, build_types_depth));
            build_types_depth += brace_delta(&line);
        } else if let Some(rest) = after_build_types(&line) {
            // `rest` starts at the opening brace, so names on the same line
            // are still seen at depth 0 before the brace is counted.
            model.build_types.extend(build_type_entries(rest, 0));
            build_types_depth = brace_delta(rest);
        }
    }
    sort_dedupe(&mut model.targets);
    sort_dedupe(&mut model.abis);
    sort_dedupe(&mut model.build_types);
    model
}

/// ABI from one CMake argument such as `-DANDROID_ABI=arm64-v8a`.
///
/// Quotes around the whole argument (`"-DANDROID_ABI=arm64-v8a"`) and around
/// the value (`-DANDROID_ABI="arm64-v8a"`) are both accepted, because Gradle
/// lists arguments either way.
pub fn abi_from_argument(argument: &str) -> Option<String> {
    let argument = unquote(argument.trim());
    let value = argument_value(argument.strip_prefix(ABI_ARGUMENT)?);
    // A token cut from a longer command line may still end in the closing
    // quote of the surrounding argument.
    let value = value.trim_matches(|ch| ch == '"' || ch == '\'');
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

/// Union of several models, with every list deduplicated and sorted.
pub fn merge(models: &[CmakeModel]) -> CmakeModel {
    let mut merged = CmakeModel::default();
    for model in models {
        merged.targets.extend(model.targets.iter().cloned());
        merged.abis.extend(model.abis.iter().cloned());
        merged.build_types.extend(model.build_types.iter().cloned());
    }
    sort_dedupe(&mut merged.targets);
    sort_dedupe(&mut merged.abis);
    sort_dedupe(&mut merged.build_types);
    merged
}

/// One-line count of a model, e.g. `2 target(s), 2 ABI(s), 1 build type(s)`.
pub fn summary(model: &CmakeModel) -> String {
    format!(
        "{} target(s), {} ABI(s), {} build type(s)",
        model.targets.len(),
        model.abis.len(),
        model.build_types.len()
    )
}

/// Build configurations as `abi/buildType` pairs.
///
/// The Android model builds every selected ABI once per build type, so the
/// cross product is the list of native variants a build can produce. A
/// missing side is shown as `default` instead of dropping the configuration,
/// so an unconfigured project still has one row.
pub fn configurations(model: &CmakeModel) -> Vec<String> {
    let default = vec!["default".to_string()];
    let abis = if model.abis.is_empty() {
        &default
    } else {
        &model.abis
    };
    let build_types = if model.build_types.is_empty() {
        &default
    } else {
        &model.build_types
    };
    let mut result = Vec::new();
    for abi in abis {
        for build_type in build_types {
            result.push(format!("{abi}/{build_type}"));
        }
    }
    sort_dedupe(&mut result);
    result
}

/// Drop a `#` comment, but keep a `#` that sits inside a quoted string.
fn strip_comment(line: &str) -> String {
    let mut quote = None;
    for (index, ch) in line.char_indices() {
        match quote {
            Some(open) if ch == open => quote = None,
            Some(_) => {}
            None => match ch {
                '"' | '\'' => quote = Some(ch),
                '#' => return line[..index].to_string(),
                _ => {}
            },
        }
    }
    line.to_string()
}

/// First `add_library` / `add_executable` target declared on the line.
fn target_from_line(line: &str) -> Option<String> {
    for command in ["add_library", "add_executable"] {
        if let Some(start) = find_command(line, command) {
            if let Some(target) = first_argument(&line[start + command.len()..]) {
                return Some(target);
            }
        }
    }
    None
}

/// Byte offset of `command` when it is a whole word followed by `(`.
///
/// CMake commands are case-insensitive and may be separated from the opening
/// parenthesis by whitespace, so both are normalized here.
fn find_command(line: &str, command: &str) -> Option<usize> {
    let lower = line.to_ascii_lowercase();
    let mut offset = 0;
    while let Some(relative) = lower[offset..].find(command) {
        let start = offset + relative;
        let boundary_before = line[..start]
            .chars()
            .next_back()
            .map_or(true, |ch| !is_word_char(ch));
        let after = &line[start + command.len()..];
        if boundary_before && after.trim_start().starts_with('(') {
            return Some(start);
        }
        offset = start + command.len();
    }
    None
}

fn is_word_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

/// First argument after an opening parenthesis, without quotes.
fn first_argument(after_command: &str) -> Option<String> {
    let open = after_command.find('(')?;
    let inner = after_command[open + 1..].trim_start();
    let argument = match inner.chars().next()? {
        quote @ ('"' | '\'') => {
            let body = &inner[quote.len_utf8()..];
            &body[..body.find(quote)?]
        }
        _ => inner
            .split(|ch: char| ch.is_whitespace() || matches!(ch, ')' | ','))
            .next()
            .unwrap_or(""),
    };
    if argument.is_empty() {
        None
    } else {
        Some(argument.to_string())
    }
}

/// Value of an `-D...=` argument.
///
/// Quoted values keep everything up to the closing quote; bare values stop at
/// the first CMake/Gradle delimiter so a whole command line can be passed in.
fn argument_value(tail: &str) -> &str {
    let tail = tail.trim_start();
    match tail.chars().next() {
        Some(quote @ ('"' | '\'')) => {
            let body = &tail[quote.len_utf8()..];
            match body.find(quote) {
                Some(end) => &body[..end],
                None => body,
            }
        }
        _ => tail
            .split(|ch: char| ch.is_whitespace() || matches!(ch, ')' | '}' | ',' | ';'))
            .next()
            .unwrap_or(""),
    }
}

/// Remove one pair of matching surrounding quotes.
fn unquote(text: &str) -> &str {
    let text = text.trim();
    for quote in ['"', '\''] {
        if let Some(inner) = text
            .strip_prefix(quote)
            .and_then(|inner| inner.strip_suffix(quote))
        {
            return inner;
        }
    }
    text
}

/// Every `-DANDROID_ABI=` value on the line.
fn abi_arguments(line: &str) -> Vec<String> {
    let mut result = Vec::new();
    let mut rest = line;
    while let Some(index) = rest.find(ABI_ARGUMENT) {
        if let Some(abi) = abi_from_argument(&rest[index..]) {
            result.push(abi);
        }
        // Resume after the prefix so repeated arguments are all seen.
        rest = &rest[index + ABI_ARGUMENT.len()..];
    }
    result
}

/// ABIs listed by a Gradle `abiFilters` call.
fn abi_filters(line: &str) -> Vec<String> {
    let Some(index) = line.find("abiFilters") else {
        return Vec::new();
    };
    // The list lives inside a block; stopping at the first closing brace keeps
    // unrelated quoted strings later on the line out of the model.
    let rest = &line[index + "abiFilters".len()..];
    let rest = rest
        .split(|ch: char| ch == '}' || ch == ')')
        .next()
        .unwrap_or(rest);
    let quoted = quoted_strings(rest);
    if !quoted.is_empty() {
        return quoted;
    }
    rest.split(',')
        .map(|part| part.trim().trim_matches(|ch| ch == '{' || ch == '}'))
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect()
}

/// All quoted strings in `text`, in order.
fn quoted_strings(text: &str) -> Vec<String> {
    let mut result = Vec::new();
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch == '"' || ch == '\'' {
            let quote = ch;
            let value: String = chars.by_ref().take_while(|next| *next != quote).collect();
            if !value.is_empty() {
                result.push(value);
            }
        }
    }
    result
}

/// Build type from a `-DCMAKE_BUILD_TYPE=...` argument, lowercased.
fn build_type_argument(line: &str) -> Option<String> {
    let index = line.find(BUILD_TYPE_ARGUMENT)?;
    let value = argument_value(&line[index + BUILD_TYPE_ARGUMENT.len()..]);
    let value = value.trim_matches(|ch| ch == '"' || ch == '\'');
    if value.is_empty() {
        None
    } else {
        Some(value.to_ascii_lowercase())
    }
}

/// Slice starting at the opening brace of a `buildTypes` block.
fn after_build_types(line: &str) -> Option<&str> {
    let index = line.find("buildTypes")?;
    let rest = &line[index + "buildTypes".len()..];
    let brace = rest.find('{')?;
    Some(&rest[brace..])
}

/// Net `{` minus `}` in `text`, ignoring braces inside quoted strings.
fn brace_delta(text: &str) -> i32 {
    let mut delta = 0;
    let mut quote = None;
    for ch in text.chars() {
        match quote {
            Some(open) if ch == open => quote = None,
            Some(_) => {}
            None => match ch {
                '"' | '\'' => quote = Some(ch),
                '{' => delta += 1,
                '}' => delta -= 1,
                _ => {}
            },
        }
    }
    delta
}

/// Build type names at the top level of a `buildTypes` block.
///
/// `base_depth` is the depth the text starts at: 0 for the line that opens the
/// block, the current block depth for later lines. Only names at depth 1 are
/// entries; deeper identifiers are properties of an entry.
fn build_type_entries(text: &str, base_depth: i32) -> Vec<String> {
    let mut result = Vec::new();
    let mut depth = base_depth;
    for token in text.split(|ch: char| ch.is_whitespace() || matches!(ch, '(' | ')' | ';' | ',')) {
        let opens = token.chars().filter(|ch| *ch == '{').count() as i32;
        let closes = token.chars().take_while(|ch| *ch == '}').count() as i32;
        let name = token.trim_end_matches('{');
        if depth == 1 && is_build_type_name(name) {
            result.push(name.to_ascii_lowercase());
        }
        depth += opens - closes;
    }
    result
}

fn is_build_type_name(name: &str) -> bool {
    !name.is_empty()
        && name != "buildTypes"
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
}

/// Sort and remove duplicates, keeping the lists stable for comparisons.
fn sort_dedupe(values: &mut Vec<String>) {
    values.sort();
    values.dedup();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_library_and_executable_targets() {
        let model = parse(
            "add_library(native-lib SHARED native.cpp)\n\
             add_executable(app main.cpp)\n",
        );
        assert_eq!(model.targets, ["app", "native-lib"]);
    }

    #[test]
    fn reads_abi_filters() {
        let model = parse("abiFilters \"arm64-v8a\", \"x86_64\"\n");
        assert_eq!(model.abis, ["arm64-v8a", "x86_64"]);
    }

    #[test]
    fn reads_abi_from_argument() {
        assert_eq!(
            abi_from_argument("-DANDROID_ABI=arm64-v8a").as_deref(),
            Some("arm64-v8a")
        );
        assert_eq!(
            abi_from_argument("-DANDROID_ABI=\"x86_64\"").as_deref(),
            Some("x86_64")
        );
        assert_eq!(
            abi_from_argument("-DANDROID_ABI='armeabi-v7a'").as_deref(),
            Some("armeabi-v7a")
        );
        assert_eq!(abi_from_argument("-DANDROID_PLATFORM=android-24"), None);
        assert_eq!(abi_from_argument("-DANDROID_ABI="), None);
    }

    #[test]
    fn reads_build_types() {
        let model = parse(
            "cmake -DCMAKE_BUILD_TYPE=Debug ..\n\
             buildTypes {\n\
                 release {\n\
                     minifyEnabled true\n\
                 }\n\
                 debug {\n\
                 }\n\
             }\n",
        );
        assert_eq!(model.build_types, ["debug", "release"]);
    }

    #[test]
    fn skips_comments() {
        let model = parse(
            "# add_library(ghost SHARED ghost.cpp)\n\
             # -DANDROID_ABI=x86_64\n\
             add_executable(real main.cpp) # -DCMAKE_BUILD_TYPE=Release\n",
        );
        assert_eq!(model.targets, ["real"]);
        assert!(model.abis.is_empty());
        assert!(model.build_types.is_empty());
    }

    #[test]
    fn deduplicates_repeated_entries() {
        let model = parse(
            "add_library(core SHARED a.cpp)\n\
             add_library(core STATIC b.cpp)\n\
             -DANDROID_ABI=arm64-v8a\n\
             -DANDROID_ABI=arm64-v8a\n\
             -DCMAKE_BUILD_TYPE=Debug\n\
             -DCMAKE_BUILD_TYPE=Debug\n",
        );
        assert_eq!(model.targets, ["core"]);
        assert_eq!(model.abis, ["arm64-v8a"]);
        assert_eq!(model.build_types, ["debug"]);
    }

    #[test]
    fn merges_models() {
        let first = parse("add_library(a SHARED a.cpp)\n-DANDROID_ABI=x86_64\n");
        let second =
            parse("add_executable(b main.cpp)\n-DANDROID_ABI=arm64-v8a\n-DCMAKE_BUILD_TYPE=Release\n");
        let merged = merge(&[first, second]);
        assert_eq!(merged.targets, ["a", "b"]);
        assert_eq!(merged.abis, ["arm64-v8a", "x86_64"]);
        assert_eq!(merged.build_types, ["release"]);
    }

    #[test]
    fn summarizes_counts() {
        let model = parse(
            "add_library(one SHARED one.cpp)\n\
             add_executable(two main.cpp)\n\
             -DANDROID_ABI=arm64-v8a\n\
             -DANDROID_ABI=x86_64\n\
             -DCMAKE_BUILD_TYPE=Debug\n",
        );
        assert_eq!(summary(&model), "2 target(s), 2 ABI(s), 1 build type(s)");
    }

    #[test]
    fn parses_empty_text() {
        let model = parse("");
        assert!(model.targets.is_empty());
        assert!(model.abis.is_empty());
        assert!(model.build_types.is_empty());
        assert_eq!(
            summary(&model),
            "0 target(s), 0 ABI(s), 0 build type(s)"
        );
    }

    #[test]
    fn configurations_cross_abis_and_build_types() {
        let model = parse(
            "add_library(native-lib SHARED native.cpp)\n\
             abiFilters \"arm64-v8a\", \"x86_64\"\n\
             buildTypes {\n\
                 release {\n\
                 }\n\
                 debug {\n\
                 }\n\
             }\n",
        );
        assert_eq!(
            configurations(&model),
            [
                "arm64-v8a/debug",
                "arm64-v8a/release",
                "x86_64/debug",
                "x86_64/release"
            ]
        );
        // A model with neither side still has one default configuration.
        assert_eq!(configurations(&CmakeModel::default()), ["default/default"]);
        // One side only keeps the other as default.
        let abi_only = CmakeModel {
            abis: vec!["x86".to_string()],
            ..CmakeModel::default()
        };
        assert_eq!(configurations(&abi_only), ["x86/default"]);
    }
}
