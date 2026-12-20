//! Device specification capture for offline bundle selection.
//!
//! `bundletool` targets one device from a small JSON device spec. While a test
//! device is connected, the same properties `bundletool get-device-spec` reads
//! can be captured from `getprop` output; keeping that spec around lets a later
//! offline session select splits without the device being attached again.

/// The device dimensions bundletool targets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceSpec {
    /// API level, e.g. 34.
    pub sdk: u32,
    /// Supported ABIs in the device's own preference order.
    pub abis: Vec<String>,
    /// Screen density in dpi, e.g. 420.
    pub density: u32,
    /// Supported locales, sorted.
    pub locales: Vec<String>,
}

fn empty() -> DeviceSpec {
    DeviceSpec {
        sdk: 0,
        abis: Vec::new(),
        density: 0,
        locales: Vec::new(),
    }
}

/// Capture a spec from `getprop` style `key=value` lines.
///
/// Missing or malformed properties keep the "not captured" defaults (`0` or
/// empty), so a partial dump still produces a usable spec.
/// Split one getprop line: `key=value` or the real-device `[key]: [value]`.
fn property(line: &str) -> Option<(&str, &str)> {
    let line = line.trim();
    if let Some(rest) = line.strip_prefix('[') {
        let close = rest.find("]: [")?;
        let key = &rest[..close];
        let value = &rest[close + 4..];
        let value = value.strip_suffix(']').unwrap_or(value);
        return Some((key, value));
    }
    line.split_once('=').map(|(key, value)| (key.trim(), value))
}

pub fn parse(text: &str) -> DeviceSpec {
    let mut spec = empty();
    let mut locale = None;
    let mut product_locale = None;

    for line in text.lines() {
        let Some((key, value)) = property(line) else {
            continue;
        };
        match key {
            "ro.build.version.sdk" => spec.sdk = value.trim().parse().unwrap_or(0),
            "ro.product.cpu.abilist" => spec.abis = split_list(value),
            // Older devices only publish the single preferred ABI. The full
            // list wins regardless of property order.
            "ro.product.cpu.abi" => {
                if spec.abis.is_empty() {
                    spec.abis = split_list(value);
                }
            }
            "ro.sf.lcd_density" => spec.density = value.trim().parse().unwrap_or(0),
            "persist.sys.locale" => locale = Some(value),
            "ro.product.locale" => product_locale = Some(value),
            _ => {}
        }
    }

    // `persist.sys.locale` is the user's current choice while
    // `ro.product.locale` is only the build default, so the latter is a
    // fallback for devices that never set the former.
    let chosen = locale
        .filter(|value| !value.trim().is_empty())
        .or(product_locale)
        .unwrap_or_default();
    spec.locales = split_list(chosen);
    // Locale order carries no meaning and bundletool treats the list as a set.
    spec.locales.sort();

    spec
}

fn split_list(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        // Trailing commas and unset properties produce empty fields.
        .filter(|item| !item.is_empty())
        .map(str::to_string)
        .collect()
}

/// Serialize the spec as bundletool's one-line device spec JSON.
pub fn to_json(spec: &DeviceSpec) -> String {
    format!(
        "{{\"supportedAbis\":[{}],\"supportedLocales\":[{}],\"screenDensity\":{},\"sdkVersion\":{}}}",
        string_array(&spec.abis),
        string_array(&spec.locales),
        spec.density,
        spec.sdk
    )
}

fn string_array(items: &[String]) -> String {
    items
        .iter()
        .map(|item| format!("\"{}\"", json_escape(item)))
        .collect::<Vec<_>>()
        .join(",")
}

fn json_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            // Control characters must be escaped to stay valid JSON.
            other if other < ' ' => out.push_str(&format!("\\u{:04x}", other as u32)),
            other => out.push(other),
        }
    }
    out
}

/// Read back a spec written by [`to_json`].
///
/// Unknown keys are ignored and a malformed value falls back to its default,
/// matching [`parse`]: an offline selection should degrade, not fail.
pub fn from_json(text: &str) -> DeviceSpec {
    let mut spec = empty();
    if let Some(value) = field(text, "sdkVersion") {
        spec.sdk = leading_u32(value).unwrap_or(0);
    }
    if let Some(value) = field(text, "supportedAbis") {
        spec.abis = string_array_items(value).unwrap_or_default();
    }
    if let Some(value) = field(text, "screenDensity") {
        spec.density = leading_u32(value).unwrap_or(0);
    }
    if let Some(value) = field(text, "supportedLocales") {
        spec.locales = string_array_items(value).unwrap_or_default();
    }
    spec
}

/// The text after `"key":` in a flat JSON object.
fn field<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("\"{key}\"");
    let start = text.find(&needle)? + needle.len();
    let rest = text[start..].trim_start().strip_prefix(':')?;
    Some(rest.trim_start())
}

fn leading_u32(text: &str) -> Option<u32> {
    let digits: String = text
        .chars()
        .take_while(|ch| ch.is_ascii_digit())
        .collect();
    digits.parse().ok()
}

fn string_array_items(text: &str) -> Option<Vec<String>> {
    let mut rest = text.strip_prefix('[')?.trim_start();
    if rest.starts_with(']') {
        return Some(Vec::new());
    }

    let mut items = Vec::new();
    loop {
        let (item, after) = parse_string(rest)?;
        items.push(item);
        rest = after.trim_start();
        if let Some(after) = rest.strip_prefix(',') {
            rest = after.trim_start();
        } else if rest.starts_with(']') {
            return Some(items);
        } else {
            return None;
        }
    }
}

/// Parse one JSON string, returning it and the text after the closing quote.
fn parse_string(text: &str) -> Option<(String, &str)> {
    let body = text.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = body.char_indices();
    while let Some((index, ch)) = chars.next() {
        match ch {
            '"' => return Some((out, &body[index + 1..])),
            '\\' => {
                let (_, escaped) = chars.next()?;
                match escaped {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    '/' => out.push('/'),
                    'b' => out.push('\u{8}'),
                    'f' => out.push('\u{c}'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    'u' => {
                        // Only the escapes json_escape writes are needed, but
                        // reading `\uXXXX` keeps foreign specs loadable.
                        let mut code = 0u32;
                        for _ in 0..4 {
                            let (_, hex) = chars.next()?;
                            code = code * 16 + hex.to_digit(16)?;
                        }
                        out.push(char::from_u32(code)?);
                    }
                    _ => return None,
                }
            }
            other => out.push(other),
        }
    }
    None
}

/// Save report for the UI: `<path>: <n> byte(s) spec`.
///
/// Only the message is produced; the caller owns the write so this works for
/// project files, temp files and in-memory tests alike.
pub fn save(spec: &DeviceSpec, path: &str) -> String {
    format!("{path}: {} byte(s) spec", to_json(spec).len())
}

/// One-line label, e.g. `api 34, arm64-v8a, 420 dpi, en-US`.
pub fn summary(spec: &DeviceSpec) -> String {
    // Only the preferred ABI and locale fit the label; the full lists stay in
    // the spec that gets saved.
    let abi = spec.abis.first().map(String::as_str).unwrap_or("-");
    let locale = spec.locales.first().map(String::as_str).unwrap_or("-");
    format!("api {}, {}, {} dpi, {}", spec.sdk, abi, spec.density, locale)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> DeviceSpec {
        DeviceSpec {
            sdk: 34,
            abis: vec!["arm64-v8a".to_string(), "armeabi-v7a".to_string()],
            density: 420,
            locales: vec!["en-US".to_string()],
        }
    }

    #[test]
    fn parses_every_captured_property() {
        let text = "ro.build.version.sdk=34\n\
                    ro.product.cpu.abilist=arm64-v8a,armeabi-v7a\n\
                    ro.sf.lcd_density=420\n\
                    persist.sys.locale=en-US\n";
        let spec = parse(text);
        assert_eq!(spec.sdk, 34);
        assert_eq!(spec.abis, vec!["arm64-v8a", "armeabi-v7a"]);
        assert_eq!(spec.density, 420);
        assert_eq!(spec.locales, vec!["en-US"]);
    }

    #[test]
    fn missing_properties_keep_the_defaults() {
        let spec = parse("ro.product.model=Pixel\n");
        assert_eq!(spec.sdk, 0);
        assert!(spec.abis.is_empty());
        assert_eq!(spec.density, 0);
        assert!(spec.locales.is_empty());
    }

    #[test]
    fn abi_order_is_the_device_preference_order() {
        let spec = parse("ro.product.cpu.abilist=arm64-v8a,armeabi-v7a,armeabi\n");
        assert_eq!(spec.abis, vec!["arm64-v8a", "armeabi-v7a", "armeabi"]);
    }

    #[test]
    fn locales_are_sorted() {
        let spec = parse("persist.sys.locale=fr-FR,en-US\n");
        assert_eq!(spec.locales, vec!["en-US", "fr-FR"]);
    }

    #[test]
    fn product_locale_is_the_fallback() {
        let spec = parse("ro.product.locale=de-DE\n");
        assert_eq!(spec.locales, vec!["de-DE"]);
    }

    #[test]
    fn writes_the_bundletool_json_shape() {
        let spec = DeviceSpec {
            sdk: 34,
            abis: vec!["arm64-v8a".to_string()],
            density: 420,
            locales: vec!["en-US".to_string()],
        };
        assert_eq!(
            to_json(&spec),
            "{\"supportedAbis\":[\"arm64-v8a\"],\"supportedLocales\":[\"en-US\"],\
             \"screenDensity\":420,\"sdkVersion\":34}"
        );
    }

    #[test]
    fn json_roundtrips() {
        let original = sample();
        assert_eq!(from_json(&to_json(&original)), original);
    }

    #[test]
    fn save_reports_the_path_and_json_size() {
        let spec = sample();
        let expected = format!("device-spec.json: {} byte(s) spec", to_json(&spec).len());
        assert_eq!(save(&spec, "device-spec.json"), expected);
    }

    #[test]
    fn summary_fits_on_one_line() {
        assert_eq!(summary(&sample()), "api 34, arm64-v8a, 420 dpi, en-US");
    }

    #[test]
    fn empty_text_captures_nothing() {
        let spec = parse("");
        assert_eq!(spec.sdk, 0);
        assert!(spec.abis.is_empty());
        assert_eq!(spec.density, 0);
        assert!(spec.locales.is_empty());
    }

    #[test]
    fn single_abi_property_is_a_fallback() {
        // Old devices have no abilist.
        let spec = parse("ro.product.cpu.abi=armeabi-v7a\n");
        assert_eq!(spec.abis, vec!["armeabi-v7a"]);
        // The full list wins even when it is printed later.
        let spec = parse(
            "ro.product.cpu.abi=armeabi-v7a\n\
             ro.product.cpu.abilist=arm64-v8a,armeabi-v7a\n",
        );
        assert_eq!(spec.abis, vec!["arm64-v8a", "armeabi-v7a"]);
        // ... and when it is printed first.
        let spec = parse(
            "ro.product.cpu.abilist=arm64-v8a,armeabi-v7a\n\
             ro.product.cpu.abi=armeabi-v7a\n",
        );
        assert_eq!(spec.abis, vec!["arm64-v8a", "armeabi-v7a"]);
    }
}

#[cfg(test)]
mod device_output_tests {
    use super::*;

    /// A real phone prints `[key]: [value]`, not `key=value`.
    #[test]
    fn parses_real_device_bracket_output() {
        let text = "[ro.build.version.sdk]: [28]\n[ro.sf.lcd_density]: [320]\n[persist.sys.locale]: [en-IN]\n";
        let spec = parse(text);
        assert_eq!(spec.sdk, 28);
        assert_eq!(spec.density, 320);
        assert_eq!(spec.locales, vec!["en-IN"]);
    }
}
