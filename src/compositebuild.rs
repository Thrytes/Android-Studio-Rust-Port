//! Composite build import: find `includeBuild` entries in settings text.
//!
//! A composite build is declared only in `settings.gradle(.kts)`, and an
//! included build's Gradle name is not always its directory name: a block may
//! set `name = "..."`, and paths may be relative, absolute or Windows style.
//! Resolving a module path such as `:shared:core` back to the `shared` build
//! needs that path/name mapping, so scanning and joining live here, testable
//! without running Gradle.

/// One `includeBuild` declaration and the 1-based line it starts on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncludedBuild {
    /// Path as written, with separators normalized to `/`.
    pub path: String,
    /// Explicit block `name`, or the last path segment.
    pub name: String,
    pub line: usize,
}

/// Collect every literal `includeBuild("...")` in settings text.
///
/// Calls whose argument is a variable or an expression are skipped: their
/// value is only known while Gradle configures the build. Comments are
/// stripped first, so a commented-out include never becomes a build, and line
/// numbers still address the original text because newlines are preserved.
pub fn parse_settings(text: &str) -> Vec<IncludedBuild> {
    parse_entries(text)
        .into_iter()
        .map(|entry| entry.build)
        .collect()
}

/// One parsed include plus whether its name came from an explicit block.
struct ParsedInclude {
    build: IncludedBuild,
    explicit_name: bool,
}

/// Parse includes while keeping track of where the name came from.
fn parse_entries(text: &str) -> Vec<ParsedInclude> {
    let cleaned = strip_comments(text);
    let mut builds = Vec::new();
    let mut index = 0;
    while let Some(found) = cleaned[index..].find("includeBuild") {
        let start = index + found;
        index = start + "includeBuild".len();
        // `myincludeBuild` is a different identifier, not the Gradle call.
        if cleaned[..start].chars().next_back().is_some_and(is_ident) {
            continue;
        }
        let Some((path, after)) = parse_call(&cleaned, index) else {
            continue;
        };
        let declared = block_name(&cleaned, after);
        let explicit_name = declared.is_some();
        let name = declared.unwrap_or_else(|| last_segment(&path));
        builds.push(ParsedInclude {
            build: IncludedBuild {
                path,
                name,
                line: cleaned[..start].matches('\n').count() + 1,
            },
            explicit_name,
        });
        index = after;
    }
    builds
}

/// Root project name declared in settings text (`rootProject.name = "..."`).
///
/// Groovy and Kotlin settings spell it the same way; the block form
/// `rootProject { name = "..." }` is accepted too. Comments are ignored.
pub fn root_project_name(settings: &str) -> Option<String> {
    let cleaned = strip_comments(settings);
    let mut index = 0;
    while let Some(found) = cleaned[index..].find("rootProject") {
        let start = index + found;
        index = start + "rootProject".len();
        if cleaned[..start].chars().next_back().is_some_and(is_ident) {
            continue;
        }
        let rest = &cleaned[index..];
        let trimmed = rest.trim_start();
        let open = index + (rest.len() - trimmed.len());
        if trimmed.starts_with(".name") {
            let cursor = skip_whitespace(&cleaned, open + ".name".len());
            let cursor = if cleaned[cursor..].starts_with('=') {
                skip_whitespace(&cleaned, cursor + 1)
            } else {
                cursor
            };
            if let Some((value, _)) = read_string(&cleaned, cursor) {
                return Some(value);
            }
        } else if trimmed.starts_with('{') {
            if let Some(close) = matching_brace(&cleaned, open) {
                if let Some(value) = find_name_assignment(&cleaned[open + 1..close]) {
                    return Some(value);
                }
            }
        }
    }
    None
}

/// Settings text for one build in a composite.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildSettings {
    /// Build root directory.
    pub root: String,
    /// Contents of the build's settings.gradle(.kts).
    pub text: String,
}

/// Discover every included build reachable from `main_root`.
///
/// `included` supplies settings for included builds that have their own
/// settings file; entries that no include reaches are ignored. Paths are
/// resolved against the build that declares them, so a nested include is not
/// mistaken for a directory under the main build. A build's name is the
/// explicit block `name`, else its own `rootProject.name`, else the last path
/// segment. The main build is never returned, cycles terminate, and each
/// normalized path appears once.
pub fn discover(
    main_root: &str,
    main_settings: &str,
    included: &[BuildSettings],
) -> Vec<IncludedBuild> {
    let main_root = normalize_path(".", main_root);
    let mut seen = vec![main_root.clone()];
    let mut queue = vec![(main_root, main_settings.to_string())];
    let mut next = 0;
    let mut result = Vec::new();
    while next < queue.len() {
        let (root, text) = queue[next].clone();
        next += 1;
        for entry in parse_entries(&text) {
            let IncludedBuild {
                path: declared,
                name: default_name,
                line,
            } = entry.build;
            let path = normalize_path(&root, &declared);
            if seen.contains(&path) {
                continue;
            }
            seen.push(path.clone());
            let settings = included
                .iter()
                .find(|settings| normalize_path(".", &settings.root) == path);
            let name = if entry.explicit_name {
                default_name
            } else {
                settings
                    .and_then(|settings| root_project_name(&settings.text))
                    .unwrap_or(default_name)
            };
            result.push(IncludedBuild {
                path: path.clone(),
                name,
                line,
            });
            if let Some(settings) = settings {
                queue.push((path, settings.text.clone()));
            }
        }
    }
    result
}

/// Join an included path to its settings directory and resolve `.`/`..`.
///
/// Both separators are accepted because settings written on Windows keep
/// backslashes. An absolute include is not joined at all - it already names a
/// directory outside the project. The result uses `/` and, except for a
/// filesystem root, has no trailing slash.
pub fn normalize_path(base: &str, included: &str) -> String {
    let included = slash(included);
    let joined = if has_root(&included) {
        included
    } else {
        format!("{}/{}", slash(base), included)
    };

    let absolute = joined.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for part in joined.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                let last = parts.last().copied();
                let at_root = last.map_or(absolute, |part| part.ends_with(':'));
                if at_root {
                    // `..` cannot climb above a drive or the filesystem root.
                    continue;
                }
                if last == Some("..") {
                    // Keep unresolved parents instead of cancelling two out.
                    parts.push("..");
                } else if last.is_some() {
                    parts.pop();
                } else {
                    parts.push("..");
                }
            }
            other => parts.push(other),
        }
    }

    let body = parts.join("/");
    if absolute {
        format!("/{body}")
    } else if body.is_empty() {
        // An empty join means the current directory, never an empty path.
        ".".to_string()
    } else {
        body
    }
}

/// Included build that owns the first segment of a Gradle module path.
///
/// `:shared:core` is a module of the `shared` composite build, so only the
/// first segment is compared; `:app` is not included and yields `None`.
pub fn resolve_module<'a>(builds: &'a [IncludedBuild], module: &str) -> Option<&'a IncludedBuild> {
    let first = module.split(':').find(|segment| !segment.is_empty())?;
    builds.iter().find(|build| build.name == first)
}

/// One `name  <-  path` line per included build.
///
/// The arrow reads as "is imported from", matching how the import dialog
/// presents composite builds; an empty list formats as an empty string.
pub fn import_summary(builds: &[IncludedBuild]) -> String {
    builds
        .iter()
        .map(|build| format!("{}  <-  {}", build.name, build.path))
        .collect::<Vec<_>>()
        .join("\n")
}

/// One module variant published by an included build.
///
/// A composite build can publish several modules in several variants
/// (`debug`, `release`), and those names live in the included build's own
/// model, not in `settings.gradle`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncludedVariant {
    /// Gradle name of the included build.
    pub build: String,
    /// Module path inside that build, as the build model writes it.
    pub module: String,
    /// Build variant that publishes the module.
    pub variant: String,
}

/// Join included builds from settings with the variants their models publish.
///
/// `build_models` pairs each included build path with its `(module, variant)`
/// entries. Only builds declared by `includeBuild` are kept, settings order
/// decides the result order, and a build without a model entry contributes
/// nothing. Paths are compared after separator and `.`/`..` normalization, so
/// `..\\shared` in a model still matches `../shared` in settings.
pub fn parse_include_build(
    settings: &str,
    build_models: &[(String, Vec<(String, String)>)],
) -> Vec<IncludedVariant> {
    let mut variants = Vec::new();
    for build in parse_settings(settings) {
        let key = normalize_path(".", &build.path);
        let Some((_, models)) = build_models
            .iter()
            .find(|(path, _)| normalize_path(".", path) == key)
        else {
            continue;
        };
        for (module, variant) in models {
            variants.push(IncludedVariant {
                build: build.name.clone(),
                module: module.clone(),
                variant: variant.clone(),
            });
        }
    }
    variants
}

/// Included variant that provides a module path.
///
/// `:shared:core` resolves to the `shared` build even when the model only
/// names the module `core`, because module paths are matched by trailing
/// segments. When several builds publish the same module name, the build
/// named by the first segment wins, then the longest matching suffix.
pub fn map_module<'a>(
    variants: &'a [IncludedVariant],
    module: &str,
) -> Option<&'a IncludedVariant> {
    let requested = module_segments(module);
    let last = *requested.last()?;
    let mut best: Option<((bool, usize), &IncludedVariant)> = None;
    for variant in variants {
        let provided = module_segments(&variant.module);
        if provided.last().copied() != Some(last) {
            continue;
        }
        let named_build = requested.len() > 1 && requested[0] == variant.build;
        let suffix = provided.len() <= requested.len()
            && requested[requested.len() - provided.len()..] == provided[..];
        let score = (named_build, if suffix { provided.len() } else { 0 });
        if best.is_none_or(|(top, _)| score > top) {
            best = Some((score, variant));
        }
    }
    best.map(|(_, variant)| variant)
}

/// Gradle module path for a dependency published by an included build.
///
/// `com.lib:core` becomes `:shared:core` when `shared` publishes a module
/// whose last segment is `core`; the group is dropped because composite
/// substitution replaces the whole coordinate. Returns `None` when no
/// included variant publishes the artifact.
pub fn substitute_dependency(dep: &str, variants: &[IncludedVariant]) -> Option<String> {
    let artifact = dep.rsplit(':').next()?.trim();
    if artifact.is_empty() {
        return None;
    }
    let variant = variants
        .iter()
        .find(|variant| module_segments(&variant.module).last().copied() == Some(artifact))?;
    let mut path = format!(":{}", variant.build);
    for segment in module_segments(&variant.module) {
        if path == format!(":{}", variant.build) && segment == variant.build {
            // The model may already spell the module with its build prefix.
            continue;
        }
        path.push(':');
        path.push_str(segment);
    }
    Some(path)
}

/// `3 included variant(s) in 2 build(s)` for variant and build counts.
pub fn summary(variants: &[IncludedVariant]) -> String {
    let mut builds: Vec<&str> = Vec::new();
    for variant in variants {
        if !builds.contains(&variant.build.as_str()) {
            builds.push(&variant.build);
        }
    }
    format!(
        "{} included variant(s) in {} build(s)",
        variants.len(),
        builds.len()
    )
}

/// Non-empty segments of a Gradle module path, without separators.
fn module_segments(module: &str) -> Vec<&str> {
    module
        .split(':')
        .filter(|segment| !segment.is_empty())
        .collect()
}

/// Identifier character, used for word boundaries around Gradle keywords.
fn is_ident(current: char) -> bool {
    current.is_alphanumeric() || current == '_'
}

/// Forward slashes only; Gradle accepts both separators on Windows.
fn slash(path: &str) -> String {
    path.replace('\\', "/")
}

/// True for `/x` and `C:/x`, the forms that must not be joined under a base.
fn has_root(path: &str) -> bool {
    path.starts_with('/')
        || matches!(path.as_bytes(), [drive, b':', ..] if drive.is_ascii_alphabetic())
}

/// Remove `//` and `/* ... */` comments, preserving strings and newlines.
///
/// Newlines are copied through even inside block comments so every offset in
/// the result still maps to the same line in the original settings text.
fn strip_comments(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    let mut quote: Option<char> = None;
    let mut block = false;

    while index < chars.len() {
        let current = chars[index];
        let next = chars.get(index + 1).copied();

        if let Some(delimiter) = quote {
            out.push(current);
            if current == '\\' {
                // An escaped quote does not end the string.
                if let Some(escaped) = next {
                    out.push(escaped);
                    index += 2;
                    continue;
                }
            } else if current == delimiter {
                quote = None;
            }
            index += 1;
            continue;
        }

        if block {
            if current == '*' && next == Some('/') {
                out.push_str("  ");
                block = false;
                index += 2;
            } else {
                // Keep the line structure of a multi-line comment.
                out.push(if current == '\n' { '\n' } else { ' ' });
                index += 1;
            }
            continue;
        }

        if current == '"' || current == '\'' {
            quote = Some(current);
            out.push(current);
        } else if current == '/' && next == Some('/') {
            while index < chars.len() && chars[index] != '\n' {
                out.push(' ');
                index += 1;
            }
            continue;
        } else if current == '/' && next == Some('*') {
            out.push_str("  ");
            block = true;
            index += 2;
            continue;
        } else {
            out.push(current);
        }
        index += 1;
    }
    out
}

/// Parse `("path")` after the `includeBuild` keyword.
///
/// Returns the normalized path and the byte index after the closing `)`.
/// Anything that is not a plain string literal - a variable, a `file(...)`
/// expression - is rejected because its value is unknown statically.
fn parse_call(text: &str, start: usize) -> Option<(String, usize)> {
    let mut index = skip_whitespace(text, start);
    if !text[index..].starts_with('(') {
        return None;
    }
    index = skip_whitespace(text, index + 1);
    let (path, after) = read_string(text, index)?;
    index = skip_whitespace(text, after);
    if !text[index..].starts_with(')') {
        return None;
    }
    Some((slash(&path), index + 1))
}

/// Read a quoted string starting at `start`.
///
/// Returns the unescaped value and the byte index after the closing quote.
/// Backslashes stay meaningful for paths: `\\` becomes one separator and an
/// unknown escape such as `\s` keeps both characters, so a Windows path
/// survives either spelling.
fn read_string(text: &str, start: usize) -> Option<(String, usize)> {
    let quote = text[start..].chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let mut value = String::new();
    let mut chars = text[start + 1..].char_indices();
    while let Some((offset, current)) = chars.next() {
        if current == '\\' {
            match chars.next() {
                Some((_, '\\')) => value.push('\\'),
                Some((_, escaped @ ('"' | '\''))) => value.push(escaped),
                Some((_, other)) => {
                    value.push('\\');
                    value.push(other);
                }
                None => value.push('\\'),
            }
            continue;
        }
        if current == quote {
            let end = start + 1 + offset + current.len_utf8();
            return Some((value, end));
        }
        value.push(current);
    }
    None
}

/// Final directory name of a path, used as the default build name.
fn last_segment(path: &str) -> String {
    path.split('/')
        .rfind(|segment| !segment.is_empty() && *segment != ".")
        .unwrap_or(path)
        .to_string()
}

/// Explicit `name = "..."` from the block that follows an include, if any.
///
/// The block is matched by braces, not by lines, because Gradle settings are
/// usually spread over several lines and may nest other blocks.
fn block_name(text: &str, start: usize) -> Option<String> {
    let open = skip_whitespace(text, start);
    if !text[open..].starts_with('{') {
        return None;
    }
    let close = matching_brace(text, open)?;
    find_name_assignment(&text[open + 1..close])
}

/// Byte index of the `}` closing the `{` at `open`, skipping string contents.
fn matching_brace(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0;
    let mut index = open;
    while index < text.len() {
        let current = text[index..].chars().next()?;
        if current == '"' || current == '\'' {
            let (_, after) = read_string(text, index)?;
            index = after;
            continue;
        }
        match current {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
        index += current.len_utf8();
    }
    None
}

/// First `name "..."` / `name = "..."` setting in a block body.
fn find_name_assignment(block: &str) -> Option<String> {
    let mut index = 0;
    while index < block.len() {
        let current = block[index..].chars().next()?;
        if current == '"' || current == '\'' {
            // The word `name` inside a string is data, not a setting.
            let Some((_, after)) = read_string(block, index) else {
                break;
            };
            index = after;
            continue;
        }
        if block[index..].starts_with("name") && is_name_boundary(block, index) {
            let mut cursor = skip_whitespace(block, index + "name".len());
            if block[cursor..].starts_with('=') {
                cursor = skip_whitespace(block, cursor + 1);
            }
            if let Some((value, _)) = read_string(block, cursor) {
                return Some(value);
            }
        }
        index += current.len_utf8();
    }
    None
}

/// `name` as a standalone setting key, not `namespace` or `project.name`.
fn is_name_boundary(text: &str, start: usize) -> bool {
    let before = text[..start].chars().next_back();
    let after = text[start + "name".len()..].chars().next();
    let starts_setting = before.is_none_or(|c| c.is_whitespace() || c == '{' || c == ';');
    starts_setting && !after.is_some_and(is_ident)
}

/// Byte index of the first non-whitespace character at or after `start`.
fn skip_whitespace(text: &str, mut start: usize) -> usize {
    while let Some(current) = text[start..].chars().next() {
        if !current.is_whitespace() {
            break;
        }
        start += current.len_utf8();
    }
    start
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_two_include_build_lines() {
        let text = "includeBuild(\"../shared\")\nincludeBuild(\"tools/plugin\")\n";
        let builds = parse_settings(text);
        assert_eq!(builds.len(), 2);
        assert_eq!(builds[0].path, "../shared");
        assert_eq!(builds[0].name, "shared");
        assert_eq!(builds[0].line, 1);
        assert_eq!(builds[1].path, "tools/plugin");
        assert_eq!(builds[1].name, "plugin");
        assert_eq!(builds[1].line, 2);
    }

    #[test]
    fn block_name_overrides_last_segment() {
        let text = "includeBuild(\"shared\") {\n    name = \"shared-lib\"\n}\n";
        let builds = parse_settings(text);
        assert_eq!(builds.len(), 1);
        assert_eq!(builds[0].path, "shared");
        assert_eq!(builds[0].name, "shared-lib");
        assert_eq!(builds[0].line, 1);
    }

    #[test]
    fn variable_argument_is_skipped() {
        let text = "includeBuild(extraBuild)\nincludeBuild(\"real\")\n";
        let builds = parse_settings(text);
        assert_eq!(builds.len(), 1);
        assert_eq!(builds[0].path, "real");
        assert_eq!(builds[0].line, 2);
    }

    #[test]
    fn normalize_resolves_dot_and_dot_dot() {
        assert_eq!(normalize_path("app", "../shared"), "shared");
        assert_eq!(normalize_path("app/sub", "./../../lib/./core/"), "lib/core");
        assert_eq!(normalize_path("app", "lib"), "app/lib");
        assert_eq!(normalize_path("app", "/opt/shared"), "/opt/shared");
    }

    #[test]
    fn resolve_module_maps_first_segment() {
        let builds = parse_settings("includeBuild(\"shared\")\nincludeBuild(\"feature\")\n");
        assert_eq!(
            resolve_module(&builds, ":shared:core").unwrap().name,
            "shared"
        );
        assert_eq!(resolve_module(&builds, ":feature").unwrap().name, "feature");
    }

    #[test]
    fn resolve_module_without_match_returns_none() {
        let builds = parse_settings("includeBuild(\"shared\")\n");
        assert!(resolve_module(&builds, ":app").is_none());
        assert!(resolve_module(&builds, ":").is_none());
    }

    #[test]
    fn summary_uses_name_arrow_path() {
        let builds = vec![
            IncludedBuild {
                path: "../shared".to_string(),
                name: "shared".to_string(),
                line: 1,
            },
            IncludedBuild {
                path: "lib".to_string(),
                name: "lib-lib".to_string(),
                line: 2,
            },
        ];
        assert_eq!(
            import_summary(&builds),
            "shared  <-  ../shared\nlib-lib  <-  lib"
        );
        assert_eq!(import_summary(&[]), "");
    }

    #[test]
    fn comments_are_ignored() {
        let text = concat!(
            "// includeBuild(\"commented\")\n",
            "/* includeBuild(\"blocked\")\n",
            "   includeBuild(\"still-blocked\") */\n",
            "includeBuild(\"kept\") // trailing\n",
        );
        let builds = parse_settings(text);
        assert_eq!(builds.len(), 1);
        assert_eq!(builds[0].path, "kept");
        assert_eq!(builds[0].line, 4);
    }

    #[test]
    fn windows_backslashes_become_forward_slashes() {
        let text = "includeBuild(\"..\\\\shared\")\r\nincludeBuild('tools\\plugin')\r\n";
        let builds = parse_settings(text);
        assert_eq!(builds.len(), 2);
        assert_eq!(builds[0].path, "../shared");
        assert_eq!(builds[0].name, "shared");
        assert_eq!(builds[1].path, "tools/plugin");
        assert_eq!(builds[1].name, "plugin");
        assert_eq!(builds[1].line, 2);
    }

    fn variant(build: &str, module: &str, variant: &str) -> IncludedVariant {
        IncludedVariant {
            build: build.to_string(),
            module: module.to_string(),
            variant: variant.to_string(),
        }
    }

    #[test]
    fn parse_include_build_collects_variants_from_models() {
        let settings = concat!(
            "includeBuild(\"../shared\") {\n",
            "    name = \"shared-lib\"\n",
            "}\n",
            "includeBuild(\"tools/plugin\")\n",
        );
        let models = vec![
            (
                "../shared".to_string(),
                vec![
                    (":core".to_string(), "debug".to_string()),
                    (":ui".to_string(), "release".to_string()),
                ],
            ),
            (
                "tools\\plugin".to_string(),
                vec![(":plugin".to_string(), "debug".to_string())],
            ),
            (
                "not-included".to_string(),
                vec![(":ignored".to_string(), "debug".to_string())],
            ),
        ];
        let variants = parse_include_build(settings, &models);
        assert_eq!(variants.len(), 3);
        assert_eq!(variants[0].build, "shared-lib");
        assert_eq!(variants[0].module, ":core");
        assert_eq!(variants[0].variant, "debug");
        assert_eq!(variants[1].module, ":ui");
        assert_eq!(variants[1].variant, "release");
        assert_eq!(variants[2].build, "plugin");
        assert!(parse_include_build("", &models).is_empty());
    }

    #[test]
    fn map_module_prefers_named_build_then_suffix() {
        let variants = vec![
            variant("other", ":core", "release"),
            variant("shared", ":feature:core", "debug"),
        ];
        assert_eq!(
            map_module(&variants, ":shared:core").unwrap().build,
            "shared"
        );
        assert_eq!(map_module(&variants, ":core").unwrap().build, "other");
        assert_eq!(
            map_module(&variants, ":feature:core").unwrap().build,
            "shared"
        );
        assert!(map_module(&variants, ":missing").is_none());
        assert!(map_module(&[], ":core").is_none());
    }

    #[test]
    fn substitute_dependency_uses_published_module() {
        let variants = vec![
            variant("shared", ":core", "debug"),
            variant("shared", ":feature:login", "release"),
            variant("shared", ":shared:util", "debug"),
        ];
        assert_eq!(
            substitute_dependency("com.lib:core", &variants).as_deref(),
            Some(":shared:core")
        );
        assert_eq!(
            substitute_dependency("com.lib:login", &variants).as_deref(),
            Some(":shared:feature:login")
        );
        assert_eq!(
            substitute_dependency("com.lib:util", &variants).as_deref(),
            Some(":shared:util")
        );
        assert_eq!(substitute_dependency("com.lib:missing", &variants), None);
        assert_eq!(substitute_dependency("", &variants), None);
    }

    #[test]
    fn summary_counts_variants_and_distinct_builds() {
        let variants = vec![
            variant("shared", ":core", "debug"),
            variant("shared", ":ui", "release"),
            variant("plugin", ":plugin", "debug"),
        ];
        assert_eq!(summary(&variants), "3 included variant(s) in 2 build(s)");
        assert_eq!(summary(&[]), "0 included variant(s) in 0 build(s)");
    }

    fn build_settings(root: &str, text: &str) -> BuildSettings {
        BuildSettings {
            root: root.to_string(),
            text: text.to_string(),
        }
    }

    #[test]
    fn root_project_name_reads_the_common_forms() {
        assert_eq!(
            root_project_name("rootProject.name = \"demo\"\n").as_deref(),
            Some("demo")
        );
        assert_eq!(
            root_project_name("rootProject.name = 'demo'\n").as_deref(),
            Some("demo")
        );
        assert_eq!(
            root_project_name("rootProject {\n    name = \"block\"\n}\n").as_deref(),
            Some("block")
        );
        assert_eq!(root_project_name("namespace = \"x\"\n"), None);
        assert_eq!(root_project_name("// rootProject.name = \"gone\"\n"), None);
    }

    #[test]
    fn discover_uses_the_included_builds_own_name() {
        let included = [build_settings(
            "libs/common",
            "rootProject.name = \"shared-core\"\n",
        )];
        let builds = discover("app", "includeBuild(\"../libs/common\")\n", &included);
        assert_eq!(builds.len(), 1);
        assert_eq!(builds[0].path, "libs/common");
        assert_eq!(builds[0].name, "shared-core");
        assert_eq!(builds[0].line, 1);
    }

    #[test]
    fn explicit_block_name_wins_over_the_included_name() {
        let included = [build_settings(
            "libs/common",
            "rootProject.name = \"shared-core\"\n",
        )];
        let settings = "includeBuild(\"../libs/common\") {\n    name = \"alias\"\n}\n";
        let builds = discover("app", settings, &included);
        assert_eq!(builds.len(), 1);
        assert_eq!(builds[0].name, "alias");
    }

    #[test]
    fn nested_include_resolves_against_its_own_root() {
        let included = [
            build_settings(
                "libs/common",
                "rootProject.name = \"shared-core\"\nincludeBuild(\"../../tools/build-logic\")\n",
            ),
            build_settings("tools/build-logic", "rootProject.name = \"build-logic\"\n"),
        ];
        let builds = discover("app", "includeBuild(\"../libs/common\")\n", &included);
        assert_eq!(builds.len(), 2);
        assert_eq!(builds[1].path, "tools/build-logic");
        assert_eq!(builds[1].name, "build-logic");
    }

    #[test]
    fn include_pointing_back_at_the_main_build_is_skipped() {
        assert!(discover("app", "includeBuild(\".\")\n", &[]).is_empty());

        let included = [build_settings(
            "libs/common",
            "includeBuild(\"../../app\")\n",
        )];
        let builds = discover("app", "includeBuild(\"../libs/common\")\n", &included);
        assert_eq!(builds.len(), 1);
        assert_eq!(builds[0].path, "libs/common");
    }

    #[test]
    fn duplicate_paths_are_reported_once() {
        let settings = concat!(
            "includeBuild(\"../shared\")\n",
            "includeBuild(\"../shared/\")\n",
            "includeBuild(\"./../shared\")\n",
        );
        let builds = discover("app", settings, &[]);
        assert_eq!(builds.len(), 1);
        assert_eq!(builds[0].path, "shared");
    }

    #[test]
    fn cycles_between_included_builds_terminate() {
        let included = [
            build_settings("shared", "includeBuild(\"../other\")\n"),
            build_settings("other", "includeBuild(\"../shared\")\n"),
        ];
        let builds = discover("app", "includeBuild(\"../shared\")\n", &included);
        assert_eq!(builds.len(), 2);
        assert_eq!(builds[0].path, "shared");
        assert_eq!(builds[1].path, "other");
    }

    #[test]
    fn unreachable_build_settings_are_ignored() {
        let included = [build_settings("elsewhere", "rootProject.name = \"x\"\n")];
        assert!(discover("app", "", &included).is_empty());
    }

    #[test]
    fn discover_matches_windows_style_roots() {
        let included = [build_settings(
            "libs\\common",
            "rootProject.name = \"shared-core\"\n",
        )];
        let builds = discover("app", "includeBuild(\"..\\\\libs\\\\common\")\n", &included);
        assert_eq!(builds.len(), 1);
        assert_eq!(builds[0].path, "libs/common");
        assert_eq!(builds[0].name, "shared-core");
    }

    #[test]
    fn discover_defaults_to_the_last_path_segment() {
        let builds = discover("app", "includeBuild(\"../tools/plugin\")\n", &[]);
        assert_eq!(builds.len(), 1);
        assert_eq!(builds[0].name, "plugin");
    }
}
