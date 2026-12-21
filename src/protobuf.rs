//! Minimal protobuf wire-format reader.
//!
//! Perfetto traces and their config are protobuf messages, but this milestone
//! only needs the wire layer: field numbers plus varint, fixed and
//! length-delimited values. There is no schema, no code generation and no
//! reflection; callers interpret the fields they expect.
//!
//! Trace bytes are untrusted input, so malformed or truncated data produces
//! `Err`/`None`, never a panic. Group wire types (3 and 4) are not emitted by
//! Perfetto and are rejected as `Err`; after an error the reader is exhausted.
//!
//! Encoding reference: <https://protobuf.dev/programming-guides/encoding/>.

/// One decoded protobuf wire value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wire<'a> {
    /// Wire type 0: a base-128 varint.
    Varint(u64),
    /// Wire type 1: eight little-endian bytes.
    Fixed64(u64),
    /// Wire type 2: a varint length followed by that many bytes.
    LengthDelimited(&'a [u8]),
    /// Wire type 5: four little-endian bytes.
    Fixed32(u32),
}

/// One decoded field: its number and wire value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Field<'a> {
    pub number: u32,
    pub wire: Wire<'a>,
}

/// A cursor over a protobuf message.
pub struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    /// Start reading a message from its raw bytes.
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    /// Decode the next field, or `None` once the input is used up.
    ///
    /// An `Err` means the stream is malformed; the reader is then exhausted
    /// because the next field boundary can no longer be trusted.
    // Inherent parser step: `Err` exhausts the reader, unlike `Iterator`.
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> Option<Result<Field<'a>, String>> {
        // Copy the slice reference out so returned fields can live for 'a
        // while `self` keeps advancing.
        let bytes = self.bytes;
        if self.pos >= bytes.len() {
            return None;
        }

        let rest = &bytes[self.pos..];
        let Some((key, used)) = varint(rest) else {
            return self.fail("truncated field key");
        };
        self.pos += used;

        // Key layout: low 3 bits are the wire type, the rest is the field
        // number, which is 1-based.
        let wire_type = (key & 0x07) as u8;
        let Ok(number) = u32::try_from(key >> 3) else {
            return self.fail("field number overflows u32");
        };
        if number == 0 {
            return self.fail("field number 0 is invalid");
        }

        let rest = &bytes[self.pos..];
        let wire = match wire_type {
            0 => match varint(rest) {
                Some((value, used)) => {
                    self.pos += used;
                    Wire::Varint(value)
                }
                None => return self.fail("truncated varint"),
            },
            1 => match fixed64(rest) {
                Some(value) => {
                    self.pos += 8;
                    Wire::Fixed64(value)
                }
                None => return self.fail("truncated fixed64"),
            },
            2 => {
                let Some((len, used)) = varint(rest) else {
                    return self.fail("truncated length");
                };
                self.pos += used;
                // The length is untrusted: convert and bounds-check it
                // instead of doing unchecked arithmetic.
                let Ok(len) = usize::try_from(len) else {
                    return self.fail("length overflows usize");
                };
                let rest = &bytes[self.pos..];
                let Some(payload) = rest.get(..len) else {
                    return self.fail("truncated length-delimited field");
                };
                self.pos += len;
                Wire::LengthDelimited(payload)
            }
            5 => match fixed32(rest) {
                Some(value) => {
                    self.pos += 4;
                    Wire::Fixed32(value)
                }
                None => return self.fail("truncated fixed32"),
            },
            // Groups need matching start/end tags to skip correctly and
            // Perfetto never emits them, so reject rather than guess.
            3 | 4 => return self.fail("group wire types are not supported"),
            _ => return self.fail("invalid wire type"),
        };
        Some(Ok(Field { number, wire }))
    }

    /// Record a fatal parse error and stop: the stream can no longer be framed.
    fn fail(&mut self, message: &str) -> Option<Result<Field<'a>, String>> {
        self.pos = self.bytes.len();
        Some(Err(message.to_string()))
    }
}

/// Decode one varint, returning its value and byte length.
///
/// Returns `None` for truncated input, more than 10 bytes, or a 10th byte
/// that carries more than the single remaining bit (an overlong varint).
pub fn varint(bytes: &[u8]) -> Option<(u64, usize)> {
    let mut value = 0u64;
    let mut shift = 0u32;
    for (index, &byte) in bytes.iter().take(10).enumerate() {
        let payload = u64::from(byte & 0x7f);
        // 9 full groups fit in 63 bits; the 10th byte only has room for bit 63.
        if index == 9 && payload > 1 {
            return None;
        }
        value |= payload << shift;
        if byte & 0x80 == 0 {
            return Some((value, index + 1));
        }
        shift += 7;
    }
    None
}

/// Decode a protobuf `sint64`/`sint32` zigzag value into a signed integer.
pub fn zigzag(value: u64) -> i64 {
    // Low bit is the sign, the remaining bits are the magnitude.
    ((value >> 1) as i64) ^ -((value & 1) as i64)
}

/// Decode a packed repeated varint field.
///
/// Stops at the first malformed value instead of returning an error, because
/// callers treat a packed field as a best-effort list.
pub fn packed_varints(bytes: &[u8]) -> Vec<u64> {
    let mut values = Vec::new();
    let mut rest = bytes;
    while let Some((value, used)) = varint(rest) {
        values.push(value);
        rest = &rest[used..];
    }
    values
}

/// Read a little-endian `u32` from the start of `bytes`.
fn fixed32(bytes: &[u8]) -> Option<u32> {
    match bytes {
        [a, b, c, d, ..] => Some(u32::from_le_bytes([*a, *b, *c, *d])),
        _ => None,
    }
}

/// Read a little-endian `u64` from the start of `bytes`.
fn fixed64(bytes: &[u8]) -> Option<u64> {
    match bytes {
        [a, b, c, d, e, f, g, h, ..] => Some(u64::from_le_bytes([*a, *b, *c, *d, *e, *f, *g, *h])),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_single_varint_fields() {
        // Field 1 = 1, field 2 = 2.
        let mut reader = Reader::new(&[0x08, 0x01, 0x10, 0x02]);
        assert_eq!(
            reader.next().unwrap().unwrap(),
            Field {
                number: 1,
                wire: Wire::Varint(1)
            }
        );
        assert_eq!(
            reader.next().unwrap().unwrap(),
            Field {
                number: 2,
                wire: Wire::Varint(2)
            }
        );
        assert_eq!(reader.next(), None);
    }

    #[test]
    fn decodes_multi_byte_varints() {
        assert_eq!(varint(&[0x96, 0x01]), Some((150, 2)));
        assert_eq!(varint(&[0xac, 0x02]), Some((300, 2)));
        assert_eq!(varint(&[0x00]), Some((0, 1)));
        // u64::MAX needs all 10 bytes.
        let max = [0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01];
        assert_eq!(varint(&max), Some((u64::MAX, 10)));
        // Overlong: the 10th byte may only contribute bit 63.
        let overlong = [0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x02];
        assert_eq!(varint(&overlong), None);
        // Eleven bytes is never a valid varint.
        let mut eleven = [0x80; 11];
        eleven[10] = 0x00;
        assert_eq!(varint(&eleven), None);
        assert_eq!(varint(&[]), None);
    }

    #[test]
    fn reads_length_delimited_nested_bytes() {
        // Field 2, wire type 2, three bytes holding a nested message
        // (field 1, varint 150).
        let bytes = [0x12, 0x03, 0x08, 0x96, 0x01];
        let mut reader = Reader::new(&bytes);
        let field = reader.next().unwrap().unwrap();
        assert_eq!(field.number, 2);
        let Wire::LengthDelimited(payload) = field.wire else {
            panic!("expected length-delimited");
        };
        assert_eq!(payload, &[0x08, 0x96, 0x01]);

        let mut nested = Reader::new(payload);
        assert_eq!(
            nested.next().unwrap().unwrap(),
            Field {
                number: 1,
                wire: Wire::Varint(150)
            }
        );
        assert_eq!(nested.next(), None);
        assert_eq!(reader.next(), None);
    }

    #[test]
    fn reads_all_four_wire_types() {
        let bytes = [
            0x08, 0x2a, // field 1, varint 42
            0x11, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, // field 2, fixed64
            0x1a, 0x02, 0xaa, 0xbb, // field 3, length-delimited
            0x25, 0x01, 0x02, 0x03, 0x04, // field 4, fixed32
        ];
        let mut reader = Reader::new(&bytes);
        assert_eq!(
            reader.next().unwrap().unwrap(),
            Field {
                number: 1,
                wire: Wire::Varint(42)
            }
        );
        assert_eq!(
            reader.next().unwrap().unwrap(),
            Field {
                number: 2,
                wire: Wire::Fixed64(0x0807_0605_0403_0201)
            }
        );
        assert_eq!(
            reader.next().unwrap().unwrap(),
            Field {
                number: 3,
                wire: Wire::LengthDelimited(&[0xaa, 0xbb])
            }
        );
        assert_eq!(
            reader.next().unwrap().unwrap(),
            Field {
                number: 4,
                wire: Wire::Fixed32(0x0403_0201)
            }
        );
        assert_eq!(reader.next(), None);
    }

    #[test]
    fn rejects_truncated_length_delimited_fields() {
        // Declared 5 bytes, only 2 present.
        let mut reader = Reader::new(&[0x12, 0x05, 0xaa, 0xbb]);
        assert!(reader.next().unwrap().is_err());
        assert_eq!(reader.next(), None);

        // Length varint itself is truncated.
        let mut reader = Reader::new(&[0x12, 0x80]);
        assert!(reader.next().unwrap().is_err());

        // Absurd length must not overflow; it just fails the bounds check.
        let huge = [
            0x12, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01,
        ];
        let mut reader = Reader::new(&huge);
        assert!(reader.next().unwrap().is_err());
    }

    #[test]
    fn rejects_truncated_varints() {
        // Field key, then a varint with the continuation bit set and no end.
        let mut reader = Reader::new(&[0x08, 0x80]);
        assert!(reader.next().unwrap().is_err());
        assert_eq!(reader.next(), None);

        // Field key with no value at all.
        let mut reader = Reader::new(&[0x08]);
        assert!(reader.next().unwrap().is_err());

        // Truncated key.
        let mut reader = Reader::new(&[0x80]);
        assert!(reader.next().unwrap().is_err());
    }

    #[test]
    fn rejects_groups_invalid_wire_types_and_field_zero() {
        // Field 5, wire type 3 (start group) and 4 (end group).
        assert!(Reader::new(&[0x2b]).next().unwrap().is_err());
        assert!(Reader::new(&[0x2c]).next().unwrap().is_err());
        // Field 5, wire type 6: not a valid wire type.
        assert!(Reader::new(&[0x2e]).next().unwrap().is_err());
        // Field number 0 is reserved.
        assert!(Reader::new(&[0x00]).next().unwrap().is_err());
    }

    #[test]
    fn decodes_zigzag_negatives() {
        assert_eq!(zigzag(0), 0);
        assert_eq!(zigzag(1), -1);
        assert_eq!(zigzag(2), 1);
        assert_eq!(zigzag(3), -2);
        assert_eq!(zigzag(9), -5);
        assert_eq!(zigzag(10), 5);
        assert_eq!(zigzag(u64::MAX), i64::MIN);
    }

    #[test]
    fn decodes_packed_varints() {
        assert_eq!(
            packed_varints(&[0x01, 0x96, 0x01, 0xac, 0x02]),
            [1, 150, 300]
        );
        assert_eq!(packed_varints(&[]), Vec::<u64>::new());
        // Stops at the first malformed value.
        assert_eq!(packed_varints(&[0x01, 0x80]), [1]);
        assert_eq!(packed_varints(&[0x80]), Vec::<u64>::new());
    }

    #[test]
    fn empty_input_has_no_fields() {
        let mut reader = Reader::new(&[]);
        assert_eq!(reader.next(), None);
        // Repeated calls stay at the end.
        assert_eq!(reader.next(), None);
    }
}
