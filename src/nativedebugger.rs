//! Debugger type selection for Android run configurations (catalog RS-356).
//!
//! An Android app can be debugged on two sides at once: the managed side
//! (Java/Kotlin, driven over JDWP) and the native side (C/C++, driven by
//! LLDB). The "Debugger type" dropdown decides which of the two a run
//! configuration attaches, and a second setting picks the native engine.
//!
//! # Format
//!
//! Both settings live in the run configuration's XML as `<option>` entries:
//!
//! ```xml
//! <option name="DEBUGGER_TYPE" value="Auto" />
//! <option name="NATIVE_DEBUGGER_TYPE" value="LLDB" />
//! ```
//!
//! * `DEBUGGER_TYPE` accepts `Auto`, `Java`, `Native` and `Dual`.
//!   `Auto` means "attach the native debugger when the module has native
//!   code, the Java debugger otherwise"; `Dual` attaches both.
//! * `NATIVE_DEBUGGER_TYPE` accepts `Auto`, `LLDB` and `GDB`. `Auto` picks
//!   LLDB, the engine shipped with every supported NDK. `GDB` still parses
//!   so old configurations keep loading, but the NDK no longer ships it.
//!
//! The parser is deliberately lenient about the XML around the options:
//! attribute order, single or double quotes, unquoted values, any
//! whitespace, XML comments and the five predefined entities (plus numeric
//! character references) are all handled. Malformed markup is skipped,
//! never fatal - a run configuration is user-editable text and must not
//! bring the IDE down.
//!
//! Only the standard library is used, so the module compiles standalone.

/// Option name that stores the [`DebuggerType`].
pub const DEBUGGER_TYPE_OPTION: &str = "DEBUGGER_TYPE";

/// Option name that stores the [`NativeEngine`].
pub const NATIVE_DEBUGGER_TYPE_OPTION: &str = "NATIVE_DEBUGGER_TYPE";

/// Which debuggers a run configuration attaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DebuggerType {
    /// Decide from the module: native when it has native code, Java otherwise.
    Auto,
    /// Managed side only (JDWP).
    Java,
    /// Native side only (LLDB).
    Native,
    /// Both sides at once, so a JNI stop can be followed across the boundary.
    Dual,
}

impl DebuggerType {
    /// Every value, in the order the dropdown shows them.
    pub const ALL: [DebuggerType; 4] = [
        DebuggerType::Auto,
        DebuggerType::Java,
        DebuggerType::Native,
        DebuggerType::Dual,
    ];

    /// Parse a setting value.
    ///
    /// Matching is case-insensitive and punctuation-tolerant, so the stored
    /// value (`"Native"`), the display label (`"Native only"`) and informal
    /// spellings (`"c++"`, `"hybrid"`, `"java + native"`) all work.
    pub fn from_setting(text: &str) -> Result<Self, DebuggerTypeError> {
        match normalize(text).as_str() {
            "auto" => Ok(DebuggerType::Auto),
            "java" | "java only" | "jvm" | "java debugger" => Ok(DebuggerType::Java),
            "native" | "native only" | "native debugger" | "cpp" | "c" | "c++" => {
                Ok(DebuggerType::Native)
            }
            "dual" | "hybrid" | "both" | "java + native" | "java+native"
            | "java and native" | "dual java + native" => Ok(DebuggerType::Dual),
            _ => Err(DebuggerTypeError {
                setting: "debugger type",
                value: text.to_string(),
            }),
        }
    }

    /// Canonical value written back to the run configuration.
    pub fn setting(self) -> &'static str {
        match self {
            DebuggerType::Auto => "Auto",
            DebuggerType::Java => "Java",
            DebuggerType::Native => "Native",
            DebuggerType::Dual => "Dual",
        }
    }

    /// Human-readable label for the dropdown.
    pub fn label(self) -> &'static str {
        match self {
            DebuggerType::Auto => "Auto",
            DebuggerType::Java => "Java only",
            DebuggerType::Native => "Native only",
            DebuggerType::Dual => "Dual (Java + Native)",
        }
    }

    /// Resolve [`DebuggerType::Auto`] against the module's native code.
    ///
    /// `Auto` becomes [`DebuggerType::Dual`] when native code is present (the
    /// native session needs the Java session to cross JNI) and
    /// [`DebuggerType::Java`] otherwise. Every other value is returned as is.
    pub fn resolve(self, has_native_code: bool) -> DebuggerType {
        match self {
            DebuggerType::Auto if has_native_code => DebuggerType::Dual,
            DebuggerType::Auto => DebuggerType::Java,
            other => other,
        }
    }

    /// Whether the Java debugger attaches once `Auto` is resolved.
    pub fn attaches_java(self, has_native_code: bool) -> bool {
        matches!(
            self.resolve(has_native_code),
            DebuggerType::Java | DebuggerType::Dual
        )
    }

    /// Whether the native debugger attaches once `Auto` is resolved.
    pub fn attaches_native(self, has_native_code: bool) -> bool {
        matches!(
            self.resolve(has_native_code),
            DebuggerType::Native | DebuggerType::Dual
        )
    }
}

impl Default for DebuggerType {
    fn default() -> Self {
        DebuggerType::Auto
    }
}

/// Native debugger engine behind a native session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NativeEngine {
    /// Pick the engine the NDK supports; currently always LLDB.
    Auto,
    /// LLDB, shipped with every supported NDK.
    Lldb,
    /// Legacy GNU debugger, no longer shipped with the NDK.
    Gdb,
}

impl NativeEngine {
    /// Every value, in the order the dropdown shows them.
    pub const ALL: [NativeEngine; 3] = [NativeEngine::Auto, NativeEngine::Lldb, NativeEngine::Gdb];

    /// Parse a setting value, case-insensitively.
    pub fn from_setting(text: &str) -> Result<Self, DebuggerTypeError> {
        match normalize(text).as_str() {
            "auto" => Ok(NativeEngine::Auto),
            "lldb" | "native lldb" | "lldb native" => Ok(NativeEngine::Lldb),
            "gdb" | "native gdb" | "gdb native" => Ok(NativeEngine::Gdb),
            _ => Err(DebuggerTypeError {
                setting: "native debugger type",
                value: text.to_string(),
            }),
        }
    }

    /// Canonical value written back to the run configuration.
    pub fn setting(self) -> &'static str {
        match self {
            NativeEngine::Auto => "Auto",
            NativeEngine::Lldb => "LLDB",
            NativeEngine::Gdb => "GDB",
        }
    }

    /// Resolve [`NativeEngine::Auto`] to the engine actually used.
    ///
    /// LLDB is the only engine shipped with supported NDKs, so `Auto`
    /// resolves to [`NativeEngine::Lldb`].
    pub fn resolve(self) -> NativeEngine {
        match self {
            NativeEngine::Auto => NativeEngine::Lldb,
            other => other,
        }
    }

    /// Whether this engine is still shipped with the NDK.
    pub fn is_supported(self) -> bool {
        self.resolve() == NativeEngine::Lldb
    }
}

impl Default for NativeEngine {
    fn default() -> Self {
        NativeEngine::Auto
    }
}

/// A rejected debugger setting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebuggerTypeError {
    /// Which setting was rejected, e.g. `"debugger type"`.
    pub setting: &'static str,
    /// The offending value, kept verbatim for the error message.
    pub value: String,
}

impl std::fmt::Display for DebuggerTypeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "invalid {} value {:?}", self.setting, self.value)
    }
}

impl std::error::Error for DebuggerTypeError {}

/// One `<option>` entry from a run configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionEntry {
    /// Attribute `name`, e.g. `"DEBUGGER_TYPE"`.
    pub name: String,
    /// Attribute `value`, with XML entities decoded.
    pub value: String,
}

/// What a configuration will actually attach after `Auto` is resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebugPlan {
    /// Value stored in the configuration.
    pub configured: DebuggerType,
    /// Value after [`DebuggerType::resolve`]; never `Auto`.
    pub effective: DebuggerType,
    /// Resolved engine when the native side attaches, `None` otherwise.
    pub engine: Option<NativeEngine>,
}

impl DebugPlan {
    /// Build a plan from the stored settings.
    ///
    /// `has_native_code` decides `Auto`; `engine` is only kept when the
    /// native side ends up attached.
    pub fn new(configured: DebuggerType, has_native_code: bool, engine: NativeEngine) -> Self {
        let effective = configured.resolve(has_native_code);
        let engine = if matches!(effective, DebuggerType::Native | DebuggerType::Dual) {
            Some(engine.resolve())
        } else {
            None
        };
        DebugPlan {
            configured,
            effective,
            engine,
        }
    }

    /// Whether the Java debugger attaches.
    pub fn attaches_java(&self) -> bool {
        matches!(self.effective, DebuggerType::Java | DebuggerType::Dual)
    }

    /// Whether the native debugger attaches.
    pub fn attaches_native(&self) -> bool {
        matches!(self.effective, DebuggerType::Native | DebuggerType::Dual)
    }

    /// One-line description for the run configuration summary.
    pub fn summary(&self) -> String {
        let engine = match self.engine {
            Some(NativeEngine::Lldb) => "LLDB",
            Some(NativeEngine::Gdb) => "GDB, no longer shipped with the NDK",
            Some(NativeEngine::Auto) => "Auto",
            None => "no native engine",
        };
        match self.effective {
            DebuggerType::Auto => "Unresolved debugger type".to_string(),
            DebuggerType::Java => "Java debugger only".to_string(),
            DebuggerType::Native => format!("Native debugger only ({})", engine),
            DebuggerType::Dual => format!("Java and native debuggers ({})", engine),
        }
    }
}

/// Parse every `<option name="..." value="..." />` entry in `xml`.
///
/// Entries inside XML comments are skipped. Attributes may appear in any
/// order and use single or double quotes (or no quotes). A tag that is never
/// closed is dropped, together with everything after it. Values have XML
/// entities decoded.
pub fn parse_options(xml: &str) -> Vec<OptionEntry> {
    let text = strip_comments(xml);
    let mut entries = Vec::new();
    let mut offset = 0;
    while let Some(found) = text[offset..].find("<option") {
        let start = offset + found;
        match parse_option_tag(&text, start) {
            Some((attributes, end)) => {
                let mut name = None;
                let mut value = None;
                for (key, val) in attributes {
                    match key.as_str() {
                        "name" => name = Some(val),
                        "value" => value = Some(val),
                        _ => {}
                    }
                }
                if let (Some(name), Some(value)) = (name, value) {
                    entries.push(OptionEntry { name, value });
                }
                offset = end;
            }
            None => break,
        }
    }
    entries
}

/// Last value stored under `name`, matching IDEA's "later option wins" rule.
pub fn option_value<'a>(options: &'a [OptionEntry], name: &str) -> Option<&'a str> {
    options
        .iter()
        .rev()
        .find(|entry| entry.name == name)
        .map(|entry| entry.value.as_str())
}

/// Read [`DEBUGGER_TYPE_OPTION`] from `xml`.
///
/// Returns `Ok(None)` when the option is absent, `Err` when it holds a value
/// that is not a debugger type.
pub fn parse_debugger_type(xml: &str) -> Result<Option<DebuggerType>, DebuggerTypeError> {
    match option_value(&parse_options(xml), DEBUGGER_TYPE_OPTION) {
        Some(value) => DebuggerType::from_setting(value).map(Some),
        None => Ok(None),
    }
}

/// Read [`NATIVE_DEBUGGER_TYPE_OPTION`] from `xml`.
///
/// Returns `Ok(None)` when the option is absent, `Err` when it holds a value
/// that is not a native engine.
pub fn parse_native_engine(xml: &str) -> Result<Option<NativeEngine>, DebuggerTypeError> {
    match option_value(&parse_options(xml), NATIVE_DEBUGGER_TYPE_OPTION) {
        Some(value) => NativeEngine::from_setting(value).map(Some),
        None => Ok(None),
    }
}

/// Read both settings from `xml` and resolve them into a [`DebugPlan`].
///
/// Missing options default to `Auto`.
pub fn plan_from_xml(xml: &str, has_native_code: bool) -> Result<DebugPlan, DebuggerTypeError> {
    let configured = parse_debugger_type(xml)?.unwrap_or_default();
    let engine = parse_native_engine(xml)?.unwrap_or_default();
    Ok(DebugPlan::new(configured, has_native_code, engine))
}

/// Render one `<option>` entry, escaping XML special characters.
pub fn render_option(name: &str, value: &str) -> String {
    format!(
        "<option name=\"{}\" value=\"{}\" />",
        encode_entities(name),
        encode_entities(value)
    )
}

/// Render both debugger settings as run-configuration XML lines.
pub fn render_settings(debugger_type: DebuggerType, engine: NativeEngine) -> String {
    format!(
        "{}\n{}",
        render_option(DEBUGGER_TYPE_OPTION, debugger_type.setting()),
        render_option(NATIVE_DEBUGGER_TYPE_OPTION, engine.setting())
    )
}

/// Remove XML comments; an unterminated comment swallows the rest.
fn strip_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        match rest[start + 4..].find("-->") {
            Some(end) => rest = &rest[start + 4 + end + 3..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

/// Parse the `<option ...>` tag starting at `start`.
///
/// Returns the attributes and the offset just past the closing `>`; `None`
/// when the tag is unterminated or malformed beyond recovery.
fn parse_option_tag(text: &str, start: usize) -> Option<(Vec<(String, String)>, usize)> {
    let rest = &text[start..];
    let after = rest.get(7..)?;
    if !after.starts_with(|c: char| c.is_whitespace() || c == '>' || c == '/') {
        return None;
    }
    let bytes = rest.as_bytes();
    let mut attributes = Vec::new();
    let mut i = 7;
    loop {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            return None;
        }
        match bytes[i] {
            b'>' => return Some((attributes, start + i + 1)),
            b'/' => {
                if rest[i..].starts_with("/>") {
                    return Some((attributes, start + i + 2));
                }
                i += 1;
                continue;
            }
            _ => {}
        }
        // Attribute name.
        let name_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'>'
            && bytes[i] != b'/'
        {
            i += 1;
        }
        if i == name_start {
            i += 1;
            continue;
        }
        let name = &rest[name_start..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            // Attribute without a value: skip it, keep scanning.
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            return None;
        }
        let quote = bytes[i];
        if quote == b'"' || quote == b'\'' {
            i += 1;
            let value_start = i;
            while i < bytes.len() && bytes[i] != quote {
                i += 1;
            }
            if i >= bytes.len() {
                return None; // unterminated quote
            }
            attributes.push((name.to_string(), decode_entities(&rest[value_start..i])));
            i += 1;
        } else {
            let value_start = i;
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
                i += 1;
            }
            attributes.push((name.to_string(), decode_entities(&rest[value_start..i])));
        }
    }
}

/// Lowercase, trim, and collapse separators to single spaces.
fn normalize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pending_space = false;
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() || ch == '+' {
            if pending_space && !out.is_empty() {
                out.push(' ');
            }
            pending_space = false;
            out.push(ch.to_ascii_lowercase());
        } else {
            pending_space = true;
        }
    }
    out
}

/// Decode the five predefined XML entities and numeric character references.
fn decode_entities(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let tail = &rest[amp..];
        let decoded = tail.find(';').and_then(|semi| {
            let entity = &tail[1..semi];
            let ch = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ => {
                    let code = entity.strip_prefix('#')?;
                    let value = match code.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                        None => code.parse::<u32>().ok()?,
                    };
                    char::from_u32(value)
                }
            };
            ch.map(|ch| (ch, semi))
        });
        match decoded {
            Some((ch, semi)) => {
                out.push(ch);
                rest = &tail[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Escape XML special characters so a value survives [`parse_options`].
fn encode_entities(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUN_CONFIG: &str = r#"<component name="ProjectRunConfigurationManager">
  <configuration default="false" name="app" type="AndroidRunConfigurationType" factoryName="Android App">
    <module name="MyApp.app.main" />
    <option name="DEPLOY" value="true" />
    <option name="DEBUGGER_TYPE" value="Auto" />
    <option name="NATIVE_DEBUGGER_TYPE" value="LLDB" />
    <option name="ACTIVITY_EXTRA_FLAGS" value="--es greeting &quot;hi&quot;" />
  </configuration>
</component>"#;

    #[test]
    fn all_debugger_types_round_trip() {
        for kind in DebuggerType::ALL {
            assert_eq!(DebuggerType::from_setting(kind.setting()), Ok(kind));
        }
    }

    #[test]
    fn debugger_type_accepts_display_labels() {
        for kind in DebuggerType::ALL {
            assert_eq!(DebuggerType::from_setting(kind.label()), Ok(kind));
        }
    }

    #[test]
    fn debugger_type_accepts_aliases_and_ignores_case() {
        assert_eq!(DebuggerType::from_setting("  auto  "), Ok(DebuggerType::Auto));
        assert_eq!(DebuggerType::from_setting("JVM"), Ok(DebuggerType::Java));
        assert_eq!(DebuggerType::from_setting("java only"), Ok(DebuggerType::Java));
        assert_eq!(DebuggerType::from_setting("c++"), Ok(DebuggerType::Native));
        assert_eq!(DebuggerType::from_setting("HYBRID"), Ok(DebuggerType::Dual));
        assert_eq!(DebuggerType::from_setting("java + native"), Ok(DebuggerType::Dual));
        assert_eq!(
            DebuggerType::from_setting("Dual (Java + Native)"),
            Ok(DebuggerType::Dual)
        );
    }

    #[test]
    fn debugger_type_rejects_unknown_values() {
        let err = DebuggerType::from_setting("Kotlin").unwrap_err();
        assert_eq!(err.setting, "debugger type");
        assert_eq!(err.value, "Kotlin");
        assert!(err.to_string().contains("Kotlin"));
        assert_eq!(DebuggerType::from_setting("").unwrap_err().value, "");
    }

    #[test]
    fn auto_resolves_by_native_presence() {
        assert_eq!(DebuggerType::Auto.resolve(true), DebuggerType::Dual);
        assert_eq!(DebuggerType::Auto.resolve(false), DebuggerType::Java);
    }

    #[test]
    fn explicit_types_ignore_native_presence() {
        assert_eq!(DebuggerType::Java.resolve(true), DebuggerType::Java);
        assert_eq!(DebuggerType::Native.resolve(false), DebuggerType::Native);
        assert_eq!(DebuggerType::Dual.resolve(false), DebuggerType::Dual);
    }

    #[test]
    fn attach_flags_follow_resolution() {
        assert!(DebuggerType::Auto.attaches_java(false));
        assert!(!DebuggerType::Auto.attaches_native(false));
        assert!(DebuggerType::Auto.attaches_java(true));
        assert!(DebuggerType::Auto.attaches_native(true));
        assert!(!DebuggerType::Java.attaches_native(true));
        assert!(!DebuggerType::Native.attaches_java(true));
    }

    #[test]
    fn all_engines_round_trip() {
        for engine in NativeEngine::ALL {
            assert_eq!(NativeEngine::from_setting(engine.setting()), Ok(engine));
        }
    }

    #[test]
    fn engine_aliases_and_rejections() {
        assert_eq!(NativeEngine::from_setting("lldb"), Ok(NativeEngine::Lldb));
        assert_eq!(NativeEngine::from_setting("Native GDB"), Ok(NativeEngine::Gdb));
        let err = NativeEngine::from_setting("WinDbg").unwrap_err();
        assert_eq!(err.setting, "native debugger type");
        assert_eq!(err.value, "WinDbg");
    }

    #[test]
    fn engine_auto_resolves_to_lldb() {
        assert_eq!(NativeEngine::Auto.resolve(), NativeEngine::Lldb);
        assert_eq!(NativeEngine::Gdb.resolve(), NativeEngine::Gdb);
        assert!(NativeEngine::Auto.is_supported());
        assert!(!NativeEngine::Gdb.is_supported());
    }

    #[test]
    fn options_parse_attribute_order_and_quotes() {
        let entries = parse_options(
            "<option value='Offline' name='GRADLE_MODE' />\n<option\n  name = \"DEBUGGER_TYPE\"\n  value = \"Native\"\n/>",
        );
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0], OptionEntry { name: "GRADLE_MODE".into(), value: "Offline".into() });
        assert_eq!(
            entries[1],
            OptionEntry { name: "DEBUGGER_TYPE".into(), value: "Native".into() }
        );
    }

    #[test]
    fn options_ignore_comments() {
        let xml = r#"<!-- <option name="DEBUGGER_TYPE" value="Native" /> -->
<!-- multi
line
comment -->
<option name="DEBUGGER_TYPE" value="Java" />"#;
        let entries = parse_options(xml);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].value, "Java");
    }

    #[test]
    fn unterminated_comment_hides_the_rest() {
        let xml = "<option name=\"A\" value=\"1\" /><!-- <option name=\"B\" value=\"2\" />";
        assert_eq!(parse_options(xml).len(), 1);
    }

    #[test]
    fn options_decode_entities() {
        let entries = parse_options(
            r#"<option name="ACTIVITY_EXTRA_FLAGS" value="--es greeting &quot;hi&quot; &amp; &#38; &#x26; &unknown;" />"#,
        );
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].value, "--es greeting \"hi\" & & & &unknown;");
    }

    #[test]
    fn tag_without_attributes_is_skipped() {
        assert!(parse_options("<option></option><option/>").is_empty());
        assert!(parse_options("<options name=\"X\" value=\"Y\" />").is_empty());
    }

    #[test]
    fn parse_debugger_type_reads_the_option() {
        assert_eq!(parse_debugger_type(RUN_CONFIG), Ok(Some(DebuggerType::Auto)));
        assert_eq!(
            parse_debugger_type(&render_settings(DebuggerType::Native, NativeEngine::Gdb)),
            Ok(Some(DebuggerType::Native))
        );
    }

    #[test]
    fn last_option_wins() {
        let xml = r#"<option name="DEBUGGER_TYPE" value="Java" />
<option name="DEBUGGER_TYPE" value="Dual" />"#;
        assert_eq!(parse_debugger_type(xml), Ok(Some(DebuggerType::Dual)));
    }

    #[test]
    fn absent_option_is_none() {
        assert_eq!(parse_debugger_type("<component />"), Ok(None));
        assert_eq!(parse_native_engine("<component />"), Ok(None));
    }

    #[test]
    fn invalid_option_value_is_an_error() {
        let err = parse_debugger_type(r#"<option name="DEBUGGER_TYPE" value="Kotlin" />"#).unwrap_err();
        assert_eq!(err.value, "Kotlin");
        let err = parse_native_engine(
            r#"<option name="NATIVE_DEBUGGER_TYPE" value="WinDbg" />"#,
        )
        .unwrap_err();
        assert_eq!(err.setting, "native debugger type");
    }

    #[test]
    fn render_round_trips_through_parser() {
        let xml = render_settings(DebuggerType::Dual, NativeEngine::Gdb);
        assert_eq!(parse_debugger_type(&xml), Ok(Some(DebuggerType::Dual)));
        assert_eq!(parse_native_engine(&xml), Ok(Some(NativeEngine::Gdb)));
    }

    #[test]
    fn render_escapes_special_characters() {
        let line = render_option("A&B", "<x> \"y\" 'z'");
        let entries = parse_options(&line);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "A&B");
        assert_eq!(entries[0].value, "<x> \"y\" 'z'");
    }

    #[test]
    fn plan_auto_with_native_code_is_dual_lldb() {
        let plan = DebugPlan::new(DebuggerType::Auto, true, NativeEngine::Auto);
        assert_eq!(plan.effective, DebuggerType::Dual);
        assert_eq!(plan.engine, Some(NativeEngine::Lldb));
        assert!(plan.attaches_java());
        assert!(plan.attaches_native());
        assert_eq!(plan.summary(), "Java and native debuggers (LLDB)");
    }

    #[test]
    fn plan_auto_without_native_code_is_java_only() {
        let plan = DebugPlan::new(DebuggerType::Auto, false, NativeEngine::Lldb);
        assert_eq!(plan.effective, DebuggerType::Java);
        assert_eq!(plan.engine, None);
        assert!(plan.attaches_java());
        assert!(!plan.attaches_native());
        assert_eq!(plan.summary(), "Java debugger only");
    }

    #[test]
    fn plan_native_with_gdb_warns() {
        let plan = DebugPlan::new(DebuggerType::Native, false, NativeEngine::Gdb);
        assert!(plan.attaches_native());
        assert!(!plan.attaches_java());
        assert_eq!(
            plan.summary(),
            "Native debugger only (GDB, no longer shipped with the NDK)"
        );
    }

    #[test]
    fn plan_from_xml_reads_both_options() {
        let xml = r#"<option name="DEBUGGER_TYPE" value="Native" />
<option name="NATIVE_DEBUGGER_TYPE" value="GDB" />"#;
        let plan = plan_from_xml(xml, true).unwrap();
        assert_eq!(plan.configured, DebuggerType::Native);
        assert_eq!(plan.engine, Some(NativeEngine::Gdb));
    }

    #[test]
    fn plan_from_xml_defaults_to_auto() {
        let plan = plan_from_xml("<component />", true).unwrap();
        assert_eq!(plan.configured, DebuggerType::Auto);
        assert_eq!(plan.effective, DebuggerType::Dual);
        assert_eq!(plan.engine, Some(NativeEngine::Lldb));
    }

    #[test]
    fn malformed_input_never_panics() {
        let inputs = [
            "",
            "<",
            "<option",
            "<option ",
            "<option name=",
            "<option name=\"DEBUGGER_TYPE\"",
            "<option name=\"DEBUGGER_TYPE\" value=",
            "<option name=\"DEBUGGER_TYPE\" value=\"Native\"",
            "<option name=\"DEBUGGER_TYPE\" value=\"Native\"></option>",
            "<option name=DEBUGGER_TYPE value=Native>",
            "<option name='DEBUGGER_TYPE' value='Native'/>",
            "<option name=\"DEBUGGER_TYPE\" value=\"",
            "<option name=\"value\" name=\"DEBUGGER_TYPE\" value=\"Java\" />",
            "<option/ name=\"DEBUGGER_TYPE\" value=\"Java\" />",
            "<!--",
            "<!-- <option name=\"DEBUGGER_TYPE\" value=\"Native\" />",
            "<option name=\"A&amp;B\" value=\"&amp;&#xZZ;\" />",
            "<option name=\"\" value=\"\" />",
            "\u{0}<option\u{0}name=\"DEBUGGER_TYPE\"\u{0}value=\"Java\"\u{0}/>",
            "<option name=\"DEBUGGER_TYPE\" value=\"🦀\" />",
            "<option name=\"DEBUGGER_TYPE\" value=\"very long \
             value that keeps going and going\" />",
            "<option name='DEBUGGER_TYPE' value=\"mixed quotes' />",
        ];
        for input in inputs {
            let entries = parse_options(input);
            let _ = option_value(&entries, DEBUGGER_TYPE_OPTION);
            let _ = parse_debugger_type(input);
            let _ = parse_native_engine(input);
            let _ = plan_from_xml(input, true);
        }
    }

    #[test]
    fn option_value_reads_entities_inside_single_quotes() {
        let entries = parse_options("<option name='DEBUGGER_TYPE' value='Dual'/>");
        assert_eq!(option_value(&entries, DEBUGGER_TYPE_OPTION), Some("Dual"));
    }
}
