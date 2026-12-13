//! Gradle version catalog (`gradle/libs.versions.toml`) support.
//!
//! Covers the "Gradle DSL model for build files" gap: the IDE needs to list
//! catalog aliases, map them to accessors, resolve dependency coordinates and
//! flag unused or duplicated entries without a Tooling API round trip.
//!
//! Only the TOML subset a version catalog uses is implemented: the
//! `[versions]`, `[libraries]`, `[plugins]` and `[bundles]` sections,
//! `key = "value"`, `key = { ... }` inline tables (also spanning lines), arrays
//! for bundles, comments and quoted keys. Anything outside that subset is kept
//! as written instead of failing the file: an editor must still show a catalog
//! that a build tool would reject.

/// Which catalog section an entry came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    Version,
    Library,
    Plugin,
    Bundle,
}

impl EntryKind {
    /// Stable lowercase name, useful for grouping and diagnostics.
    pub fn as_str(&self) -> &'static str {
        match self {
            EntryKind::Version => "version",
            EntryKind::Library => "library",
            EntryKind::Plugin => "plugin",
            EntryKind::Bundle => "bundle",
        }
    }
}

/// One `alias = value` line from a catalog section.
///
/// `value` is normalized: plain strings stay as written, library and plugin
/// inline tables become coordinates (`group:artifact:version`), and a
/// `version.ref` that still needs a `[versions]` lookup is kept as a
/// `${alias}` marker until [`resolve`] substitutes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogEntry {
    pub kind: EntryKind,
    pub alias: String,
    pub value: String,
}

/// The four catalog sections, in file order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VersionCatalog {
    pub versions: Vec<CatalogEntry>,
    pub libraries: Vec<CatalogEntry>,
    pub plugins: Vec<CatalogEntry>,
    pub bundles: Vec<CatalogEntry>,
}

/// Parse `gradle/libs.versions.toml` text.
///
/// Unknown sections are ignored and malformed lines are skipped, so a partial
/// or broken file still yields whatever entries could be understood.
pub fn parse(text: &str) -> VersionCatalog {
    let mut catalog = VersionCatalog::default();
    let mut section: Option<EntryKind> = None;

    for line in logical_lines(text) {
        if let Some(name) = section_name(&line) {
            section = match name.as_str() {
                "versions" => Some(EntryKind::Version),
                "libraries" => Some(EntryKind::Library),
                "plugins" => Some(EntryKind::Plugin),
                "bundles" => Some(EntryKind::Bundle),
                _ => None,
            };
            continue;
        }

        let Some(kind) = section else {
            continue;
        };
        let Some((key, raw_value)) = split_key_value(&line) else {
            continue;
        };
        let alias = parse_key(key);
        if alias.is_empty() {
            continue;
        }

        let entry = CatalogEntry {
            kind,
            alias,
            value: entry_value(kind, raw_value.trim()),
        };
        match kind {
            EntryKind::Version => catalog.versions.push(entry),
            EntryKind::Library => catalog.libraries.push(entry),
            EntryKind::Plugin => catalog.plugins.push(entry),
            EntryKind::Bundle => catalog.bundles.push(entry),
        }
    }

    catalog
}

/// Flat camelCase identifier for a catalog alias.
///
/// Dots, dashes and underscores all separate segments and the segments are
/// joined in camelCase: `android-application` becomes `androidApplication`.
/// Gradle's Kotlin accessor keeps the dots (`libs.plugins.android.application`),
/// so callers prefix the section (`libs.`, `libs.plugins.`, `libs.bundles.`,
/// `libs.versions.`) when they need the exact DSL path.
pub fn accessor(alias: &str) -> String {
    let mut accessor = String::new();

    for segment in alias
        .split(|ch: char| ch == '.' || ch == '-' || ch == '_')
        .filter(|segment| !segment.is_empty())
    {
        if accessor.is_empty() {
            accessor.push_str(segment);
            continue;
        }
        let mut chars = segment.chars();
        if let Some(first) = chars.next() {
            accessor.extend(first.to_uppercase());
            accessor.push_str(chars.as_str());
        }
    }

    accessor
}

/// Library and plugin coordinates with `version.ref` markers substituted.
///
/// Versions are the lookup source rather than coordinates, and bundles are
/// groups of aliases, so neither is emitted here.
pub fn resolve(catalog: &VersionCatalog) -> Vec<(String, String)> {
    let mut resolved = Vec::new();

    for entry in catalog.libraries.iter().chain(catalog.plugins.iter()) {
        resolved.push((
            entry.alias.clone(),
            resolve_refs(&entry.value, &catalog.versions),
        ));
    }

    resolved
}

/// Entries whose accessor never appears in any of the project texts.
///
/// The check is a plain substring test over the flat accessor, so a build file
/// using `libs.androidxComposeUi` keeps `androidx-compose-ui` alive.
pub fn unused(catalog: &VersionCatalog, project_texts: &[String]) -> Vec<CatalogEntry> {
    entries(catalog)
        .filter(|entry| {
            let accessor = accessor(&entry.alias);
            !project_texts.iter().any(|text| text.contains(&accessor))
        })
        .cloned()
        .collect()
}

/// Aliases that appear in more than one section, in catalog order.
///
/// Repeated aliases inside a single section are not reported: they are a TOML
/// error rather than a cross-section naming clash.
pub fn duplicates(catalog: &VersionCatalog) -> Vec<String> {
    let mut first_seen: Vec<(String, EntryKind)> = Vec::new();
    let mut duplicated: Vec<String> = Vec::new();

    for entry in entries(catalog) {
        match first_seen.iter().find(|(alias, _)| alias == &entry.alias) {
            Some((_, kind)) if *kind != entry.kind => {
                if !duplicated.contains(&entry.alias) {
                    duplicated.push(entry.alias.clone());
                }
            }
            Some(_) => {}
            None => first_seen.push((entry.alias.clone(), entry.kind)),
        }
    }

    duplicated
}

/// Every entry across the four sections, in catalog order.
fn entries(catalog: &VersionCatalog) -> impl Iterator<Item = &CatalogEntry> {
    catalog
        .versions
        .iter()
        .chain(catalog.libraries.iter())
        .chain(catalog.plugins.iter())
        .chain(catalog.bundles.iter())
}

/// Substitute `${alias}` version markers left by [`parse`].
///
/// A marker whose alias is missing from `[versions]` is kept literally so a
/// broken reference stays visible instead of silently losing its version.
fn resolve_refs(value: &str, versions: &[CatalogEntry]) -> String {
    let mut resolved = String::new();
    let mut rest = value;

    while let Some(start) = rest.find("${") {
        resolved.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find('}') else {
            resolved.push_str(&rest[start..]);
            return resolved;
        };
        let name = &after[..end];
        match versions.iter().find(|version| version.alias == name) {
            Some(version) => resolved.push_str(&version.value),
            None => {
                resolved.push_str("${");
                resolved.push_str(name);
                resolved.push('}');
            }
        }
        rest = &after[end + 1..];
    }

    resolved.push_str(rest);
    resolved
}

/// A TOML value as far as the catalog subset needs it.
enum TomlValue {
    Str(String),
    Table(Vec<(String, TomlValue)>),
    Array(Vec<TomlValue>),
    Other(String),
}

/// Normalize a raw TOML value into the string stored on a [`CatalogEntry`].
fn entry_value(kind: EntryKind, raw: &str) -> String {
    match parse_value(raw) {
        TomlValue::Str(text) => text,
        TomlValue::Table(fields) => table_value(kind, &fields),
        TomlValue::Array(items) => array_value(&items),
        TomlValue::Other(text) => text,
    }
}

/// Turn an inline table into a coordinate (or a readable fallback).
fn table_value(kind: EntryKind, fields: &[(String, TomlValue)]) -> String {
    match kind {
        EntryKind::Version => version_constraint(fields).unwrap_or_else(|| flat_table(fields)),
        EntryKind::Library => {
            let module = field(fields, "module").map(str::to_string).or_else(|| {
                match (field(fields, "group"), field(fields, "name")) {
                    (Some(group), Some(name)) => Some(format!("{group}:{name}")),
                    _ => None,
                }
            });
            match module {
                Some(module) => coordinate(module, fields),
                None => flat_table(fields),
            }
        }
        EntryKind::Plugin => match field(fields, "id") {
            Some(id) => coordinate(id.to_string(), fields),
            None => version_reference(fields)
                .map(|reference| format!("${{{reference}}}"))
                .or_else(|| version_constraint(fields))
                .unwrap_or_else(|| flat_table(fields)),
        },
        EntryKind::Bundle => flat_table(fields),
    }
}

/// `base:version`, `base:${ref}` or just `base`.
fn coordinate(base: String, fields: &[(String, TomlValue)]) -> String {
    if let Some(version) = version_constraint(fields) {
        format!("{base}:{version}")
    } else if let Some(reference) = version_reference(fields) {
        format!("{base}:${{{reference}}}")
    } else {
        base
    }
}

/// The plain version, or the inner constraint of `version = { ... }`.
fn version_constraint(fields: &[(String, TomlValue)]) -> Option<String> {
    for name in ["version", "strictly", "require", "prefer"] {
        let Some(value) = fields
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value)
        else {
            continue;
        };
        match value {
            TomlValue::Str(text) => return Some(text.clone()),
            TomlValue::Table(inner) => {
                for inner_name in ["strictly", "require", "prefer"] {
                    if let Some(text) = field(inner, inner_name) {
                        return Some(text.to_string());
                    }
                }
            }
            _ => {}
        }
    }
    None
}

/// The alias in a `version.ref` field.
fn version_reference(fields: &[(String, TomlValue)]) -> Option<&str> {
    field(fields, "version.ref")
}

/// A string field by name.
fn field<'a>(fields: &'a [(String, TomlValue)], name: &str) -> Option<&'a str> {
    fields
        .iter()
        .find(|(key, _)| key == name)
        .and_then(|(_, value)| match value {
            TomlValue::Str(text) => Some(text.as_str()),
            _ => None,
        })
}

/// Join string array items (`[bundles]` members) with commas.
fn array_value(items: &[TomlValue]) -> String {
    items
        .iter()
        .filter_map(|item| match item {
            TomlValue::Str(text) | TomlValue::Other(text) => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Render a table that carried no field we understand.
fn flat_table(fields: &[(String, TomlValue)]) -> String {
    fields
        .iter()
        .map(|(key, value)| format!("{key} = {}", flat_value(value)))
        .collect::<Vec<_>>()
        .join(", ")
}

fn flat_value(value: &TomlValue) -> String {
    match value {
        TomlValue::Str(text) => format!("\"{text}\""),
        TomlValue::Table(fields) => format!("{{ {} }}", flat_table(fields)),
        TomlValue::Array(items) => format!(
            "[{}]",
            items
                .iter()
                .map(flat_value)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        TomlValue::Other(text) => text.clone(),
    }
}

/// Parse one TOML value from the start of `raw`.
fn parse_value(raw: &str) -> TomlValue {
    let raw = raw.trim();
    if raw.starts_with('"') || raw.starts_with('\'') {
        let quote = raw.chars().next().unwrap_or('"');
        if let Some(end) = string_end(raw, 0) {
            return TomlValue::Str(unescape(&raw[1..end], quote));
        }
    }
    if raw.starts_with('{') {
        return TomlValue::Table(parse_table(raw));
    }
    if raw.starts_with('[') {
        return TomlValue::Array(parse_array(raw));
    }
    TomlValue::Other(raw.to_string())
}

fn parse_table(raw: &str) -> Vec<(String, TomlValue)> {
    let trimmed = raw.trim();
    let inner = trimmed.strip_prefix('{').unwrap_or(trimmed);
    let inner = inner.strip_suffix('}').unwrap_or(inner);

    split_top_level(inner, ',')
        .into_iter()
        .filter_map(|part| {
            let (key, value) = split_key_value(part)?;
            Some((parse_key(key), parse_value(value)))
        })
        .collect()
}

fn parse_array(raw: &str) -> Vec<TomlValue> {
    let trimmed = raw.trim();
    let inner = trimmed.strip_prefix('[').unwrap_or(trimmed);
    let inner = inner.strip_suffix(']').unwrap_or(inner);

    split_top_level(inner, ',')
        .into_iter()
        .map(parse_value)
        .collect()
}

/// Split on `separator` while ignoring separators inside strings or brackets.
fn split_top_level(text: &str, separator: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth: i32 = 0;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut start = 0;

    for (index, ch) in text.char_indices() {
        if let Some(open) = quote {
            if open == '"' && escaped {
                escaped = false;
                continue;
            }
            if open == '"' && ch == '\\' {
                escaped = true;
                continue;
            }
            if ch == open {
                quote = None;
            }
            continue;
        }

        match ch {
            '"' | '\'' => quote = Some(ch),
            '{' | '[' => depth += 1,
            '}' | ']' => depth -= 1,
            _ if ch == separator && depth == 0 => {
                parts.push(&text[start..index]);
                start = index + ch.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);

    parts
        .into_iter()
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect()
}

/// Split `key = value` at the first `=` outside a quoted key.
fn split_key_value(line: &str) -> Option<(&str, &str)> {
    let mut quote: Option<char> = None;
    let mut escaped = false;

    for (index, ch) in line.char_indices() {
        if let Some(open) = quote {
            if open == '"' && escaped {
                escaped = false;
                continue;
            }
            if open == '"' && ch == '\\' {
                escaped = true;
                continue;
            }
            if ch == open {
                quote = None;
            }
            continue;
        }

        match ch {
            '"' | '\'' => quote = Some(ch),
            '=' => return Some((&line[..index], &line[index + 1..])),
            _ => {}
        }
    }

    None
}

/// Unquote a TOML key, keeping bare keys (`androidx-core-ktx`) as written.
fn parse_key(raw: &str) -> String {
    let key = raw.trim();
    if key.len() >= 2 {
        let first = key.chars().next().unwrap_or('"');
        if (first == '"' || first == '\'') && key.ends_with(first) {
            return unescape(&key[1..key.len() - 1], first);
        }
    }
    key.to_string()
}

/// Byte index of the closing quote for the string starting at `start`.
fn string_end(input: &str, start: usize) -> Option<usize> {
    let bytes = input.as_bytes();
    let quote = *bytes.get(start)?;
    let mut index = start + 1;

    while index < bytes.len() {
        let byte = bytes[index];
        if byte == quote {
            return Some(index);
        }
        // A backslash escapes the next byte; continuation bytes are never
        // ASCII quotes, so skipping into a multi-byte character is harmless.
        if quote == b'"' && byte == b'\\' {
            index += 2;
            continue;
        }
        index += 1;
    }

    None
}

/// Decode TOML string escapes; literal (`'...'`) strings keep raw text.
fn unescape(raw: &str, quote: char) -> String {
    if quote != '"' {
        return raw.to_string();
    }

    let chars: Vec<char> = raw.chars().collect();
    let mut text = String::new();
    let mut index = 0;

    while index < chars.len() {
        if chars[index] != '\\' || index + 1 >= chars.len() {
            text.push(chars[index]);
            index += 1;
            continue;
        }

        match chars[index + 1] {
            'n' => text.push('\n'),
            't' => text.push('\t'),
            'r' => text.push('\r'),
            '"' => text.push('"'),
            '\\' => text.push('\\'),
            'u' => {
                let end = (index + 6).min(chars.len());
                let hex: String = chars[index + 2..end].iter().collect();
                if let Ok(code) = u32::from_str_radix(&hex, 16) {
                    if let Some(ch) = char::from_u32(code) {
                        text.push(ch);
                    }
                }
                index = end;
                continue;
            }
            other => text.push(other),
        }
        index += 2;
    }

    text
}

/// Strip a `#` comment unless it sits inside a quoted string.
fn strip_comment(line: &str) -> &str {
    let mut quote: Option<char> = None;
    let mut escaped = false;

    for (index, ch) in line.char_indices() {
        if let Some(open) = quote {
            if open == '"' && escaped {
                escaped = false;
                continue;
            }
            if open == '"' && ch == '\\' {
                escaped = true;
                continue;
            }
            if ch == open {
                quote = None;
            }
            continue;
        }

        match ch {
            '"' | '\'' => quote = Some(ch),
            '#' => return &line[..index],
            _ => {}
        }
    }

    line
}

/// Net `{`/`[` depth of a line, ignoring brackets inside strings.
fn container_depth(text: &str) -> i32 {
    let mut depth = 0;
    let mut quote: Option<char> = None;
    let mut escaped = false;

    for ch in text.chars() {
        if let Some(open) = quote {
            if open == '"' && escaped {
                escaped = false;
                continue;
            }
            if open == '"' && ch == '\\' {
                escaped = true;
                continue;
            }
            if ch == open {
                quote = None;
            }
            continue;
        }

        match ch {
            '"' | '\'' => quote = Some(ch),
            '{' | '[' => depth += 1,
            '}' | ']' => depth -= 1,
            _ => {}
        }
    }

    depth
}

/// Join physical lines until inline tables and arrays are closed.
fn logical_lines(text: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();

    for raw in text.lines() {
        let piece = strip_comment(raw).trim();
        if current.is_empty() && piece.is_empty() {
            continue;
        }
        if !current.is_empty() {
            current.push(' ');
        }
        current.push_str(piece);

        if container_depth(&current) <= 0 {
            lines.push(std::mem::take(&mut current));
        }
    }

    if !current.is_empty() {
        lines.push(current);
    }

    lines
}

/// The section name of a `[section]` header line.
fn section_name(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if !trimmed.starts_with('[') || !trimmed.ends_with(']') || trimmed.contains('=') {
        return None;
    }
    Some(parse_key(&trimmed[1..trimmed.len() - 1]))
}

#[cfg(test)]
mod tests {
    use super::*;

    // A realistic catalog: versions referenced by libraries and plugins, a
    // version constraint table, an unresolved ref, an orphan version, a
    // legacy group/name library and a quoted key.
    const SAMPLE: &str = r#"
# Demo Android app catalog.
[versions]
agp = "8.2.1"
kotlin = "1.9.22"
compose-bom = "2024.02.00"
retrofit = { strictly = "2.9.0" }
orphan = "0.1.0"

[libraries]
androidx-core = { module = "androidx.core:core", version.ref = "core" }
androidx-compose-ui = { module = "androidx.compose.ui:ui", version.ref = "compose-bom" }
retrofit = { module = "com.squareup.retrofit2:retrofit", version.ref = "retrofit" }
okhttp = "com.squareup.okhttp3:okhttp:4.12.0"
legacy = { group = "com.example", name = "legacy", version = "1.0.0" }
"quoted-key" = "com.example:quoted:1.0"

[plugins]
android-application = { id = "com.android.application", version.ref = "agp" }
kotlin-android = { id = "org.jetbrains.kotlin.android", version.ref = "kotlin" }

[bundles]
compose = ["androidx-compose-ui", "androidx-core"]
"#;

    #[test]
    fn parses_every_catalog_section() {
        let catalog = parse(SAMPLE);

        assert_eq!(catalog.versions.len(), 5);
        assert_eq!(catalog.libraries.len(), 6);
        assert_eq!(catalog.plugins.len(), 2);
        assert_eq!(catalog.bundles.len(), 1);

        assert_eq!(catalog.versions[0].kind, EntryKind::Version);
        assert_eq!(catalog.versions[0].alias, "agp");
        assert_eq!(catalog.versions[0].value, "8.2.1");
        assert_eq!(catalog.libraries[3].alias, "okhttp");
        assert_eq!(
            catalog.libraries[3].value,
            "com.squareup.okhttp3:okhttp:4.12.0"
        );
        assert_eq!(catalog.libraries[5].alias, "quoted-key");
    }

    #[test]
    fn parses_inline_table_libraries_and_plugins() {
        let catalog = parse(SAMPLE);
        let entry = |alias: &str| {
            catalog
                .libraries
                .iter()
                .chain(catalog.plugins.iter())
                .find(|entry| entry.alias == alias)
                .unwrap()
                .value
                .clone()
        };

        assert_eq!(
            entry("androidx-compose-ui"),
            "androidx.compose.ui:ui:${compose-bom}"
        );
        assert_eq!(entry("legacy"), "com.example:legacy:1.0.0");
        assert_eq!(
            entry("android-application"),
            "com.android.application:${agp}"
        );
    }

    #[test]
    fn version_constraint_tables_take_the_constraint() {
        let catalog = parse(SAMPLE);
        let retrofit = catalog
            .versions
            .iter()
            .find(|entry| entry.alias == "retrofit")
            .unwrap();

        assert_eq!(retrofit.value, "2.9.0");
    }

    #[test]
    fn resolve_substitutes_version_refs() {
        let catalog = parse(SAMPLE);
        let resolved = resolve(&catalog);
        let find = |alias: &str| {
            resolved
                .iter()
                .find(|(name, _)| name == alias)
                .map(|(_, value)| value.as_str())
        };

        assert_eq!(
            find("androidx-compose-ui"),
            Some("androidx.compose.ui:ui:2024.02.00")
        );
        assert_eq!(
            find("retrofit"),
            Some("com.squareup.retrofit2:retrofit:2.9.0")
        );
        assert_eq!(find("android-application"), Some("com.android.application:8.2.1"));
        // No `core` version exists, so the marker is kept literally.
        assert_eq!(find("androidx-core"), Some("androidx.core:core:${core}"));
        assert_eq!(resolved.len(), catalog.libraries.len() + catalog.plugins.len());
    }

    #[test]
    fn accessors_fold_separators_into_camel_case() {
        assert_eq!(accessor("android-application"), "androidApplication");
        assert_eq!(accessor("androidx-compose-bom"), "androidxComposeBom");
        assert_eq!(accessor("core_ktx"), "coreKtx");
        assert_eq!(accessor("libs.versions.agp"), "libsVersionsAgp");
        assert_eq!(accessor(""), "");
    }

    #[test]
    fn unused_entries_have_no_accessor_in_project_text() {
        let catalog = parse(SAMPLE);
        let texts = vec![
            "implementation(libs.androidxComposeUi)".to_string(),
            "plugins { id(\"com.android.application\") alias(libs.androidApplication) }"
                .to_string(),
        ];

        let unused = unused(&catalog, &texts);
        let aliases: Vec<&str> = unused.iter().map(|entry| entry.alias.as_str()).collect();

        assert!(!aliases.contains(&"androidx-compose-ui"));
        assert!(!aliases.contains(&"android-application"));
        assert!(aliases.contains(&"okhttp"));
        assert!(aliases.contains(&"kotlin"));
        assert!(aliases.contains(&"compose"));
    }

    #[test]
    fn duplicates_lists_aliases_shared_between_sections() {
        let catalog = parse(
            "[versions]\n\
             kotlin = \"1.9.0\"\n\
             [libraries]\n\
             kotlin = \"org.jetbrains.kotlin:kotlin-stdlib:1.9.0\"\n\
             [plugins]\n\
             kotlin = { id = \"org.jetbrains.kotlin.jvm\", version.ref = \"kotlin\" }\n\
             [bundles]\n\
             kotlin = [\"kotlin\"]\n",
        );

        assert_eq!(duplicates(&catalog), vec!["kotlin".to_string()]);

        let same_section = parse("[libraries]\na = \"x\"\na = \"y\"\n");
        assert!(duplicates(&same_section).is_empty());
    }

    #[test]
    fn empty_input_produces_an_empty_catalog() {
        let catalog = parse("");

        assert!(catalog.versions.is_empty());
        assert!(catalog.libraries.is_empty());
        assert!(catalog.plugins.is_empty());
        assert!(catalog.bundles.is_empty());
        assert!(resolve(&catalog).is_empty());
        assert!(unused(&catalog, &["libs.foo".to_string()]).is_empty());
        assert!(duplicates(&catalog).is_empty());
    }

    #[test]
    fn comments_are_stripped_but_not_inside_strings() {
        let catalog = parse("[versions]\n# comment\nfoo = \"1.0\" # trailing\nbar = \"a#b\"\n");

        assert_eq!(catalog.versions.len(), 2);
        assert_eq!(catalog.versions[0].value, "1.0");
        assert_eq!(catalog.versions[1].value, "a#b");
    }

    #[test]
    fn quoted_keys_may_contain_dashes_and_dots() {
        let catalog = parse(
            "[libraries]\n\
             \"androidx-compose-ui\" = \"androidx.compose.ui:ui:1.0\"\n\
             'legacy-sdk' = \"com.example:legacy:2.0\"\n",
        );

        assert_eq!(catalog.libraries[0].alias, "androidx-compose-ui");
        assert_eq!(catalog.libraries[1].alias, "legacy-sdk");
    }

    #[test]
    fn inline_tables_may_span_lines() {
        let catalog = parse(
            "[libraries]\n\
             foo = { module = \"com.example:foo\",\n\
               version.ref = \"foo\" }\n\
             [versions]\n\
             foo = \"1.2\"\n",
        );

        assert_eq!(catalog.libraries.len(), 1);
        assert_eq!(catalog.libraries[0].value, "com.example:foo:${foo}");
        assert_eq!(
            resolve(&catalog),
            vec![("foo".to_string(), "com.example:foo:1.2".to_string())]
        );
    }

    #[test]
    fn bundles_keep_their_member_aliases() {
        let catalog = parse("[bundles]\ncompose = [\"ui\", \"material3\"]\n");

        assert_eq!(catalog.bundles.len(), 1);
        assert_eq!(catalog.bundles[0].value, "ui, material3");
    }

    #[test]
    fn entry_kinds_have_stable_names() {
        assert_eq!(EntryKind::Version.as_str(), "version");
        assert_eq!(EntryKind::Library.as_str(), "library");
        assert_eq!(EntryKind::Plugin.as_str(), "plugin");
        assert_eq!(EntryKind::Bundle.as_str(), "bundle");
    }

    #[test]
    fn strings_support_both_quotes_and_escapes() {
        let catalog = parse("[versions]\nliteral = '1.0'\nescaped = \"2.\\\"0\\\"\"\n");

        assert_eq!(catalog.versions[0].value, "1.0");
        assert_eq!(catalog.versions[1].value, "2.\"0\"");
    }
}
