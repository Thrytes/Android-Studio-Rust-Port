//! LLDB session parsing for the native debugger.
//!
//! The debugger drives LLDB and then has to make sense of its plain-text
//! console output. This module keeps that step small and testable:
//! [`parse_lldb_output`] turns a transcript into a [`Process`] with a stack of
//! [`Frame`]s, and the remaining helpers build the commands and labels the
//! debugger UI needs.
//!
//! Only the standard library is used, so the module compiles standalone.

/// Marker LLDB prints when it could not resolve a symbol or source file.
const UNKNOWN: &str = "??";

/// One frame of an LLDB backtrace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// Frame number as printed by LLDB; `#0` is the innermost frame.
    pub index: usize,
    /// Demangled function name, or `??` when no symbol was found.
    pub function: String,
    /// Source file, empty when LLDB could not resolve one.
    pub file: String,
    /// 1-based source line, 0 when unknown.
    pub line: usize,
}

/// A debuggee process and the frames LLDB reported for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Process {
    /// Process id from the `Process <pid> <state>` line.
    pub pid: i32,
    /// Runtime state, such as `stopped` or `running`.
    pub state: String,
    /// Backtrace frames in the order LLDB printed them.
    pub frames: Vec<Frame>,
}

/// Parse the console output of an LLDB session.
///
/// Unknown lines are ignored, so prompts, thread headers and other LLDB
/// chatter may surround the process line and the frames.
pub fn parse_lldb_output(text: &str) -> Process {
    let mut process = Process {
        pid: 0,
        state: String::new(),
        frames: Vec::new(),
    };
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with("Process ") {
            parse_process_line(line, &mut process);
        } else if let Some(frame) = parse_frame(line) {
            process.frames.push(frame);
        }
    }
    process
}

/// Fill pid and state from a `Process 1234 stopped` line.
fn parse_process_line(line: &str, process: &mut Process) {
    let mut words = line.split_whitespace();
    words.next(); // "Process"
    if let Some(pid) = words.next().and_then(|word| word.parse().ok()) {
        process.pid = pid;
    }
    if let Some(state) = words.next() {
        process.state = state.to_string();
    }
}

/// Parse one `frame #N: ...` line, or return `None` for anything else.
fn parse_frame(line: &str) -> Option<Frame> {
    let marker = line.find("frame #")?;
    let rest = &line[marker + "frame #".len()..];
    let colon = rest.find(':')?;
    let index = rest[..colon].trim().parse().ok()?;
    let body = rest[colon + 1..].trim();
    // The symbol sits between the module name and " at ", and LLDB prefixes
    // it with a backtick: `libfoo.so`foo::bar() at Foo.cpp:12:5`.
    let (symbol, location) = match body.find(" at ") {
        Some(position) => (&body[..position], body[position + " at ".len()..].trim()),
        None => (body, ""),
    };
    let function = match symbol.rfind('`') {
        Some(position) => symbol[position + 1..].trim().to_string(),
        // No backtick means LLDB printed no symbol at all.
        None => UNKNOWN.to_string(),
    };
    let (file, line) = parse_location(location);
    Some(Frame {
        index,
        function,
        file,
        line,
    })
}

/// Split `Foo.cpp:12:5` into file and line; `??` stays empty with line 0.
fn parse_location(location: &str) -> (String, usize) {
    if location.is_empty() || location.starts_with(UNKNOWN) {
        return (String::new(), 0);
    }
    let mut parts = location.split(':');
    let file = parts.next().unwrap_or("").trim();
    let line = parts
        .next()
        .and_then(|part| part.trim().parse().ok())
        .unwrap_or(0);
    if file.is_empty() {
        (String::new(), 0)
    } else {
        (file.to_string(), line)
    }
}

/// LLDB command that attaches the debugger to a running process.
pub fn attach_command(pid: i32) -> String {
    format!("lldb -p {}", pid)
}

/// LLDB command that sets a breakpoint at a source location.
pub fn breakpoint_command(file: &str, line: usize) -> String {
    format!("breakpoint set --file {} --line {}", file, line)
}

/// One-line label for a frame in the stack list.
pub fn frame_line(frame: &Frame) -> String {
    let location = if frame.file.is_empty() {
        UNKNOWN.to_string()
    } else {
        format!("{}:{}", frame.file, frame.line)
    };
    format!("#{} {} ({})", frame.index, frame.function, location)
}

/// Whether LLDB resolved both a symbol and a source file for the frame.
pub fn symbolicated(frame: &Frame) -> bool {
    !frame.file.is_empty() && frame.function != UNKNOWN
}

/// Short status line for the debugger header.
pub fn summary(process: &Process) -> String {
    let symbolicated = process
        .frames
        .iter()
        .filter(|frame| symbolicated(frame))
        .count();
    format!(
        "pid {} {}, {} frame(s), {} symbolicated",
        process.pid,
        process.state,
        process.frames.len(),
        symbolicated
    )
}

/// The frame the editor should open after a stop: the innermost one with a
/// resolved symbol and source file.
///
/// Returns the frame with its file and 1-based line, or `None` when nothing was
/// symbolicated (then the UI must keep the old location instead of guessing).
pub fn source_target(process: &Process) -> Option<(&Frame, &str, usize)> {
    process
        .frames
        .iter()
        .find(|frame| symbolicated(frame))
        .map(|frame| (frame, frame.file.as_str(), frame.line))
}

/// Frames LLDB could not fully symbolize, in backtrace order.
///
/// These are the rows that need a matching unstripped library or symbol file;
/// listing them keeps "no symbols" distinct from "no frames".
pub fn unresolved(process: &Process) -> Vec<&Frame> {
    process
        .frames
        .iter()
        .filter(|frame| !symbolicated(frame))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const BACKTRACE: &str = "\
Process 1234 stopped
* frame #0: 0x0000007f libfoo.so`foo::bar() at Foo.cpp:12:5
  frame #1: 0x0000006e libfoo.so`baz::qux() at Baz.cpp:7:3
";

    fn frame(index: usize, function: &str, file: &str, line: usize) -> Frame {
        Frame {
            index,
            function: function.to_string(),
            file: file.to_string(),
            line,
        }
    }

    #[test]
    fn parses_pid_and_state() {
        let process = parse_lldb_output("Process 1234 stopped\n");
        assert_eq!(process.pid, 1234);
        assert_eq!(process.state, "stopped");
        assert!(process.frames.is_empty());
    }

    #[test]
    fn parses_running_state() {
        let process = parse_lldb_output("Process 99 running");
        assert_eq!(process.pid, 99);
        assert_eq!(process.state, "running");
    }

    #[test]
    fn parses_two_frames() {
        let process = parse_lldb_output(BACKTRACE);
        assert_eq!(process.pid, 1234);
        assert_eq!(process.frames.len(), 2);
        assert_eq!(process.frames[0].index, 0);
        assert_eq!(process.frames[0].function, "foo::bar()");
        assert_eq!(process.frames[0].file, "Foo.cpp");
        assert_eq!(process.frames[0].line, 12);
        assert_eq!(process.frames[1].index, 1);
        assert_eq!(process.frames[1].function, "baz::qux()");
        assert_eq!(process.frames[1].file, "Baz.cpp");
        assert_eq!(process.frames[1].line, 7);
    }

    #[test]
    fn unsymbolicated_frame_keeps_file_empty() {
        let process = parse_lldb_output("frame #3: 0x0000005d libfoo.so`?? at ??:0:0\n");
        assert_eq!(process.frames.len(), 1);
        let frame = &process.frames[0];
        assert_eq!(frame.index, 3);
        assert_eq!(frame.function, "??");
        assert_eq!(frame.file, "");
        assert_eq!(frame.line, 0);
        assert!(!symbolicated(frame));
    }

    #[test]
    fn attach_command_uses_pid() {
        assert_eq!(attach_command(1234), "lldb -p 1234");
    }

    #[test]
    fn breakpoint_command_uses_file_and_line() {
        assert_eq!(
            breakpoint_command("Foo.cpp", 12),
            "breakpoint set --file Foo.cpp --line 12"
        );
    }

    #[test]
    fn frame_line_shows_symbol_and_location() {
        assert_eq!(
            frame_line(&frame(0, "foo::bar", "Foo.cpp", 12)),
            "#0 foo::bar (Foo.cpp:12)"
        );
    }

    #[test]
    fn frame_line_marks_unknown_frames() {
        assert_eq!(frame_line(&frame(1, "??", "", 0)), "#1 ?? (??)");
    }

    #[test]
    fn symbolicated_requires_file_and_function() {
        assert!(symbolicated(&frame(0, "foo::bar", "Foo.cpp", 12)));
        assert!(!symbolicated(&frame(1, "foo::bar", "", 0)));
        assert!(!symbolicated(&frame(2, "??", "Foo.cpp", 12)));
    }

    #[test]
    fn summary_counts_symbolicated_frames() {
        let process = Process {
            pid: 1234,
            state: "stopped".to_string(),
            frames: vec![
                frame(0, "foo::bar()", "Foo.cpp", 12),
                frame(1, "baz::qux()", "Baz.cpp", 7),
                frame(2, "??", "", 0),
            ],
        };
        assert_eq!(
            summary(&process),
            "pid 1234 stopped, 3 frame(s), 2 symbolicated"
        );
    }

    #[test]
    fn empty_output_yields_empty_process() {
        let process = parse_lldb_output("");
        assert_eq!(process.pid, 0);
        assert_eq!(process.state, "");
        assert!(process.frames.is_empty());
    }

    #[test]
    fn source_target_is_the_innermost_symbolicated_frame() {
        let process = Process {
            pid: 1,
            state: "stopped".to_string(),
            frames: vec![frame(0, "??", "", 0), frame(1, "foo", "Foo.cpp", 12)],
        };
        let (selected, file, line) = source_target(&process).expect("symbolicated frame");
        assert_eq!((selected.index, file, line), (1, "Foo.cpp", 12));
        assert!(source_target(&Process {
            pid: 2,
            state: String::new(),
            frames: Vec::new(),
        })
        .is_none());
    }

    #[test]
    fn unresolved_lists_frames_without_symbols_or_source() {
        let process = Process {
            pid: 1,
            state: "stopped".to_string(),
            frames: vec![
                frame(0, "??", "", 0),
                frame(1, "foo", "Foo.cpp", 12),
                frame(2, "bar", "", 3),
            ],
        };
        let indexes: Vec<usize> = unresolved(&process)
            .iter()
            .map(|frame| frame.index)
            .collect();
        assert_eq!(indexes, vec![0, 2]);
        assert!(unresolved(&Process {
            pid: 1,
            state: String::new(),
            frames: vec![frame(0, "foo", "Foo.cpp", 1)],
        })
        .is_empty());
    }
}
