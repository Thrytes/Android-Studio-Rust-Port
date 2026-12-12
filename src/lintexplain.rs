//! Explanations for Android lint issues.
//!
//! The lint panel shows an issue ID, why the check exists (rationale) and how
//! to fix a finding (remediation). Explanations come from bundled Markdown
//! docs (`# Id` / `## Rationale` / `## Remediation`), a small built-in table
//! for the most common checks, or a generic fallback so the UI always has
//! something to show. Everything here is `std`-only.

/// One lint issue's explanation, ready for display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Explanation {
    /// Lint issue ID, such as `HardcodedText`.
    pub id: String,
    /// Why the check matters.
    pub rationale: String,
    /// How to fix a finding.
    pub remediation: String,
}

/// Built-in explanations for the most common lint checks.
///
/// Matching is case-insensitive because issue IDs reach this module from
/// reports, search boxes and docs with inconsistent casing.
pub fn builtin(id: &str) -> Option<Explanation> {
    // (canonical id, rationale, remediation), one sentence each.
    const TABLE: [(&str, &str, &str); 5] = [
        (
            "HardcodedText",
            "Text written directly in a layout cannot be translated, so the app is locked to one language.",
            "Move the string into `res/values/strings.xml` and reference it with `@string/...`.",
        ),
        (
            "ContentDescription",
            "Image and icon views without a content description are invisible to screen readers.",
            "Add `android:contentDescription`, or mark the view decorative with `importantForAccessibility=\"no\"`.",
        ),
        (
            "UnusedResources",
            "Resources that nothing references only bloat the APK and confuse later maintenance.",
            "Delete the unused resource, or remove the exception if it is intentionally kept.",
        ),
        (
            "NewApi",
            "Calls to APIs newer than the app's `minSdkVersion` crash on older devices.",
            "Guard the call with a `Build.VERSION.SDK_INT` check, or raise `minSdkVersion`.",
        ),
        (
            "MissingPermission",
            "Protected platform APIs throw a `SecurityException` unless the app declares the permission they need.",
            "Declare the permission in `AndroidManifest.xml`, and request it at runtime when it is dangerous.",
        ),
    ];

    let wanted = id.trim();
    TABLE
        .iter()
        .find(|(known, ..)| known.eq_ignore_ascii_case(wanted))
        .map(|(known, rationale, remediation)| Explanation {
            id: (*known).to_string(),
            rationale: (*rationale).to_string(),
            remediation: (*remediation).to_string(),
        })
}

/// Parse `# Id`, `## Rationale` and `## Remediation` from a lint Markdown doc.
///
/// Heading names are matched case-insensitively and a section body runs until
/// the next `##` heading. A doc without an id or a rationale is unusable, so
/// it returns `None` instead of producing an empty explanation.
pub fn from_markdown(text: &str) -> Option<Explanation> {
    let mut id: Option<String> = None;
    let mut rationale = String::new();
    let mut remediation = String::new();
    let mut section = Section::None;

    for line in text.lines() {
        let trimmed = line.trim();

        // Check `##` before `#`: a level-2 heading also starts with `#`.
        if let Some(title) = trimmed.strip_prefix("## ") {
            section = match title.trim().to_ascii_lowercase().as_str() {
                "rationale" => Section::Rationale,
                "remediation" => Section::Remediation,
                // Unknown sections must not leak into the previous body.
                _ => Section::Other,
            };
            continue;
        }

        if let Some(title) = trimmed.strip_prefix("# ") {
            id = Some(title.trim().to_string());
            section = Section::None;
            continue;
        }

        match section {
            Section::Rationale => push_line(&mut rationale, trimmed),
            Section::Remediation => push_line(&mut remediation, trimmed),
            Section::None | Section::Other => {}
        }
    }

    let id = id.filter(|id| !id.is_empty())?;
    let rationale = rationale.trim().to_string();
    if rationale.is_empty() {
        return None;
    }

    Some(Explanation {
        id,
        rationale,
        remediation: remediation.trim().to_string(),
    })
}

/// Display lines for the lint panel: id, rationale and remediation.
pub fn render(explanation: &Explanation) -> Vec<String> {
    vec![
        explanation.id.clone(),
        format!("Rationale: {}", explanation.rationale),
        format!("Remediation: {}", explanation.remediation),
    ]
}

/// Generic explanation that always mentions the issue id.
///
/// Used when neither docs nor the built-in table know the check, so the panel
/// still shows which issue is being described.
pub fn fallback(id: &str) -> Explanation {
    Explanation {
        id: id.to_string(),
        rationale: format!(
            "`{id}` is an Android lint check, but no bundled explanation describes it."
        ),
        remediation:
            "Open the lint report for the exact message and follow the linked documentation."
                .to_string(),
    }
}

/// Explain `id`, preferring bundled docs over the built-in table.
///
/// `docs` holds `(id, markdown)` pairs. A doc matches when its key or its
/// parsed title equals `id` (case-insensitively); unparsable docs are skipped
/// so a broken doc never hides the built-in text or the fallback.
pub fn lookup(id: &str, docs: &[(String, String)]) -> Explanation {
    for (doc_id, markdown) in docs {
        let Some(explanation) = from_markdown(markdown) else {
            continue;
        };
        if doc_id.eq_ignore_ascii_case(id) || explanation.id.eq_ignore_ascii_case(id) {
            return explanation;
        }
    }

    if let Some(explanation) = builtin(id) {
        return explanation;
    }

    fallback(id)
}

/// Which Markdown section the parser is currently collecting.
enum Section {
    None,
    Rationale,
    Remediation,
    Other,
}

/// Append one non-empty line to a section body, keeping paragraphs readable.
fn push_line(body: &mut String, line: &str) {
    if line.is_empty() {
        return;
    }
    if !body.is_empty() {
        body.push(' ');
    }
    body.push_str(line);
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC: &str =
        "# CustomCheck\n\n## Rationale\nSomething is wrong.\n\n## Remediation\nFix it.\n";

    #[test]
    fn builtin_known_and_unknown() {
        let known = builtin("HardcodedText").expect("known check");
        assert_eq!(known.id, "HardcodedText");
        assert!(!known.rationale.is_empty());
        assert!(!known.remediation.is_empty());
        assert!(builtin("NoSuchCheck").is_none());
    }

    #[test]
    fn builtin_is_case_insensitive() {
        assert_eq!(
            builtin("hardcodedtext").map(|e| e.id),
            Some("HardcodedText".to_string())
        );
        assert_eq!(
            builtin("CONTENTDESCRIPTION").map(|e| e.id),
            Some("ContentDescription".to_string())
        );
    }

    #[test]
    fn markdown_is_parsed() {
        let explanation = from_markdown(DOC).expect("valid doc");
        assert_eq!(explanation.id, "CustomCheck");
        assert_eq!(explanation.rationale, "Something is wrong.");
        assert_eq!(explanation.remediation, "Fix it.");
    }

    #[test]
    fn markdown_without_rationale_is_none() {
        assert!(from_markdown("# CustomCheck\n\n## Remediation\nFix it.\n").is_none());
        assert!(from_markdown("## Rationale\nNo title.\n").is_none());
        assert!(from_markdown("").is_none());
    }

    #[test]
    fn render_lists_id_rationale_remediation() {
        let explanation = builtin("HardcodedText").unwrap();
        let lines = render(&explanation);
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0], "HardcodedText");
        assert!(lines[1].starts_with("Rationale: "));
        assert!(lines[2].starts_with("Remediation: "));
    }

    #[test]
    fn fallback_mentions_id() {
        let explanation = fallback("WeirdCheck");
        assert_eq!(explanation.id, "WeirdCheck");
        assert!(explanation.rationale.contains("WeirdCheck"));
        assert!(!explanation.remediation.is_empty());
    }

    #[test]
    fn lookup_prefers_docs() {
        let docs = vec![("CustomCheck".to_string(), DOC.to_string())];
        let explanation = lookup("customcheck", &docs);
        assert_eq!(explanation.id, "CustomCheck");
        assert_eq!(explanation.rationale, "Something is wrong.");
    }

    #[test]
    fn lookup_falls_back_to_builtin() {
        let docs = vec![("CustomCheck".to_string(), DOC.to_string())];
        let explanation = lookup("NewApi", &docs);
        assert_eq!(explanation.id, "NewApi");
    }

    #[test]
    fn lookup_falls_back_to_generic() {
        let explanation = lookup("TotallyUnknown", &[]);
        assert_eq!(explanation.id, "TotallyUnknown");
        assert!(explanation.rationale.contains("TotallyUnknown"));
    }
}
