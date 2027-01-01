//! Headless LSP server binary.
//!
//! Reads Content-Length framed JSON-RPC over stdio and replies on the same
//! streams. The server never spawns an external JVM, compiler or Gradle
//! process; it answers analysis requests from in-memory parse results.

use std::io;

fn main() -> io::Result<()> {
    let stdin = io::stdin();
    let mut stdout = io::stdout().lock();
    rstudio_toolchain::server::serve_stdio(stdin.lock(), &mut stdout)?;
    Ok(())
}
