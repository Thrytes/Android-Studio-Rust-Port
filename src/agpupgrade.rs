//! AGP Upgrade Assistant (parity item RS-086).
//!
//! Finds the Android Gradle Plugin version a project declares and plans the
//! line edits that move it to a newer release.
//!
//! AGP shows up in several shapes: a Maven coordinate in `build.gradle`, a
//! plugin id with a `version` in `build.gradle.kts`, or a catalog alias in
//! `libs.versions.toml`. One parser recognises all of them, and the planner
//! rewrites only the version token so the surrounding declaration stays
//! byte-for-byte intact.
//!
//! Versions compare numerically on major/minor/patch; a pre-release
//! (`8.2.0-alpha01`) sorts before the release with the same numbers.

use std::cmp::Ordering;

/// One AGP version. `raw` keeps the text as written so an edit can echo the
/// user's spelling (`8.2` stays `8.2`, not `8.2.0`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgpVersion {
    pub raw: String,
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

/// One line replacement, addressed by file and 1-based line number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub path: String,
    pub line: usize,
    pub before: String,
    pub after: String,
}

/// Parse a version or a declaration that contains one.
///
/// Accepts plain versions (`8.2`, `8.2.0`, `8.2.0-alpha01`) and extracts the
/// version from Maven coordinates, plugin declarations and catalog aliases.
pub fn parse_version(text: &str) -> Option<AgpVersion> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }

    // A declaration line first: the AGP-specific span ignores a second version
    // on the same line (a Kotlin plugin, say) that would otherwise win.
    if let Some((_, _, version)) = agp_span(text) {
        return Some(version);
    }

    // Plain version text, quoted or not.
    if let Some(version) = parse_token(text) {
        return Some(version);
    }

    // Unknown shape: take the last version-looking token.
    last_version_token(text)
}

/// Compare two versions by precedence.
///
/// Numbers decide first; for equal numbers a pre-release sorts before the
/// release, so `8.2.0-alpha01 < 8.2.0`.
pub fn compare(a: &AgpVersion, b: &AgpVersion) -> Ordering {
    a.major
        .cmp(&b.major)
        .then(a.minor.cmp(&b.minor))
        .then(a.patch.cmp(&b.patch))
        .then_with(|| match (prerelease(a), prerelease(b)) {
            (None, None) => Ordering::Equal,
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (Some(a_pre), Some(b_pre)) => compare_prerelease(a_pre, b_pre),
        })
}

/// True when `current` is older than `latest`.
pub fn is_outdated(current: &AgpVersion, latest: &AgpVersion) -> bool {
    compare(current, latest) == Ordering::Less
}

/// Versions an upgrade may target: only candidates newer than `current`,
/// sorted oldest to newest so the assistant can list them in order.
pub fn selectable(current: &AgpVersion, candidates: &[AgpVersion]) -> Vec<AgpVersion> {
    let mut newer: Vec<AgpVersion> = candidates
        .iter()
        .filter(|candidate| is_outdated(current, candidate))
        .cloned()
        .collect();
    newer.sort_by(compare);
    newer
}

/// First file/line that declares the AGP version, in the order given.
///
/// The tuple is `(path, 1-based line, version)`. Commented-out declarations
/// are skipped: they do not configure the build.
pub fn current(files: &[(String, &str)]) -> Option<(String, usize, AgpVersion)> {
    for (path, text) in files {
        for (index, line) in text.lines().enumerate() {
            if is_comment(line) {
                continue;
            }
            if let Some((_, _, version)) = agp_span(line) {
                return Some((path.clone(), index + 1, version));
            }
        }
    }
    None
}

/// Plan the edits that move every outdated AGP declaration to `latest`.
///
/// Each edit replaces a whole line (`before` -> `after`); only the version
/// token changes, and current declarations produce no edit at all.
pub fn upgrade_plan(files: &[(String, &str)], latest: &AgpVersion) -> Vec<Edit> {
    let mut edits = Vec::new();
    for (path, text) in files {
        for (index, line) in text.lines().enumerate() {
            if is_comment(line) {
                continue;
            }
            let spans = agp_spans(line);
            if spans.is_empty() {
                continue;
            }
            let mut after = line.to_string();
            let mut changed = false;
            // Right to left so replacing one span cannot shift the offsets of
            // the spans still waiting.
            for (start, end, version) in spans.iter().rev() {
                if is_outdated(version, latest) {
                    after.replace_range(*start..*end, &latest.raw);
                    changed = true;
                }
            }
            if changed {
                edits.push(Edit {
                    path: path.clone(),
                    line: index + 1,
                    before: line.to_string(),
                    after,
                });
            }
        }
    }
    edits
}

/// Plan edits the user selected, in plan order.
///
/// `selection` holds 0-based plan indices. Duplicates and indices past the end
/// are ignored, so a stale checkbox list can never panic or reorder the plan.
pub fn selected_edits(plan: &[Edit], selection: &[usize]) -> Vec<Edit> {
    plan.iter()
        .enumerate()
        .filter(|(index, _)| selection.contains(index))
        .map(|(_, edit)| edit.clone())
        .collect()
}

/// Apply edits to file texts and return the changed `(path, text)` pairs.
///
/// An edit is applied only when its planned `before` line is still present at
/// `line`; a file that moved on is left alone and `verify_after` reports the
/// edit as missing. Files without an edit keep their original text and are not
/// returned. Line endings and a missing final newline are preserved.
pub fn apply_edits(plan: &[Edit], files: &[(String, String)]) -> Vec<(String, String)> {
    let mut applied: Vec<(String, String)> = Vec::new();
    for edit in plan {
        let text = applied
            .iter()
            .find(|(path, _)| path == &edit.path)
            .map(|(_, text)| text.clone())
            .or_else(|| {
                files
                    .iter()
                    .find(|(path, _)| path == &edit.path)
                    .map(|(_, text)| text.clone())
            });
        let Some(text) = text else { continue };
        let Some(updated) = replace_line(&text, edit.line, &edit.before, &edit.after) else {
            continue;
        };
        match applied.iter_mut().find(|(path, _)| path == &edit.path) {
            Some((_, slot)) => *slot = updated,
            None => applied.push((edit.path.clone(), updated)),
        }
    }
    applied
}

/// Replace one 1-based line when its content is exactly `before`.
fn replace_line(text: &str, line: usize, before: &str, after: &str) -> Option<String> {
    if line == 0 {
        return None;
    }
    let mut result = String::with_capacity(text.len());
    let mut replaced = false;
    for (index, chunk) in text.split_inclusive('\n').enumerate() {
        if index + 1 != line {
            result.push_str(chunk);
            continue;
        }
        let content = chunk.strip_suffix('\n').unwrap_or(chunk);
        let (body, ending) = match content.strip_suffix('\r') {
            Some(body) => (body, "\r\n"),
            None => (content, if chunk.ends_with('\n') { "\n" } else { "" }),
        };
        if body != before {
            return None;
        }
        result.push_str(after);
        result.push_str(ending);
        replaced = true;
    }
    if replaced {
        Some(result)
    } else {
        None
    }
}

/// Human note for moving from one AGP version to another.
pub fn compatibility_note(from: &AgpVersion, to: &AgpVersion) -> String {
    match compare(from, to) {
        Ordering::Equal => format!("AGP {} is already current.", from.raw),
        Ordering::Less => format!(
            "AGP {} -> {}: bump the Gradle wrapper and re-sync the project.",
            from.raw, to.raw
        ),
        // The project is ahead of the assistant's known release: nothing to
        // upgrade, and "bump the wrapper" would point the wrong way.
        Ordering::Greater => format!(
            "AGP {} is newer than the assistant's known {}; no upgrade is needed.",
            from.raw, to.raw
        ),
    }
}

/// Ordered migration steps for moving a project between AGP versions.
///
/// The order is the one the upgrade assistant applies: the wrapper must
/// support the new AGP before anything else runs, flags and dropped plugins
/// are adjusted next, and a final re-sync proves the result.
pub fn migration_steps(from: &AgpVersion, to: &AgpVersion) -> Vec<String> {
    vec![
        format!(
            "Bump the Gradle wrapper to a version supported by AGP {} (from {}).",
            to.raw, from.raw
        ),
        format!(
            "Update gradle.properties flags for AGP {} (android.useAndroidX=true, android.nonTransitiveRClass=true).",
            to.raw
        ),
        format!(
            "Remove plugins AGP {} no longer supports (com.android.feature, com.android.instantapp).",
            to.raw
        ),
        format!(
            "Re-sync the project and run a clean build with AGP {}.",
            to.raw
        ),
    ]
}

/// Check every planned edit against the text that was actually applied.
///
/// `applied_texts` holds `(path, full file text)` pairs after the user
/// accepted the edits. One result line per edit: `ok <path>` when the
/// expected line is present at its planned position, otherwise
/// `missing edit at <path>:<line>`.
pub fn verify_after(plan: &[Edit], applied_texts: &[(String, String)]) -> Vec<String> {
    plan.iter()
        .map(|edit| {
            let line = applied_texts
                .iter()
                .find(|(path, _)| path == &edit.path)
                .and_then(|(_, text)| text.lines().nth(edit.line.saturating_sub(1)));
            if line == Some(edit.after.as_str()) {
                format!("ok {}", edit.path)
            } else {
                format!("missing edit at {}:{}", edit.path, edit.line)
            }
        })
        .collect()
}

/// One-line result for a verification run, e.g. `3 edit(s) verified, 1 failed`.
pub fn summary(verified: &[String]) -> String {
    let ok = verified
        .iter()
        .filter(|entry| entry.starts_with("ok "))
        .count();
    let failed = verified.len() - ok;
    format!("{} edit(s) verified, {} failed", ok, failed)
}

/// Re-sync verdict for the text after an upgrade was applied.
///
/// Empty of outdated declarations means the project can be re-synced; any
/// leftover names how many declarations still need attention first.
pub fn resync_state(files: &[(String, &str)], latest: &AgpVersion) -> String {
    let remaining = upgrade_plan(files, latest);
    if !remaining.is_empty() {
        return format!(
            "{} AGP declaration(s) still outdated; fix them before re-syncing.",
            remaining.len()
        );
    }

    // Nothing is outdated, but a declaration newer than `latest` is not
    // "latest applied everywhere" either - the project is simply ahead of
    // what this offline assistant knows.
    let declared = declared_versions(files);
    if declared.is_empty() {
        return "No AGP declaration found; nothing to re-sync for the upgrade assistant."
            .to_string();
    }
    match declared.iter().max_by(|a, b| compare(a, b)) {
        Some(newest) if compare(newest, latest) == Ordering::Greater => format!(
            "AGP {} is newer than the assistant's known {}; check the Gradle wrapper and re-sync the project.",
            newest.raw, latest.raw
        ),
        _ => format!("AGP {} is applied everywhere; re-sync the project.", latest.raw),
    }
}

/// Every AGP version declared in the given files, comments excluded.
fn declared_versions(files: &[(String, &str)]) -> Vec<AgpVersion> {
    let mut versions = Vec::new();
    for (_, text) in files {
        for line in text.lines() {
            if is_comment(line) {
                continue;
            }
            versions.extend(agp_spans(line).into_iter().map(|(_, _, version)| version));
        }
    }
    versions
}

/// Newest AGP release this module knows about.
pub fn latest_known() -> AgpVersion {
    // Kept as a version string so the constant reads like the release name AGP
    // publishes; the literal is controlled here, so parsing cannot fail.
    parse_version("8.7.0").expect("8.7.0 is a valid AGP version")
}

/// The AGP coordinate whose version sits after the last colon.
const COORDINATE: &str = "com.android.tools.build";

/// Every Android plugin id starts with this.
const PLUGIN_PREFIX: &str = "com.android.";

/// Byte span and value of the first AGP version declaration on `line`.
fn agp_span(line: &str) -> Option<(usize, usize, AgpVersion)> {
    // build.gradle: classpath 'com.android.tools.build:gradle:8.2.0'
    if let Some(at) = line.find(COORDINATE) {
        let rest = &line[at + COORDINATE.len()..];
        if let Some(offset) = rest.find(":gradle:") {
            let after = at + COORDINATE.len() + offset + ":gradle:".len();
            if let Some(span) = version_span_after(line, after) {
                return Some(span);
            }
        }
    }

    // build.gradle / build.gradle.kts plugin blocks:
    // id("com.android.application") version "8.2.0"
    if let Some(at) = line.find(PLUGIN_PREFIX) {
        let rest = &line[at..];
        if let Some(offset) = rest.find("version") {
            let after = at + offset + "version".len();
            if let Some(span) = version_span_after(line, after) {
                return Some(span);
            }
        }
    }

    // libs.versions.toml / gradle.properties: agp = "8.2.0"
    if let Some(eq) = line.find('=') {
        let key = line[..eq].trim();
        // A section header may share the line: "[versions] agp = ...".
        let key = key.split_whitespace().last().unwrap_or(key);
        if is_agp_key(key) {
            if let Some(span) = version_span_after(line, eq + 1) {
                return Some(span);
            }
        }
    }

    None
}

/// All AGP version spans on a line, left to right.
fn agp_spans(line: &str) -> Vec<(usize, usize, AgpVersion)> {
    let mut spans = Vec::new();
    let mut offset = 0;
    while offset < line.len() {
        match agp_span(&line[offset..]) {
            Some((start, end, version)) => {
                spans.push((offset + start, offset + end, version));
                offset += end;
            }
            None => break,
        }
    }
    spans
}

/// Byte span and value of the first version token at or after `from`.
fn version_span_after(line: &str, from: usize) -> Option<(usize, usize, AgpVersion)> {
    let bytes = line.as_bytes();
    let mut start = from;

    // Only separators and quotes may sit between a declaration keyword and
    // its version; a letter means the version is not here.
    while start < bytes.len() {
        let byte = bytes[start];
        if byte.is_ascii_digit() {
            break;
        }
        if byte.is_ascii_whitespace()
            || matches!(
                byte,
                b'"' | b'\'' | b'=' | b':' | b'(' | b')' | b'[' | b']' | b','
            )
        {
            start += 1;
        } else {
            return None;
        }
    }
    if start >= bytes.len() {
        return None;
    }
    // A digit glued to an identifier (`v8`, `abi34`) is not a version start.
    if start > 0
        && (bytes[start - 1].is_ascii_alphanumeric()
            || matches!(bytes[start - 1], b'.' | b'-' | b'+'))
    {
        return None;
    }

    let mut end = start;
    while end < bytes.len() {
        let byte = bytes[end];
        if byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'+') {
            end += 1;
        } else {
            break;
        }
    }
    // Stray trailing punctuation (`8.2.0.`, `8.2.0-`) is not part of the version.
    while end > start && matches!(bytes[end - 1], b'.' | b'-' | b'+') {
        end -= 1;
    }

    let version = parse_token(&line[start..end])?;
    Some((start, end, version))
}

/// True when the text before an `=` names the AGP version.
fn is_agp_key(key: &str) -> bool {
    let key = key.trim_matches(|ch: char| ch == '"' || ch == '\'');
    let normalized: String = key
        .chars()
        .filter(|ch| !matches!(ch, '-' | '_' | '.' | ' '))
        .flat_map(char::to_lowercase)
        .collect();
    normalized == "agp"
        || normalized == "agpversion"
        || normalized.ends_with("agpversion")
        || normalized.contains("androidgradleplugin")
}

/// Parse one version token, keeping its original spelling in `raw`.
fn parse_token(token: &str) -> Option<AgpVersion> {
    let token = token.trim_matches(|ch: char| {
        !(ch.is_ascii_alphanumeric() || ch == '.' || ch == '-' || ch == '+')
    });
    if token.is_empty() {
        return None;
    }
    let raw = token.to_string();

    // Build metadata never affects ordering, so it is dropped before parsing.
    let core_and_pre = token.split('+').next().unwrap_or(token);
    let core = match core_and_pre.split_once('-') {
        Some((core, pre)) => {
            // A bare '-' or a suffix with characters Gradle never emits is not
            // a version; rejecting it keeps stray text from parsing.
            if pre.is_empty()
                || !pre
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == '.' || ch == '-')
            {
                return None;
            }
            core
        }
        None => core_and_pre,
    };

    let mut parts = core.split('.');
    // At least major.minor: a lone number is far more likely to be a build
    // setting (`compileSdk 34`) than an AGP version when extracting from text.
    let major = parse_number(parts.next()?)?;
    let minor = parse_number(parts.next()?)?;
    let patch = match parts.next() {
        Some(part) => parse_number(part)?,
        None => 0,
    };
    // AGP versions have three numbers at most; a fourth means this token is
    // something else (a date, a dotted identifier).
    if parts.next().is_some() {
        return None;
    }

    Some(AgpVersion {
        raw,
        major,
        minor,
        patch,
    })
}

/// Parse an unsigned dotted component. Only ASCII digits are accepted, so
/// signed forms like `+1` stay invalid.
fn parse_number(text: &str) -> Option<u32> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// Last version-looking token in arbitrary text.
fn last_version_token(text: &str) -> Option<AgpVersion> {
    let mut found = None;
    let mut start = None;
    for (index, ch) in text.char_indices() {
        if is_token_char(ch) {
            start.get_or_insert(index);
        } else if let Some(from) = start.take() {
            if let Some(version) = parse_token(&text[from..index]) {
                found = Some(version);
            }
        }
    }
    if let Some(from) = start {
        if let Some(version) = parse_token(&text[from..]) {
            found = Some(version);
        }
    }
    found
}

/// Characters that can occur inside a version token.
fn is_token_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '.' || ch == '-' || ch == '+'
}

/// Pre-release suffix of a version, without build metadata.
fn prerelease(version: &AgpVersion) -> Option<&str> {
    let without_metadata = version.raw.split('+').next().unwrap_or(&version.raw);
    without_metadata
        .split_once('-')
        .map(|(_, pre)| pre)
        .filter(|pre| !pre.is_empty())
}

/// Semver precedence for two pre-release suffixes.
fn compare_prerelease(a: &str, b: &str) -> Ordering {
    let mut a_parts = a.split('.');
    let mut b_parts = b.split('.');
    loop {
        match (a_parts.next(), b_parts.next()) {
            (None, None) => return Ordering::Equal,
            // A shorter identifier list sorts first when it is a prefix.
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(a), Some(b)) => {
                let ordering = match (numeric_identifier(a), numeric_identifier(b)) {
                    // Numeric identifiers compare as numbers and sort before
                    // alphanumeric ones, which compare lexically.
                    (Some(a), Some(b)) => a.cmp(&b),
                    (Some(_), None) => Ordering::Less,
                    (None, Some(_)) => Ordering::Greater,
                    (None, None) => a.cmp(b),
                };
                if ordering != Ordering::Equal {
                    return ordering;
                }
            }
        }
    }
}

/// Numeric pre-release identifiers are compared as numbers, not as text.
fn numeric_identifier(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// A line whose code is commented out does not configure the build.
fn is_comment(line: &str) -> bool {
    let trimmed = line.trim_start();
    trimmed.starts_with("//") || trimmed.starts_with('#')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(text: &str) -> AgpVersion {
        parse_version(text).unwrap()
    }

    fn file<'a>(path: &str, text: &'a str) -> (String, &'a str) {
        (path.to_string(), text)
    }

    #[test]
    fn parses_plain_versions_and_keeps_raw() {
        let parsed = version("8.2.0");
        assert_eq!((parsed.major, parsed.minor, parsed.patch), (8, 2, 0));
        assert_eq!(parsed.raw, "8.2.0");

        let parsed = version("8.2");
        assert_eq!((parsed.major, parsed.minor, parsed.patch), (8, 2, 0));
        assert_eq!(parsed.raw, "8.2");

        let parsed = version("8.2.0-alpha01");
        assert_eq!((parsed.major, parsed.minor, parsed.patch), (8, 2, 0));
        assert_eq!(parsed.raw, "8.2.0-alpha01");
    }

    #[test]
    fn parses_full_maven_coordinate() {
        let parsed = version("com.android.tools.build:gradle:8.2.0");
        assert_eq!(parsed.raw, "8.2.0");
        assert_eq!((parsed.major, parsed.minor, parsed.patch), (8, 2, 0));
    }

    #[test]
    fn parses_kts_and_groovy_plugin_declarations() {
        for line in [
            "com.android.application version \"8.2.0\"",
            "id(\"com.android.application\") version \"8.2.0\"",
        ] {
            assert_eq!(version(line).raw, "8.2.0", "{line}");
        }
        for line in [
            "id 'com.android.application' version '8.2.0'",
            "classpath 'com.android.tools.build:gradle:8.2.0'",
        ] {
            assert_eq!(version(line).raw, "8.2.0", "{line}");
        }
    }

    #[test]
    fn parses_catalog_alias() {
        assert_eq!(version("agp = \"8.2.0\"").raw, "8.2.0");
    }

    #[test]
    fn compares_numeric_components_then_prerelease() {
        assert_eq!(compare(&version("8.2"), &version("8.2.0")), Ordering::Equal);
        assert_eq!(
            compare(&version("8.2.0"), &version("8.10.0")),
            Ordering::Less
        );
        assert_eq!(
            compare(&version("9.0.0"), &version("8.9.9")),
            Ordering::Greater
        );
        // A pre-release is older than the release with the same numbers.
        assert_eq!(
            compare(&version("8.2.0-alpha01"), &version("8.2.0")),
            Ordering::Less
        );
        assert_eq!(
            compare(&version("8.2.0"), &version("8.2.0-alpha01")),
            Ordering::Greater
        );
    }

    #[test]
    fn detects_outdated_versions() {
        assert!(is_outdated(&version("8.2.0"), &version("8.7.0")));
        assert!(!is_outdated(&version("8.7.0"), &version("8.7.0")));
        assert!(!is_outdated(&version("8.8.0"), &version("8.7.0")));
    }

    #[test]
    fn current_finds_the_first_declaring_line() {
        let files = [
            file(
                "build.gradle.kts",
                "plugins {\n    id(\"com.android.application\") version \"8.2.0\"\n}\n",
            ),
            file("libs.versions.toml", "[versions]\nagp = \"8.4.0\"\n"),
        ];
        let (path, line, parsed) = current(&files).unwrap();
        assert_eq!(path, "build.gradle.kts");
        assert_eq!(line, 2);
        assert_eq!(parsed.raw, "8.2.0");
    }

    #[test]
    fn current_is_none_without_agp() {
        let files = [file("settings.gradle", "rootProject.name = 'demo'\n")];
        assert!(current(&files).is_none());
    }

    #[test]
    fn plan_rewrites_only_outdated_declarations() {
        let files = [
            file(
                "build.gradle",
                "buildscript {\n    dependencies {\n        classpath 'com.android.tools.build:gradle:8.2.0'\n    }\n}\n",
            ),
            file("libs.versions.toml", "[versions]\nagp = \"8.7.0\"\n"),
        ];
        let edits = upgrade_plan(&files, &version("8.7.0"));
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].path, "build.gradle");
        assert_eq!(edits[0].line, 3);
        assert_eq!(
            edits[0].before,
            "        classpath 'com.android.tools.build:gradle:8.2.0'"
        );
        assert_eq!(
            edits[0].after,
            "        classpath 'com.android.tools.build:gradle:8.7.0'"
        );
    }

    #[test]
    fn plan_is_empty_without_agp() {
        let files = [file("settings.gradle", "rootProject.name = 'demo'\n")];
        assert!(upgrade_plan(&files, &latest_known()).is_empty());
    }

    #[test]
    fn compatibility_note_explains_the_transition() {
        let from = version("8.2.0");
        let to = version("8.4.0");
        assert_eq!(
            compatibility_note(&from, &to),
            "AGP 8.2.0 -> 8.4.0: bump the Gradle wrapper and re-sync the project."
        );
        assert_eq!(
            compatibility_note(&from, &from),
            "AGP 8.2.0 is already current."
        );
        assert_eq!(
            compatibility_note(&version("9.3.1"), &from),
            "AGP 9.3.1 is newer than the assistant's known 8.2.0; no upgrade is needed."
        );
    }

    #[test]
    fn resync_state_does_not_claim_a_newer_project_is_upgraded() {
        let latest = version("8.7.0");
        let files = [file(
            "build.gradle",
            "classpath 'com.android.tools.build:gradle:9.3.1'\n",
        )];
        let state = resync_state(&files, &latest);
        assert!(state.contains("9.3.1"), "{state}");
        assert!(state.contains("newer"), "{state}");
        assert!(!state.contains("applied everywhere"), "{state}");
    }

    #[test]
    fn resync_state_reports_a_missing_declaration() {
        let latest = version("8.7.0");
        let files = [file("settings.gradle", "rootProject.name = 'demo'\n")];
        assert_eq!(
            resync_state(&files, &latest),
            "No AGP declaration found; nothing to re-sync for the upgrade assistant."
        );
    }

    #[test]
    fn selectable_keeps_only_newer_versions_in_order() {
        let current = version("8.2.0");
        let candidates = [
            version("8.7.0"),
            version("8.1.0"),
            version("8.4.0"),
            version("8.2.0"),
            version("9.0.0-alpha01"),
        ];
        let picked = selectable(&current, &candidates);
        let raws: Vec<&str> = picked
            .iter()
            .map(|candidate| candidate.raw.as_str())
            .collect();
        assert_eq!(raws, ["8.4.0", "8.7.0", "9.0.0-alpha01"]);
    }

    #[test]
    fn migration_steps_are_ordered() {
        let steps = migration_steps(&version("8.2.0"), &version("8.7.0"));
        assert_eq!(steps.len(), 4);
        assert!(steps[0].contains("wrapper"), "{}", steps[0]);
        assert!(steps[1].contains("gradle.properties"), "{}", steps[1]);
        assert!(steps[2].contains("Remove plugins"), "{}", steps[2]);
        assert!(steps[3].contains("Re-sync"), "{}", steps[3]);
        for step in &steps {
            assert!(step.contains("8.7.0"), "{step}");
        }
    }

    #[test]
    fn verify_after_reports_applied_and_missing_edits() {
        let plan = vec![
            Edit {
                path: "build.gradle".to_string(),
                line: 3,
                before: "        classpath 'com.android.tools.build:gradle:8.2.0'".to_string(),
                after: "        classpath 'com.android.tools.build:gradle:8.7.0'".to_string(),
            },
            Edit {
                path: "libs.versions.toml".to_string(),
                line: 2,
                before: "agp = \"8.2.0\"".to_string(),
                after: "agp = \"8.7.0\"".to_string(),
            },
            Edit {
                path: "settings.gradle".to_string(),
                line: 1,
                before: "pluginManagement {}".to_string(),
                after: "pluginManagement { repositories { google() } }".to_string(),
            },
        ];
        let applied = [
            (
                "build.gradle".to_string(),
                "buildscript {\n    dependencies {\n        classpath 'com.android.tools.build:gradle:8.7.0'\n    }\n}\n".to_string(),
            ),
            (
                "libs.versions.toml".to_string(),
                "[versions]\nagp = \"8.2.0\"\n".to_string(),
            ),
        ];
        assert_eq!(
            verify_after(&plan, &applied),
            [
                "ok build.gradle",
                "missing edit at libs.versions.toml:2",
                "missing edit at settings.gradle:1",
            ]
        );
    }

    #[test]
    fn summary_counts_verified_and_failed() {
        let entries = [
            "ok build.gradle".to_string(),
            "ok libs.versions.toml".to_string(),
            "ok settings.gradle".to_string(),
            "missing edit at gradle.properties:4".to_string(),
        ];
        assert_eq!(summary(&entries), "3 edit(s) verified, 1 failed");
        assert_eq!(summary(&[]), "0 edit(s) verified, 0 failed");
    }

    /// Replace the texts that `applied` changed, keeping every other file.
    fn merged(files: &[(String, String)], applied: &[(String, String)]) -> Vec<(String, String)> {
        files
            .iter()
            .map(|(path, text)| {
                let text = applied
                    .iter()
                    .find(|(changed, _)| changed == path)
                    .map(|(_, text)| text.clone())
                    .unwrap_or_else(|| text.clone());
                (path.clone(), text)
            })
            .collect()
    }

    fn borrowed(files: &[(String, String)]) -> Vec<(String, &str)> {
        files
            .iter()
            .map(|(path, text)| (path.clone(), text.as_str()))
            .collect()
    }

    #[test]
    fn selection_keeps_plan_order_and_ignores_bad_indices() {
        let files = [
            file(
                "build.gradle",
                "classpath 'com.android.tools.build:gradle:8.2.0'\n",
            ),
            file("libs.versions.toml", "[versions]\nagp = \"8.4.0\"\n"),
            file(
                "settings.gradle",
                "id(\"com.android.application\") version \"8.1.0\"\n",
            ),
        ];
        let plan = upgrade_plan(&files, &version("8.7.0"));
        assert_eq!(plan.len(), 3);

        let picked = selected_edits(&plan, &[2, 0, 2, 9]);
        assert_eq!(picked.len(), 2);
        assert_eq!(picked[0].path, "build.gradle");
        assert_eq!(picked[1].path, "settings.gradle");
        assert!(selected_edits(&plan, &[]).is_empty());
    }

    #[test]
    fn apply_selected_changes_then_resync() {
        let files = [
            (
                "build.gradle".to_string(),
                "plugins {\n    id 'com.android.application' version '8.2.0'\n}\n".to_string(),
            ),
            (
                "libs.versions.toml".to_string(),
                "[versions]\nagp = \"8.4.0\"\n".to_string(),
            ),
        ];
        let latest = version("8.7.0");
        let plan = upgrade_plan(&borrowed(&files), &latest);
        assert_eq!(plan.len(), 2);
        // Preview first: nothing applied yet, both declarations are outdated.
        assert_eq!(
            resync_state(&borrowed(&files), &latest),
            "2 AGP declaration(s) still outdated; fix them before re-syncing."
        );

        // Apply only the catalog edit the user ticked.
        let applied = apply_edits(&selected_edits(&plan, &[1]), &files);
        assert_eq!(applied.len(), 1);
        assert_eq!(applied[0].0, "libs.versions.toml");
        assert_eq!(
            verify_after(&plan, &applied),
            ["missing edit at build.gradle:2", "ok libs.versions.toml"]
        );
        let files = merged(&files, &applied);
        assert_eq!(
            resync_state(&borrowed(&files), &latest),
            "1 AGP declaration(s) still outdated; fix them before re-syncing."
        );

        // Apply the rest, verify, and only then is the project ready to sync.
        let plan = upgrade_plan(&borrowed(&files), &latest);
        assert_eq!(plan.len(), 1);
        let applied = apply_edits(&plan, &files);
        assert_eq!(verify_after(&plan, &applied), ["ok build.gradle"]);
        let files = merged(&files, &applied);
        assert_eq!(
            resync_state(&borrowed(&files), &latest),
            "AGP 8.7.0 is applied everywhere; re-sync the project."
        );
        assert!(upgrade_plan(&borrowed(&files), &latest).is_empty());
    }

    #[test]
    fn apply_edits_skips_stale_lines_and_preserves_endings() {
        let edit = |line, before: &str, after: &str| Edit {
            path: "build.gradle".to_string(),
            line,
            before: before.to_string(),
            after: after.to_string(),
        };

        // A line that changed since the preview is not overwritten.
        let plan = [edit(2, "agp = 8.2.0", "agp = 8.7.0")];
        let files = [(
            "build.gradle".to_string(),
            "one\r\nagp = 8.3.0\r\n".to_string(),
        )];
        assert!(apply_edits(&plan, &files).is_empty());

        // CRLF and a missing final newline survive an apply.
        let plan = [edit(2, "old", "new"), edit(3, "last", "done")];
        let files = [("build.gradle".to_string(), "one\r\nold\r\nlast".to_string())];
        assert_eq!(
            apply_edits(&plan, &files),
            [("build.gradle".to_string(), "one\r\nnew\r\ndone".to_string())]
        );

        // An edit for a file that is not open is skipped, not invented.
        let plan = [edit(1, "old", "new")];
        let files = [("other.gradle".to_string(), "old\n".to_string())];
        assert!(apply_edits(&plan, &files).is_empty());
    }
}
