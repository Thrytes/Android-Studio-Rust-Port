pub(crate) fn columns(text: &str, delimiter: u8) -> Vec<(std::ops::Range<usize>, u64)> {
    let mut start = if text.starts_with('\u{feff}') { 3 } else { 0 };
    let mut quoted = false;
    let mut columns = Vec::new();
    for (i, b) in text.bytes().chain(*b"\n").enumerate() {
        if b == b'"' {
            quoted = !quoted;
        }
        if !quoted && (b == delimiter || b == b'\n' || b == b'\r') {
            let mut span = start..i;
            if span.len() >= 2 && text[span.clone()].starts_with('"') {
                span.start += 1;
                span.end -= 1
            }
            if !span.is_empty() {
                columns.push((span, 8))
            }
            if b != delimiter {
                break;
            }
            start = i + 1;
        }
    }
    columns
}
#[cfg(test)]
mod tests {
    use crate::languages::find_by_id;

    #[test]
    fn symbols_from_header() {
        let engine = &find_by_id("csv").unwrap().ops;
        let text = "name,age,city\nAlice,30,London\n";
        let symbols = engine.symbols(text);
        assert!(symbols.iter().any(|s| s.name == "name"));
        assert!(symbols.iter().any(|s| s.name == "city"));
        assert!(engine.diagnostics(text).is_empty());
    }

    #[test]
    fn tsv_engine() {
        let engine = &find_by_id("tsv").unwrap().ops;
        let text = "name\tage\nAlice\t30\n";
        assert!(engine.symbols(text).iter().any(|s| s.name == "name"));
        assert!(engine.diagnostics(text).is_empty());
    }
}
