//! Replacement review for a project-wide Replace All (catalog RS-456).
//!
//! Replace All normally rewrites every occurrence of a query. Android Studio
//! first shows the matches and lets the user uncheck individual occurrences,
//! so one call site can keep its old text while the rest of the project moves
//! on. This module is that review model: a [`ReplacePlan`] stores the query,
//! the replacement and one [`Occurrence`] per match, each with an `included`
//! flag that Replace All honours.
//!
//! The plan is pure data. It never touches the filesystem, it works in
//! character offsets (the editor's coordinates, never bytes) and every method
//! tolerates stale or out-of-range input instead of panicking: a file can
//! change while the review dialog is open, so [`ReplacePlan::apply_file`]
//! re-checks each occurrence against the text it is given and reports the ones
//! it skipped.
//!
//! Matching is the same non-overlapping scan the find bar uses: after a hit
//! the scan continues after the matched text, so `aa` in `aaaa` is two hits.
//! Case-insensitive matching compares `char::to_lowercase` expansions, so it
//! handles non-ASCII letters without assuming one byte or one char per fold.

/// One match of the query in one file buffer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Occurrence {
    /// Index of the file in the plan, in the order files were added.
    pub file: usize,
    /// Character offset of the match start inside that file's text.
    pub offset: usize,
    /// Number of characters the query matched (its character length).
    pub length: usize,
    /// Whether Replace All rewrites this occurrence.
    pub included: bool,
}

/// What applying a plan to one file produced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplaceOutcome {
    /// The rewritten text, unchanged when nothing was replaced.
    pub text: String,
    /// Included occurrences that were actually replaced.
    pub replaced: usize,
    /// Included occurrences skipped because the text no longer matched.
    pub skipped: usize,
}

impl ReplaceOutcome {
    /// Whether the text came back untouched.
    pub fn is_unchanged(&self) -> bool {
        self.replaced == 0
    }
}

/// A reviewable set of Replace All occurrences across several file buffers.
///
/// Build it by adding each file's current text, adjust the per-occurrence
/// `included` flags, then apply it back to the same texts. Occurrences are
/// stored in file order and then in ascending offset order.
#[derive(Clone, Debug)]
pub struct ReplacePlan {
    query: String,
    replacement: String,
    case_sensitive: bool,
    files: Vec<String>,
    occurrences: Vec<Occurrence>,
}

impl ReplacePlan {
    /// Create a plan for replacing `query` with `replacement`.
    ///
    /// `case_sensitive` is the find bar's state at the moment Replace All is
    /// pressed; it is copied into the plan so a later toggle cannot change
    /// what the reviewed occurrences mean.
    pub fn new(query: impl Into<String>, replacement: impl Into<String>, case_sensitive: bool) -> Self {
        ReplacePlan {
            query: query.into(),
            replacement: replacement.into(),
            case_sensitive,
            files: Vec::new(),
            occurrences: Vec::new(),
        }
    }

    /// The text being searched for.
    pub fn query(&self) -> &str {
        &self.query
    }

    /// The text each included occurrence is replaced with.
    pub fn replacement(&self) -> &str {
        &self.replacement
    }

    /// Whether matching distinguishes upper and lower case.
    pub fn case_sensitive(&self) -> bool {
        self.case_sensitive
    }

    /// Paths of the files added so far, in insertion order.
    pub fn files(&self) -> &[String] {
        &self.files
    }

    /// Path of one file, or `None` when the index is out of range.
    pub fn file(&self, index: usize) -> Option<&str> {
        self.files.get(index).map(String::as_str)
    }

    /// Number of files added to the plan.
    pub fn file_count(&self) -> usize {
        self.files.len()
    }

    /// Every occurrence, included or not.
    pub fn occurrences(&self) -> &[Occurrence] {
        &self.occurrences
    }

    /// Total number of occurrences.
    pub fn len(&self) -> usize {
        self.occurrences.len()
    }

    /// Whether no occurrences were found. Files may still have been added.
    pub fn is_empty(&self) -> bool {
        self.occurrences.is_empty()
    }

    /// Scan one file buffer and add its occurrences to the plan.
    ///
    /// Returns how many occurrences were added. All of them start included.
    /// The file is recorded even when the query is empty or nothing matches,
    /// so file indices stay stable for the lifetime of the plan.
    pub fn add_file(&mut self, path: impl Into<String>, text: &str) -> usize {
        let file = self.files.len();
        self.files.push(path.into());
        let offsets = find_occurrences(text, &self.query, self.case_sensitive);
        let length = self.query.chars().count();
        self.occurrences.reserve(offsets.len());
        for offset in &offsets {
            self.occurrences.push(Occurrence {
                file,
                offset: *offset,
                length,
                included: true,
            });
        }
        offsets.len()
    }

    /// Include or exclude one occurrence by index.
    ///
    /// Returns `false` when the index is out of range; the plan is untouched
    /// in that case.
    pub fn set_included(&mut self, index: usize, included: bool) -> bool {
        match self.occurrences.get_mut(index) {
            Some(occurrence) => {
                occurrence.included = included;
                true
            }
            None => false,
        }
    }

    /// Flip one occurrence and return its new state, or `None` when the index
    /// is out of range.
    pub fn toggle(&mut self, index: usize) -> Option<bool> {
        let occurrence = self.occurrences.get_mut(index)?;
        occurrence.included = !occurrence.included;
        Some(occurrence.included)
    }

    /// The current included flag of one occurrence, or `None` when the index
    /// is out of range.
    pub fn is_included(&self, index: usize) -> Option<bool> {
        self.occurrences.get(index).map(|occurrence| occurrence.included)
    }

    /// Include every occurrence.
    pub fn include_all(&mut self) {
        for occurrence in &mut self.occurrences {
            occurrence.included = true;
        }
    }

    /// Exclude every occurrence.
    pub fn exclude_all(&mut self) {
        for occurrence in &mut self.occurrences {
            occurrence.included = false;
        }
    }

    /// Include what was excluded and exclude what was included.
    pub fn invert_all(&mut self) {
        for occurrence in &mut self.occurrences {
            occurrence.included = !occurrence.included;
        }
    }

    /// Include or exclude every occurrence of one file.
    ///
    /// Returns how many flags changed. An unknown file index changes nothing.
    pub fn include_file(&mut self, file: usize, included: bool) -> usize {
        let mut changed = 0;
        for occurrence in self.occurrences.iter_mut().filter(|occurrence| occurrence.file == file) {
            if occurrence.included != included {
                occurrence.included = included;
                changed += 1;
            }
        }
        changed
    }

    /// How many occurrences Replace All would rewrite.
    pub fn included_count(&self) -> usize {
        self.occurrences.iter().filter(|occurrence| occurrence.included).count()
    }

    /// How many occurrences are currently unchecked.
    pub fn excluded_count(&self) -> usize {
        self.occurrences.len() - self.included_count()
    }

    /// Included occurrences with their plan indices, in plan order.
    pub fn included(&self) -> impl Iterator<Item = (usize, &Occurrence)> {
        self.occurrences
            .iter()
            .enumerate()
            .filter(|(_, occurrence)| occurrence.included)
    }

    /// Every occurrence of one file with its plan index, in offset order.
    pub fn occurrences_in_file(&self, file: usize) -> impl Iterator<Item = (usize, &Occurrence)> {
        self.occurrences
            .iter()
            .enumerate()
            .filter(move |(_, occurrence)| occurrence.file == file)
    }

    /// The source text an occurrence matched, read from the given buffer.
    ///
    /// Returns `None` for an unknown index or when the buffer is shorter than
    /// the recorded match, so a stale plan is reported rather than sliced at
    /// an invalid char boundary.
    pub fn matched_text<'a>(&self, index: usize, text: &'a str) -> Option<&'a str> {
        let occurrence = self.occurrences.get(index)?;
        let end = occurrence.offset.checked_add(occurrence.length)?;
        let total = text.chars().count();
        if end > total {
            return None;
        }
        let start_byte = text
            .char_indices()
            .nth(occurrence.offset)
            .map_or(text.len(), |(byte, _)| byte);
        let end_byte = text
            .char_indices()
            .nth(end)
            .map_or(text.len(), |(byte, _)| byte);
        text.get(start_byte..end_byte)
    }

    /// Apply the included occurrences of one file to `text`.
    ///
    /// Each occurrence is re-validated first: it must still sit at its recorded
    /// char offset, still match the query under the plan's case rule and not
    /// overlap an earlier replaced occurrence. Anything else is counted in
    /// [`ReplaceOutcome::skipped`] instead of being applied blindly, so a file
    /// edited since the scan can never be corrupted. Unknown file indices
    /// return the text unchanged.
    pub fn apply_file(&self, file: usize, text: &str) -> ReplaceOutcome {
        let chars: Vec<char> = text.chars().collect();
        let query: Vec<char> = self.query.chars().collect();
        let mut rewritten = String::with_capacity(text.len());
        let mut cursor = 0;
        let mut replaced = 0;
        let mut skipped = 0;
        for occurrence in self
            .occurrences
            .iter()
            .filter(|occurrence| occurrence.file == file && occurrence.included)
        {
            let usable = occurrence.length == query.len()
                && occurrence.offset >= cursor
                && matches_at(&chars, &query, occurrence.offset, self.case_sensitive);
            if !usable {
                skipped += 1;
                continue;
            }
            rewritten.extend(chars[cursor..occurrence.offset].iter());
            rewritten.push_str(&self.replacement);
            cursor = occurrence.offset + occurrence.length;
            replaced += 1;
        }
        rewritten.extend(chars[cursor..].iter());
        ReplaceOutcome {
            text: rewritten,
            replaced,
            skipped,
        }
    }

    /// Apply each text to the file with the same position.
    ///
    /// Texts are paired with files by index; extra files or extra texts are
    /// ignored, so the result has `min(files, texts)` entries.
    pub fn apply_all<'a>(&self, texts: impl IntoIterator<Item = &'a str>) -> Vec<ReplaceOutcome> {
        texts
            .into_iter()
            .enumerate()
            .map(|(file, text)| self.apply_file(file, text))
            .collect()
    }
}

/// Whether two chars are equal under the case rule.
fn chars_eq(a: char, b: char, case_sensitive: bool) -> bool {
    if case_sensitive {
        a == b
    } else {
        a.to_lowercase().eq(b.to_lowercase())
    }
}

/// Whether `query` matches `haystack` exactly at `start`.
fn matches_at(haystack: &[char], query: &[char], start: usize, case_sensitive: bool) -> bool {
    if query.is_empty() {
        return false;
    }
    let Some(end) = start.checked_add(query.len()) else {
        return false;
    };
    if end > haystack.len() {
        return false;
    }
    query
        .iter()
        .enumerate()
        .all(|(index, expected)| chars_eq(haystack[start + index], *expected, case_sensitive))
}

/// Non-overlapping char offsets where `query` matches `text`.
fn find_occurrences(text: &str, query: &str, case_sensitive: bool) -> Vec<usize> {
    let haystack: Vec<char> = text.chars().collect();
    let needle: Vec<char> = query.chars().collect();
    if needle.is_empty() {
        return Vec::new();
    }
    let mut hits = Vec::new();
    let mut start = 0;
    while start + needle.len() <= haystack.len() {
        if matches_at(&haystack, &needle, start, case_sensitive) {
            hits.push(start);
            start += needle.len();
        } else {
            start += 1;
        }
    }
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    const KOTLIN: &str = "val a = oldApi()\nval b = oldApi()\nval c = oldApi()\n";

    fn plan_with(text: &str) -> ReplacePlan {
        let mut plan = ReplacePlan::new("oldApi", "newApi", true);
        plan.add_file("app/Main.kt", text);
        plan
    }

    #[test]
    fn scans_files_in_order_and_records_char_offsets() {
        let mut plan = ReplacePlan::new("oldApi", "newApi", true);
        assert_eq!(plan.add_file("app/Main.kt", "oldApi()\nval x = oldApi2\noldApi()"), 3);
        assert_eq!(plan.add_file("app/Util.kt", "fun oldApi() {}"), 1);
        assert_eq!(plan.file_count(), 2);
        assert_eq!(plan.files(), ["app/Main.kt", "app/Util.kt"]);
        assert_eq!(plan.file(1), Some("app/Util.kt"));
        assert_eq!(plan.file(2), None);
        assert_eq!(plan.len(), 4);
        assert!(!plan.is_empty());
        assert_eq!(plan.occurrences()[0].file, 0);
        assert_eq!(plan.occurrences()[0].offset, 0);
        assert_eq!(plan.occurrences()[1].file, 0);
        assert_eq!(plan.occurrences()[1].offset, 17);
        assert_eq!(plan.occurrences()[2].file, 0);
        assert_eq!(plan.occurrences()[2].offset, 25);
        assert_eq!(plan.occurrences()[3].file, 1);
        assert_eq!(plan.occurrences()[3].offset, 4);
        assert!(plan.occurrences().iter().all(|occurrence| occurrence.included));
    }

    #[test]
    fn excluded_match_survives_replace_all() {
        let mut plan = plan_with(KOTLIN);
        assert!(plan.set_included(1, false));
        let outcome = plan.apply_file(0, KOTLIN);
        assert_eq!(outcome.replaced, 2);
        assert_eq!(outcome.skipped, 0);
        assert_eq!(
            outcome.text,
            "val a = newApi()\nval b = oldApi()\nval c = newApi()\n"
        );
        assert!(!outcome.is_unchanged());
    }

    #[test]
    fn excluding_everything_leaves_the_text_alone() {
        let mut plan = plan_with(KOTLIN);
        plan.exclude_all();
        assert_eq!(plan.included_count(), 0);
        assert_eq!(plan.excluded_count(), 3);
        let outcome = plan.apply_file(0, KOTLIN);
        assert_eq!(outcome.text, KOTLIN);
        assert_eq!(outcome.replaced, 0);
        assert_eq!(outcome.skipped, 0);
        assert!(outcome.is_unchanged());
    }

    #[test]
    fn toggle_and_bulk_selection_round_trip() {
        let mut plan = plan_with(KOTLIN);
        assert_eq!(plan.toggle(0), Some(false));
        assert_eq!(plan.is_included(0), Some(false));
        assert_eq!(plan.toggle(0), Some(true));
        plan.exclude_all();
        assert_eq!(plan.included_count(), 0);
        plan.invert_all();
        assert_eq!(plan.included_count(), 3);
        plan.invert_all();
        plan.include_all();
        assert_eq!(plan.included_count(), 3);
        assert_eq!(plan.excluded_count(), 0);
    }

    #[test]
    fn out_of_range_indices_are_ignored_without_panicking() {
        let mut plan = plan_with(KOTLIN);
        assert!(!plan.set_included(99, false));
        assert_eq!(plan.toggle(99), None);
        assert_eq!(plan.is_included(99), None);
        assert_eq!(plan.include_file(99, false), 0);
        assert_eq!(plan.matched_text(99, KOTLIN), None);
        assert_eq!(plan.included_count(), 3);
        let outcome = plan.apply_file(99, "anything");
        assert_eq!(outcome.text, "anything");
        assert_eq!(outcome.replaced, 0);
        assert_eq!(outcome.skipped, 0);
    }

    #[test]
    fn empty_query_matches_nothing() {
        let mut plan = ReplacePlan::new("", "X", true);
        assert_eq!(plan.add_file("a.kt", "abc"), 0);
        assert!(plan.is_empty());
        assert_eq!(plan.file_count(), 1);
        let outcome = plan.apply_file(0, "abc");
        assert_eq!(outcome.text, "abc");
        assert_eq!(outcome.replaced, 0);
    }

    #[test]
    fn case_insensitive_plan_replaces_every_spelling() {
        let text = "OldApi oldapi OLDAPI";
        let mut plan = ReplacePlan::new("oldapi", "new", false);
        plan.add_file("x.kt", text);
        assert_eq!(plan.len(), 3);
        assert_eq!(plan.apply_file(0, text).text, "new new new");

        let mut exact = ReplacePlan::new("oldapi", "new", true);
        exact.add_file("x.kt", text);
        assert_eq!(exact.len(), 1);
        assert_eq!(exact.occurrences()[0].offset, 7);
        assert_eq!(exact.apply_file(0, text).text, "OldApi new OLDAPI");
    }

    #[test]
    fn unicode_offsets_count_chars_not_bytes() {
        let text = "日本語 oldApi 日本語 oldApi";
        let mut plan = ReplacePlan::new("oldApi", "newApi", true);
        plan.add_file("u.kt", text);
        assert_eq!(plan.len(), 2);
        assert_eq!(plan.occurrences()[0].offset, 4);
        assert_eq!(plan.occurrences()[1].offset, 15);
        assert_eq!(plan.matched_text(0, text), Some("oldApi"));
        assert_eq!(plan.apply_file(0, text).text, "日本語 newApi 日本語 newApi");
    }

    #[test]
    fn matches_do_not_overlap() {
        let mut plan = ReplacePlan::new("aa", "b", true);
        assert_eq!(plan.add_file("a.txt", "aaaa"), 2);
        let outcome = plan.apply_file(0, "aaaa");
        assert_eq!(outcome.text, "bb");
        assert_eq!(outcome.replaced, 2);
    }

    #[test]
    fn stale_occurrences_are_skipped_not_applied() {
        let plan = plan_with("oldApi()");
        let changed = plan.apply_file(0, "changed()");
        assert_eq!(changed.replaced, 0);
        assert_eq!(changed.skipped, 1);
        assert_eq!(changed.text, "changed()");

        let truncated = plan.apply_file(0, "old");
        assert_eq!(truncated.replaced, 0);
        assert_eq!(truncated.skipped, 1);
        assert_eq!(truncated.text, "old");

        // The same offset with different case still matches the
        // case-insensitive plan, but not the case-sensitive one.
        let mut loose = ReplacePlan::new("oldapi", "new", false);
        loose.add_file("x.kt", "OLDAPI");
        assert_eq!(loose.apply_file(0, "OLDAPI").replaced, 1);
    }

    #[test]
    fn include_file_only_touches_that_file() {
        let mut plan = ReplacePlan::new("x", "y", true);
        plan.add_file("one.kt", "x x");
        plan.add_file("two.kt", "x x x");
        assert_eq!(plan.include_file(0, false), 2);
        assert_eq!(plan.included_count(), 3);
        assert_eq!(plan.include_file(0, false), 0);
        assert_eq!(plan.include_file(1, true), 0);
        assert_eq!(plan.included_count(), 3);
    }

    #[test]
    fn included_iterator_reports_plan_indices() {
        let mut plan = plan_with(KOTLIN);
        plan.set_included(1, false);
        let indices: Vec<usize> = plan.included().map(|(index, _)| index).collect();
        assert_eq!(indices, [0, 2]);
        let file_indices: Vec<usize> = plan
            .occurrences_in_file(0)
            .map(|(index, occurrence)| {
                assert_eq!(occurrence.file, 0);
                index
            })
            .collect();
        assert_eq!(file_indices, [0, 1, 2]);
    }

    #[test]
    fn matched_text_is_bounded_by_the_buffer() {
        let plan = plan_with("x oldApi y");
        assert_eq!(plan.matched_text(0, "x oldApi y"), Some("oldApi"));
        assert_eq!(plan.matched_text(0, "x old"), None);
        assert_eq!(plan.matched_text(0, ""), None);
        assert_eq!(plan.matched_text(0, "x oldApi y and more"), Some("oldApi"));
    }

    #[test]
    fn replacement_can_be_empty_or_multiline() {
        let text = "// TODO: fix\nTODO()";
        let mut plan = ReplacePlan::new("TODO", "", true);
        plan.add_file("t.kt", text);
        assert_eq!(plan.apply_file(0, text).text, "// : fix\n()");

        let mut wrap = ReplacePlan::new("call()", "run {\n    call()\n}", true);
        wrap.add_file("w.kt", "call()");
        assert_eq!(wrap.apply_file(0, "call()").text, "run {\n    call()\n}");
    }

    #[test]
    fn apply_all_pairs_texts_with_files_by_position() {
        let mut plan = ReplacePlan::new("x", "y", true);
        plan.add_file("one.kt", "x");
        plan.add_file("two.kt", "x x");
        let outcomes = plan.apply_all(["x", "x x", "ignored"]);
        assert_eq!(outcomes.len(), 3);
        assert_eq!(outcomes[0].text, "y");
        assert_eq!(outcomes[1].text, "y y");
        // There is no third file, so the third text is unknown and untouched.
        assert_eq!(outcomes[2].text, "ignored");
        assert_eq!(plan.apply_all(["x"]).len(), 1);
    }

    #[test]
    fn malformed_and_unusual_input_never_panics() {
        let samples = [
            "",
            "\0\0\0",
            "İstanbul ıi",
            "e\u{301}\u{301}",
            "🙂🙂🙂",
            "a\r\nb\rc\n",
            "aaaaaaaaaaaaaaaaaaaa",
        ];
        for text in samples {
            for query in ["a", "i", "🙂", "aa", "\r\n", "İ"] {
                for case_sensitive in [true, false] {
                    let mut plan = ReplacePlan::new(query, "X", case_sensitive);
                    plan.add_file("w.txt", text);
                    let _ = plan.apply_file(0, text);
                    let _ = plan.apply_file(0, "");
                    let _ = plan.apply_file(0, "a different buffer");
                    let _ = plan.apply_all([text, ""]);
                    let _ = plan.matched_text(0, text);
                    plan.invert_all();
                    let _ = plan.apply_file(0, text);
                    plan.include_file(0, true);
                }
            }
        }
    }
}
