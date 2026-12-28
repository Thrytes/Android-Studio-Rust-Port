use crate::{jsonformat, xmlformat};

pub const FORMATTERS: &[&str] = &["json", "xml", "yaml", "markdown", "csv", "tsv"];

pub fn format(id: &str, text: &str) -> Result<String, String> {
    let output = match id {
        "json" => {
            // Bound recursion before entering the IDE's recursive formatter.
            serde_json::from_str::<serde_json::Value>(text).map_err(|e| e.to_string())?;
            jsonformat::format(text)?
        }
        "xml" => {
            if text.contains("<![CDATA[")
                || text.contains("<!DOCTYPE")
                || text.contains("xml:space")
            {
                return Ok(text.into());
            }
            let tree = roxmltree::Document::parse(text).map_err(|e| e.to_string())?;
            for node in tree.descendants().filter(|n| n.is_element()) {
                let elements = node.children().any(|c| c.is_element());
                let sensitive = node.children().filter(|c| c.is_text()).any(|c| {
                    let value = c.text().unwrap_or_default();
                    if elements {
                        !value.trim_matches([' ', '\t', '\n', '\r']).is_empty()
                    } else {
                        value != value.trim()
                            || value.contains(['\r', '\n'])
                            || node
                                .children()
                                .any(|child| child.is_comment() || child.is_pi())
                    }
                });
                if sensitive || (elements && matches!(node.tag_name().name(), "string" | "item")) {
                    return Ok(text.into());
                }
            }
            let formatted = xmlformat::format(text);
            roxmltree::Document::parse(&formatted).map_err(|e| e.to_string())?;
            formatted
        }
        "yaml" => return crate::lang::yaml::format(text),
        "markdown" => return Ok(markdown(text)),
        "csv" | "tsv" => return table(text, if id == "csv" { b',' } else { b'\t' }),
        _ => return Err(format!("No formatter for {id}")),
    };
    // Keep the existing final newline and line endings for single-style files.
    let mut out = output.trim_end_matches(['\n', '\r']).to_owned();
    out.push_str(&text[text.trim_end_matches(['\n', '\r']).len()..]);
    if text.contains("\r\n") && !text.replace("\r\n", "").contains('\n') {
        out = out.replace("\r\n", "\n").replace('\n', "\r\n");
    }
    Ok(out)
}

pub fn fence(line: &str, active: &mut Option<(char, usize)>) -> bool {
    let trimmed = line.trim_start_matches(' ');
    if let Some((marker, count)) = *active {
        if trimmed.starts_with(marker)
            && trimmed.trim_end().len() >= count
            && trimmed.trim_end().chars().all(|c| c == marker)
        {
            *active = None;
        }
        return true;
    }
    if let Some(marker @ ('~' | '`')) = trimmed.chars().next() {
        let count = trimmed.chars().take_while(|c| *c == marker).count();
        if count >= 3 {
            *active = Some((marker, count));
            return true;
        }
    }
    false
}

// Limit edits to the separator after an ATX heading. Other whitespace can
// encode hard breaks, list nesting, indented code or table alignment.
fn markdown(text: &str) -> String {
    // Conservatively leave documents containing raw HTML or front matter alone.
    if text.contains('<') || text.starts_with("---") || text.starts_with("+++") {
        return text.into();
    }
    let mut active = None;
    let mut out = String::new();
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start_matches(' ');
        let hashes = trimmed.bytes().take_while(|b| *b == b'#').count();
        let body = &trimmed[hashes..];
        if !fence(line, &mut active)
            && line.len() - trimmed.len() < 4
            && (1..=6).contains(&hashes)
            && body.starts_with([' ', '\t'])
            && !body.trim().is_empty()
        {
            out.push_str(&line[..line.len() - body.len()]);
            out.push(' ');
            out.push_str(body.trim_start_matches([' ', '\t']));
        } else {
            out.push_str(line);
        }
    }
    if active.is_some() {
        text.into()
    } else {
        out
    }
}

// csv's reader is deliberately permissive. Refuse broken quotes before
// canonicalizing so a half-typed field cannot absorb subsequent records.
fn check_quotes(text: &str, delimiter: u8) -> Result<(), String> {
    enum State {
        Start,
        Plain,
        Quoted,
        Closed,
    }
    use State::*;
    let mut state = Start;
    for (offset, byte) in text.bytes().enumerate() {
        state = match (state, byte) {
            (Quoted, b'"') => Closed,
            (Quoted, _) | (Closed | Start, b'"') => Quoted,
            (_, b'\n' | b'\r') => Start,
            (_, b) if b == delimiter => Start,
            (Closed, _) | (Plain, b'"') => {
                return Err(format!("Unexpected character at byte {offset}"))
            }
            _ => Plain,
        }
    }
    if matches!(state, Quoted) {
        return Err("Unclosed quoted field".into());
    }
    Ok(())
}

fn table(text: &str, delimiter: u8) -> Result<String, String> {
    let input = text.strip_prefix('\u{feff}').unwrap_or(text);
    check_quotes(input, delimiter)?;
    let read = |source: &str| {
        csv::ReaderBuilder::new()
            .delimiter(delimiter)
            .has_headers(false)
            .from_reader(source.as_bytes())
            .into_records()
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    };
    let records = read(input)?;
    let mut output = String::new();
    let mut quoted = false;
    let mut start = 0;
    for (i, b) in input.bytes().chain([delimiter]).enumerate() {
        if b == b'"' {
            quoted = !quoted;
        }
        if !quoted && (b == delimiter || matches!(b, b'\r' | b'\n')) {
            let field = &input[start..i];
            let simple = field
                .strip_prefix('"')
                .and_then(|f| f.strip_suffix('"'))
                .filter(|f| {
                    !f.is_empty() && !f.contains(['"', delimiter as char, '\r', '\n', '\u{feff}'])
                });
            output.push_str(simple.unwrap_or(field));
            if i < input.len() {
                output.push(b as char)
            }
            start = i + 1;
        }
    }
    if read(&output)? != records {
        return Err("Changed field values".into());
    }
    if input.len() != text.len() {
        output.insert(0, '\u{feff}')
    }
    Ok(output)
}
