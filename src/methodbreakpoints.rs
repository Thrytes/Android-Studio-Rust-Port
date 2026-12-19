//! Method entry and exit breakpoints (parity catalog RS-603).
//!
//! A method breakpoint stops when control enters or leaves a method, without
//! naming a source line. It is how a debugger breaks on a method's exit to
//! inspect its return path when the source cannot be edited.
//!
//! On the wire these are JDWP event kinds 40 (`METHOD_ENTRY`) and 41
//! (`METHOD_EXIT`). A request carries modifiers - a hit count, a thread
//! restriction, class name patterns - and the VM reports a composite event
//! each time one fires. This module is the pure model behind the IDE's method
//! breakpoint list: it parses request specs and event lines, matches them,
//! applies hit-count and one-shot rules, and formats what the user should see.
//! It never talks to a VM, a file system or egui.
//!
//! # Request spec format
//!
//! One request per line. Tokens are separated by whitespace; the first token
//! is the kind (`entry` or `exit`, case-insensitive), the rest are `key=value`
//! pairs or flags:
//!
//! ```text
//! entry class=com.example.*
//! exit  class=com.example.data.Repository class=!com.example.data.internal.* count=3 once
//! entry thread=main disabled
//! ```
//!
//! | token | meaning |
//! |---|---|
//! | `class=PATTERN` | include classes matching `PATTERN`; repeatable |
//! | `class=!PATTERN` | exclude classes matching `PATTERN`; repeatable |
//! | `thread=NAME` | only events from this thread |
//! | `count=N` | stop on every Nth matching hit (`0` and `1` mean every hit) |
//! | `once` | disable the request after its first stop |
//! | `disabled` | start disabled |
//!
//! A pattern is matched against the whole binary class name
//! (`com.example.MainActivity`) where `*` matches any run of characters,
//! including none. When at least one include pattern is present a class must
//! match one of them; an exclusion always wins, whatever its order.
//!
//! # Event line format
//!
//! ```text
//! entry thread=main class=com.example.MainActivity method=onCreate sig=(Landroid/os/Bundle;)V at=MainActivity.kt:24
//! exit  thread=main class=com.example.MainActivity method=onCreate value=void at=MainActivity.kt:61
//! ```
//!
//! `thread`, `class` and `method` are required. `sig`, `at` and `value` are
//! optional; unknown keys and bare words are ignored so a log line from a
//! newer VM build still parses. A line that lacks a required field is dropped
//! by [`parse_trace`] instead of aborting the whole trace.
//!
//! Everything here is std-only and free of crate references, so the file can
//! be compiled and tested on its own as a crate root:
//! `rustc --edition 2021 --test src/methodbreakpoints.rs`.

use std::fmt;

/// JDWP event kind for a method entry event.
pub const METHOD_ENTRY_EVENT_KIND: u8 = 40;
/// JDWP event kind for a method exit event.
pub const METHOD_EXIT_EVENT_KIND: u8 = 41;

/// JDWP `EventRequest` modifier kind for a hit count.
pub const MODIFIER_COUNT: u8 = 1;
/// JDWP `EventRequest` modifier kind for a thread restriction.
pub const MODIFIER_THREAD_ONLY: u8 = 3;
/// JDWP `EventRequest` modifier kind for a class name pattern.
pub const MODIFIER_CLASS_MATCH: u8 = 5;
/// JDWP `EventRequest` modifier kind for an excluded class name pattern.
pub const MODIFIER_CLASS_EXCLUDE: u8 = 6;

/// Which side of a method call a breakpoint stops on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Stop when the method is entered.
    Entry,
    /// Stop when the method returns or throws.
    Exit,
}

impl Kind {
    /// Parse `entry` or `exit`, case-insensitively.
    ///
    /// Returns `None` for anything else, including an empty string.
    pub fn parse(word: &str) -> Option<Kind> {
        match word.trim().to_ascii_lowercase().as_str() {
            "entry" => Some(Kind::Entry),
            "exit" => Some(Kind::Exit),
            _ => None,
        }
    }

    /// The spelling used in spec and event lines.
    pub fn label(self) -> &'static str {
        match self {
            Kind::Entry => "entry",
            Kind::Exit => "exit",
        }
    }

    /// JDWP event kind: 40 for entry, 41 for exit.
    pub fn event_kind(self) -> u8 {
        match self {
            Kind::Entry => METHOD_ENTRY_EVENT_KIND,
            Kind::Exit => METHOD_EXIT_EVENT_KIND,
        }
    }

    /// Recover the kind from a JDWP event kind byte.
    pub fn from_event_kind(event_kind: u8) -> Option<Kind> {
        match event_kind {
            METHOD_ENTRY_EVENT_KIND => Some(Kind::Entry),
            METHOD_EXIT_EVENT_KIND => Some(Kind::Exit),
            _ => None,
        }
    }
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// One class name pattern of a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClassFilter {
    /// Classes must match this pattern (when any include exists).
    Include(String),
    /// Classes matching this pattern are never eligible.
    Exclude(String),
}

impl ClassFilter {
    /// Parse a pattern value; a leading `!` makes it an exclusion.
    ///
    /// An empty pattern (or a lone `!`) is rejected because it would either
    /// match nothing useful or silently match every class.
    pub fn parse(value: &str) -> Option<ClassFilter> {
        let value = value.trim();
        if let Some(rest) = value.strip_prefix('!') {
            if rest.is_empty() {
                None
            } else {
                Some(ClassFilter::Exclude(rest.to_string()))
            }
        } else if value.is_empty() {
            None
        } else {
            Some(ClassFilter::Include(value.to_string()))
        }
    }

    /// The bare pattern, without the `!` marker.
    pub fn pattern(&self) -> &str {
        match self {
            ClassFilter::Include(pattern) | ClassFilter::Exclude(pattern) => pattern,
        }
    }

    /// Whether this filter is an exclusion.
    pub fn is_exclude(&self) -> bool {
        matches!(self, ClassFilter::Exclude(_))
    }

    /// Whether `class_name` matches this filter's pattern.
    pub fn matches(&self, class_name: &str) -> bool {
        class_matches(self.pattern(), class_name)
    }
}

impl fmt::Display for ClassFilter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_exclude() {
            write!(f, "!{}", self.pattern())
        } else {
            f.write_str(self.pattern())
        }
    }
}

/// Match a whole class name against a `*` wildcard pattern.
///
/// Only `*` is special: it matches any run of characters, including an empty
/// one. Every other character, including `.`, `$` and `?`, is literal. The
/// matcher is the usual greedy scan with backtracking to the last `*`, so a
/// pattern full of stars stays linear-ish instead of exploding.
///
/// ```text
/// class_matches("com.example.*", "com.example.MainActivity")  == true
/// class_matches("*Activity",     "com.example.MainActivity")  == true
/// class_matches("com.example.*", "org.example.MainActivity")  == false
/// ```
pub fn class_matches(pattern: &str, class_name: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = class_name.chars().collect();
    let (mut p, mut t) = (0usize, 0usize);
    let mut star: Option<usize> = None;
    let mut resume = 0usize;
    while t < text.len() {
        if p < pattern.len() && pattern[p] == text[t] {
            p += 1;
            t += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some(p);
            p += 1;
            resume = t;
        } else if let Some(star_pos) = star {
            p = star_pos + 1;
            resume += 1;
            t = resume;
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == '*' {
        p += 1;
    }
    p == pattern.len()
}

/// A parsed method entry/exit breakpoint request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestSpec {
    /// Entry or exit.
    pub kind: Kind,
    /// Class name patterns, in the order the user wrote them.
    pub classes: Vec<ClassFilter>,
    /// Only events from this thread name, when set.
    pub thread: Option<String>,
    /// Stop on every Nth hit; always at least 1.
    pub count: u32,
    /// Disable after the first stop.
    pub once: bool,
    /// Whether the request is armed; `disabled` on the spec line clears it.
    pub enabled: bool,
}

impl RequestSpec {
    /// A request with no filters that stops on every hit.
    pub fn new(kind: Kind) -> RequestSpec {
        RequestSpec {
            kind,
            classes: Vec::new(),
            thread: None,
            count: 1,
            once: false,
            enabled: true,
        }
    }

    /// Parse one spec line.
    ///
    /// The error is a short human-readable message suitable for the
    /// breakpoint dialog; it names the offending token.
    pub fn parse(text: &str) -> Result<RequestSpec, String> {
        let mut tokens = text.split_whitespace();
        let kind_token = tokens
            .next()
            .ok_or_else(|| "empty request: expected `entry` or `exit`".to_string())?;
        let kind = Kind::parse(kind_token)
            .ok_or_else(|| format!("unknown kind `{kind_token}`: expected `entry` or `exit`"))?;
        let mut spec = RequestSpec::new(kind);
        let mut thread_seen = false;
        let mut count_seen = false;
        for token in tokens {
            match token {
                "once" => {
                    spec.once = true;
                    continue;
                }
                "disabled" => {
                    spec.enabled = false;
                    continue;
                }
                _ => {}
            }
            let Some((key, value)) = token.split_once('=') else {
                return Err(format!("unknown token `{token}`"));
            };
            match key {
                "class" => {
                    let filter = ClassFilter::parse(value)
                        .ok_or_else(|| format!("class pattern `{value}` is empty"))?;
                    spec.classes.push(filter);
                }
                "thread" => {
                    if value.is_empty() {
                        return Err("thread name is empty".to_string());
                    }
                    if thread_seen {
                        return Err("thread given more than once".to_string());
                    }
                    thread_seen = true;
                    spec.thread = Some(value.to_string());
                }
                "count" => {
                    if count_seen {
                        return Err("count given more than once".to_string());
                    }
                    count_seen = true;
                    let parsed: u32 = value
                        .parse()
                        .map_err(|_| format!("count `{value}` is not a number"))?;
                    // 0 and 1 both mean "every hit"; normalize so equality and
                    // round-tripping through Display are predictable.
                    spec.count = parsed.max(1);
                }
                _ => return Err(format!("unknown key `{key}`")),
            }
        }
        Ok(spec)
    }

    /// Whether the class name passes the include and exclude patterns.
    ///
    /// With no include pattern every class is eligible except excluded ones.
    /// Exclusion wins regardless of the order the filters were written in.
    pub fn class_eligible(&self, class_name: &str) -> bool {
        let mut has_include = false;
        let mut included = false;
        for filter in &self.classes {
            match filter {
                ClassFilter::Include(_) => {
                    has_include = true;
                    if filter.matches(class_name) {
                        included = true;
                    }
                }
                ClassFilter::Exclude(_) => {
                    if filter.matches(class_name) {
                        return false;
                    }
                }
            }
        }
        !has_include || included
    }

    /// Whether the thread name passes the optional restriction.
    pub fn thread_eligible(&self, thread: &str) -> bool {
        match &self.thread {
            Some(required) => required == thread,
            None => true,
        }
    }

    /// Whether an event satisfies kind, class and thread restrictions.
    pub fn matches(&self, event: &MethodEvent) -> bool {
        self.kind == event.kind
            && self.class_eligible(&event.class_name)
            && self.thread_eligible(&event.thread)
    }

    /// JDWP modifier kinds this request needs, in protocol order.
    ///
    /// `Count` (1) comes before `ThreadOnly` (3), then one `ClassMatch` (5)
    /// per include and one `ClassExclude` (6) per exclusion.
    pub fn modifier_kinds(&self) -> Vec<u8> {
        let mut kinds = Vec::new();
        if self.count > 1 {
            kinds.push(MODIFIER_COUNT);
        }
        if self.thread.is_some() {
            kinds.push(MODIFIER_THREAD_ONLY);
        }
        for filter in &self.classes {
            kinds.push(match filter {
                ClassFilter::Include(_) => MODIFIER_CLASS_MATCH,
                ClassFilter::Exclude(_) => MODIFIER_CLASS_EXCLUDE,
            });
        }
        kinds
    }
}

impl fmt::Display for RequestSpec {
    /// Canonical spec line; parsing it yields an equal request.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.kind.label())?;
        for filter in &self.classes {
            write!(f, " class={filter}")?;
        }
        if let Some(thread) = &self.thread {
            write!(f, " thread={thread}")?;
        }
        if self.count > 1 {
            write!(f, " count={}", self.count)?;
        }
        if self.once {
            f.write_str(" once")?;
        }
        if !self.enabled {
            f.write_str(" disabled")?;
        }
        Ok(())
    }
}

/// A spec file line that failed to parse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpecError {
    /// 1-based line number in the source text.
    pub line: usize,
    /// Human-readable reason.
    pub message: String,
}

impl fmt::Display for SpecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for SpecError {}

/// Parse a multi-line spec file.
///
/// Blank lines and lines starting with `#` are skipped; every other line
/// yields a result, so one bad line does not hide the rest. Line numbers in
/// errors refer to the original text.
pub fn parse_specs(text: &str) -> Vec<Result<RequestSpec, SpecError>> {
    let mut specs = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        specs.push(RequestSpec::parse(trimmed).map_err(|message| SpecError {
            line: index + 1,
            message,
        }));
    }
    specs
}

/// One method entry or exit event reported by the VM.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MethodEvent {
    /// Entry or exit.
    pub kind: Kind,
    /// Name of the thread that executed the method.
    pub thread: String,
    /// Binary class name, e.g. `com.example.MainActivity`.
    pub class_name: String,
    /// Method name, e.g. `onCreate`.
    pub method: String,
    /// JVM signature when the line carried one.
    pub signature: Option<String>,
    /// Source location, e.g. `MainActivity.kt:24`.
    pub location: Option<String>,
    /// Tagged return value on exit events (`void`, `0`, `{...}`).
    pub return_value: Option<String>,
}

impl MethodEvent {
    /// Parse one event line; `None` when it is not a method event.
    ///
    /// A line needs a valid kind plus `thread`, `class` and `method`. Unknown
    /// keys are ignored on purpose: VM log formats grow fields over time and
    /// an unknown one must not discard a usable event.
    pub fn parse(line: &str) -> Option<MethodEvent> {
        let mut tokens = line.split_whitespace();
        let kind = Kind::parse(tokens.next()?)?;
        let mut event = MethodEvent {
            kind,
            thread: String::new(),
            class_name: String::new(),
            method: String::new(),
            signature: None,
            location: None,
            return_value: None,
        };
        for token in tokens {
            let Some((key, value)) = token.split_once('=') else {
                continue;
            };
            match key {
                "thread" => event.thread = value.to_string(),
                "class" => event.class_name = value.to_string(),
                "method" => event.method = value.to_string(),
                "sig" => event.signature = Some(value.to_string()),
                "at" => event.location = Some(value.to_string()),
                "value" => event.return_value = Some(value.to_string()),
                _ => {}
            }
        }
        if event.thread.is_empty() || event.class_name.is_empty() || event.method.is_empty() {
            return None;
        }
        Some(event)
    }

    /// Short human-readable description for the debugger log.
    pub fn describe(&self) -> String {
        let location = self.location.as_deref().unwrap_or("unknown location");
        let value = match &self.return_value {
            Some(value) => format!(" = {value}"),
            None => String::new(),
        };
        format!(
            "{} {}.{} ({location}){value}",
            self.kind.label(),
            self.class_name,
            self.method
        )
    }
}

/// Parse a captured event trace, dropping lines that are not events.
///
/// Blank lines, `#` comments and malformed lines are skipped; the returned
/// events keep their original order.
pub fn parse_trace(text: &str) -> Vec<MethodEvent> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                None
            } else {
                MethodEvent::parse(line)
            }
        })
        .collect()
}

/// Outcome of feeding one event to a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HitDecision {
    /// Not a matching hit, not the Nth hit, or the request is disabled.
    Ignore,
    /// The request wants the debugger to suspend.
    Stop(Stop),
}

/// A stop requested by one breakpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stop {
    /// Request that fired.
    pub request_id: u32,
    /// Entry or exit.
    pub kind: Kind,
    /// Matching hit number, starting at 1.
    pub hit: u32,
    /// Whether a one-shot request disabled itself because of this stop.
    pub disabled_after: bool,
}

impl Stop {
    /// Message for the debugger console.
    pub fn message(&self, event: &MethodEvent) -> String {
        let suffix = if self.disabled_after {
            " - one-shot disabled"
        } else {
            ""
        };
        format!(
            "{} breakpoint at {}.{} (request {}, hit {}){suffix}",
            match self.kind {
                Kind::Entry => "Method entry",
                Kind::Exit => "Method exit",
            },
            event.class_name,
            event.method,
            self.request_id,
            self.hit
        )
    }
}

/// A request with its live hit counters.
#[derive(Debug, Clone)]
pub struct RequestState {
    id: u32,
    spec: RequestSpec,
    hits: u32,
    stops: u32,
    enabled: bool,
}

impl RequestState {
    /// Wrap a spec with an externally assigned request id.
    pub fn new(id: u32, spec: RequestSpec) -> RequestState {
        let enabled = spec.enabled;
        RequestState {
            id,
            spec,
            hits: 0,
            stops: 0,
            enabled,
        }
    }

    /// The request id reported with stops.
    pub fn id(&self) -> u32 {
        self.id
    }

    /// The configuration.
    pub fn spec(&self) -> &RequestSpec {
        &self.spec
    }

    /// Matching events seen so far, including ones that did not stop.
    pub fn hits(&self) -> u32 {
        self.hits
    }

    /// Stops produced so far.
    pub fn stops(&self) -> u32 {
        self.stops
    }

    /// Whether the request is currently armed.
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Arm or disarm the request.
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    /// Feed one event and decide whether to suspend.
    ///
    /// Only matching events advance the hit counter. With `count = N` the
    /// request stops on hits N, 2N, ...; `count = 1` stops on every hit. A
    /// one-shot request disables itself after its first stop.
    pub fn observe(&mut self, event: &MethodEvent) -> HitDecision {
        if !self.enabled || !self.spec.matches(event) {
            return HitDecision::Ignore;
        }
        self.hits += 1;
        let every = self.spec.count.max(1);
        if self.hits % every != 0 {
            return HitDecision::Ignore;
        }
        self.stops += 1;
        let disabled_after = self.spec.once;
        if disabled_after {
            self.enabled = false;
        }
        HitDecision::Stop(Stop {
            request_id: self.id,
            kind: event.kind,
            hit: self.hits,
            disabled_after,
        })
    }

    /// Clear hit and stop counters and restore the spec's initial arming.
    pub fn reset(&mut self) {
        self.hits = 0;
        self.stops = 0;
        self.enabled = self.spec.enabled;
    }
}

/// All method breakpoints of one debug session.
#[derive(Debug, Clone)]
pub struct BreakpointSet {
    next_id: u32,
    requests: Vec<RequestState>,
}

impl BreakpointSet {
    /// An empty set. Request ids start at 1.
    pub fn new() -> BreakpointSet {
        BreakpointSet {
            next_id: 1,
            requests: Vec::new(),
        }
    }

    /// Add a request and return its id.
    ///
    /// Ids increase monotonically and are never reused, even after removal,
    /// so a stale id in the UI cannot address a newer breakpoint.
    pub fn add(&mut self, spec: RequestSpec) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        self.requests.push(RequestState::new(id, spec));
        id
    }

    /// Remove a request by id.
    pub fn remove(&mut self, id: u32) -> bool {
        let before = self.requests.len();
        self.requests.retain(|request| request.id != id);
        self.requests.len() != before
    }

    /// Remove every request and report how many were removed.
    pub fn remove_all(&mut self) -> usize {
        let removed = self.requests.len();
        self.requests.clear();
        removed
    }

    /// Arm or disarm one request.
    pub fn set_enabled(&mut self, id: u32, enabled: bool) -> bool {
        match self.request_mut(id) {
            Some(request) => {
                request.set_enabled(enabled);
                true
            }
            None => false,
        }
    }

    /// Arm every request.
    pub fn enable_all(&mut self) {
        for request in &mut self.requests {
            request.set_enabled(true);
        }
    }

    /// Disarm every request.
    pub fn disable_all(&mut self) {
        for request in &mut self.requests {
            request.set_enabled(false);
        }
    }

    /// Look up one request.
    pub fn request(&self, id: u32) -> Option<&RequestState> {
        self.requests.iter().find(|request| request.id == id)
    }

    /// Look up one request mutably.
    pub fn request_mut(&mut self, id: u32) -> Option<&mut RequestState> {
        self.requests.iter_mut().find(|request| request.id == id)
    }

    /// Every request, in creation order.
    pub fn requests(&self) -> &[RequestState] {
        &self.requests
    }

    /// Requests that are currently armed.
    pub fn active(&self) -> Vec<&RequestState> {
        self.requests.iter().filter(|r| r.enabled()).collect()
    }

    /// Feed one event to every request and collect the stops in id order.
    pub fn observe(&mut self, event: &MethodEvent) -> Vec<Stop> {
        let mut stops = Vec::new();
        for request in &mut self.requests {
            if let HitDecision::Stop(stop) = request.observe(event) {
                stops.push(stop);
            }
        }
        stops
    }

    /// One-line status for the breakpoint panel.
    pub fn summary(&self) -> String {
        let armed = self.requests.iter().filter(|r| r.enabled()).count();
        let disabled = self.requests.len() - armed;
        let hits: u32 = self.requests.iter().map(|r| r.hits()).sum();
        let stops: u32 = self.requests.iter().map(|r| r.stops()).sum();
        format!(
            "{} requests ({armed} armed, {disabled} disabled), {hits} hits, {stops} stops",
            self.requests.len()
        )
    }
}

impl Default for BreakpointSet {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(text: &str) -> RequestSpec {
        RequestSpec::parse(text).expect("valid spec")
    }

    fn event(line: &str) -> MethodEvent {
        MethodEvent::parse(line).expect("valid event")
    }

    const MAIN_ENTRY: &str = "entry thread=main class=com.example.app.MainActivity method=onCreate sig=(Landroid/os/Bundle;)V at=MainActivity.kt:24";
    const MAIN_EXIT: &str = "exit thread=main class=com.example.app.MainActivity method=onCreate value=void at=MainActivity.kt:61";

    #[test]
    fn kind_parses_both_spellings() {
        assert_eq!(Kind::parse("entry"), Some(Kind::Entry));
        assert_eq!(Kind::parse("exit"), Some(Kind::Exit));
    }

    #[test]
    fn kind_is_case_insensitive() {
        assert_eq!(Kind::parse(" Entry "), Some(Kind::Entry));
        assert_eq!(Kind::parse("EXIT"), Some(Kind::Exit));
    }

    #[test]
    fn kind_rejects_unknown() {
        assert_eq!(Kind::parse(""), None);
        assert_eq!(Kind::parse("enter"), None);
        assert_eq!(Kind::parse("method-exit"), None);
    }

    #[test]
    fn kind_maps_to_jdwp_event_kinds() {
        assert_eq!(Kind::Entry.event_kind(), 40);
        assert_eq!(Kind::Exit.event_kind(), 41);
    }

    #[test]
    fn kind_from_event_kind_round_trips() {
        for kind in [Kind::Entry, Kind::Exit] {
            assert_eq!(Kind::from_event_kind(kind.event_kind()), Some(kind));
        }
        assert_eq!(Kind::from_event_kind(39), None);
    }

    #[test]
    fn wildcard_exact_match() {
        assert!(class_matches("com.example.Main", "com.example.Main"));
        assert!(!class_matches("com.example.Main", "com.example.MainActivity"));
    }

    #[test]
    fn wildcard_prefix() {
        assert!(class_matches("com.example.*", "com.example.MainActivity"));
        assert!(class_matches("com.example.*", "com.example.ui.Home"));
        assert!(!class_matches("com.example.*", "org.example.Main"));
    }

    #[test]
    fn wildcard_suffix() {
        assert!(class_matches("*Activity", "com.example.MainActivity"));
        assert!(!class_matches("*Activity", "com.example.MainActivityKt"));
    }

    #[test]
    fn wildcard_middle() {
        assert!(class_matches("com.*.Main", "com.example.Main"));
        assert!(class_matches("com.*.Main", "com.a.b.Main"));
    }

    #[test]
    fn wildcard_multiple_stars() {
        assert!(class_matches("*example*Activity", "com.example.app.MainActivity"));
        assert!(!class_matches("*example*Fragment", "com.example.app.MainActivity"));
    }

    #[test]
    fn wildcard_star_matches_empty() {
        assert!(class_matches("*", ""));
        assert!(class_matches("*", "anything"));
        assert!(class_matches("a*b", "ab"));
        assert!(class_matches("**", "x"));
    }

    #[test]
    fn wildcard_rejects_mismatch() {
        assert!(!class_matches("abc", "abd"));
        assert!(!class_matches("", "x"));
        assert!(!class_matches("x", ""));
    }

    #[test]
    fn wildcard_handles_unicode() {
        assert!(class_matches("ü*", "üñî"));
        assert!(class_matches("*é", "café"));
        assert!(!class_matches("?", "é"));
    }

    #[test]
    fn wildcard_pathological_pattern_terminates() {
        // Greedy backtracking stays polynomial; this must simply finish.
        let pattern = "*a*a*a*a*a*a*b";
        let text = "a".repeat(64);
        assert!(!class_matches(pattern, &text));
        assert!(class_matches(pattern, &(text + "b")));
    }

    #[test]
    fn class_filter_parses_include_and_exclude() {
        assert_eq!(
            ClassFilter::parse("com.example.*"),
            Some(ClassFilter::Include("com.example.*".to_string()))
        );
        assert_eq!(
            ClassFilter::parse("!com.example.internal.*"),
            Some(ClassFilter::Exclude("com.example.internal.*".to_string()))
        );
    }

    #[test]
    fn class_filter_rejects_empty() {
        assert_eq!(ClassFilter::parse(""), None);
        assert_eq!(ClassFilter::parse("!"), None);
        assert_eq!(ClassFilter::parse("  "), None);
    }

    #[test]
    fn class_filter_displays_with_bang() {
        assert_eq!(ClassFilter::parse("com.example.*").unwrap().to_string(), "com.example.*");
        assert_eq!(
            ClassFilter::parse("!com.example.internal.*").unwrap().to_string(),
            "!com.example.internal.*"
        );
    }

    #[test]
    fn spec_minimal() {
        let parsed = spec("entry");
        assert_eq!(parsed.kind, Kind::Entry);
        assert!(parsed.classes.is_empty());
        assert_eq!(parsed.thread, None);
        assert_eq!(parsed.count, 1);
        assert!(parsed.enabled);
        assert!(!parsed.once);
    }

    #[test]
    fn spec_full() {
        let parsed = spec(
            "exit class=com.example.data.Repository class=!com.example.data.internal.* thread=worker count=3 once disabled",
        );
        assert_eq!(parsed.kind, Kind::Exit);
        assert_eq!(
            parsed.classes,
            vec![
                ClassFilter::Include("com.example.data.Repository".to_string()),
                ClassFilter::Exclude("com.example.data.internal.*".to_string()),
            ]
        );
        assert_eq!(parsed.thread.as_deref(), Some("worker"));
        assert_eq!(parsed.count, 3);
        assert!(parsed.once);
        assert!(!parsed.enabled);
    }

    #[test]
    fn spec_count_zero_normalizes_to_one() {
        assert_eq!(spec("entry count=0").count, 1);
        assert_eq!(spec("entry count=1").count, 1);
        assert_eq!(spec("entry count=7").count, 7);
    }

    #[test]
    fn spec_rejects_unknown_token() {
        let error = RequestSpec::parse("entry wat").unwrap_err();
        assert!(error.contains("wat"), "{error}");
    }

    #[test]
    fn spec_rejects_unknown_key() {
        let error = RequestSpec::parse("entry colour=red").unwrap_err();
        assert!(error.contains("colour"), "{error}");
    }

    #[test]
    fn spec_rejects_bad_count() {
        assert!(RequestSpec::parse("entry count=many").is_err());
        assert!(RequestSpec::parse("entry count=-1").is_err());
        assert!(RequestSpec::parse("entry count=3 count=4").is_err());
    }

    #[test]
    fn spec_rejects_empty_class_pattern() {
        assert!(RequestSpec::parse("entry class=").is_err());
        assert!(RequestSpec::parse("entry class=!").is_err());
    }

    #[test]
    fn spec_rejects_duplicate_thread() {
        assert!(RequestSpec::parse("entry thread=main thread=worker").is_err());
        assert!(RequestSpec::parse("entry thread=").is_err());
    }

    #[test]
    fn spec_rejects_empty() {
        assert!(RequestSpec::parse("").is_err());
        assert!(RequestSpec::parse("   ").is_err());
    }

    #[test]
    fn spec_display_round_trips() {
        for text in [
            "entry",
            "exit class=com.example.* class=!com.example.internal.* thread=main count=4 once disabled",
            "entry count=1",
        ] {
            let parsed = spec(text);
            let reparsed = spec(&parsed.to_string());
            assert_eq!(parsed, reparsed, "round trip for `{text}`");
        }
    }

    #[test]
    fn parse_specs_reports_line_numbers() {
        let text = "# breakpoints\n\nentry\nexit count=x\nnope\n";
        let results = parse_specs(text);
        assert_eq!(results.len(), 3);
        assert!(results[0].is_ok());
        assert_eq!(results[1].as_ref().unwrap_err().line, 4);
        assert_eq!(results[2].as_ref().unwrap_err().line, 5);
    }

    #[test]
    fn event_parses_entry() {
        let parsed = event(MAIN_ENTRY);
        assert_eq!(parsed.kind, Kind::Entry);
        assert_eq!(parsed.thread, "main");
        assert_eq!(parsed.class_name, "com.example.app.MainActivity");
        assert_eq!(parsed.method, "onCreate");
        assert_eq!(parsed.signature.as_deref(), Some("(Landroid/os/Bundle;)V"));
        assert_eq!(parsed.location.as_deref(), Some("MainActivity.kt:24"));
        assert_eq!(parsed.return_value, None);
    }

    #[test]
    fn event_parses_exit_with_value() {
        let parsed = event(MAIN_EXIT);
        assert_eq!(parsed.kind, Kind::Exit);
        assert_eq!(parsed.return_value.as_deref(), Some("void"));
    }

    #[test]
    fn event_requires_thread_class_method() {
        assert_eq!(MethodEvent::parse("entry"), None);
        assert_eq!(MethodEvent::parse("entry thread=main class=Foo"), None);
        assert_eq!(MethodEvent::parse("entry thread= class=Foo method=m"), None);
        assert_eq!(MethodEvent::parse("bogus thread=main class=Foo method=m"), None);
        assert_eq!(MethodEvent::parse(""), None);
    }

    #[test]
    fn event_ignores_unknown_keys() {
        let parsed = event(
            "exit thread=main class=com.example.Main method=run value=42 futureField=yes stray",
        );
        assert_eq!(parsed.return_value.as_deref(), Some("42"));
        assert_eq!(parsed.method, "run");
    }

    #[test]
    fn trace_skips_comments_blank_and_malformed() {
        let text = format!(
            "# captured from the VM\n\n{MAIN_ENTRY}\ngarbage line\n{MAIN_EXIT}\nentry thread=main\n"
        );
        let events = parse_trace(&text);
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].kind, Kind::Entry);
        assert_eq!(events[1].kind, Kind::Exit);
    }

    #[test]
    fn matches_kind() {
        let entry_spec = spec("entry");
        let exit_spec = spec("exit");
        let entry_event = event(MAIN_ENTRY);
        assert!(entry_spec.matches(&entry_event));
        assert!(!exit_spec.matches(&entry_event));
    }

    #[test]
    fn matches_thread() {
        let restricted = spec("entry thread=main");
        assert!(restricted.matches(&event(MAIN_ENTRY)));
        assert!(!restricted.matches(&event(
            "entry thread=worker class=com.example.app.MainActivity method=onCreate"
        )));
        // Exact match only: a prefix of the thread name is not enough.
        assert!(!spec("entry thread=mai").matches(&event(MAIN_ENTRY)));
    }

    #[test]
    fn matches_class_includes() {
        let restricted = spec("entry class=com.example.app.*");
        assert!(restricted.matches(&event(MAIN_ENTRY)));
        assert!(!restricted.matches(&event(
            "entry thread=main class=org.other.Main method=main"
        )));
    }

    #[test]
    fn matches_class_exclusions_win() {
        let with_include = spec("entry class=com.example.* class=!com.example.internal.*");
        assert!(with_include.matches(&event(MAIN_ENTRY)));
        assert!(!with_include.matches(&event(
            "entry thread=main class=com.example.internal.Secret method=go"
        )));
        // Exclusion alone still excludes; it does not require an include.
        let exclude_only = spec("entry class=!com.example.internal.*");
        assert!(exclude_only.matches(&event(MAIN_ENTRY)));
        assert!(!exclude_only.matches(&event(
            "entry thread=main class=com.example.internal.Secret method=go"
        )));
    }

    #[test]
    fn matches_without_includes_accepts_any_class() {
        let any = spec("exit");
        assert!(any.matches(&event(MAIN_EXIT)));
    }

    #[test]
    fn modifier_kinds_are_ordered() {
        let full = spec(
            "exit class=com.example.* class=!com.example.internal.* thread=main count=2",
        );
        assert_eq!(
            full.modifier_kinds(),
            vec![
                MODIFIER_COUNT,
                MODIFIER_THREAD_ONLY,
                MODIFIER_CLASS_MATCH,
                MODIFIER_CLASS_EXCLUDE,
            ]
        );
        assert!(spec("entry").modifier_kinds().is_empty());
    }

    #[test]
    fn count_one_stops_every_hit() {
        let mut request = RequestState::new(1, spec("entry"));
        let event = event(MAIN_ENTRY);
        for expected in 1..=3 {
            match request.observe(&event) {
                HitDecision::Stop(stop) => assert_eq!(stop.hit, expected),
                HitDecision::Ignore => panic!("expected a stop on hit {expected}"),
            }
        }
    }

    #[test]
    fn count_three_stops_every_third_hit() {
        let mut request = RequestState::new(1, spec("entry class=com.example.* count=3"));
        let event = event(MAIN_ENTRY);
        let mut stops = Vec::new();
        for _ in 0..7 {
            if let HitDecision::Stop(stop) = request.observe(&event) {
                stops.push(stop.hit);
            }
        }
        assert_eq!(stops, vec![3, 6]);
        assert_eq!(request.hits(), 7);
        assert_eq!(request.stops(), 2);
    }

    #[test]
    fn one_shot_disables_after_stop() {
        let mut request = RequestState::new(9, spec("exit once"));
        let event = event(MAIN_EXIT);
        match request.observe(&event) {
            HitDecision::Stop(stop) => {
                assert_eq!(stop.request_id, 9);
                assert!(stop.disabled_after);
            }
            HitDecision::Ignore => panic!("first hit should stop"),
        }
        assert!(!request.enabled());
        assert_eq!(request.observe(&event), HitDecision::Ignore);
    }

    #[test]
    fn disabled_request_ignores_events() {
        let mut request = RequestState::new(1, spec("entry disabled"));
        assert!(!request.enabled());
        assert_eq!(request.observe(&event(MAIN_ENTRY)), HitDecision::Ignore);
        assert_eq!(request.hits(), 0);
    }

    #[test]
    fn non_matching_events_do_not_count() {
        let mut request = RequestState::new(1, spec("entry class=com.example.app.*"));
        assert_eq!(
            request.observe(&event("entry thread=main class=org.other.Main method=main")),
            HitDecision::Ignore
        );
        assert_eq!(request.hits(), 0);
        assert!(matches!(
            request.observe(&event(MAIN_ENTRY)),
            HitDecision::Stop(_)
        ));
    }

    #[test]
    fn reset_rearms_request() {
        let mut request = RequestState::new(1, spec("entry once"));
        let event = event(MAIN_ENTRY);
        assert!(matches!(request.observe(&event), HitDecision::Stop(_)));
        assert!(!request.enabled());
        request.reset();
        assert!(request.enabled());
        assert_eq!(request.hits(), 0);
        assert_eq!(request.stops(), 0);
        assert!(matches!(request.observe(&event), HitDecision::Stop(_)));
    }

    #[test]
    fn set_assigns_increasing_ids() {
        let mut set = BreakpointSet::new();
        assert_eq!(set.add(spec("entry")), 1);
        assert_eq!(set.add(spec("exit")), 2);
        assert!(set.remove(1));
        // Removed ids are not reused.
        assert_eq!(set.add(spec("entry")), 3);
    }

    #[test]
    fn set_remove_and_enable() {
        let mut set = BreakpointSet::new();
        let id = set.add(spec("entry"));
        assert!(set.set_enabled(id, false));
        assert!(!set.request(id).unwrap().enabled());
        assert!(set.set_enabled(id, true));
        assert!(!set.set_enabled(id + 1, true));
        assert!(set.remove(id));
        assert!(!set.remove(id));
        assert!(set.request(id).is_none());
    }

    #[test]
    fn set_observes_all_matching_requests() {
        let mut set = BreakpointSet::new();
        let entry = set.add(spec("entry class=com.example.app.*"));
        let exit = set.add(spec("exit class=com.example.app.*"));
        let stops = set.observe(&event(MAIN_ENTRY));
        assert_eq!(stops.len(), 1);
        assert_eq!(stops[0].request_id, entry);
        let stops = set.observe(&event(MAIN_EXIT));
        assert_eq!(stops.len(), 1);
        assert_eq!(stops[0].request_id, exit);
    }

    #[test]
    fn set_disable_all_and_enable_all() {
        let mut set = BreakpointSet::new();
        set.add(spec("entry"));
        set.add(spec("exit"));
        set.disable_all();
        assert!(set.active().is_empty());
        set.enable_all();
        assert_eq!(set.active().len(), 2);
    }

    #[test]
    fn set_remove_all() {
        let mut set = BreakpointSet::new();
        set.add(spec("entry"));
        set.add(spec("exit"));
        assert_eq!(set.remove_all(), 2);
        assert_eq!(set.remove_all(), 0);
    }

    #[test]
    fn set_summary() {
        let mut set = BreakpointSet::new();
        assert_eq!(set.summary(), "0 requests (0 armed, 0 disabled), 0 hits, 0 stops");
        set.add(spec("entry"));
        set.add(spec("exit disabled"));
        set.observe(&event(MAIN_ENTRY));
        assert_eq!(set.summary(), "2 requests (1 armed, 1 disabled), 1 hits, 1 stops");
    }

    #[test]
    fn stop_message() {
        let stop = Stop {
            request_id: 7,
            kind: Kind::Entry,
            hit: 3,
            disabled_after: true,
        };
        let message = stop.message(&event(MAIN_ENTRY));
        assert!(message.contains("Method entry"), "{message}");
        assert!(message.contains("MainActivity.onCreate"), "{message}");
        assert!(message.contains("request 7"), "{message}");
        assert!(message.contains("hit 3"), "{message}");
        assert!(message.contains("one-shot disabled"), "{message}");
    }

    #[test]
    fn event_describe() {
        assert_eq!(
            event(MAIN_ENTRY).describe(),
            "entry com.example.app.MainActivity.onCreate (MainActivity.kt:24)"
        );
        assert_eq!(
            event("exit thread=main class=com.example.Main method=run value=42").describe(),
            "exit com.example.Main.run (unknown location) = 42"
        );
    }
}
