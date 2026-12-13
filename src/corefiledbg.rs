//! Offline core-file debugging: open a crash dump with its executable.
//!
//! A core file is only useful together with the exact executable that wrote
//! it, so the debugger command takes both paths. The text helpers here parse
//! what `lldb` prints after loading the pair - the backtrace of the stopped
//! thread and the ids of threads that stopped - so the IDE can show them
//! without a live device. Core headers are validated first, because launching
//! a debugger is a slow way to learn that a file is not a core dump.

/// `\x7fELF`: every ELF file starts with these four bytes.
const ELF_MAGIC: [u8; 4] = [0x7f, b'E', b'L', b'F'];

/// `ET_CORE` from the ELF header: a crash dump, not an executable.
const ET_CORE: u16 = 4;

/// One frame from an `lldb` backtrace.
///
/// `index` is the printed `#N`, not the position in the vector, so a frame
/// stays identifiable after sorting. `file` is empty when the binary has no
/// debug info (`??`); `line` is then zero.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub index: usize,
    pub function: String,
    pub file: String,
    pub line: usize,
}

/// Parse the `frame #N: ...` lines of an `lldb` backtrace.
///
/// Frames are sorted by their printed index because one dump can interleave
/// frames from several threads. Non-frame lines (thread headers, stop
/// reasons, prompts) are skipped rather than treated as errors.
pub fn parse_backtrace(text: &str) -> Vec<Frame> {
    let mut frames: Vec<Frame> = text.lines().filter_map(frame_from_line).collect();
    frames.sort_by_key(|frame| frame.index);
    frames
}

/// One `frame #N:` line, or `None` when the line is something else.
fn frame_from_line(line: &str) -> Option<Frame> {
    let rest = line.trim().strip_prefix("frame #")?;
    // The index runs until the first non-digit; lldb then prints
    // `0xADDR module`function at file:line:column`.
    let index_len = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    if index_len == 0 {
        return None;
    }
    let index = rest[..index_len].parse().ok()?;
    let rest = &rest[index_len..];
    // The function name follows the module's backtick. Without a backtick
    // there is no symbol to name the frame by, so keep the tail as-is.
    let (function, source) = match rest.split_once('`') {
        Some((_, tail)) => match tail.split_once(" at ") {
            Some((function, source)) => (function.trim(), Some(source.trim())),
            None => (tail.trim(), None),
        },
        None => (rest.trim_start_matches(':').trim(), None),
    };
    let (file, line) = source.map(parse_source).unwrap_or_default();
    Some(Frame {
        index,
        function: function.to_string(),
        file,
        line,
    })
}

/// Split `Main.cpp:12:5` into `("Main.cpp", 12)`.
///
/// The column is dropped because the editor only jumps to a line. `??` means
/// the debugger found no source, which is represented as an empty file and
/// line 0 instead of a fake location.
fn parse_source(source: &str) -> (String, usize) {
    let source = source.trim();
    if source.is_empty() || source.starts_with("??") {
        return (String::new(), 0);
    }
    // Split from the right: a Windows path may itself contain colons.
    let mut parts = source.rsplitn(3, ':');
    let last = parts.next().unwrap_or("");
    let middle = parts.next();
    let first = parts.next();
    match (first, middle) {
        // `file:line:column`
        (Some(file), Some(line)) => (file.to_string(), line.trim().parse().unwrap_or(0)),
        // `file:line` without a column.
        (None, Some(file)) => (file.to_string(), last.trim().parse().unwrap_or(0)),
        // A bare file name has no line to jump to.
        _ => (source.to_string(), 0),
    }
}

/// Thread ids that are stopped, sorted and deduplicated.
///
/// `lldb` marks the selected thread with `*` and prints `stopped` on threads
/// halted by a breakpoint or a crash. A plain listed thread is still running
/// and is not reported.
pub fn stopped_threads(text: &str) -> Vec<u32> {
    let mut threads: Vec<u32> = text
        .lines()
        .filter(|line| is_stopped_line(line))
        .filter_map(thread_of)
        .collect();
    threads.sort_unstable();
    threads.dedup();
    threads
}

/// True when a thread line belongs to a stopped thread.
fn is_stopped_line(line: &str) -> bool {
    if thread_of(line).is_none() {
        return false;
    }
    // `*` is lldb's marker for the selected thread; other stopped threads
    // say so explicitly.
    line.trim_start().starts_with('*') || line.to_ascii_lowercase().contains("stopped")
}

/// Thread id from a `thread #N` line, if it has one.
///
/// Shared helper so callers that already hold a thread line do not need a
/// second parser for the number.
pub fn thread_of(frame_line: &str) -> Option<u32> {
    let marker = frame_line.find("thread #")?;
    let rest = &frame_line[marker + "thread #".len()..];
    let digits_len = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    if digits_len == 0 {
        return None;
    }
    rest[..digits_len].parse().ok()
}

/// Debugger command that opens `core` with the executable that produced it.
///
/// The executable is required for symbols while the core supplies the stopped
/// process memory, so both paths belong in one command.
pub fn open_command(core: &str, executable: &str) -> String {
    format!("lldb -c {} {}", core, executable)
}

/// Check that `header` starts like a core file.
///
/// Only the ELF magic and `e_type` are inspected: that is enough to reject an
/// executable or an unrelated file before a debugger is launched. `header`
/// may be longer than the 18 bytes needed; only the start is read.
pub fn validate_core(header: &[u8]) -> Result<(), String> {
    if !header.starts_with(&ELF_MAGIC) {
        return Err("not an ELF file: bad magic".to_string());
    }
    if header.len() < 18 {
        return Err("truncated ELF header: e_type is missing".to_string());
    }
    let e_type = u16::from_le_bytes([header[16], header[17]]);
    if e_type != ET_CORE {
        return Err(format!(
            "not a core file: e_type {e_type}, expected ET_CORE (4)"
        ));
    }
    Ok(())
}

/// One-line digest: `3 frame(s), 2 with source`.
pub fn summary(frames: &[Frame]) -> String {
    let with_source = frames.iter().filter(|frame| !frame.file.is_empty()).count();
    format!("{} frame(s), {} with source", frames.len(), with_source)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 18-byte ELF header prefix with the given `e_type`.
    fn elf_header(e_type: u16) -> Vec<u8> {
        let mut header = vec![0u8; 18];
        header[..4].copy_from_slice(&[0x7f, b'E', b'L', b'F']);
        header[16..18].copy_from_slice(&e_type.to_le_bytes());
        header
    }

    #[test]
    fn parses_frames_sorted_by_index() {
        let text = "\
frame #1: 0x0000000100003f80 libbar.so`Widget::draw at Widget.cpp:88:3
frame #0: 0x0000000100003f50 libfoo.so`main at Main.cpp:12:5
";
        let frames = parse_backtrace(text);
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].index, 0);
        assert_eq!(frames[0].function, "main");
        assert_eq!(frames[0].file, "Main.cpp");
        assert_eq!(frames[0].line, 12);
        assert_eq!(frames[1].index, 1);
        assert_eq!(frames[1].function, "Widget::draw");
        assert_eq!(frames[1].file, "Widget.cpp");
        assert_eq!(frames[1].line, 88);
    }

    #[test]
    fn parses_unknown_source_as_empty_file() {
        let frames = parse_backtrace("frame #0: 0x0000 libfoo.so`baz at ??:0:0");
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].function, "baz");
        assert_eq!(frames[0].file, "");
        assert_eq!(frames[0].line, 0);
    }

    #[test]
    fn collects_stopped_threads_sorted_and_deduped() {
        let text = "\
thread #12 stopped
* thread #3
thread #12 stopped
thread #7: tid = 0x1234, running
";
        assert_eq!(stopped_threads(text), vec![3, 12]);
        assert_eq!(thread_of("* thread #3"), Some(3));
        assert_eq!(thread_of("frame #0: 0x0000 libfoo.so`main"), None);
    }

    #[test]
    fn validates_a_core_header() {
        assert_eq!(validate_core(&elf_header(ET_CORE)), Ok(()));
        // Bytes after e_type belong to other header fields and are ignored.
        let mut longer = elf_header(ET_CORE);
        longer.extend_from_slice(&[0xff; 8]);
        assert_eq!(validate_core(&longer), Ok(()));
    }

    #[test]
    fn rejects_bad_magic() {
        let mut header = elf_header(ET_CORE);
        header[0] = b'X';
        let error = validate_core(&header).unwrap_err();
        assert!(error.contains("magic"), "{error}");
    }

    #[test]
    fn rejects_non_core_elf() {
        // e_type 2 is ET_EXEC: an executable, not a crash dump.
        let error = validate_core(&elf_header(2)).unwrap_err();
        assert!(error.contains("core"), "{error}");
        assert!(error.contains("e_type"), "{error}");
    }

    #[test]
    fn open_command_passes_core_and_executable() {
        assert_eq!(
            open_command("crash.core", "app"),
            "lldb -c crash.core app"
        );
    }

    #[test]
    fn summary_counts_frames_with_source() {
        let frames = vec![
            Frame {
                index: 0,
                function: "main".to_string(),
                file: "Main.cpp".to_string(),
                line: 12,
            },
            Frame {
                index: 1,
                function: "draw".to_string(),
                file: String::new(),
                line: 0,
            },
            Frame {
                index: 2,
                function: "run".to_string(),
                file: "Run.cpp".to_string(),
                line: 7,
            },
        ];
        assert_eq!(summary(&frames), "3 frame(s), 2 with source");
    }

    #[test]
    fn empty_input_is_empty() {
        assert!(parse_backtrace("").is_empty());
        assert!(stopped_threads("").is_empty());
        assert_eq!(summary(&[]), "0 frame(s), 0 with source");
        assert!(validate_core(&[]).is_err());
    }
}
