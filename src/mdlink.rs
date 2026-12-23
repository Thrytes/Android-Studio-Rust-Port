//! Copy a source symbol as a Markdown link.
//!
//! The link text keeps only the class-and-member part of a qualified name, and
//! the destination is the source file plus a `#L<line>` anchor. A note usually
//! lives in a different directory than the code it describes, so the
//! destination is made relative to the note before it is written down.
//!
//! Everything here is plain string handling: no filesystem access and no
//! dependencies outside `std`.

/// A symbol located at one line of a source file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SymbolRef {
    pub display: String,
    pub path: String,
    pub line: usize,
}

/// Shorten a qualified symbol for the link text.
///
/// `com.app.Main.onClick` becomes `Main.onClick`: package segments are
/// lowercase by convention, so the first segment that starts uppercase begins
/// the class chain and everything from there on belongs to the display name.
/// Returns `None` when no segment looks like a class.
pub fn parse_symbol(text: &str, path: &str, line: usize) -> Option<SymbolRef> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let segments: Vec<&str> = text.split('.').collect();
    let class_index = segments
        .iter()
        .position(|segment| starts_uppercase(segment))?;
    Some(SymbolRef {
        display: segments[class_index..].join("."),
        path: path.to_string(),
        line,
    })
}

/// Markdown link to the symbol, e.g. `[Main.onClick](com/app/Main.kt#L42)`.
pub fn markdown_link(symbol: &SymbolRef) -> String {
    format!(
        "[{}]({}#L{})",
        symbol.display,
        forward_slashes(&symbol.path),
        symbol.line
    )
}

/// Relative path from the note's directory to the source file.
///
/// Both inputs are project-relative paths. `docs/notes.md` pointing at
/// `app/Main.kt` needs `../app/Main.kt`, while a note next to the source only
/// needs the file name.
pub fn relative_target(note_path: &str, source_path: &str) -> String {
    let note = normalize(note_path);
    let source = normalize(source_path);
    let note_parts: Vec<&str> = note.split('/').filter(|part| !part.is_empty()).collect();
    // The note's own file name is not part of the directory a link starts from.
    let note_dir = &note_parts[..note_parts.len().saturating_sub(1)];
    let source_parts: Vec<&str> = source.split('/').filter(|part| !part.is_empty()).collect();

    let common = note_dir
        .iter()
        .zip(&source_parts)
        .take_while(|(left, right)| left == right)
        .count();

    let mut parts: Vec<&str> = Vec::new();
    // One `..` per directory between the note and the common ancestor.
    parts.extend((common..note_dir.len()).map(|_| ".."));
    parts.extend(source_parts[common..].iter().copied());
    if parts.is_empty() {
        // Both sides name the same directory, so `.` is the honest answer.
        ".".to_string()
    } else {
        parts.join("/")
    }
}

/// First `[text](target)` in `line`.
///
/// Brackets that are not followed by `](` are skipped, so text such as
/// `array[0]` before a real link does not hide it.
pub fn parse_link(line: &str) -> Option<(String, String)> {
    let mut search = 0;
    while let Some(open_rel) = line[search..].find('[') {
        let open = search + open_rel;
        if let Some(close_rel) = line[open + 1..].find(']') {
            let close = open + 1 + close_rel;
            // The `](` pair must be adjacent; that is what makes it a link.
            if line[close + 1..].starts_with('(') {
                let target_start = close + 2;
                if let Some(end_rel) = line[target_start..].find(')') {
                    let target_end = target_start + end_rel;
                    return Some((
                        line[open + 1..close].to_string(),
                        line[target_start..target_end].to_string(),
                    ));
                }
            }
        }
        // Keep scanning: the earlier bracket may be ordinary text.
        search = open + 1;
    }
    None
}

/// Resolve a link target against the note's directory.
///
/// The `#L<line>` fragment is dropped because it points inside the file, not
/// at another file. Absolute `http`/`https` targets return `None`: they do not
/// name a local source file. A fragment-only target resolves to the note.
pub fn resolve(note_path: &str, target: &str) -> Option<String> {
    let target = target.trim();
    if target.is_empty() || is_http_url(target) {
        return None;
    }
    let path = target.split('#').next().unwrap_or(target);
    if path.is_empty() {
        // `#L42` is a jump inside the note itself.
        return Some(normalize(note_path));
    }
    if path.starts_with('/') || has_drive_prefix(path) {
        // Rooted targets already name a full location.
        return Some(normalize(path));
    }
    let directory = parent_dir(note_path);
    let joined = if directory.is_empty() {
        path.to_string()
    } else {
        format!("{directory}/{path}")
    };
    Some(normalize(&joined))
}

/// One-line description such as `link to Main.onClick at line 42`.
pub fn summary(link: &str) -> String {
    let Some((text, target)) = parse_link(link) else {
        let raw = link.trim();
        // An empty string has no text to echo, so name the unknown explicitly.
        return if raw.is_empty() {
            "link to unknown".to_string()
        } else {
            format!("link to {raw}")
        };
    };
    match anchor_line(&target) {
        Some(line) => format!("link to {text} at line {line}"),
        None => format!("link to {text}"),
    }
}

/// Whether `segment` starts with an uppercase letter.
fn starts_uppercase(segment: &str) -> bool {
    segment
        .chars()
        .next()
        .map(|c| c.is_uppercase())
        .unwrap_or(false)
}

/// `path` with Windows separators turned into the `/` Markdown expects.
fn forward_slashes(path: &str) -> String {
    path.replace('\\', "/")
}

/// Normalize `path` to `/` separators and fold `.` and `..` textually.
///
/// A leading `/` is preserved. `..` clamps at an absolute root or a drive
/// prefix, but a leading `..` in a relative path stays because there is
/// nothing to pop.
fn normalize(path: &str) -> String {
    let unified = path.replace('\\', "/");
    let rooted = unified.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for part in unified.split('/') {
        match part {
            "" | "." => {}
            ".." => match parts.last() {
                Some(&last) if last != ".." && !is_drive(last) => {
                    parts.pop();
                }
                // A drive is a root: `..` cannot climb above `C:`.
                Some(&last) if is_drive(last) => {}
                _ if rooted => {}
                _ => parts.push(".."),
            },
            name => parts.push(name),
        }
    }
    let joined = parts.join("/");
    if rooted {
        format!("/{joined}")
    } else {
        joined
    }
}

/// Directory part of `path`, normalized; empty when there is none.
fn parent_dir(path: &str) -> String {
    let normalized = normalize(path);
    match normalized.rfind('/') {
        Some(0) => "/".to_string(),
        Some(index) => normalized[..index].to_string(),
        None => String::new(),
    }
}

/// Whether the first path segment is a Windows drive such as `C:`.
fn has_drive_prefix(path: &str) -> bool {
    let unified = path.replace('\\', "/");
    is_drive(unified.split('/').next().unwrap_or(""))
}

/// Whether `segment` is a one-letter Windows drive prefix.
fn is_drive(segment: &str) -> bool {
    let bytes = segment.as_bytes();
    bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

/// Whether `target` is an absolute web URL.
fn is_http_url(target: &str) -> bool {
    let lower = target.to_ascii_lowercase();
    lower.starts_with("http:") || lower.starts_with("https:")
}

/// Line number from a `#L<line>` fragment.
fn anchor_line(target: &str) -> Option<usize> {
    let (_, fragment) = target.rsplit_once('#')?;
    fragment.strip_prefix('L')?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> SymbolRef {
        SymbolRef {
            display: "Main.onClick".to_string(),
            path: "com/app/Main.kt".to_string(),
            line: 42,
        }
    }

    #[test]
    fn parse_symbol_drops_package() {
        let symbol = parse_symbol("com.app.Main.onClick", "com/app/Main.kt", 42).unwrap();
        assert_eq!(symbol.display, "Main.onClick");
        assert_eq!(symbol.path, "com/app/Main.kt");
        assert_eq!(symbol.line, 42);
    }

    #[test]
    fn parse_symbol_without_class_is_none() {
        assert_eq!(parse_symbol("com.app.main.onclick", "Main.kt", 1), None);
        assert_eq!(parse_symbol("", "", 0), None);
    }

    #[test]
    fn markdown_link_has_line_anchor() {
        assert_eq!(
            markdown_link(&sample()),
            "[Main.onClick](com/app/Main.kt#L42)"
        );
        // Windows separators become forward slashes in the destination.
        let windows = SymbolRef {
            path: r"com\app\Main.kt".to_string(),
            ..sample()
        };
        assert_eq!(
            markdown_link(&windows),
            "[Main.onClick](com/app/Main.kt#L42)"
        );
    }

    #[test]
    fn relative_target_same_dir_and_parent() {
        assert_eq!(relative_target("docs/notes.md", "docs/Main.kt"), "Main.kt");
        assert_eq!(
            relative_target("docs/notes.md", "app/Main.kt"),
            "../app/Main.kt"
        );
        assert_eq!(
            relative_target("docs/re/notes.md", "app/Main.kt"),
            "../../app/Main.kt"
        );
    }

    #[test]
    fn parse_link_reads_first_link() {
        assert_eq!(
            parse_link("see [Main.onClick](com/app/Main.kt#L42) now"),
            Some((
                "Main.onClick".to_string(),
                "com/app/Main.kt#L42".to_string()
            ))
        );
        // An earlier bracket that is not a link is skipped.
        assert_eq!(
            parse_link("array[0] and [Main](Main.kt)"),
            Some(("Main".to_string(), "Main.kt".to_string()))
        );
        assert_eq!(parse_link("no link"), None);
    }

    #[test]
    fn resolve_strips_line_anchor() {
        assert_eq!(
            resolve("docs/notes.md", "com/app/Main.kt#L42"),
            Some("docs/com/app/Main.kt".to_string())
        );
        assert_eq!(
            resolve("docs/notes.md", "../app/Main.kt#L7"),
            Some("app/Main.kt".to_string())
        );
    }

    #[test]
    fn resolve_rejects_http() {
        assert_eq!(resolve("docs/notes.md", "http://example.com/Main.kt"), None);
        assert_eq!(
            resolve("docs/notes.md", "https://example.com/Main.kt#L1"),
            None
        );
    }

    #[test]
    fn summary_names_symbol_and_line() {
        assert_eq!(
            summary("[Main.onClick](com/app/Main.kt#L42)"),
            "link to Main.onClick at line 42"
        );
        assert_eq!(
            summary("[Main.onClick](com/app/Main.kt)"),
            "link to Main.onClick"
        );
    }

    #[test]
    fn empty_inputs_are_harmless() {
        assert_eq!(parse_symbol("", "", 0), None);
        assert_eq!(parse_link(""), None);
        assert_eq!(resolve("", ""), None);
        assert_eq!(relative_target("", ""), ".");
        assert_eq!(summary(""), "link to unknown");
    }
}
