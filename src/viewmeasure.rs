//! Android View measurement protocol for the layout editor (catalog RS-121).
//!
//! Android never lets a parent ask a child "how big are you?" in plain pixels.
//! Every measurement travels as a [`MeasureSpec`] - a maximum size plus one of
//! three [`Mode`]s - and a parent derives each child's spec from its own spec,
//! its padding, the child's margins and the child's `layout_width` /
//! `layout_height`. This module is the headless half of that contract for the
//! design surface:
//!
//! 1. [`MeasureSpec`] packs a 2-bit mode above a 30-bit size, exactly like
//!    `android.view.View.MeasureSpec`.
//! 2. [`get_child_measure_spec`] reproduces `ViewGroup.getChildMeasureSpec`.
//! 3. [`resolve_size_and_state`] reproduces `View.resolveSizeAndState`, and
//!    [`Measured`] carries the resulting size plus the "too small" state bits.
//! 4. [`measure_tree`] measures a [`View`] tree with `FrameLayout` rules, and
//!    [`measure_and_layout`] also places every box, honouring margins, padding
//!    and `layout_gravity`.
//!
//! # 1. MeasureSpec format
//!
//! A spec is one `u32`:
//!
//! ```text
//! bit 31 30 | bits 29..0
//! mode (2)  | size (30)
//! ```
//!
//! | Mode | Bits | Meaning |
//! |---|---|---|
//! | `UNSPECIFIED` | `00` | The parent imposes no limit; the child picks its size. |
//! | `EXACTLY` | `01` | The child must be exactly the given size. |
//! | `AT_MOST` | `10` | The child may be at most the given size. |
//!
//! Sizes are masked to 30 bits when a spec is built, so no input can spill into
//! the mode field.
//!
//! # 2. Child spec derivation
//!
//! [`get_child_measure_spec`] takes the parent spec, the space already consumed
//! on that axis (parent padding plus the child's margins) and the child's
//! [`Dimension`]:
//!
//! | Child | Parent `EXACTLY` / `AT_MOST` | Parent `UNSPECIFIED` |
//! |---|---|---|
//! | `Fixed(n)` | `EXACTLY n` | `EXACTLY n` |
//! | `MatchParent` | `EXACTLY available` | `UNSPECIFIED 0` |
//! | `WrapContent` | `AT_MOST available` | `UNSPECIFIED 0` |
//!
//! `available` is `parent size - consumed`, saturating at zero.
//!
//! # 3. Attribute value grammar
//!
//! The model is built from [`View`] values, and the string parsers accept the
//! same text Android attributes use:
//!
//! ```text
//! match_parent | fill_parent | wrap_content | 48dp | 1.5dp | 16px | 24
//! visible | invisible | gone
//! center | center_horizontal | center_vertical | top | bottom | left | right
//! start | end | fill | fill_horizontal | fill_vertical      (joined by | or ,)
//! 8dp | 8dp 16dp | 4dp 8dp 2dp 8dp                            (insets shorthand)
//! ```
//!
//! [`Insets::parse`] reads one value as all four sides, two as vertical and
//! horizontal, and four as top right bottom left (CSS order). Lengths accept
//! `dp`, `dip`, `px` and a bare number; `sp`, `pt`, `in` and `mm` are rejected
//! because converting them needs a density or font scale this model does not
//! own.
//!
//! # 4. FrameLayout rules
//!
//! [`measure_tree`] measures a container like `FrameLayout`:
//!
//! 1. Every child that is not `gone` is measured with the child spec above.
//! 2. The container's desired size is the largest child plus its margins, plus
//!    the container's padding; it is then resolved against the parent spec.
//! 3. If more than one child is `match_parent` on either axis, the children are
//!    measured a second time against the resolved container size - the same
//!    second pass `FrameLayout.onMeasure` performs.
//!
//! [`measure_and_layout`] then places children in document order: padding
//! first, then margins, then `layout_gravity` (`center`, `right`/`end`,
//! `bottom`; `start`/`end` swap under [`LayoutDirection::Rtl`]). Later children
//! draw over earlier ones, as in a frame.
//!
//! # Guarantees
//!
//! Everything is `std`-only and has no crate references, so the file compiles
//! and tests on its own as a crate root (`rustc --test src/viewmeasure.rs`).
//! All arithmetic saturates, measured sizes are masked like the platform's, and
//! both passes stop at [`MAX_DEPTH`]; no size, margin, gravity or malformed
//! value can panic the protocol, the measurement or the layout.

use std::fmt;

/// Deepest view nesting the measurement and layout passes follow.
///
/// The root is depth 0. A tree deeper than this is measured and placed only
/// down to the cap, which keeps a pathological tree from exhausting the stack.
pub const MAX_DEPTH: usize = 128;

/// Number of low bits reserved for a size inside a [`MeasureSpec`].
pub const MODE_SHIFT: u32 = 30;

/// The two mode bits of a [`MeasureSpec`].
pub const MODE_MASK: u32 = 0b11 << MODE_SHIFT;

/// Mode bits of [`Mode::Exactly`].
const EXACTLY_BITS: u32 = 0b01 << MODE_SHIFT;

/// Mode bits of [`Mode::AtMost`].
const AT_MOST_BITS: u32 = 0b10 << MODE_SHIFT;

/// Mask for the 24-bit measured size the platform keeps in a measured state.
pub const MEASURED_SIZE_MASK: u32 = 0x00FF_FFFF;

/// Mask for the measured-state bits (the width state sits in the top byte).
pub const MEASURED_STATE_MASK: u32 = 0xFF00_0000;

/// State bit set on an axis when `AT_MOST` forced the view below its wish.
pub const MEASURED_STATE_TOO_SMALL: u32 = 0x0100_0000;

/// Shift between the width state byte and the height state byte.
pub const MEASURED_HEIGHT_STATE_SHIFT: u32 = 16;

// ---------------------------------------------------------------------------
// Mode
// ---------------------------------------------------------------------------

/// The three measurement modes of `android.view.View.MeasureSpec`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mode {
    /// No limit from the parent: the child decides.
    Unspecified,
    /// The child must be exactly the given size.
    Exactly,
    /// The child may be smaller than the given size, never larger.
    AtMost,
}

impl Mode {
    /// Mode encoded by the two high bits of `bits`.
    pub const fn from_bits(bits: u32) -> Mode {
        match bits & MODE_MASK {
            EXACTLY_BITS => Mode::Exactly,
            AT_MOST_BITS => Mode::AtMost,
            _ => Mode::Unspecified,
        }
    }

    /// The two mode bits, already shifted into place.
    pub const fn to_bits(self) -> u32 {
        match self {
            Mode::Unspecified => 0,
            Mode::Exactly => EXACTLY_BITS,
            Mode::AtMost => AT_MOST_BITS,
        }
    }

    /// Name used by the platform: `"UNSPECIFIED"`, `"EXACTLY"`, `"AT_MOST"`.
    pub const fn name(self) -> &'static str {
        match self {
            Mode::Unspecified => "UNSPECIFIED",
            Mode::Exactly => "EXACTLY",
            Mode::AtMost => "AT_MOST",
        }
    }
}

impl fmt::Display for Mode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.name())
    }
}

// ---------------------------------------------------------------------------
// MeasureSpec
// ---------------------------------------------------------------------------

/// A packed measurement request: a 30-bit size and a 2-bit [`Mode`].
///
/// Mirrors `android.view.View.MeasureSpec`. Construction masks the size so it
/// can never corrupt the mode bits; accessors decode the two halves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MeasureSpec(u32);

impl MeasureSpec {
    /// Wrap a raw packed value exactly as stored.
    pub const fn from_raw(raw: u32) -> MeasureSpec {
        MeasureSpec(raw)
    }

    /// A spec of `size` in `mode`; `size` is masked to 30 bits.
    pub const fn new(size: u32, mode: Mode) -> MeasureSpec {
        MeasureSpec((size & !MODE_MASK) | mode.to_bits())
    }

    /// `EXACTLY size`.
    pub const fn exactly(size: u32) -> MeasureSpec {
        MeasureSpec::new(size, Mode::Exactly)
    }

    /// `AT_MOST size`.
    pub const fn at_most(size: u32) -> MeasureSpec {
        MeasureSpec::new(size, Mode::AtMost)
    }

    /// `UNSPECIFIED 0`.
    pub const fn unspecified() -> MeasureSpec {
        MeasureSpec::new(0, Mode::Unspecified)
    }

    /// The packed representation.
    pub const fn raw(self) -> u32 {
        self.0
    }

    /// The mode half.
    pub const fn mode(self) -> Mode {
        Mode::from_bits(self.0)
    }

    /// The size half, in dp.
    pub const fn size(self) -> u32 {
        self.0 & !MODE_MASK
    }
}

impl fmt::Display for MeasureSpec {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} {}", self.mode().name(), self.size())
    }
}

// ---------------------------------------------------------------------------
// Lengths and dimensions
// ---------------------------------------------------------------------------

/// Parse an Android length into dp.
///
/// `dp`, `dip` and `px` are read as the same number (this model works in dp and
/// leaves density to the renderer), and a bare number is accepted because
/// hand-written snippets often omit the unit. Fractions round to the nearest
/// whole dp. Negative, non-finite, unit-bearing (`sp`, `pt`, `in`, `mm`) and
/// malformed values return `None`.
pub fn parse_length(text: &str) -> Option<u32> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let number = ["dip", "dp", "px"]
        .iter()
        .find_map(|unit| text.strip_suffix(unit))
        .unwrap_or(text)
        .trim();
    let value: f32 = number.parse().ok()?;
    if !value.is_finite() || value < 0.0 {
        return None;
    }
    Some(value.round() as u32)
}

/// How a view asks its parent to size it: `layout_width` / `layout_height`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Dimension {
    /// Fill the space the parent offers (`match_parent` / `fill_parent`).
    MatchParent,
    /// Ask for the content size, clamped to the space offered.
    #[default]
    WrapContent,
    /// Ask for an exact size in dp.
    Fixed(u32),
}

impl Dimension {
    /// Android's numeric layout param for `match_parent`.
    pub const MATCH_PARENT_PARAM: i32 = -1;

    /// Android's numeric layout param for `wrap_content`.
    pub const WRAP_CONTENT_PARAM: i32 = -2;

    /// Parse a layout dimension attribute.
    ///
    /// `match_parent` and its legacy alias `fill_parent` become
    /// [`Dimension::MatchParent`], `wrap_content` becomes
    /// [`Dimension::WrapContent`], and any length accepted by
    /// [`parse_length`] becomes [`Dimension::Fixed`]. Anything else is `None`.
    pub fn parse(text: &str) -> Option<Dimension> {
        match text.trim() {
            "match_parent" | "fill_parent" => Some(Dimension::MatchParent),
            "wrap_content" => Some(Dimension::WrapContent),
            other => parse_length(other).map(Dimension::Fixed),
        }
    }

    /// [`Dimension::parse`] with a fallback for malformed input.
    pub fn parse_or(text: &str, fallback: Dimension) -> Dimension {
        Dimension::parse(text).unwrap_or(fallback)
    }

    /// The Android `LayoutParams` integer: `-1`, `-2` or the fixed size.
    pub fn layout_param(self) -> i32 {
        match self {
            Dimension::MatchParent => Dimension::MATCH_PARENT_PARAM,
            Dimension::WrapContent => Dimension::WRAP_CONTENT_PARAM,
            Dimension::Fixed(size) => size.min(i32::MAX as u32) as i32,
        }
    }

    /// Decode a `LayoutParams` integer; values below `-2` are read as wrap.
    pub fn from_layout_param(param: i32) -> Dimension {
        match param {
            Dimension::MATCH_PARENT_PARAM => Dimension::MatchParent,
            Dimension::WRAP_CONTENT_PARAM => Dimension::WrapContent,
            value if value >= 0 => Dimension::Fixed(value as u32),
            _ => Dimension::WrapContent,
        }
    }
}

// ---------------------------------------------------------------------------
// Insets
// ---------------------------------------------------------------------------

/// Four-sided spacing in dp: padding or margins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Insets {
    pub left: u32,
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
}

impl Insets {
    /// All sides zero.
    pub const ZERO: Insets = Insets {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };

    /// The same value on every side.
    pub const fn uniform(all: u32) -> Insets {
        Insets {
            left: all,
            top: all,
            right: all,
            bottom: all,
        }
    }

    /// Explicit sides.
    pub const fn new(left: u32, top: u32, right: u32, bottom: u32) -> Insets {
        Insets {
            left,
            top,
            right,
            bottom,
        }
    }

    /// `horizontal` on left and right, `vertical` on top and bottom.
    pub const fn symmetric(horizontal: u32, vertical: u32) -> Insets {
        Insets {
            left: horizontal,
            top: vertical,
            right: horizontal,
            bottom: vertical,
        }
    }

    /// Left plus right, saturating.
    pub const fn horizontal(self) -> u32 {
        self.left.saturating_add(self.right)
    }

    /// Top plus bottom, saturating.
    pub const fn vertical(self) -> u32 {
        self.top.saturating_add(self.bottom)
    }

    /// True when all four sides are zero.
    pub const fn is_zero(self) -> bool {
        self.left == 0 && self.top == 0 && self.right == 0 && self.bottom == 0
    }

    /// Parse a compact inset shorthand of one, two or four lengths.
    ///
    /// ```text
    /// 8dp                     all four sides
    /// 8dp 16dp                vertical horizontal
    /// 4dp 8dp 2dp 8dp         top right bottom left (CSS order)
    /// ```
    ///
    /// Returns `None` when a count other than 1, 2 or 4 is given or any token
    /// is not a valid length.
    pub fn parse(text: &str) -> Option<Insets> {
        let values: Vec<u32> = text
            .split_whitespace()
            .map(parse_length)
            .collect::<Option<Vec<u32>>>()?;
        match values.as_slice() {
            [all] => Some(Insets::uniform(*all)),
            [vertical, horizontal] => Some(Insets::symmetric(*horizontal, *vertical)),
            [top, right, bottom, left] => Some(Insets::new(*left, *top, *right, *bottom)),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Rect
// ---------------------------------------------------------------------------

/// An integer rectangle in dp, in parent coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    /// The empty rectangle at the origin.
    pub const ZERO: Rect = Rect {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };

    /// An explicit rectangle.
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
        Rect {
            left,
            top,
            right,
            bottom,
        }
    }

    /// Width clamped to at least zero.
    pub fn width(&self) -> u32 {
        self.right.saturating_sub(self.left).max(0) as u32
    }

    /// Height clamped to at least zero.
    pub fn height(&self) -> u32 {
        self.bottom.saturating_sub(self.top).max(0) as u32
    }

    /// True when `(x, y)` is inside - left/top inclusive, right/bottom exclusive.
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }

    /// The same rectangle moved by `(dx, dy)`, saturating.
    pub fn offset(&self, dx: i32, dy: i32) -> Rect {
        Rect {
            left: self.left.saturating_add(dx),
            top: self.top.saturating_add(dy),
            right: self.right.saturating_add(dx),
            bottom: self.bottom.saturating_add(dy),
        }
    }
}

// ---------------------------------------------------------------------------
// Gravity
// ---------------------------------------------------------------------------

/// How a child is aligned inside its parent: a small flag set.
///
/// Parsed from the text Android uses for `android:layout_gravity` (see the
/// module docs). `START` and `END` are direction-relative; every other flag is
/// absolute. Unknown tokens are ignored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Gravity(u32);

impl Gravity {
    pub const NONE: Gravity = Gravity(0);
    pub const LEFT: Gravity = Gravity(1 << 0);
    pub const RIGHT: Gravity = Gravity(1 << 1);
    pub const CENTER_HORIZONTAL: Gravity = Gravity(1 << 2);
    pub const START: Gravity = Gravity(1 << 3);
    pub const END: Gravity = Gravity(1 << 4);
    pub const TOP: Gravity = Gravity(1 << 5);
    pub const BOTTOM: Gravity = Gravity(1 << 6);
    pub const CENTER_VERTICAL: Gravity = Gravity(1 << 7);
    pub const FILL_HORIZONTAL: Gravity = Gravity(1 << 8);
    pub const FILL_VERTICAL: Gravity = Gravity(1 << 9);
    pub const CENTER: Gravity = Gravity((1 << 2) | (1 << 7));
    pub const FILL: Gravity = Gravity((1 << 8) | (1 << 9));

    /// The raw flag bits.
    pub const fn bits(self) -> u32 {
        self.0
    }

    /// True when no flag is set.
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// True when every flag of `other` is also in `self`.
    pub const fn contains(self, other: Gravity) -> bool {
        self.0 & other.0 == other.0
    }

    /// Both flag sets.
    pub const fn union(self, other: Gravity) -> Gravity {
        Gravity(self.0 | other.0)
    }

    /// Parse `center|bottom`, `center`, `end`, ... - `|` or `,` separated.
    ///
    /// Tokens are trimmed and matched case-insensitively. A token that is not
    /// a known gravity is skipped, never an error.
    pub fn parse(text: &str) -> Gravity {
        let mut gravity = Gravity::NONE;
        for token in text.split(|character: char| character == '|' || character == ',') {
            let token = token.trim().to_ascii_lowercase();
            let flag = match token.as_str() {
                "left" => Gravity::LEFT,
                "right" => Gravity::RIGHT,
                "start" => Gravity::START,
                "end" => Gravity::END,
                "center_horizontal" => Gravity::CENTER_HORIZONTAL,
                "center_vertical" => Gravity::CENTER_VERTICAL,
                "center" => Gravity::CENTER,
                "top" => Gravity::TOP,
                "bottom" => Gravity::BOTTOM,
                "fill" => Gravity::FILL,
                "fill_horizontal" => Gravity::FILL_HORIZONTAL,
                "fill_vertical" => Gravity::FILL_VERTICAL,
                _ => Gravity::NONE,
            };
            gravity = gravity.union(flag);
        }
        gravity
    }

    /// Resolve `START`/`END` into `LEFT`/`RIGHT` for `direction`.
    ///
    /// Flags that are already absolute are returned unchanged. Both relative
    /// flags may be present; each is mapped independently.
    pub fn absolute(self, direction: LayoutDirection) -> Gravity {
        if !self.contains(Gravity::START) && !self.contains(Gravity::END) {
            return self;
        }
        let mut absolute = Gravity(self.0 & !(Gravity::START.0 | Gravity::END.0));
        let start = self.contains(Gravity::START);
        let end = self.contains(Gravity::END);
        match direction {
            LayoutDirection::Ltr => {
                if start {
                    absolute = absolute.union(Gravity::LEFT);
                }
                if end {
                    absolute = absolute.union(Gravity::RIGHT);
                }
            }
            LayoutDirection::Rtl => {
                if start {
                    absolute = absolute.union(Gravity::RIGHT);
                }
                if end {
                    absolute = absolute.union(Gravity::LEFT);
                }
            }
        }
        absolute
    }
}

impl std::ops::BitOr for Gravity {
    type Output = Gravity;

    fn bitor(self, rhs: Gravity) -> Gravity {
        self.union(rhs)
    }
}

impl std::ops::BitOrAssign for Gravity {
    fn bitor_assign(&mut self, rhs: Gravity) {
        *self = self.union(rhs);
    }
}

/// Writing direction used to resolve `start` / `end`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LayoutDirection {
    /// Left to right: `start` is left, `end` is right.
    #[default]
    Ltr,
    /// Right to left: `start` is right, `end` is left.
    Rtl,
}

// ---------------------------------------------------------------------------
// Visibility
// ---------------------------------------------------------------------------

/// `android:visibility`. `gone` views take no space; `invisible` ones do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Visibility {
    /// Measured, laid out and drawn.
    #[default]
    Visible,
    /// Measured and laid out, but not drawn.
    Invisible,
    /// Skipped by measurement and layout entirely.
    Gone,
}

impl Visibility {
    /// Parse the attribute; unknown text falls back to [`Visibility::Visible`].
    pub fn parse(text: &str) -> Visibility {
        match text.trim() {
            "invisible" => Visibility::Invisible,
            "gone" => Visibility::Gone,
            _ => Visibility::Visible,
        }
    }

    /// True for `gone`.
    pub const fn is_gone(self) -> bool {
        matches!(self, Visibility::Gone)
    }

    /// True for anything that still participates in layout (`visible` or
    /// `invisible`).
    pub const fn occupies_space(self) -> bool {
        !self.is_gone()
    }
}

// ---------------------------------------------------------------------------
// Measured result
// ---------------------------------------------------------------------------

/// A measured size plus the platform-style state bits.
///
/// `state` follows `View.getMeasuredState()`: the width state in the top byte
/// and the height state in bits 8..15 (see [`MEASURED_STATE_TOO_SMALL`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Measured {
    pub width: u32,
    pub height: u32,
    pub state: u32,
}

impl Measured {
    /// Zero width, zero height, no state.
    pub const ZERO: Measured = Measured {
        width: 0,
        height: 0,
        state: 0,
    };

    /// The width state byte.
    pub const fn width_state(self) -> u32 {
        self.state & MEASURED_STATE_MASK
    }

    /// The height state, shifted back into the top byte for comparison.
    pub const fn height_state(self) -> u32 {
        (self.state << MEASURED_HEIGHT_STATE_SHIFT) & MEASURED_STATE_MASK
    }

    /// True when either axis was squeezed below its desired size.
    pub const fn too_small(self) -> bool {
        self.width_state() & MEASURED_STATE_TOO_SMALL != 0
            || self.height_state() & MEASURED_STATE_TOO_SMALL != 0
    }
}

/// Size and state produced by [`resolve_size_and_state`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct SizeWithState {
    pub size: u32,
    pub state: u32,
}

// ---------------------------------------------------------------------------
// Core protocol
// ---------------------------------------------------------------------------

/// Derive a child's spec from the parent's, exactly like
/// `ViewGroup.getChildMeasureSpec`.
///
/// `padding` is the space already consumed on this axis: the parent's padding
/// plus the child's margins. `available` is `parent.size() - padding`,
/// saturating at zero.
pub fn get_child_measure_spec(
    parent_spec: MeasureSpec,
    padding: u32,
    child_dimension: Dimension,
) -> MeasureSpec {
    let available = parent_spec.size().saturating_sub(padding);
    match child_dimension {
        Dimension::Fixed(size) => MeasureSpec::exactly(size),
        Dimension::MatchParent => match parent_spec.mode() {
            Mode::Unspecified => MeasureSpec::unspecified(),
            _ => MeasureSpec::exactly(available),
        },
        Dimension::WrapContent => match parent_spec.mode() {
            Mode::Unspecified => MeasureSpec::unspecified(),
            _ => MeasureSpec::at_most(available),
        },
    }
}

/// Clamp `desired` against `spec`, like `View.resolveSize`.
///
/// `EXACTLY` wins, `AT_MOST` clamps, `UNSPECIFIED` keeps the wish.
pub fn resolve_size(desired: u32, spec: MeasureSpec) -> u32 {
    match spec.mode() {
        Mode::Unspecified => desired,
        Mode::AtMost => desired.min(spec.size()),
        Mode::Exactly => spec.size(),
    }
}

/// Clamp `desired` against `spec` and report the state, like
/// `View.resolveSizeAndState`.
///
/// `child_state` is the combined state of the children on this axis (for the
/// height axis, callers first shift the measured state left by
/// [`MEASURED_HEIGHT_STATE_SHIFT`]). `AT_MOST` adds
/// [`MEASURED_STATE_TOO_SMALL`] when the wish had to be cut; `EXACTLY` never
/// does, because the parent's size is not the child's failure.
pub fn resolve_size_and_state(
    desired: u32,
    spec: MeasureSpec,
    child_state: u32,
) -> SizeWithState {
    let mut state = child_state & MEASURED_STATE_MASK;
    let size = match spec.mode() {
        Mode::Unspecified => desired,
        Mode::AtMost => {
            let size = desired.min(spec.size());
            if size < desired {
                state |= MEASURED_STATE_TOO_SMALL;
            }
            size
        }
        Mode::Exactly => spec.size(),
    };
    SizeWithState {
        size: size & MEASURED_SIZE_MASK,
        state,
    }
}

/// Merge two measured states, keeping both the width and height fields.
pub fn combine_measured_states(current: u32, next: u32) -> u32 {
    (current | next)
        & (MEASURED_STATE_MASK | (MEASURED_STATE_MASK >> MEASURED_HEIGHT_STATE_SHIFT))
}

/// Pack per-axis states into one [`Measured::state`].
fn pack_state(width_state: u32, height_state: u32) -> u32 {
    (width_state & MEASURED_STATE_MASK)
        | ((height_state >> MEASURED_HEIGHT_STATE_SHIFT)
            & (MEASURED_STATE_MASK >> MEASURED_HEIGHT_STATE_SHIFT))
}

// ---------------------------------------------------------------------------
// View tree
// ---------------------------------------------------------------------------

/// One view in the layout model: a tag, layout params and children.
///
/// All sizes are dp. A view with no children is a leaf and reports
/// `intrinsic_width` / `intrinsic_height` as its content size; a container
/// measures its children like `FrameLayout` and ignores its own intrinsic size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    /// XML tag or class, e.g. `FrameLayout`, `TextView`.
    pub tag: String,
    /// View id, e.g. `@+id/title` or a bare `title`.
    pub id: String,
    pub visibility: Visibility,
    pub width: Dimension,
    pub height: Dimension,
    pub margin: Insets,
    pub padding: Insets,
    /// How this view is aligned inside its parent.
    pub layout_gravity: Gravity,
    /// Content width of a leaf, before padding.
    pub intrinsic_width: u32,
    /// Content height of a leaf, before padding.
    pub intrinsic_height: u32,
    /// Child views in document order.
    pub children: Vec<View>,
}

impl Default for View {
    fn default() -> Self {
        View {
            tag: String::new(),
            id: String::new(),
            visibility: Visibility::Visible,
            width: Dimension::WrapContent,
            height: Dimension::WrapContent,
            margin: Insets::ZERO,
            padding: Insets::ZERO,
            layout_gravity: Gravity::NONE,
            intrinsic_width: 0,
            intrinsic_height: 0,
            children: Vec::new(),
        }
    }
}

impl View {
    /// A visible, wrap-content view with `tag` and no children.
    pub fn new(tag: &str) -> View {
        View {
            tag: tag.to_string(),
            ..View::default()
        }
    }

    /// Set the view id.
    pub fn with_id(mut self, id: &str) -> View {
        self.id = id.to_string();
        self
    }

    /// Set `layout_width` and `layout_height`.
    pub fn with_size(mut self, width: Dimension, height: Dimension) -> View {
        self.width = width;
        self.height = height;
        self
    }

    /// Set the four margins.
    pub fn with_margin(mut self, margin: Insets) -> View {
        self.margin = margin;
        self
    }

    /// Set the four paddings.
    pub fn with_padding(mut self, padding: Insets) -> View {
        self.padding = padding;
        self
    }

    /// Set `layout_gravity`.
    pub fn with_layout_gravity(mut self, gravity: Gravity) -> View {
        self.layout_gravity = gravity;
        self
    }

    /// Set `android:visibility`.
    pub fn with_visibility(mut self, visibility: Visibility) -> View {
        self.visibility = visibility;
        self
    }

    /// Set the leaf content size.
    pub fn with_intrinsic(mut self, width: u32, height: u32) -> View {
        self.intrinsic_width = width;
        self.intrinsic_height = height;
        self
    }

    /// Append one child.
    pub fn with_child(mut self, child: View) -> View {
        self.children.push(child);
        self
    }

    /// True when this view has children.
    pub fn is_container(&self) -> bool {
        !self.children.is_empty()
    }

    /// Find the view with `id`, breadth-first and iteratively.
    ///
    /// Returns `None` when no view matches. The first match in document order
    /// wins; ids are compared as written.
    pub fn find(&self, id: &str) -> Option<&View> {
        let mut stack: Vec<&View> = vec![self];
        while let Some(view) = stack.pop() {
            if view.id == id {
                return Some(view);
            }
            stack.extend(view.children.iter());
        }
        None
    }
}

// ---------------------------------------------------------------------------
// Measured tree
// ---------------------------------------------------------------------------

/// The measurement result of one view and its measured children.
///
/// The children list keeps document order and includes `gone` children (as
/// [`Measured::ZERO`] nodes with no children of their own), so indices still
/// line up with the source [`View`] tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeasuredTree {
    pub tag: String,
    pub id: String,
    pub visibility: Visibility,
    pub measured: Measured,
    pub children: Vec<MeasuredTree>,
}

impl MeasuredTree {
    /// A zero-sized node for a view that is skipped entirely.
    fn gone(view: &View) -> MeasuredTree {
        MeasuredTree {
            tag: view.tag.clone(),
            id: view.id.clone(),
            visibility: view.visibility,
            measured: Measured::ZERO,
            children: Vec::new(),
        }
    }

    /// Find a measured node by id, iteratively.
    pub fn find(&self, id: &str) -> Option<&MeasuredTree> {
        let mut stack: Vec<&MeasuredTree> = vec![self];
        while let Some(node) = stack.pop() {
            if node.id == id {
                return Some(node);
            }
            stack.extend(node.children.iter());
        }
        None
    }
}

/// Measure `view` and return only the root result.
pub fn measure(view: &View, width_spec: MeasureSpec, height_spec: MeasureSpec) -> Measured {
    measure_tree(view, width_spec, height_spec).measured
}

/// Measure `view` and every child, following `FrameLayout` rules.
///
/// See the module docs for the three steps; the result is a tree that mirrors
/// the input (with `gone` subtrees truncated).
pub fn measure_tree(
    view: &View,
    width_spec: MeasureSpec,
    height_spec: MeasureSpec,
) -> MeasuredTree {
    measure_inner(view, width_spec, height_spec, 0)
}

fn measure_inner(
    view: &View,
    width_spec: MeasureSpec,
    height_spec: MeasureSpec,
    depth: usize,
) -> MeasuredTree {
    if view.visibility.is_gone() {
        return MeasuredTree::gone(view);
    }

    if view.children.is_empty() || depth >= MAX_DEPTH {
        let desired_width = view.intrinsic_width.saturating_add(view.padding.horizontal());
        let desired_height = view.intrinsic_height.saturating_add(view.padding.vertical());
        let width = resolve_size_and_state(desired_width, width_spec, 0);
        let height = resolve_size_and_state(desired_height, height_spec, 0);
        return MeasuredTree {
            tag: view.tag.clone(),
            id: view.id.clone(),
            visibility: view.visibility,
            measured: Measured {
                width: width.size,
                height: height.size,
                state: pack_state(width.state, height.state),
            },
            children: Vec::new(),
        };
    }

    let padding_width = view.padding.horizontal();
    let padding_height = view.padding.vertical();
    let mut max_width = 0u32;
    let mut max_height = 0u32;
    let mut child_state = 0u32;
    let mut specs: Vec<(MeasureSpec, MeasureSpec)> = Vec::with_capacity(view.children.len());
    let mut measured_children: Vec<MeasuredTree> = Vec::with_capacity(view.children.len());
    let mut match_parent_count = 0usize;

    for child in &view.children {
        if child.visibility.is_gone() {
            specs.push((width_spec, height_spec));
            measured_children.push(MeasuredTree::gone(child));
            continue;
        }
        let child_width_spec = get_child_measure_spec(
            width_spec,
            padding_width.saturating_add(child.margin.horizontal()),
            child.width,
        );
        let child_height_spec = get_child_measure_spec(
            height_spec,
            padding_height.saturating_add(child.margin.vertical()),
            child.height,
        );
        let measured = measure_inner(child, child_width_spec, child_height_spec, depth + 1);
        max_width = max_width.max(measured.measured.width.saturating_add(child.margin.horizontal()));
        max_height = max_height.max(measured.measured.height.saturating_add(child.margin.vertical()));
        child_state = combine_measured_states(child_state, measured.measured.state);
        if child.width == Dimension::MatchParent || child.height == Dimension::MatchParent {
            match_parent_count += 1;
        }
        specs.push((child_width_spec, child_height_spec));
        measured_children.push(measured);
    }

    let width = resolve_size_and_state(
        max_width.saturating_add(padding_width),
        width_spec,
        child_state,
    );
    let height = resolve_size_and_state(
        max_height.saturating_add(padding_height),
        height_spec,
        child_state << MEASURED_HEIGHT_STATE_SHIFT,
    );

    // FrameLayout's second pass: once the frame has a final size, a
    // match_parent child that shared the frame with another child is
    // re-measured against that size instead of the parent's offer.
    if match_parent_count > 1 {
        for (index, child) in view.children.iter().enumerate() {
            if child.visibility.is_gone() {
                continue;
            }
            let (mut child_width_spec, mut child_height_spec) = specs[index];
            if child.width == Dimension::MatchParent && width_spec.mode() != Mode::Unspecified {
                let available = width
                    .size
                    .saturating_sub(padding_width.saturating_add(child.margin.horizontal()));
                child_width_spec = MeasureSpec::exactly(available);
            }
            if child.height == Dimension::MatchParent && height_spec.mode() != Mode::Unspecified {
                let available = height
                    .size
                    .saturating_sub(padding_height.saturating_add(child.margin.vertical()));
                child_height_spec = MeasureSpec::exactly(available);
            }
            if (child_width_spec, child_height_spec) != specs[index] {
                measured_children[index] =
                    measure_inner(child, child_width_spec, child_height_spec, depth + 1);
            }
        }
    }

    MeasuredTree {
        tag: view.tag.clone(),
        id: view.id.clone(),
        visibility: view.visibility,
        measured: Measured {
            width: width.size,
            height: height.size,
            state: pack_state(width.state, height.state),
        },
        children: measured_children,
    }
}

// ---------------------------------------------------------------------------
// Layout pass
// ---------------------------------------------------------------------------

/// The laid-out result of one view: final bounds plus placed children.
///
/// `bounds` is in the coordinate space of the root passed to [`layout`], and
/// `content` is `bounds` minus padding. A `gone` view appears as an empty
/// rectangle with no children.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placed {
    pub tag: String,
    pub id: String,
    pub visibility: Visibility,
    pub bounds: Rect,
    pub content: Rect,
    pub measured: Measured,
    pub children: Vec<Placed>,
}

impl Placed {
    fn gone(view: &View) -> Placed {
        Placed {
            tag: view.tag.clone(),
            id: view.id.clone(),
            visibility: view.visibility,
            bounds: Rect::ZERO,
            content: Rect::ZERO,
            measured: Measured::ZERO,
            children: Vec::new(),
        }
    }

    /// Find a placed node by id, iteratively.
    pub fn find(&self, id: &str) -> Option<&Placed> {
        let mut stack: Vec<&Placed> = vec![self];
        while let Some(node) = stack.pop() {
            if node.id == id {
                return Some(node);
            }
            stack.extend(node.children.iter());
        }
        None
    }
}

/// Horizontal alignment decided by a [`Gravity`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Horizontal {
    Left,
    Center,
    Right,
}

/// Vertical alignment decided by a [`Gravity`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Vertical {
    Top,
    Center,
    Bottom,
}

fn horizontal(gravity: Gravity, direction: LayoutDirection) -> Horizontal {
    let gravity = gravity.absolute(direction);
    let left = gravity.contains(Gravity::LEFT);
    let right = gravity.contains(Gravity::RIGHT);
    if right && !left {
        Horizontal::Right
    } else if gravity.contains(Gravity::CENTER_HORIZONTAL) && !left && !right {
        Horizontal::Center
    } else {
        Horizontal::Left
    }
}

fn vertical(gravity: Gravity) -> Vertical {
    let top = gravity.contains(Gravity::TOP);
    let bottom = gravity.contains(Gravity::BOTTOM);
    if bottom && !top {
        Vertical::Bottom
    } else if gravity.contains(Gravity::CENTER_VERTICAL) && !top && !bottom {
        Vertical::Center
    } else {
        Vertical::Top
    }
}

/// Offset of a child inside an `available`-wide box, after margins.
fn horizontal_offset(
    available: u32,
    child: u32,
    margin_start: u32,
    margin_end: u32,
    alignment: Horizontal,
) -> i64 {
    let available = i64::from(available);
    let child = i64::from(child);
    let start = i64::from(margin_start);
    let end = i64::from(margin_end);
    match alignment {
        Horizontal::Left => start,
        Horizontal::Right => available - child - end,
        Horizontal::Center => {
            let free = (available - child - start - end).max(0);
            start + free.div_euclid(2)
        }
    }
}

/// Offset of a child inside an `available`-tall box, after margins.
fn vertical_offset(
    available: u32,
    child: u32,
    margin_top: u32,
    margin_bottom: u32,
    alignment: Vertical,
) -> i64 {
    let available = i64::from(available);
    let child = i64::from(child);
    let start = i64::from(margin_top);
    let end = i64::from(margin_bottom);
    match alignment {
        Vertical::Top => start,
        Vertical::Bottom => available - child - end,
        Vertical::Center => {
            let free = (available - child - start - end).max(0);
            start + free.div_euclid(2)
        }
    }
}

/// Convert dp to `i32`, saturating instead of wrapping.
fn dp_to_i32(dp: u32) -> i32 {
    i32::try_from(dp).unwrap_or(i32::MAX)
}

/// Convert an `i64` offset to `i32`, saturating instead of wrapping.
fn offset_to_i32(offset: i64) -> i32 {
    offset.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

/// Place a measured tree at `(left, top)`.
///
/// The tree is expected to come from [`measure_tree`] for the same `view`; a
/// mismatched or truncated tree is tolerated (values are used as given and
/// missing children are skipped) rather than panicking.
pub fn layout(
    view: &View,
    measured: &MeasuredTree,
    left: i32,
    top: i32,
    direction: LayoutDirection,
) -> Placed {
    layout_inner(view, measured, left, top, direction, 0)
}

fn layout_inner(
    view: &View,
    measured: &MeasuredTree,
    left: i32,
    top: i32,
    direction: LayoutDirection,
    depth: usize,
) -> Placed {
    let width = dp_to_i32(measured.measured.width);
    let height = dp_to_i32(measured.measured.height);
    let bounds = Rect::new(
        left,
        top,
        left.saturating_add(width),
        top.saturating_add(height),
    );
    let content = Rect::new(
        bounds.left.saturating_add(dp_to_i32(view.padding.left)),
        bounds.top.saturating_add(dp_to_i32(view.padding.top)),
        bounds.right.saturating_sub(dp_to_i32(view.padding.right)),
        bounds.bottom.saturating_sub(dp_to_i32(view.padding.bottom)),
    );

    let mut children = Vec::new();
    for (index, child) in view.children.iter().enumerate() {
        if child.visibility.is_gone() {
            children.push(Placed::gone(child));
            continue;
        }
        let child_measured = match measured.children.get(index) {
            Some(node) => node,
            None => continue,
        };
        if depth >= MAX_DEPTH {
            children.push(Placed {
                tag: child.tag.clone(),
                id: child.id.clone(),
                visibility: child.visibility,
                bounds: Rect::ZERO,
                content: Rect::ZERO,
                measured: child_measured.measured,
                children: Vec::new(),
            });
            continue;
        }
        let dx = horizontal_offset(
            content.width(),
            child_measured.measured.width,
            child.margin.left,
            child.margin.right,
            horizontal(child.layout_gravity, direction),
        );
        let dy = vertical_offset(
            content.height(),
            child_measured.measured.height,
            child.margin.top,
            child.margin.bottom,
            vertical(child.layout_gravity),
        );
        let child_left = offset_to_i32(i64::from(content.left).saturating_add(dx));
        let child_top = offset_to_i32(i64::from(content.top).saturating_add(dy));
        children.push(layout_inner(
            child,
            child_measured,
            child_left,
            child_top,
            direction,
            depth + 1,
        ));
    }

    Placed {
        tag: view.tag.clone(),
        id: view.id.clone(),
        visibility: view.visibility,
        bounds,
        content,
        measured: measured.measured,
        children,
    }
}

/// Measure and place `view` in one call, starting at the origin.
pub fn measure_and_layout(
    view: &View,
    width_spec: MeasureSpec,
    height_spec: MeasureSpec,
    direction: LayoutDirection,
) -> Placed {
    let measured = measure_tree(view, width_spec, height_spec);
    layout(view, &measured, 0, 0, direction)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(width: Dimension, height: Dimension) -> View {
        View::new("FrameLayout").with_size(width, height)
    }

    fn leaf(width: u32, height: u32) -> View {
        View::new("View").with_intrinsic(width, height)
    }

    fn exactly(width: u32, height: u32) -> (MeasureSpec, MeasureSpec) {
        (MeasureSpec::exactly(width), MeasureSpec::exactly(height))
    }

    // -- MeasureSpec -------------------------------------------------------

    #[test]
    fn measure_spec_packs_mode_and_size() {
        let spec = MeasureSpec::new(1080, Mode::Exactly);
        assert_eq!(spec.mode(), Mode::Exactly);
        assert_eq!(spec.size(), 1080);
        assert_eq!(spec.raw() >> MODE_SHIFT, 0b01);
    }

    #[test]
    fn measure_spec_masks_size_to_thirty_bits() {
        let spec = MeasureSpec::new(u32::MAX, Mode::AtMost);
        assert_eq!(spec.mode(), Mode::AtMost);
        assert_eq!(spec.size(), u32::MAX & !MODE_MASK);
    }

    #[test]
    fn measure_spec_constructors_and_accessors() {
        assert_eq!(MeasureSpec::exactly(300).raw(), (1 << MODE_SHIFT) | 300);
        assert_eq!(MeasureSpec::at_most(300).raw(), (2 << MODE_SHIFT) | 300);
        assert_eq!(MeasureSpec::unspecified().mode(), Mode::Unspecified);
        assert_eq!(MeasureSpec::unspecified().size(), 0);
        let raw = MeasureSpec::exactly(42).raw();
        assert_eq!(MeasureSpec::from_raw(raw), MeasureSpec::exactly(42));
        assert_eq!(format!("{}", MeasureSpec::at_most(7)), "AT_MOST 7");
    }

    #[test]
    fn mode_bits_roundtrip() {
        for mode in [Mode::Unspecified, Mode::Exactly, Mode::AtMost] {
            assert_eq!(Mode::from_bits(mode.to_bits()), mode);
        }
        // Mode 3 is not assigned: it decodes as UNSPECIFIED, never a panic.
        assert_eq!(Mode::from_bits(0b11 << MODE_SHIFT), Mode::Unspecified);
    }

    #[test]
    fn mode_names() {
        assert_eq!(Mode::Unspecified.name(), "UNSPECIFIED");
        assert_eq!(Mode::Exactly.name(), "EXACTLY");
        assert_eq!(Mode::AtMost.name(), "AT_MOST");
        assert_eq!(format!("{}", Mode::Exactly), "EXACTLY");
    }

    // -- Dimension and lengths ---------------------------------------------

    #[test]
    fn dimension_parses_layout_params() {
        assert_eq!(Dimension::parse("match_parent"), Some(Dimension::MatchParent));
        assert_eq!(Dimension::parse("fill_parent"), Some(Dimension::MatchParent));
        assert_eq!(Dimension::parse("wrap_content"), Some(Dimension::WrapContent));
        assert_eq!(Dimension::parse("48dp"), Some(Dimension::Fixed(48)));
        assert_eq!(Dimension::parse(" 1.5dp "), Some(Dimension::Fixed(2)));
        assert_eq!(Dimension::parse("nonsense"), None);
        assert_eq!(
            Dimension::parse_or("nonsense", Dimension::WrapContent),
            Dimension::WrapContent
        );
    }

    #[test]
    fn dimension_layout_param_roundtrip() {
        assert_eq!(Dimension::MatchParent.layout_param(), -1);
        assert_eq!(Dimension::WrapContent.layout_param(), -2);
        assert_eq!(Dimension::Fixed(12).layout_param(), 12);
        for dimension in [
            Dimension::MatchParent,
            Dimension::WrapContent,
            Dimension::Fixed(0),
            Dimension::Fixed(320),
        ] {
            assert_eq!(Dimension::from_layout_param(dimension.layout_param()), dimension);
        }
        assert_eq!(Dimension::from_layout_param(-9), Dimension::WrapContent);
    }

    #[test]
    fn parse_length_units() {
        assert_eq!(parse_length("16dp"), Some(16));
        assert_eq!(parse_length("16dip"), Some(16));
        assert_eq!(parse_length("12px"), Some(12));
        assert_eq!(parse_length("7"), Some(7));
        assert_eq!(parse_length("1.5dp"), Some(2));
        assert_eq!(parse_length(" 8dp "), Some(8));
        assert_eq!(parse_length("0"), Some(0));
    }

    #[test]
    fn parse_length_rejects_invalid() {
        assert_eq!(parse_length("-4dp"), None);
        assert_eq!(parse_length("12sp"), None);
        assert_eq!(parse_length("2in"), None);
        assert_eq!(parse_length("abc"), None);
        assert_eq!(parse_length(""), None);
        assert_eq!(parse_length("infdp"), None);
    }

    // -- Insets ------------------------------------------------------------

    #[test]
    fn insets_parse_shorthands() {
        assert_eq!(Insets::parse("8dp"), Some(Insets::uniform(8)));
        assert_eq!(
            Insets::parse("8dp 16dp"),
            Some(Insets::symmetric(16, 8)),
            "two values are vertical then horizontal"
        );
        assert_eq!(
            Insets::parse("4dp 8dp 2dp 16dp"),
            Some(Insets::new(16, 4, 8, 2)),
            "four values are top right bottom left"
        );
        assert_eq!(Insets::parse(""), None);
        assert_eq!(Insets::parse("1dp 2dp 3dp"), None);
        assert_eq!(Insets::parse("1dp bogus"), None);
    }

    #[test]
    fn insets_saturate() {
        let insets = Insets::new(u32::MAX, u32::MAX, 1, 1);
        assert_eq!(insets.horizontal(), u32::MAX);
        assert_eq!(insets.vertical(), u32::MAX);
        assert!(Insets::ZERO.is_zero());
        assert!(!insets.is_zero());
    }

    // -- Gravity -----------------------------------------------------------

    #[test]
    fn gravity_parse_tokens() {
        let gravity = Gravity::parse("center|bottom");
        assert!(gravity.contains(Gravity::CENTER_HORIZONTAL));
        assert!(gravity.contains(Gravity::CENTER_VERTICAL));
        assert!(gravity.contains(Gravity::BOTTOM));
        assert_eq!(Gravity::parse("TOP, End"), Gravity::TOP | Gravity::END);
        assert_eq!(Gravity::parse("middle"), Gravity::NONE);
        assert_eq!(Gravity::parse(""), Gravity::NONE);
    }

    #[test]
    fn gravity_start_end_follow_direction() {
        assert!(Gravity::START
            .absolute(LayoutDirection::Ltr)
            .contains(Gravity::LEFT));
        assert!(Gravity::START
            .absolute(LayoutDirection::Rtl)
            .contains(Gravity::RIGHT));
        assert!(Gravity::END
            .absolute(LayoutDirection::Ltr)
            .contains(Gravity::RIGHT));
        assert!(Gravity::END
            .absolute(LayoutDirection::Rtl)
            .contains(Gravity::LEFT));
    }

    #[test]
    fn gravity_absolute_leaves_plain_flags() {
        assert_eq!(Gravity::LEFT.absolute(LayoutDirection::Rtl), Gravity::LEFT);
        assert_eq!(Gravity::CENTER.absolute(LayoutDirection::Rtl), Gravity::CENTER);
    }

    // -- Visibility and Rect ----------------------------------------------

    #[test]
    fn visibility_parse() {
        assert_eq!(Visibility::parse("visible"), Visibility::Visible);
        assert_eq!(Visibility::parse("invisible"), Visibility::Invisible);
        assert_eq!(Visibility::parse(" gone "), Visibility::Gone);
        assert_eq!(Visibility::parse("nope"), Visibility::Visible);
        assert!(Visibility::Gone.is_gone());
        assert!(!Visibility::Gone.occupies_space());
        assert!(Visibility::Invisible.occupies_space());
    }

    #[test]
    fn rect_geometry() {
        let rect = Rect::new(10, 20, 40, 60);
        assert_eq!(rect.width(), 30);
        assert_eq!(rect.height(), 40);
        assert!(rect.contains(10, 20));
        assert!(rect.contains(39, 59));
        assert!(!rect.contains(40, 60));
        assert_eq!(rect.offset(5, -5), Rect::new(15, 15, 45, 55));
        assert_eq!(Rect::new(10, 10, 5, 5).width(), 0);
        assert_eq!(Rect::ZERO.width(), 0);
    }

    // -- Child specs -------------------------------------------------------

    #[test]
    fn child_spec_for_fixed_child() {
        for parent in [MeasureSpec::exactly(100), MeasureSpec::at_most(100), MeasureSpec::unspecified()] {
            assert_eq!(
                get_child_measure_spec(parent, 10, Dimension::Fixed(48)),
                MeasureSpec::exactly(48)
            );
        }
    }

    #[test]
    fn child_spec_for_match_parent() {
        assert_eq!(
            get_child_measure_spec(MeasureSpec::exactly(100), 10, Dimension::MatchParent),
            MeasureSpec::exactly(90)
        );
        assert_eq!(
            get_child_measure_spec(MeasureSpec::at_most(100), 10, Dimension::MatchParent),
            MeasureSpec::exactly(90)
        );
        assert_eq!(
            get_child_measure_spec(MeasureSpec::unspecified(), 10, Dimension::MatchParent),
            MeasureSpec::unspecified()
        );
    }

    #[test]
    fn child_spec_for_wrap_content() {
        assert_eq!(
            get_child_measure_spec(MeasureSpec::exactly(100), 10, Dimension::WrapContent),
            MeasureSpec::at_most(90)
        );
        assert_eq!(
            get_child_measure_spec(MeasureSpec::at_most(100), 10, Dimension::WrapContent),
            MeasureSpec::at_most(90)
        );
        assert_eq!(
            get_child_measure_spec(MeasureSpec::unspecified(), 10, Dimension::WrapContent),
            MeasureSpec::unspecified()
        );
    }

    #[test]
    fn child_spec_clamps_negative_available() {
        assert_eq!(
            get_child_measure_spec(MeasureSpec::exactly(10), 20, Dimension::MatchParent),
            MeasureSpec::exactly(0)
        );
        assert_eq!(
            get_child_measure_spec(MeasureSpec::exactly(10), u32::MAX, Dimension::WrapContent),
            MeasureSpec::at_most(0)
        );
    }

    // -- Resolution --------------------------------------------------------

    #[test]
    fn resolve_size_modes() {
        assert_eq!(resolve_size(30, MeasureSpec::exactly(100)), 100);
        assert_eq!(resolve_size(30, MeasureSpec::at_most(100)), 30);
        assert_eq!(resolve_size(300, MeasureSpec::at_most(100)), 100);
        assert_eq!(resolve_size(300, MeasureSpec::unspecified()), 300);
    }

    #[test]
    fn resolve_size_and_state_flags_too_small() {
        let squeezed = resolve_size_and_state(300, MeasureSpec::at_most(100), 0);
        assert_eq!(squeezed.size, 100);
        assert_eq!(squeezed.state, MEASURED_STATE_TOO_SMALL);

        let fits = resolve_size_and_state(30, MeasureSpec::at_most(100), 0);
        assert_eq!(fits.size, 30);
        assert_eq!(fits.state, 0);
    }

    #[test]
    fn resolve_size_and_state_at_exactly_never_too_small() {
        let result = resolve_size_and_state(300, MeasureSpec::exactly(100), 0);
        assert_eq!(result.size, 100);
        assert_eq!(result.state, 0);
        let unspecified = resolve_size_and_state(300, MeasureSpec::unspecified(), 0);
        assert_eq!(unspecified.size, 300);
    }

    #[test]
    fn combine_measured_states_keeps_both_axes() {
        let width = MEASURED_STATE_TOO_SMALL;
        let height = MEASURED_STATE_TOO_SMALL >> MEASURED_HEIGHT_STATE_SHIFT;
        assert_eq!(
            combine_measured_states(width, height),
            width | height
        );
        assert_eq!(combine_measured_states(0, 0), 0);
    }

    // -- Measurement -------------------------------------------------------

    #[test]
    fn leaf_measure_honours_exact_spec() {
        let view = leaf(40, 20).with_padding(Insets::uniform(5));
        let measured = measure(&view, MeasureSpec::exactly(100), MeasureSpec::exactly(50));
        assert_eq!(measured.width, 100);
        assert_eq!(measured.height, 50);
        assert!(!measured.too_small());
    }

    #[test]
    fn leaf_measure_wraps_under_at_most() {
        let view = leaf(200, 100);
        let measured = measure(&view, MeasureSpec::at_most(120), MeasureSpec::at_most(80));
        assert_eq!(measured.width, 120);
        assert_eq!(measured.height, 80);
        assert!(measured.too_small());
        assert_eq!(measured.width_state(), MEASURED_STATE_TOO_SMALL);
    }

    #[test]
    fn leaf_measure_unspecified_uses_intrinsic() {
        let view = leaf(33, 44);
        let measured = measure(&view, MeasureSpec::unspecified(), MeasureSpec::unspecified());
        assert_eq!(measured.width, 33);
        assert_eq!(measured.height, 44);
    }

    #[test]
    fn frame_measure_takes_largest_child_plus_padding() {
        let root = frame(Dimension::WrapContent, Dimension::WrapContent)
            .with_padding(Insets::uniform(8))
            .with_child(leaf(100, 40))
            .with_child(leaf(60, 20));
        let measured = measure(&root, MeasureSpec::at_most(500), MeasureSpec::at_most(500));
        assert_eq!(measured.width, 116);
        assert_eq!(measured.height, 56);
    }

    #[test]
    fn frame_measure_skips_gone_children() {
        let root = frame(Dimension::WrapContent, Dimension::WrapContent)
            .with_padding(Insets::uniform(5))
            .with_child(leaf(1000, 1000).with_visibility(Visibility::Gone));
        let measured = measure(&root, MeasureSpec::at_most(500), MeasureSpec::at_most(500));
        assert_eq!(measured.width, 10);
        assert_eq!(measured.height, 10);
    }

    #[test]
    fn frame_measure_keeps_invisible_children() {
        let root = frame(Dimension::WrapContent, Dimension::WrapContent)
            .with_child(leaf(70, 30).with_visibility(Visibility::Invisible));
        let measured = measure(&root, MeasureSpec::at_most(500), MeasureSpec::at_most(500));
        assert_eq!(measured.width, 70);
        assert_eq!(measured.height, 30);
    }

    #[test]
    fn frame_measure_match_parent_fills_offer() {
        let root = frame(Dimension::WrapContent, Dimension::WrapContent)
            .with_child(
                View::new("View")
                    .with_size(Dimension::MatchParent, Dimension::Fixed(10))
                    .with_intrinsic(30, 10),
            )
            .with_child(
                View::new("View")
                    .with_size(Dimension::MatchParent, Dimension::Fixed(10))
                    .with_intrinsic(50, 10),
            );
        let tree = measure_tree(&root, MeasureSpec::at_most(300), MeasureSpec::at_most(300));
        // A match_parent child is measured EXACTLY the offer, so a wrap_content
        // frame around it grows to the offer instead of shrinking to content.
        assert_eq!(tree.measured.width, 300);
        assert_eq!(tree.children[0].measured.width, 300);
        assert_eq!(tree.children[1].measured.width, 300);
    }

    #[test]
    fn measured_too_small_sees_height_state() {
        let view = leaf(10, 200);
        let measured = measure(&view, MeasureSpec::exactly(10), MeasureSpec::at_most(100));
        assert_eq!(measured.height, 100);
        assert!(measured.too_small());
        assert_eq!(measured.width_state(), 0);
        assert_eq!(measured.height_state(), MEASURED_STATE_TOO_SMALL);
    }

    // -- Layout ------------------------------------------------------------

    #[test]
    fn layout_places_top_left_with_margin() {
        let child = leaf(50, 20)
            .with_margin(Insets::new(10, 5, 7, 3))
            .with_id("child");
        let root = frame(Dimension::MatchParent, Dimension::MatchParent).with_child(child);
        let (width, height) = exactly(200, 100);
        let placed = measure_and_layout(&root, width, height, LayoutDirection::Ltr);
        let child = placed.find("child").expect("child placed");
        assert_eq!(child.bounds, Rect::new(10, 5, 60, 25));
    }

    #[test]
    fn layout_centers_child() {
        let child = leaf(100, 50)
            .with_layout_gravity(Gravity::CENTER)
            .with_id("child");
        let root = frame(Dimension::MatchParent, Dimension::MatchParent).with_child(child);
        let (width, height) = exactly(200, 100);
        let placed = measure_and_layout(&root, width, height, LayoutDirection::Ltr);
        let child = placed.find("child").expect("child placed");
        assert_eq!(child.bounds, Rect::new(50, 25, 150, 75));
    }

    #[test]
    fn layout_aligns_right_and_bottom() {
        let child = leaf(100, 50)
            .with_margin(Insets::new(0, 0, 10, 5))
            .with_layout_gravity(Gravity::RIGHT | Gravity::BOTTOM)
            .with_id("child");
        let root = frame(Dimension::MatchParent, Dimension::MatchParent).with_child(child);
        let (width, height) = exactly(200, 100);
        let placed = measure_and_layout(&root, width, height, LayoutDirection::Ltr);
        let child = placed.find("child").expect("child placed");
        assert_eq!(child.bounds, Rect::new(90, 45, 190, 95));
    }

    #[test]
    fn layout_start_end_respects_rtl() {
        let child = leaf(100, 50)
            .with_layout_gravity(Gravity::START)
            .with_id("child");
        let root = frame(Dimension::MatchParent, Dimension::MatchParent).with_child(child);
        let (width, height) = exactly(200, 100);

        let ltr = measure_and_layout(&root, width, height, LayoutDirection::Ltr);
        assert_eq!(ltr.find("child").unwrap().bounds.left, 0);

        let rtl = measure_and_layout(&root, width, height, LayoutDirection::Rtl);
        assert_eq!(rtl.find("child").unwrap().bounds.left, 100);
    }

    #[test]
    fn layout_nested_content_box() {
        let inner = leaf(20, 10)
            .with_layout_gravity(Gravity::RIGHT | Gravity::BOTTOM)
            .with_id("inner");
        let child = frame(Dimension::MatchParent, Dimension::MatchParent)
            .with_margin(Insets::uniform(5))
            .with_child(inner)
            .with_id("child");
        let root = frame(Dimension::MatchParent, Dimension::MatchParent)
            .with_padding(Insets::uniform(10))
            .with_child(child);
        let (width, height) = exactly(200, 100);
        let placed = measure_and_layout(&root, width, height, LayoutDirection::Ltr);

        let child = placed.find("child").expect("child placed");
        assert_eq!(child.bounds, Rect::new(15, 15, 185, 85));
        assert_eq!(child.content, child.bounds);

        let inner = placed.find("inner").expect("inner placed");
        assert_eq!(inner.bounds, Rect::new(165, 75, 185, 85));
    }

    #[test]
    fn layout_gone_child_has_empty_bounds() {
        let child = leaf(50, 50)
            .with_visibility(Visibility::Gone)
            .with_id("gone");
        let root = frame(Dimension::MatchParent, Dimension::MatchParent).with_child(child);
        let (width, height) = exactly(100, 100);
        let placed = measure_and_layout(&root, width, height, LayoutDirection::Ltr);
        let gone = placed.find("gone").expect("gone child listed");
        assert_eq!(gone.bounds, Rect::ZERO);
        assert_eq!(gone.measured, Measured::ZERO);
    }

    #[test]
    fn measure_and_layout_realistic_screen() {
        let screen = View::new("FrameLayout")
            .with_id("root")
            .with_size(Dimension::MatchParent, Dimension::MatchParent)
            .with_padding(Insets::uniform(8))
            .with_child(
                View::new("TextView")
                    .with_id("title")
                    .with_size(Dimension::MatchParent, Dimension::Fixed(48))
                    .with_layout_gravity(Gravity::TOP)
                    .with_intrinsic(120, 20),
            )
            .with_child(
                View::new("FrameLayout")
                    .with_id("content")
                    .with_size(Dimension::MatchParent, Dimension::MatchParent)
                    .with_margin(Insets::uniform(16))
                    .with_child(
                        View::new("Button")
                            .with_id("action")
                            .with_size(Dimension::WrapContent, Dimension::WrapContent)
                            .with_intrinsic(80, 32),
                    ),
            );

        let placed = measure_and_layout(
            &screen,
            MeasureSpec::exactly(411),
            MeasureSpec::exactly(891),
            LayoutDirection::Ltr,
        );

        assert_eq!(placed.bounds, Rect::new(0, 0, 411, 891));
        assert_eq!(placed.find("title").unwrap().bounds, Rect::new(8, 8, 403, 56));
        assert_eq!(
            placed.find("content").unwrap().bounds,
            Rect::new(24, 24, 387, 867)
        );
        assert_eq!(
            placed.find("action").unwrap().bounds,
            Rect::new(24, 24, 104, 56)
        );
    }

    #[test]
    fn huge_sizes_saturate_without_panic() {
        let view = View::new("FrameLayout")
            .with_padding(Insets::uniform(u32::MAX))
            .with_child(leaf(u32::MAX, u32::MAX));
        let measured = measure(&view, MeasureSpec::at_most(u32::MAX), MeasureSpec::exactly(u32::MAX));
        assert_eq!(measured.width, u32::MAX & !MODE_MASK & MEASURED_SIZE_MASK);
        let placed = measure_and_layout(
            &view,
            MeasureSpec::at_most(u32::MAX),
            MeasureSpec::at_most(u32::MAX),
            LayoutDirection::Ltr,
        );
        assert_eq!(placed.bounds.left, 0);
    }

    #[test]
    fn deep_tree_is_capped() {
        let mut view = leaf(10, 10);
        for _ in 0..(MAX_DEPTH + 50) {
            view = frame(Dimension::MatchParent, Dimension::MatchParent).with_child(view);
        }
        let placed = measure_and_layout(
            &view,
            MeasureSpec::exactly(100),
            MeasureSpec::exactly(100),
            LayoutDirection::Ltr,
        );
        let mut depth = 0usize;
        let mut node = &placed;
        while let Some(child) = node.children.first() {
            depth += 1;
            node = child;
        }
        assert!(depth <= MAX_DEPTH + 1, "depth {depth} exceeds cap");
    }

    #[test]
    fn layout_with_mismatched_tree_does_not_panic() {
        let view = frame(Dimension::MatchParent, Dimension::MatchParent).with_child(leaf(10, 10));
        let mismatched = MeasuredTree {
            tag: String::from("FrameLayout"),
            id: String::from("other"),
            visibility: Visibility::Visible,
            measured: Measured::ZERO,
            children: Vec::new(),
        };
        let placed = layout(&view, &mismatched, 5, 7, LayoutDirection::Ltr);
        assert_eq!(placed.bounds, Rect::new(5, 7, 5, 7));
        assert!(placed.children.is_empty());
    }

    #[test]
    fn view_find_and_placed_find() {
        let view = frame(Dimension::MatchParent, Dimension::MatchParent)
            .with_id("root")
            .with_child(View::new("Button").with_id("action"));
        assert_eq!(view.find("action").map(|found| found.tag.as_str()), Some("Button"));
        assert!(view.find("missing").is_none());

        let (width, height) = exactly(100, 100);
        let placed = measure_and_layout(&view, width, height, LayoutDirection::Ltr);
        assert!(placed.find("action").is_some());
        assert!(placed.find("missing").is_none());
    }
}
