//! File-type badges for the project tree and editor tabs.
//!
//! The bundled font has no icon glyphs, so each file type is shown as a short
//! text badge plus a human-readable label. Matching is case-insensitive
//! because the IDE targets Windows, where `Main.KT` and `main.kt` are the same
//! kind of file. Everything here is std only and never panics on odd input.

/// A file type marker: the short badge drawn next to the name, and its label.
pub struct Icon {
    pub badge: &'static str,
    pub label: &'static str,
}

/// Extensions the editor opens as images.
///
/// Kept as one list so [`is_image`] and [`for_extension`] can never disagree.
const IMAGE_EXTENSIONS: [&str; 5] = ["png", "jpg", "jpeg", "webp", "svg"];

/// Whether `extension` is an image type the editor can preview.
///
/// The argument is an extension without the dot; case does not matter.
pub fn is_image(extension: &str) -> bool {
    IMAGE_EXTENSIONS
        .iter()
        .any(|known| extension.eq_ignore_ascii_case(known))
}

/// Active icon pack visual style contributed by built-in or plugin icon packs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum IconPackStyle {
    #[default]
    Default,
    MaterialOutline,
    CompactIde,
}

impl IconPackStyle {
    /// Resolve a plugin icon-pack key or style string into a live badge style.
    pub fn from_plugin(key: &str, style: &str) -> Self {
        let k = key.to_ascii_lowercase();
        let s = style.to_ascii_lowercase();
        if k.contains("material") || k.contains("outline") || s == "outline" {
            Self::MaterialOutline
        } else if k.contains("compact") || k.contains("jetbrains") || s == "minimal" {
            Self::CompactIde
        } else {
            Self::Default
        }
    }
}

/// Badge and label for a file extension using a specific [`IconPackStyle`].
pub fn for_extension_with_style(extension: &str, style: IconPackStyle) -> Icon {
    if matches!(style, IconPackStyle::Default) {
        return for_extension(extension);
    }
    if is_image(extension) {
        return Icon {
            badge: match style {
                IconPackStyle::MaterialOutline => "IMG",
                IconPackStyle::CompactIde => "i",
                IconPackStyle::Default => "I",
            },
            label: "Image",
        };
    }
    let ext = extension.to_ascii_lowercase();
    let (badge, label) = match style {
        IconPackStyle::MaterialOutline => match ext.as_str() {
            "kt" | "kts" => ("KT", "Kotlin"),
            "java" => ("JV", "Java"),
            "xml" => ("XML", "XML"),
            "gradle" => ("GRD", "Gradle"),
            "rs" => ("RS", "Rust"),
            "py" | "pyi" => ("PY", "Python"),
            "ts" | "tsx" => ("TS", "TypeScript"),
            "js" | "jsx" | "mjs" | "cjs" => ("JS", "JavaScript"),
            "go" => ("GO", "Go"),
            "c" | "h" => ("C", "C"),
            "cpp" | "cc" | "cxx" | "hpp" => ("C+", "C++"),
            "cs" => ("CS", "C#"),
            "rb" => ("RB", "Ruby"),
            "php" => ("PHP", "PHP"),
            "swift" => ("SW", "Swift"),
            "dart" => ("DT", "Dart"),
            "sql" => ("SQL", "SQL"),
            "html" | "htm" => ("HTM", "HTML"),
            "css" | "scss" => ("CSS", "CSS"),
            "vue" => ("VUE", "Vue"),
            "svelte" => ("SV", "Svelte"),
            "json" => ("{}", "JSON"),
            "md" => ("MD", "Markdown"),
            "properties" => ("CFG", "Properties"),
            "toml" => ("TML", "TOML"),
            "yaml" | "yml" => ("YML", "YAML"),
            "sh" | "bash" => ("SH", "Shell"),
            "ps1" => ("PS", "PowerShell"),
            "proto" => ("PB", "Protobuf"),
            "apk" | "aab" => ("APK", "APK"),
            "so" | "aar" | "jar" => ("BIN", "Binary"),
            "txt" | "log" => ("TXT", "Text"),
            _ => ("DOC", "File"),
        },
        IconPackStyle::CompactIde => match ext.as_str() {
            "kt" | "kts" => ("k", "Kotlin"),
            "java" => ("j", "Java"),
            "xml" => ("x", "XML"),
            "gradle" => ("gr", "Gradle"),
            "rs" => ("r", "Rust"),
            "py" | "pyi" => ("py", "Python"),
            "ts" | "tsx" => ("ts", "TypeScript"),
            "js" | "jsx" | "mjs" | "cjs" => ("js", "JavaScript"),
            "go" => ("go", "Go"),
            "c" | "h" => ("c", "C"),
            "cpp" | "cc" | "cxx" | "hpp" => ("cp", "C++"),
            "cs" => ("cs", "C#"),
            "rb" => ("rb", "Ruby"),
            "php" => ("ph", "PHP"),
            "swift" => ("sw", "Swift"),
            "dart" => ("dt", "Dart"),
            "sql" => ("sq", "SQL"),
            "html" | "htm" => ("h", "HTML"),
            "css" | "scss" => ("cs", "CSS"),
            "vue" => ("v", "Vue"),
            "svelte" => ("sv", "Svelte"),
            "json" => ("{}", "JSON"),
            "md" => ("m", "Markdown"),
            "properties" => ("p", "Properties"),
            "toml" => ("tm", "TOML"),
            "yaml" | "yml" => ("y", "YAML"),
            "sh" | "bash" => ("sh", "Shell"),
            "ps1" => ("ps", "PowerShell"),
            "proto" => ("pb", "Protobuf"),
            "apk" | "aab" => ("a", "APK"),
            "so" | "aar" | "jar" => ("b", "Binary"),
            "txt" | "log" => ("t", "Text"),
            _ => ("f", "File"),
        },
        IconPackStyle::Default => unreachable!(),
    };
    Icon { badge, label }
}

/// Badge and label for a path using a specific [`IconPackStyle`].
pub fn for_path_with_style(path: &str, style: IconPackStyle) -> Icon {
    match last_extension(path) {
        Some(extension) => for_extension_with_style(extension, style),
        None => Icon {
            badge: match style {
                IconPackStyle::MaterialOutline => "DOC",
                IconPackStyle::CompactIde => "f",
                IconPackStyle::Default => "F",
            },
            label: "File",
        },
    }
}

/// Badge and label for a file extension (without the leading dot).
///
/// Unknown extensions fall back to the generic file icon. Images are checked
/// first so their mapping lives only in [`IMAGE_EXTENSIONS`].
pub fn for_extension(extension: &str) -> Icon {
    if is_image(extension) {
        return Icon {
            badge: "I",
            label: "Image",
        };
    }
    // Normalize once, then every arm can be a plain lowercase literal.
    let (badge, label) = match extension.to_ascii_lowercase().as_str() {
        "kt" | "kts" => ("K", "Kotlin"),
        "java" => ("J", "Java"),
        "xml" => ("X", "XML"),
        "gradle" => ("G", "Gradle"),
        "json" => ("{}", "JSON"),
        "md" => ("M", "Markdown"),
        "properties" => ("P", "Properties"),
        "toml" => ("T", "TOML"),
        "yaml" | "yml" => ("Y", "YAML"),
        "apk" | "aab" => ("A", "APK"),
        "so" | "aar" | "jar" => ("B", "Binary"),
        "txt" | "log" => ("T", "Text"),
        _ => ("F", "File"),
    };
    Icon { badge, label }
}

/// Badge and label for a path, based on the extension of its last segment.
///
/// Both `/` and `\` are treated as separators because paths are pasted in
/// from Explorer, shells and build logs alike.
pub fn for_path(path: &str) -> Icon {
    match last_extension(path) {
        Some(extension) => for_extension(extension),
        None => Icon {
            badge: "F",
            label: "File",
        },
    }
}

/// Extension of the last path segment, or `None` when the name has none.
///
/// A leading dot marks a hidden file (`.gitignore`), not an extension, and a
/// trailing dot is ignored rather than yielding an empty extension.
fn last_extension(path: &str) -> Option<&str> {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let dot = name.rfind('.')?;
    if dot == 0 || dot + 1 == name.len() {
        return None;
    }
    Some(&name[dot + 1..])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn icon(path: &str) -> (&'static str, &'static str) {
        let icon = for_path(path);
        (icon.badge, icon.label)
    }

    #[test]
    fn maps_each_known_extension() {
        let cases = [
            ("kt", "K", "Kotlin"),
            ("kts", "K", "Kotlin"),
            ("java", "J", "Java"),
            ("xml", "X", "XML"),
            ("gradle", "G", "Gradle"),
            ("json", "{}", "JSON"),
            ("md", "M", "Markdown"),
            ("properties", "P", "Properties"),
            ("toml", "T", "TOML"),
            ("yaml", "Y", "YAML"),
            ("yml", "Y", "YAML"),
            ("apk", "A", "APK"),
            ("aab", "A", "APK"),
            ("png", "I", "Image"),
            ("jpg", "I", "Image"),
            ("jpeg", "I", "Image"),
            ("webp", "I", "Image"),
            ("svg", "I", "Image"),
            ("so", "B", "Binary"),
            ("aar", "B", "Binary"),
            ("jar", "B", "Binary"),
            ("txt", "T", "Text"),
            ("log", "T", "Text"),
            ("unknown", "F", "File"),
            ("", "F", "File"),
        ];
        for (extension, badge, label) in cases {
            let icon = for_extension(extension);
            assert_eq!(
                (icon.badge, icon.label),
                (badge, label),
                "extension {extension}"
            );
        }
    }

    #[test]
    fn extension_match_is_case_insensitive() {
        assert_eq!(for_extension("KT").label, "Kotlin");
        assert_eq!(for_extension("Json").badge, "{}");
        assert_eq!(for_extension("PNG").label, "Image");
        assert_eq!(for_extension("YML").label, "YAML");
    }

    #[test]
    fn names_without_extension_are_files() {
        assert_eq!(icon("Makefile"), ("F", "File"));
        assert_eq!(icon("README"), ("F", "File"));
        assert_eq!(icon("notes."), ("F", "File"));
    }

    #[test]
    fn dotfiles_have_no_extension() {
        assert_eq!(icon(".gitignore"), ("F", "File"));
        assert_eq!(icon("C:\\repo\\.env"), ("F", "File"));
        // A later dot still counts: hidden Kotlin file.
        assert_eq!(icon(".hidden.kt"), ("K", "Kotlin"));
    }

    #[test]
    fn uses_only_the_last_segment() {
        assert_eq!(
            icon("app/src/main/java/com/example/Main.kt"),
            ("K", "Kotlin")
        );
        assert_eq!(
            icon("C:\\Users\\me\\res\\layout\\activity_main.xml"),
            ("X", "XML")
        );
        // Dots in directories must not leak into the extension.
        assert_eq!(icon("v1.2.3/build.gradle"), ("G", "Gradle"));
    }

    #[test]
    fn detects_images_case_insensitively() {
        for extension in ["png", "jpg", "jpeg", "webp", "svg", "PNG", "Jpeg"] {
            assert!(is_image(extension), "extension {extension}");
        }
        for extension in ["kt", "json", "", "gif"] {
            assert!(!is_image(extension), "extension {extension}");
        }
    }

    #[test]
    fn icon_pack_styles_produce_distinct_live_badges() {
        assert_eq!(
            for_path_with_style("src/Main.kt", IconPackStyle::Default).badge,
            "K"
        );
        assert_eq!(
            for_path_with_style("src/Main.kt", IconPackStyle::MaterialOutline).badge,
            "KT"
        );
        assert_eq!(
            for_path_with_style("src/Main.kt", IconPackStyle::CompactIde).badge,
            "k"
        );
        assert_eq!(
            for_path_with_style("src/lib.rs", IconPackStyle::MaterialOutline).badge,
            "RS"
        );
        assert_eq!(
            IconPackStyle::from_plugin("midnight_outline", "outline"),
            IconPackStyle::MaterialOutline
        );
        assert_eq!(
            IconPackStyle::from_plugin("jetbrains_compact", "minimal"),
            IconPackStyle::CompactIde
        );
    }
}
