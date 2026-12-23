//! Resource overlay provenance.
//!
//! Android merges the resource directories of several source sets - `main`,
//! each flavor, each build type and their combination - and the most specific
//! source set wins. This module lists every competing version of one resource
//! and names the winner for a flavor/build-type pair.
//!
//! It is standalone on purpose: only `std`, no crate references, so it also
//! compiles as its own crate root and can be tested in isolation.

/// Resource directory types that can appear below `res/`.
const RES_TYPES: &[&str] = &[
    "anim",
    "animator",
    "color",
    "drawable",
    "font",
    "interpolator",
    "layout",
    "menu",
    "mipmap",
    "navigation",
    "raw",
    "transition",
    "values",
    "xml",
];

/// One declared version of a resource, tagged with where it came from.
pub struct Resource {
    pub kind: String,
    pub name: String,
    pub source_set: String,
    pub path: String,
}

/// Collect resources from values XML entries and res files.
///
/// `files` pairs every path with its text; only files below a `res/<type>`
/// directory contribute. Values files yield one [`Resource`] per named XML
/// entry, other resource files one per file. The result is sorted by kind,
/// name, source set and path so callers see a stable catalog.
pub fn parse(files: &[(String, &str)]) -> Vec<Resource> {
    let mut resources = Vec::new();
    for (path, text) in files {
        // Windows callers pass `\`; the overlay model speaks `/`.
        let normalized = path.replace('\\', "/");
        let Some((dir, rest)) = resource_dir(&normalized) else {
            continue;
        };
        let kind = type_of_dir(dir);
        let source_set = source_set_of(&normalized);
        if kind == "values" {
            for (entry_kind, name) in xml_entries(text) {
                resources.push(Resource {
                    kind: entry_kind,
                    name,
                    source_set: source_set.clone(),
                    path: path.clone(),
                });
            }
        } else if let Some(name) = file_name(rest) {
            resources.push(Resource {
                kind: kind.to_string(),
                name,
                source_set,
                path: path.clone(),
            });
        }
    }
    resources.sort_by(|a, b| {
        (&a.kind, &a.name, &a.source_set, &a.path).cmp(&(&b.kind, &b.name, &b.source_set, &b.path))
    });
    resources
}

/// How specific a source set is for a variant.
///
/// The combined variant source set is most specific, then the build type, the
/// flavor, `main` and finally tests, which never ship. Unknown source sets rank
/// with tests so they can never win by accident.
pub fn priority(source_set: &str, flavor: &str, build_type: &str) -> u8 {
    let set = source_set.to_ascii_lowercase();
    if !flavor.is_empty()
        && !build_type.is_empty()
        && set == format!("{flavor}{build_type}").to_ascii_lowercase()
    {
        return 4;
    }
    if !build_type.is_empty() && set == build_type.to_ascii_lowercase() {
        return 3;
    }
    if !flavor.is_empty() && set == flavor.to_ascii_lowercase() {
        return 2;
    }
    if set == "main" {
        return 1;
    }
    0
}

/// All competing versions of one resource, sorted by source set then path.
pub fn candidates<'a>(resources: &'a [Resource], kind: &str, name: &str) -> Vec<&'a Resource> {
    let mut matches: Vec<&Resource> = resources
        .iter()
        .filter(|resource| resource.kind == kind && resource.name == name)
        .collect();
    matches.sort_by(|a, b| (&a.source_set, &a.path).cmp(&(&b.source_set, &b.path)));
    matches
}

/// The version Android would pick for `flavor`/`build_type`.
///
/// Highest [`priority`] wins; equal priorities are broken by the
/// lexicographically smallest path so the answer is deterministic.
pub fn winner<'a>(
    resources: &'a [Resource],
    kind: &str,
    name: &str,
    flavor: &str,
    build_type: &str,
) -> Option<&'a Resource> {
    let mut best: Option<&Resource> = None;
    for resource in candidates(resources, kind, name) {
        let rank = priority(&resource.source_set, flavor, build_type);
        best = match best {
            None => Some(resource),
            Some(current) => {
                let current_rank = priority(&current.source_set, flavor, build_type);
                if rank > current_rank || (rank == current_rank && resource.path < current.path) {
                    Some(resource)
                } else {
                    Some(current)
                }
            }
        };
    }
    best
}

/// One-line catalog overview, e.g. `12 resource(s), 3 with competing versions`.
pub fn summary(resources: &[Resource]) -> String {
    let mut counts: std::collections::BTreeMap<(&str, &str), usize> =
        std::collections::BTreeMap::new();
    for resource in resources {
        *counts
            .entry((resource.kind.as_str(), resource.name.as_str()))
            .or_insert(0) += 1;
    }
    let competing = counts.values().filter(|&&count| count > 1).count();
    format!(
        "{} resource(s), {competing} with competing versions",
        resources.len()
    )
}

/// First `res/<type>` segment and everything after it.
fn resource_dir(path: &str) -> Option<(&str, &str)> {
    let mut start = 0;
    for segment in path.split('/') {
        if RES_TYPES.contains(&type_of_dir(segment)) {
            let rest = path.get(start + segment.len() + 1..).unwrap_or("");
            return Some((segment, rest));
        }
        start += segment.len() + 1;
    }
    None
}

/// `drawable-hdpi` names the `drawable` type; the qualifier is irrelevant here.
fn type_of_dir(segment: &str) -> &str {
    segment.split('-').next().unwrap_or(segment)
}

/// Resource name of a file below a res type directory.
fn file_name(rest: &str) -> Option<String> {
    let file = rest.rsplit('/').find(|segment| !segment.is_empty())?;
    let stem = match file.rsplit_once('.') {
        Some((stem, _extension)) => stem,
        None => file,
    };
    // Nine-patch drawables are `name.9.png`; the resource is still `name`.
    Some(stem.strip_suffix(".9").unwrap_or(stem).to_string())
}

/// Source set named by the path.
///
/// The `src/<sourceSet>/...` layout is the general rule, so a combined set such
/// as `freeDebug` is recognized even though only the common four are known by
/// name. A res path that names no source set behaves like `main`. Only the
/// segment directly after `src` counts: a directory that happens to be called
/// `main` elsewhere in the path must not mask the real overlay.
fn source_set_of(path: &str) -> String {
    let mut after_src: Option<&str> = None;
    let mut previous = "";
    for segment in path.split('/') {
        if previous.eq_ignore_ascii_case("src") && !segment.is_empty() {
            after_src.get_or_insert(segment);
        }
        previous = segment;
    }
    after_src
        .map(|segment| segment.to_ascii_lowercase())
        .unwrap_or_else(|| "main".to_string())
}

/// Named entries of a values XML file as `(kind, name)` pairs.
///
/// A full XML parser is overkill for values files, so this scans tags, skips
/// comments, closing tags and declarations, and reads the attributes of each
/// opening tag. `<item type="...">` names the real resource type.
fn xml_entries(text: &str) -> Vec<(String, String)> {
    let bytes = text.as_bytes();
    let mut entries = Vec::new();
    let mut index = 0;
    while let Some(offset) = text[index..].find('<') {
        index += offset + 1;
        match bytes.get(index) {
            // Closing tags and processing instructions carry no resource.
            Some(&b'/') | Some(&b'?') => continue,
            Some(&b'!') => {
                // Skip a whole comment, otherwise tags inside it would parse.
                if text[index..].starts_with("!--") {
                    if let Some(end) = text[index..].find("-->") {
                        index += end + 3;
                    }
                }
                continue;
            }
            _ => {}
        }
        let name_start = index;
        while index < bytes.len() && is_tag_byte(bytes[index]) {
            index += 1;
        }
        let tag = &text[name_start..index];
        if tag.is_empty() {
            continue;
        }
        // Attributes run to the closing `>`, but a quoted `>` is just text.
        let attrs_start = index;
        let mut quote = 0u8;
        while index < bytes.len() {
            let byte = bytes[index];
            if quote != 0 {
                if byte == quote {
                    quote = 0;
                }
            } else if byte == b'"' || byte == b'\'' {
                quote = byte;
            } else if byte == b'>' {
                break;
            }
            index += 1;
        }
        let attrs = &text[attrs_start..index];
        index = (index + 1).min(text.len());
        let Some(name) = attribute(attrs, "name") else {
            continue;
        };
        let kind = if tag == "item" {
            attribute(attrs, "type").unwrap_or_else(|| tag.to_string())
        } else {
            tag.to_string()
        };
        entries.push((kind, name));
    }
    entries
}

/// Value of one attribute in an opening tag's attribute text.
fn attribute(attrs: &str, wanted: &str) -> Option<String> {
    let bytes = attrs.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        while index < bytes.len() && (bytes[index].is_ascii_whitespace() || bytes[index] == b'/') {
            index += 1;
        }
        let name_start = index;
        while index < bytes.len() && is_attr_name_byte(bytes[index]) {
            index += 1;
        }
        let name = &attrs[name_start..index];
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if bytes.get(index) != Some(&b'=') {
            // Not `name=value`; step past what was read so the loop advances.
            if index == name_start {
                index += 1;
            }
            continue;
        }
        index += 1;
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        let quote = match bytes.get(index) {
            Some(&quote) if quote == b'"' || quote == b'\'' => quote,
            _ => continue,
        };
        index += 1;
        let value_start = index;
        while index < bytes.len() && bytes[index] != quote {
            index += 1;
        }
        let value = &attrs[value_start..index];
        index = (index + 1).min(bytes.len());
        if name == wanted {
            return Some(value.to_string());
        }
    }
    None
}

fn is_tag_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.')
}

fn is_attr_name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b':' | b'.')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file<'a>(path: &str, text: &'a str) -> (String, &'a str) {
        (path.to_string(), text)
    }

    fn res(kind: &str, name: &str, source_set: &str, path: &str) -> Resource {
        Resource {
            kind: kind.to_string(),
            name: name.to_string(),
            source_set: source_set.to_string(),
            path: path.to_string(),
        }
    }

    #[test]
    fn parse_reads_values_entries_and_res_files() {
        let files = [
            file(
                "src/main/res/values/strings.xml",
                r#"<resources><!-- <string name="gone">x</string> -->
                   <string name="app_name">Demo</string>
                   <color name="brand">#ff0000</color></resources>"#,
            ),
            file("src/main/res/drawable-hdpi/icon.png", ""),
            file("src/main/res/mipmap-anydpi-v26/ic_launcher.9.png", ""),
        ];
        let parsed = parse(&files);
        let entries: Vec<(&str, &str)> = parsed
            .iter()
            .map(|resource| (resource.kind.as_str(), resource.name.as_str()))
            .collect();
        assert!(entries.contains(&("string", "app_name")));
        assert!(entries.contains(&("color", "brand")));
        assert!(entries.contains(&("drawable", "icon")));
        assert!(entries.contains(&("mipmap", "ic_launcher")));
        assert!(!entries.contains(&("string", "gone")));
        // parse promises a sorted catalog.
        assert!(parsed.windows(2).all(|pair| {
            (
                &pair[0].kind,
                &pair[0].name,
                &pair[0].source_set,
                &pair[0].path,
            ) <= (
                &pair[1].kind,
                &pair[1].name,
                &pair[1].source_set,
                &pair[1].path,
            )
        }));
    }

    #[test]
    fn source_set_comes_from_the_path_segment() {
        let xml = r#"<string name="title">x</string>"#;
        let files = [
            file("src/main/res/values/strings.xml", xml),
            file("src/debug/res/values/strings.xml", xml),
            file("src/free/res/values/strings.xml", xml),
            file("src/test/res/values/strings.xml", xml),
            file("src/freeDebug/res/values/strings.xml", xml),
            file("res/drawable/icon.png", ""),
        ];
        let parsed = parse(&files);
        let strings: Vec<&str> = parsed
            .iter()
            .filter(|resource| resource.kind == "string")
            .map(|resource| resource.source_set.as_str())
            .collect();
        assert_eq!(strings, ["debug", "free", "freedebug", "main", "test"]);
        let drawable = parsed
            .iter()
            .find(|resource| resource.kind == "drawable")
            .unwrap();
        assert_eq!(drawable.source_set, "main");
    }

    #[test]
    fn a_main_named_directory_does_not_mask_the_real_source_set() {
        let xml = r#"<string name="title">x</string>"#;
        let files = [file(
            "D:/work/main/app/src/free/res/values/strings.xml",
            xml,
        )];
        assert_eq!(parse(&files)[0].source_set, "free");
    }

    #[test]
    fn priority_ranks_each_source_set() {
        assert_eq!(priority("freedebug", "free", "debug"), 4);
        assert_eq!(priority("freeDebug", "free", "debug"), 4);
        assert_eq!(priority("debug", "free", "debug"), 3);
        assert_eq!(priority("free", "free", "debug"), 2);
        assert_eq!(priority("main", "free", "debug"), 1);
        assert_eq!(priority("test", "free", "debug"), 0);
        assert_eq!(priority("qa", "free", "debug"), 0);
    }

    #[test]
    fn candidates_lists_versions_sorted_by_source_set() {
        let resources = [
            res("string", "title", "main", "src/main/res/values/strings.xml"),
            res("string", "title", "free", "src/free/res/values/strings.xml"),
            res(
                "string",
                "title",
                "debug",
                "src/debug/res/values/strings.xml",
            ),
            res("string", "title", "test", "src/test/res/values/strings.xml"),
            res("string", "other", "main", "src/main/res/values/strings.xml"),
        ];
        let found: Vec<&str> = candidates(&resources, "string", "title")
            .iter()
            .map(|resource| resource.source_set.as_str())
            .collect();
        assert_eq!(found, ["debug", "free", "main", "test"]);
    }

    #[test]
    fn winner_picks_flavor_over_main() {
        let resources = [
            res("string", "title", "main", "src/main/res/values/strings.xml"),
            res("string", "title", "free", "src/free/res/values/strings.xml"),
        ];
        let chosen = winner(&resources, "string", "title", "free", "debug").unwrap();
        assert_eq!(chosen.source_set, "free");
        assert!(winner(&resources, "string", "missing", "free", "debug").is_none());
    }

    #[test]
    fn winner_breaks_priority_ties_by_path() {
        let resources = [
            res(
                "drawable",
                "icon",
                "main",
                "src/main/res/drawable-xhdpi/icon.png",
            ),
            res(
                "drawable",
                "icon",
                "main",
                "src/main/res/drawable-hdpi/icon.png",
            ),
        ];
        let chosen = winner(&resources, "drawable", "icon", "free", "debug").unwrap();
        assert_eq!(chosen.path, "src/main/res/drawable-hdpi/icon.png");
    }

    #[test]
    fn summary_counts_competing_groups() {
        let resources = [
            res("string", "title", "main", "a"),
            res("string", "title", "free", "b"),
            res("string", "subtitle", "main", "c"),
            res("drawable", "icon", "main", "d"),
        ];
        assert_eq!(
            summary(&resources),
            "4 resource(s), 1 with competing versions"
        );
    }

    #[test]
    fn empty_input_has_no_resources() {
        assert!(parse(&[]).is_empty());
        assert!(candidates(&[], "string", "title").is_empty());
        assert!(winner(&[], "string", "title", "free", "debug").is_none());
        assert_eq!(summary(&[]), "0 resource(s), 0 with competing versions");
    }
}
