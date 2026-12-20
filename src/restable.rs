//! Decoding of packaged Android resources (`resources.arsc` dumps).
//!
//! An APK's resource table names every value with a 32-bit ID: one byte for
//! the package, one for the type, two for the entry. The same resource can
//! have a different value per configuration (locale, density, night mode), so
//! a dump lists each configuration separately:
//!
//! ```text
//! resource 0x7f0b0012 string/app_name
//!   config default
//!     (string8) "Rust Studio"
//!   config de
//!     (string8) "Rust Studio DE"
//! ```
//!
//! [`parse_arsc_dump`] reads that text, [`by_id`], [`by_name`] and
//! [`for_config`] look entries up, and [`package_of`], [`type_id`] and
//! [`entry_id`] split a raw ID. Binary `resources.arsc` decoding is a separate
//! step; this module works on the text form aapt2 prints and an IDE shows.
//!
//! This module is std-only and self-contained so it can be compiled and
//! tested on its own (`rustc --test src/restable.rs`).

use std::collections::{BTreeMap, HashSet};

/// Configuration name aapt2 prints for an unqualified value.
const DEFAULT_CONFIG: &str = "default";

/// One value of one resource ID in one configuration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceEntry {
    pub id: u32,
    pub kind: String,
    pub name: String,
    pub config: String,
    pub value: String,
}

/// Parse a resource ID in either aapt2 spelling: `0x7f0b0012` or `7f0b0012`.
///
/// Returns `None` unless the text is 1-8 hex digits that fit in 32 bits; an
/// empty string, a sign or a trailing junk character is not an ID.
pub fn parse_id(hex: &str) -> Option<u32> {
    let digits = hex.trim();
    let digits = digits
        .strip_prefix("0x")
        .or_else(|| digits.strip_prefix("0X"))
        .unwrap_or(digits);
    // `from_str_radix` would accept a leading sign; IDs never have one.
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(digits, 16).ok()
}

/// Resource entries from `aapt2 dump resources` output.
///
/// The dump is line-oriented: `resource <id> <kind>/<name>` starts an entry,
/// `config <name>` selects a configuration, and the first following
/// `(type) value` line carries the value. Exactly one entry is kept per
/// (ID, configuration); further value lines of a complex entry (a style bag,
/// for example) are detail of the same entry and are dropped.
pub fn parse_arsc_dump(text: &str) -> Vec<ResourceEntry> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut current: Option<(u32, String, String)> = None;
    let mut config = String::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("resource ") {
            current = resource_header(rest);
            // A resource with no `config` line is the default configuration.
            config = DEFAULT_CONFIG.to_string();
            continue;
        }
        if let Some(rest) = line.strip_prefix("config ") {
            config = rest.trim().to_string();
            continue;
        }
        if !line.starts_with('(') {
            continue;
        }
        let Some((id, kind, name)) = &current else {
            continue;
        };
        // One entry per (id, config): later value lines are extra detail.
        if !seen.insert((*id, config.clone())) {
            continue;
        }
        out.push(ResourceEntry {
            id: *id,
            kind: kind.clone(),
            name: name.clone(),
            config: config.clone(),
            value: value_text(line),
        });
    }
    out
}

/// The `(id, kind, name)` of a `resource <id> <kind>/<name>` line body.
fn resource_header(rest: &str) -> Option<(u32, String, String)> {
    let mut parts = rest.split_whitespace();
    let id = parse_id(parts.next()?)?;
    let (kind, name) = parts.next()?.split_once('/')?;
    Some((id, kind.to_string(), name.to_string()))
}

/// Text of a value line such as `(string8) "Rust Studio"` or `(int) 0x1`.
///
/// The type tag is dropped because every caller displays the value itself,
/// and dumped strings are unquoted so the result reads like the resource's
/// content; other types keep aapt2's spelling (`0x1`, `@0x7f020000`).
fn value_text(line: &str) -> String {
    let rest = match line.strip_prefix('(').and_then(|rest| rest.split_once(')')) {
        Some((_, rest)) => rest.trim(),
        None => line.trim(),
    };
    unquote(rest).to_string()
}

/// Strip one pair of surrounding double quotes from a dumped string value.
fn unquote(text: &str) -> &str {
    text.strip_prefix('"')
        .and_then(|inner| inner.strip_suffix('"'))
        .unwrap_or(text)
}

/// Every configuration value of one resource.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VariantSet {
    pub id: u32,
    pub kind: String,
    pub name: String,
    /// `(config, value)`, the default configuration first.
    pub values: Vec<(String, String)>,
}

/// Group entries by resource ID, one set per resource.
///
/// A repeated (ID, configuration) pair keeps its first value, matching
/// [`parse_arsc_dump`]. Values are ordered with the default configuration
/// first, then by configuration name, and the sets by ID.
pub fn variants(entries: &[ResourceEntry]) -> Vec<VariantSet> {
    let mut sets: Vec<VariantSet> = Vec::new();
    for entry in entries {
        match sets.iter_mut().find(|set| set.id == entry.id) {
            Some(set) => {
                if !set
                    .values
                    .iter()
                    .any(|(config, _)| config == &entry.config)
                {
                    set.values
                        .push((entry.config.clone(), entry.value.clone()));
                }
            }
            None => sets.push(VariantSet {
                id: entry.id,
                kind: entry.kind.clone(),
                name: entry.name.clone(),
                values: vec![(entry.config.clone(), entry.value.clone())],
            }),
        }
    }
    let is_default = |config: &str| config == DEFAULT_CONFIG;
    for set in &mut sets {
        set.values.sort_by(|left, right| {
            is_default(&right.0)
                .cmp(&is_default(&left.0))
                .then_with(|| left.0.cmp(&right.0))
        });
    }
    sets.sort_by(|left, right| left.id.cmp(&right.id));
    sets
}

/// One-line count of resources and their configuration values.
pub fn value_summary(entries: &[ResourceEntry]) -> String {
    let ids: HashSet<u32> = entries.iter().map(|entry| entry.id).collect();
    format!("{} resource(s), {} value(s)", ids.len(), entries.len())
}

/// The entry for `id`, preferring its default configuration.
///
/// The default value is the one shown in an unqualified lookup; another
/// configuration is returned only when no default exists.
pub fn by_id(entries: &[ResourceEntry], id: u32) -> Option<&ResourceEntry> {
    let mut first = None;
    for entry in entries {
        if entry.id != id {
            continue;
        }
        if entry.config == DEFAULT_CONFIG {
            return Some(entry);
        }
        if first.is_none() {
            first = Some(entry);
        }
    }
    first
}

/// Every configuration of `kind/name`, default configuration first.
///
/// Configurations other than the default keep their dump order.
pub fn by_name<'a>(entries: &'a [ResourceEntry], kind: &str, name: &str) -> Vec<&'a ResourceEntry> {
    let mut out: Vec<&ResourceEntry> = entries
        .iter()
        .filter(|entry| entry.kind == kind && entry.name == name)
        .collect();
    // Stable sort: `false` (default) sorts before `true`, and equal keys keep
    // the dump order, so the default entry leads without reordering the rest.
    out.sort_by_key(|entry| entry.config != DEFAULT_CONFIG);
    out
}

/// The `config` value of `kind/name`, falling back to its default entry.
///
/// Returns `None` when neither the exact configuration nor a default exists.
pub fn for_config<'a>(
    entries: &'a [ResourceEntry],
    kind: &str,
    name: &str,
    config: &str,
) -> Option<&'a ResourceEntry> {
    let matches = by_name(entries, kind, name);
    matches
        .iter()
        .copied()
        .find(|entry| entry.config == config)
        .or_else(|| {
            matches
                .iter()
                .copied()
                .find(|entry| entry.config == DEFAULT_CONFIG)
        })
}

/// Package byte of a resource ID (the top byte, `0x7f` for app resources).
pub fn package_of(id: u32) -> u8 {
    (id >> 24) as u8
}

/// Type byte of a resource ID (the second byte, e.g. `0x0b` for strings).
pub fn type_id(id: u32) -> u8 {
    (id >> 16) as u8
}

/// Entry index of a resource ID (the low 16 bits).
pub fn entry_id(id: u32) -> u16 {
    id as u16
}

/// `12 resource(s): 5 string, 3 drawable` - totals and counts per kind.
///
/// Kinds are ordered by count, most common first; equal counts are ordered by
/// kind name so the line is stable for a given table.
pub fn summary(entries: &[ResourceEntry]) -> String {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for entry in entries {
        *counts.entry(entry.kind.as_str()).or_insert(0) += 1;
    }
    if counts.is_empty() {
        return format!("{} resource(s)", entries.len());
    }
    let mut parts: Vec<(&str, usize)> = counts.into_iter().collect();
    parts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    let detail = parts
        .iter()
        .map(|(kind, count)| format!("{count} {kind}"))
        .collect::<Vec<_>>()
        .join(", ");
    format!("{} resource(s): {detail}", entries.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: u32, kind: &str, name: &str, config: &str, value: &str) -> ResourceEntry {
        ResourceEntry {
            id,
            kind: kind.to_string(),
            name: name.to_string(),
            config: config.to_string(),
            value: value.to_string(),
        }
    }

    const DUMP: &str = r#"Package name=com.example.studio id=0x7f
  type string id=0x0b
    resource 0x7f0b0012 string/app_name
      config default
        (string8) "Rust Studio"
      config de
        (string8) "Rust Studio DE"
        (string8) "extra detail of the same entry"
    resource 0x7f0b0013 string/count
      config default
        (int) 0x1
"#;

    #[test]
    fn parse_id_accepts_both_forms_and_rejects_junk() {
        assert_eq!(parse_id("0x7f0b0012"), Some(0x7f0b0012));
        assert_eq!(parse_id("7f0b0012"), Some(0x7f0b0012));
        assert_eq!(parse_id("0X7F0B0012"), Some(0x7f0b0012));
        assert_eq!(parse_id(" 0x12 "), Some(0x12));
        assert_eq!(parse_id(""), None);
        assert_eq!(parse_id("0x"), None);
        assert_eq!(parse_id("zz"), None);
        assert_eq!(parse_id("7f0b0012x"), None);
        // Nine hex digits with the top bit set do not fit in 32 bits.
        assert_eq!(parse_id("0x100000000"), None);
    }

    #[test]
    fn parse_dump_reads_resources_and_configs() {
        assert_eq!(
            parse_arsc_dump(DUMP),
            vec![
                entry(0x7f0b0012, "string", "app_name", "default", "Rust Studio"),
                entry(0x7f0b0012, "string", "app_name", "de", "Rust Studio DE"),
                entry(0x7f0b0013, "string", "count", "default", "0x1"),
            ]
        );
    }

    #[test]
    fn by_id_prefers_the_default_config() {
        let entries = vec![
            entry(0x7f0b0012, "string", "app_name", "de", "Rust Studio DE"),
            entry(0x7f0b0012, "string", "app_name", "default", "Rust Studio"),
            entry(0x7f0b0013, "string", "count", "default", "0x1"),
        ];
        assert_eq!(
            by_id(&entries, 0x7f0b0012).map(|e| e.value.as_str()),
            Some("Rust Studio")
        );
        assert_eq!(
            by_id(&entries, 0x7f0b0013).map(|e| e.value.as_str()),
            Some("0x1")
        );
        assert_eq!(by_id(&entries, 0x7f0b0099), None);
        // No default value: the first configuration is better than nothing.
        assert_eq!(
            by_id(&entries[..1], 0x7f0b0012).map(|e| e.config.as_str()),
            Some("de")
        );
    }

    #[test]
    fn by_name_returns_all_configs_default_first() {
        let entries = vec![
            entry(0x7f0b0012, "string", "app_name", "de", "DE"),
            entry(0x7f0b0012, "string", "app_name", "default", "EN"),
            entry(0x7f0b0012, "string", "app_name", "fr", "FR"),
            entry(0x7f0b0013, "string", "count", "default", "1"),
            entry(0x7f0b0014, "drawable", "app_name", "default", "icon"),
        ];
        let configs: Vec<&str> = by_name(&entries, "string", "app_name")
            .iter()
            .map(|e| e.config.as_str())
            .collect();
        assert_eq!(configs, vec!["default", "de", "fr"]);
        assert!(by_name(&entries, "string", "missing").is_empty());
    }

    #[test]
    fn for_config_prefers_exact_then_default() {
        let entries = vec![
            entry(0x7f0b0012, "string", "app_name", "default", "EN"),
            entry(0x7f0b0012, "string", "app_name", "de", "DE"),
        ];
        assert_eq!(
            for_config(&entries, "string", "app_name", "de").map(|e| e.value.as_str()),
            Some("DE")
        );
        assert_eq!(
            for_config(&entries, "string", "app_name", "fr").map(|e| e.value.as_str()),
            Some("EN")
        );
        assert_eq!(
            for_config(&entries, "string", "app_name", "default").map(|e| e.value.as_str()),
            Some("EN")
        );
        assert_eq!(for_config(&entries, "string", "missing", "de"), None);
        // A non-default config with no default entry has no fallback.
        assert_eq!(for_config(&entries[1..], "string", "app_name", "fr"), None);
    }

    #[test]
    fn ids_split_into_package_type_and_entry() {
        assert_eq!(package_of(0x7f0b0012), 0x7f);
        assert_eq!(type_id(0x7f0b0012), 0x0b);
        assert_eq!(entry_id(0x7f0b0012), 0x0012);
        assert_eq!(package_of(0x01020304), 0x01);
        assert_eq!(type_id(0x01020304), 0x02);
        assert_eq!(entry_id(0x01020304), 0x0304);
    }

    #[test]
    fn summary_counts_by_kind_most_common_first() {
        let entries = vec![
            entry(0x7f0b0012, "string", "a", "default", "x"),
            entry(0x7f0b0013, "string", "b", "default", "x"),
            entry(0x7f0b0014, "drawable", "icon", "default", "x"),
            entry(0x7f0b0015, "color", "primary", "default", "#fff"),
        ];
        assert_eq!(summary(&entries), "4 resource(s): 2 string, 1 color, 1 drawable");
    }

    #[test]
    fn empty_input_has_nothing() {
        assert!(parse_arsc_dump("").is_empty());
        assert_eq!(by_id(&[], 0x7f0b0012), None);
        assert!(by_name(&[], "string", "app_name").is_empty());
        assert_eq!(for_config(&[], "string", "app_name", "default"), None);
        assert_eq!(summary(&[]), "0 resource(s)");
        assert!(variants(&[]).is_empty());
        assert_eq!(value_summary(&[]), "0 resource(s), 0 value(s)");
    }

    #[test]
    fn variants_group_every_configuration_with_default_first() {
        let entries = vec![
            entry(0x7f0b0012, "string", "app_name", "de", "DE"),
            entry(0x7f0b0013, "color", "primary", "default", "#fff"),
            entry(0x7f0b0012, "string", "app_name", "default", "Rust Studio"),
            entry(0x7f0b0012, "string", "app_name", "night", "Night"),
            // A repeated (id, config) is dropped.
            entry(0x7f0b0012, "string", "app_name", "default", "Other"),
        ];
        let sets = variants(&entries);
        assert_eq!(sets.len(), 2);
        let app = &sets[0];
        assert_eq!(app.id, 0x7f0b0012);
        assert_eq!(app.kind, "string");
        assert_eq!(app.name, "app_name");
        assert_eq!(
            app.values,
            vec![
                ("default".to_string(), "Rust Studio".to_string()),
                ("de".to_string(), "DE".to_string()),
                ("night".to_string(), "Night".to_string()),
            ]
        );
        assert_eq!(sets[1].values.len(), 1);
        assert_eq!(value_summary(&entries), "2 resource(s), 5 value(s)");
    }
}
