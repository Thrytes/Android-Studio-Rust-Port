//! Native debugger type for an Android run configuration.
//!
//! A run configuration can attach only the native (LLDB) debugger, attach both
//! the Java and native debuggers ("dual"), or let the IDE choose ("auto").
//! The choice is parsed from user text, turned into the runner arguments that
//! the launch passes to the debugger, and validated before a run starts.
//!
//! Only the standard library is used, so the module compiles standalone.

/// Attach LLDB only; the Java debugger stays out of the launch.
pub const NATIVE_ONLY: &str = "native-only";
/// Attach both the Java (JDWP) and native (LLDB) debuggers.
pub const DUAL: &str = "dual";
/// Let the IDE derive the debuggers from the module.
pub const AUTO: &str = "auto";

/// Classify user text, accepting a few common spellings.
///
/// Returns `None` for an unknown spelling so callers can decide whether to
/// fall back or report an error.
fn classify(text: &str) -> Option<&'static str> {
    // Underscores are a common spelling variant (`native_only`).
    let normalized = text.trim().to_ascii_lowercase().replace('_', "-");
    match normalized.as_str() {
        "native" | "native-only" | "nativeonly" | "lldb" | "lldb-only" => Some(NATIVE_ONLY),
        "dual" | "hybrid" | "both" | "java-native" => Some(DUAL),
        "auto" | "automatic" | "default" | "" => Some(AUTO),
        _ => None,
    }
}

/// Canonical debugger type: `"native-only"`, `"dual"` or `"auto"`.
///
/// An unknown spelling falls back to `auto`: quietly enabling a second
/// debugger that the user did not ask for would be worse than the default.
pub fn parse(text: &str) -> &'static str {
    classify(text).unwrap_or(AUTO)
}

/// Runner arguments for the chosen debugger type.
///
/// Native debugging connects LLDB on the forwarded port; the Java flag says
/// whether JDWP should attach to the same process.
pub fn runner_args(kind: &str) -> Vec<String> {
    match parse(kind) {
        NATIVE_ONLY => vec![
            "-Dlldb.connect=localhost:5039".to_string(),
            "-Djava.debug=false".to_string(),
        ],
        DUAL => vec![
            "-Dlldb.connect=localhost:5039".to_string(),
            "-Djava.debug=true".to_string(),
        ],
        // Auto forces nothing: the IDE derives the debuggers from the ABIs.
        _ => Vec::new(),
    }
}

/// Reject a spelling that is not a known debugger type.
pub fn validate(kind: &str) -> Result<(), String> {
    match classify(kind) {
        Some(_) => Ok(()),
        None => Err(format!(
            "unknown native debugger type `{kind}`; expected native-only, dual or auto"
        )),
    }
}

/// One-line label for the run configuration header.
pub fn summary(kind: &str) -> String {
    let kind = parse(kind);
    format!(
        "native debugger: {kind} ({} runner arg(s))",
        runner_args(kind).len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_canonical_names() {
        assert_eq!(parse("native-only"), NATIVE_ONLY);
        assert_eq!(parse("dual"), DUAL);
        assert_eq!(parse("auto"), AUTO);
    }

    #[test]
    fn parses_aliases_and_case() {
        assert_eq!(parse(" LLDB "), NATIVE_ONLY);
        assert_eq!(parse("Native_Only"), NATIVE_ONLY);
        assert_eq!(parse("hybrid"), DUAL);
        assert_eq!(parse("default"), AUTO);
        assert_eq!(parse(""), AUTO);
    }

    #[test]
    fn unknown_spelling_falls_back_to_auto() {
        assert_eq!(parse("gdb"), AUTO);
    }

    #[test]
    fn runner_args_differ_per_type() {
        assert_eq!(
            runner_args(NATIVE_ONLY),
            vec![
                "-Dlldb.connect=localhost:5039".to_string(),
                "-Djava.debug=false".to_string()
            ]
        );
        assert_eq!(
            runner_args(DUAL),
            vec![
                "-Dlldb.connect=localhost:5039".to_string(),
                "-Djava.debug=true".to_string()
            ]
        );
        assert!(runner_args(AUTO).is_empty());
    }

    #[test]
    fn validates_known_types() {
        assert_eq!(validate("native"), Ok(()));
        assert_eq!(validate("dual"), Ok(()));
        assert_eq!(validate(""), Ok(()));

        let error = validate("gdb").unwrap_err();
        assert!(error.contains("gdb"));
        assert!(error.contains("native-only"));
    }

    #[test]
    fn summary_shows_type_and_arg_count() {
        assert_eq!(summary("dual"), "native debugger: dual (2 runner arg(s))");
        assert_eq!(
            summary("native"),
            "native debugger: native-only (2 runner arg(s))"
        );
        assert_eq!(summary("auto"), "native debugger: auto (0 runner arg(s))");
    }
}
