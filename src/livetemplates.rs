//! Insert Live Template (Ctrl+J).
//!
//! A template is static text with `$NAME$` slots. Expansion stays independent
//! of the editor: it returns the final text plus a character offset for the
//! caret, so the UI can apply one edit and place the cursor without parsing the
//! body again. Bodies are arbitrary editor text, so scanning works on chars and
//! an incomplete `$...` sequence is kept verbatim instead of being sliced away.

/// One entry of the Insert Live Template popup.
pub struct Template {
    /// Short name typed in the popup.
    pub abbrev: &'static str,
    /// One-line explanation shown beside the abbreviation.
    pub description: &'static str,
    /// Text inserted into the editor, with `$NAME$` slots and `\n` breaks.
    pub body: &'static str,
}

static TEMPLATES: &[Template] = &[
    Template {
        abbrev: "sout",
        description: "Print a line to standard output",
        body: "System.out.println($END$);",
    },
    Template {
        abbrev: "logd",
        description: "Log a debug message",
        body: "Log.d(\"$TAG$\", \"$MESSAGE$\");",
    },
    Template {
        abbrev: "toast",
        description: "Show a short toast",
        body: "Toast.makeText($CONTEXT$, \"$MESSAGE$\", Toast.LENGTH_SHORT).show();",
    },
    Template {
        abbrev: "ifn",
        description: "If null",
        body: "if ($NAME$ == null) {\n    $END$\n}",
    },
    Template {
        abbrev: "fori",
        description: "Indexed for loop",
        body: "for ($INDEX$ in $COLLECTION$.indices) {\n    $END$\n}",
    },
    Template {
        abbrev: "fun",
        description: "Function",
        body: "fun $NAME$($PARAMS$) {\n    $END$\n}",
    },
    Template {
        abbrev: "val",
        description: "Read-only value",
        body: "val $NAME$: $TYPE$ = $VALUE$",
    },
    Template {
        abbrev: "cls",
        description: "Class",
        body: "class $NAME$ {\n    $END$\n}",
    },
    Template {
        abbrev: "todo",
        description: "TODO comment",
        body: "// TODO: $END$",
    },
    Template {
        abbrev: "tryc",
        description: "Try / catch",
        body: "try {\n    $END$\n} catch ($EXCEPTION$: $TYPE$) {\n    $EXCEPTION$.printStackTrace()\n}",
    },
    Template {
        abbrev: "ifelse",
        description: "If / else",
        body: "if ($CONDITION$) {\n    $END$\n} else {\n}",
    },
    Template {
        abbrev: "main",
        description: "Main function",
        body: "fun main() {\n    $END$\n}",
    },
    Template {
        abbrev: "stless",
        description: "Flutter StatelessWidget",
        body: "class $NAME$ extends StatelessWidget {\n    const $NAME$({super.key});\n\n    @override\n    Widget build(BuildContext context) {\n        return $END$;\n    }\n}",
    },
    Template {
        abbrev: "stful",
        description: "Flutter StatefulWidget",
        body: "class $NAME$ extends StatefulWidget {\n    const $NAME$({super.key});\n\n    @override\n    State<$NAME$> createState() => _$NAME$State();\n}\n\nclass _$NAME$State extends State<$NAME$> {\n    @override\n    Widget build(BuildContext context) {\n        return $END$;\n    }\n}",
    },
    Template {
        abbrev: "stanim",
        description: "Flutter StatefulWidget with AnimationController",
        body: "class $NAME$ extends StatefulWidget {\n    const $NAME$({super.key});\n\n    @override\n    State<$NAME$> createState() => _$NAME$State();\n}\n\nclass _$NAME$State extends State<$NAME$> with SingleTickerProviderStateMixin {\n    late final AnimationController _controller = AnimationController(\n        vsync: this,\n        duration: const Duration(milliseconds: $DURATION$),\n    );\n\n    @override\n    void dispose() {\n        _controller.dispose();\n        super.dispose();\n    }\n\n    @override\n    Widget build(BuildContext context) {\n        return $END$;\n    }\n}",
    },
];

/// Built-in templates in popup order.
pub fn templates() -> &'static [Template] {
    TEMPLATES
}

/// Templates whose abbreviation starts with `prefix`, ignoring ASCII case.
///
/// An empty prefix is the popup's initial state and returns every template.
pub fn matching(prefix: &str) -> Vec<&'static Template> {
    if prefix.is_empty() {
        return templates().iter().collect();
    }
    let prefix = prefix.to_ascii_lowercase();
    templates()
        .iter()
        .filter(|template| template.abbrev.to_ascii_lowercase().starts_with(&prefix))
        .collect()
}

/// Expand a template body and return it with the final caret offset.
///
/// `indent` is added after every newline that starts a non-empty line. The
/// first line is not indented because the editor already places the expansion
/// at the cursor's indentation. The offset counts chars, not bytes, matching
/// the editor's cursor model.
pub fn expand(body: &str, indent: &str) -> (String, usize) {
    let chars: Vec<char> = body.chars().collect();
    let mut out = String::with_capacity(body.len());
    let mut caret = None;
    let mut offset = 0;
    // The first line is already at the editor's indentation.
    let mut line_start = false;
    let mut index = 0;

    while index < chars.len() {
        if chars[index] == '$' {
            if let Some((name, next)) = placeholder(&chars, index) {
                if name == "0" || name == "END" {
                    // Both spellings are the final caret; keep the last one so
                    // a template with more than one marker still has one answer.
                    caret = Some(offset);
                } else {
                    push_text(&mut out, &mut offset, &mut line_start, indent, &name);
                }
                index = next;
                continue;
            }
        }

        let mut buffer = [0; 4];
        let text = chars[index].encode_utf8(&mut buffer);
        push_text(&mut out, &mut offset, &mut line_start, indent, text);
        index += 1;
    }

    (out, caret.unwrap_or(offset))
}

/// Expand a template while keeping named slots as `$NAME$` markers.
///
/// Linked editing needs the markers in the text so each slot can be selected
/// and replaced; `$END$` and `$0$` still collapse into the returned caret.
/// [`expand`] keeps its historical behaviour of stripping the names.
pub fn expand_with_slots(body: &str, indent: &str) -> (String, usize) {
    let chars: Vec<char> = body.chars().collect();
    let mut out = String::with_capacity(body.len());
    let mut caret = None;
    let mut offset = 0;
    let mut line_start = false;
    let mut index = 0;

    while index < chars.len() {
        if chars[index] == '$' {
            if let Some((name, next)) = placeholder(&chars, index) {
                if name == "0" || name == "END" {
                    caret = Some(offset);
                } else {
                    let marker = format!("${name}$");
                    push_text(&mut out, &mut offset, &mut line_start, indent, &marker);
                }
                index = next;
                continue;
            }
        }

        let mut buffer = [0; 4];
        let text = chars[index].encode_utf8(&mut buffer);
        push_text(&mut out, &mut offset, &mut line_start, indent, text);
        index += 1;
    }

    (out, caret.unwrap_or(offset))
}

/// Read `$NAME$` at `start`, returning the name and the index after the close.
///
/// A newline ends the search: a `$` on one line must not swallow the rest of a
/// template when its partner is missing. Empty and unclosed forms return
/// `None`, which makes the caller copy the dollar sign literally.
fn placeholder(chars: &[char], start: usize) -> Option<(String, usize)> {
    let mut end = start + 1;
    while end < chars.len() && chars[end] != '$' && chars[end] != '\n' {
        end += 1;
    }
    if end == start + 1 || end >= chars.len() || chars[end] != '$' {
        return None;
    }
    let name = chars.iter().skip(start + 1).take(end - start - 1).collect();
    Some((name, end + 1))
}

/// Append `text`, adding `indent` at the start of every non-empty continuation
/// line and keeping `offset` in character units.
fn push_text(
    out: &mut String,
    offset: &mut usize,
    line_start: &mut bool,
    indent: &str,
    text: &str,
) {
    for ch in text.chars() {
        if ch == '\n' {
            out.push(ch);
            *offset += 1;
            *line_start = true;
        } else {
            if *line_start {
                out.push_str(indent);
                *offset += indent.chars().count();
                *line_start = false;
            }
            out.push(ch);
            *offset += 1;
        }
    }
}

/// One named slot in expanded template text.
///
/// Offsets are character positions, matching the editor's caret model, and
/// `end` is exclusive. The first occurrence of a name is editable; later ones
/// are mirrors that copy its value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placeholder {
    /// Slot name without the surrounding dollar signs.
    pub name: String,
    /// Character offset of the opening `$`.
    pub start: usize,
    /// Character offset just past the slot.
    pub end: usize,
    /// Whether this occurrence copies an earlier slot with the same name.
    pub mirror: bool,
}

/// Find `$NAME$` and `$NAME` slots in expanded text, sorted by position.
///
/// A closed slot ends after its second dollar sign; an unclosed one ends after
/// its name so a half-typed slot still navigates. Names use identifier
/// characters (letters, digits and `_`), and a dollar sign without a name is
/// literal text. The first occurrence of a name is editable and every later
/// occurrence is marked as a mirror.
pub fn placeholders(expanded: &str) -> Vec<Placeholder> {
    let chars: Vec<char> = expanded.chars().collect();
    let mut slots: Vec<Placeholder> = Vec::new();
    let mut index = 0;

    while index < chars.len() {
        if chars[index] == '$' {
            let name_start = index + 1;
            let mut name_end = name_start;
            while name_end < chars.len() && is_name_char(chars[name_end]) {
                name_end += 1;
            }
            if name_end > name_start {
                let name: String = chars[name_start..name_end].iter().collect();
                let end = if name_end < chars.len() && chars[name_end] == '$' {
                    name_end + 1
                } else {
                    name_end
                };
                let mirror = slots.iter().any(|slot| slot.name == name);
                slots.push(Placeholder {
                    name,
                    start: index,
                    end,
                    mirror,
                });
                index = end;
                continue;
            }
        }
        index += 1;
    }

    slots
}

/// First editable placeholder after `caret`, wrapping to the first one.
///
/// A slot starting at the caret counts as current, so repeated navigation
/// visits every editable slot once. Mirrors are skipped because they follow
/// their source.
pub fn next_placeholder(placeholders: &[Placeholder], caret: usize) -> Option<&Placeholder> {
    placeholders
        .iter()
        .find(|placeholder| !placeholder.mirror && placeholder.start > caret)
        .or_else(|| placeholders.iter().find(|placeholder| !placeholder.mirror))
}

/// Last editable placeholder before `caret`, wrapping to the last one.
///
/// This is [`next_placeholder`] in reverse: the slot under the caret is
/// treated as current and mirrors are skipped.
pub fn previous_placeholder(placeholders: &[Placeholder], caret: usize) -> Option<&Placeholder> {
    placeholders
        .iter()
        .rev()
        .find(|placeholder| !placeholder.mirror && placeholder.start < caret)
        .or_else(|| {
            placeholders
                .iter()
                .rev()
                .find(|placeholder| !placeholder.mirror)
        })
}

/// Replace every slot with `placeholder`'s name, mirrors included.
///
/// Matching is by name, so editing any occurrence updates all of them. Text
/// without that name is returned unchanged, which keeps a stale placeholder
/// harmless.
pub fn apply_value(expanded: &str, placeholder: &Placeholder, value: &str) -> String {
    let mut out = String::with_capacity(expanded.len() + value.len());
    let mut cursor = 0;
    for slot in placeholders(expanded)
        .iter()
        .filter(|slot| slot.name == placeholder.name)
    {
        let start = byte_offset(expanded, slot.start);
        let end = byte_offset(expanded, slot.end);
        out.push_str(&expanded[cursor..start]);
        out.push_str(value);
        cursor = end;
    }
    out.push_str(&expanded[cursor..]);
    out
}

/// Linked editing state for one expanded template.
///
/// The editor keeps a session from insertion until the last placeholder is
/// left: Tab moves to the next slot, Shift+Tab back, and a value typed into a
/// slot also updates every mirror (`$NAME$` in two places). [`Session::next`]
/// ends the session on the last slot instead of wrapping, so the caret can
/// leave the template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    /// Expanded text with the values entered so far.
    pub text: String,
    /// Character offset of the active slot's start.
    pub caret: usize,
    /// Name of the slot being edited.
    current: Option<String>,
    /// Whether linked editing is still on.
    active: bool,
}

impl Session {
    /// Start a session on freshly expanded text at `caret`.
    ///
    /// The caret moves to the first editable slot at or after `caret`, or
    /// stays put when the template has none.
    pub fn start(expanded: &str, caret: usize) -> Session {
        let slots = placeholders(expanded);
        let first = slots
            .iter()
            .find(|slot| !slot.mirror && slot.start >= caret);
        Session {
            text: expanded.to_string(),
            caret: first.map(|slot| slot.start).unwrap_or(caret),
            current: first.map(|slot| slot.name.clone()),
            active: first.is_some(),
        }
    }

    /// The slot being edited, located in the current text.
    ///
    /// After [`Self::set_value`] the slot is gone from the text, so this
    /// returns `None` even though the session can still be active; call
    /// [`Self::next`] to continue.
    pub fn current(&self) -> Option<Placeholder> {
        if !self.active {
            return None;
        }
        let name = self.current.as_ref()?;
        let slots = placeholders(&self.text);
        slots
            .iter()
            .find(|slot| !slot.mirror && &slot.name == name && slot.start >= self.caret)
            .or_else(|| {
                slots
                    .iter()
                    .filter(|slot| !slot.mirror && &slot.name == name)
                    .min_by_key(|slot| slot.start.abs_diff(self.caret))
            })
            .cloned()
    }

    /// Move to the next slot; `false` ends the session on the last one.
    // Inherent method: the session cursor is not an iterator.
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> bool {
        if !self.active {
            return false;
        }
        let slots = placeholders(&self.text);
        match slots
            .iter()
            .find(|slot| !slot.mirror && slot.start > self.caret)
        {
            Some(slot) => {
                self.caret = slot.start;
                self.current = Some(slot.name.clone());
                true
            }
            None => {
                self.active = false;
                self.current = None;
                false
            }
        }
    }

    /// Move to the previous slot; `false` when already at the first one.
    pub fn previous(&mut self) -> bool {
        if !self.active {
            return false;
        }
        let slots = placeholders(&self.text);
        match slots
            .iter()
            .rev()
            .find(|slot| !slot.mirror && slot.start < self.caret)
        {
            Some(slot) => {
                self.caret = slot.start;
                self.current = Some(slot.name.clone());
                true
            }
            None => false,
        }
    }

    /// Fill the active slot and its mirrors, moving the caret past the value.
    ///
    /// The slot is consumed: call [`Self::next`] before entering the next
    /// value so the session knows which name to replace.
    pub fn set_value(&mut self, value: &str) {
        let Some(slot) = self.current() else {
            return;
        };
        self.text = apply_value(&self.text, &slot, value);
        self.caret = slot.start + value.chars().count();
    }

    /// End linked editing, leaving the entered text in place.
    pub fn finish(&mut self) {
        self.active = false;
        self.current = None;
    }

    /// Whether a slot is still being edited.
    pub fn is_active(&self) -> bool {
        self.active
    }
}

/// The text inserted into `old` to produce `new`.
///
/// Uses the common prefix and suffix, so a single contiguous edit yields its
/// replacement text. A pure deletion yields an empty string and an unchanged
/// input yields `None`. Several disjoint edits collapse to the span between
/// the outermost changes, which is what a linked-editing session wants: the
/// value typed into the active slot.
pub fn inserted_text(old: &str, new: &str) -> Option<String> {
    let a: Vec<char> = old.chars().collect();
    let b: Vec<char> = new.chars().collect();
    let mut prefix = 0;
    while prefix < a.len() && prefix < b.len() && a[prefix] == b[prefix] {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < a.len() - prefix
        && suffix < b.len() - prefix
        && a[a.len() - 1 - suffix] == b[b.len() - 1 - suffix]
    {
        suffix += 1;
    }
    if prefix == a.len() && prefix == b.len() {
        return None;
    }
    Some(b[prefix..b.len() - suffix].iter().collect())
}

/// Whether expanded text is code with every slot filled and balanced pairs.
///
/// A remaining `$NAME$` slot is rejected, and braces and parentheses must
/// balance outside string and character literals. An unclosed literal is
/// treated as invalid because the rest of the text would not be code.
pub fn valid_code(expanded: &str) -> bool {
    if placeholders(expanded)
        .iter()
        .any(|slot| is_closed(expanded, slot))
    {
        return false;
    }

    let mut stack: Vec<char> = Vec::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;

    for ch in expanded.chars() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '{' | '(' => stack.push(ch),
            '}' => {
                if stack.pop() != Some('{') {
                    return false;
                }
            }
            ')' if stack.pop() != Some('(') => {
                return false;
            }
            _ => {}
        }
    }

    stack.is_empty() && quote.is_none()
}

/// Remove remaining `$NAME$` markers, keeping unclosed `$NAME` text.
///
/// Used when a linked-editing session ends: a slot the user skipped must not
/// leave a literal marker in the buffer. Half-typed slots (no closing dollar),
/// empty `$$` pairs and dollars without a name are ordinary text and stay.
pub fn strip_remaining_slots(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < chars.len() {
        if chars[index] == '$' {
            let mut end = index + 1;
            while end < chars.len() && is_name_char(chars[end]) {
                end += 1;
            }
            if end > index + 1 && end < chars.len() && chars[end] == '$' {
                index = end + 1;
                continue;
            }
        }
        out.push(chars[index]);
        index += 1;
    }
    out
}

/// Whether `ch` can appear in a placeholder name.
fn is_name_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// Whether the slot still has its closing dollar sign.
fn is_closed(text: &str, slot: &Placeholder) -> bool {
    slot.end > slot.start && text.chars().nth(slot.end - 1) == Some('$')
}

/// Byte offset of a character offset, clamped to the end of `text`.
fn byte_offset(text: &str, chars: usize) -> usize {
    text.char_indices()
        .nth(chars)
        .map(|(index, _)| index)
        .unwrap_or(text.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_table_is_not_empty() {
        assert!(templates().len() >= 10);
        assert!(templates()
            .iter()
            .all(|template| !template.abbrev.is_empty()
                && !template.description.is_empty()
                && !template.body.is_empty()));
    }

    #[test]
    fn matching_ignores_ascii_case() {
        let lower: Vec<_> = matching("so").iter().map(|t| t.abbrev).collect();
        let upper: Vec<_> = matching("SO").iter().map(|t| t.abbrev).collect();
        assert_eq!(lower, upper);
        assert!(lower.contains(&"sout"));
    }

    #[test]
    fn flutter_live_templates_offer_widget_skeletons() {
        for abbrev in ["stless", "stful", "stanim"] {
            let template = matching("st")
                .into_iter()
                .find(|template| template.abbrev == abbrev)
                .unwrap_or_else(|| panic!("missing Flutter template {abbrev}"));
            assert!(template.description.contains("Flutter"), "{abbrev}");
            let (expanded, _) = expand_with_slots(template.body, "");
            assert!(
                expanded.contains("Widget build(BuildContext context)"),
                "{expanded}"
            );
            assert!(expanded.contains("$NAME$"), "{expanded}");
        }
    }

    #[test]
    fn empty_prefix_matches_every_template() {
        assert_eq!(matching("").len(), templates().len());
    }

    #[test]
    fn placeholders_are_stripped() {
        let (text, _) = expand("val $NAME$ = $VALUE$", "");
        assert_eq!(text, "val NAME = VALUE");
    }

    #[test]
    fn expand_with_slots_keeps_the_markers() {
        let (text, caret) = expand_with_slots("val $NAME$ = $VALUE$$END$", "");
        assert_eq!(text, "val $NAME$ = $VALUE$");
        assert_eq!(caret, text.chars().count());
        // A named slot repeated stays repeated; the session marks the mirror.
        let (text, _) = expand_with_slots("$A$ + $A$", "");
        assert_eq!(text, "$A$ + $A$");
    }

    #[test]
    fn multiline_body_is_indented() {
        let (text, _) = expand("a\nb\n\nc", "  ");
        assert_eq!(text, "a\n  b\n\n  c");
    }

    #[test]
    fn caret_is_at_the_end_without_a_marker() {
        let (text, caret) = expand("abc", "");
        assert_eq!(text, "abc");
        assert_eq!(caret, 3);
    }

    #[test]
    fn caret_replaces_the_zero_marker() {
        let (text, caret) = expand("ab$0$cd", "");
        assert_eq!(text, "abcd");
        assert_eq!(caret, 2);
    }

    #[test]
    fn caret_counts_chars_not_bytes() {
        let (text, caret) = expand("é$0$x", "");
        assert_eq!(text, "éx");
        assert_eq!(caret, 1);
    }

    #[test]
    fn unknown_placeholders_are_kept() {
        let (text, caret) = expand("cost $5", "");
        assert_eq!(text, "cost $5");
        assert_eq!(caret, 7);
    }

    #[test]
    fn placeholders_find_named_slots_in_order() {
        let slots = placeholders("val $NAME$ = $VALUE$");
        assert_eq!(slots.len(), 2);
        assert_eq!(slots[0].name, "NAME");
        assert_eq!((slots[0].start, slots[0].end), (4, 10));
        assert!(!slots[0].mirror);
        assert_eq!(slots[1].name, "VALUE");
        assert_eq!((slots[1].start, slots[1].end), (13, 20));
        assert!(!slots[1].mirror);
    }

    #[test]
    fn placeholders_mark_later_occurrences_as_mirrors() {
        let slots = placeholders("$A$ $A$ $B$");
        let seen: Vec<_> = slots
            .iter()
            .map(|slot| (slot.name.as_str(), slot.mirror))
            .collect();
        assert_eq!(seen, vec![("A", false), ("A", true), ("B", false)]);
    }

    #[test]
    fn placeholders_accept_an_unclosed_slot() {
        let slots = placeholders("$NAME$ and $OTHER");
        assert_eq!(slots.len(), 2);
        assert_eq!(slots[1].name, "OTHER");
        assert_eq!((slots[1].start, slots[1].end), (11, 17));
    }

    #[test]
    fn placeholders_ignore_dollars_without_a_name() {
        assert!(placeholders("a $ b $$ c").is_empty());
    }

    #[test]
    fn placeholders_count_chars_not_bytes() {
        let slots = placeholders("é $NAME$");
        assert_eq!((slots[0].start, slots[0].end), (2, 8));
        assert_eq!(apply_value("é $NAME$", &slots[0], "x"), "é x");
    }

    #[test]
    fn next_moves_past_the_caret_and_skips_mirrors() {
        let slots = placeholders("$A$ $B$ $A$");
        assert_eq!(
            next_placeholder(&slots, 0).map(|slot| slot.name.as_str()),
            Some("B")
        );
        assert_eq!(
            next_placeholder(&slots, 4).map(|slot| slot.name.as_str()),
            Some("A")
        );
    }

    #[test]
    fn next_wraps_from_the_end() {
        let slots = placeholders("$A$ $B$");
        assert_eq!(
            next_placeholder(&slots, 100).map(|slot| slot.name.as_str()),
            Some("A")
        );
    }

    #[test]
    fn previous_wraps_from_the_start() {
        let slots = placeholders("$A$ $B$");
        assert_eq!(
            previous_placeholder(&slots, 0).map(|slot| slot.name.as_str()),
            Some("B")
        );
        assert_eq!(
            previous_placeholder(&slots, 4).map(|slot| slot.name.as_str()),
            Some("A")
        );
    }

    #[test]
    fn navigation_without_editable_slots_is_none() {
        let mirrors = [Placeholder {
            name: "A".to_string(),
            start: 0,
            end: 3,
            mirror: true,
        }];
        assert!(next_placeholder(&mirrors, 0).is_none());
        assert!(previous_placeholder(&mirrors, 0).is_none());
    }

    #[test]
    fn apply_value_updates_mirrors_together() {
        let slots = placeholders("Log.d($TAG$, $TAG$, $MESSAGE$)");
        let text = "Log.d($TAG$, $TAG$, $MESSAGE$)";
        assert_eq!(
            apply_value(text, &slots[0], "\"T\""),
            "Log.d(\"T\", \"T\", $MESSAGE$)"
        );
    }

    #[test]
    fn apply_value_with_unknown_name_keeps_text() {
        let stale = Placeholder {
            name: "GONE".to_string(),
            start: 0,
            end: 3,
            mirror: false,
        };
        assert_eq!(apply_value("$A$", &stale, "x"), "$A$");
    }

    #[test]
    fn valid_code_accepts_filled_balanced_code() {
        assert!(valid_code("fun main() {\n    println(\"hi\")\n}"));
        assert!(valid_code("if (a) { b() }"));
        assert!(valid_code(""));
    }

    #[test]
    fn valid_code_rejects_a_remaining_slot() {
        assert!(!valid_code("fun $NAME$() {}"));
        assert!(!valid_code("$A$"));
        // Half-typed slots have no closing dollar and are not counted.
        assert!(valid_code("fun $NAME() {}"));
    }

    #[test]
    fn valid_code_rejects_unbalanced_pairs() {
        assert!(!valid_code("fun main( {"));
        assert!(!valid_code("fun main() }"));
        assert!(!valid_code("fun main(]"));
    }

    #[test]
    fn valid_code_ignores_braces_in_literals() {
        assert!(valid_code("println(\"}{\")"));
        assert!(valid_code("val c = '{'"));
        assert!(valid_code("println(\"\\\"{\\\"\")"));
        assert!(!valid_code("val s = \"oops"));
    }

    #[test]
    fn session_navigates_and_fills_linked_slots() {
        let expanded = "$NAME$ = $BODY$; // $NAME$";
        let mut session = Session::start(expanded, 0);
        assert!(session.is_active());
        assert_eq!(
            session.current().map(|slot| slot.name),
            Some("NAME".to_string())
        );
        assert_eq!(session.caret, 0);

        session.set_value("x");
        assert_eq!(session.text, "x = $BODY$; // x");
        assert_eq!(session.caret, 1);

        assert!(session.next());
        assert_eq!(
            session.current().map(|slot| slot.name),
            Some("BODY".to_string())
        );
        session.set_value("42");
        assert_eq!(session.text, "x = 42; // x");

        // The last slot ends the session instead of wrapping.
        assert!(!session.next());
        assert!(!session.is_active());
        assert_eq!(session.current(), None);

        // A finished session leaves the text alone.
        session.set_value("ignored");
        assert_eq!(session.text, "x = 42; // x");
    }

    #[test]
    fn session_previous_moves_back() {
        let mut session = Session::start("$A$ $B$", 0);
        assert!(session.next());
        assert_eq!(
            session.current().map(|slot| slot.name),
            Some("B".to_string())
        );
        assert!(session.previous());
        assert_eq!(
            session.current().map(|slot| slot.name),
            Some("A".to_string())
        );
        // At the first slot there is nothing before it.
        assert!(!session.previous());
    }

    #[test]
    fn session_without_placeholders_stays_inactive() {
        let session = Session::start("plain text", 3);
        assert!(!session.is_active());
        assert_eq!(session.caret, 3);
        assert_eq!(session.current(), None);
    }

    #[test]
    fn session_current_reports_the_real_slot_bounds() {
        let session = Session::start("val $NAME$ = $VALUE$", 0);
        let slot = session.current().unwrap();
        assert_eq!(slot.name, "NAME");
        assert_eq!(slot.start, 4);
        assert_eq!(slot.end, 10);
    }

    #[test]
    fn strip_remaining_slots_removes_every_closed_marker() {
        assert_eq!(strip_remaining_slots("catch (e: $TYPE$)"), "catch (e: )");
        // Mirrors of a skipped name go together.
        assert_eq!(strip_remaining_slots("$A$ + $A$"), " + ");
        assert_eq!(strip_remaining_slots("no markers"), "no markers");
    }

    #[test]
    fn strip_remaining_slots_keeps_plain_dollars() {
        // Unclosed, empty and nameless dollars are ordinary text.
        assert_eq!(strip_remaining_slots("$NAME and $5"), "$NAME and $5");
        assert_eq!(strip_remaining_slots("a $$ b"), "a $$ b");
        assert_eq!(strip_remaining_slots("a $ b"), "a $ b");
        assert_eq!(strip_remaining_slots("$a b$"), "$a b$");
    }

    #[test]
    fn inserted_text_extracts_the_changed_span() {
        assert_eq!(inserted_text("abc", "abc"), None);
        assert_eq!(inserted_text("ac", "abc").as_deref(), Some("b"));
        assert_eq!(inserted_text("a$X$c", "ahelloc").as_deref(), Some("hello"));
        assert_eq!(inserted_text("abc", "ac").as_deref(), Some(""));
        // Several disjoint edits collapse to the outermost span.
        assert_eq!(inserted_text("a1b2c", "aXbYc").as_deref(), Some("XbY"));
    }
}
