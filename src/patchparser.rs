//! Parsing for unified diffs shown in the diff viewer.
//!
//! A patch is a stream of file headers, hunk headers and body lines. This
//! module turns that stream into [`PatchFile`] values. Malformed headers and
//! lines that do not belong to a hunk are skipped instead of causing a panic.

/// One line inside a hunk, tagged with how the patch changes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PatchLine {
    Context(String),
    Add(String),
    Remove(String),
}

/// One `@@` hunk with the start line in each version of the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    pub old_start: u32,
    pub new_start: u32,
    pub lines: Vec<PatchLine>,
}

/// One file section of a patch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PatchFile {
    pub old_path: String,
    pub new_path: String,
    pub hunks: Vec<Hunk>,
}

/// Parse a unified diff or `git diff` into file sections.
pub fn parse(text: &str) -> Vec<PatchFile> {
    let mut parser = Parser::default();
    for line in text.lines() {
        parser.line(line);
    }
    parser.finish()
}

/// Count added and removed lines across every hunk.
pub fn stats(files: &[PatchFile]) -> (usize, usize) {
    let mut added = 0;
    let mut removed = 0;
    for file in files {
        for hunk in &file.hunks {
            for line in &hunk.lines {
                match line {
                    PatchLine::Add(_) => added += 1,
                    PatchLine::Remove(_) => removed += 1,
                    PatchLine::Context(_) => {}
                }
            }
        }
    }
    (added, removed)
}

/// Incremental parser state, kept private so the public API stays small.
#[derive(Default)]
struct Parser {
    files: Vec<PatchFile>,
    current: Option<PatchFile>,
    hunk: Option<Hunk>,
    // Remaining line counts from the hunk header. They tell us where body
    // lines end, so content such as `--- text` is not mistaken for a header.
    old_left: u32,
    new_left: u32,
}

impl Parser {
    fn line(&mut self, line: &str) {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            self.finish_file();
            let (old_path, new_path) = git_header_paths(rest);
            self.current = Some(PatchFile {
                old_path,
                new_path,
                hunks: Vec::new(),
            });
            return;
        }

        if line.starts_with("@@") {
            self.finish_hunk();
            if let Some((old_start, old_count, new_start, new_count)) = parse_hunk_header(line) {
                // A hunk without a file section has nothing to attach to.
                if self.current.is_some() {
                    self.hunk = Some(Hunk {
                        old_start,
                        new_start,
                        lines: Vec::new(),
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
            // A plain unified diff has no `diff --git` separator, so a new
            // `---` after a finished file means the next file starts here.
            if self
                .current
                .as_ref()
                .is_some_and(|file| !file.hunks.is_empty())
            {
                self.finish_file();
            }
            self.ensure_file();
            if let Some(file) = self.current.as_mut() {
                file.old_path = header_path(rest);
            }
            return;
        }

        if let Some(rest) = line.strip_prefix("+++ ") {
            if self.body_line(line) {
                return;
            }
            self.ensure_file();
            if let Some(file) = self.current.as_mut() {
                file.new_path = header_path(rest);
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
        let text = chars.as_str();

        // The marker follows the last line of a hunk; it is not a line itself.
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
                self.push_line(PatchLine::Context(text.to_string()));
            }
            '+' if self.new_left > 0 => {
                self.new_left -= 1;
                self.push_line(PatchLine::Add(text.to_string()));
            }
            '-' if self.old_left > 0 => {
                self.old_left -= 1;
                self.push_line(PatchLine::Remove(text.to_string()));
            }
            _ => return false,
        }
        true
    }

    fn push_line(&mut self, line: PatchLine) {
        if let Some(hunk) = self.hunk.as_mut() {
            hunk.lines.push(line);
        }
    }

    fn ensure_file(&mut self) {
        if self.current.is_none() {
            self.current = Some(PatchFile {
                old_path: String::new(),
                new_path: String::new(),
                hunks: Vec::new(),
            });
        }
    }

    fn finish_hunk(&mut self) {
        if let Some(hunk) = self.hunk.take() {
            if let Some(file) = self.current.as_mut() {
                file.hunks.push(hunk);
            }
        }
        self.old_left = 0;
        self.new_left = 0;
    }

    fn finish_file(&mut self) {
        self.finish_hunk();
        if let Some(file) = self.current.take() {
            self.files.push(file);
        }
    }

    fn finish(mut self) -> Vec<PatchFile> {
        self.finish_file();
        self.files
    }
}

/// Split `a/x b/x` from a `diff --git` line into the two paths.
fn git_header_paths(rest: &str) -> (String, String) {
    let mut parts = rest.split_whitespace();
    let old = parts.next().unwrap_or("");
    let new = parts.next().unwrap_or("");
    (strip_ab_prefix(old), strip_ab_prefix(new))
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
    if let Some(rest) = path.strip_prefix("a/").or_else(|| path.strip_prefix("b/")) {
        return rest.to_string();
    }
    path.to_string()
}

/// Parse `@@ -1,3 +1,4 @@` into `(old_start, old_count, new_start, new_count)`.
fn parse_hunk_header(line: &str) -> Option<(u32, u32, u32, u32)> {
    let rest = line.strip_prefix("@@ -")?;
    let (old_start, old_count, rest) = parse_range(rest)?;
    let rest = rest.strip_prefix(" +")?;
    let (new_start, new_count, _rest) = parse_range(rest)?;
    Some((old_start, old_count, new_start, new_count))
}

/// Parse `start` or `start,count`; a missing count means one line.
fn parse_range(text: &str) -> Option<(u32, u32, &str)> {
    let (start, rest) = take_number(text)?;
    if let Some(after_comma) = rest.strip_prefix(',') {
        let (count, rest) = take_number(after_comma)?;
        Some((start, count, rest))
    } else {
        Some((start, 1, rest))
    }
}

fn take_number(text: &str) -> Option<(u32, &str)> {
    let len = text
        .bytes()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if len == 0 {
        return None;
    }
    let value = text.get(..len)?.parse::<u32>().ok()?;
    Some((value, text.get(len..)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TWO_FILES: &str = r"diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,3 +1,4 @@
 context
 same
-old
+new
+extra
diff --git a/README.md b/README.md
--- a/README.md
+++ b/README.md
@@ -10,2 +10,2 @@ section
 one
-two
+three
";

    #[test]
    fn parses_two_files() {
        let files = parse(TWO_FILES);
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].old_path, "src/lib.rs");
        assert_eq!(files[0].new_path, "src/lib.rs");
        assert_eq!(files[1].old_path, "README.md");
        assert_eq!(files[1].new_path, "README.md");
    }

    #[test]
    fn reads_hunk_line_numbers() {
        let files = parse(TWO_FILES);
        assert_eq!(files[0].hunks[0].old_start, 1);
        assert_eq!(files[0].hunks[0].new_start, 1);
        assert_eq!(files[1].hunks[0].old_start, 10);
        assert_eq!(files[1].hunks[0].new_start, 10);
    }

    #[test]
    fn tags_context_added_and_removed_lines() {
        let files = parse(TWO_FILES);
        assert_eq!(
            files[0].hunks[0].lines,
            vec![
                PatchLine::Context("context".to_string()),
                PatchLine::Context("same".to_string()),
                PatchLine::Remove("old".to_string()),
                PatchLine::Add("new".to_string()),
                PatchLine::Add("extra".to_string()),
            ]
        );
    }

    #[test]
    fn keeps_dev_null_for_new_files() {
        let text = r"diff --git a/new.txt b/new.txt
new file mode 100644
index 0000000..e69de29
--- /dev/null
+++ b/new.txt
@@ -0,0 +1,2 @@
+hello
+world
";
        let files = parse(text);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].old_path, "/dev/null");
        assert_eq!(files[0].new_path, "new.txt");
        assert_eq!(files[0].hunks[0].old_start, 0);
        assert_eq!(files[0].hunks[0].new_start, 1);
        assert_eq!(files[0].hunks[0].lines.len(), 2);
    }

    #[test]
    fn ignores_no_newline_marker() {
        let text = "diff --git a/x.txt b/x.txt\n\
                    --- a/x.txt\n\
                    +++ b/x.txt\n\
                    @@ -1 +1 @@\n\
                    -old\n\
                    \\ No newline at end of file\n\
                    +new\n\
                    \\ No newline at end of file\n";
        let files = parse(text);
        assert_eq!(files.len(), 1);
        assert_eq!(
            files[0].hunks[0].lines,
            vec![
                PatchLine::Remove("old".to_string()),
                PatchLine::Add("new".to_string()),
            ]
        );
    }

    #[test]
    fn counts_added_and_removed_lines() {
        let files = parse(TWO_FILES);
        assert_eq!(stats(&files), (3, 2));
        assert_eq!(stats(&[]), (0, 0));
    }

    #[test]
    fn skips_text_before_the_first_hunk() {
        let files = parse("commit abc\nAuthor: someone\n\nnot a patch\n");
        assert!(files.is_empty());
    }
}
