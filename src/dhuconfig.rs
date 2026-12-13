//! Desktop Head Unit display configuration.
//!
//! The DHU can be launched with an explicit logical screen size and density so
//! a car app renders as it would on a real head unit. This module parses a
//! saved configuration (a flat `key=value` line), builds the launch command,
//! validates the values, and checks that the dimensions the DHU actually
//! reports match what was requested. Everything is std only and never panics
//! on bad input.

/// One saved DHU display configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// Human-readable configuration name, e.g. `car-720p`.
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub dpi: u32,
}

/// Parse a saved configuration such as
/// `name=car-720p width=1280 height=720 dpi=160`.
///
/// Tokens are whitespace separated `key=value` pairs. Unknown keys are ignored
/// so a saved file can gain extra fields without breaking older readers, and
/// unparsable numbers fall back to 0 so [`validate`] can report them as a named
/// problem instead of this function panicking.
pub fn parse(text: &str) -> Config {
    let mut config = Config {
        name: String::new(),
        width: 0,
        height: 0,
        dpi: 0,
    };
    for token in text.split_whitespace() {
        let Some((key, value)) = token.split_once('=') else {
            continue;
        };
        match key {
            "name" => config.name = value.to_string(),
            "width" => config.width = value.parse().unwrap_or(0),
            "height" => config.height = value.parse().unwrap_or(0),
            "dpi" => config.dpi = value.parse().unwrap_or(0),
            _ => {}
        }
    }
    config
}

/// Command that launches the DHU with this logical screen configuration.
pub fn command(config: &Config) -> String {
    format!(
        "desktop-head-unit.exe --resolution {}x{} --dpi {}",
        config.width, config.height, config.dpi
    )
}

/// Check that the configuration is usable.
///
/// Width and height must be positive (a zero-sized screen cannot render), and
/// dpi must sit in the range real head units report (120..=640). The error
/// names the offending field so the caller can point at it.
pub fn validate(config: &Config) -> Result<(), String> {
    if config.width == 0 {
        return Err("width must be positive".to_string());
    }
    if config.height == 0 {
        return Err("height must be positive".to_string());
    }
    if !(120..=640).contains(&config.dpi) {
        return Err(format!("dpi {} out of range 120..=640", config.dpi));
    }
    Ok(())
}

/// True when the dimensions the DHU reported match the requested ones.
pub fn verify(requested: &Config, actual: (u32, u32)) -> bool {
    (requested.width, requested.height) == actual
}

/// One-line UI summary: `1280x720 @ 160 dpi (car-720p)`.
pub fn summary(config: &Config) -> String {
    format!(
        "{}x{} @ {} dpi ({})",
        config.width, config.height, config.dpi, config.name
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_full() {
        let config = parse("name=car-720p width=1280 height=720 dpi=160");
        assert_eq!(
            config,
            Config {
                name: "car-720p".to_string(),
                width: 1280,
                height: 720,
                dpi: 160,
            }
        );
    }

    #[test]
    fn parse_defaults() {
        let config = parse("width=800");
        assert_eq!(config.name, "");
        assert_eq!(config.width, 800);
        assert_eq!(config.height, 0);
        assert_eq!(config.dpi, 0);
    }

    #[test]
    fn command_uses_resolution_and_dpi() {
        let config = parse("width=1280 height=720 dpi=160");
        assert_eq!(
            command(&config),
            "desktop-head-unit.exe --resolution 1280x720 --dpi 160"
        );
    }

    #[test]
    fn validate_ok() {
        let config = parse("name=car-720p width=1280 height=720 dpi=160");
        assert_eq!(validate(&config), Ok(()));
    }

    #[test]
    fn validate_zero_dimension_err() {
        let config = parse("width=0 height=720 dpi=160");
        let err = validate(&config).unwrap_err();
        assert!(err.contains("width"), "error names width: {err}");
    }

    #[test]
    fn validate_dpi_err() {
        let config = parse("width=1280 height=720 dpi=100");
        let err = validate(&config).unwrap_err();
        assert!(err.contains("dpi"), "error names dpi: {err}");
    }

    #[test]
    fn verify_matches_requested_dimensions() {
        let config = parse("width=1280 height=720 dpi=160");
        assert!(verify(&config, (1280, 720)));
        assert!(!verify(&config, (720, 1280)));
    }

    #[test]
    fn summary_one_line() {
        let config = parse("name=car-720p width=1280 height=720 dpi=160");
        assert_eq!(summary(&config), "1280x720 @ 160 dpi (car-720p)");
    }

    #[test]
    fn empty_text_gives_zero_config() {
        let config = parse("");
        assert_eq!(config.name, "");
        assert_eq!((config.width, config.height, config.dpi), (0, 0, 0));
        assert_eq!(summary(&config), "0x0 @ 0 dpi ()");
        assert!(validate(&config).is_err());
    }
}
