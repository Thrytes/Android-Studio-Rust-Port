//! Severity filtering for the Problems view (`RS-294`).
//!
//! The Problems view lists diagnostics from the language server, local
//! inspections and the build. Hiding informational findings must never hide an
//! error, so severities are ordered and every filter keeps everything at or
//! above the selected floor.

/// Severity of one problem, ordered from least to most important.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Info,
    Warning,
    Error,
}

/// Parse a severity as the UI or a report spells it.
///
/// Unknown words return `None` instead of guessing a level: a filter that
/// silently treated junk as `Info` could hide errors.
pub fn parse(label: &str) -> Option<Severity> {
    match label.trim().to_ascii_lowercase().as_str() {
        "info" | "information" | "hint" | "note" => Some(Severity::Info),
        "warning" | "warn" => Some(Severity::Warning),
        "error" | "fatal" => Some(Severity::Error),
        _ => None,
    }
}

/// Human label for the filter selector.
pub fn label(severity: Severity) -> &'static str {
    match severity {
        Severity::Info => "Info",
        Severity::Warning => "Warnings",
        Severity::Error => "Errors",
    }
}

/// Whether a problem at `severity` passes a filter with the given floor.
pub fn keep(severity: Severity, minimum: Severity) -> bool {
    severity >= minimum
}

/// Indices of the problems that pass, in their original order.
///
/// The Problems view keeps its rows in place and skips hidden ones, so the
/// indices are what the caller needs to drive visibility.
pub fn visible(severities: &[Severity], minimum: Severity) -> Vec<usize> {
    severities
        .iter()
        .enumerate()
        .filter(|(_, severity)| keep(**severity, minimum))
        .map(|(index, _)| index)
        .collect()
}

/// `(shown, hidden)` counts for the filter's status line.
pub fn counts(severities: &[Severity], minimum: Severity) -> (usize, usize) {
    let shown = severities
        .iter()
        .filter(|severity| keep(**severity, minimum))
        .count();
    (shown, severities.len() - shown)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn severity_order_is_info_warning_error() {
        assert!(Severity::Info < Severity::Warning);
        assert!(Severity::Warning < Severity::Error);
    }

    #[test]
    fn parses_the_common_spellings() {
        assert_eq!(parse("info"), Some(Severity::Info));
        assert_eq!(parse("Information"), Some(Severity::Info));
        assert_eq!(parse(" hint "), Some(Severity::Info));
        assert_eq!(parse("warn"), Some(Severity::Warning));
        assert_eq!(parse("WARNING"), Some(Severity::Warning));
        assert_eq!(parse("error"), Some(Severity::Error));
        assert_eq!(parse("fatal"), Some(Severity::Error));
        assert_eq!(parse("weird"), None);
        assert_eq!(parse(""), None);
    }

    #[test]
    fn hiding_info_keeps_every_error() {
        let severities = [
            Severity::Info,
            Severity::Error,
            Severity::Warning,
            Severity::Info,
            Severity::Error,
        ];
        assert_eq!(visible(&severities, Severity::Warning), vec![1, 2, 4]);
        assert_eq!(visible(&severities, Severity::Info), vec![0, 1, 2, 3, 4]);
        assert_eq!(visible(&severities, Severity::Error), vec![1, 4]);
    }

    #[test]
    fn an_empty_view_has_no_rows() {
        assert!(visible(&[], Severity::Info).is_empty());
        assert_eq!(counts(&[], Severity::Warning), (0, 0));
    }

    #[test]
    fn counts_report_shown_and_hidden() {
        let severities = [Severity::Info, Severity::Warning, Severity::Error];
        assert_eq!(counts(&severities, Severity::Info), (3, 0));
        assert_eq!(counts(&severities, Severity::Warning), (2, 1));
        assert_eq!(counts(&severities, Severity::Error), (1, 2));
    }

    #[test]
    fn labels_name_the_filter_levels() {
        assert_eq!(label(Severity::Info), "Info");
        assert_eq!(label(Severity::Warning), "Warnings");
        assert_eq!(label(Severity::Error), "Errors");
    }
}
