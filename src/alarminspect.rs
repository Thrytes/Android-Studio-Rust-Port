//! Inspect Android scheduled alarms from `dumpsys alarm`.
//!
//! The dump lists pending alarms as blocks:
//!
//! ```text
//! RTC_WAKEUP #0: Alarm{8a2f3 type 0 when 1728 com.app.Sync}
//!   type 0
//!   interval=60000
//! ```
//!
//! The header names the trigger, the `type` field repeats it as an Android
//! constant, and `interval`/`repeatInterval` say how often the alarm repeats.
//! Everything is std only: this module is also verified standalone as its own
//! crate root.

/// Opening marker of the alarm record on a header line.
const ALARM_OPEN: &str = "Alarm{";

/// Key prefixes that carry a repeat interval, in no particular order.
const INTERVAL_KEYS: [&str; 2] = ["interval=", "repeatInterval="];

/// One alarm block while it is being collected.
struct Pending {
    name: String,
    kind: &'static str,
    interval: Option<u64>,
    numeric: Option<u32>,
}

/// Maps an alarm header kind to the trigger name shown to users.
///
/// Matching ignores case. The realtime aliases are accepted because the
/// framework constants are called `ELAPSED_REALTIME*` while dumpsys prints the
/// shorter `ELAPSED*` names.
pub fn trigger_type(kind: &str) -> &'static str {
    let kind = kind.trim().to_ascii_lowercase();
    match kind.as_str() {
        "rtc_wakeup" => "RTC_WAKEUP",
        "rtc" => "RTC",
        "elapsed_wakeup" | "elapsed_realtime_wakeup" => "ELAPSED_WAKEUP",
        "elapsed" | "elapsed_realtime" => "ELAPSED",
        _ => "unknown",
    }
}

/// Numeric `type` constants used by AlarmManager.
fn trigger_from_type(value: u32) -> &'static str {
    match value {
        0 => "RTC_WAKEUP",
        1 => "RTC",
        2 => "ELAPSED_WAKEUP",
        3 => "ELAPSED",
        _ => "unknown",
    }
}

/// First `interval=<ms>` or `repeatInterval=<ms>` value in `text`.
///
/// Document order wins when a block carries both keys, so the value that is
/// printed first is the one reported.
pub fn interval_of(text: &str) -> Option<u64> {
    let (_, start) = INTERVAL_KEYS
        .iter()
        .filter_map(|key| text.find(key).map(|at| (at, at + key.len())))
        .min_by_key(|&(at, _)| at)?;
    let digits: String = text[start..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if digits.is_empty() {
        return None;
    }
    digits.parse().ok()
}

/// Returns `(name, trigger)` when `line` opens an alarm block.
///
/// The package is the last token inside `Alarm{...}`. A header whose kind is
/// not recognised is still accepted when it has the usual `KIND #n:` shape, so
/// a newer trigger spelling does not hide the alarm.
fn header(line: &str) -> Option<(String, &'static str)> {
    let open = line.find(ALARM_OPEN)?;
    let first = line.split_whitespace().next()?;
    let kind = trigger_type(first);
    if kind == "unknown" && !line[..open].contains('#') {
        return None;
    }
    let inner = &line[open + ALARM_OPEN.len()..];
    let inner = inner.split('}').next().unwrap_or(inner);
    let name = inner.split_whitespace().last()?;
    if name.is_empty() {
        return None;
    }
    Some((name.to_string(), kind))
}

/// Reads the numeric `type N` / `type=N` field of an alarm line.
fn numeric_type(line: &str) -> Option<u32> {
    let lower = line.trim().to_ascii_lowercase();
    let rest = lower.strip_prefix("type")?;
    let rest = rest.trim_start_matches(|c: char| c == '=' || c.is_whitespace());
    rest.split_whitespace().next()?.parse().ok()
}

/// Finishes the block in `current` and stores it in `alarms`.
fn flush(current: &mut Option<Pending>, alarms: &mut Vec<(String, u64, String)>) {
    let Some(pending) = current.take() else {
        return;
    };
    // The header kind is what dumpsys prints; the numeric type is a fallback
    // for header spellings this version does not know.
    let trigger = if pending.kind != "unknown" {
        pending.kind
    } else {
        pending
            .numeric
            .map(trigger_from_type)
            .unwrap_or("unknown")
    };
    let interval = pending.interval.unwrap_or(0);
    alarms.push((pending.name, interval, trigger.to_string()));
}

/// Parses alarm blocks into `(name, interval ms, trigger)`, sorted by name.
///
/// A block without an interval is a one-shot alarm and gets interval 0. Exact
/// duplicates are removed because the dump repeats the same pending alarm in
/// several sections.
pub fn parse(text: &str) -> Vec<(String, u64, String)> {
    let mut alarms = Vec::new();
    let mut current: Option<Pending> = None;

    for line in text.lines() {
        if let Some((name, kind)) = header(line) {
            flush(&mut current, &mut alarms);
            current = Some(Pending {
                name,
                kind,
                interval: interval_of(line),
                numeric: numeric_type(line),
            });
            continue;
        }
        if let Some(pending) = current.as_mut() {
            if pending.interval.is_none() {
                pending.interval = interval_of(line);
            }
            if pending.numeric.is_none() {
                pending.numeric = numeric_type(line);
            }
        }
    }
    flush(&mut current, &mut alarms);

    alarms.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then(a.1.cmp(&b.1))
            .then(a.2.cmp(&b.2))
    });
    alarms.dedup();
    alarms
}

/// Human duration: whole seconds when possible, milliseconds otherwise.
fn duration(ms: u64) -> String {
    if ms % 1000 == 0 {
        format!("{} s", ms / 1000)
    } else {
        format!("{ms} ms")
    }
}

/// `every 60 s` for a repeating alarm, `one-shot` when it never repeats.
fn cadence(interval: u64) -> String {
    if interval == 0 {
        "one-shot".to_string()
    } else {
        format!("every {}", duration(interval))
    }
}

/// One alarm as `Sync every 60 s (RTC_WAKEUP)` or `Sync one-shot (RTC)`.
pub fn describe(alarm: &(String, u64, String)) -> String {
    let (name, interval, trigger) = alarm;
    format!("{name} {} ({trigger})", cadence(*interval))
}

/// The adb command that dumps alarms from one device.
pub fn command(serial: &str) -> String {
    format!("adb -s {serial} shell dumpsys alarm")
}

/// Descriptions of the alarms that repeat, in the order of `alarms`.
///
/// A one-shot alarm (`interval` 0) never fires again, so the inspector's
/// repeating list leaves it out instead of showing a misleading cadence.
pub fn repeating(alarms: &[(String, u64, String)]) -> Vec<String> {
    alarms
        .iter()
        .filter(|(_, interval, _)| *interval > 0)
        .map(describe)
        .collect()
}

/// Count plus the cadence of each alarm, for a status row.
///
/// The trigger is left out here; [`describe`] is the detailed form.
pub fn summary(alarms: &[(String, u64, String)]) -> String {
    let mut text = format!("{} alarm(s)", alarms.len());
    if alarms.is_empty() {
        return text;
    }
    let entries: Vec<String> = alarms
        .iter()
        .map(|(name, interval, _)| format!("{name} {}", cadence(*interval)))
        .collect();
    text.push_str(": ");
    text.push_str(&entries.join(", "));
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alarm(name: &str, interval: u64, trigger: &str) -> (String, u64, String) {
        (name.to_string(), interval, trigger.to_string())
    }

    // Deliberately out of order: parse must sort by name.
    const SAMPLE: &str = "\
RTC #1: Alarm{9b3c type 1 when 2000 com.app.Upload}
  type=1
  repeatInterval=300000
RTC_WAKEUP #0: Alarm{8a2f type 0 when 1000 com.app.Sync}
  tag=*walarm*:com.app.Sync
  type 0
  interval=60000
";

    #[test]
    fn parse_two_sorted() {
        assert_eq!(
            parse(SAMPLE),
            vec![
                alarm("com.app.Sync", 60000, "RTC_WAKEUP"),
                alarm("com.app.Upload", 300000, "RTC"),
            ]
        );
    }

    #[test]
    fn parse_with_type_2() {
        let text = "\
ELAPSED_WAKEUP #2: Alarm{aa11 type 2 when 3000 com.app.Tick}
  type 2
  interval=1500
";
        assert_eq!(
            parse(text),
            vec![alarm("com.app.Tick", 1500, "ELAPSED_WAKEUP")]
        );
    }

    #[test]
    fn interval_forms() {
        assert_eq!(interval_of("interval=60000"), Some(60000));
        assert_eq!(interval_of("  repeatInterval=300000"), Some(300000));
        assert_eq!(interval_of("interval=1 repeatInterval=2"), Some(1));
        assert_eq!(interval_of("no interval here"), None);
    }

    #[test]
    fn trigger_types() {
        assert_eq!(trigger_type("RTC_WAKEUP"), "RTC_WAKEUP");
        assert_eq!(trigger_type("rtc_wakeup"), "RTC_WAKEUP");
        assert_eq!(trigger_type("RTC"), "RTC");
        assert_eq!(trigger_type("Elapsed_Wakeup"), "ELAPSED_WAKEUP");
        assert_eq!(trigger_type("ELAPSED"), "ELAPSED");
        assert_eq!(trigger_type("ELAPSED_REALTIME"), "ELAPSED");
        assert_eq!(trigger_type("HEARTBEAT"), "unknown");
    }

    #[test]
    fn describe_repeating_and_one_shot() {
        assert_eq!(
            describe(&alarm("Sync", 60000, "RTC_WAKEUP")),
            "Sync every 60 s (RTC_WAKEUP)"
        );
        assert_eq!(describe(&alarm("Sync", 0, "RTC")), "Sync one-shot (RTC)");
    }

    #[test]
    fn summary_lists_entries() {
        let alarms = vec![
            alarm("Sync", 60000, "RTC_WAKEUP"),
            alarm("Upload", 0, "RTC"),
        ];
        assert_eq!(
            summary(&alarms),
            "2 alarm(s): Sync every 60 s, Upload one-shot"
        );
    }

    #[test]
    fn repeating_keeps_only_repeating_alarms() {
        let alarms = vec![
            alarm("Sync", 60000, "RTC_WAKEUP"),
            alarm("Upload", 0, "RTC"),
            alarm("Tick", 1500, "ELAPSED_WAKEUP"),
        ];
        assert_eq!(
            repeating(&alarms),
            vec![
                "Sync every 60 s (RTC_WAKEUP)".to_string(),
                "Tick every 1500 ms (ELAPSED_WAKEUP)".to_string(),
            ]
        );
        assert!(repeating(&[]).is_empty());
    }

    #[test]
    fn command_targets_serial() {
        assert_eq!(
            command("emulator-5554"),
            "adb -s emulator-5554 shell dumpsys alarm"
        );
    }

    #[test]
    fn empty_text_is_quiet() {
        assert!(parse("").is_empty());
        assert_eq!(interval_of(""), None);
        assert_eq!(summary(&[]), "0 alarm(s)");
    }
}
