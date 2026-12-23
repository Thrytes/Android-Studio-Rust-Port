//! Output readers must survive bytes that are not valid UTF-8.
//!
//! Windows build tools and logcat print localized text in the console code
//! page. One undecodable byte used to end the reader, hiding the real compiler
//! error. These tests use local stand-in processes only: no Gradle, no device.
//!
//! `fake-gradle` writes a valid line, an invalid byte, then a final error on
//! both streams and exits 3. `fake-adb` does the same for `logcat`.

#![cfg(windows)]

use std::fs;
use std::io::{BufReader, Read};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use rstudio::adb::LogcatStream;

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "rstudio-output-{}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::SeqCst),
        name
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn a_bad_byte_does_not_hide_the_final_build_error_or_allow_deployment() {
    let project = scratch("build");
    // The wrapper is the stand-in build tool; it never builds anything.
    let wrapper = format!(
        "@echo off\r\n\"{}\"\r\nexit /b 3\r\n",
        env!("CARGO_BIN_EXE_fake-gradle")
    );
    fs::write(project.join("gradlew.bat"), wrapper).unwrap();
    let adb_log = project.join("adb.log");

    let out = Command::new(env!("CARGO_BIN_EXE_rstudio"))
        .arg("run")
        .arg("--project")
        .arg(&project)
        .arg("--task")
        .arg(":app:assembleDebug")
        .arg("--adb")
        .arg(env!("CARGO_BIN_EXE_fake-adb"))
        .env("FAKE_ADB_LOG", &adb_log)
        .output()
        .expect("rstudio should run");

    assert_eq!(out.status.code(), Some(1), "a failed build must exit 1");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    let all = format!("{stdout}\n{stderr}");

    assert!(
        all.contains("FINAL: stdout compiler error"),
        "the final stdout error was lost:\n{all}"
    );
    assert!(
        all.contains("FINAL: stderr compiler error"),
        "the final stderr error was lost:\n{all}"
    );
    assert!(
        all.contains('\u{FFFD}'),
        "the invalid line should be decoded with a replacement character:\n{all}"
    );
    assert!(
        all.contains("Gradle build failed"),
        "the failure reason should still be reported:\n{all}"
    );
    assert!(
        !adb_log.exists(),
        "a failed build must not reach adb: {:?}",
        fs::read_to_string(&adb_log)
    );

    let _ = fs::remove_dir_all(&project);
}

#[test]
fn logcat_keeps_reading_after_an_invalid_utf8_line() {
    let adb = PathBuf::from(env!("CARGO_BIN_EXE_fake-adb"));
    let mut stream = LogcatStream::start(&adb, "FAKE0001").expect("logcat should start");

    let start = Instant::now();
    let mut lines: Vec<String> = Vec::new();
    while start.elapsed() < Duration::from_secs(10) {
        lines.extend(stream.poll(64));
        if lines.iter().any(|l| l.contains("FINAL: logcat error")) {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    stream.stop();

    assert!(
        lines.iter().any(|l| l.contains("valid log line")),
        "the valid line before the bad byte was lost: {lines:?}"
    );
    assert!(
        lines.iter().any(|l| l.contains('\u{FFFD}')),
        "the invalid line should be shown with a replacement character: {lines:?}"
    );
    assert!(
        lines.iter().any(|l| l.contains("FINAL: logcat error")),
        "reading stopped at the invalid byte, losing the final error: {lines:?}"
    );
}

// ------------------------------------------------- stream pipeline regressions

/// A console program started without a visible window.
fn hidden(program: &str) -> Command {
    use std::os::windows::process::CommandExt;
    let mut command = Command::new(program);
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    command
}

/// `cmd /C type <name>` in `dir`, with stdout piped.
fn spawn_type(dir: &std::path::Path, name: &str) -> Child {
    hidden("cmd")
        .arg("/C")
        .arg("type")
        .arg(name)
        .current_dir(dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("type starts")
}

/// Read a child's stdout, failing instead of hanging forever.
fn read_stdout(child: &mut Child) -> Vec<String> {
    let stdout = child.stdout.take().expect("piped stdout");
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let lines: Vec<String> = rstudio::lines::lossy_lines(BufReader::new(stdout))
            .map(|line| line.expect("stdout reads"))
            .collect();
        let _ = tx.send(lines);
    });
    match rx.recv_timeout(Duration::from_secs(10)) {
        Ok(lines) => {
            let _ = child.wait();
            lines
        }
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the output reader did not finish within the timeout");
        }
    }
}

#[test]
fn hidden_child_invalid_utf8_keeps_content_and_continues() {
    let dir = scratch("invalid-utf8");
    fs::write(
        dir.join("mixed.bin"),
        b"first\r\nbroken \xFF\xFE here\r\nFINAL error\r\n",
    )
    .unwrap();

    let mut child = spawn_type(&dir, "mixed.bin");
    let lines = read_stdout(&mut child);

    assert_eq!(lines.len(), 3, "{lines:?}");
    assert_eq!(lines[0], "first");
    assert!(
        lines[1].contains("broken") && lines[1].contains('\u{FFFD}'),
        "lossy decode: {:?}",
        lines[1]
    );
    assert_eq!(lines[2], "FINAL error");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn hidden_child_crlf_lines_are_split_without_carriage_returns() {
    let dir = scratch("crlf");
    fs::write(dir.join("windows.txt"), b"alpha\r\nbeta\r\n").unwrap();

    let mut child = spawn_type(&dir, "windows.txt");
    assert_eq!(read_stdout(&mut child), vec!["alpha", "beta"]);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn hidden_child_long_line_without_newline_arrives_whole() {
    let dir = scratch("long-line");
    let payload = "a".repeat(200_000);
    fs::write(dir.join("long.txt"), &payload).unwrap();

    let mut child = spawn_type(&dir, "long.txt");
    let lines = read_stdout(&mut child);

    assert_eq!(lines.len(), 1, "one line expected, got {}", lines.len());
    assert_eq!(lines[0].chars().count(), 200_000);
    assert_eq!(lines[0], payload);

    let _ = fs::remove_dir_all(&dir);
}

/// Drain one stream to a string and send it back tagged.
fn read_stream(name: &str, stream: impl Read + Send + 'static, tx: mpsc::Sender<(String, String)>) {
    let text = rstudio::lines::lossy_lines(BufReader::new(stream))
        .map(|line| line.expect("stream reads"))
        .collect::<Vec<_>>()
        .join("\n");
    let _ = tx.send((name.to_string(), text));
}

#[test]
fn interleaved_stdout_and_stderr_do_not_deadlock() {
    let dir = scratch("interleaved");
    // Both streams are larger than a pipe buffer: a single reader would block
    // the child while it writes the other stream.
    fs::write(dir.join("out.txt"), format!("{}\n", "O".repeat(100_000))).unwrap();
    fs::write(dir.join("err.txt"), format!("{}\n", "E".repeat(100_000))).unwrap();
    fs::write(
        dir.join("run.bat"),
        "@echo off\r\ntype out.txt\r\ntype err.txt 1>&2\r\necho FINAL-OUT\r\necho FINAL-ERR 1>&2\r\n",
    )
    .unwrap();

    let mut child = hidden("cmd")
        .arg("/C")
        .arg("run.bat")
        .current_dir(&dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("batch starts");

    let (tx, rx) = mpsc::channel();
    let mut readers = Vec::new();
    if let Some(stdout) = child.stdout.take() {
        let tx = tx.clone();
        readers.push(thread::spawn(move || read_stream("stdout", stdout, tx)));
    }
    if let Some(stderr) = child.stderr.take() {
        let tx = tx.clone();
        readers.push(thread::spawn(move || read_stream("stderr", stderr, tx)));
    }
    drop(tx);

    let mut received: Vec<(String, String)> = Vec::new();
    for _ in 0..2 {
        match rx.recv_timeout(Duration::from_secs(15)) {
            Ok(item) => received.push(item),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("a stream reader deadlocked");
            }
        }
    }
    assert!(child.wait().unwrap().success());
    for reader in readers {
        reader.join().unwrap();
    }

    let stdout = &received
        .iter()
        .find(|(name, _)| name == "stdout")
        .expect("stdout was read")
        .1;
    let stderr = &received
        .iter()
        .find(|(name, _)| name == "stderr")
        .expect("stderr was read")
        .1;
    // Both streams arrived in full, not just their first pipe buffer.
    assert!(
        stdout.len() > 100_000,
        "stdout truncated at {}",
        stdout.len()
    );
    assert!(
        stderr.len() > 100_000,
        "stderr truncated at {}",
        stderr.len()
    );
    assert!(stdout.starts_with("OOOO"));
    assert!(stderr.starts_with("EEEE"));
    assert!(stdout.contains("FINAL-OUT"));
    assert!(stderr.contains("FINAL-ERR"));

    let _ = fs::remove_dir_all(&dir);
}
