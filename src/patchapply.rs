//! Applying unified patch hunks to file contents, with a dry-run preview.
//!
//! A hunk applies only when its context and removed lines still match the
//! file. The match is searched within [`SEARCH_RADIUS`] lines of the header's
//! old start, because edits elsewhere in the file shift every later line.
//! Nothing here touches the disk: callers get the updated text back.

/// How far from the header's line number a hunk may still match.
const SEARCH_RADIUS: usize = 5;

/// One unified-diff hunk: where it started in the old file plus body lines.
///
/// Body lines keep their leading marker (` `, `+`, `-`) so one list describes
/// both sides of the change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    pub old_start: usize,
    pub lines: Vec<String>,
}

/// One hunk plus the header text used when reporting it.
struct ParsedHunk {
    hunk: Hunk,
    header: String,
}

/// One file section of a patch.
struct Section {
    name: String,
    hunks: Vec<ParsedHunk>,
}

/// Parse a unified or `git diff` patch into file sections and their hunks.
///
/// The file name comes from the `b` side (`+++ b/x`), falling back to the `a`
/// side, with git's `a/`/`b/` prefix removed.
pub fn parse(patch: &str) -> Vec<(String, Vec<Hunk>)> {
    parse_sections(patch)
        .into_iter()
        .map(|section| {
            let hunks = section.hunks.into_iter().map(|parsed| parsed.hunk).collect();
            (section.name, hunks)
        })
        .collect()
}

/// Whether the hunk's context and removed lines match `text`.
pub fn applies(text: &str, hunk: &Hunk) -> bool {
    find_offset(text, hunk).is_some()
}

/// Apply the hunk at the offset where it matches, or return `None`.
pub fn apply(text: &str, hunk: &Hunk) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    let offset = find_offset(text, hunk)?;
    let mut out: Vec<String> = Vec::with_capacity(lines.len() + hunk.lines.len());
    out.extend(lines.get(..offset)?.iter().map(|line| line.to_string()));

    let mut cursor = offset;
    for line in &hunk.lines {
        let mut chars = line.chars();
        match chars.next() {
            // Context lines are unchanged; keep the file's own text for them.
            Some(' ') => {
                out.push(lines.get(cursor)?.to_string());
                cursor += 1;
            }
            Some('-') => cursor += 1,
            Some('+') => out.push(chars.as_str().to_string()),
            // "\ No newline at end of file" is a marker, not a line.
            Some('\\') => {}
            _ => return None,
        }
    }

    out.extend(lines.get(cursor..)?.iter().map(|line| line.to_string()));
    Some(join_lines(&out, !text.is_empty() && text.ends_with('\n')))
}

/// Apply every hunk of `patch` to `files`.
///
/// Files not mentioned by the patch are kept as they are. On failure nothing is
/// returned except one description per hunk that did not apply, so the caller
/// can show which hunks need a manual fix.
pub fn apply_patch(
    files: &[(String, String)],
    patch: &str,
) -> Result<Vec<(String, String)>, Vec<String>> {
    let sections = parse_sections(patch);
    let mut work = files.to_vec();
    let mut failures = Vec::new();

    for section in &sections {
        for parsed in &section.hunks {
            let index = work.iter().position(|(name, _)| name == &section.name);
            let applied = index.and_then(|index| {
                apply(&work[index].1, &parsed.hunk).map(|updated| (index, updated))
            });
            match applied {
                Some((index, updated)) => work[index].1 = updated,
                None => failures.push(format!("{} {}", section.name, parsed.header)),
            }
        }
    }

    if failures.is_empty() {
        Ok(work)
    } else {
        Err(failures)
    }
}

/// Dry run: report each hunk as `file @@ header @@: applies` or `: fails`.
///
/// Hunks are tried in order against the progressively updated text, so a later
/// hunk sees the effect of an earlier one, exactly like [`apply_patch`].
pub fn preview(files: &[(String, String)], patch: &str) -> Vec<String> {
    let sections = parse_sections(patch);
    let mut work = files.to_vec();
    let mut out = Vec::new();

    for section in &sections {
        for parsed in &section.hunks {
            let index = work.iter().position(|(name, _)| name == &section.name);
            let applies = match index {
                Some(index) => match apply(&work[index].1, &parsed.hunk) {
                    Some(updated) => {
                        work[index].1 = updated;
                        true
                    }
                    None => false,
                },
                None => false,
            };
            let verdict = if applies { "applies" } else { "fails" };
            out.push(format!("{} {}: {}", section.name, parsed.header, verdict));
        }
    }

    out
}

/// One-line tally, e.g. `5 hunk(s): 4 applies, 1 fails`.
pub fn summary(results: &[(String, bool)]) -> String {
    let total = results.len();
    let applies = results.iter().filter(|(_, applies)| *applies).count();
    format!(
        "{} hunk(s): {} applies, {} fails",
        total,
        applies,
        total - applies
    )
}

/// Parse the patch, keeping the header text that the public API drops.
fn parse_sections(patch: &str) -> Vec<Section> {
    let mut parser = Parser::default();
    for raw in patch.lines() {
        // Patches produced on Windows may keep CRLF endings.
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        parser.line(line);
    }
    parser.finish()
}

/// Incremental parser state, kept private so the public API stays small.
#[derive(Default)]
struct Parser {
    sections: Vec<Section>,
    current: Option<Section>,
    hunk: Option<ParsedHunk>,
    // Remaining line counts from the hunk header. They bound the body, so a
    // following `---`/`+++` file header is never eaten as hunk content.
    old_left: usize,
    new_left: usize,
}

impl Parser {
    fn line(&mut self, line: &str) {
        if line.starts_with("@@") {
            self.finish_hunk();
            if let Some((old_start, old_count, _new_start, new_count)) = parse_header(line) {
                // A hunk without a file header has nothing to attach to.
                if self.current.is_some() {
                    self.hunk = Some(ParsedHunk {
                        hunk: Hunk {
                            old_start,
                            lines: Vec::new(),
                        },
                        header: header_text(line),
                    });
                    self.old_left = old_count;
                    self.new_left = new_count;
                }
            }
            return;
        }

        if let Some(rest) = line.strip_prefix("--- ") {
            if self.body_line(line) {
                return;
            }
            // Only a section that already has hunks is complete; a `---`/`+++`
            // pair belongs to the same file section.
            if self
                .current
                .as_ref()
                .map_or(false, |section| !section.hunks.is_empty())
            {
                self.finish_section();
            }
            self.ensure_section();
            if let Some(section) = self.current.as_mut() {
                section.name = header_path(rest);
            }
            return;
        }

        if let Some(rest) = line.strip_prefix("+++ ") {
            if self.body_line(line) {
                return;
            }
            self.ensure_section();
            if let Some(section) = self.current.as_mut() {
                // The b side is the file as it will exist after the patch.
                section.name = header_path(rest);
            }
            return;
        }

        self.body_line(line);
    }

    /// Consume one body line. Returns false when the line is not body content.
    fn body_line(&mut self, line: &str) -> bool {
        if self.hunk.is_none() {
            return false;
        }

        let mut chars = line.chars();
        let prefix = match chars.next() {
            Some(prefix) => prefix,
            None => return false,
        };
        if prefix == '\\' {
            return true;
        }
        if self.old_left == 0 && self.new_left == 0 {
            return false;
        }

        match prefix {
            ' ' if self.old_left > 0 && self.new_left > 0 => {
                self.old_left -= 1;
                self.new_left -= 1;
                self.push_line(line);
            }
            '+' if self.new_left > 0 => {
                self.new_left -= 1;
                self.push_line(line);
            }
            '-' if self.old_left > 0 => {
                self.old_left -= 1;
                self.push_line(line);
            }
            _ => return false,
        }
        true
    }

    fn push_line(&mut self, line: &str) {
        if let Some(parsed) = self.hunk.as_mut() {
            parsed.hunk.lines.push(line.to_string());
        }
    }

    fn ensure_section(&mut self) {
        if self.current.is_none() {
            self.current = Some(Section {
                name: String::new(),
                hunks: Vec::new(),
            });
        }
    }

    fn finish_hunk(&mut self) {
        if let Some(parsed) = self.hunk.take() {
            if let Some(section) = self.current.as_mut() {
                section.hunks.push(parsed);
            }
        }
        self.old_left = 0;
        self.new_left = 0;
    }

    fn finish_section(&mut self) {
        self.finish_hunk();
        if let Some(section) = self.current.take() {
            // A file header with no hunks changes nothing that we can apply.
            if !section.hunks.is_empty() {
                self.sections.push(section);
            }
        }
    }

    fn finish(mut self) -> Vec<Section> {
        self.finish_section();
        self.sections
    }
}

/// Find where the hunk matches, preferring the header's own line number.
fn find_offset(text: &str, hunk: &Hunk) -> Option<usize> {
    let lines: Vec<&str> = text.lines().collect();
    let expected = hunk.old_start.saturating_sub(1);

    for distance in 0..=SEARCH_RADIUS {
        if distance == 0 {
            if matches_at(&lines, expected, hunk) {
                return Some(expected);
            }
            continue;
        }
        // Search both directions at each distance so the closest match wins.
        if let Some(candidate) = expected.checked_sub(distance) {
            if matches_at(&lines, candidate, hunk) {
                return Some(candidate);
            }
        }
        if matches_at(&lines, expected + distance, hunk) {
            return Some(expected + distance);
        }
    }
    None
}

/// Whether the hunk's old side matches the file at `offset`.
fn matches_at(lines: &[&str], offset: usize, hunk: &Hunk) -> bool {
    // An offset past the end can only match a hunk with no old-side lines,
    // which is the "append at end of file" case.
    if offset > lines.len() {
        return false;
    }

    let mut index = offset;
    for line in &hunk.lines {
        let mut chars = line.chars();
        match chars.next() {
            Some(' ') | Some('-') => {
                if lines.get(index) != Some(&chars.as_str()) {
                    return false;
                }
                index += 1;
            }
            Some('+') | Some('\\') => {}
            _ => return false,
        }
    }
    true
}

fn join_lines(lines: &[String], trailing_newline: bool) -> String {
    let mut text = lines.join("\n");
    if trailing_newline && !text.is_empty() {
        text.push('\n');
    }
    text
}

/// Read a `---`/`+++` path, dropping any timestamp after a tab.
fn header_path(raw: &str) -> String {
    let path = match raw.find('\t') {
        Some(index) => raw.get(..index).unwrap_or(raw),
        None => raw,
    };
    strip_ab_prefix(path)
}

/// Remove git's `a/` or `b/` prefix, but leave `/dev/null` recognizable.
fn strip_ab_prefix(path: &str) -> String {
    if path == "/dev/null" {
        return path.to_string();
    }
    if let Some(rest) = path
        .strip_prefix("a/")
        .or_else(|| path.strip_prefix("b/"))
    {
        return rest.to_string();
    }
    path.to_string()
}

/// Keep the header up to the closing `@@`, dropping any section heading.
fn header_text(line: &str) -> String {
    let Some(rest) = line.strip_prefix("@@") else {
        return line.to_string();
    };
    match rest.find("@@") {
        Some(index) => line
            .get(..2 + index + 2)
            .unwrap_or(line)
            .to_string(),
        None => line.to_string(),
    }
}

/// Parse `@@ -1,3 +1,4 @@` into `(old_start, old_count, new_start, new_count)`.
fn parse_header(line: &str) -> Option<(usize, usize, usize, usize)> {
    let rest = line.strip_prefix("@@ -")?;
    let (old_start, old_count, rest) = parse_range(rest)?;
    let rest = rest.strip_prefix(" +")?;
    let (new_start, new_count, _rest) = parse_range(rest)?;
    Some((old_start, old_count, new_start, new_count))
}

/// Parse `start` or `start,count`; a missing count means one line, as in git.
fn parse_range(text: &str) -> Option<(usize, usize, &str)> {
    let (start, rest) = take_number(text)?;
    if let Some(after_comma) = rest.strip_prefix(',') {
        let (count, rest) = take_number(after_comma)?;
        Some((start, count, rest))
    } else {
        Some((start, 1, rest))
    }
}

fn take_number(text: &str) -> Option<(usize, &str)> {
    let len = text
        .bytes()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if len == 0 {
        return None;
    }
    let value = text.get(..len)?.parse::<usize>().ok()?;
    Some((value, text.get(len..)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TWO_FILES: &str = "\
--- a/src/Main.kt
+++ b/src/Main.kt
@@ -1,3 +1,4 @@
 fun main() {
-    old()
+    new()
+    extra()
 }
@@ -10,2 +11,2 @@
 keep()
-remove()
+add()
--- a/README.md
+++ b/README.md
@@ -1,2 +1,2 @@
 title
-old
+new
";

    const ONE_HUNK: &str = "\
--- a/src/Main.kt
+++ b/src/Main.kt
@@ -1,3 +1,4 @@
 fun main() {
-    old()
+    new()
+    extra()
 }
";

    const MAIN: &str = "fun main() {\n    old()\n}\n";

    #[test]
    fn parses_two_hunks_in_one_file() {
        let files = parse(TWO_FILES);
        assert_eq!(files[0].1.len(), 2);
        assert_eq!(files[0].1[0].old_start, 1);
        assert_eq!(files[0].1[0].lines.len(), 5);
        assert_eq!(files[0].1[1].old_start, 10);
        assert_eq!(
            files[0].1[1].lines,
            vec![" keep()", "-remove()", "+add()"]
        );
    }

    #[test]
    fn parses_two_files() {
        let files = parse(TWO_FILES);
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].0, "src/Main.kt");
        assert_eq!(files[1].0, "README.md");
        assert_eq!(files[1].1.len(), 1);
    }

    #[test]
    fn strips_the_b_side_prefix() {
        let files = parse(TWO_FILES);
        assert_eq!(files[0].0, "src/Main.kt");
        assert!(!files[0].0.starts_with("b/"));
    }

    #[test]
    fn applies_only_when_the_old_side_matches() {
        let hunk = &parse(TWO_FILES)[0].1[0];
        assert!(applies(MAIN, hunk));
        assert!(!applies("fun main() {\n    other()\n}\n", hunk));
    }

    #[test]
    fn apply_rebuilds_the_text() {
        let hunk = &parse(TWO_FILES)[0].1[0];
        assert_eq!(
            apply(MAIN, hunk).as_deref(),
            Some("fun main() {\n    new()\n    extra()\n}\n")
        );
    }

    #[test]
    fn apply_finds_a_shifted_offset() {
        let hunk = &parse(TWO_FILES)[0].1[0];
        let shifted = "// license\n// header\n// comment\nfun main() {\n    old()\n}\n";
        assert_eq!(
            apply(shifted, hunk).as_deref(),
            Some(
                "// license\n// header\n// comment\nfun main() {\n    new()\n    extra()\n}\n"
            )
        );
    }

    #[test]
    fn apply_returns_none_when_the_hunk_does_not_match() {
        let hunk = &parse(TWO_FILES)[0].1[0];
        assert_eq!(apply("nothing here\n", hunk), None);
    }

    #[test]
    fn apply_patch_returns_updated_files() {
        let files = vec![
            ("src/Main.kt".to_string(), MAIN.to_string()),
            ("Other.kt".to_string(), "same\n".to_string()),
        ];
        let result = apply_patch(&files, ONE_HUNK).expect("patch applies");
        assert_eq!(result.len(), 2);
        assert_eq!(result[0].0, "src/Main.kt");
        assert_eq!(
            result[0].1,
            "fun main() {\n    new()\n    extra()\n}\n"
        );
        // Untouched files are kept verbatim.
        assert_eq!(result[1], ("Other.kt".to_string(), "same\n".to_string()));
    }

    #[test]
    fn apply_patch_reports_failed_hunks() {
        let files = vec![(
            "src/Main.kt".to_string(),
            "fun main() {\n    other()\n}\n".to_string(),
        )];
        let errors = apply_patch(&files, ONE_HUNK).expect_err("context does not match");
        assert_eq!(errors, vec!["src/Main.kt @@ -1,3 +1,4 @@".to_string()]);
    }

    #[test]
    fn preview_reports_each_hunk() {
        let files = vec![("src/Main.kt".to_string(), MAIN.to_string())];
        assert_eq!(
            preview(&files, TWO_FILES),
            vec![
                "src/Main.kt @@ -1,3 +1,4 @@: applies".to_string(),
                "src/Main.kt @@ -10,2 +11,2 @@: fails".to_string(),
                "README.md @@ -1,2 +1,2 @@: fails".to_string(),
            ]
        );
    }

    #[test]
    fn summary_counts_hunks() {
        let results = [
            ("a".to_string(), true),
            ("b".to_string(), true),
            ("c".to_string(), false),
        ];
        assert_eq!(summary(&results), "3 hunk(s): 2 applies, 1 fails");
        assert_eq!(summary(&[]), "0 hunk(s): 0 applies, 0 fails");
    }

    #[test]
    fn empty_patch_changes_nothing() {
        assert!(parse("").is_empty());
        assert!(preview(&[], "").is_empty());
        let files = vec![("a.kt".to_string(), "text\n".to_string())];
        assert_eq!(apply_patch(&files, ""), Ok(files));
    }
}
