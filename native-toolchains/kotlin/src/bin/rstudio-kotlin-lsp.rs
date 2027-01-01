//! Headless LSP server binary for the Kotlin + Compose plugin.
//!
//! Serves the whole toolchain (analysis + LSP) over Content-Length framed
//! stdio; Kotlin documents are the primary target and Compose annotations are
//! surfaced through hover, completion and code lenses.

use std::io;

fn main() -> io::Result<()> {
    let stdin = io::stdin();
    let mut stdout = io::stdout().lock();
    rstudio_kotlin_plugin::server::serve_stdio(stdin.lock(), &mut stdout)?;
    Ok(())
}
