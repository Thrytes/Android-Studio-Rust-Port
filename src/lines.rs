//! Line reading that survives bytes which are not valid UTF-8.
//!
//! Build tools and logcat print localized text in the console code page. A
//! single undecodable byte used to stop the reader (`lines()` returns an error
//! and `map_while(Result::ok)` ends the iterator), hiding every later line —
//! including the actual compiler error. These readers consume by newline and
//! decode lossily, so bad bytes become U+FFFD and reading continues. Real I/O
//! failures are still reported separately.

use std::io::{BufRead, Error, ErrorKind, Result};

pub struct LossyLines<R> {
    reader: R,
    buf: Vec<u8>,
    done: bool,
}

/// Read lines as bytes, decode with replacement characters, and keep going.
pub fn lossy_lines<R: BufRead>(reader: R) -> LossyLines<R> {
    LossyLines {
        reader,
        buf: Vec::new(),
        done: false,
    }
}

impl<R: BufRead> Iterator for LossyLines<R> {
    type Item = Result<String>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        self.buf.clear();
        match self.reader.read_until(b'\n', &mut self.buf) {
            Ok(0) => {
                self.done = true;
                None
            }
            Ok(_) => {
                let mut bytes = self.buf.as_slice();
                if let Some((&b'\n', rest)) = bytes.split_last() {
                    bytes = rest;
                }
                if let Some((&b'\r', rest)) = bytes.split_last() {
                    bytes = rest;
                }
                Some(Ok(String::from_utf8_lossy(bytes).into_owned()))
            }
            Err(e) => {
                // I/O is different from decoding: stop, but say why.
                self.done = true;
                Some(Err(e))
            }
        }
    }
}

/// Collect a whole stream for callers that want `String` (adb one-shot output).
pub fn read_lossy_string<R: BufRead>(mut reader: R) -> Result<String> {
    let mut out = String::new();
    for line in lossy_lines(&mut reader) {
        let line = line?;
        out.push_str(&line);
        out.push('\n');
    }
    Ok(out)
}

/// `Error` helper used by tests and callers that surface stream failures.
pub fn stream_error(error: &Error) -> String {
    match error.kind() {
        ErrorKind::UnexpectedEof => "the output stream ended unexpectedly".to_string(),
        _ => format!("could not read process output: {error}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn invalid_bytes_are_replaced_and_reading_continues() {
        let bytes = b"first line\nbroken \xFF\xFE here\nFINAL: compile failed\n";
        let lines: Vec<String> = lossy_lines(Cursor::new(&bytes[..]))
            .map(|l| l.unwrap())
            .collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0], "first line");
        assert!(
            lines[1].contains('\u{FFFD}') && lines[1].contains("broken"),
            "lossy decode: {:?}",
            lines[1]
        );
        assert_eq!(lines[2], "FINAL: compile failed");
    }

    #[test]
    fn valid_unicode_and_crlf_are_preserved() {
        let bytes = "héllo 🌍\r\nsecond\r\n".as_bytes();
        let lines: Vec<String> = lossy_lines(Cursor::new(bytes))
            .map(|l| l.unwrap())
            .collect();
        assert_eq!(lines, vec!["héllo 🌍", "second"]);
    }

    #[test]
    fn a_really_io_failure_is_reported_as_an_error() {
        struct Failing;
        impl std::io::Read for Failing {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::Error::new(ErrorKind::Other, "pipe broke"))
            }
        }
        impl BufRead for Failing {
            fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
                Err(std::io::Error::new(ErrorKind::Other, "pipe broke"))
            }
            fn consume(&mut self, _: usize) {}
        }

        let mut lines = lossy_lines(Failing);
        let error = lines.next().expect("one item").unwrap_err();
        assert!(error.to_string().contains("pipe broke"));
        assert!(lines.next().is_none());
    }

    #[test]
    fn a_trailing_line_without_newline_is_kept() {
        let lines: Vec<String> = lossy_lines(Cursor::new(b"no newline".as_slice()))
            .map(|l| l.unwrap())
            .collect();
        assert_eq!(lines, vec!["no newline"]);
    }
}
