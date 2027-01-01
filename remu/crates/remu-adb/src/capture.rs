use std::{
    io::{self, Read},
    process::{Command, Output, Stdio},
    time::{Duration, Instant},
};
const LIMIT: u64 = 1024 * 1024;
fn drain(mut stream: impl Read) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    stream.by_ref().take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        io::copy(&mut stream, &mut io::sink())?;
        return Err(io::Error::other("OUTPUT_LIMIT"));
    }
    Ok(bytes)
}
/// Capture finite commands, draining both pipes even on overflow. For streams use inherited handles.
pub trait BoundedCommand {
    /// Retain at most one MiB per stream.
    fn bounded_output(&mut self) -> io::Result<Output>;
}
impl BoundedCommand for Command {
    fn bounded_output(&mut self) -> io::Result<Output> {
        capture(self, None, false)
    }
}
pub(super) fn capture(
    cmd: &mut Command,
    cancel: Option<&std::sync::atomic::AtomicBool>,
    snapshot: bool,
) -> io::Result<Output> {
    let cancelled = || cancel.is_some_and(|v| v.load(std::sync::atomic::Ordering::Acquire));
    if cancelled() {
        return Err(io::Error::other("CANCELLED"));
    }
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let out = child.stdout.take().unwrap();
    let err = child.stderr.take().unwrap();
    std::thread::scope(|scope| {
        let stdout = scope.spawn(|| drain(out));
        let stderr = scope.spawn(|| drain(err));
        let start = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if snapshot && start.elapsed() >= Duration::from_secs(2) {
                let _ = child.kill();
                break child.wait()?;
            }
            if cancelled() || start.elapsed() > Duration::from_secs(300) {
                let _ = child.kill();
                child.wait()?;
                if cancelled() {
                    return Err(io::Error::other("CANCELLED"));
                }
                return Err(io::Error::new(io::ErrorKind::TimedOut, "TIMEOUT"));
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        Ok(Output {
            status,
            stdout: stdout.join().unwrap()?,
            stderr: stderr.join().unwrap()?,
        })
    })
}
#[test]
fn drain_limits_and_consumes() {
    let mut s = io::repeat(1).take(LIMIT + 91);
    assert!(drain(&mut s).is_err());
    assert_eq!(s.limit(), 0);
    assert_eq!(drain(&b"ok"[..]).unwrap(), b"ok");
}
