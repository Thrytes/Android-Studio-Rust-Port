#[cfg(test)]
mod tests {
    use crate::languages::find_by_id;

    #[test]
    fn validates_and_symbols() {
        let engine = &find_by_id("json").unwrap().ops;
        let text = "{\"app\": {\"name\": \"Rust Studio\", \"version\": 1}}";
        let symbols = engine.symbols(text);
        assert!(symbols.iter().any(|s| s.name == "app"));
        assert!(symbols.iter().any(|s| s.name == "name"));
        assert!(engine.diagnostics(text).is_empty());
    }

    #[test]
    fn rejects_malformed_json() {
        let engine = &find_by_id("json").unwrap().ops;
        let diags = engine.diagnostics("{unclosed");
        assert!(!diags.is_empty());
        assert_eq!(diags[0].severity, crate::types::SEVERITY_ERROR);
    }

    #[test]
    fn completions_suggest_literals() {
        let engine = &find_by_id("json").unwrap().ops;
        let items = engine.completions("tru", 3);
        assert!(items.iter().any(|i| i.label == "true"));
    }
}
