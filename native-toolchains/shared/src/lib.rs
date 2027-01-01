//! Rust Studio native toolchains — shared source model and headless
//! language-server crate.
//!
//! This crate is the *distribution package* for the canonical implementation
//! that lives in `src/toolchain/` of the repository. It deliberately does not
//! contain a copy of the implementation: every module is wired here through a
//! `#[path]` include so the sources in `src/toolchain/` are the single source
//! of truth for the host crate, the plugin folders and this standalone build.
//!
//! Layout (all files canonical under `src/toolchain/`):
//! - `source`  — zero-based line/column source model (UTF-16 columns).
//! - `diag`    — shared diagnostics (severities, related info, LSP shape).
//! - `kotlin`  — Kotlin lexer, error-tolerant parser, symbol index.
//! - `java`    — Java lexer, error-tolerant parser, symbol index.
//! - `cpp`     — C/C++ lexer, error-tolerant parser, symbol index.
//! - `server`  — the headless LSP server shared by all three languages.

/// The canonical shared toolchain implementation from the repository root.
///
/// Relative-path modules are resolved as though this crate declared its own
/// `src/toolchain/` directory: the host crate includes the same files through
/// `#[path = "toolchain/mod.rs"] pub mod native_toolchain;` in `src/lib.rs`.
#[path = "../../../src/toolchain/mod.rs"]
mod toolchain;

pub use toolchain::*;
pub use toolchain::diag;
pub use toolchain::source;
pub use toolchain::kotlin;
pub use toolchain::java;
pub use toolchain::cpp;
pub use toolchain::server;
