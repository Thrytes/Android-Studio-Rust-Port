//! `rstudio-lang-lsp` binary: stdio language server and manifest emitter.

use std::io;
use std::path::Path;

fn main() -> io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--version") => {
            println!("rstudio-lang-lsp {}", env!("CARGO_PKG_VERSION"));
            println!("languages: {}", rstudio_lang_lsp::languages::registry().len());
            println!("catalog plugins: {}", rstudio_lang_lsp::languages::PLUGINS.len());
            Ok(())
        }
        Some("--languages") => {
            for lang in rstudio_lang_lsp::languages::registry() {
                println!("{}: {}", lang.id, lang.extensions.join(","));
            }
            Ok(())
        }
        Some("--plugins") => {
            for spec in rstudio_lang_lsp::languages::PLUGINS {
                println!("{} -> {}", spec.catalog_id, spec.languages.join(","));
            }
            Ok(())
        }
        Some("--emit-manifests") => {
            let dir = args.get(1).map(String::as_str).unwrap_or("manifests");
            let path = Path::new(dir);
            std::fs::create_dir_all(path)?;
            for spec in rstudio_lang_lsp::languages::PLUGINS {
                std::fs::write(
                    path.join(format!("{}.toml", spec.catalog_id)),
                    rstudio_lang_lsp::languages::plugin_manifest(spec),
                )?;
            }
            println!(
                "wrote {} manifests to {}",
                rstudio_lang_lsp::languages::PLUGINS.len(),
                path.display()
            );
            Ok(())
        }
        Some("--emit-bundle") => {
            let path = args.get(1).map(String::as_str).unwrap_or("plugin.toml");
            std::fs::write(path, rstudio_lang_lsp::languages::bundle_manifest())?;
            println!("wrote bundle manifest to {path}");
            Ok(())
        }
        Some("--self-test") => {
            let report = rstudio_lang_lsp::self_check();
            if report.ok {
                println!("PASS: {} languages, {} plugins", report.languages, report.plugins);
                Ok(())
            } else {
                eprintln!("FAIL: {}", report.errors.join("; "));
                Err(io::Error::new(io::ErrorKind::Other, "self-test failed"))
            }
        }
        Some(other) => {
            eprintln!("unknown option: {other}");
            eprintln!("usage: rstudio-lang-lsp [--version|--languages|--plugins|--emit-manifests DIR|--self-test]");
            std::process::exit(2);
        }
        None => {
            let stdin = io::stdin();
            let stdout = io::stdout();
            rstudio_lang_lsp::server::run_stdio(stdin.lock(), stdout.lock())
        }
    }
}
