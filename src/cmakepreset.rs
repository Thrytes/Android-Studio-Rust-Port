//! CMake configure presets: parse the `CMakePresets.json` subset, resolve
//! inheritance, and report the effective binary directory and cache.
//!
//! Only a handful of JSON fields matter here, so the module carries a tiny
//! reader instead of depending on a serialization crate. Presets are keyed by
//! name; `inherits` forms a chain in which child values win.

use std::collections::{BTreeMap, HashSet};

/// One configure preset with the fields the IDE needs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Preset {
    pub name: String,
    pub inherits: Option<String>,
    pub binary_dir: Option<String>,
    pub cache: Vec<(String, String)>,
}

/// Read configure presets from `CMakePresets.json` text, sorted by name.
///
/// Both a full document (`configurePresets` array) and a bare preset array are
/// accepted. Malformed JSON yields no presets rather than a partial document.
pub fn parse(text: &str) -> Vec<Preset> {
    // A UTF-8 BOM is common in Windows-authored JSON but is not JSON whitespace.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let Some(root) = JsonParser::new(text).document() else {
        return Vec::new();
    };

    let mut presets = Vec::new();
    match &root {
        Json::Object(object) => {
            if let Some(Json::Array(items)) = member(object, "configurePresets") {
                presets.extend(items.iter().filter_map(preset_from_json));
            }
            // Also accept a single preset object for focused fixtures.
            if let Some(preset) = preset_from_json(&root) {
                presets.push(preset);
            }
        }
        Json::Array(items) => presets.extend(items.iter().filter_map(preset_from_json)),
        _ => {}
    }
    presets.sort_by(|left, right| left.name.cmp(&right.name));
    presets
}

/// Resolve `name` and every known ancestor, with child values winning.
///
/// The walk is cycle-safe: malformed inheritance such as `a -> b -> a`
/// terminates after each name has been visited once.
pub fn resolve(presets: &[Preset], name: &str) -> Option<Preset> {
    let mut by_name: BTreeMap<&str, &Preset> = BTreeMap::new();
    for preset in presets {
        // First definition wins so duplicate names stay deterministic.
        by_name.entry(preset.name.as_str()).or_insert(preset);
    }

    let mut current = *by_name.get(name)?;
    let mut resolved = current.clone();
    let mut seen = HashSet::new();
    seen.insert(current.name.as_str());

    // Nearest parent first: a key already present came from a closer child.
    while let Some(parent_name) = current.inherits.as_deref() {
        if !seen.insert(parent_name) {
            break;
        }
        let Some(parent) = by_name.get(parent_name).copied() else {
            break;
        };
        merge_parent(&mut resolved, parent);
        current = parent;
    }
    Some(resolved)
}

/// `binaryDir` with CMake's source-directory placeholder made relative.
pub fn effective_binary_dir(preset: &Preset) -> Option<String> {
    preset
        .binary_dir
        .as_ref()
        .map(|directory| directory.replace("${sourceDir}", "."))
}

/// Cache variables in stable key order.
pub fn effective_cache(preset: &Preset) -> Vec<(String, String)> {
    let mut cache = preset.cache.clone();
    cache.sort_by(|left, right| left.0.cmp(&right.0));
    cache
}

/// Command line that configures with `preset`.
pub fn command(preset: &str) -> String {
    format!("cmake --preset {preset}")
}

/// One-line description, e.g. `dev: binary ./build/dev, 2 cache variable(s)`.
pub fn summary(preset: &Preset) -> String {
    let binary = effective_binary_dir(preset).unwrap_or_else(|| "(none)".to_string());
    format!(
        "{}: binary {}, {} cache variable(s)",
        preset.name,
        binary,
        effective_cache(preset).len()
    )
}

/// Copy a parent's missing fields into an already-resolved child.
fn merge_parent(child: &mut Preset, parent: &Preset) {
    if child.binary_dir.is_none() {
        child.binary_dir = parent.binary_dir.clone();
    }
    // Only absent keys are added, so the nearest declaration keeps its value.
    for (key, value) in &parent.cache {
        if !child.cache.iter().any(|(existing, _)| existing == key) {
            child.cache.push((key.clone(), value.clone()));
        }
    }
}

fn preset_from_json(value: &Json) -> Option<Preset> {
    let Json::Object(object) = value else {
        return None;
    };
    let name = member(object, "name")?.as_str()?.to_string();
    let inherits = member(object, "inherits")
        .and_then(Json::as_str)
        .map(str::to_string);
    let binary_dir = member(object, "binaryDir")
        .and_then(Json::as_str)
        .map(str::to_string);

    let mut cache = Vec::new();
    if let Some(Json::Object(variables)) = member(object, "cacheVariables") {
        for (key, value) in variables {
            if let Some(value) = cache_value(value) {
                cache.push((key.clone(), value));
            }
        }
    }

    Some(Preset {
        name,
        inherits,
        binary_dir,
        cache,
    })
}

/// A cache value is normally a string; CMake also allows `{ "value": ... }`.
fn cache_value(value: &Json) -> Option<String> {
    match value {
        Json::String(text) => Some(text.clone()),
        Json::Object(object) => member(object, "value")
            .and_then(Json::as_str)
            .map(str::to_string),
        _ => None,
    }
}

/// Last member named `key`; JSON duplicate keys conventionally keep the last.
fn member<'a>(object: &'a [(String, Json)], key: &str) -> Option<&'a Json> {
    object
        .iter()
        .rev()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value)
}

#[derive(Debug)]
enum Json {
    Null,
    Bool,
    Number,
    String(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    fn as_str(&self) -> Option<&str> {
        match self {
            Json::String(text) => Some(text),
            _ => None,
        }
    }
}

/// Minimal JSON reader: values, arrays, objects and escaped strings.
struct JsonParser<'a> {
    text: &'a str,
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn new(text: &'a str) -> Self {
        Self { text, pos: 0 }
    }

    fn document(mut self) -> Option<Json> {
        self.skip_whitespace();
        let value = self.value()?;
        self.skip_whitespace();
        (self.pos == self.text.len()).then_some(value)
    }

    fn peek(&self) -> Option<char> {
        self.text[self.pos..].chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += ch.len_utf8();
        Some(ch)
    }

    fn expect(&mut self, expected: char) -> Option<()> {
        (self.bump()? == expected).then_some(())
    }

    fn skip_whitespace(&mut self) {
        loop {
            while matches!(self.peek(), Some(ch) if ch.is_whitespace()) {
                self.bump();
            }
            // CMake's JSON reader tolerates comments in preset files.
            if self.text[self.pos..].starts_with("//") {
                while let Some(ch) = self.bump() {
                    if ch == '\n' {
                        break;
                    }
                }
                continue;
            }
            if self.text[self.pos..].starts_with("/*") {
                self.pos += 2;
                match self.text[self.pos..].find("*/") {
                    Some(end) => self.pos += end + 2,
                    None => self.pos = self.text.len(),
                }
                continue;
            }
            break;
        }
    }

    fn value(&mut self) -> Option<Json> {
        self.skip_whitespace();
        match self.peek()? {
            '{' => self.object(),
            '[' => self.array(),
            '"' => self.string().map(Json::String),
            't' => {
                self.literal("true")?;
                Some(Json::Bool)
            }
            'f' => {
                self.literal("false")?;
                Some(Json::Bool)
            }
            'n' => {
                self.literal("null")?;
                Some(Json::Null)
            }
            '-' | '0'..='9' => self.number(),
            _ => None,
        }
    }

    fn literal(&mut self, literal: &str) -> Option<()> {
        if self.text[self.pos..].starts_with(literal) {
            self.pos += literal.len();
            Some(())
        } else {
            None
        }
    }

    fn object(&mut self) -> Option<Json> {
        self.expect('{')?;
        let mut members = Vec::new();
        self.skip_whitespace();
        if self.peek() == Some('}') {
            self.bump();
            return Some(Json::Object(members));
        }
        loop {
            self.skip_whitespace();
            let key = self.string()?;
            self.skip_whitespace();
            self.expect(':')?;
            let value = self.value()?;
            members.push((key, value));
            self.skip_whitespace();
            match self.bump()? {
                ',' => continue,
                '}' => return Some(Json::Object(members)),
                _ => return None,
            }
        }
    }

    fn array(&mut self) -> Option<Json> {
        self.expect('[')?;
        let mut items = Vec::new();
        self.skip_whitespace();
        if self.peek() == Some(']') {
            self.bump();
            return Some(Json::Array(items));
        }
        loop {
            items.push(self.value()?);
            self.skip_whitespace();
            match self.bump()? {
                ',' => continue,
                ']' => return Some(Json::Array(items)),
                _ => return None,
            }
        }
    }

    fn number(&mut self) -> Option<Json> {
        let start = self.pos;
        // The preset subset never reads numbers, so consume the JSON alphabet
        // without building a numeric value.
        while matches!(
            self.peek(),
            Some('-' | '+' | '.' | 'e' | 'E' | '0'..='9')
        ) {
            self.bump();
        }
        (self.pos > start).then_some(Json::Number)
    }

    fn string(&mut self) -> Option<String> {
        self.expect('"')?;
        let mut out = String::new();
        loop {
            match self.bump()? {
                '"' => return Some(out),
                '\\' => match self.bump()? {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    '/' => out.push('/'),
                    'b' => out.push('\u{0008}'),
                    'f' => out.push('\u{000C}'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    'u' => out.push(self.unicode_escape()?),
                    _ => return None,
                },
                ch if ch < '\u{20}' => return None,
                ch => out.push(ch),
            }
        }
    }

    fn unicode_escape(&mut self) -> Option<char> {
        let first = self.hex4()?;
        if (0xD800..=0xDBFF).contains(&first) {
            // Surrogate pair: the low half must follow as another \u escape.
            if !self.text[self.pos..].starts_with("\\u") {
                return None;
            }
            self.pos += 2;
            let second = self.hex4()?;
            if !(0xDC00..=0xDFFF).contains(&second) {
                return None;
            }
            let scalar = 0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00);
            char::from_u32(scalar)
        } else if (0xDC00..=0xDFFF).contains(&first) {
            None
        } else {
            char::from_u32(first)
        }
    }

    fn hex4(&mut self) -> Option<u32> {
        let mut value = 0;
        for _ in 0..4 {
            value = value * 16 + self.bump()?.to_digit(16)?;
        }
        Some(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(key: &str, value: &str) -> (String, String) {
        (key.to_string(), value.to_string())
    }

    fn preset(
        name: &str,
        inherits: Option<&str>,
        binary_dir: Option<&str>,
        cache: &[(&str, &str)],
    ) -> Preset {
        Preset {
            name: name.to_string(),
            inherits: inherits.map(str::to_string),
            binary_dir: binary_dir.map(str::to_string),
            cache: cache
                .iter()
                .map(|(key, value)| pair(key, value))
                .collect(),
        }
    }

    #[test]
    fn parse_two_sorted() {
        let presets = parse(
            r#"{
                "version": 6,
                "configurePresets": [
                    { "name": "dev", "binaryDir": "${sourceDir}/build/dev" },
                    { "name": "base", "binaryDir": "${sourceDir}/build" }
                ]
            }"#,
        );
        assert_eq!(
            presets.iter().map(|item| item.name.as_str()).collect::<Vec<_>>(),
            ["base", "dev"]
        );
    }

    #[test]
    fn parse_cache_variables() {
        let presets = parse(
            r#"{"configurePresets":[
                {"name":"dev","cacheVariables":{"B":"2","A":"1"}}
            ]}"#,
        );
        assert_eq!(presets[0].cache, [pair("B", "2"), pair("A", "1")]);
    }

    #[test]
    fn inherits_parsed() {
        let presets = parse(
            r#"{"configurePresets":[{"name":"dev","inherits":"base"}]}"#,
        );
        assert_eq!(presets[0].inherits.as_deref(), Some("base"));
    }

    #[test]
    fn resolve_merges_parent() {
        let presets = [
            preset("base", None, Some("${sourceDir}/build"), &[("A", "1")]),
            preset("dev", Some("base"), None, &[("B", "2")]),
        ];
        let dev = resolve(&presets, "dev").expect("dev resolves");
        assert_eq!(dev.binary_dir.as_deref(), Some("${sourceDir}/build"));
        assert_eq!(
            effective_cache(&dev),
            [pair("A", "1"), pair("B", "2")]
        );
    }

    #[test]
    fn resolve_child_wins() {
        let presets = [
            preset(
                "base",
                None,
                Some("${sourceDir}/build"),
                &[("A", "1"), ("B", "2")],
            ),
            preset(
                "dev",
                Some("base"),
                Some("${sourceDir}/build/dev"),
                &[("B", "3")],
            ),
        ];
        let dev = resolve(&presets, "dev").expect("dev resolves");
        assert_eq!(dev.binary_dir.as_deref(), Some("${sourceDir}/build/dev"));
        assert_eq!(
            effective_cache(&dev),
            [pair("A", "1"), pair("B", "3")]
        );
    }

    #[test]
    fn resolve_cycle_safe() {
        let presets = [
            preset("a", Some("b"), None, &[("A", "1")]),
            preset("b", Some("a"), None, &[("B", "2")]),
        ];
        let a = resolve(&presets, "a").expect("cycle still resolves");
        assert_eq!(effective_cache(&a), [pair("A", "1"), pair("B", "2")]);
    }

    #[test]
    fn effective_binary_dir_substitution() {
        let dev = preset("dev", None, Some("${sourceDir}/build/dev"), &[]);
        assert_eq!(
            effective_binary_dir(&dev),
            Some("./build/dev".to_string())
        );
        assert_eq!(effective_binary_dir(&Preset::default()), None);
    }

    #[test]
    fn effective_cache_sorted() {
        let dev = preset("dev", None, None, &[("B", "2"), ("A", "1")]);
        assert_eq!(
            effective_cache(&dev),
            [pair("A", "1"), pair("B", "2")]
        );
    }

    #[test]
    fn command_line() {
        assert_eq!(command("dev"), "cmake --preset dev");
    }

    #[test]
    fn summary_line() {
        let dev = preset(
            "dev",
            None,
            Some("${sourceDir}/build/dev"),
            &[("B", "2"), ("A", "1")],
        );
        assert_eq!(
            summary(&dev),
            "dev: binary ./build/dev, 2 cache variable(s)"
        );
    }

    #[test]
    fn empty_text_has_no_presets() {
        assert!(parse("").is_empty());
        assert!(parse("   ").is_empty());
    }
}
