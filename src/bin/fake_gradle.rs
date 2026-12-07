//! Test-only stand-in for a Gradle build that prints awkward output.
//!
//! It emits a valid line, a line containing an invalid UTF-8 byte (what a
//! localized Windows tool can print), and a final compiler error, on both
//! streams, then exits non-zero. Used to prove the readers do not stop at the
//! bad byte.

use std::io::Write;

fn main() {
    let mut out = std::io::stdout();
    let _ = out.write_all(b"valid stdout line\n");
    let _ = out.write_all(b"localized \xFF stdout text\n");
    let _ = out.write_all(b"FINAL: stdout compiler error\n");
    let _ = out.flush();

    let mut err = std::io::stderr();
    let _ = err.write_all(b"valid stderr line\n");
    let _ = err.write_all(b"localized \xFE stderr text\n");
    let _ = err.write_all(b"FINAL: stderr compiler error\n");
    let _ = err.flush();

    std::process::exit(3);
}
