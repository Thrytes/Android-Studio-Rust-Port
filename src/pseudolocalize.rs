//! Pseudolocalized resources for the debug fixture (RS-540).
//!
//! A pseudolocale is a fake translation: the debug build renders accented or
//! right-to-left text so truncation, untranslated strings and hard-coded text
//! show up before any real translation exists. Nothing here is committed as
//! translated resources - callers enable the locales in a debug fixture and
//! format the strings on the fly, so the real `values-*` folders stay untouched.
//!
//! Every transform is char based and never panics. Placeholders Android
//! formats (`%s`, `%d`, `%1$s`, `{0}`) are carried through untouched so a
//! pseudolocalized screen still runs.

/// Middle dot filler used to pad expanded strings.
const FILLER: char = '·';

/// The accented form of one character, case kept.
///
/// The mapping is deliberately small: only letters with an obvious accent are
/// replaced, so a pseudolocalized screen still reads like the original word.
/// `h` and `l` are included because short common words such as "Hello" would
/// otherwise barely change.
fn accent_char(c: char) -> char {
    match c {
        'a' => 'á',
        'e' => 'é',
        'i' => 'í',
        'o' => 'ó',
        'u' => 'ú',
        'c' => 'ç',
        'n' => 'ñ',
        's' => 'š',
        'y' => 'ý',
        'z' => 'ž',
        'h' => 'ĥ',
        'l' => 'ļ',
        'A' => 'Á',
        'E' => 'É',
        'I' => 'Í',
        'O' => 'Ó',
        'U' => 'Ú',
        'C' => 'Ç',
        'N' => 'Ñ',
        'S' => 'Š',
        'Y' => 'Ý',
        'Z' => 'Ž',
        'H' => 'Ĥ',
        'L' => 'Ļ',
        _ => c,
    }
}

/// Byte length and conversion letter of a placeholder token at `start`.
///
/// Recognizes printf style tokens (`%s`, `%d`, `%1$s`) and positional brace
/// tokens (`{0}`). `None` as the conversion letter means a brace token, which
/// has no letter to mangle. `accented` uses this to shield the specifiers
/// Android formats; `placeholder_safe` uses it to audit every token, including
/// the ones accenting would break.
fn placeholder_at(text: &str, start: usize) -> Option<(usize, Option<u8>)> {
    let bytes = text.as_bytes();
    match *bytes.get(start)? {
        b'%' => {
            let mut i = start + 1;
            // Flags, width, precision and positional markers can precede the
            // conversion letter (`%-10.2f`, `%1$s`, `%02d`).
            while bytes.get(i).map_or(false, |b| {
                b.is_ascii_digit() || matches!(b, b'$' | b'.' | b'-' | b'+' | b' ' | b'#' | b',')
            }) {
                i += 1;
            }
            let conversion = *bytes.get(i)?;
            if conversion.is_ascii_alphabetic() {
                Some((i + 1 - start, Some(conversion)))
            } else if conversion == b'%' {
                Some((i + 1 - start, None))
            } else {
                None
            }
        }
        b'{' => {
            let mut i = start + 1;
            while bytes.get(i).map_or(false, |b| b.is_ascii_digit()) {
                i += 1;
            }
            // `{}` and `{name}` are not positional placeholders.
            if i > start + 1 && bytes.get(i) == Some(&b'}') {
                Some((i + 1 - start, None))
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Accent the text and wrap it in brackets, the way `en-XA` renders.
///
/// Placeholders are copied verbatim: accenting the `s` in `%s` would leave a
/// format string Android can no longer fill, which crashes at runtime.
pub fn accented(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    out.push('[');
    let mut i = 0;
    while i < text.len() {
        if let Some((len, conversion)) = placeholder_at(text, i) {
            let promised = matches!(conversion, None | Some(b's') | Some(b'd'));
            if promised {
                out.push_str(&text[i..i + len]);
                i += len;
                continue;
            }
        }
        match text[i..].chars().next() {
            Some(c) => {
                out.push(accent_char(c));
                i += c.len_utf8();
            }
            // `i` is always a char boundary below `len`; this is only a guard.
            None => break,
        }
    }
    out.push(']');
    out
}

/// Wrap `text` in a right-to-left embedding, the way `ar-XB` renders.
///
/// U+202B starts an RTL run and U+202C pops it, so bidirectional layout bugs
/// (mirrored punctuation, wrong alignment) show up without a real Arabic
/// translation.
pub fn bidirectional(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('\u{202B}');
    out.push_str(text);
    out.push('\u{202C}');
    out
}

/// Pad `text` with middle dots up to `factor` times its length.
///
/// The factor is clamped to 1.0..=2.0: translations rarely double a string and
/// a runaway factor would only make labels unreadable. Length counts chars,
/// not bytes, so accented text pads by what the user actually sees.
pub fn expand(text: &str, factor: f32) -> String {
    if text.is_empty() {
        return String::new();
    }
    let factor = factor.clamp(1.0, 2.0);
    let len = text.chars().count();
    // Round the target up, so a fractional factor still produces visible
    // padding instead of silently rounding back to the original length.
    let target = (len as f32 * factor).ceil() as usize;
    let mut out = String::from(text);
    for _ in len..target {
        out.push(FILLER);
    }
    out
}

/// Render `text` for a pseudolocale.
///
/// `en-XA` accents and expands, `ar-XB` embeds RTL marks, and any other locale
/// is returned unchanged. 1.5x expansion is enough to expose layouts that only
/// fit the original English without making every label unreadable.
pub fn pseudo(text: &str, locale: &str) -> String {
    match locale {
        "en-XA" => expand(&accented(text), 1.5),
        "ar-XB" => bidirectional(text),
        _ => text.to_string(),
    }
}

/// Whether every placeholder in `text` survives [`accented`].
///
/// This is the guard for the debug fixture: accenting is only safe when the
/// format tokens still match what the caller passed in. Every token is
/// audited, but `accented` only shields `%s`/`%d` and brace tokens, so a
/// conversion it did mangle (say `%c`) is reported here instead of crashing a
/// formatter later.
pub fn placeholder_safe(text: &str) -> bool {
    let after = accented(text);
    let mut i = 0;
    while i < text.len() {
        if let Some((len, _)) = placeholder_at(text, i) {
            if !after.contains(&text[i..i + len]) {
                return false;
            }
            i += len;
            continue;
        }
        match text[i..].chars().next() {
            Some(c) => i += c.len_utf8(),
            None => break,
        }
    }
    true
}

/// One-line fixture summary, for example `en-XA: [Ĥéļļó] (7 char(s))`.
///
/// The char count includes the wrapping brackets, which is exactly what a
/// layout sees - the cheap way to spot a label that will overflow.
pub fn summary(text: &str) -> String {
    let localized = accented(text);
    format!(
        "en-XA: {} ({} char(s))",
        localized,
        localized.chars().count()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accents_vowels_and_consonants() {
        assert_eq!(accented("aeiou"), "[áéíóú]");
        assert_eq!(accented("cnsyz"), "[çñšýž]");
    }

    #[test]
    fn keeps_case_when_accenting() {
        assert_eq!(accented("AEIOU"), "[ÁÉÍÓÚ]");
        assert_eq!(accented("Hello"), "[Ĥéļļó]");
    }

    #[test]
    fn wraps_in_brackets() {
        assert_eq!(accented("ok"), "[ók]");
        assert!(accented("ok").starts_with('['));
        assert!(accented("ok").ends_with(']'));
    }

    #[test]
    fn bidirectional_adds_embedding_marks() {
        let marked = bidirectional("abc");
        assert_eq!(marked, "\u{202B}abc\u{202C}");
        assert_eq!(marked.chars().next(), Some('\u{202B}'));
        assert_eq!(marked.chars().last(), Some('\u{202C}'));
    }

    #[test]
    fn expand_pads_to_factor() {
        assert_eq!(expand("abc", 2.0), "abc···");
        assert_eq!(expand("abc", 1.5), "abc··");
    }

    #[test]
    fn expand_clamps_and_keeps_empty() {
        assert_eq!(expand("abc", 0.5), "abc");
        assert_eq!(expand("abc", 3.0), "abc···");
        assert_eq!(expand("", 2.0), "");
    }

    #[test]
    fn pseudo_en_xa_accents_and_expands() {
        // "[Ĥí]" is 4 chars; 1.5x rounds up to 6.
        assert_eq!(pseudo("Hi", "en-XA"), "[Ĥí]··");
    }

    #[test]
    fn pseudo_ar_xb_marks_rtl() {
        assert_eq!(pseudo("Hi", "ar-XB"), "\u{202B}Hi\u{202C}");
    }

    #[test]
    fn pseudo_other_locale_is_unchanged() {
        assert_eq!(pseudo("Hi", "de-DE"), "Hi");
    }

    #[test]
    fn keeps_promised_placeholders() {
        assert!(placeholder_safe("Hello %s, %d items, %1$s and {0}"));
    }

    #[test]
    fn reports_placeholders_accenting_would_mangle() {
        // `%c` is not shielded, and `c` is accented to `ç`.
        assert!(!placeholder_safe("char %c"));
    }

    #[test]
    fn placeholder_with_precision_is_audited() {
        // `%.2e` is a real format token whose conversion letter accents, so
        // the audit must see it instead of passing it silently.
        assert!(!placeholder_safe("%.2e"));
        assert!(placeholder_safe("%1$s and %2$d"));
        // A literal percent survives as `%%`.
        assert!(placeholder_safe("100%% sure"));
    }

    #[test]
    fn summary_shows_locale_text_and_char_count() {
        assert_eq!(summary("Hello"), "en-XA: [Ĥéļļó] (7 char(s))");
    }

    #[test]
    fn empty_inputs() {
        assert_eq!(accented(""), "[]");
        assert_eq!(bidirectional(""), "\u{202B}\u{202C}");
        assert_eq!(expand("", 2.0), "");
        assert!(placeholder_safe(""));
        assert_eq!(summary(""), "en-XA: [] (2 char(s))");
    }
}
