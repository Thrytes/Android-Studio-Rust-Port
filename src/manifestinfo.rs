//! Merged-manifest summary for the Android tool window.
//!
//! A merged manifest is ordinary XML, but the summary only needs a handful of
//! attributes. Pulling in an XML parser for that would be a large dependency,
//! so the scan below walks tags directly, honours quoted `>` in attribute
//! values, and skips comments and declarations. It is deliberately tolerant:
//! a manifest can be half-typed in the editor, and missing attributes are
//! normal in a partial merge.

/// The merged-manifest fields shown by the summary line.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Manifest {
    /// `package` on `<manifest>`.
    pub package: String,
    /// `android:versionName` on `<manifest>`.
    pub version_name: String,
    /// `android:versionCode` on `<manifest>`, when it is a valid `u32`.
    pub version_code: Option<u32>,
    /// `android:minSdkVersion` on `<uses-sdk>`.
    pub min_sdk: Option<u32>,
    /// `android:targetSdkVersion` on `<uses-sdk>`.
    pub target_sdk: Option<u32>,
    /// Every `android:name` from `<uses-permission>`, in document order.
    pub permissions: Vec<String>,
    /// Every `android:name` from `<activity>`, in document order.
    pub activities: Vec<String>,
    /// `android:label` from `<application>`.
    pub application_label: Option<String>,
}

/// Read the summary fields from a merged Android manifest.
///
/// Attribute order and quote style do not matter. Numeric attributes that are
/// absent or not a `u32` become `None`, and malformed XML is scanned as far as
/// possible instead of being rejected wholesale.
pub fn parse(xml: &str) -> Manifest {
    let mut manifest = Manifest::default();
    let mut pos = 0;

    while pos < xml.len() {
        let Some(offset) = xml[pos..].find('<') else {
            break;
        };
        pos += offset;
        let rest = &xml[pos..];

        // Comments and declarations may contain `>` or even tag-like text, so
        // consume the whole construct before looking for the next element.
        if rest.starts_with("<!--") {
            let Some(end) = rest.find("-->") else { break };
            pos += end + 3;
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            let Some(end) = rest.find("]]>") else { break };
            pos += end + 3;
            continue;
        }
        if rest.starts_with("<?") {
            let Some(end) = rest.find("?>") else { break };
            pos += end + 2;
            continue;
        }
        if rest.starts_with("<!") {
            let Some(end) = find_doctype_end(rest) else { break };
            pos += end;
            continue;
        }

        let Some(end) = find_tag_end(rest) else { break };
        let raw = &rest[..end];
        pos += end;

        if raw.starts_with("</") {
            continue;
        }
        let Some(body) = raw
            .strip_prefix('<')
            .and_then(|body| body.strip_suffix('>'))
        else {
            continue;
        };
        // The trailing slash of `<tag />` is not part of the tag name or an
        // attribute, so remove it before scanning attributes.
        let body = body.trim_end();
        let body = body.strip_suffix('/').unwrap_or(body);
        let element = tag_name(body);

        match element {
            "manifest" => {
                assign_string(&mut manifest.package, attr_value(body, "package"));
                assign_string(
                    &mut manifest.version_name,
                    attr_value(body, "android:versionName"),
                );
                assign_number(
                    &mut manifest.version_code,
                    attr_value(body, "android:versionCode"),
                );
            }
            "uses-sdk" => {
                assign_number(
                    &mut manifest.min_sdk,
                    attr_value(body, "android:minSdkVersion"),
                );
                assign_number(
                    &mut manifest.target_sdk,
                    attr_value(body, "android:targetSdkVersion"),
                );
            }
            // Exact names matter: `uses-permission-sdk-23` and
            // `activity-alias` are different elements and must not leak into
            // these lists.
            "uses-permission" => {
                if let Some(name) = attr_value(body, "android:name") {
                    manifest.permissions.push(name.to_string());
                }
            }
            "activity" => {
                if let Some(name) = attr_value(body, "android:name") {
                    manifest.activities.push(name.to_string());
                }
            }
            "application" => {
                if let Some(label) = attr_value(body, "android:label") {
                    manifest.application_label = Some(label.to_string());
                }
            }
            _ => {}
        }
    }

    manifest
}

/// Every permission in the merge inputs, paired with the first manifest that
/// declares it.
///
/// `manifests` is ordered: the first entry declaring a permission owns its
/// origin, so the application manifest is normally listed first. The result is
/// deduplicated and sorted by permission name.
pub fn permissions_with_origin(manifests: &[(String, &str)]) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = Vec::new();

    for (path, xml) in manifests {
        for permission in parse(xml).permissions {
            if !found.iter().any(|(known, _)| known == &permission) {
                found.push((permission, path.clone()));
            }
        }
    }

    found.sort_by(|left, right| left.0.cmp(&right.0));
    found
}

/// Permissions the application manifest does not declare, paired with the
/// first library manifest that declares them.
///
/// `app_path` is compared after normalising `/` and `\` separators, so merged
/// inputs from Windows and Linux tooling can be mixed. A permission declared by
/// both the app and a library is attributed to the app and is not returned.
/// When no input matches `app_path`, every permission is reported.
pub fn introduced_by_library(
    manifests: &[(String, &str)],
    app_path: &str,
) -> Vec<(String, String)> {
    let app_permissions: Vec<String> = manifests
        .iter()
        .filter(|(path, _)| same_path(path, app_path))
        .flat_map(|(_, xml)| parse(xml).permissions)
        .collect();

    permissions_with_origin(manifests)
        .into_iter()
        .filter(|(permission, _)| !app_permissions.contains(permission))
        .collect()
}

/// One permission from the merged result and where it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionSource {
    /// Permission name as it appears in the merged manifest.
    pub permission: String,
    /// Merge input that declares it, or `None` when no input does.
    pub origin: Option<String>,
    /// True when a library - not the application - introduced it.
    pub from_library: bool,
}

/// Locate every permission of the merged result in the merge inputs.
///
/// `merged_xml` is the manifest AGP actually wrote, so it is the source of
/// truth: a permission an input declares but the merge dropped is not
/// reported, and a permission no input declares (injected by a tool, or from
/// an input that was not passed) stays with `origin: None`. `app_path` names
/// the application manifest; a permission it declares is attributed to the
/// app even when a library is listed first. Duplicates in the merged manifest
/// are collapsed and document order is kept.
pub fn locate_permissions(
    merged_xml: &str,
    manifests: &[(String, &str)],
    app_path: &str,
) -> Vec<PermissionSource> {
    let declared = permissions_with_origin(manifests);
    let app_permissions: Vec<String> = manifests
        .iter()
        .filter(|(path, _)| same_path(path, app_path))
        .flat_map(|(_, xml)| parse(xml).permissions)
        .collect();

    let mut result: Vec<PermissionSource> = Vec::new();
    for permission in parse(merged_xml).permissions {
        if result.iter().any(|known| known.permission == permission) {
            continue;
        }
        let app_owns = app_permissions.contains(&permission);
        let origin = if app_owns {
            Some(app_path.to_string())
        } else {
            declared
                .iter()
                .find(|(name, _)| name == &permission)
                .map(|(_, origin)| origin.clone())
        };
        result.push(PermissionSource {
            from_library: !app_owns && origin.is_some(),
            permission,
            origin,
        });
    }
    result
}

/// Inputs accepted by [`summary`].
///
/// Rust has no function overloading and this module already exposes
/// `summary(&Manifest)`, so the permission-pair form shares the name through
/// this trait.
pub trait SummarySource {
    /// Render the one-line summary.
    fn render_summary(&self) -> String;
}

impl SummarySource for Manifest {
    fn render_summary(&self) -> String {
        let version_code = match self.version_code {
            Some(code) => format!(" ({code})"),
            None => String::new(),
        };
        format!(
            "{} {}{} - SDK {} - {} permissions - {} activities",
            self.package,
            self.version_name,
            version_code,
            sdk_range(self.min_sdk, self.target_sdk),
            self.permissions.len(),
            self.activities.len()
        )
    }
}

impl SummarySource for [(String, String)] {
    fn render_summary(&self) -> String {
        let from_libraries = self
            .iter()
            .filter(|(_, origin)| !is_app_origin(origin))
            .count();
        format!("{} permission(s): {} from libraries", self.len(), from_libraries)
    }
}

impl SummarySource for Vec<(String, String)> {
    fn render_summary(&self) -> String {
        self.as_slice().render_summary()
    }
}

/// One-line summary for a parsed manifest or for permission/origin pairs.
///
/// `summary(&manifest)` keeps the identity, SDK and component line;
/// `summary(&pairs)` reports library provenance instead, as in
/// `3 permission(s): 2 from libraries`.
pub fn summary<T: SummarySource + ?Sized>(input: &T) -> String {
    input.render_summary()
}

/// Whether an origin path names the application manifest rather than a
/// dependency.
///
/// Permission summaries only carry `(permission, origin)` pairs, so there is no
/// explicit app path to compare against. Bare `app`/`main` labels and paths in
/// an `app/` module or a `src/main/` source set count as the app; every other
/// origin (Gradle cache, exploded AAR, dependency coordinates) counts as a
/// library. An empty origin is treated as the app as well. Use
/// [`introduced_by_library`] when an exact app path is available.
fn is_app_origin(origin: &str) -> bool {
    let path = origin.replace('\\', "/");
    let path = path.trim_end_matches('/').to_ascii_lowercase();

    path.is_empty()
        || path == "app"
        || path == "main"
        || path == "androidmanifest.xml"
        || path.starts_with("app/")
        || path.contains("/app/")
        || path.starts_with("src/main/")
        || path.contains("/src/main/")
        || path.ends_with("/src/main")
}

/// Copy a present attribute into a string field, leaving the old value alone
/// when the attribute is absent.
fn assign_string(target: &mut String, value: Option<&str>) {
    if let Some(value) = value {
        *target = value.to_string();
    }
}

/// Replace an optional number with the parsed attribute, or `None` when it is
/// absent or out of range.
fn assign_number(target: &mut Option<u32>, value: Option<&str>) {
    *target = value.and_then(|text| text.trim().parse::<u32>().ok());
}

/// Compare manifest paths, ignoring separator style and a trailing separator.
fn same_path(left: &str, right: &str) -> bool {
    fn normalized(path: &str) -> String {
        path.replace('\\', "/").trim_end_matches('/').to_string()
    }
    normalized(left) == normalized(right)
}

/// Format an SDK range; an undeclared endpoint is shown as `?`.
fn sdk_range(min: Option<u32>, target: Option<u32>) -> String {
    let min = min.map_or_else(|| "?".to_string(), |sdk| sdk.to_string());
    let target = target.map_or_else(|| "?".to_string(), |sdk| sdk.to_string());
    format!("{min}..{target}")
}

/// Element name at the start of a tag body.
fn tag_name(body: &str) -> &str {
    let body = body.trim_start();
    let end = body
        .find(|c: char| c.is_whitespace() || c == '/')
        .unwrap_or(body.len());
    &body[..end]
}

/// Value of `wanted`, ignoring attribute order and quote style.
fn attr_value<'a>(tag: &'a str, wanted: &str) -> Option<&'a str> {
    let mut rest = tag.trim_start();
    // Skip the element name; it is not an attribute.
    let name_end = rest
        .find(|c: char| c.is_whitespace() || c == '/')
        .unwrap_or(rest.len());
    rest = &rest[name_end..];

    loop {
        rest = rest.trim_start();
        if rest.is_empty() || rest.starts_with('/') {
            return None;
        }

        let name_end = rest
            .find(|c: char| c.is_whitespace() || c == '=' || c == '/')
            .unwrap_or(rest.len());
        if name_end == 0 {
            // A stray `=` has no attribute name; consume it so malformed input
            // cannot spin this loop forever.
            rest = &rest[1..];
            continue;
        }
        let name = &rest[..name_end];
        rest = rest[name_end..].trim_start();

        let Some(after_eq) = rest.strip_prefix('=') else {
            // Boolean attribute: there is no value to compare.
            continue;
        };
        rest = after_eq.trim_start();

        let value;
        match rest.chars().next() {
            Some(quote @ ('"' | '\'')) => {
                let after_quote = &rest[quote.len_utf8()..];
                let Some(end) = after_quote.find(quote) else {
                    return None;
                };
                value = &after_quote[..end];
                rest = &after_quote[end + quote.len_utf8()..];
            }
            Some(_) => {
                let end = rest
                    .find(|c: char| c.is_whitespace() || c == '/')
                    .unwrap_or(rest.len());
                value = &rest[..end];
                rest = &rest[end..];
            }
            None => return None,
        }

        if name == wanted {
            return Some(value);
        }
    }
}

/// Find the closing `>` of a tag, ignoring `>` inside quoted attributes.
fn find_tag_end(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut quote = None;

    for (index, &byte) in bytes.iter().enumerate().skip(1) {
        match quote {
            Some(q) if byte == q => quote = None,
            Some(_) => {}
            None => match byte {
                b'\'' | b'"' => quote = Some(byte),
                b'>' => return Some(index + 1),
                _ => {}
            },
        }
    }
    None
}

/// Find the end of `<!...>`, allowing a DOCTYPE internal subset to contain `>`.
fn find_doctype_end(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut quote = None;
    let mut brackets = 0usize;

    for (index, &byte) in bytes.iter().enumerate().skip(2) {
        match quote {
            Some(q) if byte == q => quote = None,
            Some(_) => {}
            None => match byte {
                b'\'' | b'"' => quote = Some(byte),
                b'[' => brackets += 1,
                b']' => brackets = brackets.saturating_sub(1),
                b'>' if brackets == 0 => return Some(index + 1),
                _ => {}
            },
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const MERGED: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<!-- merged from the app and its libraries -->
<manifest xmlns:android="http://schemas.android.com/apk/res/android"
    android:versionCode="42"
    package="com.example.demo"
    android:versionName='1.2.3'>
    <uses-sdk
        android:targetSdkVersion="35"
        android:minSdkVersion='24' />
    <uses-permission android:name="android.permission.INTERNET" />
    <uses-permission
        android:name='android.permission.CAMERA' />
    <uses-permission-sdk-23 android:name="android.permission.IGNORED" />
    <application
        android:theme="@style/AppTheme"
        android:label="Demo > Co">
        <activity android:name=".MainActivity" android:exported="true">
            <intent-filter>
                <action android:name="android.intent.action.MAIN" />
            </intent-filter>
        </activity>
        <activity
            android:exported="false"
            android:name='com.example.demo.SettingsActivity' />
        <activity-alias android:name=".Alias" />
    </application>
</manifest>
"#;

    #[test]
    fn reads_a_realistic_merged_manifest() {
        let manifest = parse(MERGED);

        assert_eq!(manifest.package, "com.example.demo");
        assert_eq!(manifest.version_name, "1.2.3");
        assert_eq!(manifest.version_code, Some(42));
        assert_eq!(manifest.min_sdk, Some(24));
        assert_eq!(manifest.target_sdk, Some(35));
        assert_eq!(
            manifest.permissions,
            vec![
                "android.permission.INTERNET".to_string(),
                "android.permission.CAMERA".to_string(),
            ]
        );
        assert_eq!(
            manifest.activities,
            vec![
                ".MainActivity".to_string(),
                "com.example.demo.SettingsActivity".to_string(),
            ]
        );
        assert_eq!(manifest.application_label.as_deref(), Some("Demo > Co"));
    }

    #[test]
    fn missing_fields_default_to_empty() {
        assert_eq!(parse("<manifest />"), Manifest::default());
        assert_eq!(parse(""), Manifest::default());

        let manifest = parse("<manifest></manifest>");
        assert!(manifest.package.is_empty());
        assert!(manifest.version_name.is_empty());
        assert_eq!(manifest.version_code, None);
        assert_eq!(manifest.min_sdk, None);
        assert_eq!(manifest.target_sdk, None);
        assert!(manifest.permissions.is_empty());
        assert!(manifest.activities.is_empty());
        assert_eq!(manifest.application_label, None);
    }

    #[test]
    fn non_numeric_numbers_become_none() {
        let manifest = parse(
            r#"<manifest android:versionCode="beta">
                 <uses-sdk android:minSdkVersion="S" android:targetSdkVersion="4294967296" />
               </manifest>"#,
        );

        assert_eq!(manifest.version_code, None);
        assert_eq!(manifest.min_sdk, None);
        assert_eq!(manifest.target_sdk, None);
    }

    #[test]
    fn attribute_order_and_quote_style_do_not_matter() {
        let manifest = parse(
            r#"<manifest android:versionName='9.0' package='p.q' android:versionCode='7'>
                 <uses-sdk android:targetSdkVersion='33' android:minSdkVersion='21' />
                 <application android:label='App'>
                   <activity android:name='A' />
                 </application>
               </manifest>"#,
        );

        assert_eq!(manifest.package, "p.q");
        assert_eq!(manifest.version_name, "9.0");
        assert_eq!(manifest.version_code, Some(7));
        assert_eq!(manifest.min_sdk, Some(21));
        assert_eq!(manifest.target_sdk, Some(33));
        assert_eq!(manifest.application_label.as_deref(), Some("App"));
        assert_eq!(manifest.activities, vec!["A".to_string()]);
    }

    #[test]
    fn permissions_and_activities_are_collected_in_order() {
        let manifest = parse(
            r#"<manifest>
                 <uses-permission android:name="a" />
                 <activity android:name="First" />
                 <uses-permission android:name='b' />
                 <activity android:name='Second' />
               </manifest>"#,
        );

        assert_eq!(
            manifest.permissions,
            vec!["a".to_string(), "b".to_string()]
        );
        assert_eq!(
            manifest.activities,
            vec!["First".to_string(), "Second".to_string()]
        );
    }

    #[test]
    fn summary_formats_the_manifest_on_one_line() {
        let manifest = parse(MERGED);

        assert_eq!(
            summary(&manifest),
            "com.example.demo 1.2.3 (42) - SDK 24..35 - 2 permissions - 2 activities"
        );
    }

    #[test]
    fn summary_marks_an_unknown_sdk_endpoint() {
        let manifest = Manifest {
            package: "p.q".to_string(),
            version_name: "0.1".to_string(),
            min_sdk: Some(21),
            activities: vec!["Only".to_string()],
            ..Manifest::default()
        };

        assert_eq!(
            summary(&manifest),
            "p.q 0.1 - SDK 21..? - 0 permissions - 1 activities"
        );
    }

    #[test]
    fn truncated_manifest_is_scanned_as_far_as_possible() {
        let manifest = parse(
            r#"<manifest package="p">
                 <uses-permission android:name="a" />
                 <activity android:name="unfinished"#,
        );

        assert_eq!(manifest.package, "p");
        assert_eq!(manifest.permissions, vec!["a".to_string()]);
        assert!(manifest.activities.is_empty());
    }

    const APP_MANIFEST: &str = r#"<manifest package="com.example.app">
        <uses-permission android:name="android.permission.INTERNET" />
        <uses-permission android:name="android.permission.CAMERA" />
    </manifest>"#;

    const CORE_LIBRARY: &str = r#"<manifest>
        <uses-permission android:name="android.permission.CAMERA" />
        <uses-permission android:name="android.permission.VIBRATE" />
    </manifest>"#;

    const NET_LIBRARY: &str = r#"<manifest>
        <uses-permission android:name="android.permission.ACCESS_NETWORK_STATE" />
    </manifest>"#;

    #[test]
    fn permissions_with_origin_keeps_the_first_origin_and_sorts_by_permission() {
        let manifests = vec![
            ("libs/core.aar".to_string(), CORE_LIBRARY),
            (
                "app/src/main/AndroidManifest.xml".to_string(),
                APP_MANIFEST,
            ),
            ("libs/net.aar".to_string(), NET_LIBRARY),
        ];

        assert_eq!(
            permissions_with_origin(&manifests),
            vec![
                (
                    "android.permission.ACCESS_NETWORK_STATE".to_string(),
                    "libs/net.aar".to_string(),
                ),
                (
                    "android.permission.CAMERA".to_string(),
                    "libs/core.aar".to_string(),
                ),
                (
                    "android.permission.INTERNET".to_string(),
                    "app/src/main/AndroidManifest.xml".to_string(),
                ),
                (
                    "android.permission.VIBRATE".to_string(),
                    "libs/core.aar".to_string(),
                ),
            ]
        );
    }

    #[test]
    fn introduced_by_library_skips_permissions_the_app_declares() {
        let manifests = vec![
            (
                "app/src/main/AndroidManifest.xml".to_string(),
                APP_MANIFEST,
            ),
            ("libs/core.aar".to_string(), CORE_LIBRARY),
            ("libs/net.aar".to_string(), NET_LIBRARY),
        ];

        assert_eq!(
            introduced_by_library(&manifests, "app/src/main/AndroidManifest.xml"),
            vec![
                (
                    "android.permission.ACCESS_NETWORK_STATE".to_string(),
                    "libs/net.aar".to_string(),
                ),
                (
                    "android.permission.VIBRATE".to_string(),
                    "libs/core.aar".to_string(),
                ),
            ]
        );
    }

    #[test]
    fn introduced_by_library_matches_the_app_path_across_separators() {
        let manifests = vec![
            (r"app\src\main\AndroidManifest.xml".to_string(), APP_MANIFEST),
            ("libs/core.aar".to_string(), CORE_LIBRARY),
        ];

        assert_eq!(
            introduced_by_library(&manifests, "app/src/main/AndroidManifest.xml"),
            vec![(
                "android.permission.VIBRATE".to_string(),
                "libs/core.aar".to_string(),
            )]
        );
    }

    #[test]
    fn summary_counts_permissions_from_libraries() {
        let permissions = vec![
            (
                "android.permission.CAMERA".to_string(),
                "app/src/main/AndroidManifest.xml".to_string(),
            ),
            (
                "android.permission.INTERNET".to_string(),
                "libs/net.aar".to_string(),
            ),
            (
                "android.permission.VIBRATE".to_string(),
                "libs/core.aar".to_string(),
            ),
        ];

        assert_eq!(summary(&permissions[..]), "3 permission(s): 2 from libraries");
        assert_eq!(summary(&permissions), "3 permission(s): 2 from libraries");

        let empty: &[(String, String)] = &[];
        assert_eq!(summary(empty), "0 permission(s): 0 from libraries");
    }

    #[test]
    fn summary_treats_app_labels_as_the_application() {
        let permissions = vec![
            ("a".to_string(), "app".to_string()),
            ("b".to_string(), "main".to_string()),
            ("c".to_string(), "androidx.core:core:1.12.0".to_string()),
        ];

        assert_eq!(summary(&permissions), "3 permission(s): 1 from libraries");
    }

    #[test]
    fn locate_permissions_matches_the_merged_result_against_inputs() {
        let merged = r#"<manifest>
            <uses-permission android:name="android.permission.INTERNET" />
            <uses-permission android:name="android.permission.CAMERA" />
            <uses-permission android:name="android.permission.CAMERA" />
            <uses-permission android:name="android.permission.VIBRATE" />
            <uses-permission android:name="android.permission.INJECTED" />
        </manifest>"#;
        // Deliberately not app-first: app ownership must still win for CAMERA.
        let manifests = vec![
            ("libs/net.aar".to_string(), NET_LIBRARY),
            ("app/src/main/AndroidManifest.xml".to_string(), APP_MANIFEST),
            ("libs/core.aar".to_string(), CORE_LIBRARY),
        ];

        assert_eq!(
            locate_permissions(merged, &manifests, "app/src/main/AndroidManifest.xml"),
            vec![
                PermissionSource {
                    permission: "android.permission.INTERNET".to_string(),
                    origin: Some("app/src/main/AndroidManifest.xml".to_string()),
                    from_library: false,
                },
                PermissionSource {
                    permission: "android.permission.CAMERA".to_string(),
                    origin: Some("app/src/main/AndroidManifest.xml".to_string()),
                    from_library: false,
                },
                PermissionSource {
                    permission: "android.permission.VIBRATE".to_string(),
                    origin: Some("libs/core.aar".to_string()),
                    from_library: true,
                },
                // No input declares it: provenance is unknown, not a library.
                PermissionSource {
                    permission: "android.permission.INJECTED".to_string(),
                    origin: None,
                    from_library: false,
                },
            ]
        );
    }

    #[test]
    fn locate_permissions_follows_the_result_not_the_inputs() {
        let merged =
            r#"<manifest><uses-permission android:name="android.permission.INTERNET" /></manifest>"#;
        let manifests = vec![
            ("app/src/main/AndroidManifest.xml".to_string(), APP_MANIFEST),
            ("libs/core.aar".to_string(), CORE_LIBRARY),
        ];

        // The inputs still declare CAMERA and VIBRATE, but the merge dropped
        // them, so they must not be reported as introduced.
        let sources = locate_permissions(merged, &manifests, "app/src/main/AndroidManifest.xml");
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].permission, "android.permission.INTERNET");
        assert!(!sources[0].from_library);
        assert_eq!(
            introduced_by_library(&manifests, "app/src/main/AndroidManifest.xml").len(),
            1
        );
    }

    #[test]
    fn locate_permissions_without_a_matching_app_uses_input_origins() {
        let merged = r#"<manifest>
            <uses-permission android:name="android.permission.CAMERA" />
            <uses-permission android:name="android.permission.ACCESS_NETWORK_STATE" />
        </manifest>"#;
        let manifests = vec![
            ("libs/core.aar".to_string(), CORE_LIBRARY),
            ("libs/net.aar".to_string(), NET_LIBRARY),
        ];

        let sources = locate_permissions(merged, &manifests, "app/AndroidManifest.xml");
        assert_eq!(sources[0].origin.as_deref(), Some("libs/core.aar"));
        assert!(sources.iter().all(|source| source.from_library));
        assert!(locate_permissions("", &manifests, "app/AndroidManifest.xml").is_empty());
    }
}
