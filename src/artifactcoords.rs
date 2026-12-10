//! Maven/Gradle dependency coordinates for the dependency views.
//!
//! Dependency lists are full of `group:artifact:version[:classifier]` strings.
//! The views need to show them, dedupe the same artifact across versions and
//! sort versions the way a person reads them (`1.10` after `1.9`), so the
//! parsing and comparison rules live here instead of in the UI.

use std::cmp::Ordering;

/// One dependency coordinate, with the optional trailing Maven fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Coordinates {
    pub group: String,
    pub artifact: String,
    pub version: Option<String>,
    pub classifier: Option<String>,
}

/// Parse `group:artifact`, `group:artifact:version` or
/// `group:artifact:version:classifier`.
///
/// Whitespace around the whole entry and around each field is ignored, since
/// coordinates copied out of Gradle files are often aligned with spaces.
/// Entries without a non-empty group and artifact are rejected: they cannot
/// identify a dependency in the view.
pub fn parse(text: &str) -> Option<Coordinates> {
    let fields: Vec<&str> = text.split(':').map(str::trim).collect();

    // The supported notation has two to four fields. More fields are a
    // different Maven shape (packaging or extension) that this view cannot
    // represent, so reject them rather than silently dropping information.
    if fields.len() < 2 || fields.len() > 4 {
        return None;
    }

    let group = fields[0];
    let artifact = fields[1];
    if group.is_empty() || artifact.is_empty() {
        return None;
    }

    // Empty optional fields are treated as absent so `g:a:` is the same as
    // `g:a`; the classifier keeps its fourth-field position when present.
    let optional = |index: usize| {
        fields
            .get(index)
            .copied()
            .filter(|field| !field.is_empty())
            .map(str::to_string)
    };

    Some(Coordinates {
        group: group.to_string(),
        artifact: artifact.to_string(),
        version: optional(2),
        classifier: optional(3),
    })
}

/// Render a coordinate as `group:artifact:version[:classifier]`.
pub fn display(coords: &Coordinates) -> String {
    let mut text = format!("{}:{}", coords.group, coords.artifact);

    // The classifier occupies the fourth field, so keep the version slot even
    // when it is empty: `g:a::debug` must not collapse to `g:a:debug`, where
    // `debug` would read back as a version.
    if coords.version.is_some() || coords.classifier.is_some() {
        text.push(':');
        text.push_str(coords.version.as_deref().unwrap_or(""));
    }
    if let Some(classifier) = &coords.classifier {
        text.push(':');
        text.push_str(classifier);
    }

    text
}

/// True when both coordinates name the same artifact, regardless of version.
///
/// The dependency view uses this to collapse `core:1.0` and `core:2.0` into a
/// single row while keeping the versions available underneath it.
pub fn same_artifact(a: &Coordinates, b: &Coordinates) -> bool {
    a.group == b.group && a.artifact == b.artifact
}

/// Order coordinates by group, artifact, then version.
///
/// A missing version sorts first; concrete versions compare segment by
/// segment so `1.9 < 1.10` instead of the lexical `"1.10" < "1.9"`.
pub fn compare(a: &Coordinates, b: &Coordinates) -> Ordering {
    a.group
        .cmp(&b.group)
        .then_with(|| a.artifact.cmp(&b.artifact))
        .then_with(|| match (&a.version, &b.version) {
            (None, None) => Ordering::Equal,
            (None, Some(_)) => Ordering::Less,
            (Some(_), None) => Ordering::Greater,
            (Some(left), Some(right)) => compare_versions(left, right),
        })
}

/// Compare two version strings, treating digit runs as numbers.
fn compare_versions(a: &str, b: &str) -> Ordering {
    let mut a_cursor = 0;
    let mut b_cursor = 0;

    loop {
        let left = next_version_part(a, &mut a_cursor);
        let right = next_version_part(b, &mut b_cursor);

        let ordering = match (left, right) {
            (None, None) => return Ordering::Equal,
            // A version that is a prefix of another is the smaller one, so
            // `1.0` sorts before `1.0.1`.
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some((left, left_numeric)), Some((right, right_numeric))) => {
                if left_numeric && right_numeric {
                    compare_numeric(left, right)
                } else {
                    left.cmp(right)
                }
            }
        };

        if ordering != Ordering::Equal {
            return ordering;
        }
    }
}

/// Return the next run of digits or non-digits, and whether it is numeric.
fn next_version_part<'a>(text: &'a str, cursor: &mut usize) -> Option<(&'a str, bool)> {
    let bytes = text.as_bytes();
    let start = *cursor;
    if start >= bytes.len() {
        return None;
    }

    let numeric = bytes[start].is_ascii_digit();
    let mut end = start + 1;
    while end < bytes.len() && bytes[end].is_ascii_digit() == numeric {
        end += 1;
    }
    *cursor = end;

    Some((&text[start..end], numeric))
}

/// Compare two digit runs by value without parsing them into an integer.
fn compare_numeric(a: &str, b: &str) -> Ordering {
    // Leading zeroes do not change the value; after trimming, a longer run is
    // a larger number. This also handles versions too big for any integer.
    let a = a.trim_start_matches('0');
    let b = b.trim_start_matches('0');

    a.len().cmp(&b.len()).then_with(|| a.cmp(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_three_forms() {
        let bare = parse("com.example:core").unwrap();
        assert_eq!(bare.group, "com.example");
        assert_eq!(bare.artifact, "core");
        assert_eq!(bare.version, None);
        assert_eq!(bare.classifier, None);

        let versioned = parse("com.example:core:1.2.3").unwrap();
        assert_eq!(versioned.version.as_deref(), Some("1.2.3"));
        assert_eq!(versioned.classifier, None);

        let classified = parse(" com.example : core : 1.2.3 : debug ").unwrap();
        assert_eq!(classified.group, "com.example");
        assert_eq!(classified.artifact, "core");
        assert_eq!(classified.version.as_deref(), Some("1.2.3"));
        assert_eq!(classified.classifier.as_deref(), Some("debug"));
    }

    #[test]
    fn rejects_entries_without_group_and_artifact() {
        for text in [
            "",
            "   ",
            "core",
            ":core",
            "com.example:",
            "com.example::1.0",
            "::::",
            "com.example:core:1.0:debug:extra",
        ] {
            assert!(parse(text).is_none(), "accepted {text:?}");
        }
    }

    #[test]
    fn displays_with_and_without_classifier() {
        let plain = Coordinates {
            group: "com.example".into(),
            artifact: "core".into(),
            version: Some("1.2.3".into()),
            classifier: None,
        };
        assert_eq!(display(&plain), "com.example:core:1.2.3");

        let classified = Coordinates {
            classifier: Some("debug".into()),
            ..plain
        };
        assert_eq!(display(&classified), "com.example:core:1.2.3:debug");

        let bare = Coordinates {
            group: "com.example".into(),
            artifact: "core".into(),
            version: None,
            classifier: None,
        };
        assert_eq!(display(&bare), "com.example:core");
    }

    #[test]
    fn same_artifact_ignores_version() {
        let old = parse("com.example:core:1.0").unwrap();
        let new = parse("com.example:core:2.0").unwrap();
        let other = parse("com.example:other:2.0").unwrap();

        assert!(same_artifact(&old, &new));
        assert!(!same_artifact(&old, &other));
    }

    #[test]
    fn versions_compare_numerically() {
        let none = parse("g:a").unwrap();
        let nine = parse("g:a:1.9").unwrap();
        let ten = parse("g:a:1.10").unwrap();

        // A missing version sorts before any concrete one.
        assert_eq!(compare(&none, &nine), Ordering::Less);

        // The whole point of numeric runs: 1.10 comes after 1.9.
        assert_eq!(compare(&nine, &ten), Ordering::Less);
        assert_eq!(compare(&ten, &nine), Ordering::Greater);

        let two = parse("g:a:2.0").unwrap();
        let ten_major = parse("g:a:10.0").unwrap();
        assert_eq!(compare(&two, &ten_major), Ordering::Less);
    }
}
