//! Choose file encoding: preview a candidate encoding and convert text to it.
//!
//! Android Studio's encoding dialog lets the user reopen or convert a file
//! under a different encoding and shows the effect before committing. This
//! module keeps that decision honest: a BOM is authoritative, previews are
//! always lossy (damaged input must never panic), and conversion documents
//! where characters are dropped.
//!
//! Standalone by design - std only and no crate references - so the parity
//! harness can compile this file as its own crate root.

/// Encodings offered by the chooser, in menu order.
const ENCODINGS: [&str; 5] = [
    "utf-8",
    "utf-16le",
    "utf-16be",
    "windows-1252",
    "iso-8859-1",
];

const UTF8_BOM: &[u8] = &[0xEF, 0xBB, 0xBF];
const UTF16_LE_BOM: &[u8] = &[0xFF, 0xFE];
const UTF16_BE_BOM: &[u8] = &[0xFE, 0xFF];

/// Longest preview we render before eliding the rest.
const MAX_PREVIEW_CHARS: usize = 200;

/// One encoding candidate and the text it would show for the same bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub encoding: String,
    pub preview: String,
}

/// Encodings offered by the chooser, in menu order.
pub fn supported() -> &'static [&'static str] {
    &ENCODINGS
}

/// Detect the most likely encoding for `bytes`.
///
/// A BOM is authoritative because it is an explicit statement from the file.
/// Otherwise valid UTF-8 is the sensible default on disk, and anything else is
/// shown as windows-1252 so every byte still has a visible character.
pub fn detect(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(UTF8_BOM) {
        "utf-8"
    } else if bytes.starts_with(UTF16_LE_BOM) {
        "utf-16le"
    } else if bytes.starts_with(UTF16_BE_BOM) {
        "utf-16be"
    } else if std::str::from_utf8(bytes).is_ok() {
        "utf-8"
    } else {
        "windows-1252"
    }
}

/// Decoder family behind an encoding name.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Utf8,
    Utf16Le,
    Utf16Be,
    EightBit,
}

impl Kind {
    /// Map a menu name to its decoder.
    fn parse(name: &str) -> Kind {
        // Encoding names are conventionally case-insensitive. Unknown names
        // fall back to UTF-8, matching `detect`'s usable-answer policy.
        if name.eq_ignore_ascii_case("utf-16le") {
            Kind::Utf16Le
        } else if name.eq_ignore_ascii_case("utf-16be") {
            Kind::Utf16Be
        } else if name.eq_ignore_ascii_case("windows-1252")
            || name.eq_ignore_ascii_case("iso-8859-1")
        {
            Kind::EightBit
        } else {
            Kind::Utf8
        }
    }
}

/// Decode `bytes` as `encoding` and truncate the result for display.
pub fn preview(bytes: &[u8], encoding: &str) -> Choice {
    let kind = Kind::parse(encoding);
    let body = strip_matching_bom(bytes, kind);
    let text = match kind {
        Kind::Utf8 => String::from_utf8_lossy(body).into_owned(),
        Kind::Utf16Le => decode_utf16(body, true),
        Kind::Utf16Be => decode_utf16(body, false),
        // Both 8-bit encodings are shown byte-for-byte: one byte, one char.
        // That keeps offsets visible in the preview; the full codec tables
        // belong to the editor, which this preview only informs.
        Kind::EightBit => body.iter().map(|byte| *byte as char).collect(),
    };
    Choice {
        encoding: encoding.to_string(),
        preview: truncate(text),
    }
}

/// Drop a BOM only when it belongs to the encoding being previewed.
fn strip_matching_bom<'a>(bytes: &'a [u8], kind: Kind) -> &'a [u8] {
    let bom = match kind {
        Kind::Utf8 => UTF8_BOM,
        Kind::Utf16Le => UTF16_LE_BOM,
        Kind::Utf16Be => UTF16_BE_BOM,
        Kind::EightBit => return bytes,
    };
    // The BOM marks the encoding; it is not text the user wants to see.
    bytes.strip_prefix(bom).unwrap_or(bytes)
}

/// Decode UTF-16 code units, joining surrogate pairs and replacing bad ones.
fn decode_utf16(bytes: &[u8], little_endian: bool) -> String {
    let mut units = Vec::with_capacity(bytes.len() / 2);
    let mut chunks = bytes.chunks_exact(2);
    for chunk in &mut chunks {
        let unit = if little_endian {
            u16::from_le_bytes([chunk[0], chunk[1]])
        } else {
            u16::from_be_bytes([chunk[0], chunk[1]])
        };
        units.push(unit);
    }
    // decode_utf16 joins valid pairs and reports lone surrogates as Err; a
    // replacement character keeps the surrounding text readable.
    let mut text: String = char::decode_utf16(units)
        .map(|unit| unit.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect();
    // An odd trailing byte cannot form a code unit, but it is still damage
    // the user should see rather than silently lose.
    if !chunks.remainder().is_empty() {
        text.push(char::REPLACEMENT_CHARACTER);
    }
    text
}

/// Keep at most [`MAX_PREVIEW_CHARS`] characters and mark the cut.
fn truncate(text: String) -> String {
    if text.chars().count() <= MAX_PREVIEW_CHARS {
        return text;
    }
    // Keep exactly the budget and append the marker, so two previews of the
    // same length stay comparable.
    let mut short: String = text.chars().take(MAX_PREVIEW_CHARS).collect();
    short.push('…');
    short
}

/// Encode `text` as `encoding`, writing a BOM where the encoding defines one.
///
/// The 8-bit encodings are intentionally lossy: ASCII survives unchanged and
/// every other character becomes `?`, so a conversion never silently mangles
/// text into a different character.
pub fn convert(text: &str, encoding: &str) -> Vec<u8> {
    match Kind::parse(encoding) {
        Kind::Utf8 => text.as_bytes().to_vec(),
        Kind::Utf16Le => encode_utf16(text, true),
        Kind::Utf16Be => encode_utf16(text, false),
        Kind::EightBit => text
            .chars()
            .map(|c| if c.is_ascii() { c as u8 } else { b'?' })
            .collect(),
    }
}

/// Encode UTF-16 code units with the matching BOM.
fn encode_utf16(text: &str, little_endian: bool) -> Vec<u8> {
    let bom = if little_endian {
        UTF16_LE_BOM
    } else {
        UTF16_BE_BOM
    };
    let mut bytes = Vec::with_capacity(bom.len() + text.len() * 2);
    bytes.extend_from_slice(bom);
    for unit in text.encode_utf16() {
        let pair = if little_endian {
            unit.to_le_bytes()
        } else {
            unit.to_be_bytes()
        };
        bytes.extend_from_slice(&pair);
    }
    bytes
}

/// Whether re-encoding under `chosen` can change the bytes read as `detected`.
pub fn is_lossy(chosen: &str, detected: &str) -> bool {
    // Equal names are a no-op even if the file still contains invalid
    // sequences; a different name means the byte representation may change.
    chosen != detected
}

/// One-line count for the chooser footer, e.g. `3 preview(s), 1 lossy`.
pub fn summary(choices: &[Choice]) -> String {
    // Choice carries no lossy flag: the preview is the only evidence, and a
    // replacement character is exactly where decoding had to guess.
    let lossy = choices
        .iter()
        .filter(|choice| choice.preview.contains(char::REPLACEMENT_CHARACTER))
        .count();
    format!("{} preview(s), {} lossy", choices.len(), lossy)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supported_lists_the_chooser_encodings() {
        assert_eq!(
            supported(),
            [
                "utf-8",
                "utf-16le",
                "utf-16be",
                "windows-1252",
                "iso-8859-1"
            ]
            .as_slice()
        );
    }

    #[test]
    fn detect_prefers_each_bom() {
        assert_eq!(detect(&[0xEF, 0xBB, 0xBF, b'h', b'i']), "utf-8");
        assert_eq!(detect(&[0xFF, 0xFE, b'h', 0]), "utf-16le");
        assert_eq!(detect(&[0xFE, 0xFF, 0, b'h']), "utf-16be");
    }

    #[test]
    fn detect_prefers_valid_utf8_and_falls_back() {
        assert_eq!(detect(b"plain ascii"), "utf-8");
        assert_eq!(detect("héllo, 世界".as_bytes()), "utf-8");
        // A lone continuation byte is not valid UTF-8, so the 8-bit fallback wins.
        assert_eq!(detect(&[0x80]), "windows-1252");
    }

    #[test]
    fn preview_decodes_utf8_lossily() {
        let choice = preview("héllo".as_bytes(), "utf-8");
        assert_eq!(choice.encoding, "utf-8");
        assert_eq!(choice.preview, "héllo");
        assert_eq!(
            preview(&[b'a', 0x80, b'b'], "utf-8").preview,
            "a\u{FFFD}b"
        );
        // The BOM is a marker, not text, so the preview starts after it.
        assert_eq!(
            preview(&[0xEF, 0xBB, 0xBF, b'h', b'i'], "utf-8").preview,
            "hi"
        );
    }

    #[test]
    fn preview_decodes_utf16_pairs_and_bom() {
        let text = "Hi 👋";
        for encoding in ["utf-16le", "utf-16be"] {
            let bytes = convert(text, encoding);
            assert_eq!(preview(&bytes, encoding).preview, text, "{encoding}");
        }
    }

    #[test]
    fn preview_marks_damaged_utf16() {
        // Lone high surrogate, then an odd trailing byte: both are unreadable.
        assert_eq!(
            preview(&[0x00, 0xD8, 0x41], "utf-16le").preview,
            "\u{FFFD}\u{FFFD}"
        );
    }

    #[test]
    fn preview_truncates_long_text() {
        let exact = "b".repeat(MAX_PREVIEW_CHARS);
        assert_eq!(preview(exact.as_bytes(), "utf-8").preview, exact);

        let long = "a".repeat(MAX_PREVIEW_CHARS + 5);
        let short = preview(long.as_bytes(), "utf-8").preview;
        assert_eq!(short.chars().count(), MAX_PREVIEW_CHARS + 1);
        assert!(short.ends_with('…'));
        assert!(short.chars().take(MAX_PREVIEW_CHARS).all(|c| c == 'a'));
    }

    #[test]
    fn convert_utf8_round_trips() {
        let text = "Hello, 世界 👋";
        let bytes = convert(text, "utf-8");
        assert_eq!(bytes, text.as_bytes());
        assert_eq!(preview(&bytes, "utf-8").preview, text);
    }

    #[test]
    fn convert_utf16_writes_the_matching_bom() {
        assert_eq!(convert("A", "utf-16le"), vec![0xFF, 0xFE, b'A', 0x00]);
        assert_eq!(convert("A", "utf-16be"), vec![0xFE, 0xFF, 0x00, b'A']);
        let text = "A👋";
        for encoding in ["utf-16le", "utf-16be"] {
            assert_eq!(preview(&convert(text, encoding), encoding).preview, text);
        }
    }

    #[test]
    fn convert_eight_bit_keeps_ascii_and_drops_the_rest() {
        assert_eq!(convert("Aé", "iso-8859-1"), vec![b'A', b'?']);
        assert_eq!(preview(&[b'A', 0xE9], "windows-1252").preview, "Aé");
    }

    #[test]
    fn is_lossy_when_the_name_changes() {
        assert!(!is_lossy("utf-8", "utf-8"));
        assert!(is_lossy("utf-16le", "utf-8"));
        assert!(is_lossy("windows-1252", "iso-8859-1"));
    }

    #[test]
    fn summary_counts_previews_and_lossy_ones() {
        let choices = vec![
            Choice {
                encoding: "utf-8".into(),
                preview: "fine".into(),
            },
            Choice {
                encoding: "windows-1252".into(),
                preview: "café".into(),
            },
            Choice {
                encoding: "utf-16le".into(),
                preview: "bad \u{FFFD}".into(),
            },
        ];
        assert_eq!(summary(&choices), "3 preview(s), 1 lossy");
        assert_eq!(summary(&[]), "0 preview(s), 0 lossy");
    }

    #[test]
    fn empty_bytes_preview_empty_text() {
        assert_eq!(detect(&[]), "utf-8");
        for encoding in supported() {
            let choice = preview(&[], encoding);
            assert_eq!(choice.encoding, *encoding);
            assert_eq!(choice.preview, "");
        }
        assert!(convert("", "utf-8").is_empty());
        assert_eq!(convert("", "utf-16le"), vec![0xFF, 0xFE]);
        assert_eq!(convert("", "utf-16be"), vec![0xFE, 0xFF]);
    }
}
