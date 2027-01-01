//! Standalone `dart-rust-lsp` executable.
//!
//! Depends only on `dart-syntax`, `dart-analysis`, and `serde_json` — never on
//! `egui`, `eframe`, `rfd`, or `openh264`.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(flag) = args.first().map(String::as_str) {
        match flag {
            "--version" | "-V" => {
                println!(
                    "{} {}",
                    dart_rust_lsp::SERVER_NAME,
                    dart_rust_lsp::SERVER_VERSION
                );
                return;
            }
            "--manifest" => {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&dart_rust_lsp::manifest_json())
                        .expect("manifest serializes")
                );
                return;
            }
            "--help" | "-h" => {
                println!(
                    "{} {} — native Rust Dart language server (stdio JSON-RPC LSP)\n\
                     \n\
                     Usage:\n\
                       {}              Run LSP server on stdin/stdout\n\
                       {} --version    Print server version\n\
                       {} --manifest   Print Rust Studio plugin metadata JSON\n\
                       {} --help       Show this help message",
                    dart_rust_lsp::SERVER_NAME,
                    dart_rust_lsp::SERVER_VERSION,
                    dart_rust_lsp::SERVER_NAME,
                    dart_rust_lsp::SERVER_NAME,
                    dart_rust_lsp::SERVER_NAME,
                    dart_rust_lsp::SERVER_NAME,
                );
                return;
            }
            _ => {}
        }
    }

    let code = dart_rust_lsp::run_stdio();
    std::process::exit(code);
}
