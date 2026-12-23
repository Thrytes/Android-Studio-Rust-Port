//! Integration test for the Terminal tool window's process boundary, driven
//! by `fake-terminal` (a shell stand-in with no interactive console).

use rstudio::terminal::Terminal;
use std::process::Command;
use std::time::{Duration, Instant};

#[test]
fn terminal_roundtrips_a_command() {
    let root = std::env::temp_dir();
    let mut terminal = Terminal::start(Command::new(env!("CARGO_BIN_EXE_fake-terminal")), &root)
        .expect("fake-terminal should start");

    terminal.send("hello").unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut found = false;
    while Instant::now() < deadline {
        terminal.poll(10);
        if terminal
            .log()
            .iter()
            .any(|line| line.contains("echo: hello"))
        {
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
    let mut terminal = Terminal::start(Command::new(env!("CARGO_BIN_EXE_fake-terminal")), &root)
        .expect("fake-terminal should start");

    // Ctrl+C is accepted while the shell runs (0x03 on its stdin).
    terminal.interrupt().expect("interrupt while running");

    terminal.stop().expect("stop the shell");
    assert!(!terminal.is_running(), "stopped shell must be reaped");

    // A second interrupt has no shell to reach: an error, not a panic.
    assert!(terminal.interrupt().is_err());
}

/// Poll until `predicate` holds or `seconds` elapse; returns whether it held.
fn wait_for(
    terminal: &mut Terminal,
    seconds: u64,
    mut predicate: impl FnMut(&Terminal) -> bool,
) -> bool {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    loop {
        terminal.poll(100);
        if predicate(terminal) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Poll until the child has exited or `seconds` elapse; returns whether it did.
fn wait_until_exited(terminal: &mut Terminal, seconds: u64) -> bool {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    while Instant::now() < deadline {
        if !terminal.is_running() {
            terminal.poll(100);
            return true;
        }
        terminal.poll(100);
        std::thread::sleep(Duration::from_millis(10));
    }
    !terminal.is_running()
}

#[test]
fn terminal_streams_output_line_by_line() {
    let root = std::env::temp_dir();
    let mut terminal = Terminal::start(Command::new(env!("CARGO_BIN_EXE_fake-terminal")), &root)
        .expect("fake-terminal should start");

    for line in ["one", "two", "three"] {
        terminal.send(line).unwrap();
    }

    let wanted = ["echo: one", "echo: two", "echo: three"];
    let seen = wait_for(&mut terminal, 10, |terminal| {
        wanted
            .iter()
            .all(|want| terminal.log().iter().any(|line| line == want))
    });
    assert!(
        seen,
        "terminal output missing: {:?}",
        terminal.log().iter().collect::<Vec<_>>()
    );
    // One line per input, in the order the shell wrote them.
    let echoed: Vec<&str> = terminal
        .log()
        .iter()
        .map(String::as_str)
        .filter(|line| line.starts_with("echo: "))
        .collect();
    assert_eq!(echoed, wanted.to_vec());
}

#[test]
fn interrupt_exits_the_child_and_is_reported_stopped() {
    let root = std::env::temp_dir();
    // `pause` blocks on stdin and exits as soon as it reads the Ctrl+C byte,
    // so the interrupt really reaches the child instead of being ignored.
    let mut command = Command::new("cmd.exe");
    command.args(["/C", "pause"]);
    let mut terminal = Terminal::start(command, &root).expect("cmd should start");
    assert!(terminal.is_running());

    terminal.interrupt().expect("interrupt while running");

    assert!(
        wait_until_exited(&mut terminal, 10),
        "child survived the interrupt"
    );
    assert!(
        wait_for(&mut terminal, 10, |terminal| terminal
            .log()
            .iter()
            .any(|line| line.contains("Press any key"))),
        "child output missing: {:?}",
        terminal.log().iter().collect::<Vec<_>>()
    );
    // The terminal reports the exit honestly: another interrupt has no target.
    let error = terminal
        .interrupt()
        .expect_err("interrupt after the child exited must fail");
    assert!(error.contains("not running"), "unexpected error: {error}");
}

#[test]
fn a_second_command_runs_after_an_interrupt() {
    let root = std::env::temp_dir();
    let mut first = Terminal::start(
        {
            let mut command = Command::new("cmd.exe");
            command.args(["/C", "pause"]);
            command
        },
        &root,
    )
    .expect("cmd should start");
    first.interrupt().expect("interrupt while running");
    assert!(
        wait_until_exited(&mut first, 10),
        "interrupt left cmd running"
    );
    drop(first);

    // The next command gets a fresh, working process boundary.
    let mut second = Terminal::start(Command::new(env!("CARGO_BIN_EXE_fake-terminal")), &root)
        .expect("fake-terminal should start");
    second.send("again").unwrap();
    let seen = wait_for(&mut second, 10, |terminal| {
        terminal.log().iter().any(|line| line == "echo: again")
    });
    assert!(
        seen,
        "second command produced no output: {:?}",
        second.log().iter().collect::<Vec<_>>()
    );
}
