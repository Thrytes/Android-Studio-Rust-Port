//! Layout snapshots: freeze the current UI hierarchy for offline inspection.
//!
//! A capture is plain text: a header line with the capture time and device,
//! followed by XML lines until the next header.
//!
//! ```text
//! --- snapshot at 1720000000 on Pixel 10a ---
//! <LinearLayout>
//!   <TextView />
//! </LinearLayout>
//! ```
//!
//! Each capture is saved as `layout-<taken_at>.xml`, so disconnecting the phone
//! never loses the view that was on screen. Everything here is std only and
//! never needs a device once the snapshot exists.

/// One frozen view hierarchy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    /// Unix seconds from the header.
    pub taken_at: u64,
    /// Device name from the header, or `saved` when only a stored file remains.
    pub device: String,
    /// The XML lines, joined with `\n`.
    pub xml: String,
}

const HEADER_PREFIX: &str = "--- snapshot at ";
const HEADER_SUFFIX: &str = " ---";

/// Parse every capture block in `text`.
///
/// Lines before the first header belong to no capture and are ignored.
pub fn parse(text: &str) -> Vec<Snapshot> {
    let mut snapshots = Vec::new();
    let mut current: Option<(u64, String, Vec<String>)> = None;

    for line in text.lines() {
        // Captures may be pasted from Windows tools, so drop the CR of CRLF
        // before storing lines; the saved form is always LF.
        let line = line.strip_suffix('\r').unwrap_or(line);
        if let Some((taken_at, device)) = parse_header(line) {
            flush(&mut snapshots, &mut current);
            current = Some((taken_at, device, Vec::new()));
        } else if let Some((_, _, xml)) = current.as_mut() {
            xml.push(line.to_string());
        }
    }
    flush(&mut snapshots, &mut current);
    snapshots
}

/// Close the capture in progress, trimming the blank separator lines that
/// often sit between two headers.
fn flush(snapshots: &mut Vec<Snapshot>, current: &mut Option<(u64, String, Vec<String>)>) {
    let Some((taken_at, device, mut xml)) = current.take() else {
        return;
    };
    while xml.last().is_some_and(|line| line.is_empty()) {
        xml.pop();
    }
    snapshots.push(Snapshot {
        taken_at,
        device,
        xml: xml.join("\n"),
    });
}

/// Parse `--- snapshot at <seconds> on <device> ---`.
fn parse_header(line: &str) -> Option<(u64, String)> {
    let body = line
        .trim()
        .strip_prefix(HEADER_PREFIX)?
        .strip_suffix(HEADER_SUFFIX)?;
    let (taken_at, device) = body.split_once(" on ")?;
    let taken_at = taken_at.trim().parse().ok()?;
    let device = device.trim();
    if device.is_empty() {
        return None;
    }
    Some((taken_at, device.to_string()))
}

/// Stored path for a capture: `<dir>/layout-<taken_at>.xml`.
///
/// Paths are returned with forward slashes regardless of the separator the
/// caller used, so a path saved on Windows still compares equal to one
/// displayed elsewhere.
pub fn save(snapshot: &Snapshot, dir: &str) -> String {
    let dir = dir.trim_end_matches(['/', '\\']).replace('\\', "/");
    let name = format!("layout-{}.xml", snapshot.taken_at);
    if dir.is_empty() {
        name
    } else {
        format!("{dir}/{name}")
    }
}

/// File content for a capture: its header line followed by the XML.
///
/// [`parse`] reads the result back to the same snapshot, so a capture can be
/// written and reopened after the device is gone.
pub fn stored(snapshot: &Snapshot) -> String {
    format!(
        "{} {} on {} ---\n{}",
        HEADER_PREFIX.trim_end(),
        snapshot.taken_at,
        snapshot.device,
        snapshot.xml
    )
}

/// Recover a capture from stored `(path, content)` pairs.
///
/// `name` may be the full path, the file name, or a bare timestamp. Matching is
/// on whole path components (case-insensitive), so `layout-1.xml` never picks
/// `layout-10.xml`. The timestamp comes from the `layout-<timestamp>.xml` path;
/// a file without a header is labelled `saved` because its device is unknown.
pub fn load(files: &[(String, String)], name: &str) -> Option<Snapshot> {
    let wanted = normalized_name(name);
    files
        .iter()
        .find(|(path, _)| same_stored(path, &wanted))
        .and_then(|(path, content)| load_one(path, content))
}

/// Every stored capture, newest first, one per timestamp.
pub fn all(files: &[(String, String)]) -> Vec<Snapshot> {
    let mut snapshots: Vec<Snapshot> = files
        .iter()
        .filter_map(|(path, content)| load_one(path, content))
        .collect();
    snapshots.sort_by_key(|a| std::cmp::Reverse(a.taken_at));
    snapshots.dedup_by_key(|snapshot| snapshot.taken_at);
    snapshots
}

/// One stored file, header optional.
fn load_one(path: &str, content: &str) -> Option<Snapshot> {
    let (header_taken_at, device, xml) = split_stored(content);
    let taken_at = timestamp_from(path).or(header_taken_at)?;
    Some(Snapshot {
        taken_at,
        device,
        xml,
    })
}

/// Whether a stored path names the wanted path or file name.
fn same_stored(path: &str, wanted: &str) -> bool {
    let path = path.replace('\\', "/").to_ascii_lowercase();
    let wanted = wanted.to_ascii_lowercase();
    path == wanted || path.ends_with(&format!("/{wanted}"))
}

/// Normalize what the caller asked for: separators, and a bare timestamp
/// shorthand for the saved file name.
fn normalized_name(name: &str) -> String {
    let name = name.replace('\\', "/");
    if !name.is_empty() && name.chars().all(|c| c.is_ascii_digit()) {
        format!("layout-{name}.xml")
    } else {
        name
    }
}

/// Extract `<timestamp>` from the first `layout-<timestamp>.xml` in `path`.
fn timestamp_from(path: &str) -> Option<u64> {
    let mut rest = path;
    while let Some(index) = rest.find("layout-") {
        rest = &rest[index + "layout-".len()..];
        if let Some((digits, _)) = rest.split_once(".xml") {
            if let Ok(taken_at) = digits.parse() {
                return Some(taken_at);
            }
        }
    }
    None
}

/// Split stored content into an optional header timestamp, a device and XML.
fn split_stored(content: &str) -> (Option<u64>, String, String) {
    let mut lines = content.lines();
    if let Some(first) = lines.next() {
        if let Some((taken_at, device)) = parse_header(first) {
            let xml = lines.collect::<Vec<_>>().join("\n");
            return (Some(taken_at), device, xml);
        }
    }
    (None, "saved".to_string(), content.to_string())
}

/// One-line overview: `snapshot <taken_at> from <device>, <n> line(s)`.
pub fn summary(snapshot: &Snapshot) -> String {
    format!(
        "snapshot {} from {}, {} line(s)",
        snapshot.taken_at,
        snapshot.device,
        snapshot.xml.lines().count()
    )
}

/// Line diff between two captures: `- line` for removed, `+ line` for added,
/// in the order the changes occur.
///
/// Uses a longest-common-subsequence table so unchanged lines stay anchored
/// even when lines were inserted in the middle. Snapshots are small, so the
/// quadratic table is fine.
pub fn diff(a: &Snapshot, b: &Snapshot) -> Vec<String> {
    let left: Vec<&str> = a.xml.lines().collect();
    let right: Vec<&str> = b.xml.lines().collect();

    let mut table = vec![vec![0usize; right.len() + 1]; left.len() + 1];
    for i in (0..left.len()).rev() {
        for j in (0..right.len()).rev() {
            table[i][j] = if left[i] == right[j] {
                table[i + 1][j + 1] + 1
            } else {
                table[i + 1][j].max(table[i][j + 1])
            };
        }
    }

    let mut changes = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < left.len() && j < right.len() {
        if left[i] == right[j] {
            i += 1;
            j += 1;
        } else if table[i + 1][j] >= table[i][j + 1] {
            changes.push(format!("- {}", left[i]));
            i += 1;
        } else {
            changes.push(format!("+ {}", right[j]));
            j += 1;
        }
    }
    for line in &left[i..] {
        changes.push(format!("- {line}"));
    }
    for line in &right[j..] {
        changes.push(format!("+ {line}"));
    }
    changes
}

/// Whether the snapshot can be inspected right now.
///
/// Always true: a snapshot is frozen text, so disconnecting the phone cannot
/// take it away. `connected` is accepted so callers can ask the same question
/// in both states without branching.
pub fn offline_available(snapshot: &Snapshot, connected: bool) -> bool {
    let _ = (snapshot, connected);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(taken_at: u64, device: &str, xml: &str) -> Snapshot {
        Snapshot {
            taken_at,
            device: device.to_string(),
            xml: xml.to_string(),
        }
    }

    #[test]
    fn parse_one() {
        let text = "\
--- snapshot at 1720000000 on Pixel 10a ---
<LinearLayout>
  <TextView />
</LinearLayout>";
        let snapshots = parse(text);
        assert_eq!(
            snapshots,
            vec![snapshot(
                1720000000,
                "Pixel 10a",
                "<LinearLayout>\n  <TextView />\n</LinearLayout>"
            )]
        );
    }

    #[test]
    fn parse_two() {
        let text = "\
--- snapshot at 1 on A ---
<a>
--- snapshot at 2 on B ---
<b>
<c>";
        let snapshots = parse(text);
        assert_eq!(snapshots.len(), 2);
        assert_eq!(snapshots[0], snapshot(1, "A", "<a>"));
        assert_eq!(snapshots[1], snapshot(2, "B", "<b>\n<c>"));
    }

    #[test]
    fn parse_empty_text() {
        assert!(parse("").is_empty());
        assert!(parse("no header here\n<xml />").is_empty());
    }

    #[test]
    fn save_path() {
        let captured = snapshot(1720000000, "Pixel 10a", "<a />");
        assert_eq!(
            save(&captured, "captures"),
            "captures/layout-1720000000.xml"
        );
        assert_eq!(
            save(&captured, "C:\\captures\\"),
            "C:/captures/layout-1720000000.xml"
        );
    }

    #[test]
    fn load_found_and_not_found() {
        let files = vec![
            (
                "C:\\captures\\layout-1720000000.xml".to_string(),
                "<a>\n<b>".to_string(),
            ),
            (
                "C:\\captures\\layout-1720000001.xml".to_string(),
                "--- snapshot at 1720000001 on Pixel 10a ---\n<c>".to_string(),
            ),
        ];
        let found = load(&files, "layout-1720000000.xml").expect("stored capture");
        assert_eq!(found, snapshot(1720000000, "saved", "<a>\n<b>"));
        let with_header = load(&files, "1720000001").expect("stored capture");
        assert_eq!(with_header, snapshot(1720000001, "Pixel 10a", "<c>"));
        assert!(load(&files, "layout-99.xml").is_none());
    }

    #[test]
    fn summary_line() {
        let captured = snapshot(1720000000, "Pixel 10a", "<a>\n  <b />\n</a>");
        assert_eq!(
            summary(&captured),
            "snapshot 1720000000 from Pixel 10a, 3 line(s)"
        );
    }

    #[test]
    fn diff_added_removed() {
        let before = snapshot(1, "A", "<a>\n<b>\n<c>");
        let after = snapshot(2, "B", "<a>\n<d>\n<c>");
        assert_eq!(diff(&before, &after), vec!["- <b>", "+ <d>"]);
    }

    #[test]
    fn offline_true_while_disconnected() {
        let captured = snapshot(1720000000, "Pixel 10a", "<a />");
        assert!(offline_available(&captured, false));
        assert!(offline_available(&captured, true));
    }

    #[test]
    fn stored_text_round_trips() {
        let captured = snapshot(1720000000, "Pixel 10a", "<a>\n  <b />\n</a>");
        let text = stored(&captured);
        assert!(text.starts_with("--- snapshot at 1720000000 on Pixel 10a ---\n"));
        assert_eq!(parse(&text), vec![captured]);
    }

    #[test]
    fn load_matches_whole_names_only() {
        let files = vec![
            (
                "C:\\captures\\layout-10.xml".to_string(),
                "<ten>".to_string(),
            ),
            (
                "C:\\captures\\layout-1.xml".to_string(),
                "<one>".to_string(),
            ),
        ];
        assert_eq!(load(&files, "layout-1.xml").unwrap().xml, "<one>");
        assert_eq!(load(&files, "1").unwrap().xml, "<one>");
        assert_eq!(load(&files, "10").unwrap().xml, "<ten>");
        assert!(load(&files, "layout-2.xml").is_none());
    }

    #[test]
    fn all_lists_newest_first_once() {
        let files = vec![
            ("layout-1.xml".to_string(), "<one>".to_string()),
            ("layout-3.xml".to_string(), "<three>".to_string()),
            ("sub/layout-1.xml".to_string(), "<one copy>".to_string()),
            ("layout-2.xml".to_string(), "<two>".to_string()),
        ];
        let snapshots = all(&files);
        let times: Vec<u64> = snapshots.iter().map(|snapshot| snapshot.taken_at).collect();
        assert_eq!(times, vec![3, 2, 1]);
        // One row per timestamp; the first stored file wins.
        assert_eq!(snapshots[2].xml, "<one>");
        assert!(all(&[]).is_empty());
    }
}
