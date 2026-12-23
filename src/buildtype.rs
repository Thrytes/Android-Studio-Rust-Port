//! Create build types in an Android Gradle build script (parity item RS-511).
//!
//! A build type is a top-level entry of the `buildTypes { }` block. Adding one
//! by hand means finding the block's closing brace, checking that the name is
//! free, and deriving the new type from an existing one - all easy to get wrong
//! once the script has nested blocks. This module does it with a brace-aware
//! scanner, then names the Gradle assemble task and variant list the new type
//! produces.
//!
//! Everything is std-only and self-contained so the module can be compiled and
//! tested on its own (`rustc --test src/buildtype.rs`).

/// Capitalize the first character, keeping the rest unchanged.
fn capitalize(name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        None => String::new(),
        Some(first) => first.to_uppercase().chain(chars).collect(),
    }
}

/// Identifier bytes understood by the Gradle DSL scanner.
fn is_ident_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Skip a `//` comment, stopping at the newline that ends it.
fn skip_line_comment(bytes: &[u8], start: usize) -> usize {
    let mut index = start + 2;
    while index < bytes.len() && bytes[index] != b'\n' {
        index += 1;
    }
    index
}

/// Skip a `/* ... */` comment, including newlines inside it.
fn skip_block_comment(bytes: &[u8], start: usize) -> usize {
    let mut index = start + 2;
    while index + 1 < bytes.len() {
        if bytes[index] == b'*' && bytes[index + 1] == b'/' {
            return index + 2;
        }
        index += 1;
    }
    bytes.len()
}

/// Skip a quoted string, honouring backslash escapes and triple quotes.
///
/// Triple quotes are Kotlin/Groovy raw strings: they span lines and contain
/// unescaped quotes, so braces inside them must not count as block braces.
fn skip_quoted(bytes: &[u8], start: usize) -> usize {
    let quote = bytes[start];
    let triple = bytes.get(start + 1) == Some(&quote) && bytes.get(start + 2) == Some(&quote);
    if triple {
        let mut index = start + 3;
        while index + 2 < bytes.len() {
            if bytes[index] == quote && bytes[index + 1] == quote && bytes[index + 2] == quote {
                return index + 3;
            }
            index += 1;
        }
        return bytes.len();
    }

    let mut index = start + 1;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index += 2,
            byte if byte == quote => return index + 1,
            _ => index += 1,
        }
    }
    bytes.len()
}

/// Byte range inside the first `name { ... }` block.
///
/// Returns `(open + 1, close)` so callers get the block contents without the
/// braces. Strings and comments are skipped, so a `buildTypes` mention in a
/// comment or a `{` inside a string cannot select or close the wrong block.
fn block_range(text: &str, name: &str) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    let first = *name.as_bytes().first()?;
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'/' if bytes.get(index + 1) == Some(&b'/') => index = skip_line_comment(bytes, index),
            b'/' if bytes.get(index + 1) == Some(&b'*') => index = skip_block_comment(bytes, index),
            b'"' | b'\'' => index = skip_quoted(bytes, index),
            byte if byte == first && text[index..].starts_with(name) => {
                let before_ok = index == 0 || !is_ident_char(bytes[index - 1]);
                let after = index + name.len();
                let after_ok = after >= bytes.len() || !is_ident_char(bytes[after]);
                if before_ok && after_ok {
                    let mut cursor = after;
                    while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                        cursor += 1;
                    }
                    if bytes.get(cursor) == Some(&b'{') {
                        return matching_brace(bytes, cursor);
                    }
                }
                index += name.len();
            }
            _ => index += 1,
        }
    }
    None
}

/// Contents of the brace pair starting at `open`, as `(open + 1, close)`.
fn matching_brace(bytes: &[u8], open: usize) -> Option<(usize, usize)> {
    let mut depth = 0usize;
    let mut index = open;
    while index < bytes.len() {
        match bytes[index] {
            b'/' if bytes.get(index + 1) == Some(&b'/') => index = skip_line_comment(bytes, index),
            b'/' if bytes.get(index + 1) == Some(&b'*') => index = skip_block_comment(bytes, index),
            b'"' | b'\'' => index = skip_quoted(bytes, index),
            b'{' => {
                depth += 1;
                index += 1;
            }
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some((open + 1, index));
                }
                index += 1;
            }
            _ => index += 1,
        }
    }
    None
}

/// Quoted first argument of a call starting at `start`, e.g. `("staging")`.
fn call_argument(text: &str, start: usize) -> Option<String> {
    let bytes = text.as_bytes();
    let mut index = start;
    while index < bytes.len() && bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    if bytes.get(index) != Some(&b'(') {
        return None;
    }
    index += 1;
    while index < bytes.len() && bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    let quote = *bytes.get(index)?;
    if quote != b'"' && quote != b'\'' {
        return None;
    }
    index += 1;
    let start_name = index;
    while index < bytes.len() && bytes[index] != quote {
        index += 1;
    }
    if index >= bytes.len() {
        return None;
    }
    Some(text[start_name..index].to_string())
}

/// Build type names declared at the top level of a `buildTypes` block.
///
/// Both `staging { }` and `create("staging") { }` count. Deeper identifiers are
/// properties of an entry, not entries themselves, so depth is tracked.
fn block_entries(text: &str) -> Vec<String> {
    let Some((start, end)) = block_range(text, "buildTypes") else {
        return Vec::new();
    };
    let block = &text[start..end];
    let bytes = block.as_bytes();
    let mut entries = Vec::new();
    let mut depth = 0usize;
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'/' if bytes.get(index + 1) == Some(&b'/') => index = skip_line_comment(bytes, index),
            b'/' if bytes.get(index + 1) == Some(&b'*') => index = skip_block_comment(bytes, index),
            b'"' | b'\'' => index = skip_quoted(bytes, index),
            b'{' => {
                depth += 1;
                index += 1;
            }
            b'}' => {
                depth = depth.saturating_sub(1);
                index += 1;
            }
            byte if depth == 0 && (byte.is_ascii_alphabetic() || byte == b'_') => {
                let start = index;
                while index < bytes.len() && is_ident_char(bytes[index]) {
                    index += 1;
                }
                let word = &block[start..index];
                if word == "create" {
                    if let Some(name) = call_argument(block, index) {
                        entries.push(name);
                    }
                } else {
                    // A top-level `name {` opens a build type entry.
                    let mut cursor = index;
                    while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                        cursor += 1;
                    }
                    if bytes.get(cursor) == Some(&b'{') {
                        entries.push(word.to_string());
                    }
                }
            }
            _ => index += 1,
        }
    }
    entries
}

/// Every `create("...")` argument in `text`, ignoring comments.
fn create_names(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut names = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'/' if bytes.get(index + 1) == Some(&b'/') => index = skip_line_comment(bytes, index),
            b'/' if bytes.get(index + 1) == Some(&b'*') => index = skip_block_comment(bytes, index),
            b'"' | b'\'' => index = skip_quoted(bytes, index),
            byte if byte.is_ascii_alphabetic() || byte == b'_' => {
                let start = index;
                while index < bytes.len() && is_ident_char(bytes[index]) {
                    index += 1;
                }
                if &text[start..index] == "create" {
                    if let Some(name) = call_argument(text, index) {
                        names.push(name);
                    }
                }
            }
            _ => index += 1,
        }
    }
    names
}

/// Leading whitespace of the line containing `offset`.
fn line_indent_at(text: &str, offset: usize) -> &str {
    let start = text[..offset].rfind('\n').map_or(0, |index| index + 1);
    let line = &text[start..offset];
    &line[..line.len() - line.trim_start().len()]
}

/// Indentation for a new entry inside the block at `open..close`.
///
/// An existing entry wins so tabs or a non-default indent width survive; an
/// empty block falls back to one level deeper than its closing brace.
fn entry_indent(text: &str, open: usize, close: usize) -> String {
    let closing = line_indent_at(text, close);
    let close_line_start = text[..close].rfind('\n').map_or(0, |index| index + 1);
    let closing_alone = text[close_line_start..close].trim().is_empty();
    if closing_alone {
        for line in text[open..close].lines() {
            if line.trim().is_empty() {
                continue;
            }
            let indent = &line[..line.len() - line.trim_start().len()];
            if indent.len() > closing.len() && indent.starts_with(closing) {
                return indent.to_string();
            }
            break;
        }
    }
    format!("{closing}    ")
}

/// Insert whole `entry` lines just above the closing brace at `close`.
fn insert_before_close(text: &str, close: usize, entry: &str, newline: &str) -> String {
    let line_start = text[..close].rfind('\n').map_or(0, |index| index + 1);
    if text[line_start..close].trim().is_empty() {
        // The closing brace owns its line, so the entry goes above that line.
        format!("{}{}{}", &text[..line_start], entry, &text[line_start..])
    } else {
        // Inline closing brace: break the line so the new block stays readable.
        format!(
            "{}{}{}{}",
            text[..close].trim_end(),
            newline,
            entry,
            &text[close..]
        )
    }
}

/// True when `name` is already a build type.
///
/// A `name {` entry counts only inside `buildTypes`; `create("name")` counts
/// anywhere because it is an explicit declaration of the type.
pub fn exists(text: &str, name: &str) -> bool {
    block_entries(text).iter().any(|entry| entry == name)
        || create_names(text).iter().any(|declared| declared == name)
}

/// Why [`try_create`] could not add a build type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CreateError {
    /// No `buildTypes { }` block in the script.
    NoBuildTypes,
    /// The name is not a usable Gradle identifier.
    InvalidName(String),
    /// A build type with this name already exists.
    Exists(String),
    /// The base build type is not declared.
    UnknownBase(String),
}

impl CreateError {
    /// Short message for the dialog.
    pub fn message(&self) -> String {
        match self {
            CreateError::NoBuildTypes => {
                "No buildTypes { } block in this build script.".to_string()
            }
            CreateError::InvalidName(name) => {
                format!("'{name}' is not a valid build type name.")
            }
            CreateError::Exists(name) => format!("Build type '{name}' already exists."),
            CreateError::UnknownBase(base) => {
                format!("Base build type '{base}' does not exist.")
            }
        }
    }
}

/// True when `name` is a Gradle identifier: a letter or underscore first,
/// then letters, digits or underscores.
pub fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphabetic() || first == '_' => {}
        _ => return false,
    }
    chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

/// Add `name` derived from `from`, reporting why it cannot be added.
///
/// Same rewrite as [`create`], but each refusal is distinguished so the UI can
/// explain it instead of silently doing nothing.
pub fn try_create(text: &str, name: &str, from: &str) -> Result<String, CreateError> {
    if block_range(text, "buildTypes").is_none() {
        return Err(CreateError::NoBuildTypes);
    }
    if !valid_name(name) {
        return Err(CreateError::InvalidName(name.to_string()));
    }
    if exists(text, name) {
        return Err(CreateError::Exists(name.to_string()));
    }
    if !exists(text, from) {
        return Err(CreateError::UnknownBase(from.to_string()));
    }
    // The checks above leave only the insertion itself, which cannot fail for
    // an existing block; keep a typed error instead of unwrapping.
    create(text, name, from).ok_or(CreateError::NoBuildTypes)
}

/// Add `name`, derived from `from`, to the `buildTypes` block.
///
/// Returns the rewritten script, or `None` when there is no `buildTypes`
/// block, the base type is not declared, or `name` already exists.
pub fn create(text: &str, name: &str, from: &str) -> Option<String> {
    let (start, close) = block_range(text, "buildTypes")?;
    if exists(text, name) || !exists(text, from) {
        return None;
    }

    // Keep the file's line-ending style so a Windows checkout does not turn
    // into a mixed-ending diff after one edit.
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let indent = entry_indent(text, start, close);
    let entry = format!(
        "{indent}create(\"{name}\") {{{newline}{indent}    initWith(getByName(\"{from}\")){newline}{indent}}}{newline}"
    );
    Some(insert_before_close(text, close, &entry, newline))
}

/// Gradle task path that assembles `variant` for `module`, e.g.
/// `:app:assembleStaging`.
pub fn task(module: &str, variant: &str) -> String {
    // Gradle paths are colon-separated and always start with exactly one colon.
    let module = module.trim().trim_matches(':');
    let variant = capitalize(variant.trim());
    if module.is_empty() {
        format!(":assemble{variant}")
    } else {
        format!(":{module}:assemble{variant}")
    }
}

/// Variant names for every flavor/build type pair, sorted.
///
/// Android concatenates the flavor as written with the capitalized build type,
/// which is why `demo` + `debug` becomes `demoDebug`.
pub fn variants(flavors: &[String], build_types: &[String]) -> Vec<String> {
    let mut result = Vec::with_capacity(flavors.len() * build_types.len());
    for flavor in flavors {
        for build_type in build_types {
            result.push(format!("{flavor}{}", capitalize(build_type)));
        }
    }
    result.sort();
    result
}

/// Assemble task for every flavor/build type pair, sorted.
pub fn assemble_tasks(module: &str, flavors: &[String], build_types: &[String]) -> Vec<String> {
    let mut tasks: Vec<String> = variants(flavors, build_types)
        .iter()
        .map(|variant| task(module, variant))
        .collect();
    tasks.sort();
    tasks
}

/// A previewed build-type addition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// Rewritten build script.
    pub text: String,
    /// Every assemble task after the change, sorted.
    pub tasks: Vec<String>,
    /// Assemble tasks of the new build type across the flavors.
    pub new_tasks: Vec<String>,
    /// `summary` of the rewritten script.
    pub summary: String,
}

/// Preview adding `name` (derived from `from`) and the tasks it creates.
///
/// Nothing is written: the caller applies `text` and can run one of
/// `new_tasks`. `flavors` is the module's flavor list; an empty list still
/// yields the plain `assemble<Name>` task.
pub fn plan(
    text: &str,
    module: &str,
    name: &str,
    from: &str,
    flavors: &[String],
) -> Result<Plan, CreateError> {
    let rewritten = try_create(text, name, from)?;
    let mut build_types = block_entries(&rewritten);
    build_types.sort();
    build_types.dedup();
    // With no flavors Android still creates one variant per build type, so an
    // empty flavor list is one empty flavor, not zero variants.
    let flavors: Vec<String> = if flavors.is_empty() {
        vec![String::new()]
    } else {
        flavors.to_vec()
    };
    let suffix = capitalize(name);
    let tasks = assemble_tasks(module, &flavors, &build_types);
    let new_tasks = tasks
        .iter()
        .filter(|task| task.ends_with(&suffix))
        .cloned()
        .collect();
    Ok(Plan {
        summary: summary(&rewritten),
        text: rewritten,
        tasks,
        new_tasks,
    })
}

/// One-line header such as `2 build type(s): debug, release`.
pub fn summary(text: &str) -> String {
    let mut names = block_entries(text);
    names.sort();
    names.dedup();
    if names.is_empty() {
        return "0 build type(s):".to_string();
    }
    format!("{} build type(s): {}", names.len(), names.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUILD_SCRIPT: &str = concat!(
        "android {\n",
        "    buildTypes {\n",
        "        debug {\n",
        "            isMinifyEnabled = false\n",
        "        }\n",
        "        release {\n",
        "            isMinifyEnabled = false\n",
        "        }\n",
        "    }\n",
        "}\n",
    );

    #[test]
    fn exists_reads_build_type_entries() {
        assert!(exists(BUILD_SCRIPT, "debug"));
        assert!(exists(BUILD_SCRIPT, "release"));
        assert!(!exists(BUILD_SCRIPT, "staging"));

        // A block with the same name outside buildTypes is not a build type.
        let signing = "android {\n    signingConfigs {\n        staging {\n        }\n    }\n}\n";
        assert!(!exists(signing, "staging"));

        // create("...") declares one as well.
        let created =
            "android {\n    buildTypes {\n        create(\"staging\") {\n        }\n    }\n}\n";
        assert!(exists(created, "staging"));
    }

    #[test]
    fn create_inserts_before_the_block_closing_brace() {
        let result = create(BUILD_SCRIPT, "staging", "debug").unwrap();
        let expected = concat!(
            "android {\n",
            "    buildTypes {\n",
            "        debug {\n",
            "            isMinifyEnabled = false\n",
            "        }\n",
            "        release {\n",
            "            isMinifyEnabled = false\n",
            "        }\n",
            "        create(\"staging\") {\n",
            "            initWith(getByName(\"debug\"))\n",
            "        }\n",
            "    }\n",
            "}\n",
        );
        assert_eq!(result, expected);
    }

    #[test]
    fn create_returns_none_when_the_base_type_is_missing() {
        assert_eq!(create(BUILD_SCRIPT, "staging", "qa"), None);
    }

    #[test]
    fn create_returns_none_when_the_name_already_exists() {
        assert_eq!(create(BUILD_SCRIPT, "debug", "release"), None);
    }

    #[test]
    fn create_returns_none_without_a_build_types_block() {
        assert_eq!(create("android {\n}\n", "staging", "debug"), None);
    }

    #[test]
    fn task_names_the_assemble_task() {
        assert_eq!(task("app", "staging"), ":app:assembleStaging");
        assert_eq!(task(":app", "debug"), ":app:assembleDebug");
        assert_eq!(task("feature:ui", "Staging"), ":feature:ui:assembleStaging");
    }

    #[test]
    fn variants_lists_the_cartesian_product_sorted() {
        let flavors = ["demo".to_string(), "full".to_string()];
        let build_types = ["release".to_string(), "debug".to_string()];
        assert_eq!(
            variants(&flavors, &build_types),
            ["demoDebug", "demoRelease", "fullDebug", "fullRelease"]
        );
    }

    #[test]
    fn summary_counts_build_types() {
        assert_eq!(summary(BUILD_SCRIPT), "2 build type(s): debug, release");

        let created = "buildTypes {\n    create(\"staging\") {\n    }\n    debug {\n    }\n}\n";
        assert_eq!(summary(created), "2 build type(s): debug, staging");
    }

    #[test]
    fn empty_input_has_no_build_types() {
        assert!(!exists("", "debug"));
        assert_eq!(create("", "staging", "debug"), None);
        assert_eq!(summary(""), "0 build type(s):");
        assert!(variants(&[], &[]).is_empty());
        assert_eq!(task("", "staging"), ":assembleStaging");
    }

    #[test]
    fn try_create_reports_each_refusal() {
        assert_eq!(
            try_create("android {\n}\n", "staging", "debug"),
            Err(CreateError::NoBuildTypes)
        );
        assert_eq!(
            try_create(BUILD_SCRIPT, "staging-2", "debug"),
            Err(CreateError::InvalidName("staging-2".to_string()))
        );
        assert_eq!(
            try_create(BUILD_SCRIPT, "debug", "release"),
            Err(CreateError::Exists("debug".to_string()))
        );
        assert_eq!(
            try_create(BUILD_SCRIPT, "staging", "qa"),
            Err(CreateError::UnknownBase("qa".to_string()))
        );
    }

    #[test]
    fn try_create_matches_create_on_success() {
        let updated = try_create(BUILD_SCRIPT, "staging", "debug").unwrap();
        assert_eq!(
            Some(updated.clone()),
            create(BUILD_SCRIPT, "staging", "debug")
        );
        assert!(updated.contains("create(\"staging\")"));
        assert!(updated.contains("initWith(getByName(\"debug\"))"));
    }

    #[test]
    fn valid_name_requires_an_identifier() {
        assert!(valid_name("staging"));
        assert!(valid_name("_qa2"));
        assert!(!valid_name(""));
        assert!(!valid_name("1staging"));
        assert!(!valid_name("staging-2"));
        assert!(!valid_name("staging qa"));
    }

    #[test]
    fn error_messages_name_the_problem() {
        assert!(CreateError::NoBuildTypes.message().contains("buildTypes"));
        assert!(CreateError::InvalidName("bad-name".to_string())
            .message()
            .contains("bad-name"));
        assert!(CreateError::Exists("debug".to_string())
            .message()
            .contains("debug"));
        assert!(CreateError::UnknownBase("qa".to_string())
            .message()
            .contains("qa"));
    }

    #[test]
    fn assemble_tasks_cover_the_variant_matrix() {
        let flavors = ["demo".to_string(), "full".to_string()];
        let types = ["debug".to_string(), "staging".to_string()];
        assert_eq!(
            assemble_tasks("app", &flavors, &types),
            [
                ":app:assembleDemoDebug",
                ":app:assembleDemoStaging",
                ":app:assembleFullDebug",
                ":app:assembleFullStaging",
            ]
        );
        assert!(assemble_tasks("", &[], &[]).is_empty());
    }

    #[test]
    fn plan_adds_the_type_and_names_its_tasks() {
        let flavors = ["demo".to_string(), "full".to_string()];
        let plan = plan(BUILD_SCRIPT, "app", "staging", "debug", &flavors).unwrap();
        assert!(plan.text.contains("create(\"staging\")"));
        assert!(plan.text.contains("initWith(getByName(\"debug\"))"));
        assert_eq!(
            plan.new_tasks,
            [":app:assembleDemoStaging", ":app:assembleFullStaging"]
        );
        assert!(plan.tasks.contains(&":app:assembleDemoDebug".to_string()));
        assert!(plan.tasks.contains(&":app:assembleDemoStaging".to_string()));
        assert_eq!(plan.summary, "3 build type(s): debug, release, staging");
    }

    #[test]
    fn plan_without_flavors_has_the_plain_task() {
        let plan = plan(BUILD_SCRIPT, "app", "staging", "debug", &[]).unwrap();
        assert_eq!(plan.new_tasks, [":app:assembleStaging"]);
    }

    #[test]
    fn plan_propagates_refusals() {
        assert_eq!(
            plan(BUILD_SCRIPT, "app", "staging", "qa", &[]),
            Err(CreateError::UnknownBase("qa".to_string()))
        );
        assert_eq!(
            plan(BUILD_SCRIPT, "app", "debug", "release", &[]),
            Err(CreateError::Exists("debug".to_string()))
        );
        assert_eq!(
            plan("android {\n}\n", "app", "staging", "debug", &[]),
            Err(CreateError::NoBuildTypes)
        );
    }
}
