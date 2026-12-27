//! GUI-independent device controls for REMU.
//!
//! The module exposes the same live operations used by the native Win32
//! Settings / Device Controls panel: battery simulation, mock GPS and CSV/GPX
//! route playback, live motion sensors and orientation presets, audio volume /
//! mute / microphone opt-in, authenticated ADB app and file operations, and a
//! host webcam preview backend. Keeping these APIs out of the window crate
//! means headless tests, the CLI, MCP consumers and alternative front-ends can
//! drive the same device state without depending on Win32.

#![warn(missing_docs)]
#![deny(unsafe_op_in_unsafe_fn)]

use std::{
    io,
    path::Path,
    sync::{
        atomic::{AtomicBool, AtomicU16, Ordering},
        mpsc::{sync_channel, Receiver, SyncSender},
        Mutex,
    },
    thread::JoinHandle,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use remu_adb::{parse_route_csv, parse_route_gpx, Adb};

pub mod webcam;

pub use remu_adb::{BatteryState, LocationFix};
pub use remu_machine::machine::{SensorState, SensorsHandle};
pub use remu_virtio::snd::AudioControl;
pub use webcam::{
    enumerate_webcams, synthetic_rgb_frame, MediaFoundationWebcam, WebcamConfig, WebcamDevice,
    WebcamFrame, WebcamPreview, WebcamStats,
};

/// Human-readable Android version of the verified Cuttlefish guest image.
pub const ANDROID_VERSION: &str = "Android 17 (Cuttlefish build 17174557)";

/// Static memory/performance profile metadata shown by device controls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProfileInfo {
    /// Stable profile identifier accepted by `remu start --profile`.
    pub id: &'static str,
    /// Display label.
    pub label: &'static str,
    /// Guest RAM in MiB.
    pub ram_mib: u64,
    /// Short trade-off description.
    pub description: &'static str,
}

/// Available device profiles (kept in sync with `remu start --profile`).
pub const PROFILES: &[ProfileInfo] = &[
    ProfileInfo {
        id: "low-memory",
        label: "Low memory",
        ram_mib: 1536,
        description: "Lowest fully usable configuration; 1024 MiB fails under pressure.",
    },
    ProfileInfo {
        id: "balanced",
        label: "Balanced",
        ram_mib: 2048,
        description: "Default profile for normal app and settings use.",
    },
    ProfileInfo {
        id: "performance",
        label: "Performance",
        ram_mib: 4096,
        description: "More guest RAM for heavier workloads.",
    },
];

/// Returns profile metadata for a CLI profile identifier.
pub fn profile_info(id: &str) -> Option<&'static ProfileInfo> {
    PROFILES.iter().find(|p| p.id == id)
}

/// Returns a human-readable profile label inferred from the boot RAM size.
pub fn profile_label_for_ram(ram_mib: u64) -> String {
    match PROFILES.iter().find(|p| p.ram_mib == ram_mib) {
        Some(p) => format!("{} ({} MiB)", p.label, p.ram_mib),
        None => format!("Custom ({ram_mib} MiB)"),
    }
}

/// Static and live metadata describing the emulator session in the panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceSummary {
    /// Active (or next-start) profile label.
    pub profile: String,
    /// Guest Android version string.
    pub android_version: String,
    /// Logical display resolution (`WxH`).
    pub resolution: String,
    /// Logical display density in DPI.
    pub dpi: u32,
    /// Guest RAM in MiB.
    pub ram_mib: u64,
    /// Local ADB port, when configured.
    pub adb_port: Option<u16>,
    /// Device-scoped ADB serial (`127.0.0.1:port`), when configured.
    pub adb_serial: Option<String>,
}

impl DeviceSummary {
    /// Builds summary metadata for the current windowed session.
    pub fn new(
        profile: impl Into<String>,
        width: u32,
        height: u32,
        dpi: u32,
        ram_mib: u64,
        adb_port: Option<u16>,
    ) -> Self {
        Self {
            profile: profile.into(),
            android_version: ANDROID_VERSION.to_owned(),
            resolution: format!("{width}x{height}"),
            dpi,
            ram_mib,
            adb_port,
            adb_serial: adb_port.map(|p| format!("127.0.0.1:{p}")),
        }
    }

    /// Complete panel header text (profile, Android version, display, memory).
    pub fn header_lines(&self) -> String {
        format!(
            "Profile: {}   |   Memory profile: {} MiB\nAndroid: {}\nDisplay: {} @ {} DPI   |   ADB: {}\nChanges to profile, display or camera source require a restart.",
            self.profile,
            self.ram_mib,
            self.android_version,
            self.resolution,
            self.dpi,
            self.adb_serial.as_deref().unwrap_or("disabled")
        )
    }
}

/// Android orientation presets translated into deterministic sensor vectors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrientationPreset {
    /// Upright portrait, gravity on +Y.
    Portrait,
    /// Rotated 90 degrees counter-clockwise; gravity on +X.
    LandscapeLeft,
    /// Rotated 90 degrees clockwise; gravity on -X.
    LandscapeRight,
    /// Upside-down portrait; gravity on -Y.
    UpsideDown,
}

impl OrientationPreset {
    /// All presets in display order.
    pub const ALL: [Self; 4] = [
        Self::Portrait,
        Self::LandscapeLeft,
        Self::LandscapeRight,
        Self::UpsideDown,
    ];

    /// Human-readable preset label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Portrait => "Portrait (0 deg)",
            Self::LandscapeLeft => "Landscape left (90 deg)",
            Self::LandscapeRight => "Landscape right (270 deg)",
            Self::UpsideDown => "Upside down (180 deg)",
        }
    }

    /// Rotation angle in degrees (`0/90/270/180`).
    pub fn degrees(self) -> u16 {
        match self {
            Self::Portrait => 0,
            Self::LandscapeLeft => 90,
            Self::LandscapeRight => 270,
            Self::UpsideDown => 180,
        }
    }

    /// Parses a CLI/UI preset name.
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "portrait" | "0" => Some(Self::Portrait),
            "landscape-left" | "left" | "90" => Some(Self::LandscapeLeft),
            "landscape-right" | "right" | "270" => Some(Self::LandscapeRight),
            "upside-down" | "inverted" | "180" => Some(Self::UpsideDown),
            _ => None,
        }
    }
}

/// Builds a live [`SensorState`] for an orientation preset. Gyroscope stays at
/// rest and the ambient magnetic field stays at its default vector.
pub fn orientation_state(preset: OrientationPreset) -> SensorState {
    let g = 9.806_65f32;
    let accel = match preset {
        OrientationPreset::Portrait => [0.0, g, 0.0],
        OrientationPreset::LandscapeLeft => [g, 0.0, 0.0],
        OrientationPreset::LandscapeRight => [-g, 0.0, 0.0],
        OrientationPreset::UpsideDown => [0.0, -g, 0.0],
    };
    SensorState {
        accel,
        gyro: [0.0, 0.0, 0.0],
        mag: [0.0, 40.0, 0.0],
    }
}

/// Parses Android `dumpsys battery` output into a [`BatteryState`].
pub fn parse_battery_dump(text: &str) -> Option<BatteryState> {
    let mut state = BatteryState::default();
    let mut seen = [false; 5];
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        match key {
            "level" => {
                if let Ok(v) = value.parse::<u8>() {
                    state.level = v;
                    seen[0] = true;
                }
            }
            "status" => {
                if let Ok(v) = value.parse::<u8>() {
                    state.charging_status = v;
                    seen[1] = true;
                }
            }
            "AC powered" => {
                if let Ok(v) = value.parse::<bool>() {
                    state.ac_powered = v;
                    seen[2] = true;
                }
            }
            "USB powered" => {
                if let Ok(v) = value.parse::<bool>() {
                    state.usb_powered = v;
                    seen[3] = true;
                }
            }
            "temperature" => {
                if let Ok(v) = value.parse::<i32>() {
                    state.temperature_tenths_c = v;
                    seen[4] = true;
                }
            }
            _ => {}
        }
    }
    if seen.iter().any(|&s| s) && state.validate().is_ok() {
        Some(state)
    } else {
        None
    }
}

/// Formats battery state for compact status labels.
pub fn format_battery(state: &BatteryState) -> String {
    let status = match state.charging_status {
        1 => "Unknown",
        2 => "Charging",
        3 => "Discharging",
        4 => "Not charging",
        5 => "Full",
        _ => "Invalid",
    };
    format!(
        "{}% {} AC={} USB={} temp={:.1} C",
        state.level,
        status,
        if state.ac_powered { "on" } else { "off" },
        if state.usb_powered { "on" } else { "off" },
        f64::from(state.temperature_tenths_c) / 10.0
    )
}

/// Returns a fixed-location simulated GPS fix using only Android 17's supported
/// shell inputs (latitude, longitude and accuracy).
pub fn simulated_fix(latitude: f64, longitude: f64, accuracy_m: f64) -> LocationFix {
    LocationFix {
        latitude,
        longitude,
        accuracy_m,
        ..LocationFix::default()
    }
}

/// Live state of CSV/GPX route playback.
#[derive(Clone, Debug, PartialEq)]
pub struct RouteStatus {
    /// Number of loaded waypoints.
    pub total: usize,
    /// Index of the next waypoint to emit (`0..=total`).
    pub index: usize,
    /// Whether playback is currently running.
    pub playing: bool,
    /// Waypoint most recently returned by [`DeviceControl::route_poll_due`].
    pub last: Option<LocationFix>,
}

/// Deterministic route playback state machine driven by a UI timer.
#[derive(Clone, Debug, Default)]
pub struct RoutePlayback {
    fixes: Vec<LocationFix>,
    index: usize,
    playing: bool,
    interval: Duration,
    next_due: Option<Instant>,
    last: Option<LocationFix>,
}

impl RoutePlayback {
    /// Loads validated fixes from CSV or GPX text based on `format`
    /// (`"csv"` / `"gpx"`, case-insensitive).
    pub fn load_text(format: &str, text: &str) -> Result<usize, String> {
        let fixes = match format.trim().to_ascii_lowercase().as_str() {
            "csv" => parse_route_csv(text),
            "gpx" => parse_route_gpx(text),
            other => {
                return Err(format!(
                    "unsupported route format `{other}` (use csv or gpx)"
                ))
            }
        }
        .map_err(|e| e.to_string())?;
        if fixes.is_empty() {
            return Err("route file contains no waypoints".to_owned());
        }
        let len = fixes.len();
        let mut player = Self {
            fixes,
            ..Self::default()
        };
        player.reset_index();
        Ok(len)
    }

    fn reset_index(&mut self) {
        self.index = 0;
        self.playing = false;
        self.next_due = None;
        self.last = None;
    }

    /// Replaces the loaded fixes and stops playback.
    pub fn set_fixes(&mut self, fixes: Vec<LocationFix>) -> Result<usize, String> {
        if fixes.is_empty() {
            return Err("route contains no waypoints".to_owned());
        }
        for fix in &fixes {
            fix.validate().map_err(|e| e.to_string())?;
        }
        let len = fixes.len();
        self.fixes = fixes;
        self.reset_index();
        Ok(len)
    }

    /// Number of loaded waypoints.
    pub fn len(&self) -> usize {
        self.fixes.len()
    }

    /// Whether no route is loaded.
    pub fn is_empty(&self) -> bool {
        self.fixes.is_empty()
    }

    /// Starts or restarts playback at `interval_ms` per waypoint (`20..=60_000`).
    pub fn start(&mut self, interval_ms: u64, now: Instant) -> Result<usize, String> {
        if self.fixes.is_empty() {
            return Err("load a CSV or GPX route before playing".to_owned());
        }
        let interval_ms = interval_ms.clamp(20, 60_000);
        self.index = 0;
        self.playing = true;
        self.interval = Duration::from_millis(interval_ms);
        self.next_due = Some(now);
        self.last = None;
        Ok(self.fixes.len())
    }

    /// Stops playback while retaining the loaded route.
    pub fn stop(&mut self) {
        self.playing = false;
        self.next_due = None;
    }

    /// Clears the loaded route and stops playback.
    pub fn clear(&mut self) {
        self.fixes.clear();
        self.reset_index();
    }

    /// Returns current route status.
    pub fn status(&self) -> RouteStatus {
        RouteStatus {
            total: self.fixes.len(),
            index: self.index,
            playing: self.playing,
            last: self.last,
        }
    }

    /// Returns the next due waypoint at `now`, advancing bounded state.
    pub fn poll_due(&mut self, now: Instant) -> Option<LocationFix> {
        if !self.playing {
            return None;
        }
        let due = self.next_due?;
        if now < due {
            return None;
        }
        let fix = *self.fixes.get(self.index)?;
        self.last = Some(fix);
        self.index += 1;
        if self.index >= self.fixes.len() {
            // Final waypoint is returned once, then playback stops.
            self.playing = false;
            self.next_due = None;
        } else {
            self.next_due = Some(now + self.interval);
        }
        Some(fix)
    }
}

/// Single-worker bounded job queue used to keep ADB and file work off the UI
/// thread without spawning one thread per control.
pub struct WorkQueue {
    tx: Option<SyncSender<Box<dyn FnOnce() + Send + 'static>>>,
    handle: Option<JoinHandle<()>>,
}

impl WorkQueue {
    /// Spawns one named worker thread with a bounded queue of `capacity` jobs.
    pub fn new(name: &str, capacity: usize) -> io::Result<Self> {
        type Job = Box<dyn FnOnce() + Send + 'static>;
        let (tx, rx): (SyncSender<Job>, Receiver<Job>) = sync_channel(capacity.max(1));
        let handle = std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || {
                while let Ok(job) = rx.recv() {
                    job();
                }
            })?;
        Ok(Self {
            tx: Some(tx),
            handle: Some(handle),
        })
    }

    /// Enqueues `job` without blocking. Returns an error when the bounded queue
    /// is full or the worker has stopped.
    pub fn try_submit<F>(&self, job: F) -> Result<(), String>
    where
        F: FnOnce() + Send + 'static,
    {
        let Some(tx) = &self.tx else {
            return Err("work queue is shutting down".to_owned());
        };
        tx.try_send(Box::new(job))
            .map_err(|e| format!("device control queue is busy: {e}"))
    }
}

impl Drop for WorkQueue {
    fn drop(&mut self) {
        // Close the channel first so the worker exits after draining, then join.
        self.tx.take();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// Shared live device-control facade used by the Win32 panel and public API
/// consumers.
pub struct DeviceControl {
    adb: Option<Adb>,
    sensors: Option<SensorsHandle>,
    audio: Option<AudioControl>,
    summary: DeviceSummary,
    route: Mutex<RoutePlayback>,
    gps_simulated: AtomicBool,
    adb_online: AtomicBool,
    orientation: AtomicU16,
    started_unix: u64,
}

impl DeviceControl {
    /// Creates a live control facade. `adb_port` selects the authenticated
    /// device-scoped ADB endpoint; omitted components degrade to clear errors
    /// instead of panicking.
    pub fn new(
        summary: DeviceSummary,
        adb_port: Option<u16>,
        sensors: Option<SensorsHandle>,
        audio: Option<AudioControl>,
    ) -> Self {
        Self {
            adb: adb_port.map(Adb::new),
            sensors,
            audio,
            summary,
            route: Mutex::new(RoutePlayback::default()),
            gps_simulated: AtomicBool::new(false),
            adb_online: AtomicBool::new(false),
            orientation: AtomicU16::new(0),
            started_unix: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0),
        }
    }

    /// Static session summary metadata.
    pub fn summary(&self) -> &DeviceSummary {
        &self.summary
    }

    /// Unix timestamp when this control facade was created.
    pub fn started_unix(&self) -> u64 {
        self.started_unix
    }

    /// Device-scoped ADB client, when ADB is configured.
    pub fn adb(&self) -> Option<&Adb> {
        self.adb.as_ref()
    }

    fn require_adb(&self) -> Result<&Adb, String> {
        self.adb
            .as_ref()
            .ok_or_else(|| "ADB is disabled for this session (start with --adb-port)".to_owned())
    }

    /// Whether the last ADB operation succeeded.
    pub fn adb_online(&self) -> bool {
        self.adb_online.load(Ordering::Acquire)
    }

    /// Human-readable emulator status line (VM running + ADB state).
    pub fn status_text(&self) -> String {
        let vm = "VM running (WHPX)";
        match (&self.adb, self.adb_online()) {
            (None, _) => format!("{vm}; ADB disabled"),
            (Some(adb), true) => format!("{vm}; ADB online ({})", adb.serial()),
            (Some(_), false) => format!("{vm}; ADB ready/not yet queried"),
        }
    }

    fn run_adb<T>(&self, f: impl FnOnce(&Adb) -> io::Result<T>) -> Result<T, String> {
        let adb = self.require_adb()?;
        match f(adb) {
            Ok(v) => {
                self.adb_online.store(true, Ordering::Release);
                Ok(v)
            }
            Err(e) => Err(e.to_string()),
        }
    }

    /// Queries raw `dumpsys battery` output.
    pub fn battery_status(&self) -> Result<String, String> {
        self.run_adb(|adb| adb.battery_status())
    }

    /// Queries and parses Android's current battery state.
    pub fn battery_state(&self) -> Result<BatteryState, String> {
        let raw = self.battery_status()?;
        parse_battery_dump(&raw).ok_or_else(|| "could not parse dumpsys battery output".to_owned())
    }

    /// Applies a validated simulated battery state.
    pub fn set_battery(&self, state: &BatteryState) -> Result<(), String> {
        self.run_adb(|adb| adb.set_battery(state))
    }

    /// Resets simulated battery fields to the guest HAL defaults.
    pub fn reset_battery(&self) -> Result<(), String> {
        self.run_adb(|adb| adb.reset_battery())
    }

    /// Pushes a mock GPS fix (lat/lon/accuracy only; route fields are ignored by
    /// Android 17's shell test provider).
    pub fn gps_apply(&self, fix: &LocationFix) -> Result<(), String> {
        fix.validate().map_err(|e| e.to_string())?;
        self.run_adb(|adb| adb.set_mock_location(fix))?;
        self.gps_simulated.store(true, Ordering::Release);
        Ok(())
    }

    /// Removes the mock-location provider and restores shell AppOp defaults.
    pub fn gps_clear(&self) -> Result<(), String> {
        self.run_adb(|adb| adb.clear_mock_location())?;
        self.route.lock().unwrap_or_else(|p| p.into_inner()).stop();
        self.gps_simulated.store(false, Ordering::Release);
        Ok(())
    }

    /// Whether a simulated/mock location is currently active.
    pub fn gps_simulated(&self) -> bool {
        self.gps_simulated.load(Ordering::Acquire)
    }

    /// Loads a CSV or GPX route file and validates all waypoints.
    pub fn route_load_file(&self, path: &Path) -> Result<usize, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read route {}: {e}", path.display()))?;
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let format = if ext == "gpx" { "gpx" } else { "csv" };
        let count = RoutePlayback::load_text(format, &text)?;
        let fixes = match format {
            "gpx" => parse_route_gpx(&text),
            _ => parse_route_csv(&text),
        }
        .map_err(|e| e.to_string())?;
        let mut route = self.route.lock().unwrap_or_else(|p| p.into_inner());
        route.set_fixes(fixes)?;
        Ok(count)
    }

    /// Loads route waypoints from in-memory text (`csv` or `gpx`).
    pub fn route_load_text(&self, format: &str, text: &str) -> Result<usize, String> {
        RoutePlayback::load_text(format, text)?;
        let fixes = match format.trim().to_ascii_lowercase().as_str() {
            "gpx" => parse_route_gpx(text),
            _ => parse_route_csv(text),
        }
        .map_err(|e| e.to_string())?;
        let mut route = self.route.lock().unwrap_or_else(|p| p.into_inner());
        route.set_fixes(fixes)
    }

    /// Starts route playback with an interval per waypoint in milliseconds.
    pub fn route_start(&self, interval_ms: u64) -> Result<usize, String> {
        let mut route = self.route.lock().unwrap_or_else(|p| p.into_inner());
        route.start(interval_ms, Instant::now())
    }

    /// Stops route playback while keeping the route loaded.
    pub fn route_stop(&self) {
        self.route.lock().unwrap_or_else(|p| p.into_inner()).stop();
    }

    /// Clears the loaded route and stops playback.
    pub fn route_clear(&self) {
        self.route.lock().unwrap_or_else(|p| p.into_inner()).clear();
    }

    /// Returns route playback status.
    pub fn route_status(&self) -> RouteStatus {
        self.route
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .status()
    }

    /// Returns the next due waypoint for the caller to apply via
    /// [`Self::gps_apply`] on its work queue.
    pub fn route_poll_due(&self) -> Option<LocationFix> {
        self.route
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .poll_due(Instant::now())
    }

    /// Returns the live motion-sensor control handle.
    pub fn sensors_handle(&self) -> Option<&SensorsHandle> {
        self.sensors.as_ref()
    }

    /// Current live sensor state and emitted frame count.
    pub fn sensor_snapshot(&self) -> Option<(SensorState, u64)> {
        self.sensors
            .as_ref()
            .map(|handle| (handle.state(), handle.emitted()))
    }

    /// Replaces all live sensor vectors (validated finite).
    pub fn set_sensors(&self, state: SensorState) -> Result<(), String> {
        let handle = self
            .sensors
            .as_ref()
            .ok_or_else(|| "motion sensors are not attached to this VM".to_owned())?;
        handle.set_state(state).map_err(|e| e.to_string())
    }

    /// Applies an orientation preset to the live gravity vector and records the
    /// selected rotation angle.
    pub fn apply_orientation(&self, preset: OrientationPreset) -> Result<(), String> {
        self.set_sensors(orientation_state(preset))?;
        self.orientation.store(preset.degrees(), Ordering::Release);
        Ok(())
    }

    /// Restores default portrait sensor values.
    pub fn reset_sensors(&self) -> Result<(), String> {
        self.apply_orientation(OrientationPreset::Portrait)
    }

    /// Last orientation preset angle selected through the panel/API.
    pub fn orientation_degrees(&self) -> u16 {
        self.orientation.load(Ordering::Acquire)
    }

    /// Applies an Android display rotation (`0`, `90`, `180` or `270` degrees)
    /// through the authenticated ADB shell settings used by the toolbar Rotate
    /// action. This blocks, so front-ends should call it from a work queue.
    pub fn set_display_rotation(&self, degrees: u16) -> Result<(), String> {
        let user_rotation = match degrees {
            0 => 0,
            90 => 1,
            180 => 2,
            270 => 3,
            other => return Err(format!("unsupported rotation angle {other}")),
        };
        let script = format!(
            "settings put system accelerometer_rotation 0; settings put system user_rotation {user_rotation}"
        );
        let adb = self.require_adb()?;
        let status = adb
            .command()
            .args(["shell", &script])
            .status()
            .map_err(|e| e.to_string())?;
        if !status.success() {
            return Err(format!("adb shell display rotation failed ({status})"));
        }
        self.adb_online.store(true, Ordering::Release);
        Ok(())
    }

    /// Shared audio control handle, when audio is attached.
    pub fn audio_control(&self) -> Option<AudioControl> {
        self.audio.clone()
    }

    /// Sets playback volume (`0..=100`).
    pub fn set_volume(&self, volume: u8) -> Result<u8, String> {
        let audio = self.audio.as_ref().ok_or_else(|| {
            "audio is disabled for this session (start without --no-audio)".to_owned()
        })?;
        let clamped = volume.min(100);
        audio.set_volume(clamped);
        Ok(clamped)
    }

    /// Mutes or unmutes guest playback.
    pub fn set_muted(&self, muted: bool) -> Result<(), String> {
        let audio = self
            .audio
            .as_ref()
            .ok_or_else(|| "audio is disabled for this session".to_owned())?;
        audio.set_muted(muted);
        Ok(())
    }

    /// Enables/disables explicit host microphone opt-in. Disabling releases any
    /// open capture device on the next VM/backend sync.
    pub fn set_microphone_enabled(&self, enabled: bool) -> Result<(), String> {
        let audio = self
            .audio
            .as_ref()
            .ok_or_else(|| "audio is disabled for this session".to_owned())?;
        audio.set_microphone_enabled(enabled);
        Ok(())
    }

    /// Snapshot of audio controls and host microphone permission state.
    pub fn audio_status(&self) -> Option<AudioStatus> {
        let audio = self.audio.as_ref()?;
        Some(AudioStatus {
            volume: audio.volume(),
            muted: audio.is_muted(),
            microphone_enabled: audio.microphone_enabled(),
            microphone_available: audio.microphone_available(),
        })
    }

    /// Lists user-installed package names (`pm list packages -3`).
    pub fn list_packages(&self) -> Result<Vec<String>, String> {
        let adb = self.require_adb()?;
        let output = adb
            .command()
            .args(["shell", "pm", "list", "packages", "-3"])
            .output()
            .map_err(|e| e.to_string())?;
        if !output.status.success() {
            return Err(format!("adb pm list packages failed ({})", output.status));
        }
        if output.stdout.len() > 1024 * 1024 {
            return Err("adb package list output exceeded 1 MiB".to_owned());
        }
        self.adb_online.store(true, Ordering::Release);
        let text = String::from_utf8_lossy(&output.stdout);
        let mut packages: Vec<String> = text
            .lines()
            .filter_map(|line| line.trim().strip_prefix("package:"))
            .map(str::trim)
            .filter(|p| is_valid_identifier(p))
            .map(str::to_owned)
            .collect();
        packages.sort();
        packages.dedup();
        Ok(packages)
    }

    /// Installs a single APK using the session's authenticated ADB endpoint.
    pub fn install_apk(&self, path: &Path) -> Result<String, String> {
        self.run_adb(|adb| adb.install_with_output(path))
    }

    /// Launches an explicit `package/.Activity` component.
    pub fn launch_component(&self, component: &str) -> Result<String, String> {
        if !is_valid_component(component) {
            return Err("expected package/.Activity component".to_owned());
        }
        self.run_adb(|adb| adb.launch(component))
    }

    /// Resolves a package's launcher activity and starts it. Falls back to a
    /// bounded `monkey` launcher intent when the resolver prints no component.
    pub fn launch_package(&self, package: &str) -> Result<String, String> {
        if !is_valid_identifier(package) {
            return Err("invalid Android package name".to_owned());
        }
        let adb = self.require_adb()?;
        let output = adb
            .command()
            .args([
                "shell",
                "cmd",
                "package",
                "resolve-activity",
                "--brief",
                "--user",
                "0",
                package,
            ])
            .output()
            .map_err(|e| e.to_string())?;
        if output.status.success() && output.stdout.len() < 4096 {
            let text = String::from_utf8_lossy(&output.stdout);
            if let Some(component) = text
                .lines()
                .rev()
                .map(str::trim)
                .find(|line| is_valid_component(line))
            {
                return self.launch_component(component);
            }
        }
        let result = adb
            .command()
            .args([
                "shell",
                "monkey",
                "-p",
                package,
                "-c",
                "android.intent.category.LAUNCHER",
                "1",
            ])
            .output()
            .map_err(|e| e.to_string())?;
        if !result.status.success() {
            return Err(format!("could not launch package {package}"));
        }
        let text = String::from_utf8_lossy(&result.stdout).trim().to_owned();
        self.adb_online.store(true, Ordering::Release);
        Ok(text)
    }

    /// Uninstalls a package and its data. Callers must confirm the destructive
    /// action with the user before invoking this method.
    pub fn uninstall_package(&self, package: &str) -> Result<(), String> {
        if !is_valid_identifier(package) {
            return Err("invalid Android package name".to_owned());
        }
        self.run_adb(|adb| adb.uninstall(package))
    }

    /// Uploads a local file to an Android path.
    pub fn push_file(&self, local: &Path, remote: &str) -> Result<String, String> {
        if remote.trim().is_empty() || remote.contains('\n') || remote.contains('\r') {
            return Err("invalid remote path".to_owned());
        }
        self.run_adb(|adb| adb.push_file(local, remote))
    }

    /// Downloads an Android file to a local path.
    pub fn pull_file(&self, remote: &str, local: &Path) -> Result<String, String> {
        if remote.trim().is_empty() || remote.contains('\n') || remote.contains('\r') {
            return Err("invalid remote path".to_owned());
        }
        self.run_adb(|adb| adb.pull_file(remote, local))
    }

    /// Captures a guest PNG screenshot to a new local file.
    pub fn android_screenshot(&self, local: &Path) -> Result<(), String> {
        self.run_adb(|adb| adb.screenshot(local))
    }

    /// Generates a timestamped Android screenshot path in the current directory.
    pub fn default_screenshot_path() -> String {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        format!("remu-android-screenshot-{ts}.png")
    }
}

/// Snapshot of live audio settings and host microphone permission state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioStatus {
    /// Playback gain (`0..=100`).
    pub volume: u8,
    /// Whether playback is muted.
    pub muted: bool,
    /// Whether microphone capture is opted in.
    pub microphone_enabled: bool,
    /// Host capture open state: `Some(true)` opened, `Some(false)` denied or
    /// unavailable, `None` not attempted yet.
    pub microphone_available: Option<bool>,
}

impl AudioStatus {
    /// Compact host microphone permission/availability label.
    pub fn microphone_label(&self) -> &'static str {
        match (self.microphone_enabled, self.microphone_available) {
            (false, _) => "disabled (opt-in required)",
            (true, Some(true)) => "enabled - host capture opened (permission granted)",
            (true, Some(false)) => "enabled - host permission denied/unavailable",
            (true, None) => "enabled - waiting for guest capture / host permission",
        }
    }
}

/// Validates an Android package/identifier using the same rules as remu-adb.
pub fn is_valid_identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 255
        && !value.starts_with("..")
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'.')
}

/// Validates `package/.Activity` or `package/full.Activity`.
pub fn is_valid_component(component: &str) -> bool {
    let Some((pkg, activity)) = component.split_once('/') else {
        return false;
    };
    if !is_valid_identifier(pkg) || activity.is_empty() || activity.len() > 255 {
        return false;
    }
    activity
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'.' || c == b'$')
        && !activity.contains('/')
}

/// Shared webcam preview selection persisted by a front-end while a panel is
/// open. Host preview is disabled by default and local-only; Android camera
/// injection remains on the guest Cuttlefish synthetic HAL (see docs).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebcamSelection {
    /// Explicit opt-in for host capture/preview (default `false`).
    pub host_enabled: bool,
    /// Source label selected in the UI (`Synthetic (guest)` default).
    pub source: String,
    /// Selected host device index.
    pub device_index: usize,
    /// Requested width in pixels.
    pub width: u32,
    /// Requested height in pixels.
    pub height: u32,
    /// Requested frame rate.
    pub fps: u32,
}

impl Default for WebcamSelection {
    fn default() -> Self {
        Self {
            host_enabled: false,
            source: "Synthetic (guest Cuttlefish HAL)".to_owned(),
            device_index: 0,
            width: 640,
            height: 480,
            fps: 15,
        }
    }
}

/// Human-readable explanation of why host webcam frames are not injected into
/// Android in this phase.
pub const WEBCAM_ANDROID_BLOCKER: &str = "Android webcam injection blocked: the stock Google Emulated Camera Provider HAL (com.google.emulated.camera.provider.hal.apex, v4 AIDL, protected APEX) synthesizes frames in-guest from JSON configs; there is no /dev/video* or host-shared frame transport and the only vsock payload bridge carries authenticated ADB. Injecting host frames needs a new virtio-camera/v4l2 guest path or replacing/modifying the protected guest HAL APEX.";

/// Returns the Android webcam blocker text (kept as a function so UI and docs
/// share one source of truth).
pub fn webcam_android_blocker() -> &'static str {
    WEBCAM_ANDROID_BLOCKER
}

impl Default for DeviceSummary {
    fn default() -> Self {
        Self::new("Balanced", 720, 1280, 320, 2048, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profiles_match_verified_ram_sizes() {
        assert_eq!(profile_info("low-memory").unwrap().ram_mib, 1536);
        assert_eq!(profile_info("balanced").unwrap().ram_mib, 2048);
        assert_eq!(profile_info("performance").unwrap().ram_mib, 4096);
        assert_eq!(profile_label_for_ram(2048), "Balanced (2048 MiB)");
        assert_eq!(profile_label_for_ram(1024), "Custom (1024 MiB)");
    }

    #[test]
    fn orientation_presets_are_valid_and_deterministic() {
        for preset in OrientationPreset::ALL {
            let state = orientation_state(preset);
            assert!(state.validate().is_ok());
            assert_eq!(state.gyro, [0.0, 0.0, 0.0]);
            assert!(state.accel.iter().any(|v| v.abs() > 9.0));
            assert_eq!(
                OrientationPreset::parse(&preset.degrees().to_string()),
                Some(match preset {
                    OrientationPreset::LandscapeLeft => OrientationPreset::LandscapeLeft,
                    OrientationPreset::LandscapeRight => OrientationPreset::LandscapeRight,
                    OrientationPreset::UpsideDown => OrientationPreset::UpsideDown,
                    OrientationPreset::Portrait => OrientationPreset::Portrait,
                })
            );
        }
        assert_eq!(
            orientation_state(OrientationPreset::LandscapeLeft).accel,
            [9.806_65, 0.0, 0.0]
        );
    }

    #[test]
    fn battery_dump_parser_reads_live_fields_and_rejects_invalid() {
        let dump = "Current Battery Service state:\n  AC powered: false\n  USB powered: true\n  status: 3\n  health: 2\n  level: 42\n  temperature: 315\n";
        let state = parse_battery_dump(dump).unwrap();
        assert_eq!(state.level, 42);
        assert_eq!(state.charging_status, 3);
        assert!(!state.ac_powered);
        assert!(state.usb_powered);
        assert_eq!(state.temperature_tenths_c, 315);
        assert!(format_battery(&state).contains("42% Discharging"));
        assert!(parse_battery_dump("level: 200\n").is_none());
        assert!(parse_battery_dump("garbage\n").is_none());
    }

    #[test]
    fn route_playback_stops_after_last_waypoint() {
        let text = "lat,lon,alt,acc\n37.1,-122.1,10,5\n37.2,-122.2,10,4\n37.3,-122.3,10,3\n";
        assert_eq!(RoutePlayback::load_text("csv", text).unwrap(), 3);
        let mut route = RoutePlayback::default();
        assert_eq!(route.set_fixes(parse_route_csv(text).unwrap()).unwrap(), 3);
        let t0 = Instant::now();
        assert_eq!(route.start(100, t0).unwrap(), 3);
        assert_eq!(route.poll_due(t0).unwrap().latitude, 37.1);
        assert!(route.poll_due(t0 + Duration::from_millis(50)).is_none());
        assert_eq!(
            route
                .poll_due(t0 + Duration::from_millis(100))
                .unwrap()
                .latitude,
            37.2
        );
        assert_eq!(
            route
                .poll_due(t0 + Duration::from_millis(200))
                .unwrap()
                .latitude,
            37.3
        );
        assert!(route.poll_due(t0 + Duration::from_millis(300)).is_none());
        let status = route.status();
        assert!(!status.playing);
        assert_eq!(status.index, 3);
        assert_eq!(status.total, 3);
        assert_eq!(status.last.unwrap().longitude, -122.3);
    }

    #[test]
    fn route_parser_accepts_gpx_and_rejects_bad_input() {
        let gpx = r#"<gpx><trk><trkseg><trkpt lat="37.4" lon="-122.0"><ele>10</ele></trkpt><trkpt lat="37.5" lon="-122.1"/></trkseg></trk></gpx>"#;
        let fixes = parse_route_gpx(gpx).unwrap();
        assert_eq!(fixes.len(), 2);
        assert!(RoutePlayback::load_text("gpx", gpx).is_ok());
        assert!(RoutePlayback::load_text("xml", gpx).is_err());
        assert!(RoutePlayback::load_text("csv", "").is_err());
    }

    #[test]
    fn sensors_and_audio_hooks_work_headless() {
        let summary = DeviceSummary::new("Balanced", 720, 1280, 320, 2048, Some(15555));
        let sensors = SensorsHandle::default();
        let audio = AudioControl::new(60, false, false);
        let control = DeviceControl::new(summary, None, Some(sensors.clone()), Some(audio));
        control
            .apply_orientation(OrientationPreset::LandscapeRight)
            .unwrap();
        assert_eq!(control.orientation_degrees(), 270);
        assert_eq!(sensors.state().accel, [-9.806_65, 0.0, 0.0]);
        control.reset_sensors().unwrap();
        assert_eq!(sensors.state(), SensorState::default());
        assert_eq!(control.set_volume(150).unwrap(), 100);
        control.set_muted(true).unwrap();
        assert!(control.audio_control().unwrap().is_muted());
        control.set_microphone_enabled(true).unwrap();
        let status = control.audio_status().unwrap();
        assert!(status.microphone_enabled);
        assert!(status.microphone_label().contains("waiting"));
        assert!(control.gps_clear().is_err(), "no ADB configured");
        assert!(control.list_packages().is_err());
    }

    #[test]
    fn identifiers_and_components_are_validated() {
        assert!(is_valid_identifier("dev.remu.hwprobe"));
        assert!(!is_valid_identifier("../escape"));
        assert!(!is_valid_identifier("a b"));
        assert!(is_valid_component("dev.remu.hwprobe/.MainActivity"));
        assert!(is_valid_component("com.example/com.example.MainActivity"));
        assert!(!is_valid_component("no_slash"));
        assert!(!is_valid_component("pkg/a/b"));
    }

    #[test]
    fn bounded_work_queue_runs_jobs_in_order_and_drains_on_drop() {
        use std::sync::{atomic::AtomicUsize, Arc};
        let done = Arc::new(AtomicUsize::new(0));
        {
            let queue = WorkQueue::new("test-control", 2).unwrap();
            for _ in 0..8 {
                // Capacity 2: wait briefly if the producer outruns the worker.
                loop {
                    let done = Arc::clone(&done);
                    match queue.try_submit(move || {
                        done.fetch_add(1, Ordering::AcqRel);
                    }) {
                        Ok(()) => break,
                        Err(_) => std::thread::sleep(Duration::from_millis(1)),
                    }
                }
            }
        }
        assert_eq!(done.load(Ordering::Acquire), 8);
    }

    #[test]
    fn webcam_blocker_is_documented_in_api() {
        assert!(webcam_android_blocker().contains("com.google.emulated.camera.provider.hal.apex"));
        assert!(webcam_android_blocker().contains("virtio-camera"));
        let selection = WebcamSelection::default();
        assert!(!selection.host_enabled);
        assert!(selection.source.contains("Synthetic"));
    }
}
