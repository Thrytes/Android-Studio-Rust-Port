//! IntelliJ-style scratch files: throwaway buffers kept outside the project.
//!
//! A scratch file is an in-memory buffer with a generated name such as
//! `scratch-1.kt`. It has no project path and is not part of the build. This
//! module only models names and contents; where the text is persisted (if at
//! all) is the caller's concern.

/// One scratch buffer: a generated name plus its editable text.
#[derive(Clone, Debug)]
pub struct ScratchFile {
    pub name: String,
    pub text: String,
}

/// The scratch buffers open in this session.
#[derive(Debug)]
pub struct Scratch {
    files: Vec<ScratchFile>,
    /// Last name counter handed out. It only ever grows, so closing a file
    /// cannot make a later one reuse its name.
    next_index: u64,
}

impl Scratch {
    pub fn new() -> Self {
        Self {
            files: Vec::new(),
            next_index: 0,
        }
    }

    /// Create an empty scratch file and return its generated name.
    ///
    /// The extension is sanitized because the name is shown to the user and
    /// may later become a file name on disk.
    pub fn create(&mut self, prefix: &str, extension: &str) -> String {
        self.next_index += 1;
        let extension = sanitize_extension(extension);
        // An empty extension means "no type at all", so leave the dot out
        // instead of producing a trailing-dot name.
        let name = if extension.is_empty() {
            format!("{prefix}-{}", self.next_index)
        } else {
            format!("{prefix}-{}.{extension}", self.next_index)
        };
        self.files.push(ScratchFile {
            name: name.clone(),
            text: String::new(),
        });
        name
    }

    pub fn get(&self, name: &str) -> Option<&ScratchFile> {
        self.files.iter().find(|file| file.name == name)
    }

    /// Mutable access so editors can update the text in place.
    pub fn get_mut(&mut self, name: &str) -> Option<&mut ScratchFile> {
        self.files.iter_mut().find(|file| file.name == name)
    }

    /// Open scratch files in creation order.
    pub fn files(&self) -> &[ScratchFile] {
        &self.files
    }

    /// Remove a scratch file, returning it (and its text) to the caller.
    pub fn close(&mut self, name: &str) -> Option<ScratchFile> {
        let index = self.files.iter().position(|file| file.name == name)?;
        Some(self.files.remove(index))
    }
}

impl Default for Scratch {
    fn default() -> Self {
        Self::new()
    }
}

/// True when `name` follows the scratch naming convention.
///
/// Scratch names end in a dash and a counter, with an optional alphanumeric
/// extension: `scratch-1.kt`, `note-2`. The project tree uses this to keep
/// scratch buffers out of ordinary file listings. The test is syntactic, so a
/// regular file that happens to end in `-1.kt` is matched too.
pub fn is_scratch(name: &str) -> bool {
    // A final dot only starts an extension when what follows is alphanumeric;
    // otherwise the dot belongs to the prefix and the whole name is the stem.
    let stem = match name.rsplit_once('.') {
        Some((stem, extension)) if is_ascii_alphanumeric(extension) => stem,
        _ => name,
    };
    let Some((_, counter)) = stem.rsplit_once('-') else {
        return false;
    };
    !counter.is_empty() && counter.bytes().all(|byte| byte.is_ascii_digit())
}

/// Reduce an extension to ASCII alphanumerics.
///
/// `"kt"` stays `"kt"`, `"k.t"` becomes `"kt"`, and punctuation-only input
/// becomes empty (which means no dot in the generated name).
fn sanitize_extension(extension: &str) -> String {
    extension
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .collect()
}

fn is_ascii_alphanumeric(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(scratch: &Scratch) -> Vec<&str> {
        scratch
            .files()
            .iter()
            .map(|file| file.name.as_str())
            .collect()
    }

    #[test]
    fn create_generates_numbered_names() {
        let mut scratch = Scratch::new();
        assert_eq!(scratch.create("scratch", "kt"), "scratch-1.kt");
        assert_eq!(scratch.create("scratch", "kt"), "scratch-2.kt");
        assert_eq!(names(&scratch), vec!["scratch-1.kt", "scratch-2.kt"]);
    }

    #[test]
    fn closed_names_are_never_reused() {
        let mut scratch = Scratch::new();
        let first = scratch.create("scratch", "kt");
        assert!(scratch.close(&first).is_some());
        assert_eq!(scratch.create("scratch", "kt"), "scratch-2.kt");
    }

    #[test]
    fn created_files_start_empty() {
        let mut scratch = Scratch::new();
        let name = scratch.create("scratch", "txt");
        assert_eq!(scratch.get(&name).unwrap().text, "");
    }

    #[test]
    fn extension_is_sanitized() {
        let mut scratch = Scratch::new();
        assert_eq!(scratch.create("scratch", "k.t!"), "scratch-1.kt");
        assert_eq!(scratch.create("scratch", "j-s"), "scratch-2.js");
        assert_eq!(scratch.create("scratch", ""), "scratch-3");
        assert_eq!(scratch.create("scratch", "..."), "scratch-4");
    }

    #[test]
    fn get_mut_edits_the_text() {
        let mut scratch = Scratch::new();
        let name = scratch.create("scratch", "txt");
        scratch.get_mut(&name).unwrap().text.push_str("hello");
        assert_eq!(scratch.get(&name).unwrap().text, "hello");
    }

    #[test]
    fn close_removes_and_returns_the_file() {
        let mut scratch = Scratch::new();
        let name = scratch.create("scratch", "txt");
        scratch.get_mut(&name).unwrap().text.push_str("saved");

        let closed = scratch.close(&name).unwrap();
        assert_eq!(closed.name, name);
        assert_eq!(closed.text, "saved");
        assert!(scratch.get(&name).is_none());
        assert!(scratch.get_mut(&name).is_none());
        assert!(scratch.close(&name).is_none());
    }

    #[test]
    fn is_scratch_matches_generated_names() {
        let mut scratch = Scratch::new();
        let typed = scratch.create("scratch", "kt");
        let untyped = scratch.create("note", "");
        assert!(is_scratch(&typed));
        assert!(is_scratch(&untyped));
    }

    #[test]
    fn is_scratch_rejects_ordinary_names() {
        assert!(!is_scratch(""));
        assert!(!is_scratch("Main.kt"));
        assert!(!is_scratch("scratch"));
        assert!(!is_scratch("scratch-.kt"));
        assert!(!is_scratch("scratch-1."));
        assert!(!is_scratch("scratch-1.k-t"));
    }

    #[test]
    fn files_keep_creation_order() {
        let mut scratch = Scratch::new();
        scratch.create("first", "kt");
        scratch.create("second", "kt");
        scratch.create("third", "txt");
        assert_eq!(
            names(&scratch),
            vec!["first-1.kt", "second-2.kt", "third-3.txt"]
        );
    }
}
