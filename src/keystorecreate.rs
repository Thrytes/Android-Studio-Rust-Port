//! Keystore and alias creation (RS-329).
//!
//! Turns the fields of a "Create keystore" dialog into a validated spec and
//! the `keytool` commands needed to create, inspect and export it. Passwords
//! stay out of generated command lines; `keytool` prompts for them.
//!
//! Everything is `std` only so the module compiles and tests on its own:
//! `rustc --edition 2021 --test src/keystorecreate.rs`.

/// One keystore and key alias to create.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeystoreSpec {
    pub path: String,
    pub alias: String,
    pub password: String,
    pub key_password: String,
    pub validity_days: u32,
    pub dname: String,
    pub key_size: u32,
}

/// Read a `key=value` keystore configuration.
///
/// Both the dialog names (`path`, `alias`, `password`, ...) and the Gradle
/// property names (`storeFile`, `keyAlias`, `storePassword`, ...) are accepted,
/// case-insensitively. Later lines win, like a properties file. Missing numeric
/// values keep the defaults; malformed ones become zero so [`validate`] can
/// report them instead of silently using a different value.
pub fn parse(text: &str) -> KeystoreSpec {
    let mut spec = KeystoreSpec {
        path: String::new(),
        alias: String::new(),
        password: String::new(),
        key_password: String::new(),
        validity_days: 10000,
        dname: "CN=Rust Studio".to_string(),
        key_size: 2048,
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
        let value = value.trim();
        match key.trim().to_ascii_lowercase().as_str() {
            "path" | "storefile" => spec.path = value.to_string(),
            "alias" | "keyalias" => spec.alias = value.to_string(),
            "password" | "storepassword" => spec.password = value.to_string(),
            "keypassword" => spec.key_password = value.to_string(),
            "validity" => spec.validity_days = value.parse().unwrap_or(0),
            "dname" => spec.dname = value.to_string(),
            "keysize" => spec.key_size = value.parse().unwrap_or(0),
            _ => {}
        }
    }
    spec
}

/// Check that `keytool` can create the keystore from this spec.
///
/// The extension is checked case-insensitively because Windows file names are.
/// The password minimum matches `keytool`'s own six-character requirement, so
/// a bad value is reported here rather than after the prompt.
pub fn validate(spec: &KeystoreSpec) -> Result<(), String> {
    let path = spec.path.trim().to_ascii_lowercase();
    if !(path.ends_with(".jks") || path.ends_with(".keystore")) {
        return Err(format!(
            "path must end with .jks or .keystore: {}",
            spec.path
        ));
    }
    if spec.alias.trim().is_empty() {
        return Err("alias is required".to_string());
    }
    if spec.password.chars().count() < 6 {
        return Err("password must be at least 6 characters".to_string());
    }
    if !(1024..=4096).contains(&spec.key_size) {
        return Err(format!(
            "keySize must be between 1024 and 4096: {}",
            spec.key_size
        ));
    }
    if spec.validity_days == 0 {
        return Err("validity must be greater than 0".to_string());
    }
    Ok(())
}

/// Render a distinguished name, skipping empty components.
///
/// Values are trimmed: a component made only of spaces would otherwise produce
/// a syntactically valid but meaningless `CN=` entry.
pub fn dname(cn: &str, ou: &str, o: &str, l: &str, st: &str, c: &str) -> String {
    let parts = [
        ("CN", cn),
        ("OU", ou),
        ("O", o),
        ("L", l),
        ("ST", st),
        ("C", c),
    ];
    let mut rendered = Vec::new();
    for (label, value) in parts {
        let value = value.trim();
        if !value.is_empty() {
            rendered.push(format!("{label}={value}"));
        }
    }
    rendered.join(", ")
}

/// The `keytool -genkeypair` command that creates the keystore.
///
/// Passwords are deliberately never put on the command line: `keytool` prompts
/// for them on the terminal, which keeps secrets out of process listings,
/// shell history and log files.
pub fn keytool_command(spec: &KeystoreSpec) -> String {
    format!(
        "keytool -genkeypair -v -keystore \"{path}\" -alias \"{alias}\" -keyalg RSA -keysize {key_size} -validity {validity} -dname \"{dname}\"",
        path = spec.path,
        alias = spec.alias,
        key_size = spec.key_size,
        validity = spec.validity_days,
        dname = spec.dname,
    )
}

/// The `keytool -list` command that inspects one alias.
pub fn list_command(path: &str, alias: &str) -> String {
    format!("keytool -list -v -keystore \"{path}\" -alias \"{alias}\"")
}

/// The `keytool -exportcert` command that writes the alias certificate.
pub fn export_cert_command(path: &str, alias: &str, output: &str) -> String {
    format!("keytool -exportcert -v -keystore \"{path}\" -alias \"{alias}\" -file \"{output}\"")
}

/// Commands prepared for the keystore dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub spec: KeystoreSpec,
    /// `keytool -genkeypair` line.
    pub create: String,
    /// `keytool -list` line for the created alias.
    pub inspect: String,
    /// `keytool -exportcert` line, writing `<alias>.cer`.
    pub export: String,
    /// `summary` of the spec.
    pub summary: String,
}

/// Validate `spec` and prepare every command the dialog offers.
pub fn plan(spec: &KeystoreSpec) -> Result<Plan, String> {
    validate(spec)?;
    let certificate = format!("{}.cer", spec.alias.trim());
    Ok(Plan {
        create: keytool_command(spec),
        inspect: list_command(&spec.path, &spec.alias),
        export: export_cert_command(&spec.path, &spec.alias, &certificate),
        summary: summary(spec),
        spec: spec.clone(),
    })
}

/// One-line description of the keystore that will be created.
pub fn summary(spec: &KeystoreSpec) -> String {
    format!(
        "{}: alias {}, RSA {}, {} day(s)",
        spec.path, spec.alias, spec.key_size, spec.validity_days
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> KeystoreSpec {
        KeystoreSpec {
            path: "release.jks".to_string(),
            alias: "app".to_string(),
            password: "store-secret".to_string(),
            key_password: "key-secret".to_string(),
            validity_days: 10000,
            dname: "CN=Rust Studio".to_string(),
            key_size: 2048,
        }
    }

    #[test]
    fn parse_reads_every_documented_key() {
        let spec = parse(
            "path=upload.jks\nalias=upload\npassword=store-secret\nkeyPassword=key-secret\nvalidity=365\ndname=CN=App, O=Acme, C=US\nkeySize=4096",
        );
        assert_eq!(spec.path, "upload.jks");
        assert_eq!(spec.alias, "upload");
        assert_eq!(spec.password, "store-secret");
        assert_eq!(spec.key_password, "key-secret");
        assert_eq!(spec.validity_days, 365);
        assert_eq!(spec.dname, "CN=App, O=Acme, C=US");
        assert_eq!(spec.key_size, 4096);
    }

    #[test]
    fn parse_accepts_gradle_names_and_defaults() {
        let spec = parse("storeFile=upload.keystore\nkeyAlias=upload\nstorePassword=secret1");
        assert_eq!(spec.path, "upload.keystore");
        assert_eq!(spec.alias, "upload");
        assert_eq!(spec.password, "secret1");
        assert_eq!(spec.validity_days, 10000);
        assert_eq!(spec.key_size, 2048);
        assert_eq!(spec.dname, "CN=Rust Studio");
        assert!(spec.key_password.is_empty());

        // Empty input still has the documented defaults.
        let defaults = parse("");
        assert_eq!(defaults.validity_days, 10000);
        assert_eq!(defaults.key_size, 2048);
        assert_eq!(defaults.dname, "CN=Rust Studio");
    }

    #[test]
    fn validate_accepts_a_complete_spec() {
        assert_eq!(validate(&sample()), Ok(()));
    }

    #[test]
    fn validate_rejects_a_bad_extension() {
        let mut spec = sample();
        spec.path = "release.p12".to_string();
        let error = validate(&spec).unwrap_err();
        assert!(error.contains(".jks"), "{error}");
    }

    #[test]
    fn validate_rejects_a_short_password() {
        let mut spec = sample();
        spec.password = "12345".to_string();
        let error = validate(&spec).unwrap_err();
        assert!(error.contains("password"), "{error}");
        // Exactly six characters is the minimum.
        spec.password = "123456".to_string();
        assert_eq!(validate(&spec), Ok(()));
    }

    #[test]
    fn validate_rejects_a_bad_key_size() {
        let mut spec = sample();
        spec.key_size = 512;
        assert!(validate(&spec).is_err());
        spec.key_size = 8192;
        assert!(validate(&spec).is_err());
        for size in [1024, 4096] {
            spec.key_size = size;
            assert_eq!(validate(&spec), Ok(()));
        }
    }

    #[test]
    fn dname_skips_empty_parts() {
        assert_eq!(
            dname("App", "", "Acme", "", "CA", "US"),
            "CN=App, O=Acme, ST=CA, C=US"
        );
        assert_eq!(dname("", "", "", "", "", ""), "");
        assert_eq!(
            dname("App", "Mobile", "Acme", "Paris", "IDF", "FR"),
            "CN=App, OU=Mobile, O=Acme, L=Paris, ST=IDF, C=FR"
        );
    }

    #[test]
    fn keytool_command_contains_no_password() {
        let command = keytool_command(&sample());
        assert!(!command.contains("store-secret"));
        assert!(!command.contains("key-secret"));
        assert!(!command.contains("-storepass"));
        assert!(!command.contains("-keypass"));
        assert_eq!(
            command,
            "keytool -genkeypair -v -keystore \"release.jks\" -alias \"app\" -keyalg RSA -keysize 2048 -validity 10000 -dname \"CN=Rust Studio\""
        );
    }

    #[test]
    fn list_command_names_the_alias() {
        assert_eq!(
            list_command("release.jks", "app"),
            "keytool -list -v -keystore \"release.jks\" -alias \"app\""
        );
    }

    #[test]
    fn export_command_writes_the_certificate() {
        assert_eq!(
            export_cert_command("release.jks", "app", "app.cer"),
            "keytool -exportcert -v -keystore \"release.jks\" -alias \"app\" -file \"app.cer\""
        );
    }

    #[test]
    fn summary_describes_the_keystore() {
        assert_eq!(
            summary(&sample()),
            "release.jks: alias app, RSA 2048, 10000 day(s)"
        );
    }

    #[test]
    fn plan_validates_and_carries_every_command() {
        let prepared = plan(&sample()).unwrap();
        assert_eq!(prepared.spec, sample());
        assert!(prepared.create.starts_with("keytool -genkeypair"));
        assert!(prepared.inspect.contains("-alias \"app\""));
        assert!(prepared.export.ends_with("-file \"app.cer\""));
        assert_eq!(prepared.summary, summary(&sample()));

        let mut bad = sample();
        bad.password = "short".to_string();
        assert!(plan(&bad).is_err());
        assert!(plan(&KeystoreSpec {
            validity_days: 0,
            ..sample()
        })
        .is_err());
    }
}
