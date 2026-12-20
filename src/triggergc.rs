//! Trigger garbage collection on a running app and measure what it freed.
//!
//! Android Studio can ask a profiled process to run a GC and then show the
//! before/after heap numbers. The pieces are small: find the app PID in
//! `ps -A`, send the GC signal, take a `dumpsys meminfo` sample, and compare
//! two samples. Everything here is pure text/command handling, std only, so
//! the module is testable without a device attached.

/// One heap reading: bytes in use and live object count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeapSample {
    pub used_bytes: u64,
    pub objects: u64,
}

/// Binary unit step, matching how Android tooling reports memory.
const STEP: u64 = 1024;

/// Find the PID of `package` (or one of its `package:process` children).
///
/// `ps -A` output is a table; the second column is the PID and the last is the
/// process name. A line matches when the name is the package itself or starts
/// with `package:` - a bare prefix such as `com.example.app2` must not match.
pub fn parse_pid(ps_output: &str, package: &str) -> Option<i32> {
    for line in ps_output.lines() {
        let mut fields = line.split_whitespace();
        // USER then PID; header lines fail the PID parse below.
        fields.next()?;
        let pid = fields.next()?;
        let name = line.split_whitespace().last()?;
        let matches = name == package
            || name
                .strip_prefix(package)
                .map_or(false, |rest| rest.starts_with(':'));
        if matches {
            if let Ok(pid) = pid.parse::<i32>() {
                return Some(pid);
            }
        }
    }
    None
}

/// Build the command that requests a GC on `pid`.
///
/// ART installs a SIGUSR1 handler that triggers a garbage collection, and on
/// Linux signal 10 is SIGUSR1 - so `kill -10 <pid>` is the documented way to
/// ask a profiled app for a GC without attaching a debugger.
pub fn gc_command(serial: &str, pid: i32) -> String {
    format!("adb -s {} shell kill -10 {}", serial, pid)
}

/// Build the command that dumps heap stats for `package`.
pub fn sample_command(serial: &str, package: &str) -> String {
    format!("adb -s {} shell dumpsys meminfo {}", serial, package)
}

/// Parse a `dumpsys meminfo` dump into one combined sample.
///
/// Dalvik and Native heap lines look like `Dalvik Heap 12345K 678 objects`.
/// Both heaps are summed because the GC acts on the whole process, not just
/// the managed heap. Returns `None` when neither heap line is present.
pub fn parse_sample(text: &str) -> Option<HeapSample> {
    let mut total = HeapSample {
        used_bytes: 0,
        objects: 0,
    };
    let mut found = false;
    for line in text.lines() {
        if !line.contains("Dalvik Heap") && !line.contains("Native Heap") {
            continue;
        }
        if let Some((bytes, objects)) = parse_heap_line(line) {
            // Saturate instead of panicking on a malformed huge dump.
            total.used_bytes = total.used_bytes.saturating_add(bytes);
            total.objects = total.objects.saturating_add(objects);
            found = true;
        }
    }
    if found {
        Some(total)
    } else {
        None
    }
}

/// Pull the size and object count out of one heap line.
fn parse_heap_line(line: &str) -> Option<(u64, u64)> {
    let tokens: Vec<&str> = line.split_whitespace().collect();
    // The count always precedes the literal word "objects"; the size is the
    // token right before the count.
    let objects_at = tokens.iter().position(|t| *t == "objects")?;
    if objects_at < 2 {
        return None;
    }
    let objects = tokens[objects_at - 1].parse::<u64>().ok()?;
    let bytes = parse_size(tokens[objects_at - 2])?;
    Some((bytes, objects))
}

/// Parse a size such as `12345K`, `1.2M` or `800` into bytes.
///
/// Suffixes are binary (K = 1024, M = 1024 * 1024) to match `dumpsys`.
/// Thousands separators are tolerated because meminfo prints them.
pub fn parse_size(value: &str) -> Option<u64> {
    let cleaned: String = value.trim().chars().filter(|c| *c != ',').collect();
    if cleaned.is_empty() {
        return None;
    }
    let (number, multiplier) = match cleaned.chars().last()? {
        'K' | 'k' => (&cleaned[..cleaned.len() - 1], STEP),
        'M' | 'm' => (&cleaned[..cleaned.len() - 1], STEP * STEP),
        _ => (cleaned.as_str(), 1),
    };
    if number.is_empty() {
        return None;
    }
    if number.contains('.') {
        let parsed = number.parse::<f64>().ok()?;
        if !parsed.is_finite() || parsed < 0.0 {
            return None;
        }
        let bytes = parsed * multiplier as f64;
        if bytes > u64::MAX as f64 {
            return None;
        }
        Some(bytes as u64)
    } else {
        let parsed = number.parse::<u64>().ok()?;
        parsed.checked_mul(multiplier)
    }
}

/// Convert a `u64` to `i64`, clamping at the top instead of wrapping.
fn to_i64(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

/// Freed bytes and freed objects; both positive when the heap shrank.
pub fn delta(before: &HeapSample, after: &HeapSample) -> (i64, i64) {
    let bytes = to_i64(before.used_bytes).saturating_sub(to_i64(after.used_bytes));
    let objects = to_i64(before.objects).saturating_sub(to_i64(after.objects));
    (bytes, objects)
}

/// Format bytes with binary units and a space: `800 B`, `1.5 KB`, `1.2 MB`.
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= STEP as f64 && unit < UNITS.len() - 1 {
        value /= STEP as f64;
        unit += 1;
    }
    if unit == 0 {
        return format!("{} B", bytes);
    }
    // One decimal is useful below 10, but `12.0 MB` reads worse than `12 MB`.
    let text = format!("{:.1}", value);
    let text = text.strip_suffix(".0").unwrap_or(&text);
    format!("{} {}", text, UNITS[unit])
}

/// One-line result for the GC action: `GC freed 1.2 MB (1234 objects)`.
///
/// If the heap grew instead of shrinking the wording says so, but the numbers
/// are always magnitudes - a negative "freed" amount would be confusing.
pub fn summary(before: &HeapSample, after: &HeapSample) -> String {
    let (bytes, objects) = delta(before, after);
    if bytes >= 0 {
        format!(
            "GC freed {} ({} objects)",
            format_bytes(bytes as u64),
            objects
        )
    } else {
        format!(
            "GC grew {} ({} objects)",
            format_bytes(bytes.unsigned_abs()),
            objects.unsigned_abs()
        )
    }
}

/// The commands and target of one GC request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// Process id the signal goes to.
    pub pid: i32,
    /// Shell command that requests the GC.
    pub gc_command: String,
    /// Shell command that dumps the heap sample.
    pub sample_command: String,
}

/// Build a GC request for `package` from `ps -A` output.
///
/// `None` when the package is not running: the caller then shows the
/// "app not started" state instead of signalling a stale pid.
pub fn request(ps_output: &str, package: &str, serial: &str) -> Option<Request> {
    let pid = parse_pid(ps_output, package)?;
    Some(Request {
        pid,
        gc_command: gc_command(serial, pid),
        sample_command: sample_command(serial, package),
    })
}

/// One-line heap comparison from two `dumpsys meminfo` dumps.
///
/// `before -> after; GC freed ...`. `None` when either dump has no heap line,
/// so an empty capture never reads as a successful collection.
pub fn report(before_text: &str, after_text: &str) -> Option<String> {
    let before = parse_sample(before_text)?;
    let after = parse_sample(after_text)?;
    Some(format!(
        "{} -> {}; {}",
        format_bytes(before.used_bytes),
        format_bytes(after.used_bytes),
        summary(&before, &after)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(used_bytes: u64, objects: u64) -> HeapSample {
        HeapSample {
            used_bytes,
            objects,
        }
    }

    #[test]
    fn parse_pid_exact_package() {
        let ps = "USER PID PPID VSZ RSS WCHAN ADDR S NAME\n\
                  u0_a123 4321 321 123456 12345 0 0 com.example.app\n\
                  u0_a124 5555 321 123456 12345 0 0 com.example.other\n";
        assert_eq!(parse_pid(ps, "com.example.app"), Some(4321));
    }

    #[test]
    fn parse_pid_process_suffix() {
        let ps = "u0_a123 777 321 1 2 0 0 com.example.app:remote\n\
                  u0_a124 888 321 1 2 0 0 com.example.app2\n";
        assert_eq!(parse_pid(ps, "com.example.app"), Some(777));
    }

    #[test]
    fn parse_pid_none() {
        let ps = "USER PID PPID VSZ RSS WCHAN ADDR S NAME\n\
                  u0_a124 5555 321 123456 12345 0 0 com.example.other\n";
        assert_eq!(parse_pid(ps, "com.example.app"), None);
        assert_eq!(parse_pid("", "com.example.app"), None);
    }

    #[test]
    fn gc_command_points_sigusr1_at_pid() {
        assert_eq!(
            gc_command("emulator-5554", 4321),
            "adb -s emulator-5554 shell kill -10 4321"
        );
    }

    #[test]
    fn sample_command_dumps_meminfo() {
        assert_eq!(
            sample_command("emulator-5554", "com.example.app"),
            "adb -s emulator-5554 shell dumpsys meminfo com.example.app"
        );
    }

    #[test]
    fn parse_sample_sums_two_heaps() {
        let text = "\
Applications Memory Usage (in Kilobytes):

** MEMINFO in pid 4321 [com.example.app] **
                   Pss  Private  Private  Swap
                 Total    Dirty    Clean    Dirty
  Native Heap     2048K     123 objects
  Dalvik Heap    12345K     678 objects
";
        assert_eq!(
            parse_sample(text),
            Some(sample((12345 + 2048) * 1024, 678 + 123))
        );
    }

    #[test]
    fn parse_sample_missing_is_none() {
        let text = "Total PSS by process:\n  12,345K: com.example.app (pid 4321)\n";
        assert_eq!(parse_sample(text), None);
    }

    #[test]
    fn parse_size_forms() {
        assert_eq!(parse_size("12345K"), Some(12345 * 1024));
        assert_eq!(parse_size("1.2M"), Some(1_258_291));
        assert_eq!(parse_size("800"), Some(800));
        assert_eq!(parse_size(" 12,345K "), Some(12345 * 1024));
        assert_eq!(parse_size(""), None);
        assert_eq!(parse_size("12X"), None);
    }

    #[test]
    fn delta_freeing_and_growing() {
        let before = sample(1024 * 1024, 100);
        let after = sample(512 * 1024, 40);
        assert_eq!(delta(&before, &after), (512 * 1024, 60));

        let grown = sample(2 * 1024 * 1024, 150);
        assert_eq!(delta(&before, &grown), (-(1024 * 1024), -50));
    }

    #[test]
    fn format_bytes_units() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(800), "800 B");
        assert_eq!(format_bytes(1536), "1.5 KB");
        assert_eq!(format_bytes(1_258_291), "1.2 MB");
        assert_eq!(format_bytes(12 * 1024 * 1024), "12 MB");
    }

    #[test]
    fn summary_reports_freed() {
        let before = sample(2 * 1024 * 1024, 5000);
        let after = sample(2 * 1024 * 1024 - 1_258_291, 3766);
        assert_eq!(summary(&before, &after), "GC freed 1.2 MB (1234 objects)");
    }

    #[test]
    fn request_builds_both_commands_for_the_running_package() {
        let ps = "u0_a123 4321 321 1 2 0 0 com.example.app\n";
        let req = request(ps, "com.example.app", "emulator-5554").expect("running");
        assert_eq!(req.pid, 4321);
        assert_eq!(req.gc_command, "adb -s emulator-5554 shell kill -10 4321");
        assert_eq!(
            req.sample_command,
            "adb -s emulator-5554 shell dumpsys meminfo com.example.app"
        );
        // A package that is not running has no request.
        assert_eq!(request(ps, "com.example.other", "emulator-5554"), None);
    }

    #[test]
    fn report_compares_two_meminfo_dumps() {
        let before = "  Dalvik Heap    2048K     123 objects\n";
        let after = "  Dalvik Heap    1024K      61 objects\n";
        assert_eq!(
            report(before, after).as_deref(),
            Some("2 MB -> 1 MB; GC freed 1 MB (62 objects)")
        );
        // A dump without heap lines is not a successful collection.
        assert_eq!(report(before, "no heap here"), None);
        assert_eq!(report("no heap here", after), None);
    }
}
