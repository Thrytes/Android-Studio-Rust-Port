//! Perfetto system-trace capture configuration (catalog RS-241).
//!
//! "System trace capture: capture a bounded Perfetto trace from a selected
//! device and open it independently." This module is the headless half of that
//! feature: the trace config that bounds a capture, its text-protobuf form,
//! validation against Perfetto's limits, and the adb/perfetto command sequence
//! that runs it. Reading the captured trace back is a separate concern.
//!
//! # Format
//!
//! Perfetto accepts a text-format protobuf config (`perfetto --txt -c`):
//!
//! ```text
//! duration_ms: 10000
//! buffers { size_kb: 16384 }
//! data_sources {
//!   config {
//!     name: "linux.ftrace"
//!     target_buffer: 0
//!     ftrace_config {
//!       ftrace_events: "sched/sched_switch"
//!       atrace_categories: "gfx"
//!     }
//!   }
//! }
//! ```
//!
//! Only the fields this model owns are interpreted: capture duration, ring
//! buffers, file limits and the `data_sources` config messages. Everything
//! else is ignored, exactly as a protobuf parser ignores unknown fields.
//! Scalar leaves inside a data-source config - including ones this module does
//! not know - are kept in [`DataSource::settings`], so a config can be read,
//! edited and written back without losing settings.
//!
//! The parser accepts the text syntax a real config may use: `#` comments,
//! `:` before messages, `<>` message delimiters, `;`/`,` separators,
//! `[a, b]` repeated values, and quoted or bare scalars. Malformed input is
//! always an error carrying a line number - never a panic.
//!
//! # Example
//!
//! ```
//! # use rstudio::traceconfig;
//! let config = traceconfig::TraceConfig::android_default();
//! assert!(config.is_valid());
//! let text = config.to_textproto();
//! let reparsed = traceconfig::parse(&text).unwrap();
//! assert_eq!(config, reparsed);
//! ```

use std::fmt::Write as _;

/// Shortest capture worth starting, in milliseconds.
pub const MIN_DURATION_MS: u32 = 1_000;
/// Longest capture allowed before the config is rejected, in milliseconds.
pub const MAX_DURATION_MS: u32 = 30 * 60 * 1_000;
/// Smallest ring buffer, in KiB.
pub const MIN_BUFFER_KB: u32 = 1_024;
/// Largest single ring buffer, in KiB (256 MiB).
pub const MAX_BUFFER_KB: u32 = 256 * 1_024;
/// Most ring buffers Perfetto is configured with here.
pub const MAX_BUFFERS: usize = 8;
/// Ring buffer size used when a config has none.
pub const DEFAULT_BUFFER_KB: u32 = 16 * 1_024;
/// Directory on the device where the config and trace are staged.
pub const REMOTE_DIR: &str = "/data/local/tmp";
/// Config file name staged on the device.
pub const REMOTE_CONFIG_NAME: &str = "ruststudio-trace.pbtxt";
/// Trace file name staged on the device.
pub const REMOTE_TRACE_NAME: &str = "ruststudio-trace.perfetto-trace";

/// Data-source name for the Linux ftrace source (`linux.ftrace`).
pub const FTRACE_SOURCE: &str = "linux.ftrace";
/// Data-source name for process statistics (`linux.process_stats`).
pub const PROCESS_STATS_SOURCE: &str = "linux.process_stats";
/// Data-source name for battery/power counters (`android.power`).
pub const POWER_SOURCE: &str = "android.power";
/// Data-source name for SurfaceFlinger frame timing.
pub const SURFACEFLINGER_SOURCE: &str = "android.surfaceflinger.frametimeline";
/// Data-source name for system-wide statistics (`linux.sys_stats`).
pub const SYS_STATS_SOURCE: &str = "linux.sys_stats";

/// What Perfetto does when a ring buffer is full.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FillPolicy {
    /// Overwrite the oldest data, keeping the most recent window.
    #[default]
    RingBuffer,
    /// Stop recording into the buffer and drop new data.
    Discard,
}

impl FillPolicy {
    /// The text-protobuf enum name.
    pub fn name(self) -> &'static str {
        match self {
            FillPolicy::RingBuffer => "RING_BUFFER",
            FillPolicy::Discard => "DISCARD",
        }
    }

    /// Parse a text-protobuf enum name, case-insensitively.
    ///
    /// Accepts the short spellings `RING` and `DISCARD` as well.
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_uppercase().as_str() {
            "RING_BUFFER" | "RINGBUFFER" | "RING" => Some(FillPolicy::RingBuffer),
            "DISCARD" => Some(FillPolicy::Discard),
            _ => None,
        }
    }
}

/// One Perfetto ring buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BufferConfig {
    /// Buffer capacity in KiB.
    pub size_kb: u32,
    /// What happens when the buffer fills up.
    pub fill_policy: FillPolicy,
}

impl BufferConfig {
    /// A ring buffer of `size_kb` KiB.
    pub fn new(size_kb: u32) -> Self {
        Self {
            size_kb,
            fill_policy: FillPolicy::RingBuffer,
        }
    }
}

impl Default for BufferConfig {
    fn default() -> Self {
        Self::new(DEFAULT_BUFFER_KB)
    }
}

/// How a scalar value is written back to text-protobuf.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScalarKind {
    /// A bare word: integer, float, boolean or enum name.
    Bare,
    /// A quoted string.
    String,
}

/// One scalar leaf inside a data-source config.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Setting {
    /// Dotted path from the config message, for example
    /// `ftrace_config.atrace_categories`.
    pub path: String,
    /// Scalar text with string escapes already decoded.
    pub value: String,
    /// How the value is written back: bare or quoted.
    pub kind: ScalarKind,
}

/// One repeated `data_sources { config { ... } }` entry.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DataSource {
    /// The `config.name` value, for example `linux.ftrace`.
    pub name: String,
    /// Ring buffer this source writes into (`config.target_buffer`).
    pub target_buffer: u32,
    /// Scalar leaves of the config message, in document order.
    pub settings: Vec<Setting>,
}

impl DataSource {
    /// A data source with the given config name and no settings.
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_string(),
            target_buffer: 0,
            settings: Vec::new(),
        }
    }

    /// Append a value that must be rendered as a quoted string.
    pub fn push_string(&mut self, path: &str, value: &str) {
        self.settings.push(Setting {
            path: path.to_string(),
            value: value.to_string(),
            kind: ScalarKind::String,
        });
    }

    /// Append a value that must be rendered as a bare word (a number, a
    /// boolean or an enum name).
    pub fn push_bare(&mut self, path: &str, value: &str) {
        self.settings.push(Setting {
            path: path.to_string(),
            value: value.to_string(),
            kind: ScalarKind::Bare,
        });
    }

    /// Append a value, guessing its kind with [`looks_bare`].
    ///
    /// Prefer [`DataSource::push_string`] or [`DataSource::push_bare`] when
    /// the kind is known: a short all-uppercase string such as `GFX` is
    /// guessed to be an enum.
    pub fn push(&mut self, path: &str, value: &str) {
        if looks_bare(value) {
            self.push_bare(path, value);
        } else {
            self.push_string(path, value);
        }
    }

    /// Every value recorded at `path`, in document order.
    pub fn values(&self, path: &str) -> Vec<&str> {
        self.settings
            .iter()
            .filter(|setting| setting.path == path)
            .map(|setting| setting.value.as_str())
            .collect()
    }

    /// The `ftrace_config.atrace_categories` values.
    pub fn atrace_categories(&self) -> Vec<&str> {
        self.values("ftrace_config.atrace_categories")
    }

    /// The `ftrace_config.ftrace_events` values.
    pub fn ftrace_events(&self) -> Vec<&str> {
        self.values("ftrace_config.ftrace_events")
    }
}

/// Whether a scalar reads as a number, a boolean or an enum name, and so can
/// be written without quotes.
pub fn looks_bare(value: &str) -> bool {
    !value.is_empty()
        && (value.parse::<f64>().is_ok()
            || value.eq_ignore_ascii_case("true")
            || value.eq_ignore_ascii_case("false")
            || value
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'))
}

/// Severity of a [`Issue`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    /// The config works but is unusual.
    Warning,
    /// Perfetto would reject or badly mis-run the config.
    Error,
}

/// One validation finding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    /// How serious the finding is.
    pub severity: Severity,
    /// Config field the finding is about.
    pub field: &'static str,
    /// Human-readable explanation.
    pub message: String,
}

impl std::fmt::Display for Issue {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let label = match self.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
        };
        write!(formatter, "{label}: {}: {}", self.field, self.message)
    }
}

/// A bounded Perfetto capture configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraceConfig {
    /// Capture duration in milliseconds.
    pub duration_ms: u32,
    /// Ring buffers, in order.
    pub buffers: Vec<BufferConfig>,
    /// Hard cap on the trace file, or `0` for no cap.
    pub max_file_size_bytes: u64,
    /// How often buffered data is written to the trace file, or `0` for the
    /// Perfetto default.
    pub file_write_period_ms: u32,
    /// Whether statsd atom logging is enabled.
    pub statsd_logging: bool,
    /// Requested data sources.
    pub data_sources: Vec<DataSource>,
}

impl Default for TraceConfig {
    fn default() -> Self {
        Self::android_default()
    }
}

impl TraceConfig {
    /// The config the app-profiling flow starts from: a 10 second capture of
    /// ftrace (scheduling, CPU frequency and app atrace categories), process
    /// statistics, power counters, frame timing and system memory statistics.
    pub fn android_default() -> Self {
        let mut ftrace = DataSource::new(FTRACE_SOURCE);
        ftrace.push_string("ftrace_config.atrace_categories", "gfx");
        ftrace.push_string("ftrace_config.atrace_categories", "view");
        ftrace.push_string("ftrace_config.atrace_categories", "input");
        ftrace.push_string("ftrace_config.ftrace_events", "sched/sched_switch");
        ftrace.push_string("ftrace_config.ftrace_events", "sched/sched_wakeup");
        ftrace.push_string("ftrace_config.ftrace_events", "power/cpu_frequency");
        ftrace.push_string("ftrace_config.ftrace_events", "power/cpu_idle");
        ftrace.push_bare("ftrace_config.buffer_size_kb", "4096");

        let mut process_stats = DataSource::new(PROCESS_STATS_SOURCE);
        process_stats.target_buffer = 1;
        process_stats.push_bare("process_stats_config.proc_stats_poll_ms", "1000");

        let mut power = DataSource::new(POWER_SOURCE);
        power.target_buffer = 1;
        power.push_bare("android_power_config.battery_poll_ms", "1000");

        let mut surfaceflinger = DataSource::new(SURFACEFLINGER_SOURCE);
        surfaceflinger.target_buffer = 1;

        let mut sys_stats = DataSource::new(SYS_STATS_SOURCE);
        sys_stats.target_buffer = 1;
        sys_stats.push_bare("sys_stats_config.meminfo_period_ms", "1000");

        Self {
            duration_ms: 10_000,
            buffers: vec![BufferConfig::new(16 * 1024), BufferConfig::new(4 * 1024)],
            max_file_size_bytes: 0,
            file_write_period_ms: 2_500,
            statsd_logging: false,
            data_sources: vec![ftrace, process_stats, power, surfaceflinger, sys_stats],
        }
    }

    /// Whether validation finds no [`Severity::Error`].
    pub fn is_valid(&self) -> bool {
        self.errors().is_empty()
    }

    /// The error-severity findings.
    pub fn errors(&self) -> Vec<Issue> {
        self.validate()
            .into_iter()
            .filter(|issue| issue.severity == Severity::Error)
            .collect()
    }

    /// Check the config against Perfetto's practical limits.
    ///
    /// Findings are returned in field order; an empty vector means the config
    /// is usable as-is.
    pub fn validate(&self) -> Vec<Issue> {
        let mut issues = Vec::new();
        macro_rules! error {
            ($field:expr, $message:expr $(,)?) => {
                issues.push(Issue {
                    severity: Severity::Error,
                    field: $field,
                    message: $message,
                })
            };
        }
        macro_rules! warn {
            ($field:expr, $message:expr $(,)?) => {
                issues.push(Issue {
                    severity: Severity::Warning,
                    field: $field,
                    message: $message,
                })
            };
        }

        if self.duration_ms < MIN_DURATION_MS {
            error!(
                "duration_ms",
                format!(
                    "{} is shorter than the {} minimum",
                    self.duration_ms, MIN_DURATION_MS
                ),
            );
        }
        if self.duration_ms > MAX_DURATION_MS {
            error!(
                "duration_ms",
                format!(
                    "{} exceeds the {} maximum",
                    self.duration_ms, MAX_DURATION_MS
                ),
            );
        }
        if self.buffers.is_empty() {
            error!("buffers", "at least one ring buffer is required".to_string());
        }
        if self.buffers.len() > MAX_BUFFERS {
            error!(
                "buffers",
                format!("{} buffers exceeds the limit of {}", self.buffers.len(), MAX_BUFFERS),
            );
        }
        let mut total_kb: u64 = 0;
        for (index, buffer) in self.buffers.iter().enumerate() {
            if buffer.size_kb < MIN_BUFFER_KB {
                error!(
                    "buffers",
                    format!("buffer {index} is {} KiB, below the {} KiB minimum", buffer.size_kb, MIN_BUFFER_KB),
                );
            }
            if buffer.size_kb > MAX_BUFFER_KB {
                error!(
                    "buffers",
                    format!("buffer {index} is {} KiB, above the {} KiB maximum", buffer.size_kb, MAX_BUFFER_KB),
                );
            }
            total_kb += u64::from(buffer.size_kb);
        }
        if total_kb > 1024 * 1024 {
            warn!(
                "buffers",
                format!("{total_kb} KiB of ring buffers is over 1 GiB and may exhaust device memory"),
            );
        }
        if self.data_sources.is_empty() {
            error!(
                "data_sources",
                "a capture with no data sources records nothing".to_string(),
            );
        }
        for (index, source) in self.data_sources.iter().enumerate() {
            if source.name.trim().is_empty() {
                error!("data_sources", format!("data source {index} has no name"));
            }
            if source.target_buffer as usize >= self.buffers.len() && !self.buffers.is_empty() {
                error!(
                    "data_sources",
                    format!(
                        "data source {index} targets buffer {} but only {} buffer(s) exist",
                        source.target_buffer,
                        self.buffers.len()
                    ),
                );
            }
            if self.data_sources[..index]
                .iter()
                .any(|earlier| earlier.name == source.name)
            {
                warn!(
                    "data_sources",
                    format!("data source '{0}' is listed more than once", source.name),
                );
            }
        }
        if self.max_file_size_bytes != 0 && self.max_file_size_bytes < 1024 * 1024 {
            warn!(
                "max_file_size_bytes",
                format!(
                    "a {} byte cap is under 1 MiB and will truncate the trace early",
                    self.max_file_size_bytes
                ),
            );
        }
        if self.file_write_period_ms != 0 && self.file_write_period_ms < 1_000 {
            warn!(
                "file_write_period_ms",
                format!(
                    "flushing every {} ms adds measurable overhead",
                    self.file_write_period_ms
                ),
            );
        }
        issues
    }

    /// A copy with the numeric fields forced into their accepted ranges.
    ///
    /// Duration is clamped to [`MIN_DURATION_MS`]..=[`MAX_DURATION_MS`], an
    /// empty buffer list becomes one [`DEFAULT_BUFFER_KB`] buffer, extra
    /// buffers are dropped, and each buffer size is clamped to
    /// [`MIN_BUFFER_KB`]..=[`MAX_BUFFER_KB`]. Data sources and file limits are
    /// left alone.
    pub fn clamped(&self) -> TraceConfig {
        let mut config = self.clone();
        config.duration_ms = config.duration_ms.clamp(MIN_DURATION_MS, MAX_DURATION_MS);
        if config.buffers.is_empty() {
            config.buffers.push(BufferConfig::default());
        }
        config.buffers.truncate(MAX_BUFFERS);
        for buffer in &mut config.buffers {
            buffer.size_kb = buffer.size_kb.clamp(MIN_BUFFER_KB, MAX_BUFFER_KB);
        }
        config
    }

    /// Total capacity of all ring buffers in bytes.
    pub fn total_buffer_bytes(&self) -> u64 {
        self.buffers
            .iter()
            .map(|buffer| u64::from(buffer.size_kb) * 1024)
            .sum()
    }

    /// Upper bound on the trace file in bytes.
    ///
    /// With an explicit `max_file_size_bytes` that cap is the bound; without
    /// one the ring buffers bound a single capture's retained data.
    pub fn max_trace_bytes(&self) -> u64 {
        let ring = self.total_buffer_bytes();
        if self.max_file_size_bytes == 0 {
            ring
        } else {
            ring.min(self.max_file_size_bytes)
        }
    }

    /// Split the first ring buffer across `cpus` CPUs, remainder first.
    ///
    /// Perfetto gives each CPU its own ftrace buffer, so the configured size
    /// is shared: 16 MiB over 8 CPUs is 2 MiB each. Returns an empty vector
    /// when there is no buffer or no CPU.
    pub fn per_cpu_buffer_kb(&self, cpus: u32) -> Vec<u32> {
        match self.buffers.first() {
            Some(buffer) => split_buffer_kb(buffer.size_kb, cpus),
            None => Vec::new(),
        }
    }

    /// One-line description for a tool window, for example
    /// `10 s - 20 MB - 5 data source(s)`.
    pub fn summary(&self) -> String {
        format!(
            "{} - {} - {} data source(s)",
            format_duration(self.duration_ms),
            human_bytes(self.total_buffer_bytes()),
            self.data_sources.len()
        )
    }

    /// Render the config as Perfetto text-protobuf.
    ///
    /// The output parses back to an equal value.
    pub fn to_textproto(&self) -> String {
        let mut out = String::new();
        if self.duration_ms > 0 {
            let _ = writeln!(out, "duration_ms: {}", self.duration_ms);
        }
        for buffer in &self.buffers {
            out.push_str("buffers {\n");
            let _ = writeln!(out, "  size_kb: {}", buffer.size_kb);
            if buffer.fill_policy != FillPolicy::RingBuffer {
                let _ = writeln!(out, "  fill_policy: {}", buffer.fill_policy.name());
            }
            out.push_str("}\n");
        }
        if self.max_file_size_bytes > 0 {
            let _ = writeln!(out, "max_file_size_bytes: {}", self.max_file_size_bytes);
        }
        if self.file_write_period_ms > 0 {
            let _ = writeln!(out, "file_write_period_ms: {}", self.file_write_period_ms);
        }
        if self.statsd_logging {
            out.push_str("statsd_logging: true\n");
        }
        for source in &self.data_sources {
            out.push_str("data_sources {\n");
            out.push_str("  config {\n");
            let _ = writeln!(out, "    name: \"{}\"", escape_string(&source.name));
            let _ = writeln!(out, "    target_buffer: {}", source.target_buffer);
            render_settings(&mut out, &source.settings, 0, 4);
            out.push_str("  }\n");
            out.push_str("}\n");
        }
        out
    }
}

/// Split `size_kb` across `cpus` CPUs, giving the remainder to the first ones.
pub fn split_buffer_kb(size_kb: u32, cpus: u32) -> Vec<u32> {
    if cpus == 0 {
        return Vec::new();
    }
    let each = size_kb / cpus;
    let mut remainder = size_kb % cpus;
    (0..cpus)
        .map(|_| {
            if remainder > 0 {
                remainder -= 1;
                each + 1
            } else {
                each
            }
        })
        .collect()
}

/// Parse a duration such as `10s`, `500ms`, `2m` or `1h` into milliseconds.
///
/// A bare number is milliseconds. Returns `None` for an empty string, a
/// non-numeric prefix, an unknown unit, or a value that does not fit `u32`.
pub fn parse_duration(text: &str) -> Option<u32> {
    let text = text.trim();
    let digits_end = text
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len());
    if digits_end == 0 {
        return None;
    }
    let value: u64 = text[..digits_end].parse().ok()?;
    let factor: u64 = match text[digits_end..].trim().to_ascii_lowercase().as_str() {
        "" | "ms" => 1,
        "s" | "sec" | "secs" => 1_000,
        "m" | "min" | "mins" => 60_000,
        "h" | "hr" | "hrs" => 3_600_000,
        _ => return None,
    };
    u32::try_from(value.checked_mul(factor)?).ok()
}

/// Format milliseconds for display: `500 ms`, `10 s`, `1.5 s`, `2 min 30 s`.
pub fn format_duration(ms: u32) -> String {
    if ms < 1_000 {
        return format!("{ms} ms");
    }
    let seconds = u64::from(ms) / 1_000;
    let fraction = u64::from(ms) % 1_000;
    if seconds < 60 {
        if fraction == 0 {
            return format!("{seconds} s");
        }
        let mut text = format!("{}.{:03}", seconds, fraction);
        while text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
        return format!("{text} s");
    }
    let minutes = seconds / 60;
    let rest = seconds % 60;
    if rest == 0 {
        format!("{minutes} min")
    } else {
        format!("{minutes} min {rest} s")
    }
}

/// Format a byte count with binary units: `512 B`, `3 KB`, `20 MB`.
pub fn human_bytes(bytes: u64) -> String {
    if bytes >= 1 << 30 {
        format!("{:.1} GB", bytes as f64 / (1u64 << 30) as f64)
    } else if bytes >= 1 << 20 {
        format!("{:.0} MB", bytes as f64 / (1u64 << 20) as f64)
    } else if bytes >= 1 << 10 {
        format!("{} KB", bytes / 1024)
    } else {
        format!("{bytes} B")
    }
}

/// One command in a capture run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureStep {
    /// What the command is for.
    pub purpose: &'static str,
    /// The command line to run.
    pub command: String,
}

/// The adb/perfetto commands that stage, run and collect one capture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapturePlan {
    /// The config being captured with.
    pub config: TraceConfig,
    /// Path of the config on the device.
    pub remote_config: String,
    /// Path of the trace on the device.
    pub remote_trace: String,
}

impl CapturePlan {
    /// Plan a capture for `config`, staging files under [`REMOTE_DIR`].
    pub fn new(config: TraceConfig) -> Self {
        Self {
            config,
            remote_config: format!("{REMOTE_DIR}/{REMOTE_CONFIG_NAME}"),
            remote_trace: format!("{REMOTE_DIR}/{REMOTE_TRACE_NAME}"),
        }
    }

    /// The config text to write to the local file before pushing it.
    pub fn config_text(&self) -> String {
        self.config.to_textproto()
    }

    /// Push the local config file to the device.
    pub fn push_command(&self, local_config: &str) -> String {
        format!("adb push {} {}", quote_arg(local_config), self.remote_config)
    }

    /// Start the capture.
    ///
    /// `perfetto` reads the config (`--txt`) and blocks until the configured
    /// duration has elapsed, so the command returns when the trace is whole.
    pub fn start_command(&self) -> String {
        format!(
            "adb shell perfetto --txt -c {} -o {} --background-wait",
            self.remote_config, self.remote_trace
        )
    }

    /// Pull the finished trace back to `local_trace`.
    pub fn pull_command(&self, local_trace: &str) -> String {
        format!("adb pull {} {}", self.remote_trace, quote_arg(local_trace))
    }

    /// Remove the staged config and trace from the device.
    pub fn cleanup_command(&self) -> String {
        format!(
            "adb shell rm -f {} {}",
            self.remote_config, self.remote_trace
        )
    }

    /// The whole run, in order: push, capture, pull, clean up.
    pub fn steps(&self, local_config: &str, local_trace: &str) -> Vec<CaptureStep> {
        vec![
            CaptureStep {
                purpose: "push the trace config",
                command: self.push_command(local_config),
            },
            CaptureStep {
                purpose: "capture the trace",
                command: self.start_command(),
            },
            CaptureStep {
                purpose: "pull the trace",
                command: self.pull_command(local_trace),
            },
            CaptureStep {
                purpose: "remove the staged files",
                command: self.cleanup_command(),
            },
        ]
    }
}

/// Quote one shell argument when it contains whitespace or quotes.
fn quote_arg(argument: &str) -> String {
    if !argument.is_empty()
        && !argument
            .bytes()
            .any(|byte| byte.is_ascii_whitespace() || matches!(byte, b'"' | b'\''))
    {
        argument.to_string()
    } else {
        format!("\"{}\"", argument.replace('"', "\\\""))
    }
}

/// Escape a string for a text-protobuf double-quoted literal.
fn escape_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out
}

/// Render settings grouped by their dotted path.
///
/// Entries that share a message prefix are expected to be contiguous, which
/// is how they come out of the parser and out of sequential `push` calls.
fn render_settings(out: &mut String, settings: &[Setting], depth: usize, indent: usize) {
    let pad = " ".repeat(indent);
    let mut index = 0;
    while index < settings.len() {
        let Some(segment) = settings[index].path.split('.').nth(depth) else {
            index += 1;
            continue;
        };
        let mut end = index + 1;
        while end < settings.len() && settings[end].path.split('.').nth(depth) == Some(segment) {
            end += 1;
        }
        let run = &settings[index..end];
        let leaf = run
            .iter()
            .all(|setting| setting.path.split('.').count() == depth + 1);
        if leaf {
            for setting in run {
                match setting.kind {
                    ScalarKind::Bare => {
                        let _ = writeln!(out, "{pad}{segment}: {}", setting.value);
                    }
                    ScalarKind::String => {
                        let _ = writeln!(out, "{pad}{segment}: \"{}\"", escape_string(&setting.value));
                    }
                }
            }
        } else {
            let _ = writeln!(out, "{pad}{segment} {{");
            render_settings(out, run, depth + 1, indent + 2);
            let _ = writeln!(out, "{pad}}}");
        }
        index = end;
    }
}

// ---------------------------------------------------------------------------
// Text-protobuf parsing
// ---------------------------------------------------------------------------

/// One parsed text-protobuf field.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Field {
    name: String,
    value: Value,
    line: usize,
}

/// A parsed text-protobuf value.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Value {
    /// An unquoted scalar: number, boolean or enum name.
    Word(String),
    /// A quoted string with escapes decoded.
    Str(String),
    /// A nested `{ ... }` or `< ... >` message.
    Message(Vec<Field>),
}

/// One lexical token with its source line.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Word(String),
    Str(String),
    Colon,
    LBrace,
    RBrace,
    LAngle,
    RAngle,
    LBracket,
    RBracket,
    Comma,
    Semi,
}

/// Parse a Perfetto text-protobuf trace config.
///
/// Unknown fields are ignored (protobuf semantics) and settings inside a
/// data-source config are preserved. Syntax errors are reported as
/// `line N: ...` strings. The function never panics, whatever the input.
pub fn parse(text: &str) -> Result<TraceConfig, String> {
    let tokens = tokenize(text)?;
    let mut parser = Parser::new(tokens);
    let fields = parser.parse_message(None)?;
    interpret(&fields)
}

/// Turn the source into tokens, tracking line numbers.
fn tokenize(source: &str) -> Result<Vec<(Token, usize)>, String> {
    let bytes = source.as_bytes();
    let mut tokens = Vec::new();
    let mut pos = 0;
    let mut line = 1;
    while pos < bytes.len() {
        match bytes[pos] {
            b' ' | b'\t' | b'\r' => pos += 1,
            b'\n' => {
                pos += 1;
                line += 1;
            }
            b'#' => {
                while pos < bytes.len() && bytes[pos] != b'\n' {
                    pos += 1;
                }
            }
            b':' => {
                tokens.push((Token::Colon, line));
                pos += 1;
            }
            b'{' => {
                tokens.push((Token::LBrace, line));
                pos += 1;
            }
            b'}' => {
                tokens.push((Token::RBrace, line));
                pos += 1;
            }
            b'<' => {
                tokens.push((Token::LAngle, line));
                pos += 1;
            }
            b'>' => {
                tokens.push((Token::RAngle, line));
                pos += 1;
            }
            b'[' => {
                tokens.push((Token::LBracket, line));
                pos += 1;
            }
            b']' => {
                tokens.push((Token::RBracket, line));
                pos += 1;
            }
            b',' => {
                tokens.push((Token::Comma, line));
                pos += 1;
            }
            b';' => {
                tokens.push((Token::Semi, line));
                pos += 1;
            }
            b'"' | b'\'' => {
                let quote = bytes[pos];
                let start_line = line;
                pos += 1;
                let mut text = String::new();
                let mut closed = false;
                while pos < bytes.len() {
                    let byte = bytes[pos];
                    if byte == quote {
                        pos += 1;
                        closed = true;
                        break;
                    }
                    if byte == b'\n' {
                        line += 1;
                        text.push('\n');
                        pos += 1;
                        continue;
                    }
                    if byte == b'\\' {
                        pos += 1;
                        let Some(character) = source[pos..].chars().next() else {
                            break;
                        };
                        pos += character.len_utf8();
                        match character {
                            'n' => text.push('\n'),
                            'r' => text.push('\r'),
                            't' => text.push('\t'),
                            '\\' => text.push('\\'),
                            '"' => text.push('"'),
                            '\'' => text.push('\''),
                            '0' => text.push('\0'),
                            'x' => {
                                if let Some(hex) = source.get(pos..pos + 2) {
                                    if let Ok(value) = u8::from_str_radix(hex, 16) {
                                        text.push(value as char);
                                        pos += 2;
                                    } else {
                                        text.push('x');
                                    }
                                } else {
                                    text.push('x');
                                }
                            }
                            other => text.push(other),
                        }
                        continue;
                    }
                    let character = source[pos..].chars().next().expect("valid boundary");
                    text.push(character);
                    pos += character.len_utf8();
                }
                if !closed {
                    return Err(format!("line {start_line}: unterminated string"));
                }
                tokens.push((Token::Str(text), start_line));
            }
            _ => {
                let start = pos;
                while pos < bytes.len() {
                    let byte = bytes[pos];
                    if byte.is_ascii_whitespace()
                        || matches!(
                            byte,
                            b':' | b'{'
                                | b'}'
                                | b'<'
                                | b'>'
                                | b'['
                                | b']'
                                | b','
                                | b';'
                                | b'#'
                                | b'"'
                                | b'\''
                        )
                    {
                        break;
                    }
                    pos += 1;
                }
                if pos == start {
                    // Defensive: every byte is trivia, a delimiter or a word
                    // byte, so this cannot loop, but never spin on one byte.
                    pos += 1;
                    continue;
                }
                tokens.push((Token::Word(source[start..pos].to_string()), line));
            }
        }
    }
    Ok(tokens)
}

/// Recursive-descent parser over a token list.
struct Parser {
    tokens: Vec<(Token, usize)>,
    pos: usize,
}

impl Parser {
    fn new(tokens: Vec<(Token, usize)>) -> Self {
        Self { tokens, pos: 0 }
    }

    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos).map(|(token, _)| token)
    }

    fn line(&self) -> usize {
        self.tokens
            .get(self.pos)
            .map(|(_, line)| *line)
            .or_else(|| self.tokens.last().map(|(_, line)| *line))
            .unwrap_or(1)
    }

    fn next(&mut self) -> Option<(Token, usize)> {
        let item = self.tokens.get(self.pos).cloned();
        if item.is_some() {
            self.pos += 1;
        }
        item
    }

    /// Parse fields until `close` (when given) or the end of input.
    fn parse_message(&mut self, close: Option<Token>) -> Result<Vec<Field>, String> {
        let mut fields = Vec::new();
        loop {
            match (self.peek(), &close) {
                (None, None) => return Ok(fields),
                (None, Some(_)) => {
                    return Err(format!(
                        "line {}: unexpected end of input, missing closing delimiter",
                        self.line()
                    ))
                }
                (Some(token), Some(close)) if token == close => {
                    self.pos += 1;
                    return Ok(fields);
                }
                _ => {}
            }
            if matches!(self.peek(), Some(Token::Semi) | Some(Token::Comma)) {
                self.pos += 1;
                continue;
            }
            let (token, line) = self.next().expect("peeked a token");
            let Token::Word(name) = token else {
                return Err(format!("line {line}: expected a field name, found {token:?}"));
            };
            let mut colon = false;
            if self.peek() == Some(&Token::Colon) {
                self.pos += 1;
                colon = true;
            }
            if self.peek() == Some(&Token::LBracket) {
                self.pos += 1;
                loop {
                    match self.peek() {
                        Some(Token::RBracket) => {
                            self.pos += 1;
                            break;
                        }
                        None => return Err(format!("line {line}: unterminated list for '{name}'")),
                        _ => {}
                    }
                    let value = self.parse_value(&name, line)?;
                    fields.push(Field {
                        name: name.clone(),
                        value,
                        line,
                    });
                    if self.peek() == Some(&Token::Comma) {
                        self.pos += 1;
                    }
                }
                continue;
            }
            let value = self.parse_value(&name, line)?;
            if !colon && !matches!(value, Value::Message(_)) {
                return Err(format!("line {line}: expected ':' after '{name}'"));
            }
            fields.push(Field { name, value, line });
        }
    }

    fn parse_value(&mut self, name: &str, line: usize) -> Result<Value, String> {
        match self.next() {
            Some((Token::Word(word), _)) => Ok(Value::Word(word)),
            Some((Token::Str(text), _)) => Ok(Value::Str(text)),
            Some((Token::LBrace, _)) => self
                .parse_message(Some(Token::RBrace))
                .map(Value::Message),
            Some((Token::LAngle, _)) => self
                .parse_message(Some(Token::RAngle))
                .map(Value::Message),
            Some((other, _)) => Err(format!(
                "line {line}: expected a value for '{name}', found {other:?}"
            )),
            None => Err(format!("line {line}: missing value for '{name}'")),
        }
    }
}

/// The text of a scalar field.
fn scalar(field: &Field) -> Result<&str, String> {
    match &field.value {
        Value::Word(text) | Value::Str(text) => Ok(text),
        Value::Message(_) => Err(format!(
            "line {}: '{}' expects a value, not a nested message",
            field.line, field.name
        )),
    }
}

/// The nested fields of a message field.
fn message(field: &Field) -> Result<&[Field], String> {
    match &field.value {
        Value::Message(fields) => Ok(fields),
        Value::Word(_) | Value::Str(_) => Err(format!(
            "line {}: '{}' expects a message, not a scalar",
            field.line, field.name
        )),
    }
}

/// Parse an unsigned integer in decimal (underscores allowed) or `0x` hex.
fn parse_u64(text: &str) -> Option<u64> {
    let cleaned: String = text.trim().chars().filter(|c| *c != '_').collect();
    if let Some(hex) = cleaned
        .strip_prefix("0x")
        .or_else(|| cleaned.strip_prefix("0X"))
    {
        u64::from_str_radix(hex, 16).ok()
    } else {
        cleaned.parse().ok()
    }
}

fn parse_bool(text: &str) -> Option<bool> {
    match text.trim().to_ascii_lowercase().as_str() {
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ => None,
    }
}

fn u32_field(field: &Field) -> Result<u32, String> {
    let text = scalar(field)?;
    let value = parse_u64(text).ok_or_else(|| {
        format!(
            "line {}: '{}' is not an integer: {text}",
            field.line, field.name
        )
    })?;
    u32::try_from(value).map_err(|_| {
        format!(
            "line {}: '{}' does not fit in 32 bits: {value}",
            field.line, field.name
        )
    })
}

fn u64_field(field: &Field) -> Result<u64, String> {
    let text = scalar(field)?;
    parse_u64(text).ok_or_else(|| {
        format!(
            "line {}: '{}' is not an integer: {text}",
            field.line, field.name
        )
    })
}

fn bool_field(field: &Field) -> Result<bool, String> {
    let text = scalar(field)?;
    parse_bool(text).ok_or_else(|| {
        format!(
            "line {}: '{}' is not a boolean: {text}",
            field.line, field.name
        )
    })
}

/// Turn the top-level fields into a [`TraceConfig`].
fn interpret(fields: &[Field]) -> Result<TraceConfig, String> {
    let mut config = TraceConfig {
        duration_ms: 0,
        buffers: Vec::new(),
        max_file_size_bytes: 0,
        file_write_period_ms: 0,
        statsd_logging: false,
        data_sources: Vec::new(),
    };
    for field in fields {
        match field.name.as_str() {
            "duration_ms" => config.duration_ms = u32_field(field)?,
            "max_file_size_bytes" => config.max_file_size_bytes = u64_field(field)?,
            "file_write_period_ms" => config.file_write_period_ms = u32_field(field)?,
            "statsd_logging" => config.statsd_logging = bool_field(field)?,
            "buffers" => config.buffers.push(interpret_buffer(field)?),
            "data_sources" => config.data_sources.push(interpret_data_source(field)?),
            _ => {}
        }
    }
    Ok(config)
}

fn interpret_buffer(field: &Field) -> Result<BufferConfig, String> {
    let mut buffer = BufferConfig::default();
    for inner in message(field)? {
        match inner.name.as_str() {
            "size_kb" => buffer.size_kb = u32_field(inner)?,
            "fill_policy" => {
                let text = scalar(inner)?;
                buffer.fill_policy = FillPolicy::parse(text).ok_or_else(|| {
                    format!("line {}: unknown fill_policy '{text}'", inner.line)
                })?;
            }
            _ => {}
        }
    }
    Ok(buffer)
}

fn interpret_data_source(field: &Field) -> Result<DataSource, String> {
    let mut source = DataSource::default();
    for inner in message(field)? {
        if inner.name != "config" {
            continue;
        }
        for entry in message(inner)? {
            match entry.name.as_str() {
                "name" => source.name = scalar(entry)?.to_string(),
                "target_buffer" => source.target_buffer = u32_field(entry)?,
                _ => collect_settings(entry, &entry.name, &mut source.settings),
            }
        }
    }
    Ok(source)
}

/// Flatten one config entry into dotted scalar settings.
fn collect_settings(field: &Field, path: &str, out: &mut Vec<Setting>) {
    match &field.value {
        Value::Word(text) => out.push(Setting {
            path: path.to_string(),
            value: text.clone(),
            kind: ScalarKind::Bare,
        }),
        Value::Str(text) => out.push(Setting {
            path: path.to_string(),
            value: text.clone(),
            kind: ScalarKind::String,
        }),
        Value::Message(fields) => {
            for inner in fields {
                collect_settings(inner, &format!("{path}.{}", inner.name), out);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REAL_CONFIG: &str = r#"
# Android Studio system trace, edited by hand.
duration_ms: 10000

buffers {
  size_kb: 16384
  fill_policy: RING_BUFFER
}
buffers: {
  size_kb: 4096
}

data_sources {
  config {
    name: "linux.ftrace"
    target_buffer: 0
    ftrace_config {
      ftrace_events: "sched/sched_switch"
      ftrace_events: "sched/sched_waking"
      ftrace_events: "power/cpu_frequency"
      atrace_categories: "gfx"
      atrace_categories: "view"
      atrace_apps: "com.example.app"
      buffer_size_kb: 2048
    }
  }
}
data_sources {
  config {
    name: "linux.process_stats"
    target_buffer: 1
    process_stats_config {
      proc_stats_poll_ms: 1000
    }
  }
}
max_file_size_bytes: 209715200
file_write_period_ms: 2500
statsd_logging: true
"#;

    #[test]
    fn default_config_is_valid() {
        let config = TraceConfig::android_default();
        assert!(config.is_valid(), "{:?}", config.validate());
        assert_eq!(config.duration_ms, 10_000);
        assert_eq!(config.buffers.len(), 2);
        assert_eq!(config.data_sources.len(), 5);
        assert_eq!(
            config.data_sources[0].atrace_categories(),
            vec!["gfx", "view", "input"]
        );
    }

    #[test]
    fn default_round_trips_through_textproto() {
        let config = TraceConfig::android_default();
        let text = config.to_textproto();
        let reparsed = parse(&text).expect("rendered config must parse");
        assert_eq!(config, reparsed);
    }

    #[test]
    fn parse_reads_a_realistic_android_studio_config() {
        let config = parse(REAL_CONFIG).expect("sample must parse");
        assert_eq!(config.duration_ms, 10_000);
        assert_eq!(config.max_file_size_bytes, 209_715_200);
        assert_eq!(config.file_write_period_ms, 2_500);
        assert!(config.statsd_logging);
        assert_eq!(
            config.buffers,
            vec![BufferConfig::new(16_384), BufferConfig::new(4_096)]
        );
        assert_eq!(config.data_sources.len(), 2);

        let ftrace = &config.data_sources[0];
        assert_eq!(ftrace.name, "linux.ftrace");
        assert_eq!(ftrace.target_buffer, 0);
        assert_eq!(
            ftrace.ftrace_events(),
            vec!["sched/sched_switch", "sched/sched_waking", "power/cpu_frequency"]
        );
        assert_eq!(ftrace.values("ftrace_config.atrace_apps"), vec!["com.example.app"]);
        assert_eq!(ftrace.values("ftrace_config.buffer_size_kb"), vec!["2048"]);

        let process = &config.data_sources[1];
        assert_eq!(process.name, "linux.process_stats");
        assert_eq!(process.target_buffer, 1);
        assert_eq!(
            process.values("process_stats_config.proc_stats_poll_ms"),
            vec!["1000"]
        );
    }

    #[test]
    fn realistic_config_round_trips() {
        let config = parse(REAL_CONFIG).unwrap();
        let reparsed = parse(&config.to_textproto()).unwrap();
        assert_eq!(config, reparsed);
    }

    #[test]
    fn parse_ignores_unknown_fields() {
        let config = parse(
            r#"
            duration_ms: 5000
            experimental_flag: true
            unknown_message { nested { value: 3 } }
            buffers { size_kb: 2048 compression: ZSTD }
            data_sources {
              config {
                name: "linux.ftrace"
                future_config { new_setting: 7 }
              }
              producer_name: "ignored"
            }
            "#,
        )
        .expect("unknown fields must not fail");
        assert_eq!(config.duration_ms, 5000);
        assert_eq!(config.buffers, vec![BufferConfig::new(2048)]);
        assert_eq!(
            config.data_sources[0].values("future_config.new_setting"),
            vec!["7"]
        );
    }

    #[test]
    fn parse_accepts_angle_brackets_and_semicolons() {
        let config = parse(
            "duration_ms: 1000; buffers < size_kb: 1024 >; data_sources < config < name: \"linux.ftrace\" > >",
        )
        .expect("angle messages and separators must parse");
        assert_eq!(config.duration_ms, 1000);
        assert_eq!(config.buffers, vec![BufferConfig::new(1024)]);
        assert_eq!(config.data_sources[0].name, "linux.ftrace");
    }

    #[test]
    fn parse_expands_list_syntax() {
        let config = parse(
            r#"
            duration_ms: 1000
            buffers { size_kb: 1024 }
            data_sources {
              config {
                name: "linux.ftrace"
                ftrace_config { ftrace_events: ["sched/sched_switch", "power/cpu_frequency"] }
              }
            }
            "#,
        )
        .unwrap();
        assert_eq!(
            config.data_sources[0].ftrace_events(),
            vec!["sched/sched_switch", "power/cpu_frequency"]
        );
    }

    #[test]
    fn parse_accepts_crlf_and_comments() {
        let source = "duration_ms: 2000\r\n# a comment\r\nbuffers { size_kb: 1024 }\r\n";
        let config = parse(source).unwrap();
        assert_eq!(config.duration_ms, 2000);
        assert_eq!(config.buffers, vec![BufferConfig::new(1024)]);
    }

    #[test]
    fn parse_accepts_single_quoted_strings() {
        let config = parse("duration_ms: 1000 data_sources { config { name: 'linux.ftrace' } }")
            .unwrap();
        assert_eq!(config.data_sources[0].name, "linux.ftrace");
    }

    #[test]
    fn parse_rejects_unterminated_string() {
        let error = parse("duration_ms: 1000 data_sources { config { name: \"linux.ftrace } }")
            .expect_err("unterminated string must fail");
        assert!(error.contains("unterminated string"), "{error}");
    }

    #[test]
    fn parse_rejects_unclosed_message() {
        let error = parse("buffers { size_kb: 1024").expect_err("unclosed message must fail");
        assert!(error.contains("missing closing delimiter"), "{error}");
    }

    #[test]
    fn parse_rejects_missing_value() {
        assert!(parse("duration_ms:").is_err());
        assert!(parse("duration_ms: :").is_err());
        assert!(parse("duration_ms: [1, 2").is_err());
    }

    #[test]
    fn malformed_inputs_never_panic() {
        let malformed = [
            "{{{{",
            "duration_ms",
            "duration_ms:",
            "duration_ms: :",
            "buffers {",
            "data_sources { config { name: \"x\" }",
            "\"unterminated",
            "duration_ms: [1, 2",
            "buffers { size_kb: nope }",
            "x: 0x",
            "a { b: 1 } }",
            "< < <",
            "data_sources { config { ftrace_config { ftrace_events: [ } } }",
            "duration_ms: 999999999999999999999999",
            "\\",
            "name: é",
        ];
        for input in malformed {
            // Any panic fails the test; a returned error is the expected path.
            let _ = parse(input);
        }
        // The empty document is legal text-protobuf and yields an empty config.
        let empty = parse("").expect("empty document is legal");
        assert_eq!(empty.duration_ms, 0);
        assert!(!empty.is_valid());
    }

    #[test]
    fn parse_numbers_with_separators_and_hex() {
        let config = parse("duration_ms: 10_000 max_file_size_bytes: 0x1000").unwrap();
        assert_eq!(config.duration_ms, 10_000);
        assert_eq!(config.max_file_size_bytes, 4_096);
    }

    #[test]
    fn parse_boolean_variants() {
        assert!(parse("statsd_logging: true").unwrap().statsd_logging);
        assert!(parse("statsd_logging: 1").unwrap().statsd_logging);
        assert!(!parse("statsd_logging: FALSE").unwrap().statsd_logging);
        assert!(parse("statsd_logging: maybe").is_err());
    }

    #[test]
    fn parse_fill_policy_variants() {
        let discard = parse("buffers { size_kb: 1024 fill_policy: DISCARD }").unwrap();
        assert_eq!(discard.buffers[0].fill_policy, FillPolicy::Discard);
        let ring = parse("buffers { size_kb: 1024 fill_policy: ring }").unwrap();
        assert_eq!(ring.buffers[0].fill_policy, FillPolicy::RingBuffer);
        assert!(parse("buffers { size_kb: 1024 fill_policy: NOPE }").is_err());
    }

    #[test]
    fn duration_parsing_accepts_units() {
        assert_eq!(parse_duration("500"), Some(500));
        assert_eq!(parse_duration("500ms"), Some(500));
        assert_eq!(parse_duration("10s"), Some(10_000));
        assert_eq!(parse_duration("2 m"), Some(120_000));
        assert_eq!(parse_duration("1h"), Some(3_600_000));
        assert_eq!(parse_duration("30sec"), Some(30_000));
    }

    #[test]
    fn duration_parsing_rejects_garbage() {
        assert_eq!(parse_duration(""), None);
        assert_eq!(parse_duration("s"), None);
        assert_eq!(parse_duration("10 fortnights"), None);
        assert_eq!(parse_duration("1.5s"), None);
        // 5 hours does not fit u32 milliseconds? It does; use an overflow.
        assert_eq!(parse_duration("5000000h"), None);
    }

    #[test]
    fn format_duration_examples() {
        assert_eq!(format_duration(0), "0 ms");
        assert_eq!(format_duration(500), "500 ms");
        assert_eq!(format_duration(1_000), "1 s");
        assert_eq!(format_duration(1_500), "1.5 s");
        assert_eq!(format_duration(10_000), "10 s");
        assert_eq!(format_duration(90_000), "1 min 30 s");
        assert_eq!(format_duration(120_000), "2 min");
    }

    #[test]
    fn validate_flags_out_of_range_duration() {
        let mut config = TraceConfig::android_default();
        config.duration_ms = 10;
        assert!(config.validate().iter().any(|issue| issue.field == "duration_ms" && issue.severity == Severity::Error));
        config.duration_ms = MAX_DURATION_MS + 1;
        assert!(config.validate().iter().any(|issue| issue.field == "duration_ms" && issue.severity == Severity::Error));
        config.duration_ms = MIN_DURATION_MS;
        assert!(config.is_valid());
    }

    #[test]
    fn validate_flags_empty_buffers_and_sources() {
        let mut config = TraceConfig::android_default();
        config.buffers.clear();
        config.data_sources.clear();
        let errors = config.errors();
        assert!(errors.iter().any(|issue| issue.field == "buffers"));
        assert!(errors.iter().any(|issue| issue.field == "data_sources"));
        assert!(!config.is_valid());
    }

    #[test]
    fn validate_flags_target_buffer_out_of_range() {
        let mut config = TraceConfig::android_default();
        config.data_sources[0].target_buffer = 9;
        let errors = config.errors();
        assert!(errors.iter().any(|issue| issue.message.contains("targets buffer 9")));
    }

    #[test]
    fn validate_warns_on_duplicate_source() {
        let mut config = TraceConfig::android_default();
        let duplicate = config.data_sources[0].clone();
        config.data_sources.push(duplicate);
        let warnings: Vec<_> = config
            .validate()
            .into_iter()
            .filter(|issue| issue.severity == Severity::Warning)
            .collect();
        assert!(warnings.iter().any(|issue| issue.message.contains("listed more than once")));
    }

    #[test]
    fn validate_warns_on_small_file_cap_and_fast_flush() {
        let mut config = TraceConfig::android_default();
        config.max_file_size_bytes = 4096;
        config.file_write_period_ms = 100;
        let warnings: Vec<_> = config
            .validate()
            .into_iter()
            .filter(|issue| issue.severity == Severity::Warning)
            .collect();
        assert_eq!(warnings.len(), 2);
        assert!(config.is_valid(), "warnings alone do not invalidate a config");
    }

    #[test]
    fn validate_flags_too_small_buffer() {
        let mut config = TraceConfig::android_default();
        config.buffers[0].size_kb = 1;
        assert!(config.errors().iter().any(|issue| issue.field == "buffers"));
    }

    #[test]
    fn clamped_bounds_duration_and_buffers() {
        let config = TraceConfig {
            duration_ms: 5,
            buffers: vec![BufferConfig::new(0), BufferConfig::new(u32::MAX)],
            max_file_size_bytes: 0,
            file_write_period_ms: 0,
            statsd_logging: false,
            data_sources: Vec::new(),
        };
        let clamped = config.clamped();
        assert_eq!(clamped.duration_ms, MIN_DURATION_MS);
        assert_eq!(clamped.buffers[0].size_kb, MIN_BUFFER_KB);
        assert_eq!(clamped.buffers[1].size_kb, MAX_BUFFER_KB);

        let mut empty = TraceConfig::android_default();
        empty.buffers.clear();
        assert_eq!(empty.clamped().buffers, vec![BufferConfig::default()]);

        let mut too_many = TraceConfig::android_default();
        too_many.buffers = vec![BufferConfig::new(2048); MAX_BUFFERS + 3];
        assert_eq!(too_many.clamped().buffers.len(), MAX_BUFFERS);
    }

    #[test]
    fn split_buffer_evenly_across_cpus() {
        assert_eq!(split_buffer_kb(16_384, 8), vec![2048; 8]);
        assert_eq!(split_buffer_kb(1_000, 3), vec![334, 333, 333]);
        assert_eq!(split_buffer_kb(1_000, 1), vec![1_000]);
        assert_eq!(split_buffer_kb(1_000, 0), Vec::<u32>::new());
    }

    #[test]
    fn per_cpu_buffer_uses_first_ring_buffer() {
        let config = TraceConfig::android_default();
        assert_eq!(config.per_cpu_buffer_kb(4), vec![4096; 4]);
        let mut empty = TraceConfig::android_default();
        empty.buffers.clear();
        assert!(empty.per_cpu_buffer_kb(4).is_empty());
    }

    #[test]
    fn max_trace_bytes_uses_file_cap() {
        let mut config = TraceConfig::android_default();
        assert_eq!(config.total_buffer_bytes(), 20 * 1024 * 1024);
        assert_eq!(config.max_trace_bytes(), 20 * 1024 * 1024);
        config.max_file_size_bytes = 1024 * 1024;
        assert_eq!(config.max_trace_bytes(), 1024 * 1024);
        config.max_file_size_bytes = 1024 * 1024 * 1024;
        assert_eq!(config.max_trace_bytes(), 20 * 1024 * 1024);
    }

    #[test]
    fn summary_mentions_duration_and_sources() {
        let summary = TraceConfig::android_default().summary();
        assert_eq!(summary, "10 s - 20 MB - 5 data source(s)");
    }

    #[test]
    fn human_bytes_examples() {
        assert_eq!(human_bytes(0), "0 B");
        assert_eq!(human_bytes(512), "512 B");
        assert_eq!(human_bytes(3 * 1024), "3 KB");
        assert_eq!(human_bytes(20 * 1024 * 1024), "20 MB");
        assert_eq!(human_bytes(2 * 1024 * 1024 * 1024), "2.0 GB");
    }

    #[test]
    fn capture_plan_commands_in_order() {
        let plan = CapturePlan::new(TraceConfig::android_default());
        let steps = plan.steps("C:\\traces\\config.pbtxt", "C:\\traces\\out.perfetto-trace");
        assert_eq!(steps.len(), 4);
        assert_eq!(steps[0].purpose, "push the trace config");
        assert_eq!(
            steps[0].command,
            "adb push C:\\traces\\config.pbtxt /data/local/tmp/ruststudio-trace.pbtxt"
        );
        assert_eq!(
            steps[1].command,
            "adb shell perfetto --txt -c /data/local/tmp/ruststudio-trace.pbtxt -o /data/local/tmp/ruststudio-trace.perfetto-trace --background-wait"
        );
        assert_eq!(
            steps[2].command,
            "adb pull /data/local/tmp/ruststudio-trace.perfetto-trace C:\\traces\\out.perfetto-trace"
        );
        assert_eq!(
            steps[3].command,
            "adb shell rm -f /data/local/tmp/ruststudio-trace.pbtxt /data/local/tmp/ruststudio-trace.perfetto-trace"
        );
    }

    #[test]
    fn capture_plan_quotes_paths_with_spaces() {
        let plan = CapturePlan::new(TraceConfig::android_default());
        assert_eq!(
            plan.push_command("C:\\Users\\me\\My Traces\\config.pbtxt"),
            "adb push \"C:\\Users\\me\\My Traces\\config.pbtxt\" /data/local/tmp/ruststudio-trace.pbtxt"
        );
        assert!(plan
            .pull_command("C:\\Users\\me\\My Traces\\out.perfetto-trace")
            .contains("\"C:\\Users\\me\\My Traces\\out.perfetto-trace\""));
        assert_eq!(quote_arg("plain"), "plain");
    }

    #[test]
    fn capture_plan_config_text_is_the_rendered_config() {
        let config = TraceConfig::android_default();
        let plan = CapturePlan::new(config.clone());
        assert_eq!(plan.config_text(), config.to_textproto());
    }

    #[test]
    fn data_source_helpers_read_categories() {
        let mut source = DataSource::new(FTRACE_SOURCE);
        source.push_string("ftrace_config.atrace_categories", "gfx");
        source.push_bare("ftrace_config.buffer_size_kb", "2048");
        assert_eq!(source.atrace_categories(), vec!["gfx"]);
        assert!(source.ftrace_events().is_empty());
        assert_eq!(source.values("ftrace_config.buffer_size_kb"), vec!["2048"]);
        assert_eq!(source.settings[1].kind, ScalarKind::Bare);
    }

    #[test]
    fn push_guesses_scalar_kind() {
        let mut source = DataSource::new(PROCESS_STATS_SOURCE);
        source.push("process_stats_config.proc_stats_poll_ms", "1000");
        source.push("process_stats_config.scan_all_processes", "true");
        source.push("process_stats_config.note", "hello world");
        assert_eq!(source.settings[0].kind, ScalarKind::Bare);
        assert_eq!(source.settings[1].kind, ScalarKind::Bare);
        assert_eq!(source.settings[2].kind, ScalarKind::String);
    }

    #[test]
    fn strings_with_escapes_round_trip() {
        let mut source = DataSource::new(FTRACE_SOURCE);
        source.push_string("ftrace_config.atrace_apps", "a\"b\\c\nd\te");
        let mut config = TraceConfig::android_default();
        config.data_sources = vec![source];
        let reparsed = parse(&config.to_textproto()).unwrap();
        assert_eq!(reparsed.data_sources[0].values("ftrace_config.atrace_apps"), vec!["a\"b\\c\nd\te"]);
        assert_eq!(reparsed, config);
    }

    #[test]
    fn issue_display_is_readable() {
        let issue = Issue {
            severity: Severity::Error,
            field: "duration_ms",
            message: "too short".to_string(),
        };
        assert_eq!(issue.to_string(), "error: duration_ms: too short");
    }

    #[test]
    fn unicode_in_strings_survives_parsing() {
        let config = parse("duration_ms: 1000 data_sources { config { name: \"linux.ftrace\" ftrace_config { atrace_apps: \"café\" } } }").unwrap();
        assert_eq!(
            config.data_sources[0].values("ftrace_config.atrace_apps"),
            vec!["café"]
        );
    }
}
