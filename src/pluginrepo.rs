//! Custom plugin repositories.
//!
//! Users can register external catalog indexes in
//! `<home>/RustStudio/plugin-repos.json` without modifying the built-in
//! marketplace. Each repository serves a JSON document conforming to schema 1:
//!
//! ```json
//! {
//!   "schema": 1,
//!   "name": "Team Plugins",
//!   "description": "Internal Rust Studio plugins",
//!   "plugins": [
//!     {
//!       "id": "my-plugin",
//!       "name": "My Plugin",
//!       "version": "1.0.0",
//!       "api": 305,
//!       "description": "Adds team checks.",
//!       "author": "Team",
//!       "category": "Build & Productivity",
//!       "platforms": ["windows", "linux", "macos"],
//!       "capabilities": ["project-read"],
//!       "tags": ["lint"],
//!       "package": "packages/my-plugin-1.0.0.rstudio-plugin",
//!       "sha256": "..."
//!     }
//!   ]
//! }
//! ```
//!
//! Local directory paths, JSON file paths, and `file://` URLs are loaded
//! directly offline. Remote `http://` / `https://` URLs are stored in config
//! and report a clear message explaining that automatic network fetching is
//! disabled by default.

use std::cmp::Ordering;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::artifactchecksum::sha256_hex;
use crate::plugininstall;
use crate::pluginmanifest;
use crate::pluginpackage;

/// Current custom repository catalog schema version.
pub const REPO_SCHEMA: u32 = 1;

/// One configured custom repository entry stored in `plugin-repos.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoConfig {
    pub name: String,
    pub url: String,
    pub enabled: bool,
}

/// One plugin advertised by a custom repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoPlugin {
    pub id: String,
    pub name: String,
    pub version: String,
    pub api: u32,
    pub description: String,
    pub author: String,
    pub category: String,
    pub license: String,
    pub homepage: String,
    pub platforms: Vec<String>,
    pub capabilities: Vec<String>,
    pub tags: Vec<String>,
    /// Relative or absolute path to a `.rstudio-plugin` file or plugin directory.
    pub package: String,
    /// Optional expected SHA-256 hex digest of the `.rstudio-plugin` file.
    pub sha256: String,
}

/// Parsed custom repository catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoCatalog {
    pub schema: u32,
    pub name: String,
    pub description: String,
    pub plugins: Vec<RepoPlugin>,
}

/// Browse view combining a repo plugin with local installation state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoBrowseEntry {
    pub repo_name: String,
    pub repo_url: String,
    pub plugin: RepoPlugin,
    pub compatible: bool,
    pub installed_version: Option<String>,
    pub update_available: bool,
}

/// Path to the user's custom repositories configuration file.
pub fn repos_config_path(home: &Path) -> PathBuf {
    home.join("RustStudio").join("plugin-repos.json")
}

/// Load configured custom repositories from `path`. Missing file returns empty.
pub fn load_repos(path: &Path) -> Result<Vec<RepoConfig>, String> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let text = fs::read_to_string(path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    let value: Value = serde_json::from_str(&text)
        .map_err(|error| format!("invalid repository config {}: {error}", path.display()))?;
    let items = value
        .get("repositories")
        .and_then(Value::as_array)
        .ok_or_else(|| "plugin-repos.json must contain a `repositories` array".to_string())?;
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string();
        let url = item
            .get("url")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string();
        let enabled = item.get("enabled").and_then(Value::as_bool).unwrap_or(true);
        if name.is_empty() || url.is_empty() {
            continue;
        }
        out.push(RepoConfig { name, url, enabled });
    }
    Ok(out)
}

/// Persist custom repositories to `path`.
pub fn save_repos(path: &Path, repos: &[RepoConfig]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
        }
    }
    let array: Vec<Value> = repos
        .iter()
        .map(|repo| {
            json!({
                "name": repo.name,
                "url": repo.url,
                "enabled": repo.enabled,
            })
        })
        .collect();
    let body = serde_json::to_string_pretty(&json!({
        "schema": REPO_SCHEMA,
        "repositories": array,
    }))
    .map_err(|error| format!("cannot serialize repository config: {error}"))?;
    fs::write(path, body)
        .map_err(|error| format!("cannot write {}: {error}", path.display()))
}

/// Add (or replace by name) a custom repository in `path`.
pub fn add_repo(path: &Path, name: &str, url: &str) -> Result<Vec<RepoConfig>, String> {
    let name = name.trim();
    let url = url.trim();
    if name.is_empty() {
        return Err("repository name must not be empty".to_string());
    }
    if url.is_empty() {
        return Err("repository URL or path must not be empty".to_string());
    }
    let mut repos = load_repos(path)?;
    if let Some(existing) = repos.iter_mut().find(|r| r.name == name) {
        existing.url = url.to_string();
        existing.enabled = true;
    } else {
        repos.push(RepoConfig {
            name: name.to_string(),
            url: url.to_string(),
            enabled: true,
        });
    }
    save_repos(path, &repos)?;
    Ok(repos)
}

/// Remove a custom repository by name from `path`.
pub fn remove_repo(path: &Path, name: &str) -> Result<Vec<RepoConfig>, String> {
    let mut repos = load_repos(path)?;
    let before = repos.len();
    repos.retain(|r| r.name != name);
    if repos.len() == before {
        return Err(format!("repository '{name}' is not configured"));
    }
    save_repos(path, &repos)?;
    Ok(repos)
}

/// Parse a custom repository catalog JSON document.
pub fn parse_catalog(text: &str) -> Result<RepoCatalog, String> {
    let value: Value =
        serde_json::from_str(text).map_err(|error| format!("invalid catalog JSON: {error}"))?;
    let schema = value
        .get("schema")
        .and_then(Value::as_u64)
        .unwrap_or(REPO_SCHEMA as u64) as u32;
    if schema != REPO_SCHEMA {
        return Err(format!(
            "unsupported repository catalog schema {schema} (expected {REPO_SCHEMA})"
        ));
    }
    let name = value
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("Custom Repository")
        .to_string();
    let description = value
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let plugins_val = value
        .get("plugins")
        .and_then(Value::as_array)
        .ok_or_else(|| "repository catalog is missing `plugins` array".to_string())?;
    let mut plugins = Vec::with_capacity(plugins_val.len());
    for item in plugins_val {
        let str_of = |k: &str| {
            item.get(k)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_string()
        };
        let arr_of = |k: &str| {
            item.get(k)
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        };
        let id = str_of("id");
        let version = str_of("version");
        let package = str_of("package");
        if id.is_empty() || version.is_empty() || package.is_empty() {
            return Err(format!(
                "repository entry is missing required id, version, or package field (id='{id}')"
            ));
        }
        plugininstall::check_id(&id)?;
        let api = item.get("api").and_then(Value::as_u64).unwrap_or(305) as u32;
        plugins.push(RepoPlugin {
            name: {
                let n = str_of("name");
                if n.is_empty() { id.clone() } else { n }
            },
            id,
            version,
            api,
            description: str_of("description"),
            author: str_of("author"),
            category: str_of("category"),
            license: str_of("license"),
            homepage: str_of("homepage"),
            platforms: arr_of("platforms"),
            capabilities: arr_of("capabilities"),
            tags: arr_of("tags"),
            package,
            sha256: str_of("sha256"),
        });
    }
    Ok(RepoCatalog {
        schema,
        name,
        description,
        plugins,
    })
}

/// Resolve a local repository path or `file://` URL to a catalog JSON file.
fn resolve_local_catalog(url_or_path: &str) -> Result<PathBuf, String> {
    let trimmed = url_or_path.trim();
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return Err(
            "remote repository HTTP fetching is disabled in offline mode; mirror the catalog locally and pass a file path or file:// URL".to_string(),
        );
    }
    let path_str = trimmed
        .strip_prefix("file:///")
        .or_else(|| trimmed.strip_prefix("file://"))
        .unwrap_or(trimmed);
    let path = PathBuf::from(path_str);
    if path.is_dir() {
        Ok(path.join("catalog.json"))
    } else {
        Ok(path)
    }
}

/// Load a repository catalog from a local directory, JSON file, or `file://` URL.
pub fn load_catalog(url_or_path: &str) -> Result<RepoCatalog, String> {
    let catalog_file = resolve_local_catalog(url_or_path)?;
    let text = fs::read_to_string(&catalog_file)
        .map_err(|error| format!("cannot read repository catalog {}: {error}", catalog_file.display()))?;
    parse_catalog(&text)
}

/// Browse all enabled custom repositories and compare versions with installed plugins.
pub fn browse(
    repos: &[RepoConfig],
    plugins_dir: &Path,
    host_api: u32,
) -> (Vec<RepoBrowseEntry>, Vec<String>) {
    let installed = plugininstall::list(plugins_dir);
    let mut entries = Vec::new();
    let mut errors = Vec::new();
    for repo in repos {
        if !repo.enabled {
            continue;
        }
        match load_catalog(&repo.url) {
            Ok(catalog) => {
                for plugin in catalog.plugins {
                    let existing = installed
                        .iter()
                        .find(|item| item.id == plugin.id)
                        .map(|item| item.version.clone());
                    let update_available = existing
                        .as_deref()
                        .is_some_and(|v| plugininstall::version_cmp(&plugin.version, v) == Ordering::Greater);
                    let probe = pluginmanifest::Manifest {
                        id: plugin.id.clone(),
                        api: plugin.api,
                        ..pluginmanifest::Manifest::default()
                    };
                    let compatible = pluginmanifest::compatible(&probe, host_api);
                    entries.push(RepoBrowseEntry {
                        repo_name: repo.name.clone(),
                        repo_url: repo.url.clone(),
                        plugin,
                        compatible,
                        installed_version: existing,
                        update_available,
                    });
                }
            }
            Err(error) => errors.push(format!("repo '{}': {error}", repo.name)),
        }
    }
    (entries, errors)
}

/// Install or update a plugin by id from a local custom repository.
pub fn install_from_repo(
    repo_url: &str,
    plugin_id: &str,
    plugins_dir: &Path,
    host_api: u32,
) -> Result<String, String> {
    let catalog_file = resolve_local_catalog(repo_url)?;
    let catalog = load_catalog(repo_url)?;
    let plugin = catalog
        .plugins
        .iter()
        .find(|p| p.id == plugin_id)
        .ok_or_else(|| format!("plugin '{plugin_id}' not found in repository '{}'", catalog.name))?;
    let base_dir = catalog_file.parent().unwrap_or_else(|| Path::new("."));
    let pkg_path = if Path::new(&plugin.package).is_absolute() {
        PathBuf::from(&plugin.package)
    } else {
        base_dir.join(&plugin.package)
    };
    if pkg_path.is_dir() {
        let id = plugininstall::install_from(plugins_dir, &pkg_path)?;
        return Ok(format!(
            "installed plugin '{id}' v{} from repository '{}'",
            plugin.version, catalog.name
        ));
    }
    if !plugin.sha256.is_empty() {
        let bytes = fs::read(&pkg_path)
            .map_err(|error| format!("cannot read {}: {error}", pkg_path.display()))?;
        let actual = sha256_hex(&bytes);
        if !actual.eq_ignore_ascii_case(&plugin.sha256) {
            return Err(format!(
                "SHA-256 mismatch for '{}' (expected {}, got {actual})",
                plugin.id, plugin.sha256
            ));
        }
    }
    pluginpackage::install_package_with_api(plugins_dir, &pkg_path, host_api)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pluginlifecycle::HOST_PLUGIN_API;
    use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};

    struct Scratch(PathBuf);
    impl Scratch {
        fn new(name: &str) -> Self {
            static N: AtomicUsize = AtomicUsize::new(0);
            let p = std::env::temp_dir().join(format!(
                "rstudio-pluginrepo-{}-{}-{name}",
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

    #[test]
    fn add_browse_install_and_detect_update_from_custom_repo() {
        let scratch = Scratch::new("browse");
        let repo_dir = scratch.0.join("repo");
        let plugin_src = scratch.0.join("my-plugin-src");
        fs::create_dir_all(&plugin_src).unwrap();
        fs::write(
            plugin_src.join("plugin.toml"),
            "id = \"team-check\"\nname = \"Team Check\"\nversion = \"1.1.0\"\napi = 305\ncapabilities = [\"project-read\"]\n[contributes.commands.check]\nlabel = \"Team Check\"\ncommand = \"echo ok\"\n",
        )
        .unwrap();
        fs::create_dir_all(repo_dir.join("packages")).unwrap();
        let pkg_file = repo_dir.join("packages").join("team-check-1.1.0.rstudio-plugin");
        pluginpackage::pack(&plugin_src, &pkg_file).unwrap();
        let digest = sha256_hex(&fs::read(&pkg_file).unwrap());
        let catalog_json = json!({
            "schema": 1,
            "name": "Team Repo",
            "description": "Local test repo",
            "plugins": [{
                "id": "team-check",
                "name": "Team Check",
                "version": "1.1.0",
                "api": 305,
                "description": "Internal checker",
                "category": "Build & Productivity",
                "platforms": ["windows", "linux", "macos"],
                "package": "packages/team-check-1.1.0.rstudio-plugin",
                "sha256": digest
            }]
        });
        fs::write(repo_dir.join("catalog.json"), catalog_json.to_string()).unwrap();

        let cfg = repos_config_path(&scratch.0);
        let repos = add_repo(&cfg, "team", &repo_dir.display().to_string()).unwrap();
        assert_eq!(repos.len(), 1);

        let plugins = scratch.0.join("plugins");
        let (entries, errors) = browse(&repos, &plugins, HOST_PLUGIN_API);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(entries.len(), 1);
        assert!(entries[0].compatible);
        assert!(!entries[0].update_available);

        let msg = install_from_repo(&repo_dir.display().to_string(), "team-check", &plugins, HOST_PLUGIN_API).unwrap();
        assert!(msg.contains("team-check"), "{msg}");
        assert_eq!(plugininstall::list(&plugins).len(), 1);

        let removed = remove_repo(&cfg, "team").unwrap();
        assert!(removed.is_empty());
    }

    #[test]
    fn remote_http_reports_offline_message() {
        let err = load_catalog("https://example.com/catalog.json").unwrap_err();
        assert!(err.contains("offline"), "{err}");
    }
}
