//! Packaged asset compression for the APK Analyzer: was an asset stored or
//! deflated inside the APK, and does that agree with `noCompress`?
//!
//! An APK is a ZIP, so every asset entry is either stored (copied as-is) or
//! deflated (compressed). The build's `aaptOptions { noCompress ... }` list
//! names extensions that must stay stored, since some loaders memory-map or
//! seek in the file and cannot read a deflated stream. The listing form parsed
//! here is the same `path method` table the Analyzer shows, one entry per line,
//! so the checks can run without opening the archive itself.

/// One packaged asset and how the APK holds it: `stored` or `deflated`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    pub path: String,
    pub method: String,
}

/// Parse `assets/data.json deflated` lines into assets sorted by path.
///
/// Only the two real ZIP methods are accepted, so headers or comment lines in
/// a pasted listing are skipped instead of becoming fake assets. Sorting makes
/// the output independent of the order the archive happened to list entries.
pub fn parse(text: &str) -> Vec<Asset> {
    let mut assets: Vec<Asset> = Vec::new();
    for line in text.lines() {
        let mut fields = line.split_whitespace();
        let (Some(path), Some(method)) = (fields.next(), fields.next()) else {
            continue;
        };
        let method = method.to_ascii_lowercase();
        if method != "stored" && method != "deflated" {
            continue;
        }
        assets.push(Asset {
            path: path.to_string(),
            method,
        });
    }
    assets.sort_by(|a, b| a.path.cmp(&b.path));
    assets
}

/// Compression method of the asset called `path`.
///
/// An exact path wins, and only then a suffix match is tried, so
/// `res/raw/keep.png` selects that entry rather than a shorter tail such as
/// `keep.png` that happens to live elsewhere. Suffix matching is what lets a
/// user select `data.json` and still find `assets/data.json`.
pub fn method_of<'a>(assets: &'a [Asset], path: &str) -> Option<&'a str> {
    if let Some(asset) = assets.iter().find(|asset| asset.path == path) {
        return Some(asset.method.as_str());
    }
    assets
        .iter()
        .find(|asset| asset.path.ends_with(path))
        .map(|asset| asset.method.as_str())
}

/// Whether the selected asset is stored: `None` when it is not in the listing.
pub fn is_stored(assets: &[Asset], path: &str) -> Option<bool> {
    method_of(assets, path).map(|method| method.eq_ignore_ascii_case("stored"))
}

/// One-line count such as `3 asset(s): 2 deflated, 1 stored`.
///
/// Zero categories are omitted, matching the Analyzer's other headers; an
/// empty listing is just `0 asset(s)`.
pub fn summary(assets: &[Asset]) -> String {
    let header = format!("{} asset(s)", assets.len());
    let deflated = assets
        .iter()
        .filter(|asset| asset.method.eq_ignore_ascii_case("deflated"))
        .count();
    let stored = assets
        .iter()
        .filter(|asset| asset.method.eq_ignore_ascii_case("stored"))
        .count();
    let mut parts: Vec<String> = Vec::new();
    if deflated > 0 {
        parts.push(format!("{deflated} deflated"));
    }
    if stored > 0 {
        parts.push(format!("{stored} stored"));
    }
    if parts.is_empty() {
        header
    } else {
        format!("{header}: {}", parts.join(", "))
    }
}

/// Extensions named by `noCompress "json", "txt"` lines, sorted and deduped.
///
/// Every `noCompress` line is read, so both the one-line list and a block with
/// one extension per line work. A leading dot and case are dropped because the
/// extension is compared against file names later.
pub fn parse_no_compress(text: &str) -> Vec<String> {
    let mut extensions: Vec<String> = Vec::new();
    for line in text.lines() {
        let Some(rest) = line.split_once("noCompress").map(|(_, rest)| rest) else {
            continue;
        };
        // Quoted values only: the rest of the line may hold commas or `+=`.
        for quoted in rest.split('"').skip(1).step_by(2) {
            let extension = quoted
                .trim()
                .trim_start_matches('.')
                .to_ascii_lowercase();
            if !extension.is_empty() && !extensions.contains(&extension) {
                extensions.push(extension);
            }
        }
    }
    extensions.sort();
    extensions
}

/// Assets that `noCompress` says must be stored but were deflated anyway,
/// sorted by path.
///
/// This is the actionable disagreement: the build asked aapt to leave these
/// extensions uncompressed, yet the packaged entry is deflated.
pub fn mismatch(assets: &[Asset], no_compress: &[String]) -> Vec<String> {
    let mut paths: Vec<String> = assets
        .iter()
        .filter(|asset| asset.method.eq_ignore_ascii_case("deflated"))
        .filter(|asset| {
            let extension = extension_of(&asset.path);
            no_compress
                .iter()
                .any(|listed| listed.eq_ignore_ascii_case(&extension))
        })
        .map(|asset| asset.path.clone())
        .collect();
    paths.sort();
    paths.dedup();
    paths
}

/// Lowercase extension of `path`, or an empty string when it has none.
///
/// Only the file name is considered, so a dotted directory such as
/// `assets.v1/README` does not look like it ends in `v1/README`.
fn extension_of(path: &str) -> String {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    match name.rsplit_once('.') {
        Some((_, extension)) => extension.to_ascii_lowercase(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listing() -> Vec<Asset> {
        parse("res/raw/keep.txt stored\nassets/data.json deflated")
    }

    #[test]
    fn parses_two_entries_sorted_by_path() {
        let assets = listing();
        assert_eq!(assets.len(), 2);
        assert_eq!(assets[0].path, "assets/data.json");
        assert_eq!(assets[0].method, "deflated");
        assert_eq!(assets[1].path, "res/raw/keep.txt");
        assert_eq!(assets[1].method, "stored");
    }

    #[test]
    fn method_matches_exact_then_suffix() {
        let assets = parse("assets/data.json deflated\nraw/data.json stored");
        // Exact beats the suffix match that the first entry would also give.
        assert_eq!(method_of(&assets, "raw/data.json"), Some("stored"));
        assert_eq!(method_of(&assets, "assets/data.json"), Some("deflated"));
        // A bare file name falls back to the suffix match, first sorted path.
        assert_eq!(method_of(&assets, "data.json"), Some("deflated"));
        assert_eq!(method_of(&assets, "missing.json"), None);
    }

    #[test]
    fn is_stored_reports_true_false_and_unknown() {
        let assets = listing();
        assert_eq!(is_stored(&assets, "keep.txt"), Some(true));
        assert_eq!(is_stored(&assets, "data.json"), Some(false));
        assert_eq!(is_stored(&assets, "missing.txt"), None);
    }

    #[test]
    fn parses_no_compress_extensions_sorted() {
        let text = "aaptOptions {\n  noCompress \"txt\", \"json\"\n  noCompress \".mp3\"\n}";
        assert_eq!(parse_no_compress(text), vec!["json", "mp3", "txt"]);
        assert!(parse_no_compress("").is_empty());
    }

    #[test]
    fn mismatch_lists_deflated_no_compress_assets() {
        let assets = parse(
            "assets/data.json deflated\nassets/blob.bin deflated\nres/raw/keep.txt stored",
        );
        let no_compress = vec!["json".to_string(), "bin".to_string(), "txt".to_string()];
        assert_eq!(
            mismatch(&assets, &no_compress),
            vec!["assets/blob.bin", "assets/data.json"]
        );
    }

    #[test]
    fn no_mismatch_when_assets_are_stored_or_not_listed() {
        let assets = parse("assets/data.json stored\nassets/blob.bin deflated");
        let no_compress = vec!["json".to_string()];
        assert!(mismatch(&assets, &no_compress).is_empty());
    }

    #[test]
    fn summary_counts_methods() {
        let assets = parse("b.png deflated\na.png deflated\nc.txt stored");
        assert_eq!(summary(&assets), "3 asset(s): 2 deflated, 1 stored");
        let stored_only = parse("c.txt stored");
        assert_eq!(summary(&stored_only), "1 asset(s): 1 stored");
    }

    #[test]
    fn empty_inputs_give_empty_results() {
        assert!(parse("").is_empty());
        assert_eq!(method_of(&[], "a.png"), None);
        assert_eq!(is_stored(&[], "a.png"), None);
        assert_eq!(summary(&[]), "0 asset(s)");
        assert!(parse_no_compress("").is_empty());
        assert!(mismatch(&[], &[]).is_empty());
    }
}
