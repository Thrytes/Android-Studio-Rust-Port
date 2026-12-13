//! Change impact: what a symbol change can reach, and the evidence for it.
//!
//! Static, whole-word text matching over the project's source files - not a
//! compiler. Every dependent is reported with the file, line and the reason it
//! matched, so an uncertain link is visible instead of being folded into a
//! count. Modules come from Gradle files and probable tests from test paths and
//! names; when nothing concrete is found the confidence drops and callers are
//! expected to fall back to broader testing.

/// One place that mentions the symbol.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reference {
    pub path: String,
    /// 1-based line of the first mention.
    pub line: usize,
    /// Why the file is considered affected: `declaration`, `reference`,
    /// `test` or `same file`.
    pub kind: &'static str,
    /// Trimmed source line, for the preview.
    pub text: String,
}

/// How much the result can be trusted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Confidence {
    Low,
    Medium,
    High,
}

impl Confidence {
    pub fn label(self) -> &'static str {
        match self {
            Confidence::High => "high",
            Confidence::Medium => "medium",
            Confidence::Low => "low",
        }
    }
}

/// Result of one change-impact query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Impact {
    pub symbol: String,
    pub references: Vec<Reference>,
    /// Modules (directory names) containing at least one dependent.
    pub modules: Vec<String>,
    /// Test files that reference the symbol or are named after it.
    pub tests: Vec<String>,
    pub confidence: Confidence,
}

impl Impact {
    /// One-line summary for the dialog header and the CLI.
    pub fn summary(&self) -> String {
        if self.references.is_empty() {
            return format!(
                "{}: no dependents found ({})",
                self.symbol,
                self.confidence.label()
            );
        }
        format!(
            "{}: {} dependent(s) in {} module(s), {} probable test(s) ({})",
            self.symbol,
            self.references.len(),
            self.modules.len(),
            self.tests.len(),
            self.confidence.label()
        )
    }
}

fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

fn file_stem(path: &str) -> &str {
    let name = file_name(path);
    match name.rsplit_once('.') {
        Some((stem, _)) => stem,
        None => name,
    }
}

/// Whether `path` is a test source (by directory or file name).
fn is_test_path(path: &str) -> bool {
    let lower = path.to_lowercase().replace('\\', "/");
    lower.contains("/src/test/")
        || lower.contains("/src/androidtest/")
        || lower.contains("/test/")
        || file_stem(path).ends_with("Test")
        || file_stem(path).ends_with("Tests")
}

/// Is `needle` a whole word at `index` in `chars`?
fn whole_word_at(chars: &[char], index: usize, len: usize) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let before_ok = index == 0 || !word(chars[index - 1]);
    let after = index + len;
    let after_ok = after >= chars.len() || !word(chars[after]);
    before_ok && after_ok
}

/// First whole-word occurrence of `symbol` in `line`, as a char index.
fn find_word(line: &str, symbol: &str) -> Option<usize> {
    if symbol.is_empty() {
        return None;
    }
    let chars: Vec<char> = line.chars().collect();
    let needle: Vec<char> = symbol.chars().collect();
    if needle.len() > chars.len() {
        return None;
    }
    for start in 0..=chars.len() - needle.len() {
        if chars[start..start + needle.len()] == needle[..] && whole_word_at(&chars, start, needle.len())
        {
            return Some(start);
        }
    }
    None
}

/// Whether a line declares the symbol rather than using it.
fn is_declaration(line: &str, symbol: &str) -> bool {
    let trimmed = line.trim_start();
    for keyword in ["class ", "interface ", "object ", "enum ", "record ", "fun ", "val ", "var "] {
        if let Some(rest) = trimmed.strip_prefix(keyword) {
            // Generics may sit between `fun` and the name: `fun <T> name`.
            let rest = rest.trim_start();
            let rest = match rest.strip_prefix('<') {
                Some(after) => match after.find('>') {
                    Some(end) => after[end + 1..].trim_start(),
                    None => rest,
                },
                None => rest,
            };
            if rest.starts_with(symbol)
                && rest[symbol.len()..]
                    .chars()
                    .next()
                    .map(|c| !(c.is_alphanumeric() || c == '_'))
                    .unwrap_or(true)
            {
                return true;
            }
        }
        // Java/C++ style: `public void name(`, or a type keyword anywhere.
        if let Some(position) = trimmed.find(keyword) {
            let rest = trimmed[position + keyword.len()..].trim_start();
            if rest.starts_with(symbol) {
                return true;
            }
        }
    }
    // A method declaration with a return type: `public int name(`.
    trimmed
        .split_once(symbol)
        .map(|(before, after)| {
            !before.trim().is_empty()
                && !before.contains('=')
                && before.ends_with(|c: char| c.is_whitespace() || c == '>')
                && after.starts_with('(')
        })
        .unwrap_or(false)
}

/// Directory of the nearest Gradle module above `path`, from `module_dirs`.
fn module_for(path: &str, module_dirs: &[(String, String)]) -> Option<String> {
    let normalized = path.replace('\\', "/");
    module_dirs
        .iter()
        .filter(|(dir, _)| normalized.starts_with(dir.as_str()))
        .max_by_key(|(dir, _)| dir.len())
        .map(|(_, name)| name.clone())
}

/// Analyse what a change to `symbol` can reach.
///
/// `origin` is the file the query started from; its own mentions are labelled
/// `same file` instead of `reference`.
pub fn analyze(files: &[(String, &str)], symbol: &str, origin: Option<&str>) -> Impact {
    let symbol = symbol.trim();
    let mut references: Vec<Reference> = Vec::new();
    let mut module_dirs: Vec<(String, String)> = Vec::new();

    for (path, _) in files {
        let name = file_name(path);
        if name == "build.gradle" || name == "build.gradle.kts" {
            let dir = path
                .replace('\\', "/")
                .trim_end_matches('/')
                .rsplit_once('/')
                .map(|(dir, _)| dir.to_string())
                .unwrap_or_default();
            let module = dir.rsplit('/').next().unwrap_or("app").to_string();
            module_dirs.push((format!("{dir}/"), module));
        }
    }

    for (path, text) in files {
        for (index, line) in text.lines().enumerate() {
            if find_word(line, symbol).is_none() {
                continue;
            }
            let kind = if origin.map(|o| o == path).unwrap_or(false) {
                "same file"
            } else if is_test_path(path) {
                "test"
            } else if is_declaration(line, symbol) {
                "declaration"
            } else {
                "reference"
            };
            references.push(Reference {
                path: path.clone(),
                line: index + 1,
                kind,
                text: line.trim().chars().take(160).collect(),
            });
        }
    }
    references.sort_by(|a, b| (&a.path, a.line).cmp(&(&b.path, b.line)));
    references.dedup_by(|a, b| a.path == b.path && a.line == b.line);

    let mut modules: Vec<String> = Vec::new();
    for reference in &references {
        if let Some(module) = module_for(&reference.path, &module_dirs) {
            if !modules.contains(&module) {
                modules.push(module);
            }
        }
    }
    modules.sort();

    let mut tests: Vec<String> = references
        .iter()
        .filter(|reference| reference.kind == "test")
        .map(|reference| reference.path.clone())
        .collect();
    // A test named after the symbol is probable even without a mention yet.
    for (path, _) in files {
        if is_test_path(path) && file_stem(path).contains(symbol) {
            tests.push(path.clone());
        }
    }
    tests.sort();
    tests.dedup();

    let concrete = references
        .iter()
        .any(|reference| reference.kind == "reference" || reference.kind == "same file");
    let has_test = !tests.is_empty();
    let confidence = if concrete && !references.is_empty() {
        if has_test {
            Confidence::High
        } else {
            Confidence::Medium
        }
    } else if !references.is_empty() {
        Confidence::Medium
    } else if has_test {
        Confidence::Low
    } else {
        Confidence::Low
    };

    Impact {
        symbol: symbol.to_string(),
        references,
        modules,
        tests,
        confidence,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> Vec<(String, &'static str)> {
        vec![
            (
                "app/build.gradle.kts".to_string(),
                "dependencies { }\n",
            ),
            (
                "app/src/main/java/dev/rstudio/model/User.kt".to_string(),
                "class User(val name: String)\n",
            ),
            (
                "app/src/main/java/dev/rstudio/ui/Profile.kt".to_string(),
                "fun show(user: User) {\n    println(User::class)\n}\n",
            ),
            (
                "app/src/test/java/dev/rstudio/UserTest.kt".to_string(),
                "class UserTest {\n    fun renders() { User(\"a\") }\n}\n",
            ),
            (
                "lib/build.gradle.kts".to_string(),
                "plugins { }\n",
            ),
            (
                "lib/src/main/java/dev/rstudio/Stale.kt".to_string(),
                "class Stale\n",
            ),
        ]
    }

    #[test]
    fn finds_references_and_labels_the_kinds() {
        let impact = analyze(&project(), "User", Some("app/src/main/java/dev/rstudio/model/User.kt"));
        let kinds: Vec<(&str, &str)> = impact
            .references
            .iter()
            .map(|reference| (reference.path.as_str(), reference.kind))
            .collect();
        assert!(kinds.contains(&("app/src/main/java/dev/rstudio/model/User.kt", "same file")));
        assert!(kinds.contains(&("app/src/main/java/dev/rstudio/ui/Profile.kt", "reference")));
        assert!(kinds.contains(&("app/src/test/java/dev/rstudio/UserTest.kt", "test")));
        // A file that never mentions the symbol stays out.
        assert!(impact
            .references
            .iter()
            .all(|reference| !reference.path.contains("Stale")));
    }

    #[test]
    fn reports_modules_and_probable_tests() {
        let impact = analyze(&project(), "User", None);
        assert_eq!(impact.modules, vec!["app".to_string()]);
        assert!(impact
            .tests
            .iter()
            .any(|path| path.ends_with("UserTest.kt")));
        assert_eq!(impact.confidence, Confidence::High);
        assert!(impact.summary().contains("dependent(s)"));
    }

    #[test]
    fn whole_words_only() {
        let files = vec![(
            "A.kt".to_string(),
            "val username = 1\nval user = 2\nval User = 3\n",
        )];
        let impact = analyze(&files, "User", None);
        assert_eq!(impact.references.len(), 1);
        assert_eq!(impact.references[0].line, 3);
    }

    #[test]
    fn declarations_are_distinguished_from_uses() {
        let files = vec![(
            "A.kt".to_string(),
            "class Widget {\n    fun build() = Widget()\n}\n",
        )];
        let impact = analyze(&files, "Widget", None);
        assert_eq!(impact.references[0].kind, "declaration");
        assert_eq!(impact.references[1].kind, "reference");
    }

    #[test]
    fn unknown_symbol_is_low_confidence_and_empty() {
        let impact = analyze(&project(), "NoSuchThing", None);
        assert!(impact.references.is_empty());
        assert!(impact.modules.is_empty());
        assert!(impact.tests.is_empty());
        assert_eq!(impact.confidence, Confidence::Low);
        assert!(impact.summary().contains("no dependents"));
    }

    #[test]
    fn empty_symbol_matches_nothing() {
        let impact = analyze(&project(), "", None);
        assert!(impact.references.is_empty());
    }
}
