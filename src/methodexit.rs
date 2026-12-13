//! Method entry and exit breakpoints: stop on a chosen method's entry or exit
//! and inspect its return path without editing the source.

/// One method breakpoint with the phases the user asked to stop on.
pub struct MethodBreakpoint {
    pub class: String,
    pub method: String,
    pub on_entry: bool,
    pub on_exit: bool,
}

/// Split a fully-qualified method name into class and method.
///
/// The last dot is the separator, so nested classes keep their outer name.
fn split_method(name: &str) -> (String, String) {
    match name.rfind('.') {
        Some(i) => (name[..i].to_string(), name[i + 1..].to_string()),
        None => (String::new(), name.to_string()),
    }
}

/// Parse `com.app.Main.onClick entry,exit` or `com.app.Main.onClick exit`.
///
/// Unknown phase words are ignored; a missing phase stays false so a
/// breakpoint never silently stops on something the user did not request.
pub fn parse(text: &str) -> MethodBreakpoint {
    let mut words = text.split_whitespace();
    let (class, method) = split_method(words.next().unwrap_or(""));
    let mut breakpoint = MethodBreakpoint {
        class,
        method,
        on_entry: false,
        on_exit: false,
    };
    for word in words {
        for phase in word.split(',') {
            match phase {
                "entry" => breakpoint.on_entry = true,
                "exit" => breakpoint.on_exit = true,
                _ => {}
            }
        }
    }
    breakpoint
}

/// Render the debugger command that installs this breakpoint.
///
/// Only requested phases are emitted, so the debugger never stops more
/// often than the user asked for.
pub fn command(breakpoint: &MethodBreakpoint) -> String {
    let mut out = format!(
        "method breakpoint set {}.{}",
        breakpoint.class, breakpoint.method
    );
    if breakpoint.on_entry {
        out.push_str(" --entry");
    }
    if breakpoint.on_exit {
        out.push_str(" --exit");
    }
    out
}

/// Whether execution should stop for this breakpoint at `phase`.
pub fn should_stop(breakpoint: &MethodBreakpoint, phase: &str) -> bool {
    match phase {
        "entry" => breakpoint.on_entry,
        "exit" => breakpoint.on_exit,
        _ => false,
    }
}

/// Caller frames of a stopped thread, innermost first.
///
/// `stack` is the frame list at the stop, so `stack[0]` is the method we broke
/// in; the return path is everything a caller would resume into, `stack[1..]`.
pub fn return_path(stack: &[String]) -> Vec<String> {
    stack.iter().skip(1).cloned().collect()
}

/// Check that the breakpoint can be installed at all.
pub fn validate(breakpoint: &MethodBreakpoint) -> Result<(), String> {
    if breakpoint.class.is_empty() {
        return Err("class is empty".to_string());
    }
    if !breakpoint.on_entry && !breakpoint.on_exit {
        return Err("no breakpoint phase requested".to_string());
    }
    Ok(())
}

/// One-line human summary, e.g. `com.app.Main.onClick [entry, exit]`.
pub fn summary(breakpoint: &MethodBreakpoint) -> String {
    let mut phases = Vec::new();
    if breakpoint.on_entry {
        phases.push("entry");
    }
    if breakpoint.on_exit {
        phases.push("exit");
    }
    format!(
        "{}.{} [{}]",
        breakpoint.class,
        breakpoint.method,
        phases.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bp(class: &str, method: &str, entry: bool, exit: bool) -> MethodBreakpoint {
        MethodBreakpoint {
            class: class.to_string(),
            method: method.to_string(),
            on_entry: entry,
            on_exit: exit,
        }
    }

    #[test]
    fn parses_both_phases() {
        let b = parse("com.app.Main.onClick entry,exit");
        assert_eq!(b.class, "com.app.Main");
        assert_eq!(b.method, "onClick");
        assert!(b.on_entry);
        assert!(b.on_exit);
    }

    #[test]
    fn parses_one_phase() {
        let b = parse("com.app.Main.onClick exit");
        assert!(!b.on_entry);
        assert!(b.on_exit);
    }

    #[test]
    fn parses_no_phase() {
        let b = parse("com.app.Main.onClick");
        assert!(!b.on_entry);
        assert!(!b.on_exit);
    }

    #[test]
    fn builds_command_with_both_phases() {
        assert_eq!(
            command(&bp("com.app.Main", "onClick", true, true)),
            "method breakpoint set com.app.Main.onClick --entry --exit"
        );
    }

    #[test]
    fn builds_command_with_one_phase() {
        assert_eq!(
            command(&bp("com.app.Main", "onClick", false, true)),
            "method breakpoint set com.app.Main.onClick --exit"
        );
    }

    #[test]
    fn stops_only_on_requested_phase() {
        let b = bp("com.app.Main", "onClick", true, false);
        assert!(should_stop(&b, "entry"));
        assert!(!should_stop(&b, "exit"));
        assert!(!should_stop(&b, "other"));
    }

    #[test]
    fn return_path_skips_innermost_frame() {
        let stack: Vec<String> = ["Main.onClick", "Main.dispatch", "Looper.loop"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(
            return_path(&stack),
            vec!["Main.dispatch".to_string(), "Looper.loop".to_string()]
        );
    }

    #[test]
    fn return_path_of_empty_stack_is_empty() {
        assert!(return_path(&[]).is_empty());
    }

    #[test]
    fn validates_good_breakpoint() {
        assert_eq!(validate(&bp("com.app.Main", "onClick", true, true)), Ok(()));
    }

    #[test]
    fn rejects_breakpoint_without_phase() {
        assert!(validate(&bp("com.app.Main", "onClick", false, false)).is_err());
    }

    #[test]
    fn rejects_breakpoint_with_empty_class() {
        assert!(validate(&bp("", "onClick", true, false)).is_err());
    }

    #[test]
    fn summarizes_requested_phases() {
        assert_eq!(
            summary(&bp("com.app.Main", "onClick", true, true)),
            "com.app.Main.onClick [entry, exit]"
        );
    }
}
