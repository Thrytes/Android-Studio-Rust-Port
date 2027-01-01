//! Plugin installation directories (RS-384).
//!
//! The plugin system stores one directory per plugin under
//! `<home>/RustStudio/plugins/<id>`, each with a `plugin.toml` manifest and
//! whatever assets the plugin ships. This module is the on-disk half of the
//! plugin manager: it lists what is installed, toggles a plugin with a
//! `disabled` marker file, and copies a plugin in (or replaces it with a newer
//! version).
//!
//! Manifests are parsed by [`crate::pluginmanifest`]; nothing here executes
//! plugin code.

use std::cmp::Ordering;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::pluginmanifest;

/// Marker file that turns an installed plugin off.
const DISABLED_MARKER: &str = "disabled";

/// Manifest file inside every plugin directory.
const MANIFEST: &str = "plugin.toml";

/// One plugin directory found on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    /// Manifest id, also the directory name created by [`install_from`].
    pub id: String,
    /// Manifest version string, compared dotted-numerically on updates.
    pub version: String,
    /// False when the directory carries a `disabled` marker.
    pub enabled: bool,
    /// Plugin directory itself.
    pub dir: PathBuf,
}

/// Root plugin directory for a Rust Studio home: `<home>/RustStudio/plugins`.
pub fn plugins_dir(home: &Path) -> PathBuf {
    home.join("RustStudio").join("plugins")
}

/// Read `dir/plugin.toml` and return `(id, version)` when it is a valid manifest.
///
/// `pluginmanifest::parse` may report an invalid manifest as a missing value or
/// as an error; both collapse to `None` here. An empty id or version counts as
/// invalid too, because neither can name or order an install.
fn read_manifest(dir: &Path) -> Option<(String, String)> {
    let text = fs::read_to_string(dir.join(MANIFEST)).ok()?;
    let manifest = pluginmanifest::parse(&text).into_iter().next()?;
    if manifest.id.trim().is_empty() || manifest.version.trim().is_empty() {
        return None;
    }
    Some((manifest.id, manifest.version))
}

/// Every plugin directory under `dir`, sorted by id.
///
/// A missing directory is an empty install, not an error: a fresh home has no
/// plugins yet. Subdirectories without a readable, valid `plugin.toml` are
/// skipped, so one broken or half-copied plugin does not hide the others.
pub fn list(dir: &Path) -> Vec<Installed> {
    let mut installed = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return installed;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some((id, version)) = read_manifest(&path) else {
            continue;
        };
        installed.push(Installed {
            id,
            version,
            enabled: !path.join(DISABLED_MARKER).exists(),
            dir: path,
        });
    }
    installed.sort_by(|left, right| {
        left.id
            .cmp(&right.id)
            .then_with(|| left.dir.cmp(&right.dir))
    });
    installed
}

/// Turn the installed plugin `id` on or off by creating or removing its marker.
///
/// Enabling is idempotent and an unknown id is an error, because silently doing
/// nothing would leave a settings toggle that appears to work.
pub fn set_enabled(dir: &Path, id: &str, enabled: bool) -> Result<(), String> {
    let plugin = list(dir)
        .into_iter()
        .find(|installed| installed.id == id)
        .ok_or_else(|| format!("plugin '{id}' is not installed"))?;
    let marker = plugin.dir.join(DISABLED_MARKER);

    if enabled {
        match fs::remove_file(&marker) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(format!("cannot enable plugin '{id}': {error}")),
        }
    } else {
        fs::write(&marker, b"").map_err(|error| format!("cannot disable plugin '{id}': {error}"))
    }
}

/// Uninstall the plugin `id` from `dir`.
///
/// A native install keeps the original external manifest as
/// `plugin.external.toml`. When that backup exists, uninstall restores it as
/// `plugin.toml` and re-enables the plugin, so the external provider comes
/// back exactly as it was before the native install. Otherwise the plugin
/// directory is removed. Returns a short status message.
pub fn uninstall(dir: &Path, id: &str) -> Result<String, String> {
    let plugin = list(dir)
        .into_iter()
        .find(|installed| installed.id == id)
        .ok_or_else(|| format!("plugin '{id}' is not installed"))?;
    let backup = plugin.dir.join("plugin.external.toml");
    if backup.exists() {
        let text = fs::read_to_string(&backup)
            .map_err(|error| format!("cannot read {}: {error}", backup.display()))?;
        if let Some((external_id, external_version)) = pluginmanifest::parse(&text)
            .into_iter()
            .next()
            .map(|manifest| (manifest.id, manifest.version))
        {
            if external_id != id || external_version.trim().is_empty() {
                return Err(format!(
                    "backup manifest for '{id}' is invalid; refusing to restore it"
                ));
            }
        } else {
            return Err(format!(
                "backup manifest for '{id}' is invalid; refusing to restore it"
            ));
        }
        fs::write(plugin.dir.join(MANIFEST), text)
            .map_err(|error| format!("cannot restore external manifest for '{id}': {error}"))?;
        let _ = fs::remove_file(&backup);
        let marker = plugin.dir.join(DISABLED_MARKER);
        if marker.exists() {
            let _ = fs::remove_file(&marker);
        }
        Ok(format!(
            "uninstalled native plugin '{id}' and restored the external provider"
        ))
    } else {
        fs::remove_dir_all(&plugin.dir)
            .map_err(|error| format!("cannot uninstall plugin '{id}': {error}"))?;
        Ok(format!("uninstalled plugin '{id}'"))
    }
}

/// Copy the plugin directory `source` into `dir`, under its manifest id.
///
/// An existing install is only replaced by a strictly newer version; the same
/// or an older version is refused, so a stale download cannot downgrade a
/// working plugin. A `disabled` marker survives the update: replacing files
/// must not silently re-enable something the user turned off.
///
/// Returns the installed id.
pub fn install_from(dir: &Path, source: &Path) -> Result<String, String> {
    let (id, version) = read_manifest(source).ok_or_else(|| {
        format!(
            "{} is not a valid plugin manifest",
            source.join(MANIFEST).display()
        )
    })?;
    check_id(&id)?;

    let target = dir.join(&id);
    if target.exists() {
        let existing = read_manifest(&target)
            .map(|(_, version)| version)
            .unwrap_or_default();
        if version_cmp(&version, &existing) != Ordering::Greater {
            return Err(format!(
                "plugin '{id}' {existing} is already installed, source has {version}"
            ));
        }
    }

    // Read the marker before the old directory is replaced.
    let keep_disabled = target.join(DISABLED_MARKER).exists();

    fs::create_dir_all(dir).map_err(|error| format!("cannot create {}: {error}", dir.display()))?;
    let staging = dir.join(format!(".{id}.staging"));
    let backup = dir.join(format!(".{id}.backup"));
    for leftover in [&staging, &backup] {
        if leftover.exists() {
            fs::remove_dir_all(leftover)
                .map_err(|error| format!("cannot clear {}: {error}", leftover.display()))?;
        }
    }

    // Copy and stage first, move the old install aside, then publish. Any
    // failure before publish completes restores the previous working copy.
    let result = install_from_staged(
        source,
        &staging,
        &target,
        &backup,
        keep_disabled,
        |_| Ok(()),
    );
    if result.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    result.map(|()| id)
}

/// Stage `source`, swap it into `target`, and roll back `target` from `backup`
/// when the publish step fails. `before_publish` runs after the old install has
/// moved aside and before the staged copy is renamed into place.
fn install_from_staged(
    source: &Path,
    staging: &Path,
    target: &Path,
    backup: &Path,
    keep_disabled: bool,
    before_publish: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<(), String> {
    copy_dir(source, staging)?;
    if keep_disabled {
        fs::write(staging.join(DISABLED_MARKER), b"")
            .map_err(|error| format!("cannot keep the disabled marker: {error}"))?;
    }
    let had_target = target.exists();
    if had_target {
        fs::rename(target, backup).map_err(|error| {
            format!(
                "cannot move {} aside for replacement: {error}",
                target.display()
            )
        })?;
    }
    let published = (|| {
        before_publish(target)?;
        fs::rename(staging, target)
            .map_err(|error| format!("cannot move {} into place: {error}", staging.display()))
    })();
    match published {
        Ok(()) => {
            if had_target {
                let _ = fs::remove_dir_all(backup);
            }
            Ok(())
        }
        Err(error) => {
            let _ = fs::remove_dir_all(staging);
            if had_target {
                if target.exists() {
                    let _ = fs::remove_dir_all(target);
                }
                if let Err(restore) = fs::rename(backup, target) {
                    return Err(format!(
                        "{error}; could not restore previous install: {restore}"
                    ));
                }
            }
            Err(error)
        }
    }
}

/// One-line state of an installed set, e.g. `2 plugin(s): 1 enabled, 1 disabled`.
pub fn summary(items: &[Installed]) -> String {
    let enabled = items.iter().filter(|item| item.enabled).count();
    format!(
        "{} plugin(s): {} enabled, {} disabled",
        items.len(),
        enabled,
        items.len() - enabled
    )
}

/// Reject ids that would escape `dir` or are not usable directory names.
///
/// The id comes from a downloaded manifest, so it is untrusted input: `..` or a
/// separator would let an install write outside the plugin directory.
pub(crate) fn check_id(id: &str) -> Result<(), String> {
    let invalid = id.is_empty()
        || id.starts_with('.')
        || id.contains("..")
        || id.chars().any(|character| {
            matches!(
                character,
                '/' | '\\' | ':' | '<' | '>' | '"' | '|' | '?' | '*'
            )
        });
    if invalid {
        Err(format!("plugin id '{id}' is not a safe directory name"))
    } else {
        Ok(())
    }
}

/// Recursively copy `source` into `target`, creating `target`.
fn copy_dir(source: &Path, target: &Path) -> Result<(), String> {
    fs::create_dir_all(target)
        .map_err(|error| format!("cannot create {}: {error}", target.display()))?;
    let entries = fs::read_dir(source)
        .map_err(|error| format!("cannot read {}: {error}", source.display()))?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("cannot read {}: {error}", source.display()))?;
        let from = entry.path();
        let to = target.join(entry.file_name());
        if from.is_dir() {
            copy_dir(&from, &to)?;
        } else {
            fs::copy(&from, &to).map_err(|error| {
                format!(
                    "cannot copy {} to {}: {error}",
                    from.display(),
                    to.display()
                )
            })?;
        }
    }
    Ok(())
}

/// Compare dotted version strings numerically, segment by segment.
///
/// Non-numeric segments fall back to text order and a missing segment counts as
/// `0`, so `1.2` equals `1.2.0` and `1.10` is newer than `1.9`. This is the
/// loose form plugins actually write (`0.1.0`, `1.2`, `v2`); strict semver
/// would be overkill for a local install directory.
pub(crate) fn version_cmp(left: &str, right: &str) -> Ordering {
    let left = left.trim().trim_start_matches('v');
    let right = right.trim().trim_start_matches('v');
    let left_parts: Vec<&str> = left.split('.').collect();
    let right_parts: Vec<&str> = right.split('.').collect();

    for index in 0..left_parts.len().max(right_parts.len()) {
        let left = left_parts.get(index).copied().unwrap_or("0");
        let right = right_parts.get(index).copied().unwrap_or("0");
        let order = match (left.parse::<u64>(), right.parse::<u64>()) {
            (Ok(left), Ok(right)) => left.cmp(&right),
            _ => left.cmp(right),
        };
        if order != Ordering::Equal {
            return order;
        }
    }
    Ordering::Equal
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};

    /// Temporary directory removed when the test ends.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Scratch {
            static COUNT: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "rust-studio-plugininstall-{}-{}-{name}",
                std::process::id(),
                COUNT.fetch_add(1, AtomicOrdering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Scratch(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Write a manifest into `dir` without deriving the path from the id.
    fn write_manifest(dir: &Path, id: &str, version: &str) {
        fs::create_dir_all(dir).unwrap();
        fs::write(
            dir.join("plugin.toml"),
            format!(
                "id = \"{id}\"\nname = \"{id}\"\nversion = \"{version}\"\napi = 1\ncapabilities = []\n"
            ),
        )
        .unwrap();
    }

    /// Write `root/<id>/plugin.toml` and return the plugin directory.
    fn write_plugin(root: &Path, id: &str, version: &str) -> PathBuf {
        let dir = root.join(id);
        write_manifest(&dir, id, version);
        dir
    }

    #[test]
    fn plugins_dir_lives_under_rust_studio() {
        let home = Path::new("home");
        assert_eq!(plugins_dir(home), home.join("RustStudio").join("plugins"));
    }

    #[test]
    fn list_of_a_missing_directory_is_empty() {
        let scratch = Scratch::new("missing");
        assert!(list(&scratch.path().join("plugins")).is_empty());
    }

    #[test]
    fn list_reads_installed_plugins_sorted_by_id() {
        let scratch = Scratch::new("list");
        write_plugin(scratch.path(), "b.plugin", "2.0.0");
        write_plugin(scratch.path(), "a.plugin", "1.0.0");

        let items = list(scratch.path());
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].id, "a.plugin");
        assert_eq!(items[0].version, "1.0.0");
        assert!(items[0].enabled);
        assert_eq!(items[0].dir, scratch.path().join("a.plugin"));
        assert_eq!(items[1].id, "b.plugin");
    }

    #[test]
    fn list_skips_directories_without_a_valid_manifest() {
        let scratch = Scratch::new("invalid");
        write_plugin(scratch.path(), "good.plugin", "1.0.0");
        fs::create_dir_all(scratch.path().join("empty.plugin")).unwrap();
        let broken = scratch.path().join("broken.plugin");
        fs::create_dir_all(&broken).unwrap();
        fs::write(broken.join("plugin.toml"), "this is not a manifest\n").unwrap();
        fs::write(scratch.path().join("stray.txt"), "a file, not a plugin").unwrap();

        let items = list(scratch.path());
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, "good.plugin");
    }

    #[test]
    fn list_reports_the_disabled_marker() {
        let scratch = Scratch::new("marker");
        let dir = write_plugin(scratch.path(), "quiet.plugin", "1.0.0");
        fs::write(dir.join(DISABLED_MARKER), b"").unwrap();

        let items = list(scratch.path());
        assert_eq!(items.len(), 1);
        assert!(!items[0].enabled);
    }

    #[test]
    fn set_enabled_toggles_the_marker_both_ways() {
        let scratch = Scratch::new("toggle");
        let dir = write_plugin(scratch.path(), "toggle.plugin", "1.0.0");

        set_enabled(scratch.path(), "toggle.plugin", false).unwrap();
        assert!(dir.join(DISABLED_MARKER).exists());
        assert!(!list(scratch.path())[0].enabled);

        set_enabled(scratch.path(), "toggle.plugin", true).unwrap();
        assert!(!dir.join(DISABLED_MARKER).exists());
        assert!(list(scratch.path())[0].enabled);

        // Repeating either direction is not an error.
        set_enabled(scratch.path(), "toggle.plugin", true).unwrap();
    }

    #[test]
    fn set_enabled_rejects_an_unknown_id() {
        let scratch = Scratch::new("unknown");
        write_plugin(scratch.path(), "known.plugin", "1.0.0");
        let error = set_enabled(scratch.path(), "missing.plugin", false).unwrap_err();
        assert!(error.contains("not installed"), "{error}");
    }

    #[test]
    fn removing_the_directory_removes_the_install() {
        let scratch = Scratch::new("remove");
        let plugins = scratch.path().join("plugins");
        let source = write_plugin(scratch.path(), "gone.plugin", "1.0.0");
        install_from(&plugins, &source).unwrap();
        assert_eq!(list(&plugins).len(), 1);

        fs::remove_dir_all(plugins.join("gone.plugin")).unwrap();

        assert!(list(&plugins).is_empty());
        let error = set_enabled(&plugins, "gone.plugin", false).unwrap_err();
        assert!(error.contains("not installed"), "{error}");
    }

    #[test]
    fn install_copies_the_plugin_directory() {
        let scratch = Scratch::new("install");
        let plugins = scratch.path().join("plugins");
        let source = write_plugin(&scratch.path().join("download"), "new.plugin", "1.0.0");
        fs::create_dir_all(source.join("assets").join("nested")).unwrap();
        fs::write(
            source.join("assets").join("nested").join("note.txt"),
            "hello",
        )
        .unwrap();

        let id = install_from(&plugins, &source).unwrap();
        assert_eq!(id, "new.plugin");
        assert!(plugins.join("new.plugin").join("plugin.toml").is_file());
        assert_eq!(
            fs::read_to_string(
                plugins
                    .join("new.plugin")
                    .join("assets")
                    .join("nested")
                    .join("note.txt")
            )
            .unwrap(),
            "hello"
        );
        assert_eq!(list(&plugins).len(), 1);
    }

    #[test]
    fn install_refuses_the_same_or_older_version() {
        let scratch = Scratch::new("refuse");
        let plugins = scratch.path().join("plugins");
        let source = write_plugin(scratch.path(), "same.plugin", "1.2.0");
        install_from(&plugins, &source).unwrap();

        let error = install_from(&plugins, &source).unwrap_err();
        assert!(error.contains("already installed"), "{error}");

        let older = write_plugin(&scratch.path().join("old"), "same.plugin", "1.1.9");
        assert!(install_from(&plugins, &older).is_err());
        assert_eq!(list(&plugins)[0].version, "1.2.0");
    }

    #[test]
    fn install_replaces_with_a_newer_version() {
        let scratch = Scratch::new("upgrade");
        let plugins = scratch.path().join("plugins");
        let old = write_plugin(scratch.path(), "up.plugin", "1.0.0");
        fs::write(old.join("stale.txt"), "old").unwrap();
        install_from(&plugins, &old).unwrap();
        set_enabled(&plugins, "up.plugin", false).unwrap();

        let newer = write_plugin(&scratch.path().join("new"), "up.plugin", "2.0.0");
        install_from(&plugins, &newer).unwrap();

        let items = list(&plugins);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].version, "2.0.0");
        assert!(!items[0].enabled, "an update keeps the plugin disabled");
        assert!(!plugins.join("up.plugin").join("stale.txt").exists());
    }

    #[test]
    fn update_over_an_enabled_copy_keeps_it_enabled() {
        let scratch = Scratch::new("update-enabled");
        let plugins = scratch.path().join("plugins");
        let first = write_plugin(scratch.path(), "live.plugin", "1.0.0");
        install_from(&plugins, &first).unwrap();
        assert!(list(&plugins)[0].enabled);

        let second = write_plugin(&scratch.path().join("v2"), "live.plugin", "1.1.0");
        install_from(&plugins, &second).unwrap();

        let items = list(&plugins);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].version, "1.1.0");
        assert!(
            items[0].enabled,
            "an update keeps an enabled plugin enabled"
        );
        assert_eq!(items[0].dir, plugins.join("live.plugin"));
    }

    #[test]
    fn failed_update_publish_restores_the_previous_working_install() {
        let scratch = Scratch::new("update-rollback");
        let plugins = scratch.path().join("plugins");
        let old = write_plugin(scratch.path(), "rollback.plugin", "1.0.0");
        fs::write(old.join("working.txt"), "still works").unwrap();
        install_from(&plugins, &old).unwrap();
        set_enabled(&plugins, "rollback.plugin", false).unwrap();

        let newer = write_plugin(&scratch.path().join("new"), "rollback.plugin", "2.0.0");
        fs::write(newer.join("new-only.txt"), "new").unwrap();
        let target = plugins.join("rollback.plugin");
        let staging = plugins.join(".rollback.plugin.staging");
        let backup = plugins.join(".rollback.plugin.backup");

        let error = install_from_staged(&newer, &staging, &target, &backup, true, |_| {
            Err("simulated publish failure".to_string())
        })
        .unwrap_err();
        assert!(error.contains("simulated publish failure"), "{error}");

        let items = list(&plugins);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].version, "1.0.0", "old version must survive");
        assert!(!items[0].enabled, "disabled marker must survive rollback");
        assert_eq!(
            fs::read_to_string(target.join("working.txt")).unwrap(),
            "still works"
        );
        assert!(!target.join("new-only.txt").exists());
        assert!(!staging.exists());
        assert!(!backup.exists());
    }

    #[test]
    fn update_compares_versions_numerically() {
        let scratch = Scratch::new("numeric-update");
        let plugins = scratch.path().join("plugins");
        let old = write_plugin(scratch.path(), "count.plugin", "1.9.0");
        install_from(&plugins, &old).unwrap();

        // Text order would put 1.10.0 before 1.9.0; numeric order must not.
        let newer = write_plugin(&scratch.path().join("new"), "count.plugin", "1.10.0");
        install_from(&plugins, &newer).unwrap();

        assert_eq!(list(&plugins)[0].version, "1.10.0");
    }

    #[test]
    fn install_rejects_an_invalid_source() {
        let scratch = Scratch::new("bad-source");
        let plugins = scratch.path().join("plugins");

        let missing = scratch.path().join("nothing");
        fs::create_dir_all(&missing).unwrap();
        assert!(install_from(&plugins, &missing).is_err());

        let broken = scratch.path().join("broken");
        fs::create_dir_all(&broken).unwrap();
        fs::write(broken.join("plugin.toml"), "id = \"x\"\n").unwrap();
        assert!(install_from(&plugins, &broken).is_err());
    }

    #[test]
    fn install_from_a_missing_source_directory_is_an_error() {
        let scratch = Scratch::new("missing-source");
        let plugins = scratch.path().join("plugins");
        let missing = scratch.path().join("not-downloaded");

        let error = install_from(&plugins, &missing).unwrap_err();
        assert!(error.contains("not a valid plugin manifest"), "{error}");
        assert!(list(&plugins).is_empty());
        assert!(!plugins.exists(), "a failed install creates nothing");
    }

    #[test]
    fn install_rejects_an_id_that_escapes_the_directory() {
        let scratch = Scratch::new("escape");
        let plugins = scratch.path().join("plugins");
        let source = scratch.path().join("evil");
        write_manifest(&source, "../escape.plugin", "1.0.0");

        let error = install_from(&plugins, &source).unwrap_err();
        assert!(error.contains("not a safe directory name"), "{error}");
        assert!(!scratch.path().join("escape.plugin").exists());
        assert!(!plugins.join("escape.plugin").exists());
    }

    /// The checked-in Dart & Flutter fixture manifest.
    fn dart_fixture() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("fixtures")
            .join("plugins")
            .join("dart-flutter")
    }

    #[test]
    fn install_flow_with_the_real_dart_fixture() {
        let scratch = Scratch::new("dart-fixture");
        let home = scratch.path();
        let plugins = plugins_dir(home);
        assert_eq!(plugins, home.join("RustStudio").join("plugins"));

        // Install the real fixture, then list it as enabled.
        let fixture = dart_fixture();
        let id = install_from(&plugins, &fixture).unwrap();
        assert_eq!(id, "dart-flutter");
        let installed = list(&plugins);
        assert_eq!(installed.len(), 1);
        assert_eq!(installed[0].id, "dart-flutter");
        assert_eq!(installed[0].version, "0.1.0");
        assert!(installed[0].enabled);
        assert_eq!(summary(&installed), "1 plugin(s): 1 enabled, 0 disabled");

        // Disable it and list it as disabled.
        set_enabled(&plugins, "dart-flutter", false).unwrap();
        let disabled = list(&plugins);
        assert_eq!(disabled.len(), 1);
        assert!(!disabled[0].enabled);
        assert_eq!(summary(&disabled), "1 plugin(s): 0 enabled, 1 disabled");

        // The documented refusal: the same version is already installed.
        let error = install_from(&plugins, &fixture).unwrap_err();
        assert!(error.contains("already installed"), "{error}");
        assert!(error.contains("0.1.0"), "{error}");

        // A newer manifest (0.2.0) upgrades in place and keeps it disabled.
        let newer = home.join("dart-flutter-0.2.0");
        fs::create_dir_all(&newer).unwrap();
        let manifest = fs::read_to_string(fixture.join("plugin.toml")).unwrap();
        let manifest = manifest.replace("version = \"0.1.0\"", "version = \"0.2.0\"");
        assert!(manifest.contains("version = \"0.2.0\""));
        fs::write(newer.join("plugin.toml"), manifest).unwrap();

        let id = install_from(&plugins, &newer).unwrap();
        assert_eq!(id, "dart-flutter");
        let upgraded = list(&plugins);
        assert_eq!(upgraded.len(), 1);
        assert_eq!(upgraded[0].version, "0.2.0");
        assert!(!upgraded[0].enabled, "an update keeps the plugin disabled");
        assert_eq!(summary(&upgraded), "1 plugin(s): 0 enabled, 1 disabled");
    }

    /// Every checked-in plugin fixture directory, read from disk so a new
    /// fixture is covered without editing this test.
    fn fixture_plugins() -> Vec<PathBuf> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("fixtures")
            .join("plugins");
        let Ok(entries) = fs::read_dir(&root) else {
            return Vec::new();
        };
        let mut fixtures: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.is_dir())
            .collect();
        fixtures.sort();
        fixtures
    }

    #[test]
    fn every_fixture_plugin_installs_and_lists_into_one_home() {
        let scratch = Scratch::new("fixtures");
        let home = scratch.path();
        let plugins = plugins_dir(home);
        let fixtures = fixture_plugins();
        if fixtures.is_empty() {
            return;
        }

        // Install every fixture into the same home.
        let mut expected: Vec<(String, String)> = Vec::new();
        for fixture in &fixtures {
            let (id, version) = read_manifest(fixture)
                .unwrap_or_else(|| panic!("{} has no valid manifest", fixture.display()));
            assert_eq!(
                install_from(&plugins, fixture).unwrap(),
                id,
                "install_from returns the manifest id for {}",
                fixture.display()
            );
            expected.push((id, version));
        }
        expected.sort();

        // 1. Every plugin is listed with its manifest id, version, state and dir.
        let installed = list(&plugins);
        assert_eq!(installed.len(), expected.len());
        for (item, (id, version)) in installed.iter().zip(&expected) {
            assert_eq!(&item.id, id);
            assert_eq!(&item.version, version);
            assert!(item.enabled, "{id} starts enabled");
            assert_eq!(item.dir, plugins.join(id));
        }
        assert_eq!(
            summary(&installed),
            format!(
                "{} plugin(s): {} enabled, 0 disabled",
                expected.len(),
                expected.len()
            )
        );

        // 2. Each install contains its manifest byte-identical to the source.
        for fixture in &fixtures {
            let (id, _) = read_manifest(fixture).unwrap();
            let source = fs::read(fixture.join(MANIFEST)).unwrap();
            let installed_manifest = fs::read(plugins.join(&id).join(MANIFEST)).unwrap();
            assert_eq!(
                installed_manifest,
                source,
                "{id}/plugin.toml is not byte-identical to {}",
                fixture.display()
            );
        }

        // 3. Disabling one plugin disables exactly that one.
        let (disabled_id, version) = expected[0].clone();
        set_enabled(&plugins, &disabled_id, false).unwrap();
        let after = list(&plugins);
        assert_eq!(after.len(), expected.len());
        let disabled: Vec<&str> = after
            .iter()
            .filter(|item| !item.enabled)
            .map(|item| item.id.as_str())
            .collect();
        assert_eq!(disabled, vec![disabled_id.as_str()]);

        // 4. Installing the same fixture again is the documented refusal.
        let duplicate = fixtures
            .iter()
            .find(|fixture| read_manifest(fixture).map(|(id, _)| id) == Some(disabled_id.clone()))
            .unwrap();
        let error = install_from(&plugins, duplicate).unwrap_err();
        assert!(error.contains("already installed"), "{error}");
        assert!(error.contains(&disabled_id), "{error}");
        assert!(error.contains(&version), "{error}");
        // The refusal did not touch the install or its disabled marker.
        let unchanged = list(&plugins);
        assert_eq!(unchanged.len(), expected.len());
        assert!(
            !unchanged
                .iter()
                .find(|item| item.id == disabled_id)
                .unwrap()
                .enabled
        );
    }

    #[test]
    fn summary_counts_enabled_and_disabled() {
        let item = |id: &str, enabled: bool| Installed {
            id: id.to_string(),
            version: "1.0.0".to_string(),
            enabled,
            dir: PathBuf::from(id),
        };
        let items = vec![item("a", true), item("b", false)];
        assert_eq!(summary(&items), "2 plugin(s): 1 enabled, 1 disabled");
        assert_eq!(summary(&[]), "0 plugin(s): 0 enabled, 0 disabled");
    }

    #[test]
    fn versions_compare_numerically() {
        assert_eq!(version_cmp("1.2.0", "1.2"), Ordering::Equal);
        assert_eq!(version_cmp("1.10.0", "1.9.9"), Ordering::Greater);
        assert_eq!(version_cmp("v2", "1.9.9"), Ordering::Greater);
        assert_eq!(version_cmp("0.9", "1.0.0"), Ordering::Less);
    }
}
