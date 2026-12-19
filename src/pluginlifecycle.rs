//! Plugin lifecycle management (catalog item RS-383).
//!
//! The pure model behind installing, enabling, disabling, updating and
//! removing IDE plugins. It has two layers:
//!
//! - [`parse_descriptor`] reads the `<idea-plugin>` XML descriptor that ships
//!   with every plugin.
//! - [`PluginRegistry`] keeps the installed set, resolves dependencies and
//!   produces the load order the IDE would start plugins in.
//!
//! Everything is `std` only and self-contained, so the file compiles and tests
//! on its own as a crate root.
//!
//! # Descriptor format
//!
//! Only the metadata the lifecycle needs is read. Extension declarations are
//! skipped with their whole subtree, so configuration inside `<extensions>`
//! can never be mistaken for plugin metadata.
//!
//! ```xml
//! <idea-plugin>
//!   <id>com.example.composehelper</id>
//!   <name>Compose Helper</name>
//!   <version>1.4.2</version>
//!   <vendor>Example Tools</vendor>
//!   <idea-version since-build="241" until-build="243.*"/>
//!   <depends>com.intellij.modules.platform</depends>
//!   <depends optional="true">org.jetbrains.kotlin</depends>
//!   <incompatible-with>com.example.legacy</incompatible-with>
//! </idea-plugin>
//! ```
//!
//! The parser accepts what real descriptors contain: an optional XML
//! declaration, a byte-order mark, LF or CRLF line endings, comments, single
//! or double quoted attribute values, attributes spread over several lines,
//! character references (`&amp;`, `&#65;`, `&#x42;`) and CDATA text. A
//! descriptor without the `<idea-plugin>` wrapper (a fragment) is accepted
//! too. A missing `<id>` is an error; a missing `<name>` defaults to the id
//! and a missing `<version>` to `0`.
//!
//! # Build compatibility
//!
//! `<idea-version since-build="..." until-build="..."/>` is matched against
//! the IDE build (for example `AI-243.21565.63`). Builds compare numerically
//! segment by segment with missing segments treated as zero, so `241` means
//! `241.0.0` or later. A trailing `*` in `until-build` (`243.*`) matches any
//! build in that branch. A bound that is not a dotted number is ignored
//! rather than blocking the plugin: a typo in a descriptor must not make a
//! plugin silently unloadable.
//!
//! # Lifecycle
//!
//! Installed plugins are enabled by default. A plugin loads only when it is
//! enabled, the IDE build is inside its range, every required dependency is
//! installed and enabled, and it does not conflict with another enabled
//! plugin via `<incompatible-with>` (declared from either side). Disabling a
//! plugin cascades to everything that requires it. Uninstalling is refused
//! while another installed plugin requires it, and bundled plugins can never
//! be uninstalled.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

// ---------------------------------------------------------------------------
// Descriptor model
// ---------------------------------------------------------------------------

/// One declared dependency of a plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dependency {
    /// Plugin id that must be installed.
    pub id: String,
    /// Optional dependencies load when available and are ignored otherwise.
    pub optional: bool,
}

impl Dependency {
    /// A dependency that must be installed and enabled.
    pub fn required(id: &str) -> Self {
        Self {
            id: id.to_string(),
            optional: false,
        }
    }

    /// A dependency that is used when installed but is not required.
    pub fn optional(id: &str) -> Self {
        Self {
            id: id.to_string(),
            optional: true,
        }
    }
}

/// Build-number compatibility range from `<idea-version>`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BuildRange {
    /// Inclusive lower bound, e.g. `241`.
    pub since: Option<String>,
    /// Inclusive upper bound, e.g. `243.21565` or `243.*`.
    pub until: Option<String>,
}

impl BuildRange {
    /// Build a range from optional bounds.
    pub fn new(since: Option<&str>, until: Option<&str>) -> Self {
        Self {
            since: since.map(str::to_string),
            until: until.map(str::to_string),
        }
    }

    /// Whether `build` lies inside the range.
    ///
    /// Unparseable (non-numeric) bounds are ignored. An unreadable build is
    /// compatible only when the range is open, so a typo never blocks a
    /// plugin that declared no constraints.
    pub fn matches(&self, build: &str) -> bool {
        let build = normalize_build(build);
        let build_segments = match numeric_segments(build) {
            Some(segments) => segments,
            None => return self.since.is_none() && self.until.is_none(),
        };

        if let Some(since) = &self.since {
            if let Some(since_segments) = numeric_segments(since) {
                if compare_segments(&build_segments, &since_segments) == Ordering::Less {
                    return false;
                }
            }
        }

        if let Some(until) = &self.until {
            let until = until.trim();
            if let Some(prefix) = until.strip_suffix('*') {
                let prefix = prefix.trim_end_matches('.');
                if let Some(prefix_segments) = numeric_segments(prefix) {
                    for (index, expected) in prefix_segments.iter().enumerate() {
                        let actual = build_segments.get(index).copied().unwrap_or(0);
                        if actual != *expected {
                            return false;
                        }
                    }
                }
            } else if let Some(until_segments) = numeric_segments(until) {
                if compare_segments(&build_segments, &until_segments) == Ordering::Greater {
                    return false;
                }
            }
        }

        true
    }
}

/// Drop a product prefix such as `AI-` from a build number.
fn normalize_build(build: &str) -> &str {
    let trimmed = build.trim();
    if let Some(index) = trimmed.rfind('-') {
        let tail = &trimmed[index + 1..];
        if tail.starts_with(|ch: char| ch.is_ascii_digit()) {
            return tail;
        }
    }
    trimmed
}

/// Parse a dotted numeric string. Returns `None` when any segment is not a
/// number, so callers can treat a malformed bound as absent.
fn numeric_segments(text: &str) -> Option<Vec<u64>> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let mut segments = Vec::new();
    for part in text.split('.') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        segments.push(part.parse::<u64>().ok()?);
    }
    if segments.is_empty() {
        None
    } else {
        Some(segments)
    }
}

/// Compare dotted numbers, treating missing segments as zero.
fn compare_segments(left: &[u64], right: &[u64]) -> Ordering {
    let length = left.len().max(right.len());
    for index in 0..length {
        let a = left.get(index).copied().unwrap_or(0);
        let b = right.get(index).copied().unwrap_or(0);
        match a.cmp(&b) {
            Ordering::Equal => {}
            other => return other,
        }
    }
    Ordering::Equal
}

/// The metadata of one plugin, read from its descriptor.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PluginDescriptor {
    /// Unique plugin id, e.g. `com.example.composehelper`.
    pub id: String,
    /// Display name; defaults to the id when the descriptor omits it.
    pub name: String,
    /// Plugin version, kept as text (`1.4.2`, `2024.1.1`, ...).
    pub version: String,
    /// Vendor or author, empty when absent.
    pub vendor: String,
    /// Supported IDE build range.
    pub build_range: BuildRange,
    /// Declared dependencies in source order, duplicates removed.
    pub depends: Vec<Dependency>,
    /// Plugin ids this plugin refuses to run alongside.
    pub incompatible_with: Vec<String>,
}

impl PluginDescriptor {
    /// A descriptor with an id, name and version and no dependencies.
    pub fn new(id: &str, name: &str, version: &str) -> Self {
        Self {
            id: id.to_string(),
            name: name.to_string(),
            version: version.to_string(),
            ..Self::default()
        }
    }

    /// Whether the descriptor supports `build`.
    pub fn build_compatible(&self, build: &str) -> bool {
        self.build_range.matches(build)
    }
}

// ---------------------------------------------------------------------------
// Descriptor parsing
// ---------------------------------------------------------------------------

/// A descriptor that could not be parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DescriptorError {
    /// 1-based line where the problem was found.
    pub line: usize,
    /// Human-readable description.
    pub message: String,
}

impl DescriptorError {
    fn new(line: usize, message: impl Into<String>) -> Self {
        Self {
            line,
            message: message.into(),
        }
    }
}

impl fmt::Display for DescriptorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for DescriptorError {}

/// A start or end tag produced by the scanner.
struct Tag {
    name: String,
    attrs: Vec<(String, String)>,
    closing: bool,
    self_closing: bool,
    line: usize,
}

/// Character scanner over descriptor text with line tracking.
struct Parser<'a> {
    text: &'a str,
    pos: usize,
    line: usize,
}

impl<'a> Parser<'a> {
    fn new(text: &'a str) -> Self {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        Self {
            text,
            pos: 0,
            line: 1,
        }
    }

    fn rest(&self) -> &'a str {
        &self.text[self.pos..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += ch.len_utf8();
        if ch == '\n' {
            self.line += 1;
        }
        Some(ch)
    }

    fn bump_many(&mut self, count: usize) {
        for _ in 0..count {
            self.bump();
        }
    }

    fn skip_whitespace(&mut self) {
        while matches!(self.peek(), Some(ch) if ch.is_whitespace()) {
            self.bump();
        }
    }

    /// Consume a comment body; the opening `<` is already consumed and
    /// `rest()` starts with `!--`.
    fn skip_comment(&mut self, line: usize) -> Result<(), DescriptorError> {
        self.bump_many(3);
        while !self.rest().starts_with("-->") {
            if self.bump().is_none() {
                return Err(DescriptorError::new(line, "unterminated comment"));
            }
        }
        self.bump_many(3);
        Ok(())
    }

    /// Next tag in the document, skipping text, comments and declarations.
    /// Returns `None` at the end of input.
    fn next_tag(&mut self) -> Result<Option<Tag>, DescriptorError> {
        loop {
            while let Some(ch) = self.peek() {
                if ch == '<' {
                    break;
                }
                self.bump();
            }
            if self.peek().is_none() {
                return Ok(None);
            }

            let line = self.line;
            self.bump(); // '<'

            if self.rest().starts_with("!--") {
                self.skip_comment(line)?;
                continue;
            }
            if self.rest().starts_with('?') {
                self.bump();
                while !self.rest().starts_with("?>") {
                    if self.bump().is_none() {
                        return Err(DescriptorError::new(
                            line,
                            "unterminated processing instruction",
                        ));
                    }
                }
                self.bump_many(2);
                continue;
            }
            if self.rest().starts_with('!') {
                // <!DOCTYPE ...> and other declarations: skip to '>'.
                while let Some(ch) = self.bump() {
                    if ch == '>' {
                        break;
                    }
                }
                continue;
            }

            let closing = self.rest().starts_with('/');
            if closing {
                self.bump();
            }
            self.skip_whitespace();

            let mut name = String::new();
            while let Some(ch) = self.peek() {
                if ch.is_alphanumeric() || matches!(ch, '_' | '-' | '.' | ':') {
                    name.push(ch);
                    self.bump();
                } else {
                    break;
                }
            }
            if name.is_empty() {
                return Err(DescriptorError::new(line, "expected a tag name after '<'"));
            }

            let mut attrs = Vec::new();
            let self_closing;
            loop {
                self.skip_whitespace();
                match self.peek() {
                    None => {
                        return Err(DescriptorError::new(
                            line,
                            format!("unterminated <{name}> tag"),
                        ))
                    }
                    Some('>') => {
                        self.bump();
                        self_closing = false;
                        break;
                    }
                    Some('/') => {
                        self.bump();
                        self.skip_whitespace();
                        if self.peek() == Some('>') {
                            self.bump();
                            self_closing = true;
                            break;
                        }
                        return Err(DescriptorError::new(
                            line,
                            format!("expected '>' after '/' in <{name}>"),
                        ));
                    }
                    Some(_) => {
                        if closing {
                            return Err(DescriptorError::new(
                                line,
                                format!("unexpected content in closing tag </{name}>"),
                            ));
                        }
                        let attr_line = self.line;
                        let mut key = String::new();
                        while let Some(ch) = self.peek() {
                            if ch.is_whitespace() || ch == '=' || ch == '>' || ch == '/' {
                                break;
                            }
                            key.push(ch);
                            self.bump();
                        }
                        if key.is_empty() {
                            return Err(DescriptorError::new(attr_line, "expected an attribute name"));
                        }
                        self.skip_whitespace();

                        let mut value = String::new();
                        if self.peek() == Some('=') {
                            self.bump();
                            self.skip_whitespace();
                            match self.peek() {
                                Some(quote @ ('"' | '\'')) => {
                                    self.bump();
                                    loop {
                                        match self.peek() {
                                            None => {
                                                return Err(DescriptorError::new(
                                                    attr_line,
                                                    format!("unterminated value for attribute `{key}`"),
                                                ))
                                            }
                                            Some(ch) if ch == quote => {
                                                self.bump();
                                                break;
                                            }
                                            Some(ch) => {
                                                value.push(ch);
                                                self.bump();
                                            }
                                        }
                                    }
                                }
                                Some(_) => {
                                    while let Some(ch) = self.peek() {
                                        if ch.is_whitespace() || ch == '>' || ch == '/' {
                                            break;
                                        }
                                        value.push(ch);
                                        self.bump();
                                    }
                                }
                                None => {
                                    return Err(DescriptorError::new(
                                        attr_line,
                                        format!("missing value for attribute `{key}`"),
                                    ))
                                }
                            }
                        }
                        attrs.push((key, decode_entities(&value)));
                    }
                }
            }
            return Ok(Some(Tag {
                name,
                attrs,
                closing,
                self_closing,
                line,
            }));
        }
    }

    /// Read text content up to `</name>`.
    fn read_text_until_close(&mut self, name: &str) -> Result<String, DescriptorError> {
        let start_line = self.line;
        let mut out = String::new();
        loop {
            match self.peek() {
                None => {
                    return Err(DescriptorError::new(
                        start_line,
                        format!("missing </{name}>"),
                    ))
                }
                Some('<') => {
                    let tag_line = self.line;
                    self.bump();

                    if self.rest().starts_with("!--") {
                        self.skip_comment(tag_line)?;
                        continue;
                    }
                    if self.rest().starts_with("![CDATA[") {
                        self.bump_many(8);
                        while !self.rest().starts_with("]]>") {
                            match self.bump() {
                                // Escape '&' so the final entity pass restores
                                // the CDATA text exactly as written.
                                Some('&') => out.push_str("&amp;"),
                                Some(ch) => out.push(ch),
                                None => {
                                    return Err(DescriptorError::new(
                                        tag_line,
                                        "unterminated CDATA section",
                                    ))
                                }
                            }
                        }
                        self.bump_many(3);
                        continue;
                    }
                    if self.rest().starts_with('/') {
                        self.bump();
                        self.skip_whitespace();
                        let mut close = String::new();
                        while let Some(ch) = self.peek() {
                            if ch.is_alphanumeric() || matches!(ch, '_' | '-' | '.' | ':') {
                                close.push(ch);
                                self.bump();
                            } else {
                                break;
                            }
                        }
                        self.skip_whitespace();
                        if self.peek() != Some('>') {
                            return Err(DescriptorError::new(
                                self.line,
                                "expected '>' in closing tag",
                            ));
                        }
                        self.bump();
                        if close == name {
                            return Ok(decode_entities(&out));
                        }
                        return Err(DescriptorError::new(
                            tag_line,
                            format!("expected </{name}>, found </{close}>"),
                        ));
                    }
                    return Err(DescriptorError::new(
                        tag_line,
                        format!("unexpected element inside <{name}>"),
                    ));
                }
                Some(ch) => {
                    out.push(ch);
                    self.bump();
                }
            }
        }
    }

    /// Skip everything up to and including the matching close of `name`.
    fn skip_subtree(&mut self, name: &str) -> Result<(), DescriptorError> {
        let mut stack = vec![name.to_string()];
        while let Some(tag) = self.next_tag()? {
            if tag.self_closing {
                continue;
            }
            if tag.closing {
                match stack.pop() {
                    Some(open) if open == tag.name => {}
                    Some(open) => {
                        return Err(DescriptorError::new(
                            tag.line,
                            format!("expected </{open}>, found </{}>", tag.name),
                        ))
                    }
                    None => {
                        return Err(DescriptorError::new(
                            tag.line,
                            format!("unexpected </{}>", tag.name),
                        ))
                    }
                }
                if stack.is_empty() {
                    return Ok(());
                }
            } else {
                stack.push(tag.name);
            }
        }
        Err(DescriptorError::new(
            self.line,
            format!("missing </{name}>"),
        ))
    }
}

/// Decode XML character references. Unknown or malformed references are kept
/// literally instead of being dropped.
fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(index) = rest.find('&') {
        out.push_str(&rest[..index]);
        let after = &rest[index..];
        let decoded = after.find(';').and_then(|end| {
            let entity = &after[1..end];
            let ch = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                    u32::from_str_radix(&entity[2..], 16).ok().and_then(char::from_u32)
                }
                _ if entity.starts_with('#') => entity[1..]
                    .parse::<u32>()
                    .ok()
                    .and_then(char::from_u32),
                _ => None,
            };
            ch.map(|ch| (ch, end))
        });
        match decoded {
            Some((ch, end)) => {
                out.push(ch);
                rest = &after[end + 1..];
            }
            None => {
                out.push('&');
                rest = &after[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Parse an `<idea-plugin>` descriptor.
///
/// See the module documentation for the accepted subset. Unknown elements are
/// skipped with their subtree. Errors carry the 1-based line where the problem
/// was detected; malformed input always returns an error instead of panicking.
pub fn parse_descriptor(xml: &str) -> Result<PluginDescriptor, DescriptorError> {
    let mut parser = Parser::new(xml);
    let mut descriptor = PluginDescriptor::default();
    let mut root_open = false;

    while let Some(tag) = parser.next_tag()? {
        if tag.closing {
            if tag.name == "idea-plugin" {
                root_open = false;
                break;
            }
            return Err(DescriptorError::new(
                tag.line,
                format!("unexpected </{}>", tag.name),
            ));
        }

        if tag.name == "idea-plugin" {
            if tag.self_closing {
                root_open = false;
                break;
            }
            root_open = true;
            continue;
        }

        match tag.name.as_str() {
            "id" | "name" | "version" | "vendor" | "depends" | "incompatible-with" => {
                if tag.self_closing {
                    continue;
                }
                let text = parser.read_text_until_close(&tag.name)?;
                let text = text.trim();
                match tag.name.as_str() {
                    "id" => descriptor.id = text.to_string(),
                    "name" => descriptor.name = text.to_string(),
                    "version" => descriptor.version = text.to_string(),
                    "vendor" => descriptor.vendor = text.to_string(),
                    "depends" => {
                        if !text.is_empty() {
                            let optional = tag.attrs.iter().any(|(key, value)| {
                                key == "optional" && value.eq_ignore_ascii_case("true")
                            });
                            if !descriptor.depends.iter().any(|dep| dep.id.as_str() == text) {
                                descriptor.depends.push(Dependency {
                                    id: text.to_string(),
                                    optional,
                                });
                            }
                        }
                    }
                    "incompatible-with" => {
                        if !text.is_empty()
                            && !descriptor
                                .incompatible_with
                                .iter()
                                .any(|other| other.as_str() == text)
                        {
                            descriptor.incompatible_with.push(text.to_string());
                        }
                    }
                    _ => unreachable!(),
                }
            }
            "idea-version" => {
                for (key, value) in &tag.attrs {
                    let value = value.trim();
                    if value.is_empty() {
                        continue;
                    }
                    match key.as_str() {
                        "since-build" => descriptor.build_range.since = Some(value.to_string()),
                        "until-build" => descriptor.build_range.until = Some(value.to_string()),
                        _ => {}
                    }
                }
                if !tag.self_closing {
                    // The element normally carries only attributes.
                    let _ = parser.read_text_until_close("idea-version")?;
                }
            }
            _ => {
                if !tag.self_closing {
                    parser.skip_subtree(&tag.name)?;
                }
            }
        }
    }

    if root_open {
        return Err(DescriptorError::new(
            parser.line,
            "missing </idea-plugin>",
        ));
    }
    if descriptor.id.is_empty() {
        return Err(DescriptorError::new(1, "missing <id>"));
    }
    if descriptor.name.is_empty() {
        descriptor.name = descriptor.id.clone();
    }
    if descriptor.version.is_empty() {
        descriptor.version = "0".to_string();
    }
    Ok(descriptor)
}

// ---------------------------------------------------------------------------
// Registry and lifecycle
// ---------------------------------------------------------------------------

/// Whether an installed plugin would actually load.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginState {
    /// Enabled, compatible, dependencies resolved.
    Enabled,
    /// Turned off by the user.
    Disabled,
    /// The IDE build is outside the plugin's `<idea-version>` range.
    Incompatible,
    /// Enabled but a dependency is missing/disabled or another enabled
    /// plugin conflicts with it.
    Broken,
}

impl PluginState {
    /// Lower-case label for a UI.
    pub fn label(self) -> &'static str {
        match self {
            PluginState::Enabled => "enabled",
            PluginState::Disabled => "disabled",
            PluginState::Incompatible => "incompatible",
            PluginState::Broken => "broken",
        }
    }
}

/// One plugin in the registry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledPlugin {
    /// Parsed descriptor.
    pub descriptor: PluginDescriptor,
    /// User preference; see [`PluginRegistry::state`] for whether it loads.
    pub enabled: bool,
    /// Bundled plugins ship with the IDE and cannot be uninstalled.
    pub bundled: bool,
}

/// Errors from descriptor-independent lifecycle operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LifecycleError {
    /// No plugin with that id is installed.
    UnknownPlugin(String),
    /// A plugin with that id is already installed.
    DuplicatePlugin(String),
    /// The descriptor has no usable id.
    InvalidDescriptor(String),
    /// A required dependency is not installed.
    MissingDependency { plugin: String, dependency: String },
    /// A required dependency is installed but disabled.
    DisabledDependency { plugin: String, dependency: String },
    /// The IDE build is outside the plugin's supported range.
    Incompatible { plugin: String, build: String },
    /// Another enabled plugin declares an incompatibility.
    Conflict { plugin: String, other: String },
    /// The dependency graph contains a cycle.
    Cycle(Vec<String>),
    /// Other installed plugins require the plugin.
    HasDependents {
        plugin: String,
        dependents: Vec<String>,
    },
    /// Bundled plugins cannot be uninstalled.
    Bundled(String),
}

impl fmt::Display for LifecycleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LifecycleError::UnknownPlugin(id) => {
                write!(f, "plugin `{id}` is not installed")
            }
            LifecycleError::DuplicatePlugin(id) => {
                write!(f, "plugin `{id}` is already installed")
            }
            LifecycleError::InvalidDescriptor(reason) => {
                write!(f, "invalid plugin descriptor: {reason}")
            }
            LifecycleError::MissingDependency { plugin, dependency } => write!(
                f,
                "plugin `{plugin}` requires `{dependency}`, which is not installed"
            ),
            LifecycleError::DisabledDependency { plugin, dependency } => write!(
                f,
                "plugin `{plugin}` requires `{dependency}`, which is disabled"
            ),
            LifecycleError::Incompatible { plugin, build } => {
                write!(f, "plugin `{plugin}` does not support IDE build `{build}`")
            }
            LifecycleError::Conflict { plugin, other } => {
                write!(f, "plugin `{plugin}` conflicts with enabled plugin `{other}`")
            }
            LifecycleError::Cycle(ids) => {
                write!(f, "plugin dependency cycle among: {}", ids.join(", "))
            }
            LifecycleError::HasDependents { plugin, dependents } => {
                write!(f, "plugin `{plugin}` is required by: {}", dependents.join(", "))
            }
            LifecycleError::Bundled(id) => {
                write!(f, "bundled plugin `{id}` cannot be uninstalled")
            }
        }
    }
}

impl std::error::Error for LifecycleError {}

/// The installed plugin set and the IDE build it runs against.
#[derive(Debug, Clone, Default)]
pub struct PluginRegistry {
    plugins: BTreeMap<String, InstalledPlugin>,
    build: String,
}

impl PluginRegistry {
    /// A registry for one IDE build, e.g. `AI-243.21565.63`.
    pub fn new(ide_build: &str) -> Self {
        Self {
            plugins: BTreeMap::new(),
            build: ide_build.to_string(),
        }
    }

    /// The IDE build this registry checks compatibility against.
    pub fn ide_build(&self) -> &str {
        &self.build
    }

    /// Number of installed plugins.
    pub fn len(&self) -> usize {
        self.plugins.len()
    }

    /// Whether no plugin is installed.
    pub fn is_empty(&self) -> bool {
        self.plugins.is_empty()
    }

    /// The installed plugin with `id`.
    pub fn get(&self, id: &str) -> Option<&InstalledPlugin> {
        self.plugins.get(id)
    }

    /// All ids, sorted.
    pub fn ids(&self) -> Vec<&str> {
        self.plugins.keys().map(String::as_str).collect()
    }

    /// Iterate over installed plugins in id order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &InstalledPlugin)> {
        self.plugins
            .iter()
            .map(|(id, plugin)| (id.as_str(), plugin))
    }

    /// Whether the plugin is installed and enabled (a user preference, not a
    /// guarantee that it loads - use [`Self::state`] for that).
    pub fn is_enabled(&self, id: &str) -> bool {
        self.plugins.get(id).map(|plugin| plugin.enabled).unwrap_or(false)
    }

    /// Install a downloaded plugin, enabled by default.
    pub fn install(&mut self, descriptor: PluginDescriptor) -> Result<(), LifecycleError> {
        self.insert(descriptor, false)
    }

    /// Install a plugin that ships with the IDE.
    pub fn install_bundled(&mut self, descriptor: PluginDescriptor) -> Result<(), LifecycleError> {
        self.insert(descriptor, true)
    }

    fn insert(
        &mut self,
        descriptor: PluginDescriptor,
        bundled: bool,
    ) -> Result<(), LifecycleError> {
        let id = descriptor.id.trim().to_string();
        if id.is_empty() {
            return Err(LifecycleError::InvalidDescriptor(
                "plugin id must not be empty".to_string(),
            ));
        }
        if self.plugins.contains_key(&id) {
            return Err(LifecycleError::DuplicatePlugin(id));
        }
        let mut descriptor = descriptor;
        descriptor.id = id.clone();
        self.plugins.insert(
            id,
            InstalledPlugin {
                descriptor,
                enabled: true,
                bundled,
            },
        );
        Ok(())
    }

    /// Replace the descriptor of an installed plugin, keeping its enabled and
    /// bundled flags.
    pub fn update(&mut self, descriptor: PluginDescriptor) -> Result<(), LifecycleError> {
        let id = descriptor.id.trim().to_string();
        if id.is_empty() {
            return Err(LifecycleError::InvalidDescriptor(
                "plugin id must not be empty".to_string(),
            ));
        }
        let existing = self
            .plugins
            .get_mut(&id)
            .ok_or_else(|| LifecycleError::UnknownPlugin(id.clone()))?;
        let enabled = existing.enabled;
        let bundled = existing.bundled;
        let mut descriptor = descriptor;
        descriptor.id = id;
        *existing = InstalledPlugin {
            descriptor,
            enabled,
            bundled,
        };
        Ok(())
    }

    /// Remove a plugin. Refused for bundled plugins and while any other
    /// installed plugin requires it.
    pub fn uninstall(&mut self, id: &str) -> Result<InstalledPlugin, LifecycleError> {
        let plugin = self
            .plugins
            .get(id)
            .ok_or_else(|| LifecycleError::UnknownPlugin(id.to_string()))?;
        if plugin.bundled {
            return Err(LifecycleError::Bundled(id.to_string()));
        }
        let dependents: Vec<String> = self
            .plugins
            .iter()
            .filter(|(other, installed)| {
                other.as_str() != id
                    && installed
                        .descriptor
                        .depends
                        .iter()
                        .any(|dep| !dep.optional && dep.id == id)
            })
            .map(|(other, _)| other.clone())
            .collect();
        if !dependents.is_empty() {
            return Err(LifecycleError::HasDependents {
                plugin: id.to_string(),
                dependents,
            });
        }
        Ok(self.plugins.remove(id).expect("checked above"))
    }

    /// Enable a plugin after checking compatibility, dependencies and
    /// conflicts. Dependencies are not enabled implicitly.
    pub fn enable(&mut self, id: &str) -> Result<(), LifecycleError> {
        let plugin = self
            .plugins
            .get(id)
            .ok_or_else(|| LifecycleError::UnknownPlugin(id.to_string()))?;
        if !plugin.descriptor.build_range.matches(&self.build) {
            return Err(LifecycleError::Incompatible {
                plugin: id.to_string(),
                build: self.build.clone(),
            });
        }
        if let Some(dependency) = self.missing_dependencies(id).into_iter().next() {
            return Err(LifecycleError::MissingDependency {
                plugin: id.to_string(),
                dependency,
            });
        }
        if let Some(dependency) = self.disabled_dependencies(id).into_iter().next() {
            return Err(LifecycleError::DisabledDependency {
                plugin: id.to_string(),
                dependency,
            });
        }
        if let Some(other) = self.conflicts(id).into_iter().next() {
            return Err(LifecycleError::Conflict {
                plugin: id.to_string(),
                other,
            });
        }
        self.plugins
            .get_mut(id)
            .expect("checked above")
            .enabled = true;
        Ok(())
    }

    /// Disable a plugin and everything that requires it, directly or
    /// transitively. Returns the ids that changed, sorted. An already disabled
    /// plugin changes nothing and returns an empty list.
    pub fn disable(&mut self, id: &str) -> Result<Vec<String>, LifecycleError> {
        if !self.plugins.contains_key(id) {
            return Err(LifecycleError::UnknownPlugin(id.to_string()));
        }

        let mut affected: BTreeSet<String> = BTreeSet::new();
        let mut queue = vec![id.to_string()];
        while let Some(current) = queue.pop() {
            if !affected.insert(current.clone()) {
                continue;
            }
            for (other, installed) in &self.plugins {
                if other != &current
                    && installed
                        .descriptor
                        .depends
                        .iter()
                        .any(|dep| !dep.optional && dep.id == current)
                {
                    queue.push(other.clone());
                }
            }
        }

        let mut changed = Vec::new();
        for plugin_id in affected {
            if let Some(installed) = self.plugins.get_mut(&plugin_id) {
                if installed.enabled {
                    installed.enabled = false;
                    changed.push(plugin_id);
                }
            }
        }
        Ok(changed)
    }

    /// Required dependency ids that are not installed.
    pub fn missing_dependencies(&self, id: &str) -> Vec<String> {
        let Some(plugin) = self.plugins.get(id) else {
            return Vec::new();
        };
        plugin
            .descriptor
            .depends
            .iter()
            .filter(|dep| !dep.optional && !self.plugins.contains_key(&dep.id))
            .map(|dep| dep.id.clone())
            .collect()
    }

    /// Required dependency ids that are installed but disabled.
    pub fn disabled_dependencies(&self, id: &str) -> Vec<String> {
        let Some(plugin) = self.plugins.get(id) else {
            return Vec::new();
        };
        plugin
            .descriptor
            .depends
            .iter()
            .filter(|dep| {
                !dep.optional
                    && self
                        .plugins
                        .get(&dep.id)
                        .map(|installed| !installed.enabled)
                        .unwrap_or(false)
            })
            .map(|dep| dep.id.clone())
            .collect()
    }

    /// Enabled plugins that declare an incompatibility with `id`, or that
    /// `id` declares incompatible. Sorted.
    pub fn conflicts(&self, id: &str) -> Vec<String> {
        let Some(plugin) = self.plugins.get(id) else {
            return Vec::new();
        };
        let mut conflicts: BTreeSet<String> = BTreeSet::new();
        for other in &plugin.descriptor.incompatible_with {
            if other.as_str() != id && self.is_enabled(other) {
                conflicts.insert(other.clone());
            }
        }
        for (other_id, installed) in &self.plugins {
            if other_id.as_str() != id
                && installed.enabled
                && installed
                    .descriptor
                    .incompatible_with
                    .iter()
                    .any(|other| other.as_str() == id)
            {
                conflicts.insert(other_id.clone());
            }
        }
        conflicts.into_iter().collect()
    }

    /// The effective state of an installed plugin.
    pub fn state(&self, id: &str) -> Option<PluginState> {
        let plugin = self.plugins.get(id)?;
        if !plugin.descriptor.build_range.matches(&self.build) {
            return Some(PluginState::Incompatible);
        }
        if !plugin.enabled {
            return Some(PluginState::Disabled);
        }
        if !self.missing_dependencies(id).is_empty()
            || !self.disabled_dependencies(id).is_empty()
            || !self.conflicts(id).is_empty()
        {
            return Some(PluginState::Broken);
        }
        Some(PluginState::Enabled)
    }

    /// Enabled plugins in the order they must start: dependencies before
    /// dependents, ties broken by id so the result is deterministic.
    ///
    /// Fails when an enabled plugin is incompatible, has a missing or
    /// disabled required dependency, conflicts with another, or when the
    /// graph contains a cycle.
    pub fn load_order(&self) -> Result<Vec<String>, LifecycleError> {
        let enabled: Vec<String> = self
            .plugins
            .iter()
            .filter(|(_, plugin)| plugin.enabled)
            .map(|(id, _)| id.clone())
            .collect();

        for id in &enabled {
            let plugin = &self.plugins[id];
            if !plugin.descriptor.build_range.matches(&self.build) {
                return Err(LifecycleError::Incompatible {
                    plugin: id.clone(),
                    build: self.build.clone(),
                });
            }
            for dep in &plugin.descriptor.depends {
                match self.plugins.get(&dep.id) {
                    None if !dep.optional => {
                        return Err(LifecycleError::MissingDependency {
                            plugin: id.clone(),
                            dependency: dep.id.clone(),
                        })
                    }
                    Some(installed) if !dep.optional && !installed.enabled => {
                        return Err(LifecycleError::DisabledDependency {
                            plugin: id.clone(),
                            dependency: dep.id.clone(),
                        })
                    }
                    _ => {}
                }
            }
            if let Some(other) = self.conflicts(id).into_iter().next() {
                return Err(LifecycleError::Conflict {
                    plugin: id.clone(),
                    other,
                });
            }
        }

        // Kahn's algorithm over enabled plugins; a dependency edge points from
        // the dependency to the plugin that needs it.
        let mut adjacency: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        let mut indegree: BTreeMap<&str, usize> =
            enabled.iter().map(|id| (id.as_str(), 0)).collect();
        for id in &enabled {
            for dep in &self.plugins[id].descriptor.depends {
                if self.is_enabled(&dep.id) {
                    adjacency.entry(dep.id.as_str()).or_default().push(id.as_str());
                    *indegree.get_mut(id.as_str()).expect("enabled id") += 1;
                }
            }
        }

        let mut ready: BTreeSet<&str> = indegree
            .iter()
            .filter(|(_, degree)| **degree == 0)
            .map(|(id, _)| *id)
            .collect();
        let mut order: Vec<String> = Vec::new();
        while let Some(id) = ready.pop_first() {
            order.push(id.to_string());
            if let Some(dependents) = adjacency.get(id) {
                for dependent in dependents {
                    let degree = indegree
                        .get_mut(dependent)
                        .expect("every enabled plugin has an indegree");
                    *degree -= 1;
                    if *degree == 0 {
                        ready.insert(dependent);
                    }
                }
            }
        }

        if order.len() != enabled.len() {
            let ordered: BTreeSet<&str> = order.iter().map(String::as_str).collect();
            let cycle: Vec<String> = enabled
                .iter()
                .filter(|id| !ordered.contains(id.as_str()))
                .cloned()
                .collect();
            return Err(LifecycleError::Cycle(cycle));
        }
        Ok(order)
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!-- A realistic Android Studio plugin descriptor. -->
<idea-plugin>
  <id>com.example.composehelper</id>
  <name>Compose Helper</name>
  <version>1.4.2</version>
  <vendor>Example Tools</vendor>
  <idea-version since-build="241" until-build="243.*"/>
  <depends>com.intellij.modules.platform</depends>
  <depends optional="true" config-file="compose-extra.xml">org.jetbrains.kotlin</depends>
  <incompatible-with>com.example.legacy</incompatible-with>
  <extensions defaultExtensionNs="com.intellij">
    <depends>not a plugin dependency</depends>
    <notificationGroup id="compose" displayType="BALLOON"/>
  </extensions>
</idea-plugin>"#;

    fn descriptor(id: &str, dependencies: &[&str]) -> PluginDescriptor {
        let mut descriptor = PluginDescriptor::new(id, id, "1.0");
        descriptor.depends = dependencies
            .iter()
            .map(|dependency| Dependency::required(dependency))
            .collect();
        descriptor
    }

    // -- descriptor parsing ------------------------------------------------

    #[test]
    fn parses_a_realistic_descriptor() {
        let plugin = parse_descriptor(SAMPLE).unwrap();
        assert_eq!(plugin.id, "com.example.composehelper");
        assert_eq!(plugin.name, "Compose Helper");
        assert_eq!(plugin.version, "1.4.2");
        assert_eq!(plugin.vendor, "Example Tools");
        assert_eq!(plugin.build_range.since.as_deref(), Some("241"));
        assert_eq!(plugin.build_range.until.as_deref(), Some("243.*"));
        assert_eq!(
            plugin.depends,
            vec![
                Dependency::required("com.intellij.modules.platform"),
                Dependency::optional("org.jetbrains.kotlin"),
            ]
        );
        assert_eq!(plugin.incompatible_with, vec!["com.example.legacy"]);
    }

    #[test]
    fn extension_subtrees_are_not_metadata() {
        let plugin = parse_descriptor(SAMPLE).unwrap();
        assert!(!plugin
            .depends
            .iter()
            .any(|dependency| dependency.id.contains("not a plugin")));
    }

    #[test]
    fn name_defaults_to_id_and_version_defaults() {
        let plugin = parse_descriptor("<id>a.b.c</id>").unwrap();
        assert_eq!(plugin.name, "a.b.c");
        assert_eq!(plugin.version, "0");
        assert!(plugin.depends.is_empty());
    }

    #[test]
    fn accepts_a_fragment_without_the_root_element() {
        let plugin = parse_descriptor("<id>a.b</id><depends>x</depends>").unwrap();
        assert_eq!(plugin.id, "a.b");
        assert_eq!(plugin.depends, vec![Dependency::required("x")]);
    }

    #[test]
    fn accepts_bom_crlf_and_comments() {
        let text = "\u{feff}<idea-plugin>\r\n<!-- header -->\r\n<id>a</id>\r\n</idea-plugin>\r\n";
        let plugin = parse_descriptor(text).unwrap();
        assert_eq!(plugin.id, "a");
    }

    #[test]
    fn attributes_may_span_lines_and_use_single_quotes() {
        let text = "<idea-plugin>\n<id>a</id>\n<idea-version\n  since-build='241'\n  until-build=\"243.*\"\n/>\n</idea-plugin>";
        let plugin = parse_descriptor(text).unwrap();
        assert_eq!(plugin.build_range, BuildRange::new(Some("241"), Some("243.*")));
    }

    #[test]
    fn entities_are_decoded() {
        let plugin = parse_descriptor("<id>a</id><name>A &amp; B &#65;&#x42;</name>").unwrap();
        assert_eq!(plugin.name, "A & B AB");
    }

    #[test]
    fn unknown_entities_are_kept_literally() {
        let plugin = parse_descriptor("<id>a</id><name>x &bogus; y &amp;</name>").unwrap();
        assert_eq!(plugin.name, "x &bogus; y &");
    }

    #[test]
    fn cdata_is_text() {
        let plugin =
            parse_descriptor("<id>a</id><name><![CDATA[Raw <name> & more]]></name>").unwrap();
        assert_eq!(plugin.name, "Raw <name> & more");
    }

    #[test]
    fn unicode_ids_survive() {
        let plugin = parse_descriptor("<id>héllo→.plugin</id>").unwrap();
        assert_eq!(plugin.id, "héllo→.plugin");
    }

    #[test]
    fn duplicate_dependencies_are_collapsed() {
        let plugin = parse_descriptor(
            "<id>a</id><depends>x</depends><depends>x</depends><depends optional=\"true\">x</depends>",
        )
        .unwrap();
        assert_eq!(plugin.depends, vec![Dependency::required("x")]);
    }

    #[test]
    fn missing_id_is_an_error() {
        let error = parse_descriptor("<idea-plugin><name>x</name></idea-plugin>").unwrap_err();
        assert!(error.message.contains("id"), "{error}");
        assert_eq!(error.line, 1);
    }

    #[test]
    fn empty_input_is_an_error() {
        assert!(parse_descriptor("").is_err());
    }

    #[test]
    fn unclosed_root_is_an_error() {
        let error = parse_descriptor("<idea-plugin><id>a</id>").unwrap_err();
        assert!(error.message.contains("idea-plugin"), "{error}");
    }

    #[test]
    fn unclosed_field_is_an_error() {
        let error = parse_descriptor("<idea-plugin><id>a</idea-plugin>").unwrap_err();
        assert!(error.message.contains("id"), "{error}");
    }

    #[test]
    fn mismatched_closing_tag_is_an_error() {
        let error = parse_descriptor("<id>a</name>").unwrap_err();
        assert!(error.message.contains("name"), "{error}");
    }

    #[test]
    fn nested_element_inside_a_field_is_an_error() {
        assert!(parse_descriptor("<id>a<id></id>").is_err());
    }

    #[test]
    fn unterminated_attribute_is_an_error() {
        assert!(
            parse_descriptor("<idea-plugin><depends optional=\"true>a</depends></idea-plugin>")
                .is_err()
        );
    }

    #[test]
    fn unterminated_comment_is_an_error() {
        assert!(parse_descriptor("<!-- no end").is_err());
    }

    #[test]
    fn malformed_input_never_panics() {
        let nasty = [
            "<",
            "</",
            "<a",
            "<a ",
            "<a b",
            "<a b=",
            "<a b='",
            "<a b=\"",
            "<!--",
            "<![CDATA[",
            "<idea-plugin><id>a</id></idea-plugin><",
            "\u{feff}",
            "<a>&",
            "<a>&#;",
            "<a>&#xZZ;</a>",
            "\0<id>a</id>",
            "<idea-plugin><id>a<![CDATA[</id>",
        ];
        for text in nasty {
            let _ = parse_descriptor(text);
        }
    }

    // -- build ranges ------------------------------------------------------

    #[test]
    fn build_range_matches_plain_bounds() {
        let range = BuildRange::new(Some("241"), Some("243.21565"));
        assert!(range.matches("241"));
        assert!(range.matches("242.1.2"));
        assert!(range.matches("243.21565"));
        assert!(!range.matches("240.9"));
        assert!(!range.matches("243.21566"));
    }

    #[test]
    fn until_wildcard_matches_any_suffix() {
        let range = BuildRange::new(Some("241"), Some("243.*"));
        assert!(range.matches("AI-243.21565.63"));
        assert!(range.matches("243.0"));
        assert!(!range.matches("244.1"));
    }

    #[test]
    fn product_prefix_is_ignored() {
        let range = BuildRange::new(Some("243"), None);
        assert!(range.matches("AI-243.21565.63"));
        assert!(!range.matches("AI-242.1"));
    }

    #[test]
    fn malformed_bounds_are_ignored() {
        let range = BuildRange::new(Some("not-a-number"), Some(""));
        assert!(range.matches("243.1"));
        assert!(BuildRange::default().matches("anything"));
        assert!(!BuildRange::new(Some("241"), None).matches(""));
    }

    // -- registry and lifecycle -------------------------------------------

    #[test]
    fn install_defaults_to_enabled() {
        let mut registry = PluginRegistry::new("243.1");
        registry.install(descriptor("a", &[])).unwrap();
        assert_eq!(registry.state("a"), Some(PluginState::Enabled));
        assert_eq!(registry.load_order().unwrap(), vec!["a"]);
    }

    #[test]
    fn duplicate_install_is_rejected() {
        let mut registry = PluginRegistry::new("243.1");
        registry.install(descriptor("a", &[])).unwrap();
        assert_eq!(
            registry.install(descriptor("a", &[])),
            Err(LifecycleError::DuplicatePlugin("a".to_string()))
        );
    }

    #[test]
    fn empty_id_is_rejected() {
        let mut registry = PluginRegistry::new("243.1");
        assert!(matches!(
            registry.install(PluginDescriptor::default()),
            Err(LifecycleError::InvalidDescriptor(_))
        ));
    }

    #[test]
    fn disable_and_reenable_a_plugin() {
        let mut registry = PluginRegistry::new("243.1");
        registry.install(descriptor("a", &[])).unwrap();
        assert_eq!(registry.disable("a").unwrap(), vec!["a"]);
        assert_eq!(registry.state("a"), Some(PluginState::Disabled));
        assert!(registry.load_order().unwrap().is_empty());
        registry.enable("a").unwrap();
        assert_eq!(registry.state("a"), Some(PluginState::Enabled));
    }

    #[test]
    fn load_order_puts_dependencies_first() {
        let mut registry = PluginRegistry::new("243.1");
        registry.install(descriptor("c", &["b"])).unwrap();
        registry.install(descriptor("b", &["a"])).unwrap();
        registry.install(descriptor("a", &[])).unwrap();
        assert_eq!(registry.load_order().unwrap(), vec!["a", "b", "c"]);
    }

    #[test]
    fn optional_dependency_may_be_absent() {
        let mut plugin = descriptor("a", &[]);
        plugin.depends.push(Dependency::optional("missing"));
        let mut registry = PluginRegistry::new("243.1");
        registry.install(plugin).unwrap();
        assert_eq!(registry.load_order().unwrap(), vec!["a"]);
    }

    #[test]
    fn missing_required_dependency_blocks_the_load_order() {
        let mut registry = PluginRegistry::new("243.1");
        registry.install(descriptor("a", &["missing"])).unwrap();
        assert_eq!(registry.state("a"), Some(PluginState::Broken));
        assert_eq!(
            registry.load_order(),
            Err(LifecycleError::MissingDependency {
                plugin: "a".to_string(),
                dependency: "missing".to_string(),
            })
        );
    }

    #[test]
    fn disabled_required_dependency_blocks_the_load_order() {
        let mut registry = PluginRegistry::new("243.1");
        registry.install(descriptor("b", &[])).unwrap();
        registry.disable("b").unwrap();
        registry.install(descriptor("a", &["b"])).unwrap();
        assert_eq!(
            registry.load_order(),
            Err(LifecycleError::DisabledDependency {
                plugin: "a".to_string(),
                dependency: "b".to_string(),
            })
        );
        assert!(matches!(
            registry.enable("a"),
            Err(LifecycleError::DisabledDependency { .. })
        ));
    }

    #[test]
    fn dependency_cycles_are_reported() {
        let mut registry = PluginRegistry::new("243.1");
        registry.install(descriptor("a", &["b"])).unwrap();
        registry.install(descriptor("b", &["a"])).unwrap();
        match registry.load_order() {
            Err(LifecycleError::Cycle(ids)) => assert_eq!(ids, vec!["a", "b"]),
            other => panic!("expected a cycle, got {other:?}"),
        }
    }

    #[test]
    fn disabling_cascades_to_dependents() {
        let mut registry = PluginRegistry::new("243.1");
        registry.install(descriptor("a", &[])).unwrap();
        registry.install(descriptor("b", &["a"])).unwrap();
        registry.install(descriptor("c", &["b"])).unwrap();
        assert_eq!(registry.disable("a").unwrap(), vec!["a", "b", "c"]);
        assert!(!registry.is_enabled("b"));
        assert!(!registry.is_enabled("c"));
    }

    #[test]
    fn uninstall_refuses_when_others_depend() {
        let mut registry = PluginRegistry::new("243.1");
        registry.install(descriptor("a", &[])).unwrap();
        registry.install(descriptor("b", &["a"])).unwrap();
        assert_eq!(
            registry.uninstall("a"),
            Err(LifecycleError::HasDependents {
                plugin: "a".to_string(),
                dependents: vec!["b".to_string()],
            })
        );
        assert_eq!(registry.uninstall("b").unwrap().descriptor.id, "b");
        assert!(registry.uninstall("a").is_ok());
    }

    #[test]
    fn bundled_plugins_cannot_be_uninstalled() {
        let mut registry = PluginRegistry::new("243.1");
        registry.install_bundled(descriptor("platform", &[])).unwrap();
        assert_eq!(
            registry.uninstall("platform"),
            Err(LifecycleError::Bundled("platform".to_string()))
        );
    }

    #[test]
    fn incompatible_plugins_do_not_load() {
        let mut plugin = descriptor("a", &[]);
        plugin.build_range = BuildRange::new(Some("300"), None);
        let mut registry = PluginRegistry::new("243.1");
        registry.install(plugin).unwrap();
        assert_eq!(registry.state("a"), Some(PluginState::Incompatible));
        assert!(matches!(
            registry.load_order(),
            Err(LifecycleError::Incompatible { .. })
        ));
        assert!(matches!(
            registry.enable("a"),
            Err(LifecycleError::Incompatible { .. })
        ));
    }

    #[test]
    fn incompatible_with_conflicts_are_reported_both_ways() {
        let mut a = descriptor("a", &[]);
        a.incompatible_with.push("b".to_string());
        let mut registry = PluginRegistry::new("243.1");
        registry.install(a).unwrap();
        registry.install(descriptor("b", &[])).unwrap();
        assert_eq!(registry.conflicts("a"), vec!["b"]);
        assert_eq!(registry.conflicts("b"), vec!["a"]);
        assert_eq!(registry.state("a"), Some(PluginState::Broken));
        assert!(matches!(
            registry.load_order(),
            Err(LifecycleError::Conflict { .. })
        ));
    }

    #[test]
    fn update_keeps_enabled_and_bundled_flags() {
        let mut registry = PluginRegistry::new("243.1");
        registry.install_bundled(descriptor("a", &[])).unwrap();
        registry.disable("a").unwrap();
        let mut updated = descriptor("a", &[]);
        updated.version = "2.0".to_string();
        registry.update(updated).unwrap();
        let installed = registry.get("a").unwrap();
        assert_eq!(installed.descriptor.version, "2.0");
        assert!(!installed.enabled);
        assert!(installed.bundled);
    }

    #[test]
    fn update_unknown_plugin_is_an_error() {
        let mut registry = PluginRegistry::new("243.1");
        assert_eq!(
            registry.update(descriptor("a", &[])),
            Err(LifecycleError::UnknownPlugin("a".to_string()))
        );
    }

    #[test]
    fn unknown_plugins_are_errors() {
        let mut registry = PluginRegistry::new("243.1");
        assert_eq!(
            registry.enable("a"),
            Err(LifecycleError::UnknownPlugin("a".to_string()))
        );
        assert_eq!(
            registry.disable("a"),
            Err(LifecycleError::UnknownPlugin("a".to_string()))
        );
        assert_eq!(
            registry.uninstall("a"),
            Err(LifecycleError::UnknownPlugin("a".to_string()))
        );
        assert_eq!(registry.state("a"), None);
    }

    #[test]
    fn iteration_is_sorted_by_id() {
        let mut registry = PluginRegistry::new("243.1");
        registry.install(descriptor("b", &[])).unwrap();
        registry.install(descriptor("a", &[])).unwrap();
        assert_eq!(registry.ids(), vec!["a", "b"]);
        let order: Vec<&str> = registry.iter().map(|(id, _)| id).collect();
        assert_eq!(order, vec!["a", "b"]);
    }

    #[test]
    fn state_labels_are_stable() {
        assert_eq!(PluginState::Enabled.label(), "enabled");
        assert_eq!(PluginState::Disabled.label(), "disabled");
        assert_eq!(PluginState::Incompatible.label(), "incompatible");
        assert_eq!(PluginState::Broken.label(), "broken");
    }

    #[test]
    fn error_messages_name_the_plugin() {
        let error = LifecycleError::MissingDependency {
            plugin: "a".to_string(),
            dependency: "b".to_string(),
        };
        assert_eq!(
            error.to_string(),
            "plugin `a` requires `b`, which is not installed"
        );
    }
}
