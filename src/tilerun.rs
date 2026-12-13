//! Run configuration for a Wear tile: install the tile service and open it.
//!
//! A tile is a small service the Wear launcher renders in its carousel; unlike
//! an activity it has no launcher intent, so `am start -n` alone cannot show
//! it. The preview action below tells the Wear shell which tile service to
//! render, which is what Studio does when you run a tile configuration against
//! a watch image. This module builds the commands and validates the
//! configuration; it does not spawn adb itself.

/// The Wear shell action that opens a tile service in preview mode.
///
/// It belongs to the clockwork package because the tile host predates Wear OS
/// being folded into the Android platform, so the name is kept verbatim.
const START_TILE_PREVIEW: &str =
    "com.google.android.clockwork.tiles.action.START_TILE_PREVIEW";

/// One tile run configuration: what to build, which service to show, where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunConfig {
    /// Gradle module the tile lives in, e.g. `:app-wear`.
    pub module: String,
    /// Build variant, e.g. `debug`.
    pub variant: String,
    /// Tile service class, e.g. `MyTileService`.
    pub tile_service: String,
    /// adb serial of the watch image or emulator receiving the APK.
    pub device: String,
}

/// Parse a flat `key=value` configuration line.
///
/// Keys are `module`, `variant`, `service` and `device`; unknown tokens are
/// ignored so a line can carry annotations from newer IDE versions. Missing
/// keys keep the defaults a plain app run would use.
pub fn parse(text: &str) -> RunConfig {
    let mut config = RunConfig {
        module: ":app".to_string(),
        variant: "debug".to_string(),
        tile_service: String::new(),
        device: String::new(),
    };
    for token in text.split_whitespace() {
        if let Some((key, value)) = token.split_once('=') {
            match key {
                "module" => config.module = value.to_string(),
                "variant" => config.variant = value.to_string(),
                "service" => config.tile_service = value.to_string(),
                "device" => config.device = value.to_string(),
                _ => {}
            }
        }
    }
    config
}

/// The adb install step: replace an already installed tile APK on the target.
///
/// `-s` pins the watch when several devices are attached, and `-r` keeps the
/// install idempotent so re-running the configuration does not fail.
pub fn install_command(config: &RunConfig, apk: &str) -> String {
    format!("adb -s {} install -r {}", config.device, apk)
}

/// The adb launch step: open the tile service on the target.
///
/// The component is `package/.Service`; the leading dot is relative to the
/// package, matching how `am` resolves the class name.
pub fn launch_command(config: &RunConfig, package: &str) -> String {
    format!(
        "adb -s {} shell am start -a {} -n {}/.{}",
        config.device, START_TILE_PREVIEW, package, config.tile_service
    )
}

/// Check that the configuration can actually open a tile.
///
/// A tile host only accepts classes that end in `Service`, and adb needs a
/// device to talk to; both problems are reported with the value that failed.
pub fn validate(config: &RunConfig) -> Result<(), String> {
    if !config.tile_service.ends_with("Service") {
        return Err(format!(
            "tile service \"{}\" must end with \"Service\"",
            config.tile_service
        ));
    }
    if config.device.trim().is_empty() {
        return Err("device is required to install and open the tile".to_string());
    }
    Ok(())
}

/// The one-line label shown in the run configuration list.
pub fn summary(config: &RunConfig) -> String {
    format!(
        "{} on {} ({} {})",
        config.tile_service, config.device, config.module, config.variant
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A configuration with every field set, as the IDE writes it.
    fn sample() -> RunConfig {
        parse("module=:app-wear variant=debug service=MyTileService device=emulator-5554")
    }

    #[test]
    fn parse_reads_every_field() {
        let config = sample();

        assert_eq!(config.module, ":app-wear");
        assert_eq!(config.variant, "debug");
        assert_eq!(config.tile_service, "MyTileService");
        assert_eq!(config.device, "emulator-5554");
    }

    #[test]
    fn parse_keeps_defaults_for_missing_fields() {
        let config = parse("device=emulator-5554");

        assert_eq!(config.module, ":app");
        assert_eq!(config.variant, "debug");
        assert_eq!(config.tile_service, "");
        assert_eq!(config.device, "emulator-5554");
    }

    #[test]
    fn parse_empty_text_is_all_defaults() {
        let config = parse("");

        assert_eq!(config.module, ":app");
        assert_eq!(config.variant, "debug");
        assert_eq!(config.tile_service, "");
        assert_eq!(config.device, "");
    }

    #[test]
    fn install_command_pins_device_and_replaces_apk() {
        assert_eq!(
            install_command(&sample(), "app-wear-debug.apk"),
            "adb -s emulator-5554 install -r app-wear-debug.apk"
        );
    }

    #[test]
    fn launch_command_opens_the_tile_preview() {
        assert_eq!(
            launch_command(&sample(), "com.example.wear"),
            "adb -s emulator-5554 shell am start -a \
             com.google.android.clockwork.tiles.action.START_TILE_PREVIEW \
             -n com.example.wear/.MyTileService"
        );
    }

    #[test]
    fn validate_accepts_a_complete_config() {
        assert_eq!(validate(&sample()), Ok(()));
    }

    #[test]
    fn validate_rejects_a_service_that_is_not_a_service() {
        let mut config = sample();
        config.tile_service = "MyTile".to_string();

        let error = validate(&config).unwrap_err();

        assert!(error.contains("MyTile"), "error was: {error}");
        assert!(error.contains("Service"), "error was: {error}");
    }

    #[test]
    fn validate_rejects_an_empty_device() {
        let mut config = sample();
        config.device = String::new();

        let error = validate(&config).unwrap_err();

        assert!(error.contains("device"), "error was: {error}");
    }

    #[test]
    fn summary_names_service_target_and_variant() {
        assert_eq!(
            summary(&sample()),
            "MyTileService on emulator-5554 (:app-wear debug)"
        );
    }
}
