//! Splitting and joining of Windows command lines.
//!
//! `CommandLineToArgvW` is the parser a Windows child process inherits its
//! arguments from, and it is not a shell parser: only double quotes and
//! backslashes are special. This module turns a command line into the argument
//! list the child would see, and writes an argument list back out with the
//! MSVCRT quoting rules.
//!
//! The module is self-contained (std only) so it can be compiled and tested on
//! its own as a crate root.

/// Splits `line` the way `CommandLineToArgvW` splits arguments.
///
/// * Runs of spaces and tabs separate arguments; padding is ignored.
/// * `"..."` groups text, including whitespace, into one argument.
/// * Backslashes before a quote follow the 2n / 2n+1 rule: 2n backslashes
///   become n literal backslashes and the quote toggles quoting; 2n+1
///   backslashes become n literal backslashes and the quote itself becomes
///   literal.
/// * Backslashes anywhere else are ordinary characters.
/// * Quotes keep an otherwise empty argument alive: `""` is one empty
///   argument.
/// * Inside quotes a doubled quote is one literal quote.
/// * An unterminated quote simply consumes the rest of the line; incomplete
///   input is never an error and never panics.
pub fn split(line: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    // True once the current argument has started, even if nothing was pushed
    // yet. This is what preserves empty quoted arguments.
    let mut in_arg = false;
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();

    while let Some(ch) = chars.next() {
        match ch {
            '\\' => {
                let mut count = 1;
                while chars.peek() == Some(&'\\') {
                    chars.next();
                    count += 1;
                }
                if chars.peek() == Some(&'"') {
                    // 2n backslashes become n; the quote is then a delimiter.
                    // 2n+1 leaves one backslash to escape the quote, so the
                    // quote is literal instead.
                    for _ in 0..count / 2 {
                        current.push('\\');
                    }
                    if count % 2 == 1 {
                        current.push('"');
                        chars.next();
                    }
                    in_arg = true;
                } else {
                    // Away from a quote every backslash is literal.
                    for _ in 0..count {
                        current.push('\\');
                    }
                    in_arg = true;
                }
            }
            '"' => {
                in_arg = true;
                if in_quotes && chars.peek() == Some(&'"') {
                    // Inside quotes, "" is one literal quote. The second quote
                    // also ends the quoted run: CommandLineToArgvW does not
                    // treat the pair as two independent toggles.
                    chars.next();
                    current.push('"');
                    in_quotes = false;
                } else {
                    in_quotes = !in_quotes;
                }
            }
            ' ' | '\t' if !in_quotes => {
                if in_arg {
                    args.push(std::mem::take(&mut current));
                    in_arg = false;
                }
            }
            _ => {
                current.push(ch);
                in_arg = true;
            }
        }
    }

    // An unterminated quote ends here too: whatever was collected counts.
    if in_arg {
        args.push(current);
    }
    args
}

/// Joins `args` into one command line that [`split`] parses back.
///
/// Only arguments that need it are quoted, so plain words stay readable in
/// logs. Embedded quotes are escaped with a backslash, and backslashes in
/// front of a quote or the closing quote are doubled.
pub fn join(args: &[&str]) -> String {
    let mut out = String::new();
    for (i, arg) in args.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        out.push_str(&quote(arg));
    }
    out
}

/// Quotes one argument for [`join`], leaving plain words unchanged.
fn quote(arg: &str) -> String {
    let needs_quotes = arg.is_empty() || arg.chars().any(|c| c == ' ' || c == '\t');
    let mut out = String::with_capacity(arg.len() + 2);
    if needs_quotes {
        out.push('"');
    }

    let mut backslashes = 0usize;
    for ch in arg.chars() {
        match ch {
            '\\' => backslashes += 1,
            '"' => {
                // 2n+1: the parser halves the pairs back to n and the odd one
                // escapes the quote, keeping it literal instead of ending the
                // argument early.
                for _ in 0..backslashes {
                    out.push('\\');
                    out.push('\\');
                }
                out.push('\\');
                out.push('"');
                backslashes = 0;
            }
            _ => {
                // Backslashes away from a quote are literal; flush them as-is.
                for _ in 0..backslashes {
                    out.push('\\');
                }
                backslashes = 0;
                out.push(ch);
            }
        }
    }

    if needs_quotes {
        // Keep the closing quote from being read as an escaped one.
        for _ in 0..backslashes {
            out.push('\\');
            out.push('\\');
        }
        out.push('"');
    } else {
        for _ in 0..backslashes {
            out.push('\\');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn splits_plain_and_quoted_words() {
        assert_eq!(split("a b"), args(&["a", "b"]));
        assert_eq!(split(r#""a b""#), args(&["a b"]));
        assert_eq!(split(r#"a "b c" d"#), args(&["a", "b c", "d"]));
        // Spaces and tabs are separators; padding is ignored.
        assert_eq!(split("  a\t\tb  "), args(&["a", "b"]));
    }

    #[test]
    fn backslashes_before_quotes_follow_the_2n_rule() {
        // 2n: half survive and the quote toggles quoting.
        assert_eq!(split(r#"a\\"b"#), args(&[r"a\b"]));
        assert_eq!(split(r#""a\\"b""#), args(&[r"a\b"]));
        // 2n+1: n survive and the last one makes the quote literal.
        assert_eq!(split(r#"a\"b"#), args(&["a\"b"]));
        assert_eq!(split(r#"a\\\"b"#), args(&["a\\\"b"]));
        // Four backslashes become two.
        assert_eq!(split(r#"a\\\\"b"#), args(&[r"a\\b"]));
    }

    #[test]
    fn empty_arguments_are_preserved() {
        assert_eq!(split(""), Vec::<String>::new());
        assert_eq!(split("   "), Vec::<String>::new());
        assert_eq!(split(r#""""#), args(&[""]));
        assert_eq!(split(r#"a "" b"#), args(&["a", "", "b"]));
    }

    #[test]
    fn doubled_quote_inside_quotes_is_literal() {
        assert_eq!(split(r#""a""b""#), args(&["a\"b"]));
        // The second quote of the pair also ends the quoted run.
        assert_eq!(split(r#""a"" b"#), args(&["a\"", "b"]));
    }

    #[test]
    fn unterminated_quote_consumes_the_rest() {
        assert_eq!(split(r#"a "b c"#), args(&["a", "b c"]));
        assert_eq!(split("\""), args(&[""]));
    }

    #[test]
    fn join_quotes_only_when_needed() {
        assert_eq!(join(&[]), "");
        assert_eq!(join(&["a", "b"]), "a b");
        assert_eq!(join(&[""]), r#""""#);
        assert_eq!(join(&["two words"]), r#""two words""#);
        assert_eq!(join(&[r#"say "hi""#]), r#""say \"hi\"""#);
        assert_eq!(join(&[r"trailing\"]), r"trailing\");
    }

    #[test]
    fn join_doubles_backslashes_before_quotes() {
        assert_eq!(join(&[r#"a\"b"#]), r#"a\\\"b"#);
        assert_eq!(join(&["a b\\"]), r#""a b\\""#);
    }

    #[test]
    fn join_round_trips_with_split() {
        let items = [
            "plain",
            "two words",
            r#"say "hi""#,
            "",
            r"back\slash",
            r"trailing\",
            r#"quote"and\slash\"#,
            "tab\there",
            "  leading and trailing  ",
        ];
        let expected: Vec<String> = items.iter().map(|item| item.to_string()).collect();
        assert_eq!(split(&join(&items)), expected);
    }
}
