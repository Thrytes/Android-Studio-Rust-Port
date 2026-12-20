//! Device state dump viewer.
//!
//! `dumpsys` can print every Android system service in one large report.
//! These helpers isolate one service, then narrow its output to a named
//! section or to lines matching a search term.

const DUMP_HEADER: &str = "DUMP OF SERVICE ";

/// One service's slice of a combined `dumpsys` report.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ServiceDump {
    pub service: String,
    pub lines: Vec<String>,
}

/// Returns the service name from a `DUMP OF SERVICE <name>:` line.
fn header_name(line: &str) -> Option<&str> {
    let trimmed = line.trim();
    let rest = trimmed.strip_prefix(DUMP_HEADER)?;
    rest.strip_suffix(':').map(str::trim)
}

/// Dumpsys sections are conventionally written as `Name:` lines.
fn is_section_header(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.len() > 1 && trimmed.ends_with(':')
}

/// Header text without its trailing colon, for case-insensitive comparison.
fn section_name(line: &str) -> &str {
    line.trim().trim_end_matches(':').trim()
}

/// Lists services from `dumpsys -l`, trimmed, sorted and deduplicated.
pub fn services(text: &str) -> Vec<String> {
    let mut names: Vec<String> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect();

    // Stable order makes service pickers deterministic; duplicates appear on
    // some Android releases where an alias and its canonical name both show.
    names.sort();
    names.dedup();
    names
}

/// Extracts one service from a combined dumpsys report.
///
/// The service name is matched case-insensitively. The returned dump holds the
/// service's body lines (the `DUMP OF SERVICE` header is not included), and is
/// empty when the service is absent.
pub fn parse(text: &str, service: &str) -> ServiceDump {
    let wanted = service.trim();
    let mut dump = ServiceDump::default();

    for line in text.lines() {
        if let Some(name) = header_name(line) {
            // A second header ends the block that was being collected.
            if !dump.service.is_empty() {
                break;
            }
            if name.eq_ignore_ascii_case(wanted) {
                dump.service = name.to_owned();
            }
            continue;
        }

        if !dump.service.is_empty() {
            dump.lines.push(line.to_owned());
        }
    }

    dump
}

/// Returns a section from a service dump, including its header line.
///
/// The section runs until the next `Header:` line. Matching ignores case and
/// an optional trailing colon on `section`.
pub fn scoped<'a>(dump: &'a ServiceDump, section: &str) -> Vec<&'a str> {
    let wanted = section_name(section);
    let mut result = Vec::new();
    let mut inside = false;

    for line in &dump.lines {
        if is_section_header(line) {
            if inside {
                break;
            }
            if section_name(line).eq_ignore_ascii_case(wanted) {
                inside = true;
                result.push(line.as_str());
            }
            continue;
        }

        if inside {
            result.push(line.as_str());
        }
    }

    result
}

/// Returns dump lines containing `needle`, ignoring case.
pub fn grep<'a>(dump: &'a ServiceDump, needle: &str) -> Vec<&'a str> {
    // Lowercase the needle once instead of once per line.
    let needle = needle.to_lowercase();
    dump.lines
        .iter()
        .filter(|line| line.to_lowercase().contains(&needle))
        .map(String::as_str)
        .collect()
}

/// Builds the adb command that dumps one service from a specific device.
pub fn command(serial: &str, service: &str) -> String {
    format!("adb -s {serial} shell dumpsys {service}")
}

/// One-line description of a dump, for lists and status rows.
pub fn summary(dump: &ServiceDump) -> String {
    format!("{}: {} line(s)", dump.service, dump.lines.len())
}

/// One narrowed view of a combined dumpsys report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    /// Service name as printed by dumpsys; empty when it was absent.
    pub service: String,
    /// Section that was requested, when one was.
    pub section: Option<String>,
    /// Search term that was requested, when no section was.
    pub needle: String,
    /// Scoped section lines, grep matches, or the whole body.
    pub lines: Vec<String>,
    /// One-line description of what is shown.
    pub summary: String,
}

/// Narrow a combined report to one service, then to a section or a term.
///
/// A non-empty section wins over the search term because a section is an exact
/// structural range while a term merely matches lines. With neither, the
/// service's whole body is returned.
pub fn view(text: &str, service: &str, section: &str, needle: &str) -> View {
    let dump = parse(text, service);
    let lines: Vec<String> = if !section.trim().is_empty() {
        scoped(&dump, section)
            .into_iter()
            .map(str::to_string)
            .collect()
    } else if !needle.trim().is_empty() {
        grep(&dump, needle)
            .into_iter()
            .map(str::to_string)
            .collect()
    } else {
        dump.lines.clone()
    };
    View {
        summary: format!(
            "{}: {} line(s) shown of {}",
            dump.service,
            lines.len(),
            dump.lines.len()
        ),
        service: dump.service,
        section: (!section.trim().is_empty()).then(|| section.trim().to_string()),
        needle: needle.trim().to_string(),
        lines,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
DUMP OF SERVICE activity:
ACTIVITY MANAGER:
  mResumedActivity: com.example/.Main
  Section One:
    alpha
    beta
  Section Two:
    gamma
DUMP OF SERVICE package:
  Package [com.example]
  Section One:
    delta
";

    #[test]
    fn services_listing_is_trimmed_sorted_and_deduped() {
        let listing = "  window \nactivity\n\nactivity\npackage\n";
        assert_eq!(services(listing), ["activity", "package", "window"]);
    }

    #[test]
    fn parse_finds_service_case_insensitively() {
        let dump = parse(SAMPLE, "Activity");
        assert_eq!(dump.service, "activity");
        assert_eq!(dump.lines.first().unwrap(), "ACTIVITY MANAGER:");
        assert_eq!(dump.lines.last().unwrap(), "    gamma");
        assert!(!dump.lines.iter().any(|line| line.contains("Package")));
    }

    #[test]
    fn parse_absent_service_is_empty() {
        let dump = parse(SAMPLE, "wifi");
        assert_eq!(dump, ServiceDump::default());
    }

    #[test]
    fn scoped_returns_section_until_next_header() {
        let dump = parse(SAMPLE, "activity");
        assert_eq!(
            scoped(&dump, "section one"),
            ["  Section One:", "    alpha", "    beta"]
        );
    }

    #[test]
    fn scoped_missing_section_is_empty() {
        let dump = parse(SAMPLE, "activity");
        assert!(scoped(&dump, "Not There").is_empty());
    }

    #[test]
    fn grep_matches_case_insensitively() {
        let dump = parse(SAMPLE, "activity");
        assert_eq!(grep(&dump, "SECTION"), ["  Section One:", "  Section Two:"]);
        assert_eq!(grep(&dump, "ALPHA"), ["    alpha"]);
    }

    #[test]
    fn command_targets_serial_and_service() {
        assert_eq!(
            command("emulator-5554", "activity"),
            "adb -s emulator-5554 shell dumpsys activity"
        );
    }

    #[test]
    fn summary_reports_service_and_line_count() {
        let dump = parse(SAMPLE, "activity");
        assert_eq!(summary(&dump), "activity: 7 line(s)");
    }

    #[test]
    fn empty_text_yields_empty_results() {
        assert!(services("").is_empty());

        let dump = parse("", "activity");
        assert!(dump.service.is_empty());
        assert!(dump.lines.is_empty());
        assert!(scoped(&dump, "activity").is_empty());
        assert!(grep(&dump, "anything").is_empty());
        let view = view("", "activity", "", "");
        assert!(view.service.is_empty());
        assert!(view.lines.is_empty());
        assert!(view.section.is_none());
        assert_eq!(view.summary, ": 0 line(s) shown of 0");
    }

    #[test]
    fn view_prefers_a_section_over_a_needle() {
        let view = view(SAMPLE, "activity", "Section One", "gamma");
        assert_eq!(view.service, "activity");
        assert_eq!(view.section.as_deref(), Some("Section One"));
        assert_eq!(view.lines, vec!["  Section One:", "    alpha", "    beta"]);
        assert_eq!(view.summary, "activity: 3 line(s) shown of 7");
        // Outside the section the needle would match, but the section wins.
        assert!(!view.lines.iter().any(|line| line.contains("gamma")));
    }

    #[test]
    fn view_greps_without_a_section_and_returns_the_body_otherwise() {
        let searched = view(SAMPLE, "activity", "", "GAMMA");
        assert_eq!(searched.needle, "GAMMA");
        assert_eq!(searched.lines, vec!["    gamma"]);

        let body = view(SAMPLE, "package", "", "");
        assert_eq!(body.service, "package");
        assert_eq!(body.lines.len(), 3);
        assert!(body.section.is_none());
    }
}
