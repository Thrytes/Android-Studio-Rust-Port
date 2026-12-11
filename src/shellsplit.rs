//! Splitting and joining of POSIX shell command lines.
//!
//! This is the inverse of [`crate`]'s quoting helpers in `shquote`: where that
//! module turns argument lists *into* a command line, this one turns a line
//! typed in the terminal *back* into arguments. It implements the plain POSIX
//! word rules - whitespace separation, single and double quotes, backslash
//! escapes - and deliberately stops there: no variable expansion, no globbing,
//! no command substitution. A terminal parser should not run a shell.
//!
//! The module is self-contained (std only) so it can be compiled and tested on
//! its own as a crate root.

/// Returns true when `arg` cannot be written to a command line verbatim.
///
/// The characters checked here are exactly the ones [`split_posix`] treats
/// specially: whitespace separates words, quotes open quoting, and a backslash
/// starts an escape. Empty strings count too, because unquoted they would
/// disappear from the line instead of arriving as an empty argument.
fn needs_quoting(arg: &str) -> bool {
    arg.is_empty()
        || arg
            .chars()
            .any(|c| c.is_whitespace() || c == '"' || c == '\'' || c == '\\')
}

/// Splits `line` into arguments following POSIX shell word rules.
///
/// * Runs of whitespace separate arguments; leading and trailing runs are
///   ignored.
/// * `'...'` protects everything literally - a backslash inside single quotes
///   is an ordinary character.
/// * `"..."` protects whitespace and quotes, but a backslash still escapes the
///   character after it.
/// * Outside quotes a backslash escapes the next character, so `a\ b` is one
///   argument containing a space.
/// * Quotes never disappear the argument they belong to: `""` yields one empty
///   argument, and `a""b` yields `ab`.
/// * An unterminated quote simply consumes the rest of the line; the parser
///   never panics on incomplete input.
pub fn split_posix(line: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    // True once the current word has started, even if nothing was pushed yet.
    // This is what keeps empty quoted arguments alive.
    let mut in_arg = false;
    let mut in_single = false;
    let mut in_double = false;
    let mut chars = line.chars();

    while let Some(ch) = chars.next() {
        if in_single {
            // Inside single quotes only the closing quote is special.
            if ch == '\'' {
                in_single = false;
            } else {
                current.push(ch);
            }
        } else if in_double {
            match ch {
                '"' => in_double = false,
                '\\' => {
                    // Double quotes still honour backslash escapes, otherwise
                    // a quoted Windows path would lose its separators.
                    match chars.next() {
                        Some(next) => current.push(next),
                        // A trailing backslash has nothing to escape; keep it
                        // rather than silently dropping user input.
                        None => current.push('\\'),
                    }
                }
                _ => current.push(ch),
            }
        } else {
            match ch {
                c if c.is_whitespace() => {
                    if in_arg {
                        args.push(std::mem::take(&mut current));
                        in_arg = false;
                    }
                }
                '\'' => {
                    in_single = true;
                    in_arg = true;
                }
                '"' => {
                    in_double = true;
                    in_arg = true;
                }
                '\\' => {
                    // Outside quotes the backslash protects the next character,
                    // including a space or another quote.
                    match chars.next() {
                        Some(next) => current.push(next),
                        None => current.push('\\'),
                    }
                    in_arg = true;
                }
                _ => {
                    current.push(ch);
                    in_arg = true;
                }
            }
        }
    }
    // An unterminated quote ends up here too: whatever was collected counts.
    if in_arg {
        args.push(current);
    }
    args
}

/// Joins `args` into one command line that [`split_posix`] parses back.
///
/// Only arguments that need it are quoted: plain words stay readable in logs.
/// Quoting uses double quotes, with backslashes and embedded double quotes
/// escaped so the splitter sees them literally.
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
    if !needs_quoting(arg) {
        return arg.to_owned();
    }
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    for ch in arg.chars() {
        // Both are special inside double quotes, so they must be escaped for
        // the round trip to survive.
        if ch == '"' || ch == '\\' {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simple_words() {
        assert_eq!(split_posix("git status"), ["git", "status"]);
        assert_eq!(split_posix(""), Vec::<String>::new());
    }

    #[test]
    fn multiple_spaces() {
        // Runs of whitespace are one separator, and padding is ignored.
        assert_eq!(split_posix("  a   b  c "), ["a", "b", "c"]);
        assert_eq!(split_posix("a\t\tb"), ["a", "b"]);
    }

    #[test]
    fn single_and_double_quotes() {
        assert_eq!(
            split_posix(r#"echo 'hello world' "foo bar""#),
            ["echo", "hello world", "foo bar"]
        );
        // Adjacent quoted and unquoted pieces form one argument.
        assert_eq!(split_posix(r#"a"b c"d"#), ["ab cd"]);
    }

    #[test]
    fn escaped_space() {
        assert_eq!(split_posix(r"hello\ world"), ["hello world"]);
    }

    #[test]
    fn empty_quoted_argument_is_preserved() {
        assert_eq!(split_posix(r#"a "" b"#), ["a", "", "b"]);
        assert_eq!(split_posix("''"), [""]);
    }

    #[test]
    fn backslash_in_single_quotes_is_literal() {
        // Single quotes protect everything except the closing quote.
        assert_eq!(split_posix(r"'a\b'"), [r"a\b"]);
    }

    #[test]
    fn unterminated_quote_consumes_to_the_end() {
        assert_eq!(split_posix(r#"echo "hello"#), ["echo", "hello"]);
        assert_eq!(split_posix("echo 'hello"), ["echo", "hello"]);
    }

    #[test]
    fn join_only_quotes_when_needed() {
        assert_eq!(join(&["a", "b"]), "a b");
        assert_eq!(join(&[""]), r#""""#);
        assert_eq!(join(&["two words"]), r#""two words""#);
    }

    #[test]
    fn join_round_trips_with_split_posix() {
        let args = [
            "plain",
            "two words",
            r#"say "hi""#,
            "",
            "it's",
            r"back\slash",
            r"trailing\",
        ];
        assert_eq!(split_posix(&join(&args)), args);
    }
}
