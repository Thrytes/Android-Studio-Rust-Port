//! Rust Studio native additional language service.
//!
//! One shared server binary (`rstudio-lang-lsp`) serves every language profile
//! in [`languages`]. Each profile reuses the same framing, UTF-16 source
//! model, document lifecycle, incremental edits, diagnostics, symbols,
//! completion, hover, definition, references and formatting code in [`engine`]
//! and [`server`]. Language-specific knowledge is limited to the lexer syntax,
//! keyword table, declaration patterns and a few conservative diagnostics.

pub mod engine;
pub mod languages;
pub mod lexer;
pub mod protocol;
pub mod server;
pub mod types;

pub use languages::{
    detect, find_by_id, native_plugin_ids, plugin_manifest, plugin_spec, registry, PluginSpec,
    PLUGINS,
};

pub struct SelfCheck {
    pub ok: bool,
    pub languages: usize,
    pub plugins: usize,
    pub errors: Vec<String>,
}

/// Validate registry consistency and compile every symbol rule.
pub fn self_check() -> SelfCheck {
    let mut errors = Vec::new();
    for lang in registry() {
        let _ = engine::compiled(lang);
        if lang.extensions.is_empty() {
            errors.push(format!("{} has no extensions", lang.id));
        }
    }
    for spec in PLUGINS {
        let manifest = plugin_manifest(spec);
        if !manifest.contains("api = 305") || !manifest.contains("command = \"rstudio-lang-lsp\"") {
            errors.push(format!("{} manifest is incomplete", spec.catalog_id));
        }
        for lang in spec.languages {
            if find_by_id(lang).is_none() {
                errors.push(format!("{} references missing language {lang}", spec.catalog_id));
            }
        }
    }
    SelfCheck {
        ok: errors.is_empty(),
        languages: registry().len(),
        plugins: PLUGINS.len(),
        errors,
    }
}
