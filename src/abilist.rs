//! Device ABI list parsing for the Device Manager.
//!
//! Android reports the ABIs a device supports through `getprop`:
//! `ro.product.cpu.abilist` (all ABIs, most preferred first), with
//! `ro.product.cpu.abilist64` and `ro.product.cpu.abi` as older fallbacks.
//! The reported order is the device's own preference order, so it is kept
//! exactly as reported instead of being sorted.

/// Parse the supported ABI list from `getprop` output.
///
/// The merged `ro.product.cpu.abilist` property wins; `abilist64` is only a
/// fallback for devices that predate it. Values are comma separated, trimmed,
/// deduplicated and kept in the reported order because that order is the
/// device's preference order.
/// Split one getprop line: `key=value` or the real-device `[key]: [value]`.
///
/// A phone's `getprop` prints brackets while fixtures and emulator wrappers
/// print `key=value`; both must feed the same parser.
fn property(line: &str) -> Option<(&str, &str)> {
    let line = line.trim();
    if let Some(rest) = line.strip_prefix('[') {
        let close = rest.find("]: [")?;
        let key = &rest[..close];
        let value = &rest[close + 4..];
        let value = value.strip_suffix(']').unwrap_or(value);
        return Some((key, value));
    }
    line.split_once('=').map(|(key, value)| (key.trim(), value))
}

pub fn parse(text: &str) -> Vec<String> {
    let mut merged = None;
    let mut wide = None;

    for line in text.lines() {
        let Some((key, value)) = property(line) else {
            continue;
        };
        match key {
            "ro.product.cpu.abilist" => merged = Some(value),
            "ro.product.cpu.abilist64" => wide = Some(value),
            _ => {}
        }
    }

    // An empty merged property means the device never set it, so the 64-bit
    // list is still the better answer than no list at all.
    let chosen = merged
        .filter(|value| !value.trim().is_empty())
        .or(wide)
        .unwrap_or_default();

    split_abis(chosen)
}

fn split_abis(value: &str) -> Vec<String> {
    let mut abis: Vec<String> = Vec::new();

    for abi in value.split(',') {
        let abi = abi.trim();
        // Trailing commas and unset properties produce empty fields; repeats
        // add nothing because only the first position carries preference.
        if abi.is_empty() || abis.iter().any(|seen| seen.as_str() == abi) {
            continue;
        }
        abis.push(abi.to_string());
    }

    abis
}

/// The ABI the device prefers, i.e. the first entry it reports.
pub fn preferred(abis: &[String]) -> Option<&String> {
    abis.first()
}

/// Whether the device supports `abi`.
///
/// A match is either exact or a family prefix ending at a `-` boundary, so
/// `arm64` matches `arm64-v8a` but `arm` does not.
pub fn supports(abis: &[String], abi: &str) -> bool {
    abis.iter().any(|entry| {
        let entry = entry.as_str();
        entry == abi
            || entry
                .strip_prefix(abi)
                .is_some_and(|rest| rest.starts_with('-'))
    })
}

/// The single ABI from the legacy `ro.product.cpu.abi` property.
pub fn legacy(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let value = line.trim().strip_prefix("ro.product.cpu.abi=")?.trim();
        // Empty values are treated as unset so callers can fall back.
        if value.is_empty() {
            None
        } else {
            Some(value.to_string())
        }
    })
}

/// adb command that prints the device's property list.
pub fn command(serial: &str) -> String {
    format!("adb -s {serial} shell getprop")
}

/// Required ABIs the device does not support, in input order.
pub fn missing(abis: &[String], required: &[String]) -> Vec<String> {
    required
        .iter()
        .filter(|abi| !supports(abis, abi))
        .cloned()
        .collect()
}

/// Whether this host's own ABI is supported by the device.
pub fn runs_host_abi(abis: &[String]) -> bool {
    supports(abis, host_abi())
}

/// One-line label for the Device Manager, e.g.
/// `3 ABI(s): arm64-v8a, armeabi-v7a, armeabi`.
pub fn summary(abis: &[String]) -> String {
    if abis.is_empty() {
        // No trailing colon when there is nothing to list.
        return "0 ABI(s)".to_string();
    }
    format!("{} ABI(s): {}", abis.len(), abis.join(", "))
}

/// The ABI that runs natively on this host.
///
/// Android emulator images are keyed by the host CPU, so x86_64 hosts (this
/// Windows port included) use x86_64 images and ARM hosts use `arm64-v8a`.
pub fn host_abi() -> &'static str {
    if cfg!(target_arch = "x86_64") {
        "x86_64"
    } else {
        "arm64-v8a"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn abis(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn parses_reported_abi_list_in_order() {
        let text = "ro.product.model=Pixel\n\
                    ro.product.cpu.abilist=arm64-v8a,armeabi-v7a,armeabi\n";
        assert_eq!(parse(text), abis(&["arm64-v8a", "armeabi-v7a", "armeabi"]));
    }

    #[test]
    fn parse_trims_and_dedupes() {
        let text = "ro.product.cpu.abilist=arm64-v8a, armeabi-v7a,,arm64-v8a,armeabi\n";
        assert_eq!(parse(text), abis(&["arm64-v8a", "armeabi-v7a", "armeabi"]));
    }

    #[test]
    fn parse_falls_back_to_abilist64() {
        let only64 = "ro.product.cpu.abilist64=arm64-v8a,armeabi-v7a\n";
        assert_eq!(parse(only64), abis(&["arm64-v8a", "armeabi-v7a"]));

        // An empty merged property is the same as absent.
        let empty_merged = "ro.product.cpu.abilist=\nro.product.cpu.abilist64=x86_64\n";
        assert_eq!(parse(empty_merged), abis(&["x86_64"]));

        // The merged list wins when both properties are present.
        let both = "ro.product.cpu.abilist64=arm64-v8a\nro.product.cpu.abilist=armeabi-v7a\n";
        assert_eq!(parse(both), abis(&["armeabi-v7a"]));
    }

    #[test]
    fn preferred_is_first_entry() {
        let list = abis(&["arm64-v8a", "armeabi-v7a"]);
        assert_eq!(preferred(&list).map(String::as_str), Some("arm64-v8a"));
        assert_eq!(preferred(&[]), None);
    }

    #[test]
    fn supports_exact_abi() {
        assert!(supports(
            &abis(&["arm64-v8a", "armeabi-v7a"]),
            "armeabi-v7a"
        ));
    }

    #[test]
    fn supports_family_prefix_at_boundary() {
        assert!(supports(&abis(&["arm64-v8a"]), "arm64"));
    }

    #[test]
    fn supports_rejects_unknown_or_partial_family() {
        let list = abis(&["arm64-v8a"]);
        assert!(!supports(&list, "arm"));
        assert!(!supports(&list, "x86_64"));
        assert!(!supports(&list, "arm64-v8"));
    }

    #[test]
    fn legacy_reads_single_abi() {
        let text = "ro.product.cpu.abilist=arm64-v8a\nro.product.cpu.abi=armeabi-v7a\n";
        assert_eq!(legacy(text).as_deref(), Some("armeabi-v7a"));
        assert_eq!(legacy("ro.product.cpu.abi=\n"), None);
    }

    #[test]
    fn summary_lists_count_and_names() {
        let list = abis(&["arm64-v8a", "armeabi-v7a", "armeabi"]);
        assert_eq!(summary(&list), "3 ABI(s): arm64-v8a, armeabi-v7a, armeabi");
        assert_eq!(summary(&[]), "0 ABI(s)");
    }

    #[test]
    fn host_abi_is_never_empty() {
        assert!(!host_abi().is_empty());
    }

    #[test]
    fn empty_text_yields_no_abis() {
        assert!(parse("").is_empty());
        assert_eq!(legacy(""), None);
    }

    #[test]
    fn command_names_the_device() {
        assert_eq!(
            command("emulator-5554"),
            "adb -s emulator-5554 shell getprop"
        );
    }

    #[test]
    fn missing_lists_only_unsupported_abis() {
        let device = abis(&["arm64-v8a", "armeabi-v7a"]);
        let required = abis(&["arm64-v8a", "x86_64", "armeabi"]);
        assert_eq!(missing(&device, &required), abis(&["x86_64"]));
        assert!(missing(&device, &[]).is_empty());
    }

    #[test]
    fn host_abi_is_supported_by_an_emulator_list() {
        let list = abis(&["x86_64", "arm64-v8a"]);
        assert!(runs_host_abi(&list));
        assert!(!runs_host_abi(&[]));
    }
}

#[cfg(test)]
mod device_output_tests {
    use super::*;

    /// A real phone prints `[key]: [value]`, not `key=value`.
    #[test]
    fn parses_real_device_bracket_output() {
        let text =
            "[ro.product.cpu.abilist]: [armeabi-v7a,armeabi]\n[ro.product.cpu.abilist64]: []\n";
        assert_eq!(parse(text), vec!["armeabi-v7a", "armeabi"]);
    }
}
