//! Hex view for binary files, the way Android Studio shows them.
//!
//! Opening a PNG or a `.dex` in a text editor produces garbage, so the IDE
//! switches to a hex view instead. This module is the pure formatting half:
//! `dump` yields structured rows for a table widget, `dump_text` the classic
//! `hexdump -C`-style block, and `looks_binary` decides which view to use.
//!
//! Every function accepts arbitrary bytes and never panics; a zero row width
//! is clamped to one byte.

/// Bytes per row in `dump_text`, matching the usual 16-byte hex dump.
const ROW: usize = 16;

/// How much of a file `looks_binary` inspects. The head settles the answer,
/// and a multi-gigabyte APK should not be read twice just to open it.
const SAMPLE: usize = 8 * 1024;

/// Percentage of non-text bytes above which a sample counts as binary.
const NON_TEXT_PERCENT: usize = 30;

/// One row of a hex view: byte offset, hex column and ASCII column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HexLine {
    pub offset: usize,
    pub hex: String,
    pub ascii: String,
}

/// Split `bytes` into rows of `width` bytes.
///
/// `width` comes from the window layout, which is zero before the first
/// paint; clamping keeps that initial call from looping or panicking.
pub fn dump(bytes: &[u8], width: usize) -> Vec<HexLine> {
    let width = width.max(1);
    bytes
        .chunks(width)
        .enumerate()
        .map(|(index, chunk)| HexLine {
            offset: index * width,
            hex: chunk
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<Vec<_>>()
                .join(" "),
            ascii: chunk.iter().map(|&byte| ascii_char(byte)).collect(),
        })
        .collect()
}

/// Render `bytes` as a `hexdump -C`-style block, 16 bytes per row.
///
/// The hex column is padded so the `|...|` ASCII column stays aligned even on
/// the last, partial row, and the ASCII column itself is padded with dots.
/// Rows end with `\n`; empty input yields an empty string.
pub fn dump_text(bytes: &[u8]) -> String {
    let mut out = String::new();
    for (index, chunk) in bytes.chunks(ROW).enumerate() {
        let offset = index * ROW;
        let mut hex = String::new();
        for (position, byte) in chunk.iter().enumerate() {
            if position > 0 {
                hex.push(' ');
                // Extra gap between the two 8-byte halves, as in hexdump -C.
                if position == ROW / 2 {
                    hex.push(' ');
                }
            }
            hex.push_str(&format!("{byte:02x}"));
        }
        // Two hex digits plus a separator per byte fills the column exactly,
        // so this also pads the last row's missing bytes.
        while hex.len() < ROW * 3 {
            hex.push(' ');
        }
        let ascii: String = chunk.iter().map(|&byte| ascii_char(byte)).collect();
        out.push_str(&format!(
            "{offset:08x}  {hex}  |{ascii}{}|\n",
            ".".repeat(ROW - ascii.len())
        ));
    }
    out
}

/// Whether `bytes` should open in the hex view instead of the text editor.
///
/// Rule, applied to the first 8 KiB only: a NUL byte means binary; otherwise
/// the sample is binary when more than 30% of its bytes are not text. Text
/// means printable ASCII, common whitespace, or a sample that is valid UTF-8
/// as a whole - so non-ASCII prose (CJK, emoji) is not mistaken for data,
/// while compressed or compiled output trips the ratio.
pub fn looks_binary(bytes: &[u8]) -> bool {
    let sample = &bytes[..bytes.len().min(SAMPLE)];
    if sample.contains(&0) {
        return true;
    }
    match std::str::from_utf8(sample) {
        Ok(_) => false,
        // Only the last character was cut by the sample limit; everything
        // before it is valid UTF-8, which is text.
        Err(error) if error.error_len().is_none() => false,
        Err(_) => {
            let non_text = sample.iter().filter(|byte| !is_text_byte(**byte)).count();
            non_text * 100 > sample.len() * NON_TEXT_PERCENT
        }
    }
}

/// Printable ASCII stays itself; everything else becomes a dot so control
/// characters cannot reach the terminal or a table cell.
fn ascii_char(byte: u8) -> char {
    if (0x20..=0x7E).contains(&byte) {
        byte as char
    } else {
        '.'
    }
}

/// Bytes that appear in ordinary text: printable ASCII plus the common
/// whitespace controls.
fn is_text_byte(byte: u8) -> bool {
    matches!(byte, 0x20..=0x7E | b'\t' | b'\n' | 0x0B | 0x0C | b'\r')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_input_has_no_rows() {
        assert!(dump(&[], 16).is_empty());
        assert_eq!(dump_text(&[]), "");
        assert!(!looks_binary(&[]));
    }

    #[test]
    fn short_input_is_padded_with_dots() {
        let lines = dump(b"Hi", 4);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].offset, 0);
        assert_eq!(lines[0].hex, "48 69");
        assert_eq!(lines[0].ascii, "Hi");

        let text = dump_text(b"Hi");
        assert_eq!(text.lines().count(), 1);
        assert!(text.starts_with("00000000  48 69 "), "{text:?}");
        assert!(text.ends_with("|Hi..............|\n"), "{text:?}");
    }

    #[test]
    fn exactly_one_row_is_not_split() {
        let bytes = *b"0123456789abcdef";
        assert_eq!(dump(&bytes, 16).len(), 1);
        assert_eq!(
            dump_text(&bytes),
            "00000000  30 31 32 33 34 35 36 37  38 39 61 62 63 64 65 66  |0123456789abcdef|\n"
        );
    }

    #[test]
    fn offset_grows_with_each_row() {
        let bytes: Vec<u8> = (0..20).collect();
        let lines = dump(&bytes, 16);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].offset, 0);
        assert_eq!(lines[1].offset, 16);

        let text = dump_text(&bytes);
        assert!(text.contains("00000000  "), "{text:?}");
        assert!(text.contains("00000010  "), "{text:?}");
    }

    #[test]
    fn zero_width_is_clamped_to_one() {
        let lines = dump(b"abc", 0);
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[1].offset, 1);
        assert_eq!(lines[1].hex, "62");
        assert_eq!(lines[1].ascii, "b");
    }

    #[test]
    fn non_printable_bytes_become_dots() {
        let bytes = [0x00, 0x1F, 0x7F, 0x80, b'~', b'A'];
        let line = &dump(&bytes, bytes.len())[0];
        assert_eq!(line.hex, "00 1f 7f 80 7e 41");
        assert_eq!(line.ascii, "....~A");
    }

    #[test]
    fn looks_binary_separates_text_from_data() {
        assert!(!looks_binary(b"plain text\nwith lines\n"));
        assert!(
            !looks_binary("héllo wörld".as_bytes()),
            "valid UTF-8 is text"
        );
        assert!(looks_binary(b"abc\0def"), "NUL wins even in mostly text");
        assert!(looks_binary(&[0xFF; 64]), "high bytes are not text");
        assert!(looks_binary(&[0x80, 0x81, 0x82, 0x83]));
    }

    #[test]
    fn a_few_stray_bytes_do_not_make_text_binary() {
        let mut data = vec![b'a'; 100];
        data.extend_from_slice(&[0xFF; 10]);
        assert!(!looks_binary(&data), "10% non-text is below the 30% limit");
    }
}
