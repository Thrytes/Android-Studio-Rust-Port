//! Translations editor: merge the `values*/strings.xml` files of one project
//! into a key table, edit a locale column, and plan the writes back to the
//! file that owns each line.
//!
//! Locale codes come from the resource directory: `values` is the default
//! locale (`""`), `values-de` is `de`, `values-de-rDE` is `de-rDE`. Lines are
//! 1-based and point at the opening `<string>` tag, so a plan entry can be
//! applied by replacing exactly one line of the original file.

use std::collections::{BTreeMap, BTreeSet};

/// One `<string>` declaration read from a values file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Translation {
    /// Locale from the `values-*` directory (`""` for plain `values`).
    pub locale: String,
    pub key: String,
    pub value: String,
    /// File the declaration came from.
    pub path: String,
    /// 1-based line of the opening `<string>` tag.
    pub line: usize,
}

/// One shared string key and its value per locale.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyRow {
    pub key: String,
    /// `(locale, value)` pairs: default locale first, then sorted.
    pub values: Vec<(String, String)>,
}

/// Parse the `<string>` declarations of one values file.
///
/// A declaration may span several lines; the value is collapsed to single
/// spaces and the reported line stays the opening tag's line. Comments and
/// `<string-array>` items are skipped because neither is a translatable key.
pub fn parse(path: &str, text: &str) -> Vec<Translation> {
    let locale = locale_of(path);
    let clean = without_comments(text);
    let mut out = Vec::new();
    let mut in_array = false;
    // Opening tag seen, waiting for `</string>` on a later line.
    let mut pending: Option<(String, usize, String)> = None;

    for (index, line) in clean.lines().enumerate() {
        let line_number = index + 1;

        // Finish a multi-line declaration before looking for new tags.
        if let Some((key, start, mut value)) = pending.take() {
            if let Some(end) = line.find("</string>") {
                value.push(' ');
                value.push_str(&line[..end]);
                out.push(Translation {
                    locale: locale.clone(),
                    key,
                    value: collapse(&value),
                    path: path.to_string(),
                    line: start,
                });
            } else {
                value.push(' ');
                value.push_str(line);
                pending = Some((key, start, value));
            }
            continue;
        }

        if in_array {
            if line.contains("</string-array>") {
                in_array = false;
            }
            continue;
        }

        let Some(start) = line.find("<string") else {
            continue;
        };
        let tag = &line[start..];
        if tag.starts_with("<string-array") {
            // Array items are not translation keys; skip until it closes.
            if !tag.contains("</string-array>") {
                in_array = true;
            }
            continue;
        }
        // `<stringfoo` is a different tag: a declaration needs a delimiter
        // right after the tag name.
        if !tag["<string".len()..].starts_with(|c: char| c.is_whitespace() || c == '>' || c == '/')
        {
            continue;
        }
        let Some(key) = name_attribute(tag) else {
            continue;
        };
        let Some(end) = tag_end(tag) else {
            continue;
        };
        let after_tag = &tag[end + 1..];
        if tag[..end].trim_end().ends_with('/') {
            // `<string name="k"/>` declares an empty value.
            out.push(Translation {
                locale: locale.clone(),
                key,
                value: String::new(),
                path: path.to_string(),
                line: line_number,
            });
            continue;
        }
        match after_tag.find("</string>") {
            Some(close) => out.push(Translation {
                locale: locale.clone(),
                key,
                value: collapse(&after_tag[..close]),
                path: path.to_string(),
                line: line_number,
            }),
            None => pending = Some((key, line_number, after_tag.to_string())),
        }
    }
    out
}

/// Merge parsed files into one row per key.
///
/// A later file wins for the same key and locale, so a full locale file
/// overrides an earlier partial one. Rows and locale columns are sorted.
pub fn table(files: &[(String, &str)]) -> Vec<KeyRow> {
    let mut rows: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    // The plain `values` directory is the canonical default. Configuration
    // variants such as `values-night` also belong to the default locale, so
    // they are merged first and only fill what `values` does not declare.
    let mut ordered: Vec<&(String, &str)> = files.iter().collect();
    ordered.sort_by_key(|(path, _)| is_plain_values(path));
    for (path, text) in ordered {
        for translation in parse(path, text) {
            rows.entry(translation.key)
                .or_default()
                .insert(translation.locale, translation.value);
        }
    }
    rows.into_iter()
        .map(|(key, values)| KeyRow {
            key,
            // `""` (the default locale) sorts before every language code.
            values: values.into_iter().collect(),
        })
        .collect()
}

/// Every locale present in the table, default locale first.
pub fn locales(table: &[KeyRow]) -> Vec<String> {
    let mut found = BTreeSet::new();
    for row in table {
        for (locale, _) in &row.values {
            found.insert(locale.clone());
        }
    }
    // The set is sorted and `""` is the smallest string, so the default
    // locale comes first without a special case.
    found.into_iter().collect()
}

/// Locale columns to show for a locale filter.
///
/// The default column (`""`) is always kept: a translation is only readable
/// next to the string it translates. An empty filter shows every locale; a
/// non-empty one keeps the locales whose code contains it, ignoring case,
/// which mirrors the dialog's filter box. A filter that matches nothing
/// still leaves the default column visible.
pub fn visible_locales(table: &[KeyRow], filter: &str) -> Vec<String> {
    let filter = filter.trim().to_lowercase();
    locales(table)
        .into_iter()
        .filter(|locale| {
            locale.is_empty() || filter.is_empty() || locale.to_lowercase().contains(&filter)
        })
        .collect()
}

/// Whether `row` has no value (or an empty one) for `locale`.
fn is_missing(row: &KeyRow, locale: &str) -> bool {
    !row.values
        .iter()
        .any(|(code, value)| code.as_str() == locale && !value.is_empty())
}

/// Keys that have no value (or an empty one) for `locale`.
pub fn missing(table: &[KeyRow], locale: &str) -> Vec<String> {
    table
        .iter()
        .filter(|row| is_missing(row, locale))
        .map(|row| row.key.clone())
        .collect()
}

/// Keys missing `locale`, sorted by key.
///
/// The table is already sorted by key, but the input slice is sorted anyway
/// so a caller-built table gives the same answer.
pub fn missing_rows(table: &[KeyRow], locale: &str) -> Vec<String> {
    let mut keys: Vec<String> = table
        .iter()
        .filter(|row| is_missing(row, locale))
        .map(|row| row.key.clone())
        .collect();
    keys.sort();
    keys
}

/// Rows missing `locale`, in table order.
///
/// Unlike [`missing_rows`] this keeps the row itself, so the caller can show
/// the key together with the locales it does have.
pub fn filter_missing<'a>(table: &'a [KeyRow], locale: &str) -> Vec<&'a KeyRow> {
    table.iter().filter(|row| is_missing(row, locale)).collect()
}

/// Missing-key count per locale: `(locale, count)`.
///
/// Every locale present in the table is listed, including zero counts, so the
/// summary doubles as the locale picker. Sorted by count descending, then
/// locale ascending.
pub fn missing_summary(table: &[KeyRow]) -> Vec<(String, usize)> {
    let mut summary: Vec<(String, usize)> = locales(table)
        .into_iter()
        .map(|locale| {
            let count = table.iter().filter(|row| is_missing(row, &locale)).count();
            (locale, count)
        })
        .collect();
    summary.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    summary
}

/// Fill every missing `locale` cell with `value`; returns how many rows changed.
///
/// An absent column is added and kept sorted; an existing empty cell is
/// overwritten. Rows that already have a non-empty value are left alone.
pub fn fill_missing(table: &mut [KeyRow], locale: &str, value: &str) -> usize {
    let mut filled = 0;
    for row in table.iter_mut() {
        if !is_missing(row, locale) {
            continue;
        }
        match row
            .values
            .iter_mut()
            .find(|(code, _)| code.as_str() == locale)
        {
            Some((_, existing)) => *existing = value.to_string(),
            None => {
                row.values.push((locale.to_string(), value.to_string()));
                row.values.sort_by(|a, b| a.0.cmp(&b.0));
            }
        }
        filled += 1;
    }
    filled
}

/// Set one locale cell. Returns false when the key is not in the table.
pub fn set_value(table: &mut [KeyRow], key: &str, locale: &str, value: &str) -> bool {
    let Some(row) = table.iter_mut().find(|row| row.key == key) else {
        return false;
    };
    match row
        .values
        .iter_mut()
        .find(|(code, _)| code.as_str() == locale)
    {
        Some((_, existing)) => *existing = value.to_string(),
        None => {
            row.values.push((locale.to_string(), value.to_string()));
            // Keep the column order `table` produces: default first, sorted.
            row.values.sort_by(|a, b| a.0.cmp(&b.0));
        }
    }
    true
}

/// Lines whose file value differs from the table value.
///
/// Only existing declarations are planned: a locale cell with no line in its
/// file needs an insertion, which this line-oriented plan cannot express.
pub fn save_plan(table: &[KeyRow], files: &[(String, &str)]) -> Vec<(String, usize, String)> {
    let mut plan = Vec::new();
    for (path, text) in files {
        for translation in parse(path, text) {
            let Some(row) = table.iter().find(|row| row.key == translation.key) else {
                continue;
            };
            let Some((_, value)) = row
                .values
                .iter()
                .find(|(code, _)| code.as_str() == translation.locale)
            else {
                continue;
            };
            if value.as_str() != translation.value {
                plan.push((path.clone(), translation.line, value.clone()));
            }
        }
    }
    plan
}

/// Escape a value for a values XML file.
///
/// `&`, `<`, `>` and quotes become XML entities. A double quote at the very
/// start or end is written as the Android escape `\"` instead: Android reads
/// a bare edge quote as its whitespace-preserving delimiter, so it has to
/// stay an escape to remain a literal quote.
pub fn escape(value: &str) -> String {
    let chars: Vec<char> = value.chars().collect();
    let last = chars.len().saturating_sub(1);
    let mut out = String::with_capacity(value.len());
    for (index, ch) in chars.iter().enumerate() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if index == 0 || index == last => out.push_str("\\\""),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(*other),
        }
    }
    out
}

/// Locale encoded by the `values*` directory in a resource path.
fn locale_of(path: &str) -> String {
    // Walk from the file outwards so a parent folder named `values` cannot
    // win over the real `values-de` directory.
    let segments: Vec<&str> = path.split(['/', '\\']).collect();
    for segment in segments.iter().rev() {
        let Some(rest) = segment.strip_prefix("values") else {
            continue;
        };
        if rest.is_empty() {
            return String::new();
        }
        if let Some(qualifiers) = rest.strip_prefix('-') {
            return locale_qualifier(qualifiers);
        }
    }
    String::new()
}

/// Whether the nearest `values*` directory is the unqualified default one.
fn is_plain_values(path: &str) -> bool {
    path.split(['/', '\\'])
        .rev()
        .find(|segment| segment.starts_with("values"))
        == Some("values")
}

/// The language/region part of a `values-*` qualifier list.
///
/// `night`, `v21`, `land` or `sw600dp` are configuration qualifiers of the
/// same locale, not languages: only the leading locale qualifier counts.
/// `de-rDE` keeps its region and `b+sr+Latn` keeps the BCP 47 form.
fn locale_qualifier(qualifiers: &str) -> String {
    let parts: Vec<&str> = qualifiers.split('-').collect();
    let first = parts.first().copied().unwrap_or("");
    if first.starts_with("b+") {
        return first.to_string();
    }
    if !is_language(first) {
        return String::new();
    }
    match parts.get(1) {
        Some(region)
            if region.len() == 3
                && region.starts_with('r')
                && region[1..].chars().all(|c| c.is_ascii_uppercase()) =>
        {
            format!("{first}-{region}")
        }
        _ => first.to_string(),
    }
}

/// Whether a qualifier is a two- or three-letter language code.
///
/// `car` and `hdr` are UI-mode and colour-mode qualifiers that happen to be
/// three letters; everything longer is a configuration qualifier.
fn is_language(qualifier: &str) -> bool {
    (2..=3).contains(&qualifier.len())
        && qualifier.chars().all(|c| c.is_ascii_alphabetic())
        && !matches!(qualifier, "car" | "hdr")
}

/// Strip XML comments but keep their line breaks, so line numbers still
/// match the original file.
fn without_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        let commented = &rest[start + "<!--".len()..];
        match commented.find("-->") {
            Some(end) => {
                for _ in commented[..end].matches('\n') {
                    out.push('\n');
                }
                rest = &commented[end + "-->".len()..];
            }
            None => {
                for _ in commented.matches('\n') {
                    out.push('\n');
                }
                return out;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Collapse whitespace runs, including line breaks, to one space.
fn collapse(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Value of the `name` attribute of an opening tag.
fn name_attribute(tag: &str) -> Option<String> {
    let mut rest = tag;
    loop {
        let at = rest.find("name")?;
        let after = &rest[at + "name".len()..];
        let after = after.trim_start();
        if let Some(value) = after.strip_prefix('=') {
            let value = value.trim_start();
            let quote = value.chars().next()?;
            if quote == '"' || quote == '\'' {
                let body = &value[1..];
                let end = body.find(quote)?;
                return Some(body[..end].to_string());
            }
        }
        rest = after;
    }
}

/// Byte index of the `>` ending a tag, ignoring `>` inside quoted values.
fn tag_end(tag: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    for (index, ch) in tag.char_indices() {
        match quote {
            Some(open) if ch == open => quote = None,
            Some(_) => {}
            None => match ch {
                '"' | '\'' => quote = Some(ch),
                '>' => return Some(index),
                _ => {}
            },
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEFAULT: &str = r#"<resources>
    <!-- <string name="commented">ignored</string> -->
    <string name="app_name">Demo</string>
    <string name="greeting">Hello</string>
    <string-array name="planets">
        <item>Mercury</item>
        <item>Venus</item>
    </string-array>
    <string name="farewell">Bye</string>
</resources>"#;

    const GERMAN: &str = r#"<resources>
    <string name="app_name">Demo DE</string>
    <string name="greeting">Hallo</string>
</resources>"#;

    #[test]
    fn parses_two_locales_and_skips_comments_and_arrays() {
        let german = parse("res/values-de/strings.xml", GERMAN);
        assert_eq!(german.len(), 2);
        assert_eq!(german[0].locale, "de");
        assert_eq!(german[0].key, "app_name");
        assert_eq!(german[0].value, "Demo DE");
        assert_eq!(german[0].path, "res/values-de/strings.xml");
        assert_eq!(german[0].line, 2);

        let default = parse("res/values/strings.xml", DEFAULT);
        let keys: Vec<&str> = default.iter().map(|item| item.key.as_str()).collect();
        assert_eq!(keys, vec!["app_name", "greeting", "farewell"]);
        assert_eq!(default[2].line, 9);
    }

    #[test]
    fn locale_codes_come_from_values_directories() {
        assert_eq!(locale_of("res/values/strings.xml"), "");
        assert_eq!(locale_of("res/values-de/strings.xml"), "de");
        assert_eq!(locale_of("res/values-de-rDE/strings.xml"), "de-rDE");
        assert_eq!(locale_of(r"res\values-fr\strings.xml"), "fr");
    }

    #[test]
    fn table_merges_files_by_key() {
        let rows = table(&[
            ("res/values/strings.xml".to_string(), DEFAULT),
            ("res/values-de/strings.xml".to_string(), GERMAN),
        ]);
        let keys: Vec<&str> = rows.iter().map(|row| row.key.as_str()).collect();
        assert_eq!(keys, vec!["app_name", "farewell", "greeting"]);
        assert_eq!(
            rows[0].values,
            vec![
                (String::new(), "Demo".to_string()),
                ("de".to_string(), "Demo DE".to_string()),
            ]
        );

        // A locale repeated across files keeps the last file's value.
        let repeated = table(&[
            (
                "a/values-de/strings.xml".to_string(),
                "<string name=\"x\">one</string>",
            ),
            (
                "b/values-de/strings.xml".to_string(),
                "<string name=\"x\">two</string>",
            ),
        ]);
        assert_eq!(
            repeated[0].values,
            vec![("de".to_string(), "two".to_string())]
        );
    }

    #[test]
    fn locales_are_a_sorted_union_with_default_first() {
        let rows = table(&[
            ("res/values/strings.xml".to_string(), DEFAULT),
            ("res/values-de/strings.xml".to_string(), GERMAN),
            (
                "res/values-fr/strings.xml".to_string(),
                "<string name=\"app_name\">Demo FR</string>",
            ),
        ]);
        assert_eq!(locales(&rows), vec!["", "de", "fr"]);
    }

    #[test]
    fn missing_lists_keys_without_a_value_for_the_locale() {
        let rows = table(&[
            ("res/values/strings.xml".to_string(), DEFAULT),
            ("res/values-de/strings.xml".to_string(), GERMAN),
        ]);
        assert_eq!(missing(&rows, "de"), vec!["farewell"]);
        assert!(missing(&rows, "").is_empty());
    }

    #[test]
    fn missing_rows_sorted_keys_for_locale() {
        let rows = table(&[
            ("res/values/strings.xml".to_string(), DEFAULT),
            ("res/values-de/strings.xml".to_string(), GERMAN),
        ]);
        assert_eq!(missing_rows(&rows, "de"), vec!["farewell"]);
        assert!(missing_rows(&rows, "").is_empty());
        // A locale with no column at all misses every key.
        assert_eq!(
            missing_rows(&rows, "fr"),
            vec!["app_name", "farewell", "greeting"]
        );

        // Unsorted input still comes back sorted.
        let mut shuffled = rows.clone();
        shuffled.reverse();
        assert_eq!(
            missing_rows(&shuffled, "fr"),
            vec!["app_name", "farewell", "greeting"]
        );
    }

    #[test]
    fn empty_values_count_as_missing() {
        let rows = table(&[(
            "res/values-de/strings.xml".to_string(),
            "<string name=\"a\"></string><string name=\"b\">B</string>",
        )]);
        assert_eq!(missing_rows(&rows, "de"), vec!["a"]);
    }

    #[test]
    fn filter_missing_returns_rows_in_table_order() {
        let rows = table(&[
            ("res/values/strings.xml".to_string(), DEFAULT),
            ("res/values-de/strings.xml".to_string(), GERMAN),
        ]);
        let keys: Vec<&str> = filter_missing(&rows, "de")
            .iter()
            .map(|row| row.key.as_str())
            .collect();
        assert_eq!(keys, vec!["farewell"]);
        assert!(filter_missing(&rows, "").is_empty());
        assert_eq!(filter_missing(&rows, "fr").len(), 3);
    }

    #[test]
    fn missing_summary_counts_per_locale_sorted() {
        let rows = table(&[
            ("res/values/strings.xml".to_string(), DEFAULT),
            ("res/values-de/strings.xml".to_string(), GERMAN),
        ]);
        // de misses one key, the default locale misses none.
        assert_eq!(
            missing_summary(&rows),
            vec![("de".to_string(), 1), (String::new(), 0)]
        );
        assert!(missing_summary(&[]).is_empty());

        // Equal counts fall back to the locale name, `""` first.
        let mixed = table(&[
            (
                "res/values/strings.xml".to_string(),
                "<string name=\"k\">K</string>",
            ),
            (
                "res/values-fr/strings.xml".to_string(),
                "<string name=\"other\">O</string>",
            ),
            (
                "res/values-de/strings.xml".to_string(),
                "<string name=\"third\">T</string>",
            ),
        ]);
        // Three keys, one value per locale: each locale misses two.
        assert_eq!(
            missing_summary(&mixed),
            vec![
                (String::new(), 2),
                ("de".to_string(), 2),
                ("fr".to_string(), 2),
            ]
        );
    }

    #[test]
    fn fill_missing_adds_the_locale_column_to_every_missing_row() {
        let mut rows = table(&[
            ("res/values/strings.xml".to_string(), DEFAULT),
            ("res/values-de/strings.xml".to_string(), GERMAN),
        ]);
        assert_eq!(fill_missing(&mut rows, "de", "TODO"), 1);
        let farewell = rows.iter().find(|row| row.key == "farewell").unwrap();
        assert_eq!(
            farewell.values,
            vec![
                (String::new(), "Bye".to_string()),
                ("de".to_string(), "TODO".to_string()),
            ]
        );
        // Nothing left to fill for that locale.
        assert_eq!(fill_missing(&mut rows, "de", "TODO"), 0);

        // A new column is inserted in sorted position.
        assert_eq!(fill_missing(&mut rows, "fr", "FR"), 3);
        let app_name = rows.iter().find(|row| row.key == "app_name").unwrap();
        let codes: Vec<&str> = app_name
            .values
            .iter()
            .map(|(code, _)| code.as_str())
            .collect();
        assert_eq!(codes, vec!["", "de", "fr"]);
    }

    #[test]
    fn fill_missing_replaces_empty_values() {
        let mut rows = table(&[(
            "res/values-de/strings.xml".to_string(),
            "<string name=\"a\"></string>",
        )]);
        assert_eq!(fill_missing(&mut rows, "de", "A"), 1);
        assert_eq!(rows[0].values, vec![("de".to_string(), "A".to_string())]);
    }

    #[test]
    fn set_value_updates_existing_and_rejects_unknown_keys() {
        let mut rows = table(&[("res/values/strings.xml".to_string(), DEFAULT)]);
        assert!(set_value(&mut rows, "greeting", "de", "Hallo"));
        let greeting = rows.iter().find(|row| row.key == "greeting").unwrap();
        assert_eq!(
            greeting.values,
            vec![
                (String::new(), "Hello".to_string()),
                ("de".to_string(), "Hallo".to_string()),
            ]
        );
        assert!(!set_value(&mut rows, "unknown", "de", "x"));
    }

    #[test]
    fn save_plan_reports_only_changed_values() {
        let files = vec![
            ("res/values/strings.xml".to_string(), DEFAULT),
            ("res/values-de/strings.xml".to_string(), GERMAN),
        ];
        let mut rows = table(&files);
        assert!(save_plan(&rows, &files).is_empty());

        assert!(set_value(&mut rows, "greeting", "de", "Guten Tag"));
        assert_eq!(
            save_plan(&rows, &files),
            vec![(
                "res/values-de/strings.xml".to_string(),
                3,
                "Guten Tag".to_string()
            )]
        );
    }

    #[test]
    fn escapes_xml_and_keeps_edge_quotes_android_style() {
        assert_eq!(escape("a & b < c > d"), "a &amp; b &lt; c &gt; d");
        assert_eq!(escape("it's"), "it&apos;s");
        assert_eq!(escape("say \"hi\" now"), "say &quot;hi&quot; now");
        assert_eq!(escape("\"padded\""), "\\\"padded\\\"");
    }

    #[test]
    fn multi_line_values_collapse_to_one_space() {
        let text = "<resources>\n<string name=\"multi\">Hello\n    world</string>\n</resources>";
        let parsed = parse("res/values/strings.xml", text);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].value, "Hello world");
        assert_eq!(parsed[0].line, 2);
    }

    #[test]
    fn configuration_qualifiers_are_not_locales() {
        assert_eq!(locale_of("res/values-night/strings.xml"), "");
        assert_eq!(locale_of("res/values-v21/strings.xml"), "");
        assert_eq!(locale_of("res/values-land/strings.xml"), "");
        assert_eq!(locale_of("res/values-sw600dp/strings.xml"), "");
        assert_eq!(locale_of("res/values-de-night/strings.xml"), "de");
        assert_eq!(locale_of("res/values-fr-rCA-v21/strings.xml"), "fr-rCA");
        assert_eq!(locale_of("res/values-b+sr+Latn/strings.xml"), "b+sr+Latn");
    }

    #[test]
    fn configuration_variants_share_the_default_locale() {
        let rows = table(&[
            (
                "res/values-night/strings.xml".to_string(),
                "<string name=\"app_name\">Night</string>\n<string name=\"night_only\">N</string>",
            ),
            (
                "res/values/strings.xml".to_string(),
                "<string name=\"app_name\">Demo</string>",
            ),
        ]);
        assert_eq!(locales(&rows), vec![""]);
        // The plain values directory is canonical, whatever order it arrives.
        let app_name = rows.iter().find(|row| row.key == "app_name").unwrap();
        assert_eq!(app_name.values, vec![(String::new(), "Demo".to_string())]);
        // A key declared only in a configuration variant is still default.
        let night_only = rows.iter().find(|row| row.key == "night_only").unwrap();
        assert_eq!(night_only.values, vec![(String::new(), "N".to_string())]);
    }

    #[test]
    fn identifies_each_untranslated_key_for_a_locale() {
        let files = [
            (
                "res/values/strings.xml".to_string(),
                "<resources>\n    <string name=\"app_name\">Demo</string>\n    <string name=\"greeting\">Hello</string>\n    <string name=\"farewell\">Bye</string>\n</resources>",
            ),
            (
                "res/values-de/strings.xml".to_string(),
                "<resources>\n    <string name=\"greeting\">Hallo</string>\n</resources>",
            ),
            (
                "res/values-night/strings.xml".to_string(),
                "<resources>\n    <string name=\"app_name\">Demo Night</string>\n</resources>",
            ),
        ];
        let rows = table(&files);
        assert_eq!(locales(&rows), vec!["", "de"]);
        assert_eq!(missing(&rows, "de"), vec!["app_name", "farewell"]);
        let identified: Vec<String> = filter_missing(&rows, "de")
            .iter()
            .map(|row| row.key.clone())
            .collect();
        assert_eq!(identified, vec!["app_name", "farewell"]);
        // Each identified row carries the values it does have, so the dialog
        // can show the key together with its known translations.
        assert_eq!(
            filter_missing(&rows, "de")[0].values,
            vec![(String::new(), "Demo".to_string())]
        );
        assert_eq!(
            missing_summary(&rows),
            vec![("de".to_string(), 2), (String::new(), 0)]
        );
    }

    #[test]
    fn visible_locales_keeps_the_default_column_next_to_the_filtered_language() {
        let rows = table(&[
            (
                "res/values/strings.xml".to_string(),
                "<string name=\"a\">A</string>",
            ),
            (
                "res/values-de/strings.xml".to_string(),
                "<string name=\"a\">A DE</string>",
            ),
            (
                "res/values-fr/strings.xml".to_string(),
                "<string name=\"a\">A FR</string>",
            ),
        ]);
        assert_eq!(visible_locales(&rows, "de"), vec!["", "de"]);
        // The filter is case-insensitive and matches substrings.
        assert_eq!(visible_locales(&rows, "DE"), vec!["", "de"]);
        assert_eq!(visible_locales(&rows, "fr"), vec!["", "fr"]);
        // No filter shows every column; no match still shows the default.
        assert_eq!(visible_locales(&rows, ""), vec!["", "de", "fr"]);
        assert_eq!(visible_locales(&rows, "ja"), vec![""]);
        assert!(visible_locales(&[], "de").is_empty());
    }

    #[test]
    fn visible_locales_matches_a_regional_code() {
        let rows = table(&[
            (
                "res/values/strings.xml".to_string(),
                "<string name=\"a\">A</string>",
            ),
            (
                "res/values-de-rDE/strings.xml".to_string(),
                "<string name=\"a\">A DE</string>",
            ),
        ]);
        assert_eq!(visible_locales(&rows, "de"), vec!["", "de-rDE"]);
    }
}
