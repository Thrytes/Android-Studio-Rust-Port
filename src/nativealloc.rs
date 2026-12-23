//! Native allocation profiling: folded allocation stacks in, symbolized
//! stacks and per-library totals out.
//!
//! The capture format is folded like CPU samples, but each frame names a
//! module and a symbol and the trailing number is allocated bytes:
//! `libfoo.so!malloc;libbar.so!new 4096`. Identical stacks are merged so one
//! allocation path is one entry. [`symbolize`] resolves addresses with a
//! symbol table, [`by_library`] attributes bytes to the allocating module, and
//! [`summary`] totals the capture.
//!
//! Everything is std only: this module is also verified standalone as its own
//! crate root.

use std::collections::{BTreeMap, HashMap};

/// One native allocation path with the bytes attributed to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeAlloc {
    /// Frames root-first, each usually `module!symbol`.
    pub stack: Vec<String>,
    /// Bytes allocated by this exact stack.
    pub bytes: u64,
}

/// Parse folded allocation lines, merging identical stacks.
///
/// A line without a numeric byte count or without any frame is skipped: an
/// allocation with no size would only distort the totals. First appearance
/// order is kept so the capture reads like the input.
pub fn parse(text: &str) -> Vec<NativeAlloc> {
    let mut allocs: Vec<NativeAlloc> = Vec::new();
    // Stack -> index in `allocs`, so a duplicate only updates the byte count.
    let mut index: HashMap<Vec<String>, usize> = HashMap::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        // Bytes are the last token; symbol names may contain spaces, so split
        // from the right.
        let Some((stack_text, bytes)) = line.rsplit_once(char::is_whitespace) else {
            continue;
        };
        let Ok(bytes) = bytes.parse::<u64>() else {
            continue;
        };
        let stack: Vec<String> = stack_text
            .split(';')
            .map(str::trim)
            .filter(|frame| !frame.is_empty())
            .map(str::to_string)
            .collect();
        if stack.is_empty() {
            continue;
        }
        match index.get(&stack) {
            Some(&i) => {
                // Bytes come from a sampler and can repeat; saturate instead
                // of panicking on overflow.
                allocs[i].bytes = allocs[i].bytes.saturating_add(bytes);
            }
            None => {
                index.insert(stack.clone(), allocs.len());
                allocs.push(NativeAlloc { stack, bytes });
            }
        }
    }
    allocs
}

/// Resolve one frame through `table`, keeping the module prefix.
fn resolve(frame: &str, table: &HashMap<&str, &str>) -> String {
    if let Some(name) = table.get(frame) {
        return (*name).to_string();
    }
    // Captures mix bare addresses with `module!address`; resolving the suffix
    // keeps the module that says where the frame came from.
    if let Some((module, address)) = frame.split_once('!') {
        if let Some(name) = table.get(address) {
            return format!("{module}!{name}");
        }
    }
    frame.to_string()
}

/// Replace addresses in `alloc.stack` with names from `symbols`.
///
/// `symbols` is `(address, name)` pairs; an address may appear bare or after a
/// `module!` prefix. Unknown frames are kept verbatim so a partially
/// symbolized stack still shows its modules.
pub fn symbolize(alloc: &NativeAlloc, symbols: &[(String, String)]) -> Vec<String> {
    // First entry wins: a later duplicate address must not silently rename a
    // symbol an earlier, more specific table already resolved.
    let mut table: HashMap<&str, &str> = HashMap::new();
    for (address, name) in symbols {
        table.entry(address.as_str()).or_insert(name.as_str());
    }
    alloc
        .stack
        .iter()
        .map(|frame| resolve(frame, &table))
        .collect()
}

/// Module that made the allocation: the nearest `module!symbol` frame at or
/// below the leaf.
///
/// The leaf is where the allocation happened, so scanning from it upward
/// finds the most specific module; attributing every frame in the stack would
/// count one allocation in several libraries. A stack with no module at all
/// is reported as `unknown` rather than inventing one.
fn allocating_library(stack: &[String]) -> String {
    for frame in stack.iter().rev() {
        if let Some((module, _)) = frame.split_once('!') {
            return module.to_string();
        }
    }
    "unknown".to_string()
}

/// Bytes per allocating library, heaviest first, then by name.
pub fn by_library(allocs: &[NativeAlloc]) -> Vec<(String, u64)> {
    let mut totals: BTreeMap<String, u64> = BTreeMap::new();
    for alloc in allocs {
        let slot = totals.entry(allocating_library(&alloc.stack)).or_insert(0);
        *slot = slot.saturating_add(alloc.bytes);
    }
    let mut ranked: Vec<(String, u64)> = totals.into_iter().collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    ranked
}

/// One line totalling the capture: stacks, bytes and libraries.
pub fn summary(allocs: &[NativeAlloc]) -> String {
    let bytes = allocs
        .iter()
        .fold(0u64, |sum, alloc| sum.saturating_add(alloc.bytes));
    format!(
        "{} stack(s), {} byte(s), {} library(ies)",
        allocs.len(),
        bytes,
        by_library(allocs).len()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alloc(stack: &[&str], bytes: u64) -> NativeAlloc {
        NativeAlloc {
            stack: stack.iter().map(|frame| frame.to_string()).collect(),
            bytes,
        }
    }

    #[test]
    fn parses_folded_stacks() {
        let allocs = parse("libfoo.so!malloc;libbar.so!new 4096\nlibc.so!calloc 512\n");
        assert_eq!(
            allocs,
            vec![
                alloc(&["libfoo.so!malloc", "libbar.so!new"], 4096),
                alloc(&["libc.so!calloc"], 512),
            ]
        );
    }

    #[test]
    fn duplicate_stacks_add_bytes() {
        assert_eq!(
            parse("a!x;b!y 10\na!x;b!y 5\n"),
            vec![alloc(&["a!x", "b!y"], 15)]
        );
    }

    #[test]
    fn malformed_lines_are_skipped() {
        let text = "a!x 10\n\nno bytes here\na!x notanumber\n42\n";
        assert_eq!(parse(text), vec![alloc(&["a!x"], 10)]);
    }

    #[test]
    fn empty_input_yields_no_allocs() {
        assert!(parse("").is_empty());
        assert!(parse("\n \n").is_empty());
    }

    #[test]
    fn symbolize_resolves_bare_and_module_qualified_addresses() {
        let allocation = alloc(&["libfoo.so!0x10", "0x20", "libbar.so!known"], 1);
        let symbols = vec![
            ("0x10".to_string(), "malloc".to_string()),
            ("0x20".to_string(), "new".to_string()),
        ];
        assert_eq!(
            symbolize(&allocation, &symbols),
            vec!["libfoo.so!malloc", "new", "libbar.so!known"]
        );
    }

    #[test]
    fn by_library_attributes_bytes_to_the_leaf_module() {
        let allocs = vec![
            alloc(&["libc.so!malloc", "libfoo.so!new"], 100),
            alloc(&["libc.so!malloc", "libbar.so!create"], 50),
            alloc(&["libfoo.so!parse"], 25),
        ];
        assert_eq!(
            by_library(&allocs),
            vec![
                ("libfoo.so".to_string(), 125),
                ("libbar.so".to_string(), 50)
            ]
        );
    }

    #[test]
    fn frames_without_a_module_count_as_unknown() {
        let allocs = vec![alloc(&["0x10", "0x20"], 7)];
        assert_eq!(by_library(&allocs), vec![("unknown".to_string(), 7)]);
    }

    #[test]
    fn summary_totals_stacks_bytes_and_libraries() {
        let allocs = vec![alloc(&["liba.so!x"], 10), alloc(&["libb.so!y"], 5)];
        assert_eq!(summary(&allocs), "2 stack(s), 15 byte(s), 2 library(ies)");
        assert_eq!(summary(&[]), "0 stack(s), 0 byte(s), 0 library(ies)");
    }
}
