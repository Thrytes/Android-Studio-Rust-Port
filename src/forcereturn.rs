//! Force return from a method (catalog RS-609).
//!
//! When execution is suspended inside a method, *Force Return* discards the
//! rest of the body and hands a replacement value to the caller, as if the
//! method had reached its own `return`. It is the debugger's escape hatch for a
//! long loop, a stuck wait or a branch that should have taken an early exit.
//! The VM performs the return; this module is the pure model in front of it:
//!
//! * parse the suspended method's JVM descriptor,
//! * parse the replacement value the developer typed and check it against the
//!   method's return type,
//! * encode the `ThreadReference.ForceEarlyReturn` command payload.
//!
//! It never talks to a VM, a file system or egui.
//!
//! # Method descriptors
//!
//! A method descriptor is `(<parameter types>)<return type>` using JVM field
//! descriptors:
//!
//! | descriptor | type |
//! |---|---|
//! | `Z B C S I J F D` | `boolean byte char short int long float double` |
//! | `V` | `void` (return position only) |
//! | `L<name>;` | object, `name` in internal form (`java/lang/String`) |
//! | `[<type>` | array of `type` |
//!
//! ```text
//! (ILjava/lang/String;[B)Z   boolean m(int, String, byte[])
//! ()V                        void m()
//! ```
//!
//! # Value literals
//!
//! | literal | meaning |
//! |---|---|
//! | `true`, `false` | boolean |
//! | `42`, `-7`, `0x2A`, `0b1010`, `1_000`, `42L` | integer (128-bit range checked later) |
//! | `1.5`, `.5`, `1e3`, `2f`, `1d`, `NaN`, `Infinity` | floating point |
//! | `'a'`, `'\n'`, `'\u0041'` | character |
//! | `"text\n"` | text (parsed, but not sendable to the VM) |
//! | `@123`, `@0x4d2` | object id |
//! | `null` | null reference |
//!
//! An integer may be narrowed or widened to a primitive return type when it
//! fits; `true`/`false` only fit `boolean`, and object ids or `null` only fit a
//! reference type.
//!
//! # Wire format
//!
//! `ThreadReference.ForceEarlyReturn` is JDWP command set 10, command 14. Its
//! payload is the thread id followed by one tagged value: a one-byte tag
//! (`Z B C S I J F D L [ s`) and the big-endian value (`1, 1, 2, 2, 4, 8, 4, 8`
//! bytes for the primitives, `id_size` for a reference). This module builds the
//! payload only; the packet header is the transport's job.
//!
//! Everything is `std` only and this file compiles as its own crate root.

use std::fmt;

/// Deepest array nesting a descriptor may have.
///
/// The JVM itself allows 255 dimensions; beyond that the descriptor is
/// rejected instead of recursing without a bound.
pub const MAX_ARRAY_DEPTH: usize = 255;

/// A JVM field type, as written in a descriptor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FieldType {
    /// `Z`
    Boolean,
    /// `B`
    Byte,
    /// `C`
    Char,
    /// `S`
    Short,
    /// `I`
    Int,
    /// `J`
    Long,
    /// `F`
    Float,
    /// `D`
    Double,
    /// `V` - only valid as a method return type.
    Void,
    /// `L<name>;` with the class name in internal form (`java/lang/String`).
    Object(String),
    /// `[<type>`, nested up to [`MAX_ARRAY_DEPTH`] times.
    Array(Box<FieldType>),
}

impl FieldType {
    /// Parse exactly one field descriptor and reject trailing text.
    pub fn parse(text: &str) -> Result<FieldType, DescriptorError> {
        let (ty, used) = FieldType::parse_prefix(text)?;
        if used != text.len() {
            let rest = text.get(used..).unwrap_or("");
            return Err(DescriptorError::new(
                used,
                format!("trailing text `{}` after the descriptor", rest.escape_debug()),
            ));
        }
        Ok(ty)
    }

    /// Parse one field descriptor from the start of `text`.
    ///
    /// Returns the type and the number of bytes consumed, so a caller can walk
    /// a parameter list without re-slicing the input.
    pub fn parse_prefix(text: &str) -> Result<(FieldType, usize), DescriptorError> {
        parse_field_at(text.as_bytes(), 0)
    }

    /// The descriptor this type was parsed from (`Ljava/lang/String;`, `[I`).
    pub fn descriptor(&self) -> String {
        match self {
            FieldType::Boolean => "Z".to_string(),
            FieldType::Byte => "B".to_string(),
            FieldType::Char => "C".to_string(),
            FieldType::Short => "S".to_string(),
            FieldType::Int => "I".to_string(),
            FieldType::Long => "J".to_string(),
            FieldType::Float => "F".to_string(),
            FieldType::Double => "D".to_string(),
            FieldType::Void => "V".to_string(),
            FieldType::Object(name) => format!("L{name};"),
            FieldType::Array(inner) => format!("[{}", inner.descriptor()),
        }
    }

    /// Source-style name: `int`, `java.lang.String`, `byte[][]`.
    pub fn display_name(&self) -> String {
        match self {
            FieldType::Boolean => "boolean".to_string(),
            FieldType::Byte => "byte".to_string(),
            FieldType::Char => "char".to_string(),
            FieldType::Short => "short".to_string(),
            FieldType::Int => "int".to_string(),
            FieldType::Long => "long".to_string(),
            FieldType::Float => "float".to_string(),
            FieldType::Double => "double".to_string(),
            FieldType::Void => "void".to_string(),
            FieldType::Object(name) => name.replace('/', "."),
            FieldType::Array(inner) => format!("{}[]", inner.display_name()),
        }
    }

    /// JDWP value tag for this type, or `None` for `void`.
    ///
    /// Arrays use `[`, strings are still objects here (`L`) because the tag is
    /// decided by the declared type; [`ReturnValue::encode`] special-cases a
    /// declared `java/lang/String`.
    pub fn jdwp_tag(&self) -> Option<u8> {
        match self {
            FieldType::Boolean => Some(b'Z'),
            FieldType::Byte => Some(b'B'),
            FieldType::Char => Some(b'C'),
            FieldType::Short => Some(b'S'),
            FieldType::Int => Some(b'I'),
            FieldType::Long => Some(b'J'),
            FieldType::Float => Some(b'F'),
            FieldType::Double => Some(b'D'),
            FieldType::Void => None,
            FieldType::Object(_) => Some(b'L'),
            FieldType::Array(_) => Some(b'['),
        }
    }

    /// True for object and array types.
    pub fn is_reference(&self) -> bool {
        matches!(self, FieldType::Object(_) | FieldType::Array(_))
    }

    /// True only for `void`.
    pub fn is_void(&self) -> bool {
        matches!(self, FieldType::Void)
    }
}

/// Parse one field type out of `bytes` starting at `start`.
fn parse_field_at(bytes: &[u8], start: usize) -> Result<(FieldType, usize), DescriptorError> {
    let mut pos = start;
    let mut dims = 0usize;
    while bytes.get(pos) == Some(&b'[') {
        dims += 1;
        pos += 1;
        if dims > MAX_ARRAY_DEPTH {
            return Err(DescriptorError::new(
                pos - 1,
                format!("array nesting deeper than {MAX_ARRAY_DEPTH} dimensions"),
            ));
        }
    }
    let base = match bytes.get(pos).copied() {
        Some(b'Z') => {
            pos += 1;
            FieldType::Boolean
        }
        Some(b'B') => {
            pos += 1;
            FieldType::Byte
        }
        Some(b'C') => {
            pos += 1;
            FieldType::Char
        }
        Some(b'S') => {
            pos += 1;
            FieldType::Short
        }
        Some(b'I') => {
            pos += 1;
            FieldType::Int
        }
        Some(b'J') => {
            pos += 1;
            FieldType::Long
        }
        Some(b'F') => {
            pos += 1;
            FieldType::Float
        }
        Some(b'D') => {
            pos += 1;
            FieldType::Double
        }
        Some(b'V') => {
            pos += 1;
            FieldType::Void
        }
        Some(b'L') => {
            let name_start = pos + 1;
            let end = bytes[name_start..]
                .iter()
                .position(|&b| b == b';')
                .map(|offset| name_start + offset)
                .ok_or_else(|| {
                    DescriptorError::new(
                        name_start,
                        "object type is missing its closing `;`",
                    )
                })?;
            if end == name_start {
                return Err(DescriptorError::new(
                    name_start,
                    "object type has an empty class name",
                ));
            }
            // The JVM stores names in modified UTF-8; a Rust `&str` is already
            // valid UTF-8, so non-ASCII identifiers survive unchanged.
            let name = std::str::from_utf8(&bytes[name_start..end]).map_err(|_| {
                DescriptorError::new(name_start, "class name is not valid UTF-8")
            })?;
            pos = end + 1;
            FieldType::Object(name.to_string())
        }
        Some(other) => {
            return Err(DescriptorError::new(
                pos,
                format!("unknown type descriptor `{}`", show_byte(other)),
            ))
        }
        None => return Err(DescriptorError::new(pos, "descriptor is truncated")),
    };
    let mut ty = base;
    for _ in 0..dims {
        ty = FieldType::Array(Box::new(ty));
    }
    Ok((ty, pos))
}

/// Render one byte for an error message without assuming it is printable.
fn show_byte(byte: u8) -> String {
    if byte.is_ascii_graphic() {
        (byte as char).to_string()
    } else {
        format!("\\x{byte:02X}")
    }
}

/// A descriptor that could not be parsed, with the byte offset where it
/// stopped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DescriptorError {
    /// Byte offset into the original text.
    pub offset: usize,
    /// Human-readable explanation.
    pub message: String,
}

impl DescriptorError {
    fn new(offset: usize, message: impl Into<String>) -> DescriptorError {
        DescriptorError {
            offset,
            message: message.into(),
        }
    }
}

impl fmt::Display for DescriptorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "descriptor error at byte {}: {}", self.offset, self.message)
    }
}

/// The parameter and return types of one method, parsed from its descriptor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MethodDescriptor {
    /// Parameter types in declaration order.
    pub params: Vec<FieldType>,
    /// The return type, possibly [`FieldType::Void`].
    pub returns: FieldType,
}

impl MethodDescriptor {
    /// Parse `(<params>)<return>`.
    ///
    /// `void` is accepted only in the return position; a method descriptor
    /// with a `void` parameter, a missing parenthesis or trailing text is
    /// rejected.
    pub fn parse(text: &str) -> Result<MethodDescriptor, DescriptorError> {
        let bytes = text.as_bytes();
        if bytes.first() != Some(&b'(') {
            return Err(DescriptorError::new(
                0,
                "method descriptor must start with `(`",
            ));
        }
        let mut pos = 1;
        let mut params = Vec::new();
        loop {
            match bytes.get(pos) {
                Some(b')') => {
                    pos += 1;
                    break;
                }
                Some(_) => {
                    let (ty, next) = parse_field_at(bytes, pos)?;
                    if ty.is_void() {
                        return Err(DescriptorError::new(
                            pos,
                            "`void` is not allowed as a parameter type",
                        ));
                    }
                    params.push(ty);
                    pos = next;
                }
                None => {
                    return Err(DescriptorError::new(
                        pos,
                        "method descriptor is missing its closing `)`",
                    ))
                }
            }
        }
        let (returns, end) = parse_field_at(bytes, pos)?;
        if end != bytes.len() {
            return Err(DescriptorError::new(
                end,
                "trailing text after the method descriptor",
            ));
        }
        Ok(MethodDescriptor { params, returns })
    }

    /// The canonical descriptor (`(ILjava/lang/String;)Z`).
    pub fn descriptor(&self) -> String {
        let params: String = self.params.iter().map(FieldType::descriptor).collect();
        format!("({params}){}", self.returns.descriptor())
    }

    /// A readable signature, e.g. `(int, java.lang.String) -> boolean`.
    pub fn signature(&self) -> String {
        let params: Vec<String> = self.params.iter().map(FieldType::display_name).collect();
        format!("({}) -> {}", params.join(", "), self.returns.display_name())
    }

    /// The declared return type.
    pub fn return_type(&self) -> &FieldType {
        &self.returns
    }

    /// Number of declared parameters.
    pub fn arity(&self) -> usize {
        self.params.len()
    }
}

/// A value the developer typed, before it is checked against a return type.
#[derive(Clone, Debug, PartialEq)]
pub enum Literal {
    /// `true` / `false`.
    Boolean(bool),
    /// A decimal, hexadecimal or binary integer, held wide until coercion.
    Integer(i128),
    /// A floating-point number (`1.5`, `1e3`, `NaN`).
    Float(f64),
    /// One character literal, escapes decoded.
    Char(char),
    /// A string literal, escapes decoded. The VM cannot materialize it, so
    /// coercion to a reference type reports a mismatch.
    Text(String),
    /// `null`.
    Null,
    /// An object identity (`@123`, `@0x4d2`).
    Object(u64),
}

impl Literal {
    /// Parse one literal from trimmed text.
    ///
    /// Surrounding whitespace is ignored. Error offsets are byte offsets into
    /// that trimmed text.
    pub fn parse(text: &str) -> Result<Literal, LiteralError> {
        let text = text.trim();
        if text.is_empty() {
            return Err(LiteralError::new(0, "empty value"));
        }
        match text {
            "null" => return Ok(Literal::Null),
            "true" => return Ok(Literal::Boolean(true)),
            "false" => return Ok(Literal::Boolean(false)),
            _ => {}
        }
        if text.starts_with('\'') {
            return parse_char_literal(text).map(Literal::Char);
        }
        if text.starts_with('"') {
            return parse_text_literal(text).map(Literal::Text);
        }
        if let Some(rest) = text.strip_prefix('@') {
            return parse_object_id(rest).map(Literal::Object);
        }
        if looks_like_float(text) {
            return parse_float(text).map(Literal::Float);
        }
        parse_integer(text).map(Literal::Integer)
    }

    /// Check this literal against `expected` and produce a sendable value.
    ///
    /// Integers narrow or widen to any primitive numeric type when they fit;
    /// floats widen to `double`; object ids and `null` fit references. A
    /// `void` return has nothing to send and is always an error.
    pub fn coerce(&self, expected: &FieldType) -> Result<ReturnValue, ForceReturnError> {
        match expected {
            FieldType::Boolean => match self {
                Literal::Boolean(value) => Ok(ReturnValue::Boolean(*value)),
                other => Err(other.mismatch(expected)),
            },
            FieldType::Byte => match self {
                Literal::Integer(value) => {
                    fit_signed(*value, i8::MIN as i128, i8::MAX as i128, expected)
                        .map(|value| ReturnValue::Byte(value as i8))
                }
                other => Err(other.mismatch(expected)),
            },
            FieldType::Char => match self {
                Literal::Char(value) => {
                    let code = *value as u32;
                    if code > u32::from(u16::MAX) {
                        Err(ForceReturnError::OutOfRange {
                            expected: expected.display_name(),
                            value: format!("'{value}'"),
                        })
                    } else {
                        Ok(ReturnValue::Char(code as u16))
                    }
                }
                Literal::Integer(value) => {
                    if (0..=i128::from(u16::MAX)).contains(value) {
                        Ok(ReturnValue::Char(*value as u16))
                    } else {
                        Err(ForceReturnError::OutOfRange {
                            expected: expected.display_name(),
                            value: value.to_string(),
                        })
                    }
                }
                other => Err(other.mismatch(expected)),
            },
            FieldType::Short => match self {
                Literal::Integer(value) => fit_signed(
                    *value,
                    i16::MIN as i128,
                    i16::MAX as i128,
                    expected,
                )
                .map(|value| ReturnValue::Short(value as i16)),
                other => Err(other.mismatch(expected)),
            },
            FieldType::Int => match self {
                Literal::Integer(value) => fit_signed(
                    *value,
                    i32::MIN as i128,
                    i32::MAX as i128,
                    expected,
                )
                .map(|value| ReturnValue::Int(value as i32)),
                other => Err(other.mismatch(expected)),
            },
            FieldType::Long => match self {
                Literal::Integer(value) => fit_signed(
                    *value,
                    i64::MIN as i128,
                    i64::MAX as i128,
                    expected,
                )
                .map(ReturnValue::Long),
                other => Err(other.mismatch(expected)),
            },
            FieldType::Float => match self {
                Literal::Integer(value) => Ok(ReturnValue::Float(*value as f32)),
                Literal::Float(value) => Ok(ReturnValue::Float(*value as f32)),
                other => Err(other.mismatch(expected)),
            },
            FieldType::Double => match self {
                Literal::Integer(value) => Ok(ReturnValue::Double(*value as f64)),
                Literal::Float(value) => Ok(ReturnValue::Double(*value)),
                other => Err(other.mismatch(expected)),
            },
            FieldType::Object(_) | FieldType::Array(_) => match self {
                Literal::Null => Ok(ReturnValue::Null),
                Literal::Object(id) => Ok(ReturnValue::Object(*id)),
                other => Err(other.mismatch(expected)),
            },
            FieldType::Void => Err(ForceReturnError::VoidMethod),
        }
    }

    /// Short name used in mismatch messages.
    fn kind(&self) -> &'static str {
        match self {
            Literal::Boolean(_) => "boolean",
            Literal::Integer(_) => "integer",
            Literal::Float(_) => "floating-point number",
            Literal::Char(_) => "character",
            Literal::Text(_) => "text",
            Literal::Null => "null",
            Literal::Object(_) => "object id",
        }
    }

    fn mismatch(&self, expected: &FieldType) -> ForceReturnError {
        let found = match self {
            Literal::Text(_) => "text (a reference needs an @object-id)".to_string(),
            other => other.kind().to_string(),
        };
        ForceReturnError::TypeMismatch {
            expected: expected.display_name(),
            found,
        }
    }
}

/// Range-check an integer and return it as the wide signed form.
fn fit_signed(
    value: i128,
    min: i128,
    max: i128,
    expected: &FieldType,
) -> Result<i64, ForceReturnError> {
    if (min..=max).contains(&value) {
        Ok(value as i64)
    } else {
        Err(ForceReturnError::OutOfRange {
            expected: expected.display_name(),
            value: value.to_string(),
        })
    }
}

/// A literal that could not be parsed, with the byte offset of the problem.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiteralError {
    /// Byte offset into the trimmed literal text.
    pub offset: usize,
    /// Human-readable explanation.
    pub message: String,
}

impl LiteralError {
    fn new(offset: usize, message: impl Into<String>) -> LiteralError {
        LiteralError {
            offset,
            message: message.into(),
        }
    }
}

impl fmt::Display for LiteralError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "value error at byte {}: {}", self.offset, self.message)
    }
}

/// Parse the inside of a `'...'` literal, escapes included.
fn parse_char_literal(text: &str) -> Result<char, LiteralError> {
    let inner = text.strip_prefix('\'').unwrap_or(text);
    let inner = inner.strip_suffix('\'').ok_or_else(|| {
        LiteralError::new(text.len(), "character literal is missing its closing `'`")
    })?;
    let (value, used) = take_escaped(inner, 1)?;
    if used != inner.len() {
        return Err(LiteralError::new(
            1 + used,
            "character literal must contain exactly one character",
        ));
    }
    Ok(value)
}

/// Parse the inside of a `"..."` literal, escapes included.
fn parse_text_literal(text: &str) -> Result<String, LiteralError> {
    let inner = text.get(1..).unwrap_or("");
    let mut out = String::new();
    let mut pos = 0usize;
    loop {
        let rest = match inner.get(pos..) {
            Some(rest) => rest,
            None => return Err(LiteralError::new(pos, "not a character boundary")),
        };
        if rest.is_empty() {
            return Err(LiteralError::new(
                text.len(),
                "string literal is missing its closing `\"`",
            ));
        }
        if rest.starts_with('"') {
            if rest.len() != 1 {
                return Err(LiteralError::new(
                    pos + 1,
                    "trailing text after the string literal",
                ));
            }
            return Ok(out);
        }
        let (value, used) = take_escaped(rest, pos + 1)?;
        out.push(value);
        pos += used;
    }
}

/// Decode one character or escape sequence.
///
/// Returns the decoded character and how many bytes of `input` it used.
/// `base` is the offset of `input` inside the caller's text, for errors.
fn take_escaped(input: &str, base: usize) -> Result<(char, usize), LiteralError> {
    let mut iter = input.char_indices();
    let (_, first) = iter
        .next()
        .ok_or_else(|| LiteralError::new(base, "literal is empty"))?;
    if first != '\\' {
        return Ok((first, first.len_utf8()));
    }
    let (escape_at, escape) = iter
        .next()
        .ok_or_else(|| LiteralError::new(base + 1, "escape is missing its character"))?;
    let simple = match escape {
        'n' => Some('\n'),
        't' => Some('\t'),
        'r' => Some('\r'),
        'b' => Some('\u{8}'),
        'f' => Some('\u{c}'),
        '0' => Some('\0'),
        '\\' => Some('\\'),
        '\'' => Some('\''),
        '"' => Some('"'),
        _ => None,
    };
    if let Some(value) = simple {
        return Ok((value, escape_at + escape.len_utf8()));
    }
    if escape != 'u' {
        return Err(LiteralError::new(
            base + escape_at,
            format!("unknown escape `\\{escape}`"),
        ));
    }
    let mut hex = String::new();
    let mut consumed = escape_at + escape.len_utf8();
    for (index, c) in iter {
        if hex.len() == 4 {
            break;
        }
        if !c.is_ascii_hexdigit() {
            return Err(LiteralError::new(
                base + index,
                format!("`{c}` is not a hexadecimal digit"),
            ));
        }
        hex.push(c);
        consumed = index + c.len_utf8();
    }
    if hex.len() != 4 {
        return Err(LiteralError::new(
            base + consumed,
            "`\\u` needs four hexadecimal digits",
        ));
    }
    let code = u32::from_str_radix(&hex, 16)
        .map_err(|_| LiteralError::new(base, "invalid unicode escape"))?;
    let value = char::from_u32(code).ok_or_else(|| {
        LiteralError::new(
            base,
            format!("\\u{hex} is not a character (lone surrogate?)"),
        )
    })?;
    Ok((value, consumed))
}

/// Parse `@<digits>` after the `@` was removed.
fn parse_object_id(text: &str) -> Result<u64, LiteralError> {
    let cleaned: String = text.chars().filter(|&c| c != '_').collect();
    let (radix, digits) = if let Some(hex) = cleaned.strip_prefix("0x").or_else(|| cleaned.strip_prefix("0X")) {
        (16u32, hex)
    } else if let Some(bin) = cleaned.strip_prefix("0b").or_else(|| cleaned.strip_prefix("0B")) {
        (2u32, bin)
    } else {
        (10u32, cleaned.as_str())
    };
    if digits.is_empty() || !digits.chars().all(|c| c.is_digit(radix)) {
        return Err(LiteralError::new(
            1,
            format!("`@{text}` is not a valid object id"),
        ));
    }
    u64::from_str_radix(digits, radix)
        .map_err(|_| LiteralError::new(1, format!("object id `@{text}` does not fit in 64 bits")))
}

/// Decide whether a bare number should be read as a float.
fn looks_like_float(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let body = lower.trim_start_matches(|c| c == '+' || c == '-');
    if matches!(body, "nan" | "inf" | "infinity") {
        return true;
    }
    if body.starts_with("0x") || body.starts_with("0b") {
        return false;
    }
    if matches!(body.chars().last(), Some('f' | 'd')) {
        return true;
    }
    body.contains('.') || body.contains('e')
}

/// Strip exactly one trailing suffix character from `set`.
fn strip_last<'a>(text: &'a str, set: &str) -> &'a str {
    match text.chars().last() {
        Some(c) if set.contains(c) => &text[..text.len() - c.len_utf8()],
        _ => text,
    }
}

/// Parse an integer literal: decimal, `0x` hex or `0b` binary, with an
/// optional sign, `_` separators and an optional `L` suffix.
fn parse_integer(text: &str) -> Result<i128, LiteralError> {
    let cleaned: String = text.chars().filter(|&c| c != '_').collect();
    let (sign, rest) = match cleaned.strip_prefix('-') {
        Some(rest) => (-1i128, rest),
        None => (1i128, cleaned.strip_prefix('+').unwrap_or(cleaned.as_str())),
    };
    let rest = strip_last(rest, "lL");
    let (radix, digits) = if let Some(hex) = rest.strip_prefix("0x").or_else(|| rest.strip_prefix("0X")) {
        (16u32, hex)
    } else if let Some(bin) = rest.strip_prefix("0b").or_else(|| rest.strip_prefix("0B")) {
        (2u32, bin)
    } else {
        (10u32, rest)
    };
    if digits.is_empty() || !digits.chars().all(|c| c.is_digit(radix)) {
        return Err(LiteralError::new(
            0,
            format!("`{text}` is not a valid integer literal"),
        ));
    }
    let magnitude = i128::from_str_radix(digits, radix)
        .map_err(|_| LiteralError::new(0, format!("`{text}` does not fit in 128 bits")))?;
    sign
        .checked_mul(magnitude)
        .ok_or_else(|| LiteralError::new(0, format!("`{text}` is out of range")))
}

/// Parse a float literal, accepting Java suffixes and the usual spellings of
/// NaN and infinity.
fn parse_float(text: &str) -> Result<f64, LiteralError> {
    let cleaned: String = text.chars().filter(|&c| c != '_').collect();
    let lower = cleaned.to_ascii_lowercase();
    match lower.as_str() {
        "nan" | "+nan" | "-nan" => return Ok(f64::NAN),
        "inf" | "+inf" | "infinity" | "+infinity" => return Ok(f64::INFINITY),
        "-inf" | "-infinity" => return Ok(f64::NEG_INFINITY),
        _ => {}
    }
    let body = strip_last(&cleaned, "fFdD");
    let fixed = if let Some(rest) = body.strip_prefix('.') {
        format!("0.{rest}")
    } else if let Some(rest) = body.strip_prefix("-.") {
        format!("-0.{rest}")
    } else if let Some(rest) = body.strip_prefix("+.") {
        format!("+0.{rest}")
    } else {
        body.to_string()
    };
    fixed
        .parse::<f64>()
        .map_err(|_| LiteralError::new(0, format!("`{text}` is not a valid floating-point literal")))
}

/// A checked replacement value, ready to encode.
#[derive(Clone, Debug, PartialEq)]
pub enum ReturnValue {
    /// `Z`
    Boolean(bool),
    /// `B`
    Byte(i8),
    /// `C`, a UTF-16 code unit.
    Char(u16),
    /// `S`
    Short(i16),
    /// `I`
    Int(i32),
    /// `J`
    Long(i64),
    /// `F`
    Float(f32),
    /// `D`
    Double(f64),
    /// An object identity.
    Object(u64),
    /// A null reference.
    Null,
}

impl ReturnValue {
    /// Short type name, for the UI and for errors.
    pub fn type_name(&self) -> &'static str {
        match self {
            ReturnValue::Boolean(_) => "boolean",
            ReturnValue::Byte(_) => "byte",
            ReturnValue::Char(_) => "char",
            ReturnValue::Short(_) => "short",
            ReturnValue::Int(_) => "int",
            ReturnValue::Long(_) => "long",
            ReturnValue::Float(_) => "float",
            ReturnValue::Double(_) => "double",
            ReturnValue::Object(_) => "object",
            ReturnValue::Null => "null",
        }
    }

    /// True when this value can be sent as `declared`.
    fn fits(&self, declared: &FieldType) -> bool {
        match (self, declared) {
            (ReturnValue::Boolean(_), FieldType::Boolean) => true,
            (ReturnValue::Byte(_), FieldType::Byte) => true,
            (ReturnValue::Char(_), FieldType::Char) => true,
            (ReturnValue::Short(_), FieldType::Short) => true,
            (ReturnValue::Int(_), FieldType::Int) => true,
            (ReturnValue::Long(_), FieldType::Long) => true,
            (ReturnValue::Float(_), FieldType::Float) => true,
            (ReturnValue::Double(_), FieldType::Double) => true,
            (ReturnValue::Object(_) | ReturnValue::Null, FieldType::Object(_) | FieldType::Array(_)) => {
                true
            }
            _ => false,
        }
    }

    /// Encode the JDWP tagged value: one tag byte plus the big-endian payload.
    ///
    /// `declared` supplies the tag for references (and distinguishes a
    /// declared `java/lang/String`, which uses `s`, from other objects and
    /// arrays). `id_size` must be 4 or 8 when a reference is encoded.
    pub fn encode(
        &self,
        declared: &FieldType,
        id_size: usize,
    ) -> Result<Vec<u8>, ForceReturnError> {
        if !self.fits(declared) {
            return Err(ForceReturnError::TypeMismatch {
                expected: declared.display_name(),
                found: self.type_name().to_string(),
            });
        }
        let mut out = Vec::new();
        match self {
            ReturnValue::Boolean(value) => {
                out.push(b'Z');
                out.push(u8::from(*value));
            }
            ReturnValue::Byte(value) => {
                out.push(b'B');
                out.push(*value as u8);
            }
            ReturnValue::Char(value) => {
                out.push(b'C');
                out.extend_from_slice(&value.to_be_bytes());
            }
            ReturnValue::Short(value) => {
                out.push(b'S');
                out.extend_from_slice(&value.to_be_bytes());
            }
            ReturnValue::Int(value) => {
                out.push(b'I');
                out.extend_from_slice(&value.to_be_bytes());
            }
            ReturnValue::Long(value) => {
                out.push(b'J');
                out.extend_from_slice(&value.to_be_bytes());
            }
            ReturnValue::Float(value) => {
                out.push(b'F');
                out.extend_from_slice(&value.to_bits().to_be_bytes());
            }
            ReturnValue::Double(value) => {
                out.push(b'D');
                out.extend_from_slice(&value.to_bits().to_be_bytes());
            }
            ReturnValue::Object(id) => {
                out.push(reference_tag(declared));
                push_id(&mut out, *id, id_size)?;
            }
            ReturnValue::Null => {
                out.push(reference_tag(declared));
                push_id(&mut out, 0, id_size)?;
            }
        }
        Ok(out)
    }
}

impl fmt::Display for ReturnValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReturnValue::Boolean(value) => write!(f, "{value}"),
            ReturnValue::Byte(value) => write!(f, "{value}"),
            ReturnValue::Char(value) => match char::from_u32(u32::from(*value)) {
                Some(c) => write!(f, "'{}'", escape_char(c)),
                None => write!(f, "'\\u{value:04X}'"),
            },
            ReturnValue::Short(value) => write!(f, "{value}"),
            ReturnValue::Int(value) => write!(f, "{value}"),
            ReturnValue::Long(value) => write!(f, "{value}L"),
            ReturnValue::Float(value) => write!(f, "{value}f"),
            ReturnValue::Double(value) => write!(f, "{value}"),
            ReturnValue::Object(id) => write!(f, "#{id:#x}"),
            ReturnValue::Null => write!(f, "null"),
        }
    }
}

/// Tag byte for a reference value of the declared type.
fn reference_tag(declared: &FieldType) -> u8 {
    match declared {
        FieldType::Array(_) => b'[',
        FieldType::Object(name) if name == "java/lang/String" => b's',
        _ => b'L',
    }
}

/// Append an object id of exactly `id_size` bytes.
fn push_id(out: &mut Vec<u8>, id: u64, id_size: usize) -> Result<(), ForceReturnError> {
    match id_size {
        4 => {
            let id = u32::try_from(id)
                .map_err(|_| ForceReturnError::ObjectIdTooLarge { id, id_size })?;
            out.extend_from_slice(&id.to_be_bytes());
        }
        8 => out.extend_from_slice(&id.to_be_bytes()),
        other => return Err(ForceReturnError::UnsupportedIdSize(other)),
    }
    Ok(())
}

/// Escape one character for a quoted display.
fn escape_char(c: char) -> String {
    match c {
        '\n' => "\\n".to_string(),
        '\t' => "\\t".to_string(),
        '\r' => "\\r".to_string(),
        '\\' => "\\\\".to_string(),
        '\'' => "\\'".to_string(),
        c if c.is_control() => format!("\\u{:04X}", c as u32),
        c => c.to_string(),
    }
}

/// Everything that can stop a force return: a bad descriptor, a bad literal,
/// a type mismatch, a range problem or a bad JDWP id size.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ForceReturnError {
    /// The method descriptor did not parse.
    Descriptor(DescriptorError),
    /// The replacement literal did not parse.
    Literal(LiteralError),
    /// The method returns `void`, so there is nothing to send.
    VoidMethod,
    /// The literal has the wrong kind for the return type.
    TypeMismatch {
        /// The declared return type's display name.
        expected: String,
        /// What the literal actually was.
        found: String,
    },
    /// The literal is the right kind but does not fit the return type.
    OutOfRange {
        /// The declared return type's display name.
        expected: String,
        /// The offending literal value.
        value: String,
    },
    /// JDWP id size was neither 4 nor 8.
    UnsupportedIdSize(usize),
    /// The object id needs more bytes than the VM's id size allows.
    ObjectIdTooLarge {
        /// The requested object id.
        id: u64,
        /// The VM's id size.
        id_size: usize,
    },
}

impl From<DescriptorError> for ForceReturnError {
    fn from(error: DescriptorError) -> ForceReturnError {
        ForceReturnError::Descriptor(error)
    }
}

impl From<LiteralError> for ForceReturnError {
    fn from(error: LiteralError) -> ForceReturnError {
        ForceReturnError::Literal(error)
    }
}

impl fmt::Display for ForceReturnError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ForceReturnError::Descriptor(error) => write!(f, "{error}"),
            ForceReturnError::Literal(error) => write!(f, "{error}"),
            ForceReturnError::VoidMethod => {
                write!(f, "the method returns `void`; there is no value to force")
            }
            ForceReturnError::TypeMismatch { expected, found } => {
                write!(f, "expected {expected}, found {found}")
            }
            ForceReturnError::OutOfRange { expected, value } => {
                write!(f, "{value} is out of range for {expected}")
            }
            ForceReturnError::UnsupportedIdSize(size) => {
                write!(f, "unsupported JDWP id size {size} (expected 4 or 8)")
            }
            ForceReturnError::ObjectIdTooLarge { id, id_size } => {
                write!(f, "object id {id:#x} does not fit in {id_size} bytes")
            }
        }
    }
}

/// One complete Force Return: the suspended thread, the method's descriptor
/// and the checked replacement value.
#[derive(Clone, Debug, PartialEq)]
pub struct ForceReturnCommand {
    /// JDWP thread id.
    pub thread_id: u64,
    /// Descriptor of the method being left.
    pub method: MethodDescriptor,
    /// Replacement value, already checked against the return type.
    pub value: ReturnValue,
}

impl ForceReturnCommand {
    /// JDWP command set for `ThreadReference`.
    pub const COMMAND_SET: u8 = 10;
    /// JDWP command for `ThreadReference.ForceEarlyReturn`.
    pub const COMMAND: u8 = 14;

    /// Parse a descriptor and a literal, then check them against each other.
    pub fn parse(
        thread_id: u64,
        descriptor: &str,
        literal: &str,
    ) -> Result<ForceReturnCommand, ForceReturnError> {
        let method = MethodDescriptor::parse(descriptor)?;
        if method.returns.is_void() {
            return Err(ForceReturnError::VoidMethod);
        }
        let literal = Literal::parse(literal)?;
        let value = literal.coerce(&method.returns)?;
        Ok(ForceReturnCommand {
            thread_id,
            method,
            value,
        })
    }

    /// The `ThreadReference.ForceEarlyReturn` payload: thread id + value.
    ///
    /// The JDWP packet header (length, request id, flags) is added by the
    /// transport, exactly like the other command builders in the debugger.
    pub fn encode(&self, id_size: usize) -> Result<Vec<u8>, ForceReturnError> {
        let mut out = Vec::new();
        push_id(&mut out, self.thread_id, id_size)?;
        out.extend_from_slice(&self.value.encode(&self.method.returns, id_size)?);
        Ok(out)
    }

    /// One line for the debugger console.
    pub fn describe(&self) -> String {
        format!(
            "thread {}: force return {} from {}",
            self.thread_id,
            self.value,
            self.method.signature()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_every_primitive_field_descriptor() {
        for (descriptor, expected) in [
            ("Z", FieldType::Boolean),
            ("B", FieldType::Byte),
            ("C", FieldType::Char),
            ("S", FieldType::Short),
            ("I", FieldType::Int),
            ("J", FieldType::Long),
            ("F", FieldType::Float),
            ("D", FieldType::Double),
            ("V", FieldType::Void),
        ] {
            assert_eq!(FieldType::parse(descriptor), Ok(expected.clone()));
            assert_eq!(expected.descriptor(), descriptor);
        }
    }

    #[test]
    fn parses_object_descriptor_and_display_name() {
        let ty = FieldType::parse("Ljava/lang/String;").unwrap();
        assert_eq!(ty, FieldType::Object("java/lang/String".to_string()));
        assert_eq!(ty.display_name(), "java.lang.String");
        assert_eq!(ty.jdwp_tag(), Some(b'L'));
        assert!(ty.is_reference());
        assert!(!ty.is_void());
    }

    #[test]
    fn parses_nested_array_descriptor() {
        let ty = FieldType::parse("[[Ljava/util/List;").unwrap();
        assert_eq!(
            ty,
            FieldType::Array(Box::new(FieldType::Array(Box::new(FieldType::Object(
                "java/util/List".to_string()
            )))))
        );
        assert_eq!(ty.descriptor(), "[[Ljava/util/List;");
        assert_eq!(ty.display_name(), "java.util.List[][]");
        assert_eq!(ty.jdwp_tag(), Some(b'['));
    }

    #[test]
    fn keeps_non_ascii_class_names() {
        let ty = FieldType::parse("Lcom/example/Café;").unwrap();
        assert_eq!(ty.display_name(), "com.example.Café");
        assert_eq!(ty.descriptor(), "Lcom/example/Café;");
    }

    #[test]
    fn rejects_unknown_and_truncated_descriptors() {
        for bad in ["", "Q", "L", "Lfoo", "L;", "[", "[L", "[[", "II", "I ", "ZI"] {
            assert!(FieldType::parse(bad).is_err(), "should reject {bad:?}");
        }
        let error = FieldType::parse("Lfoo").unwrap_err();
        assert_eq!(error.offset, 1);
        assert!(error.to_string().contains("missing"));
    }

    #[test]
    fn reports_trailing_text_after_a_descriptor() {
        let error = FieldType::parse("Ix").unwrap_err();
        assert_eq!(error.offset, 1);
        assert!(error.message.contains("trailing"));
    }

    #[test]
    fn caps_array_nesting_at_the_jvm_limit() {
        let ok = format!("{}I", "[".repeat(MAX_ARRAY_DEPTH));
        assert!(FieldType::parse(&ok).is_ok());
        let too_deep = format!("{}I", "[".repeat(MAX_ARRAY_DEPTH + 1));
        let error = FieldType::parse(&too_deep).unwrap_err();
        assert_eq!(error.offset, MAX_ARRAY_DEPTH);
        assert!(error.message.contains("nesting"));
    }

    #[test]
    fn parses_method_descriptor_with_parameters() {
        let method = MethodDescriptor::parse("(ILjava/lang/String;[B)Z").unwrap();
        assert_eq!(
            method.params,
            vec![
                FieldType::Int,
                FieldType::Object("java/lang/String".to_string()),
                FieldType::Array(Box::new(FieldType::Byte)),
            ]
        );
        assert_eq!(method.returns, FieldType::Boolean);
        assert_eq!(method.arity(), 3);
        assert_eq!(method.return_type(), &FieldType::Boolean);
        assert_eq!(method.descriptor(), "(ILjava/lang/String;[B)Z");
        assert_eq!(method.signature(), "(int, java.lang.String, byte[]) -> boolean");
    }

    #[test]
    fn parses_no_arg_void_method() {
        let method = MethodDescriptor::parse("()V").unwrap();
        assert!(method.params.is_empty());
        assert!(method.returns.is_void());
        assert_eq!(method.signature(), "() -> void");
    }

    #[test]
    fn rejects_malformed_method_descriptors() {
        for bad in ["", "I", "(", "()", "(I", "(V)V", "()X", "()Iextra", "(I)V V", "())I"] {
            assert!(MethodDescriptor::parse(bad).is_err(), "should reject {bad:?}");
        }
        let error = MethodDescriptor::parse("(V)V").unwrap_err();
        assert!(error.message.contains("parameter"));
    }

    #[test]
    fn descriptor_round_trips_through_parse() {
        for descriptor in ["(I)V", "()Ljava/lang/Object;", "([[J[Lfoo/Bar;)D", "(ZBCSIFJD)J"] {
            let method = MethodDescriptor::parse(descriptor).unwrap();
            assert_eq!(method.descriptor(), descriptor);
            assert_eq!(MethodDescriptor::parse(&method.descriptor()), Ok(method));
        }
    }

    #[test]
    fn parses_boolean_and_null() {
        assert_eq!(Literal::parse("true"), Ok(Literal::Boolean(true)));
        assert_eq!(Literal::parse(" false "), Ok(Literal::Boolean(false)));
        assert_eq!(Literal::parse("null"), Ok(Literal::Null));
    }

    #[test]
    fn parses_decimal_hex_and_binary_integers() {
        assert_eq!(Literal::parse("42"), Ok(Literal::Integer(42)));
        assert_eq!(Literal::parse("-7"), Ok(Literal::Integer(-7)));
        assert_eq!(Literal::parse("+8"), Ok(Literal::Integer(8)));
        assert_eq!(Literal::parse("0x2A"), Ok(Literal::Integer(42)));
        assert_eq!(Literal::parse("-0x10"), Ok(Literal::Integer(-16)));
        assert_eq!(Literal::parse("0b1010"), Ok(Literal::Integer(10)));
    }

    #[test]
    fn parses_underscores_and_long_suffix() {
        assert_eq!(Literal::parse("1_000_000"), Ok(Literal::Integer(1_000_000)));
        assert_eq!(Literal::parse("42L"), Ok(Literal::Integer(42)));
        assert_eq!(Literal::parse("0xFFl"), Ok(Literal::Integer(255)));
        assert_eq!(Literal::parse("0x1E"), Ok(Literal::Integer(30)));
    }

    #[test]
    fn parses_float_forms() {
        assert_eq!(Literal::parse("1.5"), Ok(Literal::Float(1.5)));
        assert_eq!(Literal::parse(".5"), Ok(Literal::Float(0.5)));
        assert_eq!(Literal::parse("-.5"), Ok(Literal::Float(-0.5)));
        assert_eq!(Literal::parse("1e3"), Ok(Literal::Float(1000.0)));
        assert_eq!(Literal::parse("2f"), Ok(Literal::Float(2.0)));
        assert_eq!(Literal::parse("1d"), Ok(Literal::Float(1.0)));
        assert!(matches!(Literal::parse("NaN"), Ok(Literal::Float(v)) if v.is_nan()));
        assert_eq!(Literal::parse("Infinity"), Ok(Literal::Float(f64::INFINITY)));
        assert_eq!(Literal::parse("-inf"), Ok(Literal::Float(f64::NEG_INFINITY)));
    }

    #[test]
    fn parses_char_literals_with_escapes() {
        assert_eq!(Literal::parse("'a'"), Ok(Literal::Char('a')));
        assert_eq!(Literal::parse("'\\n'"), Ok(Literal::Char('\n')));
        assert_eq!(Literal::parse("'\\''"), Ok(Literal::Char('\'')));
        assert_eq!(Literal::parse("'\\u0041'"), Ok(Literal::Char('A')));
        assert_eq!(Literal::parse("'é'"), Ok(Literal::Char('é')));
    }

    #[test]
    fn parses_text_literals_with_escapes() {
        assert_eq!(
            Literal::parse("\"line\\nnext\""),
            Ok(Literal::Text("line\nnext".to_string()))
        );
        assert_eq!(
            Literal::parse("\"quote \\\" and \\\\\""),
            Ok(Literal::Text("quote \" and \\".to_string()))
        );
        assert_eq!(
            Literal::parse("\"\\u0041\\u00e9\""),
            Ok(Literal::Text("Aé".to_string()))
        );
        assert_eq!(Literal::parse("\"\""), Ok(Literal::Text(String::new())));
    }

    #[test]
    fn parses_object_ids() {
        assert_eq!(Literal::parse("@123"), Ok(Literal::Object(123)));
        assert_eq!(Literal::parse("@0x4d2"), Ok(Literal::Object(0x4d2)));
        assert_eq!(Literal::parse("@0b101"), Ok(Literal::Object(5)));
        assert_eq!(Literal::parse("@1_000"), Ok(Literal::Object(1000)));
    }

    #[test]
    fn rejects_malformed_literals() {
        for bad in [
            "",
            "   ",
            "'",
            "''",
            "'ab'",
            "'\\q'",
            "'\\u12'",
            "'\\uD800'",
            "\"",
            "\"abc",
            "\"a\" b",
            "@",
            "@xyz",
            "@-1",
            "0x",
            "0b102",
            "1 2",
            "truex",
            "1.2.3",
            "1e",
            "--5",
        ] {
            assert!(Literal::parse(bad).is_err(), "should reject {bad:?}");
        }
    }

    #[test]
    fn reports_offsets_for_bad_literals() {
        let error = Literal::parse("\"ab\\q\"").unwrap_err();
        assert!(error.offset >= 3);
        assert!(error.to_string().starts_with("value error at byte"));
        let error = Literal::parse("'ab'").unwrap_err();
        assert_eq!(error.offset, 2);
    }

    #[test]
    fn integer_overflow_is_reported_not_wrapped() {
        let huge = "9".repeat(60);
        assert!(Literal::parse(&huge).is_err());
    }

    #[test]
    fn coerces_boolean() {
        let value = Literal::parse("true").unwrap();
        assert_eq!(
            value.coerce(&FieldType::Boolean),
            Ok(ReturnValue::Boolean(true))
        );
        assert_eq!(
            value.coerce(&FieldType::Int),
            Err(ForceReturnError::TypeMismatch {
                expected: "int".to_string(),
                found: "boolean".to_string()
            })
        );
    }

    #[test]
    fn coerces_narrow_integers_at_their_bounds() {
        let cases = [
            ("-128", FieldType::Byte, ReturnValue::Byte(-128)),
            ("127", FieldType::Byte, ReturnValue::Byte(127)),
            ("-32768", FieldType::Short, ReturnValue::Short(-32768)),
            ("32767", FieldType::Short, ReturnValue::Short(32767)),
            ("-2147483648", FieldType::Int, ReturnValue::Int(i32::MIN)),
            ("2147483647", FieldType::Int, ReturnValue::Int(i32::MAX)),
            ("9223372036854775807", FieldType::Long, ReturnValue::Long(i64::MAX)),
            ("-9223372036854775808", FieldType::Long, ReturnValue::Long(i64::MIN)),
            ("65535", FieldType::Char, ReturnValue::Char(0xFFFF)),
            ("65", FieldType::Char, ReturnValue::Char('A' as u16)),
        ];
        for (text, ty, expected) in cases {
            let value = Literal::parse(text).unwrap();
            assert_eq!(value.coerce(&ty), Ok(expected), "{text} as {ty:?}");
        }
    }

    #[test]
    fn rejects_values_that_do_not_fit() {
        let cases = [
            ("128", FieldType::Byte),
            ("-129", FieldType::Byte),
            ("32768", FieldType::Short),
            ("65536", FieldType::Char),
            ("-1", FieldType::Char),
            ("2147483648", FieldType::Int),
            ("9223372036854775808", FieldType::Long),
        ];
        for (text, ty) in cases {
            let value = Literal::parse(text).unwrap();
            assert!(
                matches!(value.coerce(&ty), Err(ForceReturnError::OutOfRange { .. })),
                "{text} should not fit {ty:?}"
            );
        }
    }

    #[test]
    fn coerces_numeric_widening() {
        assert_eq!(
            Literal::parse("7").unwrap().coerce(&FieldType::Long),
            Ok(ReturnValue::Long(7))
        );
        assert_eq!(
            Literal::parse("2").unwrap().coerce(&FieldType::Float),
            Ok(ReturnValue::Float(2.0))
        );
        assert_eq!(
            Literal::parse("1.5").unwrap().coerce(&FieldType::Double),
            Ok(ReturnValue::Double(1.5))
        );
        let narrowed = Literal::parse("1.5").unwrap().coerce(&FieldType::Float);
        assert_eq!(narrowed, Ok(ReturnValue::Float(1.5)));
    }

    #[test]
    fn references_accept_null_and_object_ids_only() {
        let ty = FieldType::Object("com/example/Foo".to_string());
        assert_eq!(
            Literal::parse("null").unwrap().coerce(&ty),
            Ok(ReturnValue::Null)
        );
        assert_eq!(
            Literal::parse("@77").unwrap().coerce(&ty),
            Ok(ReturnValue::Object(77))
        );
        assert!(matches!(
            Literal::parse("\"text\"").unwrap().coerce(&ty),
            Err(ForceReturnError::TypeMismatch { .. })
        ));
        assert!(matches!(
            Literal::parse("1").unwrap().coerce(&ty),
            Err(ForceReturnError::TypeMismatch { .. })
        ));
    }

    #[test]
    fn void_is_never_coercible() {
        assert_eq!(
            Literal::parse("1").unwrap().coerce(&FieldType::Void),
            Err(ForceReturnError::VoidMethod)
        );
    }

    #[test]
    fn a_non_bmp_character_does_not_fit_a_jvm_char() {
        let value = Literal::parse("'😀'").unwrap();
        assert!(matches!(
            value.coerce(&FieldType::Char),
            Err(ForceReturnError::OutOfRange { .. })
        ));
    }

    #[test]
    fn encodes_an_int_payload() {
        let command = ForceReturnCommand::parse(7, "(I)I", "42").unwrap();
        assert_eq!(
            command.encode(4).unwrap(),
            vec![0, 0, 0, 7, b'I', 0, 0, 0, 42]
        );
        assert_eq!(
            command.encode(8).unwrap(),
            vec![0, 0, 0, 0, 0, 0, 0, 7, b'I', 0, 0, 0, 42]
        );
    }

    #[test]
    fn encodes_long_and_double_big_endian() {
        let command = ForceReturnCommand::parse(1, "(J)J", "-1").unwrap();
        let mut expected = vec![0, 0, 0, 1, b'J'];
        expected.extend_from_slice(&[0xFF; 8]);
        assert_eq!(command.encode(4).unwrap(), expected);

        let command = ForceReturnCommand::parse(1, "()D", "1.5").unwrap();
        let mut expected = vec![0, 0, 0, 1, b'D'];
        expected.extend_from_slice(&1.5f64.to_bits().to_be_bytes());
        assert_eq!(command.encode(4).unwrap(), expected);
    }

    #[test]
    fn encodes_object_ids_at_both_id_sizes() {
        let command =
            ForceReturnCommand::parse(2, "()Ljava/lang/Object;", "@0x4d2").unwrap();
        assert_eq!(command.encode(4).unwrap(), vec![0, 0, 0, 2, b'L', 0, 0, 4, 0xD2]);
        assert_eq!(
            command.encode(8).unwrap(),
            vec![0, 0, 0, 0, 0, 0, 0, 2, b'L', 0, 0, 0, 0, 0, 0, 4, 0xD2]
        );
    }

    #[test]
    fn rejects_object_ids_too_large_for_four_bytes() {
        let command =
            ForceReturnCommand::parse(2, "()Ljava/lang/Object;", "@0x1_0000_0000").unwrap();
        assert_eq!(
            command.encode(4),
            Err(ForceReturnError::ObjectIdTooLarge {
                id: 0x1_0000_0000,
                id_size: 4
            })
        );
        assert!(command.encode(8).is_ok());
    }

    #[test]
    fn rejects_unsupported_id_sizes() {
        let command = ForceReturnCommand::parse(2, "()I", "1").unwrap();
        assert_eq!(
            command.encode(0),
            Err(ForceReturnError::UnsupportedIdSize(0))
        );
        assert_eq!(
            command.encode(5),
            Err(ForceReturnError::UnsupportedIdSize(5))
        );
        let reference = ForceReturnCommand::parse(2, "()Ljava/lang/Object;", "null").unwrap();
        assert_eq!(
            reference.encode(2),
            Err(ForceReturnError::UnsupportedIdSize(2))
        );
    }

    #[test]
    fn encodes_null_with_the_declared_tag() {
        let command = ForceReturnCommand::parse(3, "()[I", "null").unwrap();
        assert_eq!(command.encode(4).unwrap(), vec![0, 0, 0, 3, b'[', 0, 0, 0, 0]);

        let command =
            ForceReturnCommand::parse(3, "()Ljava/lang/String;", "null").unwrap();
        assert_eq!(command.encode(4).unwrap(), vec![0, 0, 0, 3, b's', 0, 0, 0, 0]);
    }

    #[test]
    fn declared_string_uses_the_s_tag() {
        let command = ForceReturnCommand::parse(5, "()Ljava/lang/String;", "@5").unwrap();
        assert_eq!(command.encode(4).unwrap(), vec![0, 0, 0, 5, b's', 0, 0, 0, 5]);
    }

    #[test]
    fn encode_refuses_a_value_that_does_not_fit_the_declared_type() {
        let value = ReturnValue::Int(1);
        assert!(matches!(
            value.encode(&FieldType::Boolean, 4),
            Err(ForceReturnError::TypeMismatch { .. })
        ));
        assert!(matches!(
            ReturnValue::Boolean(true).encode(&FieldType::Int, 4),
            Err(ForceReturnError::TypeMismatch { .. })
        ));
    }

    #[test]
    fn parses_a_complete_force_return() {
        let command = ForceReturnCommand::parse(12, "(Ljava/util/List;)Z", "true").unwrap();
        assert_eq!(command.thread_id, 12);
        assert_eq!(command.method.arity(), 1);
        assert_eq!(command.value, ReturnValue::Boolean(true));
        assert_eq!(command.encode(4).unwrap()[4], b'Z');
    }

    #[test]
    fn rejects_a_void_method_before_parsing_the_value() {
        assert_eq!(
            ForceReturnCommand::parse(1, "()V", "1"),
            Err(ForceReturnError::VoidMethod)
        );
        assert!(matches!(
            ForceReturnCommand::parse(1, "(", "1"),
            Err(ForceReturnError::Descriptor(_))
        ));
        assert!(matches!(
            ForceReturnCommand::parse(1, "()I", "nope"),
            Err(ForceReturnError::Literal(_))
        ));
    }

    #[test]
    fn describes_thread_signature_and_value() {
        let command = ForceReturnCommand::parse(4, "(I)Ljava/lang/String;", "null").unwrap();
        assert_eq!(
            command.describe(),
            "thread 4: force return null from (int) -> java.lang.String"
        );
        let command = ForceReturnCommand::parse(1, "(J)J", "9").unwrap();
        assert_eq!(command.describe(), "thread 1: force return 9L from (long) -> long");
    }

    #[test]
    fn command_constants_match_jdwp() {
        assert_eq!(ForceReturnCommand::COMMAND_SET, 10);
        assert_eq!(ForceReturnCommand::COMMAND, 14);
    }

    #[test]
    fn return_value_display_is_typed() {
        assert_eq!(ReturnValue::Boolean(false).to_string(), "false");
        assert_eq!(ReturnValue::Char('A' as u16).to_string(), "'A'");
        assert_eq!(ReturnValue::Char('\n' as u16).to_string(), "'\\n'");
        assert_eq!(ReturnValue::Long(2).to_string(), "2L");
        assert_eq!(ReturnValue::Float(1.5).to_string(), "1.5f");
        assert_eq!(ReturnValue::Object(0x4d2).to_string(), "#0x4d2");
        assert_eq!(ReturnValue::Null.to_string(), "null");
        assert_eq!(ReturnValue::type_name(&ReturnValue::Int(0)), "int");
    }

    #[test]
    fn arbitrary_input_never_panics() {
        let descriptors = [
            "",
            "(",
            ")",
            "[",
            "[[",
            "L",
            "L;",
            "V",
            "()V",
            "(V)V",
            "(I",
            "()Q",
            "Ljava/lang/String;",
            "([IJ)Ljava/util/List;",
            "😀",
            "(Lé;)Z",
            "(I)Vx",
        ];
        let literals = [
            "",
            "'",
            "\"",
            "@",
            "0x",
            "1e",
            "-",
            "true",
            "null",
            "😀",
            "0b2",
            "1.2.3",
            "'\\u12'",
            "\"\\uD800\"",
            "\\",
            "\u{0}",
        ];
        for descriptor in descriptors {
            for literal in literals {
                let _ = ForceReturnCommand::parse(7, descriptor, literal);
            }
        }
        for text in [
            "[".repeat(1000),
            format!("({})", "I".repeat(500)),
            "9".repeat(200),
            "'".repeat(50),
            "\"".repeat(50),
        ] {
            let _ = FieldType::parse(&text);
            let _ = MethodDescriptor::parse(&text);
            let _ = Literal::parse(&text);
        }
    }
}
