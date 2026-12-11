//! Android resource rename (`RS-103`): find and rewrite references to one resource.
//!
//! A rename is two halves. First every reference must be found across modules
//! and source sets: XML attributes (`@string/name`), generated `R` fields
//! (`R.string.name`), the manifest and the resource file itself. Then each hit
//! is rewritten on its line while a name that merely starts with the same text
//! (`@string/older`) stays untouched. Everything is a pure function over
//! `(path, text)` pairs, so the caller owns reading, writing and line endings.

/// One place a resource is referenced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reference {
    pub path: String,
    /// 1-based line, or 0 for a resource file reference (the file itself).
    pub line: usize,
    /// `"xml"`, `"code"`, `"manifest"` or `"file"`.
    pub kind: String,
}

/// One change produced by [`plan`]: a full line, or a whole file at line 0.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub path: String,
    /// 1-based line, or 0 when the file itself is renamed and `after` is the
    /// new path.
    pub line: usize,
    pub before: String,
    pub after: String,
}

/// Extensions Android treats as renameable file resources.
const RESOURCE_EXTENSIONS: &[&str] = &["png", "xml", "webp", "jpg"];

/// Find every reference to `old_name` in `files`, sorted and deduped.
///
/// `kind_of_resource` selects the `res/<kind>/` folder for file references.
/// XML and code references are collected for any type prefix because the same
/// name can be a string in one module and a drawable in another; the caller
/// decides which hits to rewrite (see [`plan`]).
pub fn find_references(
    files: &[(String, &str)],
    kind_of_resource: &str,
    old_name: &str,
) -> Vec<Reference> {
    let mut references = Vec::new();
    if old_name.is_empty() {
        return references;
    }
    for (path, text) in files {
        let manifest = is_manifest(path);
        for (index, line) in text.lines().enumerate() {
            let number = index + 1;
            for _ in xml_ref_ranges(line, old_name) {
                references.push(Reference {
                    path: path.clone(),
                    line: number,
                    kind: if manifest { "manifest" } else { "xml" }.to_string(),
                });
            }
            for _ in code_ref_ranges(line, old_name) {
                references.push(Reference {
                    path: path.clone(),
                    line: number,
                    kind: if manifest { "manifest" } else { "code" }.to_string(),
                });
            }
        }
        if let Some((file_kind, stem, extension)) = resource_file(path) {
            if file_kind == kind_of_resource
                && stem == old_name
                && is_resource_extension(extension)
            {
                references.push(Reference {
                    path: path.clone(),
                    line: 0,
                    kind: "file".to_string(),
                });
            }
        }
    }
    // The same file may be handed over twice (open buffer plus disk), so a
    // stable order followed by dedup is what makes the result trustworthy.
    references.sort_by(|a, b| (&a.path, a.line, &a.kind).cmp(&(&b.path, b.line, &b.kind)));
    references.dedup();
    references
}

/// Rename `@<kind>/<old>` references and `<tag name="old">` values in XML text.
///
/// Only the name itself is replaced, so `@+id/old` keeps its `+` and the type
/// prefix, and only whole tokens match: `@string/older` is a different name.
/// Returns the new text and the number of replacements.
pub fn rename_in_xml(text: &str, kind: &str, old: &str, new: &str) -> (String, usize) {
    let mut ranges: Vec<(usize, usize)> = xml_ref_ranges(text, old)
        .into_iter()
        .filter(|(_, _, prefix)| *prefix == kind)
        .map(|(start, end, _)| (start, end))
        .collect();
    ranges.extend(name_attribute_ranges(text, old));
    ranges.sort_unstable();
    ranges.dedup();
    replace_ranges(text, &ranges, new)
}

/// Rename `R.<kind>.<old>` references in code, whole word only.
///
/// Returns the new text and the number of replacements.
pub fn rename_in_code(text: &str, kind: &str, old: &str, new: &str) -> (String, usize) {
    let ranges: Vec<(usize, usize)> = code_ref_ranges(text, old)
        .into_iter()
        .filter(|(_, _, prefix)| *prefix == kind)
        .map(|(start, end, _)| (start, end))
        .collect();
    replace_ranges(text, &ranges, new)
}

/// The new path when `path` is a file resource named `old` under `res/<kind>/`.
///
/// Only the file name changes; module directory, source set, qualifiers and
/// extension are preserved because they carry the variant and type identity.
pub fn rename_file(path: &str, kind: &str, old: &str, new: &str) -> Option<String> {
    let (file_kind, stem, _extension) = resource_file(path)?;
    if file_kind != kind || stem != old {
        return None;
    }
    let file_start = path
        .rfind(|c| c == '/' || c == '\\')
        .map_or(0, |index| index + 1);
    let file = &path[file_start..];
    let dot = file.rfind('.')?;
    Some(format!("{}{}{}", &path[..file_start], new, &file[dot..]))
}

/// Line-level edits that perform the rename across `files`.
///
/// XML text is rewritten with [`rename_in_xml`], everything else with
/// [`rename_in_code`]; a file resource also gets a line 0 edit whose `after`
/// is the new path. `before`/`after` are full lines so an editor can apply
/// each edit without re-parsing.
pub fn plan(files: &[(String, &str)], kind: &str, old: &str, new: &str) -> Vec<Edit> {
    let mut edits = Vec::new();
    for (path, text) in files {
        let (renamed, _) = if is_xml_path(path) {
            rename_in_xml(text, kind, old, new)
        } else {
            rename_in_code(text, kind, old, new)
        };
        if renamed != *text {
            // A rename never adds or removes line breaks, so the two sides
            // zip 1:1 and the index is the 1-based line number.
            for (index, (before, after)) in text.lines().zip(renamed.lines()).enumerate() {
                if before != after {
                    edits.push(Edit {
                        path: path.clone(),
                        line: index + 1,
                        before: before.to_string(),
                        after: after.to_string(),
                    });
                }
            }
        }
        if let Some(new_path) = rename_file(path, kind, old, new) {
            if new_path != *path {
                edits.push(Edit {
                    path: path.clone(),
                    line: 0,
                    before: path.clone(),
                    after: new_path,
                });
            }
        }
    }
    edits
}

/// Byte ranges of the name in `@[+]<type>/<name>` references, with the type.
///
/// Returning the name range (not the whole reference) lets a rename swap only
/// the name and keep the author's `@`, optional `+` and type prefix intact.
fn xml_ref_ranges<'a>(text: &'a str, name: &str) -> Vec<(usize, usize, &'a str)> {
    let mut ranges = Vec::new();
    if name.is_empty() {
        return ranges;
    }
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'@' {
            let mut cursor = index + 1;
            if bytes.get(cursor) == Some(&b'+') {
                cursor += 1;
            }
            let type_start = cursor;
            while let Some(&byte) = bytes.get(cursor) {
                if byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b':') {
                    cursor += 1;
                } else {
                    break;
                }
            }
            if cursor > type_start && bytes.get(cursor) == Some(&b'/') {
                let type_name = &text[type_start..cursor];
                let name_start = cursor + 1;
                if text[name_start..].starts_with(name) {
                    let name_end = name_start + name.len();
                    // Whole token: `old` must not be the start of `older`.
                    if !bytes.get(name_end).map_or(false, |byte| is_name_byte(*byte)) {
                        ranges.push((name_start, name_end, type_name));
                        index = name_end;
                        continue;
                    }
                }
            }
        }
        index += 1;
    }
    ranges
}

/// Byte ranges of the name in `R.<type>.<name>` references, with the type.
fn code_ref_ranges<'a>(text: &'a str, name: &str) -> Vec<(usize, usize, &'a str)> {
    let mut ranges = Vec::new();
    if name.is_empty() {
        return ranges;
    }
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'R' && bytes.get(index + 1) == Some(&b'.') {
            // `R` must start a token: `MyR.string.x` is a different class.
            let starts_token = index == 0 || !is_name_byte(bytes[index - 1]);
            if starts_token {
                let type_start = index + 2;
                let mut cursor = type_start;
                while cursor < bytes.len() && is_name_byte(bytes[cursor]) {
                    cursor += 1;
                }
                if cursor > type_start && bytes.get(cursor) == Some(&b'.') {
                    let type_name = &text[type_start..cursor];
                    let name_start = cursor + 1;
                    if text[name_start..].starts_with(name) {
                        let name_end = name_start + name.len();
                        if !bytes.get(name_end).map_or(false, |byte| is_name_byte(*byte)) {
                            ranges.push((name_start, name_end, type_name));
                            index = name_end;
                            continue;
                        }
                    }
                }
            }
        }
        index += 1;
    }
    ranges
}

/// Byte ranges of `name="old"` values that sit inside start tags.
///
/// The whitespace check keeps `android:name="old"` out: that attribute names a
/// component, not the resource being renamed.
fn name_attribute_ranges(text: &str, old: &str) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    if old.is_empty() {
        return ranges;
    }
    let pattern = "name=\"";
    let mut search = 0;
    while let Some(relative) = text[search..].find(pattern) {
        let attribute = search + relative;
        let value_start = attribute + pattern.len();
        let value_end = value_start + old.len();
        let separated = attribute > 0 && text.as_bytes()[attribute - 1].is_ascii_whitespace();
        let exact_value = text[value_start..].starts_with(old)
            && text.as_bytes().get(value_end) == Some(&b'"');
        if separated && exact_value && inside_start_tag(text, attribute) {
            ranges.push((value_start, value_end));
            search = value_end + 1;
        } else {
            search = attribute + 1;
        }
    }
    ranges
}

/// Whether `position` is between a start tag's `<` and its closing `>`.
fn inside_start_tag(text: &str, position: usize) -> bool {
    let Some(open) = text[..position].rfind('<') else {
        return false;
    };
    let closed = text[..position].rfind('>').map_or(true, |close| open > close);
    // `</`, `<!` and `<?` are not start tags; only `<tag` opens attributes.
    closed
        && text[open + 1..]
            .chars()
            .next()
            .map_or(false, |c| c.is_ascii_alphabetic())
}

/// Replace sorted, non-overlapping byte ranges with `replacement`.
///
/// Returns the new text and how many ranges were applied.
fn replace_ranges(text: &str, ranges: &[(usize, usize)], replacement: &str) -> (String, usize) {
    let mut renamed = String::with_capacity(text.len());
    let mut cursor = 0;
    let mut count = 0;
    for &(start, end) in ranges {
        // An overlap means two patterns claimed the same text; the first
        // claim wins so the output never repeats a replacement.
        if start < cursor || end > text.len() {
            continue;
        }
        renamed.push_str(&text[cursor..start]);
        renamed.push_str(replacement);
        cursor = end;
        count += 1;
    }
    renamed.push_str(&text[cursor..]);
    (renamed, count)
}

/// Split `path` into resource folder kind, file stem and extension.
///
/// Both separators are accepted because Gradle emits `/` while Windows
/// dialogs and tests may hand over `\`. Deeper nesting under `res/` is not a
/// resource file, matching how aapt lays out resource directories.
fn resource_file(path: &str) -> Option<(&str, &str, &str)> {
    let segments: Vec<&str> = path
        .split(|c| c == '/' || c == '\\')
        .filter(|segment| !segment.is_empty())
        .collect();
    let res = segments.iter().position(|segment| *segment == "res")?;
    let folder = *segments.get(res + 1)?;
    let file = *segments.get(res + 2)?;
    if segments.len() != res + 3 {
        return None;
    }
    let kind = folder.split('-').next().unwrap_or(folder);
    let (stem, extension) = file.rsplit_once('.')?;
    if stem.is_empty() {
        return None;
    }
    Some((kind, stem, extension))
}

/// Whether an extension denotes a file resource Android can rename.
fn is_resource_extension(extension: &str) -> bool {
    RESOURCE_EXTENSIONS
        .iter()
        .any(|known| extension.eq_ignore_ascii_case(known))
}

/// Whether `path` names an Android manifest.
fn is_manifest(path: &str) -> bool {
    path.rsplit(|c| c == '/' || c == '\\')
        .next()
        .map_or(false, |name| name.eq_ignore_ascii_case("AndroidManifest.xml"))
}

/// Whether `path` is XML text handled by [`rename_in_xml`].
fn is_xml_path(path: &str) -> bool {
    path.rsplit_once('.')
        .map_or(false, |(_, extension)| extension.eq_ignore_ascii_case("xml"))
}

/// Characters that can continue a resource name or identifier.
fn is_name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build the `(path, text)` slice that the public functions expect.
    fn files<'a>(entries: &[(&str, &'a str)]) -> Vec<(String, &'a str)> {
        entries
            .iter()
            .map(|&(path, text)| (path.to_string(), text))
            .collect()
    }

    #[test]
    fn xml_reference_found_and_renamed() {
        let entries = [(
            "app/src/main/res/layout/main.xml",
            "<TextView android:text=\"@string/old\" />",
        )];
        let references = find_references(&files(&entries), "string", "old");
        assert_eq!(references.len(), 1);
        assert_eq!(references[0].kind, "xml");
        assert_eq!(references[0].line, 1);

        let (text, count) = rename_in_xml(entries[0].1, "string", "old", "new");
        assert_eq!(text, "<TextView android:text=\"@string/new\" />");
        assert_eq!(count, 1);
    }

    #[test]
    fn xml_declaration_attribute_renamed() {
        let text = "<resources>\n    <string name=\"old\">Hi</string>\n</resources>";
        let (renamed, count) = rename_in_xml(text, "string", "old", "new");
        assert_eq!(
            renamed,
            "<resources>\n    <string name=\"new\">Hi</string>\n</resources>"
        );
        assert_eq!(count, 1);
    }

    #[test]
    fn android_name_attribute_is_not_a_resource_name() {
        let text = "<service android:name=\"old\" />";
        let (renamed, count) = rename_in_xml(text, "string", "old", "new");
        assert_eq!(renamed, text);
        assert_eq!(count, 0);
    }

    #[test]
    fn code_reference_renamed() {
        let text = "val label = getString(R.string.old)";
        let (renamed, count) = rename_in_code(text, "string", "old", "new");
        assert_eq!(renamed, "val label = getString(R.string.new)");
        assert_eq!(count, 1);
    }

    #[test]
    fn code_longer_name_untouched() {
        let (renamed, count) = rename_in_code("R.string.older R.string.old", "string", "old", "new");
        assert_eq!(renamed, "R.string.older R.string.new");
        assert_eq!(count, 1);
    }

    #[test]
    fn manifest_reference_counted_as_manifest() {
        let entries = [(
            "app/src/main/AndroidManifest.xml",
            "<application android:label=\"@string/old\" />",
        )];
        let references = find_references(&files(&entries), "string", "old");
        assert_eq!(references.len(), 1);
        assert_eq!(references[0].kind, "manifest");
    }

    #[test]
    fn file_resource_reference_and_rename() {
        let entries = [("app/src/main/res/drawable/old.png", "")];
        let references = find_references(&files(&entries), "drawable", "old");
        assert_eq!(references.len(), 1);
        assert_eq!(references[0].kind, "file");
        assert_eq!(references[0].line, 0);

        assert_eq!(
            rename_file("app/src/main/res/drawable/old.png", "drawable", "old", "new"),
            Some("app/src/main/res/drawable/new.png".to_string())
        );
        // Wrong type folder or a longer name must not rename the file.
        assert_eq!(
            rename_file("app/src/main/res/drawable/old.png", "string", "old", "new"),
            None
        );
        assert_eq!(
            rename_file("app/src/main/res/drawable/old.png", "drawable", "older", "new"),
            None
        );
    }

    #[test]
    fn unrelated_longer_name_untouched() {
        let (text, count) = rename_in_xml("@string/older @string/old", "string", "old", "new");
        assert_eq!(text, "@string/older @string/new");
        assert_eq!(count, 1);
        assert!(find_references(&files(&[("a.xml", "@string/older")]), "string", "old").is_empty());
    }

    #[test]
    fn plan_produces_line_edits_and_file_edit() {
        let entries = [
            (
                "res/layout/main.xml",
                "<ImageView android:src=\"@drawable/old\" />",
            ),
            ("src/Main.kt", "val x = R.drawable.old"),
            ("res/drawable/old.png", ""),
        ];
        let edits = plan(&files(&entries), "drawable", "old", "new");
        assert_eq!(edits.len(), 3);
        assert_eq!(edits[0].path, "res/layout/main.xml");
        assert_eq!(edits[0].line, 1);
        assert_eq!(
            edits[0].after,
            "<ImageView android:src=\"@drawable/new\" />"
        );
        assert_eq!(edits[1].path, "src/Main.kt");
        assert_eq!(edits[1].after, "val x = R.drawable.new");
        assert_eq!(edits[2].line, 0);
        assert_eq!(edits[2].before, "res/drawable/old.png");
        assert_eq!(edits[2].after, "res/drawable/new.png");
    }

    #[test]
    fn duplicate_files_are_deduped() {
        let entries = [("a.xml", "@string/old"), ("a.xml", "@string/old")];
        let references = find_references(&files(&entries), "string", "old");
        assert_eq!(references.len(), 1);
    }

    #[test]
    fn references_sorted_by_path_then_line() {
        let entries = [
            ("b.xml", "@string/old"),
            ("a.xml", "@string/old\n@string/old"),
        ];
        let references = find_references(&files(&entries), "string", "old");
        assert_eq!(references.len(), 3);
        assert_eq!(references[0].path, "a.xml");
        assert_eq!(references[0].line, 1);
        assert_eq!(references[1].line, 2);
        assert_eq!(references[2].path, "b.xml");
    }

    #[test]
    fn no_matches_leave_everything_alone() {
        let entries = [("a.xml", "<TextView />"), ("b.kt", "val x = 1")];
        assert!(find_references(&files(&entries), "string", "old").is_empty());
        assert!(plan(&files(&entries), "string", "old", "new").is_empty());
        let (text, count) = rename_in_xml("<TextView />", "string", "old", "new");
        assert_eq!(text, "<TextView />");
        assert_eq!(count, 0);
    }
}
