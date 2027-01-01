//! Background plugin discovery and shared UI view models.
//!
//! Opening Welcome -> Plugins or the Marketplace used to run synchronous
//! PATH/executable discovery for every catalog entry on the GUI thread and
//! rebuild row/card strings every frame. This module builds one immutable
//! [`DiscoverySnapshot`] per explicit invalidation on a worker thread, with a
//! cached resolver (PATH/PATHEXT/managed folders read once, each executable
//! looked up once) and one installed-metadata scan. The GUI renders the
//! snapshot by shared reference, filters through precomputed lowercase search
//! text, and asks for a refresh explicitly.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::marketplace::MarketplaceEntry;
use crate::plugincatalog::CatalogEntry;
use crate::pluginlsp::ResolveEnv;
use crate::studio::CatalogPluginRow;

/// Counters for one discovery pass, useful for regression tests and benches.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DiscoveryStats {
    pub entries: usize,
    pub unique_executables: usize,
    pub cache_hits: usize,
    pub fingerprints_checked: usize,
    pub installed_manifests: usize,
}

/// Precomputed, immutable presentation data for one catalog entry.
///
/// The dialog clones the snapshot `Arc`, never these strings, so painting a
/// frame does no metadata lookup, manifest read or lowercase conversion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogCardView {
    pub id: String,
    pub name: String,
    pub description: String,
    pub version: String,
    pub kind: &'static str,
    pub category: &'static str,
    pub search_text: String,
    pub badge_text: String,
    pub guided: bool,
}

impl CatalogCardView {
    /// Case-insensitive match against id, name, language and server.
    pub fn matches_query(&self, query_lower: &str) -> bool {
        query_lower.is_empty() || self.search_text.contains(query_lower)
    }
}

/// One immutable discovery result for the plugin surfaces.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscoverySnapshot {
    pub generation: u64,
    pub rows: Vec<CatalogPluginRow>,
    pub views: Vec<CatalogCardView>,
    /// `required_tool` / catalog server availability keyed by program name.
    pub marketplace_tools: HashMap<String, bool>,
    /// Catalog ids whose persisted verification fingerprint still matches.
    pub ready_ids: HashSet<String>,
    pub stats: DiscoveryStats,
}

impl DiscoverySnapshot {
    /// Empty placeholder used before the first background pass completes, so
    /// static catalog metadata renders immediately without PATH probing.
    pub fn placeholder() -> Self {
        let entries = crate::plugincatalog::entries();
        let rows = entries
            .iter()
            .map(|entry| CatalogPluginRow {
                id: entry.id.to_string(),
                installed: false,
                disabled: false,
                needs_update: false,
                server_available: false,
                setup: crate::plugincatalog::SetupState::NotInstalled,
            })
            .collect();
        let views = entries.iter().map(catalog_card_view).collect();
        Self {
            generation: 0,
            rows,
            views,
            marketplace_tools: HashMap::new(),
            ready_ids: HashSet::new(),
            stats: DiscoveryStats::default(),
        }
    }

    /// Build a snapshot from rows, deriving views from the static catalog
    /// (used by tests with injectable discovery providers).
    pub fn from_rows(generation: u64, rows: Vec<CatalogPluginRow>) -> Self {
        let views = rows
            .iter()
            .map(|row| {
                crate::plugincatalog::entry(&row.id)
                    .map(catalog_card_view)
                    .unwrap_or_else(|| fallback_view(&row.id))
            })
            .collect();
        let ready_ids = rows
            .iter()
            .filter(|row| row.setup.is_ready())
            .map(|row| row.id.clone())
            .collect();
        Self {
            generation,
            rows,
            views,
            marketplace_tools: HashMap::new(),
            ready_ids,
            stats: DiscoveryStats::default(),
        }
    }
}

fn fallback_view(id: &str) -> CatalogCardView {
    CatalogCardView {
        id: id.to_string(),
        name: id.to_string(),
        description: "Installed from your plugin folder.".to_string(),
        version: "0.1.0".to_string(),
        kind: "Plugin",
        category: "Other",
        search_text: id.to_lowercase(),
        badge_text: badge_text(id),
        guided: false,
    }
}

/// Two-letter fallback badge text, matching the GUI badge.
fn badge_text(id: &str) -> String {
    let mut letters = id
        .split(['-', '_', ' ', '.'])
        .filter(|part| !part.is_empty())
        .map(|part| part.chars().next().unwrap_or('?'))
        .take(2)
        .collect::<String>();
    if letters.len() == 1 {
        letters = id.chars().take(2).collect();
    }
    letters.to_uppercase()
}

fn manifest_version(manifest: &str) -> String {
    for line in manifest.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("version") {
            let rest = rest.trim_start();
            if let Some(rest) = rest.strip_prefix('=') {
                return rest.trim().trim_matches('"').trim_matches('\'').to_string();
            }
        }
    }
    "0.1.0".to_string()
}

fn catalog_card_view(entry: &CatalogEntry) -> CatalogCardView {
    let is_lsp = entry.manifest.contains("[contributes.lsp");
    let is_theme = entry.manifest.contains("[contributes.themes.");
    let is_icons = entry.manifest.contains("[contributes.icons.");
    let is_formatter = entry.manifest.contains("[contributes.formatters.");
    let is_tool = entry.manifest.contains("[contributes.toolwindows.");
    let kind = if is_lsp {
        "Language Server"
    } else if is_theme {
        "Theme"
    } else if is_icons {
        "Icon Pack"
    } else if is_formatter && !is_tool {
        "Formatter"
    } else if is_tool {
        "Tool Window"
    } else {
        "Plugin"
    };
    let description = entry
        .manifest
        .lines()
        .find_map(|line| {
            let trimmed = line.trim();
            let rest = trimmed.strip_prefix("description")?.trim_start();
            let val = rest.strip_prefix('=')?.trim();
            Some(val.trim_matches('"').to_string())
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            if is_lsp {
                format!("{} language intelligence and editor tools.", entry.name)
            } else if is_theme {
                format!("{} color theme palette for Rust Studio.", entry.name)
            } else if is_icons {
                format!("{} icon pack contribution for Rust Studio.", entry.name)
            } else {
                format!(
                    "{} tool integration, ready to run in a tool window.",
                    entry.name
                )
            }
        });
    let meta = crate::plugincatalog::metadata(entry.id);
    CatalogCardView {
        id: entry.id.to_string(),
        name: entry.name.to_string(),
        description,
        version: manifest_version(entry.manifest),
        kind,
        category: meta.map(|meta| meta.category.label()).unwrap_or("Other"),
        search_text: format!(
            "{} {} {} {}",
            entry.id, entry.name, entry.language, entry.server
        )
        .to_lowercase(),
        badge_text: badge_text(entry.name),
        guided: crate::plugincatalog::native_binary(entry.id).is_some()
            || !crate::plugincatalog::extra_native_binaries(entry.id).is_empty()
            || meta.is_some_and(|meta| meta.install.command().is_some()),
    }
}

/// Installed-rows filters shared by the Welcome page and the Plugins dialog.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InstalledFilter {
    #[default]
    All,
    Enabled,
    Disabled,
    NeedsSetup,
}

impl InstalledFilter {
    pub fn matches(self, row: &CatalogPluginRow) -> bool {
        match self {
            InstalledFilter::All => true,
            InstalledFilter::Enabled => !row.disabled,
            InstalledFilter::Disabled => row.disabled,
            InstalledFilter::NeedsSetup => !row.disabled && !row.setup.is_ready(),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            InstalledFilter::All => "All",
            InstalledFilter::Enabled => "Enabled",
            InstalledFilter::Disabled => "Disabled",
            InstalledFilter::NeedsSetup => "Needs setup",
        }
    }

    /// Stable key component for filter-result caches.
    pub fn key(self) -> u8 {
        match self {
            InstalledFilter::All => 0,
            InstalledFilter::Enabled => 1,
            InstalledFilter::Disabled => 2,
            InstalledFilter::NeedsSetup => 3,
        }
    }
}

/// Indices of snapshot rows to render for the Welcome page (`catalog_tab` is
/// false, so only installed rows pass) or the Plugins Catalog tab
/// (`catalog_tab` true, all entries pass). Uses the precomputed lowercase
/// search text and never allocates per row.
pub fn filter_catalog_indices(
    snapshot: &DiscoverySnapshot,
    query: &str,
    filter: InstalledFilter,
    catalog_tab: bool,
) -> Vec<usize> {
    let query = query.trim().to_lowercase();
    let mut out = Vec::new();
    for (index, row) in snapshot.rows.iter().enumerate() {
        if !catalog_tab {
            if !row.installed || !filter.matches(row) {
                continue;
            }
        }
        let matched = snapshot
            .views
            .get(index)
            .map(|view| view.matches_query(&query))
            .unwrap_or_else(|| query.is_empty() || row.id.to_lowercase().contains(&query));
        if matched {
            out.push(index);
        }
    }
    out
}

fn scan_installed(
    dir: Option<&Path>,
    catalog: &HashMap<&str, &CatalogEntry>,
) -> Result<HashMap<String, InstalledMeta>, String> {
    let Some(dir) = dir else {
        return Ok(HashMap::new());
    };
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(HashMap::new());
        }
        Err(error) => {
            return Err(format!(
                "Could not read plugin folder {}: {error}",
                dir.display()
            ));
        }
    };
    let mut installed = HashMap::new();
    for item in entries {
        let item = item.map_err(|error| {
            format!(
                "Could not read plugin folder entry in {}: {error}",
                dir.display()
            )
        })?;
        let folder = item.path();
        if !folder.is_dir() {
            continue;
        }
        let Some(name) = folder.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let Some(entry) = catalog.get(name) else {
            continue;
        };
        let manifest = folder.join("plugin.toml");
        if !manifest.is_file() {
            continue;
        }
        let disabled = folder.join("disabled").exists();
        let needs_update = std::fs::read_to_string(&manifest)
            .map(|current| current.trim() != entry.manifest.trim())
            .unwrap_or(true);
        installed.insert(
            name.to_string(),
            InstalledMeta {
                installed: true,
                disabled,
                needs_update,
            },
        );
    }
    Ok(installed)
}

#[derive(Clone, Copy, Default)]
struct InstalledMeta {
    installed: bool,
    disabled: bool,
    needs_update: bool,
}

/// Pure discovery pass over an explicit catalog and resolver, shared by the
/// production worker, synchronous compatibility API and benches/tests.
///
/// Returns `(rows, views, ready_ids, stats)`. Installed manifests are scanned
/// once; each distinct executable is probed once through `resolver`.
pub fn scan_catalog(
    entries: &[CatalogEntry],
    plugins_dir: Option<&Path>,
    resolver: &mut ResolveEnv,
    verified: &HashMap<String, String>,
    fingerprints: &HashMap<String, String>,
) -> Result<
    (
        Vec<CatalogPluginRow>,
        Vec<CatalogCardView>,
        HashSet<String>,
        DiscoveryStats,
    ),
    String,
> {
    let catalog: HashMap<&str, &CatalogEntry> =
        entries.iter().map(|entry| (entry.id, entry)).collect();
    let installed = scan_installed(plugins_dir, &catalog)?;
    let mut rows = Vec::with_capacity(entries.len());
    let mut views = Vec::with_capacity(entries.len());
    let mut ready_ids = HashSet::new();
    let mut fingerprints_checked = 0usize;
    for entry in entries {
        let meta = installed.get(entry.id).copied().unwrap_or_default();
        let resolved = resolver.resolve(entry.server);
        let server_available = resolved.is_some();
        let ready = if verified.contains_key(entry.id) {
            if let Some(recorded) = fingerprints.get(entry.id) {
                fingerprints_checked += 1;
                resolved
                    .as_deref()
                    .and_then(|path| crate::pluginverify::server_fingerprint_at(entry, path))
                    .is_some_and(|current| &current == recorded)
            } else {
                false
            }
        } else {
            false
        };
        if ready {
            ready_ids.insert(entry.id.to_string());
        }
        let setup = crate::plugincatalog_data::setup_state_with(
            entry,
            meta.installed,
            meta.disabled,
            ready,
            server_available,
            |program| resolver.resolve(program).is_some(),
        );
        rows.push(CatalogPluginRow {
            id: entry.id.to_string(),
            installed: meta.installed,
            disabled: meta.disabled,
            needs_update: meta.needs_update,
            server_available,
            setup,
        });
        views.push(catalog_card_view(entry));
    }
    let stats = DiscoveryStats {
        entries: entries.len(),
        unique_executables: resolver.unique_lookups(),
        cache_hits: resolver.cache_hits(),
        fingerprints_checked,
        installed_manifests: installed.values().filter(|meta| meta.installed).count(),
    };
    Ok((rows, views, ready_ids, stats))
}

/// Availability for marketplace tools, using the same resolver cache so a
/// server id shared by several entries is probed once.
pub fn scan_marketplace_tools(
    entries: &[MarketplaceEntry],
    resolver: &mut ResolveEnv,
) -> HashMap<String, bool> {
    let mut tools = HashMap::new();
    for entry in entries {
        if !entry.required_tool.is_empty() {
            tools
                .entry(entry.required_tool.clone())
                .or_insert_with(|| resolver.resolve(&entry.required_tool).is_some());
        }
        if let Some(catalog) = crate::plugincatalog::entry(&entry.id) {
            tools
                .entry(catalog.server.to_string())
                .or_insert_with(|| resolver.resolve(catalog.server).is_some());
        }
    }
    tools
}

/// Injectable discovery source. Production uses [`LocalDiscovery`]; tests
/// inject deterministic fixtures (delays, failures, changing tool sets).
pub trait DiscoveryProvider: Send + Sync {
    fn discover(&self, generation: u64) -> Result<DiscoverySnapshot, String>;
}

/// Production discovery backend over the process PATH, managed tools and
/// per-user plugin folder.
pub struct LocalDiscovery {
    plugins_dir: Option<PathBuf>,
    resolver: Mutex<ResolveEnv>,
    verified: HashMap<String, String>,
    fingerprints: HashMap<String, String>,
    marketplace_entries: Arc<Vec<MarketplaceEntry>>,
}

impl LocalDiscovery {
    pub fn from_environment(
        plugins_dir: Option<PathBuf>,
        verified: HashMap<String, String>,
        fingerprints: HashMap<String, String>,
        marketplace_entries: Arc<Vec<MarketplaceEntry>>,
    ) -> Self {
        Self::with_resolver(
            plugins_dir,
            ResolveEnv::from_process(),
            verified,
            fingerprints,
            marketplace_entries,
        )
    }

    pub fn with_resolver(
        plugins_dir: Option<PathBuf>,
        resolver: ResolveEnv,
        verified: HashMap<String, String>,
        fingerprints: HashMap<String, String>,
        marketplace_entries: Arc<Vec<MarketplaceEntry>>,
    ) -> Self {
        Self {
            plugins_dir,
            resolver: Mutex::new(resolver),
            verified,
            fingerprints,
            marketplace_entries,
        }
    }
}

impl DiscoveryProvider for LocalDiscovery {
    fn discover(&self, generation: u64) -> Result<DiscoverySnapshot, String> {
        let mut resolver = self
            .resolver
            .lock()
            .map_err(|_| "plugin resolver cache lock poisoned".to_string())?;
        let (rows, views, ready_ids, stats) = scan_catalog(
            crate::plugincatalog::entries(),
            self.plugins_dir.as_deref(),
            &mut resolver,
            &self.verified,
            &self.fingerprints,
        )?;
        let marketplace_tools = scan_marketplace_tools(&self.marketplace_entries, &mut resolver);
        Ok(DiscoverySnapshot {
            generation,
            rows,
            views,
            marketplace_tools,
            ready_ids,
            stats,
        })
    }
}

/// Marketplace card data cloned once per view rebuild, never per frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarketplaceCardView {
    pub id: String,
    pub name: String,
    pub publisher: String,
    pub version: String,
    pub description: String,
    pub tags: Vec<String>,
    pub category: String,
    pub required_tool: String,
    pub verified: String,
    pub verified_capabilities: Vec<String>,
    pub vscode_ids: Vec<String>,
    pub setup: String,
    pub installed: bool,
    pub disabled: bool,
    pub installed_version: Option<String>,
    pub tool_available: bool,
    pub guided: bool,
    pub server_available: bool,
    pub ready: bool,
    pub catalog_entry: bool,
    pub hint: String,
    pub kind: &'static str,
}

/// Build immutable marketplace cards from the cached listing, installed map
/// and current discovery snapshot.
pub fn build_marketplace_cards(
    entries: &[MarketplaceEntry],
    installed: &HashMap<String, (bool, String)>,
    tools: Option<&HashMap<String, bool>>,
    ready_ids: Option<&HashSet<String>>,
) -> Vec<MarketplaceCardView> {
    entries
        .iter()
        .map(|entry| {
            let installed_entry = installed.get(&entry.id);
            let meta = crate::plugincatalog::metadata(&entry.id);
            let catalog_entry = crate::plugincatalog::entry(&entry.id);
            let server_available = match catalog_entry {
                Some(catalog) => tools
                    .and_then(|map| map.get(catalog.server).copied())
                    .unwrap_or(false),
                None => true,
            };
            MarketplaceCardView {
                id: entry.id.clone(),
                name: entry.name.clone(),
                publisher: entry.publisher.clone(),
                version: entry.version.clone(),
                description: entry.description.clone(),
                tags: entry.tags.clone(),
                category: entry.category.clone(),
                required_tool: entry.required_tool.clone(),
                verified: entry.verified.clone(),
                verified_capabilities: entry.verified_capabilities.clone(),
                vscode_ids: entry.vscode_ids.clone(),
                setup: entry.setup.clone(),
                installed: installed_entry.is_some(),
                disabled: installed_entry.is_some_and(|(enabled, _)| !enabled),
                installed_version: installed_entry.map(|(_, version)| version.clone()),
                tool_available: tools
                    .and_then(|map| map.get(&entry.required_tool).copied())
                    .unwrap_or(true),
                guided: catalog_entry.is_some_and(|e| {
                    crate::plugincatalog::native_binary(e.id).is_some()
                        || !crate::plugincatalog::extra_native_binaries(e.id).is_empty()
                }) || meta.is_some_and(|meta| meta.install.command().is_some()),
                server_available,
                ready: ready_ids.is_some_and(|set| set.contains(&entry.id)),
                catalog_entry: catalog_entry.is_some(),
                hint: catalog_entry
                    .map(|entry| entry.hint.to_string())
                    .unwrap_or_default(),
                kind: catalog_entry.map(catalog_kind).unwrap_or("Plugin"),
            }
        })
        .collect()
}

fn catalog_kind(entry: &CatalogEntry) -> &'static str {
    if entry.manifest.contains("[contributes.lsp") {
        "Language Server"
    } else {
        "Tool Window"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolver_with(files: &[(&str, &str)]) -> (PathBuf, ResolveEnv) {
        let root = std::env::temp_dir().join(format!(
            "rstudio-discovery-resolver-{}-{}",
            std::process::id(),
            files.len()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        for (name, _) in files {
            std::fs::write(bin.join(name), "stub").unwrap();
        }
        let env = ResolveEnv::from_dirs(vec![bin], vec![".exe".to_string(), String::new()]);
        (root, env)
    }

    #[test]
    fn duplicate_executables_are_resolved_once() {
        let mut entries = crate::plugincatalog::entries().to_vec();
        let mut duplicate = entries[0].clone();
        duplicate.id = "duplicate-id";
        duplicate.server = entries[0].server;
        entries.push(duplicate);
        let mut resolver = ResolveEnv::from_dirs(Vec::new(), vec![".exe".to_string()]);
        let (rows, views, _, stats) = scan_catalog(
            &entries,
            None,
            &mut resolver,
            &HashMap::new(),
            &HashMap::new(),
        )
        .unwrap();
        assert_eq!(rows.len(), entries.len());
        assert_eq!(views.len(), entries.len());
        assert!(stats.entries >= 200);
        // The duplicate server lookup hit the cache, and every entry searched
        // its distinct executable at most once.
        assert!(stats.cache_hits >= 1, "{stats:?}");
        assert_eq!(stats.unique_executables, resolver.unique_lookups());
        let _ = resolver.resolve(&entries[0].server);
        assert_eq!(resolver.unique_lookups(), stats.unique_executables);
    }

    #[test]
    fn fixture_resolver_finds_exe_and_managed_dirs() {
        let (root, mut resolver) = resolver_with(&[("server.exe", "")]);
        assert!(resolver.resolve("server").is_some());
        assert!(resolver.resolve("server").is_some());
        assert!(resolver.resolve("missing").is_none());
        assert_eq!(resolver.unique_lookups(), 2);
        assert_eq!(resolver.cache_hits(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn catalog_search_and_installed_filters_use_cached_views() {
        let entries = crate::plugincatalog::entries();
        let mut rows = Vec::new();
        for (index, entry) in entries.iter().enumerate() {
            let installed = index < 3;
            rows.push(CatalogPluginRow {
                id: entry.id.to_string(),
                installed,
                disabled: index == 1,
                needs_update: false,
                server_available: true,
                setup: if index == 0 {
                    crate::plugincatalog::SetupState::Ready
                } else if index == 1 {
                    crate::plugincatalog::SetupState::Disabled
                } else {
                    crate::plugincatalog::SetupState::ServerPresent
                },
            });
        }
        let snapshot = DiscoverySnapshot::from_rows(7, rows);
        let installed_all = filter_catalog_indices(&snapshot, "", InstalledFilter::All, false);
        assert_eq!(installed_all.len(), 3);
        let enabled = filter_catalog_indices(&snapshot, "", InstalledFilter::Enabled, false);
        assert_eq!(enabled.len(), 2);
        let disabled = filter_catalog_indices(&snapshot, "", InstalledFilter::Disabled, false);
        assert_eq!(disabled.len(), 1);
        let needs = filter_catalog_indices(&snapshot, "", InstalledFilter::NeedsSetup, false);
        assert_eq!(needs.len(), 1);
        // Case-insensitive search through precomputed lowercased text.
        let query = "TYPESCRIPT";
        let catalog_hits = filter_catalog_indices(&snapshot, query, InstalledFilter::All, true);
        assert!(catalog_hits
            .iter()
            .any(|index| snapshot.rows[*index].id == "typescript-lsp"));
        let all_catalog = filter_catalog_indices(&snapshot, "", InstalledFilter::All, true);
        assert_eq!(all_catalog.len(), entries.len());
    }
}
