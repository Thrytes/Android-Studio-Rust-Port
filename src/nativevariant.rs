//! Native build variant selection for a Gradle module.
//!
//! An Android module can be built for several ABIs and build types. Each
//! combination gets its own `.cxx` directory, and the generated compile
//! database (`compile_commands.json`) lives inside it. When the selected
//! variant changes, the compile commands recorded in the IDE's native
//! configuration must be pointed at the new file or the C/C++ index keeps
//! describing the old ABI or build type.
//!
//! This module is std-only and self-contained so it can be compiled and tested
//! on its own (`rustc --test src/nativevariant.rs`).

/// One native variant: an ABI plus a build type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VariantConfig {
    pub abi: String,
    pub build_type: String,
}

/// Pick the best available variant for a requested ABI and build type.
///
/// Preference order is exact match, then ABI only, then build type only.
/// Falling back in that order keeps a valid native build selected when the
/// user asks for a combination that was never configured, instead of
/// returning nothing and losing the compile database entirely.
pub fn select(configs: &[VariantConfig], abi: &str, build_type: &str) -> Option<VariantConfig> {
    if let Some(exact) = configs
        .iter()
        .find(|c| c.abi == abi && c.build_type == build_type)
    {
        return Some(exact.clone());
    }
    if let Some(by_abi) = configs.iter().find(|c| c.abi == abi) {
        return Some(by_abi.clone());
    }
    // Build type is the weaker dimension: the ABI decides whether the native
    // binary can even run on the device, so it wins over the build type.
    configs.iter().find(|c| c.build_type == build_type).cloned()
}

/// Path of the compile database for `module` and `config`.
///
/// The build type directory is lowercased because Gradle writes `.cxx` using
/// the lowercased variant name even when the build type is declared with
/// capitals (`Debug`).
pub fn compile_commands_path(module: &str, config: &VariantConfig) -> String {
    format!(
        "{}/.cxx/{}/{}/compile_commands.json",
        module,
        config.build_type.to_lowercase(),
        config.abi
    )
}

/// Whether two variants differ in any dimension.
pub fn changed(old: &VariantConfig, new: &VariantConfig) -> bool {
    old.abi != new.abi || old.build_type != new.build_type
}

/// Whether a variant switch invalidates the native build output.
///
/// An ABI change always forces a rebuild because object files target a
/// different architecture. A build type change also rebuilds: debug and
/// release differ in optimization flags and defines, so stale objects would
/// be wrong. Identical variants need nothing.
pub fn rebuild_needed(old: &VariantConfig, new: &VariantConfig) -> bool {
    if old.abi != new.abi {
        return true;
    }
    old.build_type != new.build_type
}

/// Point the `compileCommands` entry of a native configuration at `new_path`.
///
/// Only the first `compileCommands` entry is replaced: later duplicates are
/// left alone because the first one is the one the IDE reads. Other keys are
/// preserved in order, and a missing entry is appended so the configuration
/// always ends up with a valid path.
pub fn update_commands(old: &[(String, String)], new_path: &str) -> Vec<(String, String)> {
    let mut updated = Vec::with_capacity(old.len() + 1);
    let mut replaced = false;
    for (key, value) in old {
        if !replaced && key == "compileCommands" {
            updated.push((key.clone(), new_path.to_string()));
            replaced = true;
        } else {
            updated.push((key.clone(), value.clone()));
        }
    }
    if !replaced {
        updated.push(("compileCommands".to_string(), new_path.to_string()));
    }
    updated
}

/// Human-readable variant label, e.g. `arm64-v8a debug`.
pub fn summary(config: &VariantConfig) -> String {
    format!("{} {}", config.abi, config.build_type)
}

/// Result of switching the selected native variant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Switch {
    /// Variant that is now selected.
    pub config: VariantConfig,
    /// Compile database the native configuration points at.
    pub commands_path: String,
    /// Native configuration entries with the updated `compileCommands`.
    pub entries: Vec<(String, String)>,
    /// Whether the switch invalidates the previous native build output.
    pub rebuild: bool,
}

/// Select `abi`/`build_type`, point the native config at its compile database
/// and report whether a rebuild is needed.
///
/// `old` is the variant that was selected before. `entries` is the native
/// configuration's key/value list; `None` only when no variant is available.
pub fn switch(
    configs: &[VariantConfig],
    old: &VariantConfig,
    abi: &str,
    build_type: &str,
    module: &str,
    entries: &[(String, String)],
) -> Option<Switch> {
    let config = select(configs, abi, build_type)?;
    let commands_path = compile_commands_path(module, &config);
    let entries = update_commands(entries, &commands_path);
    let rebuild = rebuild_needed(old, &config);
    Some(Switch {
        config,
        commands_path,
        entries,
        rebuild,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(abi: &str, build_type: &str) -> VariantConfig {
        VariantConfig {
            abi: abi.to_string(),
            build_type: build_type.to_string(),
        }
    }

    #[test]
    fn selects_exact_match() {
        let configs = [config("arm64-v8a", "debug"), config("x86_64", "release")];
        assert_eq!(
            select(&configs, "x86_64", "release"),
            Some(config("x86_64", "release"))
        );
    }

    #[test]
    fn selects_abi_fallback() {
        let configs = [config("arm64-v8a", "release"), config("x86_64", "debug")];
        assert_eq!(
            select(&configs, "arm64-v8a", "debug"),
            Some(config("arm64-v8a", "release"))
        );
    }

    #[test]
    fn selects_build_type_fallback() {
        let configs = [config("x86_64", "debug"), config("arm64-v8a", "release")];
        assert_eq!(
            select(&configs, "armeabi-v7a", "release"),
            Some(config("arm64-v8a", "release"))
        );
    }

    #[test]
    fn selects_none_when_nothing_matches() {
        let configs = [config("arm64-v8a", "debug")];
        assert_eq!(select(&configs, "x86_64", "release"), None);
    }

    #[test]
    fn handles_empty_configs() {
        assert_eq!(select(&[], "arm64-v8a", "debug"), None);
    }

    #[test]
    fn builds_compile_commands_path() {
        assert_eq!(
            compile_commands_path("app", &config("arm64-v8a", "Debug")),
            "app/.cxx/debug/arm64-v8a/compile_commands.json"
        );
    }

    #[test]
    fn detects_changed_variants() {
        assert!(changed(
            &config("arm64-v8a", "debug"),
            &config("x86_64", "debug")
        ));
        assert!(changed(
            &config("arm64-v8a", "debug"),
            &config("arm64-v8a", "release")
        ));
        assert!(!changed(
            &config("arm64-v8a", "debug"),
            &config("arm64-v8a", "debug")
        ));
    }

    #[test]
    fn rebuilds_on_abi_or_build_type_change() {
        assert!(rebuild_needed(
            &config("arm64-v8a", "debug"),
            &config("x86_64", "debug")
        ));
        assert!(rebuild_needed(
            &config("arm64-v8a", "debug"),
            &config("arm64-v8a", "release")
        ));
        assert!(!rebuild_needed(
            &config("arm64-v8a", "debug"),
            &config("arm64-v8a", "debug")
        ));
    }

    #[test]
    fn replaces_first_compile_commands_entry() {
        let old = [
            ("compileCommands".to_string(), "old/path.json".to_string()),
            ("generatedFiles".to_string(), "gen".to_string()),
            (
                "compileCommands".to_string(),
                "second/path.json".to_string(),
            ),
        ];
        let updated = update_commands(&old, "new/path.json");
        assert_eq!(
            updated,
            vec![
                ("compileCommands".to_string(), "new/path.json".to_string()),
                ("generatedFiles".to_string(), "gen".to_string()),
                // Duplicates after the first are preserved untouched.
                (
                    "compileCommands".to_string(),
                    "second/path.json".to_string()
                ),
            ]
        );
    }

    #[test]
    fn adds_compile_commands_entry_when_absent() {
        let old = [("generatedFiles".to_string(), "gen".to_string())];
        let updated = update_commands(&old, "new/path.json");
        assert_eq!(
            updated,
            vec![
                ("generatedFiles".to_string(), "gen".to_string()),
                ("compileCommands".to_string(), "new/path.json".to_string()),
            ]
        );
    }

    #[test]
    fn summarizes_variant() {
        assert_eq!(summary(&config("arm64-v8a", "debug")), "arm64-v8a debug");
    }

    #[test]
    fn switch_updates_commands_and_reports_rebuild() {
        let configs = [config("arm64-v8a", "debug"), config("x86_64", "release")];
        let entries = [
            ("compileCommands".to_string(), "old.json".to_string()),
            ("generatedFiles".to_string(), "gen".to_string()),
        ];
        let switched = switch(
            &configs,
            &config("arm64-v8a", "debug"),
            "x86_64",
            "release",
            "app",
            &entries,
        )
        .expect("variant available");
        assert_eq!(switched.config, config("x86_64", "release"));
        assert_eq!(
            switched.commands_path,
            "app/.cxx/release/x86_64/compile_commands.json"
        );
        assert_eq!(
            switched.entries,
            vec![
                (
                    "compileCommands".to_string(),
                    "app/.cxx/release/x86_64/compile_commands.json".to_string()
                ),
                ("generatedFiles".to_string(), "gen".to_string()),
            ]
        );
        assert!(switched.rebuild);
        // Staying on the same variant needs no rebuild.
        let same = switch(
            &configs,
            &config("x86_64", "release"),
            "x86_64",
            "release",
            "app",
            &[],
        )
        .expect("variant available");
        assert!(!same.rebuild);
        assert_eq!(
            same.entries,
            vec![(
                "compileCommands".to_string(),
                "app/.cxx/release/x86_64/compile_commands.json".to_string()
            )]
        );
        // No variant at all: nothing to switch to.
        assert_eq!(
            switch(
                &[],
                &config("x86_64", "release"),
                "x86_64",
                "release",
                "app",
                &[]
            ),
            None
        );
    }
}
