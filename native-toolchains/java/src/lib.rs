//! Rust Studio native Java + Android language plugin.
//!
//! Facade crate: the canonical implementation (lexer, parser, symbol index,
//! headless LSP server) lives in `src/toolchain/` of the repository. This
//! crate wires the same sources through a `#[path]` include so the sources in
//! `src/toolchain/` are the single source of truth for the host crate, the
//! shared crate and this plugin.

#[path = "../../../src/toolchain/mod.rs"]
mod toolchain;

pub use toolchain::*;
pub use toolchain::diag;
pub use toolchain::source;
pub use toolchain::java;
pub use toolchain::server;
