//! Ignore-rule helpers behind the "Add to ignore rules" action.
//!
//! A selected path has to become one `.gitignore` line, that line has to stay
//! unique, and the user gets a one-line report of what was added. The IDE hands
//! us Windows paths while ignore files always use `/`, so every entry point
//! normalizes separators first and the rest of the module works on plain
//! slash-separated segments.

/// Directory names that hold generated build output.
///
/// Ignoring one of these covers every file inside it, which is why a build
/// path is clipped to the directory itself instead of listing the file.
const BUILD_DIRS: [&str; 4] = ["build", ".gradle", ".idea", "node_modules"];

/// Classify a selected path so the caller knows which pattern shape to write.
///
/// The answer is a heuristic on the name alone: we get a path string, not a
/// filesystem entry, so a name without an extension is treated as a directory.
/// A build component wins over everything else because ignoring the directory
/// already covers the keystore or file inside it.
pub fn detect_kind(path: &str) -> &'static str {
    let segments = segments(path);
    if build_segment(&segments).is_some() {
        return "build";
    }

    match segments.last() {
        Some(name) => match extension(name) {
            Some("jks") | Some("keystore") => "keystore",
            Some(_) => "file",
            None => "directory",
        },
        // An empty path has no name to inspect; "directory" is the shape that
        // yields a trailing-slash pattern instead of a bogus file rule.
        None => "directory",
    }
}

/// Anchored ignore pattern for `path`.
///
/// The leading `/` pins the rule to the repository root so it cannot leak into
/// nested modules, and a trailing `/` marks directories (including a build
/// directory, which is clipped to itself so the rule survives file churn
/// inside it).
pub fn pattern_for(path: &str) -> String {
    let segments = segments(path);
    let kind = detect_kind(path);
    let kept: &[String] = match build_segment(&segments) {
        Some(index) if kind == "build" => &segments[..=index],
        _ => &segments,
    };
    if kept.is_empty() {
        return String::from("/");
    }

    let mut pattern = String::from("/");
    pattern.push_str(&kept.join("/"));
    if kind == "directory" || kind == "build" {
        pattern.push('/');
    }
    pattern
}

/// Rule lines already present in a `.gitignore`, in file order.
///
/// Blank lines and `#` comments are skipped so callers only compare real
/// rules; `!` negation lines count as rules and keep their order.
pub fn existing_patterns(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_owned)
        .collect()
}

/// Add `pattern` as one new rule unless it is already present.
///
/// The file is returned untouched on a duplicate so saving is idempotent. A
/// file saved without a final newline gets one first, otherwise the new rule
/// would merge into the last existing line.
pub fn append(gitignore: &str, pattern: &str) -> String {
    let pattern = pattern.trim();
    if pattern.is_empty()
        || existing_patterns(gitignore)
            .iter()
            .any(|rule| rule.as_str() == pattern)
    {
        return gitignore.to_owned();
    }

    let mut out = gitignore.to_owned();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(pattern);
    out.push('\n');
    out
}

/// Drop every line equal to `pattern`, leaving the rest byte for byte.
///
/// Chunks are kept with their own line ending, so CRLF files stay CRLF and a
/// missing final newline stays missing unless the removed rule was the last
/// line.
pub fn remove(gitignore: &str, pattern: &str) -> String {
    let pattern = pattern.trim();
    if pattern.is_empty() {
        return gitignore.to_owned();
    }

    let mut out = String::new();
    for chunk in gitignore.split_inclusive('\n') {
        if chunk.trim() == pattern {
            continue;
        }
        out.push_str(chunk);
    }
    out
}

/// Test one ignore-style pattern against a repository-relative path.
///
/// A leading `/` anchors the match at the root; without it the rule may start
/// at any depth, the way git treats bare names. A trailing `/` matches the
/// directory itself and everything below it. `*` stays inside one segment,
/// `**` spans whole segments, and `?` matches one character.
pub fn matches(pattern: &str, path: &str) -> bool {
    let trimmed = pattern.trim();
    if trimmed.is_empty() {
        return false;
    }

    let dir_only = trimmed.ends_with('/');
    let trimmed = trimmed.trim_end_matches('/');
    let anchored = trimmed.starts_with('/');
    let trimmed = trimmed.trim_start_matches('/');
    if trimmed.is_empty() {
        return false;
    }

    let pattern_segments: Vec<&str> = trimmed
        .split(|c| c == '/' || c == '\\')
        .filter(|segment| !segment.is_empty())
        .collect();
    let path_segments: Vec<&str> = path
        .split(|c| c == '/' || c == '\\')
        .filter(|segment| !segment.is_empty() && *segment != ".")
        .collect();
    if pattern_segments.is_empty() || path_segments.is_empty() {
        return false;
    }

    let starts = if anchored {
        0..1
    } else {
        0..path_segments.len()
    };
    starts
        .into_iter()
        .any(|start| match_from(&pattern_segments, &path_segments[start..], dir_only))
}

/// Match pattern segments against the start of `path`.
///
/// Returns as soon as the pattern is exhausted; the caller accepts leftover
/// path segments only for a directory rule, otherwise the whole path must be
/// consumed.
fn match_from(pattern: &[&str], path: &[&str], dir_only: bool) -> bool {
    match pattern.first() {
        None => dir_only || path.is_empty(),
        Some(segment) if *segment == "**" => {
            // `**` spans zero or more whole segments, so try both meanings:
            // drop the globstar, or eat one path segment and keep it.
            if match_from(&pattern[1..], path, dir_only) {
                return true;
            }
            !path.is_empty() && match_from(pattern, &path[1..], dir_only)
        }
        Some(segment) => match path.first() {
            Some(name) => {
                glob_segment(segment, name) && match_from(&pattern[1..], &path[1..], dir_only)
            }
            None => false,
        },
    }
}

/// Glob one path segment: `*` any run, `?` one character, everything else
/// literal.
fn glob_segment(pattern: &str, name: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let name: Vec<char> = name.chars().collect();
    let (mut p, mut n) = (0, 0);
    // Last `*` seen and the name index it currently matches, so a failed
    // literal backtracks to the star instead of recursing.
    let mut star: Option<usize> = None;
    let mut star_match = 0;

    while n < name.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == name[n]) {
            p += 1;
            n += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some(p);
            star_match = n;
            p += 1;
        } else if let Some(star_p) = star {
            p = star_p + 1;
            star_match += 1;
            n = star_match;
        } else {
            return false;
        }
    }

    // Trailing stars match the empty rest.
    while p < pattern.len() && pattern[p] == '*' {
        p += 1;
    }
    p == pattern.len()
}

/// One-line report for the notification after rules are added.
pub fn summary(rules: &[String]) -> String {
    let build = rules.iter().filter(|rule| is_build_rule(rule)).count();
    let noun = if build == 1 { "rule" } else { "rules" };
    format!("{} ignore rule(s), {} build {}", rules.len(), build, noun)
}

/// What adding one selected path to a `.gitignore` would do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    /// The rule line this path produces.
    pub pattern: String,
    /// `detect_kind` of the path, for the window label.
    pub kind: &'static str,
    /// An existing rule that already covers the path, if any.
    pub covered_by: Option<String>,
    /// The `.gitignore` after the rule is added (unchanged on a no-op).
    pub updated: String,
}

impl Plan {
    /// Nothing would be written: the path is already covered.
    pub fn is_noop(&self) -> bool {
        self.covered_by.is_some()
    }

    /// One-line report for the window.
    pub fn summary(&self) -> String {
        match &self.covered_by {
            Some(rule) => format!("{} already covered by {}", self.pattern, rule),
            None => format!("add {} ({})", self.pattern, self.kind),
        }
    }
}

/// Prepare the ignore rule for one selected path.
///
/// Coverage uses [`matches`], not just an exact line: an unanchored existing
/// rule such as `*.log` already covers `logs/app.log`. Negation rules are not
/// treated as coverage.
pub fn plan(gitignore: &str, path: &str) -> Plan {
    let pattern = pattern_for(path);
    let covered_by = existing_patterns(gitignore)
        .into_iter()
        .find(|rule| !rule.starts_with('!') && matches(rule, path));
    let updated = if covered_by.is_some() {
        gitignore.to_owned()
    } else {
        append(gitignore, &pattern)
    };
    Plan {
        pattern,
        kind: detect_kind(path),
        covered_by,
        updated,
    }
}

/// Rules for several selected paths, unique and sorted.
pub fn patterns_for(paths: &[String]) -> Vec<String> {
    let mut patterns: Vec<String> = paths.iter().map(|path| pattern_for(path)).collect();
    patterns.sort();
    patterns.dedup();
    patterns
}

/// The result of adding several selected paths at once.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Batch {
    /// New rules that were appended, in insertion order.
    pub added: Vec<String>,
    /// Paths already covered, each with the rule that covers it.
    pub covered: Vec<(String, String)>,
    /// The `.gitignore` after all additions.
    pub updated: String,
}

impl Batch {
    pub fn is_noop(&self) -> bool {
        self.added.is_empty()
    }

    /// One-line report combining the rule summary and the covered count.
    pub fn summary(&self) -> String {
        let base = summary(&self.added);
        if self.covered.is_empty() {
            base
        } else {
            format!("{base}, {} already covered", self.covered.len())
        }
    }
}

/// Plan several paths against one `.gitignore`.
///
/// Each path is planned against the file as updated by the previous ones, so
/// two files under the same build directory produce one rule, and a rule added
/// for an earlier path is not reported as pre-existing coverage.
pub fn plan_all(gitignore: &str, paths: &[String]) -> Batch {
    let mut batch = Batch {
        updated: gitignore.to_owned(),
        ..Batch::default()
    };
    for path in paths {
        let pattern = pattern_for(path);
        if batch.added.contains(&pattern) {
            continue;
        }
        let one = plan(&batch.updated, path);
        match one.covered_by {
            Some(rule) => batch.covered.push((path.clone(), rule)),
            None => {
                batch.added.push(one.pattern);
                batch.updated = one.updated;
            }
        }
    }
    batch
}

/// A rule targets build output when any of its segments names a build
/// directory.
fn is_build_rule(rule: &str) -> bool {
    segments(rule)
        .iter()
        .any(|segment| BUILD_DIRS.contains(&segment.as_str()))
}

/// Split a path on both separators, dropping empty and `.` pieces.
///
/// This is what makes `\`, `/`, a trailing separator and a doubled separator
/// all behave the same for the rest of the module.
fn segments(path: &str) -> Vec<String> {
    path.split(|c| c == '/' || c == '\\')
        .filter(|segment| !segment.is_empty() && *segment != ".")
        .map(str::to_owned)
        .collect()
}

/// Index of the first component that is generated build output.
fn build_segment(segments: &[String]) -> Option<usize> {
    segments
        .iter()
        .position(|segment| BUILD_DIRS.contains(&segment.as_str()))
}

/// Extension of a file name, matching `std::path` semantics: a leading dot is
/// a hidden name, not an extension, so `.gitignore` has none.
fn extension(name: &str) -> Option<&str> {
    match name.rfind('.') {
        Some(index) if index > 0 && index + 1 < name.len() => Some(&name[index + 1..]),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_file() {
        assert_eq!(detect_kind("src/main/java/Foo.kt"), "file");
        assert_eq!(detect_kind(r"app\src\main\AndroidManifest.xml"), "file");
        assert_eq!(detect_kind("build.gradle.kts"), "file");
    }

    #[test]
    fn detect_directory() {
        assert_eq!(detect_kind("src/main/java"), "directory");
        assert_eq!(detect_kind(r"assets\images\"), "directory");
        assert_eq!(detect_kind(""), "directory");
    }

    #[test]
    fn detect_build_path() {
        assert_eq!(detect_kind("app/build/outputs/apk/app.apk"), "build");
        assert_eq!(detect_kind(r"node_modules\react\index.js"), "build");
        assert_eq!(detect_kind("project/.idea/workspace.xml"), "build");
        assert_eq!(detect_kind(".gradle/8.0/fileHashes.bin"), "build");
        assert_eq!(detect_kind("build"), "build");
    }

    #[test]
    fn detect_keystore() {
        assert_eq!(detect_kind("keys/release.jks"), "keystore");
        assert_eq!(detect_kind(r"certs\debug.keystore"), "keystore");
    }

    #[test]
    fn pattern_for_file_and_dir() {
        assert_eq!(
            pattern_for(r"src\main\java\Foo.kt"),
            "/src/main/java/Foo.kt"
        );
        assert_eq!(pattern_for("assets/images/"), "/assets/images/");
        assert_eq!(pattern_for("keys/release.jks"), "/keys/release.jks");
        // Build output is clipped to the directory so the rule survives
        // changing file names inside it.
        assert_eq!(pattern_for(r"app\build\outputs\apk\app.apk"), "/app/build/");
    }

    #[test]
    fn existing_patterns_skips_comments() {
        let text = "# deps\n\n*.log\n  /local.properties  \n!keep.txt\n";
        assert_eq!(
            existing_patterns(text),
            vec![
                "*.log".to_string(),
                "/local.properties".to_string(),
                "!keep.txt".to_string()
            ]
        );
    }

    #[test]
    fn append_dedupes() {
        let text = "*.log\n";
        assert_eq!(append(text, "*.log"), text);
        // A missing trailing newline gets one so the rule starts its own line.
        assert_eq!(append("*.log", "/build/"), "*.log\n/build/\n");
        assert_eq!(append("", "/build/"), "/build/\n");
        assert_eq!(append("*.log\n", "  "), "*.log\n");
    }

    #[test]
    fn remove_pattern() {
        let text = "*.log\n/build/\n/local.properties\n";
        assert_eq!(remove(text, "/build/"), "*.log\n/local.properties\n");
        // Removing the unterminated last rule keeps the rest as it was.
        assert_eq!(remove("*.log\n/build/", "/build/"), "*.log\n");
        // A pattern that is not there is a no-op.
        assert_eq!(remove("*.log\n", "/build/"), "*.log\n");
        // Blank patterns never strip blank lines.
        assert_eq!(remove("a\n\nb\n", ""), "a\n\nb\n");
    }

    #[test]
    fn matches_anchored() {
        assert!(matches("/build/", "build"));
        assert!(matches("/build/", "build/output.txt"));
        assert!(!matches("/build/", "app/build/output.txt"));
        assert!(matches("/src/Foo.kt", "src/Foo.kt"));
        assert!(!matches("/src/Foo.kt", "app/src/Foo.kt"));
    }

    #[test]
    fn matches_wildcard() {
        assert!(matches("*.log", "app.log"));
        assert!(matches("*.log", "logs/app.log"));
        assert!(!matches("*.log", "app.txt"));
        assert!(matches("file?.txt", "file1.txt"));
        assert!(!matches("file?.txt", "file10.txt"));
        assert!(matches("/src/**/Test.kt", "src/a/b/Test.kt"));
        assert!(matches("/src/**/Test.kt", "src/Test.kt"));
        assert!(matches("**/build", "a/b/build"));
    }

    #[test]
    fn matches_dir_pattern() {
        assert!(matches("out/", "out"));
        assert!(matches("out/", "out/deep/file.txt"));
        assert!(matches("out/", "src/out"));
        assert!(matches("/out/", "out/deep/file.txt"));
        assert!(!matches("/out/", "src/out/deep/file.txt"));
        // Without the trailing slash only the entry itself matches.
        assert!(!matches("out", "out/file.txt"));
        assert!(matches("out", "src/out"));
    }

    #[test]
    fn summary_counts() {
        let rules = vec![
            "/app/build/".to_string(),
            "/node_modules/".to_string(),
            "/local.properties".to_string(),
            "/debug.keystore".to_string(),
        ];
        assert_eq!(summary(&rules), "4 ignore rule(s), 2 build rules");
        assert_eq!(
            summary(&["/build/".to_string()]),
            "1 ignore rule(s), 1 build rule"
        );
    }

    #[test]
    fn empty_inputs() {
        assert_eq!(existing_patterns(""), Vec::<String>::new());
        assert_eq!(append("", ""), "");
        assert_eq!(remove("", "/build/"), "");
        assert!(!matches("", "anything"));
        assert!(!matches("/build/", ""));
        assert_eq!(summary(&[]), "0 ignore rule(s), 0 build rules");
        assert_eq!(pattern_for(""), "/");
    }

    #[test]
    fn plan_adds_a_new_rule() {
        let plan = plan("*.log\n", r"src\main\Foo.kt");
        assert_eq!(plan.pattern, "/src/main/Foo.kt");
        assert_eq!(plan.kind, "file");
        assert_eq!(plan.covered_by, None);
        assert!(!plan.is_noop());
        assert_eq!(plan.updated, "*.log\n/src/main/Foo.kt\n");
        assert!(plan.summary().starts_with("add /src/main/Foo.kt"));
    }

    #[test]
    fn plan_is_noop_when_a_rule_covers_the_path() {
        let plan = plan("/build/\n", "build/outputs/app.apk");
        assert_eq!(plan.pattern, "/build/");
        assert_eq!(plan.covered_by.as_deref(), Some("/build/"));
        assert!(plan.is_noop());
        assert_eq!(plan.updated, "/build/\n");
        assert!(plan.summary().contains("already covered"));
    }

    #[test]
    fn plan_coverage_uses_glob_matching() {
        let plan = plan("*.log\n", "logs/app.log");
        assert_eq!(plan.covered_by.as_deref(), Some("*.log"));
        assert!(plan.is_noop());
    }

    #[test]
    fn plan_ignores_negation_rules_for_coverage() {
        let plan = plan("!keep.log\n", "keep.log");
        assert_eq!(plan.covered_by, None);
        assert_eq!(plan.updated, "!keep.log\n/keep.log\n");
    }

    #[test]
    fn plan_for_a_directory_ends_with_a_slash() {
        let plan = plan("", "assets/images");
        assert_eq!(plan.pattern, "/assets/images/");
        assert_eq!(plan.kind, "directory");
        assert_eq!(plan.updated, "/assets/images/\n");
    }

    #[test]
    fn patterns_for_dedupes_and_sorts() {
        let paths = vec![
            "b/File.kt".to_string(),
            "a/File.kt".to_string(),
            "b/File.kt".to_string(),
        ];
        assert_eq!(patterns_for(&paths), vec!["/a/File.kt", "/b/File.kt"]);
        assert!(patterns_for(&[]).is_empty());
    }

    #[test]
    fn plan_all_adds_each_rule_once() {
        let paths = vec![
            "app/build/outputs/a.apk".to_string(),
            "app/build/outputs/b.apk".to_string(),
            "src/Foo.kt".to_string(),
        ];
        let batch = plan_all("", &paths);
        assert_eq!(batch.added, vec!["/app/build/", "/src/Foo.kt"]);
        assert!(batch.covered.is_empty());
        assert!(!batch.is_noop());
        assert_eq!(batch.updated, "/app/build/\n/src/Foo.kt\n");
    }

    #[test]
    fn plan_all_reports_covered_paths() {
        let paths = vec!["build/a.apk".to_string(), "src/Foo.kt".to_string()];
        let batch = plan_all("/build/\n", &paths);
        assert_eq!(batch.added, vec!["/src/Foo.kt"]);
        assert_eq!(
            batch.covered,
            vec![("build/a.apk".to_string(), "/build/".to_string())]
        );
        assert_eq!(
            batch.summary(),
            "1 ignore rule(s), 0 build rules, 1 already covered"
        );
    }

    #[test]
    fn plan_all_noop_when_everything_is_covered() {
        let paths = vec!["build/a.apk".to_string()];
        let batch = plan_all("/build/\n", &paths);
        assert!(batch.is_noop());
        assert_eq!(batch.updated, "/build/\n");
        assert_eq!(
            batch.summary(),
            "0 ignore rule(s), 0 build rules, 1 already covered"
        );
    }
}
