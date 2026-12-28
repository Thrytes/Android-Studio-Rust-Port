//! LSP protocol framing.
//!
//! JSON-RPC over stdio with `Content-Length: N\r\n\r\n` headers, exactly as
//! the Rust Studio host's `crate::lsp` client expects. stdout is reserved for
//! protocol traffic; nothing else is ever written there.

use serde_json::Value;
use std::io::{self, BufRead, Write};

/// Read one framed message from `reader`, or `None` at EOF.
pub fn read_message(reader: &mut impl BufRead) -> io::Result<Option<serde_json::Result<Value>>> {
    let mut reader = std::io::Read::take(reader, 8192);
    let mut length: Option<usize> = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some((name, rest)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("Content-Length") {
                if length.is_some() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "duplicate Content-Length",
                    ));
                }
                length = Some(rest.trim().parse().map_err(|_| {
                    io::Error::new(io::ErrorKind::InvalidData, "invalid Content-Length")
                })?);
            }
        }
    }
    let length = length
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "missing Content-Length"))?;
    if length > 8 * 1024 * 1024 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "frame too large",
        ));
    }
    let reader = reader.into_inner();
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body)?;
    Ok(Some(serde_json::from_slice(&body)))
}

/// Write one framed message to `writer`.
pub fn write_message(writer: &mut impl Write, message: &Value) -> io::Result<()> {
    let body = serde_json::to_vec(message)?;
    write!(writer, "Content-Length: {}\r\n\r\n", body.len())?;
    writer.write_all(&body)?;
    writer.flush()
}

/// A successful JSON-RPC response.
pub fn result(id: &Value, result: Value) -> Value {
    serde_json::json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

/// A JSON-RPC error response.
pub fn error(id: &Value, code: i32, message: &str) -> Value {
    serde_json::json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message }
    })
}

/// A JSON-RPC notification (no id).
pub fn notify(method: &str, params: Value) -> Value {
    serde_json::json!({ "jsonrpc": "2.0", "method": method, "params": params })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn frame_limits_and_eof() {
        assert!(read_message(&mut &b""[..]).unwrap().is_none());
        for input in [
            "Content-Length: 8388609\r\n\r\n",
            "Content-Length: 4\r\n\r\n{}",
            "Content-Length: 2\r\nContent-Length: 2\r\n\r\n{}",
        ] {
            assert!(read_message(&mut input.as_bytes()).is_err())
        }
    }
}
