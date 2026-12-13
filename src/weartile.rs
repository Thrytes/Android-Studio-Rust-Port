//! Wear tile preview: the canonical tile sizes, a scaled ASCII rendering and
//! the resource-version checks behind the preview pane.
//!
//! A Wear tile is authored for a small catalog of screen sizes, and a preview
//! only needs three things from them: the size list, a cheap visual frame and a
//! way to notice that the resource was compiled against a schema version the
//! editor does not support. The ASCII frame is deliberately coarse - it is for
//! logs and tests, not for pixels.
//!
//! Everything is std only and free of crate references, so the file can be
//! compiled and tested on its own as a crate root.

/// Approximate number of pixels one preview cell stands for.
const CELL_PX: u32 = 40;

/// Newest tile schema version this preview understands.
const MAX_VERSION: u32 = 5;

/// One supported Wear tile size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Size {
    pub name: String,
    pub width: u32,
    pub height: u32,
}

/// Supported tile sizes, sorted by name.
///
/// The three names and dimensions are the ones the Wear tile editor offers:
/// round-ish small, wide medium and square large.
pub fn sizes() -> Vec<Size> {
    let mut sizes = vec![
        Size {
            name: "small".to_string(),
            width: 170,
            height: 170,
        },
        Size {
            name: "medium".to_string(),
            width: 360,
            height: 180,
        },
        Size {
            name: "large".to_string(),
            width: 360,
            height: 360,
        },
    ];
    // The catalog is consumed in name order by lists and summaries; sorting
    // here means callers never have to.
    sizes.sort_by(|a, b| a.name.cmp(&b.name));
    sizes
}

/// Render `size` as an ASCII frame, one cell per approximate 40 px.
///
/// The first line is a header naming the size, followed by a bordered box whose
/// interior is all spaces. Both axes round up, so the last partial cell still
/// represents its pixels, and a zero dimension still draws one cell instead of
/// a degenerate frame.
pub fn render_grid(size: &Size) -> Vec<String> {
    let columns = size.width.div_ceil(CELL_PX).max(1) as usize;
    let rows = size.height.div_ceil(CELL_PX).max(1) as usize;

    let mut grid = Vec::with_capacity(rows + 3);
    // The header makes a pasted preview self-describing.
    grid.push(format!("{} {}x{}", size.name, size.width, size.height));

    let border = format!("+{}+", "-".repeat(columns));
    grid.push(border.clone());
    let empty = format!("|{}|", " ".repeat(columns));
    for _ in 0..rows {
        grid.push(empty.clone());
    }
    grid.push(border);
    grid
}

/// Schema version declared by a tile resource, if any.
///
/// Tile metadata spells it `tileVersion = 3`, while the resource XML uses
/// `version="3"`; both mean the same thing to the preview.
pub fn resource_version(text: &str) -> Option<u32> {
    number_after(text, "tileVersion").or_else(|| number_after(text, "version"))
}

/// First unsigned integer assigned to `key` as `key = 3` or `key="3"`.
///
/// A deliberately small scanner, not an XML parser: it walks every occurrence
/// of `key` so a longer attribute such as `versionCode` is skipped rather than
/// mistaken for `version`.
fn number_after(text: &str, key: &str) -> Option<u32> {
    let mut search = 0;
    while let Some(relative) = text[search..].find(key) {
        let after = search + relative + key.len();
        let rest = text[after..].trim_start();
        if let Some(rest) = rest.strip_prefix('=') {
            let rest = rest
                .trim_start()
                .trim_start_matches(|c| c == '"' || c == '\'');
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(value) = digits.parse() {
                return Some(value);
            }
        }
        search = after;
    }
    None
}

/// Whether `declared` is absent from the versions the editor supports.
pub fn mismatch(declared: u32, supported: &[u32]) -> bool {
    !supported.contains(&declared)
}

/// Check that `size` can be previewed at schema `version`.
///
/// The error names the offending value so the preview can show it verbatim.
pub fn validate(size: &Size, version: u32) -> Result<(), String> {
    if !(1..=MAX_VERSION).contains(&version) {
        return Err(format!(
            "unsupported tile version {version}; expected 1..={MAX_VERSION}"
        ));
    }
    if size.width == 0 || size.height == 0 {
        return Err(format!(
            "size `{}` has zero dimensions ({}x{})",
            size.name, size.width, size.height
        ));
    }
    Ok(())
}

/// One-line description of a size list, for logs and tooltips.
///
/// Example: `3 size(s): large 360x360, medium 360x180, small 170x170`.
pub fn summary(sizes: &[Size]) -> String {
    let listed: Vec<String> = sizes
        .iter()
        .map(|size| format!("{} {}x{}", size.name, size.width, size.height))
        .collect();
    format!("{} size(s): {}", sizes.len(), listed.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(name: &str) -> Option<Size> {
        sizes().into_iter().find(|size| size.name == name)
    }

    #[test]
    fn sizes_are_sorted_and_include_the_catalog() {
        let all = sizes();
        let names: Vec<&str> = all.iter().map(|size| size.name.as_str()).collect();
        let mut sorted = names.clone();
        sorted.sort_unstable();
        assert_eq!(names, sorted);

        for (name, width, height) in [
            ("small", 170, 170),
            ("medium", 360, 180),
            ("large", 360, 360),
        ] {
            let size = named(name).unwrap_or_else(|| panic!("missing {name}"));
            assert_eq!((size.width, size.height), (width, height));
        }
    }

    #[test]
    fn render_grid_has_header_and_frame() {
        let small = named("small").unwrap();
        let grid = render_grid(&small);

        assert!(grid[0].contains("small"), "header: {}", grid[0]);
        assert!(grid[0].contains("170x170"));

        // 170 px rounds up to five cells, plus header and two borders.
        let rows = small.height.div_ceil(CELL_PX) as usize;
        assert_eq!(grid.len(), rows + 3);

        let border = &grid[1];
        assert!(border.starts_with('+') && border.ends_with('+'));
        assert_eq!(border, grid.last().unwrap());
        for row in &grid[2..grid.len() - 1] {
            assert!(row.starts_with('|') && row.ends_with('|'), "row: {row}");
            // Every interior row matches the border width and stays empty.
            assert_eq!(row.len(), border.len());
            assert!(row[1..row.len() - 1].chars().all(|c| c == ' '));
        }

        // Every supported size renders a non-empty frame.
        for size in sizes() {
            assert!(!render_grid(&size).is_empty());
        }
    }

    #[test]
    fn resource_version_reads_both_spellings() {
        assert_eq!(resource_version("tileVersion = 3"), Some(3));
        assert_eq!(resource_version("version=\"3\""), Some(3));
        assert_eq!(resource_version("version='4'"), Some(4));
        // Surrounding XML is fine as long as the attribute is intact.
        assert_eq!(resource_version("<tile version=\"2\" />"), Some(2));
    }

    #[test]
    fn resource_version_none_without_a_number() {
        assert_eq!(resource_version(""), None);
        assert_eq!(resource_version("version=\"abc\""), None);
        // A different attribute that merely starts with the key is not it.
        assert_eq!(resource_version("versionCode=\"7\""), None);
        assert_eq!(resource_version("no version here"), None);
    }

    #[test]
    fn mismatch_flags_unsupported_versions() {
        assert!(mismatch(6, &[1, 2, 3, 4, 5]));
        assert!(mismatch(3, &[]));
        assert!(!mismatch(3, &[1, 2, 3, 4, 5]));
    }

    #[test]
    fn validate_accepts_known_version_and_nonzero_size() {
        let size = named("medium").unwrap();
        assert_eq!(validate(&size, 1), Ok(()));
        assert_eq!(validate(&size, 5), Ok(()));
    }

    #[test]
    fn validate_rejects_bad_version() {
        let size = named("medium").unwrap();
        for version in [0, 6] {
            let err = validate(&size, version).unwrap_err();
            assert!(err.contains("version"), "{err}");
        }
    }

    #[test]
    fn validate_rejects_zero_size() {
        let flat = Size {
            name: "flat".to_string(),
            width: 0,
            height: 180,
        };
        let err = validate(&flat, 3).unwrap_err();
        assert!(err.contains("flat"), "{err}");
        assert!(err.contains("zero"), "{err}");

        let thin = Size {
            name: "thin".to_string(),
            width: 360,
            height: 0,
        };
        assert!(validate(&thin, 3).is_err());
    }

    #[test]
    fn summary_lists_sizes_in_input_order() {
        assert_eq!(
            summary(&sizes()),
            "3 size(s): large 360x360, medium 360x180, small 170x170"
        );
        let one = vec![Size {
            name: "tiny".to_string(),
            width: 100,
            height: 100,
        }];
        assert_eq!(summary(&one), "1 size(s): tiny 100x100");
    }

    #[test]
    fn empty_inputs() {
        assert_eq!(summary(&[]), "0 size(s): ");
        assert_eq!(resource_version(""), None);
        assert!(!mismatch(1, &[1]));
    }
}
