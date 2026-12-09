//! Test stand-in for a shell: echoes every stdin line back with a prefix and
//! exits on `exit`.

use std::io::{BufRead, Write};

fn main() {
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let _ = writeln!(out, "echo: {line}");
        let _ = out.flush();
        if line == "exit" {
            break;
        }
    }
}
