//! External documentation mappings: library versions to API reference sites.
//!
//! Projects pin one documentation base URL per library version, stored as
//! `library:version = url` lines. When a symbol is opened the editor needs the
//! matching class page, so the parsing, lookup and URL building rules live
//! here instead of in the UI.

/// One library version and the documentation base URL that covers it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryDoc {
    pub library: String,
    pub version: String,
    pub base_url: String,
}

/// Parse `library:version = url` mappings, skipping comments and blanks.
///
/// The version is the last colon-separated field, so library names may keep
/// their own colons (`androidx.core:core-ktx:1.12.0`). Repeated
/// (library, version) pairs are collapsed to the first mapping, and the result
/// is sorted by library then version so callers see a stable order.
pub fn parse(text: &str) -> Vec<LibraryDoc> {
    let mut docs = Vec::new();

    for line in text.lines() {
        let line = line.trim();
        // Whole-line comments and empty lines carry no mapping.
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }

        // A URL may contain '=', so only the first one separates key and URL.
        let Some((key, url)) = line.split_once('=') else {
            continue;
        };
        let url = url.trim();

        let Some((library, version)) = key.trim().rsplit_once(':') else {
            continue;
        };
        let library = library.trim();
        let version = version.trim();
        // A mapping without all three parts cannot be resolved later.
        if library.is_empty() || version.is_empty() || url.is_empty() {
            continue;
        }

        docs.push(LibraryDoc {
            library: library.to_string(),
            version: version.to_string(),
            base_url: url.to_string(),
        });
    }

    // The stable sort keeps the first mapping of a duplicate pair first, and
    // the dedupe drops the later copies.
    docs.sort_by(|a, b| {
        a.library
            .cmp(&b.library)
            .then_with(|| a.version.cmp(&b.version))
    });
    docs.dedup_by(|a, b| a.library == b.library && a.version == b.version);

    docs
}

/// Split a Maven coordinate (`group:artifact:version`) into the library and
/// version keys used by the mapping text.
///
/// The version is the last segment, matching [`parse`]. Both sides must be
/// non-empty, so an incomplete coordinate is rejected instead of half-used.
pub fn split_coordinate(coordinate: &str) -> Option<(String, String)> {
    let (library, version) = coordinate.trim().rsplit_once(':')?;
    let library = library.trim();
    let version = version.trim();
    if library.is_empty() || version.is_empty() {
        return None;
    }
    Some((library.to_string(), version.to_string()))
}

/// Find the mapping for a library and version.
///
/// The exact version wins because a symbol opened from a project should link
/// to the docs that project actually depends on. If that version is not
/// mapped, the highest version of the same library is used (string order, so
/// the choice is deterministic without knowing the version scheme).
pub fn resolve<'a>(docs: &'a [LibraryDoc], library: &str, version: &str) -> Option<&'a LibraryDoc> {
    if let Some(doc) = docs
        .iter()
        .find(|doc| doc.library == library && doc.version == version)
    {
        return Some(doc);
    }

    docs.iter()
        .filter(|doc| doc.library == library)
        .max_by(|a, b| a.version.cmp(&b.version))
}

/// Build the class page URL, e.g. `.../widget/RecyclerView$Holder.html`.
///
/// Dots are package separators, while `$` is kept because inner classes are
/// published as `Outer$Inner.html` pages on the reference site.
pub fn class_url(doc: &LibraryDoc, class: &str) -> String {
    format!(
        "{}{}.html",
        base_with_slash(&doc.base_url),
        class.replace('.', "/")
    )
}

/// Build the package overview URL, with the trailing slash the site expects.
pub fn package_url(doc: &LibraryDoc, package: &str) -> String {
    let mut url = base_with_slash(&doc.base_url);
    url.push_str(&package.replace('.', "/"));
    if !url.ends_with('/') {
        url.push('/');
    }
    url
}

/// Check that a mapping has the parts a URL can be built from.
pub fn validate(doc: &LibraryDoc) -> Result<(), String> {
    if doc.library.trim().is_empty() {
        return Err("library is empty".to_string());
    }
    if doc.version.trim().is_empty() {
        return Err("version is empty".to_string());
    }
    // Only web URLs make sense as a documentation base.
    if !doc.base_url.starts_with("http://") && !doc.base_url.starts_with("https://") {
        return Err(format!("base url is not http(s): {}", doc.base_url));
    }
    Ok(())
}

/// One-line overview: mappings and the distinct libraries they cover.
pub fn summary(docs: &[LibraryDoc]) -> String {
    // Mappings are per version, but the library count must not double-count
    // different versions of the same library.
    let mut libraries: Vec<&str> = docs.iter().map(|doc| doc.library.as_str()).collect();
    libraries.sort_unstable();
    libraries.dedup();

    format!(
        "{} mapping(s) for {} librar(ies)",
        docs.len(),
        libraries.len()
    )
}

/// Return the base URL with exactly one trailing slash.
///
/// Hand-written mappings often omit the slash; joining without it would
/// produce `.../referenceandroidx/...` instead of a valid page URL.
fn base_with_slash(base: &str) -> String {
    if base.ends_with('/') {
        base.to_string()
    } else {
        format!("{base}/")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(library: &str, version: &str, base_url: &str) -> LibraryDoc {
        LibraryDoc {
            library: library.to_string(),
            version: version.to_string(),
            base_url: base_url.to_string(),
        }
    }

    #[test]
    fn parses_mappings_sorted_and_skips_comments() {
        let docs = parse(
            "\
# pinned references
z.example:widget:2.0.0 = https://example.com/widget/

androidx.core:core-ktx:1.12.0 = https://developer.android.com/reference/kotlin/androidx/core/
",
        );

        assert_eq!(docs.len(), 2);
        assert_eq!(
            docs[0],
            doc(
                "androidx.core:core-ktx",
                "1.12.0",
                "https://developer.android.com/reference/kotlin/androidx/core/"
            )
        );
        assert_eq!(
            docs[1],
            doc("z.example:widget", "2.0.0", "https://example.com/widget/")
        );
    }

    #[test]
    fn dedupes_same_library_and_version() {
        let docs = parse(
            "\
a.example:core:1.0 = https://first.example/
a.example:core:1.0 = https://second.example/
a.example:core:2.0 = https://second.example/
",
        );

        assert_eq!(docs.len(), 2);
        // The first mapping of a pair wins; the repeated line is dropped.
        assert_eq!(docs[0].base_url, "https://first.example/");
        assert_eq!(docs[1].version, "2.0");
    }

    #[test]
    fn splits_a_maven_coordinate() {
        assert_eq!(
            split_coordinate("androidx.core:core-ktx:1.12.0"),
            Some((
                "androidx.core:core-ktx".to_string(),
                "1.12.0".to_string()
            ))
        );
        assert_eq!(split_coordinate("no-colon"), None);
        assert_eq!(split_coordinate(":1.0"), None);
        assert_eq!(split_coordinate("a.example:core:"), None);
    }

    #[test]
    fn resolves_exact_version_first() {
        let docs = vec![
            doc("a.example:core", "1.0", "https://one.example/"),
            doc("a.example:core", "2.0", "https://two.example/"),
        ];

        let found = resolve(&docs, "a.example:core", "1.0").unwrap();
        assert_eq!(found.base_url, "https://one.example/");
    }

    #[test]
    fn resolves_newest_version_as_fallback() {
        let docs = vec![
            doc("a.example:core", "1.0", "https://one.example/"),
            doc("a.example:core", "2.0", "https://two.example/"),
            doc("b.example:widget", "9.0", "https://nine.example/"),
        ];

        // An unknown version falls back within the same library only.
        let found = resolve(&docs, "a.example:core", "3.0").unwrap();
        assert_eq!(found.version, "2.0");
    }

    #[test]
    fn resolves_nothing_for_unknown_library() {
        let docs = vec![doc("a.example:core", "1.0", "https://one.example/")];

        assert!(resolve(&docs, "b.example:widget", "1.0").is_none());
        assert!(resolve(&[], "a.example:core", "1.0").is_none());
    }

    #[test]
    fn class_url_keeps_inner_class() {
        // The base URL deliberately lacks the trailing slash the join needs.
        let mapping = doc(
            "androidx.core:core-ktx",
            "1.12.0",
            "https://example.com/reference",
        );

        assert_eq!(
            class_url(&mapping, "androidx.core.widget.RecyclerView$ViewHolder"),
            "https://example.com/reference/androidx/core/widget/RecyclerView$ViewHolder.html"
        );
    }

    #[test]
    fn package_url_ends_with_slash() {
        let mapping = doc(
            "androidx.core:core-ktx",
            "1.12.0",
            "https://example.com/reference/",
        );

        assert_eq!(
            package_url(&mapping, "androidx.core.widget"),
            "https://example.com/reference/androidx/core/widget/"
        );
    }

    #[test]
    fn validate_rejects_bad_url() {
        assert!(validate(&doc("a.example:core", "1.0", "ftp://example.com/docs/")).is_err());
        assert!(validate(&doc("", "1.0", "https://example.com/")).is_err());
        assert!(validate(&doc("a.example:core", "", "https://example.com/")).is_err());
        assert!(validate(&doc("a.example:core", "1.0", "https://example.com/")).is_ok());
    }

    #[test]
    fn summary_counts_mappings_and_libraries() {
        let docs = vec![
            doc("a.example:core", "1.0", "https://one.example/"),
            doc("a.example:core", "2.0", "https://two.example/"),
            doc("b.example:widget", "1.0", "https://three.example/"),
        ];

        assert_eq!(summary(&docs), "3 mapping(s) for 2 librar(ies)");
    }

    #[test]
    fn empty_input_has_no_mappings() {
        assert!(parse("").is_empty());
        assert!(parse("# only a comment\n\n").is_empty());
        assert_eq!(summary(&[]), "0 mapping(s) for 0 librar(ies)");
        assert!(resolve(&[], "a.example:core", "1.0").is_none());
    }
}
