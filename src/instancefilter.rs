//! Instance-filtered breakpoints for the debugger (parity catalog RS-608).
//!
//! A breakpoint normally suspends on every hit. An *instance filter* narrows
//! it to hits whose `this` object is one of the listed instances, so a shared
//! method stops only for the object being debugged and every other caller runs
//! through.
//!
//! # Filter text
//!
//! One filter per line; blank lines and lines starting with `#` are ignored.
//! Each filter is `[class-pattern][@object-id]`:
//!
//! ```text
//! # stop for any instance of this class
//! com.example.Session
//! # stop for one object only
//! com.example.Session@0x4d2
//! # stop for object 0x4d2 whatever its class
//! @0x4d2
//! # classes in a package or any sub-package
//! com.example.*
//! ```
//!
//! * A class pattern is an exact binary name (`com.example.Foo`,
//!   `com.example.Foo$Inner`), a package prefix ending in `*`
//!   (`com.example.*`), or `*` for every class.
//! * An object id is the VM identity of one object, in decimal (`1234`) or
//!   hexadecimal (`0x4d2`).
//!
//! At least one part must be present, so `@` alone is rejected. A filter with
//! both parts matches only when both match; several filters are OR-ed; an
//! empty set suspends on every hit. Malformed text produces a [`FilterError`]
//! with the failing line and column - parsing never panics.
//!
//! Debuggers also report classes as JVM descriptors (`Lcom/example/Foo;`);
//! [`normalize_class_name`] maps those to the dotted binary form used here.

use std::fmt;

/// Identity of one object in the debuggee, as reported by the VM.
///
/// JDWP hands out opaque `long` ids that are only meaningful while the
/// debugger session is attached. The id is displayed in hexadecimal because
/// that is how debugger views spell it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ObjectId(i64);

impl ObjectId {
    /// Wrap a raw VM id.
    pub fn new(raw: i64) -> ObjectId {
        ObjectId(raw)
    }

    /// The raw VM id.
    pub fn raw(self) -> i64 {
        self.0
    }

    /// Parse a decimal (`1234`) or hexadecimal (`0x4d2`) id.
    ///
    /// The text must be a non-negative integer that fits in 64 bits.
    pub fn parse(text: &str) -> Result<ObjectId, FilterError> {
        parse_object_id(text.trim()).map_err(|error| position_in(text, error))
    }
}

impl fmt::Display for ObjectId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "0x{:x}", self.0)
    }
}

/// Runtime identity of an object that hit a breakpoint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstanceRef {
    /// VM identity of the object.
    pub object_id: ObjectId,
    /// Runtime binary class name in dotted form, e.g. `com.example.Foo$Inner`.
    pub class: String,
}

impl InstanceRef {
    /// Build a reference from a raw id and a class name.
    ///
    /// The class name goes through [`normalize_class_name`], so a JVM
    /// descriptor such as `Lcom/example/Foo;` is accepted too.
    pub fn new(object_id: i64, class: &str) -> InstanceRef {
        InstanceRef {
            object_id: ObjectId::new(object_id),
            class: normalize_class_name(class),
        }
    }
}

/// Map a class name to the dotted binary form used by filters.
///
/// `Lcom/example/Foo;` becomes `com.example.Foo` and inner-class slashes
/// become dots. Names that are already dotted pass through unchanged.
pub fn normalize_class_name(name: &str) -> String {
    let name = name.trim();
    let name = name
        .strip_prefix('L')
        .and_then(|rest| rest.strip_suffix(';'))
        .unwrap_or(name);
    name.replace('/', ".")
}

/// Class part of an instance filter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClassPattern {
    /// `*`: every class.
    Any,
    /// An exact binary name, e.g. `com.example.Foo`.
    Exact(String),
    /// A trailing `*`: every class whose name starts with the stem. The stem
    /// keeps the final `.`, so `com.example.*` matches sub-packages too.
    Prefix(String),
}

impl ClassPattern {
    /// Parse a class pattern: `*`, a binary name, or a name ending in `*`.
    pub fn parse(text: &str) -> Result<ClassPattern, FilterError> {
        parse_class_pattern(text).map_err(|error| position_in(text, error))
    }

    /// Whether a normalized class name fits this pattern.
    pub fn matches(&self, class: &str) -> bool {
        match self {
            ClassPattern::Any => true,
            ClassPattern::Exact(name) => class == name,
            ClassPattern::Prefix(stem) => class.starts_with(stem.as_str()),
        }
    }

    /// Human-readable description for tooltips and status text.
    pub fn describe(&self) -> String {
        match self {
            ClassPattern::Any => "any class".to_string(),
            ClassPattern::Exact(name) => format!("class {name}"),
            ClassPattern::Prefix(stem) => format!("classes starting with {stem}"),
        }
    }
}

impl fmt::Display for ClassPattern {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ClassPattern::Any => f.write_str("*"),
            ClassPattern::Exact(name) => f.write_str(name),
            ClassPattern::Prefix(stem) => write!(f, "{stem}*"),
        }
    }
}

/// One parsed instance filter.
///
/// At least one of the two parts is always present; a filter built by
/// [`InstanceFilter::parse`] or [`InstanceFilter::new`] can never be empty.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstanceFilter {
    class: Option<ClassPattern>,
    object_id: Option<ObjectId>,
}

impl InstanceFilter {
    /// Build a filter from its parts, or `None` when both are absent.
    pub fn new(class: Option<ClassPattern>, object_id: Option<ObjectId>) -> Option<InstanceFilter> {
        if class.is_none() && object_id.is_none() {
            None
        } else {
            Some(InstanceFilter { class, object_id })
        }
    }

    /// Parse `[class-pattern][@object-id]`.
    pub fn parse(text: &str) -> Result<InstanceFilter, FilterError> {
        parse_filter(text).map_err(|error| position_in(text, error))
    }

    /// The class pattern, when the filter restricts the class.
    pub fn class(&self) -> Option<&ClassPattern> {
        self.class.as_ref()
    }

    /// The object id, when the filter restricts the instance.
    pub fn object_id(&self) -> Option<ObjectId> {
        self.object_id
    }

    /// Whether the object satisfies every part this filter carries.
    pub fn matches(&self, instance: &InstanceRef) -> bool {
        let class_matches = match &self.class {
            Some(pattern) => pattern.matches(&instance.class),
            None => true,
        };
        let id_matches = match self.object_id {
            Some(id) => id == instance.object_id,
            None => true,
        };
        class_matches && id_matches
    }

    /// Human-readable description for tooltips and status text.
    pub fn describe(&self) -> String {
        match (&self.class, self.object_id) {
            (Some(class), Some(id)) => format!("instance {id} of {}", class.describe()),
            (Some(class), None) => class.describe(),
            (None, Some(id)) => format!("instance {id}"),
            (None, None) => "no filter".to_string(),
        }
    }
}

impl fmt::Display for InstanceFilter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(class) = &self.class {
            write!(f, "{class}")?;
        }
        if let Some(id) = self.object_id {
            write!(f, "@{id}")?;
        }
        Ok(())
    }
}

/// Outcome of applying a filter set to one breakpoint hit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// No filters configured: the hit suspends.
    Unfiltered,
    /// The filter at this index matched: the hit suspends.
    Matched(usize),
    /// Filters exist but none matched: the hit is skipped.
    Rejected,
}

impl Verdict {
    /// Whether the debugger should suspend on this hit.
    pub fn suspends(self) -> bool {
        matches!(self, Verdict::Unfiltered | Verdict::Matched(_))
    }

    /// Short explanation for a status line or tooltip.
    pub fn reason(self) -> &'static str {
        match self {
            Verdict::Unfiltered => "no instance filter",
            Verdict::Matched(_) => "instance matches a filter",
            Verdict::Rejected => "instance matches no filter",
        }
    }
}

/// The instance filters attached to one breakpoint.
///
/// Filters are OR-ed: a hit suspends when it matches any of them. An empty set
/// is the default "no filtering" state and matches every instance.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InstanceFilterSet {
    filters: Vec<InstanceFilter>,
}

impl InstanceFilterSet {
    /// An empty set: no filtering.
    pub fn new() -> InstanceFilterSet {
        InstanceFilterSet::default()
    }

    /// Parse the multi-line filter field (see the [module docs](self)).
    pub fn parse(text: &str) -> Result<InstanceFilterSet, FilterError> {
        let mut filters = Vec::new();
        for (index, line) in text.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            match parse_filter(trimmed) {
                Ok(filter) => filters.push(filter),
                Err((kind, offset)) => {
                    let leading = line.len() - line.trim_start().len();
                    let offset = offset.min(trimmed.len());
                    let column = 1
                        + line[..leading].chars().count()
                        + trimmed[..offset].chars().count();
                    return Err(FilterError {
                        line: index + 1,
                        column,
                        kind,
                    });
                }
            }
        }
        Ok(InstanceFilterSet { filters })
    }

    /// Build a set from already parsed filters.
    pub fn from_filters(filters: Vec<InstanceFilter>) -> InstanceFilterSet {
        InstanceFilterSet { filters }
    }

    /// Append one filter.
    pub fn push(&mut self, filter: InstanceFilter) {
        self.filters.push(filter);
    }

    /// Whether the set contains no filter.
    pub fn is_empty(&self) -> bool {
        self.filters.is_empty()
    }

    /// Number of filters in the set.
    pub fn len(&self) -> usize {
        self.filters.len()
    }

    /// Iterate over the filters in their configured order.
    pub fn iter(&self) -> impl Iterator<Item = &InstanceFilter> {
        self.filters.iter()
    }

    /// Decide what one breakpoint hit should do.
    pub fn evaluate(&self, instance: &InstanceRef) -> Verdict {
        if self.filters.is_empty() {
            return Verdict::Unfiltered;
        }
        for (index, filter) in self.filters.iter().enumerate() {
            if filter.matches(instance) {
                return Verdict::Matched(index);
            }
        }
        Verdict::Rejected
    }

    /// Whether the hit should suspend.
    pub fn matches(&self, instance: &InstanceRef) -> bool {
        self.evaluate(instance).suspends()
    }

    /// Canonical filter text; parsing the result gives an equal set.
    pub fn render(&self) -> String {
        self.filters
            .iter()
            .map(|filter| filter.to_string())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Human-readable description for tooltips and status text.
    pub fn describe(&self) -> String {
        match self.filters.as_slice() {
            [] => "no instance filter".to_string(),
            [only] => only.describe(),
            many => {
                let parts = many
                    .iter()
                    .map(InstanceFilter::describe)
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("one of {} instance filters: {parts}", many.len())
            }
        }
    }
}

impl fmt::Display for InstanceFilterSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.render())
    }
}

impl FromIterator<InstanceFilter> for InstanceFilterSet {
    fn from_iter<T: IntoIterator<Item = InstanceFilter>>(iter: T) -> InstanceFilterSet {
        InstanceFilterSet {
            filters: iter.into_iter().collect(),
        }
    }
}

/// Why a filter could not be parsed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterErrorKind {
    /// Neither a class name nor an object id was given.
    Empty,
    /// More than one `@`.
    TooManyAtSigns,
    /// `@` with nothing after it.
    EmptyObjectId,
    /// The object id is not decimal digits or `0x` plus hex digits.
    InvalidObjectId,
    /// The object id does not fit in a signed 64-bit integer.
    ObjectIdOverflow,
    /// The class name is not a valid binary name.
    InvalidClass,
    /// `*` appears anywhere except at the end of the pattern.
    WildcardNotLast,
}

impl FilterErrorKind {
    /// One-line explanation of the problem.
    pub fn message(self) -> &'static str {
        match self {
            FilterErrorKind::Empty => "expected a class name, an object id, or both",
            FilterErrorKind::TooManyAtSigns => {
                "only one `@` may separate the class from the object id"
            }
            FilterErrorKind::EmptyObjectId => "object id after `@` is empty",
            FilterErrorKind::InvalidObjectId => {
                "object id must be decimal digits or `0x` followed by hex digits"
            }
            FilterErrorKind::ObjectIdOverflow => "object id does not fit in 64 bits",
            FilterErrorKind::InvalidClass => "class name is not a valid binary name",
            FilterErrorKind::WildcardNotLast => {
                "`*` is only allowed at the end of a package pattern"
            }
        }
    }
}

/// Parse error with the position of the offending text.
///
/// Lines and columns are 1-based and count characters, not bytes, so a
/// non-ASCII class name still points at the right column.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilterError {
    /// 1-based line of the filter text.
    pub line: usize,
    /// 1-based character column where the problem starts.
    pub column: usize,
    /// What went wrong.
    pub kind: FilterErrorKind,
}

impl fmt::Display for FilterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "line {}, column {}: {}",
            self.line,
            self.column,
            self.kind.message()
        )
    }
}

impl std::error::Error for FilterError {}

/// Turn a `(kind, byte offset)` pair into a positioned error for `text`.
fn position_in(text: &str, (kind, offset): (FilterErrorKind, usize)) -> FilterError {
    let trimmed = text.trim_start();
    let leading = text.len() - trimmed.len();
    let offset = offset.min(trimmed.len());
    FilterError {
        line: 1,
        column: 1 + text[..leading].chars().count() + trimmed[..offset].chars().count(),
        kind,
    }
}

/// Parse one filter, returning the error's byte offset into `text`.
fn parse_filter(text: &str) -> Result<InstanceFilter, (FilterErrorKind, usize)> {
    let text = text.trim();
    if text.is_empty() {
        return Err((FilterErrorKind::Empty, 0));
    }
    let ats = text
        .match_indices('@')
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    if ats.len() > 1 {
        return Err((FilterErrorKind::TooManyAtSigns, ats[1]));
    }

    let (class_text, id_raw) = match ats.first() {
        Some(&at) => (&text[..at], Some(&text[at + 1..])),
        None => (text, None),
    };

    let class = if class_text.trim().is_empty() {
        None
    } else {
        Some(parse_class_pattern(class_text.trim())?)
    };

    let object_id = match id_raw {
        Some(raw) => {
            let leading = raw.len() - raw.trim_start().len();
            let id = raw.trim();
            let base = ats[0] + 1 + leading;
            if id.is_empty() {
                return Err((FilterErrorKind::EmptyObjectId, base));
            }
            let parsed = parse_object_id(id).map_err(|(kind, offset)| (kind, base + offset))?;
            Some(parsed)
        }
        None => None,
    };

    match (class, object_id) {
        (None, None) => Err((FilterErrorKind::Empty, 0)),
        (class, object_id) => Ok(InstanceFilter { class, object_id }),
    }
}

/// Parse a class pattern, returning the error's byte offset into `text`.
fn parse_class_pattern(text: &str) -> Result<ClassPattern, (FilterErrorKind, usize)> {
    let text = text.trim();
    if text.is_empty() {
        return Err((FilterErrorKind::Empty, 0));
    }
    if let Some(star) = text.find('*') {
        if star + 1 != text.len() {
            return Err((FilterErrorKind::WildcardNotLast, star));
        }
        if star == 0 {
            return Ok(ClassPattern::Any);
        }
        let stem = &text[..star];
        let Some(package) = stem.strip_suffix('.') else {
            return Err((FilterErrorKind::WildcardNotLast, star));
        };
        if !valid_class_name(package) {
            return Err((FilterErrorKind::InvalidClass, 0));
        }
        return Ok(ClassPattern::Prefix(stem.to_string()));
    }
    if !valid_class_name(text) {
        return Err((FilterErrorKind::InvalidClass, 0));
    }
    Ok(ClassPattern::Exact(text.to_string()))
}

/// Whether `name` is a dotted binary class name (`com.example.Foo$Inner`).
fn valid_class_name(name: &str) -> bool {
    !name.is_empty()
        && name.split(['.', '$']).all(|segment| {
            let mut chars = segment.chars();
            match chars.next() {
                Some(first) if first == '_' || first.is_alphabetic() => {
                    chars.all(|c| c == '_' || c.is_alphanumeric())
                }
                _ => false,
            }
        })
}

/// Parse an object id, returning the error's byte offset into `text`.
fn parse_object_id(text: &str) -> Result<ObjectId, (FilterErrorKind, usize)> {
    let (digits, radix, base) =
        if let Some(rest) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
            (rest, 16u32, 2)
        } else {
            (text, 10u32, 0)
        };
    if digits.is_empty() {
        return Err((FilterErrorKind::InvalidObjectId, text.len()));
    }
    let mut value: i128 = 0;
    for (index, ch) in digits.char_indices() {
        let Some(digit) = ch.to_digit(radix) else {
            return Err((FilterErrorKind::InvalidObjectId, base + index));
        };
        value = value * i128::from(radix) + i128::from(digit);
        if value > i128::from(i64::MAX) {
            return Err((FilterErrorKind::ObjectIdOverflow, base + index));
        }
    }
    Ok(ObjectId(value as i64))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn instance(id: i64, class: &str) -> InstanceRef {
        InstanceRef::new(id, class)
    }

    #[test]
    fn parses_an_exact_class_filter() {
        let filter = InstanceFilter::parse("com.example.Session").unwrap();
        assert_eq!(filter.class(), Some(&ClassPattern::Exact("com.example.Session".into())));
        assert_eq!(filter.object_id(), None);
        assert_eq!(filter.to_string(), "com.example.Session");
    }

    #[test]
    fn parses_a_class_and_decimal_id() {
        let filter = InstanceFilter::parse("com.example.Session@1234").unwrap();
        assert_eq!(filter.object_id(), Some(ObjectId::new(1234)));
        assert!(filter.matches(&instance(1234, "com.example.Session")));
    }

    #[test]
    fn parses_a_class_and_hex_id() {
        let filter = InstanceFilter::parse("com.example.Session@0x4d2").unwrap();
        assert_eq!(filter.object_id(), Some(ObjectId::new(0x4d2)));
        assert_eq!(filter.to_string(), "com.example.Session@0x4d2");
    }

    #[test]
    fn parses_an_id_only_filter() {
        let filter = InstanceFilter::parse("@42").unwrap();
        assert_eq!(filter.class(), None);
        assert_eq!(filter.object_id(), Some(ObjectId::new(42)));
        assert!(filter.matches(&instance(42, "anything.At.All")));
        assert!(!filter.matches(&instance(43, "anything.At.All")));
    }

    #[test]
    fn star_matches_every_class() {
        let pattern = ClassPattern::parse("*").unwrap();
        assert_eq!(pattern, ClassPattern::Any);
        assert!(pattern.matches("com.example.Foo"));
        assert!(pattern.matches(""));
    }

    #[test]
    fn package_wildcard_is_a_prefix_match() {
        let pattern = ClassPattern::parse("com.example.*").unwrap();
        assert_eq!(pattern, ClassPattern::Prefix("com.example.".into()));
        assert!(pattern.matches("com.example.Foo"));
        assert!(pattern.matches("com.example.sub.Foo$Inner"));
        assert!(!pattern.matches("com.examples.Foo"));
        assert!(!pattern.matches("org.example.Foo"));
    }

    #[test]
    fn nested_class_names_keep_their_dollar() {
        let filter = InstanceFilter::parse("com.example.Outer$Inner").unwrap();
        assert!(filter.matches(&instance(1, "com.example.Outer$Inner")));
        assert!(!filter.matches(&instance(1, "com.example.Outer")));
    }

    #[test]
    fn descriptor_class_names_are_normalized() {
        assert_eq!(normalize_class_name("Lcom/example/Foo;"), "com.example.Foo");
        assert_eq!(normalize_class_name(" com/example/Foo "), "com.example.Foo");
        assert_eq!(normalize_class_name("com.example.Foo"), "com.example.Foo");
        let filter = InstanceFilter::parse("com.example.Foo").unwrap();
        assert!(filter.matches(&instance(7, "Lcom/example/Foo;")));
    }

    #[test]
    fn filter_matches_class_and_id_together() {
        let filter = InstanceFilter::parse("com.example.Session@9").unwrap();
        assert!(filter.matches(&instance(9, "com.example.Session")));
        assert!(!filter.matches(&instance(10, "com.example.Session")));
        assert!(!filter.matches(&instance(9, "com.example.Other")));
    }

    #[test]
    fn class_only_filter_ignores_the_id() {
        let filter = InstanceFilter::parse("com.example.Session").unwrap();
        assert!(filter.matches(&instance(1, "com.example.Session")));
        assert!(filter.matches(&instance(99, "com.example.Session")));
        assert!(!filter.matches(&instance(1, "com.example.SessionFactory")));
    }

    #[test]
    fn set_is_or_of_filters() {
        let set = InstanceFilterSet::parse("com.example.A\ncom.example.B@5").unwrap();
        assert_eq!(set.len(), 2);
        assert_eq!(set.evaluate(&instance(1, "com.example.A")), Verdict::Matched(0));
        assert_eq!(set.evaluate(&instance(5, "com.example.B")), Verdict::Matched(1));
        assert_eq!(set.evaluate(&instance(6, "com.example.B")), Verdict::Rejected);
        assert_eq!(set.evaluate(&instance(1, "com.example.C")), Verdict::Rejected);
    }

    #[test]
    fn empty_set_suspends_everything() {
        let set = InstanceFilterSet::new();
        assert!(set.is_empty());
        assert_eq!(set.evaluate(&instance(1, "com.example.Foo")), Verdict::Unfiltered);
        assert!(set.matches(&instance(1, "com.example.Foo")));
        assert!(Verdict::Unfiltered.suspends());
    }

    #[test]
    fn verdict_reports_the_matching_filter_index() {
        let set = InstanceFilterSet::parse("@1\n@2\n@3").unwrap();
        assert_eq!(set.evaluate(&instance(2, "x.Y")), Verdict::Matched(1));
        assert_eq!(Verdict::Matched(1).reason(), "instance matches a filter");
    }

    #[test]
    fn verdict_rejects_when_no_filter_matches() {
        let set = InstanceFilterSet::parse("com.example.A").unwrap();
        let verdict = set.evaluate(&instance(1, "com.example.B"));
        assert_eq!(verdict, Verdict::Rejected);
        assert!(!verdict.suspends());
        assert_eq!(verdict.reason(), "instance matches no filter");
    }

    #[test]
    fn multiline_text_accepts_comments_and_blank_lines() {
        let text = "# keep the anchor object\n\n  com.example.A  \n   # another comment\n@77\n";
        let set = InstanceFilterSet::parse(text).unwrap();
        assert_eq!(set.len(), 2);
        assert_eq!(set.render(), "com.example.A\n@0x4d");
    }

    #[test]
    fn render_round_trips() {
        let set = InstanceFilterSet::parse("com.example.A@0x10\ncom.example.*\n*").unwrap();
        let reparsed = InstanceFilterSet::parse(&set.render()).unwrap();
        assert_eq!(reparsed, set);
        assert_eq!(set.to_string(), set.render());
    }

    #[test]
    fn display_uses_hex_for_ids() {
        assert_eq!(ObjectId::new(0x4d2).to_string(), "0x4d2");
        let filter = InstanceFilter::parse("Foo@255").unwrap();
        assert_eq!(filter.to_string(), "Foo@0xff");
    }

    #[test]
    fn rejects_an_empty_filter() {
        assert_eq!(InstanceFilter::parse("   ").unwrap_err().kind, FilterErrorKind::Empty);
        assert_eq!(InstanceFilterSet::parse("").unwrap().len(), 0);
    }

    #[test]
    fn rejects_a_missing_id() {
        let error = InstanceFilter::parse("com.example.Foo@").unwrap_err();
        assert_eq!(error.kind, FilterErrorKind::EmptyObjectId);
        assert_eq!(error.column, 17);
    }

    #[test]
    fn rejects_two_at_signs() {
        let error = InstanceFilter::parse("Foo@1@2").unwrap_err();
        assert_eq!(error.kind, FilterErrorKind::TooManyAtSigns);
        assert_eq!(error.column, 6);
    }

    #[test]
    fn rejects_a_non_numeric_id() {
        assert_eq!(
            InstanceFilter::parse("Foo@xyz").unwrap_err().kind,
            FilterErrorKind::InvalidObjectId
        );
        assert_eq!(
            InstanceFilter::parse("Foo@0x").unwrap_err().kind,
            FilterErrorKind::InvalidObjectId
        );
        assert_eq!(
            InstanceFilter::parse("Foo@-1").unwrap_err().kind,
            FilterErrorKind::InvalidObjectId
        );
    }

    #[test]
    fn rejects_an_overflowing_id() {
        let error = InstanceFilter::parse("Foo@99999999999999999999").unwrap_err();
        assert_eq!(error.kind, FilterErrorKind::ObjectIdOverflow);
        assert_eq!(ObjectId::parse("0x7fffffffffffffff").unwrap().raw(), i64::MAX);
        assert_eq!(
            ObjectId::parse("0x8000000000000000").unwrap_err().kind,
            FilterErrorKind::ObjectIdOverflow
        );
    }

    #[test]
    fn rejects_a_mid_name_wildcard() {
        assert_eq!(
            InstanceFilter::parse("com.*.Foo").unwrap_err().kind,
            FilterErrorKind::WildcardNotLast
        );
        assert_eq!(
            InstanceFilter::parse("com.exam*").unwrap_err().kind,
            FilterErrorKind::WildcardNotLast
        );
    }

    #[test]
    fn rejects_an_invalid_class_name() {
        for text in ["com..Foo", ".Foo", "com.example.", "Foo$", "$Foo", "com.1Foo"] {
            assert_eq!(
                InstanceFilter::parse(text).unwrap_err().kind,
                FilterErrorKind::InvalidClass,
                "{text}"
            );
        }
    }

    #[test]
    fn error_points_at_the_failing_line_and_column() {
        let text = "com.example.A\n  com.example.B@oops\n";
        let error = InstanceFilterSet::parse(text).unwrap_err();
        assert_eq!(error.line, 2);
        assert_eq!(error.column, 17);
        assert!(error.to_string().contains("line 2, column 17"));
        assert!(error.to_string().contains("object id"));
    }

    #[test]
    fn malformed_input_never_panics() {
        let samples = [
            "",
            " ",
            "@",
            "@@",
            "Foo@",
            "Foo@@1",
            "Foo@1@",
            "Foo@0x",
            "Foo@0Xzz",
            "Foo@-1",
            "Foo@+1",
            "Foo@ 1",
            "Foo@1 2",
            "Foo@999999999999999999999999999",
            "Foo@１２３",
            "*",
            "**",
            "*.Foo",
            "com.*.Foo",
            "com..Foo",
            "$",
            ".",
            "L;",
            "Lcom/example/Foo;",
            "[]",
            "[Lcom/example/Foo;",
            "日本語",
            "日本語@1",
            "日@本@1",
            "\n\n\n",
            "# only a comment\n",
            "Foo\n\n@\n",
            "Foo@1\nBar@",
        ];
        for sample in samples {
            let single = InstanceFilter::parse(sample);
            let set = InstanceFilterSet::parse(sample);
            // Either outcome is fine; the point is that neither call panics.
            let _ = single.map(|filter| filter.matches(&instance(1, "com.example.Foo")));
            let _ = set.map(|set| set.evaluate(&instance(1, "com.example.Foo")));
            let _ = ClassPattern::parse(sample);
            let _ = ObjectId::parse(sample);
        }
    }

    #[test]
    fn describe_explains_each_shape() {
        assert_eq!(InstanceFilter::parse("com.example.Foo").unwrap().describe(), "class com.example.Foo");
        assert_eq!(InstanceFilter::parse("@7").unwrap().describe(), "instance 0x7");
        assert_eq!(
            InstanceFilter::parse("com.example.*@7").unwrap().describe(),
            "instance 0x7 of classes starting with com.example."
        );
        assert_eq!(InstanceFilterSet::new().describe(), "no instance filter");
        assert_eq!(
            InstanceFilterSet::parse("A\nB").unwrap().describe(),
            "one of 2 instance filters: class A, class B"
        );
    }

    #[test]
    fn new_rejects_an_empty_filter() {
        assert_eq!(InstanceFilter::new(None, None), None);
        let filter = InstanceFilter::new(Some(ClassPattern::Any), None).unwrap();
        assert!(filter.matches(&instance(1, "anything")));
    }
}
