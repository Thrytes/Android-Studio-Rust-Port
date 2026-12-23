//! Plugin lifecycle management (RS-383).
//!
//! Rust Studio extensions are described by a small, line-oriented manifest:
//!
//! ```text
//! com.app.plugin 1.2.0 api=305 enabled
//! ```
//!
//! Each line carries an id, a version, the host API it was built against and
//! an optional enabled/disabled flag. The API number packs a major and a
//! minor as `<major> * 100 + <minor>` (so `305` is API 3.5); an extension is
//! only compatible with a host on the same major line. Nothing here executes
//! extension code: these are the pure decisions (install, disable, update,
//! discover) that the GUI and the extension host share.

/// Host plugin API version, packed as `<major> * 100 + <minor>` (3.5).
pub const HOST_PLUGIN_API: u32 = 305;

/// One installed or listed extension.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plugin {
    pub id: String,
    pub version: String,
    pub api: u32,
    pub enabled: bool,
}

/// The API number is `major * 100 + minor`, so dividing by 100 yields the
/// major line that a host and its extensions must agree on.
const API_MAJOR: u32 = 100;

/// Parse a manifest listing into plugins, in input order.
///
/// Blank lines, `#` comments and lines missing an id, version or `api=` are
/// skipped rather than failing the whole listing: one broken extension must
/// not hide the others. A line without an explicit flag is enabled, which is
/// the useful default for a freshly downloaded extension.
pub fn parse(text: &str) -> Vec<Plugin> {
    text.lines().filter_map(parse_line).collect()
}

/// Parse one manifest line, or `None` when it is not a valid entry.
fn parse_line(line: &str) -> Option<Plugin> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }

    let mut fields = line.split_whitespace();
    let id = fields.next()?.to_string();
    let version = fields.next()?.to_string();

    let mut api = None;
    let mut enabled = true;
    for field in fields {
        if let Some(value) = field.strip_prefix("api=") {
            api = Some(value.parse::<u32>().ok()?);
        } else if field == "enabled" {
            enabled = true;
        } else if field == "disabled" {
            enabled = false;
        }
        // Unknown fields are ignored so a newer manifest can still be read
        // by an older host.
    }

    Some(Plugin {
        id,
        version,
        api: api?,
        enabled,
    })
}

/// Whether `plugin` was built for the same API major line as `host_api`.
///
/// A minor difference is fine (3.0 host, 3.5 plugin); crossing the major line
/// is not, because entry points may have been removed or changed shape.
pub fn compatible(plugin: &Plugin, host_api: u32) -> bool {
    plugin.api / API_MAJOR == host_api / API_MAJOR
}

/// Install `plugin`, returning the new set.
///
/// Rejects a duplicate id and an extension from another API major line. The
/// installed set belongs to one host, so the new plugin must agree with every
/// plugin already installed; otherwise the host could be asked to serve two
/// incompatible APIs at once.
pub fn install(plugins: &[Plugin], plugin: Plugin) -> Result<Vec<Plugin>, String> {
    if plugin.id.trim().is_empty() {
        return Err("plugin id is empty".to_string());
    }
    if plugins.iter().any(|known| known.id == plugin.id) {
        return Err(format!("plugin '{}' is already installed", plugin.id));
    }
    if let Some(other) = plugins.iter().find(|known| !compatible(known, plugin.api)) {
        return Err(format!(
            "plugin '{}' targets API {}, installed '{}' targets API {}",
            plugin.id, plugin.api, other.id, other.api
        ));
    }

    let mut installed = plugins.to_vec();
    installed.push(plugin);
    Ok(installed)
}

/// Disable the plugin with `id`, leaving every other entry untouched.
///
/// An unknown id is not an error: the caller may race a removal from disk.
pub fn disable(plugins: &[Plugin], id: &str) -> Vec<Plugin> {
    plugins
        .iter()
        .map(|plugin| {
            if plugin.id == id {
                Plugin {
                    enabled: false,
                    ..plugin.clone()
                }
            } else {
                plugin.clone()
            }
        })
        .collect()
}

/// Replace the version of the installed plugin `id`.
///
/// The enabled flag and API stay as they are: an update is a new build of the
/// same extension, not a fresh install. An empty version is rejected because
/// it would leave the manifest unreadable on the next parse.
pub fn update(plugins: &[Plugin], id: &str, version: &str) -> Result<Vec<Plugin>, String> {
    if version.trim().is_empty() {
        return Err("version is empty".to_string());
    }

    let mut found = false;
    let updated = plugins
        .iter()
        .map(|plugin| {
            if plugin.id == id {
                found = true;
                Plugin {
                    version: version.to_string(),
                    ..plugin.clone()
                }
            } else {
                plugin.clone()
            }
        })
        .collect();

    if found {
        Ok(updated)
    } else {
        Err(format!("plugin '{id}' is not installed"))
    }
}

/// Ids from a manifest listing that are compatible with `host_api`.
///
/// Duplicates keep their first position so a listing that repeats a plugin
/// still renders one row per id.
pub fn discover(listing: &[String], host_api: u32) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for line in listing {
        if let Some(plugin) = parse_line(line) {
            if compatible(&plugin, host_api) && !ids.contains(&plugin.id) {
                ids.push(plugin.id);
            }
        }
    }
    ids
}

/// Serialize plugins back to the manifest form accepted by [`parse`].
///
/// The explicit enabled/disabled flag keeps the state visible to a human
/// reading the settings file.
pub fn to_text(plugins: &[Plugin]) -> String {
    plugins
        .iter()
        .map(|plugin| {
            format!(
                "{} {} api={}{}",
                plugin.id,
                plugin.version,
                plugin.api,
                if plugin.enabled {
                    " enabled"
                } else {
                    " disabled"
                }
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// One-line state of the installed set, e.g. `3 plugin(s), 2 enabled`.
pub fn summary(plugins: &[Plugin]) -> String {
    let enabled = plugins.iter().filter(|plugin| plugin.enabled).count();
    format!("{} plugin(s), {} enabled", plugins.len(), enabled)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plugin(id: &str, version: &str, api: u32, enabled: bool) -> Plugin {
        Plugin {
            id: id.to_string(),
            version: version.to_string(),
            api,
            enabled,
        }
    }

    #[test]
    fn parses_manifest_lines_and_flags() {
        let text = "\
# extensions
com.app.plugin 1.2.0 api=305 enabled
com.app.other 2.0.1 api=301 disabled
com.app.default 0.1.0 api=3
";
        let plugins = parse(text);

        assert_eq!(plugins.len(), 3);
        assert_eq!(plugins[0], plugin("com.app.plugin", "1.2.0", 305, true));
        assert_eq!(plugins[1], plugin("com.app.other", "2.0.1", 301, false));
        // No flag means enabled, and a bare api number is still an API line.
        assert_eq!(plugins[2], plugin("com.app.default", "0.1.0", 3, true));
    }

    #[test]
    fn parse_skips_broken_and_empty_lines() {
        let text = "\n\nnot-a-plugin\ncom.app.plugin 1.0.0\ncom.app.noapi 1.0.0 enabled\n";
        assert!(parse(text).is_empty());

        let text = "com.app.plugin 1.0.0 api=nope\ncom.app.good 1.0.0 api=300\n";
        let plugins = parse(text);
        assert_eq!(plugins.len(), 1);
        assert_eq!(plugins[0].id, "com.app.good");
    }

    #[test]
    fn compatibility_is_same_major_line() {
        assert!(compatible(&plugin("a", "1.0.0", 300, true), 305));
        assert!(compatible(&plugin("a", "1.0.0", 399, true), 300));
        assert!(!compatible(&plugin("a", "1.0.0", 400, true), 399));
        // Small numbers still compare as major 0.
        assert!(compatible(&plugin("a", "1.0.0", 3, true), 3));
        assert!(!compatible(&plugin("a", "1.0.0", 3, true), 100));
    }

    #[test]
    fn install_appends_a_compatible_plugin() {
        let installed = vec![plugin("a", "1.0.0", 300, true)];
        let next = install(&installed, plugin("b", "2.0.0", 305, true)).unwrap();

        assert_eq!(next.len(), 2);
        assert_eq!(next[1].id, "b");
        assert_eq!(installed.len(), 1, "the input set is not mutated");
    }

    #[test]
    fn install_rejects_duplicates() {
        let installed = vec![plugin("a", "1.0.0", 300, true)];
        let error = install(&installed, plugin("a", "2.0.0", 300, true)).unwrap_err();
        assert!(error.contains("already installed"), "{}", error);
    }

    #[test]
    fn install_rejects_another_api_major() {
        let installed = vec![plugin("a", "1.0.0", 300, true)];
        let error = install(&installed, plugin("b", "1.0.0", 400, true)).unwrap_err();
        assert!(error.contains("targets API 400"), "{}", error);
    }

    #[test]
    fn install_rejects_an_empty_id() {
        let error = install(&[], plugin("  ", "1.0.0", 300, true)).unwrap_err();
        assert!(error.contains("empty"), "{}", error);
    }

    #[test]
    fn disable_turns_off_only_the_named_plugin() {
        let plugins = vec![
            plugin("a", "1.0.0", 300, true),
            plugin("b", "1.0.0", 300, true),
        ];
        let disabled = disable(&plugins, "a");

        assert!(!disabled[0].enabled);
        assert!(disabled[1].enabled);
        assert_eq!(disabled.len(), 2);
    }

    #[test]
    fn disable_unknown_id_is_a_no_op() {
        let plugins = vec![plugin("a", "1.0.0", 300, true)];
        assert_eq!(disable(&plugins, "missing"), plugins);
    }

    #[test]
    fn update_replaces_the_version_and_keeps_the_flag() {
        let plugins = vec![
            plugin("a", "1.0.0", 300, true),
            plugin("b", "1.0.0", 300, false),
        ];
        let updated = update(&plugins, "b", "1.1.0").unwrap();

        assert_eq!(updated[1].version, "1.1.0");
        assert!(!updated[1].enabled);
        assert_eq!(updated[0].version, "1.0.0");
    }

    #[test]
    fn update_rejects_missing_plugins_and_empty_versions() {
        let plugins = vec![plugin("a", "1.0.0", 300, true)];
        assert!(update(&plugins, "missing", "2.0.0").is_err());
        assert!(update(&plugins, "a", " ").is_err());
    }

    #[test]
    fn discover_keeps_only_compatible_ids_once() {
        let listing = vec![
            "com.app.new 2.0.0 api=305".to_string(),
            "com.app.old 1.0.0 api=200".to_string(),
            "com.app.new 2.1.0 api=306".to_string(),
            "broken line".to_string(),
        ];
        assert_eq!(discover(&listing, 300), vec!["com.app.new".to_string()]);
    }

    #[test]
    fn text_round_trips_through_parse() {
        let plugins = vec![
            plugin("com.app.plugin", "1.2.0", 305, true),
            plugin("com.app.other", "2.0.1", 301, false),
        ];
        assert_eq!(parse(&to_text(&plugins)), plugins);
        assert_eq!(to_text(&[]), "");
    }

    #[test]
    fn summary_counts_installed_and_enabled() {
        let plugins = vec![
            plugin("a", "1.0.0", 300, true),
            plugin("b", "1.0.0", 300, false),
        ];
        assert_eq!(summary(&plugins), "2 plugin(s), 1 enabled");
        assert_eq!(summary(&[]), "0 plugin(s), 0 enabled");
    }

    #[test]
    fn host_plugin_api_packs_major_and_minor() {
        // The host is API 3.5, packed as major * 100 + minor.
        assert_eq!(HOST_PLUGIN_API, 3 * 100 + 5);
        assert_eq!(HOST_PLUGIN_API / 100, 3, "major line is the hundreds");
        assert_eq!(HOST_PLUGIN_API % 100, 5, "minor is the remainder");
    }

    #[test]
    fn compatibility_accepts_the_same_major_line_only() {
        // Any minor on the 3.x line is compatible, in either direction.
        assert!(compatible(
            &plugin("a", "1.0.0", 300, true),
            HOST_PLUGIN_API
        ));
        assert!(compatible(
            &plugin("a", "1.0.0", 399, true),
            HOST_PLUGIN_API
        ));
        assert!(compatible(
            &plugin("a", "1.0.0", HOST_PLUGIN_API, true),
            300
        ));
        // Crossing the major line is rejected in both directions.
        assert!(!compatible(
            &plugin("a", "1.0.0", 400, true),
            HOST_PLUGIN_API
        ));
        assert!(!compatible(
            &plugin("a", "1.0.0", 299, true),
            HOST_PLUGIN_API
        ));
        assert!(!compatible(
            &plugin("a", "1.0.0", HOST_PLUGIN_API, true),
            400
        ));
    }

    #[test]
    fn listing_lines_keep_the_enabled_flag() {
        let text = "\
com.app.default 1.0.0 api=305
com.app.on 1.0.0 api=305 enabled
com.app.off 1.0.0 api=305 disabled";
        let plugins = parse(text);

        assert_eq!(plugins.len(), 3);
        assert!(plugins[0].enabled, "no flag defaults to enabled");
        assert!(plugins[1].enabled);
        assert!(!plugins[2].enabled);

        // to_text writes the flag out explicitly and parse reads it back.
        let text = to_text(&plugins);
        assert!(text.contains("com.app.on 1.0.0 api=305 enabled"), "{text}");
        assert!(
            text.contains("com.app.off 1.0.0 api=305 disabled"),
            "{text}"
        );
        assert_eq!(parse(&text), plugins);
    }

    #[test]
    fn install_accepts_another_minor_on_the_same_major_line() {
        let installed = vec![plugin("a", "1.0.0", 300, true)];
        let next = install(&installed, plugin("b", "1.0.0", 399, true)).unwrap();

        assert_eq!(next.len(), 2);
        assert_eq!(next[1].api, 399);
    }

    #[test]
    fn install_errors_keep_the_set_unchanged() {
        let installed = vec![plugin("a", "1.0.0", 300, true)];

        let duplicate = install(&installed, plugin("a", "2.0.0", 300, false)).unwrap_err();
        assert!(duplicate.contains("'a'"), "{duplicate}");
        assert!(duplicate.contains("already installed"), "{duplicate}");

        let mismatch = install(&installed, plugin("b", "1.0.0", 400, true)).unwrap_err();
        assert!(mismatch.contains("'b'"), "{mismatch}");
        assert!(mismatch.contains("400"), "{mismatch}");
        assert!(mismatch.contains("'a'"), "{mismatch}");
        assert!(mismatch.contains("300"), "{mismatch}");

        assert_eq!(
            installed.len(),
            1,
            "a failed install does not mutate the set"
        );
    }

    #[test]
    fn discover_keeps_every_minor_on_the_host_major_line() {
        let listing = vec![
            "com.app.old 1.0.0 api=299".to_string(),
            "com.app.base 1.0.0 api=300".to_string(),
            "com.app.new 1.0.0 api=399".to_string(),
            "com.app.next 1.0.0 api=400".to_string(),
        ];
        assert_eq!(
            discover(&listing, HOST_PLUGIN_API),
            vec!["com.app.base".to_string(), "com.app.new".to_string()]
        );
    }

    #[test]
    fn update_keeps_the_disabled_marker() {
        let plugins = vec![plugin("a", "1.0.0", HOST_PLUGIN_API, false)];
        let updated = update(&plugins, "a", "2.0.0").unwrap();

        assert_eq!(updated[0], plugin("a", "2.0.0", HOST_PLUGIN_API, false));
        let text = to_text(&updated);
        assert!(text.contains("disabled"), "{text}");
        assert_eq!(parse(&text), updated);
    }
}
