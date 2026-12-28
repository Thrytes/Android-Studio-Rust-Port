use yaml_parser::SyntaxKind::{COLON, WHITESPACE};

pub(crate) fn parse(text: &str) -> Result<yaml_parser::SyntaxNode, String> {
    // Bound both flow and block nesting before entering recursive descent.
    if text.matches(['[', '{']).count() > 48
        || text.lines().any(|line| {
            line.len() - line.trim_start().len() > 48 || line.matches("- ").count() > 24
        })
    {
        return Err("YAML exceeds nesting budget".into());
    }

    yaml_parser::parse(text).map_err(|e| e.to_string())
}

pub(crate) fn declarations(text: &str) -> Option<Vec<(std::ops::Range<usize>, u64)>> {
    use yaml_parser::SyntaxKind::{ANCHOR_PROPERTY, BLOCK_MAP_KEY, FLOW_MAP_KEY};
    let tree = parse(text).ok()?;
    let mut out = Vec::new();
    for node in tree.descendants() {
        let kind = match node.kind() {
            BLOCK_MAP_KEY | FLOW_MAP_KEY => 20,
            ANCHOR_PROPERTY => 13,
            _ => continue,
        };
        let range = node.text_range();
        let mut span = usize::from(range.start())..usize::from(range.end());
        let name = &text[span.clone()];
        if kind == 13 {
            span.start += 1
        } else if name.len() >= 2 && name.starts_with(['"', '\'']) && name.ends_with(['"', '\'']) {
            span.start += 1;
            span.end -= 1;
        }
        out.push((span, kind));
    }
    Some(out)
}

pub(crate) fn format(text: &str) -> Result<String, String> {
    let tree = parse(text)?;
    let mut out = String::new();
    let mut after_colon = false;
    for token in tree
        .descendants_with_tokens()
        .filter_map(|e| e.into_token())
    {
        if after_colon && token.kind() == WHITESPACE && token.text().bytes().all(|b| b == b' ') {
            out.push(' ');
        } else {
            out.push_str(token.text())
        }
        after_colon = token.kind() == COLON;
    }
    parse(&out)?;
    Ok(out)
}
#[cfg(test)]
mod tests {
    use crate::languages::find_by_id;

    #[test]
    fn symbols_from_top_level_keys() {
        let engine = &find_by_id("yaml").unwrap().ops;
        let text = "server:\n  host: localhost\n  port: 8080\nitems:\n  - a\n  - b\n";
        let symbols = engine.symbols(text);
        assert!(symbols.iter().any(|s| s.name == "server"));
        assert!(symbols.iter().any(|s| s.name == "items"));
    }

    #[test]
    fn completions_suggest_literals() {
        let engine = &find_by_id("yaml").unwrap().ops;
        let items = engine.completions("tru", 3);
        assert!(items.iter().any(|i| i.label == "true"));
    }
}
