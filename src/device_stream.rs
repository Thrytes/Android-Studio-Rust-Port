//! Embedded mirroring session: runs the scrcpy server in raw-stream mode and
//! decodes H.264 frames in a worker thread.
//!
//! The server is started with `raw_stream=true`, so the video socket carries
//! plain Annex-B H.264 with no scrcpy packet headers - the decoder consumes it
//! directly. Frames land in a one-slot mailbox: the renderer always gets the
//! newest frame and stale ones are dropped, never queued into latency.

use std::io::Read;
use std::net::TcpStream;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use crate::video_decode::{VideoDecoder, VideoFrame};

pub struct MirrorStream {
    latest: Arc<Mutex<Option<VideoFrame>>>,
    stop: Arc<AtomicBool>,
    decoded: Arc<AtomicU64>,
    dropped: Arc<AtomicU64>,
}

impl MirrorStream {
    /// Push the server, start it in raw-stream mode and begin decoding.
    /// Returns immediately; failures arrive through the mailbox as errors.
    pub fn start(adb: &Path, serial: &str, scrcpy_exe: &Path) -> Result<Self, String> {
        let server_jar = scrcpy_exe
            .parent()
            .map(|dir| dir.join("scrcpy-server"))
            .filter(|path| path.is_file())
            .ok_or_else(|| {
                format!(
                    "scrcpy-server not found next to {}",
                    scrcpy_exe.display()
                )
            })?;
        let version = full_version(scrcpy_exe)?;
        let port = free_port()?;

        run_adb(
            adb,
            &[
                "-s",
                serial,
                "push",
                &server_jar.to_string_lossy(),
                "/data/local/tmp/scrcpy-server.jar",
            ],
        )?;
        run_adb(
            adb,
            &[
                "-s",
                serial,
                "forward",
                &format!("tcp:{port}"),
                "localabstract:scrcpy",
            ],
        )?;

        let mut server_command = Command::new(adb);
        server_command
            .args([
                "-s",
                serial,
                "shell",
                &format!(
                    "CLASSPATH=/data/local/tmp/scrcpy-server.jar app_process / \
                     com.genymobile.scrcpy.Server {version} scid=00000000 log_level=info \
                     audio=false control=false cleanup=true raw_stream=true max_size=1920"
                ),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        crate::processext::hide_window(&mut server_command);
        let mut server = server_command
            .spawn()
            .map_err(|e| format!("could not start scrcpy server: {e}"))?;

        let latest: Arc<Mutex<Option<VideoFrame>>> = Arc::default();
        let stop = Arc::new(AtomicBool::new(false));
        let decoded = Arc::new(AtomicU64::new(0));
        let dropped = Arc::new(AtomicU64::new(0));

        {
            let latest = Arc::clone(&latest);
            let stop = Arc::clone(&stop);
            let decoded = Arc::clone(&decoded);
            let dropped = Arc::clone(&dropped);
            thread::spawn(move || {
                decode_loop(port, &stop, &latest, &decoded, &dropped);
                let _ = server.kill();
                let _ = server.wait();
            });
        }

        Ok(Self {
            latest,
            stop,
            decoded,
            dropped,
        })
    }

    /// Take the newest decoded frame, if one arrived since the last call.
    pub fn take_frame(&self) -> Option<VideoFrame> {
        self.latest.lock().ok().and_then(|mut slot| slot.take())
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    pub fn decoded(&self) -> u64 {
        self.decoded.load(Ordering::Relaxed)
    }

    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }
}

impl Drop for MirrorStream {
    fn drop(&mut self) {
        self.stop();
    }
}

fn decode_loop(
    port: u16,
    stop: &AtomicBool,
    latest: &Mutex<Option<VideoFrame>>,
    decoded: &AtomicU64,
    dropped: &AtomicU64,
) {
    let mut stream = None;
    // The server connects after the client does; retry briefly instead of
    // failing on the first race.
    for _ in 0..50 {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        match TcpStream::connect(("127.0.0.1", port)) {
            Ok(connected) => {
                stream = Some(connected);
                break;
            }
            Err(_) => thread::sleep(Duration::from_millis(100)),
        }
    }
    let Some(mut stream) = stream else {
        return;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));

    let Ok(mut decoder) = VideoDecoder::new() else {
        return;
    };
    let mut buffer = [0u8; 1 << 16];
    let mut pending: Vec<u8> = Vec::new();
    while !stop.load(Ordering::Relaxed) {
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => {
                pending.extend_from_slice(&buffer[..count]);
                while let Some(nal) = next_nal(&mut pending) {
                    match decoder.decode(&nal) {
                        Ok(Some(frame)) => {
                            decoded.fetch_add(1, Ordering::Relaxed);
                            if let Ok(mut slot) = latest.lock() {
                                if slot.replace(frame).is_some() {
                                    dropped.fetch_add(1, Ordering::Relaxed);
                                }
                            }
                        }
                        Ok(None) => {}
                        Err(_) => return,
                    }
                }
            }
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(_) => break,
        }
    }
}

/// Split one Annex-B NAL unit off the front of `buffer`, if a complete one is
/// present. Bytes before the first start code are discarded, and the unit is
/// returned with a canonical 4-byte start code.
pub fn next_nal(buffer: &mut Vec<u8>) -> Option<Vec<u8>> {
    let first = start_code(buffer, 0)?;
    let second = start_code(buffer, first + 3)?;
    let mut drained: Vec<u8> = buffer.drain(..second).collect();
    // A 4-byte start code is detected at its last three bytes, so the leading
    // zero of the NEXT code would otherwise stick to this NAL's tail.
    while drained.last() == Some(&0) {
        drained.pop();
    }
    let mut nal = vec![0, 0, 0, 1];
    nal.extend_from_slice(&drained[first + 3..]);
    Some(nal)
}

/// Index of the next `00 00 01` at or after `from`.
fn start_code(bytes: &[u8], from: usize) -> Option<usize> {
    let mut index = from;
    while index + 2 < bytes.len() {
        if bytes[index] == 0 && bytes[index + 1] == 0 && bytes[index + 2] == 1 {
            return Some(index);
        }
        index += 1;
    }
    None
}

fn free_port() -> Result<u16, String> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))
        .map_err(|e| format!("could not reserve a port: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("could not read the reserved port: {e}"))?
        .port();
    drop(listener);
    Ok(port)
}

/// The full version token scrcpy prints, which the server requires exactly.
pub fn parse_full_version(output: &str) -> Option<String> {
    for line in output.lines() {
        if let Some(rest) = line.trim().strip_prefix("scrcpy ") {
            let version = rest.split_whitespace().next().unwrap_or("");
            if version.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                return Some(version.to_string());
            }
        }
    }
    None
}

fn full_version(scrcpy: &Path) -> Result<String, String> {
    let mut command = Command::new(scrcpy);
    command.arg("--version");
    crate::processext::hide_window(&mut command);
    let output = command
        .output()
        .map_err(|e| format!("could not run scrcpy: {e}"))?;
    let text = String::from_utf8_lossy(&output.stdout);
    parse_full_version(&text).ok_or_else(|| "could not read the scrcpy version".to_string())
}

fn run_adb(adb: &Path, args: &[&str]) -> Result<(), String> {
    let mut command = Command::new(adb);
    command.args(args);
    crate::processext::hide_window(&mut command);
    let output = command
        .output()
        .map_err(|e| format!("could not run adb: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "adb {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nals_split_on_start_codes() {
        // Two NALs with 3-byte and 4-byte start codes.
        let mut buffer = vec![0, 0, 0, 1, 0x67, 0x11, 0, 0, 1, 0x68, 0x22];
        let first = next_nal(&mut buffer).unwrap();
        assert_eq!(first, vec![0, 0, 0, 1, 0x67, 0x11]);
        // The second NAL has no following start code yet.
        assert!(next_nal(&mut buffer).is_none());
        buffer.extend_from_slice(&[0, 0, 0, 1, 0x65]);
        let second = next_nal(&mut buffer).unwrap();
        assert_eq!(second, vec![0, 0, 0, 1, 0x68, 0x22]);
    }

    #[test]
    fn nals_skip_leading_garbage() {
        let mut buffer = vec![0xAA, 0xBB, 0, 0, 1, 0x67, 0, 0, 1, 0x68];
        let first = next_nal(&mut buffer).unwrap();
        assert_eq!(first, vec![0, 0, 0, 1, 0x67]);
    }

    #[test]
    fn version_parses_from_scrcpy_banner() {
        let banner = "scrcpy 5.0.1 <https://github.com/Genymobile/scrcpy>\n\nDependencies...";
        assert_eq!(parse_full_version(banner).as_deref(), Some("5.0.1"));
        assert_eq!(parse_full_version("no banner"), None);
        assert_eq!(parse_full_version("scrcpy unknown"), None);
    }
}
