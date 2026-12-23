//! Parsers for the Android `dumpsys` output that feeds the profiler panels.
//!
//! The profiler UI shows CPU per process, a memory breakdown and per-frame
//! timings, all sourced from `adb shell dumpsys`. Device output differs
//! between Android versions and vendors, so each parser is deliberately
//! forgiving: unknown lines are skipped, CRLF endings and blank lines are
//! ignored, and malformed numbers can never panic. Values that cannot be
//! parsed stay `None` (memory) or are left out (CPU and frames).

/// One process row from `dumpsys cpuinfo`.
#[derive(Debug, Clone, PartialEq)]
pub struct ProcessCpu {
    pub name: String,
    pub percent: f32,
}

/// Parse `dumpsys cpuinfo` into process rows, highest CPU use first.
///
/// Lines look like
/// `  12.3% 1234/com.example.app: 8.1% user + 4.0% kernel + 0.2% iowait`.
/// The trailing `TOTAL:` line is machine-wide, not a process, so it is not
/// returned. Lines whose percentage or `pid/name` prefix does not parse are
/// skipped.
pub fn parse_cpuinfo(text: &str) -> Vec<ProcessCpu> {
    let mut processes = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.to_ascii_lowercase().starts_with("total") {
            continue;
        }
        let Some((percent_token, rest)) = line.split_once(char::is_whitespace) else {
            continue;
        };
        let Some(percent) = parse_percent(percent_token) else {
            continue;
        };
        let Some((pid, after_pid)) = rest.trim_start().split_once('/') else {
            continue;
        };
        if pid.is_empty() || !pid.bytes().all(|byte| byte.is_ascii_digit()) {
            continue;
        }
        let name = process_name(after_pid);
        if name.is_empty() {
            continue;
        }
        processes.push(ProcessCpu {
            name: name.to_string(),
            percent,
        });
    }
    processes.sort_by(|a, b| {
        b.percent
            .partial_cmp(&a.percent)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    processes
}

/// The process name between `pid/` and the `: ` that starts the breakdown.
fn process_name(after_pid: &str) -> &str {
    match after_pid.find(": ") {
        Some(end) => after_pid[..end].trim(),
        // No breakdown on this line: keep the whole name, minus a trailing
        // colon if there is one.
        None => after_pid.trim().trim_end_matches(':').trim(),
    }
}

/// A leading `12.3%` token as a finite number.
fn parse_percent(token: &str) -> Option<f32> {
    let number = token.strip_suffix('%').unwrap_or(token).trim();
    number.parse::<f32>().ok().filter(|value| value.is_finite())
}

/// Memory breakdown (in kilobytes) from the `dumpsys meminfo <pkg>` summary.
///
/// Each field is `None` when the corresponding row was absent or unparsable,
/// so a caller can tell "nothing reported" from "reported as zero".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MemorySample {
    pub java_heap_kb: Option<u64>,
    pub native_heap_kb: Option<u64>,
    pub code_kb: Option<u64>,
    pub stack_kb: Option<u64>,
    pub graphics_kb: Option<u64>,
    pub private_other_kb: Option<u64>,
    pub system_kb: Option<u64>,
    pub total_pss_kb: Option<u64>,
}

/// Parse the summary rows of `dumpsys meminfo <pkg>`.
///
/// Rows look like `Java Heap:      12345`; values may carry thousands
/// separators and a unit (`12,345K`). Returns `None` when no known row could
/// be parsed at all.
pub fn parse_meminfo(text: &str) -> Option<MemorySample> {
    let mut sample = MemorySample::default();
    let mut matched = false;
    for line in text.lines() {
        let Some((label, value)) = line.split_once(':') else {
            continue;
        };
        let Some(kb) = parse_kb(value) else {
            continue;
        };
        let slot = match label.trim().to_ascii_lowercase().as_str() {
            "java heap" => &mut sample.java_heap_kb,
            "native heap" => &mut sample.native_heap_kb,
            "code" => &mut sample.code_kb,
            "stack" => &mut sample.stack_kb,
            "graphics" => &mut sample.graphics_kb,
            "private other" => &mut sample.private_other_kb,
            "system" => &mut sample.system_kb,
            "total" | "total pss" => &mut sample.total_pss_kb,
            _ => continue,
        };
        *slot = Some(kb);
        matched = true;
    }
    if matched {
        Some(sample)
    } else {
        None
    }
}

/// The first number on a row, ignoring commas and a trailing unit.
fn parse_kb(raw: &str) -> Option<u64> {
    let token = raw.split_whitespace().next()?;
    let without_commas: String = token.chars().filter(|ch| *ch != ',').collect();
    let number = without_commas.trim_end_matches(|ch: char| ch.is_ascii_alphabetic());
    number.parse::<u64>().ok()
}

/// One rendered frame from `dumpsys gfxinfo <pkg> framestats`.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    /// 0-based position among the frames that were accepted.
    pub index: usize,
    pub duration_ms: f32,
    pub janky: bool,
}

/// Column positions of the values a frame row needs.
struct FrameColumns {
    intended_vsync: usize,
    frame_completed: usize,
    janky_frame: Option<usize>,
}

/// Parse the CSV section of `dumpsys gfxinfo <pkg> framestats`.
///
/// The header line starts with `Flags,IntendedVsync` and names the columns;
/// each following line is a frame of comma-separated integers. The duration
/// is `FrameCompleted - IntendedVsync` converted from nanoseconds to
/// milliseconds. A frame is janky when a `JankyFrame` column exists and holds
/// `1`, or, without that column, when it took longer than 16.7 ms. Rows that
/// are short, non-numeric or have a negative duration are skipped.
pub fn parse_framestats(text: &str) -> Vec<Frame> {
    let mut frames = Vec::new();
    let mut columns: Option<FrameColumns> = None;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let fields: Vec<&str> = line.split(',').map(str::trim).collect();
        if matches!(fields.first(), Some(first) if first.eq_ignore_ascii_case("Flags")) {
            columns = frame_columns(&fields);
            continue;
        }
        let Some(columns) = columns.as_ref() else {
            continue;
        };
        let Some(intended_vsync) = fields
            .get(columns.intended_vsync)
            .and_then(|value| value.parse::<i64>().ok())
        else {
            continue;
        };
        let Some(frame_completed) = fields
            .get(columns.frame_completed)
            .and_then(|value| value.parse::<i64>().ok())
        else {
            continue;
        };
        let duration_ns = frame_completed as i128 - intended_vsync as i128;
        if duration_ns < 0 {
            continue;
        }
        let duration_ms = (duration_ns as f64 / 1_000_000.0) as f32;
        let janky = match columns.janky_frame {
            Some(index) => {
                fields
                    .get(index)
                    .and_then(|value| value.parse::<i64>().ok())
                    == Some(1)
            }
            None => duration_ms > 16.7,
        };
        frames.push(Frame {
            index: frames.len(),
            duration_ms,
            janky,
        });
    }
    frames
}

/// Locate the needed columns in a `framestats` header.
fn frame_columns(fields: &[&str]) -> Option<FrameColumns> {
    let intended_vsync = fields
        .iter()
        .position(|field| field.eq_ignore_ascii_case("IntendedVsync"))?;
    let frame_completed = fields
        .iter()
        .position(|field| field.eq_ignore_ascii_case("FrameCompleted"))?;
    let janky_frame = fields
        .iter()
        .position(|field| field.eq_ignore_ascii_case("JankyFrame"));
    Some(FrameColumns {
        intended_vsync,
        frame_completed,
        janky_frame,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const CPUINFO: &str = r#"Load: 4.21 / 3.87 / 3.52
CPU usage from 0ms to 10017ms later (2026-01-02 10:00:00.000 to 10:00:10.017):
  12.3% 1234/com.example.app: 8.1% user + 4.0% kernel + 0.2% iowait
  24.5% 567/system_server: 15.0% user + 9.1% kernel + 0.4% iowait
  0.2% 89/logd: 0.1% user + 0.1% kernel
  5.0% 1234/com.example.app:remote: 3.0% user + 2.0% kernel
TOTAL: 42.0% user + 17.2% kernel + 0.8% iowait + 0.4% softirq
"#;

    #[test]
    fn cpuinfo_parses_and_sorts_processes() {
        let rows = parse_cpuinfo(CPUINFO);
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].name, "system_server");
        assert!((rows[0].percent - 24.5).abs() < 0.001);
        assert_eq!(rows[1].name, "com.example.app");
        assert!((rows[1].percent - 12.3).abs() < 0.001);
        assert_eq!(rows[2].name, "com.example.app:remote");
        assert_eq!(rows[3].name, "logd");
        assert!(rows
            .windows(2)
            .all(|pair| pair[0].percent >= pair[1].percent));
        assert!(rows.iter().all(|row| row.name != "TOTAL"));
    }

    #[test]
    fn cpuinfo_ignores_junk_and_empty_input() {
        assert!(parse_cpuinfo("").is_empty());
        assert!(parse_cpuinfo("\r\n   \r\n").is_empty());
        assert!(parse_cpuinfo(
            "Load: 1.0 / 2.0 / 3.0\nCPU usage from 0ms to 1000ms later:\nTOTAL: 9.0% user + 1.0% kernel\n"
        )
        .is_empty());
        assert!(parse_cpuinfo(
            "  abc% 1/foo: 1% user\n  1.0% notapid/foo: 1% user\n  1.0% 12/: 1% user\n"
        )
        .is_empty());
    }

    #[test]
    fn cpuinfo_tolerates_crlf() {
        let rows = parse_cpuinfo("  5.0% 7/foo: 5.0% user + 0.0% kernel\r\nTOTAL: 5.0% user\r\n");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "foo");
        assert!((rows[0].percent - 5.0).abs() < 0.001);
    }

    const MEMINFO: &str = r#"Applications Memory Usage (in Kilobytes):
Uptime: 123456 Realtime: 123456

** MEMINFO in pid 4321 [com.example.app] **
                   Pss  Private  Private  SwapPss      Heap      Heap      Heap
                 Total    Dirty    Clean    Dirty      Size     Alloc      Free
                ------   ------   ------   ------   -------   -------   -------
  Native Heap    23456    23000      456        0     32768     20000     12768
  Dalvik Heap     7890     7000      890        0     12288      9000      3288
         Code     4567     4000      567        0
        Stack      132      100       32        0
     Graphics     2345     2000      345        0
 Private Other     1000      900      100        0
       System     3333     3000      333        0
       TOTAL    42723    40000     2723        0     45056     29000     16056

 App Summary
                       Pss(KB)
                       ------
           Java Heap:    7,890
         Native Heap:    23,456K
                Code:     4,567
               Stack:      132
            Graphics:     2,345
       Private Other:     1,000
              System:     3,333

               TOTAL:    42,723
      TOTAL SWAP PSS:         0
"#;

    #[test]
    fn meminfo_parses_summary_rows() {
        let sample = parse_meminfo(MEMINFO).expect("summary rows are present");
        assert_eq!(sample.java_heap_kb, Some(7890));
        assert_eq!(sample.native_heap_kb, Some(23456));
        assert_eq!(sample.code_kb, Some(4567));
        assert_eq!(sample.stack_kb, Some(132));
        assert_eq!(sample.graphics_kb, Some(2345));
        assert_eq!(sample.private_other_kb, Some(1000));
        assert_eq!(sample.system_kb, Some(3333));
        assert_eq!(sample.total_pss_kb, Some(42723));
    }

    #[test]
    fn meminfo_partial_rows_leave_the_rest_none() {
        let sample = parse_meminfo("           Java Heap:    1024\n").expect("one row parsed");
        assert_eq!(sample.java_heap_kb, Some(1024));
        assert_eq!(sample.native_heap_kb, None);
        assert_eq!(sample.total_pss_kb, None);
        assert_eq!(sample, parse_meminfo("Java Heap: 1,024K\n").unwrap());
    }

    #[test]
    fn meminfo_returns_none_without_matches() {
        assert_eq!(parse_meminfo(""), None);
        assert_eq!(parse_meminfo("App Summary\nPss(KB)\n------\n"), None);
        assert_eq!(parse_meminfo("  Code:  n/a\n  Stack:  <1K\n"), None);
    }

    #[test]
    fn meminfo_tolerates_crlf() {
        let lf = parse_meminfo(MEMINFO).unwrap();
        let crlf = parse_meminfo(&MEMINFO.replace('\n', "\r\n")).unwrap();
        assert_eq!(lf, crlf);
    }

    const FRAMESTATS: &str = r#"---PROFILEDATA---
Flags,IntendedVsync,Vsync,OldestInputEvent,NewestInputEvent,HandleInputStart,AnimationStart,PerformTraversalsStart,DrawStart,SyncQueued,SyncStart,IssueDrawCommandsStart,SwapBuffers,FrameCompleted,DequeueBufferDuration,QueueBufferDuration,GpuCompleted,JankyFrame,
0,1000000000,1000000000,0,0,1000100000,1000200000,1000300000,1000400000,1000500000,1000600000,1000700000,1000800000,1010000000,100000,200000,900000,0,
0,1010000000,1010000000,0,0,1010100000,1010200000,1010300000,1010400000,1010500000,1010600000,1010700000,1010800000,1030000000,100000,200000,1900000,1,
0,1030000000,1030000000,0,0,1030100000,1030200000,1030300000,1030400000,1030500000,1030600000,1030700000,1030800000,1035000000,100000,200000,490000,0,
---PROFILEDATA---
"#;

    #[test]
    fn framestats_computes_durations_and_uses_the_janky_flag() {
        let frames = parse_framestats(FRAMESTATS);
        assert_eq!(frames.len(), 3);
        assert_eq!(frames[0].index, 0);
        assert!((frames[0].duration_ms - 10.0).abs() < 0.001);
        assert!(!frames[0].janky);
        assert_eq!(frames[1].index, 1);
        assert!((frames[1].duration_ms - 20.0).abs() < 0.001);
        assert!(frames[1].janky);
        assert!((frames[2].duration_ms - 5.0).abs() < 0.001);
        assert!(!frames[2].janky);
    }

    const FRAMESTATS_NO_FLAG: &str = r#"Flags,IntendedVsync,Vsync,FrameCompleted,
0,2000000000,2000000000,2010000000,
0,2000000000,2000000000,2020000000,
"#;

    #[test]
    fn framestats_falls_back_to_the_duration_threshold() {
        let frames = parse_framestats(FRAMESTATS_NO_FLAG);
        assert_eq!(frames.len(), 2);
        assert!((frames[0].duration_ms - 10.0).abs() < 0.001);
        assert!(!frames[0].janky);
        assert!((frames[1].duration_ms - 20.0).abs() < 0.001);
        assert!(frames[1].janky);
    }

    const FRAMESTATS_MALFORMED: &str = r#"Flags,IntendedVsync,Vsync,FrameCompleted,
0,1000000000,1000000000,1010000000,
0,notanumber,1000000000,1010000000,
0,1000000000,1000000000,
0,1010000000,1010000000,1000000000,
0,1000000000,1000000000,1010000000,
"#;

    #[test]
    fn framestats_skips_malformed_rows_and_empty_input() {
        assert!(parse_framestats("").is_empty());
        assert!(parse_framestats("no header here\n1,2,3\n").is_empty());
        assert!(parse_framestats("Flags,IntendedVsync,Vsync,\n0,1,2,3\n").is_empty());

        let frames = parse_framestats(FRAMESTATS_MALFORMED);
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].index, 0);
        assert_eq!(frames[1].index, 1);
        assert!((frames[0].duration_ms - 10.0).abs() < 0.001);
        assert!((frames[1].duration_ms - 10.0).abs() < 0.001);
    }

    #[test]
    fn framestats_tolerates_crlf() {
        let lf = parse_framestats(FRAMESTATS);
        let crlf = parse_framestats(&FRAMESTATS.replace('\n', "\r\n"));
        assert_eq!(lf, crlf);
    }
}
