//! Bounded background jobs for the MCP server.
//!
//! A job owns one child process or one background worker and stores its output
//! in a bounded ring buffer. Callers poll status and read output incrementally
//! with a cursor, and can cancel the process tree. Jobs are intentionally
//! independent of the server lock so polling stays responsive while a build or
//! an emulator runs.

use serde_json::{json, Value};
use std::collections::VecDeque;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

/// Maximum retained output per job (bytes and lines). Older lines drop first.
const MAX_OUTPUT_BYTES: usize = 2 * 1024 * 1024;
const MAX_OUTPUT_LINES: usize = 20_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobStatus {
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

impl JobStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            JobStatus::Running => "running",
            JobStatus::Succeeded => "succeeded",
            JobStatus::Failed => "failed",
            JobStatus::Cancelled => "cancelled",
        }
    }

    pub fn done(self) -> bool {
        !matches!(self, JobStatus::Running)
    }
}

struct JobInner {
    status: JobStatus,
    exit_code: Option<i32>,
    error: Option<String>,
    started_ms: u64,
    ended_ms: Option<u64>,
    lines: VecDeque<(u64, String)>,
    next_seq: u64,
    bytes: usize,
    dropped_lines: u64,
    result: Option<Value>,
}

pub struct Job {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub project: Option<PathBuf>,
    pub workspace: Option<String>,
    pub command: String,
    cancel: Arc<AtomicBool>,
    pid: Mutex<Option<u32>>,
    inner: Mutex<JobInner>,
}

impl Job {
    pub fn new(
        id: String,
        kind: &str,
        label: &str,
        project: Option<PathBuf>,
        workspace: Option<String>,
        command: String,
    ) -> Arc<Self> {
        Arc::new(Self {
            id,
            kind: kind.to_string(),
            label: label.to_string(),
            project,
            workspace,
            command,
            cancel: Arc::new(AtomicBool::new(false)),
            pid: Mutex::new(None),
            inner: Mutex::new(JobInner {
                status: JobStatus::Running,
                exit_code: None,
                error: None,
                started_ms: now_ms(),
                ended_ms: None,
                lines: VecDeque::new(),
                next_seq: 0,
                bytes: 0,
                dropped_lines: 0,
                result: None,
            }),
        })
    }

    pub fn cancel_flag(&self) -> Arc<AtomicBool> {
        self.cancel.clone()
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    pub fn set_pid(&self, pid: u32) {
        if let Ok(mut slot) = self.pid.lock() {
            *slot = Some(pid);
        }
    }

    pub fn append_line(&self, line: impl Into<String>) {
        let line = line.into();
        let mut inner = match self.inner.lock() {
            Ok(inner) => inner,
            Err(poisoned) => poisoned.into_inner(),
        };
        let seq = inner.next_seq;
        inner.next_seq += 1;
        inner.bytes += line.len() + 1;
        inner.lines.push_back((seq, line));
        while inner.lines.len() > MAX_OUTPUT_LINES
            || (inner.bytes > MAX_OUTPUT_BYTES && inner.lines.len() > 1)
        {
            if let Some((_, dropped)) = inner.lines.pop_front() {
                inner.bytes = inner.bytes.saturating_sub(dropped.len() + 1);
                inner.dropped_lines += 1;
            } else {
                break;
            }
        }
    }

    pub fn set_result(&self, value: Value) {
        let mut inner = match self.inner.lock() {
            Ok(inner) => inner,
            Err(poisoned) => poisoned.into_inner(),
        };
        inner.result = Some(value);
    }

    pub fn finish(&self, status: JobStatus, exit_code: Option<i32>, error: Option<String>) {
        let mut inner = match self.inner.lock() {
            Ok(inner) => inner,
            Err(poisoned) => poisoned.into_inner(),
        };
        if inner.status.done() {
            return;
        }
        inner.status = status;
        inner.exit_code = exit_code;
        inner.error = error;
        inner.ended_ms = Some(now_ms());
    }

    pub fn status_value(&self) -> Value {
        let inner = match self.inner.lock() {
            Ok(inner) => inner,
            Err(poisoned) => poisoned.into_inner(),
        };
        json!({
            "job_id": self.id,
            "kind": self.kind,
            "label": self.label,
            "status": inner.status.as_str(),
            "done": inner.status.done(),
            "exit_code": inner.exit_code,
            "error": inner.error,
            "command": self.command,
            "project": self.project.as_ref().map(|p| display_path(p)),
            "workspace": self.workspace,
            "started_ms": inner.started_ms,
            "ended_ms": inner.ended_ms,
            "pid": self.pid.lock().ok().and_then(|p| *p),
            "line_count": inner.lines.len(),
            "dropped_lines": inner.dropped_lines,
            "result": inner.result,
        })
    }

    pub fn status_text(&self) -> String {
        let value = self.status_value();
        let mut out = format!(
            "job {} ({}) status: {}",
            self.id,
            self.kind,
            value["status"].as_str().unwrap_or("unknown")
        );
        if let Some(code) = value["exit_code"].as_i64() {
            out.push_str(&format!(", exit code: {code}"));
        }
        if let Some(error) = value["error"].as_str() {
            out.push_str(&format!(", error: {error}"));
        }
        if let Some(pid) = value["pid"].as_u64() {
            out.push_str(&format!(", pid: {pid}"));
        }
        out
    }

    /// Incremental output read. The cursor is the next sequence number to
    /// return; start with 0.
    pub fn output_value(
        &self,
        cursor: Option<u64>,
        max_lines: Option<usize>,
        max_bytes: Option<usize>,
    ) -> Value {
        let start = cursor.unwrap_or(0);
        let max_lines = max_lines.unwrap_or(500).clamp(1, 5000);
        let max_bytes = max_bytes.unwrap_or(64 * 1024).clamp(256, 1024 * 1024);
        let inner = match self.inner.lock() {
            Ok(inner) => inner,
            Err(poisoned) => poisoned.into_inner(),
        };
        let first_seq = inner.lines.front().map(|(seq, _)| *seq).unwrap_or(inner.next_seq);
        let truncated_before = start < first_seq && inner.dropped_lines > 0;
        let mut lines: Vec<String> = Vec::new();
        let mut bytes = 0usize;
        let mut next_cursor = start;
        for (seq, line) in &inner.lines {
            if *seq < start {
                continue;
            }
            let line_bytes = line.len() + 1;
            if !lines.is_empty() && (lines.len() >= max_lines || bytes + line_bytes > max_bytes) {
                break;
            }
            let mut text = line.clone();
            if lines.is_empty() && text.len() > max_bytes {
                let mut end = max_bytes;
                while !text.is_char_boundary(end) {
                    end -= 1;
                }
                text.truncate(end);
                text.push_str("... (line truncated)");
            }
            lines.push(text);
            bytes += line_bytes;
            next_cursor = *seq + 1;
        }
        if next_cursor < start {
            next_cursor = start;
        }
        json!({
            "job_id": self.id,
            "cursor": start,
            "status": inner.status.as_str(),
            "done": inner.status.done(),
            "exit_code": inner.exit_code,
            "error": inner.error,
            "lines": lines,
            "next_cursor": next_cursor,
            "truncated_before": truncated_before,
            "dropped_lines": inner.dropped_lines,
            "result": inner.result,
        })
    }

    pub fn output_text(&self, value: &Value) -> String {
        let mut out = String::new();
        out.push_str(&format!(
            "job {} [{}] cursor {} -> {} ({})\n",
            self.id,
            value["status"].as_str().unwrap_or("unknown"),
            value.get("cursor").and_then(Value::as_u64).unwrap_or(0),
            value
                .get("next_cursor")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            if value["done"].as_bool().unwrap_or(false) {
                "done"
            } else {
                "running"
            }
        ));
        if value["truncated_before"].as_bool().unwrap_or(false) {
            out.push_str("(some older output lines were dropped)\n");
        }
        if let Some(lines) = value["lines"].as_array() {
            for line in lines {
                if let Some(text) = line.as_str() {
                    out.push_str(text);
                    out.push('\n');
                }
            }
        }
        out
    }
}

pub struct JobStore {
    next_id: u64,
    jobs: Vec<Arc<Job>>,
}

impl Default for JobStore {
    fn default() -> Self {
        Self::new()
    }
}

impl JobStore {
    pub fn new() -> Self {
        Self {
            next_id: 0,
            jobs: Vec::new(),
        }
    }

    pub fn alloc_id(&mut self) -> String {
        self.next_id += 1;
        format!("job{}", self.next_id)
    }

    pub fn add(&mut self, job: Arc<Job>) {
        self.jobs.push(job);
    }

    pub fn get(&self, id: &str) -> Option<Arc<Job>> {
        self.jobs.iter().find(|job| job.id == id).cloned()
    }

    pub fn list(&self, workspace: Option<&str>, project: Option<&Path>) -> Vec<Arc<Job>> {
        self.jobs
            .iter()
            .filter(|job| {
                workspace.is_none_or(|wanted| job.workspace.as_deref() == Some(wanted))
                    && project.is_none_or(|wanted| {
                        job.project
                            .as_ref()
                            .is_some_and(|p| normalize_key(p) == normalize_key(wanted))
                    })
            })
            .cloned()
            .collect()
    }

    pub fn cancel_all(&self) {
        for job in &self.jobs {
            job.cancel();
        }
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

fn display_path(path: &Path) -> String {
    path.display().to_string().replace('\\', "/")
}

fn normalize_key(path: &Path) -> String {
    path.display()
        .to_string()
        .replace('\\', "/")
        .to_ascii_lowercase()
}

/// Kill a child process and its descendants, hidden on Windows.
pub fn kill_pid_tree(pid: u32) {
    #[cfg(windows)]
    {
        let mut kill = Command::new("taskkill");
        kill.args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        crate::processext::hide_window(&mut kill);
        let _ = kill.status();
    }
    #[cfg(not(windows))]
    {
        let _ = Command::new("kill")
            .args(["-9", &pid.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

fn kill_and_reap(child: &mut Child) {
    let pid = child.id();
    kill_pid_tree(pid);
    let _ = child.kill();
    let _ = child.wait();
}

/// Start a hidden child process as a background job. Spawn errors are
/// returned immediately so the tool call reports a clear setup error.
pub fn spawn_process_job(
    store: &mut JobStore,
    kind: &str,
    label: &str,
    project: Option<PathBuf>,
    workspace: Option<String>,
    mut command: Command,
    cwd: &Path,
    shown: String,
    timeout: Option<Duration>,
) -> Result<Arc<Job>, (i32, String)> {
    command
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    crate::processext::hide_window(&mut command);
    let mut child = command
        .spawn()
        .map_err(|error| (-32603, format!("could not start {kind}: {error}")))?;
    let id = store.alloc_id();
    let job = Job::new(id, kind, label, project, workspace, shown);
    job.set_pid(child.id());
    store.add(job.clone());
    let monitor = job.clone();
    std::thread::spawn(move || monitor_process(&mut child, &monitor, timeout));
    Ok(job)
}

fn monitor_process(child: &mut Child, job: &Arc<Job>, timeout: Option<Duration>) {
    let (tx, rx) = mpsc::channel::<String>();
    let mut readers = Vec::new();
    if let Some(stdout) = child.stdout.take() {
        let tx = tx.clone();
        readers.push(std::thread::spawn(move || {
            for line in crate::lines::lossy_lines(BufReader::new(stdout)) {
                match line {
                    Ok(line) => {
                        if tx.send(line).is_err() {
                            break;
                        }
                    }
                    Err(error) => {
                        let _ = tx.send(format!("[rstudio] {}", crate::lines::stream_error(&error)));
                        break;
                    }
                }
            }
        }));
    }
    if let Some(stderr) = child.stderr.take() {
        let tx = tx.clone();
        readers.push(std::thread::spawn(move || {
            for line in crate::lines::lossy_lines(BufReader::new(stderr)) {
                match line {
                    Ok(line) => {
                        if tx.send(line).is_err() {
                            break;
                        }
                    }
                    Err(error) => {
                        let _ = tx.send(format!("[rstudio] {}", crate::lines::stream_error(&error)));
                        break;
                    }
                }
            }
        }));
    }
    drop(tx);

    let deadline = timeout.map(|limit| Instant::now() + limit);
    let mut status: Option<ExitStatus> = None;
    let mut timed_out = false;
    let mut cancelled = false;
    loop {
        while let Ok(line) = rx.try_recv() {
            job.append_line(line);
        }
        if job.is_cancelled() {
            cancelled = true;
            kill_and_reap(child);
            break;
        }
        if let Some(deadline) = deadline {
            if Instant::now() >= deadline {
                timed_out = true;
                kill_and_reap(child);
                break;
            }
        }
        match child.try_wait() {
            Ok(Some(finished)) => {
                status = Some(finished);
                break;
            }
            Ok(None) => {}
            Err(_) => break,
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    for reader in readers {
        let _ = reader.join();
    }
    while let Ok(line) = rx.try_recv() {
        job.append_line(line);
    }
    let exit_code = status.and_then(|finished| finished.code());
    if cancelled {
        job.finish(JobStatus::Cancelled, exit_code, Some("cancelled".to_string()));
    } else if timed_out {
        let seconds = timeout.map(|limit| limit.as_secs()).unwrap_or(0);
        job.finish(
            JobStatus::Failed,
            exit_code,
            Some(format!("timed out after {seconds}s")),
        );
    } else if exit_code == Some(0) {
        job.finish(JobStatus::Succeeded, exit_code, None);
    } else if let Some(code) = exit_code {
        job.finish(JobStatus::Failed, exit_code, Some(format!("exit code {code}")));
    } else {
        job.finish(
            JobStatus::Failed,
            exit_code,
            Some("terminated without an exit code".to_string()),
        );
    }
}

/// Start a background worker that is not tied to one child process (Gradle
/// sync, indexing, emulator wait loops). The closure must call `finish`.
pub fn spawn_thread_job<F>(
    store: &mut JobStore,
    kind: &str,
    label: &str,
    project: Option<PathBuf>,
    workspace: Option<String>,
    shown: String,
    run: F,
) -> Arc<Job>
where
    F: FnOnce(&Arc<Job>) + Send + 'static,
{
    let id = store.alloc_id();
    let job = Job::new(id, kind, label, project, workspace, shown);
    store.add(job.clone());
    let worker = job.clone();
    std::thread::spawn(move || {
        run(&worker);
        // A worker that returned without settling the job still ends cleanly.
        let running = match worker.inner.lock() {
            Ok(inner) => !inner.status.done(),
            Err(poisoned) => !poisoned.into_inner().status.done(),
        };
        if running {
            worker.finish(JobStatus::Succeeded, Some(0), None);
        }
    });
    job
}
