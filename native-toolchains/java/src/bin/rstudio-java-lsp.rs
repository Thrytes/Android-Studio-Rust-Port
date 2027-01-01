//! Headless LSP server binary for the Java + Android plugin.

use std::io;

fn main() -> io::Result<()> {
    let stdin = io::stdin();
    let mut stdout = io::stdout().lock();
    rstudio_java_plugin::server::serve_stdio(stdin.lock(), &mut stdout)?;
    Ok(())
}
