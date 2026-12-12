//! Matching and ranking model behind the command palette.
//!
//! Self-contained on purpose: std only, no crate references and no external
//! crates, so this module compiles and verifies on its own.
//!
//! Matching is case-insensitive and fuzzy: every query character must appear
//! in the label, in order. Matches fall into three ranked tiers - exact
//! prefix, word-boundary prefix and plain subsequence - and ties are broken by
//! recency (the command most recently used wins), then by label.

/// A single palette entry: a stable `id` and the text shown to the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    /// Stable identifier used for recency tracking.
    pub id: String,
    /// Human-readable text the query matches against and the UI shows.
    pub label: String,
}

/// Score floor for a plain subsequence match.
const SUBSEQUENCE_BASE: i64 = 1000;
/// Score floor when the query starts on a word boundary.
const WORD_PREFIX_BASE: i64 = 2000;
/// Score floor when the query starts the label.
const PREFIX_BASE: i64 = 3000;
/// Ceiling for quality bonuses, keeping the tiers strictly ordered.
const QUALITY_CAP: i64 = 400;

/// Ranked, filterable command list with a moving selection.
#[derive(Debug, Clone, Default)]
pub struct CommandPalette {
    /// Every known command, in the order the caller supplied them.
    entries: Vec<Command>,
    /// Current filter text; empty shows everything.
    query: String,
    /// Index into the ranked (`visible`) list.
    selected: usize,
    /// Ids of recently used commands, most recent first.
    recent: Vec<String>,
}

impl CommandPalette {
    /// Empty palette with an empty query and no recency.
    pub fn new() -> Self {
        Self::default()
    }

    /// Replace the command list, keeping recency for ids that still exist.
    ///
    /// The selection is clamped so it never points past the ranked list.
    pub fn set_commands(&mut self, commands: Vec<Command>) {
        self.entries = commands;
        let mut kept: Vec<String> = Vec::new();
        for id in std::mem::take(&mut self.recent) {
            if !kept.contains(&id) && self.entries.iter().any(|command| command.id == id) {
                kept.push(id);
            }
        }
        self.recent = kept;
        let visible = self.visible().len();
        if self.selected >= visible {
            self.selected = visible.saturating_sub(1);
        }
    }

    /// Current filter text.
    pub fn query(&self) -> &str {
        &self.query
    }

    /// Replace the filter text and select the first ranked item.
    pub fn set_query(&mut self, query: &str) {
        self.query = query.to_string();
        self.selected = 0;
    }

    /// Commands matching the query, best first.
    ///
    /// An empty query matches everything, ranked by recency. Ties after the
    /// score are broken by recency, then label, then id, so the order is
    /// fully deterministic.
    pub fn visible(&self) -> Vec<&Command> {
        let mut ranked: Vec<(&Command, i64)> = self
            .entries
            .iter()
            .filter_map(|command| {
                Self::score(&command.label, &self.query).map(|score| (command, score))
            })
            .collect();
        ranked.sort_by(|left, right| {
            right
                .1
                .cmp(&left.1)
                .then_with(|| self.recency_rank(&left.0.id).cmp(&self.recency_rank(&right.0.id)))
                .then_with(|| left.0.label.cmp(&right.0.label))
                .then_with(|| left.0.id.cmp(&right.0.id))
        });
        ranked.into_iter().map(|(command, _)| command).collect()
    }

    /// The command the selection currently points at, if any.
    pub fn selected(&self) -> Option<&Command> {
        self.visible().into_iter().nth(self.selected)
    }

    /// Move the selection by `delta`, wrapping around the ranked list.
    ///
    /// A palette with nothing visible keeps the selection at zero, and a
    /// single visible command stays selected no matter the delta.
    pub fn step(&mut self, delta: isize) {
        let count = self.visible().len();
        if count == 0 {
            self.selected = 0;
            return;
        }
        let current = self.selected.min(count - 1) as isize;
        self.selected = (current + delta).rem_euclid(count as isize) as usize;
    }

    /// Mark `id` as just used, moving it to the front of recency.
    ///
    /// Unknown ids are ignored so recency never references a command that
    /// is not in the list.
    pub fn record_use(&mut self, id: &str) {
        self.recent.retain(|recent| recent != id);
        if self.entries.iter().any(|command| command.id == id) {
            self.recent.insert(0, id.to_string());
        }
    }

    /// Rank `label` against `query`: higher is better, `None` means no match.
    ///
    /// Every query character must appear in the label in order. The three
    /// tiers (prefix > word-boundary prefix > subsequence) are separated by
    /// more than the quality bonuses can add, so a lower tier can never
    /// outrank a higher one.
    pub fn score(label: &str, query: &str) -> Option<i64> {
        let label_lower: Vec<char> = label.chars().flat_map(char::to_lowercase).collect();
        let query_lower: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
        if query_lower.is_empty() {
            return Some(0);
        }
        let positions = match_positions(&label_lower, &query_lower)?;

        let prefix = label_lower.starts_with(&query_lower);
        let word_prefix = !prefix
            && word_starts(&label_lower)
                .iter()
                .any(|&start| label_lower[start..].starts_with(&query_lower));

        let base = if prefix {
            PREFIX_BASE
        } else if word_prefix {
            WORD_PREFIX_BASE
        } else {
            SUBSEQUENCE_BASE
        };

        // Quality nudges within a tier: shorter labels, an exact hit, matched
        // characters on word boundaries and contiguous runs.
        let label_len = label_lower.len() as i64;
        let mut quality = 64 - label_len.min(64);
        if prefix && label_lower == query_lower {
            quality += 200;
        }
        for (slot, &position) in positions.iter().enumerate() {
            if is_word_start(&label_lower, position) {
                quality += 8;
            }
            if slot > 0 && position == positions[slot - 1] + 1 {
                quality += 4;
            }
        }
        Some(base + quality.min(QUALITY_CAP))
    }

    /// Char indices of `label` matched by `query`, for bolding in the UI.
    ///
    /// Returns an empty vector when the query does not match or is empty.
    pub fn highlight_indices(label: &str, query: &str) -> Vec<usize> {
        let query_lower: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
        if query_lower.is_empty() {
            return Vec::new();
        }
        let label_lower = lower_with_sources(label);
        let chars: Vec<char> = label_lower.iter().map(|&(_, ch)| ch).collect();
        let Some(positions) = match_positions(&chars, &query_lower) else {
            return Vec::new();
        };
        // Case folding can expand one source char into several lowered chars,
        // so collapse positions that map back to the same original index.
        let mut indices = Vec::new();
        for position in positions {
            let source = label_lower[position].0;
            if indices.last() != Some(&source) {
                indices.push(source);
            }
        }
        indices
    }

    /// Position of `id` in recency, or `usize::MAX` when never used.
    fn recency_rank(&self, id: &str) -> usize {
        self.recent
            .iter()
            .position(|recent| recent == id)
            .unwrap_or(usize::MAX)
    }
}

/// Lower-cased characters of `text`, each paired with its source char index.
fn lower_with_sources(text: &str) -> Vec<(usize, char)> {
    let mut lowered = Vec::new();
    for (index, ch) in text.chars().enumerate() {
        for lower in ch.to_lowercase() {
            lowered.push((index, lower));
        }
    }
    lowered
}

/// Greedy in-order match of `query` inside `label`, returning label indices.
fn match_positions(label: &[char], query: &[char]) -> Option<Vec<usize>> {
    let mut positions = Vec::with_capacity(query.len());
    let mut next = 0;
    for (index, &ch) in label.iter().enumerate() {
        if next < query.len() && ch == query[next] {
            positions.push(index);
            next += 1;
        }
    }
    if next == query.len() {
        Some(positions)
    } else {
        None
    }
}

/// Indices where a word starts: the first alphanumeric char after a gap.
fn word_starts(chars: &[char]) -> Vec<usize> {
    let mut starts = Vec::new();
    for index in 0..chars.len() {
        if is_word_start(chars, index) {
            starts.push(index);
        }
    }
    starts
}

/// Whether `chars[index]` begins a word (alphanumeric, preceded by a gap).
fn is_word_start(chars: &[char], index: usize) -> bool {
    chars[index].is_alphanumeric() && (index == 0 || !chars[index - 1].is_alphanumeric())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(id: &str, label: &str) -> Command {
        Command {
            id: id.to_string(),
            label: label.to_string(),
        }
    }

    fn labels(palette: &CommandPalette) -> Vec<String> {
        palette
            .visible()
            .into_iter()
            .map(|command| command.label.clone())
            .collect()
    }

    fn sample() -> CommandPalette {
        let mut palette = CommandPalette::new();
        palette.set_commands(vec![
            command("a", "Alpha"),
            command("b", "Beta"),
            command("c", "Gamma"),
        ]);
        palette
    }

    #[test]
    fn subsequence_matching_requires_order() {
        assert!(CommandPalette::score("Open File", "of").is_some());
        assert!(CommandPalette::score("Open File", "oe").is_some());
        assert!(CommandPalette::score("Open File", "opfl").is_some());
        // Same characters, wrong order.
        assert!(CommandPalette::score("Open File", "eo").is_none());
        // A character that never appears.
        assert!(CommandPalette::score("Open File", "oz").is_none());
    }

    #[test]
    fn matching_is_case_insensitive() {
        assert_eq!(
            CommandPalette::score("Open File", "open"),
            CommandPalette::score("Open File", "OPEN")
        );
        let mut palette = sample();
        palette.set_query("aMM");
        assert_eq!(labels(&palette), vec!["Gamma"]);
    }

    #[test]
    fn ranking_puts_prefix_before_word_prefix_before_subsequence() {
        let prefix = CommandPalette::score("Open File", "open").unwrap();
        let word = CommandPalette::score("File Open", "open").unwrap();
        let sub = CommandPalette::score("Reopen File", "open").unwrap();
        assert!(prefix > word, "{prefix} should beat {word}");
        assert!(word > sub, "{word} should beat {sub}");
    }

    #[test]
    fn visible_orders_prefix_before_subsequence() {
        let mut palette = CommandPalette::new();
        palette.set_commands(vec![
            command("r", "Reopen File"),
            command("o", "Open File"),
        ]);
        palette.set_query("open");
        assert_eq!(labels(&palette), vec!["Open File", "Reopen File"]);
    }

    #[test]
    fn empty_query_lists_everything_in_recency_order() {
        let mut palette = sample();
        palette.record_use("b");
        palette.record_use("c");
        assert_eq!(labels(&palette), vec!["Gamma", "Beta", "Alpha"]);
    }

    #[test]
    fn record_use_moves_command_to_front() {
        let mut palette = sample();
        palette.record_use("a");
        palette.record_use("b");
        palette.record_use("a");
        assert_eq!(labels(&palette), vec!["Alpha", "Beta", "Gamma"]);
    }

    #[test]
    fn set_commands_keeps_recency_for_surviving_ids() {
        let mut palette = sample();
        palette.record_use("b");
        palette.record_use("c");
        palette.set_commands(vec![
            command("c", "Gamma"),
            command("a", "Alpha"),
            command("b", "Beta"),
        ]);
        assert_eq!(labels(&palette), vec!["Gamma", "Beta", "Alpha"]);

        // Dropping the used commands also drops their recency.
        palette.set_commands(vec![command("a", "Alpha")]);
        assert_eq!(labels(&palette), vec!["Alpha"]);
    }

    #[test]
    fn step_wraps_in_both_directions() {
        let mut palette = sample();
        assert_eq!(palette.selected().unwrap().label, "Alpha");
        palette.step(1);
        assert_eq!(palette.selected().unwrap().label, "Beta");
        palette.step(1);
        assert_eq!(palette.selected().unwrap().label, "Gamma");
        palette.step(1);
        assert_eq!(palette.selected().unwrap().label, "Alpha");
        palette.step(-1);
        assert_eq!(palette.selected().unwrap().label, "Gamma");
    }

    #[test]
    fn step_handles_deltas_larger_than_the_list() {
        let mut palette = sample();
        palette.step(5);
        assert_eq!(palette.selected().unwrap().label, "Gamma");
        palette.step(-5);
        assert_eq!(palette.selected().unwrap().label, "Alpha");
    }

    #[test]
    fn selection_follows_the_filtered_list() {
        let mut palette = sample();
        palette.set_query("ga");
        assert_eq!(labels(&palette), vec!["Gamma"]);
        assert_eq!(palette.selected().unwrap().label, "Gamma");
        // Single visible entry: stepping stays on it.
        palette.step(3);
        assert_eq!(palette.selected().unwrap().label, "Gamma");
    }

    #[test]
    fn set_query_resets_selection_to_first_visible() {
        let mut palette = sample();
        palette.set_query("a");
        palette.step(1);
        assert_eq!(palette.selected().unwrap().label, "Beta");
        palette.set_query("a");
        assert_eq!(palette.selected().unwrap().label, "Alpha");
        assert_eq!(palette.query(), "a");
    }

    #[test]
    fn highlight_indices_marks_matched_chars() {
        assert_eq!(
            CommandPalette::highlight_indices("Open File", "of"),
            vec![0, 5]
        );
        assert_eq!(
            CommandPalette::highlight_indices("Open File", "file"),
            vec![5, 6, 7, 8]
        );
    }

    #[test]
    fn highlight_indices_handles_unicode() {
        // C a f é ␠ Ü b e r -> C=0, Ü=5
        assert_eq!(
            CommandPalette::highlight_indices("Café Über", "cü"),
            vec![0, 5]
        );
        // Δ e l t a ␠ Σ i g m a -> Δ=0, Σ=6
        assert_eq!(
            CommandPalette::highlight_indices("Δelta Σigma", "δσ"),
            vec![0, 6]
        );
        // An expansion ('İ' -> 'i' + combining dot) still maps to one index.
        assert_eq!(
            CommandPalette::highlight_indices("İstanbul", "i̇"),
            vec![0]
        );
    }

    #[test]
    fn highlight_indices_empty_without_a_match() {
        assert_eq!(
            CommandPalette::highlight_indices("Open File", "zz"),
            Vec::<usize>::new()
        );
        assert_eq!(
            CommandPalette::highlight_indices("Open File", ""),
            Vec::<usize>::new()
        );
    }

    #[test]
    fn empty_query_shows_all_commands() {
        let palette = sample();
        assert_eq!(palette.visible().len(), 3);
        assert_eq!(palette.query(), "");
    }

    #[test]
    fn empty_palette_has_nothing_visible_or_selected() {
        let mut palette = CommandPalette::new();
        assert!(palette.visible().is_empty());
        assert!(palette.selected().is_none());
        palette.step(1);
        assert!(palette.selected().is_none());
        palette.set_query("anything");
        assert!(palette.visible().is_empty());
        assert!(palette.selected().is_none());
    }

    #[test]
    fn no_match_filters_everything_out() {
        let mut palette = sample();
        palette.set_query("zzz");
        assert!(palette.visible().is_empty());
        assert!(palette.selected().is_none());
        // Stepping an empty list must not panic or select anything.
        palette.step(-1);
        assert!(palette.selected().is_none());
    }
}
