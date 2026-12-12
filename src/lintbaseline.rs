//! Lint baseline management for the inspection panel.
//!
//! Android lint records accepted findings in a baseline file so a project can
//! stay clean while old debt is paid down. Matching uses the issue id and the
//! file path, never the line: editing unrelated code shifts line numbers, and
//! a finding that moved is still the same finding. Anything not in the
//! baseline is a newly introduced regression the user should see.
//!
//! Baseline XML is machine-written and flat, so it is read with a small
//! attribute scanner instead of a full parser. Everything here is `std`-only.

/// One accepted finding: an issue id anchored at a file and line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaselineEntry {
    /// Lint issue id, such as `HardcodedText`.
    pub id: String,
    /// Project-relative file path exactly as lint reports it.
    pub path: String,
    /// 1-based line, kept for display and for exact de-duplication.
    pub line: usize,
}

/// Read every `<location>` of every `<issue>` in a lint baseline.
///
/// One entry is produced per location, repeating the issue id: a single issue
/// can be reported at several places, and each place is what the baseline
/// suppresses. Locations without a `file` attribute cannot be matched, so
/// they are skipped; a malformed `line` becomes 0 instead of dropping the
/// entry, because matching ignores the line anyway.
pub fn parse_baseline(xml: &str) -> Vec<BaselineEntry> {
    let mut out = Vec::new();
    let mut rest = xml;

    while let Some(start) = find_tag(rest, "issue") {
        let issue = &rest[start..];
        let Some(tag_end) = issue.find('>') else {
            break;
        };
        let id = attr(&issue[..tag_end], "id");
        let body_start = tag_end + 1;
        let (body, next) = match issue[body_start..].find("</issue>") {
            Some(close) => (
                &issue[body_start..body_start + close],
                &issue[body_start + close + "</issue>".len()..],
            ),
            // An unterminated issue still owns every location after it.
            None => (&issue[body_start..], ""),
        };
        if let Some(id) = id {
            collect_locations(body, &id, &mut out);
        }
        rest = next;
    }

    out
}

/// Append one entry per `<location>` in an issue body.
fn collect_locations(body: &str, id: &str, out: &mut Vec<BaselineEntry>) {
    let mut rest = body;

    while let Some(start) = find_tag(rest, "location") {
        let location = &rest[start..];
        let Some(tag_end) = location.find('>') else {
            break;
        };
        let tag = &location[..tag_end];
        if let Some(path) = attr(tag, "file") {
            let line = attr(tag, "line")
                .and_then(|value| value.parse().ok())
                .unwrap_or(0);
            out.push(BaselineEntry {
                id: id.to_string(),
                path,
                line,
            });
        }
        rest = &location[tag_end + 1..];
    }
}

/// Whether `entry` is already accepted by `baseline`.
///
/// The line is deliberately ignored: the same issue in the same file is the
/// same finding even after surrounding edits move it.
pub fn known(entry: &BaselineEntry, baseline: &[BaselineEntry]) -> bool {
    is_known(&entry.id, &entry.path, baseline)
}

/// The issues that are not accepted yet, in input order.
pub fn new_issues<'a>(
    issues: &'a [(String, String, usize)],
    baseline: &[BaselineEntry],
) -> Vec<&'a (String, String, usize)> {
    issues
        .iter()
        .filter(|issue| !is_known(&issue.0, &issue.1, baseline))
        .collect()
}

/// Serialize entries as a lint baseline, sorted by id, path and line.
///
/// One `<issue>` element is written per entry, matching how
/// [`parse_baseline`] reads the file back. The document ends with a newline
/// so it can be concatenated safely.
pub fn to_xml(entries: &[BaselineEntry]) -> String {
    let mut sorted = entries.to_vec();
    sort_entries(&mut sorted);

    let mut out = String::new();
    for entry in &sorted {
        out.push_str("<issue id=\"");
        escape_attr(&mut out, &entry.id);
        out.push_str("\"><location file=\"");
        escape_attr(&mut out, &entry.path);
        out.push_str("\" line=\"");
        out.push_str(&entry.line.to_string());
        out.push_str("\"/></issue>\n");
    }
    out
}

/// Union two baselines, dropping exact duplicates and re-sorting.
///
/// Identity here is `(id, path, line)`, not `(id, path)`: merging must not
/// silently forget a second location of the same issue.
pub fn merge(old: &[BaselineEntry], new: &[BaselineEntry]) -> Vec<BaselineEntry> {
    let mut merged: Vec<BaselineEntry> = old.iter().chain(new).cloned().collect();
    sort_entries(&mut merged);
    merged.dedup();
    merged
}

/// `"N known, M new"` for the inspection panel header.
pub fn summary(baseline: &[BaselineEntry], issues: &[(String, String, usize)]) -> String {
    let new = new_issues(issues, baseline).len();
    let known = issues.len() - new;
    format!("{known} known, {new} new")
}

/// Baseline extended with every current issue, so the next lint run is quiet.
pub fn suppress_all(
    issues: &[(String, String, usize)],
    baseline: &[BaselineEntry],
) -> Vec<BaselineEntry> {
    let added: Vec<BaselineEntry> = issues
        .iter()
        .map(|(id, path, line)| BaselineEntry {
            id: id.clone(),
            path: path.clone(),
            line: *line,
        })
        .collect();
    merge(baseline, &added)
}

/// Match by id and path only: line numbers move when unrelated code is edited.
fn is_known(id: &str, path: &str, baseline: &[BaselineEntry]) -> bool {
    baseline
        .iter()
        .any(|entry| entry.id == id && entry.path == path)
}

/// Canonical baseline order: id, then path, then line.
fn sort_entries(entries: &mut [BaselineEntry]) {
    entries.sort_by(|a, b| (&a.id, &a.path, a.line).cmp(&(&b.id, &b.path, b.line)));
}

/// Byte offset of `<name` followed by whitespace, `>` or `/`.
fn find_tag(text: &str, name: &str) -> Option<usize> {
    let needle = format!("<{name}");
    let mut from = 0;

    while let Some(rel) = text[from..].find(&needle) {
        let pos = from + rel;
        let after = text.as_bytes().get(pos + needle.len()).copied();
        if matches!(
            after,
            None | Some(b'>') | Some(b'/') | Some(b' ') | Some(b'\t') | Some(b'\r') | Some(b'\n')
        ) {
            return Some(pos);
        }
        from = pos + 1;
    }
    None
}

/// Value of attribute `name` inside one tag, or `None`.
///
/// Names are matched as whole words so `id` cannot match the tail of
/// `android:id`, and values are unescaped like a real XML parser would.
fn attr(tag: &str, name: &str) -> Option<String> {
    let bytes = tag.as_bytes();
    let mut from = 0;

    while let Some(rel) = tag[from..].find(name) {
        let pos = from + rel;
        from = pos + name.len();

        // A previous name byte means this is the tail of a longer attribute.
        if pos > 0 && is_attr_name_byte(bytes[pos - 1]) {
            continue;
        }
        let mut cursor = pos + name.len();
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if bytes.get(cursor) != Some(&b'=') {
            continue;
        }
        cursor += 1;
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        let quote = match bytes.get(cursor) {
            Some(b'"') => b'"',
            Some(b'\'') => b'\'',
            _ => continue,
        };
        let start = cursor + 1;
        match bytes[start..].iter().position(|&byte| byte == quote) {
            Some(len) => return Some(unescape(&tag[start..start + len])),
            // Unterminated quote: no value can be trusted.
            None => return None,
        }
    }
    None
}

/// Attribute names are ASCII words joined by `-`, `_`, `:` or `.`.
fn is_attr_name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b':' | b'.')
}

/// Append `value` escaped for a double-quoted XML attribute.
fn escape_attr(out: &mut String, value: &str) {
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            other => out.push(other),
        }
    }
}

/// Decode the five predefined XML entities; unknown text is kept verbatim.
fn unescape(value: &str) -> String {
    if !value.contains('&') {
        return value.to_string();
    }

    let entities: [(&str, char); 5] = [
        ("&amp;", '&'),
        ("&lt;", '<'),
        ("&gt;", '>'),
        ("&quot;", '"'),
        ("&apos;", '\''),
    ];
    let mut out = String::with_capacity(value.len());
    let mut rest = value;

    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        rest = &rest[pos..];
        match entities.iter().find(|&&(entity, _)| rest.starts_with(entity)) {
            Some(&(entity, ch)) => {
                out.push(ch);
                rest = &rest[entity.len()..];
            }
            None => {
                // Not an entity we know: keep the ampersand as data.
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, path: &str, line: usize) -> BaselineEntry {
        BaselineEntry {
            id: id.to_string(),
            path: path.to_string(),
            line,
        }
    }

    fn issue(id: &str, path: &str, line: usize) -> (String, String, usize) {
        (id.to_string(), path.to_string(), line)
    }

    const BASELINE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<lint>
  <issue id="HardcodedText" severity="warning">
    <location file="res/layout/main.xml" line="12" column="9"/>
    <location file="res/layout/detail.xml" line="34"/>
  </issue>
  <issue id="UnusedResources">
    <location file="res/values/strings.xml" line="7"/>
  </issue>
</lint>"#;

    #[test]
    fn parse_baseline_repeats_id_for_every_location() {
        let parsed = parse_baseline(BASELINE);
        assert_eq!(
            parsed,
            vec![
                entry("HardcodedText", "res/layout/main.xml", 12),
                entry("HardcodedText", "res/layout/detail.xml", 34),
                entry("UnusedResources", "res/values/strings.xml", 7),
            ]
        );
    }

    #[test]
    fn known_matches_id_and_path_but_ignores_line() {
        let baseline = vec![entry("HardcodedText", "res/layout/main.xml", 12)];
        // Same finding after an unrelated edit moved it down.
        assert!(known(
            &entry("HardcodedText", "res/layout/main.xml", 99),
            &baseline
        ));
        assert!(!known(
            &entry("UnusedResources", "res/layout/main.xml", 12),
            &baseline
        ));
        assert!(!known(
            &entry("HardcodedText", "res/layout/other.xml", 12),
            &baseline
        ));
    }

    #[test]
    fn new_issues_keeps_only_unbaselined_findings() {
        let baseline = vec![entry("HardcodedText", "res/layout/main.xml", 12)];
        let issues = vec![
            issue("HardcodedText", "res/layout/main.xml", 40),
            issue("UnusedResources", "res/values/strings.xml", 7),
        ];
        assert_eq!(new_issues(&issues, &baseline), vec![&issues[1]]);
    }

    #[test]
    fn to_xml_sorts_by_id_path_line() {
        let entries = vec![
            entry("UnusedResources", "res/b.xml", 2),
            entry("HardcodedText", "res/z.xml", 9),
            entry("HardcodedText", "res/a.xml", 5),
            entry("HardcodedText", "res/a.xml", 3),
        ];
        let expected = concat!(
            "<issue id=\"HardcodedText\"><location file=\"res/a.xml\" line=\"3\"/></issue>\n",
            "<issue id=\"HardcodedText\"><location file=\"res/a.xml\" line=\"5\"/></issue>\n",
            "<issue id=\"HardcodedText\"><location file=\"res/z.xml\" line=\"9\"/></issue>\n",
            "<issue id=\"UnusedResources\"><location file=\"res/b.xml\" line=\"2\"/></issue>\n",
        );
        assert_eq!(to_xml(&entries), expected);
    }

    #[test]
    fn xml_round_trips_through_parse() {
        let entries = vec![
            entry("A", "res/a&b.xml", 1),
            entry("B", "res/b.xml", 2),
        ];
        assert_eq!(parse_baseline(&to_xml(&entries)), entries);
    }

    #[test]
    fn merge_dedupes_exact_entries_and_sorts() {
        let old = vec![entry("b", "y", 2), entry("a", "x", 1)];
        let new = vec![
            entry("b", "y", 2),
            entry("a", "x", 1),
            entry("b", "y", 3),
        ];
        assert_eq!(
            merge(&old, &new),
            vec![
                entry("a", "x", 1),
                entry("b", "y", 2),
                entry("b", "y", 3),
            ]
        );
    }

    #[test]
    fn summary_counts_known_and_new() {
        let baseline = vec![entry("HardcodedText", "res/layout/main.xml", 12)];
        let issues = vec![
            issue("HardcodedText", "res/layout/main.xml", 40),
            issue("UnusedResources", "res/values/strings.xml", 7),
            issue("UnusedResources", "res/values/colors.xml", 3),
        ];
        assert_eq!(summary(&baseline, &issues), "1 known, 2 new");
    }

    #[test]
    fn suppress_all_grows_baseline_and_is_idempotent() {
        let baseline = vec![entry("HardcodedText", "res/layout/main.xml", 12)];
        let issues = vec![
            issue("HardcodedText", "res/layout/main.xml", 40),
            issue("UnusedResources", "res/values/strings.xml", 7),
        ];
        let suppressed = suppress_all(&issues, &baseline);
        // The stale line from the old baseline stays: merge identity is the
        // exact triple, and both current issues are added next to it.
        assert_eq!(suppressed.len(), 3);
        assert!(suppressed.contains(&entry("HardcodedText", "res/layout/main.xml", 40)));
        assert!(suppressed.contains(&entry(
            "UnusedResources",
            "res/values/strings.xml",
            7
        )));
        assert_eq!(suppress_all(&issues, &suppressed), suppressed);
    }

    #[test]
    fn empty_inputs_stay_empty() {
        assert!(parse_baseline("").is_empty());
        assert!(parse_baseline("<lint></lint>").is_empty());
        assert_eq!(to_xml(&[]), "");
        assert!(merge(&[], &[]).is_empty());
        assert_eq!(summary(&[], &[]), "0 known, 0 new");
        assert!(suppress_all(&[], &[]).is_empty());
        assert!(!known(&entry("a", "b", 1), &[]));
        assert!(new_issues(&[], &[]).is_empty());
    }
}
