//! GridLayout rules for the layout editor (catalog RS-121).
//!
//! `GridLayout` places its children on a row/column grid instead of a single
//! line: every child owns a cell, may span several rows or columns, may carry
//! a row or column weight, and is aligned inside its cell by
//! `android:layout_gravity`. The design surface has to reproduce those rules
//! to draw, validate and edit a layout, so this module is the headless half:
//! it parses the rules out of layout XML, keeps an editable model, and solves
//! the grid into concrete rectangles. Everything is `std`-only and free of
//! crate references, so the file compiles and tests on its own as a crate
//! root.
//!
//! # 1. Layout XML subset
//!
//! [`parse`] is a tolerant XML reader. Comments, CDATA sections, declarations,
//! processing instructions, single or double quotes, unquoted attribute
//! values, valueless attributes, self-closing tags and unclosed tags are all
//! accepted. Every element whose local name is `GridLayout` (`GridLayout`,
//! `android.widget.GridLayout`, `androidx.gridlayout.widget.GridLayout`, ...)
//! starts a [`Group`]; its direct element children become [`Child`] entries.
//! A nested GridLayout is both a child of its parent group and a group of its
//! own. Malformed input is reported as an [`Issue`], never a panic, and
//! nesting deeper than [`MAX_XML_DEPTH`] is reported and ignored.
//!
//! Attribute names are matched by their local part, so `android:layout_row`,
//! `app:layout_row` and a bare `layout_row` all mean the same thing.
//! `xmlns:*` declarations and `tools:*` design-time attributes are ignored.
//!
//! # 2. Container attributes
//!
//! ```text
//! android:id="@+id/root"                     group id
//! android:rowCount="3"                      minimum number of rows (3+ = flexible)
//! android:columnCount="2"                   minimum number of columns
//! android:orientation="vertical"            horizontal (default) | vertical
//! android:alignmentMode="alignBounds"       alignMargins (default) | alignBounds
//! android:useDefaultMargins="true"          fill in 8dp gaps between cells
//! android:rowOrderPreserved="false"         compact empty rows away
//! android:columnOrderPreserved="false"      compact empty columns away
//! android:padding="8dp"                     padding*, also Start/End
//! ```
//!
//! # 3. Child attributes
//!
//! ```text
//! android:id="@+id/title"                   view id (@+id/, @id/ or bare)
//! android:layout_width="48dp"              match_parent | wrap_content | Ndp
//! android:layout_height="wrap_content"     (same grammar)
//! android:layout_row="0"                   fixed row, or auto-placed
//! android:layout_column="1"                fixed column, or auto-placed
//! android:layout_rowSpan="2"               rows covered (default 1)
//! android:layout_columnSpan="2"            columns covered (default 1)
//! android:layout_rowWeight="1"             share of leftover height
//! android:layout_columnWeight="1"          share of leftover width
//! android:layout_gravity="center"           alignment inside the cell
//! android:layout_margin="8dp"              margins*, also Start/End
//! android:visibility="gone"                visible | invisible | gone
//! ```
//!
//! Lengths accept `dp`, `dip` and bare numbers only; other units need the
//! display density, which is another module's job, and are reported as
//! invalid instead of being silently reinterpreted.
//!
//! # 4. Cell assignment
//!
//! Children are processed in document order. A child with both a row and a
//! column keeps that cell (an overlap with an earlier child is reported as
//! [`IssueKind::Overlap`]). With only a row it takes the first free column of
//! that row, and with only a column the first free row of that column. With
//! neither it scans forward from a cursor - row-major when the orientation is
//! horizontal, column-major when vertical - for the first free block that fits
//! its spans. This reproduces GridLayout's fill order for ordinary layouts;
//! explicit overlaps are the one place where Android allows two views to share
//! a cell and so does the solver.
//!
//! # 5. Track sizing
//!
//! Each column is at least as wide as every single-column child in it plus its
//! horizontal margins (only the child itself in `alignBounds` mode), and each
//! row is at least as tall as its children. A child spanning several tracks
//! widens or heightens them equally when their sum is too small. Positive
//! `layout_columnWeight` / `layout_rowWeight` values then share the leftover
//! space of an explicitly sized container; without weights the tracks keep
//! their measured size and the container keeps trailing slack.
//!
//! # 6. Placement
//!
//! A child is aligned inside its cell after margins: `left`/`right`/`top`/
//! `bottom` are physical, `start`/`end` follow [`Direction`], and `fill`
//! stretches to the cell. `match_parent` fills the cell on that axis and
//! `wrap_content` uses the [`Measurement`] supplied by the renderer (zero when
//! absent). `gone` children are skipped; `invisible` children keep their slot
//! but are reported with their visibility.
//!
//! # 7. Limits
//!
//! XML input is untrusted, so all sizes are clamped: tracks never exceed
//! [`MAX_TRACKS`], spans never exceed [`MAX_SPAN`], a group keeps at most
//! [`MAX_CHILDREN`] direct children, and issues stop after [`MAX_ISSUES`].
//! Arithmetic is saturating by construction: non-finite values become zero.

use std::collections::HashSet;

/// Most issues kept per document or solution; further issues are dropped.
pub const MAX_ISSUES: usize = 200;

/// Deepest XML nesting kept; deeper GridLayouts are reported and ignored.
pub const MAX_XML_DEPTH: usize = 128;

/// Largest row or column count the solver will build.
pub const MAX_TRACKS: usize = 512;

/// Largest row or column span a child may request.
pub const MAX_SPAN: usize = 64;

/// Most direct children kept per GridLayout element.
pub const MAX_CHILDREN: usize = 4096;

// ---------------------------------------------------------------------------
// Direction and visibility
// ---------------------------------------------------------------------------

/// Resolved layout direction of the preview.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// Left-to-right: `start` is the left edge.
    Ltr,
    /// Right-to-left: `start` is the right edge.
    Rtl,
}

impl Direction {
    /// Whether this is right-to-left.
    pub fn is_rtl(self) -> bool {
        self == Direction::Rtl
    }

    /// The opposite direction.
    pub fn flipped(self) -> Direction {
        match self {
            Direction::Ltr => Direction::Rtl,
            Direction::Rtl => Direction::Ltr,
        }
    }
}

impl Default for Direction {
    fn default() -> Self {
        Direction::Ltr
    }
}

/// `android:visibility` of a child.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visibility {
    /// Drawn and measured.
    Visible,
    /// Measured but not drawn.
    Invisible,
    /// Neither measured nor drawn, and it takes no space.
    Gone,
}

impl Visibility {
    /// Parse an `android:visibility` value.
    pub fn parse(value: &str) -> Option<Visibility> {
        match value.trim() {
            "visible" => Some(Visibility::Visible),
            "invisible" => Some(Visibility::Invisible),
            "gone" => Some(Visibility::Gone),
            _ => None,
        }
    }

    /// The attribute value for this visibility.
    pub fn xml(self) -> &'static str {
        match self {
            Visibility::Visible => "visible",
            Visibility::Invisible => "invisible",
            Visibility::Gone => "gone",
        }
    }

    /// Whether the child is `gone` (takes no space).
    pub fn is_gone(self) -> bool {
        self == Visibility::Gone
    }

    /// Whether the child occupies space in the grid.
    pub fn takes_space(self) -> bool {
        self != Visibility::Gone
    }
}

impl Default for Visibility {
    fn default() -> Self {
        Visibility::Visible
    }
}

// ---------------------------------------------------------------------------
// Lengths, margins and padding
// ---------------------------------------------------------------------------

/// A parsed Android length: a fixed size in dp, `match_parent` or
/// `wrap_content`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Length {
    /// `match_parent` / `fill_parent`: fill the cell.
    MatchParent,
    /// `wrap_content`: hug the measured content.
    WrapContent,
    /// A fixed size in dp.
    Fixed(f32),
}

impl Length {
    /// Parse `match_parent`, `fill_parent`, `wrap_content` or a dp length.
    pub fn parse(value: &str) -> Option<Length> {
        match value.trim() {
            "match_parent" | "fill_parent" => Some(Length::MatchParent),
            "wrap_content" => Some(Length::WrapContent),
            other => parse_dp(other).map(Length::Fixed),
        }
    }

    /// The attribute value for this length.
    pub fn xml(self) -> String {
        match self {
            Length::MatchParent => "match_parent".to_string(),
            Length::WrapContent => "wrap_content".to_string(),
            Length::Fixed(value) => format!("{}dp", trim_number(value)),
        }
    }

    /// The fixed size, when this is not a relative length.
    pub fn fixed(self) -> Option<f32> {
        match self {
            Length::Fixed(value) => Some(value),
            _ => None,
        }
    }
}

/// Parse a dp length such as `16dp`, `1.5dip` or a bare `8`.
///
/// Physical units (`px`, `sp`, `pt`, `in`, `mm`) are rejected because turning
/// them into dp needs the display density, which another module owns.
pub fn parse_dp(value: &str) -> Option<f32> {
    let text = value.trim();
    if text.is_empty() {
        return None;
    }
    let number_end = text
        .find(|character: char| character.is_ascii_alphabetic())
        .unwrap_or(text.len());
    let (number, unit) = text.split_at(number_end);
    if !matches!(unit, "" | "dp" | "dip") {
        return None;
    }
    let parsed: f32 = number.trim().parse().ok()?;
    if parsed.is_finite() {
        Some(parsed)
    } else {
        None
    }
}

/// Insets (margins or padding): physical sides plus optional direction-aware
/// ones.
///
/// `start` and `end` override `left`/`right` depending on [`Direction`], just
/// like `android:layout_marginStart` does.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Margins {
    /// Physical left inset.
    pub left: f32,
    /// Top inset.
    pub top: f32,
    /// Physical right inset.
    pub right: f32,
    /// Bottom inset.
    pub bottom: f32,
    /// Direction-aware leading inset.
    pub start: Option<f32>,
    /// Direction-aware trailing inset.
    pub end: Option<f32>,
}

impl Margins {
    /// Flat insets with no direction-aware overrides.
    pub fn uniform(size: f32) -> Margins {
        let size = finite(size).max(0.0);
        Margins {
            left: size,
            top: size,
            right: size,
            bottom: size,
            start: None,
            end: None,
        }
    }

    /// Assign one attribute suffix (`""`, `Left`, `Top`, `Right`, `Bottom`,
    /// `Start`, `End`, `Horizontal`, `Vertical`).
    pub fn set(&mut self, suffix: &str, value: &str) -> Result<(), String> {
        let size = parse_dp(value)
            .ok_or_else(|| format!("{:?} is not a dp length", value))?
            .max(0.0);
        match suffix {
            "" => {
                self.left = size;
                self.top = size;
                self.right = size;
                self.bottom = size;
            }
            "Left" => self.left = size,
            "Top" => self.top = size,
            "Right" => self.right = size,
            "Bottom" => self.bottom = size,
            "Start" => self.start = Some(size),
            "End" => self.end = Some(size),
            "Horizontal" => {
                self.left = size;
                self.right = size;
            }
            "Vertical" => {
                self.top = size;
                self.bottom = size;
            }
            other => return Err(format!("unknown inset suffix {:?}", other)),
        }
        Ok(())
    }

    /// Physical `(left, top, right, bottom)` insets for a direction.
    pub fn physical(&self, direction: Direction) -> (f32, f32, f32, f32) {
        let mut left = finite(self.left).max(0.0);
        let mut right = finite(self.right).max(0.0);
        match direction {
            Direction::Ltr => {
                if let Some(start) = self.start {
                    left = finite(start).max(0.0);
                }
                if let Some(end) = self.end {
                    right = finite(end).max(0.0);
                }
            }
            Direction::Rtl => {
                if let Some(start) = self.start {
                    right = finite(start).max(0.0);
                }
                if let Some(end) = self.end {
                    left = finite(end).max(0.0);
                }
            }
        }
        (
            left,
            finite(self.top).max(0.0),
            right,
            finite(self.bottom).max(0.0),
        )
    }

    /// Total horizontal inset for a direction.
    pub fn horizontal(&self, direction: Direction) -> f32 {
        let (left, _, right, _) = self.physical(direction);
        left + right
    }

    /// Total vertical inset.
    pub fn vertical(&self) -> f32 {
        finite(self.top).max(0.0) + finite(self.bottom).max(0.0)
    }
}

// ---------------------------------------------------------------------------
// Gravity
// ---------------------------------------------------------------------------

/// Horizontal alignment after `start`/`end` are resolved to physical edges.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HorizontalAlignment {
    /// Align to the left edge.
    Left,
    /// Centre horizontally.
    Center,
    /// Align to the right edge.
    Right,
    /// Stretch to the cell width.
    Fill,
}

/// Vertical alignment of a child inside its cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VerticalAlignment {
    /// Align to the top edge.
    Top,
    /// Centre vertically.
    Center,
    /// Align to the bottom edge.
    Bottom,
    /// Stretch to the cell height.
    Fill,
}

/// A bit set of `android:layout_gravity` / `android:gravity` flags.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Gravity(u16);

impl Gravity {
    /// Physical left.
    pub const LEFT: Gravity = Gravity(1 << 0);
    /// Physical right.
    pub const RIGHT: Gravity = Gravity(1 << 1);
    /// Top.
    pub const TOP: Gravity = Gravity(1 << 2);
    /// Bottom.
    pub const BOTTOM: Gravity = Gravity(1 << 3);
    /// Direction-aware leading edge.
    pub const START: Gravity = Gravity(1 << 4);
    /// Direction-aware trailing edge.
    pub const END: Gravity = Gravity(1 << 5);
    /// Centre horizontally.
    pub const CENTER_HORIZONTAL: Gravity = Gravity(1 << 6);
    /// Centre vertically.
    pub const CENTER_VERTICAL: Gravity = Gravity(1 << 7);
    /// Stretch horizontally.
    pub const FILL_HORIZONTAL: Gravity = Gravity(1 << 8);
    /// Stretch vertically.
    pub const FILL_VERTICAL: Gravity = Gravity(1 << 9);
    /// Clip horizontally (parsed, not used by placement).
    pub const CLIP_HORIZONTAL: Gravity = Gravity(1 << 10);
    /// Clip vertically (parsed, not used by placement).
    pub const CLIP_VERTICAL: Gravity = Gravity(1 << 11);
    /// Both centre flags.
    pub const CENTER: Gravity =
        Gravity(Self::CENTER_HORIZONTAL.0 | Self::CENTER_VERTICAL.0);
    /// Both fill flags.
    pub const FILL: Gravity = Gravity(Self::FILL_HORIZONTAL.0 | Self::FILL_VERTICAL.0);

    /// Parse a `|`-separated gravity value, returning unknown tokens.
    pub fn parse(value: &str) -> (Gravity, Vec<String>) {
        let mut gravity = Gravity::default();
        let mut unknown = Vec::new();
        for token in value.split('|').map(str::trim).filter(|token| !token.is_empty()) {
            let flag = match token {
                "left" => Gravity::LEFT,
                "right" => Gravity::RIGHT,
                "top" => Gravity::TOP,
                "bottom" => Gravity::BOTTOM,
                "start" => Gravity::START,
                "end" => Gravity::END,
                "center" => Gravity::CENTER,
                "center_horizontal" => Gravity::CENTER_HORIZONTAL,
                "center_vertical" => Gravity::CENTER_VERTICAL,
                "fill" => Gravity::FILL,
                "fill_horizontal" => Gravity::FILL_HORIZONTAL,
                "fill_vertical" => Gravity::FILL_VERTICAL,
                "clip_horizontal" => Gravity::CLIP_HORIZONTAL,
                "clip_vertical" => Gravity::CLIP_VERTICAL,
                _ => {
                    unknown.push(token.to_string());
                    continue;
                }
            };
            gravity = gravity.union(flag);
        }
        (gravity, unknown)
    }

    /// Whether no flag is set.
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Whether every flag of `other` is set.
    pub fn contains(self, other: Gravity) -> bool {
        self.0 & other.0 == other.0
    }

    /// The union of two gravity sets.
    pub fn union(self, other: Gravity) -> Gravity {
        Gravity(self.0 | other.0)
    }

    /// The set without `other`'s flags.
    pub fn without(self, other: Gravity) -> Gravity {
        Gravity(self.0 & !other.0)
    }

    /// Horizontal alignment, with `start`/`end` resolved by direction.
    pub fn horizontal(self, direction: Direction) -> HorizontalAlignment {
        if self.contains(Gravity::FILL_HORIZONTAL) {
            return HorizontalAlignment::Fill;
        }
        if self.contains(Gravity::CENTER_HORIZONTAL) {
            return HorizontalAlignment::Center;
        }
        let (left, right) = match direction {
            Direction::Ltr => (
                self.contains(Gravity::LEFT) || self.contains(Gravity::START),
                self.contains(Gravity::RIGHT) || self.contains(Gravity::END),
            ),
            Direction::Rtl => (
                self.contains(Gravity::LEFT) || self.contains(Gravity::END),
                self.contains(Gravity::RIGHT) || self.contains(Gravity::START),
            ),
        };
        if left {
            HorizontalAlignment::Left
        } else if right {
            HorizontalAlignment::Right
        } else {
            HorizontalAlignment::Left
        }
    }

    /// Vertical alignment.
    pub fn vertical(self) -> VerticalAlignment {
        if self.contains(Gravity::FILL_VERTICAL) {
            return VerticalAlignment::Fill;
        }
        if self.contains(Gravity::CENTER_VERTICAL) {
            return VerticalAlignment::Center;
        }
        if self.contains(Gravity::BOTTOM) {
            VerticalAlignment::Bottom
        } else {
            VerticalAlignment::Top
        }
    }

    /// Canonical `|`-separated attribute value.
    pub fn xml(self) -> String {
        let mut tokens: Vec<&str> = Vec::new();
        for (flag, name) in [
            (Gravity::LEFT, "left"),
            (Gravity::TOP, "top"),
            (Gravity::RIGHT, "right"),
            (Gravity::BOTTOM, "bottom"),
            (Gravity::START, "start"),
            (Gravity::END, "end"),
            (Gravity::CENTER_HORIZONTAL, "center_horizontal"),
            (Gravity::CENTER_VERTICAL, "center_vertical"),
            (Gravity::FILL_HORIZONTAL, "fill_horizontal"),
            (Gravity::FILL_VERTICAL, "fill_vertical"),
            (Gravity::CLIP_HORIZONTAL, "clip_horizontal"),
            (Gravity::CLIP_VERTICAL, "clip_vertical"),
        ] {
            if self.contains(flag) {
                tokens.push(name);
            }
        }
        tokens.join("|")
    }
}

// ---------------------------------------------------------------------------
// Container and child specs
// ---------------------------------------------------------------------------

/// Main axis of the grid fill order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Orientation {
    /// Fill left to right, then the next row.
    Horizontal,
    /// Fill top to bottom, then the next column.
    Vertical,
}

impl Orientation {
    /// Parse `horizontal` or `vertical`.
    pub fn parse(value: &str) -> Option<Orientation> {
        match value.trim() {
            "horizontal" => Some(Orientation::Horizontal),
            "vertical" => Some(Orientation::Vertical),
            _ => None,
        }
    }

    /// The attribute value.
    pub fn xml(self) -> &'static str {
        match self {
            Orientation::Horizontal => "horizontal",
            Orientation::Vertical => "vertical",
        }
    }
}

impl Default for Orientation {
    fn default() -> Self {
        Orientation::Horizontal
    }
}

/// How cell bounds are computed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlignmentMode {
    /// Column widths include the children's margins.
    AlignMargins,
    /// Column widths fit the children themselves; margins sit inside.
    AlignBounds,
}

impl AlignmentMode {
    /// Parse `alignMargins` or `alignBounds`.
    pub fn parse(value: &str) -> Option<AlignmentMode> {
        match value.trim() {
            "alignMargins" => Some(AlignmentMode::AlignMargins),
            "alignBounds" => Some(AlignmentMode::AlignBounds),
            _ => None,
        }
    }

    /// The attribute value.
    pub fn xml(self) -> &'static str {
        match self {
            AlignmentMode::AlignMargins => "alignMargins",
            AlignmentMode::AlignBounds => "alignBounds",
        }
    }
}

impl Default for AlignmentMode {
    fn default() -> Self {
        AlignmentMode::AlignMargins
    }
}

/// Minimum row or column count, `rowCount="3"` or `rowCount="3+"`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TrackCount {
    /// No declared count; tracks come from the children.
    #[default]
    Undefined,
    /// Exactly this many tracks are reserved.
    Fixed(usize),
    /// At least this many tracks, and the grid may grow.
    AtLeast(usize),
}

impl TrackCount {
    /// Parse `N` or `N+`; zero and junk mean [`TrackCount::Undefined`].
    pub fn parse(value: &str) -> Option<TrackCount> {
        let text = value.trim();
        let (digits, flexible) = match text.strip_suffix('+') {
            Some(rest) => (rest.trim(), true),
            None => (text, false),
        };
        let count: usize = digits.parse().ok()?;
        if count == 0 {
            return Some(TrackCount::Undefined);
        }
        Some(if flexible {
            TrackCount::AtLeast(count)
        } else {
            TrackCount::Fixed(count)
        })
    }

    /// The declared minimum, zero when undefined.
    pub fn minimum(self) -> usize {
        match self {
            TrackCount::Undefined => 0,
            TrackCount::Fixed(count) | TrackCount::AtLeast(count) => count,
        }
    }

    /// Whether the count was written with a trailing `+`.
    pub fn is_flexible(self) -> bool {
        matches!(self, TrackCount::AtLeast(_))
    }

    /// The attribute value, `None` when undefined.
    pub fn xml(self) -> Option<String> {
        match self {
            TrackCount::Undefined => None,
            TrackCount::Fixed(count) => Some(count.to_string()),
            TrackCount::AtLeast(count) => Some(format!("{}+", count)),
        }
    }
}

/// One axis of a child's cell: index, span and weight.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellSpec {
    /// Fixed track index, or `None` to auto-place.
    pub index: Option<usize>,
    /// Tracks covered, at least one.
    pub span: usize,
    /// Share of the leftover track space, zero for none.
    pub weight: f32,
}

impl CellSpec {
    /// An auto-placed, single-track, weightless spec.
    pub fn new() -> CellSpec {
        CellSpec {
            index: None,
            span: 1,
            weight: 0.0,
        }
    }

    /// A spec pinned to `index`, clamped to the track limit.
    pub fn at(index: usize) -> CellSpec {
        CellSpec {
            index: Some(index.min(MAX_TRACKS - 1)),
            ..CellSpec::new()
        }
    }

    /// Set the index and return the spec.
    pub fn with_index(mut self, index: usize) -> CellSpec {
        self.index = Some(index.min(MAX_TRACKS - 1));
        self
    }

    /// Set the span, clamped to `1..=MAX_SPAN`, and return the spec.
    pub fn with_span(mut self, span: usize) -> CellSpec {
        self.span = span.clamp(1, MAX_SPAN);
        self
    }

    /// Set the weight, ignoring negative or non-finite values, and return the
    /// spec.
    pub fn with_weight(mut self, weight: f32) -> CellSpec {
        self.weight = if weight.is_finite() && weight > 0.0 {
            weight
        } else {
            0.0
        };
        self
    }
}

impl Default for CellSpec {
    fn default() -> Self {
        CellSpec::new()
    }
}

// ---------------------------------------------------------------------------
// Issues
// ---------------------------------------------------------------------------

/// Category of a parse or solve issue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IssueKind {
    /// A length attribute is not a supported dp length.
    InvalidDimension,
    /// A weight is not a finite number or is negative.
    InvalidWeight,
    /// A gravity token is unknown.
    InvalidGravity,
    /// `android:orientation` is not horizontal or vertical.
    InvalidOrientation,
    /// `android:alignmentMode` is not alignMargins or alignBounds.
    InvalidAlignmentMode,
    /// A boolean attribute is not `true` or `false`.
    InvalidBoolean,
    /// `android:visibility` is unknown.
    InvalidVisibility,
    /// A margin or padding value is invalid.
    InvalidMargin,
    /// A row/column count is not `N` or `N+`.
    InvalidTrackCount,
    /// A row/column index is not a non-negative number.
    InvalidTrackIndex,
    /// A span is not a positive number, or was clamped.
    InvalidSpan,
    /// A closing tag has no open element.
    UnexpectedCloseTag,
    /// An element was never closed.
    UnclosedTag,
    /// Two children share one id.
    DuplicateId,
    /// Nesting is deeper than [`MAX_XML_DEPTH`].
    TooDeep,
    /// A group has more than [`MAX_CHILDREN`] direct children.
    TooManyChildren,
    /// Two children occupy the same grid cell.
    Overlap,
    /// The tracks are larger than the requested container.
    Overflow,
}

impl IssueKind {
    /// Short human-readable label.
    pub fn label(self) -> &'static str {
        match self {
            IssueKind::InvalidDimension => "invalid dimension",
            IssueKind::InvalidWeight => "invalid weight",
            IssueKind::InvalidGravity => "invalid gravity",
            IssueKind::InvalidOrientation => "invalid orientation",
            IssueKind::InvalidAlignmentMode => "invalid alignment mode",
            IssueKind::InvalidBoolean => "invalid boolean",
            IssueKind::InvalidVisibility => "invalid visibility",
            IssueKind::InvalidMargin => "invalid margin",
            IssueKind::InvalidTrackCount => "invalid track count",
            IssueKind::InvalidTrackIndex => "invalid track index",
            IssueKind::InvalidSpan => "invalid span",
            IssueKind::UnexpectedCloseTag => "unexpected closing tag",
            IssueKind::UnclosedTag => "unclosed tag",
            IssueKind::DuplicateId => "duplicate id",
            IssueKind::TooDeep => "too deep",
            IssueKind::TooManyChildren => "too many children",
            IssueKind::Overlap => "overlapping cells",
            IssueKind::Overflow => "overflow",
        }
    }
}

/// One problem found while parsing or solving.
#[derive(Clone, Debug, PartialEq)]
pub struct Issue {
    /// What kind of problem it is.
    pub kind: IssueKind,
    /// Id or tag of the element at fault, when known.
    pub element: Option<String>,
    /// Human-readable description.
    pub detail: String,
}

impl Issue {
    /// Build an issue.
    pub fn new(kind: IssueKind, element: Option<String>, detail: impl Into<String>) -> Issue {
        Issue {
            kind,
            element,
            detail: detail.into(),
        }
    }
}

/// Push an issue unless [`MAX_ISSUES`] is reached.
fn push_issue(issues: &mut Vec<Issue>, issue: Issue) {
    if issues.len() < MAX_ISSUES {
        issues.push(issue);
    }
}

// ---------------------------------------------------------------------------
// Children, groups and documents
// ---------------------------------------------------------------------------

/// One direct child of a GridLayout.
#[derive(Clone, Debug, PartialEq)]
pub struct Child {
    /// Element name as written, e.g. `TextView`.
    pub tag: String,
    /// Normalised `android:id`, without the `@+id/` prefix.
    pub id: Option<String>,
    /// `android:layout_width`.
    pub width: Length,
    /// `android:layout_height`.
    pub height: Length,
    /// Row cell: `android:layout_row`, `layout_rowSpan`, `layout_rowWeight`.
    pub row: CellSpec,
    /// Column cell: `android:layout_column`, `layout_columnSpan`,
    /// `layout_columnWeight`.
    pub column: CellSpec,
    /// `android:layout_gravity`.
    pub gravity: Gravity,
    /// `android:layout_margin*`.
    pub margins: Margins,
    /// `android:visibility`.
    pub visibility: Visibility,
}

impl Child {
    /// An empty child for `tag` (`wrap_content` on both axes, one cell).
    pub fn new(tag: impl Into<String>) -> Child {
        Child {
            tag: tag.into(),
            id: None,
            width: Length::WrapContent,
            height: Length::WrapContent,
            row: CellSpec::new(),
            column: CellSpec::new(),
            gravity: Gravity::default(),
            margins: Margins::default(),
            visibility: Visibility::Visible,
        }
    }

    /// Set the id and return the child.
    pub fn with_id(mut self, id: impl Into<String>) -> Child {
        self.id = Some(id.into());
        self
    }

    /// Set both lengths and return the child.
    pub fn with_size(mut self, width: Length, height: Length) -> Child {
        self.width = width;
        self.height = height;
        self
    }

    /// Pin the cell and return the child.
    pub fn with_cell(mut self, row: usize, column: usize) -> Child {
        self.row.index = Some(row.min(MAX_TRACKS - 1));
        self.column.index = Some(column.min(MAX_TRACKS - 1));
        self
    }

    /// Set both spans and return the child.
    pub fn with_span(mut self, row_span: usize, column_span: usize) -> Child {
        self.row.span = row_span.clamp(1, MAX_SPAN);
        self.column.span = column_span.clamp(1, MAX_SPAN);
        self
    }

    /// Set the gravity and return the child.
    pub fn with_gravity(mut self, gravity: Gravity) -> Child {
        self.gravity = gravity;
        self
    }

    /// Serialize the child's attributes (without the tag).
    pub fn xml_attributes(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if let Some(id) = &self.id {
            parts.push(format!("android:id=\"@+id/{}\"", escape_attribute(id)));
        }
        parts.push(format!("android:layout_width=\"{}\"", self.width.xml()));
        parts.push(format!("android:layout_height=\"{}\"", self.height.xml()));
        if let Some(row) = self.row.index {
            parts.push(format!("android:layout_row=\"{}\"", row));
        }
        if let Some(column) = self.column.index {
            parts.push(format!("android:layout_column=\"{}\"", column));
        }
        if self.row.span != 1 {
            parts.push(format!("android:layout_rowSpan=\"{}\"", self.row.span));
        }
        if self.column.span != 1 {
            parts.push(format!(
                "android:layout_columnSpan=\"{}\"",
                self.column.span
            ));
        }
        if self.row.weight > 0.0 {
            parts.push(format!(
                "android:layout_rowWeight=\"{}\"",
                trim_number(self.row.weight)
            ));
        }
        if self.column.weight > 0.0 {
            parts.push(format!(
                "android:layout_columnWeight=\"{}\"",
                trim_number(self.column.weight)
            ));
        }
        if !self.gravity.is_empty() {
            parts.push(format!(
                "android:layout_gravity=\"{}\"",
                escape_attribute(&self.gravity.xml())
            ));
        }
        push_inset_attributes(&mut parts, "android:layout_margin", &self.margins);
        if self.visibility != Visibility::Visible {
            parts.push(format!(
                "android:visibility=\"{}\"",
                self.visibility.xml()
            ));
        }
        parts.join(" ")
    }
}

/// One GridLayout element and its direct children.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    /// Element name as written, e.g. `GridLayout`.
    pub tag: String,
    /// `android:id` of the GridLayout itself.
    pub id: Option<String>,
    /// Minimum row count (`android:rowCount`).
    pub row_count: TrackCount,
    /// Minimum column count (`android:columnCount`).
    pub column_count: TrackCount,
    /// Fill order (`android:orientation`).
    pub orientation: Orientation,
    /// Track sizing mode (`android:alignmentMode`).
    pub alignment_mode: AlignmentMode,
    /// `android:useDefaultMargins`.
    pub use_default_margins: bool,
    /// `android:rowOrderPreserved` (Android default: true).
    pub row_order_preserved: bool,
    /// `android:columnOrderPreserved` (Android default: true).
    pub column_order_preserved: bool,
    /// `android:padding*`.
    pub padding: Margins,
    /// Direct element children, in document order.
    pub children: Vec<Child>,
}

impl Group {
    /// An empty group for `tag` with Android's defaults.
    pub fn new(tag: impl Into<String>) -> Group {
        Group {
            tag: tag.into(),
            id: None,
            row_count: TrackCount::Undefined,
            column_count: TrackCount::Undefined,
            orientation: Orientation::Horizontal,
            alignment_mode: AlignmentMode::AlignMargins,
            use_default_margins: false,
            row_order_preserved: true,
            column_order_preserved: true,
            padding: Margins::default(),
            children: Vec::new(),
        }
    }

    /// Number of direct children.
    pub fn child_count(&self) -> usize {
        self.children.len()
    }

    /// A child by position.
    pub fn child(&self, index: usize) -> Option<&Child> {
        self.children.get(index)
    }

    /// A mutable child by position.
    pub fn child_mut(&mut self, index: usize) -> Option<&mut Child> {
        self.children.get_mut(index)
    }

    /// Position of the first child with `id`.
    pub fn find_child(&self, id: &str) -> Option<usize> {
        self.children
            .iter()
            .position(|child| child.id.as_deref() == Some(id))
    }

    /// Append a child (up to [`MAX_CHILDREN`]).
    pub fn add_child(&mut self, child: Child) -> bool {
        if self.children.len() >= MAX_CHILDREN {
            return false;
        }
        self.children.push(child);
        true
    }

    /// Remove a child by position.
    pub fn remove_child(&mut self, index: usize) -> Option<Child> {
        if index < self.children.len() {
            Some(self.children.remove(index))
        } else {
            None
        }
    }

    /// Move a child to another position, returning whether it moved.
    pub fn move_child(&mut self, from: usize, to: usize) -> bool {
        if from >= self.children.len() || to >= self.children.len() || from == to {
            return false;
        }
        let child = self.children.remove(from);
        self.children.insert(to, child);
        true
    }

    /// Serialize this group (container plus direct children) as XML.
    ///
    /// Nested GridLayouts are written as empty elements because a [`Child`]
    /// does not carry its own children; use the matching [`Group`] for those.
    pub fn to_xml(&self) -> String {
        let mut attrs: Vec<String> = Vec::new();
        if let Some(id) = &self.id {
            attrs.push(format!("android:id=\"@+id/{}\"", escape_attribute(id)));
        }
        if let Some(count) = self.row_count.xml() {
            attrs.push(format!("android:rowCount=\"{}\"", count));
        }
        if let Some(count) = self.column_count.xml() {
            attrs.push(format!("android:columnCount=\"{}\"", count));
        }
        if self.orientation != Orientation::Horizontal {
            attrs.push(format!(
                "android:orientation=\"{}\"",
                self.orientation.xml()
            ));
        }
        if self.alignment_mode != AlignmentMode::AlignMargins {
            attrs.push(format!(
                "android:alignmentMode=\"{}\"",
                self.alignment_mode.xml()
            ));
        }
        if self.use_default_margins {
            attrs.push("android:useDefaultMargins=\"true\"".to_string());
        }
        if !self.row_order_preserved {
            attrs.push("android:rowOrderPreserved=\"false\"".to_string());
        }
        if !self.column_order_preserved {
            attrs.push("android:columnOrderPreserved=\"false\"".to_string());
        }
        push_inset_attributes(&mut attrs, "android:padding", &self.padding);

        let mut out = String::new();
        out.push('<');
        out.push_str(&self.tag);
        if !attrs.is_empty() {
            out.push(' ');
            out.push_str(&attrs.join(" "));
        }
        out.push_str(" xmlns:android=\"http://schemas.android.com/apk/res/android\">\n");
        for child in &self.children {
            out.push_str("    <");
            out.push_str(&child.tag);
            let attributes = child.xml_attributes();
            if !attributes.is_empty() {
                out.push(' ');
                out.push_str(&attributes);
            }
            out.push_str(" />\n");
        }
        out.push_str("</");
        out.push_str(&self.tag);
        out.push('>');
        out
    }
}

/// Every GridLayout found in one document.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    /// Groups in document order.
    pub groups: Vec<Group>,
    /// Structural problems found while parsing.
    pub issues: Vec<Issue>,
}

impl Layout {
    /// Number of GridLayout elements.
    pub fn len(&self) -> usize {
        self.groups.len()
    }

    /// Whether no GridLayout was found.
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    /// A group by position.
    pub fn group(&self, index: usize) -> Option<&Group> {
        self.groups.get(index)
    }

    /// A mutable group by position.
    pub fn group_mut(&mut self, index: usize) -> Option<&mut Group> {
        self.groups.get_mut(index)
    }

    /// The first group.
    pub fn first_group(&self) -> Option<&Group> {
        self.groups.first()
    }

    /// The first group with `id`.
    pub fn find_group(&self, id: &str) -> Option<&Group> {
        self.groups.iter().find(|group| group.id.as_deref() == Some(id))
    }
}

// ---------------------------------------------------------------------------
// Geometry and solving
// ---------------------------------------------------------------------------

/// Axis-aligned rectangle in dp, container coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    /// Left edge.
    pub left: f32,
    /// Top edge.
    pub top: f32,
    /// Right edge.
    pub right: f32,
    /// Bottom edge.
    pub bottom: f32,
}

impl Rect {
    /// A rectangle from its edges.
    pub fn new(left: f32, top: f32, right: f32, bottom: f32) -> Rect {
        Rect {
            left: finite(left),
            top: finite(top),
            right: finite(right),
            bottom: finite(bottom),
        }
    }

    /// Width, never negative.
    pub fn width(&self) -> f32 {
        (self.right - self.left).max(0.0)
    }

    /// Height, never negative.
    pub fn height(&self) -> f32 {
        (self.bottom - self.top).max(0.0)
    }

    /// Horizontal centre.
    pub fn center_x(&self) -> f32 {
        self.left + self.width() / 2.0
    }

    /// Vertical centre.
    pub fn center_y(&self) -> f32 {
        self.top + self.height() / 2.0
    }

    /// Whether the rectangle has no area.
    pub fn is_empty(&self) -> bool {
        self.width() <= 0.0 || self.height() <= 0.0
    }
}

/// Measured size of one child, supplied by the renderer's text/bitmap pass.
#[derive(Clone, Debug, PartialEq)]
pub struct Measurement {
    /// View id the size belongs to.
    pub id: String,
    /// Measured width in dp.
    pub width: f32,
    /// Measured height in dp.
    pub height: f32,
}

impl Measurement {
    /// A measurement with non-finite values folded to zero.
    pub fn new(id: impl Into<String>, width: f32, height: f32) -> Measurement {
        Measurement {
            id: id.into(),
            width: finite(width).max(0.0),
            height: finite(height).max(0.0),
        }
    }
}

/// Options for [`solve`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SolveOptions {
    /// Direction of the preview, used by `start`/`end`.
    pub direction: Direction,
    /// Gap inserted on interior sides by `android:useDefaultMargins`.
    pub default_margin: f32,
}

impl Default for SolveOptions {
    fn default() -> Self {
        SolveOptions {
            direction: Direction::Ltr,
            default_margin: 8.0,
        }
    }
}

/// One solved child.
#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    /// Index in [`Group::children`].
    pub index: usize,
    /// View id, when the element declared one.
    pub id: Option<String>,
    /// Solved row.
    pub row: usize,
    /// Solved column.
    pub column: usize,
    /// Rows covered.
    pub row_span: usize,
    /// Columns covered.
    pub column_span: usize,
    /// Solved rectangle in dp, container coordinates.
    pub rect: Rect,
    /// Visibility carried over from the child.
    pub visibility: Visibility,
}

/// Result of solving one group.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Solution {
    /// One placement per child that is not `gone`, in document order.
    pub placements: Vec<Placement>,
    /// Assignment and measurement problems.
    pub issues: Vec<Issue>,
    /// Grid content box: padding offset plus the solved tracks.
    pub content: Rect,
    /// Solved column widths in dp.
    pub columns: Vec<f32>,
    /// Solved row heights in dp.
    pub rows: Vec<f32>,
}

impl Solution {
    /// The placement of a view id (the first child with that id).
    pub fn placement(&self, id: &str) -> Option<&Placement> {
        self.placements
            .iter()
            .find(|placement| placement.id.as_deref() == Some(id))
    }

    /// The rectangle of a view id.
    pub fn rect(&self, id: &str) -> Option<Rect> {
        self.placement(id).map(|placement| placement.rect)
    }

    /// Width of one solved column.
    pub fn column_width(&self, index: usize) -> f32 {
        self.columns.get(index).copied().unwrap_or(0.0)
    }

    /// Height of one solved row.
    pub fn row_height(&self, index: usize) -> f32 {
        self.rows.get(index).copied().unwrap_or(0.0)
    }

    /// Total solved width of all columns.
    pub fn content_width(&self) -> f32 {
        self.columns.iter().copied().sum()
    }

    /// Total solved height of all rows.
    pub fn content_height(&self) -> f32 {
        self.rows.iter().copied().sum()
    }
}

/// One child's occupied cell while solving.
#[derive(Clone, Copy, Debug)]
struct Cell {
    index: usize,
    row: usize,
    column: usize,
    row_span: usize,
    column_span: usize,
}

/// Solve one group inside a container box.
///
/// A `width` or `height` of zero (or less) means wrap content; a positive
/// value is the available container size. Measurements are matched by view id.
/// The returned [`Solution`] never panics on malformed or hostile input.
pub fn solve(
    group: &Group,
    width: f32,
    height: f32,
    measurements: &[Measurement],
    options: &SolveOptions,
) -> Solution {
    let direction = options.direction;
    let width = finite(width);
    let height = finite(height);
    let (pad_left, pad_top, pad_right, pad_bottom) = group.padding.physical(direction);

    let mut issues: Vec<Issue> = Vec::new();

    // Duplicate ids are legal XML but break id-based selection.
    let mut seen_ids: HashSet<&str> = HashSet::new();
    for child in &group.children {
        if let Some(id) = child.id.as_deref() {
            if !seen_ids.insert(id) {
                push_issue(
                    &mut issues,
                    Issue::new(
                        IssueKind::DuplicateId,
                        Some(id.to_string()),
                        format!("another child already uses the id {:?}", id),
                    ),
                );
            }
        }
    }

    // 1. Cell assignment -----------------------------------------------------
    let mut cells: Vec<Cell> = Vec::new();
    let mut occupied: HashSet<(usize, usize)> = HashSet::new();
    let mut max_row = 0usize;
    let mut max_column = 0usize;
    let mut cursor_row = 0usize;
    let mut cursor_column = 0usize;

    for (index, child) in group.children.iter().enumerate() {
        if child.visibility.is_gone() {
            continue;
        }
        let row_span = child.row.span.clamp(1, MAX_SPAN);
        let column_span = child.column.span.clamp(1, MAX_SPAN);
        let (row, column) = match (child.row.index, child.column.index) {
            (Some(row), Some(column)) => {
                let row = row.min(MAX_TRACKS - row_span);
                let column = column.min(MAX_TRACKS - column_span);
                if !span_free(&occupied, row, column, row_span, column_span) {
                    push_issue(
                        &mut issues,
                        Issue::new(
                            IssueKind::Overlap,
                            child.id.clone(),
                            format!(
                                "<{}> overlaps another child at row {}, column {}",
                                child.tag, row, column
                            ),
                        ),
                    );
                }
                (row, column)
            }
            (Some(row), None) => {
                let row = row.min(MAX_TRACKS - row_span);
                (
                    row,
                    first_free_column(&occupied, row, row_span, column_span),
                )
            }
            (None, Some(column)) => {
                let column = column.min(MAX_TRACKS - column_span);
                (
                    first_free_row(&occupied, column, row_span, column_span),
                    column,
                )
            }
            (None, None) => {
                // Declared counts bound the fill order; undefined counts grow
                // without wrapping, exactly like GridLayout.
                let column_limit = match group.column_count.minimum() {
                    0 => MAX_TRACKS,
                    count => count.min(MAX_TRACKS),
                };
                let row_limit = match group.row_count.minimum() {
                    0 => MAX_TRACKS,
                    count => count.min(MAX_TRACKS),
                };
                let (row, column) = first_free_bounded(
                    &occupied,
                    cursor_row,
                    cursor_column,
                    row_span,
                    column_span,
                    group.orientation,
                    column_limit,
                    row_limit,
                );
                match group.orientation {
                    Orientation::Horizontal => {
                        cursor_row = row;
                        cursor_column = column + column_span;
                        if cursor_column >= column_limit {
                            cursor_column = 0;
                            cursor_row = row + row_span;
                        }
                    }
                    Orientation::Vertical => {
                        cursor_column = column;
                        cursor_row = row + row_span;
                        if cursor_row >= row_limit {
                            cursor_row = 0;
                            cursor_column = column + column_span;
                        }
                    }
                }
                (row, column)
            }
        };
        for row in row..row + row_span {
            for column in column..column + column_span {
                occupied.insert((row, column));
            }
        }
        max_row = max_row.max(row + row_span);
        max_column = max_column.max(column + column_span);
        cells.push(Cell {
            index,
            row,
            column,
            row_span,
            column_span,
        });
    }

    let mut row_count = max_row.max(group.row_count.minimum().min(MAX_TRACKS));
    let mut column_count = max_column.max(group.column_count.minimum().min(MAX_TRACKS));

    // 2. Optional track compaction ------------------------------------------
    if !group.row_order_preserved && !cells.is_empty() {
        row_count = compact_tracks(row_count, cells.iter_mut().map(|cell| (&mut cell.row, cell.row_span)).collect());
    }
    if !group.column_order_preserved && !cells.is_empty() {
        column_count = compact_tracks(
            column_count,
            cells
                .iter_mut()
                .map(|cell| (&mut cell.column, cell.column_span))
                .collect(),
        );
    }

    // 3. Margins -------------------------------------------------------------
    let mut margins: Vec<(f32, f32, f32, f32)> = Vec::with_capacity(cells.len());
    for cell in &cells {
        let (mut left, mut top, mut right, mut bottom) =
            group.children[cell.index].margins.physical(direction);
        left = finite(left).max(0.0);
        top = finite(top).max(0.0);
        right = finite(right).max(0.0);
        bottom = finite(bottom).max(0.0);
        if group.use_default_margins {
            let gap = finite(options.default_margin).max(0.0);
            if cell.column > 0 {
                left = left.max(gap);
            }
            if cell.column + cell.column_span < column_count {
                right = right.max(gap);
            }
            if cell.row > 0 {
                top = top.max(gap);
            }
            if cell.row + cell.row_span < row_count {
                bottom = bottom.max(gap);
            }
        }
        margins.push((left, top, right, bottom));
    }

    // 4. Intrinsic sizes -----------------------------------------------------
    let mut intrinsic: Vec<(f32, f32)> = Vec::with_capacity(cells.len());
    for cell in &cells {
        let child = &group.children[cell.index];
        let found = child
            .id
            .as_deref()
            .and_then(|id| measurements.iter().find(|measurement| measurement.id.as_str() == id));
        intrinsic.push(match found {
            Some(measurement) => (
                finite(measurement.width).max(0.0),
                finite(measurement.height).max(0.0),
            ),
            None => (0.0, 0.0),
        });
    }

    let mut widths: Vec<f32> = Vec::with_capacity(cells.len());
    let mut heights: Vec<f32> = Vec::with_capacity(cells.len());
    for (index, cell) in cells.iter().enumerate() {
        let child = &group.children[cell.index];
        let (intrinsic_width, intrinsic_height) = intrinsic[index];
        widths.push(match child.width {
            Length::Fixed(value) => finite(value).max(0.0),
            Length::WrapContent => intrinsic_width,
            // A match_parent child only fills when the container has a size;
            // inside a wrap_content container it behaves like wrap_content.
            Length::MatchParent => {
                if width > 0.0 {
                    0.0
                } else {
                    intrinsic_width
                }
            }
        });
        heights.push(match child.height {
            Length::Fixed(value) => finite(value).max(0.0),
            Length::WrapContent => intrinsic_height,
            Length::MatchParent => {
                if height > 0.0 {
                    0.0
                } else {
                    intrinsic_height
                }
            }
        });
    }

    // 5. Track sizing --------------------------------------------------------
    let mut columns: Vec<f32> = vec![0.0; column_count];
    let mut rows: Vec<f32> = vec![0.0; row_count];
    for (index, cell) in cells.iter().enumerate() {
        let (left, top, right, bottom) = margins[index];
        let extra_width = match group.alignment_mode {
            AlignmentMode::AlignMargins => left + right,
            AlignmentMode::AlignBounds => 0.0,
        };
        let extra_height = match group.alignment_mode {
            AlignmentMode::AlignMargins => top + bottom,
            AlignmentMode::AlignBounds => 0.0,
        };
        if cell.column_span == 1 {
            columns[cell.column] = columns[cell.column].max(widths[index] + extra_width);
        }
        if cell.row_span == 1 {
            rows[cell.row] = rows[cell.row].max(heights[index] + extra_height);
        }
    }
    for (index, cell) in cells.iter().enumerate() {
        let (left, top, right, bottom) = margins[index];
        if cell.column_span > 1 {
            let extra = match group.alignment_mode {
                AlignmentMode::AlignMargins => left + right,
                AlignmentMode::AlignBounds => 0.0,
            };
            grow_span(
                &mut columns,
                cell.column,
                cell.column_span,
                widths[index] + extra,
            );
        }
        if cell.row_span > 1 {
            let extra = match group.alignment_mode {
                AlignmentMode::AlignMargins => top + bottom,
                AlignmentMode::AlignBounds => 0.0,
            };
            grow_span(&mut rows, cell.row, cell.row_span, heights[index] + extra);
        }
    }

    // 5b. match_parent children claim the container --------------------------
    if width > 0.0 {
        let available = (width - pad_left - pad_right).max(0.0);
        for (index, cell) in cells.iter().enumerate() {
            if group.children[cell.index].width == Length::MatchParent {
                let (left, _, right, _) = margins[index];
                grow_span(
                    &mut columns,
                    cell.column,
                    cell.column_span,
                    available - left - right,
                );
            }
        }
    }
    if height > 0.0 {
        let available = (height - pad_top - pad_bottom).max(0.0);
        for (index, cell) in cells.iter().enumerate() {
            if group.children[cell.index].height == Length::MatchParent {
                let (_, top, _, bottom) = margins[index];
                grow_span(
                    &mut rows,
                    cell.row,
                    cell.row_span,
                    available - top - bottom,
                );
            }
        }
    }

    // 6. Weights -------------------------------------------------------------
    if width > 0.0 {
        let available = (width - pad_left - pad_right).max(0.0);
        let base: f32 = columns.iter().copied().sum();
        let extra = available - base;
        let total: f32 = cells
            .iter()
            .map(|cell| usable_weight(group.children[cell.index].column.weight))
            .sum();
        if extra > 0.0 && total > 0.0 {
            for cell in &cells {
                let weight = usable_weight(group.children[cell.index].column.weight);
                if weight <= 0.0 {
                    continue;
                }
                let share = extra * weight / total / cell.column_span as f32;
                for track in &mut columns[cell.column..cell.column + cell.column_span] {
                    *track += share;
                }
            }
        }
    }
    if height > 0.0 {
        let available = (height - pad_top - pad_bottom).max(0.0);
        let base: f32 = rows.iter().copied().sum();
        let extra = available - base;
        let total: f32 = cells
            .iter()
            .map(|cell| usable_weight(group.children[cell.index].row.weight))
            .sum();
        if extra > 0.0 && total > 0.0 {
            for cell in &cells {
                let weight = usable_weight(group.children[cell.index].row.weight);
                if weight <= 0.0 {
                    continue;
                }
                let share = extra * weight / total / cell.row_span as f32;
                for track in &mut rows[cell.row..cell.row + cell.row_span] {
                    *track += share;
                }
            }
        }
    }

    // 7. Overflow ------------------------------------------------------------
    if width > 0.0 {
        let total: f32 = columns.iter().copied().sum();
        if total > (width - pad_left - pad_right).max(0.0) + 0.01 {
            push_issue(
                &mut issues,
                Issue::new(
                    IssueKind::Overflow,
                    group.id.clone(),
                    format!(
                        "columns need {}dp but only {}dp is available",
                        trim_number(total),
                        trim_number((width - pad_left - pad_right).max(0.0))
                    ),
                ),
            );
        }
    }
    if height > 0.0 {
        let total: f32 = rows.iter().copied().sum();
        if total > (height - pad_top - pad_bottom).max(0.0) + 0.01 {
            push_issue(
                &mut issues,
                Issue::new(
                    IssueKind::Overflow,
                    group.id.clone(),
                    format!(
                        "rows need {}dp but only {}dp is available",
                        trim_number(total),
                        trim_number((height - pad_top - pad_bottom).max(0.0))
                    ),
                ),
            );
        }
    }

    // 8. Placement -----------------------------------------------------------
    let column_offsets = offsets(&columns, pad_left);
    let row_offsets = offsets(&rows, pad_top);
    let mut placements: Vec<Placement> = Vec::with_capacity(cells.len());
    for (index, cell) in cells.iter().enumerate() {
        let child = &group.children[cell.index];
        let (left, top, right, bottom) = margins[index];
        let cell_left = column_offsets[cell.column];
        let cell_top = row_offsets[cell.row];
        let cell_width = column_offsets[cell.column + cell.column_span] - cell_left;
        let cell_height = row_offsets[cell.row + cell.row_span] - cell_top;
        let box_width = (cell_width - left - right).max(0.0);
        let box_height = (cell_height - top - bottom).max(0.0);

        let mut child_width = match child.width {
            Length::MatchParent if width > 0.0 => box_width,
            _ => widths[index],
        };
        let mut child_height = match child.height {
            Length::MatchParent if height > 0.0 => box_height,
            _ => heights[index],
        };

        let offset_x = match child.gravity.horizontal(direction) {
            HorizontalAlignment::Fill => {
                child_width = box_width;
                0.0
            }
            HorizontalAlignment::Left => 0.0,
            HorizontalAlignment::Center => (box_width - child_width) / 2.0,
            HorizontalAlignment::Right => box_width - child_width,
        };
        let offset_y = match child.gravity.vertical() {
            VerticalAlignment::Fill => {
                child_height = box_height;
                0.0
            }
            VerticalAlignment::Top => 0.0,
            VerticalAlignment::Center => (box_height - child_height) / 2.0,
            VerticalAlignment::Bottom => box_height - child_height,
        };

        let x = cell_left + left + offset_x;
        let y = cell_top + top + offset_y;
        placements.push(Placement {
            index: cell.index,
            id: child.id.clone(),
            row: cell.row,
            column: cell.column,
            row_span: cell.row_span,
            column_span: cell.column_span,
            rect: Rect::new(x, y, x + child_width.max(0.0), y + child_height.max(0.0)),
            visibility: child.visibility,
        });
    }

    Solution {
        placements,
        issues,
        content: Rect::new(
            pad_left,
            pad_top,
            pad_left + columns.iter().copied().sum::<f32>(),
            pad_top + rows.iter().copied().sum::<f32>(),
        ),
        columns,
        rows,
    }
}

// ---------------------------------------------------------------------------
// Solving helpers
// ---------------------------------------------------------------------------

/// Zero for non-finite values, the value otherwise.
fn finite(value: f32) -> f32 {
    if value.is_finite() {
        value
    } else {
        0.0
    }
}

/// A weight that can take space: finite and positive.
fn usable_weight(weight: f32) -> f32 {
    if weight.is_finite() && weight > 0.0 {
        weight
    } else {
        0.0
    }
}

/// Whether every cell of a span is free.
fn span_free(
    occupied: &HashSet<(usize, usize)>,
    row: usize,
    column: usize,
    row_span: usize,
    column_span: usize,
) -> bool {
    for row in row..row + row_span {
        for column in column..column + column_span {
            if occupied.contains(&(row, column)) {
                return false;
            }
        }
    }
    true
}

/// First free column in one row.
fn first_free_column(
    occupied: &HashSet<(usize, usize)>,
    row: usize,
    row_span: usize,
    column_span: usize,
) -> usize {
    let last = MAX_TRACKS - column_span;
    for column in 0..=last {
        if span_free(occupied, row, column, row_span, column_span) {
            return column;
        }
    }
    0
}

/// First free row in one column.
fn first_free_row(
    occupied: &HashSet<(usize, usize)>,
    column: usize,
    row_span: usize,
    column_span: usize,
) -> usize {
    let last = MAX_TRACKS - row_span;
    for row in 0..=last {
        if span_free(occupied, row, column, row_span, column_span) {
            return row;
        }
    }
    0
}

/// First free block at or after a cursor inside declared track limits.
///
/// Falls back to the unbounded scan when the spans do not fit the limits.
fn first_free_bounded(
    occupied: &HashSet<(usize, usize)>,
    start_row: usize,
    start_column: usize,
    row_span: usize,
    column_span: usize,
    orientation: Orientation,
    column_limit: usize,
    row_limit: usize,
) -> (usize, usize) {
    let row_end = row_limit.min(MAX_TRACKS).saturating_sub(row_span);
    let column_end = column_limit.min(MAX_TRACKS).saturating_sub(column_span);
    let start_row = start_row.min(MAX_TRACKS - row_span);
    let start_column = start_column.min(MAX_TRACKS - column_span);
    if row_limit >= row_span && column_limit >= column_span {
        match orientation {
            Orientation::Horizontal => {
                for row in start_row..=row_end {
                    let first = if row == start_row { start_column } else { 0 };
                    for column in first..=column_end {
                        if span_free(occupied, row, column, row_span, column_span) {
                            return (row, column);
                        }
                    }
                }
            }
            Orientation::Vertical => {
                for column in start_column..=column_end {
                    let first = if column == start_column { start_row } else { 0 };
                    for row in first..=row_end {
                        if span_free(occupied, row, column, row_span, column_span) {
                            return (row, column);
                        }
                    }
                }
            }
        }
    }
    first_free_from(
        occupied,
        start_row,
        start_column,
        row_span,
        column_span,
        orientation,
    )
}

/// First free block at or after a cursor, in fill order.
fn first_free_from(
    occupied: &HashSet<(usize, usize)>,
    start_row: usize,
    start_column: usize,
    row_span: usize,
    column_span: usize,
    orientation: Orientation,
) -> (usize, usize) {
    let last_row = MAX_TRACKS - row_span;
    let last_column = MAX_TRACKS - column_span;
    let start_row = start_row.min(last_row);
    let start_column = start_column.min(last_column);
    match orientation {
        Orientation::Horizontal => {
            for row in start_row..=last_row {
                let first = if row == start_row { start_column } else { 0 };
                for column in first..=last_column {
                    if span_free(occupied, row, column, row_span, column_span) {
                        return (row, column);
                    }
                }
            }
        }
        Orientation::Vertical => {
            for column in start_column..=last_column {
                let first = if column == start_column { start_row } else { 0 };
                for row in first..=last_row {
                    if span_free(occupied, row, column, row_span, column_span) {
                        return (row, column);
                    }
                }
            }
        }
    }
    (start_row, start_column)
}

/// Grow a span of tracks equally until their sum reaches `need`.
fn grow_span(tracks: &mut [f32], start: usize, span: usize, need: f32) {
    if start >= tracks.len() || span == 0 {
        return;
    }
    let end = (start + span).min(tracks.len());
    let current: f32 = tracks[start..end].iter().copied().sum();
    let need = finite(need).max(0.0);
    if need <= current {
        return;
    }
    let share = (need - current) / (end - start) as f32;
    for track in &mut tracks[start..end] {
        *track += share;
    }
}

/// Running offsets for track sizes, starting at `origin`.
fn offsets(tracks: &[f32], origin: f32) -> Vec<f32> {
    let mut offsets = Vec::with_capacity(tracks.len() + 1);
    offsets.push(origin);
    for track in tracks {
        let next = offsets.last().copied().unwrap_or(origin) + finite(*track).max(0.0);
        offsets.push(next);
    }
    offsets
}

/// Compact tracks that no cell uses, returning the new count.
fn compact_tracks(count: usize, cells: Vec<(&mut usize, usize)>) -> usize {
    let mut used = vec![false; count];
    for (start, span) in &cells {
        for track in **start..(**start + *span).min(count) {
            used[track] = true;
        }
    }
    let mut mapping = vec![0usize; count];
    let mut next = 0usize;
    for (track, is_used) in used.iter().enumerate() {
        if *is_used {
            mapping[track] = next;
            next += 1;
        }
    }
    for (start, _) in cells {
        *start = mapping[*start];
    }
    next
}

// ---------------------------------------------------------------------------
// Parsing
// ---------------------------------------------------------------------------

/// One scanned XML tag with raw attribute slices.
struct Tag<'a> {
    name: &'a str,
    attrs: Vec<(&'a str, &'a str)>,
    self_closing: bool,
    closing: bool,
}

/// Local part of a namespaced or fully-qualified name.
fn local_name(name: &str) -> &str {
    name.rsplit(['.', ':']).next().unwrap_or(name)
}

/// Namespace prefix of an attribute, when it has one.
fn prefix(name: &str) -> Option<&str> {
    name.split_once(':').map(|(prefix, _)| prefix)
}

/// Whether an attribute is a namespace declaration or design-time hint.
fn is_ignored_attribute(name: &str) -> bool {
    matches!(prefix(name), Some("xmlns") | Some("tools"))
}

/// Whether a byte ends an element or attribute name.
fn is_name_end(byte: u8) -> bool {
    byte.is_ascii_whitespace() || byte == b'/' || byte == b'>' || byte == b'='
}

/// Scan tags tolerantly, skipping comments, CDATA, declarations and PIs.
fn scan_tags(xml: &str) -> Vec<Tag<'_>> {
    let bytes = xml.as_bytes();
    let mut tags = Vec::new();
    let mut position = 0usize;
    while position < bytes.len() {
        match xml[position..].find('<') {
            Some(offset) => position += offset,
            None => break,
        }
        let rest = &xml[position..];
        if rest.starts_with("<!--") {
            position = match rest.find("-->") {
                Some(end) => position + end + 3,
                None => bytes.len(),
            };
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            position = match rest.find("]]>") {
                Some(end) => position + end + 3,
                None => bytes.len(),
            };
            continue;
        }
        if rest.starts_with("<!") {
            position = match rest.find('>') {
                Some(end) => position + end + 1,
                None => bytes.len(),
            };
            continue;
        }
        if rest.starts_with("<?") {
            position = match rest.find("?>") {
                Some(end) => position + end + 2,
                None => bytes.len(),
            };
            continue;
        }

        let mut cursor = position + 1;
        let closing = cursor < bytes.len() && bytes[cursor] == b'/';
        if closing {
            cursor += 1;
        }
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        let name_start = cursor;
        while cursor < bytes.len() && !is_name_end(bytes[cursor]) {
            cursor += 1;
        }
        let name = &xml[name_start..cursor];
        let mut attrs: Vec<(&str, &str)> = Vec::new();
        let mut self_closing = false;
        loop {
            while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
            if cursor >= bytes.len() {
                break;
            }
            if bytes[cursor] == b'>' {
                cursor += 1;
                break;
            }
            if bytes[cursor] == b'/' {
                self_closing = true;
                cursor += 1;
                if cursor < bytes.len() && bytes[cursor] == b'>' {
                    cursor += 1;
                }
                break;
            }
            let attr_start = cursor;
            while cursor < bytes.len()
                && !bytes[cursor].is_ascii_whitespace()
                && bytes[cursor] != b'='
                && bytes[cursor] != b'/'
                && bytes[cursor] != b'>'
            {
                cursor += 1;
            }
            let attr_name = &xml[attr_start..cursor];
            if attr_name.is_empty() {
                cursor += 1;
                continue;
            }
            while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
            let mut value = "";
            if cursor < bytes.len() && bytes[cursor] == b'=' {
                cursor += 1;
                while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                    cursor += 1;
                }
                if cursor < bytes.len() && (bytes[cursor] == b'"' || bytes[cursor] == b'\'') {
                    let quote = bytes[cursor];
                    cursor += 1;
                    let value_start = cursor;
                    while cursor < bytes.len() && bytes[cursor] != quote {
                        cursor += 1;
                    }
                    value = &xml[value_start..cursor];
                    if cursor < bytes.len() {
                        cursor += 1;
                    }
                } else {
                    let value_start = cursor;
                    while cursor < bytes.len()
                        && !bytes[cursor].is_ascii_whitespace()
                        && bytes[cursor] != b'>'
                    {
                        cursor += 1;
                    }
                    value = &xml[value_start..cursor];
                }
            }
            attrs.push((attr_name, value));
        }
        tags.push(Tag {
            name,
            attrs,
            self_closing,
            closing,
        });
        position = cursor.max(position + 1);
    }
    tags
}

/// Parse layout XML into GridLayout groups.
///
/// Every element whose local name is `GridLayout` becomes a [`Group`]. A
/// nested GridLayout is both a child of its parent group and a group of its
/// own. Structural problems are collected in [`Layout::issues`] and never
/// abort parsing.
pub fn parse(xml: &str) -> Layout {
    let tags = scan_tags(xml);
    let mut layout = Layout::default();
    let mut stack: Vec<&str> = Vec::new();
    // (group index, nesting depth of the GridLayout element)
    let mut open_groups: Vec<(usize, usize)> = Vec::new();

    for tag in tags {
        if tag.closing {
            match stack.iter().rposition(|open| *open == tag.name) {
                Some(position) => stack.truncate(position),
                None => push_issue(
                    &mut layout.issues,
                    Issue::new(
                        IssueKind::UnexpectedCloseTag,
                        Some(tag.name.to_string()),
                        format!("closing tag </{}> has no open element", tag.name),
                    ),
                ),
            }
            open_groups.retain(|(_, depth)| *depth < stack.len());
            continue;
        }

        let depth = stack.len();
        if let Some((group_index, group_depth)) = open_groups.last().copied() {
            if depth == group_depth + 1 {
                if layout.groups[group_index].children.len() >= MAX_CHILDREN {
                    push_issue(
                        &mut layout.issues,
                        Issue::new(
                            IssueKind::TooManyChildren,
                            Some(tag.name.to_string()),
                            format!(
                                "<{}> has more than {} direct children and is ignored",
                                tag.name, MAX_CHILDREN
                            ),
                        ),
                    );
                } else {
                    let child = parse_child(&tag, &mut layout.issues);
                    layout.groups[group_index].children.push(child);
                }
            }
        }

        if local_name(tag.name) == "GridLayout" {
            if depth >= MAX_XML_DEPTH {
                push_issue(
                    &mut layout.issues,
                    Issue::new(
                        IssueKind::TooDeep,
                        Some(tag.name.to_string()),
                        format!(
                            "<{}> is nested deeper than {} levels and is ignored",
                            tag.name, MAX_XML_DEPTH
                        ),
                    ),
                );
            } else {
                let group = parse_group(&tag, &mut layout.issues);
                layout.groups.push(group);
                if !tag.self_closing {
                    open_groups.push((layout.groups.len() - 1, depth));
                }
            }
        }

        if !tag.self_closing {
            stack.push(tag.name);
        }
    }

    for name in &stack {
        push_issue(
            &mut layout.issues,
            Issue::new(
                IssueKind::UnclosedTag,
                Some(name.to_string()),
                format!("<{}> was never closed", name),
            ),
        );
    }

    layout
}

/// Build one group from its start tag.
fn parse_group(tag: &Tag<'_>, issues: &mut Vec<Issue>) -> Group {
    let mut group = Group::new(tag.name);
    for (name, raw) in &tag.attrs {
        if is_ignored_attribute(name) {
            continue;
        }
        let value = decode_entities(raw);
        match local_name(name) {
            "id" => group.id = normalize_id(&value),
            "rowCount" => match TrackCount::parse(&value) {
                Some(count) => group.row_count = count,
                None => push_issue(
                    issues,
                    Issue::new(
                        IssueKind::InvalidTrackCount,
                        group.id.clone(),
                        format!("rowCount {:?} is not N or N+", value),
                    ),
                ),
            },
            "columnCount" => match TrackCount::parse(&value) {
                Some(count) => group.column_count = count,
                None => push_issue(
                    issues,
                    Issue::new(
                        IssueKind::InvalidTrackCount,
                        group.id.clone(),
                        format!("columnCount {:?} is not N or N+", value),
                    ),
                ),
            },
            "orientation" => match Orientation::parse(&value) {
                Some(orientation) => group.orientation = orientation,
                None => push_issue(
                    issues,
                    Issue::new(
                        IssueKind::InvalidOrientation,
                        group.id.clone(),
                        format!("orientation {:?} is not horizontal or vertical", value),
                    ),
                ),
            },
            "alignmentMode" => match AlignmentMode::parse(&value) {
                Some(mode) => group.alignment_mode = mode,
                None => push_issue(
                    issues,
                    Issue::new(
                        IssueKind::InvalidAlignmentMode,
                        group.id.clone(),
                        format!(
                            "alignmentMode {:?} is not alignMargins or alignBounds",
                            value
                        ),
                    ),
                ),
            },
            "useDefaultMargins" => match parse_bool(&value) {
                Some(flag) => group.use_default_margins = flag,
                None => push_issue(
                    issues,
                    Issue::new(
                        IssueKind::InvalidBoolean,
                        group.id.clone(),
                        format!("useDefaultMargins {:?} is not true or false", value),
                    ),
                ),
            },
            "rowOrderPreserved" => match parse_bool(&value) {
                Some(flag) => group.row_order_preserved = flag,
                None => push_issue(
                    issues,
                    Issue::new(
                        IssueKind::InvalidBoolean,
                        group.id.clone(),
                        format!("rowOrderPreserved {:?} is not true or false", value),
                    ),
                ),
            },
            "columnOrderPreserved" => match parse_bool(&value) {
                Some(flag) => group.column_order_preserved = flag,
                None => push_issue(
                    issues,
                    Issue::new(
                        IssueKind::InvalidBoolean,
                        group.id.clone(),
                        format!("columnOrderPreserved {:?} is not true or false", value),
                    ),
                ),
            },
            other => {
                if let Some(suffix) = other.strip_prefix("padding") {
                    if let Err(detail) = group.padding.set(suffix, &value) {
                        push_issue(
                            issues,
                            Issue::new(
                                IssueKind::InvalidMargin,
                                group.id.clone(),
                                format!("{}: {}", other, detail),
                            ),
                        );
                    }
                }
            }
        }
    }
    group
}

/// Build one child from its start tag.
fn parse_child(tag: &Tag<'_>, issues: &mut Vec<Issue>) -> Child {
    let mut child = Child::new(tag.name);
    for (name, raw) in &tag.attrs {
        if is_ignored_attribute(name) {
            continue;
        }
        let value = decode_entities(raw);
        match local_name(name) {
            "id" => child.id = normalize_id(&value),
            "layout_width" => parse_length(&mut child.width, &value, "layout_width", child.id.clone(), issues),
            "layout_height" => parse_length(&mut child.height, &value, "layout_height", child.id.clone(), issues),
            "layout_row" => {
                child.row.index = parse_track_index(
                    &value,
                    "layout_row",
                    child.id.clone(),
                    issues,
                )
            }
            "layout_column" => {
                child.column.index = parse_track_index(
                    &value,
                    "layout_column",
                    child.id.clone(),
                    issues,
                )
            }
            "layout_rowSpan" => {
                child.row.span = parse_span(&value, "layout_rowSpan", child.id.clone(), issues)
            }
            "layout_columnSpan" => {
                child.column.span =
                    parse_span(&value, "layout_columnSpan", child.id.clone(), issues)
            }
            "layout_rowWeight" => {
                child.row.weight = parse_weight(
                    &value,
                    "layout_rowWeight",
                    child.id.clone(),
                    issues,
                )
            }
            "layout_columnWeight" => {
                child.column.weight = parse_weight(
                    &value,
                    "layout_columnWeight",
                    child.id.clone(),
                    issues,
                )
            }
            "layout_gravity" => {
                let (gravity, unknown) = Gravity::parse(&value);
                child.gravity = gravity;
                for token in unknown {
                    push_issue(
                        issues,
                        Issue::new(
                            IssueKind::InvalidGravity,
                            child.id.clone(),
                            format!("layout_gravity token {:?} is unknown", token),
                        ),
                    );
                }
            }
            "visibility" => match Visibility::parse(&value) {
                Some(visibility) => child.visibility = visibility,
                None => push_issue(
                    issues,
                    Issue::new(
                        IssueKind::InvalidVisibility,
                        child.id.clone(),
                        format!("visibility {:?} is not visible, invisible or gone", value),
                    ),
                ),
            },
            other => {
                if let Some(suffix) = other.strip_prefix("layout_margin") {
                    if let Err(detail) = child.margins.set(suffix, &value) {
                        push_issue(
                            issues,
                            Issue::new(
                                IssueKind::InvalidMargin,
                                child.id.clone(),
                                format!("{}: {}", other, detail),
                            ),
                        );
                    }
                }
            }
        }
    }
    child
}

/// Parse a child length attribute, reporting the value when it is invalid.
fn parse_length(
    slot: &mut Length,
    value: &str,
    attribute: &str,
    element: Option<String>,
    issues: &mut Vec<Issue>,
) {
    match Length::parse(value) {
        Some(length) => *slot = length,
        None => push_issue(
            issues,
            Issue::new(
                IssueKind::InvalidDimension,
                element,
                format!("{} {:?} is not a length", attribute, value),
            ),
        ),
    }
}

/// Parse a row/column index; negative values mean auto-placement.
fn parse_track_index(
    value: &str,
    attribute: &str,
    element: Option<String>,
    issues: &mut Vec<Issue>,
) -> Option<usize> {
    let text = value.trim();
    if text.is_empty() || text == "@null" || text.starts_with('-') {
        return None;
    }
    match text.parse::<usize>() {
        Ok(index) if index < MAX_TRACKS => Some(index),
        Ok(index) => {
            push_issue(
                issues,
                Issue::new(
                    IssueKind::InvalidTrackIndex,
                    element,
                    format!(
                        "{} {} is beyond {} tracks and is clamped",
                        attribute, index, MAX_TRACKS
                    ),
                ),
            );
            Some(MAX_TRACKS - 1)
        }
        Err(_) => {
            push_issue(
                issues,
                Issue::new(
                    IssueKind::InvalidTrackIndex,
                    element,
                    format!("{} {:?} is not a track index", attribute, value),
                ),
            );
            None
        }
    }
}

/// Parse a span, clamping it to [`MAX_SPAN`].
fn parse_span(
    value: &str,
    attribute: &str,
    element: Option<String>,
    issues: &mut Vec<Issue>,
) -> usize {
    match value.trim().parse::<usize>() {
        Ok(span) if span >= 1 => {
            if span > MAX_SPAN {
                push_issue(
                    issues,
                    Issue::new(
                        IssueKind::InvalidSpan,
                        element,
                        format!("{} {} is clamped to {}", attribute, span, MAX_SPAN),
                    ),
                );
                MAX_SPAN
            } else {
                span
            }
        }
        _ => {
            push_issue(
                issues,
                Issue::new(
                    IssueKind::InvalidSpan,
                    element,
                    format!("{} {:?} is not a positive number", attribute, value),
                ),
            );
            1
        }
    }
}

/// Parse a weight, rejecting negative or non-finite values.
fn parse_weight(
    value: &str,
    attribute: &str,
    element: Option<String>,
    issues: &mut Vec<Issue>,
) -> f32 {
    match value.trim().parse::<f32>() {
        Ok(weight) if weight.is_finite() && weight >= 0.0 => weight,
        _ => {
            push_issue(
                issues,
                Issue::new(
                    IssueKind::InvalidWeight,
                    element,
                    format!("{} {:?} is not a non-negative number", attribute, value),
                ),
            );
            0.0
        }
    }
}

/// Parse `true`/`false`.
fn parse_bool(value: &str) -> Option<bool> {
    match value.trim() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------

/// Decode the five XML entities and numeric character references.
///
/// Unknown or unterminated references are kept verbatim, so a stray `&` in an
/// attribute value survives unchanged.
pub fn decode_entities(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(position) = rest.find('&') {
        out.push_str(&rest[..position]);
        let after = &rest[position..];
        let decoded = after.find(';').and_then(|end| {
            let entity = &after[1..end];
            let character = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                    u32::from_str_radix(&entity[2..], 16).ok().and_then(char::from_u32)
                }
                _ if entity.starts_with('#') => {
                    entity[1..].parse::<u32>().ok().and_then(char::from_u32)
                }
                _ => None,
            };
            character.map(|character| (end + 1, character))
        });
        match decoded {
            Some((end, character)) => {
                out.push(character);
                rest = &after[end..];
            }
            None => {
                out.push('&');
                rest = &after[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Escape a value for a double-quoted XML attribute.
pub fn escape_attribute(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

/// Format a number without a trailing `.0` or trailing zeros.
pub fn trim_number(value: f32) -> String {
    if !value.is_finite() {
        return "0".to_string();
    }
    let rounded = (value * 1000.0).round() / 1000.0;
    if rounded == rounded.trunc() {
        return format!("{}", rounded as i64);
    }
    let mut text = format!("{:.3}", rounded);
    while text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    text
}

/// Normalise an id reference (`@+id/x`, `@id/x`, `@android:id/x`, `x`) to `x`.
pub fn normalize_id(value: &str) -> Option<String> {
    let text = value.trim();
    if text.is_empty() || text == "@null" {
        return None;
    }
    let text = text.strip_prefix('@').unwrap_or(text);
    let text = text.strip_prefix('+').unwrap_or(text);
    let name = text.rsplit('/').next().unwrap_or(text);
    let name = name.rsplit(':').next().unwrap_or(name).trim();
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

/// Append serialized inset attributes (`left`, `top`, `right`, `bottom`,
/// `start`, `end`).
fn push_inset_attributes(parts: &mut Vec<String>, name: &str, insets: &Margins) {
    for (side, value) in [
        ("Left", insets.left),
        ("Top", insets.top),
        ("Right", insets.right),
        ("Bottom", insets.bottom),
    ] {
        if value != 0.0 {
            parts.push(format!("{}{}=\"{}dp\"", name, side, trim_number(value)));
        }
    }
    if let Some(start) = insets.start {
        parts.push(format!("{}Start=\"{}dp\"", name, trim_number(start)));
    }
    if let Some(end) = insets.end {
        parts.push(format!("{}End=\"{}dp\"", name, trim_number(end)));
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<GridLayout xmlns:android="http://schemas.android.com/apk/res/android"
    android:id="@+id/root"
    android:rowCount="2"
    android:columnCount="3"
    android:orientation="vertical"
    android:alignmentMode="alignBounds"
    android:useDefaultMargins="true"
    android:rowOrderPreserved="false"
    android:paddingStart="4dp"
    android:paddingTop="2dp">
    <TextView
        android:id="@+id/title"
        android:layout_width="100dp"
        android:layout_height="40dp"
        android:layout_row="0"
        android:layout_column="0"
        android:layout_rowSpan="2"
        android:layout_columnSpan="2"
        android:layout_rowWeight="1"
        android:layout_columnWeight="2"
        android:layout_gravity="center"
        android:layout_marginStart="6dp"
        android:layout_marginBottom="2dp" />
    <Button
        android:id="@+id/action"
        android:layout_width="wrap_content"
        android:layout_height="match_parent"
        android:visibility="gone" />
</GridLayout>"#;

    fn one_group(xml: &str) -> Group {
        let layout = parse(xml);
        assert!(!layout.groups.is_empty(), "no GridLayout in {:?}", xml);
        layout.groups.into_iter().next().unwrap()
    }

    fn solve_xml(xml: &str, width: f32, height: f32) -> Solution {
        solve_with(xml, width, height, &[], &SolveOptions::default())
    }

    fn solve_with(
        xml: &str,
        width: f32,
        height: f32,
        measurements: &[Measurement],
        options: &SolveOptions,
    ) -> Solution {
        let group = one_group(xml);
        solve(&group, width, height, measurements, options)
    }

    fn close(actual: f32, expected: f32) -> bool {
        (actual - expected).abs() < 0.01
    }

    fn has_issue(issues: &[Issue], kind: IssueKind) -> bool {
        issues.iter().any(|issue| issue.kind == kind)
    }

    // -- Parsing -----------------------------------------------------------

    #[test]
    fn parses_container_attributes() {
        let layout = parse(SAMPLE);
        assert_eq!(layout.len(), 1);
        assert!(layout.issues.is_empty(), "{:?}", layout.issues);
        let group = layout.first_group().unwrap();
        assert_eq!(group.id.as_deref(), Some("root"));
        assert_eq!(group.row_count, TrackCount::Fixed(2));
        assert_eq!(group.column_count, TrackCount::Fixed(3));
        assert_eq!(group.orientation, Orientation::Vertical);
        assert_eq!(group.alignment_mode, AlignmentMode::AlignBounds);
        assert!(group.use_default_margins);
        assert!(!group.row_order_preserved);
        assert!(group.column_order_preserved);
        assert_eq!(group.children.len(), 2);
        assert_eq!(group.padding.start, Some(4.0));
        assert!(close(group.padding.top, 2.0));
    }

    #[test]
    fn parses_child_cells_spans_and_weights() {
        let group = one_group(SAMPLE);
        let title = &group.children[0];
        assert_eq!(title.id.as_deref(), Some("title"));
        assert_eq!(title.width, Length::Fixed(100.0));
        assert_eq!(title.height, Length::Fixed(40.0));
        assert_eq!(title.row.index, Some(0));
        assert_eq!(title.column.index, Some(0));
        assert_eq!(title.row.span, 2);
        assert_eq!(title.column.span, 2);
        assert!(close(title.row.weight, 1.0));
        assert!(close(title.column.weight, 2.0));
        assert!(title.gravity.contains(Gravity::CENTER));
        assert_eq!(title.margins.start, Some(6.0));
        assert!(close(title.margins.bottom, 2.0));

        let action = &group.children[1];
        assert_eq!(action.visibility, Visibility::Gone);
        assert_eq!(action.width, Length::WrapContent);
        assert_eq!(action.height, Length::MatchParent);
    }

    #[test]
    fn defaults_match_android() {
        let group = one_group("<GridLayout><View /></GridLayout>");
        assert_eq!(group.orientation, Orientation::Horizontal);
        assert_eq!(group.alignment_mode, AlignmentMode::AlignMargins);
        assert_eq!(group.row_count, TrackCount::Undefined);
        assert_eq!(group.column_count, TrackCount::Undefined);
        assert!(!group.use_default_margins);
        assert!(group.row_order_preserved);
        assert!(group.column_order_preserved);
        let child = &group.children[0];
        assert_eq!(child.width, Length::WrapContent);
        assert_eq!(child.height, Length::WrapContent);
        assert_eq!(child.row, CellSpec::new());
        assert_eq!(child.column, CellSpec::new());
        assert_eq!(child.visibility, Visibility::Visible);
        assert!(child.gravity.is_empty());
    }

    #[test]
    fn matches_namespaced_and_fully_qualified_names() {
        let xml = r#"<androidx.gridlayout.widget.GridLayout
            xmlns:app="http://schemas.android.com/apk/res-auto"
            app:rowCount="2" app:columnCount="4">
            <View app:layout_row="1" app:layout_column="2" app:layout_columnSpan="2" />
        </androidx.gridlayout.widget.GridLayout>"#;
        let layout = parse(xml);
        let group = layout.first_group().unwrap();
        assert_eq!(group.row_count, TrackCount::Fixed(2));
        assert_eq!(group.column_count, TrackCount::Fixed(4));
        let child = &group.children[0];
        assert_eq!(child.row.index, Some(1));
        assert_eq!(child.column.index, Some(2));
        assert_eq!(child.column.span, 2);
    }

    #[test]
    fn tolerant_xml_reader() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
        <!-- a comment with <tags> -->
        <GridLayout rowCount=2>
          <View android:id='@+id/a' android:layout_width=10dp checked />
          <![CDATA[ <GridView android:id="@+id/ignored" /> ]]>
          <View android:id="@+id/b"></View>
        </GridLayout>"#;
        let layout = parse(xml);
        assert_eq!(layout.len(), 1);
        assert!(layout.issues.is_empty(), "{:?}", layout.issues);
        let group = layout.first_group().unwrap();
        assert_eq!(group.row_count, TrackCount::Fixed(2));
        assert_eq!(group.children.len(), 2);
        assert_eq!(group.children[0].id.as_deref(), Some("a"));
        assert_eq!(group.children[0].width, Length::Fixed(10.0));
        assert_eq!(group.children[1].id.as_deref(), Some("b"));
    }

    #[test]
    fn tools_attributes_are_ignored() {
        let xml = r#"<GridLayout xmlns:tools="http://schemas.android.com/tools"
            tools:rowCount="5" tools:orientation="vertical">
            <View tools:layout_row="3" tools:layout_width="99dp" />
        </GridLayout>"#;
        let group = one_group(xml);
        assert_eq!(group.row_count, TrackCount::Undefined);
        assert_eq!(group.orientation, Orientation::Horizontal);
        assert_eq!(group.children[0].row.index, None);
        assert_eq!(group.children[0].width, Length::WrapContent);
    }

    #[test]
    fn invalid_values_are_reported_not_fatal() {
        let xml = r#"<GridLayout rowCount="many" columnCount="-2" orientation="diagonal"
            alignmentMode="round" useDefaultMargins="yes" rowOrderPreserved="nope">
            <View android:id="@+id/bad"
                android:layout_width="12sp"
                android:layout_height="???"
                android:layout_row="abc"
                android:layout_column="-4"
                android:layout_rowSpan="0"
                android:layout_columnSpan="not"
                android:layout_rowWeight="-1"
                android:layout_columnWeight="NaN"
                android:layout_gravity="middle"
                android:layout_margin="3px"
                android:visibility="hidden" />
        </GridLayout>"#;
        let layout = parse(xml);
        for kind in [
            IssueKind::InvalidTrackCount,
            IssueKind::InvalidOrientation,
            IssueKind::InvalidAlignmentMode,
            IssueKind::InvalidBoolean,
            IssueKind::InvalidDimension,
            IssueKind::InvalidTrackIndex,
            IssueKind::InvalidSpan,
            IssueKind::InvalidWeight,
            IssueKind::InvalidGravity,
            IssueKind::InvalidMargin,
            IssueKind::InvalidVisibility,
        ] {
            assert!(has_issue(&layout.issues, kind), "missing {:?}", kind);
        }
        let child = &layout.first_group().unwrap().children[0];
        assert_eq!(child.row.index, None);
        assert_eq!(child.column.index, None);
        assert_eq!(child.row.span, 1);
        assert_eq!(child.column.span, 1);
        assert!(close(child.row.weight, 0.0));
        assert!(close(child.column.weight, 0.0));
        assert_eq!(child.width, Length::WrapContent);
        assert_eq!(child.visibility, Visibility::Visible);
    }

    #[test]
    fn malformed_input_never_panics() {
        let cases = [
            "",
            "   ",
            "plain text",
            "<GridLayout",
            "<GridLayout>",
            "<GridLayout><",
            "</GridLayout>",
            "<GridLayout><View></GridLayout>",
            "<GridLayout><View/></GridLayout></Extra>",
            "<GridLayout attr==>",
            "<GridLayout android:id=\"unterminated>",
            "&<>&;",
        ];
        for case in cases {
            let layout = parse(case);
            let _ = layout.len() + layout.issues.len();
        }
        let deep = "<GridLayout>".repeat(300) + &"</GridLayout>".repeat(300);
        let layout = parse(&deep);
        assert_eq!(layout.len(), MAX_XML_DEPTH);
        assert!(has_issue(&layout.issues, IssueKind::TooDeep));
    }

    #[test]
    fn nested_gridlayout_is_child_and_group() {
        let xml = r#"<GridLayout android:id="@+id/outer">
            <GridLayout android:id="@+id/inner"><View /></GridLayout>
        </GridLayout>"#;
        let layout = parse(xml);
        assert_eq!(layout.len(), 2);
        assert_eq!(layout.groups[0].children.len(), 1);
        assert_eq!(layout.groups[0].children[0].tag, "GridLayout");
        assert_eq!(layout.groups[1].id.as_deref(), Some("inner"));
        assert_eq!(layout.groups[1].children.len(), 1);
    }

    #[test]
    fn decodes_xml_entities() {
        assert_eq!(
            decode_entities("a &amp; b &#65; &#x42; &unknown; &"),
            "a & b A B &unknown; &"
        );
        assert_eq!(escape_attribute("a<&\"'"), "a&lt;&amp;&quot;&apos;");
    }

    #[test]
    fn track_count_grammar() {
        assert_eq!(TrackCount::parse("2"), Some(TrackCount::Fixed(2)));
        assert_eq!(TrackCount::parse("2+"), Some(TrackCount::AtLeast(2)));
        assert_eq!(TrackCount::parse(" 3 "), Some(TrackCount::Fixed(3)));
        assert_eq!(TrackCount::parse("0"), Some(TrackCount::Undefined));
        assert_eq!(TrackCount::parse("-1"), None);
        assert_eq!(TrackCount::parse("x"), None);
        assert_eq!(TrackCount::Fixed(2).minimum(), 2);
        assert!(TrackCount::AtLeast(2).is_flexible());
        assert_eq!(TrackCount::AtLeast(2).xml().as_deref(), Some("2+"));
        assert_eq!(TrackCount::Undefined.xml(), None);
    }

    #[test]
    fn normalizes_id_references() {
        assert_eq!(normalize_id("@+id/foo").as_deref(), Some("foo"));
        assert_eq!(normalize_id("@id/foo").as_deref(), Some("foo"));
        assert_eq!(normalize_id("@android:id/list").as_deref(), Some("list"));
        assert_eq!(normalize_id("foo").as_deref(), Some("foo"));
        assert_eq!(normalize_id("@null"), None);
        assert_eq!(normalize_id(""), None);
    }

    #[test]
    fn gravity_parsing_and_resolution() {
        let (gravity, unknown) = Gravity::parse("center|start|bogus");
        assert!(gravity.contains(Gravity::CENTER_HORIZONTAL));
        assert!(gravity.contains(Gravity::START));
        assert_eq!(unknown, vec!["bogus".to_string()]);
        assert_eq!(gravity.horizontal(Direction::Ltr), HorizontalAlignment::Center);
        assert_eq!(gravity.vertical(), VerticalAlignment::Center);
        assert_eq!(Gravity::parse("center").0, Gravity::CENTER);
        assert_eq!(
            Gravity::parse("start").0.horizontal(Direction::Ltr),
            HorizontalAlignment::Left
        );
        assert_eq!(
            Gravity::parse("start").0.horizontal(Direction::Rtl),
            HorizontalAlignment::Right
        );
        assert_eq!(
            Gravity::parse("end").0.horizontal(Direction::Rtl),
            HorizontalAlignment::Left
        );
        assert_eq!(
            Gravity::parse("fill").0.horizontal(Direction::Ltr),
            HorizontalAlignment::Fill
        );
        assert_eq!(
            Gravity::parse("right|bottom").0.vertical(),
            VerticalAlignment::Bottom
        );
        assert!(Gravity::parse("left|top").0.xml().contains("left"));
    }

    #[test]
    fn margins_are_direction_aware() {
        let mut margins = Margins::default();
        margins.set("Start", "4dp").unwrap();
        margins.set("End", "6dp").unwrap();
        margins.set("Left", "1dp").unwrap();
        assert_eq!(margins.physical(Direction::Ltr), (4.0, 0.0, 6.0, 0.0));
        assert_eq!(margins.physical(Direction::Rtl), (6.0, 0.0, 4.0, 0.0));
        margins.set("Horizontal", "5dp").unwrap();
        assert!(close(margins.left, 5.0));
        assert!(close(margins.right, 5.0));
        assert!(margins.set("Diagonal", "1dp").is_err());
        assert!(margins.set("Top", "2px").is_err());
        assert!(margins.set("Top", "nope").is_err());
    }

    #[test]
    fn length_grammar() {
        assert_eq!(Length::parse("match_parent"), Some(Length::MatchParent));
        assert_eq!(Length::parse("fill_parent"), Some(Length::MatchParent));
        assert_eq!(Length::parse("wrap_content"), Some(Length::WrapContent));
        assert_eq!(Length::parse("12dp"), Some(Length::Fixed(12.0)));
        assert_eq!(Length::parse("1.5dip"), Some(Length::Fixed(1.5)));
        assert_eq!(Length::parse("8"), Some(Length::Fixed(8.0)));
        assert_eq!(Length::parse("12sp"), None);
        assert_eq!(Length::parse(""), None);
        assert_eq!(Length::Fixed(12.0).xml(), "12dp");
    }

    // -- Solving -----------------------------------------------------------

    #[test]
    fn solves_a_two_by_two_grid() {
        let xml = r#"<GridLayout>
            <View android:id="@+id/a" android:layout_width="50dp" android:layout_height="20dp" android:layout_row="0" android:layout_column="0"/>
            <View android:id="@+id/b" android:layout_width="70dp" android:layout_height="30dp" android:layout_row="0" android:layout_column="1"/>
            <View android:id="@+id/c" android:layout_width="60dp" android:layout_height="40dp" android:layout_row="1" android:layout_column="0"/>
            <View android:id="@+id/d" android:layout_width="40dp" android:layout_height="10dp" android:layout_row="1" android:layout_column="1"/>
        </GridLayout>"#;
        let solution = solve_xml(xml, 0.0, 0.0);
        assert!(solution.issues.is_empty(), "{:?}", solution.issues);
        assert!(close(solution.column_width(0), 60.0));
        assert!(close(solution.column_width(1), 70.0));
        assert!(close(solution.row_height(0), 30.0));
        assert!(close(solution.row_height(1), 40.0));
        assert!(close(solution.content_width(), 130.0));
        assert!(close(solution.content_height(), 70.0));

        let a = solution.rect("a").unwrap();
        assert!(close(a.left, 0.0) && close(a.top, 0.0));
        assert!(close(a.right, 50.0) && close(a.bottom, 20.0));
        let b = solution.rect("b").unwrap();
        assert!(close(b.left, 60.0) && close(b.right, 130.0));
        let c = solution.rect("c").unwrap();
        assert!(close(c.top, 30.0) && close(c.bottom, 70.0));
        let d = solution.rect("d").unwrap();
        assert!(close(d.left, 60.0) && close(d.top, 30.0));
    }

    #[test]
    fn spans_grow_tracks_equally() {
        let xml = r#"<GridLayout>
            <View android:id="@+id/wide" android:layout_width="100dp" android:layout_height="10dp" android:layout_row="0" android:layout_column="0" android:layout_columnSpan="2"/>
            <View android:id="@+id/narrow" android:layout_width="30dp" android:layout_height="10dp" android:layout_row="1" android:layout_column="0"/>
        </GridLayout>"#;
        let solution = solve_xml(xml, 0.0, 0.0);
        assert!(close(solution.column_width(0), 65.0));
        assert!(close(solution.column_width(1), 35.0));
        assert!(close(solution.rect("wide").unwrap().width(), 100.0));
    }

    #[test]
    fn weights_share_leftover_space() {
        let xml = r#"<GridLayout>
            <View android:id="@+id/a" android:layout_width="50dp" android:layout_height="10dp" android:layout_row="0" android:layout_column="0" android:layout_columnWeight="1"/>
            <View android:id="@+id/b" android:layout_width="50dp" android:layout_height="10dp" android:layout_row="0" android:layout_column="1" android:layout_columnWeight="3"/>
        </GridLayout>"#;
        let solution = solve_xml(xml, 300.0, 0.0);
        assert!(close(solution.column_width(0), 100.0));
        assert!(close(solution.column_width(1), 200.0));
        assert!(close(solution.rect("a").unwrap().left, 0.0));
        assert!(close(solution.rect("b").unwrap().left, 100.0));
    }

    #[test]
    fn without_weights_tracks_keep_their_size() {
        let xml = r#"<GridLayout>
            <View android:id="@+id/a" android:layout_width="50dp" android:layout_height="10dp"/>
        </GridLayout>"#;
        let solution = solve_xml(xml, 300.0, 100.0);
        assert!(close(solution.content_width(), 50.0));
        assert!(close(solution.content_height(), 10.0));
    }

    #[test]
    fn match_parent_children_claim_the_container() {
        let xml = r#"<GridLayout>
            <View android:id="@+id/a" android:layout_width="match_parent" android:layout_height="match_parent" android:layout_margin="10dp"/>
        </GridLayout>"#;
        let solution = solve_xml(xml, 200.0, 100.0);
        assert!(close(solution.column_width(0), 180.0));
        assert!(close(solution.row_height(0), 80.0));
        let a = solution.rect("a").unwrap();
        assert!(close(a.left, 10.0) && close(a.right, 170.0));
        assert!(close(a.top, 10.0) && close(a.bottom, 70.0));

        // Inside a wrap_content container match_parent behaves like wrap.
        let solution = solve_with(
            r#"<GridLayout><View android:id="@+id/a" android:layout_width="match_parent" android:layout_height="match_parent"/></GridLayout>"#,
            0.0,
            0.0,
            &[Measurement::new("a", 60.0, 25.0)],
            &SolveOptions::default(),
        );
        let a = solution.rect("a").unwrap();
        assert!(close(a.width(), 60.0) && close(a.height(), 25.0));
    }

    #[test]
    fn gravity_positions_children_in_their_cells() {
        let xml = r#"<GridLayout>
            <View android:id="@+id/sizer" android:layout_width="100dp" android:layout_height="20dp" android:layout_row="0" android:layout_column="0"/>
            <View android:id="@+id/centered" android:layout_width="40dp" android:layout_height="10dp" android:layout_row="0" android:layout_column="0" android:layout_gravity="center"/>
            <View android:id="@+id/ended" android:layout_width="40dp" android:layout_height="10dp" android:layout_row="0" android:layout_column="1" android:layout_gravity="end|bottom"/>
            <View android:id="@+id/filled" android:layout_width="wrap_content" android:layout_height="30dp" android:layout_row="1" android:layout_column="0" android:layout_gravity="fill_horizontal"/>
        </GridLayout>"#;
        let solution = solve_xml(xml, 0.0, 0.0);
        let centered = solution.rect("centered").unwrap();
        assert!(close(centered.left, 30.0) && close(centered.top, 5.0));
        let ended = solution.rect("ended").unwrap();
        assert!(close(ended.left, 100.0) && close(ended.top, 10.0));
        let filled = solution.rect("filled").unwrap();
        assert!(close(filled.left, 0.0) && close(filled.right, 100.0));
        assert!(close(filled.top, 20.0));
    }

    #[test]
    fn rtl_resolves_start_gravity() {
        let xml = r#"<GridLayout>
            <View android:id="@+id/sizer" android:layout_width="100dp" android:layout_height="10dp" android:layout_row="0" android:layout_column="0"/>
            <View android:id="@+id/start" android:layout_width="40dp" android:layout_height="10dp" android:layout_row="0" android:layout_column="0" android:layout_gravity="start"/>
        </GridLayout>"#;
        let ltr = solve_xml(xml, 0.0, 0.0);
        assert!(close(ltr.rect("start").unwrap().left, 0.0));
        let rtl = solve_with(
            xml,
            0.0,
            0.0,
            &[],
            &SolveOptions {
                direction: Direction::Rtl,
                ..SolveOptions::default()
            },
        );
        assert!(close(rtl.rect("start").unwrap().left, 60.0));
    }

    #[test]
    fn gone_children_are_skipped_and_invisible_ones_kept() {
        let xml = r#"<GridLayout>
            <View android:id="@+id/gone" android:layout_width="100dp" android:layout_height="10dp" android:visibility="gone"/>
            <View android:id="@+id/invisible" android:layout_width="50dp" android:layout_height="10dp" android:visibility="invisible"/>
            <View android:id="@+id/visible" android:layout_width="30dp" android:layout_height="10dp"/>
        </GridLayout>"#;
        let solution = solve_xml(xml, 0.0, 0.0);
        assert_eq!(solution.placements.len(), 2);
        assert!(solution.placement("gone").is_none());
        let invisible = solution.placement("invisible").unwrap();
        assert_eq!(invisible.visibility, Visibility::Invisible);
        assert!(close(invisible.rect.width(), 50.0));
        assert!(solution.placement("visible").is_some());
        assert!(close(solution.column_width(0), 50.0));
    }

    #[test]
    fn auto_placement_wraps_at_the_declared_column_count() {
        let mut xml = String::from("<GridLayout android:columnCount=\"3\">");
        for index in 0..5 {
            xml.push_str(&format!(
                "<View android:id=\"@+id/v{}\" android:layout_width=\"10dp\" android:layout_height=\"10dp\"/>",
                index
            ));
        }
        xml.push_str("</GridLayout>");
        let solution = solve_xml(&xml, 0.0, 0.0);
        let cells: Vec<(usize, usize)> = solution
            .placements
            .iter()
            .map(|placement| (placement.row, placement.column))
            .collect();
        assert_eq!(cells, vec![(0, 0), (0, 1), (0, 2), (1, 0), (1, 1)]);
    }

    #[test]
    fn auto_placement_without_counts_stays_in_one_row() {
        let mut xml = String::from("<GridLayout>");
        for index in 0..5 {
            xml.push_str(&format!(
                "<View android:id=\"@+id/v{}\" android:layout_width=\"10dp\" android:layout_height=\"10dp\"/>",
                index
            ));
        }
        xml.push_str("</GridLayout>");
        let solution = solve_xml(&xml, 0.0, 0.0);
        for (index, placement) in solution.placements.iter().enumerate() {
            assert_eq!(placement.row, 0);
            assert_eq!(placement.column, index);
        }
    }

    #[test]
    fn auto_placement_is_column_major_when_vertical() {
        let mut xml =
            String::from("<GridLayout android:orientation=\"vertical\" android:rowCount=\"2\">");
        for index in 0..5 {
            xml.push_str(&format!(
                "<View android:id=\"@+id/v{}\" android:layout_width=\"10dp\" android:layout_height=\"10dp\"/>",
                index
            ));
        }
        xml.push_str("</GridLayout>");
        let solution = solve_xml(&xml, 0.0, 0.0);
        let cells: Vec<(usize, usize)> = solution
            .placements
            .iter()
            .map(|placement| (placement.row, placement.column))
            .collect();
        assert_eq!(cells, vec![(0, 0), (1, 0), (0, 1), (1, 1), (0, 2)]);
    }

    #[test]
    fn explicit_row_fills_the_first_free_column() {
        let xml = r#"<GridLayout>
            <View android:id="@+id/a" android:layout_width="10dp" android:layout_height="10dp" android:layout_row="0" android:layout_column="0"/>
            <View android:id="@+id/b" android:layout_width="10dp" android:layout_height="10dp" android:layout_row="0"/>
            <View android:id="@+id/c" android:layout_width="10dp" android:layout_height="10dp" android:layout_row="0"/>
        </GridLayout>"#;
        let solution = solve_xml(xml, 0.0, 0.0);
        assert_eq!(solution.placement("b").unwrap().column, 1);
        assert_eq!(solution.placement("c").unwrap().column, 2);
    }

    #[test]
    fn explicit_column_fills_the_first_free_row() {
        let xml = r#"<GridLayout>
            <View android:id="@+id/a" android:layout_width="10dp" android:layout_height="10dp" android:layout_row="0" android:layout_column="0"/>
            <View android:id="@+id/b" android:layout_width="10dp" android:layout_height="10dp" android:layout_column="0"/>
        </GridLayout>"#;
        let solution = solve_xml(xml, 0.0, 0.0);
        assert_eq!(solution.placement("b").unwrap().row, 1);
    }

    #[test]
    fn overlapping_cells_are_reported() {
        let xml = r#"<GridLayout>
            <View android:id="@+id/a" android:layout_width="10dp" android:layout_height="10dp" android:layout_row="0" android:layout_column="0"/>
            <View android:id="@+id/b" android:layout_width="20dp" android:layout_height="20dp" android:layout_row="0" android:layout_column="0"/>
        </GridLayout>"#;
        let solution = solve_xml(xml, 0.0, 0.0);
        assert_eq!(solution.placements.len(), 2);
        assert!(has_issue(&solution.issues, IssueKind::Overlap));
        assert!(close(solution.column_width(0), 20.0));
    }

    #[test]
    fn duplicate_ids_are_reported() {
        let xml = r#"<GridLayout>
            <View android:id="@+id/a" android:layout_width="10dp" android:layout_height="10dp"/>
            <View android:id="@+id/a" android:layout_width="10dp" android:layout_height="10dp"/>
        </GridLayout>"#;
        let solution = solve_xml(xml, 0.0, 0.0);
        assert!(has_issue(&solution.issues, IssueKind::DuplicateId));
    }

    #[test]
    fn empty_tracks_are_compacted_when_order_is_not_preserved() {
        let xml = r#"<GridLayout>
            <View android:id="@+id/a" android:layout_width="10dp" android:layout_height="10dp" android:layout_row="5" android:layout_column="5"/>
        </GridLayout>"#;
        let preserved = solve_xml(xml, 0.0, 0.0);
        assert_eq!(preserved.columns.len(), 6);
        assert_eq!(preserved.rows.len(), 6);
        assert_eq!(preserved.placement("a").unwrap().row, 5);

        let xml = xml.replace(
            "<GridLayout>",
            "<GridLayout android:rowOrderPreserved=\"false\" android:columnOrderPreserved=\"false\">",
        );
        let compacted = solve_xml(&xml, 0.0, 0.0);
        assert_eq!(compacted.columns.len(), 1);
        assert_eq!(compacted.rows.len(), 1);
        let a = compacted.placement("a").unwrap();
        assert_eq!((a.row, a.column), (0, 0));
    }

    #[test]
    fn default_margins_fill_interior_gaps() {
        let xml = r#"<GridLayout android:useDefaultMargins="true">
            <View android:id="@+id/a" android:layout_width="20dp" android:layout_height="10dp" android:layout_row="0" android:layout_column="0"/>
            <View android:id="@+id/b" android:layout_width="20dp" android:layout_height="10dp" android:layout_row="0" android:layout_column="1"/>
        </GridLayout>"#;
        let solution = solve_xml(xml, 0.0, 0.0);
        assert!(close(solution.column_width(0), 28.0));
        assert!(close(solution.column_width(1), 28.0));
        assert!(close(solution.rect("a").unwrap().left, 0.0));
        assert!(close(solution.rect("b").unwrap().left, 36.0));
    }

    #[test]
    fn padding_offsets_the_grid() {
        let xml = r#"<GridLayout android:padding="10dp">
            <View android:id="@+id/a" android:layout_width="20dp" android:layout_height="10dp" android:layout_row="0" android:layout_column="0"/>
        </GridLayout>"#;
        let solution = solve_xml(xml, 0.0, 0.0);
        assert!(close(solution.content.left, 10.0));
        assert!(close(solution.content.top, 10.0));
        let a = solution.rect("a").unwrap();
        assert!(close(a.left, 10.0) && close(a.top, 10.0));

        let xml = r#"<GridLayout android:paddingStart="4dp" android:paddingEnd="6dp">
            <View android:layout_width="20dp" android:layout_height="10dp" />
        </GridLayout>"#;
        let ltr = solve_xml(xml, 0.0, 0.0);
        assert!(close(ltr.content.left, 4.0));
        let rtl = solve_with(
            xml,
            0.0,
            0.0,
            &[],
            &SolveOptions {
                direction: Direction::Rtl,
                ..SolveOptions::default()
            },
        );
        assert!(close(rtl.content.left, 6.0));
    }

    #[test]
    fn align_bounds_ignores_margins_for_tracks() {
        let xml = r#"<GridLayout>
            <View android:id="@+id/a" android:layout_width="50dp" android:layout_height="10dp" android:layout_margin="10dp"/>
        </GridLayout>"#;
        let margins = solve_xml(xml, 0.0, 0.0);
        assert!(close(margins.column_width(0), 70.0));
        assert!(close(margins.rect("a").unwrap().left, 10.0));

        let xml = xml.replace("<GridLayout>", "<GridLayout android:alignmentMode=\"alignBounds\">");
        let bounds = solve_xml(&xml, 0.0, 0.0);
        assert!(close(bounds.column_width(0), 50.0));
        assert!(close(bounds.rect("a").unwrap().left, 10.0));
    }

    #[test]
    fn wrap_content_uses_measurements_by_id() {
        let xml = r#"<GridLayout>
            <View android:id="@+id/a" android:layout_width="wrap_content" android:layout_height="wrap_content"/>
            <View android:id="@+id/b" android:layout_width="wrap_content" android:layout_height="wrap_content"/>
        </GridLayout>"#;
        let solution = solve_with(
            xml,
            0.0,
            0.0,
            &[Measurement::new("a", 60.0, 25.0)],
            &SolveOptions::default(),
        );
        let a = solution.rect("a").unwrap();
        assert!(close(a.width(), 60.0) && close(a.height(), 25.0));
        let b = solution.rect("b").unwrap();
        assert!(close(b.width(), 0.0));
    }

    #[test]
    fn overflow_is_reported() {
        let xml = r#"<GridLayout>
            <View android:id="@+id/a" android:layout_width="100dp" android:layout_height="10dp"/>
        </GridLayout>"#;
        let solution = solve_xml(xml, 50.0, 0.0);
        assert!(has_issue(&solution.issues, IssueKind::Overflow));
        assert!(close(solution.column_width(0), 100.0));
    }

    #[test]
    fn empty_group_solves_to_nothing() {
        let group = one_group("<GridLayout />");
        let solution = solve(&group, 0.0, 0.0, &[], &SolveOptions::default());
        assert!(solution.placements.is_empty());
        assert!(solution.columns.is_empty());
        assert!(solution.rows.is_empty());
        assert!(solution.content.is_empty());
        assert!(solution.issues.is_empty());
    }

    #[test]
    fn hostile_values_are_clamped() {
        let mut group = Group::new("GridLayout");
        group.row_count = TrackCount::Fixed(usize::MAX);
        group.padding = Margins {
            left: f32::INFINITY,
            ..Margins::default()
        };
        let mut child = Child::new("View");
        child.row.span = usize::MAX;
        child.column.span = usize::MAX;
        child.row.index = Some(usize::MAX);
        child.width = Length::Fixed(f32::NAN);
        child.height = Length::Fixed(f32::INFINITY);
        child.margins.left = f32::NEG_INFINITY;
        group.add_child(child);
        let solution = solve(
            &group,
            f32::NAN,
            f32::INFINITY,
            &[],
            &SolveOptions::default(),
        );
        assert_eq!(solution.placements.len(), 1);
        assert!(solution.rows.len() <= MAX_TRACKS);
        assert!(solution.columns.len() <= MAX_TRACKS);
        let placement = &solution.placements[0];
        assert!(placement.rect.left.is_finite());
        assert!(placement.rect.right.is_finite());
        assert!(placement.row_span <= MAX_SPAN);
        assert!(placement.column_span <= MAX_SPAN);
    }

    #[test]
    fn solving_is_deterministic() {
        let group = one_group(SAMPLE);
        let first = solve(&group, 320.0, 240.0, &[], &SolveOptions::default());
        let second = solve(&group, 320.0, 240.0, &[], &SolveOptions::default());
        assert_eq!(first, second);
    }

    // -- Model and serialization ------------------------------------------

    #[test]
    fn editable_model_adds_removes_and_moves_children() {
        let mut group = Group::new("GridLayout");
        assert!(group.add_child(Child::new("View").with_id("a")));
        assert!(group.add_child(Child::new("View").with_id("b")));
        assert_eq!(group.child_count(), 2);
        assert_eq!(group.find_child("b"), Some(1));
        assert!(group.move_child(0, 1));
        assert_eq!(group.children[1].id.as_deref(), Some("a"));
        let removed = group.remove_child(0).unwrap();
        assert_eq!(removed.id.as_deref(), Some("b"));
        assert_eq!(group.child_count(), 1);
        assert!(group.remove_child(9).is_none());
        assert!(!group.move_child(0, 5));
        assert!(group.child(0).is_some());
        assert!(group.child_mut(0).is_some());
    }

    #[test]
    fn xml_round_trips_through_the_parser() {
        let layout = parse(SAMPLE);
        let group = layout.first_group().unwrap();
        let xml = group.to_xml();
        let again = parse(&xml);
        assert!(again.issues.is_empty(), "{:?}", again.issues);
        assert_eq!(again.groups.len(), 1);
        assert_eq!(&again.groups[0], group);
    }
}
