//! Bundle-based deployment: pick the APK splits one device needs and build the
//! `bundletool` commands around them.
//!
//! A `.aab` is never installed directly. `bundletool` expands it into an APK set
//! containing a base APK plus configuration splits for ABI, screen density,
//! language and features. Installing every split wastes space and can fail when
//! a split targets an ABI the device does not have, so selection is filtered
//! against the device's ABI, density and language first. Everything here is
//! pure string work so it can be tested without a device, a bundle, or
//! `bundletool` on `PATH`.

use std::collections::BTreeSet;

/// One bundle's split listing: the base APK and every configuration split.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SplitSet {
    pub base: String,
    pub splits: Vec<String>,
}

/// Known ABI tokens, longest first so `x86_64` is not read as `x86`.
const ABI_TOKENS: [&str; 4] = ["arm64_v8a", "armeabi_v7a", "x86_64", "x86"];
/// Density buckets that can appear in a split name.
const DENSITY_TOKENS: [&str; 5] = ["mdpi", "hdpi", "xhdpi", "xxhdpi", "xxxhdpi"];

/// File name part of a path written with either separator.
fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// File name without the `.apk` suffix, lowercased for token matching.
fn split_stem(path: &str) -> String {
    let name = file_name(path);
    let name = name.strip_suffix(".apk").unwrap_or(name);
    name.to_ascii_lowercase()
}

/// The base APK is `base-master.apk` (or a bare `base.apk`).
///
/// Only this one is unconditional: `base-arm64_v8a.apk` is still an ABI split
/// even though its name starts with `base`.
fn is_base(stem: &str) -> bool {
    stem == "base" || stem.starts_with("base-master")
}

/// Parse a split listing into the base APK and the sorted, deduped rest.
///
/// Lines are paths such as `splits/base-master.apk` or `splits/base-hdpi.apk`;
/// blank lines are ignored. The first `base-master` line wins as the base.
pub fn parse_splits(text: &str) -> SplitSet {
    let mut set = SplitSet::default();
    let mut splits = BTreeSet::new();
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        if set.base.is_empty() && is_base(&split_stem(line)) {
            set.base = line.to_string();
        } else if line != set.base.as_str() {
            splits.insert(line.to_string());
        }
    }
    set.splits = splits.into_iter().collect();
    set
}

/// ABI comparison ignores `-` versus `_`: `arm64-v8a` and `arm64_v8a` are one
/// device ABI, only written differently by different tools.
fn normalize_abi(abi: &str) -> String {
    abi.to_ascii_lowercase().replace('-', "_")
}

/// Whether `needle` occurs in `haystack` on token boundaries.
///
/// The stem has already had `-` folded to `_`, so a boundary is the start, the
/// end, or another `_`. This keeps `x86` from matching inside `x86_64` when the
/// longer token was not found first.
fn has_bounded(haystack: &str, needle: &str) -> bool {
    let bytes = haystack.as_bytes();
    let mut from = 0;
    while let Some(pos) = haystack[from..].find(needle) {
        let start = from + pos;
        let end = start + needle.len();
        let before = start == 0 || bytes[start - 1] == b'_';
        let after = end == bytes.len() || bytes[end] == b'_';
        if before && after {
            return true;
        }
        from = start + 1;
    }
    false
}

fn abi_token(stem: &str) -> Option<&'static str> {
    ABI_TOKENS
        .iter()
        .copied()
        .find(|&token| has_bounded(stem, token))
}

fn density_token(stem: &str) -> Option<&'static str> {
    stem.split('_').find_map(|segment| {
        DENSITY_TOKENS
            .iter()
            .copied()
            .find(|&token| token == segment)
    })
}

/// A two-letter alphabetic token is a language split (`feature-x-de.apk`).
fn language_token(stem: &str) -> Option<&str> {
    stem.split('_')
        .find(|segment| segment.len() == 2 && segment.bytes().all(|b| b.is_ascii_alphabetic()))
}

/// Whether `split` can be installed on a device with this ABI, density and
/// language.
///
/// The base APK always fits. A split carrying a known ABI, density or language
/// token must match the device; splits with no recognized token (feature
/// modules, for example) pass through.
pub fn compatible(split: &str, abi: &str, density: &str, language: &str) -> bool {
    let stem = split_stem(split);
    if is_base(&stem) {
        return true;
    }
    let normalized = stem.replace('-', "_");

    if let Some(token) = abi_token(&normalized) {
        if token != normalize_abi(abi).as_str() {
            return false;
        }
    }
    if let Some(token) = density_token(&normalized) {
        if token != density.to_ascii_lowercase().as_str() {
            return false;
        }
    }
    if let Some(token) = language_token(&normalized) {
        let wanted: String = language.chars().take(2).collect();
        if token != wanted.to_ascii_lowercase().as_str() {
            return false;
        }
    }
    true
}

/// The install set for one device: base first, then every compatible split.
pub fn select(set: &SplitSet, abi: &str, density: &str, language: &str) -> Vec<String> {
    let mut chosen = Vec::new();
    if !set.base.is_empty() {
        chosen.push(set.base.clone());
    }
    for split in &set.splits {
        if compatible(split, abi, density, language) {
            chosen.push(split.clone());
        }
    }
    chosen
}

/// bundletool's device spec wants a numeric dpi, while the rest of this module
/// works with bucket names; map the buckets and accept a numeric string as is.
fn density_dpi(density: &str) -> u32 {
    match density.to_ascii_lowercase().as_str() {
        "mdpi" => 160,
        "hdpi" => 240,
        "xhdpi" => 320,
        "xxhdpi" => 480,
        "xxxhdpi" => 640,
        other => other.parse().unwrap_or(0),
    }
}

fn json_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other if other < ' ' => out.push_str(&format!("\\u{:04x}", other as u32)),
            other => out.push(other),
        }
    }
    out
}

/// A bundletool device spec as a one-line JSON object.
pub fn device_spec(abi: &str, density: &str, sdk: u32, languages: &[String]) -> String {
    let abis = if abi.is_empty() {
        String::new()
    } else {
        format!("\"{}\"", json_escape(abi))
    };
    let locales = languages
        .iter()
        .map(|language| format!("\"{}\"", json_escape(language)))
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"supportedAbis\":[{}],\"screenDensity\":{},\"sdkVersion\":{},\"supportedLocales\":[{}]}}",
        abis,
        density_dpi(density),
        sdk,
        locales
    )
}

/// `bundletool build-apks` for a bundle, optionally restricted to one device.
pub fn build_apks_command(bundle: &str, apks: &str, device_spec_path: Option<&str>) -> String {
    let mut command = format!("bundletool build-apks --bundle={bundle} --output={apks}");
    if let Some(path) = device_spec_path {
        command.push_str(&format!(" --device-spec={path}"));
    }
    command
}

/// `bundletool install-apks` for one connected device.
pub fn install_command(apks: &str, serial: &str) -> String {
    format!("bundletool install-apks --apks={apks} --device-id={serial}")
}

/// Everything needed to install one bundle on one device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallPlan {
    /// Base first, then every compatible split.
    pub apks: Vec<String>,
    /// `adb install-multiple` for exactly those files, empty when none fit.
    pub install: String,
    /// bundletool alternative that installs the whole `.apks` set.
    pub bundletool: String,
    /// bundletool device spec JSON matching the device.
    pub device_spec: String,
    /// One-line description.
    pub summary: String,
}

/// Prepare the device-filtered install of one bundle.
///
/// `apks` is the `.apks` file bundletool produced; it is only used for the
/// bundletool alternative, while the adb command lists the selected split
/// files themselves.
pub fn install_plan(
    set: &SplitSet,
    serial: &str,
    abi: &str,
    density: &str,
    language: &str,
    sdk: u32,
    apks: &str,
) -> InstallPlan {
    let chosen = select(set, abi, density, language);
    let install = if chosen.is_empty() {
        "No compatible splits: nothing to install".to_string()
    } else {
        format!("adb -s {serial} install-multiple -r {}", chosen.join(" "))
    };
    let summary = format!(
        "{} split(s) for {serial} ({} ABI, {density}, {language})",
        chosen.len(),
        if abi.is_empty() { "any" } else { abi }
    );
    InstallPlan {
        install,
        bundletool: install_command(apks, serial),
        device_spec: device_spec(abi, density, sdk, &[language.to_string()]),
        summary,
        apks: chosen,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_keeps_base_and_sorts_deduped_splits() {
        let set = parse_splits(
            "splits/base-hdpi.apk\n\
             splits/base-master.apk\n\
             splits/base-arm64_v8a.apk\n\
             splits/feature-x-de.apk\n\
             splits/base-hdpi.apk\n",
        );
        assert_eq!(set.base, "splits/base-master.apk");
        assert_eq!(
            set.splits,
            vec![
                "splits/base-arm64_v8a.apk".to_string(),
                "splits/base-hdpi.apk".to_string(),
                "splits/feature-x-de.apk".to_string(),
            ]
        );
    }

    #[test]
    fn parse_empty_listing_has_no_base_and_no_splits() {
        let set = parse_splits("  \n\n");
        assert!(set.base.is_empty());
        assert!(set.splits.is_empty());
    }

    #[test]
    fn base_always_fits() {
        assert!(compatible("splits/base-master.apk", "x86", "hdpi", "de"));
    }

    #[test]
    fn abi_split_needs_the_matching_abi() {
        assert!(compatible(
            "splits/base-arm64_v8a.apk",
            "arm64-v8a",
            "xxhdpi",
            "en"
        ));
        // The device may spell the same ABI with a hyphen.
        assert!(compatible(
            "splits/base-arm64-v8a.apk",
            "arm64_v8a",
            "xxhdpi",
            "en"
        ));
        // x86_64 must not be accepted as plain x86.
        assert!(!compatible("splits/base-x86_64.apk", "x86", "xxhdpi", "en"));
        assert!(!compatible(
            "splits/base-armeabi_v7a.apk",
            "arm64-v8a",
            "xxhdpi",
            "en"
        ));
    }

    #[test]
    fn density_split_needs_the_matching_bucket() {
        assert!(compatible(
            "splits/base-xxhdpi.apk",
            "arm64-v8a",
            "xxhdpi",
            "en"
        ));
        assert!(!compatible(
            "splits/base-xhdpi.apk",
            "arm64-v8a",
            "xxhdpi",
            "en"
        ));
    }

    #[test]
    fn language_split_needs_the_language_prefix() {
        assert!(compatible(
            "splits/feature-x-de.apk",
            "arm64-v8a",
            "hdpi",
            "de-DE"
        ));
        assert!(!compatible(
            "splits/feature-x-de.apk",
            "arm64-v8a",
            "hdpi",
            "en-US"
        ));
        // A feature split without a config token is not filtered.
        assert!(compatible(
            "splits/feature-x.apk",
            "arm64-v8a",
            "hdpi",
            "en-US"
        ));
    }

    #[test]
    fn select_keeps_base_first_then_compatible_splits() {
        let set = parse_splits(
            "splits/base-master.apk\n\
             splits/base-x86.apk\n\
             splits/base-arm64_v8a.apk\n\
             splits/base-hdpi.apk\n\
             splits/base-xxhdpi.apk\n\
             splits/feature-x-de.apk\n\
             splits/feature-x-en.apk\n",
        );
        assert_eq!(
            select(&set, "arm64-v8a", "hdpi", "de-AT"),
            vec![
                "splits/base-master.apk".to_string(),
                "splits/base-arm64_v8a.apk".to_string(),
                "splits/base-hdpi.apk".to_string(),
                "splits/feature-x-de.apk".to_string(),
            ]
        );
    }

    #[test]
    fn device_spec_has_the_bundletool_fields() {
        let languages = vec!["en-US".to_string(), "de-DE".to_string()];
        let spec = device_spec("arm64-v8a", "xxhdpi", 34, &languages);
        assert!(spec.starts_with('{') && spec.ends_with('}'));
        assert!(!spec.contains('\n'));
        assert!(spec.contains("\"supportedAbis\":[\"arm64-v8a\"]"));
        assert!(spec.contains("\"screenDensity\":480"));
        assert!(spec.contains("\"sdkVersion\":34"));
        assert!(spec.contains("\"supportedLocales\":[\"en-US\",\"de-DE\"]"));
    }

    #[test]
    fn build_apks_command_includes_optional_device_spec() {
        assert_eq!(
            build_apks_command("app.aab", "app.apks", None),
            "bundletool build-apks --bundle=app.aab --output=app.apks"
        );
        assert_eq!(
            build_apks_command("app.aab", "app.apks", Some("device.json")),
            "bundletool build-apks --bundle=app.aab --output=app.apks --device-spec=device.json"
        );
    }

    #[test]
    fn install_command_targets_apks_and_serial() {
        assert_eq!(
            install_command("app.apks", "emulator-5554"),
            "bundletool install-apks --apks=app.apks --device-id=emulator-5554"
        );
    }

    #[test]
    fn install_plan_keeps_only_device_compatible_splits() {
        let set = parse_splits(
            "splits/base-master.apk\n\
             splits/base-arm64_v8a.apk\n\
             splits/base-x86_64.apk\n\
             splits/base-xxhdpi.apk\n\
             splits/base-hdpi.apk\n\
             splits/feature-x-de.apk\n\
             splits/feature-x-fr.apk\n",
        );
        let plan = install_plan(
            &set,
            "emulator-5554",
            "arm64-v8a",
            "xxhdpi",
            "de",
            34,
            "app.apks",
        );
        assert_eq!(
            plan.apks,
            vec![
                "splits/base-master.apk".to_string(),
                "splits/base-arm64_v8a.apk".to_string(),
                "splits/base-xxhdpi.apk".to_string(),
                "splits/feature-x-de.apk".to_string(),
            ]
        );
        assert!(plan
            .install
            .starts_with("adb -s emulator-5554 install-multiple -r splits/base-master.apk"));
        assert_eq!(
            plan.bundletool,
            "bundletool install-apks --apks=app.apks --device-id=emulator-5554"
        );
        assert!(plan.device_spec.contains("\"screenDensity\":480"));
        assert!(plan.device_spec.contains("\"supportedLocales\":[\"de\"]"));
        assert_eq!(
            plan.summary,
            "4 split(s) for emulator-5554 (arm64-v8a ABI, xxhdpi, de)"
        );
    }

    #[test]
    fn install_plan_without_a_base_refuses_to_install() {
        let plan = install_plan(
            &SplitSet::default(),
            "serial",
            "",
            "mdpi",
            "en",
            30,
            "app.apks",
        );
        assert!(plan.apks.is_empty());
        assert!(plan.install.contains("nothing to install"));
        assert!(plan.summary.starts_with("0 split(s)"));
    }
}
