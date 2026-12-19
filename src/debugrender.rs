//! Debugger object renderers (catalog RS-604).
//!
//! The debugger hands the Variables view raw objects: a runtime type plus a
//! flat list of fields. Some types are unreadable that way - a `Bitmap` shows
//! up as `mWidth=1080, mHeight=1920, mConfig=..., mBuffer=...` - so a renderer
//! gives the type a logical display while the raw fields stay available.
//!
//! # Value model
//!
//! [`DebugObject`] is the raw input: a runtime `type_name` and [`Field`]s made
//! of a `name` and an already-formatted `value`. Values are text because JDWP
//! delivers them formatted; nothing here evaluates expressions. [`Rendered`]
//! is the output: the logical `display`, the `children` the view may show, the
//! untouched `raw` object and the name of the rule that matched.
//!
//! # Renderer configuration
//!
//! [`RendererRegistry::from_config`] reads one rule per line:
//!
//! ```text
//! # comments and blank lines are ignored
//! android.graphics.Bitmap => {mWidth}x{mHeight}; fields=mWidth,mHeight
//! *.MeasureSpec => mode={mode}, size={size}; hide=raw
//! java.util.ArrayList => size={size}
//! ```
//!
//! The left side of `=>` is a type pattern matched against the whole runtime
//! type name. `*` matches any run of characters, including none, and the match
//! is case-sensitive; every other character is literal. The right side is a
//! label template followed by optional `;`-separated options:
//!
//! - `fields=a,b` keeps only those children,
//! - `hide=a,b` drops those children,
//! - `all` keeps every child (the default when no option is given).
//!
//! In a label, `{field}` is replaced by the value of the first field with that
//! name. An unknown name stays literal (`{typo}`) so a mistake is visible, and
//! `{{` or `}}` produce one literal brace. When two rules match the same type,
//! the rule declared last wins.
//!
//! Parsing is tolerant: a malformed line is recorded in
//! [`RendererRegistry::errors`] and skipped, the remaining rules still load,
//! and nothing here panics on bad input.

use std::fmt;

/// One raw field of a debugger object.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Field {
    /// Field name as the debugger reports it, e.g. `mWidth`.
    pub name: String,
    /// Already-formatted field value, e.g. `1080`.
    pub value: String,
}

impl Field {
    /// Build a field from a name and a formatted value.
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            value: value.into(),
        }
    }
}

/// A raw debugger object: its runtime type plus its fields.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DebugObject {
    /// Runtime type, e.g. `android.graphics.Bitmap`.
    pub type_name: String,
    /// Fields in the order the debugger listed them.
    pub fields: Vec<Field>,
}

impl DebugObject {
    /// An object of `type_name` with no fields yet.
    pub fn new(type_name: impl Into<String>) -> Self {
        Self {
            type_name: type_name.into(),
            fields: Vec::new(),
        }
    }

    /// Add one field and return the object, for chained construction.
    pub fn with_field(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.fields.push(Field::new(name, value));
        self
    }

    /// Value of the first field called `name`.
    pub fn field(&self, name: &str) -> Option<&str> {
        self.fields
            .iter()
            .find(|field| field.name == name)
            .map(|field| field.value.as_str())
    }

    /// The default one-line display: `Type(a=1, b=2)`, or just the type when
    /// there are no fields. An object with neither type nor fields is empty.
    pub fn raw_display(&self) -> String {
        if self.fields.is_empty() {
            return self.type_name.clone();
        }
        let body: Vec<String> = self
            .fields
            .iter()
            .map(|field| format!("{}={}", field.name, field.value))
            .collect();
        format!("{}({})", self.type_name, body.join(", "))
    }
}

/// A type selector: the runtime type name with `*` wildcards.
///
/// `*` matches any run of characters, including none; every other character is
/// literal and the comparison is case-sensitive. An empty pattern matches only
/// the empty type name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TypePattern {
    pattern: String,
}

impl TypePattern {
    /// Wrap a pattern string.
    pub fn new(pattern: impl Into<String>) -> Self {
        Self {
            pattern: pattern.into(),
        }
    }

    /// The pattern text as written.
    pub fn as_str(&self) -> &str {
        &self.pattern
    }

    /// True when `type_name` matches the pattern.
    pub fn matches(&self, type_name: &str) -> bool {
        wildcard_match(&self.pattern, type_name)
    }
}

/// Match `text` against `pattern`, where `*` matches any run of characters.
fn wildcard_match(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let (mut p, mut t) = (0usize, 0usize);
    // Position of the last `*` seen and the text position it was matched at,
    // so a failing tail can retry with the star consuming one more character.
    let mut star: Option<usize> = None;
    let mut mark = 0usize;
    while t < text.len() {
        if p < pattern.len() && pattern[p] == text[t] {
            p += 1;
            t += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some(p);
            mark = t;
            p += 1;
        } else if let Some(star_pos) = star {
            p = star_pos + 1;
            mark += 1;
            t = mark;
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == '*' {
        p += 1;
    }
    p == pattern.len()
}

/// Which raw fields a renderer keeps as children.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum FieldFilter {
    /// Keep every field.
    #[default]
    All,
    /// Keep only the named fields; an empty list keeps none.
    Only(Vec<String>),
    /// Drop the named fields and keep the rest.
    Hide(Vec<String>),
}

impl FieldFilter {
    /// True when `field` should appear under the rendered value.
    pub fn keep(&self, field: &Field) -> bool {
        match self {
            Self::All => true,
            Self::Only(names) => names.iter().any(|name| name == &field.name),
            Self::Hide(names) => !names.iter().any(|name| name == &field.name),
        }
    }
}

/// One logical-display rule for a runtime type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Renderer {
    /// Rule name, unique inside a registry.
    pub name: String,
    /// Types this rule applies to.
    pub pattern: TypePattern,
    /// Label template with `{field}` placeholders.
    pub label: String,
    /// Which raw fields stay visible as children.
    pub fields: FieldFilter,
}

impl Renderer {
    /// A rule that keeps every field.
    pub fn new(
        name: impl Into<String>,
        pattern: TypePattern,
        label: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            pattern,
            label: label.into(),
            fields: FieldFilter::All,
        }
    }

    /// Replace the child filter.
    pub fn with_fields(mut self, fields: FieldFilter) -> Self {
        self.fields = fields;
        self
    }

    /// True when the rule applies to `type_name`.
    pub fn applies_to(&self, type_name: &str) -> bool {
        self.pattern.matches(type_name)
    }

    /// Apply the rule to one object. The caller normally checks
    /// [`Renderer::applies_to`] first; this renders regardless.
    pub fn render(&self, object: &DebugObject) -> Rendered {
        Rendered {
            display: interpolate(&self.label, &object.fields),
            children: object
                .fields
                .iter()
                .filter(|field| self.fields.keep(field))
                .cloned()
                .collect(),
            raw: object.clone(),
            renderer: Some(self.name.clone()),
        }
    }
}

/// One object after rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rendered {
    /// The logical display line.
    pub display: String,
    /// Fields the view may show under it.
    pub children: Vec<Field>,
    /// The unmodified input, always retained.
    pub raw: DebugObject,
    /// Name of the rule that matched, or `None` for the default display.
    pub renderer: Option<String>,
}

impl Rendered {
    /// True when a custom renderer produced this value.
    pub fn is_custom(&self) -> bool {
        self.renderer.is_some()
    }

    /// Value of a raw field, even when the filter hid it from `children`.
    pub fn raw_field(&self, name: &str) -> Option<&str> {
        self.raw.field(name)
    }
}

/// Replace `{field}` placeholders in `template` with field values.
///
/// The first field with a matching name wins. An unknown name is left as
/// written (`{typo}`), an unterminated `{` keeps the rest of the text, and
/// `{{` / `}}` produce one literal brace. Field names are compared after
/// trimming surrounding spaces inside the braces.
pub fn interpolate(template: &str, fields: &[Field]) -> String {
    let mut out = String::new();
    let mut chars = template.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '{' {
            if chars.peek() == Some(&'{') {
                chars.next();
                out.push('{');
                continue;
            }
            let mut name = String::new();
            let mut closed = false;
            for inner in chars.by_ref() {
                if inner == '}' {
                    closed = true;
                    break;
                }
                name.push(inner);
            }
            if !closed {
                // Unterminated placeholder: keep the text exactly as written.
                out.push('{');
                out.push_str(&name);
                break;
            }
            match fields.iter().find(|field| field.name == name.trim()) {
                Some(field) => out.push_str(&field.value),
                None => {
                    out.push('{');
                    out.push_str(&name);
                    out.push('}');
                }
            }
        } else if c == '}' {
            if chars.peek() == Some(&'}') {
                chars.next();
            }
            out.push('}');
        } else {
            out.push(c);
        }
    }
    out
}

/// One malformed configuration line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError {
    /// 1-based line number in the parsed text.
    pub line: usize,
    /// What was wrong with the line.
    pub message: String,
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

/// The set of renderer rules, ordered by precedence.
///
/// Rules are tried newest first, so the last matching rule declared wins.
#[derive(Debug, Clone, Default)]
pub struct RendererRegistry {
    rules: Vec<Renderer>,
    errors: Vec<ConfigError>,
}

impl RendererRegistry {
    /// An empty registry: every object gets the default display.
    pub fn new() -> Self {
        Self::default()
    }

    /// A registry with the common Android renderers preinstalled
    /// (`Bitmap` as `width x height` and `MeasureSpec` as `mode, size`).
    pub fn with_defaults() -> Self {
        let mut registry = Self::new();
        registry.add(
            Renderer::new(
                "Android Bitmap",
                TypePattern::new("android.graphics.Bitmap"),
                "{mWidth}x{mHeight}",
            )
            .with_fields(FieldFilter::Only(vec![
                "mWidth".to_string(),
                "mHeight".to_string(),
            ])),
        );
        registry.add(Renderer::new(
            "Android MeasureSpec",
            TypePattern::new("android.view.View$MeasureSpec"),
            "mode={mode}, size={size}",
        ));
        registry
    }

    /// Parse the line-based configuration described in the module docs.
    ///
    /// Good lines become rules; bad lines become [`ConfigError`] entries and
    /// are skipped.
    pub fn from_config(text: &str) -> Self {
        let mut registry = Self::new();
        for (index, raw) in text.lines().enumerate() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            match parse_rule(line) {
                Ok(rule) => registry.add(rule),
                Err(message) => registry.errors.push(ConfigError {
                    line: index + 1,
                    message,
                }),
            }
        }
        registry
    }

    /// Lines rejected by [`RendererRegistry::from_config`], in line order.
    pub fn errors(&self) -> &[ConfigError] {
        &self.errors
    }

    /// Rules in declaration order; later entries take precedence.
    pub fn rules(&self) -> &[Renderer] {
        &self.rules
    }

    /// The rule with this name, if any.
    pub fn get(&self, name: &str) -> Option<&Renderer> {
        self.rules.iter().find(|rule| rule.name == name)
    }

    /// Add a rule. A rule with an existing name is replaced and moves to the
    /// end of the precedence order.
    pub fn add(&mut self, renderer: Renderer) {
        self.rules.retain(|rule| rule.name != renderer.name);
        self.rules.push(renderer);
    }

    /// Remove every rule with this name; true when something was removed.
    pub fn remove(&mut self, name: &str) -> bool {
        let before = self.rules.len();
        self.rules.retain(|rule| rule.name != name);
        before != self.rules.len()
    }

    /// The highest-precedence rule that applies to `type_name`.
    pub fn matching(&self, type_name: &str) -> Option<&Renderer> {
        self.rules.iter().rev().find(|rule| rule.applies_to(type_name))
    }

    /// Render one object, falling back to [`DebugObject::raw_display`] when no
    /// rule applies.
    pub fn render(&self, object: &DebugObject) -> Rendered {
        match self.matching(&object.type_name) {
            Some(rule) => rule.render(object),
            None => Rendered {
                display: object.raw_display(),
                children: object.fields.clone(),
                raw: object.clone(),
                renderer: None,
            },
        }
    }
}

/// Parse one non-empty, non-comment configuration line.
fn parse_rule(line: &str) -> Result<Renderer, String> {
    let (pattern, rest) = line
        .split_once("=>")
        .ok_or_else(|| "expected `pattern => label`".to_string())?;
    let pattern = pattern.trim();
    if pattern.is_empty() {
        return Err("empty type pattern".to_string());
    }
    let mut parts = rest.split(';');
    let label = parts.next().unwrap_or("").trim();
    if label.is_empty() {
        return Err("empty label".to_string());
    }

    let mut filter = FieldFilter::All;
    let mut filter_set = false;
    for option in parts {
        let option = option.trim();
        if option.is_empty() {
            continue;
        }
        let parsed = if option == "all" {
            FieldFilter::All
        } else if let Some(list) = option.strip_prefix("fields=") {
            FieldFilter::Only(parse_names(list)?)
        } else if let Some(list) = option.strip_prefix("hide=") {
            FieldFilter::Hide(parse_names(list)?)
        } else {
            return Err(format!("unknown option `{option}`"));
        };
        if filter_set {
            return Err("only one of all/fields/hide is allowed".to_string());
        }
        filter = parsed;
        filter_set = true;
    }

    Ok(Renderer::new(pattern, TypePattern::new(pattern), label).with_fields(filter))
}

/// Split a comma-separated field list, rejecting an empty result.
fn parse_names(list: &str) -> Result<Vec<String>, String> {
    let names: Vec<String> = list
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect();
    if names.is_empty() {
        return Err("empty field list".to_string());
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bitmap() -> DebugObject {
        DebugObject::new("android.graphics.Bitmap")
            .with_field("mWidth", "1080")
            .with_field("mHeight", "1920")
            .with_field("mConfig", "ARGB_8888")
            .with_field("mBuffer", "[B@1a2b")
    }

    #[test]
    fn exact_pattern_matches_only_the_full_type() {
        let pattern = TypePattern::new("android.graphics.Bitmap");
        assert!(pattern.matches("android.graphics.Bitmap"));
        assert!(!pattern.matches("android.graphics.BitmapFactory"));
        assert!(!pattern.matches("Bitmap"));
        assert!(!pattern.matches("android.graphics.bitmap"));
    }

    #[test]
    fn wildcards_match_prefix_suffix_and_everything() {
        let suffix = TypePattern::new("*MeasureSpec");
        assert!(suffix.matches("android.view.View$MeasureSpec"));
        assert!(!suffix.matches("android.view.View$MeasureSpec2"));

        // `.` is literal, not a wildcard: a nested `$` class needs `*$`.
        let nested = TypePattern::new("android.view.*$MeasureSpec");
        assert!(nested.matches("android.view.View$MeasureSpec"));
        assert!(!nested.matches("android.view.View.MeasureSpec"));

        let prefix = TypePattern::new("android.view.*");
        assert!(prefix.matches("android.view.View"));
        assert!(prefix.matches("android.view."));
        assert!(!prefix.matches("android.widget.TextView"));

        let any = TypePattern::new("*");
        assert!(any.matches(""));
        assert!(any.matches("anything.at.All"));

        let empty = TypePattern::new("");
        assert!(empty.matches(""));
        assert!(!empty.matches("X"));
    }

    #[test]
    fn wildcard_backtracks_across_several_stars() {
        let pattern = TypePattern::new("a*b*c");
        assert!(pattern.matches("aXbYc"));
        assert!(pattern.matches("abc"));
        assert!(!pattern.matches("acb"));
    }

    #[test]
    fn no_matching_rule_keeps_the_raw_display() {
        let registry = RendererRegistry::new();
        let rendered = registry.render(&bitmap());
        assert!(!rendered.is_custom());
        assert_eq!(rendered.renderer, None);
        assert_eq!(
            rendered.display,
            "android.graphics.Bitmap(mWidth=1080, mHeight=1920, mConfig=ARGB_8888, mBuffer=[B@1a2b)"
        );
        assert_eq!(rendered.children, bitmap().fields);
        assert_eq!(rendered.raw, bitmap());
    }

    #[test]
    fn label_interpolates_matching_fields() {
        let rule = Renderer::new(
            "Bitmap",
            TypePattern::new("android.graphics.Bitmap"),
            "{mWidth}x{mHeight}",
        );
        let rendered = rule.render(&bitmap());
        assert_eq!(rendered.display, "1080x1920");
        assert!(rendered.is_custom());
        assert_eq!(rendered.renderer.as_deref(), Some("Bitmap"));
    }

    #[test]
    fn unknown_placeholders_and_braces_stay_readable() {
        let fields = vec![Field::new("width", "42")];
        assert_eq!(interpolate("{width} {height}", &fields), "42 {height}");
        assert_eq!(interpolate("{{width}} = {width}", &fields), "{width} = 42");
        assert_eq!(interpolate("open {width", &fields), "open {width");
        assert_eq!(interpolate("tail }", &fields), "tail }");
        assert_eq!(interpolate("{ width }", &fields), "42");
        assert_eq!(interpolate("", &fields), "");
    }

    #[test]
    fn fields_only_keeps_listed_children() {
        let rule = Renderer::new("Bitmap", TypePattern::new("*"), "{mWidth}x{mHeight}")
            .with_fields(FieldFilter::Only(vec![
                "mWidth".to_string(),
                "mHeight".to_string(),
            ]));
        let rendered = rule.render(&bitmap());
        let names: Vec<&str> = rendered
            .children
            .iter()
            .map(|field| field.name.as_str())
            .collect();
        assert_eq!(names, ["mWidth", "mHeight"]);
        // Filtered children never remove the raw fields.
        assert_eq!(rendered.raw_field("mConfig"), Some("ARGB_8888"));
        assert_eq!(rendered.raw.fields.len(), 4);
    }

    #[test]
    fn hide_drops_listed_children() {
        let filter = FieldFilter::Hide(vec!["mBuffer".to_string()]);
        assert!(filter.keep(&Field::new("mWidth", "1")));
        assert!(!filter.keep(&Field::new("mBuffer", "[B@1")));
        assert!(FieldFilter::All.keep(&Field::new("anything", "1")));
        assert!(!FieldFilter::Only(Vec::new()).keep(&Field::new("anything", "1")));
    }

    #[test]
    fn last_matching_rule_wins() {
        let mut registry = RendererRegistry::new();
        registry.add(Renderer::new("Any", TypePattern::new("*"), "any"));
        registry.add(Renderer::new(
            "Bitmap",
            TypePattern::new("android.graphics.Bitmap"),
            "bitmap",
        ));
        assert_eq!(registry.render(&bitmap()).display, "bitmap");

        // Re-adding the broad rule moves it to the front of the line again.
        registry.add(Renderer::new("Any", TypePattern::new("*"), "any again"));
        assert_eq!(registry.render(&bitmap()).display, "any again");
        assert_eq!(registry.rules().len(), 2);
    }

    #[test]
    fn remove_deletes_every_rule_with_the_name() {
        let mut registry = RendererRegistry::new();
        registry.add(Renderer::new("A", TypePattern::new("a"), "a"));
        registry.add(Renderer::new("B", TypePattern::new("b"), "b"));
        assert!(registry.remove("A"));
        assert!(!registry.remove("A"));
        assert!(registry.get("A").is_none());
        assert!(registry.get("B").is_some());
        assert_eq!(registry.rules().len(), 1);
    }

    #[test]
    fn config_parses_rules_and_options() {
        let registry = RendererRegistry::from_config(
            "# debugger renderers\n\
             android.graphics.Bitmap => {mWidth}x{mHeight}; fields=mWidth, mHeight\n\
             *.MeasureSpec => mode={mode}, size={size}; hide=raw\n\
             java.util.ArrayList => size={size}\n",
        );
        assert!(registry.errors().is_empty(), "{:?}", registry.errors());
        assert_eq!(registry.rules().len(), 3);

        let bitmap_rule = registry
            .get("android.graphics.Bitmap")
            .expect("bitmap rule");
        assert_eq!(bitmap_rule.fields, FieldFilter::Only(vec![
            "mWidth".to_string(),
            "mHeight".to_string()
        ]));
        let measure_rule = registry.get("*.MeasureSpec").expect("measure rule");
        assert_eq!(measure_rule.fields, FieldFilter::Hide(vec!["raw".to_string()]));

        let rendered = registry.render(&bitmap());
        assert_eq!(rendered.display, "1080x1920");
        assert_eq!(rendered.children.len(), 2);
    }

    #[test]
    fn config_reports_bad_lines_and_keeps_good_ones() {
        let registry = RendererRegistry::from_config(
            "no arrow here\n\
             => missing pattern\n\
             type.only =>\n\
             good.Type => ok; fields=\n\
             good.Type => ok; bogus=1\n\
             good.Type => ok; fields=a; hide=b\n\
             final.Type => fine\n",
        );
        let messages: Vec<(usize, &str)> = registry
            .errors()
            .iter()
            .map(|error| (error.line, error.message.as_str()))
            .collect();
        assert_eq!(messages.len(), 6, "{messages:?}");
        assert_eq!(messages[0].0, 1);
        assert_eq!(messages[1].0, 2);
        assert_eq!(messages[2].0, 3);
        assert_eq!(messages[3].0, 4);
        assert_eq!(messages[4].0, 5);
        assert_eq!(messages[5].0, 6);
        // The last valid line still loads.
        assert!(registry.get("final.Type").is_some());
        assert_eq!(registry.rules().len(), 1);
        // Errors render with their line number.
        assert!(registry.errors()[0].to_string().starts_with("line 1: "));
    }

    #[test]
    fn config_accepts_crlf_and_skips_blank_lines() {
        let registry = RendererRegistry::from_config(
            "\r\n  \r\n# comment\r\nA => {x}\r\n   B   =>   {y}   \r\n",
        );
        assert!(registry.errors().is_empty(), "{:?}", registry.errors());
        assert_eq!(registry.rules().len(), 2);
        assert_eq!(registry.rules()[0].pattern.as_str(), "A");
        assert_eq!(registry.rules()[1].label, "{y}");
    }

    #[test]
    fn empty_objects_and_fields_never_panic() {
        let registry = RendererRegistry::with_defaults();
        let empty = DebugObject::default();
        let rendered = registry.render(&empty);
        assert_eq!(rendered.display, "");
        assert!(rendered.children.is_empty());
        assert_eq!(rendered.raw_field("x"), None);

        let anonymous = DebugObject::new("");
        assert_eq!(registry.render(&anonymous).display, "");

        let rule = Renderer::new("Empty", TypePattern::new(""), "{missing}");
        assert_eq!(rule.render(&empty).display, "{missing}");
    }

    #[test]
    fn defaults_render_known_android_types_and_fall_back() {
        let registry = RendererRegistry::with_defaults();
        let bitmap = registry.render(&bitmap());
        assert_eq!(bitmap.display, "1080x1920");
        assert_eq!(bitmap.children.len(), 2);

        let spec = DebugObject::new("android.view.View$MeasureSpec")
            .with_field("mode", "EXACTLY")
            .with_field("size", "1080");
        assert_eq!(registry.render(&spec).display, "mode=EXACTLY, size=1080");

        let other = DebugObject::new("com.example.Foo").with_field("a", "1");
        assert_eq!(registry.render(&other).display, "com.example.Foo(a=1)");
        assert!(!registry.render(&other).is_custom());
    }

    #[test]
    fn unicode_values_round_trip_through_matching_and_labels() {
        let registry = RendererRegistry::from_config("ü*.Größe => {label} ({bytes} B)\n");
        assert!(registry.errors().is_empty());
        let object = DebugObject::new("ümlaut.Größe")
            .with_field("label", "héllo → 世界")
            .with_field("bytes", "42");
        let rendered = registry.render(&object);
        assert_eq!(rendered.display, "héllo → 世界 (42 B)");
    }

    #[test]
    fn adding_a_rule_with_the_same_name_replaces_it() {
        let mut registry = RendererRegistry::new();
        registry.add(Renderer::new("R", TypePattern::new("a"), "one"));
        registry.add(Renderer::new("R", TypePattern::new("b"), "two"));
        assert_eq!(registry.rules().len(), 1);
        assert_eq!(registry.get("R").map(|rule| rule.label.as_str()), Some("two"));
        assert!(registry.matching("a").is_none());
        assert!(registry.matching("b").is_some());
    }
}
