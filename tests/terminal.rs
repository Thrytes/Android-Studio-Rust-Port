//! Integration test for the Terminal tool window's process boundary, driven
//! by `fake-terminal` (a shell stand-in with no interactive console).

use rstudio::terminal::Terminal;
use std::process::Command;
use std::time::{Duration, Instant};

#[test]
fn terminal_roundtrips_a_command() {
    let root = std::env::temp_dir();
    let mut terminal =
        Terminal::start(Command::new(env!("CARGO_BIN_EXE_fake-terminal")), &root)
            .expect("fake-terminal should start");

    terminal.send("hello").unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut found = false;
    while Instant::now() < deadline {
        terminal.poll(10);
        if terminal.log().iter().any(|line| line.contains("echo: hello")) {
            found = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        found,
        "terminal output missing: {:?}",
        terminal.log().iter().collect::<Vec<_>>()
    );
}

#[test]
fn terminal_interrupt_and_stop_control_the_shell() {
    let root = std::env::temp_dir();
    let mut terminal =
        Terminal::start(Command::new(env!("CARGO_BIN_EXE_fake-terminal")), &root)
            .expect("fake-terminal should start");

    // Ctrl+C is accepted while the shell runs (0x03 on its stdin).
    terminal.interrupt().expect("interrupt while running");

    terminal.stop().expect("stop the shell");
    assert!(!terminal.is_running(), "stopped shell must be reaped");

    // A second interrupt has no shell to reach: an error, not a panic.
    assert!(terminal.interrupt().is_err());
}
