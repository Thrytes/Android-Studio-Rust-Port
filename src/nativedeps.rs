//! Native dependency configuration.
//!
//! Links an imported or Prefab dependency and resolves its headers for
//! editing. A Prefab package is described by `prefab.json`, of which only the
//! name, version, header paths and library paths matter here; CMake projects
//! instead name imported targets through `find_package` and
//! `target_link_libraries`. Include directories are derived from the AGP
//! Prefab intermediate layout so an editor can index the package headers.

/// One Prefab dependency descriptor.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PrefabPackage {
    pub name: String,
    pub version: String,
    pub headers: Vec<String>,
    pub libs: Vec<String>,
}

/// Text after `"key":`, trimmed, when the key appears in `text`.
fn value_after_key<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("\"{}\"", key);
    let start = text.find(&needle)? + needle.len();
    let rest = text[start..].trim_start();
    Some(rest.strip_prefix(':')?.trim_start())
}

/// Read one JSON string at the start of `text`, returning it and the rest.
fn string_at(text: &str) -> Option<(String, &str)> {
    let mut characters = text.char_indices();
    let (_, first) = characters.next()?;
    if first != '"' {
        return None;
    }

    let mut value = String::new();
    let mut escaped = false;
    for (offset, character) in characters {
        if escaped {
            match character {
                '"' | '\\' => value.push(character),
                // Unknown escapes stay as written: this is a scanner for a
                // known subset, not a JSON validator.
                other => {
                    value.push('\\');
                    value.push(other);
                }
            }
            escaped = false;
        } else {
            match character {
                '\\' => escaped = true,
                '"' => return Some((value, &text[offset + 1..])),
                other => value.push(other),
            }
        }
    }
    None
}

/// Read a JSON array of strings at the start of `text`; other values are [].
fn array_at(text: &str) -> Vec<String> {
    let mut rest = match text.trim_start().strip_prefix('[') {
        Some(rest) => rest,
        None => return Vec::new(),
    };
    let mut values = Vec::new();

    loop {
        rest = rest.trim_start();
        if rest.starts_with(']') {
            break;
        }
        if let Some(after_comma) = rest.strip_prefix(',') {
            rest = after_comma;
            continue;
        }
        match string_at(rest) {
            Some((value, after)) => {
                values.push(value);
                rest = after;
            }
            // A malformed element ends the array instead of looping forever.
            None => break,
        }
    }
    values
}

/// Parse the `prefab.json` subset that describes one package.
///
/// Missing keys yield empty fields so a partially written descriptor can
/// still be shown in the dependency editor.
pub fn parse_prefab_json(text: &str) -> PrefabPackage {
    let name = value_after_key(text, "name")
        .and_then(string_at)
        .map(|(value, _)| value)
        .unwrap_or_default();
    let version = value_after_key(text, "version")
        .and_then(string_at)
        .map(|(value, _)| value)
        .unwrap_or_default();
    let headers = value_after_key(text, "headers")
        .map(array_at)
        .unwrap_or_default()
        .into_iter()
        .filter(|header| header.ends_with(".h") || header.ends_with(".hpp"))
        .collect();
    // Prefab uses "library"; "libs" is accepted for hand-written descriptors.
    let libs = value_after_key(text, "library")
        .or_else(|| value_after_key(text, "libs"))
        .map(array_at)
        .unwrap_or_default()
        .into_iter()
        .filter(|lib| lib.ends_with(".so") || lib.ends_with(".a"))
        .collect();

    PrefabPackage {
        name,
        version,
        headers,
        libs,
    }
}

/// Arguments of every `command(...)` call, in source order.
fn command_calls<'a>(text: &'a str, command: &str) -> Vec<Vec<&'a str>> {
    let needle = format!("{}(", command);
    let mut calls = Vec::new();
    let mut rest = text;

    while let Some(position) = rest.find(&needle) {
        let after = &rest[position + needle.len()..];
        // CMake calls in build files are single-line enough for a scanner;
        // an unterminated call consumes the remainder once.
        let end = after.find(')').unwrap_or(after.len());
        let arguments = after[..end]
            .split_whitespace()
            .map(|argument| argument.trim_matches(|c| c == '"' || c == '\''))
            .filter(|argument| !argument.is_empty())
            .collect();
        calls.push(arguments);
        rest = &after[end..];
    }
    calls
}

/// Imported CMake target names, deduped and sorted.
///
/// `find_package(foo ...)` imports `foo::foo` by convention, and
/// `target_link_libraries(app foo::bar)` links an already imported target.
pub fn parse_cmake_import(text: &str) -> Vec<String> {
    let mut targets = Vec::new();

    for arguments in command_calls(text, "find_package") {
        if let Some(package) = arguments.first() {
            targets.push(format!("{}::{}", package, package));
        }
    }
    for arguments in command_calls(text, "target_link_libraries") {
        // The first argument is the consuming target; only namespaced
        // entries are imported targets, and keywords like PRIVATE are not.
        for argument in arguments.iter().skip(1) {
            if argument.contains("::") {
                targets.push((*argument).to_string());
            }
        }
    }

    targets.sort();
    targets.dedup();
    targets
}

/// First path component of `path` when it is a directory.
fn top_dir(path: &str) -> Option<&str> {
    let mut parts = path
        .split(|c: char| c == '/' || c == '\\')
        .filter(|part| !part.is_empty());
    match (parts.next(), parts.next()) {
        (Some(directory), Some(_)) => Some(directory),
        _ => None,
    }
}

/// Final path component of `path`.
fn file_name(path: &str) -> &str {
    path.rsplit(|c: char| c == '/' || c == '\\')
        .next()
        .unwrap_or(path)
}

/// Include directories an editor should index for `package`.
///
/// AGP unpacks a Prefab package under
/// `<module>/build/intermediates/prefab_package/<abi>/<name>/modules/<name>/include`;
/// each header contributes its top directory below that include root.
pub fn header_dirs(package: &PrefabPackage, module: &str, abi: &str) -> Vec<String> {
    let include = format!(
        "{}/build/intermediates/prefab_package/{}/{}/modules/{}/include",
        module, abi, package.name, package.name
    );
    let mut directories: Vec<String> = package
        .headers
        .iter()
        .map(|header| match top_dir(header) {
            Some(directory) => format!("{}/{}", include, directory),
            None => include.clone(),
        })
        .collect();
    directories.sort();
    directories.dedup();
    directories
}

/// Name of the package providing `header`, matched on its file name.
pub fn resolve_header<'a>(packages: &'a [PrefabPackage], header: &str) -> Option<&'a str> {
    let wanted = file_name(header);
    packages
        .iter()
        .find(|package| {
            package
                .headers
                .iter()
                .any(|known| file_name(known) == wanted)
        })
        .map(|package| package.name.as_str())
}

/// One-line count of packages, headers and libraries.
pub fn summary(packages: &[PrefabPackage]) -> String {
    let headers: usize = packages.iter().map(|package| package.headers.len()).sum();
    let libs: usize = packages.iter().map(|package| package.libs.len()).sum();
    format!(
        "{} package(s), {} header(s), {} lib(s)",
        packages.len(),
        headers,
        libs
    )
}

/// Include directories and linker names for one Prefab package.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LinkConfig {
    pub includes: Vec<String>,
    pub libraries: Vec<String>,
}

/// Resolve a package's headers for editing and its libraries for linking.
///
/// Library entries are reduced to the `-l` name: the ABI directory and file
/// suffix are dropped and a leading `lib` is removed (`arm64-v8a/libmylib.so`
/// -> `mylib`), then duplicates collapse.
pub fn link_config(package: &PrefabPackage, module: &str, abi: &str) -> LinkConfig {
    let includes = header_dirs(package, module, abi);
    let mut libraries: Vec<String> = package
        .libs
        .iter()
        .filter_map(|lib| {
            let name = file_name(lib);
            let stem = name.rsplit_once('.').map(|(stem, _)| stem)?;
            let stem = stem.strip_prefix("lib").unwrap_or(stem);
            if stem.is_empty() {
                None
            } else {
                Some(stem.to_string())
            }
        })
        .collect();
    libraries.sort();
    libraries.dedup();
    LinkConfig {
        includes,
        libraries,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn package(name: &str, headers: &[&str], libs: &[&str]) -> PrefabPackage {
        PrefabPackage {
            name: name.to_string(),
            version: "1.0.0".to_string(),
            headers: headers.iter().map(|header| header.to_string()).collect(),
            libs: libs.iter().map(|lib| lib.to_string()).collect(),
        }
    }

    const PREFAB: &str = r#"{
        "name": "mylib",
        "version": "1.2.3",
        "headers": ["mylib.h", "detail/impl.hpp", "notes.txt"],
        "library": ["arm64-v8a/libmylib.so", "arm64-v8a/libmylib.a", "README.md"]
    }"#;

    const CMAKE: &str = r#"
        find_package(foo REQUIRED CONFIG)
        find_package(bar 1.0 CONFIG)
        target_link_libraries(app foo::bar PRIVATE baz::qux)
        target_link_libraries(app foo::bar)
    "#;

    #[test]
    fn parses_prefab_name_version_and_headers() {
        let parsed = parse_prefab_json(PREFAB);
        assert_eq!(parsed.name, "mylib");
        assert_eq!(parsed.version, "1.2.3");
        assert_eq!(parsed.headers, vec!["mylib.h", "detail/impl.hpp"]);
        assert_eq!(
            parsed.libs,
            vec!["arm64-v8a/libmylib.so", "arm64-v8a/libmylib.a"]
        );
    }

    #[test]
    fn parses_cmake_find_and_link() {
        assert_eq!(
            parse_cmake_import(CMAKE),
            vec!["bar::bar", "baz::qux", "foo::bar", "foo::foo"]
        );
    }

    #[test]
    fn header_dirs_dedupe() {
        let package = package(
            "mylib",
            &["mylib.h", "detail/a.h", "detail/b.hpp"],
            &[],
        );
        let directories = header_dirs(&package, "app", "arm64-v8a");
        let include =
            "app/build/intermediates/prefab_package/arm64-v8a/mylib/modules/mylib/include";
        assert_eq!(
            directories,
            vec![include.to_string(), format!("{}/detail", include)]
        );
    }

    #[test]
    fn resolves_header_by_file_name() {
        let packages = vec![
            package("alpha", &["alpha.h"], &[]),
            package("beta", &["beta/beta.h"], &[]),
        ];
        assert_eq!(resolve_header(&packages, "beta.h"), Some("beta"));
        assert_eq!(resolve_header(&packages, "some/dir/beta.h"), Some("beta"));
        assert_eq!(resolve_header(&packages, "missing.h"), None);
    }

    #[test]
    fn summarizes_packages() {
        let packages = vec![
            package("alpha", &["a.h", "b.h"], &["liba.so"]),
            package("beta", &["c.h", "d.hpp"], &["libb.a", "libb.so"]),
        ];
        assert_eq!(summary(&packages), "2 package(s), 4 header(s), 3 lib(s)");
    }

    #[test]
    fn empty_inputs_are_harmless() {
        let parsed = parse_prefab_json("");
        assert_eq!(parsed, PrefabPackage::default());
        assert!(parse_cmake_import("").is_empty());
        assert!(header_dirs(&parsed, "app", "x86").is_empty());
        assert_eq!(resolve_header(&[], "a.h"), None);
        assert_eq!(summary(&[]), "0 package(s), 0 header(s), 0 lib(s)");
    }

    #[test]
    fn link_config_resolves_headers_and_linker_names() {
        let package = package(
            "mylib",
            &["mylib.h", "detail/a.h"],
            &["arm64-v8a/libmylib.so", "arm64-v8a/libmylib.a", "libextra.so"],
        );
        let config = link_config(&package, "app", "arm64-v8a");
        let include =
            "app/build/intermediates/prefab_package/arm64-v8a/mylib/modules/mylib/include";
        assert_eq!(
            config.includes,
            vec![include.to_string(), format!("{}/detail", include)]
        );
        assert_eq!(config.libraries, vec!["extra", "mylib"]);
        assert_eq!(link_config(&PrefabPackage::default(), "", ""), LinkConfig::default());
    }
}
