//! One-APK sharing over the local network for testers.
//!
//! A share session exposes exactly one token URL and streams only the APK it was
//! created with. The token is a short-lived credential, so request parsing
//! rejects traversal, queries, absolute-form targets and every method except
//! `GET` before the file system is touched.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{IpAddr, Ipv4Addr, TcpListener, TcpStream, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const HEX: &[u8; 16] = b"0123456789abcdef";
const MAX_REQUEST_LINE: u64 = 8 * 1024;
const NOT_FOUND_BODY: &[u8] = b"not found\n";

/// SHA-256 of `bytes`, as 64 lowercase hex characters.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = sha256_digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

/// Deterministic 32-character lowercase hex token for a seed.
///
/// Callers seed this from time and process data. Xorshift has a zero fixed
/// point, so the seed is folded with a nonzero constant and a zero state is
/// replaced rather than producing an all-zero token.
pub fn token(seed: u64) -> String {
    let mut state = seed ^ 0x9e37_79b9_7f4a_7c15;
    if state == 0 {
        state = 0xa5a5_5a5a_1234_5678;
    }
    let high = xorshift64(&mut state);
    let low = xorshift64(&mut state);
    format!("{high:016x}{low:016x}")
}

/// URL a tester can open for this token.
pub fn share_url(base: &str, token: &str) -> String {
    format!("http://{}/{token}.apk", base.trim_end_matches('/'))
}

/// Return the accepted path from a `GET /<token>.apk HTTP/1.1` request line.
///
/// The returned slice borrows from `request_line`; anything that is not exactly
/// this origin-form path, with the right method, version and token, is rejected.
pub fn request_path<'a>(request_line: &'a str, token: &str) -> Option<&'a str> {
    let line = request_line
        .strip_suffix("\r\n")
        .or_else(|| request_line.strip_suffix('\n'))
        .unwrap_or(request_line);
    // Control characters have no place in a request line and make it easy to
    // smuggle a second line past a caller that only trims whitespace.
    if line.bytes().any(|byte| byte < 0x20 || byte == 0x7f) {
        return None;
    }
    if !token_is_path_safe(token) {
        return None;
    }

    let mut parts = line.split(' ');
    let method = parts.next()?;
    let target = parts.next()?;
    let version = parts.next()?;
    if parts.next().is_some() || method != "GET" || version != "HTTP/1.1" {
        return None;
    }

    // Only origin-form targets are accepted. `//host/...` is network-path form
    // and an absolute URI does not start with `/` at all.
    if !target.starts_with('/') || target.starts_with("//") {
        return None;
    }
    if target.contains("..")
        || target.contains('?')
        || target.contains('#')
        || target.contains('\\')
    {
        return None;
    }

    let name = target.strip_prefix('/')?.strip_suffix(".apk")?;
    if name != token {
        return None;
    }
    Some(target)
}

/// One APK offer: the credential, the file and its lifetime.
#[derive(Debug, Clone)]
pub struct ShareSession {
    pub token: String,
    pub apk: PathBuf,
    pub sha256: String,
    pub expires_at: u64,
    pub single_use: bool,
    pub downloads: u32,
}

/// Whether a session has reached its deadline.
pub fn is_expired(session: &ShareSession, now: u64) -> bool {
    now >= session.expires_at
}

/// Background HTTP server for one share session.
pub struct ShareServer {
    base: String,
    stop_flag: Arc<AtomicBool>,
    downloads: Arc<AtomicU32>,
    thread: Option<JoinHandle<()>>,
}

impl ShareServer {
    /// Bind an ephemeral port on every interface and start serving.
    pub fn start(session: ShareSession) -> Result<ShareServer, String> {
        if !token_is_path_safe(&session.token) {
            return Err("share token is not a safe path segment".to_string());
        }
        let metadata = fs::metadata(&session.apk)
            .map_err(|err| format!("cannot read APK {}: {err}", session.apk.display()))?;
        if !metadata.is_file() {
            return Err(format!("APK path is not a file: {}", session.apk.display()));
        }

        let listener = TcpListener::bind("0.0.0.0:0")
            .map_err(|err| format!("cannot bind share server: {err}"))?;
        let addr = listener
            .local_addr()
            .map_err(|err| format!("cannot read share server address: {err}"))?;
        // Nonblocking accept lets the worker notice the stop flag without a
        // wake-up connection or a blocking join.
        listener
            .set_nonblocking(true)
            .map_err(|err| format!("cannot configure share server: {err}"))?;

        let base = format!("http://{}:{}", advertised_ip(), addr.port());
        let stop_flag = Arc::new(AtomicBool::new(false));
        let downloads = Arc::new(AtomicU32::new(session.downloads));
        let worker_stop = Arc::clone(&stop_flag);
        let worker_downloads = Arc::clone(&downloads);

        let thread = thread::Builder::new()
            .name("apk-share".to_string())
            .spawn(move || serve(listener, session, worker_downloads, worker_stop))
            .map_err(|err| format!("cannot start share server: {err}"))?;

        Ok(ShareServer {
            base,
            stop_flag,
            downloads,
            thread: Some(thread),
        })
    }

    /// Address testers should open; the token path is appended separately.
    pub fn base_url(&self) -> String {
        self.base.clone()
    }

    /// Ask the worker to finish and wait for the listener to be closed.
    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }

    /// Number of APK responses started by this server.
    pub fn downloads(&self) -> u32 {
        self.downloads.load(Ordering::SeqCst)
    }
}

impl Drop for ShareServer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn xorshift64(state: &mut u64) -> u64 {
    let mut value = *state;
    value ^= value << 13;
    value ^= value >> 7;
    value ^= value << 17;
    *state = value;
    value
}

fn token_is_path_safe(token: &str) -> bool {
    !token.is_empty()
        && token != "."
        && !token.contains("..")
        && !token
            .chars()
            .any(|ch| matches!(ch, '/' | '\\' | '?' | '#') || ch.is_control() || ch.is_whitespace())
}

fn advertised_ip() -> IpAddr {
    // Binding all interfaces gives no usable URL. A UDP connect only asks the
    // OS which local address it would use for that route; it sends no packet.
    let fallback = IpAddr::V4(Ipv4Addr::LOCALHOST);
    let Ok(socket) = UdpSocket::bind("0.0.0.0:0") else {
        return fallback;
    };
    if socket.connect("8.8.8.8:80").is_err() {
        return fallback;
    }
    match socket.local_addr() {
        Ok(addr) if !addr.ip().is_unspecified() && !addr.ip().is_loopback() => addr.ip(),
        _ => fallback,
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0)
}

fn serve(
    listener: TcpListener,
    session: ShareSession,
    downloads: Arc<AtomicU32>,
    stop_flag: Arc<AtomicBool>,
) {
    while !stop_flag.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _peer)) => handle_client(stream, &session, &downloads),
            Err(err) if err.kind() == ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(10));
            }
            Err(err) if err.kind() == ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    // `listener` is dropped here, which closes the socket even if the caller
    // only dropped the server instead of calling `stop`.
}

fn handle_client(mut stream: TcpStream, session: &ShareSession, downloads: &AtomicU32) {
    // A tester can disappear mid-request; bounded waits keep stop responsive.
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));

    let Ok(reader) = stream.try_clone() else {
        return;
    };
    let reader = BufReader::new(reader);
    let mut request_line = String::new();
    let _ = reader
        .take(MAX_REQUEST_LINE)
        .read_line(&mut request_line);

    if request_path(&request_line, &session.token).is_none() || is_expired(session, unix_now()) {
        write_not_found(&mut stream);
        return;
    }

    let Ok(mut apk) = File::open(&session.apk) else {
        write_not_found(&mut stream);
        return;
    };
    let Ok(metadata) = apk.metadata() else {
        write_not_found(&mut stream);
        return;
    };
    if !metadata.is_file() {
        write_not_found(&mut stream);
        return;
    }

    if !claim_download(downloads, session.single_use) {
        write_not_found(&mut stream);
        return;
    }

    let header = format!(
        "HTTP/1.1 200 OK\r\n\
         Content-Type: application/vnd.android.package-archive\r\n\
         Content-Disposition: attachment\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\
         \r\n",
        metadata.len()
    );
    if stream.write_all(header.as_bytes()).is_err() {
        return;
    }
    let _ = io::copy(&mut apk, &mut stream);
    let _ = stream.flush();
}

fn claim_download(downloads: &AtomicU32, single_use: bool) -> bool {
    if single_use {
        downloads
            .compare_exchange(0, 1, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    } else {
        downloads.fetch_add(1, Ordering::SeqCst);
        true
    }
}

fn write_not_found(stream: &mut TcpStream) {
    let header = format!(
        "HTTP/1.1 404 Not Found\r\n\
         Content-Type: text/plain; charset=utf-8\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\
         \r\n",
        NOT_FOUND_BODY.len()
    );
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(NOT_FOUND_BODY);
    let _ = stream.flush();
}

fn sha256_digest(bytes: &[u8]) -> [u8; 32] {
    let mut state = SHA256_INITIAL;
    let mut chunks = bytes.chunks_exact(64);
    for chunk in &mut chunks {
        let Ok(block) = <&[u8; 64]>::try_from(chunk) else {
            continue;
        };
        sha256_compress(&mut state, block);
    }

    // Padding is assembled in one or two blocks instead of copying the whole
    // input: APKs are large and this function only needs the tail.
    let rest = chunks.remainder();
    let mut tail = [0u8; 128];
    tail[..rest.len()].copy_from_slice(rest);
    tail[rest.len()] = 0x80;
    let tail_len = if rest.len() < 56 { 64 } else { 128 };
    let bit_len = (bytes.len() as u64).wrapping_mul(8);
    tail[tail_len - 8..tail_len].copy_from_slice(&bit_len.to_be_bytes());

    for chunk in tail[..tail_len].chunks_exact(64) {
        let Ok(block) = <&[u8; 64]>::try_from(chunk) else {
            continue;
        };
        sha256_compress(&mut state, block);
    }

    let mut digest = [0u8; 32];
    for (index, word) in state.iter().enumerate() {
        digest[index * 4..index * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    digest
}

fn sha256_compress(state: &mut [u32; 8], block: &[u8; 64]) {
    let mut schedule = [0u32; 64];
    for (word, bytes) in schedule.iter_mut().zip(block.chunks_exact(4)) {
        *word = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    }
    for index in 16..64 {
        let s0 = schedule[index - 15].rotate_right(7)
            ^ schedule[index - 15].rotate_right(18)
            ^ (schedule[index - 15] >> 3);
        let s1 = schedule[index - 2].rotate_right(17)
            ^ schedule[index - 2].rotate_right(19)
            ^ (schedule[index - 2] >> 10);
        schedule[index] = schedule[index - 16]
            .wrapping_add(s0)
            .wrapping_add(schedule[index - 7])
            .wrapping_add(s1);
    }

    let mut a = state[0];
    let mut b = state[1];
    let mut c = state[2];
    let mut d = state[3];
    let mut e = state[4];
    let mut f = state[5];
    let mut g = state[6];
    let mut h = state[7];

    for index in 0..64 {
        let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let choice = (e & f) ^ ((!e) & g);
        let temp1 = h
            .wrapping_add(s1)
            .wrapping_add(choice)
            .wrapping_add(SHA256_K[index])
            .wrapping_add(schedule[index]);
        let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let majority = (a & b) ^ (a & c) ^ (b & c);
        let temp2 = s0.wrapping_add(majority);

        h = g;
        g = f;
        f = e;
        e = d.wrapping_add(temp1);
        d = c;
        c = b;
        b = a;
        a = temp1.wrapping_add(temp2);
    }

    state[0] = state[0].wrapping_add(a);
    state[1] = state[1].wrapping_add(b);
    state[2] = state[2].wrapping_add(c);
    state[3] = state[3].wrapping_add(d);
    state[4] = state[4].wrapping_add(e);
    state[5] = state[5].wrapping_add(f);
    state[6] = state[6].wrapping_add(g);
    state[7] = state[7].wrapping_add(h);
}

const SHA256_INITIAL: [u32; 8] = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    fn session(apk: PathBuf) -> ShareSession {
        ShareSession {
            token: token(7),
            apk,
            sha256: String::new(),
            expires_at: u64::MAX,
            single_use: false,
            downloads: 0,
        }
    }

    fn temp_apk(bytes: &[u8]) -> PathBuf {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let path = std::env::temp_dir().join(format!(
            "rstudio-apkshare-{}-{}.apk",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        fs::write(&path, bytes).expect("write temporary APK");
        path
    }

    fn http_get(port: u16, path: &str) -> (u16, String, Vec<u8>) {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect to share server");
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .expect("set read timeout");
        stream
            .set_write_timeout(Some(Duration::from_secs(2)))
            .expect("set write timeout");
        write!(
            stream,
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"
        )
        .expect("write request");
        stream.flush().expect("flush request");

        let mut response = Vec::new();
        stream.read_to_end(&mut response).expect("read response");
        let split = response
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .expect("response has headers");
        let head = String::from_utf8_lossy(&response[..split]).to_string();
        let body = response[split + 4..].to_vec();
        let status = head
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|code| code.parse::<u16>().ok())
            .expect("status line");
        (status, head, body)
    }

    #[test]
    fn sha256_matches_known_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        // 56 bytes is the first length that needs a second padding block.
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn token_is_deterministic_and_32_lowercase_hex_chars() {
        let first = token(12345);
        assert_eq!(first, token(12345));
        assert_eq!(first.len(), 32);
        assert!(first.bytes().all(|byte| {
            byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)
        }));
        assert_ne!(token(0), "0".repeat(32));
        assert_ne!(token(1), token(2));
    }

    #[test]
    fn share_url_appends_the_token_path_once() {
        assert_eq!(
            share_url("192.168.1.20:8080", "abc123"),
            "http://192.168.1.20:8080/abc123.apk"
        );
        assert_eq!(
            share_url("192.168.1.20:8080/", "abc123"),
            "http://192.168.1.20:8080/abc123.apk"
        );
    }

    #[test]
    fn request_path_accepts_only_the_token_apk_get() {
        let token = "0123456789abcdef0123456789abcdef";
        let line = format!("GET /{token}.apk HTTP/1.1\r\n");
        assert_eq!(
            request_path(&line, token),
            Some(format!("/{token}.apk").as_str())
        );

        let rejected = [
            format!("POST /{token}.apk HTTP/1.1"),
            format!("GET /{token}.apk?download=1 HTTP/1.1"),
            format!("GET /{token}.apk HTTP/1.0"),
            format!("GET /../{token}.apk HTTP/1.1"),
            format!("GET /{token}/../{token}.apk HTTP/1.1"),
            format!("GET http://127.0.0.1/{token}.apk HTTP/1.1"),
            format!("GET //127.0.0.1/{token}.apk HTTP/1.1"),
            format!("GET /wrong.apk HTTP/1.1"),
            format!("GET  /{token}.apk HTTP/1.1"),
            format!("get /{token}.apk HTTP/1.1"),
        ];
        for line in rejected {
            assert!(request_path(&line, token).is_none(), "{line:?}");
        }
        assert!(request_path(&format!("GET /{token}.apk HTTP/1.1"), "ffff").is_none());
    }

    #[test]
    fn expiration_is_inclusive_of_the_deadline() {
        let mut share = session(PathBuf::from("unused.apk"));
        share.expires_at = 100;
        assert!(!is_expired(&share, 99));
        assert!(is_expired(&share, 100));
        assert!(is_expired(&share, 101));
    }

    #[test]
    fn server_streams_the_token_apk_and_404s_everything_else() {
        let body = b"PK\x03\x04 fake APK payload for the share test";
        let apk = temp_apk(body);
        let share = ShareSession {
            token: token(99),
            apk: apk.clone(),
            sha256: sha256_hex(body),
            expires_at: u64::MAX,
            single_use: false,
            downloads: 0,
        };
        let mut server = ShareServer::start(share).expect("start share server");
        let port = server
            .base_url()
            .rsplit(':')
            .next()
            .and_then(|value| value.parse::<u16>().ok())
            .expect("base URL has a port");

        let (status, headers, downloaded) = http_get(port, &format!("/{}.apk", token(99)));
        assert_eq!(status, 200);
        assert_eq!(downloaded, body);
        let lower = headers.to_ascii_lowercase();
        assert!(lower.contains("content-type: application/vnd.android.package-archive"));
        assert!(lower.contains("content-disposition: attachment"));
        assert!(lower.contains(&format!("content-length: {}", body.len())));
        assert_eq!(server.downloads(), 1);

        let (status, _, _) = http_get(port, "/other.apk");
        assert_eq!(status, 404);
        assert_eq!(server.downloads(), 1);

        server.stop();
        let _ = fs::remove_file(apk);
    }
}
