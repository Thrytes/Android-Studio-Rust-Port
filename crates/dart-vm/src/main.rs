//! `dart-rust` CLI binary for executing and disassembling Dart programs.

use std::env;
use std::fs;
use std::process;

use dart_vm::{compile_source, disassemble, Vm};

const VERSION: &str = "dart-rust 0.1.0";

fn print_help() {
    eprintln!(
        "\
{VERSION} — Rust-native Dart bytecode compiler & VM

USAGE:
    dart-rust run <file.dart>
    dart-rust --disasm <file.dart>
    dart-rust --version
    dart-rust --help
"
    );
}

fn read_file(path: &str) -> String {
    match fs::read_to_string(path) {
        Ok(content) => content,
        Err(err) => {
            eprintln!("error: failed to read '{path}': {err}");
            process::exit(1);
        }
    }
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() {
        print_help();
        process::exit(1);
    }

    match args[0].as_str() {
        "--version" | "-V" => {
            println!("{VERSION}");
        }
        "--help" | "-h" => {
            print_help();
        }
        "--disasm" => {
            let Some(path) = args.get(1) else {
                eprintln!("error: --disasm requires a <file.dart> argument");
                process::exit(1);
            };
            let src = read_file(path);
            match compile_source(&src) {
                Ok(program) => print!("{}", disassemble(&program)),
                Err(err) => {
                    eprintln!("Compile error: {err}");
                    process::exit(1);
                }
            }
        }
        "run" => {
            let Some(path) = args.get(1) else {
                eprintln!("error: 'run' requires a <file.dart> argument");
                process::exit(1);
            };
            let src = read_file(path);
            let program = match compile_source(&src) {
                Ok(p) => p,
                Err(err) => {
                    eprintln!("Compile error: {err}");
                    process::exit(1);
                }
            };
            let mut vm = Vm::new(program);
            match vm.run() {
                Ok(_) => {
                    for line in vm.take_stdout() {
                        println!("{line}");
                    }
                }
                Err(err) => {
                    for line in vm.take_stdout() {
                        println!("{line}");
                    }
                    eprint!("{err}");
                    process::exit(1);
                }
            }
        }
        other => {
            eprintln!("error: unknown command '{other}'");
            print_help();
            process::exit(1);
        }
    }
}
