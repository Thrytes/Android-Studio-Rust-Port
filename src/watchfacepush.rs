//! Watch face push installation (parity catalog RS-748).
//!
//! A Watch Face Format APK only shows up in the watch's face picker after it
//! has been installed on the device and the device API is high enough for the
//! face's `minApi`. This module keeps that flow as plain strings: parse a face
//! catalog, build the adb install command, check that the package became
//! selectable, and validate the face against the device API before pushing.
//!
//! It is std-only and has no crate-internal dependencies, so it also compiles
//! and tests as its own crate root:
//! `rustc --edition 2021 --test src/watchfacepush.rs`.

/// One installable watch face.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchFace {
    pub name: String,
    pub package: String,
    pub min_api: u32,
}

/// Parse `name=Foo package=com.app.watchface minApi=33` lines.
///
/// Fields may be separated by commas or whitespace. The result is sorted by
/// name so the picker and the generated commands do not depend on the order of
/// the catalog file. Lines missing a field or carrying a non-numeric `minApi`
/// are skipped: guessing a package or API level could push the wrong face.
pub fn parse(text: &str) -> Vec<WatchFace> {
    let mut faces: Vec<WatchFace> = text
        .lines()
        .filter_map(|line| {
            let mut name = None;
            let mut package = None;
            let mut min_api = None;
            for field in line
                .split(|ch: char| ch == ',' || ch.is_whitespace())
                .filter(|field| !field.is_empty())
            {
                let Some((key, value)) = field.split_once('=') else {
                    continue;
                };
                match key {
                    "name" => name = Some(value.to_string()),
                    "package" => package = Some(value.to_string()),
                    "minApi" => min_api = value.parse::<u32>().ok(),
                    _ => {}
                }
            }
            Some(WatchFace {
                name: name?,
                package: package?,
                min_api: min_api?,
            })
        })
        .collect();
    faces.sort_by(|a, b| a.name.cmp(&b.name));
    faces
}

/// adb command that installs (or replaces) a watch face APK on `serial`.
pub fn install_command(serial: &str, apk: &str) -> String {
    format!("adb -s {serial} install -r {apk}")
}

/// True when the watch lists `package` among its installed packages.
///
/// The watch face is only selectable in the picker once its package appears
/// there, so this is the check to run after a push.
pub fn selectable(package: &str, installed: &[String]) -> bool {
    installed.iter().any(|entry| entry == package)
}

/// Check a face against the watch's API level before installing it.
///
/// A too-high `minApi` makes the system ignore the face even when the APK
/// installs successfully, so the error names both values for the user.
pub fn validate(face: &WatchFace, device_api: u32) -> Result<(), String> {
    if face.min_api > device_api {
        return Err(format!(
            "{} needs API {}, device is {}",
            face.package, face.min_api, device_api
        ));
    }
    Ok(())
}

/// One-line face list, for example `2 watch face(s): Foo, Bar`.
pub fn summary(faces: &[WatchFace]) -> String {
    let names: Vec<&str> = faces.iter().map(|face| face.name.as_str()).collect();
    // An empty list has nothing to show after the colon, so drop it.
    if names.is_empty() {
        return "0 watch face(s)".to_string();
    }
    format!("{} watch face(s): {}", names.len(), names.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face(name: &str, package: &str, min_api: u32) -> WatchFace {
        WatchFace {
            name: name.to_string(),
            package: package.to_string(),
            min_api,
        }
    }

    #[test]
    fn parse_two_faces_sorted_by_name() {
        let faces = parse(
            "name=Zeta package=com.z.watchface minApi=33\n\
             name=Alpha, package=com.a.watchface, minApi=30\n",
        );
        assert_eq!(
            faces,
            vec![
                face("Alpha", "com.a.watchface", 30),
                face("Zeta", "com.z.watchface", 33),
            ]
        );
    }

    #[test]
    fn parse_one_face() {
        let faces = parse("name=Foo package=com.app.watchface minApi=33");
        assert_eq!(faces, vec![face("Foo", "com.app.watchface", 33)]);
    }

    #[test]
    fn install_command_uses_serial_and_replace_flag() {
        assert_eq!(
            install_command("emulator-5554", "faces/foo.apk"),
            "adb -s emulator-5554 install -r faces/foo.apk"
        );
    }

    #[test]
    fn selectable_checks_the_installed_list() {
        let installed = vec![
            "com.other.watchface".to_string(),
            "com.app.watchface".to_string(),
        ];
        assert!(selectable("com.app.watchface", &installed));
        assert!(!selectable("com.missing.watchface", &installed));
    }

    #[test]
    fn validate_accepts_matching_api() {
        let foo = face("Foo", "com.app.watchface", 33);
        assert_eq!(validate(&foo, 33), Ok(()));
        assert_eq!(validate(&foo, 34), Ok(()));
    }

    #[test]
    fn validate_rejects_api_too_high() {
        let foo = face("Foo", "com.app.watchface", 33);
        assert_eq!(
            validate(&foo, 30),
            Err("com.app.watchface needs API 33, device is 30".to_string())
        );
    }

    #[test]
    fn summary_lists_face_names() {
        let faces = vec![
            face("Foo", "com.app.watchface", 33),
            face("Bar", "com.bar.watchface", 30),
        ];
        assert_eq!(summary(&faces), "2 watch face(s): Foo, Bar");
    }

    #[test]
    fn empty_text_is_harmless() {
        assert!(parse("").is_empty());
        assert_eq!(summary(&[]), "0 watch face(s)");
    }
}
