//! Semantic-version comparison for Android toolchain versions.
//!
//! AGP, Kotlin and Gradle report versions as loose dotted strings ("8", "8.1",
//! "8.1.2", "v8.1.2-rc1"), not as strict semver. This module parses those forms
//! and applies semver precedence: numeric components first, then pre-release
//! ordering where a pre-release sorts below its release. Build metadata after
//! `+` is dropped because it never affects ordering.

use std::cmp::Ordering;

/// A parsed toolchain version. Omitted components are zero.
#[derive(Debug, Clone)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    /// Pre-release suffix without the leading `-`, e.g. `rc1` or `alpha.1`.
    pub pre: Option<String>,
}

/// Parse a toolchain version string.
///
/// Accepts an optional leading `v`, one to three numeric components and an
/// optional `-pre` suffix; anything after `+` is build metadata and ignored.
/// Returns `None` for text that is not a version at all.
pub fn parse(text: &str) -> Option<Version> {
    let text = text.trim();
    let text = text.strip_prefix('v').unwrap_or(text);

    // Drop build metadata first: it may itself contain '-', which would
    // otherwise be mistaken for the pre-release separator.
    let text = match text.split_once('+') {
        Some((version, _metadata)) => version,
        None => text,
    };

    let (core, pre) = match text.split_once('-') {
        Some((core, pre)) => {
            // A bare trailing '-' is malformed, not an empty pre-release.
            if pre.is_empty() {
                return None;
            }
            (core, Some(pre.to_string()))
        }
        None => (text, None),
    };

    let mut components = core.split('.');
    let major = parse_component(components.next()?)?;
    let minor = match components.next() {
        Some(component) => parse_component(component)?,
        None => 0,
    };
    let patch = match components.next() {
        Some(component) => parse_component(component)?,
        None => 0,
    };
    // "8.1.2.3" is not a form the tooling produces; reject it instead of
    // silently truncating to 8.1.2.
    if components.next().is_some() {
        return None;
    }

    Some(Version {
        major,
        minor,
        patch,
        pre,
    })
}

/// Compare two versions with semver precedence.
///
/// Numeric components win first. For equal numbers a pre-release sorts before
/// the release, so `1.0.0-alpha < 1.0.0`.
pub fn compare(a: &Version, b: &Version) -> Ordering {
    a.major
        .cmp(&b.major)
        .then(a.minor.cmp(&b.minor))
        .then(a.patch.cmp(&b.patch))
        .then_with(|| match (&a.pre, &b.pre) {
            (None, None) => Ordering::Equal,
            // No pre-release means the final release, which is newer.
            (None, Some(_)) => Ordering::Greater,
            (Some(_), None) => Ordering::Less,
            (Some(a_pre), Some(b_pre)) => compare_pre_release(a_pre, b_pre),
        })
}

/// True when `version` is at least the version in `minimum`.
///
/// An unparseable minimum returns false: a bad constraint should not silently
/// pass every version.
pub fn requires(version: &Version, minimum: &str) -> bool {
    match parse(minimum) {
        Some(minimum) => compare(version, &minimum) != Ordering::Less,
        None => false,
    }
}

/// Parse one dotted component. Only ASCII digits are accepted, so forms like
/// "+1" or "-1", which `u64::from_str` would otherwise take, stay invalid.
fn parse_component(text: &str) -> Option<u64> {
    if !is_numeric(text) {
        return None;
    }
    text.parse().ok()
}

/// Semver pre-release precedence for two suffixes.
fn compare_pre_release(a: &str, b: &str) -> Ordering {
    let mut a_parts = a.split('.');
    let mut b_parts = b.split('.');

    loop {
        match (a_parts.next(), b_parts.next()) {
            (None, None) => return Ordering::Equal,
            // A shorter identifier list sorts first: alpha < alpha.1.
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(a_part), Some(b_part)) => {
                let ordering = compare_pre_identifier(a_part, b_part);
                if ordering != Ordering::Equal {
                    return ordering;
                }
            }
        }
    }
}

/// Compare one pre-release identifier by semver rules.
fn compare_pre_identifier(a: &str, b: &str) -> Ordering {
    match (is_numeric(a), is_numeric(b)) {
        (true, true) => compare_numeric_identifiers(a, b),
        // Numeric identifiers always sort below alphanumeric ones.
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (false, false) => a.cmp(b),
    }
}

fn is_numeric(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// Compare numeric identifiers without a fixed-width integer: strip leading
/// zeros, then a longer digit string is a bigger number.
fn compare_numeric_identifiers(a: &str, b: &str) -> Ordering {
    let a = a.trim_start_matches('0');
    let b = b.trim_start_matches('0');
    a.len().cmp(&b.len()).then_with(|| a.cmp(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ord(a: &str, b: &str) -> Ordering {
        compare(&parse(a).unwrap(), &parse(b).unwrap())
    }

    #[test]
    fn parses_one_to_three_numeric_components() {
        let version = parse("8").unwrap();
        assert_eq!((version.major, version.minor, version.patch), (8, 0, 0));
        assert_eq!(version.pre, None);

        let version = parse("8.1").unwrap();
        assert_eq!((version.major, version.minor, version.patch), (8, 1, 0));

        let version = parse("8.1.2").unwrap();
        assert_eq!((version.major, version.minor, version.patch), (8, 1, 2));
    }

    #[test]
    fn parses_v_prefix_and_pre_release_suffix() {
        let version = parse("v8.1.2-rc1").unwrap();
        assert_eq!((version.major, version.minor, version.patch), (8, 1, 2));
        assert_eq!(version.pre.as_deref(), Some("rc1"));

        let version = parse("31.0.0-alpha.1").unwrap();
        assert_eq!(version.pre.as_deref(), Some("alpha.1"));
    }

    #[test]
    fn ignores_build_metadata() {
        assert_eq!(ord("8.1.2+build.5", "8.1.2"), Ordering::Equal);

        // Metadata can contain '-', which must not become a pre-release.
        let version = parse("8.1.2+build-7").unwrap();
        assert_eq!(version.pre, None);
        assert_eq!((version.major, version.minor, version.patch), (8, 1, 2));
    }

    #[test]
    fn rejects_garbage() {
        for text in [
            "", "v", "abc", "8.", ".1", "8..1", "8.1.2.3", "8.x", "8,1", "-1.0.0", "1.0.0-",
        ] {
            assert!(parse(text).is_none(), "{text:?} should be rejected");
        }
    }

    #[test]
    fn orders_major_minor_patch() {
        assert_eq!(ord("1.2.3", "2.0.0"), Ordering::Less);
        assert_eq!(ord("1.2.3", "1.3.0"), Ordering::Less);
        assert_eq!(ord("1.2.3", "1.2.4"), Ordering::Less);
        assert_eq!(ord("1.2.3", "1.2.3"), Ordering::Equal);
        assert_eq!(ord("2.0.0", "1.9.9"), Ordering::Greater);
    }

    #[test]
    fn pre_release_sorts_before_release() {
        assert_eq!(ord("1.0.0-alpha", "1.0.0"), Ordering::Less);
        assert_eq!(ord("1.0.0", "1.0.0-alpha"), Ordering::Greater);
        assert_eq!(ord("1.0.0-alpha", "1.0.0-alpha"), Ordering::Equal);
        // Numbers are compared before the pre-release flag.
        assert_eq!(ord("1.0.0-alpha", "1.0.1"), Ordering::Less);
    }

    #[test]
    fn pre_release_identifiers_follow_semver_order() {
        assert_eq!(ord("1.0.0-alpha", "1.0.0-alpha.1"), Ordering::Less);
        assert_eq!(ord("1.0.0-alpha.1", "1.0.0-alpha.2"), Ordering::Less);
        assert_eq!(ord("1.0.0-alpha.2", "1.0.0-alpha.10"), Ordering::Less);
        assert_eq!(ord("1.0.0-alpha.10", "1.0.0-beta"), Ordering::Less);
        assert_eq!(ord("1.0.0-beta", "1.0.0-rc.1"), Ordering::Less);
        assert_eq!(ord("1.0.0-rc.1", "1.0.0"), Ordering::Less);
        // Numeric identifiers sort below alphanumeric ones.
        assert_eq!(ord("1.0.0-1", "1.0.0-alpha"), Ordering::Less);
    }

    #[test]
    fn requires_checks_minimum_inclusive() {
        let version = parse("8.1.2").unwrap();
        assert!(requires(&version, "8"));
        assert!(requires(&version, "8.1"));
        assert!(requires(&version, "8.1.2"));
        assert!(!requires(&version, "8.1.3"));
        assert!(!requires(&version, "8.2"));
        assert!(!requires(&version, "not-a-version"));

        let pre = parse("8.1.0-rc1").unwrap();
        assert!(!requires(&pre, "8.1.0"));
        assert!(requires(&pre, "8.1.0-rc1"));
    }
}
