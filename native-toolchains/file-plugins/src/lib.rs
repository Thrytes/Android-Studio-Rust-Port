//! Native file language server.
mod engine;
mod format;
mod lang;
mod languages;
mod protocol;
pub mod server;
pub mod types;

pub mod jsonformat;
mod xmlformat;
pub use format::FORMATTERS;
pub use languages::{all, detect, manifest, Language, MANIFEST_API};
pub use types::{Diagnostic, Position, Range, Symbol, Token};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exports_detect_and_manifest() {
        assert_eq!(detect("a.json").map(|l| l.id), Some("json"));
        let text = manifest();
        assert!(text.contains("api = 305"));
        assert!(text.contains("capabilities = [\"spawn\", \"project-read\"]"));
    }
}
