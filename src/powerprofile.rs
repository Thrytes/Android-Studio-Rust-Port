//! Power profiling for an Android device: battery-stats attribution and
//! power-rail measurements (catalog item RS-247).
//!
//! Two text sources feed the Power Profiler panel:
//!
//! - `adb shell dumpsys batterystats` reports what drained the battery since
//!   the last charge. Its `Estimated power use (mAh)` section attributes the
//!   drain to subsystems (`Screen`, `Cell`, `Wifi`, `CPU`, ...) and to app
//!   UIDs (`UID u0a123`), together with the battery capacity and the computed
//!   total. `Time on battery:` and `Screen on:` give the period the numbers
//!   were measured over:
//!
//!   ```text
//!     Time on battery: 2h 14m 5s 120ms (53.6%) realtime, 1h 2m (24.7%) uptime
//!     Screen on: 48m 12s 500ms (19.2%) 34 wakes
//!     Estimated power use (mAh):
//!       Capacity: 4000, Computed drain: 321.5, excess: 12.3, attributable: 309.2
//!       Screen: 145.2
//!       Cell: 62.1
//!       UID u0a123: 12.6
//!   ```
//!
//! - `adb shell dumpsys power` reports the current wakefulness
//!   (`mWakefulness=Awake`) and display state (`Display Power: state=ON`).
//!
//! Energy meters and Perfetto counters expose named *power rails*, one
//! milliwatt reading per rail:
//!
//! ```text
//! power.rails.odpm.S4M_VDD_CPUCL2 1234567 uW
//! power.rails.odpm.S4M_VDD_GPU=450000uW
//! power.rails.odpm.VDD_DISP 12.5 mW
//! ```
//!
//! Rail names are classified into a [`Component`] so per-rail readings can be
//! summed per subsystem. A bare number is milliwatts; `uW`/`µW`, `mW` and `W`
//! suffixes (attached or separate) are converted. Energy (mWh) is power (mW)
//! multiplied by the time it was drawn ([`energy_mwh`]).
//!
//! Every parser is forgiving: unknown lines are skipped, CRLF and blank lines
//! are accepted, and malformed numbers never panic. Everything is `std` only
//! and free of crate references, so the file compiles and tests on its own as
//! a crate root.

use std::collections::BTreeMap;

/// A subsystem a power figure can be attributed to.
///
/// Both `dumpsys batterystats` labels (`Screen`, `Cell`, `Wifi`) and power
/// rail names (`S4M_VDD_CPUCL2`) are mapped onto this set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Component {
    Cpu,
    Gpu,
    Display,
    Modem,
    Wifi,
    Bluetooth,
    Sensors,
    Camera,
    Audio,
    Memory,
    Other,
}

impl Component {
    /// Short human-readable name used in summaries.
    pub fn label(self) -> &'static str {
        match self {
            Component::Cpu => "CPU",
            Component::Gpu => "GPU",
            Component::Display => "Display",
            Component::Modem => "Modem",
            Component::Wifi => "Wi-Fi",
            Component::Bluetooth => "Bluetooth",
            Component::Sensors => "Sensors",
            Component::Camera => "Camera",
            Component::Audio => "Audio",
            Component::Memory => "Memory",
            Component::Other => "Other",
        }
    }

    /// Classify a power-attribution label or a power-rail name.
    ///
    /// Matching is case-insensitive. Long names are matched as substrings
    /// (`VDD_CPUCL2` contains `CPU`), while very short abbreviations are
    /// matched as whole tokens only: `BT` is Bluetooth, but `battery` is not.
    pub fn from_label(label: &str) -> Component {
        let lower = label.to_ascii_lowercase();
        let tokens: Vec<&str> = lower
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|token| !token.is_empty())
            .collect();
        let has = |needle: &str| lower.contains(needle);
        let token = |wanted: &str| tokens.iter().any(|t| *t == wanted);

        if has("gpu") {
            Component::Gpu
        } else if has("cpu") || has("cluster") || token("big") || token("little") || token("mid") {
            Component::Cpu
        } else if has("disp") || has("screen") || has("panel") {
            Component::Display
        } else if has("modem") || has("cell") || has("baseband") || token("radio") {
            Component::Modem
        } else if has("wifi") || has("wlan") {
            Component::Wifi
        } else if has("bluetooth") || token("bt") {
            Component::Bluetooth
        } else if has("sensor") {
            Component::Sensors
        } else if has("camera") || token("cam") {
            Component::Camera
        } else if has("audio") || has("codec") || has("adsp") {
            Component::Audio
        } else if has("mem") || has("ddr") || has("dram") || token("mif") {
            Component::Memory
        } else {
            Component::Other
        }
    }
}

/// Device wakefulness as reported by the power manager.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wakefulness {
    Awake,
    Asleep,
    Dozing,
    Dreaming,
}

impl Wakefulness {
    /// Parse a `mWakefulness` value; unknown words return `None`.
    pub fn from_token(token: &str) -> Option<Wakefulness> {
        match token.trim().to_ascii_lowercase().as_str() {
            "awake" => Some(Wakefulness::Awake),
            "asleep" => Some(Wakefulness::Asleep),
            "dozing" => Some(Wakefulness::Dozing),
            "dreaming" => Some(Wakefulness::Dreaming),
            _ => None,
        }
    }

    /// Name as written by the power manager.
    pub fn label(self) -> &'static str {
        match self {
            Wakefulness::Awake => "Awake",
            Wakefulness::Asleep => "Asleep",
            Wakefulness::Dozing => "Dozing",
            Wakefulness::Dreaming => "Dreaming",
        }
    }
}

/// Display power state as reported by the power manager.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayState {
    On,
    Off,
    Doze,
    DozeSuspend,
    Vr,
}

impl DisplayState {
    /// Parse a `Display Power: state=` value; unknown words return `None`.
    pub fn from_token(token: &str) -> Option<DisplayState> {
        match token.trim().to_ascii_lowercase().as_str() {
            "on" => Some(DisplayState::On),
            "off" => Some(DisplayState::Off),
            "doze" => Some(DisplayState::Doze),
            "doze_suspend" | "dozesuspend" => Some(DisplayState::DozeSuspend),
            "vr" => Some(DisplayState::Vr),
            _ => None,
        }
    }

    /// Name as written by the power manager.
    pub fn label(self) -> &'static str {
        match self {
            DisplayState::On => "ON",
            DisplayState::Off => "OFF",
            DisplayState::Doze => "DOZE",
            DisplayState::DozeSuspend => "DOZE_SUSPEND",
            DisplayState::Vr => "VR",
        }
    }
}

/// Wakefulness plus display state from `dumpsys power`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PowerState {
    pub wakefulness: Option<Wakefulness>,
    pub display: Option<DisplayState>,
}

/// Power attributed to one subsystem, in mAh.
///
/// `name` keeps the label exactly as the device printed it (`Screen`,
/// `Global`, ...); `component` is its classification.
#[derive(Debug, Clone, PartialEq)]
pub struct ComponentPower {
    pub name: String,
    pub component: Component,
    pub mah: f64,
}

/// Power attributed to one app or system UID, in mAh.
#[derive(Debug, Clone, PartialEq)]
pub struct UidPower {
    /// UID as written, e.g. `u0a123` or `1000`.
    pub uid: String,
    pub mah: f64,
}

/// Everything the Power Profiler reads out of one battery-stats dump.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PowerProfile {
    /// Battery design capacity, mAh.
    pub capacity_mah: Option<f64>,
    /// Total drain the device computed, mAh.
    pub computed_drain_mah: Option<f64>,
    /// Drain the model could not attribute, mAh.
    pub excess_mah: Option<f64>,
    /// Drain the model did attribute, mAh.
    pub attributable_mah: Option<f64>,
    /// Per-subsystem attribution, in dump order.
    pub components: Vec<ComponentPower>,
    /// Per-UID attribution, in dump order.
    pub uids: Vec<UidPower>,
    /// Realtime spent on battery.
    pub time_on_battery_ms: Option<u64>,
    /// Time the screen was on.
    pub screen_on_ms: Option<u64>,
    /// Current wakefulness / display state, when the dump included it.
    pub power_state: PowerState,
}

impl PowerProfile {
    /// Sum of every per-subsystem attribution, mAh.
    pub fn total_component_mah(&self) -> f64 {
        self.components.iter().map(|c| c.mah).sum()
    }

    /// Attributed total minus what the components add up to, mAh.
    ///
    /// Prefers `attributable` and falls back to `computed drain`; the
    /// difference can be slightly negative because the device rounds each
    /// component. `None` when the dump carried neither total.
    pub fn unaccounted_mah(&self) -> Option<f64> {
        let attributed = self.attributable_mah.or(self.computed_drain_mah)?;
        Some(attributed - self.total_component_mah())
    }

    /// mAh attributed to one component (0 when it never appeared).
    pub fn component_mah(&self, component: Component) -> f64 {
        self.components
            .iter()
            .filter(|c| c.component == component)
            .map(|c| c.mah)
            .sum()
    }

    /// Share of the attributed component total, in percent.
    ///
    /// `None` when nothing was attributed.
    pub fn share_percent(&self, component: Component) -> Option<f64> {
        let total = self.total_component_mah();
        if total <= 0.0 {
            return None;
        }
        Some(self.component_mah(component) / total * 100.0)
    }

    /// Components sorted by drain, largest first, ties by label.
    pub fn sorted_components(&self) -> Vec<ComponentPower> {
        let mut components = self.components.clone();
        components.sort_by(|a, b| {
            b.mah
                .partial_cmp(&a.mah)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.name.cmp(&b.name))
        });
        components
    }

    /// Hours until the battery is empty at the computed drain.
    ///
    /// `None` without a capacity or with a non-positive drain.
    pub fn estimate_battery_life_hours(&self) -> Option<f64> {
        let capacity = self.capacity_mah?;
        let drain = self.computed_drain_mah?;
        if capacity <= 0.0 || drain <= 0.0 {
            return None;
        }
        Some(capacity / drain)
    }

    /// Ready-to-show text summary, one line per fact.
    pub fn summary_lines(&self) -> Vec<String> {
        let mut lines = vec!["Power profile".to_string()];
        if let Some(capacity) = self.capacity_mah {
            lines.push(format!("  capacity: {capacity:.1} mAh"));
        }
        if let Some(drain) = self.computed_drain_mah {
            lines.push(format!("  computed drain: {drain:.1} mAh"));
        }
        if let Some(attributable) = self.attributable_mah {
            lines.push(format!("  attributable: {attributable:.1} mAh"));
        }
        if let Some(time) = self.time_on_battery_ms {
            lines.push(format!("  time on battery: {time} ms"));
        }
        let total = self.total_component_mah();
        if total > 0.0 {
            lines.push(format!("  attributed to components: {total:.1} mAh"));
            for component in self.sorted_components() {
                let percent = component.mah / total * 100.0;
                lines.push(format!(
                    "  {}: {:.1} mAh ({percent:.1}%)",
                    component.name, component.mah
                ));
            }
        }
        if let Some(hours) = self.estimate_battery_life_hours() {
            lines.push(format!("  estimated battery life: {hours:.1} h"));
        }
        if let Some(wakefulness) = self.power_state.wakefulness {
            lines.push(format!("  wakefulness: {}", wakefulness.label()));
        }
        if let Some(display) = self.power_state.display {
            lines.push(format!("  display: {}", display.label()));
        }
        lines
    }
}

/// One power-rail reading, in milliwatts.
#[derive(Debug, Clone, PartialEq)]
pub struct RailReading {
    /// Rail name exactly as the meter reported it.
    pub rail: String,
    pub milliwatts: f64,
}

/// Sum of the rails that belong to one component.
#[derive(Debug, Clone, PartialEq)]
pub struct RailSummary {
    pub component: Component,
    /// Total power of the group, milliwatts.
    pub milliwatts: f64,
    /// How many rails were summed.
    pub rails: usize,
}

/// Parse the `Estimated power use (mAh)` section of a battery-stats dump.
///
/// Also picks up `Time on battery:` and `Screen on:` wherever they appear.
/// Unknown labels inside the section are skipped; the section ends at the
/// first line that is not a `label: value` pair (the next section header).
/// Malformed numbers leave the field empty instead of failing the whole dump.
pub fn parse_batterystats(text: &str) -> PowerProfile {
    let mut profile = PowerProfile::default();
    let mut in_power_section = false;

    for raw in text.lines() {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let lower = trimmed.to_ascii_lowercase();

        if lower.starts_with("time on battery:") {
            profile.time_on_battery_ms = parse_duration_ms(&trimmed["time on battery:".len()..]);
        } else if lower.starts_with("screen on:") {
            profile.screen_on_ms = parse_duration_ms(&trimmed["screen on:".len()..]);
        }

        if lower.starts_with("estimated power use") {
            in_power_section = true;
            continue;
        }
        if !in_power_section {
            continue;
        }

        let Some((label, value)) = split_label_value(raw) else {
            in_power_section = false;
            continue;
        };

        // "Capacity: 4000, Computed drain: 321.5, excess: ..., attributable: ..."
        // The bundle can also start at any later key, so one line may carry
        // several totals.
        let lower_label = label.to_ascii_lowercase();
        if matches!(
            lower_label.as_str(),
            "capacity" | "computed drain" | "excess" | "attributable"
        ) {
            for part in raw.split(',') {
                let Some((key, number)) = split_label_value(part) else {
                    continue;
                };
                match key.trim().to_ascii_lowercase().as_str() {
                    "capacity" => profile.capacity_mah = parse_number(number),
                    "computed drain" => profile.computed_drain_mah = parse_number(number),
                    "excess" => profile.excess_mah = parse_number(number),
                    "attributable" => profile.attributable_mah = parse_number(number),
                    _ => {}
                }
            }
            continue;
        }

        let first = value.split_whitespace().next().unwrap_or("");
        let Some(mah) = parse_number(first) else {
            continue;
        };
        if is_meter_label(label) {
            continue;
        }

        if let Some(rest) = strip_prefix_ci(label, "uid ") {
            let uid = rest.trim();
            if !uid.is_empty() {
                profile.uids.push(UidPower {
                    uid: uid.to_string(),
                    mah,
                });
            }
            continue;
        }
        if label.eq_ignore_ascii_case("uid") {
            continue;
        }
        if is_uid_label(label) {
            profile.uids.push(UidPower {
                uid: label.to_string(),
                mah,
            });
            continue;
        }

        profile.components.push(ComponentPower {
            name: label.to_string(),
            component: Component::from_label(label),
            mah,
        });
    }

    profile
}

/// Parse wakefulness and display state out of `dumpsys power`.
///
/// `mWakefulness=` / `mWakefulnessLocked=` set the wakefulness,
/// `Display Power: state=` sets the display, and a bare `mScreenOn=true` is a
/// fallback for dumps that predate the display-power line.
pub fn parse_power_state(text: &str) -> PowerState {
    let mut state = PowerState::default();
    for raw in text.lines() {
        let line = raw.trim();
        if let Some((key, value)) = line.split_once('=') {
            let key = key.trim().to_ascii_lowercase();
            let value = value.trim();
            match key.as_str() {
                "mwakefulness" | "mwakefulnesslocked" => {
                    if let Some(wakefulness) = Wakefulness::from_token(value) {
                        state.wakefulness = Some(wakefulness);
                    }
                }
                "mscreenon" => match value.to_ascii_lowercase().as_str() {
                    "true" => state.display = Some(DisplayState::On),
                    "false" => state.display = Some(DisplayState::Off),
                    _ => {}
                },
                _ => {}
            }
        }
        if line.to_ascii_lowercase().starts_with("display power") {
            if let Some(index) = line.to_ascii_lowercase().find("state=") {
                if let Some(display) = DisplayState::from_token(&line[index + "state=".len()..]) {
                    state.display = Some(display);
                }
            }
        }
    }
    state
}

/// Parse power-rail readings.
///
/// Each line is `rail value [unit]`; `=`, `,` and `;` work as separators too.
/// A bare number is milliwatts, `uW`/`µW` is divided by 1000 and `W` is
/// multiplied by 1000. Comments (`#`, `//`), headers and lines whose value is
/// not a finite number are skipped.
pub fn parse_rails(text: &str) -> Vec<RailReading> {
    let mut readings = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        let fields: Vec<&str> = line
            .split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '='))
            .filter(|field| !field.is_empty())
            .collect();
        if fields.len() < 2 {
            continue;
        }
        let rail = fields[0];
        if !rail.chars().any(|c| c.is_ascii_alphabetic()) {
            continue;
        }

        let mut value: Option<f64> = None;
        let mut unit: Option<&str> = None;
        for field in &fields[1..] {
            if value.is_none() {
                if let Some((number, suffix)) = split_value_unit(field) {
                    value = Some(number);
                    if !suffix.is_empty() {
                        unit = Some(suffix);
                    }
                }
            } else if unit.is_none() {
                unit = Some(field);
            }
        }

        let Some(value) = value else {
            continue;
        };
        let Some(milliwatts) = to_milliwatts(value, unit) else {
            continue;
        };
        readings.push(RailReading {
            rail: rail.to_string(),
            milliwatts,
        });
    }
    readings
}

/// Parse a duration such as `1h 2m 3s 456ms` into milliseconds.
///
/// Understands `ms`, `s`, `m`, `h` and `d` (and their long forms). Scanning
/// stops at the first number without a known unit, so a trailing
/// `(53.6%) realtime` does not corrupt the result. `None` when the text holds
/// no complete duration.
pub fn parse_duration_ms(text: &str) -> Option<u64> {
    let bytes = text.as_bytes();
    let mut index = 0;
    let mut total = 0.0f64;
    let mut found = false;

    while index < bytes.len() {
        let byte = bytes[index];
        if byte.is_ascii_digit() || byte == b'.' {
            let start = index;
            while index < bytes.len()
                && (bytes[index].is_ascii_digit() || bytes[index] == b'.')
            {
                index += 1;
            }
            let Ok(number) = text[start..index].parse::<f64>() else {
                break;
            };
            while index < bytes.len() && bytes[index].is_ascii_whitespace() {
                index += 1;
            }
            let unit_start = index;
            while index < bytes.len() && bytes[index].is_ascii_alphabetic() {
                index += 1;
            }
            let factor = match text[unit_start..index].to_ascii_lowercase().as_str() {
                "ms" | "msec" | "millis" => 1.0,
                "s" | "sec" | "secs" | "second" | "seconds" => 1_000.0,
                "m" | "min" | "mins" | "minute" | "minutes" => 60_000.0,
                "h" | "hr" | "hrs" | "hour" | "hours" => 3_600_000.0,
                "d" | "day" | "days" => 86_400_000.0,
                _ => break,
            };
            total += number * factor;
            found = true;
        } else {
            index += 1;
        }
    }

    if !found {
        return None;
    }
    if total >= u64::MAX as f64 {
        return Some(u64::MAX);
    }
    Some(total.round() as u64)
}

/// Group rail readings by [`Component`], largest total first.
pub fn aggregate_rails(readings: &[RailReading]) -> Vec<RailSummary> {
    let mut groups: BTreeMap<Component, (f64, usize)> = BTreeMap::new();
    for reading in readings {
        let entry = groups
            .entry(Component::from_label(&reading.rail))
            .or_insert((0.0, 0));
        entry.0 += reading.milliwatts;
        entry.1 += 1;
    }
    let mut summaries: Vec<RailSummary> = groups
        .into_iter()
        .map(|(component, (milliwatts, rails))| RailSummary {
            component,
            milliwatts,
            rails,
        })
        .collect();
    summaries.sort_by(|a, b| {
        b.milliwatts
            .partial_cmp(&a.milliwatts)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.component.cmp(&b.component))
    });
    summaries
}

/// The `n` most power-hungry rails, largest first, ties by name.
pub fn top_rails(readings: &[RailReading], n: usize) -> Vec<RailReading> {
    let mut sorted = readings.to_vec();
    sorted.sort_by(|a, b| {
        b.milliwatts
            .partial_cmp(&a.milliwatts)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.rail.cmp(&b.rail))
    });
    sorted.truncate(n);
    sorted
}

/// Energy in mWh for `milliwatts` drawn over `duration_ms`.
pub fn energy_mwh(milliwatts: f64, duration_ms: u64) -> f64 {
    milliwatts * (duration_ms as f64 / 3_600_000.0)
}

// ---------------------------------------------------------------- helpers

/// Split `label: value`; both sides must be non-empty.
fn split_label_value(line: &str) -> Option<(&str, &str)> {
    let (label, value) = line.split_once(':')?;
    let label = label.trim();
    let value = value.trim();
    if label.is_empty() || value.is_empty() {
        return None;
    }
    Some((label, value))
}

/// Parse a decimal number, tolerating `+`, thousands separators and padding.
///
/// Rejects non-finite results so `NaN` and `inf` can never enter the model.
fn parse_number(text: &str) -> Option<f64> {
    let cleaned: String = text
        .chars()
        .filter(|c| *c != ',' && !c.is_whitespace())
        .collect();
    if cleaned.is_empty() {
        return None;
    }
    let value: f64 = cleaned.parse().ok()?;
    value.is_finite().then_some(value)
}

/// Case-insensitive `strip_prefix` that never splits a UTF-8 character.
fn strip_prefix_ci<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    if head.eq_ignore_ascii_case(prefix) {
        Some(&text[prefix.len()..])
    } else {
        None
    }
}

/// Whether a label names a UID (`1000`, `u0a123`).
fn is_uid_label(label: &str) -> bool {
    let label = label.trim();
    if label.is_empty() {
        return false;
    }
    if label.chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    let Some(rest) = label.strip_prefix('u') else {
        return false;
    };
    let mut parts = rest.split('a');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(user), Some(app), None) => {
            !user.is_empty()
                && !app.is_empty()
                && user.chars().all(|c| c.is_ascii_digit())
                && app.chars().all(|c| c.is_ascii_digit())
        }
        _ => false,
    }
}

/// Labels that describe a meter rather than a power consumer.
fn is_meter_label(label: &str) -> bool {
    let lower = label.trim().to_ascii_lowercase();
    lower.starts_with("min ")
        || lower.starts_with("max ")
        || lower.starts_with("avg")
        || lower.starts_with("average")
        || lower.ends_with(" ma")
        || lower.ends_with(" mah")
}

/// Split an attached unit off a value: `1234567uW` -> `(1234567, "uW")`.
fn split_value_unit(field: &str) -> Option<(f64, &str)> {
    let split = field
        .find(|c: char| c.is_ascii_alphabetic() || c == 'µ' || c == 'μ')
        .unwrap_or(field.len());
    let (number, unit) = field.split_at(split);
    Some((parse_number(number)?, unit))
}

/// Convert a rail value with an optional unit to milliwatts.
fn to_milliwatts(value: f64, unit: Option<&str>) -> Option<f64> {
    let unit = unit.unwrap_or("mw").trim().to_ascii_lowercase();
    let factor = match unit.as_str() {
        "uw" | "µw" | "μw" | "micro" | "microwatt" | "microwatts" => 0.001,
        "mw" | "milliwatt" | "milliwatts" => 1.0,
        "w" | "watt" | "watts" => 1_000.0,
        _ => return None,
    };
    let milliwatts = value * factor;
    milliwatts.is_finite().then_some(milliwatts)
}

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    const BATTERY_STATS: &str = "\
Battery History (53% used, 45KB used of 100KB, 2% free):
  +0ms (1) 100 c
Statistics since last charge:
  System starts: 0, currently on battery: false
  Time on battery: 2h 14m 5s 120ms (53.6%) realtime, 1h 2m (24.7%) uptime
  Screen on: 48m 12s 500ms (19.2%) 34 wakes
  Estimated power use (mAh):
    Capacity: 4000, Computed drain: 321.5, excess: 12.3, attributable: 309.2
    Screen: 145.2
    Cell: 62.1
    Wifi: 18.4
    Bluetooth: 2.5
    Sensor: 6.0
    CPU: 71.8
    Global: 3.2
    UID u0a123: 12.6
    UID 1000: 8.9
  Per-PID Stats:
    PID 4242 wake time: 1m 20s
    UID 1000: 99.9
";

    #[test]
    fn parses_a_realistic_battery_stats_dump() {
        let profile = parse_batterystats(BATTERY_STATS);
        assert_eq!(profile.capacity_mah, Some(4000.0));
        assert_eq!(profile.computed_drain_mah, Some(321.5));
        assert_eq!(profile.excess_mah, Some(12.3));
        assert_eq!(profile.attributable_mah, Some(309.2));
        assert_eq!(profile.time_on_battery_ms, Some(8_045_120));
        assert_eq!(profile.screen_on_ms, Some(2_892_500));
        assert_eq!(profile.components.len(), 7);
        assert!(close(profile.component_mah(Component::Display), 145.2));
        assert!(close(profile.component_mah(Component::Modem), 62.1));
        assert!(close(profile.component_mah(Component::Wifi), 18.4));
        assert_eq!(profile.uids.len(), 2);
        assert_eq!(profile.uids[0], UidPower { uid: "u0a123".into(), mah: 12.6 });
        assert_eq!(profile.uids[1], UidPower { uid: "1000".into(), mah: 8.9 });
    }

    #[test]
    fn crlf_and_blank_lines_parse_the_same() {
        let crlf = BATTERY_STATS.replace('\n', "\r\n").replace("\r\n\r\n", "\r\n");
        let plain = parse_batterystats(BATTERY_STATS);
        let windows = parse_batterystats(&crlf);
        assert_eq!(plain, windows);
        assert_eq!(parse_batterystats(""), PowerProfile::default());
    }

    #[test]
    fn power_section_stops_at_the_next_section() {
        // "UID 1000: 99.9" appears after "Per-PID Stats:" and must not be a
        // second power entry.
        let profile = parse_batterystats(BATTERY_STATS);
        assert_eq!(profile.uids.iter().filter(|u| u.uid == "1000").count(), 1);
        assert!(close(profile.uids[1].mah, 8.9));
    }

    #[test]
    fn meter_labels_are_ignored() {
        let dump = "\
  Estimated power use (mAh):
    Capacity: 3000, Computed drain: 10, excess: 0, attributable: 10
    Screen: 4
    Min mA: 0
    Max mA: 900
    Average mA: 120
";
        let profile = parse_batterystats(dump);
        assert_eq!(profile.components.len(), 1);
        assert_eq!(profile.components[0].name, "Screen");
    }

    #[test]
    fn component_totals_shares_and_sorting() {
        let profile = parse_batterystats(BATTERY_STATS);
        let total = profile.total_component_mah();
        assert!(close(total, 309.2));
        let share = profile.share_percent(Component::Display).unwrap();
        assert!(close(share, 145.2 / 309.2 * 100.0));
        let sorted = profile.sorted_components();
        assert_eq!(sorted[0].name, "Screen");
        assert_eq!(sorted[1].name, "CPU");
        assert_eq!(profile.share_percent(Component::Gpu), Some(0.0));
        assert!(close(profile.component_mah(Component::Gpu), 0.0));
        assert_eq!(PowerProfile::default().share_percent(Component::Cpu), None);
    }

    #[test]
    fn unaccounted_prefers_attributable() {
        let profile = parse_batterystats(BATTERY_STATS);
        let unaccounted = profile.unaccounted_mah().unwrap();
        assert!(close(unaccounted, 309.2 - 309.2));

        let only_computed = parse_batterystats(
            "Estimated power use (mAh):\n  Computed drain: 20, excess: 1\n  Screen: 8\n",
        );
        assert!(close(only_computed.unaccounted_mah().unwrap(), 12.0));
        assert_eq!(PowerProfile::default().unaccounted_mah(), None);
    }

    #[test]
    fn battery_life_estimate() {
        let profile = parse_batterystats(BATTERY_STATS);
        let hours = profile.estimate_battery_life_hours().unwrap();
        assert!(close(hours, 4000.0 / 321.5));
        assert_eq!(PowerProfile::default().estimate_battery_life_hours(), None);

        let mut flat = PowerProfile::default();
        flat.capacity_mah = Some(4000.0);
        flat.computed_drain_mah = Some(0.0);
        assert_eq!(flat.estimate_battery_life_hours(), None);
    }

    #[test]
    fn summary_lines_report_the_profile() {
        let lines = parse_batterystats(BATTERY_STATS).summary_lines();
        let text = lines.join("\n");
        assert!(text.contains("capacity: 4000.0 mAh"));
        assert!(text.contains("computed drain: 321.5 mAh"));
        assert!(text.contains("Screen: 145.2 mAh"));
        assert!(text.contains("estimated battery life"));
        assert_eq!(PowerProfile::default().summary_lines(), vec!["Power profile"]);
    }

    #[test]
    fn parse_duration_units() {
        assert_eq!(parse_duration_ms("1h 2m 3s 456ms"), Some(3_723_456));
        assert_eq!(parse_duration_ms("30m"), Some(1_800_000));
        assert_eq!(parse_duration_ms("2d 1h"), Some(176_400_000));
        assert_eq!(parse_duration_ms("12.5s"), Some(12_500));
        assert_eq!(parse_duration_ms("1h2m3s456ms"), Some(3_723_456));
        assert_eq!(parse_duration_ms("nonsense"), None);
        assert_eq!(parse_duration_ms(""), None);
    }

    #[test]
    fn duration_stops_at_trailing_percent() {
        assert_eq!(
            parse_duration_ms("2h 14m 5s 120ms (53.6%) realtime, 1h 2m (24.7%) uptime"),
            Some(8_045_120)
        );
        // A bare number with no unit is not a duration.
        assert_eq!(parse_duration_ms("4000 mAh"), None);
    }

    #[test]
    fn power_state_parses_wakefulness_and_display() {
        let dump = "\
POWER MANAGER (dumpsys power)
  Power Manager State:
    mIsPowered=true
    mWakefulness=Awake
    mWakefulnessChanging=false
    mLastWakefulness=Asleep
  Display Power: state=ON
";
        let state = parse_power_state(dump);
        assert_eq!(state.wakefulness, Some(Wakefulness::Awake));
        assert_eq!(state.display, Some(DisplayState::On));
    }

    #[test]
    fn power_state_unknown_tokens_are_ignored() {
        let state = parse_power_state("mWakefulness=Bogus\nDisplay Power: state=WAT\n");
        assert_eq!(state, PowerState::default());

        let doze = parse_power_state("mWakefulness=Dozing\nDisplay Power: state=DOZE_SUSPEND\n");
        assert_eq!(doze.wakefulness, Some(Wakefulness::Dozing));
        assert_eq!(doze.display, Some(DisplayState::DozeSuspend));
    }

    #[test]
    fn screen_on_boolean_maps_to_display() {
        assert_eq!(
            parse_power_state("mScreenOn=true").display,
            Some(DisplayState::On)
        );
        assert_eq!(
            parse_power_state("mScreenOn=false").display,
            Some(DisplayState::Off)
        );
        assert_eq!(parse_power_state("mScreenOn=maybe").display, None);
    }

    #[test]
    fn rails_parse_units_and_separators() {
        let text = "\
# power rails
power.rails.odpm.S4M_VDD_CPUCL2 1234567 uW
power.rails.odpm.S4M_VDD_GPU=450000uW
power.rails.odpm.VDD_DISP 12.5 mW
power.rails.odpm.S2M_VDD_MODEM 2.0 W
power.rails.odpm.VDD_MIF,250000,uw
";
        let readings = parse_rails(text);
        assert_eq!(readings.len(), 5);
        assert!(close(readings[0].milliwatts, 1234.567));
        assert!(close(readings[1].milliwatts, 450.0));
        assert!(close(readings[2].milliwatts, 12.5));
        assert!(close(readings[3].milliwatts, 2000.0));
        assert!(close(readings[4].milliwatts, 250.0));
    }

    #[test]
    fn bare_rail_value_is_milliwatts() {
        let readings = parse_rails("power.rails.odpm.S3M_VDD_WIFI 800\n");
        assert_eq!(readings.len(), 1);
        assert!(close(readings[0].milliwatts, 800.0));
    }

    #[test]
    fn malformed_rails_are_skipped() {
        let text = "\
rail,microwatts
garbage line here
power.rails.odpm.S1M_VDD_INT nan uW
power.rails.odpm.S1M_VDD_EXT 12 parsecs
power.rails.odpm.S1M_VDD_A 5 uW
";
        let readings = parse_rails(text);
        assert_eq!(readings.len(), 1);
        assert_eq!(readings[0].rail, "power.rails.odpm.S1M_VDD_A");
        assert!(close(readings[0].milliwatts, 0.005));
        assert!(parse_rails("").is_empty());
    }

    #[test]
    fn aggregate_rails_by_component() {
        let readings = parse_rails(
            "power.rails.odpm.S4M_VDD_CPUCL2 1000 uW\n\
             power.rails.odpm.S4M_VDD_CPUCL1 3000 uW\n\
             power.rails.odpm.S2M_VDD_MODEM 2 mW\n\
             power.rails.odpm.VDD_DISP 1 mW\n",
        );
        let summaries = aggregate_rails(&readings);
        assert_eq!(summaries.len(), 3);
        assert_eq!(summaries[0].component, Component::Cpu);
        assert!(close(summaries[0].milliwatts, 4.0));
        assert_eq!(summaries[0].rails, 2);
        assert_eq!(summaries[1].component, Component::Modem);
        assert_eq!(summaries[2].component, Component::Display);
        assert!(aggregate_rails(&[]).is_empty());
    }

    #[test]
    fn top_rails_orders_and_truncates() {
        let readings = parse_rails(
            "r_a 1 mW\nr_b 5 mW\nr_c 3 mW\nr_d 5 mW\n",
        );
        let top = top_rails(&readings, 2);
        assert_eq!(top.len(), 2);
        assert_eq!(top[0].rail, "r_b");
        assert_eq!(top[1].rail, "r_d");
        assert_eq!(top_rails(&readings, 0).len(), 0);
        assert_eq!(top_rails(&readings, 99).len(), 4);
    }

    #[test]
    fn energy_mwh_math() {
        // 500 mW for half an hour is 250 mWh.
        assert!(close(energy_mwh(500.0, 1_800_000), 250.0));
        assert!(close(energy_mwh(1000.0, 3_600_000), 1000.0));
        assert!(close(energy_mwh(1000.0, 0), 0.0));
    }

    #[test]
    fn component_classification() {
        let cases = [
            ("power.rails.odpm.S4M_VDD_CPUCL2", Component::Cpu),
            ("power.rails.odpm.S4M_VDD_GPU", Component::Gpu),
            ("power.rails.odpm.VDD_DISP0", Component::Display),
            ("power.rails.odpm.S2M_VDD_MODEM", Component::Modem),
            ("power.rails.odpm.S3M_VDD_WIFI", Component::Wifi),
            ("power.rails.odpm.S5M_VDD_BT", Component::Bluetooth),
            ("power.rails.odpm.VDD_SENSOR", Component::Sensors),
            ("power.rails.odpm.CAM_VDIG", Component::Camera),
            ("power.rails.odpm.VDD_CODEC", Component::Audio),
            ("power.rails.odpm.VDD_MIF", Component::Memory),
            ("power.rails.odpm.S1M_VDD_INT", Component::Other),
            ("Screen", Component::Display),
            ("Cell", Component::Modem),
            ("Wifi", Component::Wifi),
        ];
        for (label, expected) in cases {
            assert_eq!(Component::from_label(label), expected, "label {label}");
        }
    }

    #[test]
    fn empty_inputs_are_harmless() {
        assert_eq!(parse_batterystats(""), PowerProfile::default());
        assert_eq!(parse_power_state(""), PowerState::default());
        assert!(parse_rails("").is_empty());
        assert_eq!(parse_duration_ms(""), None);
        assert!(aggregate_rails(&[]).is_empty());
        assert!(top_rails(&[], 3).is_empty());
    }

    #[test]
    fn malformed_battery_stats_never_panics() {
        let dump = "\
  Estimated power use (mAh):
    Capacity: nope, Computed drain: NaN, excess: 1e309, attributable: -1
    Screen: ???
    UID : 3
    Wifi: NaN
    CPU: 1e309
    Bluetooth: 2
    : no label
    no colon at all
  Time on battery: roughly ages
  Screen on: 
";
        let profile = parse_batterystats(dump);
        assert_eq!(profile.capacity_mah, None);
        assert_eq!(profile.computed_drain_mah, None);
        assert_eq!(profile.excess_mah, None);
        assert_eq!(profile.attributable_mah, Some(-1.0));
        assert_eq!(profile.components.len(), 1);
        assert_eq!(profile.components[0].name, "Bluetooth");
        assert_eq!(profile.time_on_battery_ms, None);
        assert_eq!(profile.screen_on_ms, None);
        assert!(parse_batterystats("Estimated power use (mAh):\n  UID u0a1: 2\n  u0a2: 3\n")
            .uids
            .len()
            == 2);
    }
}
