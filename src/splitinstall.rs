//! Split APK installation: pick the split set a device can run and install it
//! as one operation.
//!
//! A split build emits a base APK plus `config.*` APKs for ABI, screen density
//! and language. Installing a mismatched ABI or density split fails on the
//! device, so the set is filtered before `adb install-multiple` runs. Everything
//! here is std only so it can be tested without a device or a build.

/// One APK produced by a split build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitApk {
    pub name: String,
    pub path: String,
    pub size: u64,
}

/// Fields collected for the metadata object currently being read.
#[derive(Default)]
struct MetadataObject {
    path: Option<String>,
    size: u64,
}

/// ABIs that AGP names in `config.<abi>` splits.
const ABIS: [&str; 8] = [
    "armeabi",
    "armeabi-v7a",
    "arm64-v8a",
    "x86",
    "x86_64",
    "mips",
    "mips64",
    "riscv64",
];

/// Named screen densities that AGP names in `config.<density>` splits.
const DENSITIES: [&str; 9] = [
    "ldpi", "mdpi", "tvdpi", "hdpi", "xhdpi", "xxhdpi", "xxxhdpi", "nodpi", "anydpi",
];

/// Parse AGP `output-metadata.json` text into split entries.
///
/// The text is read object by object, so each APK keeps its own `outputFile`
/// and optional `size` even when several objects share a line. Entries are
/// deduped by name because the same split can be listed more than once.
pub fn parse_metadata(text: &str) -> Vec<SplitApk> {
    let mut splits: Vec<SplitApk> = Vec::new();
    let mut objects: Vec<MetadataObject> = Vec::new();

    for line in text.lines() {
        let mut rest = line;
        loop {
            match rest.find(|c: char| c == '{' || c == '}') {
                Some(index) => {
                    let (segment, tail) = rest.split_at(index);
                    read_fields(segment, &mut objects);
                    if tail.starts_with('{') {
                        objects.push(MetadataObject::default());
                    } else {
                        finish_object(&mut objects, &mut splits);
                    }
                    rest = &tail[1..];
                }
                None => {
                    read_fields(rest, &mut objects);
                    break;
                }
            }
        }
    }
    splits
}

/// Read `outputFile` and `size` from a chunk of one metadata object.
fn read_fields(text: &str, objects: &mut [MetadataObject]) {
    let Some(object) = objects.last_mut() else {
        return;
    };
    if let Some(file) = quoted_value(text, "outputFile") {
        object.path = Some(file.to_string());
    }
    if let Some(size) = number_value(text, "size") {
        object.size = size;
    }
}

/// Close the innermost object, keeping it when it named an APK.
fn finish_object(objects: &mut Vec<MetadataObject>, splits: &mut Vec<SplitApk>) {
    let Some(object) = objects.pop() else {
        return;
    };
    let Some(path) = object.path else {
        return;
    };
    let name = file_stem(&path);
    // One split set installs each name once, so a repeated element is noise.
    if splits.iter().any(|split| split.name == name) {
        return;
    }
    splits.push(SplitApk {
        name,
        path,
        size: object.size,
    });
}

/// Value of `"key": "value"` inside `text`, if present.
fn quoted_value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("\"{key}\"");
    let rest = text.split_once(&needle)?.1;
    let rest = rest.trim_start().strip_prefix(':')?.trim_start();
    rest.strip_prefix('"')?.split_once('"').map(|(value, _)| value)
}

/// Value of `"key": 123` inside `text`, if present.
fn number_value(text: &str, key: &str) -> Option<u64> {
    let needle = format!("\"{key}\"");
    let rest = text.split_once(&needle)?.1;
    let rest = rest.trim_start().strip_prefix(':')?.trim_start();
    let end = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    rest[..end].parse().ok()
}

/// File stem of a metadata `outputFile`, ignoring any directory part.
fn file_stem(file: &str) -> String {
    let base = file
        .rsplit(|c: char| c == '/' || c == '\\')
        .next()
        .unwrap_or(file);
    match base.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem.to_string(),
        _ => base.to_string(),
    }
}

/// The base APK is the one every install needs.
fn is_base(name: &str) -> bool {
    name.eq_ignore_ascii_case("base")
}

/// Whether `split` can be installed on a device with these qualifiers.
///
/// The base APK is always required. A `config.*` split is kept only when its
/// qualifier matches the device; unclassified config splits pass because
/// dropping an APK the device needs is worse than an install-time error.
pub fn compatible(split: &SplitApk, abi: &str, density: &str, language: &str) -> bool {
    if is_base(&split.name) {
        return true;
    }
    let Some(qualifier) = split.name.strip_prefix("config.") else {
        return true;
    };
    if is_abi(qualifier) {
        return abi_matches(qualifier, abi);
    }
    if is_density(qualifier) {
        return qualifier.eq_ignore_ascii_case(density);
    }
    if let Some(lang) = language_qualifier(qualifier) {
        return !language.is_empty() && lang.eq_ignore_ascii_case(language_prefix(language));
    }
    true
}

/// Whether a qualifier names a CPU ABI.
fn is_abi(qualifier: &str) -> bool {
    let normalized = qualifier.replace('_', "-");
    ABIS.iter().any(|abi| {
        abi.eq_ignore_ascii_case(qualifier) || abi.eq_ignore_ascii_case(&normalized)
    })
}

/// Compare ABI names with both separators: AGP generations emit `arm64_v8a`
/// and `arm64-v8a` for the same device.
fn abi_matches(qualifier: &str, abi: &str) -> bool {
    qualifier
        .replace('_', "-")
        .eq_ignore_ascii_case(&abi.replace('_', "-"))
}

/// Whether a qualifier names a screen density.
fn is_density(qualifier: &str) -> bool {
    DENSITIES
        .iter()
        .any(|density| density.eq_ignore_ascii_case(qualifier))
        || qualifier.to_ascii_lowercase().ends_with("dpi")
}

/// The language code of a qualifier such as `en` or `pt_BR`, if it is one.
fn language_qualifier(text: &str) -> Option<&str> {
    let (lang, region) = match text.split_once('_') {
        Some((lang, region)) => (lang, Some(region)),
        None => (text, None),
    };
    // Two or three letters is what separates `en` from `x86` and `hdpi`.
    if !(2..=3).contains(&lang.len()) || !lang.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    if let Some(region) = region {
        if region.is_empty() || !region.chars().all(|c| c.is_ascii_alphanumeric()) {
            return None;
        }
    }
    Some(lang)
}

/// First language subtag of a user tag (`pt-BR` and `pt_BR` both give `pt`).
fn language_prefix(tag: &str) -> &str {
    tag.split(|c: char| c == '_' || c == '-').next().unwrap_or(tag)
}

/// Pick the install set: base first, then compatible splits sorted by name.
pub fn select(splits: &[SplitApk], abi: &str, density: &str, language: &str) -> Vec<SplitApk> {
    let mut chosen: Vec<SplitApk> = splits
        .iter()
        .filter(|split| is_base(&split.name))
        .cloned()
        .collect();
    let mut configs: Vec<SplitApk> = splits
        .iter()
        .filter(|split| !is_base(&split.name) && compatible(split, abi, density, language))
        .cloned()
        .collect();
    // Stable name order keeps the adb command reproducible between runs.
    configs.sort_by(|a, b| a.name.cmp(&b.name));
    chosen.extend(configs);
    chosen
}

/// `adb install-multiple` command for one device and one split set.
pub fn install_args(serial: &str, apks: &[String]) -> Vec<String> {
    let mut args: Vec<String> = vec![
        "adb".to_string(),
        "-s".to_string(),
        serial.to_string(),
        "install-multiple".to_string(),
        // -r keeps user data when the same package is reinstalled.
        "-r".to_string(),
    ];
    args.extend(apks.iter().cloned());
    args
}

/// A compatible split set and the single install command for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallOperation {
    /// Splits selected for this device, base first.
    pub splits: Vec<SplitApk>,
    /// Full `adb install-multiple` argument vector.
    pub args: Vec<String>,
}

/// Select splits for the device and prepare one `install-multiple` command.
///
/// Fails when the selected set has no base APK: config splits alone are never
/// installable.
pub fn operation(
    splits: &[SplitApk],
    serial: &str,
    abi: &str,
    density: &str,
    language: &str,
) -> Result<InstallOperation, String> {
    let chosen = select(splits, abi, density, language);
    if !chosen.iter().any(|split| is_base(&split.name)) {
        return Err("the split set has no base APK".to_string());
    }
    let apks: Vec<String> = chosen.iter().map(|split| split.path.clone()).collect();
    Ok(InstallOperation {
        args: install_args(serial, &apks),
        splits: chosen,
    })
}

impl InstallOperation {
    /// Check the `adb install-multiple` output for this operation.
    pub fn confirm(&self, output: &str) -> Result<(), String> {
        parse_install_output(output)
    }
}

/// Check the output of `adb install-multiple`.
///
/// Requires a `Success` line. `Failure [CODE]` lines contribute the code and
/// `adb: failed to install ...` lines the adb text; empty or unrelated output
/// is returned as-is so the caller can show what the device said.
pub fn parse_install_output(output: &str) -> Result<(), String> {
    let mut failure: Option<String> = None;
    for line in output.lines() {
        let line = line.trim();
        if line.eq_ignore_ascii_case("Success") {
            return Ok(());
        }
        if failure.is_some() {
            continue;
        }
        if let Some(index) = line.find("Failure") {
            let reason = line[index + "Failure".len()..]
                .trim()
                .trim_start_matches('[')
                .trim_end_matches(']')
                .trim();
            failure = Some(if reason.is_empty() {
                "adb install failed".to_string()
            } else {
                reason.to_string()
            });
        } else if line.to_ascii_lowercase().contains("failed to install") {
            failure = Some(line.to_string());
        }
    }
    Err(failure.unwrap_or_else(|| {
        let text = output.trim();
        if text.is_empty() {
            "empty adb install output".to_string()
        } else {
            text.to_string()
        }
    }))
}

/// Sum of the APK sizes, saturating instead of overflowing on absurd input.
pub fn total_size(splits: &[SplitApk]) -> u64 {
    splits
        .iter()
        .fold(0, |total, split| total.saturating_add(split.size))
}

/// One-line install summary such as `3 split(s), 12.5 MB`.
pub fn summary(splits: &[SplitApk]) -> String {
    format!(
        "{} split(s), {}",
        splits.len(),
        human_size(total_size(splits))
    )
}

/// Format a byte count with binary units, keeping a decimal only when it
/// carries information (`12.5 MB`, but `12 MB`).
fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        return format!("{bytes} B");
    }
    if (value - value.round()).abs() < 0.05 {
        format!("{:.0} {}", value, UNITS[unit])
    } else {
        format!("{:.1} {}", value, UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(name: &str, size: u64) -> SplitApk {
        SplitApk {
            name: name.to_string(),
            path: format!("{name}.apk"),
            size,
        }
    }

    const METADATA: &str = r#"{
  "version": 3,
  "artifactType": { "type": "APK", "kind": "Directory" },
  "applicationId": "com.example.app",
  "elements": [
    {
      "type": "SINGLE",
      "outputFile": "app-debug.apk",
      "size": 1048576
    },
    {
      "type": "SPLIT",
      "filters": [],
      "outputFile": "config.arm64-v8a.apk",
      "size": 524288
    }
  ]
}"#;

    #[test]
    fn parses_two_splits_with_sizes() {
        let splits = parse_metadata(METADATA);
        assert_eq!(splits.len(), 2);
        assert_eq!(splits[0].name, "app-debug");
        assert_eq!(splits[0].path, "app-debug.apk");
        assert_eq!(splits[0].size, 1048576);
        assert_eq!(splits[1].name, "config.arm64-v8a");
        assert_eq!(splits[1].size, 524288);
    }

    #[test]
    fn dedupes_repeated_names() {
        let text = r#"{
  "elements": [
    { "outputFile": "base.apk", "size": 10 },
    { "outputFile": "base.apk", "size": 10 }
  ]
}"#;
        let splits = parse_metadata(text);
        assert_eq!(splits.len(), 1);
        assert_eq!(splits[0].name, "base");
    }

    #[test]
    fn base_split_is_always_compatible() {
        let base = split("base", 100);
        assert!(compatible(&base, "x86", "hdpi", "en"));
        assert!(compatible(&base, "", "", ""));
    }

    #[test]
    fn abi_split_needs_matching_abi() {
        let abi = split("config.arm64-v8a", 1);
        assert!(compatible(&abi, "arm64-v8a", "xxhdpi", "en"));
        assert!(!compatible(&abi, "x86", "xxhdpi", "en"));
    }

    #[test]
    fn density_split_needs_matching_density() {
        let density = split("config.xxhdpi", 1);
        assert!(compatible(&density, "arm64-v8a", "xxhdpi", "en"));
        assert!(!compatible(&density, "arm64-v8a", "hdpi", "en"));
    }

    #[test]
    fn language_split_matches_prefix_and_region() {
        let lang = split("config.pt_BR", 1);
        assert!(compatible(&lang, "x86", "hdpi", "pt"));
        assert!(compatible(&lang, "x86", "hdpi", "pt-BR"));
        assert!(!compatible(&lang, "x86", "hdpi", "en"));
    }

    #[test]
    fn select_puts_base_first_then_sorted_compatible() {
        let splits = vec![
            split("config.xxhdpi", 1),
            split("config.en", 1),
            split("base", 1),
            split("config.arm64-v8a", 1),
            split("config.hdpi", 1),
        ];
        let chosen = select(&splits, "arm64-v8a", "xxhdpi", "en");
        let names: Vec<&str> = chosen.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["base", "config.arm64-v8a", "config.en", "config.xxhdpi"]
        );
    }

    #[test]
    fn install_args_use_one_install_multiple_command() {
        let apks = vec!["base.apk".to_string(), "config.en.apk".to_string()];
        let expected: Vec<String> = [
            "adb",
            "-s",
            "emulator-5554",
            "install-multiple",
            "-r",
            "base.apk",
            "config.en.apk",
        ]
        .iter()
        .map(|part| part.to_string())
        .collect();
        assert_eq!(install_args("emulator-5554", &apks), expected);
    }

    #[test]
    fn total_size_sums_every_split() {
        let splits = vec![
            split("base", 1000),
            split("config.en", 24),
            split("config.xxhdpi", 6),
        ];
        assert_eq!(total_size(&splits), 1030);
    }

    #[test]
    fn summary_reports_count_and_human_size() {
        let splits = vec![
            split("base", 10 * 1024 * 1024),
            split("config.en", 2 * 1024 * 1024),
            split("config.xxhdpi", 512 * 1024),
        ];
        assert_eq!(summary(&splits), "3 split(s), 12.5 MB");
    }

    #[test]
    fn empty_metadata_yields_no_splits() {
        assert!(parse_metadata("").is_empty());
        assert_eq!(summary(&[]), "0 split(s), 0 B");
    }

    #[test]
    fn operation_selects_compatible_splits_and_one_command() {
        let splits = vec![
            split("base", 1),
            split("config.arm64-v8a", 1),
            split("config.x86", 1),
            split("config.xxhdpi", 1),
            split("config.hdpi", 1),
            split("config.en", 1),
        ];
        let operation = operation(&splits, "emulator-5554", "arm64-v8a", "xxhdpi", "en").unwrap();
        let names: Vec<&str> = operation
            .splits
            .iter()
            .map(|split| split.name.as_str())
            .collect();
        assert_eq!(
            names,
            vec!["base", "config.arm64-v8a", "config.en", "config.xxhdpi"]
        );
        let paths: Vec<String> = operation
            .splits
            .iter()
            .map(|split| split.path.clone())
            .collect();
        assert_eq!(operation.args, install_args("emulator-5554", &paths));
        assert_eq!(operation.args[3], "install-multiple");
    }

    #[test]
    fn operation_needs_a_base_split() {
        let error = operation(
            &[split("config.en", 1)],
            "emulator-5554",
            "x86",
            "hdpi",
            "en",
        )
        .unwrap_err();
        assert!(error.contains("base"), "{error}");
        assert!(operation(&[], "serial", "x86", "hdpi", "en").is_err());
    }

    #[test]
    fn confirm_accepts_a_success_line() {
        let splits = vec![split("base", 1)];
        let operation = operation(&splits, "serial", "x86", "hdpi", "en").unwrap();
        assert_eq!(
            operation.confirm("Performing Streamed Install\nSuccess\n"),
            Ok(())
        );
        assert_eq!(operation.confirm("success"), Ok(()));
    }

    #[test]
    fn confirm_surfaces_failure_codes_and_adb_text() {
        assert_eq!(
            parse_install_output(
                "Performing Streamed Install\nFailure [INSTALL_FAILED_INSUFFICIENT_STORAGE]\n"
            ),
            Err("INSTALL_FAILED_INSUFFICIENT_STORAGE".to_string())
        );
        let adb = "adb: failed to install base.apk: closed";
        assert_eq!(parse_install_output(adb), Err(adb.to_string()));
    }

    #[test]
    fn confirm_rejects_empty_and_unrelated_output() {
        assert!(parse_install_output("")
            .unwrap_err()
            .contains("empty adb install output"));
        assert_eq!(
            parse_install_output("Performing Streamed Install"),
            Err("Performing Streamed Install".to_string())
        );
    }

    #[test]
    fn install_args_keep_a_path_with_spaces_whole() {
        let args = install_args("serial", &["dir with space/base.apk".to_string()]);
        assert_eq!(
            args.last().map(String::as_str),
            Some("dir with space/base.apk")
        );
        assert_eq!(args.len(), 6);
    }
}
