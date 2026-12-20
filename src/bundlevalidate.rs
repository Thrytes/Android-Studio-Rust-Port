//! Bundle validation output for the IDE.
//!
//! `bundletool validate` reports malformed bundles as `ERROR:` lines, often
//! naming the module or manifest entry that failed. This module turns that
//! text into structured errors so the build log can point at the right module
//! or file instead of showing one long line. It is pure string work and can be
//! tested on its own with `rustc --edition 2021 --test src/bundlevalidate.rs`.

/// One validation failure, with the context bundletool managed to report.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Error {
    /// Module named by `(module 'base')` or a `:app` mention.
    pub module: Option<String>,
    /// File named by the message, such as `AndroidManifest.xml` or `res/...`.
    pub entry: Option<String>,
    /// The human-readable part of the `ERROR:` line.
    pub message: String,
}

/// Extensions that identify an entry inside a bundle.
///
/// The list is deliberately concrete: accepting every dotted token would turn
/// version numbers and sentence punctuation into fake manifest entries.
const ENTRY_EXTENSIONS: &[&str] = &[
    "xml", "so", "kt", "kts", "java", "json", "dex", "arsc", "png", "webp", "jpg",
    "jpeg", "gif", "svg", "jar", "aar", "aidl", "txt", "pb", "proto", "properties",
    "ttf", "otf", "mp3", "mp4", "wav", "ogg",
];

/// Parse bundletool's `ERROR:` lines into structured errors.
///
/// Lines are matched case-insensitively on the `ERROR:` prefix. The returned
/// errors are sorted by message so callers get stable output regardless of the
/// order bundletool printed them in.
pub fn parse_bundletool(text: &str) -> Vec<Error> {
    let mut errors: Vec<Error> = text
        .lines()
        .filter_map(error_body)
        .map(|body| Error {
            module: module_of(body),
            entry: entry_of(body),
            message: clean_message(body),
        })
        .collect();
    errors.sort_by(|left, right| left.message.cmp(&right.message));
    errors
}

/// One-line summary of a validation run.
///
/// Modules are deduplicated and sorted so the same failures always produce the
/// same summary. Errors without a module are grouped under `(no module)`.
pub fn summarize(errors: &[Error]) -> String {
    let mut modules: Vec<&str> = errors
        .iter()
        .map(|error| error.module.as_deref().unwrap_or("(no module)"))
        .collect();
    modules.sort_unstable();
    modules.dedup();

    if modules.is_empty() {
        return format!("{} error(s)", errors.len());
    }
    format!("{} error(s): {}", errors.len(), modules.join(", "))
}

/// The bundletool command used to validate a bundle.
pub fn command(bundle: &str) -> String {
    format!("bundletool validate --bundle={bundle}")
}

/// Whether bundletool's output contains no error lines.
pub fn is_valid(output: &str) -> bool {
    !output.lines().any(|line| error_body(line).is_some())
}

/// First module mentioned by an error line, in bundletool's original order.
///
/// Unlike [`parse_bundletool`] this does not sort: the first reported module is
/// the one the IDE should open when validation stops early.
pub fn malformed_module(output: &str) -> Option<String> {
    output.lines().filter_map(error_body).find_map(module_of)
}

/// First entry mentioned by an error line, in bundletool's original order.
///
/// The entry counterpart of [`malformed_module`]: the IDE can open the file
/// that validation named first.
pub fn malformed_entry(output: &str) -> Option<String> {
    output.lines().filter_map(error_body).find_map(entry_of)
}

/// One display line per error: `module: entry: message`, unknown parts left out.
pub fn report(errors: &[Error]) -> Vec<String> {
    errors
        .iter()
        .map(|error| {
            let mut parts: Vec<&str> = Vec::new();
            if let Some(module) = &error.module {
                parts.push(module);
            }
            if let Some(entry) = &error.entry {
                parts.push(entry);
            }
            parts.push(&error.message);
            parts.join(": ")
        })
        .collect()
}

/// First file-like token in `message`.
///
/// Tokens are cleaned of surrounding punctuation and optional `:line:column`
/// suffixes, then matched against [`ENTRY_EXTENSIONS`].
pub fn entry_of(message: &str) -> Option<String> {
    message
        .split_whitespace()
        .filter_map(entry_token)
        .next()
        .map(str::to_string)
}

/// Text after an `ERROR:` prefix, if the line is an error line.
fn error_body(line: &str) -> Option<&str> {
    let line = line.trim();
    let (head, body) = line.split_once(':')?;
    if head.trim().eq_ignore_ascii_case("ERROR") {
        Some(body.trim())
    } else {
        None
    }
}

/// Module from `module '<x>'`, or from a Gradle-style `:app` mention.
fn module_of(text: &str) -> Option<String> {
    quoted_module(text).or_else(|| colon_module(text))
}

/// Read the module name from `module 'base'` or `module "base"`.
fn quoted_module(text: &str) -> Option<String> {
    for quote in ['\'', '"'] {
        let marker = format!("module {quote}");
        let Some(start) = text.find(&marker) else {
            continue;
        };
        let rest = &text[start + marker.len()..];
        let Some(end) = rest.find(quote) else {
            continue;
        };
        let name = rest[..end].trim().trim_start_matches(':');
        if !name.is_empty() {
            return Some(name.to_string());
        }
    }
    None
}

/// Read a module from a token such as `:app` or `(:feature)`.
fn colon_module(text: &str) -> Option<String> {
    for raw in text.split_whitespace() {
        let token = raw.trim_matches(|ch: char| {
            !(ch.is_ascii_alphanumeric()
                || matches!(ch, ':' | '_' | '-' | '.' | '/' | '\\'))
        });
        let Some(rest) = token.strip_prefix(':') else {
            continue;
        };
        // Gradle module ids start with a letter or underscore. This also keeps
        // clock times and URL schemes from being read as modules.
        let name: String = rest
            .chars()
            .take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '_' || *ch == '-')
            .collect();
        if name
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_')
        {
            return Some(name);
        }
    }
    None
}

/// Message without the module and entry context that lives in their own fields.
fn clean_message(text: &str) -> String {
    let mut message = text.trim();

    // The module note is metadata, not part of the failure text. Only strip a
    // complete trailing parenthetical so a message that mentions a module in
    // prose keeps that sentence.
    for marker in ["(module '", "(module \""] {
        if let Some(start) = message.rfind(marker) {
            if message[start..].ends_with(')') {
                message = message[..start].trim_end();
            }
        }
    }

    // `... in AndroidManifest.xml` is the entry's location. Strip it only when
    // the whole tail is the entry we already extracted.
    if let Some(entry) = entry_of(message) {
        let suffix = format!(" in {entry}");
        if let Some(head) = message.strip_suffix(&suffix) {
            message = head.trim_end();
        }
    }

    // `... in :app` repeats the module that already has its own field.
    if let Some(module) = colon_module(message) {
        let suffix = format!(" in :{module}");
        if let Some(head) = message.strip_suffix(&suffix) {
            message = head.trim_end();
        }
    }

    if message.is_empty() {
        text.trim().to_string()
    } else {
        message.to_string()
    }
}

/// A cleaned file-like token, or nothing when the token has no known extension.
fn entry_token(raw: &str) -> Option<&str> {
    let token = clean_token(raw);
    if token.is_empty() {
        return None;
    }
    let extension = extension(token)?;
    ENTRY_EXTENSIONS
        .iter()
        .any(|known| extension.eq_ignore_ascii_case(known))
        .then_some(token)
}

/// Trim punctuation around a token and drop a trailing `:line:column`.
fn clean_token(raw: &str) -> &str {
    let token = raw.trim_matches(|ch: char| {
        !(ch.is_ascii_alphanumeric()
            || matches!(ch, '_' | '-' | '.' | '/' | '\\' | '$'))
    });
    let token = strip_line_suffix(token);
    token.trim_end_matches('.')
}

/// Remove numeric `:line` / `:column` suffixes without touching drive letters.
fn strip_line_suffix(mut token: &str) -> &str {
    loop {
        let Some((head, tail)) = token.rsplit_once(':') else {
            break;
        };
        if !tail.is_empty() && tail.chars().all(|ch| ch.is_ascii_digit()) {
            token = head;
        } else {
            break;
        }
    }
    token
}

/// Extension of the file name part of a path-like token.
fn extension(token: &str) -> Option<&str> {
    let name = token
        .rsplit(|ch| ch == '/' || ch == '\\')
        .next()
        .unwrap_or(token);
    let (stem, extension) = name.rsplit_once('.')?;
    if stem.is_empty() || extension.is_empty() {
        None
    } else {
        Some(extension)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_two_errors() {
        let text = "ERROR: missing resource (module 'base')\n\
                    ERROR: bad manifest in AndroidManifest.xml\n";
        let errors = parse_bundletool(text);
        assert_eq!(errors.len(), 2);
        assert_eq!(errors[0].message, "bad manifest");
        assert_eq!(errors[0].entry.as_deref(), Some("AndroidManifest.xml"));
        assert_eq!(errors[1].message, "missing resource");
        assert_eq!(errors[1].module.as_deref(), Some("base"));
    }

    #[test]
    fn module_extraction_prefers_explicit_module() {
        let errors = parse_bundletool("ERROR: duplicate class in :app (module 'feature')");
        assert_eq!(errors[0].module.as_deref(), Some("feature"));
    }

    #[test]
    fn module_extraction_reads_colon_mention() {
        let errors = parse_bundletool("ERROR: duplicate class in :app");
        assert_eq!(errors[0].module.as_deref(), Some("app"));
    }

    #[test]
    fn entry_extraction_handles_paths_and_line_numbers() {
        assert_eq!(
            entry_of("broken res/layout/main.xml here"),
            Some("res/layout/main.xml".to_string())
        );
        assert_eq!(
            entry_of("bad lib/arm64-v8a/libfoo.so"),
            Some("lib/arm64-v8a/libfoo.so".to_string())
        );
        assert_eq!(entry_of("Foo.kt:12:4"), Some("Foo.kt".to_string()));
        assert_eq!(entry_of("nothing file-like"), None);
    }

    #[test]
    fn parse_sorts_by_message() {
        let errors = parse_bundletool(
            "ERROR: z failure (module 'base')\nERROR: a failure (module 'feature')\n",
        );
        assert_eq!(errors[0].message, "a failure");
        assert_eq!(errors[1].message, "z failure");
    }

    #[test]
    fn summarize_unique_modules() {
        let errors = vec![
            Error {
                module: Some("base".to_string()),
                ..Error::default()
            },
            Error {
                module: Some("base".to_string()),
                ..Error::default()
            },
            Error {
                module: Some("feature".to_string()),
                ..Error::default()
            },
        ];
        assert_eq!(summarize(&errors), "3 error(s): base, feature");
    }

    #[test]
    fn summarize_none_module() {
        let errors = vec![Error::default()];
        assert_eq!(summarize(&errors), "1 error(s): (no module)");
    }

    #[test]
    fn is_valid_checks_for_error_lines() {
        assert!(is_valid("INFO: bundle looks fine\n"));
        assert!(!is_valid("INFO: checking\nERROR: bad manifest\n"));
    }

    #[test]
    fn malformed_module_is_first_in_output_order() {
        let output = "ERROR: first (module 'feature')\nERROR: second (module 'base')\n";
        assert_eq!(malformed_module(output).as_deref(), Some("feature"));
    }

    #[test]
    fn command_names_bundle() {
        assert_eq!(
            command("app-release.aab"),
            "bundletool validate --bundle=app-release.aab"
        );
    }

    #[test]
    fn empty_text_has_no_errors() {
        assert!(parse_bundletool("").is_empty());
        assert!(is_valid(""));
        assert_eq!(malformed_module(""), None);
    }

    #[test]
    fn malformed_entry_is_first_in_output_order() {
        let output = "ERROR: first in b.xml\nERROR: second in AndroidManifest.xml\n";
        assert_eq!(malformed_entry(output).as_deref(), Some("b.xml"));
        assert_eq!(malformed_entry("no errors here"), None);
    }

    #[test]
    fn report_names_module_and_entry() {
        let errors = parse_bundletool(
            "ERROR: bad manifest in AndroidManifest.xml (module 'base')\n\
             ERROR: duplicate class in :feature\n",
        );
        assert_eq!(
            report(&errors),
            vec![
                "base: AndroidManifest.xml: bad manifest".to_string(),
                "feature: duplicate class".to_string()
            ]
        );
        assert!(report(&[]).is_empty());
    }
}
