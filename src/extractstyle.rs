//! Extract a reusable Android style from view attributes (catalog RS-527).
//!
//! The "Extract style" refactoring turns repeated styling attributes on a view
//! into a named style resource. Given a layout document and the offset of one
//! start tag, this module:
//!
//! 1. parses that start tag into attributes with their source spans,
//! 2. moves the styling attributes into a [`Style`] model,
//! 3. rewrites the tag so it references the style (`style="@style/Name"`)
//!    while keeping layout parameters, the id and any caller-listed
//!    attributes on the view,
//! 4. renders the style as `<style>`/`<item>` XML and merges it into an
//!    existing `res/values/*.xml` document.
//!
//! # Format
//!
//! A style resource is one `<style>` element inside `<resources>`:
//!
//! ```xml
//! <style name="TitleText" parent="Widget.AppCompat.TextView">
//!     <item name="android:textSize">20sp</item>
//!     <item name="android:textColor">@color/title</item>
//! </style>
//! ```
//!
//! Attribute values are kept verbatim as XML text: entities such as `&amp;`
//! survive an extraction unchanged. [`escape_attr`] and [`escape_text`] are
//! provided for callers that build values from plain text.
//!
//! All offsets are CHARACTER offsets (the editor's coordinates), never byte
//! offsets. Malformed documents surface as an [`ExtractError`]; nothing here
//! panics on arbitrary input.
//!
//! The module is std-only and self-contained, so it compiles as its own crate
//! root: `rustc --edition 2021 --test src/extractstyle.rs`.

use std::fmt;

/// One level of indentation used when rendering a style.
pub const INDENT: &str = "    ";

/// Prefix Android uses to reference a style resource.
pub const STYLE_REFERENCE_PREFIX: &str = "@style/";

/// One attribute of a start tag, with CHARACTER spans into the document.
///
/// `leading_start..end` is the attribute's full source text including the
/// whitespace before it; `value_start..value_end` is the text between the
/// quotes (equal for an empty value).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attribute {
    /// Qualified name as written, e.g. `android:textSize` or `style`.
    pub name: String,
    /// Value between the quotes, unmodified.
    pub value: String,
    /// Char offset where the whitespace before the name begins.
    pub leading_start: usize,
    /// Char offset of the first name character.
    pub name_start: usize,
    /// Char offset just after the name.
    pub name_end: usize,
    /// Char offset of the first character inside the quotes.
    pub value_start: usize,
    /// Char offset just after the last value character.
    pub value_end: usize,
    /// Char offset just after the closing quote.
    pub end: usize,
    /// Quote character used around the value (`"` or `'`).
    pub quote: char,
}

impl Attribute {
    /// Name without its namespace prefix: `android:textSize` -> `textSize`.
    pub fn local_name(&self) -> &str {
        match self.name.rsplit_once(':') {
            Some((_, local)) => local,
            None => &self.name,
        }
    }

    /// Namespace prefix, if the attribute is qualified.
    pub fn namespace(&self) -> Option<&str> {
        self.name.split_once(':').map(|(ns, _)| ns)
    }
}

/// A start tag found in a document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tag {
    /// Element name, e.g. `TextView`.
    pub name: String,
    /// Char offset of the `<`.
    pub start: usize,
    /// Char offset just past the name.
    pub name_end: usize,
    /// Char offset just after the closing `>`.
    pub end: usize,
    /// Whether the tag ended with `/>`.
    pub self_closing: bool,
    /// Attributes in source order.
    pub attributes: Vec<Attribute>,
}

/// One `<item>` of a style.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StyleItem {
    /// Qualified attribute name, e.g. `android:padding`.
    pub name: String,
    /// XML text of the value, kept verbatim.
    pub value: String,
}

/// A reusable style resource.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Style {
    /// Style name, e.g. `TitleText` or `Widget.Card`.
    pub name: String,
    /// Optional explicit parent style.
    pub parent: Option<String>,
    /// Items in declaration order.
    pub items: Vec<StyleItem>,
}

impl Style {
    /// Create an empty style. The name must be a valid Android style name.
    pub fn new(name: impl Into<String>) -> Result<Self, ExtractError> {
        let style = Style { name: name.into(), parent: None, items: Vec::new() };
        style.validate()?;
        Ok(style)
    }

    /// Check the name and parent. Called before rendering or merging.
    pub fn validate(&self) -> Result<(), ExtractError> {
        if self.name.is_empty() {
            return Err(ExtractError::EmptyStyleName);
        }
        if !is_valid_style_name(&self.name) {
            return Err(ExtractError::InvalidStyleName { name: self.name.clone() });
        }
        if let Some(parent) = &self.parent {
            if !is_valid_style_name(parent) {
                return Err(ExtractError::InvalidStyleName { name: parent.clone() });
            }
        }
        Ok(())
    }

    /// Set or clear the parent style, validating it first.
    pub fn set_parent(&mut self, parent: Option<&str>) -> Result<(), ExtractError> {
        if let Some(parent) = parent {
            if !is_valid_style_name(parent) {
                return Err(ExtractError::InvalidStyleName { name: parent.to_string() });
            }
        }
        self.parent = parent.map(str::to_string);
        Ok(())
    }

    /// Add an item. Returns `false` (and keeps the old value) on a duplicate.
    pub fn add_item(&mut self, name: &str, value: &str) -> bool {
        if self.item(name).is_some() {
            return false;
        }
        self.items.push(StyleItem { name: name.to_string(), value: value.to_string() });
        true
    }

    /// Add or overwrite an item, returning the previous value.
    pub fn set_item(&mut self, name: &str, value: &str) -> Option<String> {
        if let Some(item) = self.items.iter_mut().find(|item| item.name == name) {
            return Some(std::mem::replace(&mut item.value, value.to_string()));
        }
        self.items.push(StyleItem { name: name.to_string(), value: value.to_string() });
        None
    }

    /// Value of one item.
    pub fn item(&self, name: &str) -> Option<&str> {
        self.items.iter().find(|item| item.name == name).map(|item| item.value.as_str())
    }

    /// Remove an item, returning it when present.
    pub fn remove_item(&mut self, name: &str) -> Option<StyleItem> {
        let index = self.items.iter().position(|item| item.name == name)?;
        Some(self.items.remove(index))
    }

    /// Number of items.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Whether the style has no items.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// XML text of the style, indented by `indent`, using `\n` line endings.
    pub fn render(&self, indent: &str) -> String {
        self.render_with(indent, "\n")
    }

    /// XML text of the style with an explicit line ending.
    pub fn render_with(&self, indent: &str, eol: &str) -> String {
        let mut out = String::new();
        out.push_str(indent);
        out.push_str("<style name=\"");
        out.push_str(&escape_attr(&self.name));
        out.push('"');
        if let Some(parent) = &self.parent {
            out.push_str(" parent=\"");
            out.push_str(&escape_attr(parent));
            out.push('"');
        }
        if self.items.is_empty() {
            out.push_str(" />");
            return out;
        }
        out.push('>');
        out.push_str(eol);
        for item in &self.items {
            out.push_str(indent);
            out.push_str(INDENT);
            out.push_str("<item name=\"");
            out.push_str(&escape_attr(&item.name));
            out.push_str("\">");
            out.push_str(&item.value);
            out.push_str("</item>");
            out.push_str(eol);
        }
        out.push_str(indent);
        out.push_str("</style>");
        out
    }
}

/// A request to extract a style from one start tag.
#[derive(Clone, Copy, Debug)]
pub struct ExtractRequest<'a> {
    /// Layout document.
    pub xml: &'a str,
    /// Char offset of the tag's `<`.
    pub tag_start: usize,
    /// Name of the style to create.
    pub style_name: &'a str,
    /// Optional parent style.
    pub parent: Option<&'a str>,
    /// Extra attribute names to leave on the view (full or local name).
    pub keep: &'a [&'a str],
}

impl<'a> ExtractRequest<'a> {
    /// A request that keeps only the defaults on the view.
    pub fn new(xml: &'a str, tag_start: usize, style_name: &'a str) -> Self {
        ExtractRequest { xml, tag_start, style_name, parent: None, keep: &[] }
    }

    /// Set the style parent.
    pub fn parent(mut self, parent: &'a str) -> Self {
        self.parent = Some(parent);
        self
    }

    /// Attributes to keep on the view in addition to the defaults.
    pub fn keep(mut self, keep: &'a [&'a str]) -> Self {
        self.keep = keep;
        self
    }
}

/// Result of a successful extraction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Extraction {
    /// The layout with the tag rewritten to reference the style.
    pub layout: String,
    /// The extracted style.
    pub style: Style,
    /// Attribute names moved into the style, in source order.
    pub moved: Vec<String>,
    /// Attribute names left on the view, in source order.
    pub kept: Vec<String>,
}

impl Extraction {
    /// Short status line for the editor.
    pub fn summary(&self) -> String {
        let count = self.moved.len();
        format!(
            "Moved {} attribute{} into style {}",
            count,
            if count == 1 { "" } else { "s" },
            self.style.name
        )
    }
}

/// Why an extraction or merge failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExtractError {
    /// The offset is out of range or does not point at an opening tag.
    NoTag { at: usize },
    /// The tag or an attribute value is not terminated.
    UnclosedTag { at: usize },
    /// An attribute has no `=`, no value or an unquoted value.
    MalformedAttribute { at: usize },
    /// The style name is empty.
    EmptyStyleName,
    /// A style name or parent is not a valid Android identifier.
    InvalidStyleName { name: String },
    /// Every attribute would stay on the view, so there is nothing to move.
    NothingToExtract { at: usize },
    /// The values document has no `<resources>` element.
    MissingResources,
    /// A `<style>` element has no closing tag.
    UnclosedStyle { at: usize },
}

impl fmt::Display for ExtractError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExtractError::NoTag { at } => write!(f, "no opening tag at offset {at}"),
            ExtractError::UnclosedTag { at } => write!(f, "unclosed tag at offset {at}"),
            ExtractError::MalformedAttribute { at } => {
                write!(f, "malformed attribute at offset {at}")
            }
            ExtractError::EmptyStyleName => write!(f, "style name is empty"),
            ExtractError::InvalidStyleName { name } => {
                write!(f, "invalid style name: {name}")
            }
            ExtractError::NothingToExtract { at } => {
                write!(f, "nothing to extract at offset {at}")
            }
            ExtractError::MissingResources => write!(f, "no <resources> element"),
            ExtractError::UnclosedStyle { at } => {
                write!(f, "unclosed <style> at offset {at}")
            }
        }
    }
}

impl std::error::Error for ExtractError {}

/// Whether `name` is a valid Android style name (`A.B.C`, each segment
/// starting with a letter or `_`).
pub fn is_valid_style_name(name: &str) -> bool {
    !name.is_empty()
        && name.split('.').all(|segment| {
            let mut chars = segment.chars();
            match chars.next() {
                Some(first) if first.is_ascii_alphabetic() || first == '_' => {}
                _ => return false,
            }
            chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        })
}

/// `@style/Name`, ready to use as an attribute value.
pub fn style_reference(name: &str) -> String {
    format!("{STYLE_REFERENCE_PREFIX}{name}")
}

/// Escape a value for use inside an XML attribute.
pub fn escape_attr(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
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

/// Escape a value for use as XML element text.
pub fn escape_text(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            other => out.push(other),
        }
    }
    out
}

/// Whether an attribute stays on the view by default.
///
/// Namespace declarations, any `*:id`, `style` and every `layout_*` attribute
/// (layout parameters, margins, constraints) stay; everything else moves.
pub fn stays_on_view(name: &str) -> bool {
    if name == "xmlns" || name.starts_with("xmlns:") {
        return true;
    }
    if name == "style" {
        return true;
    }
    let local = match name.rsplit_once(':') {
        Some((_, local)) => local,
        None => name,
    };
    local == "id" || local.starts_with("layout_")
}

/// Parse the start tag at CHARACTER offset `at`.
pub fn parse_start_tag(xml: &str, at: usize) -> Result<Tag, ExtractError> {
    let chars: Vec<char> = xml.chars().collect();
    parse_start_tag_chars(&chars, at)
}

fn parse_start_tag_chars(chars: &[char], at: usize) -> Result<Tag, ExtractError> {
    if at >= chars.len() || chars[at] != '<' {
        return Err(ExtractError::NoTag { at });
    }
    if matches!(chars.get(at + 1), Some('/') | Some('!') | Some('?')) {
        return Err(ExtractError::NoTag { at });
    }
    let mut index = at + 1;
    let name_start = index;
    while index < chars.len()
        && !chars[index].is_whitespace()
        && !matches!(chars[index], '>' | '/')
    {
        index += 1;
    }
    let name: String = chars[name_start..index].iter().collect();
    if name.is_empty() {
        return Err(ExtractError::NoTag { at });
    }
    let name_end = index;
    let mut attributes = Vec::new();
    loop {
        let leading_start = index;
        while index < chars.len() && chars[index].is_whitespace() {
            index += 1;
        }
        if index >= chars.len() {
            return Err(ExtractError::UnclosedTag { at });
        }
        if chars[index] == '>' {
            return Ok(Tag {
                name,
                start: at,
                name_end,
                end: index + 1,
                self_closing: false,
                attributes,
            });
        }
        if chars[index] == '/' {
            if chars.get(index + 1) == Some(&'>') {
                return Ok(Tag {
                    name,
                    start: at,
                    name_end,
                    end: index + 2,
                    self_closing: true,
                    attributes,
                });
            }
            return Err(ExtractError::UnclosedTag { at });
        }
        let attribute_start = index;
        while index < chars.len()
            && !chars[index].is_whitespace()
            && !matches!(chars[index], '=' | '>' | '/')
        {
            index += 1;
        }
        let attribute_name: String = chars[attribute_start..index].iter().collect();
        if attribute_name.is_empty() {
            return Err(ExtractError::MalformedAttribute { at: attribute_start });
        }
        let attribute_name_end = index;
        while index < chars.len() && chars[index].is_whitespace() {
            index += 1;
        }
        if chars.get(index) != Some(&'=') {
            return Err(ExtractError::MalformedAttribute { at: attribute_start });
        }
        index += 1;
        while index < chars.len() && chars[index].is_whitespace() {
            index += 1;
        }
        let quote = match chars.get(index) {
            Some('"') | Some('\'') => chars[index],
            _ => return Err(ExtractError::MalformedAttribute { at: attribute_start }),
        };
        index += 1;
        let value_start = index;
        while index < chars.len() && chars[index] != quote {
            index += 1;
        }
        if index >= chars.len() {
            return Err(ExtractError::UnclosedTag { at });
        }
        let value_end = index;
        index += 1;
        attributes.push(Attribute {
            name: attribute_name,
            value: chars[value_start..value_end].iter().collect(),
            leading_start,
            name_start: attribute_start,
            name_end: attribute_name_end,
            value_start,
            value_end,
            end: index,
            quote,
        });
    }
}

/// Extract a style from one tag and rewrite the tag to reference it.
pub fn extract_style(request: &ExtractRequest<'_>) -> Result<Extraction, ExtractError> {
    let chars: Vec<char> = request.xml.chars().collect();
    let tag = parse_start_tag_chars(&chars, request.tag_start)?;
    let mut style = Style::new(request.style_name)?;
    if let Some(parent) = request.parent {
        style.set_parent(Some(parent))?;
    }

    let mut keep_flags = Vec::with_capacity(tag.attributes.len());
    let mut moved = Vec::new();
    let mut kept = Vec::new();
    for attribute in &tag.attributes {
        let keep = stays_on_view(&attribute.name)
            || request
                .keep
                .iter()
                .any(|name| *name == attribute.name || *name == attribute.local_name());
        if keep {
            kept.push(attribute.name.clone());
            keep_flags.push(true);
        } else {
            moved.push(attribute.name.clone());
            style.set_item(&attribute.name, &attribute.value);
            keep_flags.push(false);
        }
    }
    if moved.is_empty() {
        return Err(ExtractError::NothingToExtract { at: request.tag_start });
    }

    let prefix_end = tag
        .attributes
        .first()
        .map(|attribute| attribute.leading_start)
        .unwrap_or(tag.name_end);
    let style_attribute = tag.attributes.iter().position(|attribute| attribute.name == "style");
    let reference = escape_attr(&style_reference(&style.name));

    let mut rewritten = String::new();
    rewritten.extend(&chars[tag.start..prefix_end]);
    if style_attribute.is_none() {
        rewritten.push_str(" style=\"");
        rewritten.push_str(&reference);
        rewritten.push('"');
    }
    for (index, attribute) in tag.attributes.iter().enumerate() {
        if !keep_flags[index] {
            continue;
        }
        if Some(index) == style_attribute {
            rewritten.extend(&chars[attribute.leading_start..attribute.name_start]);
            rewritten.push_str(&attribute.name);
            rewritten.push('=');
            rewritten.push(attribute.quote);
            rewritten.push_str(&reference);
            rewritten.push(attribute.quote);
        } else {
            rewritten.extend(&chars[attribute.leading_start..attribute.end]);
        }
    }
    let suffix_start = tag
        .attributes
        .last()
        .map(|attribute| attribute.end)
        .unwrap_or(tag.name_end);
    rewritten.extend(&chars[suffix_start..tag.end]);

    let mut layout = String::new();
    layout.extend(&chars[..tag.start]);
    layout.push_str(&rewritten);
    layout.extend(&chars[tag.end..]);

    Ok(Extraction { layout, style, moved, kept })
}

/// Insert a style into a values document, or merge it into an existing style
/// of the same name.
///
/// Existing items with the same name get the new value; other items and
/// comments are preserved. New items are appended before `</style>`. The
/// document's line ending is reused for inserted lines.
pub fn merge_style(values_xml: &str, style: &Style) -> Result<String, ExtractError> {
    style.validate()?;
    let chars: Vec<char> = values_xml.chars().collect();
    let resources_start =
        find_start_tag(&chars, "resources", 0).ok_or(ExtractError::MissingResources)?;
    let resources = parse_start_tag_chars(&chars, resources_start)?;
    let resources_close =
        find_close_tag(&chars, "resources", resources.end).ok_or(ExtractError::MissingResources)?;
    let eol = if values_xml.contains("\r\n") { "\r\n" } else { "\n" };

    let mut search = resources.end;
    while let Some(start) = find_start_tag(&chars, "style", search) {
        if start >= resources_close {
            break;
        }
        let tag = parse_start_tag_chars(&chars, start)?;
        let name = tag
            .attributes
            .iter()
            .find(|attribute| attribute.name == "name")
            .map(|attribute| attribute.value.as_str());
        if name == Some(style.name.as_str()) {
            return merge_into_style(&chars, &tag, style, eol);
        }
        search = tag.end;
    }

    insert_style(&chars, &resources, resources_close, style, eol)
}

fn merge_into_style(
    chars: &[char],
    tag: &Tag,
    style: &Style,
    eol: &str,
) -> Result<String, ExtractError> {
    let mut tag_text: String = chars[tag.start..tag.end].iter().collect();
    if let Some(parent) = &style.parent {
        tag_text = set_tag_attribute(&tag_text, "parent", parent)?;
    }

    let indent = indent_before(chars, tag.start);
    let (body, tail_start) = if tag.self_closing {
        (String::new(), tag.end)
    } else {
        let close = find_close_tag(chars, "style", tag.end)
            .ok_or(ExtractError::UnclosedStyle { at: tag.start })?;
        (chars[tag.end..close].iter().collect(), close)
    };

    let item_indent = detect_item_indent(&body).unwrap_or_else(|| format!("{indent}{INDENT}"));
    let merged_body = merge_body(&body, style, &item_indent, eol);

    let mut result = String::new();
    result.extend(&chars[..tag.start]);
    if tag.self_closing {
        if let Some(slash) = tag_text.rfind("/>") {
            tag_text.replace_range(slash..slash + 2, ">");
        }
        result.push_str(&tag_text);
        result.push_str(&merged_body);
        result.push_str(&format!("{indent}</style>"));
    } else {
        result.push_str(&tag_text);
        result.push_str(&merged_body);
    }
    result.extend(&chars[tail_start..]);
    Ok(result)
}

fn insert_style(
    chars: &[char],
    resources: &Tag,
    resources_close: usize,
    style: &Style,
    eol: &str,
) -> Result<String, ExtractError> {
    let mut line_start = resources_close;
    while line_start > 0 && chars[line_start - 1] != '\n' {
        line_start -= 1;
    }
    let closing_indent: String = chars[line_start..resources_close].iter().collect();
    let on_own_line = closing_indent.chars().all(|ch| ch == ' ' || ch == '\t');
    let base_indent = if on_own_line { closing_indent } else { String::new() };
    let child_indent = detect_child_indent(chars, resources.end, resources_close)
        .unwrap_or_else(|| format!("{base_indent}{INDENT}"));

    let block = style.render_with(&child_indent, eol);
    let insert_at = if on_own_line { line_start } else { resources_close };
    let mut insertion = String::new();
    if on_own_line {
        insertion.push_str(&block);
        insertion.push_str(eol);
    } else {
        insertion.push_str(eol);
        insertion.push_str(&block);
        insertion.push_str(eol);
    }

    let mut result = String::new();
    result.extend(&chars[..insert_at]);
    result.push_str(&insertion);
    result.extend(&chars[insert_at..]);
    Ok(result)
}

fn merge_body(body: &str, style: &Style, item_indent: &str, eol: &str) -> String {
    let mut consumed = vec![false; style.items.len()];
    let mut out = String::new();
    for line in split_lines(body) {
        if let Some((name, _)) = parse_item_line(line) {
            if let Some(index) = style.items.iter().position(|item| item.name == name) {
                let trimmed = line.trim_start();
                let lead = &line[..line.len() - trimmed.len()];
                out.push_str(lead);
                out.push_str("<item name=\"");
                out.push_str(&escape_attr(&style.items[index].name));
                out.push_str("\">");
                out.push_str(&style.items[index].value);
                out.push_str("</item>");
                out.push_str(line_ending(line));
                consumed[index] = true;
                continue;
            }
        }
        out.push_str(line);
    }
    if !out.is_empty() && !out.ends_with('\n') {
        out.push_str(eol);
    }
    for (index, item) in style.items.iter().enumerate() {
        if consumed[index] {
            continue;
        }
        out.push_str(item_indent);
        out.push_str("<item name=\"");
        out.push_str(&escape_attr(&item.name));
        out.push_str("\">");
        out.push_str(&item.value);
        out.push_str("</item>");
        out.push_str(eol);
    }
    out
}

/// Parse `<item name="...">value</item>` from one line.
fn parse_item_line(line: &str) -> Option<(String, String)> {
    let trimmed = line.trim_start();
    if !trimmed.starts_with("<item") {
        return None;
    }
    let rest = &trimmed[5..];
    let name_at = rest.find("name=")?;
    let after = &rest[name_at + 5..];
    let quote = after.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let close_quote = after[1..].find(quote)? + 1;
    let name = &after[1..close_quote];
    let after_name = &after[close_quote + 1..];
    let gt = after_name.find('>')?;
    let value_part = &after_name[gt + 1..];
    let end = value_part.find("</item>")?;
    Some((name.to_string(), value_part[..end].to_string()))
}

fn set_tag_attribute(tag_text: &str, name: &str, value: &str) -> Result<String, ExtractError> {
    let tag = parse_start_tag(tag_text, 0)?;
    let mut out = String::new();
    if let Some(attribute) = tag.attributes.iter().find(|attribute| attribute.name == name) {
        out.extend(tag_text.chars().take(attribute.value_start));
        out.push_str(&escape_attr(value));
        out.extend(tag_text.chars().skip(attribute.value_end));
        return Ok(out);
    }
    let insert_at = if tag.self_closing {
        tag_text.rfind('/').unwrap_or(tag.end - 1)
    } else {
        tag_text.rfind('>').unwrap_or(tag.end - 1)
    };
    out.extend(tag_text.chars().take(insert_at));
    out.push(' ');
    out.push_str(name);
    out.push_str("=\"");
    out.push_str(&escape_attr(value));
    out.push('"');
    out.extend(tag_text.chars().skip(insert_at));
    Ok(out)
}

fn find_start_tag(chars: &[char], name: &str, from: usize) -> Option<usize> {
    let needle: Vec<char> = name.chars().collect();
    let mut index = from;
    while index + 1 < chars.len() {
        if chars[index] == '<'
            && !matches!(chars[index + 1], '/' | '!' | '?')
        {
            let mut cursor = index + 1;
            let mut matched = 0;
            while matched < needle.len()
                && cursor < chars.len()
                && chars[cursor] == needle[matched]
            {
                cursor += 1;
                matched += 1;
            }
            if matched == needle.len()
                && (cursor >= chars.len()
                    || chars[cursor].is_whitespace()
                    || matches!(chars[cursor], '>' | '/'))
            {
                return Some(index);
            }
        }
        index += 1;
    }
    None
}

fn find_close_tag(chars: &[char], name: &str, from: usize) -> Option<usize> {
    let needle: Vec<char> = name.chars().collect();
    let mut index = from;
    while index + 2 < chars.len() {
        if chars[index] == '<' && chars[index + 1] == '/' {
            let mut cursor = index + 2;
            let mut matched = 0;
            while matched < needle.len()
                && cursor < chars.len()
                && chars[cursor] == needle[matched]
            {
                cursor += 1;
                matched += 1;
            }
            if matched == needle.len() {
                while cursor < chars.len() && chars[cursor].is_whitespace() {
                    cursor += 1;
                }
                if chars.get(cursor) == Some(&'>') {
                    return Some(index);
                }
            }
        }
        index += 1;
    }
    None
}

fn indent_before(chars: &[char], at: usize) -> String {
    let mut start = at;
    while start > 0 && chars[start - 1] != '\n' {
        start -= 1;
    }
    let prefix: String = chars[start..at].iter().collect();
    if prefix.chars().all(|ch| ch == ' ' || ch == '\t') {
        prefix
    } else {
        String::new()
    }
}

fn detect_item_indent(body: &str) -> Option<String> {
    for line in split_lines(body) {
        if line.trim_start().starts_with("<item") {
            let trimmed = line.trim_start();
            return Some(line[..line.len() - trimmed.len()].to_string());
        }
    }
    None
}

fn detect_child_indent(chars: &[char], from: usize, to: usize) -> Option<String> {
    let mut index = from;
    while index < to {
        if chars[index] == '\n' {
            let line_start = index + 1;
            let mut cursor = line_start;
            while cursor < to && (chars[cursor] == ' ' || chars[cursor] == '\t') {
                cursor += 1;
            }
            if cursor < to && chars[cursor] == '<' && chars.get(cursor + 1) != Some(&'/') {
                return Some(chars[line_start..cursor].iter().collect());
            }
        }
        index += 1;
    }
    None
}

fn split_lines(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    for (index, ch) in text.char_indices() {
        if ch == '\n' {
            out.push(&text[start..=index]);
            start = index + 1;
        }
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}

fn line_ending(line: &str) -> &'static str {
    if line.ends_with("\r\n") {
        "\r\n"
    } else if line.ends_with('\n') {
        "\n"
    } else {
        ""
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAYOUT: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<LinearLayout xmlns:android="http://schemas.android.com/apk/res/android"
    xmlns:app="http://schemas.android.com/apk/res-auto"
    android:layout_width="match_parent"
    android:layout_height="match_parent">

    <TextView
        android:id="@+id/title"
        android:layout_width="wrap_content"
        android:layout_height="wrap_content"
        android:text="Hello &amp; welcome"
        android:textSize="20sp"
        app:fontFamily="sans-serif-medium" />
</LinearLayout>
"#;

    fn text_view_start() -> usize {
        LAYOUT.find("<TextView").expect("sample has the tag")
    }

    #[test]
    fn parses_a_start_tag_with_spans() {
        let xml = "<TextView android:id=\"@+id/x\" android:text='Hi' />";
        let tag = parse_start_tag(xml, 0).unwrap();
        assert_eq!(tag.name, "TextView");
        assert!(tag.self_closing);
        assert_eq!(tag.attributes.len(), 2);
        let id = &tag.attributes[0];
        assert_eq!(id.name, "android:id");
        assert_eq!(id.value, "@+id/x");
        assert_eq!(id.local_name(), "id");
        assert_eq!(id.namespace(), Some("android"));
        let chars: Vec<char> = xml.chars().collect();
        let value: String = chars[id.value_start..id.value_end].iter().collect();
        assert_eq!(value, "@+id/x");
        assert_eq!(tag.attributes[1].quote, '\'');
        assert_eq!(tag.attributes[1].value, "Hi");
    }

    #[test]
    fn value_may_contain_angle_brackets() {
        let xml = "<View android:text=\"a > b\" />";
        let tag = parse_start_tag(xml, 0).unwrap();
        assert_eq!(tag.attributes[0].value, "a > b");
        assert!(tag.self_closing);
    }

    #[test]
    fn multiline_tag_reports_the_full_span() {
        let xml = "<View\n    android:id=\"@+id/v\"\n    android:text=\"x\"\n/>";
        let tag = parse_start_tag(xml, 0).unwrap();
        assert!(tag.self_closing);
        assert_eq!(tag.end, xml.chars().count());
        assert_eq!(tag.attributes.len(), 2);
        assert_eq!(tag.attributes[1].value, "x");
    }

    #[test]
    fn extracts_style_and_keeps_layout_attributes() {
        let request = ExtractRequest::new(LAYOUT, text_view_start(), "TitleText")
            .parent("Widget.AppCompat.TextView");
        let extraction = extract_style(&request).unwrap();
        assert_eq!(
            extraction.moved,
            vec!["android:text", "android:textSize", "app:fontFamily"]
        );
        assert_eq!(
            extraction.kept,
            vec!["android:id", "android:layout_width", "android:layout_height"]
        );
        assert_eq!(extraction.style.parent.as_deref(), Some("Widget.AppCompat.TextView"));
        assert_eq!(extraction.style.item("android:textSize"), Some("20sp"));
        // Entity text moved into the style unchanged.
        assert_eq!(extraction.style.item("android:text"), Some("Hello &amp; welcome"));
        assert!(extraction.layout.contains("style=\"@style/TitleText\""));
        assert!(extraction.layout.contains("android:id=\"@+id/title\""));
        assert!(extraction.layout.contains("android:layout_width=\"wrap_content\""));
        assert!(!extraction.layout.contains("android:textSize"));
        assert!(!extraction.layout.contains("fontFamily"));
        // The rest of the document is untouched.
        assert!(extraction.layout.contains("xmlns:app=\"http://schemas.android.com/apk/res-auto\""));
        assert!(extraction.layout.starts_with("<?xml version=\"1.0\" encoding=\"utf-8\"?>"));
    }

    #[test]
    fn replaces_an_existing_style_reference() {
        let xml = "<TextView android:id=\"@+id/x\" style=\"@style/Old\" android:text=\"Hi\" />";
        let extraction =
            extract_style(&ExtractRequest::new(xml, 0, "NewStyle")).unwrap();
        assert_eq!(extraction.layout.matches("style=").count(), 1);
        assert!(extraction.layout.contains("style=\"@style/NewStyle\""));
        assert!(!extraction.layout.contains("@style/Old"));
        assert_eq!(extraction.moved, vec!["android:text"]);
    }

    #[test]
    fn explicit_keep_list_leaves_named_attributes_on_the_view() {
        let xml = "<TextView android:text=\"Hi\" android:textColor=\"#fff\" />";
        let keep = ["android:textColor"];
        let request = ExtractRequest::new(xml, 0, "S").keep(&keep);
        let extraction = extract_style(&request).unwrap();
        assert_eq!(extraction.moved, vec!["android:text"]);
        assert_eq!(extraction.kept, vec!["android:textColor"]);
        assert!(extraction.layout.contains("android:textColor=\"#fff\""));
    }

    #[test]
    fn local_names_work_in_the_keep_list() {
        let xml = "<TextView android:text=\"Hi\" />";
        let keep = ["text"];
        // `android:text` matches the local name `text`, so nothing is left to
        // move and extraction reports that instead of creating an empty style.
        let error = extract_style(&ExtractRequest::new(xml, 0, "S").keep(&keep)).unwrap_err();
        assert_eq!(error, ExtractError::NothingToExtract { at: 0 });
    }

    #[test]
    fn self_closing_tag_stays_self_closing() {
        let xml = "<View android:background=\"#000\" />";
        let extraction = extract_style(&ExtractRequest::new(xml, 0, "Dark")).unwrap();
        assert_eq!(extraction.layout, "<View style=\"@style/Dark\" />");
    }

    #[test]
    fn multiline_layout_keeps_untouched_lines() {
        let extraction =
            extract_style(&ExtractRequest::new(LAYOUT, text_view_start(), "TitleText")).unwrap();
        assert!(extraction.layout.contains("\n        android:id=\"@+id/title\"\n"));
        assert!(extraction.layout.contains("\n        android:layout_height=\"wrap_content\""));
        assert!(extraction.layout.ends_with("</LinearLayout>\n"));
    }

    #[test]
    fn style_renders_parent_and_items() {
        let mut style = Style::new("Card").unwrap();
        style.set_parent(Some("Widget.CardView")).unwrap();
        style.add_item("android:padding", "8dp");
        style.add_item("android:elevation", "2dp");
        let rendered = style.render("  ");
        assert_eq!(
            rendered,
            "  <style name=\"Card\" parent=\"Widget.CardView\">\n      <item name=\"android:padding\">8dp</item>\n      <item name=\"android:elevation\">2dp</item>\n  </style>"
        );
    }

    #[test]
    fn empty_style_renders_self_closing() {
        let style = Style::new("Empty").unwrap();
        assert_eq!(style.render(""), "<style name=\"Empty\" />");
    }

    #[test]
    fn add_item_dedupes_and_set_item_overwrites() {
        let mut style = Style::new("S").unwrap();
        assert!(style.add_item("a", "1"));
        assert!(!style.add_item("a", "2"));
        assert_eq!(style.item("a"), Some("1"));
        assert_eq!(style.set_item("a", "3"), Some("1".to_string()));
        assert_eq!(style.item("a"), Some("3"));
        assert_eq!(style.set_item("b", "4"), None);
        assert_eq!(style.len(), 2);
        assert_eq!(style.remove_item("a").unwrap().value, "3");
        assert!(!style.is_empty());
    }

    #[test]
    fn style_reference_is_prefixed() {
        assert_eq!(style_reference("TitleText"), "@style/TitleText");
    }

    #[test]
    fn rejects_invalid_style_names() {
        assert_eq!(Style::new("").unwrap_err(), ExtractError::EmptyStyleName);
        assert_eq!(
            Style::new("Bad Name").unwrap_err(),
            ExtractError::InvalidStyleName { name: "Bad Name".to_string() }
        );
        assert_eq!(
            Style::new("1Bad").unwrap_err(),
            ExtractError::InvalidStyleName { name: "1Bad".to_string() }
        );
        assert!(Style::new("Widget.Card_2").is_ok());
        assert!(is_valid_style_name("Theme.Material3.DayNight"));
        assert!(!is_valid_style_name("A..B"));
        assert!(!is_valid_style_name("A.B-1"));
    }

    #[test]
    fn no_tag_at_offset_is_an_error() {
        assert_eq!(parse_start_tag("", 0).unwrap_err(), ExtractError::NoTag { at: 0 });
        assert_eq!(parse_start_tag("<View/>", 1).unwrap_err(), ExtractError::NoTag { at: 1 });
        assert_eq!(parse_start_tag("</View>", 0).unwrap_err(), ExtractError::NoTag { at: 0 });
    }

    #[test]
    fn unterminated_tag_is_an_error() {
        assert_eq!(
            parse_start_tag("<View a=\"1\"", 0).unwrap_err(),
            ExtractError::UnclosedTag { at: 0 }
        );
        assert_eq!(
            parse_start_tag("<View a=\"1", 0).unwrap_err(),
            ExtractError::UnclosedTag { at: 0 }
        );
    }

    #[test]
    fn malformed_attributes_are_errors() {
        assert_eq!(
            parse_start_tag("<View a>", 0).unwrap_err(),
            ExtractError::MalformedAttribute { at: 6 }
        );
        assert_eq!(
            parse_start_tag("<View a=1>", 0).unwrap_err(),
            ExtractError::MalformedAttribute { at: 6 }
        );
        assert_eq!(
            parse_start_tag("<View a=\"1\" b>", 0).unwrap_err(),
            ExtractError::MalformedAttribute { at: 12 }
        );
    }

    #[test]
    fn unicode_offsets_are_char_based() {
        let xml = "<TextView android:text=\"héllo wörld\" android:id=\"@+id/tv\" />";
        let tag = parse_start_tag(xml, 0).unwrap();
        let text = tag
            .attributes
            .iter()
            .find(|attribute| attribute.name == "android:text")
            .unwrap();
        let chars: Vec<char> = xml.chars().collect();
        let value: String = chars[text.value_start..text.value_end].iter().collect();
        assert_eq!(value, "héllo wörld");
        let id = tag
            .attributes
            .iter()
            .find(|attribute| attribute.name == "android:id")
            .unwrap();
        assert_eq!(&xml.chars().skip(id.value_start).take(id.value_end - id.value_start).collect::<String>(), "@+id/tv");
    }

    #[test]
    fn nothing_to_extract_when_every_attribute_is_kept() {
        let xml = "<View android:id=\"@+id/x\" android:layout_width=\"1dp\" />";
        assert_eq!(
            extract_style(&ExtractRequest::new(xml, 0, "S")).unwrap_err(),
            ExtractError::NothingToExtract { at: 0 }
        );
        let bare = "<View />";
        assert_eq!(
            extract_style(&ExtractRequest::new(bare, 0, "S")).unwrap_err(),
            ExtractError::NothingToExtract { at: 0 }
        );
    }

    #[test]
    fn merges_a_new_style_into_values_xml() {
        let values = "<resources>\n</resources>\n";
        let mut style = Style::new("CardStyle").unwrap();
        style.add_item("android:padding", "16dp");
        style.add_item("android:background", "@color/card");
        let merged = merge_style(values, &style).unwrap();
        assert_eq!(
            merged,
            "<resources>\n    <style name=\"CardStyle\">\n        <item name=\"android:padding\">16dp</item>\n        <item name=\"android:background\">@color/card</item>\n    </style>\n</resources>\n"
        );
    }

    #[test]
    fn merges_into_an_existing_style() {
        let values = concat!(
            "<resources>\n",
            "    <style name=\"CardStyle\" parent=\"Base\">\n",
            "        <item name=\"android:padding\">8dp</item>\n",
            "        <item name=\"android:textColor\">#fff</item>\n",
            "    </style>\n",
            "</resources>"
        );
        let mut style = Style::new("CardStyle").unwrap();
        style.add_item("android:padding", "16dp");
        style.add_item("android:elevation", "2dp");
        let merged = merge_style(values, &style).unwrap();
        assert!(merged.contains("<item name=\"android:padding\">16dp</item>"));
        assert!(merged.contains("<item name=\"android:textColor\">#fff</item>"));
        assert!(merged.contains("<item name=\"android:elevation\">2dp</item>"));
        assert!(merged.contains("parent=\"Base\""));
        assert_eq!(merged.matches("name=\"CardStyle\"").count(), 1);
    }

    #[test]
    fn merge_sets_the_parent_when_requested() {
        let values = "<resources>\n    <style name=\"S\">\n    </style>\n</resources>";
        let mut style = Style::new("S").unwrap();
        style.set_parent(Some("NewParent")).unwrap();
        style.add_item("a", "b");
        let merged = merge_style(values, &style).unwrap();
        assert!(merged.contains("parent=\"NewParent\""));

        let values = "<resources>\n    <style name=\"S\" parent=\"Old\">\n    </style>\n</resources>";
        let merged = merge_style(values, &style).unwrap();
        assert!(merged.contains("parent=\"NewParent\""));
        assert!(!merged.contains("parent=\"Old\""));
    }

    #[test]
    fn merge_expands_a_self_closing_style() {
        let values = "<resources>\n    <style name=\"S\" />\n</resources>";
        let mut style = Style::new("S").unwrap();
        style.add_item("android:textSize", "12sp");
        let merged = merge_style(values, &style).unwrap();
        assert!(merged.contains("<item name=\"android:textSize\">12sp</item>"));
        assert!(merged.contains("</style>"));
        assert!(!merged.contains("/>"));
    }

    #[test]
    fn merge_preserves_crlf() {
        let values = "<resources>\r\n</resources>\r\n";
        let mut style = Style::new("S").unwrap();
        style.add_item("a", "b");
        let merged = merge_style(values, &style).unwrap();
        assert!(merged.contains("\r\n    <style name=\"S\">\r\n"));
        assert!(!merged.replace("\r\n", "").contains('\n'));
    }

    #[test]
    fn merge_requires_a_resources_element() {
        let style = Style::new("S").unwrap();
        assert_eq!(merge_style("<style name=\"S\" />", &style).unwrap_err(), ExtractError::MissingResources);
        assert_eq!(merge_style("", &style).unwrap_err(), ExtractError::MissingResources);
    }

    #[test]
    fn merge_rejects_an_unclosed_style() {
        let values = "<resources>\n    <style name=\"S\">\n        <item name=\"a\">b</item>\n</resources>";
        let mut style = Style::new("S").unwrap();
        style.add_item("c", "d");
        assert_eq!(
            merge_style(values, &style).unwrap_err(),
            ExtractError::UnclosedStyle { at: 16 }
        );
    }

    #[test]
    fn extraction_summary_counts_attributes() {
        let extraction =
            extract_style(&ExtractRequest::new("<View a=\"1\" b=\"2\" />", 0, "S")).unwrap();
        assert_eq!(extraction.summary(), "Moved 2 attributes into style S");
        let single =
            extract_style(&ExtractRequest::new("<View a=\"1\" />", 0, "S")).unwrap();
        assert_eq!(single.summary(), "Moved 1 attribute into style S");
    }

    #[test]
    fn malformed_inputs_never_panic() {
        let samples = [
            "",
            "<",
            ">",
            "<View",
            "<View ",
            "<View a",
            "<View a=",
            "<View a=\"",
            "<View a='x",
            "<View a=\"x\" b",
            "<View a=1>",
            "<View a=\"1\"",
            "<resources>",
            "<resources><style name=\"X\">",
            "<resources><style name=\"X\"",
            "</resources>",
            "<style name=\"X\" />",
            "<View \u{0} a=\"\u{1}\" />",
        ];
        for sample in samples {
            let _ = parse_start_tag(sample, 0);
            let _ = parse_start_tag(sample, usize::MAX);
            let _ = extract_style(&ExtractRequest::new(sample, 0, "S"));
            let _ = extract_style(&ExtractRequest::new(sample, 0, ""));
            if let Ok(style) = Style::new("S") {
                let _ = merge_style(sample, &style);
            }
            let invalid = Style {
                name: "Bad Name".to_string(),
                parent: None,
                items: Vec::new(),
            };
            let _ = merge_style(sample, &invalid);
        }
    }
}
