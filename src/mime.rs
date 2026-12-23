//! File type detection for the editor, the sharing server and previews.
//!
//! The editor needs one answer for "what is this file": which syntax to
//! highlight, whether to share it as text or as bytes, and which preview pane
//! can open it. Everything here returns a static MIME string, so the answer
//! never has to be owned or copied. Detection is by name only - no content
//! sniffing - because an Android project's files are already well named.

/// The MIME type used for unknown and binary files.
const OCTET_STREAM: &str = "application/octet-stream";

/// The MIME type for a bare extension: `kt`, `KT` or `.kt`.
///
/// Case is ignored because Windows file names are, and the leading dot is
/// tolerated so callers can pass whatever they cut off a file name.
pub fn for_extension(extension: &str) -> &'static str {
    let extension = extension.trim_start_matches('.').to_ascii_lowercase();
    match extension.as_str() {
        "kt" | "kts" => "text/x-kotlin",
        "java" => "text/x-java",
        "xml" => "application/xml",
        "json" => "application/json",
        "md" => "text/markdown",
        "txt" | "log" => "text/plain",
        "csv" => "text/csv",
        "html" | "htm" => "text/html",
        "gradle" => "text/x-gradle",
        "properties" => "text/plain",
        "toml" => "application/toml",
        "yaml" | "yml" => "text/yaml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "apk" => "application/vnd.android.package-archive",
        // An AAB is a zip too, but it is an upload artifact, not something to
        // unpack in the IDE; treating it as opaque bytes keeps previews away.
        "aab" => OCTET_STREAM,
        "jar" => "application/java-archive",
        "zip" => "application/zip",
        // Native code and executables are binary; there is no text view or
        // preview that could do anything useful with them.
        "so" | "dll" | "exe" => OCTET_STREAM,
        _ => OCTET_STREAM,
    }
}

/// The MIME type for a whole path.
///
/// Only the last segment matters, and only its extension. A leading dot is
/// part of a dotfile's name, not an extension - `.gitignore` is unknown, the
/// same as Rust's `Path::extension` says. Both separators are accepted because
/// paths come from Windows dialogs and from the device, which uses `/`.
pub fn for_path(path: &str) -> &'static str {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() && !extension.is_empty() => {
            for_extension(extension)
        }
        _ => OCTET_STREAM,
    }
}

/// Whether `mime` describes text the editor can show and the server can share
/// as a string.
///
/// Parameters such as `; charset=utf-8` are ignored: they describe the
/// encoding, not the payload type. `+json`/`+xml` structured suffixes count
/// as text, which also covers `image/svg+xml` - an SVG is XML source.
pub fn is_text(mime: &str) -> bool {
    let mime = mime
        .split(';')
        .next()
        .unwrap_or(mime)
        .trim()
        .to_ascii_lowercase();
    mime.starts_with("text/")
        || matches!(
            mime.as_str(),
            "application/json" | "application/xml" | "application/toml"
        )
        || mime.ends_with("+json")
        || mime.ends_with("+xml")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_known_extension_maps() {
        let cases = [
            ("kt", "text/x-kotlin"),
            ("kts", "text/x-kotlin"),
            ("java", "text/x-java"),
            ("xml", "application/xml"),
            ("json", "application/json"),
            ("md", "text/markdown"),
            ("txt", "text/plain"),
            ("log", "text/plain"),
            ("csv", "text/csv"),
            ("html", "text/html"),
            ("htm", "text/html"),
            ("gradle", "text/x-gradle"),
            ("properties", "text/plain"),
            ("toml", "application/toml"),
            ("yaml", "text/yaml"),
            ("yml", "text/yaml"),
            ("png", "image/png"),
            ("jpg", "image/jpeg"),
            ("jpeg", "image/jpeg"),
            ("webp", "image/webp"),
            ("svg", "image/svg+xml"),
            ("apk", "application/vnd.android.package-archive"),
            ("aab", "application/octet-stream"),
            ("jar", "application/java-archive"),
            ("zip", "application/zip"),
            ("so", "application/octet-stream"),
            ("dll", "application/octet-stream"),
            ("exe", "application/octet-stream"),
        ];
        for (extension, expected) in cases {
            assert_eq!(for_extension(extension), expected, "{extension}");
        }
    }

    #[test]
    fn unknown_and_empty_extensions_fall_back_to_octet_stream() {
        assert_eq!(for_extension("bin"), "application/octet-stream");
        assert_eq!(for_extension("class"), "application/octet-stream");
        assert_eq!(for_extension(""), "application/octet-stream");
    }

    #[test]
    fn extension_matching_is_case_insensitive() {
        assert_eq!(for_extension("KT"), "text/x-kotlin");
        assert_eq!(for_extension("Png"), "image/png");
        assert_eq!(for_extension("JSON"), "application/json");
    }

    #[test]
    fn extension_may_carry_its_leading_dot() {
        assert_eq!(for_extension(".kt"), "text/x-kotlin");
        assert_eq!(for_extension(".PNG"), "image/png");
    }

    #[test]
    fn path_uses_the_extension_of_the_last_segment() {
        assert_eq!(for_path("Main.kt"), "text/x-kotlin");
        assert_eq!(for_path("src/main/java/Main.java"), "text/x-java");
        assert_eq!(
            for_path("app/src/main/AndroidManifest.xml"),
            "application/xml"
        );
        assert_eq!(for_path("README.md"), "text/markdown");
    }

    #[test]
    fn path_accepts_backslashes() {
        assert_eq!(
            for_path("app\\src\\main\\res\\layout\\activity_main.xml"),
            "application/xml"
        );
        assert_eq!(
            for_path("build\\outputs\\app.apk"),
            "application/vnd.android.package-archive"
        );
    }

    #[test]
    fn a_dot_in_a_directory_is_not_an_extension() {
        assert_eq!(for_path("a.b/Main.kt"), "text/x-kotlin");
        assert_eq!(for_path("v1.2\\build.gradle"), "text/x-gradle");
    }

    #[test]
    fn no_extension_is_octet_stream() {
        assert_eq!(for_path("Makefile"), "application/octet-stream");
        assert_eq!(for_path("src/Makefile"), "application/octet-stream");
        assert_eq!(for_path("some/dir/"), "application/octet-stream");
        assert_eq!(for_path(""), "application/octet-stream");
    }

    #[test]
    fn dotfiles_have_no_extension() {
        assert_eq!(for_path(".gitignore"), "application/octet-stream");
        assert_eq!(for_path("dir/.env"), "application/octet-stream");
    }

    #[test]
    fn a_trailing_dot_is_not_an_extension() {
        assert_eq!(for_path("file."), "application/octet-stream");
    }

    #[test]
    fn unknown_path_extension_is_octet_stream() {
        assert_eq!(for_path("classes.dex"), "application/octet-stream");
    }

    #[test]
    fn text_types_are_recognized() {
        assert!(is_text("text/plain"));
        assert!(is_text("text/x-kotlin"));
        assert!(is_text("text/markdown"));
        assert!(is_text("text/html"));
        assert!(is_text("application/json"));
        assert!(is_text("application/xml"));
        assert!(is_text("application/toml"));
    }

    #[test]
    fn structured_suffixes_count_as_text() {
        assert!(is_text("application/vnd.api+json"));
        assert!(is_text("application/atom+xml"));
        // An SVG is XML source, so the editor can open it as text.
        assert!(is_text("image/svg+xml"));
    }

    #[test]
    fn binary_types_are_not_text() {
        assert!(!is_text("image/png"));
        assert!(!is_text("application/zip"));
        assert!(!is_text("application/vnd.android.package-archive"));
        assert!(!is_text("application/java-archive"));
        assert!(!is_text("application/octet-stream"));
        assert!(!is_text(""));
    }

    #[test]
    fn is_text_ignores_case_and_parameters() {
        assert!(is_text("TEXT/PLAIN"));
        assert!(is_text("Application/Json"));
        assert!(is_text("text/plain; charset=utf-8"));
        assert!(!is_text("image/png; charset=binary"));
    }
}
