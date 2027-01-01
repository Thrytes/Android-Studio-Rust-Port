//! `rstudio-devtools` CLI entry point.

use std::io::{self, Write};
use std::path::Path;

use rstudio_devtools::{manifest, self_check, tools, util};

fn print_usage() {
    eprintln!("rstudio-devtools {}", env!("CARGO_PKG_VERSION"));
    eprintln!("usage: rstudio-devtools [--version|--list|--emit-manifests DIR|--self-test]");
    eprintln!("       rstudio-devtools <tool> [--check|--fix|--json|--config PATH|--max-line-length N] [PATH...]");
    eprintln!("tools:");
    for spec in manifest::TOOLS {
        eprintln!("  {:<22} {}", spec.subcommand, spec.description);
    }
}

fn main() -> io::Result<()> {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let Some(first) = raw.first().map(String::as_str) else {
        print_usage();
        std::process::exit(2);
    };

    match first {
        "--version" | "-version" | "version" => {
            println!("rstudio-devtools {}", env!("CARGO_PKG_VERSION"));
            println!("tools: {}", manifest::TOOLS.len());
            Ok(())
        }
        "--help" | "-h" | "help" => {
            print_usage();
            Ok(())
        }
        "--list" | "--tools" => {
            for spec in manifest::TOOLS {
                println!("{} ({}): {}", spec.catalog_id, spec.subcommand, spec.description);
            }
            Ok(())
        }
        "--emit-manifests" => {
            let dir = raw.get(1).map(String::as_str).unwrap_or("manifests");
            let path = Path::new(dir);
            std::fs::create_dir_all(path)?;
            for spec in manifest::TOOLS {
                std::fs::write(
                    path.join(format!("{}.toml", spec.catalog_id)),
                    manifest::tool_manifest(spec),
                )?;
            }
            println!("wrote {} manifests to {}", manifest::TOOLS.len(), path.display());
            Ok(())
        }
        "--self-test" => {
            let report = self_check();
            if report.ok {
                println!("PASS: {} tools", report.tools);
                Ok(())
            } else {
                eprintln!("FAIL: {}", report.errors.join("; "));
                std::process::exit(1);
            }
        }
        subcommand => {
            let args = util::ToolArgs::parse(&raw[1..]);
            let Some(result) = tools::dispatch(subcommand, &args) else {
                eprintln!("unknown tool: {subcommand}");
                print_usage();
                std::process::exit(2);
            };
            match result {
                Ok(report) => {
                    let out = match args.output_format() {
                        util::OutputFormat::Json => report.format_json(),
                        util::OutputFormat::Text => report.format_text(),
                    };
                    io::stdout().write_all(out.as_bytes())?;
                    std::process::exit(report.status_code());
                }
                Err(err) => {
                    eprintln!("error: {err}");
                    std::process::exit(2);
                }
            }
        }
    }
}
