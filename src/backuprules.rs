//! Backup rules inspection across the API 31 split.
//!
//! Up to API 30 Android reads `android:fullBackupContent`; from API 31 it reads
//! `android:dataExtractionRules`. An app may declare both so that old and new
//! devices each find their own file. The manifest only stores a reference, so
//! callers pass the referenced file's text in the same `(attribute, file)`
//! pairs that [`parse`] returns - a pair may hold a reference, the rules XML,
//! or a reference followed by the file text. Everything here is pure text
//! handling, which keeps the inspection unit testable without a project tree.

/// Attribute read up to API 30.
const LEGACY_ATTRIBUTE: &str = "fullBackupContent";
/// Attribute read from API 31.
const MODERN_ATTRIBUTE: &str = "dataExtractionRules";
/// First API level that prefers the data extraction rules.
const DATA_EXTRACTION_API: u32 = 31;

/// Whether `api` still reads `fullBackupContent`.
///
/// API 30 and older only know the legacy attribute; from 31 Android reads
/// `dataExtractionRules` and ignores the legacy one when both are present.
pub fn is_legacy(api: u32) -> bool {
    api < DATA_EXTRACTION_API
}

/// Manifest attribute that applies to `api`.
pub fn applicable(api: u32) -> &'static str {
    if is_legacy(api) {
        LEGACY_ATTRIBUTE
    } else {
        MODERN_ATTRIBUTE
    }
}

/// Collect the backup attributes declared in a manifest.
///
/// Returns `(attribute, file reference)` pairs, sorted by attribute, for each
/// of `fullBackupContent` and `dataExtractionRules` that is present. The scan
/// is textual and tolerant of partial XML: a half-typed manifest still yields
/// whatever attributes are complete, and a duplicate declaration keeps the
/// first value so the result does not depend on later edits.
pub fn parse(manifest: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for attribute in [LEGACY_ATTRIBUTE, MODERN_ATTRIBUTE] {
        if let Some(value) = attribute_value(manifest, attribute) {
            found.push((attribute.to_string(), value));
        }
    }
    found.sort();
    found
}

/// Rule lines from the file that applies to `api`.
///
/// Every matching entry is scanned, so the manifest reference and the
/// referenced file's text can be passed as separate pairs. Only
/// `<include .../>` and `<exclude .../>` elements are kept; the result is
/// sorted so callers get a stable order for display and comparison.
pub fn rules_for(files: &[(String, String)], api: u32) -> Vec<String> {
    let attribute = applicable(api);
    let mut rules = Vec::new();
    for (key, file) in files {
        if matches_attribute(key, attribute) {
            rules.extend(rule_lines(file));
        }
    }
    rules.sort();
    rules
}

/// Check that the manifest declares the attribute `api` reads.
///
/// A declared reference is enough: resolving it against `res/xml` and
/// checking that the file exists is the caller's job.
pub fn validate(files: &[(String, String)], api: u32) -> Result<(), String> {
    let attribute = applicable(api);
    if files
        .iter()
        .any(|(key, _)| matches_attribute(key, attribute))
    {
        Ok(())
    } else {
        Err(format!("missing {attribute} for API {api}"))
    }
}

/// One-line description of the file that applies to `api`.
///
/// The label is the first reference among the matching pairs, normalized to a
/// file name (`@xml/backup_rules` becomes `backup_rules.xml`); inline rules
/// without a reference are labelled `inline`. A missing attribute is reported
/// as `missing` rather than failing, so the summary stays usable while the
/// manifest is being typed.
pub fn summary(files: &[(String, String)], api: u32) -> String {
    let attribute = applicable(api);
    let label = files
        .iter()
        .find(|(key, _)| matches_attribute(key, attribute))
        .map(|(_, file)| file_label(file))
        .unwrap_or_else(|| "missing".to_string());
    let count = rules_for(files, api).len();
    format!("API {api} uses {attribute} ({label}), {count} rule(s)")
}

/// Read one attribute value from a manifest.
///
/// Attribute order, whitespace around `=` and single or double quotes are all
/// accepted. The name must sit on a boundary so `fullBackupContent` does not
/// match inside `myfullBackupContent`, while `android:fullBackupContent` does.
fn attribute_value(text: &str, name: &str) -> Option<String> {
    let mut rest = text;
    while let Some(index) = rest.find(name) {
        let before = rest[..index].chars().next_back();
        let after = &rest[index + name.len()..];
        rest = after;
        if before.is_some_and(is_name_char) {
            continue;
        }
        let Some(after) = after.trim_start().strip_prefix('=') else {
            continue;
        };
        let after = after.trim_start();
        let Some(quote) = after.chars().next().filter(|c| *c == '"' || *c == '\'') else {
            continue;
        };
        let value = &after[quote.len_utf8()..];
        let Some(end) = value.find(quote) else {
            continue;
        };
        return Some(value[..end].to_string());
    }
    None
}

fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')
}

/// Accept keys with the `android:` prefix as well as the bare name.
fn matches_attribute(key: &str, attribute: &str) -> bool {
    key.rsplit(':').next().unwrap_or(key) == attribute
}

/// Extract the self-closing include/exclude elements from a rules document.
///
/// A scanner instead of a line filter so several rules on one line and rules
/// split over several lines both work. Text after `/>` is scanned again, which
/// is how a reference line followed by the file body stays usable.
fn rule_lines(text: &str) -> Vec<String> {
    let mut rules = Vec::new();
    let mut rest = text;
    loop {
        let next = ["<include", "<exclude"]
            .iter()
            .filter_map(|tag| rest.find(tag))
            .min();
        let Some(start) = next else { break };
        let after = &rest[start..];
        let Some(end) = after.find("/>") else { break };
        rules.push(normalize_rule(&after[..end + 2]));
        rest = &after[end + 2..];
    }
    rules
}

fn normalize_rule(raw: &str) -> String {
    let raw = raw.trim();
    if raw.contains('\n') || raw.contains('\r') {
        // A rule split over several lines becomes one canonical line; a
        // single-line rule keeps its original spacing.
        raw.split_whitespace().collect::<Vec<_>>().join(" ")
    } else {
        raw.to_string()
    }
}

/// File name shown in the summary, taken from the first non-markup line.
fn file_label(file: &str) -> String {
    for line in file.lines() {
        let line = line.split('<').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        return reference_name(line);
    }
    "inline".to_string()
}

fn reference_name(reference: &str) -> String {
    let reference = reference.trim().trim_matches(|c| c == '"' || c == '\'');
    let name = reference
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(reference)
        .trim();
    if name.is_empty() {
        "missing".to_string()
    } else if name.contains('.') {
        name.to_string()
    } else {
        // Android references omit the extension: `@xml/backup_rules` is
        // stored on disk as `backup_rules.xml`.
        format!("{name}.xml")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(attribute: &str, file: &str) -> (String, String) {
        (attribute.to_string(), file.to_string())
    }

    #[test]
    fn legacy_ends_at_api_31() {
        assert!(is_legacy(21));
        assert!(is_legacy(30));
        assert!(!is_legacy(31));
        assert!(!is_legacy(33));
    }

    #[test]
    fn applicable_switches_at_api_31() {
        assert_eq!(applicable(30), "fullBackupContent");
        assert_eq!(applicable(31), "dataExtractionRules");
        assert_eq!(applicable(33), "dataExtractionRules");
    }

    #[test]
    fn parse_reads_both_attributes_sorted() {
        let manifest = r#"<manifest xmlns:android="http://schemas.android.com/apk/res/android">
            <application
                android:fullBackupContent="@xml/backup_rules"
                android:dataExtractionRules="@xml/data_extraction_rules" />
        </manifest>"#;
        assert_eq!(
            parse(manifest),
            vec![
                pair("dataExtractionRules", "@xml/data_extraction_rules"),
                pair("fullBackupContent", "@xml/backup_rules"),
            ]
        );
    }

    #[test]
    fn parse_reads_one_attribute() {
        let manifest = "<application android:fullBackupContent='@xml/backup_rules' />";
        assert_eq!(
            parse(manifest),
            vec![pair("fullBackupContent", "@xml/backup_rules")]
        );
    }

    #[test]
    fn rules_for_picks_the_file_by_api() {
        let files = vec![
            pair(
                "fullBackupContent",
                "<full-backup-content>\n\
                 <include domain=\"sharedpref\" path=\"prefs.xml\"/>\n\
                 <exclude domain=\"cache\" path=\".\"/>\n\
                 </full-backup-content>",
            ),
            pair(
                "dataExtractionRules",
                "<data-extraction-rules>\n\
                 <exclude domain=\"database\" path=\"db\"/>\n\
                 <include domain=\"file\" path=\"files\"/>\n\
                 </data-extraction-rules>",
            ),
        ];
        assert_eq!(
            rules_for(&files, 30),
            vec![
                "<exclude domain=\"cache\" path=\".\"/>".to_string(),
                "<include domain=\"sharedpref\" path=\"prefs.xml\"/>".to_string(),
            ]
        );
        assert_eq!(
            rules_for(&files, 33),
            vec![
                "<exclude domain=\"database\" path=\"db\"/>".to_string(),
                "<include domain=\"file\" path=\"files\"/>".to_string(),
            ]
        );
    }

    #[test]
    fn rules_for_missing_file_is_empty() {
        let files = vec![pair(
            "fullBackupContent",
            "<include domain=\"file\" path=\"x\"/>",
        )];
        assert!(rules_for(&files, 33).is_empty());
        assert!(rules_for(&[], 30).is_empty());
    }

    #[test]
    fn validate_requires_the_attribute_for_the_api() {
        let modern = vec![pair("dataExtractionRules", "@xml/data_extraction_rules")];
        assert_eq!(validate(&modern, 33), Ok(()));
        assert_eq!(
            validate(&modern, 30),
            Err("missing fullBackupContent for API 30".to_string())
        );
        assert_eq!(
            validate(&[], 33),
            Err("missing dataExtractionRules for API 33".to_string())
        );
    }

    #[test]
    fn summary_names_the_file_and_counts_rules() {
        let files = vec![
            pair("dataExtractionRules", "@xml/backup_rules"),
            pair(
                "dataExtractionRules",
                "<include domain=\"sharedpref\" path=\"prefs.xml\"/>\n\
                 <exclude domain=\"database\" path=\"db\"/>",
            ),
        ];
        assert_eq!(
            summary(&files, 33),
            "API 33 uses dataExtractionRules (backup_rules.xml), 2 rule(s)"
        );
        assert_eq!(
            summary(&files, 30),
            "API 30 uses fullBackupContent (missing), 0 rule(s)"
        );
    }

    #[test]
    fn empty_manifest_has_no_backup_attributes() {
        assert!(parse("").is_empty());
        assert!(parse("<manifest />").is_empty());
    }
}
