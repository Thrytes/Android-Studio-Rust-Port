//! Rust Studio native Kotlin + Compose language plugin.
//!
//! Facade crate: the canonical implementation (lexer, parser, symbol index,
//! headless LSP server) lives in `src/toolchain/` of the repository. This
//! crate wires the same sources through a `#[path]` include so the sources in
//! `src/toolchain/` are the single source of truth for the host crate, the
//! shared crate and this plugin.
//!
//! Re-exports: [`toolchain::kotlin`] (analysis), [`toolchain::server`] (LSP),
//! [`toolchain::diag`], [`toolchain::source`].

#[path = "../../../src/toolchain/mod.rs"]
mod toolchain;

pub use toolchain::*;
pub use toolchain::diag;
pub use toolchain::source;
pub use toolchain::kotlin;
pub use toolchain::server;
