//! Nine-patch editor model (catalog RS-521).
//!
//! A nine-patch is an Android drawable stored as a PNG named `*.9.png`. The
//! outermost one-pixel ring of the image is a transparent border carrying black
//! marks; everything inside the ring is the drawable itself.
//!
//! # Format
//!
//! The border ring is read by role:
//!
//! ```text
//!             top: horizontal stretch
//!          +----------------------------+
//!   left:  |                            |  right:
//! vertical |     drawable content       |  vertical padding
//! stretch  |                            |
//!          +----------------------------+
//!            bottom: horizontal padding
//! ```
//!
//! * A ring pixel is a **mark** when it is opaque black (`#FF000000`).
//! * A ring pixel is **empty** when it is fully transparent (alpha `0`); its
//!   RGB channels are ignored.
//! * Any other ring pixel is a **bad patch pixel**: `aapt` rejects such a
//!   drawable, so it is reported as a [`Warning`] and treated as empty.
//! * Runs of marks on the top edge are the horizontal stretch regions, runs on
//!   the left edge the vertical ones. Multiple runs are allowed.
//! * Runs of marks on the bottom/right edges delimit the content area (the
//!   padding Android reports to the view). Only the span from the first to the
//!   last mark matters; gaps inside that span are part of the content area.
//! * With no stretch marks on an axis the whole axis stretches. With no content
//!   marks on an axis the padding on that axis is zero.
//!
//! # Coordinates
//!
//! Regions and padding are expressed in *inner-image* coordinates: the ring
//! pixel `(x, y)` is inner pixel `(x - 1, y - 1)`. Half-open ranges are used
//! throughout, so `0..n` covers every pixel of an `n` pixel axis.
//!
//! The module is std-only and never panics on malformed input: bad images and
//! bad PNG framing come back as [`ParseError`], suspicious but readable patches
//! come back as warnings on a successfully parsed [`NinePatch`].

use std::fmt;
use std::ops::Range;

/// Width of the border ring around the drawable content, in pixels.
pub const BORDER: u32 = 1;

/// Opaque black is the only colour a border mark may use.
const MARK: [u8; 4] = [0, 0, 0, 255];

/// Insets that Android reports to the view hosting the drawable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Padding {
    pub left: u32,
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
}

impl Padding {
    /// No insets: the content area is the whole inner image.
    pub const ZERO: Padding = Padding { left: 0, top: 0, right: 0, bottom: 0 };

    /// The content rectangle inside an `inner_width` x `inner_height` image.
    ///
    /// Insets larger than the image are clamped instead of wrapping or
    /// panicking, so an inconsistent padding can still be displayed.
    pub fn content_rect(self, inner_width: u32, inner_height: u32) -> Rect {
        let left = self.left.min(inner_width);
        let top = self.top.min(inner_height);
        Rect {
            left,
            top,
            right: inner_width.saturating_sub(self.right).max(left),
            bottom: inner_height.saturating_sub(self.bottom).max(top),
        }
    }
}

/// A rectangle in inner-image coordinates; `right`/`bottom` are exclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rect {
    pub left: u32,
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
}

impl Rect {
    /// Width of the rectangle, or `0` when the edges are inverted.
    pub fn width(self) -> u32 {
        self.right.saturating_sub(self.left)
    }

    /// Height of the rectangle, or `0` when the edges are inverted.
    pub fn height(self) -> u32 {
        self.bottom.saturating_sub(self.top)
    }

    /// Whether the rectangle covers no pixel at all.
    pub fn is_empty(self) -> bool {
        self.width() == 0 || self.height() == 0
    }

    /// Whether the point lies inside the rectangle.
    pub fn contains(self, x: u32, y: u32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
}

/// A problem found while reading a nine-patch border.
///
/// Warnings do not prevent the patch from being used: the offending pixels are
/// treated as empty, exactly like the editor would show them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Warning {
    /// A border pixel is neither transparent nor opaque black.
    BadPatchPixel { x: u32, y: u32, rgba: [u8; 4] },
    /// A corner pixel carries a mark; corners are outside both axes.
    CornerMarked { x: u32, y: u32 },
    /// No stretch region on the top edge: the whole width stretches.
    NoHorizontalStretch,
    /// No stretch region on the left edge: the whole height stretches.
    NoVerticalStretch,
    /// The image is smaller than 3x3, so it cannot have both a ring and content.
    ImageTooSmall,
}

impl fmt::Display for Warning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Warning::BadPatchPixel { x, y, rgba } => write!(
                f,
                "bad patch pixel at ({x}, {y}): #{:02X}{:02X}{:02X}{:02X} is neither transparent nor opaque black",
                rgba[0], rgba[1], rgba[2], rgba[3]
            ),
            Warning::CornerMarked { x, y } => {
                write!(f, "corner pixel ({x}, {y}) is marked; corners belong to no axis")
            }
            Warning::NoHorizontalStretch => {
                write!(f, "no horizontal stretch region; the whole width stretches")
            }
            Warning::NoVerticalStretch => {
                write!(f, "no vertical stretch region; the whole height stretches")
            }
            Warning::ImageTooSmall => {
                write!(f, "image is smaller than 3x3; a nine-patch needs a 1px border and content")
            }
        }
    }
}

/// Why an image or a PNG byte stream could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
    /// Width or height is zero.
    EmptyImage,
    /// `width * height * 4` does not fit in `usize`.
    DimensionsOverflow,
    /// The RGBA buffer does not have exactly `width * height * 4` bytes.
    LengthMismatch { expected: usize, actual: usize },
    /// The bytes do not start with the PNG signature.
    NotPng,
    /// A PNG chunk header, payload or CRC runs past the end of the input.
    TruncatedChunk { offset: usize },
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParseError::EmptyImage => write!(f, "image has a zero width or height"),
            ParseError::DimensionsOverflow => {
                write!(f, "width x height x 4 does not fit in memory")
            }
            ParseError::LengthMismatch { expected, actual } => {
                write!(f, "expected {expected} bytes of RGBA data, got {actual}")
            }
            ParseError::NotPng => write!(f, "not a PNG file (bad signature)"),
            ParseError::TruncatedChunk { offset } => {
                write!(f, "truncated PNG chunk at byte {offset}")
            }
        }
    }
}

impl std::error::Error for ParseError {}

/// Why an edit could not be applied to a [`NinePatch`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditError {
    /// A stretch region is empty (`start == end`).
    EmptyRegion { start: u32 },
    /// A stretch region reaches past the inner image.
    RegionOutOfBounds { region: Range<u32>, limit: u32 },
    /// The padding insets do not fit inside the inner image.
    PaddingTooLarge { padding: Padding, inner_width: u32, inner_height: u32 },
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EditError::EmptyRegion { start } => {
                write!(f, "stretch region starting at {start} is empty")
            }
            EditError::RegionOutOfBounds { region, limit } => write!(
                f,
                "stretch region {}..{} exceeds the {limit} px inner image",
                region.start, region.end
            ),
            EditError::PaddingTooLarge { padding, inner_width, inner_height } => write!(
                f,
                "padding left {} + right {} / top {} + bottom {} does not fit in {inner_width}x{inner_height}",
                padding.left, padding.right, padding.top, padding.bottom
            ),
        }
    }
}

impl std::error::Error for EditError {}

/// One chunk of a PNG stream: its four-byte type and its payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PngChunk<'a> {
    /// Chunk type, for example `b"IHDR"` or `b"npTc"`.
    pub kind: [u8; 4],
    /// Chunk payload, without the length, type or CRC fields.
    pub data: &'a [u8],
}

/// A parsed nine-patch border.
///
/// Build one with [`NinePatch::parse`], then query or edit the stretch regions
/// and the padding, render the border back with [`NinePatch::border_image`] or
/// compute a scaled pixel map with [`NinePatch::map_x`] / [`NinePatch::map_y`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NinePatch {
    width: u32,
    height: u32,
    stretch_x: Vec<Range<u32>>,
    stretch_y: Vec<Range<u32>>,
    padding: Padding,
    warnings: Vec<Warning>,
}

impl NinePatch {
    /// Read the border marks of an RGBA image.
    ///
    /// `rgba` must hold exactly `width * height * 4` bytes in row-major order.
    /// The result keeps the stretch regions (inner coordinates), the padding
    /// and every [`Warning`] found on the ring. A malformed buffer is an
    /// error; a malformed *border* is a warning.
    pub fn parse(rgba: &[u8], width: u32, height: u32) -> Result<NinePatch, ParseError> {
        if width == 0 || height == 0 {
            return Err(ParseError::EmptyImage);
        }
        let expected = expected_len(width, height)?;
        if rgba.len() != expected {
            return Err(ParseError::LengthMismatch { expected, actual: rgba.len() });
        }

        let inner_width = width.saturating_sub(2);
        let inner_height = height.saturating_sub(2);
        let mut warnings = Vec::new();

        // Ring pixels: only opaque black marks and fully transparent holes are
        // legal, and corners belong to neither axis.
        for y in 0..height {
            for x in 0..width {
                if x != 0 && y != 0 && x != width - 1 && y != height - 1 {
                    continue;
                }
                let px = pixel(rgba, width, x, y);
                let corner = (x == 0 || x == width - 1) && (y == 0 || y == height - 1);
                if px == MARK {
                    if corner {
                        warnings.push(Warning::CornerMarked { x, y });
                    }
                } else if px[3] != 0 {
                    warnings.push(Warning::BadPatchPixel { x, y, rgba: px });
                }
            }
        }

        let stretch_x = runs(
            (1..width.saturating_sub(1)).map(|x| (x - 1, pixel(rgba, width, x, 0) == MARK)),
        );
        let stretch_y = runs(
            (1..height.saturating_sub(1)).map(|y| (y - 1, pixel(rgba, width, 0, y) == MARK)),
        );
        let content_x = runs(
            (1..width.saturating_sub(1))
                .map(|x| (x - 1, pixel(rgba, width, x, height - 1) == MARK)),
        );
        let content_y = runs(
            (1..height.saturating_sub(1))
                .map(|y| (y - 1, pixel(rgba, width, width - 1, y) == MARK)),
        );

        if stretch_x.is_empty() {
            warnings.push(Warning::NoHorizontalStretch);
        }
        if stretch_y.is_empty() {
            warnings.push(Warning::NoVerticalStretch);
        }
        if width < 3 || height < 3 {
            warnings.push(Warning::ImageTooSmall);
        }

        let mut padding = Padding::ZERO;
        if let Some((start, end)) = span(&content_x) {
            padding.left = start;
            padding.right = inner_width - end;
        }
        if let Some((start, end)) = span(&content_y) {
            padding.top = start;
            padding.bottom = inner_height - end;
        }

        Ok(NinePatch { width, height, stretch_x, stretch_y, padding, warnings })
    }

    /// Full image width, border included.
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Full image height, border included.
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Width of the drawable content between the border columns.
    pub fn inner_width(&self) -> u32 {
        self.width.saturating_sub(2)
    }

    /// Height of the drawable content between the border rows.
    pub fn inner_height(&self) -> u32 {
        self.height.saturating_sub(2)
    }

    /// Horizontal stretch regions, sorted, merged and in inner coordinates.
    pub fn stretch_x(&self) -> &[Range<u32>] {
        &self.stretch_x
    }

    /// Vertical stretch regions, sorted, merged and in inner coordinates.
    pub fn stretch_y(&self) -> &[Range<u32>] {
        &self.stretch_y
    }

    /// Padding insets read from the bottom and right edges.
    pub fn padding(&self) -> Padding {
        self.padding
    }

    /// The content area, in inner coordinates.
    pub fn content_rect(&self) -> Rect {
        self.padding.content_rect(self.inner_width(), self.inner_height())
    }

    /// Warnings collected by [`NinePatch::parse`], in scan order.
    pub fn warnings(&self) -> &[Warning] {
        &self.warnings
    }

    /// Whether the border had any problem.
    pub fn has_warnings(&self) -> bool {
        !self.warnings.is_empty()
    }

    /// Replace the horizontal stretch regions.
    ///
    /// Regions are sorted and overlapping or adjacent ones are merged. An
    /// empty region or one past the inner width is rejected.
    pub fn set_stretch_x(&mut self, regions: Vec<Range<u32>>) -> Result<(), EditError> {
        self.stretch_x = checked_regions(regions, self.inner_width())?;
        Ok(())
    }

    /// Replace the vertical stretch regions.
    ///
    /// Regions are sorted and overlapping or adjacent ones are merged. An
    /// empty region or one past the inner height is rejected.
    pub fn set_stretch_y(&mut self, regions: Vec<Range<u32>>) -> Result<(), EditError> {
        self.stretch_y = checked_regions(regions, self.inner_height())?;
        Ok(())
    }

    /// Replace the padding insets, rejecting ones that leave no content area.
    pub fn set_padding(&mut self, padding: Padding) -> Result<(), EditError> {
        let inner_width = self.inner_width();
        let inner_height = self.inner_height();
        if padding.left.saturating_add(padding.right) > inner_width
            || padding.top.saturating_add(padding.bottom) > inner_height
        {
            return Err(EditError::PaddingTooLarge { padding, inner_width, inner_height });
        }
        self.padding = padding;
        Ok(())
    }

    /// The border marks as a full-size RGBA image with a transparent content
    /// area: opaque black where a stretch or padding mark sits, transparent
    /// everywhere else.
    pub fn border_image(&self) -> Vec<u8> {
        let mut out = vec![0u8; self.width as usize * self.height as usize * 4];
        for region in &self.stretch_x {
            for x in region.clone() {
                put(&mut out, self.width, x + BORDER, 0, MARK);
            }
        }
        for region in &self.stretch_y {
            for y in region.clone() {
                put(&mut out, self.width, 0, y + BORDER, MARK);
            }
        }
        if self.width >= 3 && self.padding.left + self.padding.right > 0 {
            let end = (self.inner_width() - self.padding.right).max(self.padding.left);
            for x in self.padding.left..end {
                put(&mut out, self.width, x + BORDER, self.height - 1, MARK);
            }
        }
        if self.height >= 3 && self.padding.top + self.padding.bottom > 0 {
            let end = (self.inner_height() - self.padding.bottom).max(self.padding.top);
            for y in self.padding.top..end {
                put(&mut out, self.width, self.width - 1, y + BORDER, MARK);
            }
        }
        out
    }

    /// Put an inner image (RGBA, `inner_width * inner_height * 4` bytes) inside
    /// the border marks and return the complete nine-patch image.
    pub fn compose(&self, inner: &[u8]) -> Result<Vec<u8>, ParseError> {
        let inner_width = self.inner_width();
        let inner_height = self.inner_height();
        let expected = expected_len(inner_width, inner_height)?;
        if inner.len() != expected {
            return Err(ParseError::LengthMismatch { expected, actual: inner.len() });
        }
        let mut out = self.border_image();
        let stride = self.width as usize * 4;
        let row = inner_width as usize * 4;
        for y in 0..inner_height as usize {
            let source = &inner[y * row..(y + 1) * row];
            let start = (y + 1) * stride + BORDER as usize * 4;
            out[start..start + row].copy_from_slice(source);
        }
        Ok(out)
    }

    /// Horizontal scale map for a target width: destination pixel `i` reads
    /// source pixel `map[i]` of the inner image. See [`map_axis`].
    pub fn map_x(&self, target: u32) -> Vec<u32> {
        map_axis(self.inner_width(), &self.stretch_x, target)
    }

    /// Vertical scale map for a target height. See [`map_axis`].
    pub fn map_y(&self, target: u32) -> Vec<u32> {
        map_axis(self.inner_height(), &self.stretch_y, target)
    }

    /// One-line description for the editor's status bar.
    pub fn summary(&self) -> String {
        let warnings = match self.warnings.len() {
            0 => String::new(),
            1 => ", 1 warning".to_string(),
            n => format!(", {n} warnings"),
        };
        format!(
            "{}x{} nine-patch: {} horizontal stretch, {} vertical stretch, padding {},{},{},{}{}",
            self.width,
            self.height,
            self.stretch_x.len(),
            self.stretch_y.len(),
            self.padding.left,
            self.padding.top,
            self.padding.right,
            self.padding.bottom,
            warnings
        )
    }
}

/// Walk the chunks of a PNG byte stream.
///
/// Only the framing is checked: signature, big-endian payload length, chunk
/// type and the four CRC bytes. The CRC values themselves are not verified and
/// the payloads are returned verbatim, which is all the nine-patch editor needs
/// to find Android's private `npTc` chunk without inflating the image data.
///
/// Malformed framing (a bad signature, a length that runs past the buffer, a
/// missing CRC) is a [`ParseError`] - never a panic.
pub fn png_chunks(png: &[u8]) -> Result<Vec<PngChunk<'_>>, ParseError> {
    const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    if png.len() < SIGNATURE.len() || png[..SIGNATURE.len()] != SIGNATURE {
        return Err(ParseError::NotPng);
    }
    let mut chunks = Vec::new();
    let mut offset = SIGNATURE.len();
    while offset < png.len() {
        if png.len() - offset < 8 {
            return Err(ParseError::TruncatedChunk { offset });
        }
        let length = u32::from_be_bytes([
            png[offset],
            png[offset + 1],
            png[offset + 2],
            png[offset + 3],
        ]) as usize;
        let kind = [png[offset + 4], png[offset + 5], png[offset + 6], png[offset + 7]];
        let start = offset + 8;
        let end = start
            .checked_add(length)
            .ok_or(ParseError::TruncatedChunk { offset })?;
        let next = end
            .checked_add(4)
            .ok_or(ParseError::TruncatedChunk { offset })?;
        if next > png.len() {
            return Err(ParseError::TruncatedChunk { offset });
        }
        chunks.push(PngChunk { kind, data: &png[start..end] });
        let last = &kind == b"IEND";
        offset = next;
        if last {
            break;
        }
    }
    Ok(chunks)
}

/// The payload of the first `npTc` chunk, Android's private nine-patch chunk.
///
/// The payload layout is owned by `aapt`; the editor keeps it verbatim. `None`
/// when the stream has no such chunk (an unpacked source image, for example).
pub fn nine_patch_chunk(png: &[u8]) -> Option<&[u8]> {
    png_chunks(png)
        .ok()?
        .into_iter()
        .find(|chunk| &chunk.kind == b"npTc")
        .map(|chunk| chunk.data)
}

/// Map `target` destination pixels onto `inner` source pixels for one axis.
///
/// `regions` are the stretch segments in source coordinates (half-open). Pixel
/// runs outside them keep their size; the remaining destination pixels are
/// spread over the stretch segments in proportion to their length, with the
/// leftover going to the segments with the largest fractional share. Within a
/// stretched segment the source pixel is picked by nearest sampling.
///
/// * No regions: the whole axis is scaled proportionally.
/// * Target smaller than the fixed part: the whole axis is scaled
///   proportionally, because the fixed runs cannot fit either.
/// * Invalid regions (empty, inverted or past `inner`) are ignored.
///
/// The result always has exactly `target` entries and never panics.
pub fn map_axis(inner: u32, regions: &[Range<u32>], target: u32) -> Vec<u32> {
    if inner == 0 || target == 0 {
        return Vec::new();
    }
    let regions = sanitize(regions, inner);
    let stretch: u64 = regions.iter().map(|r| (r.end - r.start) as u64).sum();
    let fixed = inner as u64 - stretch;
    if regions.is_empty() || (target as u64) < fixed {
        return (0..target)
            .map(|i| ((i as u64 * inner as u64) / target as u64) as u32)
            .collect();
    }
    let extra = target as u64 - fixed;
    let shares = share(&regions, extra);
    let mut out = Vec::with_capacity(target as usize);
    let mut next = 0u32;
    for (region, share) in regions.iter().zip(shares) {
        for source in next..region.start {
            out.push(source);
        }
        if share > 0 {
            let length = (region.end - region.start) as u64;
            for j in 0..share {
                out.push(region.start + ((j * length) / share) as u32);
            }
        }
        next = region.end;
    }
    for source in next..inner {
        out.push(source);
    }
    out
}

/// Number of bytes in an RGBA image of the given size, guarding overflow.
fn expected_len(width: u32, height: u32) -> Result<usize, ParseError> {
    (width as usize)
        .checked_mul(height as usize)
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or(ParseError::DimensionsOverflow)
}

/// Colour of one pixel; the caller guarantees the buffer is large enough.
fn pixel(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let i = (y as usize * width as usize + x as usize) * 4;
    [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
}

/// Write one pixel; the caller guarantees the buffer is large enough.
fn put(rgba: &mut [u8], width: u32, x: u32, y: u32, px: [u8; 4]) {
    let i = (y as usize * width as usize + x as usize) * 4;
    rgba[i..i + 4].copy_from_slice(&px);
}

/// Merge consecutive marked positions into half-open runs.
fn runs(pixels: impl Iterator<Item = (u32, bool)>) -> Vec<Range<u32>> {
    let mut out: Vec<Range<u32>> = Vec::new();
    for (pos, marked) in pixels {
        if !marked {
            continue;
        }
        match out.last_mut() {
            Some(run) if run.end == pos => run.end = pos + 1,
            _ => out.push(pos..pos + 1),
        }
    }
    out
}

/// First start and last end of a sorted, merged run list.
fn span(runs: &[Range<u32>]) -> Option<(u32, u32)> {
    let first = runs.first()?;
    let last = runs.last()?;
    Some((first.start, last.end))
}

/// Sort, drop invalid and merge overlapping/adjacent regions.
fn sanitize(regions: &[Range<u32>], limit: u32) -> Vec<Range<u32>> {
    let mut sorted: Vec<Range<u32>> = regions
        .iter()
        .filter(|r| r.start < r.end && r.end <= limit)
        .cloned()
        .collect();
    sorted.sort_by_key(|r| (r.start, r.end));
    let mut merged: Vec<Range<u32>> = Vec::new();
    for region in sorted {
        match merged.last_mut() {
            Some(last) if region.start <= last.end => last.end = last.end.max(region.end),
            _ => merged.push(region),
        }
    }
    merged
}

/// Validate editor-supplied regions and normalize them.
fn checked_regions(regions: Vec<Range<u32>>, limit: u32) -> Result<Vec<Range<u32>>, EditError> {
    for region in &regions {
        if region.start >= region.end {
            return Err(EditError::EmptyRegion { start: region.start });
        }
        if region.end > limit {
            return Err(EditError::RegionOutOfBounds { region: region.clone(), limit });
        }
    }
    Ok(sanitize(&regions, limit))
}

/// Split `extra` pixels between regions proportionally to their length.
///
/// Every region gets its exact share rounded down; the remaining pixels go to
/// the regions with the largest fractional share, earlier regions first on a
/// tie. The shares always sum to `extra`.
fn share(regions: &[Range<u32>], extra: u64) -> Vec<u64> {
    let total: u64 = regions.iter().map(|r| (r.end - r.start) as u64).sum();
    if total == 0 {
        return vec![0; regions.len()];
    }
    let mut shares: Vec<u64> = regions
        .iter()
        .map(|r| extra * (r.end - r.start) as u64 / total)
        .collect();
    let mut left = extra - shares.iter().sum::<u64>();
    let fraction = |i: usize| (extra * (regions[i].end - regions[i].start) as u64) % total;
    let mut order: Vec<usize> = (0..regions.len()).collect();
    order.sort_by(|&a, &b| fraction(b).cmp(&fraction(a)).then(a.cmp(&b)));
    for i in order {
        if left == 0 {
            break;
        }
        shares[i] += 1;
        left -= 1;
    }
    shares
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLACK: [u8; 4] = [0, 0, 0, 255];

    fn image(width: u32, height: u32) -> Vec<u8> {
        vec![0u8; width as usize * height as usize * 4]
    }

    fn put_px(rgba: &mut [u8], width: u32, x: u32, y: u32, px: [u8; 4]) {
        let i = (y as usize * width as usize + x as usize) * 4;
        rgba[i..i + 4].copy_from_slice(&px);
    }

    fn mark_row(rgba: &mut [u8], width: u32, y: u32, xs: Range<u32>) {
        for x in xs {
            put_px(rgba, width, x, y, BLACK);
        }
    }

    fn mark_col(rgba: &mut [u8], width: u32, x: u32, ys: Range<u32>) {
        for y in ys {
            put_px(rgba, width, x, y, BLACK);
        }
    }

    /// A realistic 11x11 button: a 3px stretch seam in the middle and 2/1 px
    /// content insets.
    fn button() -> Vec<u8> {
        let mut img = image(11, 11);
        mark_row(&mut img, 11, 0, 4..7);
        mark_col(&mut img, 11, 0, 4..7);
        mark_row(&mut img, 11, 10, 3..9);
        mark_col(&mut img, 11, 10, 3..9);
        img
    }

    #[test]
    fn parses_a_button_nine_patch() {
        let patch = NinePatch::parse(&button(), 11, 11).unwrap();
        assert_eq!(patch.width(), 11);
        assert_eq!(patch.height(), 11);
        assert_eq!(patch.inner_width(), 9);
        assert_eq!(patch.inner_height(), 9);
        assert_eq!(patch.stretch_x(), &[3..6]);
        assert_eq!(patch.stretch_y(), &[3..6]);
        assert_eq!(patch.padding(), Padding { left: 2, top: 2, right: 1, bottom: 1 });
        assert_eq!(patch.content_rect(), Rect { left: 2, top: 2, right: 8, bottom: 8 });
        assert!(!patch.has_warnings(), "unexpected warnings: {:?}", patch.warnings());
    }

    #[test]
    fn multiple_stretch_segments_are_kept_separate() {
        let mut img = image(8, 8);
        mark_row(&mut img, 8, 0, 2..4);
        mark_row(&mut img, 8, 0, 5..7);
        mark_col(&mut img, 8, 0, 2..4);
        mark_col(&mut img, 8, 0, 5..7);
        let patch = NinePatch::parse(&img, 8, 8).unwrap();
        assert_eq!(patch.stretch_x(), &[1..3, 4..6]);
        assert_eq!(patch.stretch_y(), &[1..3, 4..6]);
        assert!(!patch.has_warnings());
    }

    #[test]
    fn bottom_and_right_marks_only_set_padding() {
        let mut img = image(7, 7);
        mark_row(&mut img, 7, 6, 2..5);
        mark_col(&mut img, 7, 6, 2..4);
        let patch = NinePatch::parse(&img, 7, 7).unwrap();
        assert!(patch.stretch_x().is_empty());
        assert!(patch.stretch_y().is_empty());
        assert_eq!(patch.padding(), Padding { left: 1, top: 1, right: 1, bottom: 2 });
        assert_eq!(
            patch.warnings(),
            &[Warning::NoHorizontalStretch, Warning::NoVerticalStretch]
        );
    }

    #[test]
    fn no_marks_warns_and_uses_the_whole_axis() {
        let patch = NinePatch::parse(&image(5, 5), 5, 5).unwrap();
        assert!(patch.stretch_x().is_empty());
        assert!(patch.stretch_y().is_empty());
        assert_eq!(patch.padding(), Padding::ZERO);
        assert_eq!(patch.content_rect(), Rect { left: 0, top: 0, right: 3, bottom: 3 });
        assert!(patch.warnings().contains(&Warning::NoHorizontalStretch));
        assert!(patch.warnings().contains(&Warning::NoVerticalStretch));
    }

    #[test]
    fn bad_patch_pixel_is_reported_and_ignored() {
        let mut img = image(5, 5);
        put_px(&mut img, 5, 2, 0, [255, 0, 0, 255]);
        let patch = NinePatch::parse(&img, 5, 5).unwrap();
        assert!(patch.stretch_x().is_empty());
        assert_eq!(
            patch.warnings().first(),
            Some(&Warning::BadPatchPixel { x: 2, y: 0, rgba: [255, 0, 0, 255] })
        );
    }

    #[test]
    fn semi_transparent_black_is_not_a_mark() {
        let mut img = image(5, 5);
        put_px(&mut img, 5, 1, 0, [0, 0, 0, 128]);
        let patch = NinePatch::parse(&img, 5, 5).unwrap();
        assert!(patch.stretch_x().is_empty());
        assert!(matches!(
            patch.warnings().first(),
            Some(Warning::BadPatchPixel { rgba, .. }) if rgba == &[0, 0, 0, 128]
        ));
    }

    #[test]
    fn transparent_pixels_ignore_their_rgb() {
        let mut img = image(5, 5);
        put_px(&mut img, 5, 2, 0, [255, 128, 0, 0]);
        let patch = NinePatch::parse(&img, 5, 5).unwrap();
        assert!(
            !patch.warnings().iter().any(|w| matches!(w, Warning::BadPatchPixel { .. })),
            "{:?}",
            patch.warnings()
        );
    }

    #[test]
    fn corner_marks_are_reported() {
        let mut img = image(5, 5);
        put_px(&mut img, 5, 0, 0, BLACK);
        put_px(&mut img, 5, 4, 4, BLACK);
        let patch = NinePatch::parse(&img, 5, 5).unwrap();
        assert!(patch
            .warnings()
            .contains(&Warning::CornerMarked { x: 0, y: 0 }));
        assert!(patch
            .warnings()
            .contains(&Warning::CornerMarked { x: 4, y: 4 }));
        // Corners are not stretch marks.
        assert!(patch.stretch_x().is_empty());
        assert!(patch.stretch_y().is_empty());
    }

    #[test]
    fn content_span_ignores_gaps() {
        let mut img = image(10, 10);
        mark_row(&mut img, 10, 9, 2..3);
        mark_row(&mut img, 10, 9, 6..7);
        let patch = NinePatch::parse(&img, 10, 10).unwrap();
        // First mark at inner 1, last at inner 6: span 1..6.
        assert_eq!(patch.padding().left, 1);
        assert_eq!(patch.padding().right, 8 - 6);
        assert_eq!(patch.padding().top, 0);
        assert_eq!(patch.padding().bottom, 0);
    }

    #[test]
    fn length_mismatch_is_reported() {
        let err = NinePatch::parse(&[0; 99], 5, 5).unwrap_err();
        assert_eq!(err, ParseError::LengthMismatch { expected: 100, actual: 99 });
        let text = err.to_string();
        assert!(text.contains("100") && text.contains("99"), "{text}");
    }

    #[test]
    fn empty_dimensions_are_rejected() {
        assert_eq!(NinePatch::parse(&[], 0, 0), Err(ParseError::EmptyImage));
        assert_eq!(NinePatch::parse(&[], 0, 5), Err(ParseError::EmptyImage));
        assert_eq!(NinePatch::parse(&[], 5, 0), Err(ParseError::EmptyImage));
    }

    #[test]
    fn huge_dimensions_do_not_overflow() {
        assert!(NinePatch::parse(&[], u32::MAX, u32::MAX).is_err());
        assert_eq!(
            NinePatch::parse(&[], u32::MAX, 1),
            Err(ParseError::LengthMismatch { expected: u32::MAX as usize * 4, actual: 0 })
        );
    }

    #[test]
    fn every_truncated_prefix_is_an_error_not_a_panic() {
        let full = button();
        for len in 0..full.len() {
            let result = NinePatch::parse(&full[..len], 11, 11);
            assert!(result.is_err(), "prefix of {len} bytes should not parse");
        }
        assert!(NinePatch::parse(&full, 11, 11).is_ok());
    }

    #[test]
    fn arbitrary_bytes_never_panic() {
        // Deterministic pseudo-random buffer.
        let mut state = 0x2545_F491_4F6C_DD1Du64;
        let mut bytes = [0u8; 64];
        for byte in bytes.iter_mut() {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            *byte = state as u8;
        }
        for width in 0..6 {
            for height in 0..6 {
                let _ = NinePatch::parse(&bytes, width, height);
            }
        }
        // A matching buffer is accepted, whatever the colours are.
        assert!(NinePatch::parse(&bytes, 4, 4).is_ok());
    }

    #[test]
    fn tiny_images_are_handled() {
        let patch = NinePatch::parse(&image(1, 1), 1, 1).unwrap();
        assert_eq!(patch.inner_width(), 0);
        assert_eq!(patch.inner_height(), 0);
        assert!(patch.warnings().contains(&Warning::ImageTooSmall));
        assert_eq!(patch.border_image(), vec![0; 4]);
        assert_eq!(patch.compose(&[]).unwrap(), vec![0; 4]);

        let patch = NinePatch::parse(&image(2, 3), 2, 3).unwrap();
        assert_eq!(patch.inner_width(), 0);
        assert_eq!(patch.inner_height(), 1);
        assert!(patch.warnings().contains(&Warning::ImageTooSmall));
    }

    #[test]
    fn border_image_round_trips_stretch_and_padding() {
        let patch = NinePatch::parse(&button(), 11, 11).unwrap();
        let border = patch.border_image();
        assert_eq!(border.len(), 11 * 11 * 4);
        let again = NinePatch::parse(&border, 11, 11).unwrap();
        assert_eq!(again.stretch_x(), patch.stretch_x());
        assert_eq!(again.stretch_y(), patch.stretch_y());
        assert_eq!(again.padding(), patch.padding());
    }

    #[test]
    fn border_image_has_the_image_size() {
        let patch = NinePatch::parse(&button(), 11, 11).unwrap();
        assert_eq!(patch.border_image().len(), (11 * 11 * 4) as usize);
    }

    #[test]
    fn compose_places_the_content() {
        let mut img = image(3, 3);
        mark_row(&mut img, 3, 0, 1..2);
        mark_col(&mut img, 3, 0, 1..2);
        let patch = NinePatch::parse(&img, 3, 3).unwrap();
        let inner = [1u8, 2, 3, 4];
        let composed = patch.compose(&inner).unwrap();
        let i = ((1 * 3) + 1) * 4;
        assert_eq!(&composed[i..i + 4], &inner);
        // The border keeps its mark.
        assert_eq!(&composed[4..8], &BLACK);
    }

    #[test]
    fn compose_rejects_the_wrong_inner_length() {
        let patch = NinePatch::parse(&button(), 11, 11).unwrap();
        assert_eq!(
            patch.compose(&[0; 3]),
            Err(ParseError::LengthMismatch { expected: 9 * 9 * 4, actual: 3 })
        );
        assert!(patch.compose(&vec![0; 9 * 9 * 4]).is_ok());
    }

    #[test]
    fn compose_then_parse_round_trips() {
        let mut img = image(6, 6);
        mark_row(&mut img, 6, 0, 1..5);
        mark_col(&mut img, 6, 0, 1..5);
        let patch = NinePatch::parse(&img, 6, 6).unwrap();
        let inner = vec![7u8; 4 * 4 * 4];
        let full = patch.compose(&inner).unwrap();
        let again = NinePatch::parse(&full, 6, 6).unwrap();
        assert_eq!(again.stretch_x(), &[0..4]);
        assert_eq!(again.stretch_y(), &[0..4]);
    }

    #[test]
    fn map_axis_is_the_identity_at_the_same_size() {
        assert_eq!(map_axis(9, &[3..6], 9), (0..9).collect::<Vec<_>>());
        assert_eq!(map_axis(5, &[], 5), (0..5).collect::<Vec<_>>());
    }

    #[test]
    fn map_axis_repeats_a_stretched_region() {
        assert_eq!(
            map_axis(9, &[3..6], 12),
            vec![0, 1, 2, 3, 3, 4, 4, 5, 5, 6, 7, 8]
        );
    }

    #[test]
    fn map_axis_scales_proportionally_without_regions() {
        assert_eq!(map_axis(10, &[], 5), vec![0, 2, 4, 6, 8]);
    }

    #[test]
    fn map_axis_falls_back_to_proportional_when_target_is_too_small() {
        // Fixed part is 6 pixels, the target only has 5.
        assert_eq!(map_axis(9, &[3..6], 5), vec![0, 1, 3, 5, 7]);
    }

    #[test]
    fn map_axis_splits_extra_pixels_by_length() {
        // Regions of length 2 and 4 share 4 extra pixels as 1 and 3.
        assert_eq!(
            map_axis(10, &[2..4, 6..10], 8),
            vec![0, 1, 2, 4, 5, 6, 7, 8]
        );
    }

    #[test]
    fn map_axis_ignores_invalid_regions() {
        let with_junk = map_axis(9, &[5..2, 0..100, 4..4], 9);
        assert_eq!(with_junk, map_axis(9, &[], 9));
    }

    #[test]
    fn map_axis_handles_zero() {
        assert_eq!(map_axis(0, &[], 5), Vec::<u32>::new());
        assert_eq!(map_axis(5, &[], 0), Vec::<u32>::new());
    }

    #[test]
    fn set_stretch_merges_and_sorts() {
        let mut patch = NinePatch::parse(&button(), 11, 11).unwrap();
        patch.set_stretch_x(vec![6..8, 3..4, 2..6]).unwrap();
        assert_eq!(patch.stretch_x(), &[2..8]);
        patch.set_stretch_y(vec![1..2]).unwrap();
        assert_eq!(patch.stretch_y(), &[1..2]);
    }

    #[test]
    fn set_stretch_rejects_invalid_regions() {
        let mut patch = NinePatch::parse(&button(), 11, 11).unwrap();
        assert_eq!(
            patch.set_stretch_x(vec![5..12]),
            Err(EditError::RegionOutOfBounds { region: 5..12, limit: 9 })
        );
        assert_eq!(
            patch.set_stretch_x(vec![3..3]),
            Err(EditError::EmptyRegion { start: 3 })
        );
        // Rejected edits leave the model unchanged.
        assert_eq!(patch.stretch_x(), &[3..6]);
    }

    #[test]
    fn set_padding_rejects_oversized_insets() {
        let mut patch = NinePatch::parse(&button(), 11, 11).unwrap();
        assert!(matches!(
            patch.set_padding(Padding { left: 5, right: 5, ..Padding::ZERO }),
            Err(EditError::PaddingTooLarge { .. })
        ));
        patch.set_padding(Padding { left: 4, right: 5, top: 0, bottom: 9 }).unwrap();
        assert_eq!(patch.padding(), Padding { left: 4, right: 5, top: 0, bottom: 9 });
    }

    #[test]
    fn summary_mentions_regions_and_padding() {
        let patch = NinePatch::parse(&button(), 11, 11).unwrap();
        let summary = patch.summary();
        assert!(summary.contains("11x11"), "{summary}");
        assert!(summary.contains("1 horizontal stretch"), "{summary}");
        assert!(summary.contains("padding 2,2,1,1"), "{summary}");

        let noisy = NinePatch::parse(&image(5, 5), 5, 5).unwrap();
        assert!(noisy.summary().contains("2 warnings"), "{}", noisy.summary());
    }

    #[test]
    fn warnings_have_messages() {
        assert!(Warning::BadPatchPixel { x: 1, y: 0, rgba: [1, 2, 3, 255] }
            .to_string()
            .contains("#010203FF"));
        assert!(Warning::CornerMarked { x: 0, y: 0 }.to_string().contains("(0, 0)"));
        assert!(Warning::NoHorizontalStretch.to_string().contains("whole width"));
        assert!(Warning::NoVerticalStretch.to_string().contains("whole height"));
        assert!(Warning::ImageTooSmall.to_string().contains("3x3"));
    }

    #[test]
    fn png_chunks_reads_a_well_formed_png() {
        let png = sample_png();
        let chunks = png_chunks(&png).unwrap();
        let kinds: Vec<[u8; 4]> = chunks.iter().map(|c| c.kind).collect();
        assert_eq!(kinds, vec![*b"IHDR", *b"npTc", *b"IEND"]);
        assert_eq!(chunks[1].data, &[9, 8, 7, 6]);
        assert_eq!(nine_patch_chunk(&png), Some(&[9u8, 8, 7, 6][..]));
    }

    #[test]
    fn png_chunks_rejects_a_bad_signature() {
        assert_eq!(png_chunks(&[]), Err(ParseError::NotPng));
        assert_eq!(png_chunks(b"not a png"), Err(ParseError::NotPng));
        let mut png = sample_png();
        png[1] = b'X';
        assert_eq!(png_chunks(&png), Err(ParseError::NotPng));
    }

    #[test]
    fn png_chunks_rejects_truncated_chunks() {
        let png = sample_png();
        // Signature only: no chunks at all.
        assert_eq!(png_chunks(&png[..8]).unwrap(), Vec::new());
        // Every cut that is not exactly after a chunk boundary is an error.
        for cut in 9..png.len() - 1 {
            if let Ok(chunks) = png_chunks(&png[..cut]) {
                assert!(chunks.len() < 3, "cut {cut} unexpectedly complete");
            } else {
                assert!(matches!(
                    png_chunks(&png[..cut]),
                    Err(ParseError::TruncatedChunk { .. })
                ));
            }
        }
        // A length field that runs past the buffer.
        let mut broken = sample_png();
        broken[8..12].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(matches!(
            png_chunks(&broken),
            Err(ParseError::TruncatedChunk { .. })
        ));
    }

    #[test]
    fn nine_patch_chunk_is_absent_for_other_images() {
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        png.extend_from_slice(&0u32.to_be_bytes());
        png.extend_from_slice(b"IEND");
        png.extend_from_slice(&[0, 0, 0, 0]);
        assert_eq!(nine_patch_chunk(&png), None);
        assert_eq!(nine_patch_chunk(b"junk"), None);
    }

    /// A minimal PNG-shaped stream: signature, IHDR, npTc, IEND. The CRC
    /// fields are placeholders - `png_chunks` deliberately does not verify
    /// them.
    fn sample_png() -> Vec<u8> {
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        for (kind, data) in [
            (*b"IHDR", vec![1u8, 2, 3, 4]),
            (*b"npTc", vec![9u8, 8, 7, 6]),
            (*b"IEND", Vec::new()),
        ] {
            png.extend_from_slice(&(data.len() as u32).to_be_bytes());
            png.extend_from_slice(&kind);
            png.extend_from_slice(&data);
            png.extend_from_slice(&[0, 0, 0, 0]);
        }
        png
    }
}
