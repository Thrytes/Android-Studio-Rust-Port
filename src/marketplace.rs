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
}

/// Build the default marketplace listing from the built-in catalog.
pub fn catalog_entries() -> Vec<MarketplaceEntry> {
    plugincatalog::entries()
        .iter()
        .map(|entry| MarketplaceEntry {
            id: entry.id.to_string(),
            name: entry.name.to_string(),
            publisher: "Rust Studio".to_string(),
            version: "0.1.0".to_string(),
            description: format!("{} — language server via {}", entry.language, entry.server),
            tags: vec![entry.language.to_string(), "lsp".to_string()],
            manifest: Some(entry.manifest.to_string()),
            download_url: None,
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
        if manifest.is_none() && download_url.is_none() {
            return Err(format!(
                "marketplace plugin `{id}` needs `manifest` or `download_url`"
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

/// Case-insensitive search over id, name, publisher, description and tags.
pub fn search<'a>(entries: &'a [MarketplaceEntry], query: &str) -> Vec<&'a MarketplaceEntry> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return entries.iter().collect();
    }
    entries
        .iter()
        .filter(|entry| {
            entry.id.to_lowercase().contains(&query)
                || entry.name.to_lowercase().contains(&query)
                || entry.publisher.to_lowercase().contains(&query)
                || entry.description.to_lowercase().contains(&query)
                || entry
                    .tags
                    .iter()
                    .any(|tag| tag.to_lowercase().contains(&query))
        })
        .collect()
}

/// The `curl.exe` command line used to fetch a remote manifest. Exposed for
/// tests and for callers that want the exact command without running it.
#[cfg(windows)]
pub fn curl_command(url: &str, out: &std::path::Path) -> std::process::Command {
    let mut command = std::process::Command::new("curl.exe");
    command.args(["-sSL", "-o"]).arg(out).arg(url);
    command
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
        assert!(error.contains("`manifest` or `download_url`"), "{error}");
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
