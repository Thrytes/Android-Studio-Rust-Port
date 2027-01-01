//! Standalone Dart Language Server Protocol (LSP) library and stdio runner.

pub mod lsp_server;

pub use lsp_server::{
    manifest_json, path_to_uri, read_message, run_stdio, uri_to_path, Server, SERVER_NAME,
    SERVER_VERSION,
};
