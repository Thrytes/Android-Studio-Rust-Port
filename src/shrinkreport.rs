//! Resource shrinker report inspection (catalog RS-525).
//!
//! A release build removes unused resources, and the shrinker writes a text
//! report saying which resources were removed and why the survivors were kept.
//! This module parses that report into a queryable model so the IDE can answer
//! the catalog's question: an apparently unused drawable is still in the APK -
//! which chain of references keeps it reachable?
//!
//! # Report format
//!
//! The report is line oriented. Its wording has changed between AGP releases,
//! so parsing matches keywords instead of exact sentences:
//!
//! ```text
//! # Resource shrinker report (:app:release)
//!
//! Removed resources:
//! res/drawable/ic_unused.xml
//!
//! Kept resources:
//! res/drawable/ic_logo.xml
//!   referenced from res/layout/activity_main.xml
//! res/raw/seed.json -> code: com.example.SeedLoader
//! AndroidManifest.xml
//!   manifest root
//! ```
//!
//! - Blank lines and `#` comments are ignored.
//! - A section header is a status keyword (`removed`, `kept`, `unused`) alone
//!   or followed by a count or free text (`Kept resources:`, `removed (12)`).
//!   It sets the status of the entries that follow.
//! - An entry is a resource path (`res/...`, `AndroidManifest.xml`,
//!   `resources.arsc`) optionally followed by a cause after `->`, `<-` or `:`.
//!   The status keyword may also lead the line: `Removed res/drawable/x.png`.
//!   Both arrows mean "this resource is kept because of the other side".
//! - An indented line that does not start a new entry attaches as one more
//!   cause to the previous entry.
//!
//! Causes are classified by keyword: a mention of `AndroidManifest.xml` or a
//! `manifest root` becomes [`Cause::ManifestRoot`], a `res/...` path becomes
//! [`Cause::ResourceReference`], `code: ...` becomes [`Cause::CodeReference`],
//! a keep or ProGuard rule becomes [`Cause::KeepRule`], and anything else is
//! kept verbatim as [`Cause::Unknown`].
//!
//! Parsing is total: malformed lines are counted in
//! [`Report::ignored_lines`] instead of failing, and no input can make it
//! panic. Every offset-free string operation works on `&str` slices, so
//! multi-byte characters in paths or reasons are preserved.

use std::collections::{HashSet, VecDeque};

/// Path of the manifest, the root every kept resource can reach.
pub const MANIFEST: &str = "AndroidManifest.xml";

/// What happened to one resource in the shrinker run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// The shrinker deleted the resource.
    Removed,
    /// The shrinker kept the resource.
    Kept,
    /// The resource is unused but was not removed (for example in a debug build).
    Unused,
    /// The report did not say, or the line carried no section.
    Unknown,
}

impl Status {
    /// Every status, in report order.
    pub const ALL: [Status; 4] = [Status::Removed, Status::Kept, Status::Unused, Status::Unknown];

    /// Lower-case name used by the report and by [`Report::summary`].
    pub fn label(self) -> &'static str {
        match self {
            Status::Removed => "removed",
            Status::Kept => "kept",
            Status::Unused => "unused",
            Status::Unknown => "unknown",
        }
    }

    /// Recognize a section keyword such as `Removed:` or `kept resources`.
    fn parse(word: &str) -> Option<Status> {
        match word.trim_end_matches(':').to_ascii_lowercase().as_str() {
            "removed" | "removing" => Some(Status::Removed),
            "kept" | "keeping" => Some(Status::Kept),
            "unused" => Some(Status::Unused),
            "unknown" => Some(Status::Unknown),
            _ => None,
        }
    }
}

/// Why one resource survived the shrinker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cause {
    /// The manifest references it (directly or through another resource).
    ManifestRoot,
    /// Application code references it; the payload names the class or method.
    CodeReference(String),
    /// Another resource references it; the payload is that resource path.
    ResourceReference(String),
    /// A keep rule or ProGuard configuration protects it.
    KeepRule(String),
    /// A reason the report did not classify; the original text is kept.
    Unknown(String),
}

impl Cause {
    /// Human-readable one-line description for the inspector.
    pub fn describe(&self) -> String {
        match self {
            Cause::ManifestRoot => format!("{MANIFEST} (manifest root)"),
            Cause::CodeReference(target) => format!("code: {target}"),
            Cause::ResourceReference(path) => path.clone(),
            Cause::KeepRule(rule) => format!("keep rule: {rule}"),
            Cause::Unknown(text) => text.clone(),
        }
    }

    /// The resource this cause points at, when it names one.
    pub fn resource(&self) -> Option<&str> {
        match self {
            Cause::ResourceReference(path) => Some(path),
            _ => None,
        }
    }

    /// Whether this cause terminates a reachability chain.
    pub fn is_root(&self) -> bool {
        matches!(
            self,
            Cause::ManifestRoot | Cause::CodeReference(_) | Cause::KeepRule(_)
        )
    }
}

/// One resource mentioned by the report, with every reason collected for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub resource: String,
    pub status: Status,
    pub causes: Vec<Cause>,
}

impl Entry {
    /// Whether any cause ends a reachability chain.
    pub fn is_root(&self) -> bool {
        self.causes.iter().any(Cause::is_root)
    }

    /// Resources this entry is kept because of.
    pub fn references(&self) -> Vec<&str> {
        self.causes.iter().filter_map(Cause::resource).collect()
    }
}

/// The parsed report: unique entries in file order plus a malformed-line count.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    entries: Vec<Entry>,
    ignored: usize,
}

impl Report {
    /// Parse a shrinker report.
    ///
    /// Repeating a resource merges the entries: the first explicit status
    /// wins and causes are appended without duplicates. Lines that are
    /// neither a section, an entry nor a continuation are counted as ignored.
    pub fn parse(text: &str) -> Report {
        let mut report = Report::default();
        let mut section = Status::Unknown;
        let mut last_entry: Option<usize> = None;

        for raw in text.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let indented = raw.len() != raw.trim_start().len();

            // Indented prose continues the previous entry with another cause.
            if indented && last_entry.is_some() && !starts_with_entry(line) {
                let index = last_entry.unwrap_or_default();
                if let Some(entry) = report.entries.get_mut(index) {
                    if let Some(cause) = classify(line) {
                        push_unique(&mut entry.causes, cause);
                    }
                }
                continue;
            }

            let (first, rest) = split_first_token(line);

            // Section header: a status keyword that is not followed by a resource.
            if let Some(status) = Status::parse(first) {
                if rest.is_empty() || !starts_with_resource(rest) {
                    section = status;
                    last_entry = None;
                    continue;
                }
                // `Removed res/drawable/x.png` - entry with an explicit status.
                let (resource, cause_text) = split_first_token(rest);
                last_entry = Some(report.add_entry(clean_resource(resource), status, cause_text));
                continue;
            }

            if looks_like_resource(first) {
                let mut status = section;
                let cause_text = strip_separator(rest);
                // An entry with a cause but no section was clearly kept.
                if status == Status::Unknown && !cause_text.is_empty() {
                    status = Status::Kept;
                }
                last_entry = Some(report.add_entry(clean_resource(first), status, cause_text));
                continue;
            }

            report.ignored += 1;
        }
        report
    }

    /// Merge one entry into the report and return its index.
    fn add_entry(&mut self, resource: &str, status: Status, cause_text: &str) -> usize {
        let cause = classify(cause_text);
        if let Some(index) = self
            .entries
            .iter()
            .position(|entry| entry.resource == resource)
        {
            let entry = &mut self.entries[index];
            if entry.status == Status::Unknown && status != Status::Unknown {
                entry.status = status;
            }
            if let Some(cause) = cause {
                push_unique(&mut entry.causes, cause);
            }
            return index;
        }
        let mut causes = Vec::new();
        if let Some(cause) = cause {
            causes.push(cause);
        }
        self.entries.push(Entry {
            resource: resource.to_string(),
            status,
            causes,
        });
        self.entries.len() - 1
    }

    /// Every entry, in report order.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Lines that matched neither a section, an entry nor a continuation.
    pub fn ignored_lines(&self) -> usize {
        self.ignored
    }

    /// Whether the report mentioned no resource at all.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The entry for an exact resource path.
    pub fn get(&self, resource: &str) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.resource == resource)
    }

    /// The status recorded for a resource.
    pub fn status(&self, resource: &str) -> Option<Status> {
        self.get(resource).map(|entry| entry.status)
    }

    /// Every entry with `status`, in report order.
    pub fn with_status(&self, status: Status) -> Vec<&Entry> {
        self.entries
            .iter()
            .filter(|entry| entry.status == status)
            .collect()
    }

    /// How many entries have `status`.
    pub fn count(&self, status: Status) -> usize {
        self.entries
            .iter()
            .filter(|entry| entry.status == status)
            .count()
    }

    /// Entries the shrinker kept.
    pub fn kept(&self) -> Vec<&Entry> {
        self.with_status(Status::Kept)
    }

    /// Entries the shrinker removed.
    pub fn removed(&self) -> Vec<&Entry> {
        self.with_status(Status::Removed)
    }

    /// Entries with at least one cause that ends a reachability chain.
    pub fn roots(&self) -> Vec<&Entry> {
        self.entries.iter().filter(|entry| entry.is_root()).collect()
    }

    /// Shortest chain from `resource` to a root, or `None` when the report
    /// cannot explain it.
    ///
    /// The path starts with `resource` and ends with either
    /// [`MANIFEST`], `code: <target>` or `keep rule: <rule>`. References
    /// through removed resources are not followed, and cycles are visited
    /// once, so a self-referencing resource graph still terminates.
    pub fn path_to_root(&self, resource: &str) -> Option<Vec<String>> {
        let start = self.get(resource)?;
        if start.status == Status::Removed {
            return None;
        }
        let mut visited = HashSet::new();
        let mut queue = VecDeque::new();
        visited.insert(resource.to_string());
        queue.push_back((resource.to_string(), vec![resource.to_string()]));

        while let Some((current, path)) = queue.pop_front() {
            let Some(entry) = self.get(&current) else {
                continue;
            };
            for cause in &entry.causes {
                match cause {
                    Cause::ManifestRoot => {
                        let mut path = path.clone();
                        if current != MANIFEST {
                            path.push(MANIFEST.to_string());
                        }
                        return Some(path);
                    }
                    Cause::CodeReference(target) => {
                        let mut path = path.clone();
                        path.push(format!("code: {target}"));
                        return Some(path);
                    }
                    Cause::KeepRule(rule) => {
                        let mut path = path.clone();
                        path.push(format!("keep rule: {rule}"));
                        return Some(path);
                    }
                    Cause::ResourceReference(next) => {
                        // A removed resource cannot keep anything reachable.
                        if self.status(next) == Some(Status::Removed) {
                            continue;
                        }
                        if visited.insert(next.clone()) {
                            let mut next_path = path.clone();
                            next_path.push(next.clone());
                            queue.push_back((next.clone(), next_path));
                        }
                    }
                    Cause::Unknown(_) => {}
                }
            }
        }
        None
    }

    /// One sentence explaining a resource, for the inspector's detail line.
    ///
    /// Returns `None` only when the report never mentioned the resource.
    pub fn explain(&self, resource: &str) -> Option<String> {
        let entry = self.get(resource)?;
        let mut line = format!("{}: {}", entry.resource, entry.status.label());
        match entry.status {
            Status::Removed | Status::Unused => return Some(line),
            Status::Kept | Status::Unknown => {}
        }
        match self.path_to_root(resource) {
            Some(path) if path.len() > 1 => {
                line.push_str(" via ");
                line.push_str(&path[1..].join(" -> "));
            }
            Some(_) => line.push_str(" (root)"),
            None if !entry.causes.is_empty() => {
                let causes: Vec<String> = entry.causes.iter().map(Cause::describe).collect();
                line.push_str(" (");
                line.push_str(&causes.join(", "));
                line.push(')');
            }
            None => line.push_str(" (no reachability information)"),
        }
        Some(line)
    }

    /// Compact count for a status bar: `8 resource(s): 6 kept, 2 removed`.
    pub fn summary(&self) -> String {
        let mut text = format!(
            "{} resource(s): {} kept, {} removed",
            self.entries.len(),
            self.count(Status::Kept),
            self.count(Status::Removed)
        );
        let unused = self.count(Status::Unused);
        if unused > 0 {
            text.push_str(&format!(", {unused} unused"));
        }
        let unknown = self.count(Status::Unknown);
        if unknown > 0 {
            text.push_str(&format!(", {unknown} unknown"));
        }
        if self.ignored > 0 {
            text.push_str(&format!("; {} unrecognized line(s)", self.ignored));
        }
        text
    }
}

/// Split off the first whitespace-delimited token.
fn split_first_token(text: &str) -> (&str, &str) {
    let text = text.trim_start();
    match text.find(char::is_whitespace) {
        Some(index) => (&text[..index], text[index..].trim_start()),
        None => (text, ""),
    }
}

/// Drop the punctuation reports put around a path.
fn clean_resource(token: &str) -> &str {
    token
        .trim_matches(|c: char| matches!(c, ',' | ';' | '(' | ')' | '"' | '\''))
        .trim_end_matches(':')
}

/// Whether a token names a packaged resource.
fn looks_like_resource(token: &str) -> bool {
    let token = clean_resource(token);
    token.contains('/') || token == MANIFEST || token.ends_with(".arsc")
}

/// Whether `text` begins with a resource token.
fn starts_with_resource(text: &str) -> bool {
    let (first, _) = split_first_token(text);
    looks_like_resource(first)
}

/// Whether `text` begins an entry (`res/x` or `kept res/x`).
fn starts_with_entry(text: &str) -> bool {
    let (first, rest) = split_first_token(text);
    if looks_like_resource(first) {
        return true;
    }
    if Status::parse(first).is_some() {
        let (second, _) = split_first_token(rest);
        return looks_like_resource(second);
    }
    false
}

/// Drop a leading `->`/`<-` separator and punctuation before a cause.
fn strip_separator(text: &str) -> &str {
    let text = text.trim();
    let text = text
        .strip_prefix("->")
        .or_else(|| text.strip_prefix("<-"))
        .unwrap_or(text);
    text.trim_start_matches(|c: char| c == ':' || c == '|').trim()
}

/// Classify one cause line. Empty text has no cause.
fn classify(text: &str) -> Option<Cause> {
    let text = strip_separator(text);
    if text.is_empty() {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    if lower.contains("androidmanifest.xml") || (lower.contains("manifest") && lower.contains("root"))
    {
        return Some(Cause::ManifestRoot);
    }
    if lower.contains("keep rule") || lower.contains("proguard") || lower.starts_with("-keep") {
        return Some(Cause::KeepRule(keep_rule_text(text)));
    }
    if let Some(path) = first_resource_token(text) {
        return Some(Cause::ResourceReference(path));
    }
    if let Some(target) = code_target(text) {
        return Some(Cause::CodeReference(target));
    }
    Some(Cause::Unknown(text.to_string()))
}

/// The first `res/...` token in a cause, if any.
fn first_resource_token(text: &str) -> Option<String> {
    text.split_whitespace().find_map(|token| {
        let token = clean_resource(token);
        if token.contains('/') {
            Some(token.to_string())
        } else {
            None
        }
    })
}

/// The class or method after a `code:` marker.
fn code_target(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    let start = if lower.starts_with("code") {
        0
    } else {
        lower.find("code:")?
    };
    let rest = &text[start + "code".len()..];
    let rest = rest
        .trim_start_matches(|c: char| c == ':' || c.is_whitespace())
        .trim();
    if rest.is_empty() {
        None
    } else {
        Some(rest.to_string())
    }
}

/// Strip a leading `keep rule:`/`keep` label from a rule line.
fn keep_rule_text(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let rest = if lower.starts_with("keep rule") {
        &text["keep rule".len()..]
    } else if lower.starts_with("keep") {
        &text["keep".len()..]
    } else {
        text
    };
    rest.trim_start_matches(|c: char| c == ':' || c.is_whitespace())
        .trim()
        .to_string()
}

/// Append a cause unless an identical one is already recorded.
fn push_unique(causes: &mut Vec<Cause>, cause: Cause) {
    if !causes.contains(&cause) {
        causes.push(cause);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
# Resource shrinker report for :app:release
# AGP 8.2.0 / R8 8.2.42

Removed resources (2):
res/drawable/ic_unused.xml
res/layout/legacy_screen.xml

Kept resources:
res/drawable/ic_logo.xml
  referenced from res/layout/activity_main.xml
res/layout/activity_main.xml
  referenced from AndroidManifest.xml
AndroidManifest.xml
  manifest root
res/raw/seed.json -> code: com.example.SeedLoader
res/drawable/ic_banner.xml <- res/layout/banner.xml
res/layout/banner.xml -> keep rule: -keep xml/banner.xml
";

    #[test]
    fn parses_sections_entries_and_causes() {
        let report = Report::parse(SAMPLE);
        assert_eq!(report.entries().len(), 8);
        assert_eq!(report.ignored_lines(), 0);
        assert_eq!(report.status("res/drawable/ic_unused.xml"), Some(Status::Removed));
        assert_eq!(report.status("res/layout/legacy_screen.xml"), Some(Status::Removed));
        assert_eq!(report.status("res/drawable/ic_logo.xml"), Some(Status::Kept));
        assert_eq!(report.status("AndroidManifest.xml"), Some(Status::Kept));
        assert_eq!(report.count(Status::Removed), 2);
        assert_eq!(report.count(Status::Kept), 6);
        assert_eq!(report.count(Status::Unused), 0);
        assert_eq!(report.removed().len(), 2);
        assert_eq!(report.kept().len(), 6);
    }

    #[test]
    fn continuation_lines_add_causes_to_the_previous_entry() {
        let report = Report::parse(SAMPLE);
        let logo = report.get("res/drawable/ic_logo.xml").unwrap();
        assert_eq!(
            logo.causes,
            vec![Cause::ResourceReference("res/layout/activity_main.xml".to_string())]
        );
        let manifest = report.get("AndroidManifest.xml").unwrap();
        assert_eq!(manifest.causes, vec![Cause::ManifestRoot]);
        assert!(manifest.is_root());
    }

    #[test]
    fn manifest_chain_explains_an_apparently_unused_drawable() {
        let report = Report::parse(SAMPLE);
        assert_eq!(
            report.path_to_root("res/drawable/ic_logo.xml"),
            Some(vec![
                "res/drawable/ic_logo.xml".to_string(),
                "res/layout/activity_main.xml".to_string(),
                MANIFEST.to_string(),
            ])
        );
    }

    #[test]
    fn code_reference_terminates_the_chain() {
        let report = Report::parse(SAMPLE);
        assert_eq!(
            report.path_to_root("res/raw/seed.json"),
            Some(vec![
                "res/raw/seed.json".to_string(),
                "code: com.example.SeedLoader".to_string(),
            ])
        );
    }

    #[test]
    fn keep_rule_reference_terminates_the_chain() {
        let report = Report::parse(SAMPLE);
        assert_eq!(
            report.path_to_root("res/drawable/ic_banner.xml"),
            Some(vec![
                "res/drawable/ic_banner.xml".to_string(),
                "res/layout/banner.xml".to_string(),
                "keep rule: -keep xml/banner.xml".to_string(),
            ])
        );
    }

    #[test]
    fn removed_and_unknown_resources_have_no_path() {
        let report = Report::parse(SAMPLE);
        assert_eq!(report.path_to_root("res/drawable/ic_unused.xml"), None);
        assert_eq!(report.path_to_root("res/drawable/not_in_report.xml"), None);
    }

    #[test]
    fn roots_are_entries_that_end_a_chain() {
        let report = Report::parse(SAMPLE);
        let roots: Vec<&str> = report.roots().iter().map(|entry| entry.resource.as_str()).collect();
        assert!(roots.contains(&MANIFEST));
        assert!(roots.contains(&"res/raw/seed.json"));
        assert!(roots.contains(&"res/layout/banner.xml"));
        assert!(!roots.contains(&"res/drawable/ic_logo.xml"));
    }

    #[test]
    fn explain_formats_the_reachability_answer() {
        let report = Report::parse(SAMPLE);
        assert_eq!(
            report.explain("res/drawable/ic_logo.xml").as_deref(),
            Some("res/drawable/ic_logo.xml: kept via res/layout/activity_main.xml -> AndroidManifest.xml")
        );
        assert_eq!(
            report.explain("res/drawable/ic_unused.xml").as_deref(),
            Some("res/drawable/ic_unused.xml: removed")
        );
        assert_eq!(report.explain("res/nope.xml"), None);
    }

    #[test]
    fn summary_counts_each_status() {
        let report = Report::parse(SAMPLE);
        assert_eq!(report.summary(), "8 resource(s): 6 kept, 2 removed");
    }

    #[test]
    fn repeated_resources_merge_their_causes() {
        let text = "\
kept:
res/drawable/logo.png
  referenced from res/layout/main.xml
res/drawable/logo.png
  referenced from res/raw/config.json
";
        let report = Report::parse(text);
        assert_eq!(report.entries().len(), 1);
        let entry = report.get("res/drawable/logo.png").unwrap();
        assert_eq!(entry.status, Status::Kept);
        assert_eq!(entry.causes.len(), 2);
        // Neither referrer is itself in the report, so no path reaches a root...
        assert_eq!(report.path_to_root("res/drawable/logo.png"), None);
        // ...but the merged causes are still reported.
        assert_eq!(
            report.explain("res/drawable/logo.png").as_deref(),
            Some("res/drawable/logo.png: kept (res/layout/main.xml, res/raw/config.json)")
        );

        // Adding the referrer to the report completes the chain.
        let with_root = format!("{text}res/layout/main.xml -> AndroidManifest.xml\n");
        let report = Report::parse(&with_root);
        assert_eq!(
            report.path_to_root("res/drawable/logo.png"),
            Some(vec![
                "res/drawable/logo.png".to_string(),
                "res/layout/main.xml".to_string(),
                MANIFEST.to_string(),
            ])
        );
    }

    #[test]
    fn status_can_lead_the_line() {
        let text = "\
Removed res/drawable/gone.png
kept res/drawable/stay.png -> res/layout/main.xml
";
        let report = Report::parse(text);
        assert_eq!(report.status("res/drawable/gone.png"), Some(Status::Removed));
        let stay = report.get("res/drawable/stay.png").unwrap();
        assert_eq!(stay.status, Status::Kept);
        assert_eq!(
            stay.causes,
            vec![Cause::ResourceReference("res/layout/main.xml".to_string())]
        );
    }

    #[test]
    fn section_headers_accept_counts_and_free_text() {
        let text = "\
kept: 3
res/a.png
removed (1)
res/b.png
unused resources:
res/c.png
";
        let report = Report::parse(text);
        assert_eq!(report.status("res/a.png"), Some(Status::Kept));
        assert_eq!(report.status("res/b.png"), Some(Status::Removed));
        assert_eq!(report.status("res/c.png"), Some(Status::Unused));
        assert_eq!(report.summary(), "3 resource(s): 1 kept, 1 removed, 1 unused");
    }

    #[test]
    fn an_entry_without_a_section_is_kept_when_it_has_a_cause() {
        let report = Report::parse("res/x.xml -> res/y.xml\nres/z.xml\n");
        assert_eq!(report.status("res/x.xml"), Some(Status::Kept));
        assert_eq!(report.status("res/z.xml"), Some(Status::Unknown));
    }

    #[test]
    fn cycles_terminate_and_still_find_a_later_root() {
        let text = "\
kept:
res/a.xml -> res/b.xml
res/b.xml -> res/a.xml
";
        let report = Report::parse(text);
        assert_eq!(report.path_to_root("res/a.xml"), None);

        let with_root = "\
kept:
res/a.xml -> res/b.xml
res/b.xml -> res/a.xml
res/b.xml -> AndroidManifest.xml
";
        let report = Report::parse(with_root);
        assert_eq!(
            report.path_to_root("res/a.xml"),
            Some(vec![
                "res/a.xml".to_string(),
                "res/b.xml".to_string(),
                MANIFEST.to_string(),
            ])
        );
    }

    #[test]
    fn references_through_removed_resources_are_not_followed() {
        let text = "\
removed:
res/layout/dead.xml
kept:
res/drawable/kept_by_dead.xml -> res/layout/dead.xml
";
        let report = Report::parse(text);
        assert_eq!(report.path_to_root("res/drawable/kept_by_dead.xml"), None);
        assert_eq!(
            report.explain("res/drawable/kept_by_dead.xml").as_deref(),
            Some("res/drawable/kept_by_dead.xml: kept (res/layout/dead.xml)")
        );
    }

    #[test]
    fn crlf_and_blank_lines_parse_like_lf() {
        let crlf = SAMPLE.replace('\n', "\r\n");
        let report = Report::parse(&crlf);
        assert_eq!(report.entries().len(), 8);
        assert_eq!(report.status("AndroidManifest.xml"), Some(Status::Kept));
    }

    #[test]
    fn unicode_paths_and_reasons_are_preserved() {
        let text = "kept:\nres/drawable/émoji.png\n  referenced from res/layout/日本語.xml\n";
        let report = Report::parse(text);
        let entry = report.get("res/drawable/émoji.png").unwrap();
        assert_eq!(
            entry.causes,
            vec![Cause::ResourceReference("res/layout/日本語.xml".to_string())]
        );
    }

    #[test]
    fn unclassifiable_lines_are_counted_not_fatal() {
        let text = "\
Some header line
res/x.png
Total: 12
";
        let report = Report::parse(text);
        assert_eq!(report.entries().len(), 1);
        assert_eq!(report.ignored_lines(), 2);
        assert_eq!(report.summary(), "1 resource(s): 0 kept, 0 removed, 1 unknown; 2 unrecognized line(s)");
    }

    #[test]
    fn malformed_input_never_panics() {
        let inputs = [
            "",
            "# only a comment",
            "-> -> ->",
            "res/",
            "res/drawable/\u{0}",
            "kept: \u{2603} \u{2603}",
            "\r\n\r\n",
            "\u{1F916} res/\u{1F3A8}/x.png -> \u{1F916}",
            "kept res/",
            "res/x -> ",
            "<-",
            "keep rule:",
            &"res/".repeat(500),
            "  indented with no entry",
        ];
        for input in inputs {
            let report = Report::parse(input);
            let _ = report.summary();
            let _ = report.roots();
            let _ = report.kept();
            let _ = report.removed();
            for resource in ["res/x", "AndroidManifest.xml", "", "\u{1F3A8}"] {
                let _ = report.status(resource);
                let _ = report.path_to_root(resource);
                let _ = report.explain(resource);
            }
        }
    }
}
