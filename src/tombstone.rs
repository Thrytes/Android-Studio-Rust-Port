//! Tombstone symbolization for native crashes.
//!
//! A tombstone is the text debuggerd dumps when a native process dies: a
//! backtrace of `#NN pc <address> <library> (<symbol>+<offset>)` frames. This
//! module parses those frames and resolves them against build-matched
//! unstripped libraries: `nm` output gives the symbol ranges, and an optional
//! `(function, file, line)` index gives a source hint.
//!
//! Everything here is line-oriented text handling - no binary unwinding, no
//! ELF parsing, no external crates - so it can be unit-tested with plain
//! strings copied from a real tombstone.

/// One backtrace frame from a tombstone.
///
/// `library` is only the file name (not the full device path) so frames can be
/// matched against local build output. `function` is `None` when the tombstone
/// printed no parenthesized symbol, and `offset` is the `+N` suffix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TombstoneFrame {
    pub address: u64,
    pub library: String,
    pub function: Option<String>,
    pub offset: u64,
}

/// Parse a hex address: `0001a2b3` or `0x1a2b3` (either case prefix).
///
/// Leading zeros are fine; anything that is not a hex digit after the optional
/// prefix is rejected instead of being partially parsed.
pub fn parse_address(text: &str) -> Option<u64> {
    let text = text.trim();
    let digits = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))
        .unwrap_or(text);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u64::from_str_radix(digits, 16).ok()
}

/// Parse every frame line in a tombstone backtrace.
///
/// Non-frame lines (headers, blank lines, register dumps) are skipped rather
/// than treated as errors, because a tombstone mixes many sections in one
/// text blob.
pub fn parse(text: &str) -> Vec<TombstoneFrame> {
    let mut frames = Vec::new();
    for line in text.lines() {
        if let Some(frame) = parse_line(line) {
            frames.push(frame);
        }
    }
    frames
}

fn parse_line(line: &str) -> Option<TombstoneFrame> {
    let mut tokens = line.split_whitespace();
    let index = tokens.next()?;
    // A frame header is `#NN pc ...`; everything else in a tombstone is
    // another section (registers, memory dump, abort message).
    if !index.starts_with('#') || tokens.next()? != "pc" {
        return None;
    }
    let address = parse_address(tokens.next()?)?;
    let path = tokens.next()?;
    let library = library_name(path);
    // The symbol may contain spaces (`std::foo<int, char>()`), so re-join the
    // remainder instead of reading a single token.
    let rest = tokens.collect::<Vec<_>>().join(" ");
    let (function, offset) = symbol_from(&rest);
    Some(TombstoneFrame {
        address,
        library,
        function,
        offset,
    })
}

/// Keep only the file name: tombstones print `/data/app/.../libfoo.so`.
fn library_name(path: &str) -> String {
    path.rsplit(|c| c == '/' || c == '\\')
        .next()
        .unwrap_or(path)
        .to_string()
}

/// Split `(foo::bar()+16)` into a function name and its offset.
fn symbol_from(text: &str) -> (Option<String>, u64) {
    let text = text.trim();
    let inner = match text
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
    {
        Some(inner) => inner,
        // No parenthesized symbol: the tombstone could not name the frame.
        None => return (None, 0),
    };
    let (symbol, offset) = split_offset(inner);
    let name = demangle(symbol);
    if name.is_empty() {
        return (None, offset);
    }
    // Tombstones print `name()+off`; the catalog wants the bare function name,
    // so drop only an empty argument list and keep real signatures intact.
    let function = name.strip_suffix("()").unwrap_or(&name).to_string();
    (Some(function), offset)
}

/// Strip a demangled symbol back to its name.
///
/// This is deliberately not a C++ demangler: tombstone symbols are already
/// demangled by debuggerd, and a full Itanium ABI implementation is out of
/// scope. The only cleanup is dropping the trailing `+<offset>` marker and
/// surrounding spaces, keeping the rest exactly as written.
pub fn demangle(symbol: &str) -> String {
    let (name, _) = split_offset(symbol);
    name.trim().to_string()
}

/// Split `foo::bar+16` into `("foo::bar", 16)`.
///
/// Plain digit runs are read as decimal because that is how the catalog
/// example (`+16` -> 16) defines the offset; `0x` forces hex, and a suffix with
/// hex letters falls back to hex so real tombstones still work. A trailing `+`
/// that is not followed by a number (`operator+`) is left untouched.
fn split_offset(symbol: &str) -> (&str, u64) {
    let symbol = symbol.trim();
    if let Some((head, tail)) = symbol.rsplit_once('+') {
        if let Some(value) = parse_offset(tail) {
            return (head.trim_end(), value);
        }
    }
    (symbol, 0)
}

fn parse_offset(text: &str) -> Option<u64> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let prefixed = text.starts_with("0x") || text.starts_with("0X");
    if !prefixed && text.bytes().all(|b| b.is_ascii_digit()) {
        return text.parse::<u64>().ok();
    }
    parse_address(text)
}

/// Resolve a frame address against `nm` output from the matching library.
///
/// `load_bias` is the library's load address from the tombstone maps, so the
/// file-relative address is `address - load_bias`. The lookup is a range
/// lookup - the nearest preceding symbol owns the address - which is why the
/// result carries an offset inside that symbol; an exact address match simply
/// yields offset 0. `None` means the address is below every symbol (or the
/// bias is larger than the address), i.e. it cannot be attributed.
pub fn symbolize(
    frame: &TombstoneFrame,
    nm_output: &str,
    load_bias: u64,
) -> Option<(String, usize)> {
    let target = frame.address.checked_sub(load_bias)?;
    let mut best: Option<(u64, String)> = None;
    for line in nm_output.lines() {
        let mut parts = line.split_whitespace();
        let Some(address) = parts.next().and_then(parse_address) else {
            continue;
        };
        let Some(kind) = parts.next() else {
            continue;
        };
        let symbol = parts.collect::<Vec<_>>().join(" ");
        if symbol.is_empty() {
            continue;
        }
        // `U`/`u` are undefined references: their address is not code in this
        // library and must not shadow a real text symbol.
        if kind == "U" || kind == "u" {
            continue;
        }
        if address > target {
            continue;
        }
        if best
            .as_ref()
            .map_or(true, |(best_address, _)| address >= *best_address)
        {
            best = Some((address, symbol));
        }
    }
    let (address, symbol) = best?;
    let offset = usize::try_from(target - address).ok()?;
    Some((symbol, offset))
}

/// Find a source location for a function name.
///
/// `index` rows are `(function, file, line)` from debug info. An exact match
/// wins because it is the only unambiguous one; a simple-name match (after the
/// last `::`) is the fallback for inlined or namespace-stripped symbols.
pub fn source_hint(
    function: &str,
    index: &[(String, String, usize)],
) -> Option<(String, usize)> {
    let function = function.trim();
    if let Some((_, file, line)) = index.iter().find(|(name, _, _)| name == function) {
        return Some((file.clone(), *line));
    }
    let simple = simple_name(function);
    if simple.is_empty() {
        return None;
    }
    index
        .iter()
        .find(|(name, _, _)| simple_name(name) == simple)
        .map(|(_, file, line)| (file.clone(), *line))
}

fn simple_name(name: &str) -> &str {
    name.rsplit("::").next().unwrap_or(name)
}

/// One-line digest: `3 frame(s), 2 symbolicated, 1 library(ies)`.
pub fn summary(frames: &[TombstoneFrame]) -> String {
    let symbolicated = frames.iter().filter(|frame| frame.function.is_some()).count();
    let mut libraries: Vec<&str> = Vec::new();
    for frame in frames {
        if !libraries.contains(&frame.library.as_str()) {
            libraries.push(&frame.library);
        }
    }
    format!(
        "{} frame(s), {} symbolicated, {} library(ies)",
        frames.len(),
        symbolicated,
        libraries.len()
    )
}

/// One unstripped library: its file name, `nm` output and this run's load bias.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibrarySymbols {
    pub library: String,
    pub nm_output: String,
    pub load_bias: u64,
}

/// Symbolize every frame against the library it was mapped from.
///
/// `index` maps function names to `(file, line)`. One row per frame:
/// `#0 foo::bar()+5 at Foo.cpp:12`, or `#1 ?? (libmissing.so)` when the
/// library or symbol is unknown - a frame never borrows another library's
/// names.
pub fn symbolize_crash(
    frames: &[TombstoneFrame],
    libraries: &[LibrarySymbols],
    index: &[(String, String, usize)],
) -> Vec<String> {
    frames
        .iter()
        .enumerate()
        .map(|(position, frame)| {
            let resolved = libraries
                .iter()
                .find(|library| library.library == frame.library)
                .and_then(|library| symbolize(frame, &library.nm_output, library.load_bias));
            match resolved {
                Some((function, offset)) => {
                    let source = source_hint(&function, index)
                        .map(|(file, line)| format!(" at {file}:{line}"))
                        .unwrap_or_default();
                    format!("#{position} {function}+{offset}{source}")
                }
                None => format!("#{position} ?? ({})", frame.library),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_address_forms() {
        assert_eq!(parse_address("0001a2b3"), Some(0x1a2b3));
        assert_eq!(parse_address("0x1a2b3"), Some(0x1a2b3));
        assert_eq!(parse_address("0X1A2B3"), Some(0x1a2b3));
        assert_eq!(parse_address("  0x10  "), Some(0x10));
        assert_eq!(parse_address(""), None);
        assert_eq!(parse_address("0x"), None);
        assert_eq!(parse_address("xyz"), None);
        assert_eq!(parse_address("0x1_0"), None);
    }

    #[test]
    fn parses_frames_with_and_without_symbol() {
        let text = "\
#00 pc 0001a2b3  /data/app/lib/arm64/libfoo.so (foo::bar()+16)
#01 pc 0001a300  /data/app/lib/arm64/libbar.so
";
        let frames = parse(text);
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].address, 0x1a2b3);
        assert_eq!(frames[0].library, "libfoo.so");
        assert_eq!(frames[0].function.as_deref(), Some("foo::bar"));
        assert_eq!(frames[0].offset, 16);
        assert_eq!(frames[1].address, 0x1a300);
        assert_eq!(frames[1].library, "libbar.so");
        assert_eq!(frames[1].function, None);
        assert_eq!(frames[1].offset, 0);
    }

    #[test]
    fn parse_skips_non_frame_lines() {
        let text = "\
--- backtrace ---
#00 pc 0001a2b3  /data/lib/libfoo.so (foo()+4)
memory near pc:
";
        assert_eq!(parse(text).len(), 1);
        assert!(parse("not a tombstone").is_empty());
    }

    #[test]
    fn demangle_strips_offset() {
        assert_eq!(demangle("foo::bar()+16"), "foo::bar()");
        assert_eq!(demangle("  foo::bar  "), "foo::bar");
        assert_eq!(demangle("foo::bar+0x10"), "foo::bar");
        // A `+` that is part of the name is not an offset marker.
        assert_eq!(demangle("operator+"), "operator+");
    }

    fn frame_at(address: u64) -> TombstoneFrame {
        TombstoneFrame {
            address,
            library: "libfoo.so".to_string(),
            function: None,
            offset: 0,
        }
    }

    #[test]
    fn symbolize_matches_symbol_range() {
        let nm = "\
000000000001a2b3 T foo::bar()
000000000001a300 T foo::baz()
";
        assert_eq!(
            symbolize(&frame_at(0x1a2b3), nm, 0),
            Some(("foo::bar()".to_string(), 0))
        );
        assert_eq!(
            symbolize(&frame_at(0x1a2b8), nm, 0),
            Some(("foo::bar()".to_string(), 5))
        );
        // load_bias makes the address file-relative.
        assert_eq!(
            symbolize(&frame_at(0x2a2b8), nm, 0x10000),
            Some(("foo::bar()".to_string(), 5))
        );
    }

    #[test]
    fn crash_symbolization_matches_each_library() {
        let frames = vec![
            TombstoneFrame {
                address: 0x1010,
                library: "libfoo.so".to_string(),
                function: None,
                offset: 0,
            },
            TombstoneFrame {
                address: 0x2005,
                library: "libbar.so".to_string(),
                function: None,
                offset: 0,
            },
            TombstoneFrame {
                address: 0x10,
                library: "libmissing.so".to_string(),
                function: None,
                offset: 0,
            },
        ];
        let libraries = vec![
            LibrarySymbols {
                library: "libfoo.so".to_string(),
                nm_output: "00000010 T helper\n".to_string(),
                load_bias: 0x1000,
            },
            LibrarySymbols {
                library: "libbar.so".to_string(),
                nm_output: "00000004 T other\n".to_string(),
                load_bias: 0x2000,
            },
        ];
        let index = vec![("helper".to_string(), "Helper.cpp".to_string(), 7)];
        assert_eq!(
            symbolize_crash(&frames, &libraries, &index),
            vec![
                "#0 helper+0 at Helper.cpp:7".to_string(),
                "#1 other+1".to_string(),
                "#2 ?? (libmissing.so)".to_string(),
            ]
        );
        assert!(symbolize_crash(&[], &libraries, &index).is_empty());
    }

    #[test]
    fn symbolize_returns_none_without_match() {
        let nm = "000000000001a2b3 T foo::bar()\n";
        assert_eq!(symbolize(&frame_at(0x1000), nm, 0), None);
        assert_eq!(symbolize(&frame_at(0x10), nm, 0x100), None);
        assert_eq!(symbolize(&frame_at(0x1a2b3), "", 0), None);
    }

    fn index() -> Vec<(String, String, usize)> {
        vec![
            ("other::baz".to_string(), "baz.cpp".to_string(), 20),
            ("foo::bar".to_string(), "foo.cpp".to_string(), 10),
        ]
    }

    #[test]
    fn source_hint_prefers_exact_match() {
        assert_eq!(
            source_hint("foo::bar", &index()),
            Some(("foo.cpp".to_string(), 10))
        );
    }

    #[test]
    fn source_hint_falls_back_to_simple_name() {
        assert_eq!(
            source_hint("ns::bar", &index()),
            Some(("foo.cpp".to_string(), 10))
        );
    }

    #[test]
    fn source_hint_missing() {
        assert_eq!(source_hint("nope", &index()), None);
        assert_eq!(source_hint("", &[]), None);
    }

    #[test]
    fn summary_counts_frames_symbols_and_libraries() {
        let text = "\
#00 pc 0001a2b3  /data/app/lib/arm64/libfoo.so (foo::bar()+16)
#01 pc 0001a300  /data/app/lib/arm64/libfoo.so
#02 pc 0001a308  /data/app/lib/arm64/libfoo.so (baz()+4)
";
        assert_eq!(
            summary(&parse(text)),
            "3 frame(s), 2 symbolicated, 1 library(ies)"
        );
    }

    #[test]
    fn summary_of_empty() {
        assert_eq!(summary(&[]), "0 frame(s), 0 symbolicated, 0 library(ies)");
    }
}
