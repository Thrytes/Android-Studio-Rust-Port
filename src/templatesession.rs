//! Live template editing session: linked placeholders and tab navigation.
//!
//! `livetemplates` expands a template once into final text. While a template is
//! being filled in, Android Studio keeps the editor in a session instead: every
//! occurrence of a variable is a mirror of the same value, Tab moves through the
//! placeholders in a defined order, and typing in one mirror updates all of
//! them. This module models that session independently of the editor.
//!
//! # Template syntax
//!
//! - `$NAME$` - a variable. Names are ASCII letters, digits and `_`, starting
//!   with a letter or `_`, or made only of digits (`$1$`, `$2$`, ...).
//! - `$0$` or `$END$` - the final caret. It is not editable, is not listed as a
//!   slot and always comes last in the tab order. When a body has several END
//!   markers the last one places the caret.
//! - `$$` - a literal dollar sign.
//! - Anything else (`$`, `$ $`, `$a-b$`, `$NAME` without its closing `$`) stays
//!   literal text.
//!
//! All occurrences of one name share one value. Tab order puts explicit
//! numbers first (`$1$`, `$2$`, `$10$` - numeric, not lexicographic), then named
//! variables in order of first appearance, then `$END$`.
//!
//! # Offsets
//!
//! Every offset is a character offset, matching the editor caret model, so the
//! same code works for non-ASCII templates and values. Ranges are half-open
//! `(start, end)` and refer to the rendered text, not to the template body.

use std::collections::BTreeMap;

/// One unique variable of a template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slot {
    /// Variable name without the surrounding dollar signs.
    pub name: String,
    /// How many `$NAME$` occurrences the template contains.
    pub occurrences: usize,
    /// Character offset of the first occurrence in the template body.
    pub first: usize,
}

impl Slot {
    /// Whether the name is a number (`$1$`), which orders it before names.
    ///
    /// Numeric names sort by value, so `$10$` follows `$2$`.
    pub fn numbered(&self) -> bool {
        !self.name.is_empty() && self.name.chars().all(|c| c.is_ascii_digit())
    }
}

/// A questionable construct found while parsing a template body.
///
/// Problems are advisory: the body still parses and the session still works.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    /// `$` followed by a name-like run that never closes on the same line.
    ///
    /// `at` is the character offset of the dollar sign.
    UnclosedSlot { at: usize },
    /// A second or later END marker; only the last one places the caret.
    ///
    /// `at` is the character offset of the redundant marker.
    RepeatedEnd { at: usize },
}

/// One piece of a parsed body: literal text, a variable or the END marker.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Segment {
    Text(String),
    Slot(String),
    End,
}

/// A template body parsed into literal text and variable slots.
///
/// Parsing keeps an incomplete `$...` sequence verbatim, so a half-typed
/// template never loses text and never panics.
#[derive(Debug, Clone)]
pub struct Template {
    segments: Vec<Segment>,
    slots: Vec<Slot>,
    order: Vec<String>,
    problems: Vec<Problem>,
}

/// Parse a template body.
///
/// The result lists slots in first-appearance order while [`Template::tab_order`]
/// gives the order Tab visits them in.
pub fn parse(body: &str) -> Template {
    let chars: Vec<char> = body.chars().collect();
    let mut segments = Vec::new();
    let mut text = String::new();
    let mut slots: Vec<Slot> = Vec::new();
    let mut problems = Vec::new();
    let mut saw_end = false;
    let mut index = 0;

    while index < chars.len() {
        if chars[index] != '$' {
            text.push(chars[index]);
            index += 1;
            continue;
        }
        // `$$` is an escaped dollar, never a slot.
        if chars.get(index + 1) == Some(&'$') {
            text.push('$');
            index += 2;
            continue;
        }

        let start = index;
        let mut close = index + 1;
        while close < chars.len() && chars[close] != '$' && chars[close] != '\n' {
            close += 1;
        }
        // A `$` never swallows a line break, so an unclosed name stays literal.
        if close >= chars.len() || chars[close] != '$' {
            let candidate: String = chars[index + 1..close].iter().collect();
            if starts_like_name(&candidate) {
                problems.push(Problem::UnclosedSlot { at: start });
            }
            text.push('$');
            index += 1;
            continue;
        }

        let name: String = chars[index + 1..close].iter().collect();
        if !valid_name(&name) {
            // Not a variable: keep the dollar and let the rest be text.
            text.push('$');
            index += 1;
            continue;
        }

        flush_text(&mut segments, &mut text);
        index = close + 1;

        if is_end(&name) {
            if saw_end {
                problems.push(Problem::RepeatedEnd { at: start });
            }
            saw_end = true;
            segments.push(Segment::End);
            continue;
        }

        match slots.iter_mut().find(|slot| slot.name == name) {
            Some(slot) => slot.occurrences += 1,
            None => slots.push(Slot {
                name: name.clone(),
                occurrences: 1,
                first: start,
            }),
        }
        segments.push(Segment::Slot(name));
    }

    flush_text(&mut segments, &mut text);
    let order = tab_order(&slots);
    Template {
        segments,
        slots,
        order,
        problems,
    }
}

/// Append pending literal text as one segment.
fn flush_text(segments: &mut Vec<Segment>, text: &mut String) {
    if !text.is_empty() {
        segments.push(Segment::Text(std::mem::take(text)));
    }
}

/// A variable name: letters/digits/underscore starting with a letter or `_`,
/// or digits only for numbered slots.
fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        None => false,
        Some('_') | Some('a'..='z') | Some('A'..='Z') => {
            chars.all(|c| c == '_' || c.is_ascii_alphanumeric())
        }
        Some('0'..='9') => chars.all(|c| c.is_ascii_digit()),
        _ => false,
    }
}

/// Whether an unclosed run after `$` could have been meant as a name.
fn starts_like_name(candidate: &str) -> bool {
    matches!(
        candidate.chars().next(),
        Some(c) if c == '_' || c.is_ascii_alphanumeric()
    )
}

/// Whether a valid name is the END marker: `END` or a number equal to zero.
fn is_end(name: &str) -> bool {
    name == "END"
        || (name.chars().all(|c| c.is_ascii_digit())
            && name.parse::<u64>().ok() == Some(0)
            && !name.is_empty())
}

/// Tab order: numbered slots by value, then named slots by first appearance.
fn tab_order(slots: &[Slot]) -> Vec<String> {
    let mut numbered: Vec<&Slot> = slots.iter().filter(|slot| slot.numbered()).collect();
    numbered.sort_by_key(|slot| (slot.name.parse::<u64>().unwrap_or(u64::MAX), slot.first));
    numbered
        .iter()
        .map(|slot| slot.name.clone())
        .chain(
            slots
                .iter()
                .filter(|slot| !slot.numbered())
                .map(|slot| slot.name.clone()),
        )
        .collect()
}

/// Rendered body plus where every slot landed.
struct Rendered {
    text: String,
    /// Caret after the last END marker, or the end of the text without one.
    caret: usize,
    ranges: BTreeMap<String, Vec<(usize, usize)>>,
}

impl Template {
    /// Unique slots in first-appearance order.
    pub fn slots(&self) -> &[Slot] {
        &self.slots
    }

    /// Variable names in the order Tab visits them; END is not included.
    pub fn tab_order(&self) -> &[String] {
        &self.order
    }

    /// Whether the body contains an END marker (`$END$` or `$0$`).
    pub fn has_end(&self) -> bool {
        self.segments.iter().any(|segment| *segment == Segment::End)
    }

    /// The slot called `name`, if the template declares it.
    pub fn slot(&self, name: &str) -> Option<&Slot> {
        self.slots.iter().find(|slot| slot.name == name)
    }

    /// Total `$NAME$` occurrences across all slots.
    pub fn placeholders(&self) -> usize {
        self.slots.iter().map(|slot| slot.occurrences).sum()
    }

    /// Advisory problems found while parsing.
    pub fn problems(&self) -> &[Problem] {
        &self.problems
    }

    /// Render the body with `values`, returning the text and the final caret.
    ///
    /// An unset slot renders as its own name, which is what the editor shows
    /// before the user types. Later entries override earlier ones for the same
    /// name. Values are inserted verbatim: a `$` inside a value is not parsed
    /// again as a placeholder.
    pub fn render(&self, values: &[(String, String)]) -> (String, usize) {
        let owned: BTreeMap<String, String> = values.iter().cloned().collect();
        let rendered = self.render_with(&owned);
        (rendered.text, rendered.caret)
    }

    /// One-line description for a popup or status bar.
    pub fn summary(&self) -> String {
        let slots = self.slots.len();
        let placeholders = self.placeholders();
        let end = if self.has_end() { " with $END$" } else { "" };
        format!(
            "{} slot{} ({} placeholder{}){}",
            slots,
            plural(slots),
            placeholders,
            plural(placeholders),
            end
        )
    }

    /// Render with an owned value map, also keeping the slot ranges.
    fn render_with(&self, values: &BTreeMap<String, String>) -> Rendered {
        let mut text = String::new();
        let mut offset = 0;
        let mut caret = None;
        let mut ranges: BTreeMap<String, Vec<(usize, usize)>> = BTreeMap::new();

        for segment in &self.segments {
            match segment {
                Segment::Text(literal) => {
                    text.push_str(literal);
                    offset += literal.chars().count();
                }
                Segment::Slot(name) => {
                    let display = values.get(name).map(String::as_str).unwrap_or(name);
                    let start = offset;
                    text.push_str(display);
                    offset += display.chars().count();
                    ranges
                        .entry(name.clone())
                        .or_default()
                        .push((start, offset));
                }
                Segment::End => caret = Some(offset),
            }
        }

        Rendered {
            text,
            caret: caret.unwrap_or(offset),
            ranges,
        }
    }
}

/// Advisory problems for a raw body, without keeping the parsed template.
pub fn problems(body: &str) -> Vec<Problem> {
    parse(body).problems().to_vec()
}

/// `""` for one, `"s"` for everything else.
fn plural(count: usize) -> &'static str {
    if count == 1 {
        ""
    } else {
        "s"
    }
}

/// An editable template: one body, one value per slot and a current slot.
///
/// The session starts at the first slot (or finished when there is none) and
/// walks forward with [`Session::next`] until the END marker, then back with
/// [`Session::previous`]. Values survive the walk, so revisiting a slot shows
/// what was typed and editing it updates every mirror.
#[derive(Debug, Clone)]
pub struct Session {
    template: Template,
    values: BTreeMap<String, String>,
    /// Index into the tab order; `order.len()` means the session is finished.
    current: usize,
}

impl Session {
    /// Start editing `body` at its first slot.
    pub fn start(body: &str) -> Session {
        Session {
            template: parse(body),
            values: BTreeMap::new(),
            current: 0,
        }
    }

    /// The parsed template behind this session.
    pub fn template(&self) -> &Template {
        &self.template
    }

    /// Whether every slot was visited and the caret sits at END.
    pub fn is_finished(&self) -> bool {
        self.current >= self.template.order.len()
    }

    /// Name of the active slot, or `None` once finished.
    pub fn current(&self) -> Option<&str> {
        self.template.order.get(self.current).map(String::as_str)
    }

    /// Move to the next slot; returns the new current slot or `None` at END.
    ///
    /// Calling it while finished keeps the session finished.
    pub fn next(&mut self) -> Option<&str> {
        if self.current < self.template.order.len() {
            self.current += 1;
        }
        self.current()
    }

    /// Move to the previous slot; returns the new current slot.
    ///
    /// From the finished state this returns the last slot; at the first slot it
    /// stays there.
    pub fn previous(&mut self) -> Option<&str> {
        if self.current > 0 {
            self.current -= 1;
        }
        self.current()
    }

    /// Prefill values for slots the template declares; unknown names are
    /// ignored.
    pub fn set_defaults(&mut self, defaults: &[(&str, &str)]) {
        for (name, value) in defaults {
            if self.template.slot(name).is_some() {
                self.values.insert((*name).to_string(), (*value).to_string());
            }
        }
    }

    /// Set the value of the current slot (all its mirrors update).
    ///
    /// Returns false when the session is finished: END is not editable.
    pub fn set_value(&mut self, value: &str) -> bool {
        match self.current() {
            Some(name) => {
                let name = name.to_string();
                self.values.insert(name, value.to_string());
                true
            }
            None => false,
        }
    }

    /// Set a value by name, for a slot that is not current.
    ///
    /// Returns false for a name the template does not declare.
    pub fn set_named(&mut self, name: &str, value: &str) -> bool {
        if self.template.slot(name).is_none() {
            return false;
        }
        self.values.insert(name.to_string(), value.to_string());
        true
    }

    /// Value of `name`, or `None` when it is unset or not a slot.
    pub fn value(&self, name: &str) -> Option<&str> {
        if self.template.slot(name).is_none() {
            return None;
        }
        self.values.get(name).map(String::as_str)
    }

    /// Forget the current slot's value, restoring its placeholder text.
    pub fn reset_current(&mut self) -> bool {
        match self.current() {
            Some(name) => {
                let name = name.to_string();
                self.values.remove(&name);
                true
            }
            None => false,
        }
    }

    /// The body rendered with the values entered so far.
    pub fn text(&self) -> String {
        self.template.render_with(&self.values).text
    }

    /// Rendered range of the current slot's first mirror, or `None` if finished.
    pub fn selection(&self) -> Option<(usize, usize)> {
        let name = self.current()?;
        self.template
            .render_with(&self.values)
            .ranges
            .get(name)?
            .first()
            .copied()
    }

    /// Caret offset: end of the current selection, or the END marker.
    pub fn caret(&self) -> usize {
        let rendered = self.template.render_with(&self.values);
        match self
            .current()
            .and_then(|name| rendered.ranges.get(name))
            .and_then(|ranges| ranges.first())
        {
            Some((_, end)) => *end,
            None => rendered.caret,
        }
    }

    /// Rendered ranges of every mirror of `name`, in document order.
    pub fn mirrors(&self, name: &str) -> Vec<(usize, usize)> {
        self.template
            .render_with(&self.values)
            .ranges
            .get(name)
            .cloned()
            .unwrap_or_default()
    }

    /// Finish the session: the final text and the caret offset.
    pub fn finish(self) -> (String, usize) {
        let rendered = self.template.render_with(&self.values);
        (rendered.text, rendered.caret)
    }

    /// One-line progress description for the status bar.
    pub fn summary(&self) -> String {
        match self.current() {
            Some(name) => {
                let mirrors = self.template.slot(name).map_or(0, |slot| slot.occurrences);
                format!(
                    "slot {} of {}: {} ({} mirror{})",
                    self.current + 1,
                    self.template.order.len(),
                    name,
                    mirrors,
                    plural(mirrors)
                )
            }
            None => format!("finished ({} slots)", self.template.order.len()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order(template: &Template) -> Vec<&str> {
        template.tab_order().iter().map(String::as_str).collect()
    }

    fn values(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(name, value)| ((*name).to_string(), (*value).to_string()))
            .collect()
    }

    #[test]
    fn parses_named_slots_in_order() {
        let template = parse("Log.d(\"$TAG$\", \"$MESSAGE$\");\n$END$");
        let names: Vec<&str> = template.slots().iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["TAG", "MESSAGE"]);
        assert_eq!(order(&template), ["TAG", "MESSAGE"]);
        assert!(template.has_end());
        assert_eq!(template.placeholders(), 2);
    }

    #[test]
    fn escaped_dollar_is_literal() {
        let template = parse("Price: $$5 and $NAME$");
        assert_eq!(template.slots().len(), 1);
        assert_eq!(template.render(&[]), ("Price: $5 and NAME".to_string(), 18));
    }

    #[test]
    fn unclosed_slot_stays_literal_and_is_reported() {
        let template = parse("x $NAME");
        assert!(template.slots().is_empty());
        assert_eq!(template.problems(), [Problem::UnclosedSlot { at: 2 }]);
        assert_eq!(template.render(&[]).0, "x $NAME");
    }

    #[test]
    fn unclosed_dollar_after_a_line_break_is_not_reported() {
        // The `$` on the second line has no name after it.
        let template = parse("a\n$");
        assert!(template.problems().is_empty());
        assert_eq!(template.render(&[]).0, "a\n$");
    }

    #[test]
    fn invalid_names_stay_literal() {
        let template = parse("$a-b$ $ $ $_OK_$");
        let names: Vec<&str> = template.slots().iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["_OK_"]);
        assert_eq!(template.render(&[]).0, "$a-b$ $ $ _OK_");
    }

    #[test]
    fn end_markers_are_not_slots() {
        for body in ["$END$", "$0$", "$00$", "a$END$b"] {
            let template = parse(body);
            assert!(template.slots().is_empty(), "{body}");
            assert!(template.has_end(), "{body}");
        }
        // `end` is a normal variable; END is exact.
        assert_eq!(parse("$end$").slots().len(), 1);
    }

    #[test]
    fn numbered_slots_sort_numerically() {
        let template = parse("$2$ $10$ $1$ $NAME$");
        assert_eq!(order(&template), ["1", "2", "10", "NAME"]);
    }

    #[test]
    fn named_slots_keep_first_appearance_order() {
        let template = parse("$B$ $A$ $B$ $C$");
        assert_eq!(order(&template), ["B", "A", "C"]);
        assert_eq!(template.slot("B").unwrap().occurrences, 2);
        assert_eq!(template.slot("A").unwrap().occurrences, 1);
    }

    #[test]
    fn repeated_slot_is_one_mirror() {
        let template = parse("$X$ + $X$");
        assert_eq!(template.slots().len(), 1);
        assert_eq!(template.slot("X").unwrap().occurrences, 2);
        let (text, _) = template.render(&values(&[("X", "1")]));
        assert_eq!(text, "1 + 1");
    }

    #[test]
    fn render_places_end_caret() {
        let template = parse("if ($COND$) {\n    $END$\n}");
        let (text, caret) = template.render(&values(&[("COND", "ready")]));
        assert_eq!(text, "if (ready) {\n    \n}");
        assert_eq!(caret, 17);
    }

    #[test]
    fn render_without_end_puts_caret_at_text_end() {
        let template = parse("$A$!");
        let (text, caret) = template.render(&values(&[("A", "x")]));
        assert_eq!(text, "x!");
        assert_eq!(caret, 2);
    }

    #[test]
    fn unset_slots_render_as_their_name() {
        assert_eq!(parse("$NAME$").render(&[]), ("NAME".to_string(), 4));
    }

    #[test]
    fn later_value_wins() {
        let template = parse("$A$");
        let (text, _) = template.render(&values(&[("A", "x"), ("A", "y")]));
        assert_eq!(text, "y");
    }

    #[test]
    fn session_walks_slots_forward_and_back() {
        let mut session = Session::start("$A$ $B$ $END$");
        assert_eq!(session.current(), Some("A"));
        assert_eq!(session.next(), Some("B"));
        assert_eq!(session.next(), None);
        assert!(session.is_finished());
        assert_eq!(session.previous(), Some("B"));
    }

    #[test]
    fn session_finishes_at_end_marker() {
        let mut session = Session::start("x $A$ y $END$ z");
        session.set_value("Q");
        session.next();
        assert!(session.is_finished());
        assert_eq!(session.caret(), 6);
        assert_eq!(session.finish(), ("x Q y  z".to_string(), 6));
    }

    #[test]
    fn edit_updates_every_mirror() {
        let mut session = Session::start("$A$ + $A$ = $END$");
        assert!(session.set_value("1"));
        assert_eq!(session.text(), "1 + 1 = ");
        assert_eq!(session.mirrors("A"), [(0, 1), (4, 5)]);
    }

    #[test]
    fn mirrors_shift_after_editing_an_earlier_slot() {
        let mut session = Session::start("$X$..$Y$..$X$");
        session.set_value("long");
        session.next();
        assert_eq!(session.mirrors("X"), [(0, 4), (9, 13)]);
    }

    #[test]
    fn defaults_prefill_declared_slots_only() {
        let mut session = Session::start("$A$-$B$");
        session.set_defaults(&[("A", "one"), ("Z", "nope")]);
        assert_eq!(session.value("A"), Some("one"));
        assert_eq!(session.value("Z"), None);
        assert_eq!(session.text(), "one-B");
    }

    #[test]
    fn reset_restores_the_placeholder() {
        let mut session = Session::start("$A$");
        session.set_value("typed");
        assert!(session.reset_current());
        assert_eq!(session.value("A"), None);
        assert_eq!(session.text(), "A");
    }

    #[test]
    fn named_edit_rejects_unknown_slots() {
        let mut session = Session::start("$A$");
        assert!(!session.set_named("B", "x"));
        assert!(session.set_named("A", "x"));
        assert_eq!(session.value("A"), Some("x"));
    }

    #[test]
    fn selection_tracks_the_current_slot() {
        let mut session = Session::start("ab $NAME$ cd");
        assert_eq!(session.selection(), Some((3, 7)));
        assert_eq!(session.caret(), 7);
        session.next();
        assert_eq!(session.selection(), None);
    }

    #[test]
    fn empty_template_is_finished_immediately() {
        let mut session = Session::start("");
        assert!(session.is_finished());
        assert_eq!(session.current(), None);
        assert_eq!(session.text(), "");
        assert_eq!(session.caret(), 0);
        assert_eq!(session.next(), None);
        assert_eq!(session.previous(), None);
        assert!(!session.set_value("x"));
        assert_eq!(session.selection(), None);
        assert_eq!(session.finish(), (String::new(), 0));
    }

    #[test]
    fn end_is_not_editable() {
        let mut session = Session::start("$A$ $END$");
        session.next();
        assert!(session.is_finished());
        assert!(!session.set_value("x"));
        assert!(!session.reset_current());
    }

    #[test]
    fn unicode_offsets_count_characters() {
        let mut session = Session::start("é$NAME$世界");
        assert_eq!(session.selection(), Some((1, 5)));
        session.set_value("ü");
        assert_eq!(session.text(), "éü世界");
        assert_eq!(session.mirrors("NAME"), [(1, 2)]);
    }

    #[test]
    fn values_are_not_reparsed() {
        let mut session = Session::start("$A$");
        session.set_value("$B$");
        assert_eq!(session.text(), "$B$");
        assert_eq!(session.mirrors("A"), [(0, 3)]);
    }

    #[test]
    fn repeated_end_keeps_the_last_marker() {
        let template = parse("$END$ $END$");
        assert_eq!(template.problems(), [Problem::RepeatedEnd { at: 6 }]);
        assert_eq!(template.render(&[]).1, 1);
    }

    #[test]
    fn problems_helper_reparses() {
        assert_eq!(problems("$A"), [Problem::UnclosedSlot { at: 0 }]);
        assert!(problems("$A$").is_empty());
    }

    #[test]
    fn summary_reports_progress() {
        let mut session = Session::start("$A$ $B$");
        assert!(session.summary().contains("1 of 2"));
        session.next();
        session.next();
        assert!(session.summary().contains("finished"));
    }

    #[test]
    fn template_summary_counts_placeholders() {
        let template = parse("$A$ $A$ $B$ $END$");
        let summary = template.summary();
        assert!(summary.contains("2 slots"));
        assert!(summary.contains("3 placeholders"));
        assert!(summary.contains("$END$"));
    }

    #[test]
    fn malformed_templates_never_panic() {
        let cases = [
            "$",
            "$$",
            "$$$",
            "$A",
            "A$",
            "$A$B$",
            "$-$",
            "$ $",
            "$\n$",
            "$END",
            "$END$$END$",
            "$1$1$",
            "$é$",
            "$_$",
            "$0",
            "$999999999999999999999999999$",
            "$$$$",
            "\u{0}$A$\u{0}",
            "$\r\n$",
            "$A$$B$",
            "$A$ $A$ $1$ $0$",
        ];
        for body in cases {
            let template = parse(body);
            let _ = template.render(&[]);
            let _ = template.render(&values(&[("A", "v")]));
            let _ = template.summary();
            let mut session = Session::start(body);
            while !session.is_finished() {
                let _ = session.text();
                let _ = session.caret();
                let _ = session.selection();
                let _ = session.summary();
                session.set_value("v");
                session.next();
            }
            let _ = session.finish();
        }
    }
}
