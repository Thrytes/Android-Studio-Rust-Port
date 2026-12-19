//! Settings search with direct navigation (catalog RS-764).
//!
//! The Settings dialog is a deep tree of small controls. A developer who knows
//! what they want ("font size", "gradle jdk") should not have to remember which
//! page hides it. This module is the model behind the search box: an index of
//! settings, a small query language, and a deterministic ranking that puts the
//! setting the user probably meant first and carries its breadcrumb for direct
//! navigation.
//!
//! Nothing here touches egui or the rest of the crate: it is the data model and
//! the text format only, so it compiles and tests on its own.
//!
//! # Index format
//!
//! An index is a UTF-8 text document. Each non-empty line is one setting and a
//! line whose first non-space character is `#` is a comment:
//!
//! ```text
//! # id | path | label | keywords | description
//! editor.font.size | Editor > Font | Font size | zoom, text size | Size of the editor font in points.
//! build.gradle.jdk | Build > Gradle | Gradle JDK | java home, jvm | JDK used to run Gradle.
//! ```
//!
//! Fields are separated by `|` and trimmed:
//!
//! - `id`: stable identifier, required and unique within an index.
//! - `path`: settings-page path, required; segments are separated by `>`.
//! - `label`: the setting's display name, required.
//! - `keywords`: optional comma-separated synonyms.
//! - `description`: optional help text. It is the last field, so it may itself
//!   contain `|`.
//!
//! [`Index::parse`] is lenient: a malformed line is skipped so a half-written
//! index still yields the settings it did contain. [`Index::parse_strict`]
//! stops at the first problem and reports its line number.
//!
//! # Query language
//!
//! [`Query::parse`] splits a query into [`Term`]s: plain words separated by
//! whitespace, `"quoted phrases"`, and `-negated` terms. Matching is
//! case-insensitive. A term is tried against every field of a setting and the
//! best field wins; within a field the match kinds rank as
//!
//! 1. exact whole-field match,
//! 2. word prefix (`font` finds `Font size`),
//! 3. substring (`size` finds `Font size`),
//! 4. camel-hump initials (`fs` finds `Font size`; not for quoted phrases).
//!
//! All positive terms must match somewhere, no negated term may match anywhere,
//! and the field weights (label > keywords > path > description) are summed
//! into a score. Ties break by shorter label and then by id, so the same query
//! always returns the same order.

/// One searchable setting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Setting {
    /// Stable identifier, unique inside an [`Index`].
    pub id: String,
    /// Settings-page path, outermost segment first.
    pub path: Vec<String>,
    /// Display name of the control.
    pub label: String,
    /// Extra words a developer may search for.
    pub keywords: Vec<String>,
    /// Help text shown under the label.
    pub description: String,
}

impl Setting {
    /// Create a setting from its required fields.
    pub fn new(
        id: impl Into<String>,
        label: impl Into<String>,
        path: impl IntoIterator<Item = impl Into<String>>,
    ) -> Setting {
        Setting {
            id: id.into(),
            path: path.into_iter().map(Into::into).collect(),
            label: label.into(),
            keywords: Vec::new(),
            description: String::new(),
        }
    }

    /// Attach searchable synonyms.
    pub fn with_keywords(
        mut self,
        keywords: impl IntoIterator<Item = impl Into<String>>,
    ) -> Setting {
        self.keywords = keywords.into_iter().map(Into::into).collect();
        self
    }

    /// Attach the help text.
    pub fn with_description(mut self, description: impl Into<String>) -> Setting {
        self.description = description.into();
        self
    }

    /// The navigation target shown in the dialog and in search results:
    /// the page path followed by the label, for example
    /// `Editor > Font > Font size`.
    pub fn breadcrumb(&self) -> String {
        let mut out = self.path.join(" > ");
        if !out.is_empty() {
            out.push_str(" > ");
        }
        out.push_str(&self.label);
        out
    }

    /// The innermost settings page this control belongs to.
    pub fn page(&self) -> Option<&str> {
        self.path.last().map(String::as_str)
    }
}

/// A structural problem in an index document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexError {
    /// 1-based line number in the source document.
    pub line: usize,
    /// What was wrong with that line.
    pub message: String,
}

impl IndexError {
    fn new(line: usize, message: impl Into<String>) -> IndexError {
        IndexError { line, message: message.into() }
    }
}

impl std::fmt::Display for IndexError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for IndexError {}

/// All settings a search can look at.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Index {
    settings: Vec<Setting>,
}

impl Index {
    /// Create an empty index.
    pub fn new() -> Index {
        Index { settings: Vec::new() }
    }

    /// Create an index that keeps `settings` in order.
    ///
    /// Unlike [`Index::add`] this does not reject duplicate ids; use it when the
    /// caller already owns the uniqueness invariant.
    pub fn from_settings(settings: Vec<Setting>) -> Index {
        Index { settings }
    }

    /// Add one setting.
    ///
    /// Returns `false` and keeps the existing entry when the id is already
    /// present, so a merged index never contains the same setting twice.
    pub fn add(&mut self, setting: Setting) -> bool {
        if self.settings.iter().any(|s| s.id == setting.id) {
            return false;
        }
        self.settings.push(setting);
        true
    }

    /// Parse an index document, skipping malformed lines.
    ///
    /// Blank lines and comments are ignored. A line missing a required field or
    /// repeating an id is dropped; the rest of the document still loads.
    pub fn parse(text: &str) -> Index {
        let mut index = Index::new();
        for (offset, line) in text.lines().enumerate() {
            if let Ok(Some(setting)) = parse_line(offset + 1, line) {
                index.add(setting);
            }
        }
        index
    }

    /// Parse an index document and stop at the first problem.
    pub fn parse_strict(text: &str) -> Result<Index, IndexError> {
        let mut index = Index::new();
        for (offset, line) in text.lines().enumerate() {
            let line_no = offset + 1;
            if let Some(setting) = parse_line(line_no, line)? {
                let id = setting.id.clone();
                if !index.add(setting) {
                    return Err(IndexError::new(
                        line_no,
                        format!("duplicate setting id `{id}`"),
                    ));
                }
            }
        }
        Ok(index)
    }

    /// Serialize the index back to the documented text format.
    ///
    /// Trailing empty optional fields are omitted, so
    /// `Index::parse(index.render()) == index` for every index whose fields do
    /// not contain the separators themselves.
    pub fn render(&self) -> String {
        let mut out = String::new();
        for setting in &self.settings {
            out.push_str(&setting.id);
            out.push_str(" | ");
            out.push_str(&setting.path.join(" > "));
            out.push_str(" | ");
            out.push_str(&setting.label);
            if !setting.keywords.is_empty() || !setting.description.is_empty() {
                out.push_str(" | ");
                out.push_str(&setting.keywords.join(", "));
            }
            if !setting.description.is_empty() {
                out.push_str(" | ");
                out.push_str(&setting.description);
            }
            out.push('\n');
        }
        out
    }

    /// Number of indexed settings.
    pub fn len(&self) -> usize {
        self.settings.len()
    }

    /// Whether the index holds no settings.
    pub fn is_empty(&self) -> bool {
        self.settings.is_empty()
    }

    /// Look one setting up by id.
    pub fn get(&self, id: &str) -> Option<&Setting> {
        self.settings.iter().find(|s| s.id == id)
    }

    /// Iterate over the settings in index order.
    pub fn iter(&self) -> impl Iterator<Item = &Setting> {
        self.settings.iter()
    }

    /// Rank the settings that match `query`.
    ///
    /// An empty query lists every setting in index order with score 0. A
    /// non-empty query returns only matches, best first; see the module docs
    /// for the ranking rules.
    pub fn search(&self, query: &str) -> Vec<SearchHit> {
        let query = Query::parse(query);
        if query.is_empty() {
            return self
                .settings
                .iter()
                .map(|setting| SearchHit::new(setting, 0, false, false, false))
                .collect();
        }
        let mut hits: Vec<SearchHit> = self
            .settings
            .iter()
            .filter_map(|setting| query.evaluate(setting))
            .collect();
        hits.sort_by(|a, b| {
            b.score
                .cmp(&a.score)
                .then_with(|| a.label.len().cmp(&b.label.len()))
                .then_with(|| a.id.cmp(&b.id))
        });
        hits
    }
}

/// One word, phrase or negated term of a query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Term {
    text: String,
    negated: bool,
    phrase: bool,
}

impl Term {
    /// The normalized text to look for.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Whether the term must *not* match (`-term`).
    pub fn is_negated(&self) -> bool {
        self.negated
    }

    /// Whether the term came from quotes and must match contiguously.
    pub fn is_phrase(&self) -> bool {
        self.phrase
    }
}

/// A parsed settings query.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    terms: Vec<Term>,
}

impl Query {
    /// Split a query string into terms.
    ///
    /// Whitespace separates terms, `"` starts or ends a phrase, and a leading
    /// `-` negates the next term. Empty terms (a lone `-`, `""`) are dropped. An
    /// unclosed quote is tolerated: the remainder of the input becomes a phrase.
    pub fn parse(input: &str) -> Query {
        let mut terms = Vec::new();
        let mut text = String::new();
        let mut negated = false;
        let mut phrase = false;
        let mut in_quotes = false;
        for ch in input.chars() {
            if in_quotes {
                if ch == '"' {
                    in_quotes = false;
                } else {
                    text.push(ch);
                }
                continue;
            }
            match ch {
                '"' => {
                    in_quotes = true;
                    phrase = true;
                }
                c if c.is_whitespace() => {
                    finish_term(&mut terms, &mut text, &mut negated, &mut phrase);
                }
                '-' if text.is_empty() && !negated => {
                    negated = true;
                }
                c => text.push(c),
            }
        }
        finish_term(&mut terms, &mut text, &mut negated, &mut phrase);
        Query { terms }
    }

    /// The parsed terms, in input order.
    pub fn terms(&self) -> &[Term] {
        &self.terms
    }

    /// Whether the query has no usable terms.
    pub fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }

    /// Whether `setting` satisfies every positive term and no negated term.
    pub fn matches(&self, setting: &Setting) -> bool {
        self.evaluate(setting).is_some()
    }

    /// Score one setting, or `None` when it does not match.
    ///
    /// The returned hit owns the label and breadcrumb so it stays valid without
    /// borrowing the index.
    pub fn evaluate(&self, setting: &Setting) -> Option<SearchHit> {
        if self.terms.is_empty() {
            return Some(SearchHit::new(setting, 0, false, false, false));
        }
        let mut score = 0u32;
        let mut positive = 0usize;
        let mut label_terms = 0usize;
        let mut label_matched = false;
        let mut path_matched = false;
        let mut keywords_matched = false;
        let mut joined = String::new();
        for term in &self.terms {
            let found = best_match(setting, &term.text, !term.phrase);
            if term.negated {
                if found.is_some() {
                    return None;
                }
                continue;
            }
            let (term_score, field) = found?;
            positive += 1;
            score += term_score;
            match field {
                Field::Label => {
                    label_matched = true;
                    label_terms += 1;
                }
                Field::Keywords => keywords_matched = true,
                Field::Path => path_matched = true,
                Field::Description => {}
            }
            if !joined.is_empty() {
                joined.push(' ');
            }
            joined.push_str(&term.text.to_lowercase());
        }
        // A query that lands entirely in the label is what the user meant.
        if positive > 0 && label_terms == positive {
            score += 200;
        }
        let label = setting.label.to_lowercase();
        if !joined.is_empty() {
            if label == joined {
                score += 400;
            } else if label.starts_with(&joined) {
                score += 150;
            }
        }
        Some(SearchHit::new(
            setting,
            score,
            label_matched,
            path_matched,
            keywords_matched,
        ))
    }
}

/// One ranked search result, carrying its navigation target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchHit {
    /// Id of the matched setting.
    pub id: String,
    /// Label of the matched setting.
    pub label: String,
    /// Page path plus label, ready for direct navigation.
    pub breadcrumb: String,
    /// Ranking score; higher is better.
    pub score: u32,
    /// Whether a term matched the label.
    pub label_matched: bool,
    /// Whether a term matched the page path.
    pub path_matched: bool,
    /// Whether a term matched a keyword.
    pub keywords_matched: bool,
}

impl SearchHit {
    fn new(
        setting: &Setting,
        score: u32,
        label_matched: bool,
        path_matched: bool,
        keywords_matched: bool,
    ) -> SearchHit {
        SearchHit {
            id: setting.id.clone(),
            label: setting.label.clone(),
            breadcrumb: setting.breadcrumb(),
            score,
            label_matched,
            path_matched,
            keywords_matched,
        }
    }
}

/// Which field of a setting a term matched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    Label,
    Keywords,
    Path,
    Description,
}

const FIELD_LABEL: u32 = 400;
const FIELD_KEYWORDS: u32 = 300;
const FIELD_PATH: u32 = 200;
const FIELD_DESCRIPTION: u32 = 100;

const KIND_EXACT: u32 = 100;
const KIND_PREFIX: u32 = 60;
const KIND_SUBSTRING: u32 = 30;
const KIND_INITIALS: u32 = 10;

/// Best field and match kind for one term, or `None` when it matches nothing.
fn best_match(setting: &Setting, text: &str, allow_initials: bool) -> Option<(u32, Field)> {
    let keywords = setting.keywords.join(", ");
    let path = setting.path.join(" > ");
    let fields = [
        (Field::Label, FIELD_LABEL, setting.label.as_str()),
        (Field::Keywords, FIELD_KEYWORDS, keywords.as_str()),
        (Field::Path, FIELD_PATH, path.as_str()),
        (Field::Description, FIELD_DESCRIPTION, setting.description.as_str()),
    ];
    let mut best: Option<(u32, Field)> = None;
    for (field, weight, haystack) in fields {
        if let Some(kind) = match_kind(text, haystack, allow_initials) {
            let score = weight + kind;
            if best.map_or(true, |(current, _)| score > current) {
                best = Some((score, field));
            }
        }
    }
    best
}

/// How well `term` matches one haystack, as a [`KIND_*`] bonus.
fn match_kind(term: &str, haystack: &str, allow_initials: bool) -> Option<u32> {
    let term = term.to_lowercase();
    if term.is_empty() {
        return None;
    }
    let lower = haystack.to_lowercase();
    if lower.is_empty() {
        return None;
    }
    if lower == term {
        return Some(KIND_EXACT);
    }
    if lower
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| !word.is_empty() && word.starts_with(&term))
    {
        return Some(KIND_PREFIX);
    }
    if lower.contains(&term) {
        return Some(KIND_SUBSTRING);
    }
    // Read the initials from the original text: camel-case boundaries are
    // lost once the text is lowercased.
    if allow_initials && initials(haystack).starts_with(&term) {
        return Some(KIND_INITIALS);
    }
    None
}

/// First letters of the words in `text`, including camel-case boundaries.
///
/// `"Font size"` and `"fontSize"` both produce `"fs"`.
fn initials(text: &str) -> String {
    let mut out = String::new();
    let mut previous: Option<char> = None;
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            let starts_word = match previous {
                None => true,
                Some(prev) => {
                    !prev.is_alphanumeric()
                        || (prev.is_lowercase() && ch.is_uppercase())
                        || (prev.is_ascii_digit() && !ch.is_ascii_digit())
                }
            };
            if starts_word {
                out.push(ch.to_ascii_lowercase());
            }
        }
        previous = Some(ch);
    }
    out
}

/// Push the accumulated term, normalizing its whitespace, and reset state.
fn finish_term(terms: &mut Vec<Term>, text: &mut String, negated: &mut bool, phrase: &mut bool) {
    let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if !normalized.is_empty() {
        terms.push(Term { text: normalized, negated: *negated, phrase: *phrase });
    }
    text.clear();
    *negated = false;
    *phrase = false;
}

/// Parse one index line: `Ok(None)` for blanks and comments.
fn parse_line(line_no: usize, line: &str) -> Result<Option<Setting>, IndexError> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return Ok(None);
    }
    let mut fields = trimmed.splitn(5, '|').map(str::trim);
    let id = fields.next().unwrap_or("");
    let path_text = fields.next().unwrap_or("");
    let label = fields.next().unwrap_or("");
    let keywords_text = fields.next().unwrap_or("");
    let description = fields.next().unwrap_or("");
    if id.is_empty() {
        return Err(IndexError::new(line_no, "missing setting id"));
    }
    if label.is_empty() {
        return Err(IndexError::new(line_no, "missing setting label"));
    }
    let path: Vec<String> = path_text
        .split('>')
        .map(str::trim)
        .filter(|segment| !segment.is_empty())
        .map(String::from)
        .collect();
    if path.is_empty() {
        return Err(IndexError::new(line_no, "missing settings-page path"));
    }
    let keywords = keywords_text
        .split(',')
        .map(str::trim)
        .filter(|keyword| !keyword.is_empty())
        .map(String::from)
        .collect();
    Ok(Some(Setting {
        id: id.to_string(),
        path,
        label: label.to_string(),
        keywords,
        description: description.to_string(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
# Rust Studio settings index
editor.font.size | Editor > Font | Font size | zoom, text size | Size of the editor font in points.
editor.font.family | Editor > Font | Font family | typeface
editor.general.soft_wrap | Editor > General | Soft wraps | word wrap | Wrap long lines at the viewport width.
build.gradle.jdk | Build > Gradle | Gradle JDK | java home, jvm | JDK used to run Gradle.
build.offline | Build > Gradle | Offline mode | no network | Resolve dependencies from the cache only.
keymap.search | Keymap | Search shortcuts | bindings | Find an action by its key.
appearance.theme | Appearance > Theme | Theme | dark, light, color scheme | UI theme.
debugger.suspend | Debugger > Data Views | Suspend policy | thread, all | Which threads stop at a breakpoint.
";

    fn sample() -> Index {
        Index::parse(SAMPLE)
    }

    fn ids(hits: &[SearchHit]) -> Vec<&str> {
        hits.iter().map(|hit| hit.id.as_str()).collect()
    }

    #[test]
    fn parses_a_realistic_index() {
        let index = sample();
        assert_eq!(index.len(), 8);
        let font = index.get("editor.font.size").expect("font size");
        assert_eq!(font.label, "Font size");
        assert_eq!(font.path, vec!["Editor", "Font"]);
        assert_eq!(font.keywords, vec!["zoom", "text size"]);
        assert_eq!(font.description, "Size of the editor font in points.");
        assert_eq!(font.page(), Some("Font"));
        assert_eq!(font.breadcrumb(), "Editor > Font > Font size");
    }

    #[test]
    fn strict_parse_reports_the_offending_line() {
        let error = Index::parse_strict("a | X | Alpha\nb | Y\n").expect_err("missing label");
        assert_eq!(error.line, 2);
        assert!(error.message.contains("label"));
        assert_eq!(error.to_string(), "line 2: missing setting label");
    }

    #[test]
    fn duplicate_ids_are_skipped_leniently_and_rejected_strictly() {
        let text = "a | X | Alpha\na | Y | Second\n";
        let index = Index::parse(text);
        assert_eq!(index.len(), 1);
        assert_eq!(index.get("a").unwrap().label, "Alpha");
        let error = Index::parse_strict(text).expect_err("duplicate");
        assert_eq!(error.line, 2);
        assert!(error.message.contains("duplicate"));
    }

    #[test]
    fn description_keeps_pipe_characters() {
        let index = Index::parse("a | X | Alpha | kw | one | two\n");
        assert_eq!(index.get("a").unwrap().description, "one | two");
    }

    #[test]
    fn path_segments_tolerate_space_variants() {
        let index = Index::parse("a | Editor>Font >  Color | Alpha\n");
        assert_eq!(index.get("a").unwrap().path, vec!["Editor", "Font", "Color"]);
    }

    #[test]
    fn render_round_trips() {
        let index = sample();
        let reparsed = Index::parse(&index.render());
        assert_eq!(reparsed, index);
    }

    #[test]
    fn add_rejects_a_duplicate_id() {
        let mut index = Index::new();
        assert!(index.add(Setting::new("a", "Alpha", ["X"])));
        assert!(!index.add(Setting::new("a", "Other", ["Y"])));
        assert_eq!(index.len(), 1);
    }

    #[test]
    fn empty_query_lists_everything_in_index_order() {
        let index = sample();
        let hits = index.search("   ");
        assert_eq!(hits.len(), 8);
        assert!(hits.iter().all(|hit| hit.score == 0));
        assert_eq!(hits[0].id, "editor.font.size");
        assert_eq!(hits[7].id, "debugger.suspend");
    }

    #[test]
    fn exact_label_wins_over_prefix_and_substring() {
        let index = Index::parse(
            "a | X | Theme\ny | X | Theme color\nz | X | Editor theme\n",
        );
        let hits = index.search("theme");
        assert_eq!(hits[0].id, "a");
        assert_eq!(hits[0].score, 1100);
        assert_eq!(hits[1].id, "y");
        assert_eq!(hits[1].score, 810);
        assert_eq!(hits[2].id, "z");
        assert_eq!(hits[2].score, 660);
    }

    #[test]
    fn word_prefix_beats_substring() {
        let index = Index::parse(
            "a | X | Font size\nb | X | Big font\nc | X | Typefacefont\n",
        );
        let hits = index.search("font");
        assert_eq!(ids(&hits), vec!["a", "b", "c"]);
        assert_eq!(hits[0].score, 810);
        assert_eq!(hits[1].score, 660);
        assert_eq!(hits[2].score, 630);
    }

    #[test]
    fn keywords_are_searchable_and_flagged() {
        let index = sample();
        let hits = index.search("jvm");
        assert_eq!(ids(&hits), vec!["build.gradle.jdk"]);
        assert!(hits[0].keywords_matched);
        assert!(!hits[0].label_matched);
    }

    #[test]
    fn path_is_searchable_and_flagged() {
        let index = sample();
        let hits = index.search("keymap");
        assert_eq!(ids(&hits), vec!["keymap.search"]);
        assert!(hits[0].path_matched);
        assert_eq!(hits[0].breadcrumb, "Keymap > Search shortcuts");
    }

    #[test]
    fn initials_match_camel_humps() {
        let index = Index::parse("a | X | Font size\nb | X | Gradle JDK\n");
        let hits = index.search("fs");
        assert_eq!(ids(&hits), vec!["a"]);
        assert_eq!(hits[0].score, 610);
    }

    #[test]
    fn initials_match_camel_case_text() {
        // `initials` documents that "fontSize" produces "fs"; matching must
        // not lowercase the haystack before reading the camel humps.
        let index = Index::parse("a | X | fontSize\n");
        assert_eq!(ids(&index.search("fs")), vec!["a"]);
    }

    #[test]
    fn phrase_requires_contiguous_text() {
        let index = Index::parse("a | X | Font size\ny | X | Size font\n");
        assert_eq!(ids(&index.search("\"font size\"")), vec!["a"]);
        assert!(index.search("\"size font\"").iter().all(|hit| hit.id != "a"));
    }

    #[test]
    fn negation_excludes_matches() {
        let index = Index::parse(
            "a | X | Font size\nb | X | Font family\ny | X | Theme | dark\n",
        );
        let hits = index.search("font -family");
        assert_eq!(ids(&hits), vec!["a"]);
        assert!(index.search("theme -dark").iter().all(|hit| hit.id != "y"));
    }

    #[test]
    fn every_positive_term_must_match() {
        let index = sample();
        assert!(index.search("font gradle").is_empty());
        assert_eq!(index.search("gradle jdk").len(), 1);
    }

    #[test]
    fn search_is_case_insensitive() {
        let index = sample();
        assert_eq!(ids(&index.search("FONT SIZE")), vec!["editor.font.size"]);
    }

    #[test]
    fn unclosed_quote_is_tolerated() {
        let index = Index::parse("a | X | Font size\n");
        assert_eq!(ids(&index.search("\"font")), vec!["a"]);
        let query = Query::parse("\"font");
        assert_eq!(query.terms().len(), 1);
        assert!(query.terms()[0].is_phrase());
    }

    #[test]
    fn lone_minus_is_ignored() {
        let query = Query::parse("-");
        assert!(query.is_empty());
        assert_eq!(Query::parse("-\" \"").terms().len(), 0);
    }

    #[test]
    fn garbage_index_lines_do_not_panic() {
        let index = Index::parse(
            "\u{0}|||\n| | |\n😀\nid | path | label |\n   \n# only a comment\nid | path | dup\n",
        );
        assert_eq!(index.len(), 1);
        assert_eq!(index.get("id").unwrap().path, vec!["path"]);
        assert_eq!(index.get("id").unwrap().label, "label");
    }

    #[test]
    fn ties_break_by_id() {
        let index = Index::parse("b | X | Alpha\na | X | Alpha\n");
        assert_eq!(ids(&index.search("alpha")), vec!["a", "b"]);
    }

    #[test]
    fn unicode_labels_are_searchable() {
        let index = Index::parse("a | Editor > Schrift | Schriftgröße | Größe\n");
        assert_eq!(ids(&index.search("schriftgr")), vec!["a"]);
        assert_eq!(index.search("größe").len(), 1);
    }

    #[test]
    fn query_terms_are_exposed_in_order() {
        let query = Query::parse("font \"text size\" -jvm");
        let terms = query.terms();
        assert_eq!(terms.len(), 3);
        assert_eq!(terms[0].text(), "font");
        assert!(!terms[0].is_phrase());
        assert_eq!(terms[1].text(), "text size");
        assert!(terms[1].is_phrase());
        assert_eq!(terms[2].text(), "jvm");
        assert!(terms[2].is_negated());
    }

    #[test]
    fn builder_sets_optional_fields() {
        let setting = Setting::new("a", "Alpha", ["X", "Y"])
            .with_keywords(["first", "second"])
            .with_description("Help.");
        assert_eq!(setting.path, vec!["X", "Y"]);
        assert_eq!(setting.keywords, vec!["first", "second"]);
        assert_eq!(setting.description, "Help.");
        assert_eq!(setting.breadcrumb(), "X > Y > Alpha");
    }

    #[test]
    fn iter_visits_settings_in_order() {
        let index = sample();
        let labels: Vec<&str> = index.iter().map(|s| s.label.as_str()).collect();
        assert_eq!(labels[0], "Font size");
        assert_eq!(labels.len(), 8);
    }
}
