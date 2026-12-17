//! Preview locale resolution: choose the text a `@Preview(locale = ...)` shows.
//!
//! Android resources carry their locale in the folder name (`values-fr`,
//! `values-fr-rCA`) and the preview annotation supplies a locale string. Both
//! spellings are normalized to one form here - lowercase language, uppercase
//! region - so the annotation, the folder list and the resource table can be
//! compared without caring which convention produced them.
//!
//! The lookup follows Android's own fallback chain: exact locale, language
//! only, then the default resources.

/// Read the `locale` parameter of a `@Preview` annotation.
///
/// Values arrive raw from the annotation parser, so surrounding quotes are
/// stripped here. An absent or empty parameter means "use the default locale".
pub fn locale_of(params: &[(String, String)]) -> Option<String> {
    let (_, raw) = params.iter().find(|(key, _)| key == "locale")?;
    let value = raw.trim().trim_matches('"').trim_matches('\'').trim();
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

/// Normalize a locale to `language-REGION` form.
///
/// Accepts BCP 47 spellings (`en_US`, `pt-br`) as well as Android resource
/// qualifiers (`fr-rCA`, where the region is written with a leading `r`).
/// The language is lowercased and the region uppercased, so `fr-rCA`, `fr_CA`
/// and `FR-ca` all become `fr-CA`.
pub fn normalize(locale: &str) -> String {
    // Gradle writes BCP 47 resource folders as `values-b+sr+Latn`.
    let bcp47;
    let locale = match locale.strip_prefix("b+") {
        Some(rest) => {
            bcp47 = rest.replace('+', "-");
            bcp47.as_str()
        }
        None => locale,
    };
    let mut parts = locale
        .split(|c| c == '-' || c == '_')
        .filter(|part| !part.is_empty());
    let Some(language) = parts.next() else {
        return String::new();
    };

    let mut out = language.to_ascii_lowercase();
    for part in parts {
        out.push('-');
        out.push_str(&region_of(part).to_ascii_uppercase());
    }
    out
}

/// Strip Android's `r` region marker (`rCA` -> `CA`) when one is present.
///
/// Only `r` + two letters or `r` + three digits is a region marker; a bare
/// region such as `br` or `us` is returned untouched and uppercased later.
fn region_of(part: &str) -> &str {
    if let Some(rest) = part.strip_prefix('r') {
        let two_letters = rest.len() == 2 && rest.chars().all(|c| c.is_ascii_alphabetic());
        let three_digits = rest.len() == 3 && rest.chars().all(|c| c.is_ascii_digit());
        if two_letters || three_digits {
            return rest;
        }
    }
    part
}

/// Locales shipped by a project, from its `values*` resource folders.
///
/// `values` is the default resources and becomes `"default"`. Locale folders
/// are normalized (`values-fr-rCA` -> `fr-CA`); other qualifiers such as
/// `values-night` or `values-v21` are ignored because they do not select a
/// language. The result is deduplicated with `"default"` first, then sorted.
pub fn supported_locales(values_dirs: &[String]) -> Vec<String> {
    let mut locales: Vec<String> = Vec::new();
    for dir in values_dirs {
        let Some(qualifiers) = dir.strip_prefix("values-") else {
            // Plain `values` (or an unrelated folder) has no qualifier.
            if dir == "values" {
                push_unique(&mut locales, "default".to_string());
            }
            continue;
        };
        if qualifiers.is_empty() {
            push_unique(&mut locales, "default".to_string());
            continue;
        }
        let tag = normalize(qualifiers);
        if is_locale(&tag) {
            push_unique(&mut locales, tag);
        }
    }

    // `false` sorts before `true`, so the default entry lands first and the
    // remaining locales stay alphabetical.
    locales.sort_by(|a, b| (a != "default", a).cmp(&(b != "default", b)));
    locales
}

/// Whether a normalized qualifier is a locale and not another resource
/// qualifier such as `night`, `v21` or `sw600dp`.
fn is_locale(tag: &str) -> bool {
    let language = tag.split('-').next().unwrap_or("");
    (2..=3).contains(&language.len()) && language.chars().all(|c| c.is_ascii_alphabetic())
}

/// Append `value` unless an equal entry is already listed.
fn push_unique(list: &mut Vec<String>, value: String) {
    if !list.contains(&value) {
        list.push(value);
    }
}

/// Resolve `key` for `locale` through the fallback chain.
///
/// `table` rows are `(locale, key, text)` and an empty locale is the default
/// resources. The lookup tries the exact locale, then the language alone
/// (`fr-CA` -> `fr`), then default. When no row matches, the key itself is
/// returned so a missing translation stays visible instead of going blank.
pub fn resolve(key: &str, locale: &str, table: &[(String, String, String)]) -> String {
    let tag = normalize(locale);
    let language = tag.split('-').next().unwrap_or("");
    for candidate in [tag.as_str(), language, ""] {
        if let Some((_, _, text)) = table
            .iter()
            .find(|(row_locale, row_key, _)| row_key == key && normalize(row_locale) == candidate)
        {
            return text.clone();
        }
    }
    key.to_string()
}

/// One string reference resolved for a preview annotation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedString {
    /// Resource key without the `R.string.` / `@string/` prefix.
    pub key: String,
    /// Text for the annotation locale, `None` when no resource defines it.
    pub text: Option<String>,
    /// Locale that supplied the text (`default`, `fr`, `fr-CA`), if any.
    pub origin: Option<String>,
}

/// Resolve the source's string references for a preview's locale.
///
/// `params` is the parsed `@Preview` annotation, `source` the Kotlin/XML text
/// using `R.string.x` or `@string/x`, and `values` the project's
/// `(folder, strings.xml text)` pairs. Each reference is looked up through the
/// same fallback chain as [`resolve`] (exact locale, language, default), but
/// the result records which locale supplied the text and leaves a missing key
/// as `None` instead of echoing the key back.
pub fn resolve_for_preview(
    params: &[(String, String)],
    source: &str,
    values: &[(String, String)],
) -> Vec<ResolvedString> {
    let tag = normalize(&locale_of(params).unwrap_or_default());
    let language = tag.split('-').next().unwrap_or("").to_string();
    let mut table: Vec<(String, String, String)> = Vec::new();
    for (folder, text) in values {
        table.extend(strings_from_values(folder, text));
    }

    string_references(source)
        .into_iter()
        .map(|key| {
            let mut resolved: Option<(String, String)> = None;
            for candidate in [tag.as_str(), language.as_str(), ""] {
                let row = table
                    .iter()
                    .find(|(row_locale, row_key, _)| {
                        row_key == &key && normalize(row_locale) == candidate
                    });
                if let Some((_, _, text)) = row {
                    let origin = if candidate.is_empty() {
                        "default".to_string()
                    } else {
                        candidate.to_string()
                    };
                    resolved = Some((text.clone(), origin));
                    break;
                }
            }
            ResolvedString {
                key,
                text: resolved.as_ref().map(|(text, _)| text.clone()),
                origin: resolved.map(|(_, origin)| origin),
            }
        })
        .collect()
}

/// Human-readable name for a preview locale: `Default` or the normalized tag.
pub fn label(locale: Option<&str>) -> String {
    match locale {
        Some(value) if !value.trim().is_empty() => normalize(value),
        _ => "Default".to_string(),
    }
}

/// Parse a `values*` `strings.xml` into `(locale, key, text)` rows.
///
/// `folder` is the resource folder name (`values`, `values-fr-rCA`). Plain
/// `values` and non-locale qualifiers resolve as the default resources;
/// locale folders are normalized. Entries may span lines or share one, and
/// commented-out entries are skipped. A string with child markup keeps the
/// markup as text, which is what the preview would show.
pub fn strings_from_values(folder: &str, text: &str) -> Vec<(String, String, String)> {
    let qualifier = folder.strip_prefix("values-").unwrap_or("");
    let normalized = normalize(qualifier);
    // `values-night`, `values-v21` and friends are not locales: their strings
    // belong to the default table for locale resolution.
    let locale = if is_locale(&normalized) {
        normalized
    } else {
        String::new()
    };

    let mut rows = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find('<') {
        let after = &rest[start..];
        if after.starts_with("<!--") {
            match after.find("-->") {
                Some(end) => {
                    rest = &after[end + 3..];
                    continue;
                }
                None => break,
            }
        }
        let Some(body) = after.strip_prefix("<string") else {
            rest = &after[1..];
            continue;
        };
        // `<string-array>` and friends are different elements.
        let first = body.chars().next();
        if !matches!(first, Some(ch) if ch.is_whitespace() || ch == '>' || ch == '/') {
            rest = &after[1..];
            continue;
        }
        let Some(open) = after.find('>') else {
            break;
        };
        let header = &after["<string".len()..open];
        let Some(name) = xml_attribute(header, "name") else {
            rest = &after[open + 1..];
            continue;
        };
        if header.trim_end().ends_with('/') {
            rows.push((locale.clone(), name, String::new()));
            rest = &after[open + 1..];
            continue;
        }
        let content = &after[open + 1..];
        let Some(close) = content.find("</string>") else {
            rest = &after[open + 1..];
            continue;
        };
        rows.push((
            locale.clone(),
            name,
            content[..close].trim().to_string(),
        ));
        rest = &content[close + "</string>".len()..];
    }
    rows
}

/// String resource references in source, deduplicated.
///
/// Both Kotlin `R.string.name` and XML `@string/name` spellings are read, in
/// source order. The preview panel only needs the set, but keeping the order
/// stable makes the resolved list read like the source.
pub fn string_references(source: &str) -> Vec<String> {
    let mut found: Vec<(usize, String)> = Vec::new();
    for marker in ["R.string.", "@string/"] {
        for (start, _) in source.match_indices(marker) {
            let rest = &source[start + marker.len()..];
            let name: String = rest
                .chars()
                .take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '_')
                .collect();
            if !name.is_empty() {
                found.push((start, name));
            }
        }
    }
    found.sort_by_key(|(position, _)| *position);
    let mut references: Vec<String> = Vec::new();
    for (_, name) in found {
        if !references.contains(&name) {
            references.push(name);
        }
    }
    references
}

/// Read one XML attribute value (`name="x"`), unquoted.
fn xml_attribute(text: &str, key: &str) -> Option<String> {
    let needle = format!("{key}=\"");
    let start = text.find(&needle)? + needle.len();
    let end = text[start..].find('"')? + start;
    Some(text[start..end].to_string())
}

/// Writing direction for a locale: `rtl` or `ltr`.
///
/// Only the language matters, so `ar-EG` is right-to-left just like `ar`.
/// The RTL languages are the ones Android's locale data marks as RTL.
pub fn text_direction(locale: &str) -> &'static str {
    let language = locale
        .split(|c| c == '-' || c == '_')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    match language.as_str() {
        "ar" | "he" | "fa" | "ur" => "rtl",
        _ => "ltr",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
    }

    fn resource_table(rows: &[(&str, &str, &str)]) -> Vec<(String, String, String)> {
        rows.iter()
            .map(|(locale, key, text)| (locale.to_string(), key.to_string(), text.to_string()))
            .collect()
    }

    fn dirs(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn locale_parameter_is_unquoted() {
        let annotation = params(&[("name", "\"Hello\""), ("locale", "\"fr-rCA\"")]);
        assert_eq!(locale_of(&annotation), Some("fr-rCA".to_string()));
        assert_eq!(
            locale_of(&params(&[("locale", "\"en\"")])),
            Some("en".to_string())
        );
    }

    #[test]
    fn locale_parameter_absent_or_empty_is_none() {
        assert_eq!(locale_of(&[]), None);
        assert_eq!(locale_of(&params(&[("name", "\"Hello\"")])), None);
        assert_eq!(locale_of(&params(&[("locale", "\"\"")])), None);
        assert_eq!(locale_of(&params(&[("locale", "   ")])), None);
    }

    #[test]
    fn normalize_accepts_android_and_bcp47_spellings() {
        assert_eq!(normalize("fr-rCA"), "fr-CA");
        assert_eq!(normalize("en_US"), "en-US");
        assert_eq!(normalize("pt-br"), "pt-BR");
        assert_eq!(normalize("FR"), "fr");
        assert_eq!(normalize(""), "");
    }

    #[test]
    fn supported_locales_are_normalized_with_default_first() {
        let folders = dirs(&["values-fr-rCA", "values", "values-fr", "values-night"]);
        assert_eq!(supported_locales(&folders), vec!["default", "fr", "fr-CA"]);
    }

    #[test]
    fn supported_locales_without_default_folder() {
        let folders = dirs(&["values-en", "values-en-rUS"]);
        assert_eq!(supported_locales(&folders), vec!["en", "en-US"]);
    }

    #[test]
    fn resolve_prefers_exact_locale() {
        let table = resource_table(&[
            ("", "hello", "Hello"),
            ("fr", "hello", "Bonjour"),
            ("fr-CA", "hello", "Allo"),
        ]);
        assert_eq!(resolve("hello", "fr-CA", &table), "Allo");
    }

    #[test]
    fn resolve_falls_back_to_language() {
        let table = resource_table(&[("", "hello", "Hello"), ("fr", "hello", "Bonjour")]);
        assert_eq!(resolve("hello", "fr-CA", &table), "Bonjour");
    }

    #[test]
    fn resolve_falls_back_to_default() {
        let table = resource_table(&[("", "hello", "Hello"), ("fr", "hello", "Bonjour")]);
        assert_eq!(resolve("hello", "de", &table), "Hello");
        assert_eq!(resolve("missing", "de", &table), "missing");
    }

    #[test]
    fn label_names_default_and_locales() {
        assert_eq!(label(None), "Default");
        assert_eq!(label(Some("")), "Default");
        assert_eq!(label(Some("fr-rCA")), "fr-CA");
        assert_eq!(label(Some("en")), "en");
    }

    #[test]
    fn text_direction_follows_language() {
        assert_eq!(text_direction("ar"), "rtl");
        assert_eq!(text_direction("he-IL"), "rtl");
        assert_eq!(text_direction("fa"), "rtl");
        assert_eq!(text_direction("ur-PK"), "rtl");
        assert_eq!(text_direction("en-US"), "ltr");
        assert_eq!(text_direction("fr"), "ltr");
    }

    #[test]
    fn strings_from_values_reads_default_and_locale_rows() {
        let xml = r#"
            <string name="hello">Hello</string>
            <string name="bye" translatable="false">Bye</string>
            <plurals name="items"><item quantity="one">1 item</item></plurals>
        "#;
        assert_eq!(
            strings_from_values("values", xml),
            vec![
                (String::new(), "hello".to_string(), "Hello".to_string()),
                (String::new(), "bye".to_string(), "Bye".to_string()),
            ]
        );
        assert_eq!(
            strings_from_values("values-fr-rCA", "<string name=\"hello\">Allo</string>"),
            vec![("fr-CA".to_string(), "hello".to_string(), "Allo".to_string())]
        );
    }

    #[test]
    fn strings_from_values_treats_non_locale_qualifiers_as_default() {
        let rows = strings_from_values("values-night", "<string name=\"bg\">#000</string>");
        assert_eq!(rows, vec![(String::new(), "bg".to_string(), "#000".to_string())]);
    }

    #[test]
    fn strings_from_values_keeps_markup_as_text() {
        let rows = strings_from_values(
            "values",
            "<string name=\"rich\">Hi <b>there</b></string>",
        );
        assert_eq!(rows[0].2, "Hi <b>there</b>");
    }

    #[test]
    fn string_references_reads_both_spellings() {
        let source = "Text(stringResource(R.string.hello))\nText(stringResource(id = R.string.hello))\nandroid:text=\"@string/bye\"\n// R.string.commented";
        assert_eq!(
            string_references(source),
            vec!["hello".to_string(), "bye".to_string(), "commented".to_string()]
        );
    }

    #[test]
    fn resolved_table_respects_the_preview_locale() {
        let mut table = strings_from_values("values", "<string name=\"hello\">Hello</string>");
        table.extend(strings_from_values(
            "values-fr",
            "<string name=\"hello\">Bonjour</string>",
        ));
        assert_eq!(resolve("hello", "fr-CA", &table), "Bonjour");
        assert_eq!(resolve("hello", "de", &table), "Hello");
    }

    #[test]
    fn strings_from_values_reads_multiline_and_shared_lines() {
        let xml = "<resources>\n    <string name=\"multi\">Line one\n        line two</string>\n    <string name=\"one\">A</string><string name=\"two\">B</string>\n    <!-- <string name=\"old\">X</string> -->\n    <string-array name=\"items\"><item>I</item></string-array>\n</resources>";
        assert_eq!(
            strings_from_values("values", xml),
            vec![
                (
                    String::new(),
                    "multi".to_string(),
                    "Line one\n        line two".to_string()
                ),
                (String::new(), "one".to_string(), "A".to_string()),
                (String::new(), "two".to_string(), "B".to_string()),
            ]
        );
    }

    #[test]
    fn bcp47_resource_folders_match_annotation_locales() {
        let folders = dirs(&["values-b+sr+Latn", "values"]);
        assert_eq!(supported_locales(&folders), vec!["default", "sr-LATN"]);

        let mut table = strings_from_values("values", "<string name=\"hi\">Hello</string>");
        table.extend(strings_from_values(
            "values-b+sr+Latn",
            "<string name=\"hi\">Zdravo</string>",
        ));
        assert_eq!(resolve("hi", "sr-Latn", &table), "Zdravo");
    }

    #[test]
    fn resolve_for_preview_uses_the_annotation_locale_and_reports_origin() {
        let values = vec![
            (
                "values".to_string(),
                "<string name=\"hello\">Hello</string><string name=\"only_default\">D</string>"
                    .to_string(),
            ),
            (
                "values-fr".to_string(),
                "<string name=\"hello\">Bonjour</string>".to_string(),
            ),
            (
                "values-fr-rCA".to_string(),
                "<string name=\"hello\">Allo</string>".to_string(),
            ),
        ];
        let source = "Text(stringResource(R.string.hello))\nText(stringResource(R.string.only_default))\nText(stringResource(R.string.missing))";
        let annotation = params(&[("locale", "\"fr-CA\"")]);
        assert_eq!(
            resolve_for_preview(&annotation, source, &values),
            vec![
                ResolvedString {
                    key: "hello".to_string(),
                    text: Some("Allo".to_string()),
                    origin: Some("fr-CA".to_string()),
                },
                ResolvedString {
                    key: "only_default".to_string(),
                    text: Some("D".to_string()),
                    origin: Some("default".to_string()),
                },
                ResolvedString {
                    key: "missing".to_string(),
                    text: None,
                    origin: None,
                },
            ]
        );

        // Language fallback when the exact region has no row.
        let values = vec![
            (
                "values".to_string(),
                "<string name=\"hello\">Hello</string>".to_string(),
            ),
            (
                "values-fr".to_string(),
                "<string name=\"hello\">Bonjour</string>".to_string(),
            ),
        ];
        assert_eq!(
            resolve_for_preview(&annotation, source, &values)[0].origin.as_deref(),
            Some("fr")
        );
        // Without a locale parameter the default resources answer.
        let resolved = resolve_for_preview(&[], source, &values);
        assert_eq!(resolved[0].text.as_deref(), Some("Hello"));
        assert_eq!(resolved[0].origin.as_deref(), Some("default"));
    }
}
