//! Universal APK generation: drive `bundletool build-apks` in universal mode
//! and check the resulting APK set really contains the fused artifact.
//!
//! A universal APK is one installable APK that fuses the base module with every
//! feature and configuration split, so it runs on any device instead of being
//! tailored by the device spec. The listing produced by `bundletool` is plain
//! text (one zip entry per line), which keeps everything here pure string work
//! that compiles and tests on its own with
//! `rustc --edition 2021 --test src/universalapk.rs`.

/// The only modes `bundletool build-apks` understands here.
///
/// `universal` fuses everything into one APK, `default` keeps the split set,
/// and `system` produces the system-image variant. Anything else is a typo at
/// the call site, so it is rejected before a command is built.
pub fn validate(mode: &str) -> Result<(), String> {
    match mode {
        "universal" | "default" | "system" => Ok(()),
        other => Err(format!(
            "unknown mode `{other}`: expected universal, default or system"
        )),
    }
}

/// `bundletool build-apks` for a bundle in the requested mode.
///
/// Callers validate the mode first; the command is assembled verbatim so the
/// exact line can be shown in a run configuration or copied to a terminal.
pub fn command(bundle: &str, output: &str, mode: &str) -> String {
    // Quoted: Windows paths commonly contain spaces.
    format!("bundletool build-apks --bundle=\"{bundle}\" --output=\"{output}\" --mode={mode}")
}

/// APK entries from an `.apks` listing, sorted.
///
/// `bundletool` also writes metadata entries (`toc.pb`, `META-INF/...`), so
/// only lines ending in `.apk` are kept. Sorting makes the listing stable no
/// matter what order the zip directory happens to use.
pub fn parse_apks(text: &str) -> Vec<String> {
    let mut entries: Vec<String> = text
        .lines()
        .map(str::trim)
        .filter(|line| line.ends_with(".apk"))
        .map(str::to_string)
        .collect();
    entries.sort();
    entries
}

/// The `universal.apk` entry, if the set was built in universal mode.
///
/// The universal artifact sits at the root of the APK set, next to the split
/// directory, so the entry name is matched exactly.
pub fn universal(entries: &[String]) -> Option<&String> {
    entries
        .iter()
        .find(|entry| entry.as_str() == "universal.apk")
}

/// Whether `feature` is fused into the universal APK.
///
/// A feature module appears in the listing as
/// `splits/feature-<feature>-master.apk`. That split alone only proves the
/// feature was built, not that it made it into the single universal APK: the
/// universal APK fuses every feature, so both the split and `universal.apk`
/// must be present before the feature can be called fused.
pub fn fused_features(entries: &[String], feature: &str) -> bool {
    let split = format!("splits/feature-{feature}-master.apk");
    let has_split = entries.iter().any(|entry| entry == &split);
    has_split && universal(entries).is_some()
}

/// One-line result for the build log: APK count and universal presence.
pub fn summary(entries: &[String]) -> String {
    let apks = entries
        .iter()
        .filter(|entry| entry.ends_with(".apk"))
        .count();
    let universal = if universal(entries).is_some() {
        "universal present"
    } else {
        "universal missing"
    };
    format!("{apks} apk(s), {universal}")
}

/// Why one feature is or is not fused, as a display line.
pub fn feature_line(entries: &[String], feature: &str) -> String {
    let split = format!("splits/feature-{feature}-master.apk");
    let has_split = entries.iter().any(|entry| entry == &split);
    match (has_split, universal(entries)) {
        (true, Some(_)) => format!("{feature}: fused"),
        (false, _) => format!("{feature}: not fused (no {split})"),
        (true, None) => format!("{feature}: not fused (universal.apk missing)"),
    }
}

/// One line per expected feature, in the given order.
pub fn report(entries: &[String], features: &[&str]) -> Vec<String> {
    features
        .iter()
        .map(|feature| feature_line(entries, feature))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn command_uses_bundletool_build_apks() {
        assert_eq!(
            command("app.aab", "app.apks", "universal"),
            "bundletool build-apks --bundle=\"app.aab\" --output=\"app.apks\" --mode=universal"
        );
        // A path with spaces stays one argument.
        assert_eq!(
            command("C:\\build dir\\app.aab", "out.apks", "universal"),
            "bundletool build-apks --bundle=\"C:\\build dir\\app.aab\" --output=\"out.apks\" --mode=universal"
        );
    }

    #[test]
    fn validate_accepts_known_modes() {
        for mode in ["universal", "default", "system"] {
            assert_eq!(validate(mode), Ok(()));
        }
    }

    #[test]
    fn validate_rejects_unknown_mode() {
        let err = validate("split").unwrap_err();
        assert!(err.contains("unknown mode `split`"), "{err}");
    }

    #[test]
    fn parse_keeps_only_apk_entries_sorted() {
        let listing = "universal.apk\n\
                       toc.pb\n\
                       splits/feature-chat-master.apk\n\
                       META-INF/MANIFEST.MF\n\
                       splits/base-master.apk\n";
        assert_eq!(
            parse_apks(listing),
            entries(&[
                "splits/base-master.apk",
                "splits/feature-chat-master.apk",
                "universal.apk",
            ])
        );
    }

    #[test]
    fn universal_finds_the_root_entry() {
        let list = entries(&["splits/base-master.apk", "universal.apk"]);
        assert_eq!(universal(&list), Some(&list[1]));
    }

    #[test]
    fn universal_is_none_without_the_entry() {
        let list = entries(&["splits/base-master.apk", "splits/feature-chat-master.apk"]);
        assert_eq!(universal(&list), None);
        assert_eq!(universal(&[]), None);
    }

    #[test]
    fn fused_feature_needs_split_and_universal() {
        let list = entries(&[
            "splits/base-master.apk",
            "splits/feature-chat-master.apk",
            "universal.apk",
        ]);
        assert!(fused_features(&list, "chat"));
    }

    #[test]
    fn fused_feature_is_false_without_universal() {
        let list = entries(&["splits/base-master.apk", "splits/feature-chat-master.apk"]);
        assert!(!fused_features(&list, "chat"));
    }

    #[test]
    fn fused_feature_is_false_without_the_split() {
        let list = entries(&["splits/base-master.apk", "universal.apk"]);
        assert!(!fused_features(&list, "chat"));
    }

    #[test]
    fn summary_reports_present_universal() {
        let list = entries(&[
            "splits/base-master.apk",
            "splits/feature-chat-master.apk",
            "universal.apk",
            "toc.pb",
        ]);
        assert_eq!(summary(&list), "3 apk(s), universal present");
    }

    #[test]
    fn summary_reports_missing_universal() {
        let list = entries(&["splits/base-master.apk", "splits/feature-chat-master.apk"]);
        assert_eq!(summary(&list), "2 apk(s), universal missing");
    }

    #[test]
    fn summary_of_empty_listing() {
        assert_eq!(summary(&[]), "0 apk(s), universal missing");
    }

    #[test]
    fn report_names_each_feature_state() {
        let list = entries(&[
            "splits/base-master.apk",
            "splits/feature-chat-master.apk",
            "universal.apk",
        ]);
        assert_eq!(
            report(&list, &["chat", "map"]),
            vec![
                "chat: fused".to_string(),
                "map: not fused (no splits/feature-map-master.apk)".to_string()
            ]
        );

        // A feature split without the universal APK is not fused either.
        let splits_only = entries(&["splits/feature-chat-master.apk"]);
        assert_eq!(
            feature_line(&splits_only, "chat"),
            "chat: not fused (universal.apk missing)"
        );
        assert!(report(&[], &[]).is_empty());
    }
}
