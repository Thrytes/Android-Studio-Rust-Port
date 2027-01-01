use crate::{
    languages::{detect, find_by_id, Language},
    protocol::*,
    types::*,
};
use serde_json::{json, Value};
use std::{collections::HashMap, io};

struct Document {
    text: String,
    version: i64,
    language: &'static Language,
}

fn change(doc: &mut Document, params: &Value) -> Option<()> {
    let version = params["textDocument"]["version"].as_i64()?;
    if version <= doc.version {
        return None;
    }
    let mut text = doc.text.clone();
    for edit in params["contentChanges"].as_array()? {
        let replacement = edit["text"].as_str()?;
        if let Some(value) = edit.get("range") {
            let range: Range = serde_json::from_value(value.clone()).ok()?;
            let start = checked_byte(&text, range.start)?;
            let end = checked_byte(&text, range.end)?;
            if start > end {
                return None;
            }
            text.replace_range(start..end, replacement);
        } else {
            text = replacement.into()
        }
        if text.len() > 8388608 {
            return None;
        }
    }
    doc.text = text;
    doc.version = version;
    Some(())
}

#[derive(Default)]
struct Server {
    docs: HashMap<String, Document>,
    shutdown: bool,
}

impl Server {
    fn update(&mut self, method: &str, p: &Value) -> Option<Value> {
        let td = &p["textDocument"];
        let uri = td["uri"].as_str()?;
        match method {
            "textDocument/didOpen" => {
                let language = td["languageId"]
                    .as_str()
                    .and_then(find_by_id)
                    .or_else(|| detect(&decode(uri)?))?;
                self.docs.insert(
                    uri.into(),
                    Document {
                        text: td["text"].as_str()?.into(),
                        version: td["version"].as_i64()?,
                        language,
                    },
                );
            }
            "textDocument/didChange" => change(self.docs.get_mut(uri)?, p)?,
            "textDocument/didClose" => {
                self.docs.remove(uri)?;
                return Some(notify(
                    "textDocument/publishDiagnostics",
                    json!({"uri":uri,"diagnostics":[]}),
                ));
            }
            _ => return None,
        }
        let doc = self.docs.get(uri)?;
        let diagnostics: Vec<_> = doc
            .language
            .ops
            .diagnostics(&doc.text)
            .into_iter()
            .map(|d| {
                json!({
                    "range": d.range,
                    "severity": d.severity,
                    "message": d.message,
                    "source": "rstudio-files"
                })
            })
            .collect();
        Some(notify(
            "textDocument/publishDiagnostics",
            json!({"uri":uri,"version":doc.version,"diagnostics":diagnostics}),
        ))
    }

    fn request(&mut self, id: &Value, method: &str, p: &Value) -> Option<Value> {
        match method {
            "initialize" => {
                return Some(result(
                    id,
                    json!({"capabilities":{
                        "textDocumentSync":2,
                        "documentSymbolProvider":true,
                        "completionProvider":{},
                        "hoverProvider":true,
                        "definitionProvider":true,
                        "referencesProvider":true,
                        "documentFormattingProvider":true
                    }}),
                ))
            }
            "shutdown" => {
                self.shutdown = true;
                return Some(result(id, Value::Null));
            }
            "textDocument/documentSymbol"
            | "textDocument/formatting"
            | "textDocument/hover"
            | "textDocument/completion"
            | "textDocument/definition"
            | "textDocument/references" => {}
            _ => return Some(error(id, -32601, "Unknown method")),
        }
        let uri = p["textDocument"]["uri"].as_str()?;
        let doc = self.docs.get(uri)?;
        let text = &doc.text;
        let ops = &doc.language.ops;
        let location = |range: Range| json!({"uri":uri,"range":range});
        let answer = match method {
            "textDocument/documentSymbol" => {
                let symbols = ops.symbols(text).into_iter().map(|symbol| {
                    json!({
                        "name":symbol.name,
                        "kind":symbol.kind,
                        "range":symbol.range,
                        "selectionRange":symbol.range
                    })
                });
                Value::Array(symbols.collect())
            }
            "textDocument/formatting" => match ops.formatting(text) {
                Ok(new) if new != *text => {
                    let range = byte_range_to_range(text, 0..text.len());
                    json!([{"range":range,"newText":new}])
                }
                _ => json!([]),
            },
            _ => {
                let position = serde_json::from_value(p["position"].clone()).ok()?;
                let Some(byte) = checked_byte(text, position) else {
                    let empty = match method {
                        "textDocument/hover" | "textDocument/definition" => Value::Null,
                        _ => json!([]),
                    };
                    return Some(result(id, empty));
                };
                let offset = text[..byte].chars().count();
                match method {
                    "textDocument/hover" => ops
                        .hover(text, offset)
                        .map(|contents| json!({"contents":contents}))
                        .unwrap_or_default(),
                    "textDocument/completion" => {
                        let items = ops.completions(text, offset).into_iter().map(|item| {
                            json!({
                                "label":item.label,
                                "insertText":item.insert_text,
                                "detail":item.detail
                            })
                        });
                        Value::Array(items.collect())
                    }
                    "textDocument/definition" => ops
                        .definition(text, offset)
                        .map(location)
                        .unwrap_or_default(),
                    _ => {
                        let declaration = ops.definition(text, offset);
                        let include = p["context"]["includeDeclaration"] != false;
                        let references = ops
                            .references(text, offset)
                            .into_iter()
                            .filter(|r| include || Some(*r) != declaration)
                            .map(location);
                        Value::Array(references.collect())
                    }
                }
            }
        };
        Some(result(id, answer))
    }
}

fn decode(uri: &str) -> Option<String> {
    let mut bytes = uri.bytes();
    let mut out = Vec::new();
    while let Some(b) = bytes.next() {
        out.push(if b == b'%' {
            let high = (bytes.next()? as char).to_digit(16)?;
            (high * 16 + (bytes.next()? as char).to_digit(16)?) as u8
        } else {
            b
        });
    }
    String::from_utf8(out).ok()
}

pub fn run_stdio() -> io::Result<()> {
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let mut server = Server::default();
    while let Some(frame) = read_message(&mut input)? {
        let Ok(m) = frame else {
            write_message(&mut output, &error(&Value::Null, -32700, "Parse error"))?;
            continue;
        };
        let id = &m["id"];
        let method = m["method"].as_str();
        let params = &m["params"];
        let reply = if m["jsonrpc"] != "2.0"
            || method.is_none()
            || !(id.is_null() || id.is_string() || id.is_number())
        {
            Some(error(&Value::Null, -32600, "Invalid request"))
        } else if m.get("id").is_none() {
            if method == Some("exit") {
                break;
            }
            if server.shutdown {
                None
            } else {
                server.update(method.unwrap_or_default(), params)
            }
        } else if server.shutdown {
            Some(error(id, -32600, "Shut down"))
        } else {
            Some(
                server
                    .request(id, method.unwrap_or_default(), params)
                    .unwrap_or_else(|| {
                        error(id, -32602, "Invalid parameters or unopened document")
                    }),
            )
        };
        if let Some(value) = reply {
            write_message(&mut output, &value)?
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open_json(server: &mut Server, uri: &str, text: &str) {
        server.update(
            "textDocument/didOpen",
            &json!({
                "textDocument": {
                    "uri": uri,
                    "languageId": "json",
                    "version": 1,
                    "text": text
                }
            }),
        );
    }

    #[test]
    fn out_of_range_positions_return_empty_results() {
        let mut server = Server::default();
        let uri = "file:///data.json";
        open_json(&mut server, uri, "{\n  \"b\": 2\n}\n");

        // Column past end of line 0 ("{").
        let hover = server
            .request(
                &json!(1),
                "textDocument/hover",
                &json!({"textDocument":{"uri":uri},"position":{"line":0,"character":99}}),
            )
            .unwrap();
        assert_eq!(hover["result"], Value::Null, "{hover}");
        assert!(hover.get("error").is_none(), "{hover}");

        // Line past end of file.
        let def = server
            .request(
                &json!(2),
                "textDocument/definition",
                &json!({"textDocument":{"uri":uri},"position":{"line":999,"character":2}}),
            )
            .unwrap();
        assert_eq!(def["result"], Value::Null, "{def}");

        let comp = server
            .request(
                &json!(3),
                "textDocument/completion",
                &json!({"textDocument":{"uri":uri},"position":{"line":999,"character":50}}),
            )
            .unwrap();
        assert_eq!(comp["result"], json!([]), "{comp}");

        let refs = server
            .request(
                &json!(4),
                "textDocument/references",
                &json!({"textDocument":{"uri":uri},"position":{"line":5,"character":5},"context":{"includeDeclaration":true}}),
            )
            .unwrap();
        assert_eq!(refs["result"], json!([]), "{refs}");
    }

    #[test]
    fn empty_unicode_and_invalid_requests_behave_correctly() {
        let mut server = Server::default();
        let uri = "file:///empty.json";
        open_json(&mut server, uri, "");
        let hover = server
            .request(
                &json!(1),
                "textDocument/hover",
                &json!({"textDocument":{"uri":uri},"position":{"line":0,"character":0}}),
            )
            .unwrap();
        assert_eq!(hover["result"], Value::Null);

        let uni_uri = "file:///uni.json";
        open_json(&mut server, uni_uri, "{\"msg\":\"héllo 🚀\"}\n");
        let uni_hover = server
            .request(
                &json!(2),
                "textDocument/hover",
                &json!({"textDocument":{"uri":uni_uri},"position":{"line":0,"character":500}}),
            )
            .unwrap();
        assert_eq!(uni_hover["result"], Value::Null);

        // Unopened document and malformed position still return None -> -32602.
        assert!(server
            .request(
                &json!(3),
                "textDocument/hover",
                &json!({"textDocument":{"uri":"file:///missing.json"},"position":{"line":0,"character":0}}),
            )
            .is_none());
        assert!(server
            .request(
                &json!(4),
                "textDocument/hover",
                &json!({"textDocument":{"uri":uri},"position":{"line":"bad","character":0}}),
            )
            .is_none());
    }
}
