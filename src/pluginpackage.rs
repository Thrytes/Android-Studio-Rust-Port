//! Installable `.rstudio-plugin` package format.
//!
//! A `.rstudio-plugin` file is a deterministic, self-contained archive with no
//! external crate dependencies:
//!
//! ```text
//! RSTPLG01\n
//! <json-header-byte-length>\n
//! <canonical JSON header>
//! <raw file payload bytes concatenated in sorted relative path order>
//! ```
//!
//! Every file and the concatenated payload are protected by SHA-256 digests
//! (computed via [`crate::artifactchecksum::sha256_hex`]). Extraction rejects
//! absolute paths, `..` traversal, duplicate entries, missing `plugin.toml`,
//! invalid manifests, and mismatched checksums.

use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

use serde_json::{json, Value};

use crate::artifactchecksum::sha256_hex;
use crate::plugininstall;
use crate::pluginlifecycle::HOST_PLUGIN_API;
use crate::pluginmanifest::{self, Manifest};

/// File extension used for packaged Rust Studio plugins.
pub const PACKAGE_EXT: &str = "rstudio-plugin";

/// Magic header line identifying the `.rstudio-plugin` v1 binary framing.
pub const PACKAGE_MAGIC: &str = "RSTPLG01\n";

/// Current package format schema version.
pub const PACKAGE_SCHEMA: u32 = 1;

/// Default maximum package payload size (64 MiB).
const MAX_PAYLOAD_BYTES: u64 = 64 * 1024 * 1024;

/// One file entry stored inside a `.rstudio-plugin` package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageFile {
    /// Forward-slash relative path inside the plugin directory.
    pub path: String,
    /// Exact byte length in the payload section.
    pub size: u64,
    /// Lowercase hex SHA-256 digest of this file's bytes.
    pub sha256: String,
}

/// JSON metadata header embedded at the front of every `.rstudio-plugin` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageHeader {
    pub schema: u32,
    pub id: String,
    pub name: String,
    pub version: String,
    pub api: u32,
    pub description: String,
    pub author: String,
    pub license: String,
    pub category: String,
    pub capabilities: Vec<String>,
    pub platforms: Vec<String>,
    pub payload_sha256: String,
    pub files: Vec<PackageFile>,
}

/// Result of inspecting a `.rstudio-plugin` archive before installation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InspectedPackage {
    pub header: PackageHeader,
    pub manifest: Manifest,
}

/// Check that a manifest is compatible with `host_api` and has required install
/// fields (`id`, `version`, `api`).
pub fn check_compatibility(manifest: &Manifest, host_api: u32) -> Result<(), String> {
    if manifest.id.trim().is_empty() {
        return Err("plugin manifest is missing a non-empty `id`".to_string());
    }
    plugininstall::check_id(&manifest.id)?;
    if manifest.version.trim().is_empty() {
        return Err(format!(
            "plugin '{}' is missing a non-empty `version`",
            manifest.id
        ));
    }
    if !pluginmanifest::compatible(manifest, host_api) {
        return Err(format!(
            "plugin '{}' targets API {} (incompatible with host API {})",
            manifest.id, manifest.api, host_api
        ));
    }
    Ok(())
}

/// Pack a plugin directory into a `.rstudio-plugin` file.
///
/// Validates `source_dir/plugin.toml` before writing and skips transient files
/// such as `disabled` markers and `.git` directories.
pub fn pack(source_dir: &Path, output_file: &Path) -> Result<PackageHeader, String> {
    let manifest_path = source_dir.join("plugin.toml");
    let manifest_text = fs::read_to_string(&manifest_path)
        .map_err(|error| format!("cannot read {}: {error}", manifest_path.display()))?;
    let manifest = pluginmanifest::parse(&manifest_text)
        .map_err(|error| format!("invalid manifest in {}: {error}", manifest_path.display()))?;
    check_compatibility(&manifest, HOST_PLUGIN_API.max(manifest.api))?;
    if manifest.version.trim().is_empty() {
        return Err(format!(
            "plugin '{}' must declare a version before packaging",
            manifest.id
        ));
    }

    let mut rel_files = Vec::new();
    collect_files(source_dir, source_dir, &mut rel_files)?;
    rel_files.sort();
    if !rel_files.iter().any(|p| p == "plugin.toml") {
        return Err("plugin directory is missing plugin.toml".to_string());
    }

    let mut files = Vec::with_capacity(rel_files.len());
    let mut payload = Vec::new();
    for rel in rel_files {
        let full = source_dir.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
        let bytes = fs::read(&full)
            .map_err(|error| format!("cannot read {}: {error}", full.display()))?;
        let digest = sha256_hex(&bytes);
        files.push(PackageFile {
            path: rel,
            size: bytes.len() as u64,
            sha256: digest,
        });
        payload.extend_from_slice(&bytes);
    }

    if payload.len() as u64 > MAX_PAYLOAD_BYTES {
        return Err(format!(
            "plugin payload ({} bytes) exceeds maximum ({MAX_PAYLOAD_BYTES} bytes)",
            payload.len()
        ));
    }

    let payload_sha256 = sha256_hex(&payload);
    let header = PackageHeader {
        schema: PACKAGE_SCHEMA,
        id: manifest.id,
        name: manifest.name,
        version: manifest.version,
        api: manifest.api,
        description: manifest.description,
        author: manifest.author,
        license: manifest.license,
        category: manifest.category,
        capabilities: manifest.capabilities,
        platforms: manifest.platforms,
        payload_sha256,
        files,
    };

    let header_json = serialize_header(&header);
    let mut out = Vec::with_capacity(PACKAGE_MAGIC.len() + 24 + header_json.len() + payload.len());
    out.extend_from_slice(PACKAGE_MAGIC.as_bytes());
    out.extend_from_slice(format!("{}\n", header_json.len()).as_bytes());
    out.extend_from_slice(header_json.as_bytes());
    out.extend_from_slice(&payload);

    if let Some(parent) = output_file.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|error| {
                format!("cannot create {}: {error}", parent.display())
            })?;
        }
    }
    fs::write(output_file, out)
        .map_err(|error| format!("cannot write {}: {error}", output_file.display()))?;
    Ok(header)
}

/// Read, validate checksums, and parse the manifest inside a `.rstudio-plugin`
/// file without writing anything to disk.
pub fn inspect(package_path: &Path) -> Result<InspectedPackage, String> {
    let raw = fs::read(package_path)
        .map_err(|error| format!("cannot read package {}: {error}", package_path.display()))?;
    let (header, payload) = decode_package(&raw)?;
    let manifest_bytes = find_file_bytes(&header, payload, "plugin.toml")
        .ok_or_else(|| "package is missing plugin.toml".to_string())?;
    let manifest_text = std::str::from_utf8(manifest_bytes)
        .map_err(|_| "plugin.toml inside package is not valid UTF-8".to_string())?;
    let manifest = pluginmanifest::parse(manifest_text)
        .map_err(|error| format!("invalid plugin.toml inside package: {error}"))?;
    if manifest.id != header.id {
        return Err(format!(
            "package id '{}' does not match manifest id '{}'",
            header.id, manifest.id
        ));
    }
    if manifest.version != header.version {
        return Err(format!(
            "package version '{}' does not match manifest version '{}'",
            header.version, manifest.version
        ));
    }
    Ok(InspectedPackage { header, manifest })
}

/// Verify checksums and unpack a `.rstudio-plugin` file into `dest_dir`.
pub fn unpack(package_path: &Path, dest_dir: &Path) -> Result<Manifest, String> {
    let raw = fs::read(package_path)
        .map_err(|error| format!("cannot read package {}: {error}", package_path.display()))?;
    let (header, payload) = decode_package(&raw)?;
    let manifest_bytes = find_file_bytes(&header, payload, "plugin.toml")
        .ok_or_else(|| "package is missing plugin.toml".to_string())?;
    let manifest_text = std::str::from_utf8(manifest_bytes)
        .map_err(|_| "plugin.toml inside package is not valid UTF-8".to_string())?;
    let manifest = pluginmanifest::parse(manifest_text)
        .map_err(|error| format!("invalid plugin.toml inside package: {error}"))?;
    plugininstall::check_id(&manifest.id)?;

    fs::create_dir_all(dest_dir)
        .map_err(|error| format!("cannot create {}: {error}", dest_dir.display()))?;
    let mut offset = 0usize;
    for entry in &header.files {
        let len = entry.size as usize;
        let bytes = &payload[offset..offset + len];
        offset += len;
        let target = safe_join(dest_dir, &entry.path)?;
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|error| {
                format!("cannot create {}: {error}", parent.display())
            })?;
        }
        fs::write(&target, bytes)
            .map_err(|error| format!("cannot write {}: {error}", target.display()))?;
    }
    Ok(manifest)
}

/// Install or update a plugin from a `.rstudio-plugin` package file into
/// `plugins_dir`. Validates compatibility against `host_api` and preserves a
/// `disabled` marker across updates.
pub fn install_package_with_api(
    plugins_dir: &Path,
    package_path: &Path,
    host_api: u32,
) -> Result<String, String> {
    let inspected = inspect(package_path)?;
    check_compatibility(&inspected.manifest, host_api)?;

    let target = plugins_dir.join(&inspected.manifest.id);
    let replacing = target.exists();
    if replacing {
        let existing_version = fs::read_to_string(target.join("plugin.toml"))
            .ok()
            .and_then(|t| pluginmanifest::parse(&t).ok())
            .map(|m| m.version)
            .unwrap_or_default();
        if plugininstall::version_cmp(&inspected.manifest.version, &existing_version)
            != Ordering::Greater
        {
            return Err(format!(
                "plugin '{}' {} is already installed, package has {}",
                inspected.manifest.id, existing_version, inspected.manifest.version
            ));
        }
    }

    let staging = std::env::temp_dir().join(format!(
        "rstudio-pkg-stage-{}-{}",
        inspected.manifest.id,
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&staging);
    unpack(package_path, &staging)?;
    let install_result = plugininstall::install_from(plugins_dir, &staging);
    let _ = fs::remove_dir_all(&staging);
    let id = install_result?;
    if replacing {
        Ok(format!(
            "updated plugin '{id}' to v{} from {}",
            inspected.manifest.version,
            package_path.display()
        ))
    } else {
        Ok(format!(
            "installed plugin '{id}' v{} from {}",
            inspected.manifest.version,
            package_path.display()
        ))
    }
}

/// Install a `.rstudio-plugin` package using the current host plugin API.
pub fn install_package(plugins_dir: &Path, package_path: &Path) -> Result<String, String> {
    install_package_with_api(plugins_dir, package_path, HOST_PLUGIN_API)
}

/// Update an already-installed plugin from a newer `.rstudio-plugin` package.
pub fn update_from_package(
    plugins_dir: &Path,
    package_path: &Path,
    host_api: u32,
) -> Result<String, String> {
    let inspected = inspect(package_path)?;
    check_compatibility(&inspected.manifest, host_api)?;
    let installed = plugininstall::list(plugins_dir);
    if !installed.iter().any(|item| item.id == inspected.manifest.id) {
        return Err(format!(
            "plugin '{}' is not installed; install it first",
            inspected.manifest.id
        ));
    }
    install_package_with_api(plugins_dir, package_path, host_api)
}

fn collect_files(root: &Path, dir: &Path, out: &mut Vec<String>) -> Result<(), String> {
    let entries =
        fs::read_dir(dir).map_err(|error| format!("cannot read {}: {error}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("cannot read {}: {error}", dir.display()))?;
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str == "disabled" || name_str == ".git" || name_str == "target" {
            continue;
        }
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)
            .map_err(|error| format!("cannot stat {}: {error}", path.display()))?;
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            collect_files(root, &path, out)?;
        } else if meta.is_file() {
            let rel = path
                .strip_prefix(root)
                .map_err(|_| format!("path escaped root: {}", path.display()))?;
            let rel_str = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().to_string())
                .collect::<Vec<_>>()
                .join("/");
            out.push(rel_str);
        }
    }
    Ok(())
}

fn serialize_header(header: &PackageHeader) -> String {
    let files: Vec<Value> = header
        .files
        .iter()
        .map(|f| {
            json!({
                "path": f.path,
                "size": f.size,
                "sha256": f.sha256,
            })
        })
        .collect();
    json!({
        "schema": header.schema,
        "id": header.id,
        "name": header.name,
        "version": header.version,
        "api": header.api,
        "description": header.description,
        "author": header.author,
        "license": header.license,
        "category": header.category,
        "capabilities": header.capabilities,
        "platforms": header.platforms,
        "payload_sha256": header.payload_sha256,
        "files": files,
    })
    .to_string()
}

fn decode_package(raw: &[u8]) -> Result<(PackageHeader, &[u8]), String> {
    let magic = PACKAGE_MAGIC.as_bytes();
    if !raw.starts_with(magic) {
        return Err("not a valid .rstudio-plugin package (bad magic header)".to_string());
    }
    let after_magic = &raw[magic.len()..];
    let nl = after_magic
        .iter()
        .position(|&b| b == b'\n')
        .ok_or_else(|| "corrupt .rstudio-plugin package (missing header length)".to_string())?;
    let len_str = std::str::from_utf8(&after_magic[..nl])
        .map_err(|_| "corrupt .rstudio-plugin package (invalid header length)".to_string())?;
    let header_len: usize = len_str
        .parse()
        .map_err(|_| "corrupt .rstudio-plugin package (non-numeric header length)".to_string())?;
    let header_start = nl + 1;
    let header_end = header_start
        .checked_add(header_len)
        .filter(|&end| end <= after_magic.len())
        .ok_or_else(|| "corrupt .rstudio-plugin package (truncated header)".to_string())?;
    let header_str = std::str::from_utf8(&after_magic[header_start..header_end])
        .map_err(|_| "corrupt .rstudio-plugin package (header is not UTF-8)".to_string())?;
    let payload = &after_magic[header_end..];
    if payload.len() as u64 > MAX_PAYLOAD_BYTES {
        return Err("package payload exceeds maximum allowed size".to_string());
    }

    let value: Value = serde_json::from_str(header_str)
        .map_err(|error| format!("invalid package header JSON: {error}"))?;
    let schema = value
        .get("schema")
        .and_then(Value::as_u64)
        .ok_or_else(|| "package header missing `schema`".to_string())? as u32;
    if schema != PACKAGE_SCHEMA {
        return Err(format!("unsupported package schema {schema} (expected {PACKAGE_SCHEMA})"));
    }
    let str_field = |k: &str| {
        value
            .get(k)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let arr_field = |k: &str| {
        value
            .get(k)
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    };
    let id = str_field("id");
    let version = str_field("version");
    let api = value.get("api").and_then(Value::as_u64).unwrap_or(0) as u32;
    let payload_sha256 = str_field("payload_sha256");
    plugininstall::check_id(&id)?;

    let files_val = value
        .get("files")
        .and_then(Value::as_array)
        .ok_or_else(|| "package header missing `files` array".to_string())?;
    let mut seen = BTreeSet::new();
    let mut files = Vec::with_capacity(files_val.len());
    let mut expected_total = 0u64;
    for item in files_val {
        let path = item
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| "package file entry missing `path`".to_string())?
            .to_string();
        validate_relative_path(&path)?;
        if !seen.insert(path.clone()) {
            return Err(format!("duplicate path '{path}' in package"));
        }
        let size = item
            .get("size")
            .and_then(Value::as_u64)
            .ok_or_else(|| format!("package file '{path}' missing `size`"))?;
        let sha256 = item
            .get("sha256")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("package file '{path}' missing `sha256`"))?
            .to_string();
        expected_total = expected_total
            .checked_add(size)
            .ok_or_else(|| "package size overflow".to_string())?;
        files.push(PackageFile { path, size, sha256 });
    }
    if expected_total != payload.len() as u64 {
        return Err(format!(
            "package payload length mismatch (header expects {expected_total} bytes, got {})",
            payload.len()
        ));
    }
    let actual_payload_sha = sha256_hex(payload);
    if actual_payload_sha != payload_sha256 {
        return Err(format!(
            "package payload checksum mismatch (expected {payload_sha256}, got {actual_payload_sha})"
        ));
    }
    let mut offset = 0usize;
    for file in &files {
        let len = file.size as usize;
        let bytes = &payload[offset..offset + len];
        let digest = sha256_hex(bytes);
        if digest != file.sha256 {
            return Err(format!(
                "checksum mismatch for '{}' (expected {}, got {digest})",
                file.path, file.sha256
            ));
        }
        offset += len;
    }

    Ok((
        PackageHeader {
            schema,
            id,
            name: str_field("name"),
            version,
            api,
            description: str_field("description"),
            author: str_field("author"),
            license: str_field("license"),
            category: str_field("category"),
            capabilities: arr_field("capabilities"),
            platforms: arr_field("platforms"),
            payload_sha256,
            files,
        },
        payload,
    ))
}

fn find_file_bytes<'a>(header: &PackageHeader, payload: &'a [u8], name: &str) -> Option<&'a [u8]> {
    let mut offset = 0usize;
    for file in &header.files {
        let len = file.size as usize;
        if file.path == name {
            return Some(&payload[offset..offset + len]);
        }
        offset += len;
    }
    None
}

fn validate_relative_path(path: &str) -> Result<(), String> {
    if path.is_empty() || path.contains('\\') || path.starts_with('/') {
        return Err(format!("unsafe path '{path}' in package"));
    }
    let parsed = Path::new(path);
    for component in parsed.components() {
        match component {
            Component::Normal(_) => {}
            _ => return Err(format!("unsafe path component in '{path}'")),
        }
    }
    Ok(())
}

fn safe_join(base: &Path, relative: &str) -> Result<PathBuf, String> {
    validate_relative_path(relative)?;
    let mut out = base.to_path_buf();
    for part in relative.split('/') {
        out.push(part);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};

    struct Scratch(PathBuf);
    impl Scratch {
        fn new(name: &str) -> Self {
            static N: AtomicUsize = AtomicUsize::new(0);
            let p = std::env::temp_dir().join(format!(
                "rstudio-pluginpkg-{}-{}-{name}",
                std::process::id(),
                N.fetch_add(1, AtomicOrdering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn write_sample(dir: &Path, id: &str, version: &str, api: u32) {
        fs::create_dir_all(dir.join("assets")).unwrap();
        fs::write(
            dir.join("plugin.toml"),
            format!(
                "id = \"{id}\"\nname = \"Sample\"\nversion = \"{version}\"\napi = {api}\ndescription = \"Sample plugin\"\nauthor = \"Test\"\nlicense = \"MIT\"\ncapabilities = [\"project-read\"]\n[contributes.commands.hello]\nlabel = \"Hello\"\ncommand = \"echo hi\"\n"
            ),
        )
        .unwrap();
        fs::write(dir.join("assets").join("README.txt"), "hello asset").unwrap();
    }

    #[test]
    fn pack_inspect_install_update_and_uninstall_round_trip() {
        let scratch = Scratch::new("roundtrip");
        let src_v1 = scratch.0.join("src-v1");
        let src_v2 = scratch.0.join("src-v2");
        write_sample(&src_v1, "sample-pkg", "1.0.0", 305);
        write_sample(&src_v2, "sample-pkg", "1.2.0", 305);

        let pkg_v1 = scratch.0.join("sample-pkg-1.0.0.rstudio-plugin");
        let pkg_v2 = scratch.0.join("sample-pkg-1.2.0.rstudio-plugin");
        let header = pack(&src_v1, &pkg_v1).unwrap();
        assert_eq!(header.id, "sample-pkg");
        assert_eq!(header.files.len(), 2);
        pack(&src_v2, &pkg_v2).unwrap();

        let inspected = inspect(&pkg_v1).unwrap();
        assert_eq!(inspected.manifest.version, "1.0.0");
        assert_eq!(inspected.manifest.description, "Sample plugin");

        let plugins = scratch.0.join("plugins");
        let msg = install_package(&plugins, &pkg_v1).unwrap();
        assert!(msg.contains("installed"), "{msg}");
        assert!(plugins.join("sample-pkg").join("assets").join("README.txt").is_file());

        // Disable, update, verify disabled marker survives.
        plugininstall::set_enabled(&plugins, "sample-pkg", false).unwrap();
        let upd = update_from_package(&plugins, &pkg_v2, HOST_PLUGIN_API).unwrap();
        assert!(upd.contains("updated"), "{upd}");
        let listed = plugininstall::list(&plugins);
        assert_eq!(listed[0].version, "1.2.0");
        assert!(!listed[0].enabled);

        // Same version refused.
        assert!(install_package(&plugins, &pkg_v2).is_err());

        // Uninstall cleans up.
        plugininstall::uninstall(&plugins, "sample-pkg").unwrap();
        assert!(plugininstall::list(&plugins).is_empty());
    }

    #[test]
    fn rejects_tampered_checksum_and_incompatible_api() {
        let scratch = Scratch::new("errors");
        let src = scratch.0.join("src");
        write_sample(&src, "bad-api", "0.1.0", 400);
        let pkg = scratch.0.join("bad-api.rstudio-plugin");
        pack(&src, &pkg).unwrap();
        let err = install_package(&scratch.0.join("plugins"), &pkg).unwrap_err();
        assert!(err.contains("incompatible"), "{err}");

        let mut bytes = fs::read(&pkg).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 0xFF;
        fs::write(&pkg, bytes).unwrap();
        let err = inspect(&pkg).unwrap_err();
        assert!(err.contains("checksum"), "{err}");
    }

    #[test]
    fn rejects_path_traversal_entries() {
        assert!(validate_relative_path("../evil.txt").is_err());
        assert!(validate_relative_path("/etc/passwd").is_err());
        assert!(validate_relative_path("a\\b.txt").is_err());
        assert!(validate_relative_path("assets/theme.json").is_ok());
    }
}
