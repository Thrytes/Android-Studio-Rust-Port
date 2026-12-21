//! Indexed symbol navigation across a project.
//!
//! The editor's "Go to Symbol" popup must answer while the user types, so the
//! project is scanned once into a flat list of [`Entry`] values and each query
//! is a filter over that list instead of a rescan of every file. `update` and
//! `remove` keep the list in sync with the files that actually changed.
//!
//! The scanner is deliberately not a compiler front end: it is a line scanner
//! for the declaration shapes Kotlin, Java and Groovy developers navigate to
//! (`class`, `interface`, `enum`, `object`, `record`, `fun`, `val`, `var`).
//! Comments and string literal bodies are blanked out first, so a `class`
//! inside a comment or a `"fun fake("` string never becomes a symbol.

/// One declaration found in a project file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Declared name, e.g. `MainActivity`.
    pub name: String,
    /// Short kind tag: `class`, `interface`, `enum`, `object`, `record`,
    /// `fun`, `val` or `var`.
    pub suffix: String,
    /// File the declaration lives in, exactly as passed to `build`/`update`.
    pub path: String,
    /// 1-based line in the file.
    pub line: usize,
}

/// All declarations of a project, queryable by name.
pub struct ProjectIndex {
    entries: Vec<Entry>,
}

impl ProjectIndex {
    /// Scan every `(path, text)` pair into a fresh index.
    pub fn build(files: &[(String, &str)]) -> Self {
        // Scan each file once, then sort once: sorting after every file made
        // the build cost grow with files squared (each `update` re-sorted all
        // entries collected so far).
        let mut entries: Vec<Entry> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for (path, text) in files {
            // A repeated path replaces its earlier scan, exactly like `update`.
            if !seen.insert(path.as_str()) {
                entries.retain(|entry| entry.path != path.as_str());
            }
            entries.extend(scan(path, text));
        }
        entries.sort_by(|a, b| {
            a.path
                .cmp(&b.path)
                .then_with(|| a.line.cmp(&b.line))
                .then_with(|| a.name.cmp(&b.name))
        });
        Self { entries }
    }

    /// Replace the entries of `path` with a fresh scan of `text`.
    ///
    /// Only the edited file is rescanned; every other file keeps its entries,
    /// which is what makes this cheap enough to run on each save.
    pub fn update(&mut self, path: &str, text: &str) {
        self.entries.retain(|entry| entry.path != path);
        self.entries.extend(scan(path, text));
        // Keep storage order stable so equal queries always return equal lists.
        self.entries.sort_by(|a, b| {
            a.path
                .cmp(&b.path)
                .then_with(|| a.line.cmp(&b.line))
                .then_with(|| a.name.cmp(&b.name))
        });
    }

    /// Drop every entry that belongs to `path`.
    pub fn remove(&mut self, path: &str) {
        self.entries.retain(|entry| entry.path != path);
    }

    /// Case-insensitive substring search over names (and paths as a fallback).
    ///
    /// Results are grouped by how well the name matches: exact name, name
    /// prefix, name substring, then entries whose path matches instead. Within
    /// a group they are ordered by name, path and line so the popup does not
    /// jump around between identical queries.
    pub fn query(&self, name: &str) -> Vec<&Entry> {
        let needle = name.to_lowercase();
        let mut hits: Vec<(u8, String, &Entry)> = self
            .entries
            .iter()
            .filter_map(|entry| {
                rank(entry, &needle).map(|rank| (rank, entry.name.to_lowercase(), entry))
            })
            .collect();
        hits.sort_by(|(rank_a, lower_a, a), (rank_b, lower_b, b)| {
            rank_a
                .cmp(rank_b)
                .then_with(|| lower_a.cmp(lower_b))
                .then_with(|| a.name.cmp(&b.name))
                .then_with(|| a.path.cmp(&b.path))
                .then_with(|| a.line.cmp(&b.line))
        });
        hits.into_iter().map(|(_, _, entry)| entry).collect()
    }

    /// Number of indexed declarations.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the index holds no declarations.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Match tier of `entry` for an already lowercased `needle`.
///
/// Lower is better: `0` exact name, `1` name prefix, `2` name substring,
/// `3` path substring. `None` means the entry does not match at all.
fn rank(entry: &Entry, needle: &str) -> Option<u8> {
    if needle.is_empty() {
        // An empty query keeps everything; treat it as a plain name match so
        // the caller can show the whole index while the user types.
        return Some(2);
    }
    let name = entry.name.to_lowercase();
    if name == needle {
        Some(0)
    } else if name.starts_with(needle) {
        Some(1)
    } else if name.contains(needle) {
        Some(2)
    } else if entry.path.to_lowercase().contains(needle) {
        Some(3)
    } else {
        None
    }
}

/// What survives across lines while blanking comments and strings.
#[derive(Default)]
struct ScanState {
    block_comment: bool,
    triple_string: bool,
}

/// Scan `text` for declarations, tagging them with `path`.
fn scan(path: &str, text: &str) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut state = ScanState::default();
    for (index, raw) in text.lines().enumerate() {
        let code = code_only(raw, &mut state);
        out.extend(declarations_on(path, &code, index + 1));
    }
    out
}

/// Blank out comments and string/char literal bodies, keeping code intact.
///
/// Block comments and Kotlin triple-quoted strings continue across lines, so
/// the caller carries the state from one line to the next. Blanked characters
/// become spaces, which keeps word boundaries where they were.
fn code_only(line: &str, state: &mut ScanState) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    while i < chars.len() {
        if state.block_comment {
            if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                state.block_comment = false;
                out.push_str("  ");
                i += 2;
            } else {
                out.push(' ');
                i += 1;
            }
            continue;
        }
        if state.triple_string {
            if chars[i] == '"' && chars.get(i + 1) == Some(&'"') && chars.get(i + 2) == Some(&'"') {
                state.triple_string = false;
                out.push_str("   ");
                i += 3;
            } else {
                out.push(' ');
                i += 1;
            }
            continue;
        }
        match chars[i] {
            '/' if chars.get(i + 1) == Some(&'/') => {
                // Line comment: the rest of the line is not code.
                out.extend(std::iter::repeat_n(' ', chars.len() - i));
                i = chars.len();
            }
            '/' if chars.get(i + 1) == Some(&'*') => {
                state.block_comment = true;
                out.push_str("  ");
                i += 2;
            }
            '"' if chars.get(i + 1) == Some(&'"') && chars.get(i + 2) == Some(&'"') => {
                state.triple_string = true;
                out.push_str("   ");
                i += 3;
            }
            '"' => {
                // Regular string literal: skip to the closing quote, honoring
                // backslash escapes so `"a\"b"` ends where it should.
                out.push(' ');
                i += 1;
                while i < chars.len() {
                    if chars[i] == '\\' && i + 1 < chars.len() {
                        out.push_str("  ");
                        i += 2;
                    } else if chars[i] == '"' {
                        out.push(' ');
                        i += 1;
                        break;
                    } else {
                        out.push(' ');
                        i += 1;
                    }
                }
            }
            '\'' => {
                // Char literal, same escape rules as strings.
                out.push(' ');
                i += 1;
                while i < chars.len() {
                    if chars[i] == '\\' && i + 1 < chars.len() {
                        out.push_str("  ");
                        i += 2;
                    } else if chars[i] == '\'' {
                        out.push(' ');
                        i += 1;
                        break;
                    } else {
                        out.push(' ');
                        i += 1;
                    }
                }
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

/// Words that can introduce a named type declaration.
const TYPE_KEYWORDS: &[&str] = &["class", "interface", "enum", "object", "record"];

fn is_type_keyword(word: &str) -> bool {
    TYPE_KEYWORDS.contains(&word)
}

/// Identifier-like words of `code` with their byte ranges.
fn words(code: &str) -> Vec<(&str, usize, usize)> {
    let bytes = code.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            out.push((&code[start..i], start, i));
        } else {
            i += 1;
        }
    }
    out
}

/// Declarations on one already comment/string-blanked line.
fn declarations_on(path: &str, code: &str, line: usize) -> Vec<Entry> {
    let words = words(code);
    let mut out = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let (word, _, end) = words[i];
        if is_type_keyword(word) {
            // `enum class Foo`, `annotation class Foo`: the name follows the
            // last type keyword, so skip the run before reading it.
            let mut j = i + 1;
            while j < words.len() && is_type_keyword(words[j].0) {
                j += 1;
            }
            if let Some(&(name, start, _)) = words.get(j) {
                // `object : Foo`, `Foo::class.java`: the keyword is followed by
                // punctuation, so there is no declared name here.
                let gap = code[words[j - 1].2..start].trim_start();
                let anonymous = matches!(
                    gap.chars().next(),
                    Some(':') | Some('{') | Some('(') | Some('=') | Some('.')
                );
                if !anonymous {
                    if let Some(name) = clean_name(name) {
                        out.push(Entry {
                            name,
                            suffix: word.to_string(),
                            path: path.to_string(),
                            line,
                        });
                    }
                }
            }
            i = j;
            continue;
        }
        match word {
            "fun" => {
                if let Some(name) = name_after_fun(&code[end..]) {
                    out.push(Entry {
                        name,
                        suffix: "fun".to_string(),
                        path: path.to_string(),
                        line,
                    });
                }
            }
            "val" | "var" => {
                if let Some(name) = name_after_val(&code[end..]) {
                    out.push(Entry {
                        name,
                        suffix: word.to_string(),
                        path: path.to_string(),
                        line,
                    });
                }
            }
            _ => {}
        }
        i += 1;
    }
    out
}

/// Name declared by a `fun` whose keyword ends at the start of `rest`.
fn name_after_fun(rest: &str) -> Option<String> {
    let mut text = rest.trim_start();
    if let Some(generics) = text.strip_prefix('<') {
        // Skip `fun <T> ...`: generic parameters may nest (`List<Map<K, V>>`).
        let mut depth = 1usize;
        let mut end = None;
        for (index, ch) in generics.char_indices() {
            match ch {
                '<' => depth += 1,
                '>' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(index + 1);
                        break;
                    }
                }
                _ => {}
            }
        }
        text = generics.get(end?..)?.trim_start();
    }
    // Stop at the parameter list, a return type or a type parameter list.
    let head = text
        .split(|c: char| c == '(' || c == ':' || c == '<' || c == '=' || c.is_whitespace())
        .next()?;
    // Extension functions declare the last segment: `fun String.foo()` -> foo.
    let last = head.rsplit('.').next()?;
    let name = clean_name(last)?;
    // `fun interface Foo` is an interface declaration, not a function.
    if is_type_keyword(&name) {
        return None;
    }
    Some(name)
}

/// Name declared by a `val`/`var` whose keyword ends at the start of `rest`.
fn name_after_val(rest: &str) -> Option<String> {
    let text = rest.trim_start();
    // `val (a, b) = pair` destructures into several names; there is no single
    // symbol to navigate to.
    if text.starts_with('(') {
        return None;
    }
    // Backtick names may contain spaces: ``val `my name` = 1``.
    if let Some(after) = text.strip_prefix('`') {
        let end = after.find('`')?;
        return Some(after[..end].to_string());
    }
    let head = text
        .split(|c: char| c.is_whitespace() || matches!(c, ':' | '=' | '(' | ')' | ',' | ';' | '{'))
        .next()?;
    // Extension property: `val String.size` -> size.
    let last = head.rsplit('.').next()?;
    clean_name(last)
}

/// Validate a candidate identifier, stripping Kotlin backticks.
fn clean_name(raw: &str) -> Option<String> {
    let name = raw.trim().trim_matches('`').trim();
    let first = name.chars().next()?;
    if !(first.is_alphabetic() || first == '_') {
        return None;
    }
    Some(name.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> Vec<(String, &'static str)> {
        vec![
            (
                "src/Main.kt".to_string(),
                "package app\n\nclass MainActivity {\n    fun onCreate() {}\n}\n\nval count = 1\n",
            ),
            (
                "src/Util.kt".to_string(),
                "object Util {\n    fun helper(): Int = 1\n}\n",
            ),
        ]
    }

    #[test]
    fn builds_from_two_files() {
        let index = ProjectIndex::build(&project());
        // MainActivity, onCreate, count, Util, helper.
        assert_eq!(index.len(), 5);
        assert_eq!(index.query("MainActivity").len(), 1);
        assert_eq!(index.query("helper").len(), 1);
    }

    #[test]
    fn query_ranks_exact_then_prefix_then_substring_then_path() {
        let files = vec![
            (
                "src/Widget.kt".to_string(),
                "class Main\nclass MainActivity\nclass OtherMain\n",
            ),
            ("src/main/Widget.kt".to_string(), "class Widget\n"),
        ];
        let index = ProjectIndex::build(&files);
        let names: Vec<&str> = index
            .query("main")
            .iter()
            .map(|entry| entry.name.as_str())
            .collect();
        assert_eq!(names, vec!["Main", "MainActivity", "OtherMain", "Widget"]);
    }

    #[test]
    fn update_replaces_entries_for_a_path() {
        let mut index = ProjectIndex::build(&[("A.kt".to_string(), "class Alpha\n")]);
        assert_eq!(index.query("Alpha").len(), 1);

        index.update("A.kt", "class Beta\nfun gamma() {}\n");
        assert!(index.query("Alpha").is_empty());
        assert_eq!(index.query("Beta").len(), 1);
        assert_eq!(index.query("gamma").len(), 1);
        assert_eq!(index.len(), 2);
    }

    #[test]
    fn remove_drops_a_file() {
        let mut index = ProjectIndex::build(&project());
        index.remove("src/Util.kt");
        assert!(index.query("helper").is_empty());
        assert!(index.query("Util").is_empty());
        assert_eq!(index.len(), 3);
    }

    #[test]
    fn query_is_case_insensitive() {
        let index = ProjectIndex::build(&project());
        assert_eq!(index.query("MAINACT").len(), 1);
        assert_eq!(index.query("mainact").len(), 1);
        assert_eq!(index.query("MainAct").len(), 1);
    }

    #[test]
    fn no_match_returns_empty() {
        let index = ProjectIndex::build(&project());
        assert!(index.query("doesNotExist").is_empty());
    }

    #[test]
    fn comments_and_strings_are_not_symbols() {
        let files = vec![(
            "X.kt".to_string(),
            "// class Fake\n/* fun alsoFake() */\nval text = \"class FromString\"\nclass Real\n",
        )];
        let index = ProjectIndex::build(&files);
        assert!(index.query("Fake").is_empty());
        assert!(index.query("FromString").is_empty());
        let real = index.query("Real");
        assert_eq!(real.len(), 1);
        assert_eq!(real[0].line, 4);
        assert_eq!(real[0].suffix, "class");
        assert_eq!(real[0].path, "X.kt");
    }

    #[test]
    fn resolves_the_last_of_two_thousand_five_classes() {
        let files: Vec<(String, String)> = (0..2005)
            .map(|number| {
                (
                    format!("module{}/src/Item{number}.kt", number % 7),
                    format!("package p\n\nclass Item{number}\n"),
                )
            })
            .collect();
        let borrowed: Vec<(String, &str)> = files
            .iter()
            .map(|(path, text)| (path.clone(), text.as_str()))
            .collect();
        let index = ProjectIndex::build(&borrowed);
        assert_eq!(index.len(), 2005, "no class may be dropped");
        let hits = index.query("Item2004");
        assert_eq!(hits.len(), 1, "the last class must be findable");
        assert_eq!(hits[0].name, "Item2004");
        assert!(hits[0].path.ends_with("Item2004.kt"));
    }

    #[test]
    fn a_large_file_is_scanned_to_its_end() {
        // Well past half a megabyte of comments, then the only declaration.
        let mut text = String::from("package big\n\n");
        while text.len() < 1024 * 1024 {
            text.push_str("// padding padding padding padding padding\n");
        }
        text.push_str("class LateInLargeFile\n");
        let files = vec![("Big.kt".to_string(), text.as_str())];
        let index = ProjectIndex::build(&files);
        assert_eq!(index.query("LateInLargeFile").len(), 1);
    }
}
