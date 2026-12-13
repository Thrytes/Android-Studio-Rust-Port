//! Minimal, original syntax colouring for the editor.
//!
//! Deliberately simple: a single pass that classifies comments, strings, numbers,
//! keywords and annotations for Java, and tags/attributes/strings for XML. It is
//! not a parser; it keeps the demo readable without pulling in a grammar engine.

use eframe::egui::text::LayoutJob;
use eframe::egui::{Color32, FontId, TextFormat};

const BASE: Color32 = Color32::from_rgb(0xA9, 0xB7, 0xC6);
const KEYWORD: Color32 = Color32::from_rgb(0xCF, 0x8E, 0x6D);
const STRING: Color32 = Color32::from_rgb(0x6A, 0x87, 0x59);
const COMMENT: Color32 = Color32::from_rgb(0x7A, 0x7E, 0x85);
const NUMBER: Color32 = Color32::from_rgb(0x2A, 0xAC, 0xB8);
const ANNOTATION: Color32 = Color32::from_rgb(0xB3, 0xAE, 0x60);
const TAG: Color32 = Color32::from_rgb(0xE8, 0xBF, 0x6A);
const ATTR: Color32 = Color32::from_rgb(0xBA, 0xBA, 0xBA);

const JAVA_KEYWORDS: &[&str] = &[
    "abstract", "assert", "boolean", "break", "byte", "case", "catch", "char", "class", "const",
    "continue", "default", "do", "double", "else", "enum", "extends", "final", "finally", "float",
    "for", "goto", "if", "implements", "import", "instanceof", "int", "interface", "long", "native",
    "new", "package", "private", "protected", "public", "return", "short", "static", "strictfp",
    "super", "switch", "synchronized", "this", "throw", "throws", "transient", "try", "void",
    "volatile", "while", "var", "record", "sealed", "yield", "true", "false", "null",
];

const RUST_KEYWORDS: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern",
    "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub",
    "ref", "return", "self", "Self", "static", "struct", "super", "trait", "true", "type",
    "unsafe", "use", "where", "while", "union", "macro_rules", "u8", "u16", "u32", "u64", "u128",
    "usize", "i8", "i16", "i32", "i64", "i128", "isize", "f32", "f64", "bool", "char", "str",
    "String", "Option", "Some", "None", "Result", "Ok", "Err", "Vec", "Box",
];

fn format(font: &FontId, color: Color32) -> TextFormat {
    TextFormat {
        font_id: font.clone(),
        color,
        ..Default::default()
    }
}

/// Build a laid-out, coloured job for `text`.
pub fn layout(text: &str, extension: &str, font: FontId) -> LayoutJob {
    match extension {
        "xml" => xml(text, font),
        "java" | "kt" | "kts" | "gradle" => code(text, font, JAVA_KEYWORDS),
        "rs" => code(text, font, RUST_KEYWORDS),
        _ => {
            let mut job = LayoutJob::default();
            job.append(text, 0.0, format(&font, BASE));
            job
        }
    }
}

fn push(job: &mut LayoutJob, font: &FontId, text: &str, color: Color32) {
    if text.is_empty() {
        return;
    }
    job.append(text, 0.0, format(font, color));
}

fn code(text: &str, font: FontId, keywords: &[&str]) -> LayoutJob {
    let mut job = LayoutJob::default();
    let bytes: Vec<char> = text.chars().collect();
    let mut i = 0;

    while i < bytes.len() {
        let c = bytes[i];

        // Line comment.
        if c == '/' && i + 1 < bytes.len() && bytes[i + 1] == '/' {
            let start = i;
            while i < bytes.len() && bytes[i] != '\n' {
                i += 1;
            }
            push(&mut job, &font, &bytes[start..i].iter().collect::<String>(), COMMENT);
            continue;
        }
        // Block comment.
        if c == '/' && i + 1 < bytes.len() && bytes[i + 1] == '*' {
            let start = i;
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == '*' && bytes[i + 1] == '/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            push(&mut job, &font, &bytes[start..i].iter().collect::<String>(), COMMENT);
            continue;
        }
        // String or char literal (single line, which is enough for the demo).
        if c == '"' || c == '\'' {
            let quote = c;
            let start = i;
            i += 1;
            while i < bytes.len() && bytes[i] != quote && bytes[i] != '\n' {
                if bytes[i] == '\\' && i + 1 < bytes.len() {
                    i += 1;
                }
                i += 1;
            }
            if i < bytes.len() {
                i += 1;
            }
            let slice: String = bytes[start..i].iter().collect();
            push(&mut job, &font, &slice, STRING);
            continue;
        }
        // Annotation.
        if c == '@' {
            let start = i;
            i += 1;
            while i < bytes.len() && (bytes[i].is_alphanumeric() || bytes[i] == '_') {
                i += 1;
            }
            let slice: String = bytes[start..i].iter().collect();
            push(&mut job, &font, &slice, ANNOTATION);
            continue;
        }
        // Number.
        if c.is_ascii_digit() {
            let start = i;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == '.' || bytes[i] == '_')
            {
                i += 1;
            }
            let slice: String = bytes[start..i].iter().collect();
            push(&mut job, &font, &slice, NUMBER);
            continue;
        }
        // Identifier or keyword.
        if c.is_alphabetic() || c == '_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_alphanumeric() || bytes[i] == '_') {
                i += 1;
            }
            let word: String = bytes[start..i].iter().collect();
            let color = if keywords.contains(&word.as_str()) {
                KEYWORD
            } else {
                BASE
            };
            push(&mut job, &font, &word, color);
            continue;
        }

        // Everything else, one character at a time.
        let mut buf = [0u8; 4];
        push(&mut job, &font, c.encode_utf8(&mut buf), BASE);
        i += 1;
    }

    job
}

fn xml(text: &str, font: FontId) -> LayoutJob {
    let mut job = LayoutJob::default();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    let mut inside_tag = false;

    while i < chars.len() {
        let c = chars[i];

        if c == '<' && chars.get(i + 1) == Some(&'!') && chars.get(i + 2) == Some(&'-') {
            let start = i;
            while i + 3 < chars.len()
                && !(chars[i] == '-' && chars[i + 1] == '-' && chars[i + 2] == '>')
            {
                i += 1;
            }
            i = (i + 3).min(chars.len());
            push(&mut job, &font, &chars[start..i].iter().collect::<String>(), COMMENT);
            continue;
        }

        if c == '<' {
            inside_tag = true;
            push(&mut job, &font, "<", TAG);
            i += 1;
            continue;
        }
        if c == '>' {
            inside_tag = false;
            push(&mut job, &font, ">", TAG);
            i += 1;
            continue;
        }
        if c == '"' {
            let start = i;
            i += 1;
            while i < chars.len() && chars[i] != '"' {
                i += 1;
            }
            if i < chars.len() {
                i += 1;
            }
            push(
                &mut job,
                &font,
                &chars[start..i].iter().collect::<String>(),
                STRING,
            );
            continue;
        }
        if c.is_alphanumeric() || c == '_' || c == ':' || c == '.' || c == '-' {
            let start = i;
            while i < chars.len()
                && (chars[i].is_alphanumeric()
                    || matches!(chars[i], '_' | ':' | '.' | '-' | '/' | '='))
            {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            push(&mut job, &font, &word, if inside_tag { TAG } else { ATTR });
            continue;
        }

        let mut buf = [0u8; 4];
        push(&mut job, &font, c.encode_utf8(&mut buf), BASE);
        i += 1;
    }

    job
}

#[cfg(test)]
mod tests {
    use super::*;

    fn colors(job: &LayoutJob) -> Vec<Color32> {
        job.sections.iter().map(|s| s.format.color).collect()
    }

    #[test]
    fn java_keywords_and_strings_are_coloured() {
        let job = code(
            "public class A { String s = \"hi\"; // note",
            FontId::monospace(13.0),
            JAVA_KEYWORDS,
        );
        let colors = colors(&job);
        assert!(colors.contains(&KEYWORD));
        assert!(colors.contains(&STRING));
        assert!(colors.contains(&COMMENT));
    }

    #[test]
    fn rust_files_are_highlighted_through_the_layout_entry_point() {
        let job = layout(
            "fn main() { let s = \"hi\"; // note",
            "rs",
            FontId::monospace(13.0),
        );
        let colors = colors(&job);
        assert!(colors.contains(&KEYWORD));
        assert!(colors.contains(&STRING));
        assert!(colors.contains(&COMMENT));
    }

    #[test]
    fn xml_tags_and_strings_are_coloured() {
        let job = xml(
            "<string name=\"greeting\">Hello</string>",
            FontId::monospace(13.0),
        );
        let colors = colors(&job);
        assert!(colors.contains(&TAG));
        assert!(colors.contains(&STRING));
    }

    #[test]
    fn unknown_extensions_stay_plain() {
        let job = layout("hello", "txt", FontId::monospace(13.0));
        assert_eq!(colors(&job), vec![BASE]);
    }
}
