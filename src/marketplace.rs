//! Plugin marketplace: searchable plugin listings, one-click install.
//!
//! A marketplace is a list of plugin entries. The default listing is built
//! from the built-in catalog (`src/plugincatalog.rs`). An external listing
//! can be merged in through the `RUSTUDIO_MARKETPLACE` environment variable
//! (a path to a JSON file):
//!
//! ```json
//! {
//!   "plugins": [
//!     {
//!       "id": "my-plugin",
//!       "name": "My Plugin",
//!       "publisher": "acme",
//!       "version": "1.0.0",
//!       "description": "Does things.",
//!       "tags": ["lsp", "go"],
//!       "manifest": "id = \"my-plugin\"\napi = 305\n..."
//!     }
//!   ]
//! }
//! ```
//!
//! Either `manifest` (inline `plugin.toml` text) or `download_url` (a URL
//! that returns a `plugin.toml`, fetched with `curl.exe` on Windows) must be
//! present. Installing writes the manifest into the per-user plugin folder
//! and reloads the registry, exactly like the built-in catalog install.

use crate::plugincatalog;

/// One marketplace plugin entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarketplaceEntry {
    /// Plugin id, also the install folder name.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Publisher / maintainer name.
    pub publisher: String,
    /// Plugin version.
    pub version: String,
    /// One-line description shown in search results.
    pub description: String,
    /// Searchable tags.
    pub tags: Vec<String>,
    /// Inline manifest (`plugin.toml` text).
    pub manifest: Option<String>,
    /// Remote manifest URL fetched with `curl.exe`.
    pub download_url: Option<String>,
    /// Remote package URL (a zip containing a `plugin.toml`), downloaded with
    /// `curl.exe` and extracted with PowerShell's `Expand-Archive`.
    pub package_url: Option<String>,
    /// SHA-256 hex digest of the package file; verified before extraction.
    pub sha256: Option<String>,
    /// Catalog category label; external listings default to `Other`.
    pub category: String,
    /// External executable the plugin needs, e.g. a language server or CLI.
    pub required_tool: String,
    /// Verification label (real-server run vs manifest-only).
    pub verified: String,
    /// Capabilities proven with a real server or tool, when any.
    pub verified_capabilities: Vec<String>,
    /// VS Code extension ids this plugin replaces, when any.
    pub vscode_ids: Vec<String>,
    /// Short setup instructions for the required external tool.
    pub setup: String,
}

/// Build the default marketplace listing from the built-in catalog.
pub fn catalog_entries() -> Vec<MarketplaceEntry> {
    plugincatalog::entries()
        .iter()
        .map(|entry| {
            let meta = plugincatalog::metadata(entry.id);
            let verification = meta
                .map(|meta| meta.verification)
                .unwrap_or(plugincatalog::Verification::ManifestOnly);
            let is_lsp = entry.manifest.contains("[contributes.lsp.");
            MarketplaceEntry {
                id: entry.id.to_string(),
                name: entry.name.to_string(),
                publisher: "Rust Studio".to_string(),
                version: "0.1.0".to_string(),
                description: format!(
                    "{} — {} via {}",
                    entry.language,
                    if is_lsp {
                        "language server"
                    } else {
                        "CLI tool window"
                    },
                    entry.server
                ),
                tags: vec![
                    entry.language.to_string(),
                    if is_lsp { "lsp" } else { "tool" }.to_string(),
                ],
                manifest: Some(entry.manifest.to_string()),
                download_url: None,
                package_url: None,
                sha256: None,
                category: meta
                    .map(|meta| meta.category.label().to_string())
                    .unwrap_or_else(|| "Other".to_string()),
                required_tool: entry.server.to_string(),
                verified: verification.label(),
                verified_capabilities: if verification.is_server_verified() {
                    verification
                        .capabilities()
                        .split(',')
                        .map(str::trim)
                        .filter(|text| !text.is_empty())
                        .map(str::to_string)
                        .collect()
                } else {
                    Vec::new()
                },
                vscode_ids: meta
                    .map(|meta| meta.vscode_extension)
                    .unwrap_or("")
                    .split(',')
                    .map(str::trim)
                    .filter(|id| !id.is_empty())
                    .map(str::to_string)
                    .collect(),
                setup: entry.hint.to_string(),
            }
        })
        .collect()
}

/// Parse an external marketplace JSON listing.
pub fn parse(text: &str) -> Result<Vec<MarketplaceEntry>, String> {
    let root: serde_json::Value =
        serde_json::from_str(text).map_err(|error| format!("marketplace JSON: {error}"))?;
    let plugins = root
        .get("plugins")
        .and_then(|value| value.as_array())
        .ok_or_else(|| "marketplace JSON must have a `plugins` array".to_string())?;
    let mut entries = Vec::with_capacity(plugins.len());
    for (index, row) in plugins.iter().enumerate() {
        let field = |name: &str| -> Result<String, String> {
            row.get(name)
                .and_then(|value| value.as_str())
                .map(str::to_string)
                .ok_or_else(|| {
                    format!("marketplace plugin {index} is missing string field `{name}`")
                })
        };
        let id = field("id")?;
        let manifest = row.get("manifest").and_then(|value| value.as_str());
        let download_url = row.get("download_url").and_then(|value| value.as_str());
        let package_url = row.get("package_url").and_then(|value| value.as_str());
        if manifest.is_none() && download_url.is_none() && package_url.is_none() {
            return Err(format!(
                "marketplace plugin `{id}` needs `manifest`, `download_url` or `package_url`"
            ));
        }
        let sha256 = row.get("sha256").and_then(|value| value.as_str());
        if package_url.is_some() && sha256.is_none() {
            return Err(format!(
                "marketplace plugin `{id}` has `package_url` but no `sha256` integrity hash"
            ));
        }
        entries.push(MarketplaceEntry {
            id,
            name: field("name")?,
            publisher: field("publisher")?,
            version: field("version")?,
            description: field("description")?,
            tags: row
                .get("tags")
                .and_then(|value| value.as_array())
                .map(|tags| {
                    tags.iter()
                        .filter_map(|tag| tag.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
            manifest: manifest.map(str::to_string),
            download_url: download_url.map(str::to_string),
            package_url: package_url.map(str::to_string),
            sha256: sha256.map(str::to_string),
            category: row
                .get("category")
                .and_then(|value| value.as_str())
                .unwrap_or("Other")
                .to_string(),
            required_tool: row
                .get("required_tool")
                .and_then(|value| value.as_str())
                .unwrap_or("")
                .to_string(),
            verified: row
                .get("verified")
                .and_then(|value| value.as_str())
                .unwrap_or("community listing — not verified")
                .to_string(),
            verified_capabilities: row
                .get("verified_capabilities")
                .and_then(|value| value.as_array())
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| item.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
            vscode_ids: row
                .get("vscode_ids")
                .and_then(|value| value.as_array())
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| item.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
            setup: row
                .get("setup")
                .and_then(|value| value.as_str())
                .unwrap_or("")
                .to_string(),
        });
    }
    Ok(entries)
}

/// The merged marketplace: catalog entries plus an external listing pointed to
/// by `RUSTUDIO_MARKETPLACE` (a path to a JSON file), when set and readable.
pub fn load_default() -> Vec<MarketplaceEntry> {
    let mut entries = catalog_entries();
    if let Ok(path) = std::env::var("RUSTUDIO_MARKETPLACE") {
        if let Ok(text) = std::fs::read_to_string(&path) {
            if let Ok(external) = parse(&text) {
                entries.extend(external);
            }
        }
    }
    entries
}

fn matches_query(entry: &MarketplaceEntry, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    entry.id.to_lowercase().contains(query)
        || entry.name.to_lowercase().contains(query)
        || entry.publisher.to_lowercase().contains(query)
        || entry.description.to_lowercase().contains(query)
        || entry.category.to_lowercase().contains(query)
        || entry
            .tags
            .iter()
            .any(|tag| tag.to_lowercase().contains(query))
}

/// Case-insensitive search over id, name, publisher, description and tags.
pub fn search<'a>(entries: &'a [MarketplaceEntry], query: &str) -> Vec<&'a MarketplaceEntry> {
    let query = query.trim().to_lowercase();
    entries
        .iter()
        .filter(|entry| matches_query(entry, &query))
        .collect()
}

/// Search plus an optional category filter (`""` or `"All"` means every category).
pub fn filter<'a>(
    entries: &'a [MarketplaceEntry],
    query: &str,
    category: &str,
) -> Vec<&'a MarketplaceEntry> {
    let query = query.trim().to_lowercase();
    let category = category.trim();
    let all = category.is_empty() || category.eq_ignore_ascii_case("All");
    entries
        .iter()
        .filter(|entry| {
            matches_query(entry, &query) && (all || entry.category.eq_ignore_ascii_case(category))
        })
        .collect()
}

/// Category labels present in `entries`, in listing order.
pub fn categories(entries: &[MarketplaceEntry]) -> Vec<String> {
    let mut categories = Vec::new();
    for entry in entries {
        if !entry.category.is_empty() && !categories.contains(&entry.category) {
            categories.push(entry.category.clone());
        }
    }
    categories
}

#[derive(Debug, Clone)]
struct SearchFields {
    id: String,
    name: String,
    publisher: String,
    description: String,
    category: String,
    tags: Vec<String>,
}

/// Pre-lowercased search fields and cached categories for one listing.
///
/// The marketplace dialog filters on every repaint while the user types; doing
/// `to_lowercase()` and scanning for categories over every entry each frame
/// allocated fresh strings and vectors. Built once per listing, this cache
/// makes filtering allocation-free per entry and reuses the category list.
#[derive(Debug, Clone, Default)]
pub struct MarketplaceSearchCache {
    fields: Vec<SearchFields>,
    categories: Vec<String>,
}

impl MarketplaceSearchCache {
    pub fn build(entries: &[MarketplaceEntry]) -> Self {
        let fields = entries
            .iter()
            .map(|entry| SearchFields {
                id: entry.id.to_lowercase(),
                name: entry.name.to_lowercase(),
                publisher: entry.publisher.to_lowercase(),
                description: entry.description.to_lowercase(),
                category: entry.category.to_lowercase(),
                tags: entry.tags.iter().map(|tag| tag.to_lowercase()).collect(),
            })
            .collect();
        Self {
            fields,
            categories: categories(entries),
        }
    }

    /// Category labels present in the listing, in listing order.
    pub fn categories(&self) -> &[String] {
        &self.categories
    }

    /// Indices into `entries` matching `query` and `category`, in listing
    /// order. Same matching rules as [`filter`], without per-call allocation
    /// of lowercase copies.
    pub fn filter_indices(
        &self,
        entries: &[MarketplaceEntry],
        query: &str,
        category: &str,
    ) -> Vec<usize> {
        let query = query.trim().to_lowercase();
        let category = category.trim();
        let all = category.is_empty() || category.eq_ignore_ascii_case("All");
        let mut out = Vec::with_capacity(entries.len());
        for (index, (entry, fields)) in entries.iter().zip(&self.fields).enumerate() {
            if !all && !entry.category.eq_ignore_ascii_case(category) {
                continue;
            }
            if query.is_empty()
                || fields.id.contains(&query)
                || fields.name.contains(&query)
                || fields.publisher.contains(&query)
                || fields.description.contains(&query)
                || fields.category.contains(&query)
                || fields.tags.iter().any(|tag| tag.contains(&query))
            {
                out.push(index);
            }
        }
        out
    }
}

/// The `curl.exe` command line used to fetch a remote manifest. Exposed for
/// tests and for callers that want the exact command without running it.
#[cfg(windows)]
pub fn curl_command(url: &str, out: &std::path::Path) -> std::process::Command {
    let mut command = std::process::Command::new("curl.exe");
    command.args(["-sSL", "-o"]).arg(out).arg(url);
    command
}

/// Download `url` to `dest` with `curl.exe` (Windows ships it), following
/// redirects and failing on HTTP errors.
pub fn download_to(url: &str, dest: &std::path::Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        let mut command = curl_command(url, dest);
        crate::processext::hide_window(&mut command);
        let output = command
            .output()
            .map_err(|error| format!("could not run curl.exe: {error}"))?;
        if !output.status.success() || !dest.exists() {
            return Err(format!(
                "download failed with code {:?}",
                output.status.code()
            ));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (url, dest);
        Err("download is only supported on Windows (curl.exe)".to_string())
    }
}

/// Verify that `path` has `expected` (the lowercase SHA-256 hex digest).
pub fn verify_sha256(path: &std::path::Path, expected: &str) -> Result<(), String> {
    let data = std::fs::read(path)
        .map_err(|error| format!("could not read package for verification: {error}"))?;
    let actual = crate::sha256::hex(&data);
    if actual.eq_ignore_ascii_case(expected.trim()) {
        Ok(())
    } else {
        Err(format!(
            "package checksum mismatch: expected {expected}, got {actual}"
        ))
    }
}

/// Extract a zip package with PowerShell's `Expand-Archive` (Windows). The
/// destination directory is created if missing.
pub fn extract_package(zip: &std::path::Path, dest: &std::path::Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        let mut command = std::process::Command::new("powershell.exe");
        command.args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            &format!(
                "Expand-Archive -LiteralPath '{}' -DestinationPath '{}' -Force",
                zip.display(),
                dest.display()
            ),
        ]);
        crate::processext::hide_window(&mut command);
        let output = command
            .output()
            .map_err(|error| format!("could not run powershell: {error}"))?;
        if !output.status.success() || !dest.is_dir() {
            return Err(format!(
                "extraction failed with code {:?}: {}",
                output.status.code(),
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (zip, dest);
        Err("package extraction is only supported on Windows (Expand-Archive)".to_string())
    }
}

/// Find the `plugin.toml` of an extracted package: at the root, or in the
/// single subfolder when the zip wraps everything in one directory.
pub fn find_manifest_in(extracted: &std::path::Path) -> Option<std::path::PathBuf> {
    let root_manifest = extracted.join("plugin.toml");
    if root_manifest.is_file() {
        return Some(root_manifest);
    }
    let entries: Vec<_> = std::fs::read_dir(extracted).ok()?.collect();
    if entries.len() == 1 {
        if let Ok(entry) = &entries[0] {
            let candidate = entry.path().join("plugin.toml");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Fetch a remote `plugin.toml` with `curl.exe` (Windows ships it). Returns
/// the downloaded text.
pub fn fetch_manifest(url: &str) -> Result<String, String> {
    #[cfg(windows)]
    {
        let mut path = std::env::temp_dir();
        path.push(format!("rstudio-marketplace-{}.toml", std::process::id()));
        let mut command = curl_command(url, &path);
        crate::processext::hide_window(&mut command);
        let output = command
            .output()
            .map_err(|error| format!("could not run curl.exe: {error}"))?;
        let text = std::fs::read_to_string(&path)
            .map_err(|error| format!("could not read downloaded manifest: {error}"))?;
        let _ = std::fs::remove_file(&path);
        if !output.status.success() || text.trim().is_empty() {
            return Err(format!(
                "download failed with code {:?}",
                output.status.code()
            ));
        }
        Ok(text)
    }
    #[cfg(not(windows))]
    {
        let _ = url;
        Err("remote manifest download is only supported on Windows (curl.exe)".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_entries_are_searchable_and_carry_manifests() {
        let entries = catalog_entries();
        assert!(entries.len() >= 32);
        assert!(entries.iter().all(|entry| entry.manifest.is_some()));

        let hits = search(&entries, "kotlin");
        assert!(hits.iter().any(|entry| entry.id == "kotlin-lsp"));
        let hits = search(&entries, "SQLFluff");
        assert!(hits.iter().any(|entry| entry.id == "sqlfluff"));
        assert!(search(&entries, "zzz-no-such-plugin").is_empty());
        assert_eq!(search(&entries, "").len(), entries.len());
    }

    #[test]
    fn external_marketplace_parses_and_merges() {
        let json = r#"{
            "plugins": [
                {
                    "id": "community-tool",
                    "name": "Community Tool",
                    "publisher": "acme",
                    "version": "2.3.1",
                    "description": "Fixes the thing.",
                    "tags": ["tool", "windows"],
                    "manifest": "id = \"community-tool\"\napi = 305\n"
                },
                {
                    "id": "remote-tool",
                    "name": "Remote Tool",
                    "publisher": "acme",
                    "version": "1.0.0",
                    "description": "Downloaded manifest.",
                    "tags": ["remote"],
                    "download_url": "https://example.com/remote-tool.plugin.toml"
                }
            ]
        }"#;
        let entries = parse(json).expect("marketplace parses");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].id, "community-tool");
        assert_eq!(entries[0].publisher, "acme");
        assert_eq!(entries[0].tags, vec!["tool", "windows"]);
        assert!(entries[0]
            .manifest
            .as_deref()
            .unwrap()
            .contains("community-tool"));
        assert!(entries[1].download_url.is_some());
        assert!(entries[1].manifest.is_none());

        let hits = search(&entries, "acme");
        assert_eq!(hits.len(), 2);
        let hits = search(&entries, "remote");
        assert_eq!(hits.len(), 1);
    }

    #[test]
    fn marketplace_json_errors_are_descriptive() {
        assert!(parse("{}").unwrap_err().contains("plugins"));
        let error = parse(
            r#"{"plugins": [{"id": "x", "name": "X", "publisher": "p",
                "version": "1", "description": "d"}]}"#,
        )
        .unwrap_err();
        assert!(error.contains("`manifest`"), "{error}");

        let error = parse(
            r#"{"plugins": [{"id": "x", "name": "X", "publisher": "p",
                "version": "1", "description": "d", "package_url": "https://e/z.zip"}]}"#,
        )
        .unwrap_err();
        assert!(error.contains("sha256"), "{error}");
    }

    #[test]
    fn catalog_marketplace_filter_categories_and_metadata() {
        let entries = catalog_entries();
        assert!(
            entries.len() >= 100,
            "catalog has {} entries",
            entries.len()
        );
        let web = filter(&entries, "", "Web & Frontend");
        assert!(web.iter().any(|entry| entry.id == "vue"));
        assert!(web.iter().all(|entry| entry.category == "Web & Frontend"));
        let all = filter(&entries, "", "All");
        assert_eq!(all.len(), entries.len());
        assert!(categories(&entries).len() >= 8);

        let vue = entries.iter().find(|entry| entry.id == "vue").unwrap();
        assert_eq!(vue.required_tool, "vue-language-server");
        assert!(vue.verified.contains("manifest validated only"));
        assert!(vue.verified_capabilities.is_empty());
        assert!(vue.setup.contains("npm install -g @vue/language-server"));
        assert_eq!(vue.vscode_ids, vec!["Vue.volar"]);

        let toml = entries.iter().find(|entry| entry.id == "toml-lsp").unwrap();
        assert!(toml
            .verified
            .contains("real server run verified 2026-12-24"));
        assert!(!toml.verified_capabilities.is_empty());
        assert_eq!(toml.required_tool, "taplo");

        // External listings are never presented as verified.
        let external = parse(
            r#"{"plugins": [{"id": "x", "name": "X", "publisher": "p",
                "version": "1", "description": "d", "manifest": "id = \"x\"\n"}]}"#,
        )
        .unwrap();
        assert!(external[0].verified.contains("not verified"));
        assert_eq!(external[0].category, "Other");
    }

    #[cfg(windows)]
    #[test]
    fn package_flow_verifies_and_extracts_a_zip() {
        let root =
            std::env::temp_dir().join(format!("marketplace-pkg-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let plugin_dir = root.join("pkg-tool");
        std::fs::create_dir_all(&plugin_dir).unwrap();
        std::fs::write(
            plugin_dir.join("plugin.toml"),
            "id = \"pkg-tool\"\napi = 305\ncapabilities = [\"spawn\"]\n",
        )
        .unwrap();
        let zip = root.join("pkg.zip");
        let status = std::process::Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                &format!(
                    "Compress-Archive -Path '{}' -DestinationPath '{}' -Force",
                    plugin_dir.display(),
                    zip.display()
                ),
            ])
            .status()
            .expect("powershell runs");
        assert!(status.success());

        let data = std::fs::read(&zip).unwrap();
        let digest = crate::sha256::hex(&data);
        verify_sha256(&zip, &digest).expect("correct checksum passes");
        let error = verify_sha256(&zip, &"0".repeat(64)).expect_err("bad checksum fails");
        assert!(error.contains("checksum mismatch"), "{error}");

        let extracted = root.join("extracted");
        extract_package(&zip, &extracted).expect("zip extracts");
        let manifest = find_manifest_in(&extracted).expect("manifest found");
        assert!(manifest.ends_with("plugin.toml"));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn curl_command_targets_the_output_file() {
        let command = curl_command(
            "https://example.com/plugin.toml",
            std::path::Path::new("C:\\tmp\\out.toml"),
        );
        assert_eq!(command.get_program().to_string_lossy(), "curl.exe");
        let args: Vec<String> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().to_string())
            .collect();
        assert_eq!(
            args,
            vec![
                "-sSL",
                "-o",
                "C:\\tmp\\out.toml",
                "https://example.com/plugin.toml"
            ]
        );
    }
}
