//! Signed release artifact wizard (RS-321).
//!
//! A release build is only shippable when the signing configuration is
//! explicit and the produced APK really carries the signature. This module
//! keeps that flow as plain text transformations: parse the selected
//! configuration, validate it, render the Gradle block, name the build task
//! and output, read `apksigner`'s verdict and inspect a keystore alias.
//!
//! Everything is `std` only so the module compiles and tests on its own:
//! `rustc --edition 2021 --test src/signingwizard.rs`.

/// One explicitly selected signing configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SigningConfig {
    pub store_file: String,
    pub store_password: String,
    pub key_alias: String,
    pub key_password: String,
    pub variant: String,
}

/// Read a `storeFile = release.jks` style configuration.
///
/// Keys are matched case-insensitively because Gradle property names are
/// routinely typed in different cases. Later lines win, matching how a
/// properties file overrides earlier values. `variant` defaults to `release`
/// so a wizard opened on a release build needs no extra input.
pub fn parse(text: &str) -> SigningConfig {
    let mut config = SigningConfig {
        store_file: String::new(),
        store_password: String::new(),
        key_alias: String::new(),
        key_password: String::new(),
        variant: "release".to_string(),
    };
    for line in text.lines() {
        let line = line.trim();
        // Comments and blank lines carry no value.
        if line.is_empty() || line.starts_with('#') || line.starts_with('!') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        // Split at the first `=` only: passwords may contain more of them.
        let value = value.trim().to_string();
        match key.trim().to_ascii_lowercase().as_str() {
            "storefile" => config.store_file = value,
            "storepassword" => config.store_password = value,
            "keyalias" => config.key_alias = value,
            "keypassword" => config.key_password = value,
            "variant" => config.variant = value,
            _ => {}
        }
    }
    config
}

/// Check that the configuration can sign a release artifact.
///
/// Every field is required: a half-filled config would otherwise fail deep
/// inside Gradle with a much less useful message. The store file extension is
/// checked case-insensitively because Windows file names are.
pub fn validate(config: &SigningConfig) -> Result<(), String> {
    let fields = [
        ("storeFile", config.store_file.as_str()),
        ("storePassword", config.store_password.as_str()),
        ("keyAlias", config.key_alias.as_str()),
        ("keyPassword", config.key_password.as_str()),
        ("variant", config.variant.as_str()),
    ];
    for (name, value) in fields {
        // Whitespace-only is as useless as missing.
        if value.trim().is_empty() {
            return Err(format!("{name} is required"));
        }
    }
    let store_file = config.store_file.trim().to_ascii_lowercase();
    if !(store_file.ends_with(".jks") || store_file.ends_with(".keystore")) {
        return Err(format!(
            "storeFile must end with .jks or .keystore: {}",
            config.store_file
        ));
    }
    Ok(())
}

/// Render the `signingConfigs` block for the selected configuration.
///
/// The block is named after the variant so several signing configurations can
/// live side by side; an empty variant falls back to `release`. `redact` keeps
/// the passwords out of the text: the block is often pasted into build files,
/// logs or reports, and an environment lookup keeps it usable while the secret
/// stays outside the file. A literal `"***"` would hide the secret too, but
/// Gradle would use it as the actual password.
pub fn gradle_block(config: &SigningConfig, redact: bool) -> String {
    let name = signing_name(config);
    let store_password = password_value(&config.store_password, "STORE_PASSWORD", redact);
    let key_password = password_value(&config.key_password, "KEY_PASSWORD", redact);
    format!(
        "signingConfigs {{\n    {name} {{\n        storeFile file(\"{store}\")\n        storePassword {store_password}\n        keyAlias \"{alias}\"\n        keyPassword {key_password}\n    }}\n}}",
        store = config.store_file,
        alias = config.key_alias,
    )
}

/// Gradle block name for a configuration; `release` when the variant is blank.
fn signing_name(config: &SigningConfig) -> &str {
    let variant = config.variant.trim();
    if variant.is_empty() {
        "release"
    } else {
        variant
    }
}

/// One password line body, either the literal value or an env indirection.
fn password_value(password: &str, env: &str, redact: bool) -> String {
    if redact {
        format!("System.getenv(\"{env}\")")
    } else {
        format!("\"{password}\"")
    }
}

/// Gradle task that produces the signed artifact.
///
/// `bundle` selects `bundleRelease` (AAB) over `assembleRelease` (APK). Only
/// the first letter of the variant is upper-cased because Gradle camel-cases
/// the whole variant name (`freeRelease` -> `FreeRelease`).
pub fn build_command(module: &str, variant: &str, bundle: bool) -> String {
    let task = if bundle { "bundle" } else { "assemble" };
    format!("./gradlew :{module}:{task}{}", capitalize(variant))
}

/// Upper-case the first character and keep the rest untouched.
fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// Where Gradle writes the signed artifact.
///
/// Forward slashes are used on every platform because Gradle reports paths
/// that way inside the project.
pub fn output_path(module: &str, variant: &str, bundle: bool) -> String {
    if bundle {
        format!("{module}/build/outputs/bundle/{variant}/{module}-{variant}.aab")
    } else {
        format!("{module}/build/outputs/apk/{variant}/{module}-{variant}.apk")
    }
}

/// Read `apksigner verify` output.
///
/// A modern APK is accepted when either the v2 or the v3 scheme line says
/// `true`; v1 (JAR signing) alone is not enough for a release artifact.
pub fn verify_apk(signer_output: &str) -> Result<(), String> {
    let mut scheme_seen = false;
    for line in signer_output.lines() {
        let line = line.trim();
        if !is_signature_scheme_line(line) {
            continue;
        }
        scheme_seen = true;
        if scheme_verified(line) {
            return Ok(());
        }
    }
    if signer_output.contains("DOES NOT VERIFY") {
        return Err(does_not_verify_reason(signer_output));
    }
    if scheme_seen {
        return Err("the v2/v3 signature scheme is present but not verified".to_string());
    }
    Err("apksigner reported no verified v2 or v3 signature".to_string())
}

/// Is this one of `apksigner`'s measured scheme lines?
fn is_signature_scheme_line(line: &str) -> bool {
    line.contains("Verified using v2 scheme") || line.contains("Verified using v3 scheme")
}

/// Read the boolean at the end of a scheme line.
fn scheme_verified(line: &str) -> bool {
    line.rsplit_once(':')
        .and_then(|(_, value)| value.split_whitespace().next())
        .is_some_and(|value| value.eq_ignore_ascii_case("true"))
}

/// Collect the verifier's reason without inventing one.
fn does_not_verify_reason(output: &str) -> String {
    let mut reason = String::new();
    let mut collecting = false;
    for line in output.lines().map(str::trim) {
        if line.contains("DOES NOT VERIFY") {
            collecting = true;
        }
        if collecting && !line.is_empty() {
            if !reason.is_empty() {
                reason.push(' ');
            }
            reason.push_str(line);
        }
    }
    if reason.is_empty() {
        "DOES NOT VERIFY".to_string()
    } else {
        reason
    }
}

/// Inspect one alias in a keystore before using it.
///
/// The path and alias are quoted because a Windows keystore path commonly
/// contains spaces.
pub fn keystore_command(store_file: &str, alias: &str) -> String {
    format!("keytool -list -v -keystore \"{store_file}\" -alias \"{alias}\"")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> SigningConfig {
        SigningConfig {
            store_file: "release.jks".to_string(),
            store_password: "store-secret".to_string(),
            key_alias: "upload".to_string(),
            key_password: "key-secret".to_string(),
            variant: "release".to_string(),
        }
    }

    #[test]
    fn parse_reads_every_documented_key() {
        let config = parse(
            "storeFile=upload.jks\nstorePassword=store-secret\nkeyAlias=upload\nkeyPassword=key-secret\nvariant=staging",
        );
        assert_eq!(config.store_file, "upload.jks");
        assert_eq!(config.store_password, "store-secret");
        assert_eq!(config.key_alias, "upload");
        assert_eq!(config.key_password, "key-secret");
        assert_eq!(config.variant, "staging");
    }

    #[test]
    fn parse_ignores_case_and_whitespace() {
        let config = parse("  STOREFILE = upload.keystore  \r\n KeyAlias = upload \r\n");
        assert_eq!(config.store_file, "upload.keystore");
        assert_eq!(config.key_alias, "upload");
    }

    #[test]
    fn parse_keeps_equals_signs_inside_a_value() {
        let config = parse("storePassword=abc=def");
        assert_eq!(config.store_password, "abc=def");
    }

    #[test]
    fn parse_defaults_variant_and_leaves_missing_fields_empty() {
        let config = parse("");
        assert_eq!(config.variant, "release");
        assert!(config.store_file.is_empty());
        assert!(config.store_password.is_empty());
        assert!(config.key_alias.is_empty());
        assert!(config.key_password.is_empty());

        // Comments and unknown keys do not disturb the defaults.
        let config = parse("# signing\nunknown=value\n");
        assert_eq!(config.variant, "release");
        assert!(config.store_file.is_empty());
    }

    #[test]
    fn validate_accepts_a_complete_config() {
        assert_eq!(validate(&sample()), Ok(()));
    }

    #[test]
    fn validate_accepts_a_keystore_extension_in_any_case() {
        let mut config = sample();
        config.store_file = "UPLOAD.KEYSTORE".to_string();
        assert_eq!(validate(&config), Ok(()));
    }

    #[test]
    fn validate_rejects_a_missing_field() {
        let mut config = sample();
        config.key_password.clear();
        let error = validate(&config).unwrap_err();
        assert!(error.contains("keyPassword"), "{error}");

        // Whitespace is not a value.
        config.key_password = "   ".to_string();
        assert!(validate(&config).is_err());
    }

    #[test]
    fn validate_rejects_the_wrong_store_extension() {
        let mut config = sample();
        config.store_file = "release.p12".to_string();
        let error = validate(&config).unwrap_err();
        assert!(error.contains(".jks"), "{error}");
    }

    #[test]
    fn gradle_block_renders_the_signing_config() {
        let expected = r#"signingConfigs {
    release {
        storeFile file("release.jks")
        storePassword "store-secret"
        keyAlias "upload"
        keyPassword "key-secret"
    }
}"#;
        assert_eq!(gradle_block(&sample(), false), expected);
    }

    #[test]
    fn gradle_block_uses_the_selected_variant() {
        let mut config = sample();
        config.variant = "staging".to_string();
        assert!(gradle_block(&config, false).contains("    staging {"));

        // An empty variant still renders a usable block.
        config.variant.clear();
        assert!(gradle_block(&config, false).contains("    release {"));
    }

    #[test]
    fn gradle_block_can_redact_passwords() {
        let block = gradle_block(&sample(), true);
        assert!(!block.contains("store-secret"));
        assert!(!block.contains("key-secret"));
        assert!(block.contains("storePassword System.getenv(\"STORE_PASSWORD\")"));
        assert!(block.contains("keyPassword System.getenv(\"KEY_PASSWORD\")"));
        // Non-secret values stay visible.
        assert!(block.contains("keyAlias \"upload\""));
        assert!(block.contains("storeFile file(\"release.jks\")"));
    }

    #[test]
    fn build_command_assembles_an_apk() {
        assert_eq!(
            build_command("app", "release", false),
            "./gradlew :app:assembleRelease"
        );
    }

    #[test]
    fn build_command_bundles_an_aab() {
        assert_eq!(
            build_command("app", "release", true),
            "./gradlew :app:bundleRelease"
        );
        // Only the first letter is capitalized; the rest of the variant stays.
        assert_eq!(
            build_command("feature", "freeDebug", false),
            "./gradlew :feature:assembleFreeDebug"
        );
    }

    #[test]
    fn output_path_points_at_the_apk() {
        assert_eq!(
            output_path("app", "release", false),
            "app/build/outputs/apk/release/app-release.apk"
        );
    }

    #[test]
    fn output_path_points_at_the_aab() {
        assert_eq!(
            output_path("app", "release", true),
            "app/build/outputs/bundle/release/app-release.aab"
        );
    }

    #[test]
    fn verify_apk_accepts_a_v2_or_v3_signature() {
        let v2 = "Verifies\nVerified using v1 scheme (JAR signing): false\nVerified using v2 scheme (APK Signature Scheme v2): true\n";
        assert_eq!(verify_apk(v2), Ok(()));

        let v3 = "Verifies\nVerified using v2 scheme (APK Signature Scheme v2): false\nVerified using v3 scheme (APK Signature Scheme v3): true\n";
        assert_eq!(verify_apk(v3), Ok(()));
    }

    #[test]
    fn verify_apk_reports_the_verifier_reason() {
        let output = "DOES NOT VERIFY\nERROR: Missing META-INF/MANIFEST.MF\n";
        let error = verify_apk(output).unwrap_err();
        assert!(error.contains("DOES NOT VERIFY"), "{error}");
        assert!(error.contains("Missing META-INF/MANIFEST.MF"), "{error}");

        // A present-but-false scheme is still a failure.
        let false_scheme = "Verified using v2 scheme (APK Signature Scheme v2): false";
        assert!(verify_apk(false_scheme).is_err());

        // No scheme at all is not a pass either.
        assert!(verify_apk("").is_err());
        assert!(verify_apk("Verifies\nVerified using v1 scheme (JAR signing): true").is_err());
    }

    #[test]
    fn keystore_command_lists_the_alias() {
        assert_eq!(
            keystore_command("release.jks", "upload"),
            "keytool -list -v -keystore \"release.jks\" -alias \"upload\""
        );
    }
}
