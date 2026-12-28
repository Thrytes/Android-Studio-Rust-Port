#[cfg(test)]
mod tests {
    use crate::languages::find_by_id;

    #[test]
    fn parses_tables_and_keys() {
        let engine = &find_by_id("toml").unwrap().ops;
        let text = "[package]\nname = \"app\"\nversion = \"0.1.0\"\n";
        let symbols = engine.symbols(text);
        assert!(symbols.iter().any(|s| s.name == "package"));
        assert!(engine.diagnostics(text).is_empty());
    }

    #[test]
    fn rejects_malformed_toml() {
        let engine = &find_by_id("toml").unwrap().ops;
        let diags = engine.diagnostics("= not valid");
        assert!(!diags.is_empty());
    }
}
