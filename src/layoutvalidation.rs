//! Layout validation grid (RS-124).
//!
//! Compares one Android layout XML file across several screen configurations
//! and reports where content would be clipped. The grid itself is UI; this
//! module is the model behind it: which configurations to render, where every
//! view lands, and which text or child is too large for its box.
//!
//! Three plain-text formats are understood. Everything is `std`-only and all
//! geometry is in dp (device-independent pixels); density and font scale are
//! applied when converting text sizes, and conversion helpers are exposed for
//! a renderer.
//!
//! # 1. Qualifier strings
//!
//! Android resource-directory qualifiers describe a configuration:
//!
//! ```text
//! w411dp-h891dp-xxhdpi-port-night-ldrtl
//! ```
//!
//! Recognised tokens: `w<N>dp`, `h<N>dp`, `sw<N>dp`, `port`, `land`, `night`,
//! `notnight`, `ldrtl`, `ldltr`, a named density (`ldpi`, `mdpi`, `tvdpi`,
//! `hdpi`, `xhdpi`, `xxhdpi`, `xxxhdpi`, `nodpi`), a numeric density such as
//! `420dpi`, a two-letter locale (`en`) optionally followed by a region
//! (`rUS`). Unknown tokens such as `v33` are ignored, so a real directory name
//! can be passed as-is.
//!
//! # 2. Device lists
//!
//! One configuration per line, `Name | qualifiers`. A line without `|` is
//! treated as qualifiers with the name `Screen`, blank lines and `#` comments
//! are skipped:
//!
//! ```text
//! # Phones
//! Pixel 10a | w411dp-h891dp-xxhdpi-port
//! Tablet    | w800dp-h1280dp-xhdpi-land
//! ```
//!
//! # 3. Layout XML
//!
//! A tolerant subset of Android layout XML. The parser keeps the element
//! tree and the attributes it cares about (`android:id`, `android:text`,
//! `android:layout_width`, `android:layout_height`, padding, margins,
//! `android:orientation`, `android:textSize`, `android:maxLines`,
//! `android:singleLine`), decodes the five XML entities and numeric character
//! references, and reports malformed input as issues instead of failing:
//! unclosed tags are closed at end of input, unexpected closing tags are
//! ignored, and nesting deeper than [`MAX_XML_DEPTH`] levels is flattened.
//! Malformed input never panics.
//!
//! # Measurement
//!
//! [`validate`] measures the layout for every configuration:
//!
//! - `match_parent`/`fill_parent` fills the available box, `wrap_content`
//!   hugs the children and text, and `Ndp`/`Npx`/`Nsp` is a fixed size
//!   (`sp` sizes also apply the configuration's font scale).
//! - `LinearLayout` stacks children by `android:orientation` (horizontal when
//!   absent); every other tag stacks children like a `FrameLayout`.
//! - Text is measured with a deterministic per-character advance table
//!   (CJK and emoji count as one em, `i`/`l` as 0.3 em, `m`/`w` as 0.9 em), so
//!   results are stable across platforms. Runs of whitespace are normalised
//!   when wrapping; this is an estimate, not a font engine.
//!
//! The report exposes the measured tree per cell plus issues: clipped text,
//! children that extend past their parent, and unusable dimension values.

use std::fmt;

/// Deepest XML element nesting the parser keeps; deeper elements are attached
/// to the level-`MAX_XML_DEPTH` parent instead of growing the tree.
pub const MAX_XML_DEPTH: usize = 128;

/// Default text size of an Android `TextView`, in sp.
pub const DEFAULT_TEXT_SIZE_SP: f32 = 14.0;

/// Fraction of the text size used as line height.
const LINE_HEIGHT_FACTOR: f32 = 1.25;

/// Slack allowed before an overflow counts as a real overflow, in dp.
const EPSILON: f32 = 0.5;

/// Issues recorded per configuration before the rest are dropped.
const MAX_ISSUES: usize = 200;

// -------------------------------------------------------------------------
// Screen configurations
// -------------------------------------------------------------------------

/// Screen orientation of a configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Orientation {
    /// Taller than wide.
    Portrait,
    /// Wider than tall.
    Landscape,
}

impl Orientation {
    /// The Android qualifier spelling (`port` or `land`).
    pub fn qualifier(self) -> &'static str {
        match self {
            Orientation::Portrait => "port",
            Orientation::Landscape => "land",
        }
    }
}

/// Text direction of a configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutDirection {
    /// Left-to-right.
    Ltr,
    /// Right-to-left.
    Rtl,
}

/// One screen configuration in the validation grid.
///
/// Dimensions are in dp, `density_dpi` is the screen density (160 = mdpi) and
/// `font_scale` is the system font scale (1.0 = default). The struct is plain
/// data so a UI can list, edit and persist configurations directly.
#[derive(Clone, Debug, PartialEq)]
pub struct DeviceConfig {
    /// Display name, e.g. `Pixel 10a`.
    pub name: String,
    /// Screen width in dp.
    pub width_dp: u32,
    /// Screen height in dp.
    pub height_dp: u32,
    /// Screen density in dots per inch.
    pub density_dpi: u32,
    /// Portrait or landscape.
    pub orientation: Orientation,
    /// System font scale; values that are not finite and positive count as 1.
    pub font_scale: f32,
    /// Locale such as `en` or `en-rUS`.
    pub locale: String,
    /// Whether dark mode (`night`) is active.
    pub night: bool,
    /// Left-to-right or right-to-left.
    pub layout_direction: LayoutDirection,
}

impl DeviceConfig {
    /// A default phone configuration: 411x891 dp, 420 dpi, portrait.
    pub fn new(name: impl Into<String>) -> Self {
        DeviceConfig {
            name: name.into(),
            width_dp: 411,
            height_dp: 891,
            density_dpi: 420,
            orientation: Orientation::Portrait,
            font_scale: 1.0,
            locale: "en".to_string(),
            night: false,
            layout_direction: LayoutDirection::Ltr,
        }
    }

    /// Parse an Android qualifier string, starting from [`DeviceConfig::new`].
    ///
    /// Unspecified qualifiers keep the default phone values. When `port` or
    /// `land` is given without explicit `w`/`h`, the default screen is
    /// rotated to match. Unknown tokens are ignored.
    pub fn from_qualifiers(name: impl Into<String>, qualifiers: &str) -> Self {
        let mut config = DeviceConfig::new(name);
        let mut explicit_w = false;
        let mut explicit_h = false;
        let mut explicit_orientation = false;
        let mut region: Option<String> = None;
        for token in qualifiers.split('-') {
            let token = token.trim();
            if token.is_empty() {
                continue;
            }
            if let Some(dp) = token
                .strip_prefix('w')
                .and_then(|rest| rest.strip_suffix("dp"))
                .and_then(|n| n.parse::<u32>().ok())
            {
                config.width_dp = dp;
                explicit_w = true;
            } else if let Some(dp) = token
                .strip_prefix('h')
                .and_then(|rest| rest.strip_suffix("dp"))
                .and_then(|n| n.parse::<u32>().ok())
            {
                config.height_dp = dp;
                explicit_h = true;
            } else if let Some(dp) = token
                .strip_prefix("sw")
                .and_then(|rest| rest.strip_suffix("dp"))
                .and_then(|n| n.parse::<u32>().ok())
            {
                if !explicit_w {
                    config.width_dp = dp;
                    explicit_w = true;
                }
            } else if token == "port" {
                config.orientation = Orientation::Portrait;
                explicit_orientation = true;
            } else if token == "land" {
                config.orientation = Orientation::Landscape;
                explicit_orientation = true;
            } else if token == "night" {
                config.night = true;
            } else if token == "notnight" {
                config.night = false;
            } else if token == "ldrtl" {
                config.layout_direction = LayoutDirection::Rtl;
            } else if token == "ldltr" {
                config.layout_direction = LayoutDirection::Ltr;
            } else if let Some(dpi) = named_density(token) {
                config.density_dpi = dpi;
            } else if let Some(dpi) = token.strip_suffix("dpi").and_then(|n| n.parse::<u32>().ok()) {
                config.density_dpi = dpi;
            } else if is_locale_token(token) {
                config.locale = token.to_string();
                region = None;
            } else if let Some(rest) = token.strip_prefix('r') {
                if rest.len() == 2 && rest.chars().all(|c| c.is_ascii_uppercase()) {
                    region = Some(rest.to_string());
                }
            }
        }
        if let Some(region) = region {
            if !config.locale.is_empty() {
                config.locale.push_str("-r");
                config.locale.push_str(&region);
            }
        }
        if !explicit_orientation {
            config.orientation = if config.height_dp >= config.width_dp {
                Orientation::Portrait
            } else {
                Orientation::Landscape
            };
        } else if !explicit_w && !explicit_h {
            // Rotate the default screen to match the requested orientation.
            let wrong_way = match config.orientation {
                Orientation::Landscape => config.height_dp > config.width_dp,
                Orientation::Portrait => config.width_dp > config.height_dp,
            };
            if wrong_way {
                std::mem::swap(&mut config.width_dp, &mut config.height_dp);
            }
        }
        config
    }

    /// Parse one device-list line: `Name | qualifiers`, or just qualifiers.
    ///
    /// Returns `None` for blank lines and `#` comments.
    pub fn parse_line(line: &str) -> Option<Self> {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            return None;
        }
        match line.split_once('|') {
            Some((name, qualifiers)) => {
                let name = name.trim();
                let name = if name.is_empty() { "Screen" } else { name };
                Some(DeviceConfig::from_qualifiers(name, qualifiers.trim()))
            }
            None => Some(DeviceConfig::from_qualifiers("Screen", line)),
        }
    }

    /// Pixels per dp, from the density. A zero density counts as mdpi.
    pub fn density_scale(&self) -> f32 {
        if self.density_dpi == 0 {
            1.0
        } else {
            self.density_dpi as f32 / 160.0
        }
    }

    /// Font scale clamped to a usable value (non-finite or non-positive is 1).
    pub fn effective_font_scale(&self) -> f32 {
        if self.font_scale.is_finite() && self.font_scale > 0.0 {
            self.font_scale
        } else {
            1.0
        }
    }

    /// Convert dp to device pixels.
    pub fn dp_to_px(&self, dp: f32) -> f32 {
        dp * self.density_scale()
    }

    /// Convert device pixels to dp.
    pub fn px_to_dp(&self, px: f32) -> f32 {
        px / self.density_scale()
    }

    /// Convert an sp text size to dp, applying the font scale.
    pub fn sp_to_dp(&self, sp: f32) -> f32 {
        sp * self.effective_font_scale()
    }

    /// Short human-readable label for a grid cell header.
    pub fn label(&self) -> String {
        let theme = if self.night { "night" } else { "light" };
        let dir = match self.layout_direction {
            LayoutDirection::Ltr => "ltr",
            LayoutDirection::Rtl => "rtl",
        };
        let mut label = format!(
            "{} - {}x{}dp @{}dpi {} {} {}",
            self.name,
            self.width_dp,
            self.height_dp,
            self.density_dpi,
            self.orientation.qualifier(),
            theme,
            dir
        );
        if self.effective_font_scale() != 1.0 {
            label.push_str(&format!(" font {:.1}x", self.effective_font_scale()));
        }
        label
    }
}

impl Default for DeviceConfig {
    fn default() -> Self {
        DeviceConfig::new("Phone")
    }
}

/// Parse a multi-line device list into configurations.
///
/// Blank lines and `#` comments are skipped; see [`DeviceConfig::parse_line`].
pub fn parse_device_list(text: &str) -> Vec<DeviceConfig> {
    text.lines().filter_map(DeviceConfig::parse_line).collect()
}

fn named_density(token: &str) -> Option<u32> {
    match token {
        "ldpi" => Some(120),
        "mdpi" => Some(160),
        "tvdpi" => Some(213),
        "hdpi" => Some(240),
        "xhdpi" => Some(320),
        "xxhdpi" => Some(480),
        "xxxhdpi" => Some(640),
        "nodpi" | "anydpi" => Some(160),
        _ => None,
    }
}

fn is_locale_token(token: &str) -> bool {
    // Two lowercase letters, minus Android device-type qualifiers that happen
    // to have that shape (`tv`).
    token.len() == 2
        && token != "tv"
        && token.chars().all(|c| c.is_ascii_lowercase())
}

// -------------------------------------------------------------------------
// XML tree
// -------------------------------------------------------------------------

/// One XML attribute, name and decoded value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attribute {
    /// Attribute name exactly as written, e.g. `android:layout_width`.
    pub name: String,
    /// Decoded value (entities and character references resolved).
    pub value: String,
}

impl Attribute {
    /// A new attribute with the given name and raw (undecoded) value.
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        Attribute {
            name: name.into(),
            value: decode_entities(&value.into()),
        }
    }
}

/// One element of the parsed layout tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewNode {
    /// Element name, e.g. `TextView`.
    pub tag: String,
    /// Attributes in source order.
    pub attributes: Vec<Attribute>,
    /// Child elements in source order.
    pub children: Vec<ViewNode>,
}

impl ViewNode {
    /// An empty element with the given tag.
    pub fn new(tag: impl Into<String>) -> Self {
        ViewNode {
            tag: tag.into(),
            attributes: Vec::new(),
            children: Vec::new(),
        }
    }

    /// Look up an attribute by full name or by local name.
    ///
    /// `attr("android:layout_width")` and `attr("layout_width")` return the
    /// same value; the full name wins when both spellings are present.
    pub fn attr(&self, name: &str) -> Option<&str> {
        fn local(n: &str) -> &str {
            n.rsplit(':').next().unwrap_or(n)
        }
        if let Some(found) = self.attributes.iter().find(|a| a.name == name) {
            return Some(found.value.as_str());
        }
        let wanted = local(name);
        self.attributes
            .iter()
            .find(|a| local(&a.name) == wanted)
            .map(|a| a.value.as_str())
    }

    /// The view id without the `@+id/`, `@id/` or `@android:id/` prefix.
    pub fn id(&self) -> Option<&str> {
        let raw = self.attr("android:id")?.trim();
        let name = raw.rsplit('/').next().unwrap_or(raw);
        if name.is_empty() {
            None
        } else {
            Some(name)
        }
    }

    /// The `android:text` value, if any.
    pub fn text(&self) -> Option<&str> {
        self.attr("android:text")
    }

    /// Visit this node and every descendant, parents before children.
    pub fn walk<F: FnMut(&ViewNode)>(&self, visit: &mut F) {
        visit(self);
        for child in &self.children {
            child.walk(visit);
        }
    }
}

/// One problem found while parsing XML.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseIssue {
    /// 1-based source line where the problem was detected.
    pub line: usize,
    /// What went wrong.
    pub message: String,
}

/// Result of [`parse_layout`]: the root element (if any) plus issues.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedLayout {
    /// First top-level element. Extra roots are reported as issues.
    pub root: Option<ViewNode>,
    /// Recoverable problems in source order.
    pub issues: Vec<ParseIssue>,
}

/// Parse Android layout XML tolerantly.
///
/// The parser never fails: malformed markup is recovered or skipped and
/// described in [`ParsedLayout::issues`]. Comments, the XML declaration,
/// doctypes, self-closing tags, unquoted attribute values and single-quoted
/// attributes are all handled. Nesting deeper than [`MAX_XML_DEPTH`] is
/// flattened onto the deepest kept element.
pub fn parse_layout(xml: &str) -> ParsedLayout {
    XmlParser::new(xml).run()
}

struct XmlParser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    line: usize,
    stack: Vec<ViewNode>,
    root: Option<ViewNode>,
    issues: Vec<ParseIssue>,
}

impl<'a> XmlParser<'a> {
    fn new(src: &'a str) -> Self {
        XmlParser {
            src,
            bytes: src.as_bytes(),
            pos: 0,
            line: 1,
            stack: Vec::new(),
            root: None,
            issues: Vec::new(),
        }
    }

    fn issue(&mut self, message: impl Into<String>) {
        if self.issues.len() < MAX_ISSUES {
            self.issues.push(ParseIssue {
                line: self.line,
                message: message.into(),
            });
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn starts_with(&self, needle: &str) -> bool {
        self.bytes[self.pos..].starts_with(needle.as_bytes())
    }

    fn bump(&mut self) -> Option<u8> {
        let byte = *self.bytes.get(self.pos)?;
        self.pos += 1;
        if byte == b'\n' {
            self.line += 1;
        }
        Some(byte)
    }

    fn advance_bytes(&mut self, count: usize) {
        let end = self.pos.saturating_add(count).min(self.bytes.len());
        for &byte in &self.bytes[self.pos..end] {
            if byte == b'\n' {
                self.line += 1;
            }
        }
        self.pos = end;
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.bump();
        }
    }

    /// Advance past the next occurrence of `needle`; false when absent.
    fn skip_until(&mut self, needle: &str) -> bool {
        match self
            .src
            .get(self.pos..)
            .and_then(|rest| rest.find(needle))
        {
            Some(offset) => {
                self.advance_bytes(offset + needle.len());
                true
            }
            None => {
                self.advance_bytes(self.bytes.len() - self.pos);
                false
            }
        }
    }

    fn slice(&self, start: usize, end: usize) -> &'a str {
        if start <= end && end <= self.src.len() {
            self.src.get(start..end).unwrap_or("")
        } else {
            ""
        }
    }

    fn run(mut self) -> ParsedLayout {
        while self.pos < self.bytes.len() {
            let Some(offset) = self.src.get(self.pos..).and_then(|rest| rest.find('<')) else {
                break;
            };
            self.advance_bytes(offset);
            if self.starts_with("<!--") {
                self.advance_bytes(4);
                if !self.skip_until("-->") {
                    self.issue("unterminated comment");
                }
            } else if self.starts_with("<!") {
                self.advance_bytes(2);
                if !self.skip_until(">") {
                    self.issue("unterminated markup declaration");
                }
            } else if self.starts_with("<?") {
                self.advance_bytes(2);
                if !self.skip_until("?>") {
                    self.issue("unterminated processing instruction");
                }
            } else if self.starts_with("</") {
                self.parse_close();
            } else {
                self.parse_open();
            }
        }
        while let Some(node) = self.stack.pop() {
            self.issue(format!("unclosed <{}>", node.tag));
            self.attach(node);
        }
        ParsedLayout {
            root: self.root,
            issues: self.issues,
        }
    }

    fn attach(&mut self, node: ViewNode) {
        if let Some(parent) = self.stack.last_mut() {
            parent.children.push(node);
        } else if self.root.is_none() {
            self.root = Some(node);
        } else {
            self.issue(format!("second root element <{}> ignored", node.tag));
        }
    }

    fn read_name(&mut self) -> String {
        let start = self.pos;
        while let Some(byte) = self.peek() {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b':' | b'-') {
                self.bump();
            } else {
                break;
            }
        }
        if self.pos == start {
            String::new()
        } else {
            self.slice(start, self.pos).to_string()
        }
    }

    fn read_attribute_value(&mut self) -> String {
        match self.peek() {
            Some(quote @ (b'"' | b'\'')) => {
                self.bump();
                let start = self.pos;
                while let Some(byte) = self.peek() {
                    if byte == quote {
                        let value = decode_entities(self.slice(start, self.pos));
                        self.bump();
                        return value;
                    }
                    self.bump();
                }
                self.issue("unterminated attribute value");
                decode_entities(self.slice(start, self.pos))
            }
            _ => {
                let start = self.pos;
                while let Some(byte) = self.peek() {
                    if byte.is_ascii_whitespace() || byte == b'>' {
                        break;
                    }
                    if byte == b'/' && self.bytes.get(self.pos + 1) == Some(&b'>') {
                        break;
                    }
                    self.bump();
                }
                decode_entities(self.slice(start, self.pos))
            }
        }
    }

    fn parse_open(&mut self) {
        self.advance_bytes(1); // '<'
        let tag = self.read_name();
        if tag.is_empty() {
            self.issue("expected a tag name");
            self.skip_until(">");
            return;
        }
        let mut attributes = Vec::new();
        loop {
            self.skip_ws();
            match self.peek() {
                None => {
                    self.issue(format!("unterminated <{tag}> tag"));
                    self.finish_open(tag, attributes, true);
                    return;
                }
                Some(b'>') => {
                    self.bump();
                    self.finish_open(tag, attributes, false);
                    return;
                }
                Some(b'/') => {
                    self.bump();
                    if self.peek() == Some(b'>') {
                        self.bump();
                    } else {
                        self.issue("expected '>' after '/'");
                    }
                    self.finish_open(tag, attributes, true);
                    return;
                }
                _ => {
                    let name = self.read_name();
                    if name.is_empty() {
                        // Unknown byte: consume it so the loop always advances.
                        self.bump();
                        continue;
                    }
                    self.skip_ws();
                    let mut value = String::new();
                    if self.peek() == Some(b'=') {
                        self.bump();
                        self.skip_ws();
                        value = self.read_attribute_value();
                    }
                    attributes.push(Attribute { name, value });
                }
            }
        }
    }

    fn finish_open(&mut self, tag: String, attributes: Vec<Attribute>, self_closing: bool) {
        let node = ViewNode {
            tag,
            attributes,
            children: Vec::new(),
        };
        if self_closing {
            self.attach(node);
        } else if self.stack.len() >= MAX_XML_DEPTH {
            self.issue(format!(
                "nesting deeper than {MAX_XML_DEPTH} levels is flattened at <{}>",
                node.tag
            ));
            self.attach(node);
        } else {
            self.stack.push(node);
        }
    }

    fn parse_close(&mut self) {
        self.advance_bytes(2); // '</'
        let tag = self.read_name();
        self.skip_ws();
        if self.peek() == Some(b'>') {
            self.bump();
        } else {
            self.issue(format!("expected '>' in closing tag </{tag}>"));
            self.skip_until(">");
        }
        match self.stack.iter().rposition(|node| node.tag == tag) {
            Some(index) => {
                while self.stack.len() > index + 1 {
                    if let Some(node) = self.stack.pop() {
                        self.issue(format!("unclosed <{}>", node.tag));
                        self.attach(node);
                    }
                }
                if let Some(node) = self.stack.pop() {
                    self.attach(node);
                }
            }
            None => self.issue(format!("unexpected closing tag </{tag}>")),
        }
    }
}

/// Decode the five XML entities and numeric character references.
///
/// Unknown or unterminated references are kept verbatim, so a stray `&` in an
/// attribute value survives unchanged.
pub fn decode_entities(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(index) = rest.find('&') {
        out.push_str(&rest[..index]);
        let after = &rest[index..];
        if let Some(end) = after.find(';') {
            let entity = &after[1..end];
            let decoded = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ => entity.strip_prefix('#').and_then(|number| {
                    let code = if let Some(hex) =
                        number.strip_prefix('x').or_else(|| number.strip_prefix('X'))
                    {
                        u32::from_str_radix(hex, 16).ok()
                    } else {
                        number.parse::<u32>().ok()
                    };
                    code.and_then(char::from_u32)
                }),
            };
            if let Some(character) = decoded {
                out.push(character);
                rest = &after[end + 1..];
                continue;
            }
        }
        out.push('&');
        rest = &rest[index + 1..];
    }
    out.push_str(rest);
    out
}

// -------------------------------------------------------------------------
// Dimensions, insets and rectangles
// -------------------------------------------------------------------------

/// Unit of a fixed dimension.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DimensionUnit {
    /// Device-independent pixels (`dp`, `dip` or no unit).
    Dp,
    /// Physical pixels (`px`).
    Px,
    /// Scale-independent pixels (`sp`), used for text.
    Sp,
}

/// A parsed `layout_width` / `layout_height` / length value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dimension {
    /// `match_parent` or `fill_parent`: fill the available box.
    MatchParent,
    /// `wrap_content`: hug children and text.
    WrapContent,
    /// A concrete length with a unit.
    Fixed {
        /// Numeric part, may be negative (negative margins are legal).
        value: f32,
        /// Unit of `value`.
        unit: DimensionUnit,
    },
}

/// Parse an Android length: `match_parent`, `fill_parent`, `wrap_content`,
/// `16dp`, `1.5dp`, `-8dp`, `24px`, `14sp`.
///
/// Returns `None` for anything else, including an empty string, a bare unit
/// and non-finite numbers.
pub fn parse_dimension(value: &str) -> Option<Dimension> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    match value {
        "match_parent" | "fill_parent" | "match_constraint" => return Some(Dimension::MatchParent),
        "wrap_content" => return Some(Dimension::WrapContent),
        _ => {}
    }
    let split = value
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == '+'))
        .unwrap_or(value.len());
    let (number, unit) = value.split_at(split);
    let number: f32 = number.parse().ok()?;
    if !number.is_finite() {
        return None;
    }
    let unit = match unit.trim() {
        "" | "dp" | "dip" => DimensionUnit::Dp,
        "px" => DimensionUnit::Px,
        "sp" => DimensionUnit::Sp,
        _ => return None,
    };
    Some(Dimension::Fixed {
        value: number,
        unit,
    })
}

/// Four edge lengths in dp, used for padding and margins.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Insets {
    /// Left edge.
    pub left: f32,
    /// Top edge.
    pub top: f32,
    /// Right edge.
    pub right: f32,
    /// Bottom edge.
    pub bottom: f32,
}

impl Insets {
    /// A uniform inset on all four edges.
    pub fn uniform(value: f32) -> Self {
        Insets {
            left: value,
            top: value,
            right: value,
            bottom: value,
        }
    }

    /// `left + right`.
    pub fn horizontal(&self) -> f32 {
        self.left + self.right
    }

    /// `top + bottom`.
    pub fn vertical(&self) -> f32 {
        self.top + self.bottom
    }
}

/// A rectangle in dp with the origin at the top-left.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    /// Left edge.
    pub x: f32,
    /// Top edge.
    pub y: f32,
    /// Width, never negative in measured output.
    pub width: f32,
    /// Height, never negative in measured output.
    pub height: f32,
}

impl Rect {
    /// The empty rectangle at the origin.
    pub const ZERO: Rect = Rect {
        x: 0.0,
        y: 0.0,
        width: 0.0,
        height: 0.0,
    };

    /// A rectangle from origin and size.
    pub fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Rect {
            x,
            y,
            width: width.max(0.0),
            height: height.max(0.0),
        }
    }

    /// `x + width`.
    pub fn right(&self) -> f32 {
        self.x + self.width
    }

    /// `y + height`.
    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }

    /// Whether `other` lies fully inside this rectangle.
    pub fn contains(&self, other: Rect) -> bool {
        other.x >= self.x
            && other.y >= self.y
            && other.right() <= self.right()
            && other.bottom() <= self.bottom()
    }

    /// Whether the rectangle has no area.
    pub fn is_empty(&self) -> bool {
        self.width <= 0.0 || self.height <= 0.0
    }
}

impl fmt::Display for Rect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "({:.1}, {:.1}) {:.1}x{:.1}",
            self.x, self.y, self.width, self.height
        )
    }
}

// -------------------------------------------------------------------------
// Measured tree and issues
// -------------------------------------------------------------------------

/// One placed view in a measured layout. Coordinates are absolute dp inside
/// the configuration's screen.
#[derive(Clone, Debug, PartialEq)]
pub struct MeasuredView {
    /// Element name.
    pub tag: String,
    /// View id without its resource prefix, when declared.
    pub id: Option<String>,
    /// Absolute bounds on the screen.
    pub rect: Rect,
    /// Text content, when the view has `android:text`.
    pub text: Option<String>,
    /// Number of text lines the content wraps to (0 without text).
    pub lines: usize,
    /// Placed children.
    pub children: Vec<MeasuredView>,
}

impl MeasuredView {
    /// Visit this view and every descendant, parents before children.
    pub fn walk<F: FnMut(&MeasuredView)>(&self, visit: &mut F) {
        visit(self);
        for child in &self.children {
            child.walk(visit);
        }
    }

    /// Find a view by id in this subtree.
    pub fn find(&self, id: &str) -> Option<&MeasuredView> {
        if self.id.as_deref() == Some(id) {
            return Some(self);
        }
        self.children.iter().find_map(|child| child.find(id))
    }

    /// Number of views in this subtree, including itself.
    pub fn count(&self) -> usize {
        1 + self.children.iter().map(|child| child.count()).sum::<usize>()
    }
}

/// How bad a validation issue is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    /// The layout can still be shown; something should be fixed.
    Warning,
    /// Visible content is lost.
    Error,
}

/// Category of a validation issue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IssueKind {
    /// Text is wider than its view (a long word, or a single-line view).
    TextClippedHorizontally,
    /// Text needs more lines than the view can show.
    TextClippedVertically,
    /// A child extends past its parent's content box.
    ChildOutsideParent,
    /// A dimension or length attribute could not be parsed.
    InvalidDimension,
}

/// One problem found while validating a configuration.
#[derive(Clone, Debug, PartialEq)]
pub struct ValidationIssue {
    /// Error or warning.
    pub severity: Severity,
    /// What kind of problem it is.
    pub kind: IssueKind,
    /// Id of the view at fault, when it has one.
    pub view_id: Option<String>,
    /// Tag of the view at fault.
    pub view_tag: String,
    /// Human-readable description with the measured numbers.
    pub message: String,
    /// How far the content sticks out, in dp (0 when not applicable).
    pub overflow_dp: f32,
}

/// Validation outcome for one screen configuration (one grid cell).
#[derive(Clone, Debug, PartialEq)]
pub struct ConfigResult {
    /// The configuration that was measured.
    pub config: DeviceConfig,
    /// Display label for the cell header.
    pub label: String,
    /// Screen rectangle, `0,0` to `width_dp x height_dp`.
    pub screen: Rect,
    /// Measured tree, absent when the XML had no root element.
    pub layout: Option<MeasuredView>,
    /// Issues found in this cell.
    pub issues: Vec<ValidationIssue>,
}

impl ConfigResult {
    /// Whether any issue in this cell is an error.
    pub fn has_errors(&self) -> bool {
        self.issues
            .iter()
            .any(|issue| issue.severity == Severity::Error)
    }

    /// Highest severity in this cell, if there is any issue.
    pub fn worst_severity(&self) -> Option<Severity> {
        self.issues.iter().map(|issue| issue.severity).max()
    }
}

/// The whole grid plus XML parse issues.
#[derive(Clone, Debug, PartialEq)]
pub struct ValidationReport {
    /// One entry per requested configuration, in input order.
    pub cells: Vec<ConfigResult>,
    /// Problems found while parsing the layout XML (shared by all cells).
    pub parse_issues: Vec<ParseIssue>,
}

impl ValidationReport {
    /// Total number of error-severity issues across all cells.
    pub fn error_count(&self) -> usize {
        self.cells
            .iter()
            .flat_map(|cell| &cell.issues)
            .filter(|issue| issue.severity == Severity::Error)
            .count()
    }

    /// Total number of warning-severity issues across all cells.
    pub fn warning_count(&self) -> usize {
        self.cells
            .iter()
            .flat_map(|cell| &cell.issues)
            .filter(|issue| issue.severity == Severity::Warning)
            .count()
    }

    /// Cells that contain at least one error.
    pub fn failing_cells(&self) -> impl Iterator<Item = &ConfigResult> + '_ {
        self.cells.iter().filter(|cell| cell.has_errors())
    }

    /// Highest severity anywhere in the grid.
    pub fn worst_severity(&self) -> Option<Severity> {
        self.cells
            .iter()
            .filter_map(|cell| cell.worst_severity())
            .max()
    }

    /// One-line summary for a status bar.
    pub fn summary(&self) -> String {
        let errors = self.error_count();
        let warnings = self.warning_count();
        format!(
            "{} configuration{}: {} with errors, {} error{}, {} warning{}",
            self.cells.len(),
            if self.cells.len() == 1 { "" } else { "s" },
            self.failing_cells().count(),
            errors,
            if errors == 1 { "" } else { "s" },
            warnings,
            if warnings == 1 { "" } else { "s" },
        )
    }
}

/// Validate a layout XML string across configurations.
///
/// Parses once with [`parse_layout`] and measures the same tree for every
/// configuration. An empty configuration list produces an empty grid; XML
/// with no root element produces one cell per configuration with
/// `layout: None`.
pub fn validate(xml: &str, configs: &[DeviceConfig]) -> ValidationReport {
    let parsed = parse_layout(xml);
    validate_parsed(&parsed, configs)
}

/// Validate an already parsed layout across configurations.
pub fn validate_parsed(parsed: &ParsedLayout, configs: &[DeviceConfig]) -> ValidationReport {
    let mut cells = Vec::with_capacity(configs.len());
    for config in configs {
        let screen = Rect::new(0.0, 0.0, config.width_dp as f32, config.height_dp as f32);
        let mut measurer = Measurer::new(config);
        let layout = parsed
            .root
            .as_ref()
            .map(|root| measurer.measure(root, screen, true));
        cells.push(ConfigResult {
            config: config.clone(),
            label: config.label(),
            screen,
            layout,
            issues: measurer.issues,
        });
    }
    ValidationReport {
        cells,
        parse_issues: parsed.issues.clone(),
    }
}

// -------------------------------------------------------------------------
// Text metrics
// -------------------------------------------------------------------------

/// Estimated width of one character in em, from a deterministic table.
///
/// This is intentionally simple: the same text always measures the same on
/// every platform, which is what a validation grid needs.
fn char_advance_em(character: char) -> f32 {
    match character {
        ' ' => 0.32,
        'i' | 'l' | 'j' | 't' | 'f' | 'r' | '.' | ',' | ';' | ':' | '!' | '\'' | '`' | '|' => 0.30,
        'm' | 'w' | 'M' | 'W' | '@' => 0.90,
        'A'..='Z' => 0.68,
        '0'..='9' => 0.58,
        '\t' => 1.00,
        _ if (character as u32) >= 0x2E80 => 1.00,
        _ => 0.55,
    }
}

/// Estimated text width in dp for a text size in dp.
///
/// A non-finite or negative text size counts as zero.
pub fn estimate_text_width(text: &str, text_size_dp: f32) -> f32 {
    let size = if text_size_dp.is_finite() && text_size_dp > 0.0 {
        text_size_dp
    } else {
        0.0
    };
    text.chars().map(char_advance_em).sum::<f32>() * size
}

/// Greedy word wrap of `text` at `max_width` dp.
///
/// Runs of whitespace collapse to one space and `\n` always starts a new
/// line. A word wider than `max_width` gets its own overflowing line. A
/// non-positive or non-finite width means "no limit".
pub fn wrap_text(text: &str, max_width: f32, text_size_dp: f32) -> Vec<String> {
    let limit = if max_width.is_finite() && max_width > 0.0 {
        max_width
    } else {
        f32::MAX
    };
    let space_width = estimate_text_width(" ", text_size_dp);
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let words: Vec<&str> = paragraph.split_whitespace().collect();
        if words.is_empty() {
            lines.push(String::new());
            continue;
        }
        let mut current = String::new();
        let mut current_width = 0.0f32;
        for word in words {
            let word_width = estimate_text_width(word, text_size_dp);
            if current.is_empty() {
                current.push_str(word);
                current_width = word_width;
            } else if current_width + space_width + word_width <= limit {
                current.push(' ');
                current.push_str(word);
                current_width += space_width + word_width;
            } else {
                lines.push(std::mem::take(&mut current));
                current.push_str(word);
                current_width = word_width;
            }
        }
        lines.push(current);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

fn longest_word_width(text: &str, text_size_dp: f32) -> f32 {
    text.split_whitespace()
        .map(|word| estimate_text_width(word, text_size_dp))
        .fold(0.0, f32::max)
}

// -------------------------------------------------------------------------
// Measurement
// -------------------------------------------------------------------------

struct Measurer<'a> {
    config: &'a DeviceConfig,
    issues: Vec<ValidationIssue>,
}

impl<'a> Measurer<'a> {
    fn new(config: &'a DeviceConfig) -> Self {
        Measurer {
            config,
            issues: Vec::new(),
        }
    }

    fn push_issue(
        &mut self,
        tag: &str,
        id: Option<&str>,
        severity: Severity,
        kind: IssueKind,
        message: String,
        overflow_dp: f32,
    ) {
        if self.issues.len() >= MAX_ISSUES {
            return;
        }
        self.issues.push(ValidationIssue {
            severity,
            kind,
            view_id: id.map(str::to_string),
            view_tag: tag.to_string(),
            message,
            overflow_dp: if overflow_dp.is_finite() {
                overflow_dp.max(0.0)
            } else {
                0.0
            },
        });
    }

    fn invalid_dimension(&mut self, node: &ViewNode, attribute: &str, raw: &str) {
        self.push_issue(
            &node.tag,
            node.id(),
            Severity::Warning,
            IssueKind::InvalidDimension,
            format!(
                "{} {}{}: cannot parse \"{}\"",
                node.tag,
                node.id().map(|id| format!("#{id} ")).unwrap_or_default(),
                attribute,
                raw
            ),
            0.0,
        );
    }

    fn to_dp(&self, value: f32, unit: DimensionUnit) -> f32 {
        let dp = match unit {
            DimensionUnit::Dp => value,
            DimensionUnit::Px => self.config.px_to_dp(value),
            DimensionUnit::Sp => value * self.config.effective_font_scale(),
        };
        if dp.is_finite() {
            dp
        } else {
            0.0
        }
    }

    fn dimension(&mut self, node: &ViewNode, attribute: &str, default: Dimension) -> Dimension {
        match node.attr(attribute) {
            None => default,
            Some(raw) => match parse_dimension(raw) {
                Some(dimension) => dimension,
                None => {
                    self.invalid_dimension(node, attribute, raw);
                    default
                }
            },
        }
    }

    fn resolve(&self, dimension: Dimension, available: f32) -> Option<f32> {
        match dimension {
            Dimension::MatchParent => Some(available.max(0.0)),
            Dimension::WrapContent => None,
            Dimension::Fixed { value, unit } => Some(self.to_dp(value, unit).max(0.0)),
        }
    }

    fn length(&mut self, node: &ViewNode, attribute: &str, raw: &str) -> Option<f32> {
        match parse_dimension(raw) {
            Some(Dimension::Fixed { value, unit }) => Some(self.to_dp(value, unit)),
            _ => {
                self.invalid_dimension(node, attribute, raw);
                None
            }
        }
    }

    fn insets(&mut self, node: &ViewNode, base: &str) -> Insets {
        let mut insets = Insets::default();
        let uniform_key = format!("android:{base}");
        if let Some(raw) = node.attr(&uniform_key) {
            if let Some(value) = self.length(node, &uniform_key, raw) {
                insets = Insets::uniform(value);
            }
        }
        let sides = [
            ("Left", 0usize),
            ("Top", 1),
            ("Right", 2),
            ("Bottom", 3),
            ("Start", 0),
            ("End", 2),
        ];
        for (suffix, slot) in sides {
            let key = format!("android:{base}{suffix}");
            if let Some(raw) = node.attr(&key) {
                if let Some(value) = self.length(node, &key, raw) {
                    match slot {
                        0 => insets.left = value,
                        1 => insets.top = value,
                        2 => insets.right = value,
                        _ => insets.bottom = value,
                    }
                }
            }
        }
        insets
    }

    fn text_size(&mut self, node: &ViewNode) -> f32 {
        let Some(raw) = node.attr("android:textSize") else {
            return DEFAULT_TEXT_SIZE_SP;
        };
        match parse_dimension(raw) {
            Some(Dimension::Fixed { value, unit }) => {
                let dp = match unit {
                    DimensionUnit::Dp => value,
                    DimensionUnit::Px => self.config.px_to_dp(value),
                    DimensionUnit::Sp => value * self.config.effective_font_scale(),
                };
                if dp.is_finite() && dp > 0.0 {
                    dp
                } else {
                    DEFAULT_TEXT_SIZE_SP
                }
            }
            _ => {
                self.invalid_dimension(node, "android:textSize", raw);
                DEFAULT_TEXT_SIZE_SP
            }
        }
    }

    fn measure(&mut self, node: &ViewNode, avail: Rect, is_root: bool) -> MeasuredView {
        let width_dim = self.dimension(
            node,
            "android:layout_width",
            if is_root {
                Dimension::MatchParent
            } else {
                Dimension::WrapContent
            },
        );
        let height_dim = self.dimension(
            node,
            "android:layout_height",
            if is_root {
                Dimension::MatchParent
            } else {
                Dimension::WrapContent
            },
        );
        let padding = self.insets(node, "padding");
        let avail_w = if avail.width.is_finite() {
            avail.width.max(0.0)
        } else {
            0.0
        };
        let avail_h = if avail.height.is_finite() {
            avail.height.max(0.0)
        } else {
            0.0
        };
        let resolved_w = self.resolve(width_dim, avail_w);
        let resolved_h = self.resolve(height_dim, avail_h);
        let inner_avail_w = (resolved_w.unwrap_or(avail_w) - padding.horizontal()).max(0.0);
        let inner_avail_h = (resolved_h.unwrap_or(avail_h) - padding.vertical()).max(0.0);

        // Text metrics.
        let text = node.text().map(str::to_string);
        let text_size = self.text_size(node);
        let line_height = text_size * LINE_HEIGHT_FACTOR;
        let single_line = node
            .attr("android:singleLine")
            .map(|value| value.trim() == "true")
            .unwrap_or(false);
        let max_lines = node
            .attr("android:maxLines")
            .and_then(|value| value.trim().parse::<usize>().ok())
            .filter(|&count| count > 0);
        let (text_width, longest_word, line_count) = match text.as_deref() {
            Some(content) if !content.is_empty() => {
                let width = estimate_text_width(content, text_size);
                let word = longest_word_width(content, text_size);
                let lines = if single_line {
                    1
                } else {
                    wrap_text(content, inner_avail_w, text_size).len()
                };
                (width, word, lines)
            }
            _ => (0.0, 0.0, 0),
        };

        // First pass: measure children.
        let orientation = node.attr("android:orientation").unwrap_or("horizontal");
        let vertical = orientation.trim() == "vertical";
        let is_linear = node.tag.eq_ignore_ascii_case("LinearLayout");
        let mut children = Vec::with_capacity(node.children.len());
        let mut stacked_w = 0.0f32;
        let mut stacked_h = 0.0f32;
        let mut widest_child = 0.0f32;
        let mut tallest_child = 0.0f32;
        for child in &node.children {
            let margin = self.insets(child, "layout_margin");
            let child_avail = Rect::new(
                0.0,
                0.0,
                (inner_avail_w - margin.horizontal()).max(0.0),
                (inner_avail_h - margin.vertical()).max(0.0),
            );
            let measured = self.measure(child, child_avail, false);
            let outer_w = measured.rect.width + margin.horizontal();
            let outer_h = measured.rect.height + margin.vertical();
            if is_linear && vertical {
                stacked_h += outer_h;
                widest_child = widest_child.max(outer_w);
            } else if is_linear {
                stacked_w += outer_w;
                tallest_child = tallest_child.max(outer_h);
            } else {
                widest_child = widest_child.max(outer_w);
                tallest_child = tallest_child.max(outer_h);
            }
            children.push((measured, margin));
        }

        // Intrinsic (wrap) size.
        let text_wrap_width = if text.is_some() {
            text_width.min(inner_avail_w)
        } else {
            0.0
        };
        let wrap_w = if is_linear && vertical {
            widest_child.max(text_wrap_width)
        } else if is_linear {
            stacked_w.max(text_wrap_width)
        } else {
            widest_child.max(text_wrap_width)
        } + padding.horizontal();
        let shown_lines = max_lines.map(|max| line_count.min(max)).unwrap_or(line_count);
        let text_height = shown_lines as f32 * line_height;
        let content_wrap_h = if is_linear && vertical {
            stacked_h
        } else {
            tallest_child
        };
        let wrap_h = content_wrap_h.max(text_height) + padding.vertical();

        let width = resolved_w.unwrap_or(wrap_w).max(0.0);
        let height = resolved_h.unwrap_or(wrap_h).max(0.0);
        let rect = Rect::new(avail.x, avail.y, width, height);
        let content = Rect::new(
            rect.x + padding.left,
            rect.y + padding.top,
            (rect.width - padding.horizontal()).max(0.0),
            (rect.height - padding.vertical()).max(0.0),
        );

        // Second pass: place children now that the final box is known.
        let mut placed = Vec::with_capacity(children.len());
        let mut cursor_x = content.x;
        let mut cursor_y = content.y;
        for (mut child, margin) in children {
            let x = if is_linear && !vertical {
                cursor_x + margin.left
            } else {
                content.x + margin.left
            };
            let y = if is_linear && vertical {
                cursor_y + margin.top
            } else {
                content.y + margin.top
            };
            let dx = x - child.rect.x;
            let dy = y - child.rect.y;
            offset_view(&mut child, dx, dy);
            if is_linear && vertical {
                cursor_y += child.rect.height + margin.vertical();
            } else if is_linear {
                cursor_x += child.rect.width + margin.horizontal();
            }
            self.check_overflow(node, &child, margin, content);
            placed.push(child);
        }

        // Text clipping.
        if text.is_some() && line_count > 0 {
            if single_line || max_lines == Some(1) {
                if text_width > content.width + EPSILON {
                    self.push_issue(
                        &node.tag,
                        node.id(),
                        Severity::Error,
                        IssueKind::TextClippedHorizontally,
                        format!(
                            "{} text is {:.1}dp wide but the view is {:.1}dp",
                            node.tag, text_width, content.width
                        ),
                        text_width - content.width,
                    );
                }
            } else if longest_word > content.width + EPSILON {
                self.push_issue(
                    &node.tag,
                    node.id(),
                    Severity::Error,
                    IssueKind::TextClippedHorizontally,
                    format!(
                        "{} has a {:.1}dp word that cannot fit in {:.1}dp",
                        node.tag, longest_word, content.width
                    ),
                    longest_word - content.width,
                );
            }
            let needed_height = shown_lines as f32 * line_height;
            if resolved_h.is_some() && needed_height > content.height + EPSILON {
                self.push_issue(
                    &node.tag,
                    node.id(),
                    Severity::Error,
                    IssueKind::TextClippedVertically,
                    format!(
                        "{} needs {:.1}dp of text height but the view is {:.1}dp",
                        node.tag, needed_height, content.height
                    ),
                    needed_height - content.height,
                );
            }
            if let Some(max) = max_lines {
                if line_count > max {
                    let hidden = (line_count - max) as f32 * line_height;
                    self.push_issue(
                        &node.tag,
                        node.id(),
                        Severity::Error,
                        IssueKind::TextClippedVertically,
                        format!(
                            "{} wraps to {} lines but maxLines is {}",
                            node.tag, line_count, max
                        ),
                        hidden,
                    );
                }
            }
        }

        MeasuredView {
            tag: node.tag.clone(),
            id: node.id().map(str::to_string),
            rect,
            text,
            lines: line_count,
            children: placed,
        }
    }

    fn check_overflow(
        &mut self,
        parent: &ViewNode,
        child: &MeasuredView,
        margin: Insets,
        content: Rect,
    ) {
        let right = child.rect.right() + margin.right;
        let bottom = child.rect.bottom() + margin.bottom;
        let over_right = right - content.right();
        let over_bottom = bottom - content.bottom();
        let over_left = content.x - (child.rect.x - margin.left);
        let over_top = content.y - (child.rect.y - margin.top);
        let mut parts = Vec::new();
        if over_right > EPSILON {
            parts.push(format!("{over_right:.1}dp past the right edge"));
        }
        if over_bottom > EPSILON {
            parts.push(format!("{over_bottom:.1}dp past the bottom edge"));
        }
        if over_left > EPSILON {
            parts.push(format!("{over_left:.1}dp past the left edge"));
        }
        if over_top > EPSILON {
            parts.push(format!("{over_top:.1}dp past the top edge"));
        }
        if parts.is_empty() {
            return;
        }
        let overflow = over_right.max(over_bottom).max(over_left).max(over_top);
        self.push_issue(
            &child.tag,
            child.id.as_deref(),
            Severity::Error,
            IssueKind::ChildOutsideParent,
            format!(
                "{} extends {} of <{}> {}",
                child.tag,
                parts.join(" and "),
                parent.tag,
                content
            ),
            overflow,
        );
    }
}

fn offset_view(view: &mut MeasuredView, dx: f32, dy: f32) {
    view.rect.x += dx;
    view.rect.y += dy;
    for child in &mut view.children {
        offset_view(child, dx, dy);
    }
}

// -------------------------------------------------------------------------
// Tests
// -------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn phone() -> DeviceConfig {
        DeviceConfig::from_qualifiers("Pixel 10a", "w411dp-h891dp-xxhdpi-port")
    }

    fn landscape() -> DeviceConfig {
        DeviceConfig::from_qualifiers("Pixel 10a", "w891dp-h411dp-land")
    }

    fn tablet() -> DeviceConfig {
        DeviceConfig::from_qualifiers("Tablet", "w800dp-h1280dp-xhdpi-port")
    }

    fn depth(node: &ViewNode) -> usize {
        1 + node.children.iter().map(depth).max().unwrap_or(0)
    }

    // ---------------------------------------------------------------- configs

    #[test]
    fn qualifiers_fill_every_field() {
        let config = DeviceConfig::from_qualifiers(
            "Test",
            "w411dp-h891dp-xxhdpi-port-night-ldrtl",
        );
        assert_eq!(config.width_dp, 411);
        assert_eq!(config.height_dp, 891);
        assert_eq!(config.density_dpi, 480);
        assert_eq!(config.orientation, Orientation::Portrait);
        assert!(config.night);
        assert_eq!(config.layout_direction, LayoutDirection::Rtl);
        assert_eq!(config.effective_font_scale(), 1.0);
    }

    #[test]
    fn qualifiers_parse_landscape_and_region() {
        let config = DeviceConfig::from_qualifiers("Test", "w891dp-h411dp-land-en-rUS");
        assert_eq!(config.orientation, Orientation::Landscape);
        assert_eq!(config.locale, "en-rUS");
    }

    #[test]
    fn qualifiers_accept_numeric_density_and_ignore_unknown() {
        let config = DeviceConfig::from_qualifiers("Test", "420dpi-v33-notnight-tv");
        assert_eq!(config.density_dpi, 420);
        assert!(!config.night);
        // `tv` is a device type, not a locale.
        assert_eq!(config.locale, "en");
    }

    #[test]
    fn qualifiers_rotate_the_default_screen() {
        let config = DeviceConfig::from_qualifiers("Test", "land");
        assert_eq!(config.orientation, Orientation::Landscape);
        assert_eq!((config.width_dp, config.height_dp), (891, 411));
    }

    #[test]
    fn default_config_is_a_phone() {
        let config = DeviceConfig::new("X");
        assert_eq!(config.width_dp, 411);
        assert_eq!(config.height_dp, 891);
        assert_eq!(config.density_dpi, 420);
        assert_eq!(config.orientation, Orientation::Portrait);
        assert_eq!(config.locale, "en");
        assert!(!config.night);
        assert_eq!(config.layout_direction, LayoutDirection::Ltr);
    }

    #[test]
    fn invalid_font_scale_falls_back_to_one() {
        let mut config = phone();
        config.font_scale = -2.0;
        assert_eq!(config.effective_font_scale(), 1.0);
        config.font_scale = f32::NAN;
        assert_eq!(config.effective_font_scale(), 1.0);
        config.font_scale = 1.5;
        assert_eq!(config.effective_font_scale(), 1.5);
    }

    #[test]
    fn density_conversions_round_trip() {
        let config = DeviceConfig::from_qualifiers("Density", "420dpi"); // 2.625 px per dp
        assert!((config.density_scale() - 2.625).abs() < 1e-6);
        assert!((config.dp_to_px(16.0) - 42.0).abs() < 1e-4);
        assert!((config.px_to_dp(config.dp_to_px(37.5)) - 37.5).abs() < 1e-4);
        let mut zero = config.clone();
        zero.density_dpi = 0;
        assert_eq!(zero.density_scale(), 1.0);
    }

    #[test]
    fn device_list_skips_comments_and_blanks() {
        let text = "# Phones\nPixel 10a | w411dp-h891dp-xxhdpi-port\n\nTablet | w800dp-h1280dp-xhdpi-land\nw360dp-h640dp-mdpi\n";
        let list = parse_device_list(text);
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].name, "Pixel 10a");
        assert_eq!(list[0].density_dpi, 480);
        assert_eq!(list[1].orientation, Orientation::Landscape);
        assert_eq!(list[2].name, "Screen");
        assert_eq!(list[2].width_dp, 360);
    }

    #[test]
    fn device_list_line_parsing_rejects_comments() {
        assert_eq!(DeviceConfig::parse_line("   "), None);
        assert_eq!(DeviceConfig::parse_line("  # later"), None);
        assert!(DeviceConfig::parse_line("Phone | port").is_some());
    }

    // -------------------------------------------------------------------- xml

    const REAL_LAYOUT: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<LinearLayout xmlns:android="http://schemas.android.com/apk/res/android"
    android:layout_width="match_parent"
    android:layout_height="match_parent"
    android:orientation="vertical">
    <!-- Header -->
    <TextView
        android:id="@+id/title"
        android:layout_width="match_parent"
        android:layout_height="wrap_content"
        android:text="Settings" />
    <FrameLayout
        android:layout_width="match_parent"
        android:layout_height="0dp">
        <Button
            android:id="@id/ok"
            android:text='OK &amp; done' />
    </FrameLayout>
</LinearLayout>"#;

    #[test]
    fn xml_parses_a_real_layout() {
        let parsed = parse_layout(REAL_LAYOUT);
        assert!(parsed.issues.is_empty(), "{:?}", parsed.issues);
        let root = parsed.root.expect("root");
        assert_eq!(root.tag, "LinearLayout");
        assert_eq!(root.children.len(), 2);
        assert_eq!(root.attr("layout_width"), Some("match_parent"));
        assert_eq!(root.attr("android:orientation"), Some("vertical"));
        let title = &root.children[0];
        assert_eq!(title.id(), Some("title"));
        assert_eq!(title.text(), Some("Settings"));
        let button = &root.children[1].children[0];
        assert_eq!(button.id(), Some("ok"));
        assert_eq!(button.attr("android:text"), Some("OK & done"));
    }

    #[test]
    fn xml_walk_visits_every_node() {
        let root = parse_layout(REAL_LAYOUT).root.expect("root");
        let mut tags = Vec::new();
        root.walk(&mut |node| tags.push(node.tag.clone()));
        assert_eq!(tags, vec!["LinearLayout", "TextView", "FrameLayout", "Button"]);
    }

    #[test]
    fn xml_unclosed_tags_are_recovered() {
        let parsed = parse_layout("<LinearLayout><TextView android:text=\"hi\">");
        let root = parsed.root.expect("root");
        assert_eq!(root.tag, "LinearLayout");
        assert_eq!(root.children.len(), 1);
        assert_eq!(root.children[0].tag, "TextView");
        assert!(!parsed.issues.is_empty());
    }

    #[test]
    fn xml_mismatched_close_is_reported() {
        let parsed = parse_layout("<a><b></a></b>");
        let root = parsed.root.expect("root");
        assert_eq!(root.tag, "a");
        assert_eq!(root.children.len(), 1);
        assert!(parsed.issues.iter().any(|i| i.message.contains("unexpected")));
    }

    #[test]
    fn xml_garbage_never_panics() {
        let samples = [
            "",
            "<",
            "</>",
            "<>>",
            "<!--",
            "<!DOCTYPE html",
            "<?xml",
            "<a b='",
            "<a b=",
            "leaño <ñ>",
            "\u{0000}\u{FEFF}<<<>>>",
            "<a><b><c></a>",
        ];
        for sample in samples {
            let parsed = parse_layout(sample);
            // Just reaching here without a panic is the assertion.
            let _ = (parsed.root, parsed.issues);
        }
    }

    #[test]
    fn xml_second_root_is_reported() {
        let parsed = parse_layout("<a/><b/>");
        assert!(parsed.root.is_some());
        assert!(parsed
            .issues
            .iter()
            .any(|issue| issue.message.contains("second root")));
    }

    #[test]
    fn xml_deep_nesting_is_flattened() {
        let xml = format!("{}{}", "<a>".repeat(400), "</a>".repeat(400));
        let parsed = parse_layout(&xml);
        let root = parsed.root.expect("root");
        assert!(depth(&root) <= MAX_XML_DEPTH + 1, "depth {}", depth(&root));
        assert!(!parsed.issues.is_empty());
    }

    #[test]
    fn xml_unquoted_attribute_is_tolerated() {
        let parsed = parse_layout("<View android:layout_width=42dp />");
        let root = parsed.root.expect("root");
        assert_eq!(root.attr("android:layout_width"), Some("42dp"));
    }

    #[test]
    fn entities_are_decoded() {
        assert_eq!(decode_entities("a &amp; b &lt;c&gt; &#65; &#x42;"), "a & b <c> A B");
        assert_eq!(decode_entities("50% & more"), "50% & more");
        assert_eq!(decode_entities("&unknown; &"), "&unknown; &");
    }

    // -------------------------------------------------------------- dimensions

    #[test]
    fn dimensions_parse_units_and_keywords() {
        assert_eq!(parse_dimension("match_parent"), Some(Dimension::MatchParent));
        assert_eq!(parse_dimension("fill_parent"), Some(Dimension::MatchParent));
        assert_eq!(parse_dimension("wrap_content"), Some(Dimension::WrapContent));
        assert_eq!(
            parse_dimension("16dp"),
            Some(Dimension::Fixed {
                value: 16.0,
                unit: DimensionUnit::Dp
            })
        );
        assert_eq!(
            parse_dimension(" -8px "),
            Some(Dimension::Fixed {
                value: -8.0,
                unit: DimensionUnit::Px
            })
        );
        assert_eq!(
            parse_dimension("1.5sp"),
            Some(Dimension::Fixed {
                value: 1.5,
                unit: DimensionUnit::Sp
            })
        );
        assert_eq!(parse_dimension("bad"), None);
        assert_eq!(parse_dimension("12em"), None);
        assert_eq!(parse_dimension(""), None);
        assert_eq!(parse_dimension("dp"), None);
    }

    #[test]
    fn rect_geometry_is_honest() {
        let outer = Rect::new(10.0, 20.0, 100.0, 50.0);
        assert_eq!(outer.right(), 110.0);
        assert_eq!(outer.bottom(), 70.0);
        assert!(outer.contains(Rect::new(10.0, 20.0, 100.0, 50.0)));
        assert!(!outer.contains(Rect::new(50.0, 20.0, 100.0, 50.0)));
        assert!(Rect::new(0.0, 0.0, -5.0, 10.0).is_empty());
        assert_eq!(format!("{}", Rect::new(1.0, 2.0, 3.0, 4.0)), "(1.0, 2.0) 3.0x4.0");
    }

    // ---------------------------------------------------------------- text

    #[test]
    fn text_width_is_deterministic() {
        let narrow = estimate_text_width("iii", 10.0);
        let wide = estimate_text_width("mmm", 10.0);
        assert!(narrow < wide);
        assert_eq!(estimate_text_width("", 10.0), 0.0);
        assert_eq!(estimate_text_width("abc", -1.0), 0.0);
        // CJK is one em wide.
        assert!((estimate_text_width("中", 10.0) - 10.0).abs() < 1e-6);
    }

    #[test]
    fn wrap_text_breaks_on_words_and_newlines() {
        let lines = wrap_text("one two three\nfour", 40.0, 10.0);
        assert!(lines.len() >= 3, "{lines:?}");
        assert_eq!(lines[0], "one two");
        assert!(lines.iter().any(|line| line == "four"));
        assert_eq!(wrap_text("", 10.0, 10.0), vec![String::new()]);
        assert_eq!(wrap_text("word", 0.0, 10.0), vec!["word".to_string()]);
    }

    // ------------------------------------------------------------ validation

    fn simple_layout() -> String {
        r#"<LinearLayout android:layout_width="match_parent"
            android:layout_height="match_parent"
            android:orientation="vertical"
            android:padding="16dp">
            <TextView android:id="@+id/title"
                android:layout_width="match_parent"
                android:layout_height="wrap_content"
                android:text="Settings"
                android:textSize="20sp" />
            <Button android:id="@+id/ok"
                android:layout_width="wrap_content"
                android:layout_height="wrap_content"
                android:text="OK" />
        </LinearLayout>"#
            .to_string()
    }

    #[test]
    fn a_fitting_layout_has_no_errors() {
        let report = validate(&simple_layout(), &[phone()]);
        assert_eq!(report.cells.len(), 1);
        assert!(report.cells[0].layout.is_some());
        assert_eq!(report.error_count(), 0, "{:?}", report.cells[0].issues);
        assert_eq!(report.worst_severity(), None);
    }

    #[test]
    fn measured_tree_is_positioned_and_findable() {
        let report = validate(&simple_layout(), &[phone()]);
        let layout = report.cells[0].layout.as_ref().expect("layout");
        assert_eq!(layout.rect, Rect::new(0.0, 0.0, 411.0, 891.0));
        assert_eq!(layout.count(), 3);
        let title = layout.find("title").expect("title");
        assert_eq!(title.tag, "TextView");
        // Padding puts the title 16dp from the top-left corner.
        assert!((title.rect.x - 16.0).abs() < 1e-4);
        assert!((title.rect.y - 16.0).abs() < 1e-4);
        assert!(layout.find("missing").is_none());
    }

    #[test]
    fn horizontal_text_clipping_is_detected() {
        let xml = r#"<TextView android:id="@+id/label"
            android:layout_width="80dp"
            android:layout_height="40dp"
            android:text="This label cannot fit"
            android:singleLine="true"
            android:textSize="16sp" />"#;
        let report = validate(xml, &[phone()]);
        let issues = &report.cells[0].issues;
        assert!(
            issues
                .iter()
                .any(|issue| issue.kind == IssueKind::TextClippedHorizontally),
            "{issues:?}"
        );
        let clip = issues
            .iter()
            .find(|issue| issue.kind == IssueKind::TextClippedHorizontally)
            .unwrap();
        assert_eq!(clip.severity, Severity::Error);
        assert_eq!(clip.view_id.as_deref(), Some("label"));
        assert!(clip.overflow_dp > 0.0);
    }

    #[test]
    fn vertical_text_clipping_is_detected() {
        let xml = r#"<TextView android:layout_width="120dp"
            android:layout_height="20dp"
            android:text="A long paragraph that must wrap onto several lines in a narrow box"
            android:textSize="16sp" />"#;
        let report = validate(xml, &[phone()]);
        assert!(
            report.cells[0]
                .issues
                .iter()
                .any(|issue| issue.kind == IssueKind::TextClippedVertically),
            "{:?}",
            report.cells[0].issues
        );
    }

    #[test]
    fn max_lines_clipping_is_detected() {
        let xml = r#"<TextView android:layout_width="120dp"
            android:layout_height="wrap_content"
            android:maxLines="2"
            android:text="A long paragraph that must wrap onto several lines in a narrow box"
            android:textSize="16sp" />"#;
        let report = validate(xml, &[phone()]);
        assert!(report.cells[0]
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::TextClippedVertically));
    }

    #[test]
    fn child_outside_parent_is_detected() {
        let xml = r#"<FrameLayout android:layout_width="200dp"
            android:layout_height="100dp">
            <View android:layout_width="400dp" android:layout_height="20dp" />
        </FrameLayout>"#;
        let report = validate(xml, &[phone()]);
        let issues = &report.cells[0].issues;
        assert!(
            issues
                .iter()
                .any(|issue| issue.kind == IssueKind::ChildOutsideParent),
            "{issues:?}"
        );
        let overflow = issues
            .iter()
            .find(|issue| issue.kind == IssueKind::ChildOutsideParent)
            .unwrap();
        assert!((overflow.overflow_dp - 200.0).abs() < 1e-3, "{overflow:?}");
    }

    #[test]
    fn one_cell_per_configuration() {
        let report = validate(&simple_layout(), &[phone(), landscape(), tablet()]);
        assert_eq!(report.cells.len(), 3);
        assert_eq!(report.cells[0].screen.width, 411.0);
        assert_eq!(report.cells[1].screen.width, 891.0);
        assert_eq!(report.cells[2].screen.width, 800.0);
        assert!(report.cells[0].label.contains("Pixel 10a"));
    }

    #[test]
    fn font_scale_can_introduce_vertical_clipping() {
        let xml = r#"<TextView android:layout_width="120dp"
            android:layout_height="60dp"
            android:text="Forty characters of text wrap"
            android:textSize="14sp" />"#;
        let normal = validate(xml, &[phone()]);
        assert!(
            !normal.cells[0]
                .issues
                .iter()
                .any(|issue| issue.kind == IssueKind::TextClippedVertically),
            "{:?}",
            normal.cells[0].issues
        );
        let mut huge = phone();
        huge.font_scale = 3.0;
        let scaled = validate(xml, &[huge]);
        assert!(scaled.cells[0]
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::TextClippedVertically));
    }

    #[test]
    fn malformed_xml_still_produces_cells() {
        let report = validate("<LinearLayout><TextView", &[phone()]);
        assert_eq!(report.cells.len(), 1);
        assert!(report.cells[0].layout.is_some());
        assert!(!report.parse_issues.is_empty());
    }

    #[test]
    fn invalid_dimension_is_a_warning() {
        let xml = r#"<TextView android:layout_width="wide"
            android:layout_height="wrap_content"
            android:text="x" />"#;
        let report = validate(xml, &[phone()]);
        let issues = &report.cells[0].issues;
        let warning = issues
            .iter()
            .find(|issue| issue.kind == IssueKind::InvalidDimension)
            .expect("invalid dimension issue");
        assert_eq!(warning.severity, Severity::Warning);
        assert!(!report.cells[0].has_errors());
    }

    #[test]
    fn zero_sized_screen_never_panics() {
        let mut tiny = phone();
        tiny.width_dp = 0;
        tiny.height_dp = 0;
        tiny.density_dpi = 0;
        let report = validate(&simple_layout(), &[tiny]);
        assert_eq!(report.cells.len(), 1);
        assert!(report.cells[0].layout.is_some());
    }

    #[test]
    fn empty_inputs_are_safe() {
        let report = validate("", &[]);
        assert!(report.cells.is_empty());
        assert_eq!(report.worst_severity(), None);
        let report = validate("", &[phone()]);
        assert_eq!(report.cells.len(), 1);
        assert!(report.cells[0].layout.is_none());
        assert_eq!(report.error_count(), 0);
    }

    #[test]
    fn summary_counts_errors_and_cells() {
        let xml = r#"<FrameLayout android:layout_width="100dp"
            android:layout_height="50dp">
            <View android:layout_width="300dp" android:layout_height="10dp" />
        </FrameLayout>"#;
        let report = validate(xml, &[phone(), landscape()]);
        assert_eq!(report.error_count(), 2);
        assert_eq!(report.failing_cells().count(), 2);
        let summary = report.summary();
        assert!(summary.starts_with("2 configurations"), "{summary}");
        assert!(summary.contains("2 errors"), "{summary}");
    }
}
