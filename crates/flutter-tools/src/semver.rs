//! Dart Pub–compatible SemVer 2.0.0 versions and constraints.

use std::cmp::Ordering;
use std::fmt;

/// Error returned when parsing a SemVer version or version constraint fails.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemverError {
    pub input: String,
    pub message: String,
}

impl SemverError {
    fn new(input: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            input: input.into(),
            message: message.into(),
        }
    }
}

impl fmt::Display for SemverError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid semver '{}': {}", self.input, self.message)
    }
}

impl std::error::Error for SemverError {}

/// A single dot-separated prerelease identifier per SemVer 2.0.0.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrereleaseId {
    Numeric(u64),
    AlphaNum(String),
}

impl Ord for PrereleaseId {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (PrereleaseId::Numeric(a), PrereleaseId::Numeric(b)) => a.cmp(b),
            (PrereleaseId::Numeric(_), PrereleaseId::AlphaNum(_)) => Ordering::Less,
            (PrereleaseId::AlphaNum(_), PrereleaseId::Numeric(_)) => Ordering::Greater,
            (PrereleaseId::AlphaNum(a), PrereleaseId::AlphaNum(b)) => a.cmp(b),
        }
    }
}

impl PartialOrd for PrereleaseId {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for PrereleaseId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PrereleaseId::Numeric(n) => write!(f, "{n}"),
            PrereleaseId::AlphaNum(s) => f.write_str(s),
        }
    }
}

/// A SemVer 2.0.0 version.
///
/// `PartialEq`, `Eq`, `PartialOrd`, and `Ord` follow SemVer 2.0.0 precedence rules
/// (build metadata is ignored). Use [`Version::same_version_and_build`] to compare
/// build metadata as well.
#[derive(Debug, Clone)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub prerelease: Vec<PrereleaseId>,
    pub build: Vec<String>,
}

impl Version {
    /// Creates a release version without prerelease or build metadata.
    pub fn new(major: u64, minor: u64, patch: u64) -> Self {
        Self {
            major,
            minor,
            patch,
            prerelease: Vec::new(),
            build: Vec::new(),
        }
    }

    /// Returns `true` if this version has prerelease identifiers.
    pub fn is_prerelease(&self) -> bool {
        !self.prerelease.is_empty()
    }

    /// Returns `true` if major, minor, and patch numbers match.
    pub fn same_core(&self, other: &Self) -> bool {
        self.major == other.major && self.minor == other.minor && self.patch == other.patch
    }

    /// Compares two versions including build metadata.
    pub fn same_version_and_build(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal && self.build == other.build
    }

    /// Computes the exclusive upper bound for a Dart Pub caret constraint `^self`.
    ///
    /// - `^1.2.3` -> `2.0.0`
    /// - `^0.2.3` -> `0.3.0`
    /// - `^0.0.3` -> `0.0.4`
    /// - `^0.0.0` -> `0.0.1`
    /// - `^1.2.3-alpha.1` -> `2.0.0`
    /// - `^0.0.3-alpha.1` -> `0.0.4`
    pub fn next_breaking(&self) -> Self {
        if self.major > 0 {
            Version::new(self.major + 1, 0, 0)
        } else if self.minor > 0 {
            Version::new(0, self.minor + 1, 0)
        } else {
            Version::new(0, 0, self.patch + 1)
        }
    }
}

impl PartialEq for Version {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Version {}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        self.major
            .cmp(&other.major)
            .then_with(|| self.minor.cmp(&other.minor))
            .then_with(|| self.patch.cmp(&other.patch))
            .then_with(|| match (self.prerelease.is_empty(), other.prerelease.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => {
                    for (a, b) in self.prerelease.iter().zip(other.prerelease.iter()) {
                        let ord = a.cmp(b);
                        if ord != Ordering::Equal {
                            return ord;
                        }
                    }
                    self.prerelease.len().cmp(&other.prerelease.len())
                }
            })
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if !self.prerelease.is_empty() {
            f.write_str("-")?;
            for (i, id) in self.prerelease.iter().enumerate() {
                if i > 0 {
                    f.write_str(".")?;
                }
                write!(f, "{id}")?;
            }
        }
        if !self.build.is_empty() {
            f.write_str("+")?;
            for (i, id) in self.build.iter().enumerate() {
                if i > 0 {
                    f.write_str(".")?;
                }
                f.write_str(id)?;
            }
        }
        Ok(())
    }
}

/// Comparison operator for a single version comparator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComparatorOp {
    Eq,
    Gt,
    Gte,
    Lt,
    Lte,
}

impl fmt::Display for ComparatorOp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            ComparatorOp::Eq => "",
            ComparatorOp::Gt => ">",
            ComparatorOp::Gte => ">=",
            ComparatorOp::Lt => "<",
            ComparatorOp::Lte => "<=",
        };
        f.write_str(s)
    }
}

/// A bounded version interval used by [`VersionConstraint::Range`] and caret constraints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionRange {
    pub min: Option<(Version, bool)>,
    pub max: Option<(Version, bool)>,
}

impl VersionRange {
    /// Returns `true` if `version` satisfies this range under Dart Pub semantics.
    ///
    /// In particular, an exclusive non-prerelease `max` bound (such as `<2.0.0` in
    /// `^1.2.3`) excludes prereleases of that exact core version (`2.0.0-alpha`),
    /// unless `min` is itself a prerelease of the same core version (e.g.
    /// `>=1.2.3-0 <1.2.3`).
    pub fn matches(&self, version: &Version) -> bool {
        if let Some((min, inclusive)) = &self.min {
            match version.cmp(min) {
                Ordering::Less => return false,
                Ordering::Equal if !inclusive => return false,
                _ => {}
            }
        }

        if let Some((max, inclusive)) = &self.max {
            match version.cmp(max) {
                Ordering::Greater => return false,
                Ordering::Equal if !inclusive => return false,
                _ => {}
            }

            if !inclusive
                && !max.is_prerelease()
                && version.is_prerelease()
                && version.same_core(max)
            {
                let min_shares_core_prerelease = self
                    .min
                    .as_ref()
                    .is_some_and(|(min, _)| min.is_prerelease() && min.same_core(max));
                if !min_shares_core_prerelease {
                    return false;
                }
            }
        }

        true
    }
}

/// A Dart Pub–compatible version constraint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VersionConstraint {
    Any,
    Empty,
    Exact(Version),
    Caret(Version),
    Comparator(ComparatorOp, Version),
    Range(VersionRange),
    Intersection(Vec<VersionConstraint>),
}

impl VersionConstraint {
    /// Returns `true` if `version` satisfies this constraint.
    pub fn matches(&self, version: &Version) -> bool {
        match self {
            VersionConstraint::Any => true,
            VersionConstraint::Empty => false,
            VersionConstraint::Exact(v) => version == v,
            VersionConstraint::Caret(min) => {
                let range = VersionRange {
                    min: Some((min.clone(), true)),
                    max: Some((min.next_breaking(), false)),
                };
                range.matches(version)
            }
            VersionConstraint::Comparator(op, target) => match op {
                ComparatorOp::Eq => version == target,
                ComparatorOp::Gt => version > target,
                ComparatorOp::Gte => version >= target,
                ComparatorOp::Lt => {
                    if version >= target {
                        return false;
                    }
                    if !target.is_prerelease() && version.is_prerelease() && version.same_core(target)
                    {
                        return false;
                    }
                    true
                }
                ComparatorOp::Lte => version <= target,
            },
            VersionConstraint::Range(range) => range.matches(version),
            VersionConstraint::Intersection(parts) => parts.iter().all(|c| c.matches(version)),
        }
    }

    /// Converts a single-bound comparator or caret constraint into its canonical [`VersionRange`],
    /// if representable as one.
    pub fn as_range(&self) -> Option<VersionRange> {
        match self {
            VersionConstraint::Any => Some(VersionRange {
                min: None,
                max: None,
            }),
            VersionConstraint::Exact(v) => Some(VersionRange {
                min: Some((v.clone(), true)),
                max: Some((v.clone(), true)),
            }),
            VersionConstraint::Caret(min) => Some(VersionRange {
                min: Some((min.clone(), true)),
                max: Some((min.next_breaking(), false)),
            }),
            VersionConstraint::Comparator(op, v) => match op {
                ComparatorOp::Eq => Some(VersionRange {
                    min: Some((v.clone(), true)),
                    max: Some((v.clone(), true)),
                }),
                ComparatorOp::Gt => Some(VersionRange {
                    min: Some((v.clone(), false)),
                    max: None,
                }),
                ComparatorOp::Gte => Some(VersionRange {
                    min: Some((v.clone(), true)),
                    max: None,
                }),
                ComparatorOp::Lt => Some(VersionRange {
                    min: None,
                    max: Some((v.clone(), false)),
                }),
                ComparatorOp::Lte => Some(VersionRange {
                    min: None,
                    max: Some((v.clone(), true)),
                }),
            },
            VersionConstraint::Range(r) => Some(r.clone()),
            _ => None,
        }
    }
}

impl fmt::Display for VersionConstraint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            VersionConstraint::Any => f.write_str("any"),
            VersionConstraint::Empty => f.write_str("none"),
            VersionConstraint::Exact(v) => write!(f, "{v}"),
            VersionConstraint::Caret(v) => write!(f, "^{v}"),
            VersionConstraint::Comparator(op, v) => write!(f, "{op}{v}"),
            VersionConstraint::Range(range) => {
                let mut wrote = false;
                if let Some((min, inc)) = &range.min {
                    write!(f, "{}{min}", if *inc { ">=" } else { ">" })?;
                    wrote = true;
                }
                if let Some((max, inc)) = &range.max {
                    if wrote {
                        f.write_str(" ")?;
                    }
                    write!(f, "{}{max}", if *inc { "<=" } else { "<" })?;
                }
                if !wrote && range.max.is_none() {
                    f.write_str("any")?;
                }
                Ok(())
            }
            VersionConstraint::Intersection(parts) => {
                for (i, part) in parts.iter().enumerate() {
                    if i > 0 {
                        f.write_str(" ")?;
                    }
                    write!(f, "{part}")?;
                }
                Ok(())
            }
        }
    }
}

/// Free function checking whether `version` satisfies `constraint`.
pub fn matches(constraint: &VersionConstraint, version: &Version) -> bool {
    constraint.matches(version)
}

/// Selects the best matching version from `versions` for `constraint`.
///
/// Prefers the highest matching stable (non-prerelease) version. If no stable
/// version matches, returns the highest matching prerelease version.
pub fn select_best<'a>(
    versions: &'a [Version],
    constraint: &VersionConstraint,
) -> Option<&'a Version> {
    let mut best_stable: Option<&Version> = None;
    let mut best_pre: Option<&Version> = None;

    for v in versions {
        if !constraint.matches(v) {
            continue;
        }
        if v.is_prerelease() {
            if best_pre.is_none_or(|b| v > b) {
                best_pre = Some(v);
            }
        } else if best_stable.is_none_or(|b| v > b) {
            best_stable = Some(v);
        }
    }

    best_stable.or(best_pre)
}

/// Parses a strict SemVer 2.0.0 version string.
pub fn parse_version(input: &str) -> Result<Version, SemverError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(SemverError::new(input, "empty version string"));
    }

    let (without_build, build) = match trimmed.split_once('+') {
        Some((left, right)) => {
            if right.is_empty() {
                return Err(SemverError::new(input, "empty build metadata"));
            }
            let ids = parse_build_ids(input, right)?;
            (left, ids)
        }
        None => (trimmed, Vec::new()),
    };

    let (core, prerelease) = match without_build.split_once('-') {
        Some((left, right)) => {
            if right.is_empty() {
                return Err(SemverError::new(input, "empty prerelease segment"));
            }
            let ids = parse_prerelease_ids(input, right)?;
            (left, ids)
        }
        None => (without_build, Vec::new()),
    };

    let mut core_parts = core.split('.');
    let major_s = core_parts
        .next()
        .ok_or_else(|| SemverError::new(input, "missing major version"))?;
    let minor_s = core_parts
        .next()
        .ok_or_else(|| SemverError::new(input, "missing minor version"))?;
    let patch_s = core_parts
        .next()
        .ok_or_else(|| SemverError::new(input, "missing patch version"))?;
    if core_parts.next().is_some() {
        return Err(SemverError::new(input, "too many numeric components"));
    }

    let major = parse_numeric_no_leading_zero(input, major_s, "major")?;
    let minor = parse_numeric_no_leading_zero(input, minor_s, "minor")?;
    let patch = parse_numeric_no_leading_zero(input, patch_s, "patch")?;

    Ok(Version {
        major,
        minor,
        patch,
        prerelease,
        build,
    })
}

fn parse_numeric_no_leading_zero(input: &str, seg: &str, label: &str) -> Result<u64, SemverError> {
    if seg.is_empty() || !seg.bytes().all(|b| b.is_ascii_digit()) {
        return Err(SemverError::new(
            input,
            format!("invalid {label} component '{seg}'"),
        ));
    }
    if seg.len() > 1 && seg.starts_with('0') {
        return Err(SemverError::new(
            input,
            format!("{label} component '{seg}' must not have leading zeros"),
        ));
    }
    seg.parse::<u64>()
        .map_err(|_| SemverError::new(input, format!("{label} component '{seg}' overflowed u64")))
}

fn is_valid_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-'
}

fn parse_prerelease_ids(input: &str, raw: &str) -> Result<Vec<PrereleaseId>, SemverError> {
    let mut ids = Vec::new();
    for seg in raw.split('.') {
        if seg.is_empty() {
            return Err(SemverError::new(input, "empty prerelease identifier"));
        }
        if !seg.bytes().all(is_valid_ident_byte) {
            return Err(SemverError::new(
                input,
                format!("invalid character in prerelease identifier '{seg}'"),
            ));
        }
        if seg.bytes().all(|b| b.is_ascii_digit()) {
            let n = parse_numeric_no_leading_zero(input, seg, "prerelease")?;
            ids.push(PrereleaseId::Numeric(n));
        } else {
            ids.push(PrereleaseId::AlphaNum(seg.to_string()));
        }
    }
    Ok(ids)
}

fn parse_build_ids(input: &str, raw: &str) -> Result<Vec<String>, SemverError> {
    let mut ids = Vec::new();
    for seg in raw.split('.') {
        if seg.is_empty() {
            return Err(SemverError::new(input, "empty build metadata identifier"));
        }
        if !seg.bytes().all(is_valid_ident_byte) {
            return Err(SemverError::new(
                input,
                format!("invalid character in build metadata identifier '{seg}'"),
            ));
        }
        ids.push(seg.to_string());
    }
    Ok(ids)
}

/// Parses a Dart Pub version constraint string.
///
/// Supported forms:
/// - `any`
/// - exact version: `1.2.3`, `1.2.3-beta.1+4`
/// - caret constraint: `^1.2.3`, `^0.2.3`, `^0.0.3`
/// - comparators: `>=1.0.0`, `>1.0.0`, `<=2.0.0`, `<2.0.0` (optional space after operator)
/// - whitespace-separated intersections: `>=1.0.0 <2.0.0`
pub fn parse_constraint(input: &str) -> Result<VersionConstraint, SemverError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(SemverError::new(input, "empty version constraint"));
    }
    if trimmed == "any" {
        return Ok(VersionConstraint::Any);
    }

    let raw_tokens: Vec<&str> = trimmed.split_whitespace().collect();
    let mut parts: Vec<VersionConstraint> = Vec::new();

    let mut i = 0;
    while i < raw_tokens.len() {
        let tok = raw_tokens[i];
        let constraint = if tok == "any" {
            VersionConstraint::Any
        } else if let Some(rest) = tok.strip_prefix('^') {
            let v_str = if rest.is_empty() {
                i += 1;
                raw_tokens
                    .get(i)
                    .copied()
                    .ok_or_else(|| SemverError::new(input, "missing version after '^'"))?
            } else {
                rest
            };
            VersionConstraint::Caret(parse_version(v_str)?)
        } else if let Some(rest) = tok.strip_prefix(">=") {
            let v_str = take_op_version(input, &raw_tokens, &mut i, rest, ">=")?;
            VersionConstraint::Comparator(ComparatorOp::Gte, parse_version(v_str)?)
        } else if let Some(rest) = tok.strip_prefix("<=") {
            let v_str = take_op_version(input, &raw_tokens, &mut i, rest, "<=")?;
            VersionConstraint::Comparator(ComparatorOp::Lte, parse_version(v_str)?)
        } else if let Some(rest) = tok.strip_prefix('>') {
            let v_str = take_op_version(input, &raw_tokens, &mut i, rest, ">")?;
            VersionConstraint::Comparator(ComparatorOp::Gt, parse_version(v_str)?)
        } else if let Some(rest) = tok.strip_prefix('<') {
            let v_str = take_op_version(input, &raw_tokens, &mut i, rest, "<")?;
            VersionConstraint::Comparator(ComparatorOp::Lt, parse_version(v_str)?)
        } else if let Some(rest) = tok.strip_prefix('=') {
            let v_str = take_op_version(input, &raw_tokens, &mut i, rest, "=")?;
            VersionConstraint::Exact(parse_version(v_str)?)
        } else {
            VersionConstraint::Exact(parse_version(tok)?)
        };
        parts.push(constraint);
        i += 1;
    }

    if parts.len() == 1 {
        return Ok(parts.pop().unwrap());
    }

    // Collapse clean min/max pairs into VersionConstraint::Range for inspection clarity.
    if parts.len() == 2 {
        if let (Some(a), Some(b)) = (parts[0].as_range(), parts[1].as_range()) {
            let mut min = a.min;
            let mut max = a.max;
            if min.is_none() {
                min = b.min;
            }
            if max.is_none() {
                max = b.max;
            }
            if parts[0].is_single_lower_bound() && parts[1].is_single_upper_bound()
                || parts[0].is_single_upper_bound() && parts[1].is_single_lower_bound()
            {
                return Ok(VersionConstraint::Range(VersionRange { min, max }));
            }
        }
    }

    Ok(VersionConstraint::Intersection(parts))
}

impl VersionConstraint {
    fn is_single_lower_bound(&self) -> bool {
        matches!(
            self,
            VersionConstraint::Comparator(ComparatorOp::Gt | ComparatorOp::Gte, _)
        )
    }

    fn is_single_upper_bound(&self) -> bool {
        matches!(
            self,
            VersionConstraint::Comparator(ComparatorOp::Lt | ComparatorOp::Lte, _)
        )
    }
}

fn take_op_version<'a>(
    full_input: &str,
    tokens: &[&'a str],
    idx: &mut usize,
    rest: &'a str,
    op: &str,
) -> Result<&'a str, SemverError> {
    if !rest.is_empty() {
        return Ok(rest);
    }
    *idx += 1;
    tokens
        .get(*idx)
        .copied()
        .ok_or_else(|| SemverError::new(full_input, format!("missing version after '{op}'")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Version {
        parse_version(s).unwrap()
    }

    fn c(s: &str) -> VersionConstraint {
        parse_constraint(s).unwrap()
    }

    #[test]
    fn parses_basic_and_metadata_versions() {
        let ver = v("1.2.3-alpha.1+build.42");
        assert_eq!(ver.major, 1);
        assert_eq!(ver.minor, 2);
        assert_eq!(ver.patch, 3);
        assert_eq!(
            ver.prerelease,
            vec![PrereleaseId::AlphaNum("alpha".into()), PrereleaseId::Numeric(1)]
        );
        assert_eq!(ver.build, vec!["build".to_string(), "42".to_string()]);
        assert_eq!(ver.to_string(), "1.2.3-alpha.1+build.42");
        assert!(ver.is_prerelease());
    }

    #[test]
    fn rejects_invalid_versions() {
        for bad in [
            "",
            "1.2",
            "1.2.3.4",
            "01.2.3",
            "1.02.3",
            "1.2.03",
            "1.2.3-",
            "1.2.3+",
            "1.2.3-01",
            "1.2.3-alpha..1",
            "1.2.3+bad_char",
        ] {
            assert!(parse_version(bad).is_err(), "expected error for {bad:?}");
        }
    }

    #[test]
    fn semver_precedence_rules() {
        let ordered = [
            "1.0.0-alpha",
            "1.0.0-alpha.1",
            "1.0.0-alpha.beta",
            "1.0.0-beta",
            "1.0.0-beta.2",
            "1.0.0-beta.11",
            "1.0.0-rc.1",
            "1.0.0",
            "1.0.1",
            "1.1.0",
            "2.0.0",
        ];
        for pair in ordered.windows(2) {
            assert!(
                v(pair[0]) < v(pair[1]),
                "expected {} < {}",
                pair[0],
                pair[1]
            );
        }
        assert_eq!(v("1.0.0+build.1"), v("1.0.0+build.2"));
        assert!(!v("1.0.0+build.1").same_version_and_build(&v("1.0.0+build.2")));
        assert!(v("1.0.0+build.1").same_version_and_build(&v("1.0.0+build.1")));
    }

    #[test]
    fn caret_major_minor_patch_edge_cases() {
        let c1 = c("^1.2.3");
        assert!(!matches(&c1, &v("1.2.2")));
        assert!(matches(&c1, &v("1.2.3")));
        assert!(matches(&c1, &v("1.9.9")));
        assert!(!matches(&c1, &v("2.0.0-alpha")));
        assert!(!matches(&c1, &v("2.0.0")));

        let c2 = c("^0.2.3");
        assert!(!matches(&c2, &v("0.2.2")));
        assert!(matches(&c2, &v("0.2.3")));
        assert!(matches(&c2, &v("0.2.99")));
        assert!(!matches(&c2, &v("0.3.0-alpha")));
        assert!(!matches(&c2, &v("0.3.0")));

        let c3 = c("^0.0.3");
        assert!(!matches(&c3, &v("0.0.2")));
        assert!(matches(&c3, &v("0.0.3")));
        assert!(!matches(&c3, &v("0.0.4-alpha")));
        assert!(!matches(&c3, &v("0.0.4")));
        assert!(!matches(&c3, &v("0.1.0")));

        let c0 = c("^0.0.0");
        assert!(matches(&c0, &v("0.0.0")));
        assert!(!matches(&c0, &v("0.0.1-alpha")));
        assert!(!matches(&c0, &v("0.0.1")));
    }

    #[test]
    fn caret_with_prerelease() {
        let cp = c("^1.2.3-alpha.1");
        assert!(!matches(&cp, &v("1.2.3-alpha.0")));
        assert!(matches(&cp, &v("1.2.3-alpha.1")));
        assert!(matches(&cp, &v("1.2.3-beta.1")));
        assert!(matches(&cp, &v("1.2.3")));
        assert!(matches(&cp, &v("1.8.0")));
        assert!(!matches(&cp, &v("2.0.0-alpha")));
        assert!(!matches(&cp, &v("2.0.0")));
    }

    #[test]
    fn ranges_and_comparators() {
        let r = c(">=1.0.0 <2.0.0");
        assert!(matches!(r, VersionConstraint::Range(_)));
        assert!(!r.matches(&v("0.9.9")));
        assert!(r.matches(&v("1.0.0")));
        assert!(r.matches(&v("1.5.0")));
        assert!(!r.matches(&v("2.0.0-rc.1")));
        assert!(!r.matches(&v("2.0.0")));

        let spaced = c(">= 1.2.0 <= 1.5.0");
        assert!(spaced.matches(&v("1.2.0")));
        assert!(spaced.matches(&v("1.5.0")));
        assert!(!spaced.matches(&v("1.5.1")));

        let any = c("any");
        assert!(any.matches(&v("0.0.0-dev")));
        assert!(any.matches(&v("99.0.0")));

        let pre_band = c(">=1.2.3-0 <1.2.3");
        assert!(pre_band.matches(&v("1.2.3-alpha")));
        assert!(!pre_band.matches(&v("1.2.3")));

        assert!(parse_constraint(">=1.0.0 <3.0.0 !=2.0.0").is_err());
        let inter = c(">=1.0.0 <=2.0.0 <1.8.0");
        assert!(inter.matches(&v("1.0.0")));
        assert!(inter.matches(&v("1.7.9")));
        assert!(!inter.matches(&v("1.8.0")));
        assert!(!inter.matches(&v("2.0.0")));
    }

    #[test]
    fn select_best_prefers_stable_then_prerelease() {
        let versions = vec![
            v("1.0.0"),
            v("1.2.0"),
            v("1.5.0-alpha.1"),
            v("2.0.0-beta.1"),
            v("2.0.0"),
        ];
        assert_eq!(select_best(&versions, &c("^1.0.0")), Some(&v("1.2.0")));

        let only_pre = vec![v("2.0.0-alpha.1"), v("2.0.0-beta.2")];
        assert_eq!(
            select_best(&only_pre, &c(">=2.0.0-alpha.1 <3.0.0")),
            Some(&v("2.0.0-beta.2"))
        );
        assert_eq!(select_best(&versions, &c("^3.0.0")), None);
    }
}
