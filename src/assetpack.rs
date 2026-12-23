//! Play Asset Delivery pack modeling: associate asset packs with an application
//! bundle and identify how each one is delivered.
//!
//! An asset pack ships next to the app bundle. `install-time` packs are part of
//! the initial install, `fast-follow` packs download right after it and
//! `on-demand` packs wait until the app asks for them. Two textual forms are
//! understood: the compact `:name mode assets` listing and the Gradle
//! `assetPacks { create("name") { ... } }` DSL. Everything is std only so the
//! model can be tested without Gradle or a device.

/// One asset pack: its name, delivery mode and the assets it carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetPack {
    pub name: String,
    pub delivery: String,
    pub assets: Vec<String>,
}

/// Known delivery modes, strongest first. The order is also the order used by
/// `mode_rank` and by the per-mode counts in `summary`.
const MODES: [&str; 3] = ["install-time", "fast-follow", "on-demand"];

/// Rank returned for a mode that is not one of `MODES`.
const UNKNOWN_RANK: u8 = 9;

/// Parse asset packs from either textual form.
///
/// Both forms may appear in the same text, so packs are merged by name:
/// the first delivery mode wins and the asset lists are combined. The result
/// is sorted by name to keep tool output and DSL output comparable.
pub fn parse(text: &str) -> Vec<AssetPack> {
    let mut packs: Vec<AssetPack> = Vec::new();
    for line in text.lines() {
        if let Some(pack) = parse_colon_line(line) {
            merge(&mut packs, pack);
        }
    }
    parse_block_form(text, &mut packs);
    packs.sort_by(|a, b| a.name.cmp(&b.name));
    packs
}

/// Delivery mode of the pack called `name`, if the text describes it.
pub fn delivery_of(text: &str, name: &str) -> Option<String> {
    parse(text)
        .into_iter()
        .find(|pack| pack.name == name)
        .map(|pack| pack.delivery)
        .filter(|delivery| !delivery.is_empty())
}

/// Check that a pack uses a known delivery mode and actually carries assets.
pub fn validate(pack: &AssetPack) -> Result<(), String> {
    if mode_rank(&pack.delivery) == UNKNOWN_RANK {
        return Err(format!(
            "unknown delivery mode for pack {}: {}",
            pack.name, pack.delivery
        ));
    }
    if pack.assets.is_empty() {
        return Err(format!("pack {} has no assets", pack.name));
    }
    Ok(())
}

/// Validation errors for every pack, empty when the whole set is usable.
pub fn validate_all(packs: &[AssetPack]) -> Vec<String> {
    packs
        .iter()
        .filter_map(|pack| validate(pack).err())
        .collect()
}

/// Numeric rank of a delivery mode: install-time 0, fast-follow 1,
/// on-demand 2 and anything else 9.
pub fn mode_rank(mode: &str) -> u8 {
    MODES
        .iter()
        .position(|known| known.eq_ignore_ascii_case(mode.trim()))
        .map(|index| index as u8)
        .unwrap_or(UNKNOWN_RANK)
}

/// One-line pack summary such as `2 pack(s): 1 install-time, 1 on-demand`.
///
/// Modes with a zero count are omitted; modes outside `MODES` are reported
/// together as `unknown`.
pub fn summary(packs: &[AssetPack]) -> String {
    if packs.is_empty() {
        return "0 pack(s)".to_string();
    }
    let mut parts: Vec<String> = Vec::new();
    for mode in MODES {
        let count = packs
            .iter()
            .filter(|pack| pack.delivery.eq_ignore_ascii_case(mode))
            .count();
        if count > 0 {
            parts.push(format!("{count} {mode}"));
        }
    }
    let unknown = packs
        .iter()
        .filter(|pack| mode_rank(&pack.delivery) == UNKNOWN_RANK)
        .count();
    if unknown > 0 {
        parts.push(format!("{unknown} unknown"));
    }
    format!("{} pack(s): {}", packs.len(), parts.join(", "))
}

/// Note for the Gradle build: the bundle task plus the packs it will include.
pub fn gradle_note(packs: &[AssetPack]) -> String {
    let names: Vec<&str> = packs.iter().map(|pack| pack.name.as_str()).collect();
    let listed = if names.is_empty() {
        "none".to_string()
    } else {
        names.join(", ")
    };
    // bundleRelease builds the app bundle, and every pack listed here is
    // attached to it, so both belong in one note.
    format!("./gradlew bundleRelease\nasset packs: {listed}")
}

/// Parse one `:name mode a.png, b.png` line.
fn parse_colon_line(line: &str) -> Option<AssetPack> {
    let rest = line.trim().strip_prefix(':')?;
    let (name, rest) = split_token(rest);
    if name.is_empty() {
        return None;
    }
    let (delivery, rest) = split_token(rest);
    Some(AssetPack {
        name: name.to_string(),
        delivery: delivery.to_string(),
        assets: split_assets(rest),
    })
}

/// Split off the first whitespace-delimited token.
fn split_token(text: &str) -> (&str, &str) {
    let text = text.trim_start();
    match text.find(char::is_whitespace) {
        Some(index) => (&text[..index], &text[index..]),
        None => (text, ""),
    }
}

/// Comma-separated asset list, ignoring empty entries.
fn split_assets(text: &str) -> Vec<String> {
    text.split(',')
        .map(str::trim)
        .filter(|asset| !asset.is_empty())
        .map(str::to_string)
        .collect()
}

/// Read every `create("name") { ... }` block in the text.
fn parse_block_form(text: &str, packs: &mut Vec<AssetPack>) {
    let mut rest = text;
    while let Some(index) = rest.find("create") {
        let tail = &rest[index + "create".len()..];
        // Advance even when this `create` is not a pack declaration so the
        // loop always makes progress.
        rest = tail;
        let Some(after_paren) = tail.trim_start().strip_prefix('(') else {
            continue;
        };
        let Some(after_quote) = after_paren.trim_start().strip_prefix('"') else {
            continue;
        };
        let Some((name, after_name)) = after_quote.split_once('"') else {
            break;
        };
        let Some(brace) = after_name.find('{') else {
            continue;
        };
        let (body, after_block) = take_block(&after_name[brace + 1..]);
        rest = after_block;
        if name.is_empty() {
            continue;
        }
        let delivery = field_value(body, "deliveryType").unwrap_or_default();
        let assets = field_array(body, "assets");
        merge(
            packs,
            AssetPack {
                name: name.to_string(),
                delivery,
                assets,
            },
        );
    }
}

/// Body of a `{ ... }` block and the text after its closing brace.
///
/// An unterminated block takes the rest of the text so a truncated listing is
/// still modeled instead of being dropped.
fn take_block(text: &str) -> (&str, &str) {
    let mut depth = 1usize;
    for (index, c) in text.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return (&text[..index], &text[index + 1..]);
                }
            }
            _ => {}
        }
    }
    (text, "")
}

/// First quoted value assigned to `key` (`key = "value"`).
fn field_value(body: &str, key: &str) -> Option<String> {
    let rest = body.split_once(key)?.1;
    let rest = rest.trim_start().strip_prefix('=')?.trim_start();
    quoted_strings(rest).into_iter().next()
}

/// Quoted entries of the array assigned to `key` (`key = ["a", "b"]`).
fn field_array(body: &str, key: &str) -> Vec<String> {
    let Some(rest) = body.split_once(key).map(|(_, rest)| rest) else {
        return Vec::new();
    };
    let rest = rest.trim_start();
    let rest = rest.strip_prefix('=').unwrap_or(rest).trim_start();
    let rest = rest.strip_prefix('[').unwrap_or(rest);
    let end = rest.find(']').unwrap_or(rest.len());
    quoted_strings(&rest[..end])
}

/// Every double-quoted string in `text`, with simple backslash escapes.
fn quoted_strings(text: &str) -> Vec<String> {
    let mut values = Vec::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '"' {
            continue;
        }
        let mut value = String::new();
        // while-let, not for: the escape case needs to pull the next char too.
        while let Some(c) = chars.next() {
            match c {
                '"' => break,
                '\\' => {
                    if let Some(escaped) = chars.next() {
                        value.push(escaped);
                    }
                }
                other => value.push(other),
            }
        }
        values.push(value);
    }
    values
}

/// Add a pack, merging it into an existing entry with the same name.
fn merge(packs: &mut Vec<AssetPack>, pack: AssetPack) {
    if let Some(existing) = packs.iter_mut().find(|known| known.name == pack.name) {
        // The same pack can be listed once by a tool and again in the DSL.
        // Keep the first delivery mode but take every distinct asset.
        if existing.delivery.is_empty() {
            existing.delivery = pack.delivery;
        }
        for asset in pack.assets {
            if !existing.assets.contains(&asset) {
                existing.assets.push(asset);
            }
        }
        return;
    }
    packs.push(pack);
}

#[cfg(test)]
mod tests {
    use super::*;

    const COLON: &str = ":sample on-demand a.png, b.png\n:install install-time base.png";

    const BLOCK: &str = r#"assetPacks {
  create("sample") {
    deliveryType = "fast-follow";
    assets = ["a.png", "b.png"]
  }
}"#;

    fn pack(name: &str, delivery: &str, assets: &[&str]) -> AssetPack {
        AssetPack {
            name: name.to_string(),
            delivery: delivery.to_string(),
            assets: assets.iter().map(|asset| asset.to_string()).collect(),
        }
    }

    #[test]
    fn parses_colon_form() {
        let packs = parse(COLON);
        assert_eq!(packs.len(), 2);
        assert_eq!(packs[0], pack("install", "install-time", &["base.png"]));
        assert_eq!(packs[1], pack("sample", "on-demand", &["a.png", "b.png"]));
    }

    #[test]
    fn parses_block_form() {
        let packs = parse(BLOCK);
        assert_eq!(
            packs,
            vec![pack("sample", "fast-follow", &["a.png", "b.png"])]
        );
    }

    #[test]
    fn dedupes_by_name_and_sorts() {
        let text = format!(
            ":zeta install-time z.png\n:sample on-demand c.png\n:alpha fast-follow a.png\n{BLOCK}"
        );
        let packs = parse(&text);
        let names: Vec<&str> = packs.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["alpha", "sample", "zeta"]);
        // The colon line came first, so its mode wins, but the block assets
        // are still merged in without duplicates.
        assert_eq!(packs[1].delivery, "on-demand");
        assert_eq!(packs[1].assets, vec!["c.png", "a.png", "b.png"]);
    }

    #[test]
    fn delivery_of_finds_named_pack() {
        assert_eq!(delivery_of(COLON, "sample"), Some("on-demand".to_string()));
        assert_eq!(
            delivery_of(BLOCK, "sample"),
            Some("fast-follow".to_string())
        );
        assert_eq!(delivery_of(COLON, "missing"), None);
    }

    #[test]
    fn validate_accepts_known_mode_and_assets() {
        assert_eq!(validate(&pack("sample", "on-demand", &["a.png"])), Ok(()));
    }

    #[test]
    fn validate_rejects_unknown_mode() {
        let error = validate(&pack("sample", "whenever", &["a.png"])).unwrap_err();
        assert!(error.contains("whenever"));
    }

    #[test]
    fn validate_rejects_empty_assets() {
        let error = validate(&pack("sample", "on-demand", &[])).unwrap_err();
        assert!(error.contains("no assets"));
    }

    #[test]
    fn mode_ranks_are_ordered() {
        assert_eq!(mode_rank("install-time"), 0);
        assert_eq!(mode_rank("fast-follow"), 1);
        assert_eq!(mode_rank("on-demand"), 2);
        assert_eq!(mode_rank("whenever"), 9);
    }

    #[test]
    fn summary_counts_packs_and_modes() {
        let packs = vec![
            pack("install", "install-time", &["a.png"]),
            pack("sample", "on-demand", &["b.png"]),
        ];
        assert_eq!(summary(&packs), "2 pack(s): 1 install-time, 1 on-demand");
    }

    #[test]
    fn gradle_note_names_task_and_packs() {
        let packs = vec![
            pack("install", "install-time", &["a.png"]),
            pack("sample", "on-demand", &["b.png"]),
        ];
        let note = gradle_note(&packs);
        assert!(note.contains("./gradlew bundleRelease"));
        assert!(note.contains("install"));
        assert!(note.contains("sample"));
    }

    #[test]
    fn validate_all_lists_each_bad_pack() {
        let packs = parse(":good install-time a.png\n:bad sideways b.png\n:empty on-demand\n");
        let errors = validate_all(&packs);
        assert_eq!(errors.len(), 2, "{errors:?}");
        assert!(errors.iter().any(|error| error.contains("bad")));
        assert!(errors.iter().any(|error| error.contains("empty")));
        assert!(validate_all(&parse(":good install-time a.png")).is_empty());
    }

    #[test]
    fn empty_input_gives_an_empty_model() {
        assert!(parse("").is_empty());
        assert_eq!(delivery_of("", "sample"), None);
        assert_eq!(summary(&[]), "0 pack(s)");
        assert_eq!(
            gradle_note(&[]),
            "./gradlew bundleRelease\nasset packs: none"
        );
    }
}
