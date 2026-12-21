//! Add Library Dependency (parity item RS-091).
//!
//! Parses `group:artifact:version` coordinates, picks the Gradle configuration
//! for the requested scope, and inserts the dependency into an existing
//! `dependencies { }` block - Kotlin DSL or Groovy DSL - keeping string
//! dependencies sorted case-insensitively. When the block is missing it is
//! appended at the end of the file.
//!
//! Everything is line/string based: no byte index is taken that did not come
//! from `str` itself, so non-ASCII build scripts cannot be split mid-character.

/// One Maven coordinate as used by Gradle: `group:artifact:version`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dependency {
    pub group: String,
    pub artifact: String,
    pub version: String,
}

/// Parse `group:artifact:version`, ignoring spaces around each field.
///
/// All three fields must be present and non-empty: an incomplete coordinate
/// cannot be rendered back into a build file.
pub fn parse_coordinate(text: &str) -> Option<Dependency> {
    let fields: Vec<&str> = text.split(':').map(str::trim).collect();
    if fields.len() != 3 {
        return None;
    }

    let group = fields[0];
    let artifact = fields[1];
    let version = fields[2];
    if group.is_empty() || artifact.is_empty() || version.is_empty() {
        return None;
    }

    Some(Dependency {
        group: group.to_string(),
        artifact: artifact.to_string(),
        version: version.to_string(),
    })
}

/// Render a dependency as `group:artifact:version`.
pub fn display(dependency: &Dependency) -> String {
    format!(
        "{}:{}:{}",
        dependency.group, dependency.artifact, dependency.version
    )
}

/// Gradle configuration for an add-dependency action.
///
/// Test scopes win over the variant because a test dependency must not leak
/// into the app. `debug` and `release` are the variants with a fixed
/// configuration name; anything else uses plain `implementation`.
pub fn configuration(variant: Option<&str>, test: bool, android_test: bool) -> &'static str {
    if test {
        return "testImplementation";
    }
    if android_test {
        return "androidTestImplementation";
    }
    match variant {
        Some("debug") => "debugImplementation",
        Some("release") => "releaseImplementation",
        _ => "implementation",
    }
}

/// True when `group:artifact` already appears in any configuration.
///
/// The version is ignored on purpose: adding `core:2.0` next to `core:1.0`
/// would leave two versions of the same artifact on the classpath.
pub fn is_duplicate(text: &str, dependency: &Dependency) -> bool {
    let needle = format!("{}:{}", dependency.group, dependency.artifact);

    text.lines().any(|line| {
        let code = strip_comment(line);
        let mut search = 0;
        while let Some(offset) = code[search..].find(&needle) {
            let start = search + offset;
            let end = start + needle.len();
            // A match inside a longer group or artifact (`core` in
            // `androidx.core:core-ktx`) is not the same dependency, so both
            // sides must end at a coordinate boundary.
            let before = code[..start].chars().next_back();
            let after = code[end..].chars().next();
            let before_ok = before.is_none_or(|c| !is_coordinate_char(c));
            let after_ok = after
                .is_none_or(|c| c == ':' || c == '"' || c == '\'' || c == ')' || c.is_whitespace());
            if before_ok && after_ok {
                return true;
            }
            search = start + 1;
        }
        false
    })
}

/// One line insertion, addressed by file and 1-based line number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub path: String,
    pub line: usize,
    pub before: String,
    pub after: String,
}

/// Insert `dependency` with `configuration` into a build file.
///
/// Returns the whole rewritten file, or `None` when the artifact is already
/// declared. Kotlin DSL lines use `implementation("g:a:v")`, Groovy lines use
/// `implementation 'g:a:v'`.
pub fn insert(text: &str, dependency: &Dependency, configuration: &str) -> Option<String> {
    let placement = placement(text, dependency, configuration)?;
    Some(render(text, &placement))
}

/// Plan the insertion for the `module`'s build file.
///
/// The module's `.kts` file wins over a `.gradle` file. `line` addresses the
/// inserted dependency line (1-based), `before` is the anchor line it follows
/// and `after` is the rendered dependency line. Returns `None` when the module
/// has no build file or the artifact is already declared in it.
pub fn plan(
    files: &[(String, &str)],
    module: &str,
    dependency: &Dependency,
    configuration: &str,
) -> Option<Edit> {
    // Gradle module paths use ':' while project paths use '/' or '\'.
    let module_path = gradle_module(module).replace(':', "/");
    let exact_kts = format!("{module_path}/build.gradle.kts");
    let exact_gradle = format!("{module_path}/build.gradle");

    // The module's own build file wins over a nested subproject's, and a
    // Kotlin file wins over a Groovy one when both exist.
    let file = files
        .iter()
        .filter(|file| is_build_file(&file.0) && belongs_to_module(&file.0, &module_path))
        .min_by_key(|file| {
            let path = normalize_path(&file.0);
            let exact = if module_path.is_empty() {
                path == "build.gradle.kts" || path == "build.gradle"
            } else {
                path == exact_kts || path == exact_gradle
            };
            (usize::from(!exact), usize::from(!file.0.ends_with(".kts")))
        })?;

    let text = file.1;
    let placement = placement(text, dependency, configuration)?;

    // With no block the appended opener takes the next line and the dependency
    // the one after it; otherwise the placement index is already the answer.
    let line = if placement.create_block {
        text.split_inclusive('\n').count() + 2
    } else {
        placement.index + 1
    };

    Some(Edit {
        path: file.0.clone(),
        line,
        before: placement.anchor,
        after: placement.line,
    })
}

/// Command that refreshes the dependency listing for `module`.
///
/// This is the resync the edit asks for: Gradle resolves the new coordinate
/// and prints the resulting tree, which [`verify_resolved`] can check.
/// Module paths may be Gradle project paths (`:app`), directory paths
/// (`feature/login`) or Windows paths; Gradle wants the colon form.
pub fn sync_command(module: &str) -> String {
    let module = gradle_module(module);
    if module.is_empty() {
        "./gradlew dependencies".to_string()
    } else {
        format!("./gradlew {module}:dependencies")
    }
}

/// True when `dependency`'s full coordinate appears in a Gradle dependency
/// listing.
///
/// The match is bounded like [`is_duplicate`]: `core:1.0` does not match
/// inside `core-ktx:1.0`. Lines marked `FAILED` are ignored because Gradle
/// prints the requested coordinate there even though nothing was resolved.
pub fn verify_resolved(output: &str, dependency: &Dependency) -> bool {
    let needle = display(dependency);

    output.lines().any(|line| {
        if line.contains("FAILED") {
            return false;
        }
        let mut search = 0;
        while let Some(offset) = line[search..].find(&needle) {
            let start = search + offset;
            let end = start + needle.len();
            let before = line[..start].chars().next_back();
            let after = line[end..].chars().next();
            let before_ok = before.is_none_or(|c| !is_coordinate_char(c));
            let after_ok = after.is_none_or(|c| !is_coordinate_char(c));
            if before_ok && after_ok {
                return true;
            }
            search = start + 1;
        }
        false
    })
}

/// Undo an insertion by removing `inserted_line` from `text`.
///
/// The first line whose trimmed content equals the inserted line is dropped;
/// everything else, including the original line endings, is preserved. Used
/// when the sync after an edit fails.
pub fn rollback(text: &str, inserted_line: &str) -> String {
    let needle = inserted_line.trim();
    if needle.is_empty() {
        return text.to_string();
    }

    let mut removed = false;
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        if !removed && line_content(line).trim() == needle {
            removed = true;
            continue;
        }
        out.push_str(line);
    }
    out
}

/// Ordered steps for adding `dependency` and proving the sync resolved it.
///
/// The plan is: insert the line into the module build file, run
/// [`sync_command`], then look for the coordinate with [`verify_resolved`].
/// If the sync fails, [`rollback`] removes the inserted line again.
pub fn apply_with_sync_plan(
    files: &[(String, String)],
    module: &str,
    dependency: &Dependency,
    configuration: &str,
) -> Result<Vec<String>, String> {
    let borrowed: Vec<(String, &str)> = files
        .iter()
        .map(|(path, text)| (path.clone(), text.as_str()))
        .collect();

    let Some(edit) = plan(&borrowed, module, dependency, configuration) else {
        return Err(plan_error(files, module, dependency));
    };

    Ok(vec![
        format!("insert {}:{} {}", edit.path, edit.line, edit.after.trim()),
        sync_command(module),
        format!("verify {}", display(dependency)),
    ])
}

/// Message for a plan that produced no edit.
fn plan_error(files: &[(String, String)], module: &str, dependency: &Dependency) -> String {
    let path = gradle_module(module).replace(':', "/");
    let duplicate = files.iter().any(|(file, text)| {
        is_build_file(file) && belongs_to_module(file, &path) && is_duplicate(text, dependency)
    });
    if duplicate {
        format!(
            "{} is already a dependency of {}.",
            display(dependency),
            module.trim()
        )
    } else {
        format!("No build file found for module {}.", module.trim())
    }
}

/// One dependency insertion with both versions of the build file text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Applied {
    /// The edit that was made.
    pub edit: Edit,
    /// Build file text before the edit.
    pub original: String,
    /// Build file text after the edit.
    pub text: String,
}

impl Applied {
    /// Build file text before the edit, ready to write back after a failed
    /// sync.
    pub fn rollback(&self) -> String {
        rollback(&self.text, &self.edit.after)
    }
}

/// Why adding a dependency did not finish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddDependencyError {
    /// Nothing was edited: no module build file, or the artifact is already
    /// declared.
    Rejected(String),
    /// The line was inserted but the sync output does not list it.
    SyncFailed {
        /// Message naming the module and the coordinate.
        message: String,
        /// The insertion that the caller must roll back.
        applied: Applied,
    },
}

impl AddDependencyError {
    /// Build file text to write back, when an edit was made.
    pub fn rollback(&self) -> Option<String> {
        match self {
            Self::Rejected(_) => None,
            Self::SyncFailed { applied, .. } => Some(applied.rollback()),
        }
    }
}

/// Insert `dependency` into `module` and confirm `sync_output` resolved it.
///
/// `configuration` names the Gradle configuration, normally from
/// [`configuration`]. The edit is planned for the module's own build file and
/// the sync listing must contain the exact coordinate (a `FAILED` line does
/// not count). Nothing is written to disk: on a failed sync the returned error
/// carries the [`Applied`] edit and [`AddDependencyError::rollback`] yields the
/// original text.
#[allow(clippy::result_large_err)]
pub fn apply_and_verify(
    files: &[(String, String)],
    module: &str,
    dependency: &Dependency,
    configuration: &str,
    sync_output: &str,
) -> Result<Applied, AddDependencyError> {
    let borrowed: Vec<(String, &str)> = files
        .iter()
        .map(|(path, text)| (path.clone(), text.as_str()))
        .collect();

    let Some(edit) = plan(&borrowed, module, dependency, configuration) else {
        return Err(AddDependencyError::Rejected(plan_error(
            files, module, dependency,
        )));
    };
    let original = files
        .iter()
        .find(|(path, _)| path == &edit.path)
        .map(|(_, text)| text.clone())
        .ok_or_else(|| AddDependencyError::Rejected(format!("No text for {}.", edit.path)))?;
    let Some(text) = insert(&original, dependency, configuration) else {
        return Err(AddDependencyError::Rejected(plan_error(
            files, module, dependency,
        )));
    };
    let applied = Applied {
        edit,
        original,
        text,
    };
    if !verify_resolved(sync_output, dependency) {
        return Err(AddDependencyError::SyncFailed {
            message: format!(
                "Sync did not resolve {} in {}; roll the edit back.",
                display(dependency),
                module.trim()
            ),
            applied,
        });
    }
    Ok(applied)
}

/// [`apply_and_verify`] with the configuration chosen from the action scope.
///
/// Test scopes win over the variant, as in [`configuration`].
#[allow(clippy::result_large_err)]
pub fn apply_for_scope(
    files: &[(String, String)],
    module: &str,
    dependency: &Dependency,
    variant: Option<&str>,
    test: bool,
    android_test: bool,
    sync_output: &str,
) -> Result<Applied, AddDependencyError> {
    let configuration = configuration(variant, test, android_test);
    apply_and_verify(files, module, dependency, configuration, sync_output)
}

/// One resolved insertion against a build file.
struct Placement {
    /// 0-based line index the dependency line occupies in the result.
    index: usize,
    /// Rendered dependency line, indentation included.
    line: String,
    /// Text of the line the dependency line follows in the original file.
    anchor: String,
    /// True when no `dependencies { }` block existed and one is appended.
    create_block: bool,
}

/// Resolve where the dependency line goes, or `None` when it is a duplicate.
fn placement(text: &str, dependency: &Dependency, configuration: &str) -> Option<Placement> {
    if is_duplicate(text, dependency) {
        return None;
    }

    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let contents: Vec<&str> = lines.iter().map(|line| line_content(line)).collect();
    let rendered = dependency_line(dependency, configuration, kotlin_dsl(text));

    if let Some((open, close)) = dependencies_block(&contents) {
        let indent = block_indent(&contents, open, close);
        let key = display(dependency).to_lowercase();
        let mut sorted_at = None;
        let mut last_dependency = None;

        for (offset, line) in contents[open + 1..close].iter().enumerate() {
            let index = open + 1 + offset;
            let Some(existing) = quoted_coordinate(line) else {
                continue;
            };
            last_dependency = Some(index);
            // Case-insensitive so `AndroidX` and `androidx` interleave the way
            // a person reads the list.
            if sorted_at.is_none() && display(&existing).to_lowercase() > key {
                sorted_at = Some(index);
            }
        }

        // No larger entry: fall after the last dependency, or after the last
        // non-empty line when the block only holds comments.
        let fallback = contents[open + 1..close]
            .iter()
            .rposition(|line| !line.trim().is_empty())
            .map(|offset| open + 2 + offset)
            .unwrap_or(open + 1);
        let index = sorted_at
            .or_else(|| last_dependency.map(|index| index + 1))
            .unwrap_or(fallback);

        let anchor = contents
            .get(index.saturating_sub(1))
            .copied()
            .unwrap_or("")
            .to_string();
        return Some(Placement {
            index,
            line: format!("{indent}{rendered}"),
            anchor,
            create_block: false,
        });
    }

    // No block: append one after the existing content.
    let anchor = contents.last().copied().unwrap_or("").to_string();
    Some(Placement {
        index: lines.len() + 1,
        line: format!("    {rendered}"),
        anchor,
        create_block: true,
    })
}

/// Render the file with the placement's line inserted.
fn render(text: &str, placement: &Placement) -> String {
    let ending = preferred_ending(text);

    if placement.create_block {
        let mut out = String::from(text);
        if !out.is_empty() && !out.ends_with('\n') {
            out.push_str(ending);
        }
        out.push_str("dependencies {");
        out.push_str(ending);
        out.push_str(&placement.line);
        out.push_str(ending);
        out.push('}');
        out.push_str(ending);
        return out;
    }

    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let mut out = String::with_capacity(text.len() + placement.line.len() + ending.len());
    for (index, line) in lines.iter().enumerate() {
        if index == placement.index {
            out.push_str(&placement.line);
            out.push_str(ending);
        }
        out.push_str(line);
    }

    // A one-line block at EOF places the new line after the last entry.
    if placement.index >= lines.len() {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push_str(ending);
        }
        out.push_str(&placement.line);
        out.push_str(ending);
    }
    out
}

/// The file's line ending: CRLF when any line uses it, LF otherwise.
fn preferred_ending(text: &str) -> &'static str {
    if text.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    }
}

/// One line without its `\n` / `\r\n` terminator.
fn line_content(line: &str) -> &str {
    let line = line.strip_suffix('\n').unwrap_or(line);
    line.strip_suffix('\r').unwrap_or(line)
}

/// The rendered dependency declaration for the detected DSL.
fn dependency_line(dependency: &Dependency, configuration: &str, kotlin: bool) -> String {
    let coordinate = display(dependency);
    if kotlin {
        format!("{configuration}(\"{coordinate}\")")
    } else {
        format!("{configuration} '{coordinate}'")
    }
}

/// True when the file uses the Kotlin DSL.
///
/// Existing declarations are the strongest signal: Kotlin calls with
/// parentheses, Groovy separates the configuration and the string with a
/// space. With nothing to learn from, prefer Kotlin DSL unless the file is
/// clearly Groovy-only.
fn kotlin_dsl(text: &str) -> bool {
    for line in text.lines() {
        let code = strip_comment(line).trim();
        let Some(rest) = declaration_body(code) else {
            continue;
        };
        if rest.starts_with('(') {
            return true;
        }
        if rest.starts_with('\'') || rest.starts_with('"') {
            return false;
        }
    }
    !text.contains("apply plugin")
}

/// The text after a configuration name on a dependency line.
fn declaration_body(line: &str) -> Option<&str> {
    let end = line
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(line.len());
    if end == 0 {
        return None;
    }

    let rest = line[end..].trim_start();
    if rest.starts_with('(') || rest.starts_with('\'') || rest.starts_with('"') {
        Some(rest)
    } else {
        None
    }
}

/// First quoted coordinate on a line, if it is a complete one.
fn quoted_coordinate(line: &str) -> Option<Dependency> {
    let code = strip_comment(line);
    let start = code.find(['"', '\''])?;
    let quote = code[start..].chars().next()?;
    let rest = &code[start + quote.len_utf8()..];
    let end = rest.find(quote)?;
    parse_coordinate(&rest[..end])
}

/// The `dependencies { ... }` block as `(opening, closing)` line indexes.
fn dependencies_block(lines: &[&str]) -> Option<(usize, usize)> {
    for (open, line) in lines.iter().enumerate() {
        let code = strip_comment(line).trim();
        let Some(rest) = code.strip_prefix("dependencies") else {
            continue;
        };
        if !rest.trim_start().starts_with('{') {
            continue;
        }

        let mut depth = 0;
        for (index, line) in lines.iter().enumerate().skip(open) {
            depth += brace_delta(line);
            if depth <= 0 {
                return Some((open, index));
            }
        }
        // Unclosed block: appending another one would be worse than guessing.
        return None;
    }
    None
}

/// Net `{` minus `}` on a line, ignoring strings and comments.
fn brace_delta(line: &str) -> i32 {
    let code = strip_comment(line);
    let mut delta = 0;
    let mut quote: Option<char> = None;
    let mut escaped = false;

    for c in code.chars() {
        match quote {
            Some(open) => {
                if escaped {
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == open {
                    quote = None;
                }
            }
            None => match c {
                '"' | '\'' => quote = Some(c),
                '{' => delta += 1,
                '}' => delta -= 1,
                _ => {}
            },
        }
    }
    delta
}

/// Remove a trailing `//` comment, keeping slashes inside strings.
fn strip_comment(line: &str) -> &str {
    let mut quote: Option<char> = None;
    let mut escaped = false;

    for (index, c) in line.char_indices() {
        match quote {
            Some(open) => {
                if escaped {
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == open {
                    quote = None;
                }
            }
            None => {
                if c == '"' || c == '\'' {
                    quote = Some(c);
                } else if c == '/' && line[index..].starts_with("//") {
                    return &line[..index];
                }
            }
        }
    }
    line
}

/// Indentation used inside a block, taken from its first non-empty line.
fn block_indent(lines: &[&str], open: usize, close: usize) -> String {
    if close <= open + 1 {
        return "    ".to_string();
    }
    for line in &lines[open + 1..close] {
        if line.trim().is_empty() {
            continue;
        }
        return line.chars().take_while(|c| c.is_whitespace()).collect();
    }
    "    ".to_string()
}

/// Character that can continue a Maven coordinate field.
fn is_coordinate_char(c: char) -> bool {
    c.is_alphanumeric() || c == '.' || c == '_' || c == '-'
}

/// True when `path` names a Gradle build file.
fn is_build_file(path: &str) -> bool {
    let path = normalize_path(path);
    path == "build.gradle.kts"
        || path.ends_with("/build.gradle.kts")
        || path == "build.gradle"
        || path.ends_with("/build.gradle")
}

/// True when `path` belongs to the module directory.
fn belongs_to_module(path: &str, module: &str) -> bool {
    let path = normalize_path(path);
    if module.is_empty() {
        return true;
    }
    path.contains(&format!("/{module}/"))
        || path == format!("{module}/build.gradle.kts")
        || path == format!("{module}/build.gradle")
}

/// Paths compare with `/` on every platform.
fn normalize_path(path: &str) -> String {
    path.replace('\\', "/")
}

/// A module as a Gradle project path: colon separated, no outer colons.
///
/// Accepts `:app`, `app`, `feature/login` and `feature\login`; all become
/// `app` or `feature:login`.
fn gradle_module(module: &str) -> String {
    module.trim().trim_matches(':').replace(['\\', '/'], ":")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dep(group: &str, artifact: &str, version: &str) -> Dependency {
        Dependency {
            group: group.into(),
            artifact: artifact.into(),
            version: version.into(),
        }
    }

    #[test]
    fn parse_coordinate_reads_three_fields() {
        let parsed = parse_coordinate("  androidx.core:core-ktx:1.12.0  ").unwrap();
        assert_eq!(parsed, dep("androidx.core", "core-ktx", "1.12.0"));
    }

    #[test]
    fn parse_coordinate_rejects_incomplete_text() {
        assert!(parse_coordinate("androidx.core:core-ktx").is_none());
        assert!(parse_coordinate("androidx.core:core-ktx:").is_none());
        assert!(parse_coordinate(":core-ktx:1.0").is_none());
        assert!(parse_coordinate("g:a:v:extra").is_none());
    }

    #[test]
    fn configuration_prefers_test_scopes_then_the_variant() {
        assert_eq!(configuration(None, false, false), "implementation");
        assert_eq!(
            configuration(Some("debug"), false, false),
            "debugImplementation"
        );
        assert_eq!(
            configuration(Some("release"), false, false),
            "releaseImplementation"
        );
        assert_eq!(
            configuration(Some("debug"), true, false),
            "testImplementation"
        );
        assert_eq!(
            configuration(Some("debug"), false, true),
            "androidTestImplementation"
        );
        // test wins when both scope flags are set
        assert_eq!(configuration(None, true, true), "testImplementation");
    }

    #[test]
    fn duplicate_ignores_the_version() {
        let text = "dependencies {\n    implementation(\"androidx.core:core-ktx:1.9.0\")\n}\n";
        assert!(is_duplicate(
            text,
            &dep("androidx.core", "core-ktx", "1.12.0")
        ));
        assert!(!is_duplicate(text, &dep("androidx.core", "core", "1.12.0")));
    }

    #[test]
    fn insert_sorts_into_a_kotlin_block() {
        let text = "dependencies {\n    implementation(\"com.example:alpha:1.0\")\n    implementation(\"com.example:zulu:1.0\")\n}\n";
        let result = insert(text, &dep("com.example", "beta", "2.0"), "implementation").unwrap();
        assert_eq!(
            result,
            "dependencies {\n    implementation(\"com.example:alpha:1.0\")\n    implementation(\"com.example:beta:2.0\")\n    implementation(\"com.example:zulu:1.0\")\n}\n"
        );
    }

    #[test]
    fn insert_sorts_into_a_groovy_block() {
        let text = "dependencies {\n    implementation 'com.example:alpha:1.0'\n    implementation 'com.example:zulu:1.0'\n}\n";
        let result = insert(text, &dep("com.example", "beta", "2.0"), "implementation").unwrap();
        assert_eq!(
            result,
            "dependencies {\n    implementation 'com.example:alpha:1.0'\n    implementation 'com.example:beta:2.0'\n    implementation 'com.example:zulu:1.0'\n}\n"
        );
    }

    #[test]
    fn insert_creates_a_block_when_absent() {
        let text = "plugins {\n    id(\"com.android.application\")\n}\n";
        let result = insert(text, &dep("com.example", "beta", "2.0"), "implementation").unwrap();
        assert_eq!(
            result,
            "plugins {\n    id(\"com.android.application\")\n}\ndependencies {\n    implementation(\"com.example:beta:2.0\")\n}\n"
        );
    }

    #[test]
    fn insert_returns_none_for_a_duplicate() {
        let text = "dependencies {\n    implementation(\"com.example:beta:1.0\")\n}\n";
        assert!(insert(text, &dep("com.example", "beta", "2.0"), "implementation").is_none());
    }

    #[test]
    fn plan_finds_the_module_build_file() {
        let files = vec![
            ("settings.gradle.kts".to_string(), "include(\":app\")"),
            ("app/build.gradle.kts".to_string(), "dependencies {\n}\n"),
            ("lib/build.gradle.kts".to_string(), "dependencies {\n}\n"),
        ];
        let edit = plan(
            &files,
            ":app",
            &dep("com.example", "beta", "2.0"),
            "implementation",
        )
        .unwrap();
        assert_eq!(edit.path, "app/build.gradle.kts");
        assert_eq!(edit.line, 2);
        assert_eq!(edit.before, "dependencies {");
        assert_eq!(edit.after, "    implementation(\"com.example:beta:2.0\")");
    }

    #[test]
    fn plan_returns_none_when_the_module_already_has_it() {
        let files = vec![(
            "app/build.gradle.kts".to_string(),
            "dependencies {\n    implementation(\"com.example:beta:1.0\")\n}\n",
        )];
        assert!(plan(
            &files,
            "app",
            &dep("com.example", "beta", "2.0"),
            "implementation"
        )
        .is_none());
    }

    #[test]
    fn display_joins_the_three_fields() {
        assert_eq!(display(&dep("a.b", "c", "1.2.3")), "a.b:c:1.2.3");
    }

    #[test]
    fn sync_command_targets_the_module() {
        assert_eq!(sync_command("app"), "./gradlew app:dependencies");
        assert_eq!(sync_command(":app"), "./gradlew app:dependencies");
        assert_eq!(
            sync_command("feature:login"),
            "./gradlew feature:login:dependencies"
        );
        assert_eq!(
            sync_command("feature/login"),
            "./gradlew feature:login:dependencies"
        );
        assert_eq!(sync_command("  "), "./gradlew dependencies");
    }

    #[test]
    fn verify_resolved_finds_the_coordinate_in_the_listing() {
        let dependency = dep("androidx.core", "core-ktx", "1.12.0");
        let output = "+--- androidx.core:core-ktx:1.12.0\n\\--- com.example:other:1.0\n";
        assert!(verify_resolved(output, &dependency));
        assert!(!verify_resolved(
            output,
            &dep("androidx.core", "core-ktx", "1.13.0")
        ));
    }

    #[test]
    fn verify_resolved_needs_coordinate_boundaries() {
        let dependency = dep("com.example", "core", "1.0");
        assert!(!verify_resolved("com.example:core-ktx:1.0", &dependency));
        assert!(!verify_resolved("com.example:core:1.0-beta", &dependency));
        assert!(verify_resolved("com.example:core:1.0 -> 1.1", &dependency));
    }

    #[test]
    fn verify_resolved_ignores_failed_entries() {
        let dependency = dep("com.example", "missing", "1.0");
        assert!(!verify_resolved(
            "+--- com.example:missing:1.0 FAILED",
            &dependency
        ));
    }

    #[test]
    fn rollback_removes_the_inserted_line() {
        let text = "dependencies {\r\n    implementation(\"com.example:beta:2.0\")\r\n}\r\n";
        let result = rollback(text, "    implementation(\"com.example:beta:2.0\")");
        assert_eq!(result, "dependencies {\r\n}\r\n");
    }

    #[test]
    fn rollback_keeps_the_file_when_the_line_is_absent() {
        let text = "dependencies {\n}\n";
        assert_eq!(rollback(text, "    implementation(\"x:y:1\")"), text);
    }

    #[test]
    fn rollback_removes_only_the_first_match() {
        assert_eq!(rollback("a\nb\na\n", "a"), "b\na\n");
    }

    #[test]
    fn a_failed_sync_rolls_the_insert_back() {
        let original = "dependencies {\n}\n";
        let dependency = dep("com.example", "beta", "2.0");
        let inserted = insert(original, &dependency, "implementation").unwrap();
        let line = "    implementation(\"com.example:beta:2.0\")";

        assert!(!verify_resolved(
            "+--- com.example:beta:2.0 FAILED",
            &dependency
        ));
        assert_eq!(rollback(&inserted, line), original);
    }

    #[test]
    fn apply_with_sync_plan_orders_insert_sync_and_verify() {
        let files = vec![(
            "app/build.gradle.kts".to_string(),
            "dependencies {\n}\n".to_string(),
        )];
        let plan = apply_with_sync_plan(
            &files,
            ":app",
            &dep("com.example", "beta", "2.0"),
            "implementation",
        )
        .unwrap();

        assert_eq!(
            plan,
            vec![
                "insert app/build.gradle.kts:2 implementation(\"com.example:beta:2.0\")"
                    .to_string(),
                "./gradlew app:dependencies".to_string(),
                "verify com.example:beta:2.0".to_string(),
            ]
        );
    }

    #[test]
    fn apply_with_sync_plan_rejects_a_duplicate() {
        let files = vec![(
            "app/build.gradle.kts".to_string(),
            "dependencies {\n    implementation(\"com.example:beta:1.0\")\n}\n".to_string(),
        )];
        let error = apply_with_sync_plan(
            &files,
            "app",
            &dep("com.example", "beta", "2.0"),
            "implementation",
        )
        .unwrap_err();
        assert!(error.contains("already a dependency"));
    }

    #[test]
    fn apply_with_sync_plan_needs_a_build_file() {
        let files = vec![(
            "settings.gradle.kts".to_string(),
            "include(\":app\")".to_string(),
        )];
        let error = apply_with_sync_plan(
            &files,
            "app",
            &dep("com.example", "beta", "2.0"),
            "implementation",
        )
        .unwrap_err();
        assert!(error.contains("No build file"));
    }

    #[test]
    fn plan_prefers_the_modules_own_build_file() {
        let files = vec![
            (
                "app/sub/build.gradle.kts".to_string(),
                "dependencies {\n}\n",
            ),
            ("app/build.gradle.kts".to_string(), "dependencies {\n}\n"),
        ];
        let edit = plan(
            &files,
            ":app",
            &dep("com.example", "beta", "2.0"),
            "implementation",
        )
        .unwrap();
        assert_eq!(edit.path, "app/build.gradle.kts");
    }

    #[test]
    fn plan_prefers_the_root_build_file_for_the_root_module() {
        let files = vec![
            (
                "feature/build.gradle.kts".to_string(),
                "dependencies {\n}\n",
            ),
            ("build.gradle.kts".to_string(), "dependencies {\n}\n"),
        ];
        let edit = plan(
            &files,
            "",
            &dep("com.example", "beta", "2.0"),
            "implementation",
        )
        .unwrap();
        assert_eq!(edit.path, "build.gradle.kts");
    }

    #[test]
    fn apply_and_verify_updates_the_module_and_confirms_the_sync() {
        let files = vec![
            (
                "lib/build.gradle.kts".to_string(),
                "dependencies {\n}\n".to_string(),
            ),
            (
                "app/build.gradle.kts".to_string(),
                "dependencies {\n}\n".to_string(),
            ),
        ];
        let output = "+--- com.example:beta:2.0\n";
        let applied = apply_for_scope(
            &files,
            ":app",
            &dep("com.example", "beta", "2.0"),
            Some("debug"),
            false,
            false,
            output,
        )
        .unwrap();

        assert_eq!(applied.edit.path, "app/build.gradle.kts");
        assert!(
            applied
                .text
                .contains("debugImplementation(\"com.example:beta:2.0\")"),
            "{}",
            applied.text
        );
        assert_eq!(applied.rollback(), files[1].1);
    }

    #[test]
    fn apply_for_scope_gives_test_scopes_priority() {
        let files = vec![(
            "app/build.gradle.kts".to_string(),
            "dependencies {\n}\n".to_string(),
        )];
        let output = "+--- com.example:beta:2.0\n";
        let applied = apply_for_scope(
            &files,
            "app",
            &dep("com.example", "beta", "2.0"),
            Some("debug"),
            true,
            false,
            output,
        )
        .unwrap();
        assert!(
            applied
                .text
                .contains("testImplementation(\"com.example:beta:2.0\")"),
            "{}",
            applied.text
        );
    }

    #[test]
    fn apply_and_verify_rejects_a_failed_sync_entry() {
        let files = vec![(
            "app/build.gradle.kts".to_string(),
            "dependencies {\n}\n".to_string(),
        )];
        let error = apply_and_verify(
            &files,
            "app",
            &dep("com.example", "beta", "2.0"),
            "implementation",
            "+--- com.example:beta:2.0 FAILED\n",
        )
        .unwrap_err();

        let AddDependencyError::SyncFailed { message, applied } = error else {
            panic!("expected a sync failure");
        };
        assert!(message.contains("did not resolve"), "{message}");
        assert_eq!(applied.rollback(), files[0].1);
    }

    #[test]
    fn apply_and_verify_rejects_a_different_version() {
        let files = vec![(
            "app/build.gradle.kts".to_string(),
            "dependencies {\n}\n".to_string(),
        )];
        let error = apply_and_verify(
            &files,
            "app",
            &dep("com.example", "beta", "2.0"),
            "implementation",
            "+--- com.example:beta:1.9\n",
        )
        .unwrap_err();
        assert!(matches!(error, AddDependencyError::SyncFailed { .. }));
        assert!(error.rollback().is_some());
    }

    #[test]
    fn apply_and_verify_rejects_a_duplicate_without_an_edit() {
        let files = vec![(
            "app/build.gradle.kts".to_string(),
            "dependencies {\n    implementation(\"com.example:beta:1.0\")\n}\n".to_string(),
        )];
        let error = apply_and_verify(
            &files,
            "app",
            &dep("com.example", "beta", "2.0"),
            "implementation",
            "",
        )
        .unwrap_err();
        let AddDependencyError::Rejected(message) = &error else {
            panic!("expected a rejected plan");
        };
        assert!(message.contains("already a dependency"), "{message}");
        assert_eq!(error.rollback(), None);
    }

    #[test]
    fn apply_and_verify_needs_a_module_build_file() {
        let files = vec![(
            "settings.gradle.kts".to_string(),
            "include(\":app\")".to_string(),
        )];
        let error = apply_and_verify(
            &files,
            "app",
            &dep("com.example", "beta", "2.0"),
            "implementation",
            "",
        )
        .unwrap_err();
        let AddDependencyError::Rejected(message) = &error else {
            panic!("expected a rejected plan");
        };
        assert!(message.contains("No build file"), "{message}");
    }

    #[test]
    fn apply_and_verify_keeps_groovy_syntax() {
        let files = vec![(
            "app/build.gradle".to_string(),
            "apply plugin: 'com.android.application'\ndependencies {\n}\n".to_string(),
        )];
        let applied = apply_and_verify(
            &files,
            "app",
            &dep("com.example", "beta", "2.0"),
            "implementation",
            "+--- com.example:beta:2.0\n",
        )
        .unwrap();
        assert!(
            applied
                .text
                .contains("implementation 'com.example:beta:2.0'"),
            "{}",
            applied.text
        );
    }
}
