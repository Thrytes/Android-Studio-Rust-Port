//! TV launcher banner preview for the manifest editor.
//!
//! Android TV apps declare their launcher banner with `android:banner` on the
//! `<application>` tag. The preview resolves the raw reference, the pixel size
//! of the matching density folder and the resource file that backs it, so the
//! editor can show what the TV launcher will display.

/// Read the banner reference and resource name from the application tag.
///
/// Returns `(raw reference, resource name)`, e.g.
/// `("@drawable/banner", "banner")`. `None` when the manifest has no usable
/// `android:banner` attribute.
pub fn parse(manifest: &str) -> Option<(String, String)> {
    let tag = find_application(manifest)?;
    let reference = attribute(tag, "android:banner")?.trim().to_string();
    // A blank attribute is as unusable as a missing one, so do not report it.
    let name = resource_name(&reference).to_string();
    if name.is_empty() {
        return None;
    }
    Some((reference, name))
}

/// Pixel size for the density folder contained in `path`.
///
/// `sizes` is the table of folder qualifier to bitmap size, e.g.
/// `("drawable-xhdpi", (320, 180))`. Returns `None` when the path has no folder
/// the table knows about.
pub fn dimensions(path: &str, sizes: &[(String, (u32, u32))]) -> Option<(u32, u32)> {
    for segment in path.split(|c| c == '/' || c == '\\') {
        if let Some((_, size)) = sizes
            .iter()
            .find(|(folder, _)| folder.as_str() == segment)
        {
            return Some(*size);
        }
    }
    None
}

/// Check that a TV manifest declares a banner.
pub fn validate(banner: Option<&str>) -> Result<(), String> {
    match banner {
        Some(_) => Ok(()),
        None => Err("TV apps require an android:banner".to_string()),
    }
}

/// File from `files` that backs `banner_ref`.
///
/// Android resource references carry no extension, so the file name is
/// matched by its stem: `@drawable/banner` accepts `banner.png`, `banner.webp`
/// or `banner.xml` but not `my_banner.png`.
pub fn source<'a>(banner_ref: &str, files: &'a [String]) -> Option<&'a String> {
    let name = resource_name(banner_ref);
    if name.is_empty() {
        return None;
    }
    files.iter().find(|file| {
        file_name(file)
            .strip_prefix(name)
            .map_or(false, |rest| rest.starts_with('.'))
    })
}

/// One-line preview label for the banner.
pub fn summary(banner_ref: Option<&str>, dims: Option<(u32, u32)>) -> String {
    match (banner_ref, dims) {
        // Nothing can be drawn without both a declared banner and a resolved
        // bitmap size, so both fall back to the same absent label.
        (Some(_), Some((width, height))) => format!("banner: {width}x{height}"),
        _ => "banner: not declared".to_string(),
    }
}

/// Slice of `manifest` covering the first real `<application ...>` tag.
fn find_application(manifest: &str) -> Option<&str> {
    let mut rest = manifest;
    while let Some(offset) = rest.find('<') {
        rest = &rest[offset..];
        if rest.starts_with("<!--") {
            // A commented-out application tag must not drive the preview.
            match rest.find("-->") {
                Some(end) => rest = &rest[end + 3..],
                None => return None,
            }
            continue;
        }
        if let Some(after) = rest.strip_prefix("<application") {
            // Only a real tag boundary counts; `<applicationfoo` is another tag.
            if after.starts_with(|c: char| c.is_whitespace() || c == '>' || c == '/') {
                let end = tag_end(rest)?;
                return Some(&rest[..end]);
            }
        }
        // Advance past '<' so the next search cannot find the same position.
        rest = &rest[1..];
    }
    None
}

/// Value of `wanted` in one tag, e.g. `attribute(tag, "android:banner")`.
fn attribute<'a>(tag: &'a str, wanted: &str) -> Option<&'a str> {
    let mut rest = tag;
    while let Some(index) = rest.find(wanted) {
        let before = rest[..index].chars().next_back();
        let after = &rest[index + wanted.len()..];
        // The name must start and end on a token boundary: this rejects matches
        // inside another attribute's value or a longer attribute name.
        if before.map_or(false, char::is_whitespace)
            && after.starts_with(|c: char| c.is_whitespace() || c == '=')
        {
            return attribute_value(after);
        }
        rest = after;
    }
    None
}

/// Read the `= "value"` part following an attribute name.
fn attribute_value(text: &str) -> Option<&str> {
    let value = text.trim_start().strip_prefix('=')?.trim_start();
    let quote = value.chars().next()?;
    if quote == '"' || quote == '\'' {
        let body = &value[1..];
        return body.find(quote).map(|end| &body[..end]);
    }
    // Unquoted values end at whitespace or the tag close.
    let end = value
        .find(|c: char| c.is_whitespace() || c == '>')
        .unwrap_or(value.len());
    Some(&value[..end])
}

/// Find the `>` that closes a tag, ignoring `>` inside quoted values.
fn tag_end(text: &str) -> Option<usize> {
    let mut quote = None;
    for (offset, ch) in text.char_indices() {
        match quote {
            Some(open) => {
                if ch == open {
                    quote = None;
                }
            }
            None => match ch {
                '"' | '\'' => quote = Some(ch),
                '>' => return Some(offset + 1),
                _ => {}
            },
        }
    }
    None
}

/// Last path segment of a resource reference: `@drawable/banner` -> `banner`.
fn resource_name(reference: &str) -> &str {
    reference
        .trim()
        .trim_start_matches('@')
        .rsplit('/')
        .next()
        .unwrap_or("")
        .trim()
}

/// File name part of a path, accepting both separators.
fn file_name(path: &str) -> &str {
    path.rsplit(|c| c == '/' || c == '\\').next().unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="com.example.tv">
    <uses-feature android:name="android.software.leanback" android:required="false" />
    <application
        android:label="Example"
        android:banner="@drawable/banner"
        android:icon="@mipmap/ic_launcher">
        <activity android:name=".MainActivity" />
    </application>
</manifest>"#;

    fn sizes() -> Vec<(String, (u32, u32))> {
        vec![
            ("drawable-hdpi".to_string(), (160, 90)),
            ("drawable-xhdpi".to_string(), (320, 180)),
            ("drawable-xxhdpi".to_string(), (480, 270)),
        ]
    }

    #[test]
    fn parse_manifest_banner() {
        assert_eq!(
            parse(MANIFEST),
            Some(("@drawable/banner".to_string(), "banner".to_string()))
        );
    }

    #[test]
    fn parse_without_banner_is_none() {
        let manifest = r#"<manifest><application android:label="No banner" /></manifest>"#;
        assert_eq!(parse(manifest), None);
    }

    #[test]
    fn dimensions_from_density_folder() {
        let path = "res/drawable-xhdpi/banner.png";
        assert_eq!(dimensions(path, &sizes()), Some((320, 180)));
    }

    #[test]
    fn dimensions_unknown_folder_is_none() {
        let path = "res/drawable-mdpi/banner.png";
        assert_eq!(dimensions(path, &sizes()), None);
    }

    #[test]
    fn validate_requires_banner() {
        assert_eq!(validate(Some("@drawable/banner")), Ok(()));
        assert_eq!(
            validate(None),
            Err("TV apps require an android:banner".to_string())
        );
    }

    #[test]
    fn source_matches_resource_file() {
        let files = vec![
            "res/drawable-xhdpi/ic_launcher.png".to_string(),
            "res/drawable-xhdpi/banner.png".to_string(),
        ];
        assert_eq!(source("@drawable/banner", &files), Some(&files[1]));
        let icons = vec!["res/drawable-xhdpi/ic_launcher.png".to_string()];
        assert_eq!(source("@drawable/banner", &icons), None);
    }

    #[test]
    fn summary_reports_size_or_absence() {
        assert_eq!(
            summary(Some("@drawable/banner"), Some((320, 180))),
            "banner: 320x180"
        );
        assert_eq!(summary(None, None), "banner: not declared");
    }

    #[test]
    fn empty_manifest_has_no_banner() {
        assert_eq!(parse(""), None);
    }
}
