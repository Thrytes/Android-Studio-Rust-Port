//! Native symbol resolution for captured addresses.
//!
//! A native capture stores raw addresses, but the library is mapped at a
//! different base address on every run, so an address only becomes a function
//! name after subtracting that run's load bias and looking it up in the
//! matching build's symbol table. This module parses `nm`-style symbol lines,
//! resolves addresses against them, and bounds the answer with section ranges.

/// One entry of a symbol table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Symbol {
    /// Address as recorded in the unstripped binary.
    pub addr: u64,
    /// Function or object name.
    pub name: String,
}

/// Parse `0001a2b3 T foo` lines into symbols sorted by (address, name).
///
/// The address is hexadecimal and may carry a `0x` prefix; the one-letter
/// type (`T`, `t`, `U`, ...) is required because a two-token line is a header
/// or a truncated entry, not a symbol. Malformed lines are skipped so one bad
/// line cannot drop the rest of the table.
pub fn parse_symbols(text: &str) -> Vec<Symbol> {
    let mut symbols = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Some((addr, rest)) = line.split_once(char::is_whitespace) else {
            continue;
        };
        let addr = addr.trim_start_matches("0x").trim_start_matches("0X");
        let Ok(addr) = u64::from_str_radix(addr, 16) else {
            continue;
        };
        let rest = rest.trim_start();
        let Some((kind, name)) = rest.split_once(char::is_whitespace) else {
            continue;
        };
        if kind.trim().is_empty() {
            continue;
        }
        let name = name.trim();
        if name.is_empty() {
            continue;
        }
        symbols.push(Symbol {
            addr,
            name: name.to_string(),
        });
    }
    symbols.sort_by(|left, right| {
        left.addr
            .cmp(&right.addr)
            .then_with(|| left.name.cmp(&right.name))
    });
    symbols
}

/// Name of the symbol containing `addr`, after removing `load_bias`.
///
/// `symbols` must be sorted by address, as [`parse_symbols`] returns them.
/// Symbol tables carry no sizes, so the containing entry is the last one that
/// starts at or below the biased address - the same rule debuggers use for
/// `nm` output. `None` means the address falls before the first symbol (or
/// below the load bias), where no name can be claimed.
pub fn resolve(addr: u64, symbols: &[Symbol], load_bias: u64) -> Option<&str> {
    let relative = addr.checked_sub(load_bias)?;
    let index = symbols.partition_point(|symbol| symbol.addr <= relative);
    if index == 0 {
        return None;
    }
    Some(symbols[index - 1].name.as_str())
}

/// Name of the section containing `addr`.
///
/// Sections are `(start, end, name)` triples with a half-open `[start, end)`
/// range, so a boundary address belongs to the next section rather than the
/// previous one. The first match wins when ranges overlap.
pub fn section_of(addr: u64, sections: &[(u64, u64, String)]) -> Option<&str> {
    sections
        .iter()
        .find(|(start, end, _)| *start <= addr && addr < *end)
        .map(|(_, _, name)| name.as_str())
}

/// One capture address resolved against one build's symbol table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    /// Address exactly as recorded in the capture.
    pub address: u64,
    /// Function name when the symbol table covers the address.
    pub name: Option<String>,
    /// Section containing the file-relative address, when known.
    pub section: Option<String>,
}

/// Parse the hex addresses of a capture listing, one per line.
///
/// A leading `0x`/`0X` is optional and surrounding whitespace is ignored.
/// Lines that are not a single hex number (headers, blanks, frame text) are
/// skipped so a mixed tombstone or profiler dump can be pasted as-is.
pub fn parse_addresses(text: &str) -> Vec<u64> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            let digits = line
                .strip_prefix("0x")
                .or_else(|| line.strip_prefix("0X"))
                .unwrap_or(line);
            if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_hexdigit()) {
                return None;
            }
            u64::from_str_radix(digits, 16).ok()
        })
        .collect()
}

/// Map capture addresses to the matching build's function names.
///
/// Every address keeps its original value in the result; `load_bias` is the
/// library's mapping base for this run, so the same capture addresses resolve
/// against a different build as long as the caller passes that build's symbol
/// table and bias. `sections` are `(start, end, name)` file-relative ranges.
pub fn symbolize(
    addresses: &[u64],
    symbols_text: &str,
    sections: &[(u64, u64, String)],
    load_bias: u64,
) -> Vec<Resolved> {
    let symbols = parse_symbols(symbols_text);
    addresses
        .iter()
        .map(|&address| {
            let relative = address.checked_sub(load_bias);
            Resolved {
                address,
                name: resolve(address, &symbols, load_bias).map(str::to_string),
                section: relative
                    .and_then(|relative| section_of(relative, sections))
                    .map(str::to_string),
            }
        })
        .collect()
}

/// One-line resolution count, e.g. `2 of 3 address(es) resolved`.
pub fn resolution_summary(resolved: &[Resolved]) -> String {
    let named = resolved.iter().filter(|row| row.name.is_some()).count();
    format!("{named} of {} address(es) resolved", resolved.len())
}

/// One-line overview, e.g. `3 symbol(s) from 0x5 to 0x1a2b3`.
pub fn summary(symbols: &[Symbol]) -> String {
    match (symbols.first(), symbols.last()) {
        (Some(first), Some(last)) => format!(
            "{} symbol(s) from 0x{:x} to 0x{:x}",
            symbols.len(),
            first.addr,
            last.addr
        ),
        _ => "0 symbol(s)".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn symbols() -> Vec<Symbol> {
        parse_symbols("0001a2b3 T main\n00000010 t helper\njunk\n00000005 U undef\n")
    }

    #[test]
    fn parse_sorts_and_skips_junk() {
        // Unsorted input: output is ordered by address, the junk line is gone.
        let parsed = symbols();
        assert_eq!(
            parsed,
            vec![
                Symbol {
                    addr: 0x5,
                    name: "undef".to_string()
                },
                Symbol {
                    addr: 0x10,
                    name: "helper".to_string()
                },
                Symbol {
                    addr: 0x1a2b3,
                    name: "main".to_string()
                },
            ]
        );
    }

    #[test]
    fn parse_hex_prefix_and_bad_address() {
        let parsed = parse_symbols("0x20 T prefixed\nzzz T bad\n");
        assert_eq!(
            parsed,
            vec![Symbol {
                addr: 0x20,
                name: "prefixed".to_string()
            }]
        );
    }

    #[test]
    fn resolve_subtracts_bias() {
        let parsed = symbols();
        // 0x1000 is where the library was mapped; helper lives at 0x10.
        assert_eq!(resolve(0x1010, &parsed, 0x1000), Some("helper"));
        assert_eq!(resolve(0x1005, &parsed, 0x1000), Some("undef"));
        assert_eq!(resolve(0x1004, &parsed, 0x1000), None);
        // Below the load bias there is no relative address at all.
        assert_eq!(resolve(0x0ff0, &parsed, 0x1000), None);
        // Past the last symbol the nearest preceding name still wins.
        assert_eq!(resolve(0x2000 + 0x1a2b3, &parsed, 0x2000), Some("main"));
    }

    #[test]
    fn section_half_open() {
        let sections = vec![
            (0x1000, 0x2000, ".text".to_string()),
            (0x2000, 0x3000, ".data".to_string()),
        ];
        assert_eq!(section_of(0x1000, &sections), Some(".text"));
        assert_eq!(section_of(0x1fff, &sections), Some(".text"));
        // The end is exclusive, so the boundary belongs to the next section.
        assert_eq!(section_of(0x2000, &sections), Some(".data"));
        assert_eq!(section_of(0x3000, &sections), None);
    }

    #[test]
    fn summary_range() {
        assert_eq!(summary(&symbols()), "3 symbol(s) from 0x5 to 0x1a2b3");
        assert_eq!(summary(&[]), "0 symbol(s)");
    }

    #[test]
    fn empty() {
        assert!(parse_symbols("").is_empty());
        assert_eq!(resolve(0x10, &[], 0), None);
        assert_eq!(section_of(0x10, &[]), None);
        assert_eq!(summary(&[]), "0 symbol(s)");
    }

    #[test]
    fn parse_addresses_reads_a_capture_listing() {
        let text = "\
#00 pc 0001a2b3 /system/lib64/libc.so
0x1010
  20
not an address
0x
";
        assert_eq!(parse_addresses(text), vec![0x1010, 0x20]);
        assert!(parse_addresses("").is_empty());
    }

    #[test]
    fn symbolize_maps_a_capture_to_the_matching_build() {
        let nm = "\
00000010 t helper
0001a2b3 T main
";
        let sections = vec![(0x0, 0x1000, ".text".to_string())];
        // The library was mapped at 0x1000 in this run.
        let rows = symbolize(&[0x1010, 0x1005, 0x1b2b3, 0xff0], nm, &sections, 0x1000);
        assert_eq!(rows[0].name.as_deref(), Some("helper"));
        assert_eq!(rows[0].section.as_deref(), Some(".text"));
        // 0x1005 - 0x1000 = 0x5 is before the first symbol.
        assert_eq!(rows[1].name, None);
        // Past the last symbol the nearest preceding name still wins, but the
        // section lookup is honest about the address being outside it.
        assert_eq!(rows[2].name.as_deref(), Some("main"));
        assert_eq!(rows[2].section, None);
        // Below the load bias there is no file-relative address at all.
        assert_eq!(rows[3].name, None);
        assert_eq!(rows[3].section, None);
        // The capture address itself is never rewritten.
        assert_eq!(rows[0].address, 0x1010);
    }

    #[test]
    fn resolution_summary_counts_named_addresses() {
        let nm = "00000010 t helper\n";
        let rows = symbolize(&[0x10, 0x20], nm, &[], 0);
        assert_eq!(resolution_summary(&rows), "2 of 2 address(es) resolved");
        let rows = symbolize(&[0x8, 0x10], nm, &[], 0);
        assert_eq!(resolution_summary(&rows), "1 of 2 address(es) resolved");
        assert_eq!(resolution_summary(&[]), "0 of 0 address(es) resolved");
    }
}

/// Build ID from `readelf -n` note text (`Build ID: 0123abcd...`).
pub fn build_id(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let rest = line.trim().strip_prefix("Build ID:")?;
        let id = rest.trim();
        if id.is_empty() {
            None
        } else {
            Some(id.to_ascii_lowercase())
        }
    })
}

/// Whether a library and its release symbol file share a build ID.
///
/// The symbol file belongs to the library only when both dumps name the same
/// non-empty build ID; an unrelated or missing ID never matches.
pub fn same_build(library: &str, symbols: &str) -> bool {
    match (build_id(library), build_id(symbols)) {
        (Some(left), Some(right)) => left == right,
        _ => false,
    }
}

#[cfg(test)]
mod buildid_tests {
    use super::*;

    const LIB: &str = "  GNU note: ...
    Build ID: A1B2C3D4E5F6
";
    const SYMBOLS: &str = "    Build ID: a1b2c3d4e5f6
";

    #[test]
    fn build_id_is_read_and_normalized() {
        assert_eq!(build_id(LIB).as_deref(), Some("a1b2c3d4e5f6"));
        assert_eq!(build_id("no notes"), None);
    }

    #[test]
    fn same_build_requires_both_ids() {
        assert!(same_build(LIB, SYMBOLS));
        assert!(!same_build(
            LIB,
            "    Build ID: 9999
"
        ));
        assert!(!same_build(LIB, ""));
    }
}
