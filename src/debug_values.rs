//! JDWP value tags, value formatting, and the `StackFrame.GetValues` reply.
//!
//! The debugger receives every value as a tag byte followed by a fixed-width
//! big-endian payload. This module turns those pairs into text for the
//! variables view and parses a GetValues reply without ever indexing past the
//! end of its payload.

/// Human-readable name of a JDWP value tag.
pub fn tag_name(tag: u8) -> &'static str {
    match tag {
        b'I' => "int",
        b'J' => "long",
        b'Z' => "boolean",
        b'B' => "byte",
        b'C' => "char",
        b'S' => "short",
        b'F' => "float",
        b'D' => "double",
        b'L' => "object",
        b's' => "string",
        b'[' => "array",
        b'V' => "void",
        _ => "unknown",
    }
}

/// Render one tagged JDWP value.
///
/// `id_size` is the object-ID width reported by `VirtualMachine.IDSizes`.
/// Primitive values are decoded from big-endian bytes. A payload that is too
/// short is shown as the hex of whatever bytes arrived, which keeps a damaged
/// reply visible without panicking.
pub fn format_value(tag: u8, bytes: &[u8], id_size: usize) -> String {
    match tag {
        b'I' => read_be(bytes, 4)
            .map(|value| (value as u32 as i32).to_string())
            .unwrap_or_else(|| hex(bytes)),
        b'J' => read_be(bytes, 8)
            .map(|value| (value as i64).to_string())
            .unwrap_or_else(|| hex(bytes)),
        b'Z' => match bytes.first() {
            Some(0) => "false".to_string(),
            Some(_) => "true".to_string(),
            None => hex(bytes),
        },
        b'B' => read_be(bytes, 1)
            .map(|value| (value as u8 as i8).to_string())
            .unwrap_or_else(|| hex(bytes)),
        b'C' => read_be(bytes, 2)
            .map(|value| format_char(value as u16))
            .unwrap_or_else(|| hex(bytes)),
        b'S' => read_be(bytes, 2)
            .map(|value| (value as u16 as i16).to_string())
            .unwrap_or_else(|| hex(bytes)),
        b'F' => read_be(bytes, 4)
            .map(|value| f32::from_bits(value as u32).to_string())
            .unwrap_or_else(|| hex(bytes)),
        b'D' => read_be(bytes, 8)
            .map(|value| f64::from_bits(value).to_string())
            .unwrap_or_else(|| hex(bytes)),
        b'L' | b's' | b'[' => match read_be(bytes, id_size) {
            Some(id) => format!("{} #{id}", tag_name(tag)),
            None => hex(bytes),
        },
        b'V' => "void".to_string(),
        _ => hex(bytes),
    }
}

/// One named local or field from a GetValues reply.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaggedValue {
    pub name: String,
    pub value: String,
}

/// Parse a `StackFrame.GetValues` reply payload.
///
/// Layout: `u32 count`, then for each value `u32 slot`, JDWP string name,
/// `u1 tag`, and the tag's fixed-width value bytes. Truncation anywhere is an
/// error; the slot is consumed because the reply carries it even though the
/// caller only needs the name and formatted value.
pub fn parse_variables(payload: &[u8], id_size: usize) -> Result<Vec<TaggedValue>, String> {
    let mut reader = Reader::new(payload);
    let count = reader.u4()?;
    let mut values = Vec::new();
    for _ in 0..count {
        let _slot = reader.u4()?;
        let name = reader.string()?;
        let tag = reader.u1()?;
        let width = value_width(tag, id_size)
            .ok_or_else(|| format!("unknown JDWP value tag 0x{tag:02X}"))?;
        let bytes = reader.take(width)?;
        values.push(TaggedValue {
            name,
            value: format_value(tag, bytes, id_size),
        });
    }
    Ok(values)
}

/// Width of a value payload, or `None` when the tag has no known encoding.
fn value_width(tag: u8, id_size: usize) -> Option<usize> {
    match tag {
        b'Z' | b'B' => Some(1),
        b'C' | b'S' => Some(2),
        b'I' | b'F' => Some(4),
        b'J' | b'D' => Some(8),
        b'L' | b's' | b'[' => Some(id_size),
        b'V' => Some(0),
        _ => None,
    }
}

/// A JDWP char is a UTF-16 code unit. Control characters and lone surrogates
/// are clearer as their numeric code than as invisible text.
fn format_char(code: u16) -> String {
    match char::from_u32(u32::from(code)) {
        Some(value) if !value.is_control() => value.to_string(),
        _ => code.to_string(),
    }
}

/// Read a big-endian integer of `width` bytes.
///
/// Widths above 8 cannot fit in `u64`; returning `None` lets callers fall back
/// to a hex rendering instead of silently dropping the high bytes.
fn read_be(bytes: &[u8], width: usize) -> Option<u64> {
    if width > 8 {
        return None;
    }
    let slice = bytes.get(..width)?;
    let mut value = 0u64;
    for &byte in slice {
        value = (value << 8) | u64::from(byte);
    }
    Some(value)
}

/// Lowercase hex, two digits per byte, matching the project's other hex output.
fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len().saturating_mul(2));
    for &byte in bytes {
        out.push(DIGITS[usize::from(byte >> 4)] as char);
        out.push(DIGITS[usize::from(byte & 0x0F)] as char);
    }
    out
}

/// Bounds-checked reader for the GetValues payload.
struct Reader<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, position: 0 }
    }

    fn remaining(&self) -> usize {
        self.bytes.len().saturating_sub(self.position)
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8], String> {
        let end = self.position.checked_add(count).ok_or_else(|| {
            format!("JDWP payload offset overflow: {} + {count}", self.position)
        })?;
        let slice = self.bytes.get(self.position..end).ok_or_else(|| {
            format!(
                "JDWP payload truncated: need {count}, have {}",
                self.remaining()
            )
        })?;
        self.position = end;
        Ok(slice)
    }

    fn u1(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn u4(&mut self) -> Result<u32, String> {
        let slice = self.take(4)?;
        Ok(u32::from_be_bytes([
            slice[0], slice[1], slice[2], slice[3],
        ]))
    }

    fn string(&mut self) -> Result<String, String> {
        let length = self.u4()? as usize;
        let slice = self.take(length)?;
        Ok(String::from_utf8_lossy(slice).into_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push_u32(out: &mut Vec<u8>, value: u32) {
        out.extend_from_slice(&value.to_be_bytes());
    }

    fn push_string(out: &mut Vec<u8>, value: &str) {
        push_u32(out, value.len() as u32);
        out.extend_from_slice(value.as_bytes());
    }

    #[test]
    fn tag_names_cover_the_jdwp_value_tags() {
        assert_eq!(tag_name(b'I'), "int");
        assert_eq!(tag_name(b'J'), "long");
        assert_eq!(tag_name(b'Z'), "boolean");
        assert_eq!(tag_name(b'B'), "byte");
        assert_eq!(tag_name(b'C'), "char");
        assert_eq!(tag_name(b'S'), "short");
        assert_eq!(tag_name(b'F'), "float");
        assert_eq!(tag_name(b'D'), "double");
        assert_eq!(tag_name(b'L'), "object");
        assert_eq!(tag_name(b's'), "string");
        assert_eq!(tag_name(b'['), "array");
        assert_eq!(tag_name(b'V'), "void");
        assert_eq!(tag_name(b'?'), "unknown");
    }

    #[test]
    fn formats_int_including_negative_values() {
        assert_eq!(format_value(b'I', &42i32.to_be_bytes(), 4), "42");
        assert_eq!(format_value(b'I', &(-7i32).to_be_bytes(), 4), "-7");
        assert_eq!(
            format_value(b'I', &i32::MIN.to_be_bytes(), 4),
            "-2147483648"
        );
    }

    #[test]
    fn formats_long_including_negative_values() {
        assert_eq!(
            format_value(b'J', &0x0102_0304_0506_0708i64.to_be_bytes(), 4),
            "72623859790382856"
        );
        assert_eq!(format_value(b'J', &(-1i64).to_be_bytes(), 4), "-1");
    }

    #[test]
    fn formats_boolean() {
        assert_eq!(format_value(b'Z', &[1], 4), "true");
        assert_eq!(format_value(b'Z', &[0], 4), "false");
        assert_eq!(format_value(b'Z', &[2], 4), "true");
    }

    #[test]
    fn formats_byte() {
        assert_eq!(format_value(b'B', &[0x7F], 4), "127");
        assert_eq!(format_value(b'B', &[0xFF], 4), "-1");
    }

    #[test]
    fn formats_char_as_text_when_printable_else_as_code() {
        assert_eq!(format_value(b'C', &('A' as u16).to_be_bytes(), 4), "A");
        assert_eq!(format_value(b'C', &7u16.to_be_bytes(), 4), "7");
        assert_eq!(format_value(b'C', &0u16.to_be_bytes(), 4), "0");
    }

    #[test]
    fn formats_short_including_negative_values() {
        assert_eq!(format_value(b'S', &(-123i16).to_be_bytes(), 4), "-123");
        assert_eq!(format_value(b'S', &i16::MAX.to_be_bytes(), 4), "32767");
    }

    #[test]
    fn formats_float_with_short_display() {
        assert_eq!(format_value(b'F', &1.5f32.to_be_bytes(), 4), "1.5");
        assert_eq!(format_value(b'F', &1.0f32.to_be_bytes(), 4), "1");
        assert_eq!(format_value(b'F', &(-0.25f32).to_be_bytes(), 4), "-0.25");
    }

    #[test]
    fn formats_double_with_short_display() {
        assert_eq!(format_value(b'D', &2.25f64.to_be_bytes(), 8), "2.25");
        assert_eq!(format_value(b'D', &1.0f64.to_be_bytes(), 8), "1");
    }

    #[test]
    fn formats_object_tags_with_id_size_four_and_eight() {
        assert_eq!(
            format_value(b'L', &0x0102_0304u32.to_be_bytes(), 4),
            "object #16909060"
        );
        assert_eq!(format_value(b's', &1u32.to_be_bytes(), 4), "string #1");
        assert_eq!(
            format_value(b'[', &0x0102_0304_0506_0708u64.to_be_bytes(), 8),
            "array #72623859790382856"
        );
        assert_eq!(
            format_value(b'L', &0x0102_0304_0506_0708u64.to_be_bytes(), 8),
            "object #72623859790382856"
        );
    }

    #[test]
    fn formats_unknown_tag_as_hex() {
        assert_eq!(
            format_value(0xEE, &[0xDE, 0xAD, 0xBE, 0xEF], 4),
            "deadbeef"
        );
    }

    #[test]
    fn short_input_renders_hex_instead_of_panicking() {
        assert_eq!(format_value(b'I', &[0x01], 4), "01");
        assert_eq!(format_value(b'C', &[0x00], 4), "00");
        assert_eq!(format_value(b'L', &[0x01], 8), "01");
        assert_eq!(format_value(b'Z', &[], 4), "");
    }

    #[test]
    fn parse_variables_reads_mixed_values() {
        let mut payload = Vec::new();
        push_u32(&mut payload, 3);
        push_u32(&mut payload, 7);
        push_string(&mut payload, "count");
        payload.push(b'I');
        payload.extend_from_slice(&(-2i32).to_be_bytes());
        push_u32(&mut payload, 9);
        push_string(&mut payload, "flag");
        payload.push(b'Z');
        payload.push(1);
        push_u32(&mut payload, 11);
        push_string(&mut payload, "text");
        payload.push(b's');
        push_u32(&mut payload, 0x1234_5678);

        let values = parse_variables(&payload, 4).unwrap();
        assert_eq!(
            values,
            vec![
                TaggedValue {
                    name: "count".to_string(),
                    value: "-2".to_string(),
                },
                TaggedValue {
                    name: "flag".to_string(),
                    value: "true".to_string(),
                },
                TaggedValue {
                    name: "text".to_string(),
                    value: "string #305419896".to_string(),
                },
            ]
        );
    }

    #[test]
    fn parse_variables_honours_id_size() {
        let mut payload = Vec::new();
        push_u32(&mut payload, 1);
        push_u32(&mut payload, 1);
        push_string(&mut payload, "obj");
        payload.push(b'L');
        payload.extend_from_slice(&0x0102_0304_0506_0708u64.to_be_bytes());

        let values = parse_variables(&payload, 8).unwrap();
        assert_eq!(values[0].value, "object #72623859790382856");
    }

    #[test]
    fn parse_variables_zero_values_is_ok() {
        assert_eq!(parse_variables(&[0, 0, 0, 0], 4).unwrap(), Vec::new());
    }

    #[test]
    fn parse_variables_empty_payload_is_error() {
        assert!(parse_variables(&[], 4).is_err());
    }

    #[test]
    fn parse_variables_truncated_payload_is_error() {
        let mut payload = Vec::new();
        push_u32(&mut payload, 1);
        push_u32(&mut payload, 1);
        push_string(&mut payload, "x");
        payload.push(b'I');
        payload.extend_from_slice(&[0, 0, 0]);

        assert!(parse_variables(&payload, 4).is_err());
    }

    #[test]
    fn parse_variables_truncated_name_is_error() {
        let mut payload = Vec::new();
        push_u32(&mut payload, 1);
        push_u32(&mut payload, 1);
        push_u32(&mut payload, 5);
        payload.extend_from_slice(b"ab");

        assert!(parse_variables(&payload, 4).is_err());
    }

    #[test]
    fn parse_variables_unknown_tag_is_error() {
        let mut payload = Vec::new();
        push_u32(&mut payload, 1);
        push_u32(&mut payload, 1);
        push_string(&mut payload, "x");
        payload.push(0xEE);

        assert!(parse_variables(&payload, 4).is_err());
    }
}
