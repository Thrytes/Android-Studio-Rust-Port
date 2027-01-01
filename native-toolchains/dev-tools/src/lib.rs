//! `rstudio-devtools`: Rust Studio's native shared CLI bundle for Batch C tools.

pub mod manifest;
pub mod tools;
pub mod util;

use std::fs;
use std::path::PathBuf;

/// Result of running the internal self-test across all 18 registered tools.
#[derive(Debug)]
pub struct SelfTestReport {
    pub ok: bool,
    pub tools: usize,
    pub errors: Vec<String>,
}

/// Smoke-test every registered tool against a clean temporary directory.
pub fn self_check() -> SelfTestReport {
    let dir: PathBuf = std::env::temp_dir().join(format!(
        "rstudio-devtools-selftest-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    if let Err(e) = fs::create_dir_all(&dir) {
        return SelfTestReport {
            ok: false,
            tools: manifest::TOOLS.len(),
            errors: vec![format!("temp dir: {e}")],
        };
    }

    let mut errors = Vec::new();
    for spec in manifest::TOOLS {
        let args = util::ToolArgs::parse(&[dir.to_string_lossy().to_string()]);
        match tools::dispatch(spec.subcommand, &args) {
            Some(Ok(_)) => {}
            Some(Err(err)) => errors.push(format!("{}: {err}", spec.catalog_id)),
            None => errors.push(format!(
                "{}: missing handler for subcommand {}",
                spec.catalog_id, spec.subcommand
            )),
        }
    }
    let _ = fs::remove_dir_all(&dir);

    SelfTestReport {
        ok: errors.is_empty(),
        tools: manifest::TOOLS.len(),
        errors,
    }
}
