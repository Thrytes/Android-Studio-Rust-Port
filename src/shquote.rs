//! Quoting of subprocess arguments.
//!
//! Call sites used to assemble command lines with their own ad-hoc escaping.
//! This module is the single source of truth: Windows follows the MSVCRT
//! command-line parser (`CommandLineToArgvW`), everything else follows POSIX
//! shell rules.
//!
//! Both platform functions quote only when [`needs_quoting`] says so. Plain
//! words stay plain so command lines remain readable in logs. The module is
//! self-contained (std only) so it can be compiled and tested on its own.

/// Characters that cmd.exe, PowerShell and POSIX shells treat specially.
///
/// One shared list keeps the platform implementations in agreement: quoting
/// an argument that did not strictly need it is harmless, missing one is not.
const SHELL_METACHARS: &[char] = &['&', '|', '<', '>', '^', '(', ')', '%', '!'];

/// Returns true when `arg` cannot be passed through a shell verbatim.
///
/// Empty strings count: unquoted, an empty argument disappears from the
/// command line instead of arriving as an empty argument. Both quote kinds
/// count because they delimit arguments or start quoting/escaping themselves.
pub fn needs_quoting(arg: &str) -> bool {
    arg.is_empty()
        || arg
            .chars()
            .any(|c| c.is_whitespace() || c == '"' || c == '\'' || SHELL_METACHARS.contains(&c))
}

/// Quotes `arg` for a Windows command line when it needs it.
///
/// Despite the platform name this does *not* always quote: `--verbose` is
/// returned unchanged. A quoted argument is wrapped in double quotes, and
/// backslashes are special only in front of a quote:
///
/// * before an embedded `"` the parser halves each `\\` pair, so `n`
///   backslashes become `2n + 1` and the quote stays literal;
/// * trailing backslashes are doubled, otherwise they would escape the
///   closing quote and swallow it.
pub fn windows(arg: &str) -> String {
    if !needs_quoting(arg) {
        return arg.to_owned();
    }
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        match ch {
            '\\' => backslashes += 1,
            '"' => {
                // 2n+1: the parser halves the pairs back to n and the odd one
                // escapes the quote, keeping it literal instead of ending the
                // argument early.
                for _ in 0..=backslashes * 2 {
                    out.push('\\');
                }
                out.push('"');
                backslashes = 0;
            }
            _ => {
                // Backslashes away from a quote are literal; flush them as-is.
                for _ in 0..backslashes {
                    out.push('\\');
                }
                out.push(ch);
                backslashes = 0;
            }
        }
    }
    // Keep our closing quote from being read as an escaped one.
    for _ in 0..backslashes * 2 {
        out.push('\\');
    }
    out.push('"');
    out
}

/// Quotes `arg` for a POSIX shell when it needs it.
///
/// Like [`windows`], this leaves plain arguments unchanged. When quoting is
/// needed the argument is wrapped in single quotes, which protect everything
/// except `'` itself; that one is closed, escaped and reopened: `'` becomes
/// `'\''`.
pub fn posix(arg: &str) -> String {
    if !needs_quoting(arg) {
        return arg.to_owned();
    }
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('\'');
    for ch in arg.chars() {
        if ch == '\'' {
            // The only way to get a literal quote inside single quotes.
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

/// Builds a full command line from `program` and `args`.
///
/// Every part is quoted with the current platform's rule, so the result can
/// be handed to `cmd /c` / `sh -c` or written to a log as-is.
pub fn command(program: &str, args: &[&str]) -> String {
    let mut out = String::new();
    for (i, part) in std::iter::once(program)
        .chain(args.iter().copied())
        .enumerate()
    {
        if i > 0 {
            out.push(' ');
        }
        #[cfg(windows)]
        out.push_str(&windows(part));
        #[cfg(not(windows))]
        out.push_str(&posix(part));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_argument_is_left_alone() {
        // windows() does not always quote - only when needs_quoting says so.
        assert!(!needs_quoting("--verbose"));
        assert_eq!(windows("--verbose"), "--verbose");
        assert_eq!(posix("--verbose"), "--verbose");
    }

    #[test]
    fn spaces_are_quoted() {
        assert!(needs_quoting("two words"));
        assert_eq!(windows("two words"), "\"two words\"");
        assert_eq!(posix("two words"), "'two words'");
        // Tabs are whitespace too.
        assert!(needs_quoting("a\tb"));
    }

    #[test]
    fn embedded_quotes_are_escaped() {
        assert_eq!(windows("say \"hi\""), "\"say \\\"hi\\\"\"");
        assert_eq!(posix("say 'hi'"), r#"'say '\''hi'\'''"#);
    }

    #[test]
    fn trailing_backslashes_survive_the_closing_quote() {
        // Only matters once the argument is quoted, i.e. it contains a space.
        assert_eq!(windows(r"C:\dir with space\"), r#""C:\dir with space\\""#);
        // Backslashes not in front of a quote are literal.
        assert_eq!(windows(r"a\b c"), r#""a\b c""#);
    }

    #[test]
    fn backslashes_before_quote_are_doubled_and_one_escapes() {
        // One backslash becomes three: two are halved by the parser, the odd
        // one escapes the quote.
        assert_eq!(windows(r#"a\"b"#), r#""a\\\"b""#);
    }

    #[test]
    fn empty_argument_is_quoted() {
        // Otherwise it would vanish from the command line.
        assert!(needs_quoting(""));
        assert_eq!(windows(""), "\"\"");
        assert_eq!(posix(""), "''");
    }

    #[test]
    fn posix_apostrophe_closes_escapes_and_reopens() {
        assert_eq!(posix("it's"), r#"'it'\''s'"#);
    }

    #[test]
    fn metacharacters_force_quoting() {
        for arg in ["a&b", "a|b", "a<b", "a>b", "a^b", "a(b)", "a%b", "a!b"] {
            assert!(needs_quoting(arg), "{arg} should need quoting");
            assert_eq!(windows(arg), format!("\"{arg}\""));
            assert_eq!(posix(arg), format!("'{arg}'"));
        }
    }

    #[test]
    fn command_joins_with_the_current_platform_rule() {
        let line = command("tool", &["plain", "two words"]);
        #[cfg(windows)]
        assert_eq!(line, r#"tool plain "two words""#);
        #[cfg(not(windows))]
        assert_eq!(line, "tool plain 'two words'");
    }
}
