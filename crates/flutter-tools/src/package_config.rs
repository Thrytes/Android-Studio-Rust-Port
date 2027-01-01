//! Pure-`std` parser and writer for `.dart_tool/package_config.json` (version 2).

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

/// Error returned when parsing or resolving a `package_config.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageConfigError {
    pub message: String,
}

impl PackageConfigError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for PackageConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "package_config.json error: {}", self.message)
    }
}

impl std::error::Error for PackageConfigError {}

/// Single package entry in `.dart_tool/package_config.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageConfigEntry {
    pub name: String,
    pub root_uri: String,
    pub package_uri: String,
    pub language_version: Option<String>,
}

impl PackageConfigEntry {
    /// Resolves `root_uri` relative to `config_dir` (normally `<project>/.dart_tool`).
    pub fn resolve_root_path(&self, config_dir: &Path) -> Result<PathBuf, PackageConfigError> {
        uri_to_path(&self.root_uri, config_dir)
    }

    /// Resolves the package's library directory (`root_uri` joined with `package_uri`).
    pub fn resolve_package_path(&self, config_dir: &Path) -> Result<PathBuf, PackageConfigError> {
        let root = self.resolve_root_path(config_dir)?;
        let rel = self.package_uri.trim_start_matches("./");
        if rel.is_empty() || rel == "." {
            Ok(root)
        } else {
            Ok(root.join(rel))
        }
    }
}

/// Representation of a Dart `.dart_tool/package_config.json` (version 2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageConfig {
    pub config_version: u32,
    pub packages: Vec<PackageConfigEntry>,
    pub generated: Option<String>,
    pub generator: Option<String>,
    pub generator_version: Option<String>,
    pub pub_cache: Option<String>,
}

impl PackageConfig {
    /// Creates a new version-2 package config with the given entries.
    pub fn new(packages: Vec<PackageConfigEntry>) -> Self {
        Self {
            config_version: 2,
            packages,
            generated: None,
            generator: None,
            generator_version: None,
            pub_cache: None,
        }
    }

    /// Reads and parses `.dart_tool/package_config.json` from disk.
    pub fn from_file(path: &Path) -> Result<Self, PackageConfigError> {
        let content = std::fs::read_to_string(path).map_err(|e| {
            PackageConfigError::new(format!("failed to read '{}': {e}", path.display()))
        })?;
        parse_package_config(&content)
    }

    /// Serializes this package config as pretty-printed JSON.
    pub fn to_json(&self) -> String {
        let mut out = String::new();
        out.push_str("{\n");
        out.push_str(&format!("  \"configVersion\": {},\n", self.config_version));
        out.push_str("  \"packages\": [");
        if !self.packages.is_empty() {
            out.push('\n');
            for (i, pkg) in self.packages.iter().enumerate() {
                out.push_str("    {\n");
                out.push_str(&format!("      \"name\": {},\n", json_string(&pkg.name)));
                out.push_str(&format!(
                    "      \"rootUri\": {},\n",
                    json_string(&pkg.root_uri)
                ));
                if let Some(lv) = &pkg.language_version {
                    out.push_str(&format!(
                        "      \"packageUri\": {},\n",
                        json_string(&pkg.package_uri)
                    ));
                    out.push_str(&format!(
                        "      \"languageVersion\": {}\n",
                        json_string(lv)
                    ));
                } else {
                    out.push_str(&format!(
                        "      \"packageUri\": {}\n",
                        json_string(&pkg.package_uri)
                    ));
                }
                out.push_str("    }");
                if i + 1 < self.packages.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            out.push_str("  ");
        }
        out.push(']');

        if let Some(gen) = &self.generated {
            out.push_str(&format!(",\n  \"generated\": {}", json_string(gen)));
        }
        if let Some(gen) = &self.generator {
            out.push_str(&format!(",\n  \"generator\": {}", json_string(gen)));
        }
        if let Some(gv) = &self.generator_version {
            out.push_str(&format!(",\n  \"generatorVersion\": {}", json_string(gv)));
        }
        if let Some(pc) = &self.pub_cache {
            out.push_str(&format!(",\n  \"pubCache\": {}", json_string(pc)));
        }

        out.push_str("\n}\n");
        out
    }

    /// Writes this package config to disk (creating parent directories if needed).
    pub fn write_to_file(&self, path: &Path) -> Result<(), PackageConfigError> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|e| {
                    PackageConfigError::new(format!(
                        "failed to create directory '{}': {e}",
                        parent.display()
                    ))
                })?;
            }
        }
        std::fs::write(path, self.to_json()).map_err(|e| {
            PackageConfigError::new(format!("failed to write '{}': {e}", path.display()))
        })
    }

    /// Looks up a package entry by name.
    pub fn find(&self, name: &str) -> Option<&PackageConfigEntry> {
        self.packages.iter().find(|p| p.name == name)
    }
}

/// Parses a `package_config.json` (version 2) document string.
pub fn parse_package_config(input: &str) -> Result<PackageConfig, PackageConfigError> {
    let mut parser = JsonParser::new(input);
    let root = parser.parse_value()?;
    parser.skip_ws();
    if !parser.is_eof() {
        return Err(PackageConfigError::new("trailing characters after JSON root"));
    }

    let JsonValue::Object(map) = root else {
        return Err(PackageConfigError::new("root JSON value must be an object"));
    };

    let config_version = match map.get("configVersion") {
        Some(JsonValue::Number(n)) => {
            let v = *n as i64;
            if v != 2 {
                return Err(PackageConfigError::new(format!(
                    "unsupported configVersion {v}; expected 2"
                )));
            }
            v as u32
        }
        _ => {
            return Err(PackageConfigError::new(
                "missing or invalid numeric 'configVersion'",
            ))
        }
    };

    let raw_packages = match map.get("packages") {
        Some(JsonValue::Array(arr)) => arr,
        _ => {
            return Err(PackageConfigError::new(
                "missing or invalid 'packages' array",
            ))
        }
    };

    let mut packages = Vec::with_capacity(raw_packages.len());
    for (i, item) in raw_packages.iter().enumerate() {
        let JsonValue::Object(pm) = item else {
            return Err(PackageConfigError::new(format!(
                "packages[{i}] must be a JSON object"
            )));
        };
        let name = expect_string(pm, "name", i)?;
        let root_uri = expect_string(pm, "rootUri", i)?;
        let package_uri = pm
            .get("packageUri")
            .and_then(JsonValue::as_str)
            .unwrap_or("")
            .to_string();
        let language_version = match pm.get("languageVersion") {
            Some(JsonValue::String(s)) => Some(s.clone()),
            Some(JsonValue::Null) | None => None,
            Some(_) => {
                return Err(PackageConfigError::new(format!(
                    "packages[{i}].languageVersion must be a string"
                )))
            }
        };
        packages.push(PackageConfigEntry {
            name,
            root_uri,
            package_uri,
            language_version,
        });
    }

    Ok(PackageConfig {
        config_version,
        packages,
        generated: get_opt_string(&map, "generated"),
        generator: get_opt_string(&map, "generator"),
        generator_version: get_opt_string(&map, "generatorVersion"),
        pub_cache: get_opt_string(&map, "pubCache"),
    })
}

fn expect_string(
    map: &BTreeMap<String, JsonValue>,
    key: &str,
    idx: usize,
) -> Result<String, PackageConfigError> {
    map.get(key)
        .and_then(JsonValue::as_str)
        .map(ToOwned::to_owned)
        .ok_or_else(|| {
            PackageConfigError::new(format!("packages[{idx}] missing string field '{key}'"))
        })
}

fn get_opt_string(map: &BTreeMap<String, JsonValue>, key: &str) -> Option<String> {
    map.get(key).and_then(JsonValue::as_str).map(ToOwned::to_owned)
}

/// Converts a `file:///` URI (Windows or POSIX) or relative URI into a local [`PathBuf`].
pub fn uri_to_path(uri: &str, base_dir: &Path) -> Result<PathBuf, PackageConfigError> {
    if let Some(rest) = uri.strip_prefix("file://") {
        let path_part = if let Some(after_local) = rest.strip_prefix("localhost/") {
            format!("/{after_local}")
        } else {
            rest.to_string()
        };
        let decoded = percent_decode(&path_part)?;
        // Windows drive URI: file:///C:/foo/bar -> decoded is "/C:/foo/bar"
        let bytes = decoded.as_bytes();
        if bytes.len() >= 3
            && bytes[0] == b'/'
            && bytes[1].is_ascii_alphabetic()
            && bytes[2] == b':'
        {
            return Ok(PathBuf::from(&decoded[1..]));
        }
        return Ok(PathBuf::from(decoded));
    }

    if uri.contains("://") {
        return Err(PackageConfigError::new(format!(
            "unsupported URI scheme in '{uri}'"
        )));
    }

    let decoded = percent_decode(uri)?;
    let rel = decoded.strip_suffix('/').unwrap_or(&decoded);
    if rel.is_empty() {
        Ok(base_dir.to_path_buf())
    } else {
        Ok(base_dir.join(rel))
    }
}

/// Converts a filesystem path into a `file:///` URI string.
pub fn path_to_file_uri(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    let normalized = if raw.len() >= 2 && raw.as_bytes()[0].is_ascii_alphabetic() && raw.as_bytes()[1] == b':' {
        format!("/{raw}")
    } else if raw.starts_with('/') {
        raw
    } else {
        format!("/{raw}")
    };
    let mut out = String::from("file://");
    for b in normalized.bytes() {
        let keep = b.is_ascii_alphanumeric()
            || matches!(b, b'-' | b'_' | b'.' | b'~' | b'/' | b':');
        if keep {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn percent_decode(s: &str) -> Result<String, PackageConfigError> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return Err(PackageConfigError::new(format!(
                    "truncated percent escape in URI '{s}'"
                )));
            }
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).map_err(|_| {
                PackageConfigError::new(format!("invalid percent escape in URI '{s}'"))
            })?;
            let val = u8::from_str_radix(hex, 16).map_err(|_| {
                PackageConfigError::new(format!("invalid hex escape '%{hex}' in URI '{s}'"))
            })?;
            out.push(val);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out)
        .map_err(|_| PackageConfigError::new(format!("non-UTF-8 percent-decoded URI '{s}'")))
}

fn json_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[derive(Debug, Clone)]
enum JsonValue {
    Null,
    Bool,
    Number(f64),
    String(String),
    Array(Vec<JsonValue>),
    Object(BTreeMap<String, JsonValue>),
}

impl JsonValue {
    fn as_str(&self) -> Option<&str> {
        match self {
            JsonValue::String(s) => Some(s.as_str()),
            _ => None,
        }
    }
}

struct JsonParser<'a> {
    src: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            src: input.as_bytes(),
            pos: 0,
        }
    }

    fn is_eof(&self) -> bool {
        self.pos >= self.src.len()
    }

    fn peek(&self) -> Option<u8> {
        self.src.get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while let Some(b) = self.peek() {
            if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn parse_value(&mut self) -> Result<JsonValue, PackageConfigError> {
        self.skip_ws();
        let Some(b) = self.peek() else {
            return Err(PackageConfigError::new("unexpected end of JSON input"));
        };
        match b {
            b'{' => self.parse_object(),
            b'[' => self.parse_array(),
            b'"' => self.parse_string().map(JsonValue::String),
            b't' => self.expect_literal(b"true", JsonValue::Bool),
            b'f' => self.expect_literal(b"false", JsonValue::Bool),
            b'n' => self.expect_literal(b"null", JsonValue::Null),
            b'-' | b'0'..=b'9' => self.parse_number(),
            other => Err(PackageConfigError::new(format!(
                "unexpected character '{}' at byte {}",
                other as char, self.pos
            ))),
        }
    }

    fn expect_literal(
        &mut self,
        lit: &[u8],
        val: JsonValue,
    ) -> Result<JsonValue, PackageConfigError> {
        if self.src[self.pos..].starts_with(lit) {
            self.pos += lit.len();
            Ok(val)
        } else {
            Err(PackageConfigError::new(format!(
                "invalid literal at byte {}",
                self.pos
            )))
        }
    }

    fn parse_object(&mut self) -> Result<JsonValue, PackageConfigError> {
        self.pos += 1; // '{'
        let mut map = BTreeMap::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(JsonValue::Object(map));
        }
        loop {
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return Err(PackageConfigError::new(format!(
                    "expected string key in object at byte {}",
                    self.pos
                )));
            }
            let key = self.parse_string()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err(PackageConfigError::new(format!(
                    "expected ':' after key '{key}' at byte {}",
                    self.pos
                )));
            }
            self.pos += 1;
            let value = self.parse_value()?;
            map.insert(key, value);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    break;
                }
                _ => {
                    return Err(PackageConfigError::new(format!(
                        "expected ',' or '}}' in object at byte {}",
                        self.pos
                    )))
                }
            }
        }
        Ok(JsonValue::Object(map))
    }

    fn parse_array(&mut self) -> Result<JsonValue, PackageConfigError> {
        self.pos += 1; // '['
        let mut arr = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(JsonValue::Array(arr));
        }
        loop {
            let value = self.parse_value()?;
            arr.push(value);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    break;
                }
                _ => {
                    return Err(PackageConfigError::new(format!(
                        "expected ',' or ']' in array at byte {}",
                        self.pos
                    )))
                }
            }
        }
        Ok(JsonValue::Array(arr))
    }

    fn parse_string(&mut self) -> Result<String, PackageConfigError> {
        self.pos += 1; // opening '"'
        let mut out = String::new();
        while self.pos < self.src.len() {
            let ch = self.next_utf8_char()?;
            match ch {
                '"' => return Ok(out),
                '\\' => {
                    let esc = self.next_byte()?;
                    match esc {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{08}'),
                        b'f' => out.push('\u{0C}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let code = self.parse_hex4()?;
                            if (0xD800..=0xDBFF).contains(&code) {
                                // Expect surrogate pair
                                if self.src[self.pos..].starts_with(b"\\u") {
                                    self.pos += 2;
                                    let low = self.parse_hex4()?;
                                    if !(0xDC00..=0xDFFF).contains(&low) {
                                        return Err(PackageConfigError::new(
                                            "invalid low surrogate in JSON string",
                                        ));
                                    }
                                    let combined = 0x10000
                                        + (((code - 0xD800) as u32) << 10)
                                        + ((low - 0xDC00) as u32);
                                    let c = char::from_u32(combined).ok_or_else(|| {
                                        PackageConfigError::new("invalid unicode scalar")
                                    })?;
                                    out.push(c);
                                } else {
                                    return Err(PackageConfigError::new(
                                        "unpaired high surrogate in JSON string",
                                    ));
                                }
                            } else {
                                let c = char::from_u32(code as u32).ok_or_else(|| {
                                    PackageConfigError::new("invalid unicode escape in JSON string")
                                })?;
                                out.push(c);
                            }
                        }
                        _ => {
                            return Err(PackageConfigError::new(format!(
                                "invalid escape sequence '\\{}'",
                                esc as char
                            )))
                        }
                    }
                }
                c => out.push(c),
            }
        }
        Err(PackageConfigError::new("unterminated JSON string"))
    }

    fn next_byte(&mut self) -> Result<u8, PackageConfigError> {
        let b = *self
            .src
            .get(self.pos)
            .ok_or_else(|| PackageConfigError::new("unexpected EOF"))?;
        self.pos += 1;
        Ok(b)
    }

    fn next_utf8_char(&mut self) -> Result<char, PackageConfigError> {
        let rest = std::str::from_utf8(&self.src[self.pos..])
            .map_err(|_| PackageConfigError::new("invalid UTF-8 in JSON input"))?;
        let ch = rest
            .chars()
            .next()
            .ok_or_else(|| PackageConfigError::new("unexpected EOF"))?;
        self.pos += ch.len_utf8();
        Ok(ch)
    }

    fn parse_hex4(&mut self) -> Result<u16, PackageConfigError> {
        if self.pos + 4 > self.src.len() {
            return Err(PackageConfigError::new("truncated \\uXXXX escape"));
        }
        let s = std::str::from_utf8(&self.src[self.pos..self.pos + 4])
            .map_err(|_| PackageConfigError::new("invalid \\uXXXX escape"))?;
        self.pos += 4;
        u16::from_str_radix(s, 16)
            .map_err(|_| PackageConfigError::new(format!("invalid hex escape '\\u{s}'")))
    }

    fn parse_number(&mut self) -> Result<JsonValue, PackageConfigError> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        while let Some(b) = self.peek() {
            if b.is_ascii_digit() {
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            while let Some(b) = self.peek() {
                if b.is_ascii_digit() {
                    self.pos += 1;
                } else {
                    break;
                }
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            while let Some(b) = self.peek() {
                if b.is_ascii_digit() {
                    self.pos += 1;
                } else {
                    break;
                }
            }
        }
        let s = std::str::from_utf8(&self.src[start..self.pos])
            .map_err(|_| PackageConfigError::new("invalid UTF-8 in number"))?;
        let n = s
            .parse::<f64>()
            .map_err(|_| PackageConfigError::new(format!("invalid JSON number '{s}'")))?;
        Ok(JsonValue::Number(n))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_package_config_v2() {
        let mut cfg = PackageConfig::new(vec![
            PackageConfigEntry {
                name: "my_app".into(),
                root_uri: "../".into(),
                package_uri: "lib/".into(),
                language_version: Some("3.2".into()),
            },
            PackageConfigEntry {
                name: "http".into(),
                root_uri: "file:///C:/Users/Dev%20User/AppData/Local/Pub/Cache/hosted/pub.dev/http-1.2.1".into(),
                package_uri: "lib/".into(),
                language_version: Some("3.3".into()),
            },
            PackageConfigEntry {
                name: "special".into(),
                root_uri: "file:///home/dev/pkg\"quoted".into(),
                package_uri: "lib/".into(),
                language_version: None,
            },
        ]);
        cfg.generated = Some("2026-01-01T00:00:00Z".into());
        cfg.generator = Some("pub".into());
        cfg.generator_version = Some("3.3.0".into());

        let json = cfg.to_json();
        let reparsed = parse_package_config(&json).unwrap();
        assert_eq!(reparsed, cfg);
        assert_eq!(reparsed.find("my_app").unwrap().package_uri, "lib/");
    }

    #[test]
    fn converts_windows_posix_and_relative_uris() {
        let config_dir = Path::new("G:/proj/.dart_tool");

        let win = uri_to_path("file:///C:/My%20SDK/flutter", config_dir).unwrap();
        assert_eq!(win, PathBuf::from("C:/My SDK/flutter"));

        let posix = uri_to_path("file:///home/user/pkg%20one", config_dir).unwrap();
        assert_eq!(posix, PathBuf::from("/home/user/pkg one"));

        let rel = uri_to_path("../packages/core", config_dir).unwrap();
        assert_eq!(rel, config_dir.join("../packages/core"));

        assert_eq!(
            path_to_file_uri(Path::new("C:\\My Dir\\pkg")),
            "file:///C:/My%20Dir/pkg"
        );
    }

    #[test]
    fn rejects_wrong_config_version() {
        let json = r#"{ "configVersion": 1, "packages": [] }"#;
        assert!(parse_package_config(json).is_err());
    }
}
