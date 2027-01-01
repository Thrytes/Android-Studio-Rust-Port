//! Minimal, pure-`std` parser for Dart/Flutter `pubspec.yaml` files.

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

use crate::semver::{parse_constraint, parse_version, Version, VersionConstraint};

/// Error returned when parsing a `pubspec.yaml` fails.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PubspecError {
    pub line: usize,
    pub message: String,
}

impl PubspecError {
    pub(crate) fn new(line: usize, message: impl Into<String>) -> Self {
        Self {
            line,
            message: message.into(),
        }
    }
}

impl fmt::Display for PubspecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.line == 0 {
            write!(f, "pubspec.yaml error: {}", self.message)
        } else {
            write!(f, "pubspec.yaml line {}: {}", self.line, self.message)
        }
    }
}

impl std::error::Error for PubspecError {}

/// Parsed `environment:` constraints from `pubspec.yaml`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Environment {
    pub sdk: Option<VersionConstraint>,
    pub raw_sdk: Option<String>,
    pub flutter: Option<VersionConstraint>,
    pub raw_flutter: Option<String>,
}

/// Source specification for a dependency in `pubspec.yaml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DependencySpec {
    /// Hosted dependency (default pub.dev or custom `hosted:` server), or `any`/empty.
    Hosted {
        constraint: Option<VersionConstraint>,
        raw_constraint: Option<String>,
        hosted_url: Option<String>,
    },
    /// Local path dependency (`path: ../foo`).
    Path {
        path: String,
        constraint: Option<VersionConstraint>,
    },
    /// SDK dependency (`sdk: flutter`).
    Sdk {
        sdk: String,
        constraint: Option<VersionConstraint>,
    },
    /// Git dependency stub (`git: <url>` or map with `url`, `ref`, `path`).
    Git {
        url: String,
        git_ref: Option<String>,
        path: Option<String>,
    },
}

impl DependencySpec {
    /// Returns the version constraint declared directly on this dependency, if any.
    pub fn constraint(&self) -> Option<&VersionConstraint> {
        match self {
            DependencySpec::Hosted { constraint, .. }
            | DependencySpec::Path { constraint, .. }
            | DependencySpec::Sdk { constraint, .. } => constraint.as_ref(),
            DependencySpec::Git { .. } => None,
        }
    }
}

/// A single font asset entry inside a `flutter.fonts` family definition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontAsset {
    pub asset: String,
    pub weight: Option<u16>,
    pub style: Option<String>,
}

/// A font family entry inside `flutter.fonts`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontFamily {
    pub family: String,
    pub fonts: Vec<FontAsset>,
}

/// Parsed `flutter:` configuration section from `pubspec.yaml`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FlutterSection {
    pub uses_material_design: bool,
    pub generate: bool,
    pub assets: Vec<String>,
    pub fonts: Vec<FontFamily>,
}

/// Parsed representation of a `pubspec.yaml` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pubspec {
    pub name: String,
    pub description: Option<String>,
    pub version: Option<Version>,
    pub raw_version: Option<String>,
    pub publish_to: Option<String>,
    pub environment: Environment,
    pub dependencies: BTreeMap<String, DependencySpec>,
    pub dev_dependencies: BTreeMap<String, DependencySpec>,
    pub dependency_overrides: BTreeMap<String, DependencySpec>,
    pub flutter: FlutterSection,
    pub has_flutter_section: bool,
}

impl Pubspec {
    /// Reads and parses a `pubspec.yaml` from disk.
    pub fn from_file(path: &Path) -> Result<Self, PubspecError> {
        let content = std::fs::read_to_string(path).map_err(|e| {
            PubspecError::new(0, format!("failed to read '{}': {e}", path.display()))
        })?;
        parse_pubspec(&content)
    }

    /// Returns `true` if this package appears to depend on or configure Flutter.
    pub fn is_flutter_project(&self) -> bool {
        self.has_flutter_section
            || self.environment.flutter.is_some()
            || self.dependencies.contains_key("flutter")
            || self.dev_dependencies.contains_key("flutter_test")
    }
}

/// Severity level for a semantic [`PubspecDiagnostic`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PubspecSeverity {
    Error,
    Warning,
    Info,
}

impl fmt::Display for PubspecSeverity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PubspecSeverity::Error => f.write_str("error"),
            PubspecSeverity::Warning => f.write_str("warning"),
            PubspecSeverity::Info => f.write_str("info"),
        }
    }
}

/// Semantic diagnostic produced by [`validate_pubspec`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PubspecDiagnostic {
    pub severity: PubspecSeverity,
    pub code: String,
    pub field: String,
    pub message: String,
}

impl PubspecDiagnostic {
    fn new(
        severity: PubspecSeverity,
        code: impl Into<String>,
        field: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            severity,
            code: code.into(),
            field: field.into(),
            message: message.into(),
        }
    }
}

impl fmt::Display for PubspecDiagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "[{}] {} ({}): {}",
            self.severity, self.code, self.field, self.message
        )
    }
}

/// Validates a parsed [`Pubspec`] for common semantic issues without touching disk.
///
/// Checks package name rules, version/SDK constraint sanity, duplicate/empty/invalid
/// dependency specifications, font metadata, and asset path hygiene (including an
/// informational note that declared asset paths must be checked on disk via
/// [`crate::project::discover_assets`]).
pub fn validate_pubspec(pubspec: &Pubspec) -> Vec<PubspecDiagnostic> {
    let mut diagnostics = Vec::new();

    // 1. Package name
    if pubspec.name.trim().is_empty() {
        diagnostics.push(PubspecDiagnostic::new(
            PubspecSeverity::Error,
            "empty_name",
            "name",
            "package 'name' must not be empty",
        ));
    } else if let Err(msg) = crate::scaffold::validate_package_name(&pubspec.name) {
        diagnostics.push(PubspecDiagnostic::new(
            PubspecSeverity::Error,
            "invalid_name",
            "name",
            msg,
        ));
    }

    // 2. Version
    match (&pubspec.raw_version, &pubspec.version) {
        (Some(raw), None) => {
            let reason = parse_version(raw)
                .err()
                .map(|e| e.to_string())
                .unwrap_or_else(|| format!("unparsed version '{raw}'"));
            diagnostics.push(PubspecDiagnostic::new(
                PubspecSeverity::Error,
                "invalid_version",
                "version",
                reason,
            ));
        }
        (Some(raw), Some(_)) => {
            if let Err(err) = parse_version(raw) {
                diagnostics.push(PubspecDiagnostic::new(
                    PubspecSeverity::Error,
                    "invalid_version",
                    "version",
                    err.to_string(),
                ));
            }
        }
        (None, None) => {
            if pubspec.publish_to.as_deref() != Some("none") {
                diagnostics.push(PubspecDiagnostic::new(
                    PubspecSeverity::Warning,
                    "missing_version",
                    "version",
                    "package 'version' is missing (required when publishing to pub.dev)",
                ));
            }
        }
        (None, Some(_)) => {}
    }

    // 3. Environment / SDK constraints
    validate_env_constraint(
        "environment.sdk",
        "sdk",
        pubspec.environment.raw_sdk.as_deref(),
        pubspec.environment.sdk.as_ref(),
        true,
        &mut diagnostics,
    );
    validate_env_constraint(
        "environment.flutter",
        "flutter",
        pubspec.environment.raw_flutter.as_deref(),
        pubspec.environment.flutter.as_ref(),
        false,
        &mut diagnostics,
    );

    // 4. Dependencies
    validate_dependency_map(
        "dependencies",
        &pubspec.name,
        &pubspec.dependencies,
        &mut diagnostics,
    );
    validate_dependency_map(
        "dev_dependencies",
        &pubspec.name,
        &pubspec.dev_dependencies,
        &mut diagnostics,
    );
    validate_dependency_map(
        "dependency_overrides",
        &pubspec.name,
        &pubspec.dependency_overrides,
        &mut diagnostics,
    );

    for name in pubspec.dependencies.keys() {
        if pubspec.dev_dependencies.contains_key(name) {
            diagnostics.push(PubspecDiagnostic::new(
                PubspecSeverity::Warning,
                "duplicate_dependency",
                format!("dev_dependencies.{name}"),
                format!("'{name}' is listed in both 'dependencies' and 'dev_dependencies'"),
            ));
        }
    }

    // 5. Flutter assets & fonts
    if !pubspec.flutter.assets.is_empty() {
        let mut seen_assets = std::collections::BTreeSet::new();
        for (i, asset) in pubspec.flutter.assets.iter().enumerate() {
            let field = format!("flutter.assets[{i}]");
            if asset.trim().is_empty() {
                diagnostics.push(PubspecDiagnostic::new(
                    PubspecSeverity::Error,
                    "empty_asset_path",
                    field,
                    "asset path must not be empty",
                ));
                continue;
            }
            if !seen_assets.insert(asset.as_str()) {
                diagnostics.push(PubspecDiagnostic::new(
                    PubspecSeverity::Warning,
                    "duplicate_asset",
                    field.clone(),
                    format!("duplicate asset entry '{asset}'"),
                ));
            }
            if asset.contains('\\') {
                diagnostics.push(PubspecDiagnostic::new(
                    PubspecSeverity::Warning,
                    "asset_backslash_separator",
                    field.clone(),
                    format!("asset path '{asset}' should use forward slashes ('/')"),
                ));
            }
            if asset.starts_with('/')
                || asset
                    .split(['/', '\\'])
                    .any(|seg| seg == "..")
            {
                diagnostics.push(PubspecDiagnostic::new(
                    PubspecSeverity::Warning,
                    "asset_suspicious_path",
                    field,
                    format!("asset path '{asset}' should be relative to the package root without '..'"),
                ));
            }
        }
        diagnostics.push(PubspecDiagnostic::new(
            PubspecSeverity::Info,
            "asset_existence_unchecked",
            "flutter.assets",
            format!(
                "{} declared asset path(s) were not verified on disk; call discover_assets(root, pubspec) to detect missing files",
                pubspec.flutter.assets.len()
            ),
        ));
    }

    for (fi, family) in pubspec.flutter.fonts.iter().enumerate() {
        let ffield = format!("flutter.fonts[{fi}]");
        if family.family.trim().is_empty() {
            diagnostics.push(PubspecDiagnostic::new(
                PubspecSeverity::Error,
                "empty_font_family",
                format!("{ffield}.family"),
                "font family name must not be empty",
            ));
        }
        if family.fonts.is_empty() {
            diagnostics.push(PubspecDiagnostic::new(
                PubspecSeverity::Warning,
                "empty_font_list",
                format!("{ffield}.fonts"),
                format!("font family '{}' declares no font assets", family.family),
            ));
        }
        for (ai, font) in family.fonts.iter().enumerate() {
            let afield = format!("{ffield}.fonts[{ai}]");
            if font.asset.trim().is_empty() {
                diagnostics.push(PubspecDiagnostic::new(
                    PubspecSeverity::Error,
                    "empty_font_asset",
                    format!("{afield}.asset"),
                    "font asset path must not be empty",
                ));
            }
            if let Some(w) = font.weight {
                if !(100..=900).contains(&w) || w % 100 != 0 {
                    diagnostics.push(PubspecDiagnostic::new(
                        PubspecSeverity::Warning,
                        "invalid_font_weight",
                        format!("{afield}.weight"),
                        format!("font weight {w} should be a multiple of 100 between 100 and 900"),
                    ));
                }
            }
            if let Some(style) = &font.style {
                if style != "normal" && style != "italic" {
                    diagnostics.push(PubspecDiagnostic::new(
                        PubspecSeverity::Warning,
                        "invalid_font_style",
                        format!("{afield}.style"),
                        format!("font style '{style}' should be 'normal' or 'italic'"),
                    ));
                }
            }
        }
    }

    diagnostics
}

fn validate_env_constraint(
    field: &str,
    label: &str,
    raw: Option<&str>,
    parsed: Option<&VersionConstraint>,
    required: bool,
    diagnostics: &mut Vec<PubspecDiagnostic>,
) {
    match (raw, parsed) {
        (Some(r), None) => {
            let msg = parse_constraint(r)
                .err()
                .map(|e| e.to_string())
                .unwrap_or_else(|| format!("unparsed {label} constraint '{r}'"));
            diagnostics.push(PubspecDiagnostic::new(
                PubspecSeverity::Error,
                format!("invalid_{label}_constraint"),
                field,
                msg,
            ));
        }
        (Some(r), Some(c)) => {
            if let Err(err) = parse_constraint(r) {
                diagnostics.push(PubspecDiagnostic::new(
                    PubspecSeverity::Error,
                    format!("invalid_{label}_constraint"),
                    field,
                    err.to_string(),
                ));
            } else if matches!(c, VersionConstraint::Empty) {
                diagnostics.push(PubspecDiagnostic::new(
                    PubspecSeverity::Error,
                    format!("unsatisfiable_{label}_constraint"),
                    field,
                    format!("{label} constraint '{r}' matches no versions"),
                ));
            }
        }
        (None, Some(VersionConstraint::Empty)) => {
            diagnostics.push(PubspecDiagnostic::new(
                PubspecSeverity::Error,
                format!("unsatisfiable_{label}_constraint"),
                field,
                format!("{label} constraint matches no versions"),
            ));
        }
        (None, None) if required => {
            diagnostics.push(PubspecDiagnostic::new(
                PubspecSeverity::Warning,
                format!("missing_{label}_constraint"),
                field,
                format!("missing 'environment.{label}' constraint"),
            ));
        }
        _ => {}
    }
}

fn validate_dependency_map(
    section: &str,
    pkg_name: &str,
    deps: &BTreeMap<String, DependencySpec>,
    diagnostics: &mut Vec<PubspecDiagnostic>,
) {
    for (dep_name, spec) in deps {
        let field = format!("{section}.{dep_name}");
        if dep_name.trim().is_empty() {
            diagnostics.push(PubspecDiagnostic::new(
                PubspecSeverity::Error,
                "empty_dependency_name",
                section,
                "dependency name must not be empty",
            ));
            continue;
        }
        if section != "dependency_overrides" && dep_name == pkg_name {
            diagnostics.push(PubspecDiagnostic::new(
                PubspecSeverity::Error,
                "self_dependency",
                field.clone(),
                format!("package '{pkg_name}' cannot depend on itself"),
            ));
        }
        match spec {
            DependencySpec::Hosted {
                constraint,
                raw_constraint,
                hosted_url,
            } => {
                if constraint.is_none() && raw_constraint.is_none() && hosted_url.is_none() {
                    diagnostics.push(PubspecDiagnostic::new(
                        PubspecSeverity::Warning,
                        "empty_dependency_spec",
                        field.clone(),
                        format!("dependency '{dep_name}' has an empty specification"),
                    ));
                }
                if let Some(raw) = raw_constraint {
                    if let Err(err) = parse_constraint(raw) {
                        diagnostics.push(PubspecDiagnostic::new(
                            PubspecSeverity::Error,
                            "invalid_dependency_constraint",
                            field.clone(),
                            err.to_string(),
                        ));
                    }
                }
                if let Some(VersionConstraint::Empty) = constraint {
                    diagnostics.push(PubspecDiagnostic::new(
                        PubspecSeverity::Error,
                        "unsatisfiable_dependency_constraint",
                        field,
                        format!("dependency '{dep_name}' has an unsatisfiable version constraint"),
                    ));
                }
            }
            DependencySpec::Path { path, constraint } => {
                if path.trim().is_empty() {
                    diagnostics.push(PubspecDiagnostic::new(
                        PubspecSeverity::Error,
                        "empty_dependency_path",
                        field.clone(),
                        format!("path dependency '{dep_name}' has an empty 'path'"),
                    ));
                }
                if let Some(VersionConstraint::Empty) = constraint {
                    diagnostics.push(PubspecDiagnostic::new(
                        PubspecSeverity::Error,
                        "unsatisfiable_dependency_constraint",
                        field,
                        format!("dependency '{dep_name}' has an unsatisfiable version constraint"),
                    ));
                }
            }
            DependencySpec::Sdk { sdk, constraint } => {
                if sdk.trim().is_empty() {
                    diagnostics.push(PubspecDiagnostic::new(
                        PubspecSeverity::Error,
                        "empty_dependency_sdk",
                        field.clone(),
                        format!("sdk dependency '{dep_name}' has an empty 'sdk'"),
                    ));
                }
                if let Some(VersionConstraint::Empty) = constraint {
                    diagnostics.push(PubspecDiagnostic::new(
                        PubspecSeverity::Error,
                        "unsatisfiable_dependency_constraint",
                        field,
                        format!("dependency '{dep_name}' has an unsatisfiable version constraint"),
                    ));
                }
            }
            DependencySpec::Git { url, .. } => {
                if url.trim().is_empty() {
                    diagnostics.push(PubspecDiagnostic::new(
                        PubspecSeverity::Error,
                        "empty_dependency_git_url",
                        field,
                        format!("git dependency '{dep_name}' has an empty 'url'"),
                    ));
                }
            }
        }
    }
}

/// A preprocessed non-empty, non-comment YAML line.
#[derive(Debug, Clone)]
pub(crate) struct YamlLine {
    pub line_no: usize,
    pub indent: usize,
    pub content: String,
}

/// Strips inline `#` comments outside quotes, normalizes CRLF, and skips blank/comment lines.
pub(crate) fn preprocess_yaml(input: &str) -> Vec<YamlLine> {
    let normalized = input.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = Vec::new();
    for (idx, raw) in normalized.split('\n').enumerate() {
        let line_no = idx + 1;
        let stripped = strip_yaml_comment(raw);
        let trimmed_end = stripped.trim_end();
        if trimmed_end.trim().is_empty() {
            continue;
        }
        let indent = trimmed_end.bytes().take_while(|b| *b == b' ').count();
        let content = trimmed_end[indent..].to_string();
        if content == "---" || content == "..." {
            continue;
        }
        out.push(YamlLine {
            line_no,
            indent,
            content,
        });
    }
    out
}

fn can_start_quote(bytes: &[u8], i: usize) -> bool {
    i == 0
        || matches!(
            bytes[i - 1],
            b' ' | b'\t' | b':' | b',' | b'[' | b'{' | b'-'
        )
}

pub(crate) fn strip_yaml_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let mut i = 0;

    while i < bytes.len() {
        let b = bytes[i];
        if in_double {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_double = false;
            }
            i += 1;
            continue;
        }
        if in_single {
            if b == b'\'' {
                if bytes.get(i + 1) == Some(&b'\'') {
                    i += 2;
                    continue;
                }
                in_single = false;
            }
            i += 1;
            continue;
        }
        match b {
            b'\'' if can_start_quote(bytes, i) => in_single = true,
            b'"' if can_start_quote(bytes, i) => in_double = true,
            b'#' => {
                if i == 0 || bytes[i - 1] == b' ' || bytes[i - 1] == b'\t' {
                    return &line[..i];
                }
            }
            _ => {}
        }
        i += 1;
    }
    line
}

/// Properly splits a YAML mapping line `key: value` respecting quotes.
pub(crate) fn split_key_value(s: &str) -> Option<(&str, &str)> {
    let bytes = s.as_bytes();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if in_double {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_double = false;
            }
            i += 1;
            continue;
        }
        if in_single {
            if b == b'\'' {
                if bytes.get(i + 1) == Some(&b'\'') {
                    i += 2;
                    continue;
                }
                in_single = false;
            }
            i += 1;
            continue;
        }
        if b == b'\'' && can_start_quote(bytes, i) {
            in_single = true;
        } else if b == b'"' && can_start_quote(bytes, i) {
            in_double = true;
        } else if b == b':' {
            let next = bytes.get(i + 1).copied();
            if next.is_none() || next == Some(b' ') || next == Some(b'\t') {
                let key = s[..i].trim();
                let val = s[i + 1..].trim();
                return Some((key, val));
            }
        }
        i += 1;
    }
    None
}

/// Unquotes a single- or double-quoted YAML scalar, or trims an unquoted scalar.
pub(crate) fn unquote_yaml(raw: &str) -> Result<String, String> {
    let s = raw.trim();
    if s.len() >= 2 && s.starts_with('\'') && s.ends_with('\'') {
        let inner = &s[1..s.len() - 1];
        return Ok(inner.replace("''", "'"));
    }
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        let inner = &s[1..s.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(ch) = chars.next() {
            if ch == '\\' {
                match chars.next() {
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some('/') => out.push('/'),
                    Some('n') => out.push('\n'),
                    Some('r') => out.push('\r'),
                    Some('t') => out.push('\t'),
                    Some('0') => out.push('\0'),
                    Some(other) => {
                        out.push('\\');
                        out.push(other);
                    }
                    None => return Err("unterminated escape sequence".to_string()),
                }
            } else {
                out.push(ch);
            }
        }
        return Ok(out);
    }
    if s.starts_with('\'') || s.starts_with('"') {
        return Err(format!("unterminated quoted string: {s}"));
    }
    Ok(s.to_string())
}

fn parse_bool(line: usize, raw: &str) -> Result<bool, PubspecError> {
    let s = unquote_yaml(raw).map_err(|m| PubspecError::new(line, m))?;
    match s.as_str() {
        "true" | "True" | "TRUE" => Ok(true),
        "false" | "False" | "FALSE" => Ok(false),
        _ => Err(PubspecError::new(
            line,
            format!("expected boolean ('true' or 'false'), got '{s}'"),
        )),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlockStyle {
    Literal,
    Folded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChompMode {
    Clip,
    Strip,
    Keep,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BlockScalarHeader {
    style: BlockStyle,
    chomp: ChompMode,
    explicit_indent: Option<usize>,
}

fn parse_block_scalar_header(raw_val: &str) -> Option<BlockScalarHeader> {
    let trimmed = raw_val.trim();
    let mut chars = trimmed.chars();
    let style = match chars.next()? {
        '|' => BlockStyle::Literal,
        '>' => BlockStyle::Folded,
        _ => return None,
    };
    let mut chomp = ChompMode::Clip;
    let mut explicit_indent = None;
    let mut saw_chomp = false;
    for ch in chars {
        match ch {
            '-' if !saw_chomp => {
                chomp = ChompMode::Strip;
                saw_chomp = true;
            }
            '+' if !saw_chomp => {
                chomp = ChompMode::Keep;
                saw_chomp = true;
            }
            '1'..='9' if explicit_indent.is_none() => {
                explicit_indent = Some((ch as u8 - b'0') as usize);
            }
            _ => return None,
        }
    }
    Some(BlockScalarHeader {
        style,
        chomp,
        explicit_indent,
    })
}

/// Parses a raw YAML block scalar (`|`, `|-`, `|+`, `>`, `>-`, `>+`), preserving
/// literal `#` characters, blank lines, relative indentation, and chomping rules.
fn parse_raw_block_scalar(
    raw_lines: &[&str],
    header_line_no: usize,
    parent_indent: usize,
    header: BlockScalarHeader,
    yaml_lines: &[YamlLine],
    idx: &mut usize,
) -> String {
    let start = header_line_no; // 0-indexed line after the 1-indexed header line
    let mut block_indent = header.explicit_indent.map(|d| parent_indent + d);
    let mut collected: Vec<(bool, usize, &str)> = Vec::new(); // (is_blank, indent, raw_line)
    let mut last_line_no = header_line_no;

    for (offset, &raw) in raw_lines.iter().enumerate().skip(start) {
        let trimmed_end = raw.trim_end();
        if trimmed_end.is_empty() {
            // Blank line: potentially part of the block scalar
            collected.push((true, 0, raw));
            continue;
        }
        let indent = trimmed_end.bytes().take_while(|b| *b == b' ').count();
        if block_indent.is_none() {
            if indent <= parent_indent {
                break;
            }
            block_indent = Some(indent);
        }
        let min_indent = block_indent.unwrap();
        if indent < min_indent {
            break;
        }
        collected.push((false, indent, trimmed_end));
        last_line_no = offset + 1;
    }

    // Advance preprocessed line index past all consumed non-blank lines.
    while *idx < yaml_lines.len() && yaml_lines[*idx].line_no <= last_line_no {
        *idx += 1;
    }

    // Separate trailing blank lines for chomping.
    let mut trailing_blanks = 0;
    while matches!(collected.last(), Some((true, _, _))) {
        collected.pop();
        trailing_blanks += 1;
    }

    if collected.is_empty() {
        return match header.chomp {
            ChompMode::Keep => "\n".repeat(trailing_blanks),
            _ => String::new(),
        };
    }

    let base = block_indent.unwrap_or(0);
    let mut out = String::new();

    match header.style {
        BlockStyle::Literal => {
            for (i, (is_blank, _indent, raw)) in collected.iter().enumerate() {
                if i > 0 {
                    out.push('\n');
                }
                if *is_blank {
                    if raw.len() > base {
                        out.push_str(&raw[base..]);
                    }
                } else if raw.len() >= base {
                    out.push_str(&raw[base..]);
                } else {
                    out.push_str(raw.trim_start());
                }
            }
        }
        BlockStyle::Folded => {
            let mut prev_blank = false;
            let mut prev_more_indented = false;
            for (i, (is_blank, indent, raw)) in collected.iter().enumerate() {
                if *is_blank {
                    out.push('\n');
                    prev_blank = true;
                    continue;
                }
                let text = if raw.len() >= base {
                    &raw[base..]
                } else {
                    raw.trim_start()
                };
                let more_indented = *indent > base;
                if i > 0 {
                    if prev_blank || prev_more_indented || more_indented {
                        out.push('\n');
                    } else {
                        out.push(' ');
                    }
                }
                out.push_str(text);
                prev_blank = false;
                prev_more_indented = more_indented;
            }
        }
    }

    match header.chomp {
        ChompMode::Strip => {}
        ChompMode::Clip => out.push('\n'),
        ChompMode::Keep => {
            out.push('\n');
            for _ in 0..trailing_blanks {
                out.push('\n');
            }
        }
    }

    out
}

fn parse_plain_multiline_scalar(lines: &[YamlLine], idx: &mut usize, parent_indent: usize) -> String {
    let mut parts = Vec::new();
    while *idx < lines.len() && lines[*idx].indent > parent_indent {
        parts.push(lines[*idx].content.clone());
        *idx += 1;
    }
    parts.join(" ")
}

fn skip_indented_block(lines: &[YamlLine], idx: &mut usize, parent_indent: usize) {
    while *idx < lines.len() && lines[*idx].indent > parent_indent {
        *idx += 1;
    }
}

fn skip_raw_block_scalar(
    raw_lines: &[&str],
    header_line_no: usize,
    parent_indent: usize,
    header: BlockScalarHeader,
    yaml_lines: &[YamlLine],
    idx: &mut usize,
) {
    let _ = parse_raw_block_scalar(raw_lines, header_line_no, parent_indent, header, yaml_lines, idx);
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum FlowValue {
    Scalar(String),
    Sequence(Vec<FlowValue>),
    Map(Vec<(String, FlowValue)>),
}

fn is_flow_start(raw: &str) -> bool {
    let t = raw.trim_start();
    t.starts_with('[') || t.starts_with('{')
}

/// Computes the net bracket/brace depth delta outside quotes in `s`.
fn flow_depth_delta(s: &str, in_single: &mut bool, in_double: &mut bool) -> isize {
    let bytes = s.as_bytes();
    let mut delta: isize = 0;
    let mut escaped = false;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if *in_double {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                *in_double = false;
            }
            i += 1;
            continue;
        }
        if *in_single {
            if b == b'\'' {
                if bytes.get(i + 1) == Some(&b'\'') {
                    i += 2;
                    continue;
                }
                *in_single = false;
            }
            i += 1;
            continue;
        }
        match b {
            b'\'' if can_start_quote(bytes, i) => *in_single = true,
            b'"' if can_start_quote(bytes, i) => *in_double = true,
            b'[' | b'{' => delta += 1,
            b']' | b'}' => delta -= 1,
            _ => {}
        }
        i += 1;
    }
    delta
}

/// Collects a single-line or multi-line bracket-balanced flow value (`[...]` or `{...}`).
fn collect_flow_text(
    first_line_no: usize,
    first_raw: &str,
    lines: &[YamlLine],
    idx: &mut usize,
) -> Result<String, PubspecError> {
    let mut buf = first_raw.trim().to_string();
    let mut in_single = false;
    let mut in_double = false;
    let mut depth = flow_depth_delta(&buf, &mut in_single, &mut in_double);
    if depth < 0 {
        return Err(PubspecError::new(
            first_line_no,
            format!("unexpected closing bracket in flow value: '{buf}'"),
        ));
    }
    while depth > 0 {
        if *idx >= lines.len() {
            return Err(PubspecError::new(
                first_line_no,
                "unterminated flow sequence or mapping",
            ));
        }
        let next = &lines[*idx];
        buf.push(' ');
        buf.push_str(&next.content);
        depth += flow_depth_delta(&next.content, &mut in_single, &mut in_double);
        *idx += 1;
        if depth < 0 {
            return Err(PubspecError::new(
                next.line_no,
                format!("unexpected closing bracket in flow value: '{}'", next.content),
            ));
        }
    }
    Ok(buf)
}

struct FlowParser<'a> {
    src: &'a str,
    pos: usize,
    line: usize,
}

impl<'a> FlowParser<'a> {
    fn new(src: &'a str, line: usize) -> Self {
        Self { src, pos: 0, line }
    }

    fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += ch.len_utf8();
        Some(ch)
    }

    fn skip_ws(&mut self) {
        while let Some(ch) = self.peek() {
            if ch == ' ' || ch == '\t' || ch == '\n' || ch == '\r' {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
    }

    fn parse_root(&mut self) -> Result<FlowValue, PubspecError> {
        self.skip_ws();
        let val = self.parse_value()?;
        self.skip_ws();
        if self.pos < self.src.len() {
            return Err(PubspecError::new(
                self.line,
                format!("unexpected trailing content in flow value: '{}'", self.rest()),
            ));
        }
        Ok(val)
    }

    fn parse_value(&mut self) -> Result<FlowValue, PubspecError> {
        self.skip_ws();
        match self.peek() {
            Some('[') => self.parse_sequence(),
            Some('{') => self.parse_map(),
            Some('\'') => self.parse_single_quoted().map(FlowValue::Scalar),
            Some('"') => self.parse_double_quoted().map(FlowValue::Scalar),
            Some(_) => Ok(FlowValue::Scalar(self.parse_plain_scalar(false))),
            None => Ok(FlowValue::Scalar(String::new())),
        }
    }

    fn parse_sequence(&mut self) -> Result<FlowValue, PubspecError> {
        self.bump(); // '['
        let mut items = Vec::new();
        loop {
            self.skip_ws();
            match self.peek() {
                Some(']') => {
                    self.bump();
                    return Ok(FlowValue::Sequence(items));
                }
                None => {
                    return Err(PubspecError::new(
                        self.line,
                        "unterminated flow sequence '['",
                    ));
                }
                _ => {}
            }
            let item = self.parse_value()?;
            items.push(item);
            self.skip_ws();
            match self.peek() {
                Some(',') => {
                    self.bump();
                }
                Some(']') => {
                    self.bump();
                    return Ok(FlowValue::Sequence(items));
                }
                Some(ch) => {
                    return Err(PubspecError::new(
                        self.line,
                        format!("expected ',' or ']' in flow sequence, found '{ch}'"),
                    ));
                }
                None => {
                    return Err(PubspecError::new(
                        self.line,
                        "unterminated flow sequence '['",
                    ));
                }
            }
        }
    }

    fn parse_map(&mut self) -> Result<FlowValue, PubspecError> {
        self.bump(); // '{'
        let mut entries = Vec::new();
        loop {
            self.skip_ws();
            match self.peek() {
                Some('}') => {
                    self.bump();
                    return Ok(FlowValue::Map(entries));
                }
                None => {
                    return Err(PubspecError::new(
                        self.line,
                        "unterminated flow mapping '{'",
                    ));
                }
                _ => {}
            }
            let key = match self.peek() {
                Some('\'') => self.parse_single_quoted()?,
                Some('"') => self.parse_double_quoted()?,
                _ => self.parse_plain_scalar(true),
            };
            self.skip_ws();
            if self.peek() != Some(':') {
                return Err(PubspecError::new(
                    self.line,
                    format!("expected ':' after key '{key}' in flow mapping"),
                ));
            }
            self.bump(); // ':'
            self.skip_ws();
            let val = match self.peek() {
                Some(',') | Some('}') => FlowValue::Scalar(String::new()),
                Some(_) => self.parse_value()?,
                None => {
                    return Err(PubspecError::new(
                        self.line,
                        "unterminated flow mapping '{'",
                    ));
                }
            };
            entries.push((key, val));
            self.skip_ws();
            match self.peek() {
                Some(',') => {
                    self.bump();
                }
                Some('}') => {
                    self.bump();
                    return Ok(FlowValue::Map(entries));
                }
                Some(ch) => {
                    return Err(PubspecError::new(
                        self.line,
                        format!("expected ',' or '}}' in flow mapping, found '{ch}'"),
                    ));
                }
                None => {
                    return Err(PubspecError::new(
                        self.line,
                        "unterminated flow mapping '{'",
                    ));
                }
            }
        }
    }

    fn parse_single_quoted(&mut self) -> Result<String, PubspecError> {
        self.bump(); // opening '\''
        let mut out = String::new();
        while let Some(ch) = self.bump() {
            if ch == '\'' {
                if self.peek() == Some('\'') {
                    self.bump();
                    out.push('\'');
                } else {
                    return Ok(out);
                }
            } else {
                out.push(ch);
            }
        }
        Err(PubspecError::new(
            self.line,
            "unterminated single-quoted string in flow value",
        ))
    }

    fn parse_double_quoted(&mut self) -> Result<String, PubspecError> {
        self.bump(); // opening '"'
        let mut out = String::new();
        while let Some(ch) = self.bump() {
            if ch == '\\' {
                match self.bump() {
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some('/') => out.push('/'),
                    Some('n') => out.push('\n'),
                    Some('r') => out.push('\r'),
                    Some('t') => out.push('\t'),
                    Some('0') => out.push('\0'),
                    Some(other) => {
                        out.push('\\');
                        out.push(other);
                    }
                    None => {
                        return Err(PubspecError::new(
                            self.line,
                            "unterminated escape sequence in flow value",
                        ));
                    }
                }
            } else if ch == '"' {
                return Ok(out);
            } else {
                out.push(ch);
            }
        }
        Err(PubspecError::new(
            self.line,
            "unterminated double-quoted string in flow value",
        ))
    }

    fn parse_plain_scalar(&mut self, is_map_key: bool) -> String {
        let start = self.pos;
        while let Some(ch) = self.peek() {
            if matches!(ch, ',' | ']' | '}') {
                break;
            }
            if is_map_key && ch == ':' {
                let after = self.rest()[1..].chars().next();
                if matches!(after, None | Some(' ') | Some('\t') | Some(',') | Some('}')) {
                    break;
                }
            }
            self.pos += ch.len_utf8();
        }
        self.src[start..self.pos].trim().to_string()
    }
}

fn parse_flow_value(raw: &str, line: usize) -> Result<FlowValue, PubspecError> {
    FlowParser::new(raw, line).parse_root()
}

fn flow_scalar_or_err(val: &FlowValue, line: usize, ctx: &str) -> Result<String, PubspecError> {
    match val {
        FlowValue::Scalar(s) => Ok(s.clone()),
        _ => Err(PubspecError::new(
            line,
            format!("expected scalar string for {ctx}"),
        )),
    }
}

fn flow_to_string_list(val: FlowValue, line: usize) -> Result<Vec<String>, PubspecError> {
    match val {
        FlowValue::Sequence(items) => {
            let mut out = Vec::new();
            for item in items {
                match item {
                    FlowValue::Scalar(s) => out.push(s),
                    FlowValue::Sequence(_) => {
                        out.extend(flow_to_string_list(item, line)?);
                    }
                    FlowValue::Map(_) => {
                        return Err(PubspecError::new(
                            line,
                            "expected string or nested list inside flow sequence",
                        ));
                    }
                }
            }
            Ok(out)
        }
        _ => Err(PubspecError::new(
            line,
            "expected flow sequence '[...]'",
        )),
    }
}

fn flow_to_environment(val: FlowValue, line: usize) -> Result<Environment, PubspecError> {
    let FlowValue::Map(entries) = val else {
        return Err(PubspecError::new(
            line,
            "expected mapping for 'environment'",
        ));
    };
    let mut env = Environment::default();
    for (k, v) in entries {
        match k.as_str() {
            "sdk" => {
                let s = flow_scalar_or_err(&v, line, "environment.sdk")?;
                if !s.is_empty() && s != "null" && s != "~" {
                    let c = parse_constraint(&s).map_err(|e| {
                        PubspecError::new(line, format!("invalid sdk constraint: {e}"))
                    })?;
                    env.sdk = Some(c);
                    env.raw_sdk = Some(s);
                }
            }
            "flutter" => {
                let s = flow_scalar_or_err(&v, line, "environment.flutter")?;
                if !s.is_empty() && s != "null" && s != "~" {
                    let c = parse_constraint(&s).map_err(|e| {
                        PubspecError::new(line, format!("invalid flutter constraint: {e}"))
                    })?;
                    env.flutter = Some(c);
                    env.raw_flutter = Some(s);
                }
            }
            _ => {}
        }
    }
    Ok(env)
}

fn flow_to_dependency_spec(
    dep_name: &str,
    val: FlowValue,
    line: usize,
) -> Result<DependencySpec, PubspecError> {
    match val {
        FlowValue::Scalar(s) => {
            if s.is_empty() || s == "null" || s == "~" || s == "any" {
                Ok(DependencySpec::Hosted {
                    constraint: Some(VersionConstraint::Any),
                    raw_constraint: if s.is_empty() || s == "null" || s == "~" {
                        None
                    } else {
                        Some(s)
                    },
                    hosted_url: None,
                })
            } else {
                let c = parse_constraint(&s).map_err(|e| {
                    PubspecError::new(
                        line,
                        format!("invalid version constraint for '{dep_name}': {e}"),
                    )
                })?;
                Ok(DependencySpec::Hosted {
                    constraint: Some(c),
                    raw_constraint: Some(s),
                    hosted_url: None,
                })
            }
        }
        FlowValue::Map(entries) => {
            let mut path_val: Option<String> = None;
            let mut sdk_val: Option<String> = None;
            let mut git_url: Option<String> = None;
            let mut git_ref: Option<String> = None;
            let mut git_path: Option<String> = None;
            let mut hosted_url: Option<String> = None;
            let mut version_raw: Option<String> = None;
            let mut version_constraint: Option<VersionConstraint> = None;

            for (k, v) in entries {
                match k.as_str() {
                    "path" => {
                        path_val = Some(flow_scalar_or_err(&v, line, "dependency.path")?);
                    }
                    "sdk" => {
                        sdk_val = Some(flow_scalar_or_err(&v, line, "dependency.sdk")?);
                    }
                    "version" => {
                        let s = flow_scalar_or_err(&v, line, "dependency.version")?;
                        if !s.is_empty() && s != "null" && s != "~" {
                            let c = parse_constraint(&s).map_err(|e| {
                                PubspecError::new(
                                    line,
                                    format!("invalid dependency version: {e}"),
                                )
                            })?;
                            version_constraint = Some(c);
                            version_raw = Some(s);
                        }
                    }
                    "hosted" => match v {
                        FlowValue::Scalar(s) => hosted_url = Some(s),
                        FlowValue::Map(sub) => {
                            for (sk, sv) in sub {
                                if sk == "url" {
                                    hosted_url =
                                        Some(flow_scalar_or_err(&sv, line, "hosted.url")?);
                                }
                            }
                        }
                        _ => {
                            return Err(PubspecError::new(
                                line,
                                "expected string or map for 'hosted'",
                            ));
                        }
                    },
                    "git" => match v {
                        FlowValue::Scalar(s) => git_url = Some(s),
                        FlowValue::Map(sub) => {
                            for (sk, sv) in sub {
                                let s = flow_scalar_or_err(&sv, line, &format!("git.{sk}"))?;
                                match sk.as_str() {
                                    "url" => git_url = Some(s),
                                    "ref" => git_ref = Some(s),
                                    "path" => git_path = Some(s),
                                    _ => {}
                                }
                            }
                        }
                        _ => {
                            return Err(PubspecError::new(
                                line,
                                "expected string or map for 'git'",
                            ));
                        }
                    },
                    _ => {}
                }
            }

            if let Some(path) = path_val {
                return Ok(DependencySpec::Path {
                    path,
                    constraint: version_constraint,
                });
            }
            if let Some(sdk) = sdk_val {
                return Ok(DependencySpec::Sdk {
                    sdk,
                    constraint: version_constraint,
                });
            }
            if let Some(url) = git_url {
                return Ok(DependencySpec::Git {
                    url,
                    git_ref,
                    path: git_path,
                });
            }
            if hosted_url.is_some() || version_constraint.is_some() {
                return Ok(DependencySpec::Hosted {
                    constraint: version_constraint,
                    raw_constraint: version_raw,
                    hosted_url,
                });
            }
            Err(PubspecError::new(
                line,
                "unsupported or empty dependency mapping (expected path, sdk, git, hosted, or version)",
            ))
        }
        FlowValue::Sequence(_) => Err(PubspecError::new(
            line,
            format!("unexpected sequence value for dependency '{dep_name}'"),
        )),
    }
}

fn flow_to_dependencies_map(
    val: FlowValue,
    line: usize,
) -> Result<BTreeMap<String, DependencySpec>, PubspecError> {
    let FlowValue::Map(entries) = val else {
        return Err(PubspecError::new(
            line,
            "expected mapping for dependencies section",
        ));
    };
    let mut deps = BTreeMap::new();
    for (name, spec_val) in entries {
        let spec = flow_to_dependency_spec(&name, spec_val, line)?;
        deps.insert(name, spec);
    }
    Ok(deps)
}

fn flow_to_font_asset(val: FlowValue, line: usize) -> Result<FontAsset, PubspecError> {
    let FlowValue::Map(entries) = val else {
        return Err(PubspecError::new(
            line,
            "expected mapping for font asset entry",
        ));
    };
    let mut asset_path = None;
    let mut weight = None;
    let mut style = None;
    for (k, v) in entries {
        let s = flow_scalar_or_err(&v, line, &format!("font.{k}"))?;
        match k.as_str() {
            "asset" => asset_path = Some(s),
            "weight" => {
                let parsed = s
                    .parse::<u16>()
                    .map_err(|_| PubspecError::new(line, format!("invalid font weight '{s}'")))?;
                weight = Some(parsed);
            }
            "style" => style = Some(s),
            _ => {}
        }
    }
    let asset = asset_path.ok_or_else(|| {
        PubspecError::new(line, "font asset entry missing required 'asset' field")
    })?;
    Ok(FontAsset {
        asset,
        weight,
        style,
    })
}

fn flow_to_font_family(val: FlowValue, line: usize) -> Result<FontFamily, PubspecError> {
    let FlowValue::Map(entries) = val else {
        return Err(PubspecError::new(
            line,
            "expected mapping for font family entry",
        ));
    };
    let mut family = None;
    let mut fonts = Vec::new();
    for (k, v) in entries {
        match k.as_str() {
            "family" => family = Some(flow_scalar_or_err(&v, line, "font.family")?),
            "fonts" => {
                let FlowValue::Sequence(items) = v else {
                    return Err(PubspecError::new(line, "expected sequence for 'fonts'"));
                };
                for item in items {
                    fonts.push(flow_to_font_asset(item, line)?);
                }
            }
            _ => {}
        }
    }
    let family = family.ok_or_else(|| {
        PubspecError::new(line, "font entry missing required 'family' field")
    })?;
    Ok(FontFamily { family, fonts })
}

fn flow_to_flutter_section(val: FlowValue, line: usize) -> Result<FlutterSection, PubspecError> {
    let FlowValue::Map(entries) = val else {
        return Err(PubspecError::new(
            line,
            "expected mapping for 'flutter' section",
        ));
    };
    let mut section = FlutterSection::default();
    for (k, v) in entries {
        match k.as_str() {
            "uses-material-design" => {
                let s = flow_scalar_or_err(&v, line, "flutter.uses-material-design")?;
                section.uses_material_design = parse_bool(line, &s)?;
            }
            "generate" => {
                let s = flow_scalar_or_err(&v, line, "flutter.generate")?;
                section.generate = parse_bool(line, &s)?;
            }
            "assets" => {
                section.assets = flow_to_string_list(v, line)?;
            }
            "fonts" => {
                let FlowValue::Sequence(items) = v else {
                    return Err(PubspecError::new(
                        line,
                        "expected sequence for 'flutter.fonts'",
                    ));
                };
                for item in items {
                    section.fonts.push(flow_to_font_family(item, line)?);
                }
            }
            _ => {}
        }
    }
    Ok(section)
}

/// Parses a `pubspec.yaml` document string into a [`Pubspec`].
pub fn parse_pubspec(input: &str) -> Result<Pubspec, PubspecError> {
    let normalized = input.replace("\r\n", "\n").replace('\r', "\n");
    let raw_lines: Vec<&str> = normalized.split('\n').collect();
    let lines = preprocess_yaml(&normalized);
    let mut idx = 0;

    let mut name: Option<String> = None;
    let mut description: Option<String> = None;
    let mut version: Option<Version> = None;
    let mut raw_version: Option<String> = None;
    let mut publish_to: Option<String> = None;
    let mut environment = Environment::default();
    let mut dependencies = BTreeMap::new();
    let mut dev_dependencies = BTreeMap::new();
    let mut dependency_overrides = BTreeMap::new();
    let mut flutter = FlutterSection::default();
    let mut has_flutter_section = false;

    while idx < lines.len() {
        let line = &lines[idx];
        if line.indent != 0 {
            return Err(PubspecError::new(
                line.line_no,
                format!("unexpected indentation at top level: '{}'", line.content),
            ));
        }

        let Some((raw_key, raw_val)) = split_key_value(&line.content) else {
            return Err(PubspecError::new(
                line.line_no,
                format!("expected 'key: value' mapping, got '{}'", line.content),
            ));
        };
        let key = unquote_yaml(raw_key).map_err(|m| PubspecError::new(line.line_no, m))?;
        let line_no = line.line_no;
        idx += 1;

        match key.as_str() {
            "name" => {
                let val = unquote_yaml(raw_val).map_err(|m| PubspecError::new(line_no, m))?;
                if val.is_empty() {
                    return Err(PubspecError::new(line_no, "package 'name' cannot be empty"));
                }
                name = Some(val);
            }
            "description" => {
                let desc = if let Some(header) = parse_block_scalar_header(raw_val) {
                    parse_raw_block_scalar(&raw_lines, line_no, 0, header, &lines, &mut idx)
                } else if raw_val.is_empty() {
                    parse_plain_multiline_scalar(&lines, &mut idx, 0)
                } else {
                    unquote_yaml(raw_val).map_err(|m| PubspecError::new(line_no, m))?
                };
                description = Some(desc);
            }
            "version" => {
                let val = unquote_yaml(raw_val).map_err(|m| PubspecError::new(line_no, m))?;
                if !val.is_empty() && val != "null" && val != "~" {
                    let parsed = parse_version(&val).map_err(|e| {
                        PubspecError::new(line_no, format!("invalid package version: {e}"))
                    })?;
                    version = Some(parsed);
                    raw_version = Some(val);
                }
            }
            "publish_to" => {
                let val = unquote_yaml(raw_val).map_err(|m| PubspecError::new(line_no, m))?;
                if !val.is_empty() && val != "null" && val != "~" {
                    publish_to = Some(val);
                }
            }
            "environment" => {
                if raw_val.is_empty() {
                    environment = parse_environment(&lines, &mut idx, 0)?;
                } else if is_flow_start(raw_val) {
                    let text = collect_flow_text(line_no, raw_val, &lines, &mut idx)?;
                    let val = parse_flow_value(&text, line_no)?;
                    environment = flow_to_environment(val, line_no)?;
                }
            }
            "dependencies" => {
                if raw_val.is_empty() {
                    dependencies = parse_dependencies(&lines, &mut idx, 0)?;
                } else if is_flow_start(raw_val) {
                    let text = collect_flow_text(line_no, raw_val, &lines, &mut idx)?;
                    let val = parse_flow_value(&text, line_no)?;
                    dependencies = flow_to_dependencies_map(val, line_no)?;
                }
            }
            "dev_dependencies" => {
                if raw_val.is_empty() {
                    dev_dependencies = parse_dependencies(&lines, &mut idx, 0)?;
                } else if is_flow_start(raw_val) {
                    let text = collect_flow_text(line_no, raw_val, &lines, &mut idx)?;
                    let val = parse_flow_value(&text, line_no)?;
                    dev_dependencies = flow_to_dependencies_map(val, line_no)?;
                }
            }
            "dependency_overrides" => {
                if raw_val.is_empty() {
                    dependency_overrides = parse_dependencies(&lines, &mut idx, 0)?;
                } else if is_flow_start(raw_val) {
                    let text = collect_flow_text(line_no, raw_val, &lines, &mut idx)?;
                    let val = parse_flow_value(&text, line_no)?;
                    dependency_overrides = flow_to_dependencies_map(val, line_no)?;
                }
            }
            "flutter" => {
                has_flutter_section = true;
                if raw_val.is_empty() {
                    flutter = parse_flutter_section(&lines, &mut idx, 0)?;
                } else if is_flow_start(raw_val) {
                    let text = collect_flow_text(line_no, raw_val, &lines, &mut idx)?;
                    let val = parse_flow_value(&text, line_no)?;
                    flutter = flow_to_flutter_section(val, line_no)?;
                }
            }
            _ => {
                if let Some(header) = parse_block_scalar_header(raw_val) {
                    skip_raw_block_scalar(&raw_lines, line_no, 0, header, &lines, &mut idx);
                } else if raw_val.is_empty() {
                    skip_indented_block(&lines, &mut idx, 0);
                } else if is_flow_start(raw_val) {
                    let _ = collect_flow_text(line_no, raw_val, &lines, &mut idx)?;
                }
            }
        }
    }

    let name = name.ok_or_else(|| PubspecError::new(0, "missing required 'name' field"))?;

    Ok(Pubspec {
        name,
        description,
        version,
        raw_version,
        publish_to,
        environment,
        dependencies,
        dev_dependencies,
        dependency_overrides,
        flutter,
        has_flutter_section,
    })
}

fn parse_environment(
    lines: &[YamlLine],
    idx: &mut usize,
    parent_indent: usize,
) -> Result<Environment, PubspecError> {
    let mut env = Environment::default();
    if *idx >= lines.len() || lines[*idx].indent <= parent_indent {
        return Ok(env);
    }
    let section_indent = lines[*idx].indent;

    while *idx < lines.len() && lines[*idx].indent >= section_indent {
        let line = &lines[*idx];
        if line.indent > section_indent {
            return Err(PubspecError::new(
                line.line_no,
                format!("unexpected indentation inside 'environment': '{}'", line.content),
            ));
        }
        let Some((raw_k, raw_v)) = split_key_value(&line.content) else {
            return Err(PubspecError::new(
                line.line_no,
                format!("expected 'key: value' inside 'environment', got '{}'", line.content),
            ));
        };
        let key = unquote_yaml(raw_k).map_err(|m| PubspecError::new(line.line_no, m))?;
        let val = unquote_yaml(raw_v).map_err(|m| PubspecError::new(line.line_no, m))?;
        let line_no = line.line_no;
        *idx += 1;

        match key.as_str() {
            "sdk" => {
                if !val.is_empty() && val != "null" && val != "~" {
                    let constraint = parse_constraint(&val).map_err(|e| {
                        PubspecError::new(line_no, format!("invalid sdk constraint: {e}"))
                    })?;
                    env.sdk = Some(constraint);
                    env.raw_sdk = Some(val);
                }
            }
            "flutter" => {
                if !val.is_empty() && val != "null" && val != "~" {
                    let constraint = parse_constraint(&val).map_err(|e| {
                        PubspecError::new(line_no, format!("invalid flutter constraint: {e}"))
                    })?;
                    env.flutter = Some(constraint);
                    env.raw_flutter = Some(val);
                }
            }
            _ => skip_indented_block(lines, idx, section_indent),
        }
    }
    Ok(env)
}

fn parse_dependencies(
    lines: &[YamlLine],
    idx: &mut usize,
    parent_indent: usize,
) -> Result<BTreeMap<String, DependencySpec>, PubspecError> {
    let mut deps = BTreeMap::new();
    if *idx >= lines.len() || lines[*idx].indent <= parent_indent {
        return Ok(deps);
    }
    let section_indent = lines[*idx].indent;

    while *idx < lines.len() && lines[*idx].indent >= section_indent {
        let line = &lines[*idx];
        if line.indent > section_indent {
            return Err(PubspecError::new(
                line.line_no,
                format!("unexpected indentation in dependencies block: '{}'", line.content),
            ));
        }
        let Some((raw_name, raw_val)) = split_key_value(&line.content) else {
            return Err(PubspecError::new(
                line.line_no,
                format!("expected dependency mapping, got '{}'", line.content),
            ));
        };
        let dep_name = unquote_yaml(raw_name).map_err(|m| PubspecError::new(line.line_no, m))?;
        let line_no = line.line_no;
        *idx += 1;

        let spec = if raw_val.is_empty() {
            if *idx < lines.len() && lines[*idx].indent > section_indent {
                parse_dependency_map(lines, idx, section_indent, line_no)?
            } else {
                DependencySpec::Hosted {
                    constraint: Some(VersionConstraint::Any),
                    raw_constraint: Some("any".to_string()),
                    hosted_url: None,
                }
            }
        } else if is_flow_start(raw_val) {
            let text = collect_flow_text(line_no, raw_val, lines, idx)?;
            let flow = parse_flow_value(&text, line_no)?;
            flow_to_dependency_spec(&dep_name, flow, line_no)?
        } else {
            let val = unquote_yaml(raw_val).map_err(|m| PubspecError::new(line_no, m))?;
            if val.is_empty() || val == "null" || val == "~" || val == "any" {
                DependencySpec::Hosted {
                    constraint: Some(VersionConstraint::Any),
                    raw_constraint: if val.is_empty() || val == "null" || val == "~" {
                        None
                    } else {
                        Some(val)
                    },
                    hosted_url: None,
                }
            } else {
                let constraint = parse_constraint(&val).map_err(|e| {
                    PubspecError::new(
                        line_no,
                        format!("invalid version constraint for '{dep_name}': {e}"),
                    )
                })?;
                DependencySpec::Hosted {
                    constraint: Some(constraint),
                    raw_constraint: Some(val),
                    hosted_url: None,
                }
            }
        };

        deps.insert(dep_name, spec);
    }

    Ok(deps)
}

fn parse_dependency_map(
    lines: &[YamlLine],
    idx: &mut usize,
    parent_indent: usize,
    dep_line: usize,
) -> Result<DependencySpec, PubspecError> {
    let map_indent = lines[*idx].indent;

    let mut path_val: Option<String> = None;
    let mut sdk_val: Option<String> = None;
    let mut git_url: Option<String> = None;
    let mut git_ref: Option<String> = None;
    let mut git_path: Option<String> = None;
    let mut hosted_url: Option<String> = None;
    let mut version_raw: Option<String> = None;
    let mut version_constraint: Option<VersionConstraint> = None;

    while *idx < lines.len() && lines[*idx].indent >= map_indent {
        let line = &lines[*idx];
        if line.indent > map_indent {
            return Err(PubspecError::new(
                line.line_no,
                format!("unexpected indentation in dependency map: '{}'", line.content),
            ));
        }
        let Some((raw_k, raw_v)) = split_key_value(&line.content) else {
            return Err(PubspecError::new(
                line.line_no,
                format!("expected 'key: value' in dependency map, got '{}'", line.content),
            ));
        };
        let key = unquote_yaml(raw_k).map_err(|m| PubspecError::new(line.line_no, m))?;
        let line_no = line.line_no;
        *idx += 1;

        match key.as_str() {
            "path" => {
                path_val = Some(unquote_yaml(raw_v).map_err(|m| PubspecError::new(line_no, m))?);
            }
            "sdk" => {
                sdk_val = Some(unquote_yaml(raw_v).map_err(|m| PubspecError::new(line_no, m))?);
            }
            "version" => {
                let v = unquote_yaml(raw_v).map_err(|m| PubspecError::new(line_no, m))?;
                if !v.is_empty() && v != "null" && v != "~" {
                    let c = parse_constraint(&v).map_err(|e| {
                        PubspecError::new(line_no, format!("invalid dependency version: {e}"))
                    })?;
                    version_constraint = Some(c);
                    version_raw = Some(v);
                }
            }
            "hosted" => {
                if raw_v.is_empty() {
                    if *idx < lines.len() && lines[*idx].indent > map_indent {
                        let sub_indent = lines[*idx].indent;
                        while *idx < lines.len() && lines[*idx].indent >= sub_indent {
                            let sub = &lines[*idx];
                            if let Some((sk, sv)) = split_key_value(&sub.content) {
                                let sk = unquote_yaml(sk)
                                    .map_err(|m| PubspecError::new(sub.line_no, m))?;
                                if sk == "url" {
                                    hosted_url = Some(
                                        unquote_yaml(sv)
                                            .map_err(|m| PubspecError::new(sub.line_no, m))?,
                                    );
                                }
                            }
                            *idx += 1;
                        }
                    }
                } else if is_flow_start(raw_v) {
                    let text = collect_flow_text(line_no, raw_v, lines, idx)?;
                    let flow = parse_flow_value(&text, line_no)?;
                    match flow {
                        FlowValue::Scalar(s) => hosted_url = Some(s),
                        FlowValue::Map(sub) => {
                            for (sk, sv) in sub {
                                if sk == "url" {
                                    hosted_url =
                                        Some(flow_scalar_or_err(&sv, line_no, "hosted.url")?);
                                }
                            }
                        }
                        _ => {
                            return Err(PubspecError::new(
                                line_no,
                                "expected string or map for 'hosted'",
                            ));
                        }
                    }
                } else {
                    hosted_url =
                        Some(unquote_yaml(raw_v).map_err(|m| PubspecError::new(line_no, m))?);
                }
            }
            "git" => {
                if raw_v.is_empty() {
                    if *idx < lines.len() && lines[*idx].indent > map_indent {
                        let sub_indent = lines[*idx].indent;
                        while *idx < lines.len() && lines[*idx].indent >= sub_indent {
                            let sub = &lines[*idx];
                            let Some((sk, sv)) = split_key_value(&sub.content) else {
                                return Err(PubspecError::new(
                                    sub.line_no,
                                    format!("expected 'key: value' inside 'git', got '{}'", sub.content),
                                ));
                            };
                            let sk = unquote_yaml(sk)
                                .map_err(|m| PubspecError::new(sub.line_no, m))?;
                            let sv = unquote_yaml(sv)
                                .map_err(|m| PubspecError::new(sub.line_no, m))?;
                            match sk.as_str() {
                                "url" => git_url = Some(sv),
                                "ref" => git_ref = Some(sv),
                                "path" => git_path = Some(sv),
                                _ => {}
                            }
                            *idx += 1;
                        }
                    }
                } else if is_flow_start(raw_v) {
                    let text = collect_flow_text(line_no, raw_v, lines, idx)?;
                    let flow = parse_flow_value(&text, line_no)?;
                    match flow {
                        FlowValue::Scalar(s) => git_url = Some(s),
                        FlowValue::Map(sub) => {
                            for (sk, sv) in sub {
                                let s = flow_scalar_or_err(&sv, line_no, &format!("git.{sk}"))?;
                                match sk.as_str() {
                                    "url" => git_url = Some(s),
                                    "ref" => git_ref = Some(s),
                                    "path" => git_path = Some(s),
                                    _ => {}
                                }
                            }
                        }
                        _ => {
                            return Err(PubspecError::new(
                                line_no,
                                "expected string or map for 'git'",
                            ));
                        }
                    }
                } else {
                    git_url =
                        Some(unquote_yaml(raw_v).map_err(|m| PubspecError::new(line_no, m))?);
                }
            }
            _ => {
                if raw_v.is_empty() {
                    skip_indented_block(lines, idx, map_indent);
                }
            }
        }
    }

    if let Some(path) = path_val {
        return Ok(DependencySpec::Path {
            path,
            constraint: version_constraint,
        });
    }
    if let Some(sdk) = sdk_val {
        return Ok(DependencySpec::Sdk {
            sdk,
            constraint: version_constraint,
        });
    }
    if let Some(url) = git_url {
        return Ok(DependencySpec::Git {
            url,
            git_ref,
            path: git_path,
        });
    }
    if hosted_url.is_some() || version_constraint.is_some() {
        return Ok(DependencySpec::Hosted {
            constraint: version_constraint,
            raw_constraint: version_raw,
            hosted_url,
        });
    }

    let _ = parent_indent;
    Err(PubspecError::new(
        dep_line,
        "unsupported or empty dependency mapping (expected path, sdk, git, hosted, or version)",
    ))
}

fn parse_flutter_section(
    lines: &[YamlLine],
    idx: &mut usize,
    parent_indent: usize,
) -> Result<FlutterSection, PubspecError> {
    let mut section = FlutterSection::default();
    if *idx >= lines.len() || lines[*idx].indent <= parent_indent {
        return Ok(section);
    }
    let sec_indent = lines[*idx].indent;

    while *idx < lines.len() && lines[*idx].indent >= sec_indent {
        let line = &lines[*idx];
        if line.indent > sec_indent {
            return Err(PubspecError::new(
                line.line_no,
                format!("unexpected indentation inside 'flutter': '{}'", line.content),
            ));
        }
        let Some((raw_k, raw_v)) = split_key_value(&line.content) else {
            return Err(PubspecError::new(
                line.line_no,
                format!("expected 'key: value' inside 'flutter', got '{}'", line.content),
            ));
        };
        let key = unquote_yaml(raw_k).map_err(|m| PubspecError::new(line.line_no, m))?;
        let line_no = line.line_no;
        *idx += 1;

        match key.as_str() {
            "uses-material-design" => {
                section.uses_material_design = parse_bool(line_no, raw_v)?;
            }
            "generate" => {
                section.generate = parse_bool(line_no, raw_v)?;
            }
            "assets" => {
                if raw_v.is_empty() {
                    section.assets = parse_string_list(lines, idx, sec_indent)?;
                } else if is_flow_start(raw_v) {
                    let text = collect_flow_text(line_no, raw_v, lines, idx)?;
                    let flow = parse_flow_value(&text, line_no)?;
                    section.assets = flow_to_string_list(flow, line_no)?;
                }
            }
            "fonts" => {
                if raw_v.is_empty() {
                    section.fonts = parse_font_families(lines, idx, sec_indent)?;
                } else if is_flow_start(raw_v) {
                    let text = collect_flow_text(line_no, raw_v, lines, idx)?;
                    let flow = parse_flow_value(&text, line_no)?;
                    let FlowValue::Sequence(items) = flow else {
                        return Err(PubspecError::new(
                            line_no,
                            "expected sequence for 'flutter.fonts'",
                        ));
                    };
                    for item in items {
                        section.fonts.push(flow_to_font_family(item, line_no)?);
                    }
                }
            }
            _ => {
                if raw_v.is_empty() {
                    skip_indented_block(lines, idx, sec_indent);
                }
            }
        }
    }

    Ok(section)
}

fn parse_string_list(
    lines: &[YamlLine],
    idx: &mut usize,
    parent_indent: usize,
) -> Result<Vec<String>, PubspecError> {
    let mut items = Vec::new();
    if *idx >= lines.len() || lines[*idx].indent <= parent_indent {
        return Ok(items);
    }
    let list_indent = lines[*idx].indent;

    while *idx < lines.len() && lines[*idx].indent >= list_indent {
        let line = &lines[*idx];
        if !line.content.starts_with('-') {
            break;
        }
        let rest = line.content[1..].trim();
        let lno = line.line_no;
        *idx += 1;
        if is_flow_start(rest) {
            let text = collect_flow_text(lno, rest, lines, idx)?;
            let flow = parse_flow_value(&text, lno)?;
            items.extend(flow_to_string_list(flow, lno)?);
        } else {
            let val = unquote_yaml(rest).map_err(|m| PubspecError::new(lno, m))?;
            items.push(val);
        }
    }

    Ok(items)
}

fn parse_font_families(
    lines: &[YamlLine],
    idx: &mut usize,
    parent_indent: usize,
) -> Result<Vec<FontFamily>, PubspecError> {
    let mut families = Vec::new();
    if *idx >= lines.len() || lines[*idx].indent <= parent_indent {
        return Ok(families);
    }
    let list_indent = lines[*idx].indent;

    while *idx < lines.len() && lines[*idx].indent >= list_indent {
        let line = &lines[*idx];
        if line.indent != list_indent || !line.content.starts_with('-') {
            break;
        }
        let entry_line = line.line_no;
        let first_after_dash = line.content[1..].trim();
        *idx += 1;

        let mut family: Option<String> = None;
        let mut fonts: Vec<FontAsset> = Vec::new();

        if !first_after_dash.is_empty() {
            if is_flow_start(first_after_dash) {
                let text = collect_flow_text(entry_line, first_after_dash, lines, idx)?;
                let flow = parse_flow_value(&text, entry_line)?;
                families.push(flow_to_font_family(flow, entry_line)?);
                continue;
            }
            if let Some((rk, rv)) = split_key_value(first_after_dash) {
                let k = unquote_yaml(rk).map_err(|m| PubspecError::new(entry_line, m))?;
                match k.as_str() {
                    "family" => {
                        family = Some(
                            unquote_yaml(rv).map_err(|m| PubspecError::new(entry_line, m))?,
                        );
                    }
                    "fonts" if rv.is_empty() => {
                        fonts = parse_font_assets(lines, idx, list_indent)?;
                    }
                    "fonts" if is_flow_start(rv) => {
                        let text = collect_flow_text(entry_line, rv, lines, idx)?;
                        let flow = parse_flow_value(&text, entry_line)?;
                        let FlowValue::Sequence(items) = flow else {
                            return Err(PubspecError::new(
                                entry_line,
                                "expected sequence for 'fonts'",
                            ));
                        };
                        for item in items {
                            fonts.push(flow_to_font_asset(item, entry_line)?);
                        }
                    }
                    _ => {}
                }
            } else {
                return Err(PubspecError::new(
                    entry_line,
                    format!("expected font family mapping, got '{}'", line.content),
                ));
            }
        }

        while *idx < lines.len() && lines[*idx].indent > list_indent {
            let sub = &lines[*idx];
            let sub_indent = sub.indent;
            let Some((rk, rv)) = split_key_value(&sub.content) else {
                return Err(PubspecError::new(
                    sub.line_no,
                    format!("expected 'key: value' inside font family, got '{}'", sub.content),
                ));
            };
            let k = unquote_yaml(rk).map_err(|m| PubspecError::new(sub.line_no, m))?;
            let sub_line = sub.line_no;
            *idx += 1;
            match k.as_str() {
                "family" => {
                    family = Some(unquote_yaml(rv).map_err(|m| PubspecError::new(sub_line, m))?);
                }
                "fonts" => {
                    if rv.is_empty() {
                        fonts = parse_font_assets(lines, idx, sub_indent)?;
                    } else if is_flow_start(rv) {
                        let text = collect_flow_text(sub_line, rv, lines, idx)?;
                        let flow = parse_flow_value(&text, sub_line)?;
                        let FlowValue::Sequence(items) = flow else {
                            return Err(PubspecError::new(
                                sub_line,
                                "expected sequence for 'fonts'",
                            ));
                        };
                        for item in items {
                            fonts.push(flow_to_font_asset(item, sub_line)?);
                        }
                    }
                }
                _ => {
                    if rv.is_empty() {
                        skip_indented_block(lines, idx, sub_indent);
                    }
                }
            }
        }

        let family = family.ok_or_else(|| {
            PubspecError::new(entry_line, "font entry missing required 'family' field")
        })?;
        families.push(FontFamily { family, fonts });
    }

    Ok(families)
}

fn parse_font_assets(
    lines: &[YamlLine],
    idx: &mut usize,
    parent_indent: usize,
) -> Result<Vec<FontAsset>, PubspecError> {
    let mut assets = Vec::new();
    if *idx >= lines.len() || lines[*idx].indent <= parent_indent {
        return Ok(assets);
    }
    let list_indent = lines[*idx].indent;

    while *idx < lines.len() && lines[*idx].indent >= list_indent {
        let line = &lines[*idx];
        if line.indent != list_indent || !line.content.starts_with('-') {
            break;
        }
        let entry_line = line.line_no;
        let first_after_dash = line.content[1..].trim();
        *idx += 1;

        let mut asset_path: Option<String> = None;
        let mut weight: Option<u16> = None;
        let mut style: Option<String> = None;

        let mut apply_kv = |lno: usize, raw: &str| -> Result<(), PubspecError> {
            let Some((rk, rv)) = split_key_value(raw) else {
                return Err(PubspecError::new(
                    lno,
                    format!("expected 'key: value' inside font asset, got '{raw}'"),
                ));
            };
            let k = unquote_yaml(rk).map_err(|m| PubspecError::new(lno, m))?;
            let v = unquote_yaml(rv).map_err(|m| PubspecError::new(lno, m))?;
            match k.as_str() {
                "asset" => asset_path = Some(v),
                "weight" => {
                    let parsed = v.parse::<u16>().map_err(|_| {
                        PubspecError::new(lno, format!("invalid font weight '{v}'"))
                    })?;
                    weight = Some(parsed);
                }
                "style" => style = Some(v),
                _ => {}
            }
            Ok(())
        };

        if !first_after_dash.is_empty() {
            if is_flow_start(first_after_dash) {
                let text = collect_flow_text(entry_line, first_after_dash, lines, idx)?;
                let flow = parse_flow_value(&text, entry_line)?;
                assets.push(flow_to_font_asset(flow, entry_line)?);
                continue;
            }
            apply_kv(entry_line, first_after_dash)?;
        }

        while *idx < lines.len() && lines[*idx].indent > list_indent {
            let sub = &lines[*idx];
            apply_kv(sub.line_no, &sub.content)?;
            *idx += 1;
        }

        let asset = asset_path.ok_or_else(|| {
            PubspecError::new(entry_line, "font asset entry missing required 'asset' field")
        })?;
        assets.push(FontAsset {
            asset,
            weight,
            style,
        });
    }

    Ok(assets)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::semver::parse_version;

    #[test]
    fn parses_full_flutter_pubspec_with_crlf_comments_and_quotes() {
        let yaml = [
            "# Top comment",
            "name: my_flutter_app",
            "description: \"A sample app # not a comment\"",
            "publish_to: 'none' # private",
            "version: 1.2.3+4",
            "",
            "environment:",
            "  sdk: \">=3.0.0 <4.0.0\"",
            "  flutter: \">=3.16.0\"",
            "",
            "dependencies:",
            "  flutter:",
            "    sdk: flutter",
            "  cupertino_icons: ^1.0.6",
            "  local_pkg:",
            "    path: ../local_pkg",
            "  my_git_pkg:",
            "    git:",
            "      url: https://example.com/repo.git",
            "      ref: main",
            "      path: packages/sub",
            "  unpinned: any",
            "",
            "dev_dependencies:",
            "  flutter_test:",
            "    sdk: flutter",
            "  lints: ^3.0.0",
            "",
            "dependency_overrides:",
            "  local_pkg:",
            "    path: ./overrides/local_pkg",
            "",
            "flutter:",
            "  uses-material-design: true",
            "  generate: false",
            "  assets:",
            "    - assets/images/",
            "    - 'assets/config.json' # quoted asset",
            "  fonts:",
            "    - family: RobotoCustom",
            "      fonts:",
            "        - asset: fonts/Roboto-Regular.ttf",
            "        - asset: fonts/Roboto-Bold.ttf",
            "          weight: 700",
            "        - asset: fonts/Roboto-Italic.ttf",
            "          style: italic",
            "    - family: Display",
            "      fonts:",
            "        - asset: fonts/Display-SemiBold.ttf",
            "          weight: 600",
            "",
        ]
        .join("\r\n");

        let spec = parse_pubspec(&yaml).unwrap();
        assert_eq!(spec.name, "my_flutter_app");
        assert_eq!(
            spec.description.as_deref(),
            Some("A sample app # not a comment")
        );
        assert_eq!(spec.publish_to.as_deref(), Some("none"));
        assert!(spec
            .version
            .as_ref()
            .unwrap()
            .same_version_and_build(&parse_version("1.2.3+4").unwrap()));
        assert!(spec.is_flutter_project());
        assert!(spec.environment.sdk.is_some());
        assert!(spec.environment.flutter.is_some());

        assert_eq!(spec.dependencies.len(), 5);
        assert!(matches!(
            spec.dependencies.get("flutter"),
            Some(DependencySpec::Sdk { sdk, .. }) if sdk == "flutter"
        ));
        assert!(matches!(
            spec.dependencies.get("local_pkg"),
            Some(DependencySpec::Path { path, .. }) if path == "../local_pkg"
        ));
        assert!(matches!(
            spec.dependencies.get("my_git_pkg"),
            Some(DependencySpec::Git { url, git_ref, path })
                if url == "https://example.com/repo.git"
                    && git_ref.as_deref() == Some("main")
                    && path.as_deref() == Some("packages/sub")
        ));
        assert!(matches!(
            spec.dependency_overrides.get("local_pkg"),
            Some(DependencySpec::Path { path, .. }) if path == "./overrides/local_pkg"
        ));

        assert!(spec.flutter.uses_material_design);
        assert!(!spec.flutter.generate);
        assert_eq!(
            spec.flutter.assets,
            vec!["assets/images/", "assets/config.json"]
        );
        assert_eq!(spec.flutter.fonts.len(), 2);
        assert_eq!(spec.flutter.fonts[0].family, "RobotoCustom");
        assert_eq!(spec.flutter.fonts[0].fonts.len(), 3);
        assert_eq!(spec.flutter.fonts[0].fonts[1].weight, Some(700));
        assert_eq!(
            spec.flutter.fonts[0].fonts[2].style.as_deref(),
            Some("italic")
        );
    }

    #[test]
    fn reports_line_numbered_errors() {
        let missing_name = "description: oops\n";
        assert!(parse_pubspec(missing_name).is_err());

        let bad_constraint = "name: app\ndependencies:\n  foo: ^01.2.3\n";
        let err = parse_pubspec(bad_constraint).unwrap_err();
        assert_eq!(err.line, 3);
        assert!(err.to_string().contains("line 3"));

        let bad_bool = "name: app\nflutter:\n  uses-material-design: maybe\n";
        let err2 = parse_pubspec(bad_bool).unwrap_err();
        assert_eq!(err2.line, 3);
    }

    #[test]
    fn parses_flow_sequences_nested_and_quoted() {
        let yaml = r#"
name: flow_assets_app
version: 1.0.0
flutter:
  assets: [assets/a.png, "assets/b,c.png", 'assets/it''s #1.png', [assets/nested1.png, "assets/nested2.png"],]
"#;
        let spec = parse_pubspec(yaml).unwrap();
        assert_eq!(
            spec.flutter.assets,
            vec![
                "assets/a.png",
                "assets/b,c.png",
                "assets/it's #1.png",
                "assets/nested1.png",
                "assets/nested2.png",
            ]
        );

        let multiline = r#"
name: flow_multiline_app
flutter:
  assets: [
    assets/one.png, # inline comment
    "assets/two,three.png",
    [assets/deep.png],
  ]
  fonts: [{family: Inter, fonts: [{asset: fonts/Inter-Regular.ttf, weight: 400}, {asset: fonts/Inter-Italic.ttf, style: italic}]}]
"#;
        let spec2 = parse_pubspec(multiline).unwrap();
        assert_eq!(
            spec2.flutter.assets,
            vec!["assets/one.png", "assets/two,three.png", "assets/deep.png"]
        );
        assert_eq!(spec2.flutter.fonts.len(), 1);
        assert_eq!(spec2.flutter.fonts[0].family, "Inter");
        assert_eq!(spec2.flutter.fonts[0].fonts.len(), 2);
        assert_eq!(spec2.flutter.fonts[0].fonts[0].weight, Some(400));
        assert_eq!(
            spec2.flutter.fonts[0].fonts[1].style.as_deref(),
            Some("italic")
        );
    }

    #[test]
    fn parses_flow_mappings_for_dependencies_and_env() {
        let yaml = r#"
name: flow_maps_app
version: 1.0.0
environment: {sdk: ">=3.0.0 <4.0.0", flutter: ">=3.16.0"}
dependencies:
  local_pkg: {path: ../pkg, version: "^1.0.0"}
  flutter: {sdk: flutter}
  git_pkg: {git: {url: "https://example.com/repo.git", ref: main, path: sub}}
  hosted_pkg: {hosted: {name: hosted_pkg, url: "https://pub.example.com"}, version: "^2.0.0"}
dev_dependencies: {lints: "^3.0.0", empty_map_override: {path: ../dev_tool}}
flutter: {uses-material-design: true, generate: true, assets: [assets/icon.png]}
"#;
        let spec = parse_pubspec(yaml).unwrap();
        assert!(spec.environment.sdk.is_some());
        assert!(spec.environment.flutter.is_some());
        assert!(matches!(
            spec.dependencies.get("local_pkg"),
            Some(DependencySpec::Path { path, constraint: Some(_) }) if path == "../pkg"
        ));
        assert!(matches!(
            spec.dependencies.get("flutter"),
            Some(DependencySpec::Sdk { sdk, .. }) if sdk == "flutter"
        ));
        assert!(matches!(
            spec.dependencies.get("git_pkg"),
            Some(DependencySpec::Git { url, git_ref, path })
                if url == "https://example.com/repo.git"
                    && git_ref.as_deref() == Some("main")
                    && path.as_deref() == Some("sub")
        ));
        assert!(matches!(
            spec.dependencies.get("hosted_pkg"),
            Some(DependencySpec::Hosted { hosted_url, constraint: Some(_), .. })
                if hosted_url.as_deref() == Some("https://pub.example.com")
        ));
        assert_eq!(spec.dev_dependencies.len(), 2);
        assert!(spec.flutter.uses_material_design);
        assert!(spec.flutter.generate);
        assert_eq!(spec.flutter.assets, vec!["assets/icon.png"]);

        // Empty flow map dependency is rejected cleanly with line number.
        let bad = "name: bad_flow\ndependencies:\n  oops: {}\n";
        let err = parse_pubspec(bad).unwrap_err();
        assert_eq!(err.line, 3);
    }

    #[test]
    fn parses_block_scalars_literal_and_folded() {
        let yaml_literal = "name: block_lit\ndescription: |\n  Line 1\n  # not a comment\n\n  Line 2\nversion: 1.0.0\n";
        let lit = parse_pubspec(yaml_literal).unwrap();
        assert_eq!(
            lit.description.as_deref(),
            Some("Line 1\n# not a comment\n\nLine 2\n")
        );
        assert!(lit.version.is_some());

        let yaml_literal_strip = "name: block_lit_strip\ndescription: |-\n  Alpha\n  Beta\nversion: 1.0.0\n";
        let lit_strip = parse_pubspec(yaml_literal_strip).unwrap();
        assert_eq!(lit_strip.description.as_deref(), Some("Alpha\nBeta"));

        let yaml_folded = "name: block_fold\ndescription: > # header comment\n  First line\n  second line\n\n  Second para\nversion: 1.0.0\n";
        let folded = parse_pubspec(yaml_folded).unwrap();
        assert_eq!(
            folded.description.as_deref(),
            Some("First line second line\n\nSecond para\n")
        );

        let yaml_folded_strip = "name: block_fold_strip\ndescription: >-\n  Hello\n  Flutter\n  world\nversion: 1.0.0\n";
        let folded_strip = parse_pubspec(yaml_folded_strip).unwrap();
        assert_eq!(
            folded_strip.description.as_deref(),
            Some("Hello Flutter world")
        );
    }

    #[test]
    fn strip_yaml_comment_respects_quotes_escapes_and_apostrophes() {
        assert_eq!(
            strip_yaml_comment("description: \"a\\\"#not comment\" # real").trim_end(),
            "description: \"a\\\"#not comment\""
        );
        assert_eq!(
            strip_yaml_comment("description: \"trailing backslash\\\\\" # real").trim_end(),
            "description: \"trailing backslash\\\\\""
        );
        assert_eq!(
            strip_yaml_comment("name: 'it''s # fine' # real").trim_end(),
            "name: 'it''s # fine'"
        );
        assert_eq!(
            strip_yaml_comment("description: It's a great app # real").trim_end(),
            "description: It's a great app"
        );
        assert_eq!(
            strip_yaml_comment("url: https://example.com/a#frag # real").trim_end(),
            "url: https://example.com/a#frag"
        );
    }

    #[test]
    fn validate_pubspec_reports_errors_warnings_and_notes() {
        let valid_yaml = r#"
name: clean_app
version: 1.0.0+1
environment:
  sdk: ">=3.0.0 <4.0.0"
dependencies:
  flutter:
    sdk: flutter
flutter:
  uses-material-design: true
"#;
        let clean = parse_pubspec(valid_yaml).unwrap();
        assert!(validate_pubspec(&clean).is_empty());

        let mut bad = clean.clone();
        bad.name = "Bad-Name".to_string();
        bad.raw_version = Some("not-a-semver".to_string());
        bad.version = None;
        bad.environment.raw_sdk = Some(">=4.0.0 <3.0.0".to_string());
        bad.environment.sdk = Some(VersionConstraint::Empty);
        bad.dependencies.insert(
            "empty_dep".to_string(),
            DependencySpec::Hosted {
                constraint: None,
                raw_constraint: None,
                hosted_url: None,
            },
        );
        bad.dependencies.insert(
            "dup_pkg".to_string(),
            DependencySpec::Path {
                path: "".to_string(),
                constraint: None,
            },
        );
        bad.dev_dependencies.insert(
            "dup_pkg".to_string(),
            DependencySpec::Hosted {
                constraint: Some(VersionConstraint::Any),
                raw_constraint: Some("any".to_string()),
                hosted_url: None,
            },
        );
        bad.flutter.assets = vec![
            "assets/logo.png".to_string(),
            "assets/logo.png".to_string(),
            "../outside.png".to_string(),
        ];

        let diags = validate_pubspec(&bad);
        let has_code = |sev: PubspecSeverity, code: &str| {
            diags.iter().any(|d| d.severity == sev && d.code == code)
        };
        assert!(has_code(PubspecSeverity::Error, "invalid_name"));
        assert!(has_code(PubspecSeverity::Error, "invalid_version"));
        assert!(has_code(
            PubspecSeverity::Error,
            "unsatisfiable_sdk_constraint"
        ));
        assert!(has_code(PubspecSeverity::Warning, "empty_dependency_spec"));
        assert!(has_code(PubspecSeverity::Error, "empty_dependency_path"));
        assert!(has_code(PubspecSeverity::Warning, "duplicate_dependency"));
        assert!(has_code(PubspecSeverity::Warning, "duplicate_asset"));
        assert!(has_code(PubspecSeverity::Warning, "asset_suspicious_path"));
        assert!(has_code(PubspecSeverity::Info, "asset_existence_unchecked"));
    }
}
