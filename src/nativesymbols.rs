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
pub fn resolve<'a>(addr: u64, symbols: &'a [Symbol], load_bias: u64) -> Option<&'a str> {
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
pub fn section_of<'a>(addr: u64, sections: &'a [(u64, u64, String)]) -> Option<&'a str> {
    sections
        .iter()
        .find(|(start, end, _)| *start <= addr && addr < *end)
        .map(|(_, _, name)| name.as_str())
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
}
