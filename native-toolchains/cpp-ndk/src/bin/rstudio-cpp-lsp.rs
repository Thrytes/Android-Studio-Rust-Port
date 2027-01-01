//! Headless LSP server binary for the C++/NDK plugin.

use std::io;

fn main() -> io::Result<()> {
    let stdin = io::stdin();
    let mut stdout = io::stdout().lock();
    rstudio_cpp_ndk_plugin::server::serve_stdio(stdin.lock(), &mut stdout)?;
    Ok(())
}
