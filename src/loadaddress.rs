//! Matching native shared-library load addresses between a debugger and the
//! running process.
//!
//! When a native frame is symbolised, the base address the debugger reports for
//! an image (lldb `image list`) must agree with the base the process actually
//! mapped (`/proc/<pid>/maps`). If the two disagree, every offset computed from
//! the debugger points at the wrong code.
//!
//! [`parse_debugger`] and [`parse_maps`] read the two listings, [`compare`]
//! checks one library by name, [`offset`] converts an absolute address into a
//! library-relative offset, [`verify`] lists the libraries whose bases differ
//! and [`summary`] renders a short inventory line. Malformed or unrelated
//! lines are skipped instead of causing a panic.

use std::collections::BTreeMap;

/// A loaded shared library: its file name and lowest load address.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Library {
    /// File name without directory, e.g. `libfoo.so`.
    pub name: String,
    /// Base (lowest) address the library was mapped at.
    pub base: u64,
}

/// Parse lldb `image list` output.
///
/// Accepted line shapes are `[ 12] 0x...-0x... libfoo.so` and
/// `0x... /data/app/libfoo.so`. The base is the lower end of the range and the
/// name is the file name of the path. Result is sorted by name.
pub fn parse_debugger(text: &str) -> Vec<Library> {
    let mut libraries = Vec::new();

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }

        // lldb prefixes entries with an image index such as `[ 12]`.
        let rest = match line.strip_prefix('[') {
            Some(after) => match after.find(']') {
                Some(end) => after[end + 1..].trim(),
                None => continue,
            },
            None => line,
        };

        let mut fields = rest.split_whitespace();
        let Some(addresses) = fields.next() else {
            continue;
        };
        // A range `low-high` loads at its lower address; a single address is
        // already the base.
        let Some(base) = addresses.split('-').next().and_then(parse_hex) else {
            continue;
        };
        // In both lldb shapes the path is the last field.
        let Some(path) = fields.next_back() else {
            continue;
        };
        let name = file_name(path);
        if name.is_empty() {
            continue;
        }

        libraries.push(Library {
            name: name.to_string(),
            base,
        });
    }

    libraries.sort_by(|a, b| a.name.cmp(&b.name));
    libraries
}

/// Parse `/proc/<pid>/maps` output.
///
/// Only file-backed mappings (absolute paths) are considered. A library is
/// usually mapped several times (r--p, r-xp, rw-p), so the lowest start address
/// per file wins. Result is sorted by name.
pub fn parse_maps(text: &str) -> Vec<Library> {
    let mut lowest: BTreeMap<String, u64> = BTreeMap::new();

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }

        let mut fields = line.split_whitespace();
        let Some(range) = fields.next() else {
            continue;
        };
        let Some(start) = range.split('-').next().and_then(parse_hex) else {
            continue;
        };
        // perms, offset, dev and inode precede the pathname.
        if (0..4).any(|_| fields.next().is_none()) {
            continue;
        }
        // Rejoin the remainder so paths containing spaces survive.
        let path = fields.collect::<Vec<_>>().join(" ");
        // `[heap]`, `[stack]`, `[vdso]` and anonymous mappings have no path and
        // are not shared libraries.
        if !path.starts_with('/') {
            continue;
        }

        let entry = lowest.entry(path).or_insert(start);
        if start < *entry {
            *entry = start;
        }
    }

    let mut libraries: Vec<Library> = lowest
        .into_iter()
        .map(|(path, base)| Library {
            name: file_name(&path).to_string(),
            base,
        })
        .collect();
    libraries.sort_by(|a, b| a.name.cmp(&b.name));
    libraries
}

/// Compare one library's base between the debugger and the maps.
///
/// Returns `None` when either side does not list the library, otherwise
/// whether the bases agree.
pub fn compare(debugger: &[Library], maps: &[Library], name: &str) -> Option<bool> {
    let debugger_base = debugger.iter().find(|lib| lib.name == name)?.base;
    let maps_base = maps.iter().find(|lib| lib.name == name)?.base;
    Some(debugger_base == maps_base)
}

/// Offset of `address` inside a library loaded at `base`.
///
/// Returns `None` when the address lies below the base, since the subtraction
/// would otherwise wrap around.
pub fn offset(base: u64, address: u64) -> Option<u64> {
    address.checked_sub(base)
}

/// List libraries whose debugger and maps bases differ.
///
/// Libraries missing from either side are left to [`compare`]; this only
/// reports genuine address mismatches, one line per library.
pub fn verify(debugger: &[Library], maps: &[Library]) -> Vec<String> {
    let mut lines = Vec::new();

    for lib in debugger {
        let Some(mapped) = maps.iter().find(|m| m.name == lib.name) else {
            continue;
        };
        if lib.base != mapped.base {
            lines.push(format!(
                "{}: debugger {:#x}, maps {:#x}",
                lib.name, lib.base, mapped.base
            ));
        }
    }

    lines
}

/// One-line inventory such as `2 librar(ies): libbar.so, libfoo.so`.
pub fn summary(libraries: &[Library]) -> String {
    let mut names: Vec<&str> = libraries.iter().map(|lib| lib.name.as_str()).collect();
    names.sort_unstable();

    if names.is_empty() {
        return "0 librar(ies):".to_string();
    }
    format!("{} librar(ies): {}", names.len(), names.join(", "))
}

/// Parse a hexadecimal address with or without a `0x` prefix.
fn parse_hex(token: &str) -> Option<u64> {
    let digits = token
        .strip_prefix("0x")
        .or_else(|| token.strip_prefix("0X"))
        .unwrap_or(token);
    if digits.is_empty() {
        return None;
    }
    u64::from_str_radix(digits, 16).ok()
}

/// Last component of a `/` or `\` separated path.
fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lib(name: &str, base: u64) -> Library {
        Library {
            name: name.to_string(),
            base,
        }
    }

    #[test]
    fn parses_debugger_lines_sorted_by_name() {
        let text = "\
0x0000007f8abd0000 /data/app/libfoo.so
0x0000007f8abc0000 /data/app/libbar.so";

        assert_eq!(
            parse_debugger(text),
            vec![
                lib("libbar.so", 0x7f8abc0000),
                lib("libfoo.so", 0x7f8abd0000)
            ]
        );
    }

    #[test]
    fn parses_bracketed_image_list_range() {
        let text = "[ 12] 0x0000007f8abc0000-0x0000007f8abd0000 libfoo.so";

        assert_eq!(parse_debugger(text), vec![lib("libfoo.so", 0x7f8abc0000)]);
    }

    #[test]
    fn maps_keep_lowest_mapping_per_file() {
        let text = "\
7f8abd0000-7f8abd1000 r-xp 00000000 fd:00 1 /data/app/libfoo.so
7f8abc0000-7f8abc1000 r--p 00000000 fd:00 1 /data/app/libfoo.so
7f8abe0000-7f8abe1000 r-xp 00000000 fd:00 2 /data/app/libbar.so";

        assert_eq!(
            parse_maps(text),
            vec![
                lib("libbar.so", 0x7f8abe0000),
                lib("libfoo.so", 0x7f8abc0000)
            ]
        );
    }

    #[test]
    fn compares_bases_by_name() {
        let debugger = vec![lib("libfoo.so", 0x1000), lib("libbar.so", 0x2000)];
        let maps = vec![lib("libfoo.so", 0x1000), lib("libbar.so", 0x3000)];

        assert_eq!(compare(&debugger, &maps, "libfoo.so"), Some(true));
        assert_eq!(compare(&debugger, &maps, "libbar.so"), Some(false));
        assert_eq!(compare(&debugger, &maps, "libmissing.so"), None);
    }

    #[test]
    fn offsets_inside_and_below_base() {
        assert_eq!(offset(0x1000, 0x1234), Some(0x234));
        assert_eq!(offset(0x1000, 0x1000), Some(0));
        assert_eq!(offset(0x1000, 0x0fff), None);
    }

    #[test]
    fn verify_reports_only_mismatches() {
        let debugger = vec![lib("libfoo.so", 0x7f8abc0000)];
        let maps = vec![lib("libfoo.so", 0x7f8abd0000)];

        assert_eq!(
            verify(&debugger, &maps),
            vec!["libfoo.so: debugger 0x7f8abc0000, maps 0x7f8abd0000".to_string()]
        );
    }

    #[test]
    fn verify_is_empty_when_bases_agree() {
        let debugger = vec![lib("libfoo.so", 0x1000)];
        let maps = vec![lib("libfoo.so", 0x1000)];

        assert!(verify(&debugger, &maps).is_empty());
    }

    #[test]
    fn summarizes_sorted_names() {
        let libraries = vec![lib("libfoo.so", 0x2000), lib("libbar.so", 0x1000)];

        assert_eq!(summary(&libraries), "2 librar(ies): libbar.so, libfoo.so");
    }

    #[test]
    fn empty_inputs_produce_empty_results() {
        assert!(parse_debugger("").is_empty());
        assert!(parse_maps("").is_empty());
        assert!(verify(&[], &[]).is_empty());
        assert_eq!(summary(&[]), "0 librar(ies):");
    }
}
