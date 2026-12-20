//! App Bundle delivery targeting explorer.
//!
//! Play delivers an App Bundle as a set of splits: the base (or master) module
//! plus configuration splits for ABI, screen density, language and API level.
//! This module parses a device spec and explains which splits such a device
//! would receive, mirroring what `bundletool` decides for `extract-apks`.

/// One device's properties, as reported by `bundletool get-device-spec`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeviceSpec {
    /// API level, e.g. 34.
    pub api: u32,
    /// Primary ABI, e.g. `arm64-v8a`.
    pub abi: String,
    /// Screen density bucket, e.g. `xxhdpi`.
    pub density: String,
    /// Requested languages, sorted, e.g. `["de", "en"]`.
    pub languages: Vec<String>,
}

/// Parse a device spec line such as
/// `api=34 abi=arm64-v8a density=xxhdpi languages=en,de`.
///
/// Unknown keys and malformed tokens are ignored rather than rejected: a
/// missing value simply means "no targeting on that dimension".
pub fn parse(text: &str) -> DeviceSpec {
    let mut spec = DeviceSpec::default();

    for token in text.split_whitespace() {
        let Some((key, value)) = token.split_once('=') else {
            continue;
        };
        match key {
            "api" => spec.api = value.parse().unwrap_or(0),
            "abi" => spec.abi = value.to_string(),
            "density" => spec.density = value.to_string(),
            "languages" => {
                spec.languages = value
                    .split(',')
                    .filter(|language| !language.is_empty())
                    .map(str::to_string)
                    .collect();
                // Matching is set-like, so keep one canonical order.
                spec.languages.sort();
            }
            _ => {}
        }
    }

    spec
}

/// A single targeting condition from a split's configuration list.
#[derive(Clone, Copy)]
enum Condition<'a> {
    Abi(&'a str),
    Density(&'a str),
    Language(&'a str),
    ApiAtLeast(u32),
    ApiBelow(u32),
    /// A condition this explorer does not understand.
    Unknown(&'a str),
}

fn condition(text: &str) -> Condition<'_> {
    if let Some(value) = text.strip_prefix("abi=") {
        Condition::Abi(value)
    } else if let Some(value) = text.strip_prefix("density=") {
        Condition::Density(value)
    } else if let Some(value) = text.strip_prefix("language=") {
        Condition::Language(value)
    } else if let Some(value) = text.strip_prefix("api>=") {
        value
            .parse()
            .map(Condition::ApiAtLeast)
            .unwrap_or(Condition::Unknown(text))
    } else if let Some(value) = text.strip_prefix("api<") {
        value
            .parse()
            .map(Condition::ApiBelow)
            .unwrap_or(Condition::Unknown(text))
    } else {
        Condition::Unknown(text)
    }
}

fn matches(condition: Condition<'_>, spec: &DeviceSpec) -> bool {
    match condition {
        Condition::Abi(abi) => spec.abi == abi,
        Condition::Density(density) => spec.density == density,
        Condition::Language(language) => spec.languages.iter().any(|entry| entry == language),
        Condition::ApiAtLeast(api) => spec.api >= api,
        Condition::ApiBelow(api) => spec.api < api,
        // Skipping an unknown condition is safer than delivering a split
        // whose targeting we cannot evaluate.
        Condition::Unknown(_) => false,
    }
}

fn is_base(name: &str) -> bool {
    name == "base" || name == "master"
}

/// Names of the splits delivered to `spec`, in split order.
///
/// The base (or master) split is always delivered; every other split needs
/// all of its conditions to hold.
pub fn choose<'a>(splits: &'a [(String, Vec<String>)], spec: &DeviceSpec) -> Vec<&'a str> {
    splits
        .iter()
        .filter(|(name, conditions)| {
            is_base(name) || conditions.iter().all(|text| matches(condition(text), spec))
        })
        .map(|(name, _)| name.as_str())
        .collect()
}

fn match_reason(condition: Condition<'_>) -> String {
    match condition {
        Condition::Abi(abi) => format!("abi {abi}"),
        Condition::Density(density) => format!("density {density}"),
        Condition::Language(language) => format!("language {language}"),
        Condition::ApiAtLeast(api) => format!("api >= {api}"),
        Condition::ApiBelow(api) => format!("api < {api}"),
        Condition::Unknown(text) => text.to_string(),
    }
}

fn skip_reason(condition: Condition<'_>, spec: &DeviceSpec) -> String {
    match condition {
        Condition::Abi(abi) => format!("abi {abi} not supported"),
        Condition::Density(density) => format!("density {density} not supported"),
        Condition::Language(language) => format!("language {language} not requested"),
        Condition::ApiAtLeast(api) => format!("api {} below {api}", spec.api),
        Condition::ApiBelow(api) => format!("api {} at or above {api}", spec.api),
        Condition::Unknown(text) => format!("condition {text} unsupported"),
    }
}

/// One line per split, saying whether it is delivered and why.
///
/// Lines are sorted so the output is stable regardless of split order.
pub fn explain(splits: &[(String, Vec<String>)], spec: &DeviceSpec) -> Vec<String> {
    let mut lines: Vec<String> = splits
        .iter()
        .map(|(name, conditions)| {
            if is_base(name) {
                return format!("{name}: delivered (base)");
            }

            // The first failing condition is the reason a split is skipped;
            // later failures would only repeat the same verdict.
            if let Some(failure) = conditions
                .iter()
                .map(|text| condition(text))
                .find(|parsed| !matches(*parsed, spec))
            {
                return format!("{name}: skipped ({})", skip_reason(failure, spec));
            }

            let held: Vec<String> = conditions
                .iter()
                .map(|text| match_reason(condition(text)))
                .collect();
            if held.is_empty() {
                format!("{name}: delivered (no conditions)")
            } else {
                format!("{name}: delivered ({})", held.join(", "))
            }
        })
        .collect();

    lines.sort();
    lines
}

/// Names of the delivered splits, in split order.
pub fn selected(splits: &[(String, Vec<String>)], spec: &DeviceSpec) -> Vec<String> {
    choose(splits, spec)
        .into_iter()
        .map(str::to_string)
        .collect()
}

/// Explain the splits each device spec receives, one section per device.
///
/// A header names every spec field, then [`explain`]'s delivered/skipped lines
/// follow with their reasons. Running it for two devices makes a language,
/// density or ABI difference visible line by line.
pub fn explain_devices(splits: &[(String, Vec<String>)], specs: &[DeviceSpec]) -> Vec<String> {
    let mut lines = Vec::new();
    for (index, spec) in specs.iter().enumerate() {
        lines.push(format!("device {}: {}", index + 1, describe(spec)));
        lines.extend(explain(splits, spec));
    }
    lines
}

/// Parse a split listing with one split per line.
///
/// `<name>: <condition> [<condition> ...]`, where a condition is any string
/// [`choose`] evaluates (`abi=arm64-v8a`, `density=xxhdpi`, `language=de`,
/// `api>=24`, ...). A line without conditions (`base:`) is an unconditional
/// split, commas between conditions are accepted, and blank lines and `#`
/// comments are skipped.
pub fn parse_splits(text: &str) -> Vec<(String, Vec<String>)> {
    let mut splits = Vec::new();
    for raw in text.lines() {
        let line = raw.split('#').next().unwrap_or(raw).trim();
        if line.is_empty() {
            continue;
        }
        let (name, conditions) = match line.split_once(':') {
            Some((name, rest)) => (name.trim(), rest),
            None => (line, ""),
        };
        if name.is_empty() {
            continue;
        }
        let conditions: Vec<String> = conditions
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|part| !part.is_empty())
            .map(str::to_string)
            .collect();
        splits.push((name.to_string(), conditions));
    }
    splits
}

/// One-line device description, e.g. `api 34 arm64-v8a xxhdpi en,de`.
///
/// Empty fields are left out so an unset spec has no trailing spaces.
pub fn describe(spec: &DeviceSpec) -> String {
    let mut parts = vec![format!("api {}", spec.api)];
    if !spec.abi.is_empty() {
        parts.push(spec.abi.clone());
    }
    if !spec.density.is_empty() {
        parts.push(spec.density.clone());
    }
    if !spec.languages.is_empty() {
        parts.push(spec.languages.join(","));
    }
    parts.join(" ")
}

/// One-line delivery summary, e.g.
/// `3 of 6 split(s) for api 34 arm64-v8a xxhdpi en`.
pub fn summary(splits: &[(String, Vec<String>)], spec: &DeviceSpec) -> String {
    format!(
        "{} of {} split(s) for {}",
        choose(splits, spec).len(),
        splits.len(),
        describe(spec)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(name: &str, conditions: &[&str]) -> (String, Vec<String>) {
        (
            name.to_string(),
            conditions.iter().map(|text| text.to_string()).collect(),
        )
    }

    fn splits() -> Vec<(String, Vec<String>)> {
        vec![
            split("base", &[]),
            split("base-arm64_v8a", &["abi=arm64-v8a"]),
            split("base-x86", &["abi=x86"]),
            split("base-xxhdpi", &["density=xxhdpi"]),
            split("base-de", &["language=de"]),
            split("base-api-24", &["api>=24", "api<30"]),
        ]
    }

    fn spec() -> DeviceSpec {
        parse("api=34 abi=arm64-v8a density=xxhdpi languages=en")
    }

    #[test]
    fn parse_reads_every_field() {
        let spec = parse("api=34 abi=arm64-v8a density=xxhdpi languages=en,de");
        assert_eq!(spec.api, 34);
        assert_eq!(spec.abi, "arm64-v8a");
        assert_eq!(spec.density, "xxhdpi");
        assert_eq!(spec.languages, vec!["de", "en"]);
    }

    #[test]
    fn parse_defaults_to_empty_spec() {
        let spec = parse("");
        assert_eq!(spec, DeviceSpec::default());
        assert_eq!(spec.api, 0);
        assert_eq!(spec.abi, "");
        assert_eq!(spec.density, "");
        assert!(spec.languages.is_empty());

        // Unknown keys and bare tokens are ignored, not fatal.
        assert_eq!(parse("bogus api=not-a-number"), DeviceSpec::default());
    }

    #[test]
    fn choose_always_includes_base_and_master() {
        let splits = vec![
            split("base", &["abi=x86"]),
            split("master", &["density=mdpi"]),
        ];
        assert_eq!(choose(&splits, &spec()), vec!["base", "master"]);
    }

    #[test]
    fn choose_matches_abi() {
        let splits = vec![
            split("arm64", &["abi=arm64-v8a"]),
            split("x86", &["abi=x86"]),
        ];
        assert_eq!(choose(&splits, &spec()), vec!["arm64"]);
    }

    #[test]
    fn choose_matches_density() {
        let splits = vec![
            split("xxhdpi", &["density=xxhdpi"]),
            split("mdpi", &["density=mdpi"]),
        ];
        assert_eq!(choose(&splits, &spec()), vec!["xxhdpi"]);
    }

    #[test]
    fn choose_matches_language() {
        let splits = vec![
            split("en", &["language=en"]),
            split("de", &["language=de"]),
            split("multi", &["language=en", "language=de"]),
        ];
        assert_eq!(choose(&splits, &spec()), vec!["en"]);
    }

    #[test]
    fn choose_matches_api_range() {
        let splits = vec![
            split("wide", &["api>=24", "api<35"]),
            split("old", &["api>=24", "api<34"]),
            split("at-least", &["api>=34"]),
            split("below", &["api<34"]),
        ];
        assert_eq!(choose(&splits, &spec()), vec!["wide", "at-least"]);
    }

    #[test]
    fn explain_reports_delivered_and_skipped() {
        let lines = explain(&splits(), &spec());
        assert_eq!(
            lines,
            vec![
                "base-api-24: skipped (api 34 at or above 30)",
                "base-arm64_v8a: delivered (abi arm64-v8a)",
                "base-de: skipped (language de not requested)",
                "base-x86: skipped (abi x86 not supported)",
                "base-xxhdpi: delivered (density xxhdpi)",
                "base: delivered (base)",
            ]
        );
    }

    #[test]
    fn selected_returns_chosen_names() {
        assert_eq!(
            selected(&splits(), &spec()),
            vec!["base", "base-arm64_v8a", "base-xxhdpi"]
        );
    }

    #[test]
    fn summary_counts_chosen_splits() {
        assert_eq!(
            summary(&splits(), &spec()),
            "3 of 6 split(s) for api 34 arm64-v8a xxhdpi en"
        );
    }

    #[test]
    fn empty_splits_produce_empty_output() {
        let splits: Vec<(String, Vec<String>)> = Vec::new();
        let spec = parse("");
        assert!(choose(&splits, &spec).is_empty());
        assert!(explain(&splits, &spec).is_empty());
        assert!(selected(&splits, &spec).is_empty());
        assert_eq!(summary(&splits, &spec), "0 of 0 split(s) for api 0");
    }

    #[test]
    fn parse_splits_reads_names_and_conditions() {
        let splits = parse_splits(
            "# listing\n\
             base:\n\
             base-arm64_v8a: abi=arm64-v8a\n\
             base-de: language=de, api>=24\n",
        );
        assert_eq!(splits.len(), 3);
        assert_eq!(splits[0], ("base".to_string(), Vec::new()));
        assert_eq!(
            splits[1],
            (
                "base-arm64_v8a".to_string(),
                vec!["abi=arm64-v8a".to_string()]
            )
        );
        assert_eq!(
            splits[2],
            (
                "base-de".to_string(),
                vec!["language=de".to_string(), "api>=24".to_string()]
            )
        );
    }

    #[test]
    fn describe_names_every_spec_field() {
        assert_eq!(describe(&spec()), "api 34 arm64-v8a xxhdpi en");
        assert_eq!(describe(&parse("")), "api 0");
    }

    #[test]
    fn two_device_specs_get_their_own_language_density_and_abi_splits() {
        let splits = parse_splits(
            "base:\n\
             base-arm64_v8a: abi=arm64-v8a\n\
             base-x86: abi=x86\n\
             base-xxhdpi: density=xxhdpi\n\
             base-hdpi: density=hdpi\n\
             base-en: language=en\n\
             base-de: language=de\n",
        );
        let phone = parse("api=34 abi=arm64-v8a density=xxhdpi languages=en");
        let tablet = parse("api=30 abi=x86 density=hdpi languages=de");
        let report = explain_devices(&splits, &[phone, tablet]);

        // One header per device, then one explanation line per split each.
        assert_eq!(report.len(), 2 + 2 * splits.len());
        assert_eq!(report[0], "device 1: api 34 arm64-v8a xxhdpi en");
        assert!(report.contains(&"base-arm64_v8a: delivered (abi arm64-v8a)".to_string()));
        assert!(report.contains(&"base-x86: skipped (abi x86 not supported)".to_string()));
        assert!(report.contains(&"base-de: skipped (language de not requested)".to_string()));
        assert!(report.contains(&"base-hdpi: skipped (density hdpi not supported)".to_string()));

        // The second device sees the same splits with the opposite verdicts.
        let second = &report[1 + splits.len()..];
        assert_eq!(second[0], "device 2: api 30 x86 hdpi de");
        assert!(second.contains(&"base-x86: delivered (abi x86)".to_string()));
        assert!(second.contains(&"base-de: delivered (language de)".to_string()));
        assert!(second.contains(&"base-en: skipped (language en not requested)".to_string()));
        assert!(second.contains(&"base-hdpi: delivered (density hdpi)".to_string()));
    }
}
