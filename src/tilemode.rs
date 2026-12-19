//! Bitmap drawable tiling for the resource and layout preview (catalog RS-533).
//!
//! Android wraps a bitmap in a `<bitmap>` drawable when it has to fill an area
//! larger than the image:
//!
//! ```xml
//! <bitmap xmlns:android="http://schemas.android.com/apk/res/android"
//!     android:src="@drawable/checker"
//!     android:tileMode="repeat" />
//! ```
//!
//! `android:tileMode` selects how the source image covers the target surface:
//!
//! | value | painted copies |
//! |---|---|
//! | `disabled` (default) | one copy at the origin, clipped to the surface |
//! | `clamp` | one surface-sized copy whose edges sample the image border |
//! | `repeat` | a grid of copies starting at the origin |
//! | `mirror` | the same grid, with every odd column flipped horizontally and every odd row flipped vertically |
//!
//! The drawable also carries an `android:src` reference. Other attributes
//! (`gravity`, `alpha`, `mipMap`, ...) do not change which source rectangles
//! are painted where, so this model ignores them.
//!
//! The module has three parts:
//!
//! * [`BitmapDrawable::parse`] reads the drawable XML fragment. Malformed
//!   input is reported as a [`DrawableError`] with a line number - it never
//!   panics.
//! * [`tiles`] computes the painted copies on a target surface. Copies are
//!   clipped at the right and bottom edges and the result is capped by a
//!   caller-supplied limit so a hostile layout cannot allocate unboundedly.
//! * [`BitmapDrawable::to_xml`] renders the model back to a drawable file.
//!
//! Everything is `std` only and the module references nothing else in the
//! crate, so it verifies on its own:
//! `rustc --edition 2021 --test src/tilemode.rs`.

use std::error::Error;
use std::fmt;

/// How a bitmap covers an area larger than itself.
///
/// The variants mirror the four `android:tileMode` values AAPT accepts.
/// Parsing is case-insensitive because attribute values in hand-edited
/// resources are frequently written as `Repeat` or `MIRROR`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TileMode {
    /// Draw the image once at the origin. The Android default.
    #[default]
    Disabled,
    /// Stretch the border pixels over the rest of the surface.
    Clamp,
    /// Tile the image in both directions.
    Repeat,
    /// Tile the image, flipping every other copy in both directions.
    Mirror,
}

impl TileMode {
    /// Parse an `android:tileMode` value.
    ///
    /// Returns `None` for an unknown value so the caller can report it with
    /// the attribute's position instead of silently pretending it was valid.
    pub fn parse(raw: &str) -> Option<TileMode> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "disabled" => Some(TileMode::Disabled),
            "clamp" => Some(TileMode::Clamp),
            "repeat" => Some(TileMode::Repeat),
            "mirror" => Some(TileMode::Mirror),
            _ => None,
        }
    }

    /// The value written back to `android:tileMode`.
    pub fn as_str(self) -> &'static str {
        match self {
            TileMode::Disabled => "disabled",
            TileMode::Clamp => "clamp",
            TileMode::Repeat => "repeat",
            TileMode::Mirror => "mirror",
        }
    }
}

/// The parsed attributes of a `<bitmap>` drawable that affect tiling.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BitmapDrawable {
    /// `android:src`, e.g. `@drawable/checker`. Empty when the attribute is
    /// absent; the preview then paints a placeholder of the same geometry.
    pub src: String,
    /// `android:tileMode`, defaulting to [`TileMode::Disabled`].
    pub tile_mode: TileMode,
}

impl BitmapDrawable {
    /// Build a drawable reference with an explicit tiling mode.
    pub fn new(src: impl Into<String>, tile_mode: TileMode) -> Self {
        Self {
            src: src.into(),
            tile_mode,
        }
    }

    /// Parse the first `<bitmap>` element of an XML fragment.
    ///
    /// The scanner is intentionally small: it skips XML comments, finds the
    /// element, and reads quoted attributes. It accepts both `android:src`
    /// and a bare `src` (the namespace prefix is stripped), single or double
    /// quotes, and attributes in any order. Duplicate attributes keep the
    /// last value, like an XML processor that overwrites a map entry.
    ///
    /// # Errors
    ///
    /// * no `<bitmap>` element (the element name is case-sensitive, as in XML)
    /// * an unterminated comment, element or attribute value
    /// * an attribute without `= "value"`
    /// * an unknown `tileMode` value
    pub fn parse(xml: &str) -> Result<BitmapDrawable, DrawableError> {
        let (body_start, body_end) = find_bitmap_tag(xml)?;
        let attributes = parse_attributes(xml, body_start, &xml[body_start..body_end])?;
        let mut drawable = BitmapDrawable::default();
        for (name, value) in attributes {
            match local_name(&name) {
                "src" => drawable.src = value,
                "tileMode" => {
                    drawable.tile_mode = TileMode::parse(&value).ok_or_else(|| {
                        DrawableError::at(
                            xml,
                            body_start,
                            &format!("unknown tileMode `{value}`"),
                        )
                    })?;
                }
                _ => {}
            }
        }
        Ok(drawable)
    }

    /// Render the model as a `<bitmap>` drawable file.
    ///
    /// `android:src` is omitted when the reference is empty; `tileMode` is
    /// always written so the file states the effective mode explicitly.
    pub fn to_xml(&self) -> String {
        let mut out = String::from(
            "<bitmap xmlns:android=\"http://schemas.android.com/apk/res/android\"\n",
        );
        if !self.src.is_empty() {
            out.push_str("    android:src=\"");
            out.push_str(&escape_xml(&self.src));
            out.push_str("\"\n");
        }
        out.push_str("    android:tileMode=\"");
        out.push_str(self.tile_mode.as_str());
        out.push_str("\" />\n");
        out
    }
}

/// One painted copy of the bitmap on the target surface.
///
/// Coordinates are surface pixels with the origin at the top-left corner, and
/// every tile is already clipped: `x + width` never exceeds the surface width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tile {
    /// Left edge on the surface.
    pub x: u32,
    /// Top edge on the surface.
    pub y: u32,
    /// Painted width, clipped at the right edge.
    pub width: u32,
    /// Painted height, clipped at the bottom edge.
    pub height: u32,
    /// The copy is painted mirrored left-to-right (`mirror`, odd column).
    pub flip_x: bool,
    /// The copy is painted mirrored top-to-bottom (`mirror`, odd row).
    pub flip_y: bool,
}

impl Tile {
    /// `(x, y, width, height)` in surface pixels.
    pub fn rect(&self) -> (u32, u32, u32, u32) {
        (self.x, self.y, self.width, self.height)
    }

    /// Right edge, exclusive.
    pub fn right(&self) -> u32 {
        self.x + self.width
    }

    /// Bottom edge, exclusive.
    pub fn bottom(&self) -> u32 {
        self.y + self.height
    }
}

/// Compute the painted copies of a `source`-sized bitmap on a `surface`.
///
/// The result is empty when either dimension of the source or the surface is
/// zero, or when `max_tiles` is zero. `max_tiles` is a hard cap: the function
/// stops as soon as it has that many tiles, so passing a small limit keeps a
/// huge surface cheap to preview. Whole-surface modes (`clamp`) and the
/// single-copy mode always produce at most one tile.
pub fn tiles(mode: TileMode, source: (u32, u32), surface: (u32, u32), max_tiles: usize) -> Vec<Tile> {
    let (source_w, source_h) = source;
    let (surface_w, surface_h) = surface;
    let mut out = Vec::new();
    if source_w == 0 || source_h == 0 || surface_w == 0 || surface_h == 0 || max_tiles == 0 {
        return out;
    }

    match mode {
        TileMode::Disabled => out.push(Tile {
            x: 0,
            y: 0,
            width: source_w.min(surface_w),
            height: source_h.min(surface_h),
            flip_x: false,
            flip_y: false,
        }),
        TileMode::Clamp => out.push(Tile {
            x: 0,
            y: 0,
            width: surface_w,
            height: surface_h,
            flip_x: false,
            flip_y: false,
        }),
        TileMode::Repeat | TileMode::Mirror => {
            let columns = div_ceil(surface_w, source_w);
            let rows = div_ceil(surface_h, source_h);
            'rows: for row in 0..rows {
                for column in 0..columns {
                    if out.len() >= max_tiles {
                        break 'rows;
                    }
                    let x = column * source_w;
                    let y = row * source_h;
                    out.push(Tile {
                        x,
                        y,
                        width: source_w.min(surface_w - x),
                        height: source_h.min(surface_h - y),
                        flip_x: mode == TileMode::Mirror && column % 2 == 1,
                        flip_y: mode == TileMode::Mirror && row % 2 == 1,
                    });
                }
            }
        }
    }
    out
}

/// One-line description of a tiled drawable, e.g.
/// `@drawable/checker mirror: 6 tiles (900 px)`.
pub fn summary(drawable: &BitmapDrawable, tiles: &[Tile]) -> String {
    let name = if drawable.src.is_empty() {
        "<bitmap>"
    } else {
        drawable.src.as_str()
    };
    let painted: u64 = tiles
        .iter()
        .map(|tile| u64::from(tile.width) * u64::from(tile.height))
        .sum();
    format!(
        "{} {}: {} tile{} ({} px)",
        name,
        drawable.tile_mode.as_str(),
        tiles.len(),
        if tiles.len() == 1 { "" } else { "s" },
        painted
    )
}

/// A parse failure with the 1-based line it was found on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DrawableError {
    /// 1-based line in the parsed text.
    pub line: usize,
    /// What went wrong.
    pub message: String,
}

impl DrawableError {
    fn at(xml: &str, offset: usize, message: &str) -> Self {
        let line = xml[..offset].bytes().filter(|byte| *byte == b'\n').count() + 1;
        Self {
            line,
            message: message.to_string(),
        }
    }
}

impl fmt::Display for DrawableError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl Error for DrawableError {}

/// Ceiling of `a / b` without overflowing on `a + b - 1`.
fn div_ceil(a: u32, b: u32) -> u32 {
    ((u64::from(a) + u64::from(b) - 1) / u64::from(b)) as u32
}

/// Byte offsets of the text between `<bitmap` and `>` of the first element.
fn find_bitmap_tag(xml: &str) -> Result<(usize, usize), DrawableError> {
    const ELEMENT: &str = "bitmap";
    let mut search = 0;
    while let Some(relative) = xml[search..].find('<') {
        let start = search + relative;
        let rest = &xml[start..];
        if rest.starts_with("<!--") {
            match rest[4..].find("-->") {
                Some(end) => {
                    search = start + 4 + end + 3;
                    continue;
                }
                None => return Err(DrawableError::at(xml, start, "unterminated XML comment")),
            }
        }
        if rest.starts_with("<bitmap") {
            let after = start + 1 + ELEMENT.len();
            let accepted = xml[after..]
                .chars()
                .next()
                .map_or(false, |c| c.is_whitespace() || c == '>' || c == '/');
            if accepted {
                return match xml[after..].find('>') {
                    Some(end) => Ok((after, after + end)),
                    None => Err(DrawableError::at(xml, start, "unterminated <bitmap> tag")),
                };
            }
        }
        search = start + 1;
    }
    Err(DrawableError {
        line: 1,
        message: "no <bitmap> element found".to_string(),
    })
}

/// Read `name="value"` pairs from the inside of a start tag.
fn parse_attributes(
    xml: &str,
    body_start: usize,
    body: &str,
) -> Result<Vec<(String, String)>, DrawableError> {
    let mut attributes = Vec::new();
    let mut rest = body;
    let mut offset = body_start;
    loop {
        let trimmed = rest.len() - rest.trim_start().len();
        rest = rest.trim_start();
        offset += trimmed;
        if rest.is_empty() {
            break;
        }
        if rest.starts_with('/') {
            rest = &rest[1..];
            offset += 1;
            continue;
        }
        let name_end = rest
            .char_indices()
            .find(|(_, c)| c.is_whitespace() || *c == '=')
            .map(|(index, _)| index)
            .unwrap_or(rest.len());
        let name = &rest[..name_end];
        if name.is_empty() {
            return Err(DrawableError::at(xml, offset, "expected an attribute name"));
        }
        rest = &rest[name_end..];
        offset += name_end;

        let trimmed = rest.len() - rest.trim_start().len();
        rest = rest.trim_start();
        offset += trimmed;
        if !rest.starts_with('=') {
            return Err(DrawableError::at(
                xml,
                offset,
                &format!("attribute `{name}` has no value"),
            ));
        }
        rest = &rest[1..];
        offset += 1;

        let trimmed = rest.len() - rest.trim_start().len();
        rest = rest.trim_start();
        offset += trimmed;
        let quote = match rest.chars().next() {
            Some(q @ ('"' | '\'')) => q,
            _ => {
                return Err(DrawableError::at(
                    xml,
                    offset,
                    &format!("attribute `{name}` must be quoted"),
                ))
            }
        };
        let inner = &rest[1..];
        match inner.find(quote) {
            Some(end) => {
                attributes.push((name.to_string(), decode_entities(&inner[..end])));
                rest = &inner[end + 1..];
                offset += end + 2;
            }
            None => {
                return Err(DrawableError::at(
                    xml,
                    offset,
                    &format!("unterminated value for attribute `{name}`"),
                ))
            }
        }
    }
    Ok(attributes)
}

/// Attribute name without its namespace prefix: `android:tileMode` -> `tileMode`.
fn local_name(name: &str) -> &str {
    match name.rsplit_once(':') {
        Some((_, local)) => local,
        None => name,
    }
}

/// Decode the five predefined XML entities plus numeric references.
///
/// Unknown or unterminated entities are copied literally; a resource file is
/// user-editable text and the preview must keep showing something.
fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(position) = rest.find('&') {
        out.push_str(&rest[..position]);
        let after = &rest[position..];
        if let Some(end) = after.find(';') {
            if let Some(decoded) = entity_value(&after[1..end]) {
                out.push(decoded);
                rest = &after[end + 1..];
                continue;
            }
        }
        out.push('&');
        rest = &after[1..];
    }
    out.push_str(rest);
    out
}

fn entity_value(entity: &str) -> Option<char> {
    match entity {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => {
            let code = if let Some(hex) = entity.strip_prefix("#x").or_else(|| entity.strip_prefix("#X")) {
                u32::from_str_radix(hex, 16).ok()?
            } else if let Some(decimal) = entity.strip_prefix('#') {
                decimal.parse::<u32>().ok()?
            } else {
                return None;
            };
            char::from_u32(code)
        }
    }
}

fn escape_xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHECKER: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<!-- drawn behind the preview surface -->
<bitmap xmlns:android="http://schemas.android.com/apk/res/android"
    android:src="@drawable/checker"
    android:tileMode="mirror"
    android:gravity="center" />
"#;

    // -- parsing ---------------------------------------------------------

    #[test]
    fn parses_a_real_bitmap_drawable() {
        let drawable = BitmapDrawable::parse(CHECKER).expect("valid drawable");
        assert_eq!(drawable.src, "@drawable/checker");
        assert_eq!(drawable.tile_mode, TileMode::Mirror);
    }

    #[test]
    fn missing_tile_mode_defaults_to_disabled() {
        let drawable =
            BitmapDrawable::parse(r#"<bitmap android:src="@drawable/logo" />"#).unwrap();
        assert_eq!(drawable.tile_mode, TileMode::Disabled);
        assert_eq!(drawable.src, "@drawable/logo");
    }

    #[test]
    fn empty_bitmap_has_defaults() {
        let drawable = BitmapDrawable::parse("<bitmap/>").unwrap();
        assert_eq!(drawable, BitmapDrawable::default());
    }

    #[test]
    fn accepts_single_quotes_bare_names_and_any_order() {
        let drawable = BitmapDrawable::parse(
            "<bitmap tileMode='REPEAT' alpha='128' src='@drawable/dots'></bitmap>",
        )
        .unwrap();
        assert_eq!(drawable.tile_mode, TileMode::Repeat);
        assert_eq!(drawable.src, "@drawable/dots");
    }

    #[test]
    fn duplicate_attributes_keep_the_last_value() {
        let drawable =
            BitmapDrawable::parse(r#"<bitmap android:src="@drawable/a" android:src="@drawable/b" />"#)
                .unwrap();
        assert_eq!(drawable.src, "@drawable/b");
    }

    #[test]
    fn decodes_named_and_numeric_entities() {
        let drawable = BitmapDrawable::parse(
            r#"<bitmap android:src="a&amp;b&#233;&#x1F600;&unknown;" />"#,
        )
        .unwrap();
        assert_eq!(drawable.src, "a&bé😀&unknown;");
    }

    #[test]
    fn skips_comments_before_the_element() {
        let xml = "<!-- first <bitmap src='@drawable/fake' /> -->\n<bitmap android:src=\"@drawable/real\" />";
        let drawable = BitmapDrawable::parse(xml).unwrap();
        assert_eq!(drawable.src, "@drawable/real");
    }

    #[test]
    fn element_name_is_case_sensitive() {
        let error = BitmapDrawable::parse("<Bitmap android:src=\"@drawable/x\" />").unwrap_err();
        assert!(error.message.contains("no <bitmap>"));
    }

    #[test]
    fn rejects_unknown_tile_mode_with_a_line_number() {
        let xml = "<?xml version=\"1.0\"?>\n<bitmap\n  android:tileMode=\"diagonal\" />";
        let error = BitmapDrawable::parse(xml).unwrap_err();
        assert_eq!(error.line, 2);
        assert!(error.message.contains("diagonal"));
        assert_eq!(error.to_string(), "line 2: unknown tileMode `diagonal`");
    }

    #[test]
    fn rejects_unquoted_attribute_value() {
        let error = BitmapDrawable::parse("<bitmap android:src=@drawable/x />").unwrap_err();
        assert!(error.message.contains("must be quoted"));
    }

    #[test]
    fn rejects_attribute_without_value() {
        let error = BitmapDrawable::parse("<bitmap nonsense />").unwrap_err();
        assert!(error.message.contains("has no value"));
    }

    #[test]
    fn rejects_unterminated_tag() {
        let error = BitmapDrawable::parse("<bitmap android:src=\"@drawable/x\"").unwrap_err();
        assert!(error.message.contains("unterminated"));
    }

    #[test]
    fn rejects_unterminated_attribute_value() {
        let error = BitmapDrawable::parse("<bitmap android:src=\"@drawable/x />").unwrap_err();
        assert!(error.message.contains("unterminated value"));
    }

    #[test]
    fn rejects_unterminated_comment() {
        let error = BitmapDrawable::parse("<!-- no end <bitmap />").unwrap_err();
        assert!(error.message.contains("comment"));
    }

    #[test]
    fn malformed_input_never_panics() {
        let samples = [
            "",
            "<",
            "<bitmap",
            "<bitmap ",
            "<bitmap>",
            "<bitmap =",
            "<bitmap a=",
            "<bitmap a='",
            "<bitmap android:tileMode=\"\" />",
            "<bitmap ☃ />",
            "<bitmap a=\"☃\" />",
            "<bitmap a=\"x\" b />",
            "<bitmap/ >",
            "<bitmap>>",
            "<!--",
            "<bitmap a='x' a='y' a='z' />",
            "\u{ffff}<bitmap\u{0}src=\"x\" />",
        ];
        for sample in samples {
            // Either outcome is fine as long as nothing panics.
            let _ = BitmapDrawable::parse(sample);
        }
    }

    // -- rendering -------------------------------------------------------

    #[test]
    fn renders_and_reparses() {
        let drawable = BitmapDrawable::new("@drawable/\"grid\"&<", TileMode::Repeat);
        let xml = drawable.to_xml();
        assert!(xml.contains("android:tileMode=\"repeat\""));
        assert_eq!(BitmapDrawable::parse(&xml).unwrap(), drawable);
    }

    #[test]
    fn empty_src_is_omitted_from_xml() {
        let xml = BitmapDrawable::default().to_xml();
        assert!(!xml.contains("android:src"));
        assert_eq!(BitmapDrawable::parse(&xml).unwrap(), BitmapDrawable::default());
    }

    // -- tiling ----------------------------------------------------------

    #[test]
    fn repeat_tiles_and_clips_the_edges() {
        let tiles = tiles(TileMode::Repeat, (10, 10), (25, 15), 100);
        assert_eq!(tiles.len(), 6);
        assert_eq!(
            tiles.iter().map(Tile::rect).collect::<Vec<_>>(),
            vec![
                (0, 0, 10, 10),
                (10, 0, 10, 10),
                (20, 0, 5, 10),
                (0, 10, 10, 5),
                (10, 10, 10, 5),
                (20, 10, 5, 5),
            ]
        );
        for tile in &tiles {
            assert!(tile.right() <= 25);
            assert!(tile.bottom() <= 15);
            assert!(!tile.flip_x && !tile.flip_y);
        }
    }

    #[test]
    fn mirror_flips_odd_columns_and_rows() {
        let tiles = tiles(TileMode::Mirror, (10, 10), (20, 20), 100);
        assert_eq!(tiles.len(), 4);
        let flips: Vec<(bool, bool)> = tiles.iter().map(|t| (t.flip_x, t.flip_y)).collect();
        assert_eq!(
            flips,
            vec![(false, false), (true, false), (false, true), (true, true)]
        );
    }

    #[test]
    fn clamp_paints_the_whole_surface_once() {
        let tiles = tiles(TileMode::Clamp, (4, 4), (100, 50), 10);
        assert_eq!(tiles.len(), 1);
        assert_eq!(tiles[0].rect(), (0, 0, 100, 50));
    }

    #[test]
    fn disabled_paints_one_copy_clipped_to_the_surface() {
        let tiles = tiles(TileMode::Disabled, (50, 20), (30, 10), 10);
        assert_eq!(tiles.len(), 1);
        assert_eq!(tiles[0].rect(), (0, 0, 30, 10));
    }

    #[test]
    fn exact_multiple_has_no_partial_tile() {
        let tiles = tiles(TileMode::Repeat, (10, 10), (20, 20), 100);
        assert_eq!(tiles.len(), 4);
        assert!(tiles.iter().all(|t| t.width == 10 && t.height == 10));
    }

    #[test]
    fn zero_sizes_produce_nothing() {
        assert!(tiles(TileMode::Repeat, (0, 10), (10, 10), 10).is_empty());
        assert!(tiles(TileMode::Repeat, (10, 0), (10, 10), 10).is_empty());
        assert!(tiles(TileMode::Repeat, (10, 10), (0, 10), 10).is_empty());
        assert!(tiles(TileMode::Repeat, (10, 10), (10, 0), 10).is_empty());
        assert!(tiles(TileMode::Repeat, (10, 10), (10, 10), 0).is_empty());
    }

    #[test]
    fn tile_limit_caps_a_huge_surface() {
        let tiles = tiles(TileMode::Repeat, (1, 1), (u32::MAX, u32::MAX), 100);
        assert_eq!(tiles.len(), 100);
        assert_eq!(tiles[99].rect(), (99, 0, 1, 1));
    }

    #[test]
    fn summary_counts_tiles_and_painted_pixels() {
        let drawable = BitmapDrawable::new("@drawable/checker", TileMode::Repeat);
        let tiled = tiles(TileMode::Repeat, (10, 10), (25, 15), 100);
        assert_eq!(
            summary(&drawable, &tiled),
            "@drawable/checker repeat: 6 tiles (375 px)"
        );
        let single = tiles(TileMode::Clamp, (10, 10), (10, 4), 100);
        assert_eq!(
            summary(&drawable, &single),
            "@drawable/checker repeat: 1 tile (40 px)"
        );
        let empty = BitmapDrawable::default();
        assert_eq!(summary(&empty, &[]), "<bitmap> disabled: 0 tiles (0 px)");
    }
}
