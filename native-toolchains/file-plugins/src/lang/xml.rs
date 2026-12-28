#[cfg(test)]
mod tests {
    use crate::languages::find_by_id;

    #[test]
    fn symbols_from_elements() {
        let engine = &find_by_id("xml").unwrap().ops;
        let text = "<resources><string name=\"app\">My App</string></resources>";
        let symbols = engine.symbols(text);
        assert!(symbols.iter().any(|s| s.name == "resources"));
        assert!(symbols.iter().any(|s| s.name == "string"));
        assert!(engine.diagnostics(text).is_empty());
    }

    #[test]
    fn rejects_malformed_xml() {
        let engine = &find_by_id("xml").unwrap().ops;
        let diags = engine.diagnostics("<unclosed");
        assert!(!diags.is_empty());
    }
}
