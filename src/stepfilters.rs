//! Debugger step filters (catalog RS-610).
//!
//! While stepping, the debugger regularly lands in code the user does not own:
//! `java.util.*`, `javax.*`, synthetic bridge methods, constructors, static
//! initializers. Step filters describe what to step *through* instead of
//! stopping in, while the project's own helper code still stops normally.
//!
//! # Configuration format
//!
//! The configuration is line based so it can live in a settings file, an
//! `rstudio` config entry or a dialog text field:
//!
//! ```text
//! # master switch
//! enabled = true
//! # method kinds to step through
//! skip = synthetic, constructors
//! # class patterns, one per line
//! filter = java.*
//! filter = javax.*
//! # a leading '!' adds the entry disabled
//! filter = !kotlin.*
//! ```
//!
//! Keys are `enabled` (boolean), `skip` (comma separated [`SkipKind`] names,
//! may repeat) and `filter` (a class pattern, optionally prefixed with `!` for
//! disabled or `+` for enabled). Unknown keys, unknown skip names and
//! unparsable booleans are ignored: a settings file edited by hand must never
//! break the debugger. Blank lines, `#` and `//` comments are ignored and CRLF
//! is accepted like LF.
//!
//! [`StepFilters::render`] writes the same format back, so
//! `parse(render(x)) == x` for any configuration built through the API.
//!
//! # Matching
//!
//! A pattern is matched against the fully qualified class name with glob
//! semantics: `*` matches any run of characters (dots included) and `?`
//! matches exactly one character. A pattern without a wildcard also matches
//! everything below it as a package: `com.library` matches `com.library` and
//! `com.library.Foo` but not `com.libraryx.Foo`, because the separator is a
//! dot. Matching is case sensitive, like Java class names.
//!
//! The master switch gates everything: with `enabled = false` nothing is
//! skipped, whatever the individual entries say. This module is the pure model
//! only - it sends no JDWP request and draws no UI - so it compiles and tests
//! on its own: `rustc --edition 2021 --test src/stepfilters.rs`.

/// A kind of generated or boilerplate method the stepper can skip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SkipKind {
    /// Compiler-generated methods (lambdas, bridges, Kotlin `$default`).
    Synthetic,
    /// `static { ... }` blocks, shown as `<clinit>`.
    StaticInitializer,
    /// Constructors, shown as `<init>` or the class name.
    Constructor,
    /// Trivial `getX` / `isX` accessors.
    SimpleGetter,
}

impl SkipKind {
    /// Every kind, in display order.
    pub const ALL: [SkipKind; 4] = [
        SkipKind::Synthetic,
        SkipKind::StaticInitializer,
        SkipKind::Constructor,
        SkipKind::SimpleGetter,
    ];

    /// Lower-case name used in the settings format.
    pub fn name(self) -> &'static str {
        match self {
            SkipKind::Synthetic => "synthetic",
            SkipKind::StaticInitializer => "static-initializer",
            SkipKind::Constructor => "constructor",
            SkipKind::SimpleGetter => "simple-getter",
        }
    }

    /// Parse a settings name, accepting the common aliases.
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "synthetic" | "generated" => Some(SkipKind::Synthetic),
            "static-initializer" | "static_initializer" | "static" | "clinit" => {
                Some(SkipKind::StaticInitializer)
            }
            "constructor" | "constructors" | "ctors" | "ctor" | "init" => {
                Some(SkipKind::Constructor)
            }
            "simple-getter" | "simple_getter" | "getter" | "getters" => {
                Some(SkipKind::SimpleGetter)
            }
            _ => None,
        }
    }

    /// Position in [`SkipKind::ALL`], used to keep the list deterministic.
    fn order(self) -> usize {
        SkipKind::ALL
            .iter()
            .position(|kind| *kind == self)
            .unwrap_or(0)
    }
}

/// One class pattern and whether it participates in skipping.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filter {
    /// Pattern exactly as entered, e.g. `java.*` or `com.library`.
    pub pattern: String,
    /// Disabled entries stay in the list but match nothing.
    pub enabled: bool,
}

impl Filter {
    /// Whether this filter's pattern matches `class`.
    pub fn matches(&self, class: &str) -> bool {
        matches_pattern(&self.pattern, class)
    }
}

/// Why a frame would be stepped through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkipReason {
    /// An enabled class filter matched; carries its pattern.
    Class(String),
    /// A generated method.
    Synthetic,
    /// A static initializer.
    StaticInitializer,
    /// A constructor.
    Constructor,
    /// A trivial getter.
    SimpleGetter,
}

impl SkipReason {
    /// Short human-readable explanation for a status line.
    pub fn describe(&self) -> String {
        match self {
            SkipReason::Class(pattern) => format!("matches `{pattern}`"),
            SkipReason::Synthetic => "synthetic method".to_string(),
            SkipReason::StaticInitializer => "static initializer".to_string(),
            SkipReason::Constructor => "constructor".to_string(),
            SkipReason::SimpleGetter => "simple getter".to_string(),
        }
    }
}

/// One paused frame, as the debugger reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// Fully qualified class, e.g. `com.app.Main`.
    pub class: String,
    /// Method currently executing, e.g. `onClick` or `<init>`.
    pub method: String,
    /// Source path when the debugger knows it.
    pub file: Option<String>,
    /// Compiler flag for a generated method, when the backend reports it.
    pub synthetic: bool,
}

impl Frame {
    /// A frame without a source file or the synthetic flag.
    pub fn new(class: impl Into<String>, method: impl Into<String>) -> Self {
        Frame {
            class: class.into(),
            method: method.into(),
            file: None,
            synthetic: false,
        }
    }

    /// Attach a source path.
    pub fn with_file(mut self, file: impl Into<String>) -> Self {
        self.file = Some(file.into());
        self
    }

    /// Mark the method as compiler generated.
    pub fn synthetic(mut self) -> Self {
        self.synthetic = true;
        self
    }

    /// Last dot segment of the class name (`Outer$Inner` keeps its `$`).
    pub fn simple_class_name(&self) -> &str {
        self.class.rsplit('.').next().unwrap_or(&self.class)
    }

    /// Whether the frame is a generated method.
    ///
    /// The backend flag is authoritative. Without it, names that javac,
    /// kotlinc and annotation processors generate are recognized: `$` in the
    /// method name (bridges, lambdas, Kotlin `$default`) and the `access$`
    /// prefix.
    pub fn is_synthetic(&self) -> bool {
        self.synthetic || self.method.contains('$') || self.method.starts_with("access$")
    }

    /// Whether the frame is a static initializer.
    pub fn is_static_initializer(&self) -> bool {
        self.method == "<clinit>" || self.method == "static"
    }

    /// Whether the frame is a constructor.
    pub fn is_constructor(&self) -> bool {
        self.method == "<init>" || self.method == self.simple_class_name()
    }

    /// Whether the frame is a trivial `getX` / `isX` accessor.
    ///
    /// Name based by design: a real UI would ask the bytecode index, which the
    /// debugger does not always expose. `getaway` and `island` are not getters
    /// because the character after the prefix is not uppercase.
    pub fn is_simple_getter(&self) -> bool {
        let rest = self
            .method
            .strip_prefix("get")
            .or_else(|| self.method.strip_prefix("is"));
        rest.is_some_and(|rest| rest.chars().next().is_some_and(|ch| ch.is_uppercase()))
    }
}

/// The whole step-filter configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepFilters {
    enabled: bool,
    filters: Vec<Filter>,
    skip: Vec<SkipKind>,
}

impl Default for StepFilters {
    /// The stock configuration: the usual JDK and Kotlin packages are listed
    /// and enabled, but the master switch starts off so stepping behavior is
    /// unchanged until the user opts in.
    fn default() -> Self {
        let mut filters = StepFilters::empty();
        for pattern in [
            "java.*",
            "javax.*",
            "sun.*",
            "com.sun.*",
            "jdk.*",
            "kotlin.*",
        ] {
            filters.add(pattern);
        }
        filters
    }
}

impl StepFilters {
    /// No filters, master switch off.
    pub fn empty() -> Self {
        StepFilters {
            enabled: false,
            filters: Vec::new(),
            skip: Vec::new(),
        }
    }

    /// Whether the master switch is on.
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Flip the master switch.
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    /// All class filters in list order, enabled or not.
    pub fn filters(&self) -> &[Filter] {
        &self.filters
    }

    /// The enabled filters only.
    pub fn enabled_filters(&self) -> impl Iterator<Item = &Filter> {
        self.filters.iter().filter(|filter| filter.enabled)
    }

    /// Look one entry up by its exact pattern.
    pub fn filter(&self, pattern: &str) -> Option<&Filter> {
        self.filters
            .iter()
            .find(|filter| filter.pattern == pattern.trim())
    }

    /// Add an enabled pattern.
    ///
    /// Returns `false` for an empty pattern, one containing whitespace or a
    /// comma (both are settings separators), or a duplicate.
    pub fn add(&mut self, pattern: &str) -> bool {
        self.push(pattern, true)
    }

    /// Add a pattern that stays disabled.
    pub fn add_disabled(&mut self, pattern: &str) -> bool {
        self.push(pattern, false)
    }

    fn push(&mut self, pattern: &str, enabled: bool) -> bool {
        let pattern = pattern.trim();
        if !valid_pattern(pattern) || self.filters.iter().any(|filter| filter.pattern == pattern) {
            return false;
        }
        self.filters.push(Filter {
            pattern: pattern.to_string(),
            enabled,
        });
        true
    }

    /// Remove an entry by pattern. Returns whether one was removed.
    pub fn remove(&mut self, pattern: &str) -> bool {
        let before = self.filters.len();
        self.filters
            .retain(|filter| filter.pattern != pattern.trim());
        self.filters.len() != before
    }

    /// Enable or disable one entry. Returns whether it exists.
    pub fn set_filter_enabled(&mut self, pattern: &str, enabled: bool) -> bool {
        match self
            .filters
            .iter_mut()
            .find(|filter| filter.pattern == pattern.trim())
        {
            Some(filter) => {
                filter.enabled = enabled;
                true
            }
            None => false,
        }
    }

    /// First enabled filter matching `class`, in list order.
    pub fn matching_filter(&self, class: &str) -> Option<&Filter> {
        self.enabled_filters()
            .find(|filter| filter.matches(class))
    }

    /// Whether `class` would be stepped through by a class filter.
    pub fn should_skip_class(&self, class: &str) -> bool {
        self.enabled && self.matching_filter(class).is_some()
    }

    /// The configured method kinds, in [`SkipKind::ALL`] order.
    pub fn skip_kinds(&self) -> &[SkipKind] {
        &self.skip
    }

    /// Whether one method kind is skipped.
    pub fn skips(&self, kind: SkipKind) -> bool {
        self.skip.contains(&kind)
    }

    /// Add or remove one method kind.
    pub fn set_skip(&mut self, kind: SkipKind, on: bool) {
        let present = self.skip.contains(&kind);
        if on && !present {
            self.skip.push(kind);
            self.skip.sort_by_key(|kind| kind.order());
        } else if !on {
            self.skip.retain(|kept| *kept != kind);
        }
    }

    /// Why `frame` would be stepped through, or `None` when it is a normal
    /// stop.
    ///
    /// The class filters are checked first, then the method kinds in
    /// [`SkipKind::ALL`] order, so the reported reason is stable.
    pub fn should_skip_frame(&self, frame: &Frame) -> Option<SkipReason> {
        if !self.enabled {
            return None;
        }
        if let Some(filter) = self.matching_filter(&frame.class) {
            return Some(SkipReason::Class(filter.pattern.clone()));
        }
        if self.skips(SkipKind::Synthetic) && frame.is_synthetic() {
            return Some(SkipReason::Synthetic);
        }
        if self.skips(SkipKind::StaticInitializer) && frame.is_static_initializer() {
            return Some(SkipReason::StaticInitializer);
        }
        if self.skips(SkipKind::Constructor) && frame.is_constructor() {
            return Some(SkipReason::Constructor);
        }
        if self.skips(SkipKind::SimpleGetter) && frame.is_simple_getter() {
            return Some(SkipReason::SimpleGetter);
        }
        None
    }

    /// Index of the first frame (innermost first) that would be a normal stop.
    pub fn first_visible(&self, frames: &[Frame]) -> Option<usize> {
        frames
            .iter()
            .position(|frame| self.should_skip_frame(frame).is_none())
    }

    /// One-line state for a status bar or the debugger toolbar.
    pub fn summary(&self) -> String {
        if !self.enabled {
            return "step filters off".to_string();
        }
        let enabled = self.filters.iter().filter(|filter| filter.enabled).count();
        let mut parts = vec![format!("{enabled}/{} class filters", self.filters.len())];
        if !self.skip.is_empty() {
            let names: Vec<&str> = self.skip.iter().map(|kind| kind.name()).collect();
            parts.push(format!("skip {}", names.join(", ")));
        }
        format!("step filters on: {}", parts.join("; "))
    }

    /// Parse the settings format described in the module documentation.
    ///
    /// Parsing starts from an empty configuration, so a file that omits
    /// `filter` lines has no class filters. Repeated keys accumulate; a
    /// duplicate pattern keeps its first occurrence (and its first state).
    pub fn parse(text: &str) -> Self {
        let mut filters = StepFilters::empty();
        for raw in text.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            match key.trim() {
                "enabled" => {
                    if let Some(on) = parse_bool(value) {
                        filters.enabled = on;
                    }
                }
                "filter" | "class" => {
                    let value = value.trim();
                    if let Some(disabled) = value.strip_prefix('!') {
                        filters.add_disabled(disabled);
                    } else {
                        filters.add(value.strip_prefix('+').unwrap_or(value));
                    }
                }
                "skip" => {
                    for part in value.split(',') {
                        if let Some(kind) = SkipKind::parse(part) {
                            filters.set_skip(kind, true);
                        }
                    }
                }
                _ => {}
            }
        }
        filters
    }

    /// Write the configuration in the settings format (round-trips through
    /// [`StepFilters::parse`]).
    pub fn render(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!("enabled = {}\n", self.enabled));
        if !self.skip.is_empty() {
            let names: Vec<&str> = self.skip.iter().map(|kind| kind.name()).collect();
            out.push_str(&format!("skip = {}\n", names.join(", ")));
        }
        for filter in &self.filters {
            out.push_str("filter = ");
            if !filter.enabled {
                out.push('!');
            }
            out.push_str(&filter.pattern);
            out.push('\n');
        }
        out
    }
}

/// Whether `pattern` is usable as a class filter.
fn valid_pattern(pattern: &str) -> bool {
    !pattern.is_empty()
        && !pattern
            .chars()
            .any(|ch| ch.is_whitespace() || ch == ',')
        && !pattern.chars().any(|ch| ch.is_control())
}

/// Parse a settings boolean, accepting the usual spellings.
fn parse_bool(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Some(true),
        "false" | "0" | "no" | "off" => Some(false),
        _ => None,
    }
}

/// Glob match of a class pattern against a fully qualified class name.
///
/// `*` spans any characters (dots included), `?` matches one. Without a
/// wildcard the pattern is also a package prefix: `com.library` matches
/// `com.library.Foo` but not `com.libraryx.Foo`. Empty patterns match
/// nothing, and `*` alone matches everything.
pub fn matches_pattern(pattern: &str, class: &str) -> bool {
    let pattern = pattern.trim();
    if pattern.is_empty() {
        return false;
    }
    if !pattern.contains('*') && !pattern.contains('?') {
        return class == pattern
            || (class.len() > pattern.len()
                && class.starts_with(pattern)
                && class.as_bytes()[pattern.len()] == b'.');
    }
    let pattern: Vec<char> = pattern.chars().collect();
    let class: Vec<char> = class.chars().collect();
    glob(&pattern, &class)
}

/// Iterative wildcard match with a backtrack point for the last `*`.
///
/// Iterative on purpose: a recursive matcher can blow the stack on a pattern
/// like `*a*a*a...` against a long class name. Every index stays in bounds by
/// construction, and the loop always advances either the text or the mark.
fn glob(pattern: &[char], text: &[char]) -> bool {
    let mut p = 0;
    let mut t = 0;
    let mut star: Option<usize> = None;
    let mut mark = 0;
    while t < text.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == text[t]) {
            p += 1;
            t += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some(p);
            p += 1;
            mark = t;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_lists_standard_packages_but_stays_off() {
        let filters = StepFilters::default();
        assert!(!filters.is_enabled());
        assert!(filters.filters().len() >= 5);
        assert!(filters.filters().iter().all(|filter| filter.enabled));
        assert!(filters.skip_kinds().is_empty());
    }

    #[test]
    fn exact_package_prefix_matches_at_dot_boundary() {
        assert!(matches_pattern("com.library", "com.library"));
        assert!(matches_pattern("com.library", "com.library.Foo"));
        assert!(matches_pattern("com.library", "com.library.internal.Bar"));
        assert!(!matches_pattern("com.library", "com.libraryx.Foo"));
        assert!(!matches_pattern("com.library", "com.lib"));
    }

    #[test]
    fn star_spans_dots() {
        assert!(matches_pattern("java.*", "java.util.List"));
        assert!(matches_pattern("java.*", "java.lang.String"));
        assert!(!matches_pattern("java.*", "javax.swing.JFrame"));
        assert!(matches_pattern("*.NoteTest", "com.app.NoteTest"));
        assert!(matches_pattern("*.Test", "com.app.Note.Test"));
        assert!(!matches_pattern("*.Test", "com.app.NoteTest"));
    }

    #[test]
    fn question_mark_matches_exactly_one_character() {
        assert!(matches_pattern("com?.app", "com1.app"));
        assert!(!matches_pattern("com?.app", "com.app"));
        assert!(!matches_pattern("com?.app", "com12.app"));
        // One char, not one byte: a multi-byte character counts once.
        assert!(matches_pattern("com.?.app", "com.é.app"));
    }

    #[test]
    fn multiple_stars_backtrack_correctly() {
        assert!(matches_pattern("*a*b*c", "xxaxxbxxc"));
        assert!(matches_pattern("**", "anything"));
        assert!(!matches_pattern("*a*b*c", "xxaxxc"));
        assert!(matches_pattern("com.*.ui.*Test", "com.app.ui.MainTest"));
    }

    #[test]
    fn empty_and_odd_patterns_never_panic() {
        assert!(!matches_pattern("", "com.app.Main"));
        assert!(!matches_pattern("   ", "com.app.Main"));
        assert!(matches_pattern("*", ""));
        assert!(!matches_pattern("?", ""));
    }

    #[test]
    fn add_rejects_invalid_and_duplicate_patterns() {
        let mut filters = StepFilters::empty();
        assert!(filters.add("com.library.*"));
        assert!(filters.add("  com.other.*  "));
        assert!(!filters.add("com.library.*"));
        assert!(!filters.add(""));
        assert!(!filters.add("has space"));
        assert!(!filters.add("has,comma"));
        assert_eq!(filters.filters().len(), 2);
        assert_eq!(filters.filters()[1].pattern, "com.other.*");
    }

    #[test]
    fn disable_enable_and_remove_entries() {
        let mut filters = StepFilters::empty();
        filters.add("java.*");
        assert!(filters.add_disabled("kotlin.*"));
        assert!(!filters.filter("kotlin.*").expect("entry").enabled);
        assert!(filters.set_filter_enabled("kotlin.*", true));
        assert!(filters.filter("kotlin.*").expect("entry").enabled);
        assert!(!filters.set_filter_enabled("missing.*", true));
        assert!(filters.remove("java.*"));
        assert!(!filters.remove("java.*"));
        assert_eq!(filters.filters().len(), 1);
    }

    #[test]
    fn matching_filter_prefers_first_enabled_entry() {
        let mut filters = StepFilters::empty();
        filters.add_disabled("java.*");
        filters.add("java.util.*");
        assert_eq!(
            filters.matching_filter("java.util.List").map(|filter| filter.pattern.as_str()),
            Some("java.util.*")
        );
        assert!(filters.matching_filter("java.lang.String").is_none());
    }

    #[test]
    fn skip_kinds_are_kept_in_catalog_order() {
        let mut filters = StepFilters::empty();
        filters.set_skip(SkipKind::SimpleGetter, true);
        filters.set_skip(SkipKind::Synthetic, true);
        filters.set_skip(SkipKind::Constructor, true);
        assert_eq!(
            filters.skip_kinds(),
            &[
                SkipKind::Synthetic,
                SkipKind::Constructor,
                SkipKind::SimpleGetter
            ]
        );
        filters.set_skip(SkipKind::Constructor, false);
        assert!(!filters.skips(SkipKind::Constructor));
        assert!(filters.skips(SkipKind::Synthetic));
    }

    #[test]
    fn skip_kind_names_round_trip() {
        for kind in SkipKind::ALL {
            assert_eq!(SkipKind::parse(kind.name()), Some(kind));
        }
        assert_eq!(SkipKind::parse("GETTERS"), Some(SkipKind::SimpleGetter));
        assert_eq!(SkipKind::parse("bogus"), None);
    }

    #[test]
    fn frame_method_kinds_are_classified() {
        assert!(Frame::new("com.app.Foo", "<clinit>").is_static_initializer());
        assert!(Frame::new("com.app.Foo", "<init>").is_constructor());
        assert!(Frame::new("com.app.Foo", "Foo").is_constructor());
        assert!(Frame::new("com.app.Foo", "getName").is_simple_getter());
        assert!(Frame::new("com.app.Foo", "isReady").is_simple_getter());
        assert!(!Frame::new("com.app.Foo", "getaway").is_simple_getter());
        assert!(!Frame::new("com.app.Foo", "island").is_simple_getter());
        assert!(!Frame::new("com.app.Foo", "compute").is_simple_getter());
    }

    #[test]
    fn synthetic_detection_uses_flag_and_name() {
        assert!(Frame::new("com.app.Foo", "bar").synthetic().is_synthetic());
        assert!(Frame::new("com.app.Foo", "access$000").is_synthetic());
        assert!(Frame::new("com.app.Foo", "run$lambda").is_synthetic());
        assert!(!Frame::new("com.app.Foo", "run").is_synthetic());
    }

    #[test]
    fn master_switch_gates_everything() {
        let mut filters = StepFilters::empty();
        filters.add("com.library.*");
        filters.set_skip(SkipKind::Synthetic, true);
        let class_frame = Frame::new("com.library.Util", "run");
        let synthetic = Frame::new("com.app.Foo", "$anonfun");
        assert!(filters.should_skip_frame(&class_frame).is_none());
        assert!(filters.should_skip_frame(&synthetic).is_none());

        filters.set_enabled(true);
        assert_eq!(
            filters.should_skip_frame(&class_frame),
            Some(SkipReason::Class("com.library.*".to_string()))
        );
        assert_eq!(
            filters.should_skip_frame(&synthetic),
            Some(SkipReason::Synthetic)
        );
    }

    #[test]
    fn disabled_class_filter_does_not_skip() {
        let mut filters = StepFilters::empty();
        filters.set_enabled(true);
        filters.add_disabled("java.*");
        assert!(filters.should_skip_frame(&Frame::new("java.util.List", "size")).is_none());
    }

    #[test]
    fn class_filter_wins_over_method_kind() {
        let mut filters = StepFilters::empty();
        filters.set_enabled(true);
        filters.add("java.*");
        filters.set_skip(SkipKind::Constructor, true);
        assert_eq!(
            filters.should_skip_frame(&Frame::new("java.util.ArrayList", "<init>")),
            Some(SkipReason::Class("java.*".to_string()))
        );
    }

    #[test]
    fn method_kinds_apply_without_a_class_match() {
        let mut filters = StepFilters::empty();
        filters.set_enabled(true);
        filters.set_skip(SkipKind::StaticInitializer, true);
        filters.set_skip(SkipKind::Constructor, true);
        filters.set_skip(SkipKind::SimpleGetter, true);

        assert_eq!(
            filters.should_skip_frame(&Frame::new("com.app.Foo", "<clinit>")),
            Some(SkipReason::StaticInitializer)
        );
        assert_eq!(
            filters.should_skip_frame(&Frame::new("com.app.Foo", "Foo")),
            Some(SkipReason::Constructor)
        );
        assert_eq!(
            filters.should_skip_frame(&Frame::new("com.app.Foo", "getName")),
            Some(SkipReason::SimpleGetter)
        );
        assert!(filters.should_skip_frame(&Frame::new("com.app.Foo", "compute")).is_none());
    }

    #[test]
    fn first_visible_walks_past_filtered_frames() {
        let mut filters = StepFilters::empty();
        filters.set_enabled(true);
        filters.add("java.*");
        filters.set_skip(SkipKind::Constructor, true);
        let frames = vec![
            Frame::new("java.util.ArrayList", "get"),
            Frame::new("com.app.Helper", "<init>"),
            Frame::new("com.app.Main", "onCreate"),
        ];
        assert_eq!(filters.first_visible(&frames), Some(2));
        assert_eq!(filters.first_visible(&[]), None);
    }

    #[test]
    fn parse_applies_every_documented_key() {
        let text = "\
# debugger settings\r
enabled = yes\r
skip = synthetic, bogus, constructors\r
filter = java.*\r
filter = !kotlin.*\r
filter=+androidx.*\r
unknown = value\r
";
        let filters = StepFilters::parse(text);
        assert!(filters.is_enabled());
        assert!(filters.skips(SkipKind::Synthetic));
        assert!(filters.skips(SkipKind::Constructor));
        assert!(!filters.skips(SkipKind::SimpleGetter));
        assert_eq!(filters.filters().len(), 3);
        assert!(filters.filter("kotlin.*").is_some_and(|filter| !filter.enabled));
        assert!(filters.filter("androidx.*").is_some_and(|filter| filter.enabled));
    }

    #[test]
    fn parse_ignores_malformed_input() {
        let filters = StepFilters::parse(
            "enabled = maybe\nfilter =\nfilter = !\nskip = ,,\n= lonely value\njust words\n",
        );
        assert!(!filters.is_enabled());
        assert!(filters.filters().is_empty());
        assert!(filters.skip_kinds().is_empty());
        assert_eq!(filters, StepFilters::empty());
    }

    #[test]
    fn parse_keeps_first_duplicate_state() {
        let filters = StepFilters::parse("filter = java.*\nfilter = !java.*\n");
        assert_eq!(filters.filters().len(), 1);
        assert!(filters.filters()[0].enabled);
    }

    #[test]
    fn render_round_trips_through_parse() {
        let mut filters = StepFilters::empty();
        filters.set_enabled(true);
        filters.set_skip(SkipKind::Synthetic, true);
        filters.set_skip(SkipKind::SimpleGetter, true);
        filters.add("java.*");
        filters.add_disabled("com.generated.*");
        let rendered = filters.render();
        assert!(rendered.contains("enabled = true"));
        assert!(rendered.contains("filter = !com.generated.*"));
        assert_eq!(StepFilters::parse(&rendered), filters);
    }

    #[test]
    fn render_of_empty_lists_only_the_switch() {
        assert_eq!(StepFilters::empty().render(), "enabled = false\n");
    }

    #[test]
    fn summary_reports_switch_and_counts() {
        let mut filters = StepFilters::default();
        assert_eq!(filters.summary(), "step filters off");
        filters.set_enabled(true);
        filters.set_skip(SkipKind::Constructor, true);
        assert_eq!(
            filters.summary(),
            "step filters on: 6/6 class filters; skip constructor"
        );
    }

    #[test]
    fn skip_reason_descriptions() {
        assert_eq!(SkipReason::Synthetic.describe(), "synthetic method");
        assert_eq!(
            SkipReason::Class("java.*".to_string()).describe(),
            "matches `java.*`"
        );
    }

    #[test]
    fn long_wildcard_input_terminates() {
        // Backtracking must stay linear enough to finish; a recursive matcher
        // would be the one to blow the stack here.
        let pattern = "*a*a*a*a*a*a*a*a*a*b";
        let class = "a".repeat(4_000);
        assert!(!matches_pattern(pattern, &class));
        assert!(matches_pattern("*", &class));
    }
}
