//! Native file-languages language server binary (`rstudio-files`).
//!
//! Launched by the Rust Studio host as a hidden child process. Speaks JSON-RPC
//! over stdio with `Content-Length` framing. stdout is reserved for protocol
//! traffic; nothing else is ever printed there. All logic lives in the
//! `rstudio-files` library; this binary is just the stdio entry point.

fn main() -> std::io::Result<()> {
    rstudio_files::server::run_stdio()
}
