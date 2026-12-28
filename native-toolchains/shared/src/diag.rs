//! Shared diagnostics for the toolchain.
//!
//! A diagnostic carries a span, a severity, a message, a stable code and an
//! optional related-information list. Everything the parsers, the index and
//! the LSP server need is in one place: a diagnostic is plain data that
//! serializes to the LSP shape directly.

use crate::source::{Position, Span, SourceText};\n\n// Re-export Span so parsers can import it from the diagnostics module.\npub use crate::source::Span;

/// Diagnostic severity. Error is worst; `Ord` orders worst-first so `min`
/// picks the most severe item.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Error,
    Warning,
    Info,
    Hint,
}

impl Severity {
    /// LSP severity number (1..=4).
    pub fn to_lsp(self) -> u64 {
        match self {
            Self::Error => 1,
            Self::Warning => 2,
            Self::Info => 3,
            Self::Hint => 4,
        }
    }

    pub fn is_error(self) -> bool {
        matches!(self, Self::Error)
    }
}

impl std::fmt::Display for Severity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Error => write!(f, "error"),
            Self::Warning => write!(f, "warning"),
            Self::Info => write!(f, "info"),
            Self::Hint => write!(f, "hint"),
        }
    }
}

/// One related-information entry: a span plus a human label.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelatedInfo {
    pub span: Span,
    pub message: String,
}

/// One toolchain diagnostic.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub span: Span,
    pub severity: Severity,
    pub message: String,
    /// Stable identifier for the check, e.g. `kt.missing_brace`.
    pub code: Option<String>,
    pub related: Vec<RelatedInfo>,
}

impl Diagnostic {
    pub fn error(span: Span, message: impl Into<String>, code: impl Into<String>) -> Self {
        Self {
            span,
            severity: Severity::Error,
            message: message.into(),
            code: Some(code.into()),
            related: Vec::new(),
        }
    }

    pub fn warning(span: Span, message: impl Into<String>, code: impl Into<String>) -> Self {
        Self {
            span,
            severity: Severity::Warning,
            message: message.into(),
            code: Some(code.into()),
            related: Vec::new(),
        }
    }

    pub fn with_related(mut self, related: impl IntoIterator<Item = RelatedInfo>) -> Self {
        self.related.extend(related);
        self
    }

    /// Always-present severity is kept; use `if` for the coarse report.
    pub fn worst_severity(diagnostics: &[Diagnostic]) -> Option<Severity> {
        diagnostics.iter().map(|d| d.severity).min()
    }

    /// Convert to the LSP diagnostic shape for `source`. `uri` is the
    /// document's own URI, so related information points at the same document.
    pub fn to_lsp(&self, source: &SourceText, uri: &str) -> serde_json::Value {
        let start: Position = source.position(self.span.start);
        let end: Position = source.position(self.span.end);
        let mut value = serde_json::json!({
            "range": {
                "start": {"line": start.line, "character": start.character},
                "end": {"line": end.line, "character": end.character},
            },
            "severity": self.severity.to_lsp(),
            "message": self.message,
        });
        if let Some(code) = &self.code {
            value["code"] = serde_json::Value::String(code.clone());
        }
        if !self.related.is_empty() {
            value["relatedInformation"] = serde_json::Value::Array(
                self.related
                    .iter()
                    .map(|info| {
                        let start = source.position(info.span.start);
                        let end = source.position(info.span.end);
                        serde_json::json!({
                            "location": {
                                "uri": uri,
                                "range": {
                                    "start": {"line": start.line, "character": start.character},
                                    "end": {"line": end.line, "character": end.character},
                                }
                            },
                            "message": info.message,
                        })
                    })
                    .collect(),
            );
        }
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn severity_orders_worst_first() {
        assert!(Severity::Error < Severity::Warning);
        assert!(Severity::Warning < Severity::Info);
        assert!(Severity::Info < Severity::Hint);
    }

    #[test]
    fn to_lsp_serializes_range_and_code() {
        let text = "ab\ncd";
        let source = SourceText::new(text);
        let diag = Diagnostic::error(Span::new(0, 2), "boom", "kt.test");
        let value = diag.to_lsp(&source, "file:///test.kt");
        assert_eq!(value["severity"], 1);
        assert_eq!(value["code"], "kt.test");
        assert_eq!(value["range"]["start"]["line"], 0);
        assert_eq!(value["range"]["start"]["character"], 0);
        assert_eq!(value["message"], "boom");
    }

    #[test]
    fn related_info_serializes() {
        let source = SourceText::new("ab\ncd");
        let diag = Diagnostic::error(Span::new(3, 4), "outer", "kt.test")
            .with_related(vec![RelatedInfo {
                span: Span::new(0, 2),
                message: "inner".to_string(),
            }]);
        let value = diag.to_lsp(&source, "file:///test.kt");
        let related = value["relatedInformation"].as_array().unwrap();
        assert_eq!(related.len(), 1);
        assert_eq!(related[0]["message"], "inner");
    }
}
