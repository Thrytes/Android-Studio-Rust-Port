//! Manifest merger reports for the merged-manifest viewer.
//!
//! AGP writes `build/outputs/logs/manifest-merger-*.txt` as a decision tree.
//! A line at column zero names a node (`uses-permission#android.permission.INTERNET`,
//! `activity#com.example.MainActivity`, `application`), attribute names are
//! indented below it, and every decision is an action line such as
//! `ADDED from [app] C:\...\AndroidManifest.xml:5:3-64`.
//!
//! The parser flattens that tree: each action line becomes one [`MergerEntry`]
//! carrying the enclosing element, the action word, the origin label (the text
//! inside the brackets, e.g. `app` or `androidx.core:core:1.12.0`) and the
//! source location. Attribute-level context is not represented because the
//! model is flat. Unknown action words, malformed sections, CRLF input and
//! empty input are all tolerated.
//!
//! Self-contained on purpose: std only, no crate references and no external
//! crates, so this module compiles and verifies on its own.

/// One merger decision: an action applied to an element.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MergerEntry {
    /// The element the decision belongs to, e.g.
    /// `uses-permission#android.permission.INTERNET` or `application`.
    pub element: String,
    /// The action word, e.g. `ADDED`, `MERGED` or `REJECTED`.
    pub action: String,
    /// The origin label from `[app]` / `[lib]` / `[android]`, without brackets.
    pub origin: Option<String>,
    /// The source location that follows the origin, e.g. a manifest path and
    /// line range. `None` when the report gives no location.
    pub from: Option<String>,
    /// The destination location when the report records one (`... to [...]`).
    pub to: Option<String>,
}

/// A parsed manifest merger report.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MergerReport {
    /// The application id, when a line such as
    /// `Merging result: applicationId=com.example.app` or
    /// `:app:processDebugManifest ... applicationId=com.example.app` is present.
    pub app_id: Option<String>,
    /// Every decision in file order.
    pub entries: Vec<MergerEntry>,
}

/// Parse the contents of a `manifest-merger-*.txt` report.
///
/// Section headers (non-indented lines), attribute names and action lines are
/// distinguished by shape rather than by a fixed grammar, so truncated or
/// unknown sections are consumed as far as possible instead of being rejected.
pub fn parse(text: &str) -> MergerReport {
    let mut report = MergerReport::default();
    let mut element: Option<String> = None;

    for raw in text.split('\n') {
        let line = raw.trim_end_matches('\r');
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        if report.app_id.is_none() {
            if let Some(id) = app_id_from(trimmed) {
                report.app_id = Some(id);
            }
        }

        // Headers, Gradle task lines and "Merging ..." chatter are not nodes.
        if trimmed.starts_with("--") || trimmed.starts_with("Merging") || trimmed.starts_with(':') {
            continue;
        }

        if let Some((action, rest)) = split_action(trimmed) {
            if let Some(current) = element.as_deref() {
                report
                    .entries
                    .push(build_entry(current.to_string(), action, rest));
            }
            continue;
        }

        if line.starts_with(' ') || line.starts_with('\t') {
            // Attribute names are structural noise, but a "to" continuation
            // carries the destination of the previous decision.
            if let Some(dest) = strip_word(trimmed, "to") {
                if let Some(last) = report.entries.last_mut() {
                    if last.to.is_none() {
                        last.to = destination(dest);
                    }
                }
            }
            continue;
        }

        element = Some(trimmed.to_string());
    }

    report
}

/// Entries whose action is `MERGED` or `REJECTED`, in file order.
pub fn conflicts(report: &MergerReport) -> Vec<&MergerEntry> {
    report
        .entries
        .iter()
        .filter(|entry| {
            entry.action.eq_ignore_ascii_case("MERGED")
                || entry.action.eq_ignore_ascii_case("REJECTED")
        })
        .collect()
}

/// Entries whose origin contains `origin`, case-insensitively.
///
/// This filters on origin only: it does not restrict the action to `ADDED`,
/// so a `MERGED` decision from the same origin is included too.
pub fn added_by<'a>(report: &'a MergerReport, origin: &str) -> Vec<&'a MergerEntry> {
    let needle = origin.to_ascii_lowercase();
    report
        .entries
        .iter()
        .filter(|entry| {
            entry
                .origin
                .as_ref()
                .is_some_and(|value| value.to_ascii_lowercase().contains(&needle))
        })
        .collect()
}

/// A one-line summary such as `42 entries: 10 added, 2 merged, 1 rejected`.
///
/// `added`, `merged` and `rejected` are always named, in that order. Any other
/// action (for example `IMPLIED` or `INJECTED`) is appended alphabetically so
/// the counts still add up to the total.
pub fn summary(report: &MergerReport) -> String {
    let mut added = 0usize;
    let mut merged = 0usize;
    let mut rejected = 0usize;
    let mut others: Vec<(String, usize)> = Vec::new();

    for entry in &report.entries {
        let action = entry.action.to_ascii_uppercase();
        match action.as_str() {
            "ADDED" => added += 1,
            "MERGED" => merged += 1,
            "REJECTED" => rejected += 1,
            _ => {
                let name = action.to_ascii_lowercase();
                if name.is_empty() {
                    continue;
                }
                if let Some(slot) = others.iter_mut().find(|(known, _)| *known == name) {
                    slot.1 += 1;
                } else {
                    others.push((name, 1));
                }
            }
        }
    }

    others.sort_by(|a, b| a.0.cmp(&b.0));

    let mut out = format!(
        "{} entries: {} added, {} merged, {} rejected",
        report.entries.len(),
        added,
        merged,
        rejected
    );
    for (name, count) in others {
        out.push_str(&format!(", {} {}", count, name));
    }
    out
}

/// Split an action line into its action word and the remainder.
///
/// Known actions are always accepted; an unknown word is accepted only when
/// it is uppercase and followed by a `from` clause, so element names such as
/// `manifest` are never mistaken for actions.
fn split_action(line: &str) -> Option<(&str, &str)> {
    let end = line.find(char::is_whitespace).unwrap_or(line.len());
    let word = &line[..end];
    if word.is_empty() || !word.chars().any(|c| c.is_ascii_uppercase()) {
        return None;
    }
    if !word
        .chars()
        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_' || c == '-')
    {
        return None;
    }

    let rest = line[end..].trim_start();
    let known = matches!(
        word,
        "ADDED" | "REMOVED" | "MERGED" | "IMPLIED" | "REJECTED" | "KEPT"
    );
    if known || strip_word(rest, "from").is_some() {
        Some((word, rest))
    } else {
        None
    }
}

/// Build one entry from an action line.
fn build_entry(element: String, action: &str, rest: &str) -> MergerEntry {
    let mut entry = MergerEntry {
        element,
        action: action.to_string(),
        origin: None,
        from: None,
        to: None,
    };

    if let Some(mut tail) = strip_word(rest, "from") {
        // `from [...] src to [...] dst`
        if let Some(index) = tail.find(" to [") {
            entry.to = destination(&tail[index + 4..]);
            tail = tail[..index].trim_end();
        }
        let (origin, path) = parse_origin(tail);
        entry.origin = origin;
        entry.from = path;
    } else if let Some(dest) = strip_word(rest, "to") {
        entry.to = destination(dest);
    }

    entry
}

/// Split `[origin] location` into its parts; a location without brackets is
/// returned as-is with no origin.
fn parse_origin(text: &str) -> (Option<String>, Option<String>) {
    let text = text.trim();
    if let Some(inner) = text.strip_prefix('[') {
        if let Some(close) = inner.find(']') {
            let origin = inner[..close].trim();
            let path = inner[close + 1..].trim();
            return (
                if origin.is_empty() {
                    None
                } else {
                    Some(origin.to_string())
                },
                if path.is_empty() {
                    None
                } else {
                    Some(path.to_string())
                },
            );
        }
    }
    if text.is_empty() {
        (None, None)
    } else {
        (None, Some(text.to_string()))
    }
}

/// The location part of a `to` clause, dropping any destination origin.
fn destination(text: &str) -> Option<String> {
    let (origin, path) = parse_origin(text);
    match (origin, path) {
        (_, Some(path)) => Some(path),
        (Some(origin), None) => Some(origin),
        (None, None) => None,
    }
}

/// Strip a leading word when it is followed by whitespace or the end of input.
fn strip_word<'a>(text: &'a str, word: &str) -> Option<&'a str> {
    let rest = text.strip_prefix(word)?;
    if rest.is_empty() {
        Some(rest)
    } else if rest.starts_with(char::is_whitespace) {
        Some(rest.trim_start())
    } else {
        None
    }
}

/// Extract an application id from a `Merging result:` or Gradle task line.
fn app_id_from(line: &str) -> Option<String> {
    let lower = line.to_ascii_lowercase();
    let index = lower.find("applicationid")?;
    let after = &line[index + "applicationid".len()..];
    let rest = after.trim_start();

    let has_separator = rest.starts_with('=')
        || rest.starts_with(':')
        || rest.starts_with("is ")
        || rest.starts_with("of ");
    let has_context =
        lower.contains("merging result") || lower.contains("process") || lower.contains("applicationid=");
    if !has_separator && !has_context {
        return None;
    }

    let mut rest = rest;
    loop {
        if let Some(next) = rest
            .strip_prefix('=')
            .or_else(|| rest.strip_prefix(':'))
            .or_else(|| rest.strip_prefix("is "))
            .or_else(|| rest.strip_prefix("of "))
        {
            rest = next.trim_start();
        } else {
            break;
        }
    }

    let token = rest.split_whitespace().next()?;
    let token = token.trim_matches(|c: char| {
        matches!(c, '"' | '\'' | ',' | ';' | '(' | ')' | '[' | ']')
    });
    if token.is_empty() {
        None
    } else {
        Some(token.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPORT: &str = r#"Merging result: applicationId=com.example.demo

-- Merging decision tree log ---

manifest
ADDED from [app] C:\dev\demo\app\src\main\AndroidManifest.xml:1:1-24
	package
		ADDED from [app] C:\dev\demo\app\src\main\AndroidManifest.xml:2:3-29
		INJECTED from [app] C:\dev\demo\app\src\main\AndroidManifest.xml
	android:versionCode
		INJECTED from [app] C:\dev\demo\app\src\main\AndroidManifest.xml
application
ADDED from [app] C:\dev\demo\app\src\main\AndroidManifest.xml:5:3-18
	android:name
		ADDED from [app] C:\dev\demo\app\src\main\AndroidManifest.xml:5:15-38
uses-permission#android.permission.INTERNET
ADDED from [app] C:\dev\demo\app\src\main\AndroidManifest.xml:7:3-64
	android:name
		ADDED from [app] C:\dev\demo\app\src\main\AndroidManifest.xml:7:19-56
uses-permission#android.permission.CAMERA
MERGED from [com.example:lib:1.0] C:\libs\lib\AndroidManifest.xml:4:3-50
activity#com.example.MainActivity
ADDED from [app] C:\dev\demo\app\src\main\AndroidManifest.xml:10:3-14
	android:name
		ADDED from [app] C:\dev\demo\app\src\main\AndroidManifest.xml:10:20-52
	android:exported
		MERGED from [app] C:\dev\demo\app\src\main\AndroidManifest.xml:11:5-30
		MERGED from [androidx.core:core:1.12.0] C:\Users\dana\.gradle\caches\modules-2\files-2.1\core-1.12.0\AndroidManifest.xml:20:9-36
provider#com.example.demo.files
ADDED from [app] C:\dev\demo\app\src\main\AndroidManifest.xml:13:3-20
	android:authorities
		REJECTED from [com.example:lib:1.0] C:\libs\lib\AndroidManifest.xml:8:9-44
"#;

    #[test]
    fn parses_a_realistic_report() {
        let report = parse(REPORT);

        assert_eq!(report.app_id.as_deref(), Some("com.example.demo"));
        assert_eq!(report.entries.len(), 15);
        assert_eq!(
            report.entries[0],
            MergerEntry {
                element: "manifest".to_string(),
                action: "ADDED".to_string(),
                origin: Some("app".to_string()),
                from: Some(
                    r"C:\dev\demo\app\src\main\AndroidManifest.xml:1:1-24".to_string()
                ),
                to: None,
            }
        );

        // Attribute decisions belong to their enclosing element.
        assert_eq!(report.entries[1].element, "manifest");
        assert_eq!(report.entries[1].action, "ADDED");
        assert_eq!(report.entries[2].action, "INJECTED");
        assert_eq!(
            report.entries[2].from.as_deref(),
            Some(r"C:\dev\demo\app\src\main\AndroidManifest.xml")
        );

        let from_library = report
            .entries
            .iter()
            .find(|entry| entry.origin.as_deref() == Some("androidx.core:core:1.12.0"))
            .expect("library decision is present");
        assert_eq!(from_library.element, "activity#com.example.MainActivity");
        assert_eq!(from_library.action, "MERGED");
        assert!(from_library
            .from
            .as_deref()
            .is_some_and(|path| path.ends_with("AndroidManifest.xml:20:9-36")));
    }

    #[test]
    fn merged_and_rejected_entries_are_conflicts() {
        let report = parse(REPORT);
        let conflicts = conflicts(&report);

        assert_eq!(conflicts.len(), 4);
        assert_eq!(
            conflicts[0].element,
            "uses-permission#android.permission.CAMERA"
        );
        assert_eq!(conflicts[0].action, "MERGED");
        assert_eq!(conflicts[3].action, "REJECTED");
        assert!(conflicts
            .iter()
            .all(|entry| entry.action == "MERGED" || entry.action == "REJECTED"));
    }

    #[test]
    fn filters_entries_by_origin() {
        let report = parse(REPORT);

        assert_eq!(added_by(&report, "APP").len(), 12);
        assert!(added_by(&report, "app")
            .iter()
            .all(|entry| entry.origin.as_deref().unwrap().contains("app")));

        let androidx = added_by(&report, "androidx.core");
        assert_eq!(androidx.len(), 1);
        assert_eq!(androidx[0].action, "MERGED");

        assert_eq!(added_by(&report, "Lib").len(), 2);
        assert!(added_by(&report, "does-not-exist").is_empty());
    }

    #[test]
    fn summarizes_action_counts() {
        let report = parse(REPORT);

        assert_eq!(
            summary(&report),
            "15 entries: 9 added, 3 merged, 1 rejected, 2 injected"
        );
        assert_eq!(
            summary(&MergerReport::default()),
            "0 entries: 0 added, 0 merged, 0 rejected"
        );
    }

    #[test]
    fn reads_the_application_id() {
        let report = parse("Merging result: applicationId = com.example.demo\n");
        assert_eq!(report.app_id.as_deref(), Some("com.example.demo"));

        let gradle = parse(
            "> Task :app:processDebugManifest\n:app:processDebugManifest ... applicationId=com.example.other\n",
        );
        assert_eq!(gradle.app_id.as_deref(), Some("com.example.other"));
        assert!(gradle.entries.is_empty());
    }

    #[test]
    fn parses_crlf_input() {
        let text = "application\nADDED from [app] C:\\demo\\AndroidManifest.xml:3:1-9\n\tandroid:label\n\t\tMERGED from [lib] C:\\lib\\AndroidManifest.xml:4:5-20\n";
        let crlf = text.replace('\n', "\r\n");

        let unix = parse(text);
        let windows = parse(&crlf);

        assert_eq!(unix, windows);
        assert_eq!(windows.entries.len(), 2);
        assert_eq!(windows.entries[0].element, "application");
        assert_eq!(
            windows.entries[0].from.as_deref(),
            Some(r"C:\demo\AndroidManifest.xml:3:1-9")
        );
        assert_eq!(windows.entries[1].origin.as_deref(), Some("lib"));
    }

    #[test]
    fn tolerates_garbage() {
        let report = parse("%%%\n\n  ???\n\tADDED from [x]\n");
        assert_eq!(report.app_id, None);
        assert_eq!(report.entries.len(), 1);
        assert_eq!(report.entries[0].element, "%%%");
        assert_eq!(report.entries[0].action, "ADDED");
        assert_eq!(report.entries[0].origin.as_deref(), Some("x"));
        assert_eq!(report.entries[0].from, None);

        // An action before any section is dropped, not attributed to nothing.
        let orphan = parse("-- separator --\nADDED from [app] C:\\x\\AndroidManifest.xml\n");
        assert!(orphan.entries.is_empty());
    }

    #[test]
    fn empty_input_is_an_empty_report() {
        assert_eq!(parse(""), MergerReport::default());
        assert_eq!(parse("\r\n\r\n"), MergerReport::default());
    }

    #[test]
    fn keeps_unknown_action_words() {
        let report = parse(
            "activity#com.example.MainActivity\nWEIRD from [app] C:\\demo\\AndroidManifest.xml:3:1-9\n",
        );

        assert_eq!(report.entries.len(), 1);
        assert_eq!(report.entries[0].element, "activity#com.example.MainActivity");
        assert_eq!(report.entries[0].action, "WEIRD");
        assert_eq!(report.entries[0].origin.as_deref(), Some("app"));
    }

    #[test]
    fn captures_a_destination_when_reported() {
        let inline = parse(
            "application\nMOVED from [app] C:\\a\\AndroidManifest.xml:1:1-9 to [lib] C:\\b\\AndroidManifest.xml:2:1-9\n",
        );
        assert_eq!(
            inline.entries[0].from.as_deref(),
            Some(r"C:\a\AndroidManifest.xml:1:1-9")
        );
        assert_eq!(
            inline.entries[0].to.as_deref(),
            Some(r"C:\b\AndroidManifest.xml:2:1-9")
        );

        let continuation = parse(
            "application\nMERGED from [app] C:\\a\\AndroidManifest.xml:1:1-9\n\tto [lib] C:\\b\\AndroidManifest.xml:2:1-9\n",
        );
        assert_eq!(
            continuation.entries[0].to.as_deref(),
            Some(r"C:\b\AndroidManifest.xml:2:1-9")
        );
    }
}
