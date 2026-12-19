//! TableLayout rules for the layout editor (catalog RS-121).
//!
//! `TableLayout` arranges its children in rows and columns: a `TableRow` is
//! one row of cells, and every cell shares the column widths of the whole
//! table. Columns can be stretched to fill the available width, shrunk when
//! the table is too wide, or collapsed to zero width. The design surface has
//! to reproduce those rules to draw, validate and edit a layout, so this
//! module is the headless half: it parses the rules out of layout XML, keeps
//! an editable model, and solves the table into concrete rectangles.
//! Everything is `std`-only and free of crate references, so the file
//! compiles and tests on its own as a crate root.
//!
//! # 1. Layout XML subset
//!
//! [`parse`] is a tolerant XML reader. Comments, CDATA sections, declarations,
//! processing instructions, single or double quotes, unquoted attribute
//! values, valueless attributes, self-closing tags and unclosed tags are all
//! accepted. Every element whose local name is `TableLayout` (`TableLayout`,
//! `android.widget.TableLayout`, ...) starts a [`Table`]; its direct element
//! children become [`Row`]s. A `TableRow` child contributes one [`Cell`] per
//! direct element child. Any other child is a *promoted row*: one cell that
//! spans the whole row, exactly how the platform treats a non-`TableRow`
//! child of a `TableLayout`.
//!
//! A nested `TableLayout` is both a cell of its parent row and a table of its
//! own. Malformed input is reported as an [`Issue`], never a panic, and
//! nesting deeper than [`MAX_XML_DEPTH`] is reported and skipped.
//!
//! Attribute names are matched by their local part, so `android:layout_width`,
//! `app:layout_width` and a bare `layout_width` all mean the same thing.
//! `xmlns:*` declarations and `tools:*` design-time attributes are ignored.
//!
//! # 2. Container attributes
//!
//! ```text
//! android:id="@+id/root"                 table id
//! android:stretchColumns="1,2"           comma or space separated indices, * = all
//! android:shrinkColumns="1"             same grammar
//! android:collapseColumns="2"           same grammar
//! android:padding="8dp"                 padding*, also Start/End
//! ```
//!
//! Column indices are zero based. `*` selects every column, including ones
//! added later. Negative or non-numeric entries are reported and ignored.
//!
//! # 3. Row and cell attributes
//!
//! ```text
//! TableRow android:id="@+id/header"       row id
//! android:id="@+id/title"                view id (@+id/, @id/ or bare)
//! android:layout_width="48dp"           match_parent | wrap_content | Ndp
//! android:layout_height="wrap_content"  (same grammar)
//! android:layout_column="1"             fixed column, or auto-placed
//! android:layout_span="2"               columns covered (default 1)
//! android:layout_gravity="center"       alignment inside the cell
//! android:layout_margin="8dp"           margins*, also Start/End
//! android:visibility="gone"             visible | invisible | gone
//! ```
//!
//! Lengths accept `dp`, `dip` and bare numbers only; other units need the
//! display density, which another module owns, and are reported as invalid
//! instead of being silently reinterpreted.
//!
//! # 4. Cell placement
//!
//! Cells are walked in document order. An explicit `layout_column` pins a
//! cell; otherwise it takes the next free cursor position of its row. The
//! cursor advances by the cell's span. The table has as many columns as the
//! furthest cell edge needs (at least one), capped at [`MAX_COLUMNS`]. Cells
//! with `visibility="gone"` take no part at all; `invisible` cells keep their
//! space.
//!
//! # 5. Column sizing
//!
//! 1. Every single-column cell widens its column to its measured width plus
//!    its horizontal margins.
//! 2. A cell spanning several columns widens them equally when their sum is
//!    still too small.
//! 3. Collapsed columns are then forced to zero width, and their cells are
//!    placed with zero width.
//! 4. With an explicitly sized container, stretchable columns share the
//!    leftover width; shrinkable columns give width back when the table is
//!    too wide. Without shrinkable columns the overflow is reported and the
//!    content keeps its width.
//!
//! Row heights are the tallest cell (plus vertical margins) of the row. The
//! table stacks rows top to bottom.
//!
//! # 6. Placement
//!
//! A cell is aligned inside its column span after margins: `left`/`right`/
//! `top`/`bottom` are physical, `start`/`end` follow [`Direction`], and `fill`
//! stretches the cell. `match_parent` fills the cell on that axis and
//! `wrap_content` uses the [`Measurement`] supplied by the renderer (zero when
//! absent). Fixed lengths are clamped to the cell.
//!
//! # 7. Limits
//!
//! XML input is untrusted, so all sizes are clamped: a table keeps at most
//! [`MAX_ROWS`] rows with [`MAX_CELLS_PER_ROW`] cells each, spans never exceed
//! [`MAX_SPAN`], and issues stop after [`MAX_ISSUES`]. Arithmetic is
//! saturating by construction: non-finite values become zero.

use std::collections::{BTreeSet, HashSet};

/// Most issues kept per document or solution; further issues are dropped.
pub const MAX_ISSUES: usize = 200;

/// Deepest XML nesting kept; deeper elements are reported and skipped.
pub const MAX_XML_DEPTH: usize = 128;

/// Largest column count the solver will build.
pub const MAX_COLUMNS: usize = 512;

/// Largest column span a cell may request.
pub const MAX_SPAN: usize = 64;

/// Most rows kept per table.
pub const MAX_ROWS: usize = 4096;

/// Most cells kept per row.
pub const MAX_CELLS_PER_ROW: usize = 4096;

/// Most tables kept from one document.
pub const MAX_TABLES: usize = 256;

// ---------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------

/// Fold a non-finite float to zero so arithmetic stays saturating.
fn finite(value: f32) -> f32 {
    if value.is_finite() {
        value
    } else {
        0.0
    }
}

/// Format a float without a trailing `.0` or trailing zeros.
fn trim_number(value: f32) -> String {
    if !value.is_finite() {
        return "0".to_string();
    }
    let mut text = format!("{}", value);
    if text.contains('.') {
        while text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
    }
    if text == "-0" {
        text = "0".to_string();
    }
    text
}

/// Escape a value for a double-quoted XML attribute.
fn escape_attribute(value: &str) -> String {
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

/// Local part of an XML name: the last segment after a namespace prefix or a
/// package dot. `android:layout_width` -> `layout_width`,
/// `android.widget.TableLayout` -> `TableLayout`.
fn local_name(name: &str) -> &str {
    match name.rfind(|character| character == ':' || character == '.') {
        Some(index) => &name[index + 1..],
        None => name,
    }
}

/// Decode the five predefined XML entities and numeric character references.
///
/// Unknown entities are left untouched, so `&nbsp;` survives as written.
pub fn decode_entities(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let decoded = after.find(';').and_then(|end| {
            let body = &after[..end];
            let character = match body {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ => {
                    if let Some(hex) = body
                        .strip_prefix("#x")
                        .or_else(|| body.strip_prefix("#X"))
                    {
                        u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
                    } else if let Some(decimal) = body.strip_prefix('#') {
                        decimal.parse::<u32>().ok().and_then(char::from_u32)
                    } else {
                        None
                    }
                }
            };
            character.map(|character| (character, end))
        });
        match decoded {
            Some((character, end)) => {
                out.push(character);
                rest = &after[end + 1..];
            }
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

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

/// `android:visibility` of a row or cell.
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

    /// Whether the element is `gone` (takes no space).
    pub fn is_gone(self) -> bool {
        self == Visibility::Gone
    }

    /// Whether the element occupies space in the table.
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
// Lengths, margins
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

impl Default for Length {
    fn default() -> Self {
        Length::WrapContent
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

/// Vertical alignment of a cell inside its row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VerticalAlignment {
    /// Align to the top edge.
    Top,
    /// Centre vertically.
    Center,
    /// Align to the bottom edge.
    Bottom,
    /// Stretch to the row height.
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
    /// Both centre flags.
    pub const CENTER: Gravity = Gravity(Self::CENTER_HORIZONTAL.0 | Self::CENTER_VERTICAL.0);
    /// Both fill flags.
    pub const FILL: Gravity = Gravity(Self::FILL_HORIZONTAL.0 | Self::FILL_VERTICAL.0);

    /// Parse a `|`-separated gravity value, returning unknown tokens.
    pub fn parse(value: &str) -> (Gravity, Vec<String>) {
        let mut gravity = Gravity::default();
        let mut unknown = Vec::new();
        for token in value
            .split('|')
            .map(str::trim)
            .filter(|token| !token.is_empty())
        {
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

    /// Horizontal alignment, with `start`/`end` resolved by direction.
    pub fn horizontal(self, direction: Direction) -> HorizontalAlignment {
        if self.contains(Gravity::FILL_HORIZONTAL) {
            return HorizontalAlignment::Fill;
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
        // An explicit edge wins over `center`, exactly like the platform's
        // `Gravity` bit masks, where `LEFT` includes the centre bit.
        if left && right {
            HorizontalAlignment::Fill
        } else if left {
            HorizontalAlignment::Left
        } else if right {
            HorizontalAlignment::Right
        } else if self.contains(Gravity::CENTER_HORIZONTAL) {
            HorizontalAlignment::Center
        } else {
            HorizontalAlignment::Left
        }
    }

    /// Vertical alignment.
    pub fn vertical(self) -> VerticalAlignment {
        if self.contains(Gravity::FILL_VERTICAL) {
            return VerticalAlignment::Fill;
        }
        // `BOTTOM` and `TOP` include the centre bit in the platform's masks,
        // so they are checked first.
        if self.contains(Gravity::BOTTOM) {
            VerticalAlignment::Bottom
        } else if self.contains(Gravity::TOP) {
            VerticalAlignment::Top
        } else if self.contains(Gravity::CENTER_VERTICAL) {
            VerticalAlignment::Center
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
        ] {
            if self.contains(flag) {
                tokens.push(name);
            }
        }
        tokens.join("|")
    }
}

// ---------------------------------------------------------------------------
// Geometry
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
    /// A rectangle from its edges, with non-finite values folded to zero.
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

    /// Whether the rectangle fully contains another one.
    pub fn contains(&self, other: Rect) -> bool {
        other.left >= self.left
            && other.top >= self.top
            && other.right <= self.right
            && other.bottom <= self.bottom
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
    /// A gravity token is unknown.
    InvalidGravity,
    /// A margin or padding value is invalid.
    InvalidMargin,
    /// A column list entry is not `*` or a non-negative index.
    InvalidColumnList,
    /// `layout_column` is not a non-negative number.
    InvalidColumn,
    /// `layout_span` is not a positive number, or was clamped.
    InvalidSpan,
    /// `android:visibility` is unknown.
    InvalidVisibility,
    /// A boolean-like attribute is malformed.
    InvalidBoolean,
    /// A closing tag has no open element.
    UnexpectedCloseTag,
    /// An element was never closed.
    UnclosedTag,
    /// Nesting is deeper than [`MAX_XML_DEPTH`].
    TooDeep,
    /// A table has more than [`MAX_ROWS`] rows.
    TooManyRows,
    /// A row has more than [`MAX_CELLS_PER_ROW`] cells.
    TooManyCells,
    /// A document has more than [`MAX_TABLES`] tables.
    TooManyTables,
    /// Two cells share one id.
    DuplicateId,
    /// A column index is beyond [`MAX_COLUMNS`] and was clamped.
    ColumnOutOfRange,
    /// Two cells of one row occupy the same column.
    Overlap,
    /// The table is larger than the requested container.
    Overflow,
}

impl IssueKind {
    /// Short human-readable label.
    pub fn label(self) -> &'static str {
        match self {
            IssueKind::InvalidDimension => "invalid dimension",
            IssueKind::InvalidGravity => "invalid gravity",
            IssueKind::InvalidMargin => "invalid margin",
            IssueKind::InvalidColumnList => "invalid column list",
            IssueKind::InvalidColumn => "invalid column",
            IssueKind::InvalidSpan => "invalid span",
            IssueKind::InvalidVisibility => "invalid visibility",
            IssueKind::InvalidBoolean => "invalid boolean",
            IssueKind::UnexpectedCloseTag => "unexpected closing tag",
            IssueKind::UnclosedTag => "unclosed tag",
            IssueKind::TooDeep => "too deep",
            IssueKind::TooManyRows => "too many rows",
            IssueKind::TooManyCells => "too many cells",
            IssueKind::TooManyTables => "too many tables",
            IssueKind::DuplicateId => "duplicate id",
            IssueKind::ColumnOutOfRange => "column out of range",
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
// Column selections
// ---------------------------------------------------------------------------

/// A set of column indices, or `*` for every column.
///
/// Used for `android:stretchColumns`, `android:shrinkColumns` and
/// `android:collapseColumns`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Columns {
    all: bool,
    indices: BTreeSet<usize>,
}

impl Columns {
    /// The empty selection.
    pub fn none() -> Columns {
        Columns::default()
    }

    /// Every column, including ones added later.
    pub fn all() -> Columns {
        Columns {
            all: true,
            indices: BTreeSet::new(),
        }
    }

    /// Parse a comma or space separated list of indices and `*`.
    ///
    /// Returns the selection plus every token that was not understood.
    pub fn parse(value: &str) -> (Columns, Vec<String>) {
        let mut columns = Columns::none();
        let mut unknown = Vec::new();
        for token in value
            .split(|character: char| character == ',' || character.is_whitespace())
            .map(str::trim)
            .filter(|token| !token.is_empty())
        {
            if token == "*" {
                columns.all = true;
                continue;
            }
            match token.parse::<usize>() {
                Ok(index) => {
                    columns.indices.insert(index);
                }
                Err(_) => unknown.push(token.to_string()),
            }
        }
        (columns, unknown)
    }

    /// Whether no column is selected.
    pub fn is_empty(&self) -> bool {
        !self.all && self.indices.is_empty()
    }

    /// Whether `column` is selected, given how many columns the table has.
    pub fn contains(&self, column: usize, column_count: usize) -> bool {
        self.all && column < column_count || self.indices.contains(&column)
    }

    /// Selected explicit indices, in ascending order.
    pub fn indices(&self) -> impl Iterator<Item = usize> + '_ {
        self.indices.iter().copied()
    }

    /// Number of explicitly selected indices (not counting `*`).
    pub fn len(&self) -> usize {
        self.indices.len()
    }

    /// The attribute value, `None` when nothing is selected.
    pub fn xml(&self) -> Option<String> {
        if self.all {
            return Some("*".to_string());
        }
        if self.indices.is_empty() {
            return None;
        }
        Some(
            self.indices
                .iter()
                .map(|index| index.to_string())
                .collect::<Vec<_>>()
                .join(","),
        )
    }

    /// Add one index.
    pub fn insert(&mut self, column: usize) {
        self.indices.insert(column);
    }

    /// Remove one index, returning whether it was present.
    pub fn remove(&mut self, column: usize) -> bool {
        self.indices.remove(&column)
    }
}

// ---------------------------------------------------------------------------
// Cells, rows and tables
// ---------------------------------------------------------------------------

/// One cell of a `TableRow`.
#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    /// Element name as written, e.g. `TextView`.
    pub tag: String,
    /// Normalised `android:id`, without the `@+id/` prefix.
    pub id: Option<String>,
    /// `android:layout_width`.
    pub width: Length,
    /// `android:layout_height`.
    pub height: Length,
    /// `android:layout_column`, `None` for auto placement.
    pub column: Option<usize>,
    /// Columns covered: `Some(n)` from `layout_span`, `None` means the rest
    /// of the row (a promoted non-`TableRow` child).
    pub span: Option<usize>,
    /// `android:layout_gravity`.
    pub gravity: Gravity,
    /// `android:layout_margin*`.
    pub margins: Margins,
    /// `android:visibility`.
    pub visibility: Visibility,
}

impl Cell {
    /// An empty cell for `tag` (`wrap_content` on both axes, one column).
    pub fn new(tag: impl Into<String>) -> Cell {
        Cell {
            tag: tag.into(),
            id: None,
            width: Length::WrapContent,
            height: Length::WrapContent,
            column: None,
            span: Some(1),
            gravity: Gravity::default(),
            margins: Margins::default(),
            visibility: Visibility::Visible,
        }
    }

    /// Set the id and return the cell.
    pub fn with_id(mut self, id: impl Into<String>) -> Cell {
        self.id = Some(id.into());
        self
    }

    /// Set both lengths and return the cell.
    pub fn with_size(mut self, width: Length, height: Length) -> Cell {
        self.width = width;
        self.height = height;
        self
    }

    /// Pin the column and return the cell.
    pub fn with_column(mut self, column: usize) -> Cell {
        self.column = Some(column.min(MAX_COLUMNS - 1));
        self
    }

    /// Set the span (clamped to `1..=MAX_SPAN`) and return the cell.
    pub fn with_span(mut self, span: usize) -> Cell {
        self.span = Some(span.clamp(1, MAX_SPAN));
        self
    }

    /// Let the cell span the rest of its row and return the cell.
    pub fn spanning_rest(mut self) -> Cell {
        self.span = None;
        self
    }

    /// Set the gravity and return the cell.
    pub fn with_gravity(mut self, gravity: Gravity) -> Cell {
        self.gravity = gravity;
        self
    }

    /// Set the margins and return the cell.
    pub fn with_margins(mut self, margins: Margins) -> Cell {
        self.margins = margins;
        self
    }

    /// Set the visibility and return the cell.
    pub fn with_visibility(mut self, visibility: Visibility) -> Cell {
        self.visibility = visibility;
        self
    }

    /// The span a cell occupies once the table width is known.
    pub fn span_columns(&self, column_count: usize) -> usize {
        match self.span {
            Some(span) => span,
            None => column_count.saturating_sub(self.column.unwrap_or(0)).max(1),
        }
    }

    /// Serialize the cell's attributes (without the tag).
    pub fn xml_attributes(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if let Some(id) = &self.id {
            parts.push(format!("android:id=\"@+id/{}\"", escape_attribute(id)));
        }
        parts.push(format!("android:layout_width=\"{}\"", self.width.xml()));
        parts.push(format!("android:layout_height=\"{}\"", self.height.xml()));
        if let Some(column) = self.column {
            parts.push(format!("android:layout_column=\"{}\"", column));
        }
        if let Some(span) = self.span {
            if span != 1 {
                parts.push(format!("android:layout_span=\"{}\"", span));
            }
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

/// One row of a table: a `TableRow` or a promoted single cell.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// Element name as written, e.g. `TableRow`.
    pub tag: String,
    /// `android:id` of the row itself.
    pub id: Option<String>,
    /// Cells in document order.
    pub cells: Vec<Cell>,
    /// Whether the row came from a non-`TableRow` child (its one cell spans
    /// the whole row).
    pub promoted: bool,
}

impl Row {
    /// An empty row for `tag`.
    pub fn new(tag: impl Into<String>) -> Row {
        Row {
            tag: tag.into(),
            id: None,
            cells: Vec::new(),
            promoted: false,
        }
    }

    /// A promoted row holding one full-width cell.
    pub fn promoted(cell: Cell) -> Row {
        Row {
            tag: cell.tag.clone(),
            id: None,
            cells: vec![Cell {
                span: None,
                ..cell
            }],
            promoted: true,
        }
    }

    /// Number of cells.
    pub fn cell_count(&self) -> usize {
        self.cells.len()
    }

    /// A cell by position.
    pub fn cell(&self, index: usize) -> Option<&Cell> {
        self.cells.get(index)
    }

    /// A mutable cell by position.
    pub fn cell_mut(&mut self, index: usize) -> Option<&mut Cell> {
        self.cells.get_mut(index)
    }

    /// Position of the first cell with `id`.
    pub fn find_cell(&self, id: &str) -> Option<usize> {
        self.cells
            .iter()
            .position(|cell| cell.id.as_deref() == Some(id))
    }

    /// Append a cell (up to [`MAX_CELLS_PER_ROW`]).
    pub fn add_cell(&mut self, cell: Cell) -> bool {
        if self.cells.len() >= MAX_CELLS_PER_ROW {
            return false;
        }
        self.cells.push(cell);
        true
    }

    /// Remove a cell by position.
    pub fn remove_cell(&mut self, index: usize) -> Option<Cell> {
        if index < self.cells.len() {
            Some(self.cells.remove(index))
        } else {
            None
        }
    }

    /// Serialize the row, including its cells, as XML.
    pub fn to_xml(&self) -> String {
        let mut out = String::new();
        out.push('<');
        out.push_str(&self.tag);
        if let Some(id) = &self.id {
            out.push_str(&format!(" android:id=\"@+id/{}\"", escape_attribute(id)));
        }
        if self.cells.is_empty() {
            out.push_str(" />");
            return out;
        }
        out.push_str(">\n");
        for cell in &self.cells {
            out.push_str("    <");
            out.push_str(&cell.tag);
            let attributes = cell.xml_attributes();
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

/// One `TableLayout` element and its rows.
#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    /// Element name as written, e.g. `TableLayout`.
    pub tag: String,
    /// `android:id` of the table itself.
    pub id: Option<String>,
    /// `android:stretchColumns`.
    pub stretch: Columns,
    /// `android:shrinkColumns`.
    pub shrink: Columns,
    /// `android:collapseColumns`.
    pub collapse: Columns,
    /// `android:padding*`.
    pub padding: Margins,
    /// Rows in document order.
    pub rows: Vec<Row>,
}

impl Table {
    /// An empty table for `tag` with Android's defaults.
    pub fn new(tag: impl Into<String>) -> Table {
        Table {
            tag: tag.into(),
            id: None,
            stretch: Columns::none(),
            shrink: Columns::none(),
            collapse: Columns::none(),
            padding: Margins::default(),
            rows: Vec::new(),
        }
    }

    /// Number of rows.
    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    /// A row by position.
    pub fn row(&self, index: usize) -> Option<&Row> {
        self.rows.get(index)
    }

    /// A mutable row by position.
    pub fn row_mut(&mut self, index: usize) -> Option<&mut Row> {
        self.rows.get_mut(index)
    }

    /// Position of the first row with `id`.
    pub fn find_row(&self, id: &str) -> Option<usize> {
        self.rows.iter().position(|row| row.id.as_deref() == Some(id))
    }

    /// Append a row (up to [`MAX_ROWS`]).
    pub fn add_row(&mut self, row: Row) -> bool {
        if self.rows.len() >= MAX_ROWS {
            return false;
        }
        self.rows.push(row);
        true
    }

    /// Remove a row by position.
    pub fn remove_row(&mut self, index: usize) -> Option<Row> {
        if index < self.rows.len() {
            Some(self.rows.remove(index))
        } else {
            None
        }
    }

    /// Move a row to another position, returning whether it moved.
    pub fn move_row(&mut self, from: usize, to: usize) -> bool {
        if from >= self.rows.len() || to >= self.rows.len() || from == to {
            return false;
        }
        let row = self.rows.remove(from);
        self.rows.insert(to, row);
        true
    }

    /// Every cell of every row, in document order.
    pub fn cells(&self) -> impl Iterator<Item = (usize, usize, &Cell)> + '_ {
        self.rows
            .iter()
            .enumerate()
            .flat_map(|(row_index, row)| {
                row.cells
                    .iter()
                    .enumerate()
                    .map(move |(cell_index, cell)| (row_index, cell_index, cell))
            })
    }

    /// Serialize the table and its rows as XML.
    pub fn to_xml(&self) -> String {
        let mut attrs: Vec<String> = Vec::new();
        if let Some(id) = &self.id {
            attrs.push(format!("android:id=\"@+id/{}\"", escape_attribute(id)));
        }
        if let Some(value) = self.stretch.xml() {
            attrs.push(format!("android:stretchColumns=\"{}\"", value));
        }
        if let Some(value) = self.shrink.xml() {
            attrs.push(format!("android:shrinkColumns=\"{}\"", value));
        }
        if let Some(value) = self.collapse.xml() {
            attrs.push(format!("android:collapseColumns=\"{}\"", value));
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
        for row in &self.rows {
            let xml = row.to_xml();
            for line in xml.lines() {
                out.push_str("    ");
                out.push_str(line);
                out.push('\n');
            }
        }
        out.push_str("</");
        out.push_str(&self.tag);
        out.push('>');
        out
    }
}

/// Every table found in one document.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    /// Tables in document order.
    pub tables: Vec<Table>,
    /// Structural problems found while parsing.
    pub issues: Vec<Issue>,
}

impl Layout {
    /// Number of tables.
    pub fn len(&self) -> usize {
        self.tables.len()
    }

    /// Whether no table was found.
    pub fn is_empty(&self) -> bool {
        self.tables.is_empty()
    }

    /// A table by position.
    pub fn table(&self, index: usize) -> Option<&Table> {
        self.tables.get(index)
    }

    /// A mutable table by position.
    pub fn table_mut(&mut self, index: usize) -> Option<&mut Table> {
        self.tables.get_mut(index)
    }

    /// The first table.
    pub fn first_table(&self) -> Option<&Table> {
        self.tables.first()
    }

    /// The first table with `id`.
    pub fn find_table(&self, id: &str) -> Option<&Table> {
        self.tables
            .iter()
            .find(|table| table.id.as_deref() == Some(id))
    }
}

/// Push margin or padding attributes, one per side when they differ.
fn push_inset_attributes(parts: &mut Vec<String>, prefix: &str, insets: &Margins) {
    let sides = [
        (insets.left, "Left"),
        (insets.top, "Top"),
        (insets.right, "Right"),
        (insets.bottom, "Bottom"),
    ];
    let uniform = insets.left == insets.top
        && insets.top == insets.right
        && insets.right == insets.bottom
        && insets.start.is_none()
        && insets.end.is_none();
    if uniform && insets.left != 0.0 {
        parts.push(format!("{}=\"{}dp\"", prefix, trim_number(insets.left)));
    } else {
        for (value, suffix) in sides {
            if value != 0.0 {
                parts.push(format!(
                    "{}{}=\"{}dp\"",
                    prefix,
                    suffix,
                    trim_number(value)
                ));
            }
        }
    }
    if let Some(start) = insets.start {
        parts.push(format!("{}Start=\"{}dp\"", prefix, trim_number(start)));
    }
    if let Some(end) = insets.end {
        parts.push(format!("{}End=\"{}dp\"", prefix, trim_number(end)));
    }
}

// ---------------------------------------------------------------------------
// XML reader
// ---------------------------------------------------------------------------

/// One parsed XML element.
#[derive(Clone, Debug, PartialEq)]
struct XmlNode {
    tag: String,
    attrs: Vec<(String, String)>,
    children: Vec<XmlNode>,
}

impl XmlNode {
    /// Value of the first non-`tools:` attribute whose local name is `name`.
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(key, _)| local_name(key) == name && !key.starts_with("tools:"))
            .map(|(_, value)| value.as_str())
    }
}

/// Whether `chars[at..]` starts with `needle`.
fn starts_with(chars: &[char], at: usize, needle: &str) -> bool {
    let mut index = at;
    for expected in needle.chars() {
        if index >= chars.len() || chars[index] != expected {
            return false;
        }
        index += 1;
    }
    true
}

/// Byte-free search for `needle` in a char slice, returning its start index.
fn find_seq(chars: &[char], from: usize, needle: &str) -> Option<usize> {
    let needle: Vec<char> = needle.chars().collect();
    if needle.is_empty() || from >= chars.len() {
        return None;
    }
    let mut index = from;
    while index + needle.len() <= chars.len() {
        if chars[index..index + needle.len()] == needle[..] {
            return Some(index);
        }
        index += 1;
    }
    None
}

/// Index of the next `target` at or after `from`.
fn find_char(chars: &[char], from: usize, target: char) -> Option<usize> {
    (from..chars.len()).find(|index| chars[*index] == target)
}

/// Attach a finished element to its parent, or to the document roots.
fn attach(stack: &mut [XmlNode], roots: &mut Vec<XmlNode>, node: XmlNode) {
    match stack.last_mut() {
        Some(parent) => parent.children.push(node),
        None => roots.push(node),
    }
}

/// Close the innermost open element named `name`.
fn close_element(stack: &mut Vec<XmlNode>, roots: &mut Vec<XmlNode>, name: &str, issues: &mut Vec<Issue>) {
    let wanted = local_name(name);
    let position = stack
        .iter()
        .rposition(|node| local_name(&node.tag) == wanted);
    match position {
        Some(index) => {
            while stack.len() > index + 1 {
                let unclosed = stack.pop().expect("stack is non-empty");
                push_issue(
                    issues,
                    Issue::new(
                        IssueKind::UnclosedTag,
                        Some(unclosed.tag.clone()),
                        format!("<{}> was never closed", unclosed.tag),
                    ),
                );
                attach(stack, roots, unclosed);
            }
            let closed = stack.pop().expect("stack is non-empty");
            attach(stack, roots, closed);
        }
        None => push_issue(
            issues,
            Issue::new(
                IssueKind::UnexpectedCloseTag,
                Some(name.to_string()),
                format!("</{}> has no matching opening tag", name),
            ),
        ),
    }
}

/// Read one XML document into element trees, tolerating malformed markup.
fn parse_xml(xml: &str) -> (Vec<XmlNode>, Vec<Issue>) {
    let chars: Vec<char> = xml.chars().collect();
    let len = chars.len();
    let mut index = 0usize;
    let mut roots: Vec<XmlNode> = Vec::new();
    let mut stack: Vec<XmlNode> = Vec::new();
    let mut issues: Vec<Issue> = Vec::new();
    // Elements currently being skipped because the depth cap was hit.
    let mut skip = 0usize;

    while index < len {
        if chars[index] != '<' {
            index += 1;
            continue;
        }
        if starts_with(&chars, index, "<!--") {
            index = find_seq(&chars, index + 4, "-->")
                .map(|position| position + 3)
                .unwrap_or(len);
            continue;
        }
        if starts_with(&chars, index, "<![CDATA[") {
            index = find_seq(&chars, index + 9, "]]>")
                .map(|position| position + 3)
                .unwrap_or(len);
            continue;
        }
        if starts_with(&chars, index, "<?") {
            index = find_char(&chars, index + 2, '>')
                .map(|position| position + 1)
                .unwrap_or(len);
            continue;
        }
        if starts_with(&chars, index, "<!") {
            index = find_char(&chars, index + 2, '>')
                .map(|position| position + 1)
                .unwrap_or(len);
            continue;
        }
        if starts_with(&chars, index, "</") {
            let start = index + 2;
            let end = find_char(&chars, start, '>').unwrap_or(len);
            let name: String = chars[start..end].iter().collect();
            index = (end + 1).min(len);
            if skip > 0 {
                skip -= 1;
                continue;
            }
            close_element(&mut stack, &mut roots, name.trim(), &mut issues);
            continue;
        }

        // Start tag.
        let mut cursor = index + 1;
        let name_start = cursor;
        while cursor < len
            && !chars[cursor].is_whitespace()
            && chars[cursor] != '>'
            && chars[cursor] != '/'
        {
            cursor += 1;
        }
        let tag: String = chars[name_start..cursor].iter().collect();
        if tag.is_empty() {
            index += 1;
            continue;
        }
        let mut attrs: Vec<(String, String)> = Vec::new();
        let mut self_closing = false;
        loop {
            while cursor < len && chars[cursor].is_whitespace() {
                cursor += 1;
            }
            if cursor >= len {
                break;
            }
            if chars[cursor] == '>' {
                cursor += 1;
                break;
            }
            if chars[cursor] == '/' {
                if cursor + 1 < len && chars[cursor + 1] == '>' {
                    self_closing = true;
                    cursor += 2;
                } else {
                    cursor += 1;
                }
                break;
            }
            let attr_start = cursor;
            while cursor < len
                && !chars[cursor].is_whitespace()
                && chars[cursor] != '='
                && chars[cursor] != '>'
                && chars[cursor] != '/'
            {
                cursor += 1;
            }
            let attr_name: String = chars[attr_start..cursor].iter().collect();
            if attr_name.is_empty() {
                cursor += 1;
                continue;
            }
            while cursor < len && chars[cursor].is_whitespace() {
                cursor += 1;
            }
            let mut value = String::new();
            if cursor < len && chars[cursor] == '=' {
                cursor += 1;
                while cursor < len && chars[cursor].is_whitespace() {
                    cursor += 1;
                }
                if cursor < len && (chars[cursor] == '"' || chars[cursor] == '\'') {
                    let quote = chars[cursor];
                    cursor += 1;
                    let value_start = cursor;
                    while cursor < len && chars[cursor] != quote {
                        cursor += 1;
                    }
                    value = chars[value_start..cursor].iter().collect();
                    if cursor < len {
                        cursor += 1;
                    }
                } else {
                    let value_start = cursor;
                    while cursor < len
                        && !chars[cursor].is_whitespace()
                        && chars[cursor] != '>'
                    {
                        cursor += 1;
                    }
                    value = chars[value_start..cursor].iter().collect();
                }
            }
            attrs.push((attr_name, decode_entities(&value)));
        }
        index = cursor;

        if skip > 0 {
            if !self_closing {
                skip += 1;
            }
            continue;
        }
        if stack.len() >= MAX_XML_DEPTH {
            push_issue(
                &mut issues,
                Issue::new(
                    IssueKind::TooDeep,
                    Some(tag.clone()),
                    format!(
                        "<{}> is nested deeper than {} elements",
                        tag, MAX_XML_DEPTH
                    ),
                ),
            );
            if !self_closing {
                skip = 1;
            }
            continue;
        }
        let node = XmlNode {
            tag,
            attrs,
            children: Vec::new(),
        };
        if self_closing {
            attach(&mut stack, &mut roots, node);
        } else {
            stack.push(node);
        }
    }

    while let Some(unclosed) = stack.pop() {
        push_issue(
            &mut issues,
            Issue::new(
                IssueKind::UnclosedTag,
                Some(unclosed.tag.clone()),
                format!("<{}> was never closed", unclosed.tag),
            ),
        );
        attach(&mut stack, &mut roots, unclosed);
    }

    (roots, issues)
}

// ---------------------------------------------------------------------------
// Layout parsing
// ---------------------------------------------------------------------------

/// Normalise a view id: strip `@+id/` or `@id/`, keep the rest.
fn normalize_id(value: &str) -> String {
    let value = value.trim();
    value
        .strip_prefix("@+id/")
        .or_else(|| value.strip_prefix("@id/"))
        .unwrap_or(value)
        .to_string()
}

/// Build one cell from an XML element, reporting malformed values.
fn build_cell(node: &XmlNode, issues: &mut Vec<Issue>) -> Cell {
    let mut cell = Cell::new(node.tag.clone());
    if let Some(id) = node.attr("id") {
        if !id.trim().is_empty() {
            cell.id = Some(normalize_id(id));
        }
    }
    if let Some(value) = node.attr("layout_width") {
        match Length::parse(value) {
            Some(length) => cell.width = length,
            None => push_issue(
                issues,
                Issue::new(
                    IssueKind::InvalidDimension,
                    cell.id.clone(),
                    format!("layout_width {:?} is not a length", value),
                ),
            ),
        }
    }
    if let Some(value) = node.attr("layout_height") {
        match Length::parse(value) {
            Some(length) => cell.height = length,
            None => push_issue(
                issues,
                Issue::new(
                    IssueKind::InvalidDimension,
                    cell.id.clone(),
                    format!("layout_height {:?} is not a length", value),
                ),
            ),
        }
    }
    if let Some(value) = node.attr("layout_column") {
        match value.trim().parse::<usize>() {
            Ok(column) => {
                if column >= MAX_COLUMNS {
                    push_issue(
                        issues,
                        Issue::new(
                            IssueKind::ColumnOutOfRange,
                            cell.id.clone(),
                            format!("column {} clamped to {}", column, MAX_COLUMNS - 1),
                        ),
                    );
                }
                cell.column = Some(column.min(MAX_COLUMNS - 1));
            }
            Err(_) => push_issue(
                issues,
                Issue::new(
                    IssueKind::InvalidColumn,
                    cell.id.clone(),
                    format!("layout_column {:?} is not an index", value),
                ),
            ),
        }
    }
    if let Some(value) = node.attr("layout_span") {
        match value.trim().parse::<usize>() {
            Ok(0) | Err(_) => push_issue(
                issues,
                Issue::new(
                    IssueKind::InvalidSpan,
                    cell.id.clone(),
                    format!("layout_span {:?} is not a positive number", value),
                ),
            ),
            Ok(span) => {
                if span > MAX_SPAN {
                    push_issue(
                        issues,
                        Issue::new(
                            IssueKind::InvalidSpan,
                            cell.id.clone(),
                            format!("span {} clamped to {}", span, MAX_SPAN),
                        ),
                    );
                }
                cell.span = Some(span.clamp(1, MAX_SPAN));
            }
        }
    }
    if let Some(value) = node.attr("layout_gravity") {
        let (gravity, unknown) = Gravity::parse(value);
        cell.gravity = gravity;
        for token in unknown {
            push_issue(
                issues,
                Issue::new(
                    IssueKind::InvalidGravity,
                    cell.id.clone(),
                    format!("unknown gravity token {:?}", token),
                ),
            );
        }
    }
    for (key, value) in &node.attrs {
        if key.starts_with("tools:") {
            continue;
        }
        if let Some(suffix) = local_name(key).strip_prefix("layout_margin") {
            if let Err(error) = cell.margins.set(suffix, value) {
                push_issue(
                    issues,
                    Issue::new(
                        IssueKind::InvalidMargin,
                        cell.id.clone(),
                        format!("layout_margin{}: {}", suffix, error),
                    ),
                );
            }
        }
    }
    if let Some(value) = node.attr("visibility") {
        match Visibility::parse(value) {
            Some(visibility) => cell.visibility = visibility,
            None => push_issue(
                issues,
                Issue::new(
                    IssueKind::InvalidVisibility,
                    cell.id.clone(),
                    format!("visibility {:?} is not visible/invisible/gone", value),
                ),
            ),
        }
    }
    cell
}

/// Read a column selection attribute into `target`.
fn read_columns(
    node: &XmlNode,
    name: &str,
    target: &mut Columns,
    issues: &mut Vec<Issue>,
    element: &Option<String>,
) {
    if let Some(value) = node.attr(name) {
        let (columns, unknown) = Columns::parse(value);
        *target = columns;
        for token in unknown {
            push_issue(
                issues,
                Issue::new(
                    IssueKind::InvalidColumnList,
                    element.clone(),
                    format!("{} entry {:?} is not an index", name, token),
                ),
            );
        }
    }
}

/// Build one table from a `TableLayout` element.
fn build_table(node: &XmlNode, issues: &mut Vec<Issue>) -> Table {
    let mut table = Table::new(node.tag.clone());
    if let Some(id) = node.attr("id") {
        if !id.trim().is_empty() {
            table.id = Some(normalize_id(id));
        }
    }
    read_columns(node, "stretchColumns", &mut table.stretch, issues, &table.id);
    read_columns(node, "shrinkColumns", &mut table.shrink, issues, &table.id);
    read_columns(node, "collapseColumns", &mut table.collapse, issues, &table.id);
    for (key, value) in &node.attrs {
        if key.starts_with("tools:") {
            continue;
        }
        if let Some(suffix) = local_name(key).strip_prefix("padding") {
            if let Err(error) = table.padding.set(suffix, value) {
                push_issue(
                    issues,
                    Issue::new(
                        IssueKind::InvalidMargin,
                        table.id.clone(),
                        format!("padding{}: {}", suffix, error),
                    ),
                );
            }
        }
    }
    for child in &node.children {
        if table.rows.len() >= MAX_ROWS {
            push_issue(
                issues,
                Issue::new(
                    IssueKind::TooManyRows,
                    table.id.clone(),
                    format!("more than {} rows dropped", MAX_ROWS),
                ),
            );
            break;
        }
        if local_name(&child.tag) == "TableRow" {
            let mut row = Row::new(child.tag.clone());
            if let Some(id) = child.attr("id") {
                if !id.trim().is_empty() {
                    row.id = Some(normalize_id(id));
                }
            }
            for cell_node in &child.children {
                if row.cells.len() >= MAX_CELLS_PER_ROW {
                    push_issue(
                        issues,
                        Issue::new(
                            IssueKind::TooManyCells,
                            row.id.clone(),
                            format!("more than {} cells dropped", MAX_CELLS_PER_ROW),
                        ),
                    );
                    break;
                }
                row.cells.push(build_cell(cell_node, issues));
            }
            table.rows.push(row);
        } else {
            table.rows.push(Row::promoted(build_cell(child, issues)));
        }
    }
    table
}

/// Parse a document into every `TableLayout` it contains.
///
/// The XML reader is tolerant; see the module documentation for the accepted
/// subset. Problems are collected in [`Layout::issues`].
pub fn parse(xml: &str) -> Layout {
    let (roots, mut issues) = parse_xml(xml);
    let mut tables: Vec<Table> = Vec::new();
    let mut pending: Vec<&XmlNode> = roots.iter().rev().collect();
    while let Some(node) = pending.pop() {
        if local_name(&node.tag) == "TableLayout" {
            if tables.len() >= MAX_TABLES {
                push_issue(
                    &mut issues,
                    Issue::new(
                        IssueKind::TooManyTables,
                        Some(node.tag.clone()),
                        format!("more than {} tables dropped", MAX_TABLES),
                    ),
                );
            } else {
                tables.push(build_table(node, &mut issues));
            }
        }
        for child in node.children.iter().rev() {
            pending.push(child);
        }
    }
    Layout { tables, issues }
}

// ---------------------------------------------------------------------------
// Solving
// ---------------------------------------------------------------------------

/// Measured size of one cell, supplied by the renderer's text/bitmap pass.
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
}

impl Default for SolveOptions {
    fn default() -> Self {
        SolveOptions {
            direction: Direction::Ltr,
        }
    }
}

/// One solved cell.
#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    /// Row index in [`Table::rows`].
    pub row: usize,
    /// Cell index in [`Row::cells`].
    pub cell: usize,
    /// View id, when the element declared one.
    pub id: Option<String>,
    /// Solved first column.
    pub column: usize,
    /// Columns covered.
    pub span: usize,
    /// Solved rectangle in dp, container coordinates.
    pub rect: Rect,
    /// Visibility carried over from the cell.
    pub visibility: Visibility,
}

/// Result of solving one table.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Solution {
    /// One placement per cell that is not `gone`, in document order.
    pub placements: Vec<Placement>,
    /// Sizing and placement problems.
    pub issues: Vec<Issue>,
    /// Solved column widths in dp.
    pub columns: Vec<f32>,
    /// Solved row heights in dp.
    pub rows: Vec<f32>,
    /// Box occupied by the rows: padding offset plus the solved tracks.
    pub content: Rect,
    /// Full table box: the requested container size, or the content when it
    /// wraps.
    pub bounds: Rect,
}

impl Solution {
    /// Number of solved columns.
    pub fn column_count(&self) -> usize {
        self.columns.len()
    }

    /// Number of solved rows.
    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    /// The placement of a view id (the first cell with that id).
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

/// One cell's solved column track while solving.
#[derive(Clone, Copy, Debug)]
struct CellTrack {
    row: usize,
    cell: usize,
    column: usize,
    span: usize,
}

/// Assign every non-gone cell to column tracks and return the column count.
fn resolve_tracks(table: &Table, issues: &mut Vec<Issue>) -> (Vec<CellTrack>, usize) {
    let mut tracks: Vec<CellTrack> = Vec::new();
    let mut max_columns = 0usize;

    // Pass 1: explicit and auto columns. "Rest" cells reserve a single slot
    // for the cursor but do not widen the table on their own.
    for (row_index, row) in table.rows.iter().enumerate() {
        let mut cursor = 0usize;
        for (cell_index, cell) in row.cells.iter().enumerate() {
            if cell.visibility.is_gone() {
                continue;
            }
            let column = cell.column.unwrap_or(cursor).min(MAX_COLUMNS - 1);
            let span = cell.span.unwrap_or(1).clamp(1, MAX_SPAN);
            if column + span > MAX_COLUMNS {
                push_issue(
                    issues,
                    Issue::new(
                        IssueKind::ColumnOutOfRange,
                        cell.id.clone(),
                        format!(
                            "cell at column {} spans past the {} column limit",
                            column, MAX_COLUMNS
                        ),
                    ),
                );
            }
            cursor = column.saturating_add(span).min(MAX_COLUMNS);
            max_columns = max_columns.max(column.saturating_add(span).min(MAX_COLUMNS));
            tracks.push(CellTrack {
                row: row_index,
                cell: cell_index,
                column,
                span,
            });
        }
    }
    max_columns = if tracks.is_empty() {
        0
    } else {
        max_columns.clamp(1, MAX_COLUMNS)
    };

    // Pass 2: a "Rest" span covers everything from its column to the last.
    for track in &mut tracks {
        let cell = &table.rows[track.row].cells[track.cell];
        if cell.span.is_none() {
            track.span = max_columns.saturating_sub(track.column).max(1);
        }
        if track.column + track.span > max_columns {
            track.span = max_columns.saturating_sub(track.column).max(1);
        }
    }
    (tracks, max_columns)
}

/// Width a cell asks its column for: the measured width, or its fixed length
/// when that is larger (a fixed width is measured as an exact spec).
fn wanted_width(cell: &Cell, measured: f32) -> f32 {
    match cell.width {
        Length::Fixed(value) => measured.max(finite(value).max(0.0)),
        _ => measured,
    }
}

/// Measured `(width, height)` of a cell, zero when absent.
fn measure_cell(measurements: &[Measurement], id: &Option<String>) -> (f32, f32) {
    id.as_deref()
        .and_then(|id| measurements.iter().find(|measurement| measurement.id == id))
        .map(|measurement| {
            (
                finite(measurement.width).max(0.0),
                finite(measurement.height).max(0.0),
            )
        })
        .unwrap_or((0.0, 0.0))
}

/// Solve one table inside a container box.
///
/// A `width` or `height` of zero (or less) means wrap content; a positive
/// value is the available container size. Measurements are matched by view id.
/// The returned [`Solution`] never panics on malformed or hostile input.
pub fn solve(
    table: &Table,
    width: f32,
    height: f32,
    measurements: &[Measurement],
    options: &SolveOptions,
) -> Solution {
    let direction = options.direction;
    let available_width = finite(width).max(0.0);
    let available_height = finite(height).max(0.0);
    let (pad_left, pad_top, pad_right, pad_bottom) = table.padding.physical(direction);

    let mut issues: Vec<Issue> = Vec::new();

    // Duplicate ids are legal XML but break id-based selection.
    let mut seen_ids: HashSet<&str> = HashSet::new();
    for (_, _, cell) in table.cells() {
        if let Some(id) = cell.id.as_deref() {
            if !seen_ids.insert(id) {
                push_issue(
                    &mut issues,
                    Issue::new(
                        IssueKind::DuplicateId,
                        Some(id.to_string()),
                        format!("another cell already uses the id {:?}", id),
                    ),
                );
            }
        }
    }

    let (tracks, column_count) = resolve_tracks(table, &mut issues);

    // 1. Column sizing ------------------------------------------------------
    let mut columns = vec![0.0f32; column_count];
    for track in &tracks {
        if track.span != 1 {
            continue;
        }
        if table.collapse.contains(track.column, column_count) {
            continue;
        }
        let cell = &table.rows[track.row].cells[track.cell];
        let (measured, _) = measure_cell(measurements, &cell.id);
        let (left, _, right, _) = cell.margins.physical(direction);
        let needed = wanted_width(cell, measured) + left + right;
        columns[track.column] = columns[track.column].max(needed);
    }
    for track in &tracks {
        if track.span <= 1 {
            continue;
        }
        let cell = &table.rows[track.row].cells[track.cell];
        let (measured, _) = measure_cell(measurements, &cell.id);
        let (left, _, right, _) = cell.margins.physical(direction);
        let needed = wanted_width(cell, measured) + left + right;
        let end = (track.column + track.span).min(column_count);
        let free: Vec<usize> = (track.column..end)
            .filter(|column| !table.collapse.contains(*column, column_count))
            .collect();
        if free.is_empty() {
            continue;
        }
        let have: f32 = free.iter().map(|column| columns[*column]).sum();
        if needed > have {
            let share = (needed - have) / free.len() as f32;
            for column in free {
                columns[column] += share;
            }
        }
    }
    for column in 0..column_count {
        if table.collapse.contains(column, column_count) {
            columns[column] = 0.0;
        }
    }

    // 2. Stretch and shrink -------------------------------------------------
    let content_available = if available_width > 0.0 {
        (available_width - pad_left - pad_right).max(0.0)
    } else {
        0.0
    };
    let mut total: f32 = columns.iter().sum();
    if content_available > 0.0 && total < content_available {
        let targets: Vec<usize> = (0..column_count)
            .filter(|column| {
                table.stretch.contains(*column, column_count)
                    && !table.collapse.contains(*column, column_count)
            })
            .collect();
        if !targets.is_empty() {
            let share = (content_available - total) / targets.len() as f32;
            for column in targets {
                columns[column] += share;
            }
        }
    } else if content_available > 0.0 && total > content_available {
        let mut open: Vec<usize> = (0..column_count)
            .filter(|column| {
                table.shrink.contains(*column, column_count)
                    && !table.collapse.contains(*column, column_count)
                    && columns[*column] > 0.0
            })
            .collect();
        let mut excess = total - content_available;
        while excess > 0.001 && !open.is_empty() {
            let share = excess / open.len() as f32;
            let mut reduced = 0.0f32;
            let mut next: Vec<usize> = Vec::new();
            for column in &open {
                let take = share.min(columns[*column]);
                columns[*column] -= take;
                reduced += take;
                if columns[*column] > 0.001 {
                    next.push(*column);
                }
            }
            if reduced <= 0.0 {
                break;
            }
            excess -= reduced;
            open = next;
        }
        total = columns.iter().sum();
        if total > content_available + 0.001 {
            push_issue(
                &mut issues,
                Issue::new(
                    IssueKind::Overflow,
                    table.id.clone(),
                    format!(
                        "table is {}dp wide inside {}dp of available space",
                        trim_number(total),
                        trim_number(content_available)
                    ),
                ),
            );
        }
    }

    // 3. Row heights --------------------------------------------------------
    let mut rows = vec![0.0f32; table.rows.len()];
    for (row_index, row) in table.rows.iter().enumerate() {
        let mut tallest = 0.0f32;
        for cell in &row.cells {
            if cell.visibility.is_gone() {
                continue;
            }
            let (_, measured) = measure_cell(measurements, &cell.id);
            let desired = match cell.height {
                Length::Fixed(value) => finite(value).max(0.0),
                _ => measured,
            };
            let (_, top, _, bottom) = cell.margins.physical(direction);
            tallest = tallest.max(desired + top + bottom);
        }
        rows[row_index] = tallest;
    }

    // 3b. Overlapping cells -------------------------------------------------
    for row in &table.rows {
        let mut occupied: Vec<usize> = Vec::new();
        let mut cursor = 0usize;
        for cell in &row.cells {
            if cell.visibility.is_gone() {
                continue;
            }
            let column = cell.column.unwrap_or(cursor);
            let span = cell.span_columns(column_count).clamp(1, MAX_SPAN);
            if occupied
                .iter()
                .any(|taken| *taken >= column && *taken < column + span)
            {
                push_issue(
                    &mut issues,
                    Issue::new(
                        IssueKind::Overlap,
                        cell.id.clone(),
                        format!(
                            "<{}> overlaps another cell at column {}",
                            cell.tag, column
                        ),
                    ),
                );
            }
            occupied.extend(column..column + span);
            cursor = column + span;
        }
    }

    // 4. Table bounds -------------------------------------------------------
    let content_width: f32 = columns.iter().sum();
    let content_height: f32 = rows.iter().sum();
    let desired_width = content_width + pad_left + pad_right;
    let desired_height = content_height + pad_top + pad_bottom;
    if available_height > 0.0 && desired_height > available_height + 0.001 {
        push_issue(
            &mut issues,
            Issue::new(
                IssueKind::Overflow,
                table.id.clone(),
                format!(
                    "table is {}dp tall inside {}dp of available space",
                    trim_number(desired_height),
                    trim_number(available_height)
                ),
            ),
        );
    }
    let bounds = Rect::new(
        0.0,
        0.0,
        if available_width > 0.0 {
            available_width
        } else {
            desired_width
        },
        if available_height > 0.0 {
            available_height
        } else {
            desired_height
        },
    );
    let content = Rect::new(
        pad_left,
        pad_top,
        pad_left + content_width,
        pad_top + content_height,
    );

    // 5. Placement ----------------------------------------------------------
    let mut placements: Vec<Placement> = Vec::new();
    let mut row_top = pad_top;
    for (row_index, row) in table.rows.iter().enumerate() {
        let row_height = rows[row_index];
        for track in tracks.iter().filter(|track| track.row == row_index) {
            let cell = &row.cells[track.cell];
            let (left_margin, top_margin, right_margin, bottom_margin) =
                cell.margins.physical(direction);
            let column_left: f32 = columns[..track.column].iter().sum::<f32>() + pad_left;
            let end = (track.column + track.span).min(column_count);
            let span_width: f32 = columns[track.column..end].iter().sum();
            let box_left = column_left + left_margin;
            let box_right = (column_left + span_width - right_margin).max(box_left);
            let box_top = row_top + top_margin;
            let box_bottom = (row_top + row_height - bottom_margin).max(box_top);
            let box_width = box_right - box_left;
            let box_height = box_bottom - box_top;

            let (measured_width, measured_height) = measure_cell(measurements, &cell.id);
            let collapsed = table.collapse.contains(track.column, column_count);
            // A stretchable column measures its cells with an exact width, so
            // `wrap_content` fills the stretched column.
            let stretched = table.stretch.contains(track.column, column_count);
            let mut cell_width = if collapsed && track.span == 1 {
                0.0
            } else {
                match cell.width {
                    Length::MatchParent => box_width,
                    Length::WrapContent if stretched => box_width,
                    Length::WrapContent => measured_width.min(box_width),
                    Length::Fixed(value) => finite(value).max(0.0).min(box_width),
                }
            };
            let mut cell_height = match cell.height {
                Length::MatchParent => box_height,
                Length::WrapContent => measured_height.min(box_height),
                Length::Fixed(value) => finite(value).max(0.0).min(box_height),
            };
            let horizontal = cell.gravity.horizontal(direction);
            let vertical = cell.gravity.vertical();
            if horizontal == HorizontalAlignment::Fill && cell.width == Length::WrapContent {
                cell_width = box_width;
            }
            if vertical == VerticalAlignment::Fill && cell.height == Length::WrapContent {
                cell_height = box_height;
            }

            let left = match horizontal {
                HorizontalAlignment::Left | HorizontalAlignment::Fill => box_left,
                HorizontalAlignment::Center => box_left + (box_width - cell_width) / 2.0,
                HorizontalAlignment::Right => box_right - cell_width,
            };
            let top = match vertical {
                VerticalAlignment::Top | VerticalAlignment::Fill => box_top,
                VerticalAlignment::Center => box_top + (box_height - cell_height) / 2.0,
                VerticalAlignment::Bottom => box_bottom - cell_height,
            };
            placements.push(Placement {
                row: row_index,
                cell: track.cell,
                id: cell.id.clone(),
                column: track.column,
                span: track.span,
                rect: Rect::new(left, top, left + cell_width, top + cell_height),
                visibility: cell.visibility,
            });
        }
        row_top += row_height;
    }

    Solution {
        placements,
        issues,
        columns,
        rows,
        content,
        bounds,
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn table_of(xml: &str) -> Table {
        let layout = parse(xml);
        assert!(!layout.tables.is_empty(), "no table parsed from {:?}", xml);
        layout.tables[0].clone()
    }

    fn measurement(id: &str, width: f32, height: f32) -> Measurement {
        Measurement::new(id, width, height)
    }

    // ---- Parsing --------------------------------------------------------

    #[test]
    fn parses_table_rows_and_cells() {
        let xml = r#"
            <TableLayout>
                <TableRow>
                    <TextView android:text="Name" />
                    <EditText android:id="@+id/name" />
                </TableRow>
                <TableRow>
                    <TextView android:text="Age" />
                    <EditText android:id="@+id/age" />
                </TableRow>
            </TableLayout>"#;
        let layout = parse(xml);
        assert_eq!(layout.tables.len(), 1);
        let table = &layout.tables[0];
        assert_eq!(table.row_count(), 2);
        assert_eq!(table.rows[0].cells.len(), 2);
        assert_eq!(table.rows[1].cells[1].id.as_deref(), Some("age"));
    }

    #[test]
    fn parses_namespaced_container_and_ignores_tools() {
        let xml = r#"
            <android.widget.TableLayout
                xmlns:android="http://schemas.android.com/apk/res/android"
                xmlns:tools="http://schemas.android.com/tools"
                android:id="@+id/root"
                tools:context=".MainActivity">
                <TableRow>
                    <TextView android:id="@+id/label" tools:text="preview" />
                </TableRow>
            </android.widget.TableLayout>"#;
        let layout = parse(xml);
        let table = &layout.tables[0];
        assert_eq!(table.id.as_deref(), Some("root"));
        assert_eq!(table.rows[0].cells[0].id.as_deref(), Some("label"));
        // tools:text must not be read as android:text by the cell model; the
        // cell has no text field, so the important part is that it parsed.
        assert_eq!(table.rows[0].cells[0].tag, "TextView");
    }

    #[test]
    fn parses_column_selections() {
        let table = table_of(
            r#"<TableLayout android:stretchColumns="1, 2"
                            android:shrinkColumns="0"
                            android:collapseColumns="3" />"#,
        );
        assert!(table.stretch.contains(1, 4));
        assert!(table.stretch.contains(2, 4));
        assert!(!table.stretch.contains(0, 4));
        assert!(table.shrink.contains(0, 4));
        assert!(table.collapse.contains(3, 4));
        assert_eq!(table.stretch.xml().as_deref(), Some("1,2"));
    }

    #[test]
    fn star_selects_every_column() {
        let table = table_of(r#"<TableLayout android:stretchColumns="*" />"#);
        assert!(table.stretch.contains(0, 10));
        assert!(table.stretch.contains(9, 10));
        assert!(!table.stretch.contains(10, 10));
        assert_eq!(table.stretch.xml().as_deref(), Some("*"));
    }

    #[test]
    fn invalid_column_entries_are_reported() {
        let layout = parse(r#"<TableLayout android:stretchColumns="1,x,-2" />"#);
        assert!(layout.tables[0].stretch.contains(1, 4));
        assert!(layout
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::InvalidColumnList));
    }

    #[test]
    fn parses_cell_attributes() {
        let table = table_of(
            r#"<TableLayout>
                 <TableRow>
                   <Button android:id="@+id/ok"
                           android:layout_width="120dp"
                           android:layout_height="match_parent"
                           android:layout_column="2"
                           android:layout_span="3"
                           android:layout_gravity="center|bottom"
                           android:layout_margin="4dp"
                           android:layout_marginStart="12dp"
                           android:visibility="gone" />
                 </TableRow>
               </TableLayout>"#,
        );
        let cell = &table.rows[0].cells[0];
        assert_eq!(cell.id.as_deref(), Some("ok"));
        assert_eq!(cell.width, Length::Fixed(120.0));
        assert_eq!(cell.height, Length::MatchParent);
        assert_eq!(cell.column, Some(2));
        assert_eq!(cell.span, Some(3));
        assert_eq!(cell.gravity.horizontal(Direction::Ltr), HorizontalAlignment::Center);
        assert_eq!(cell.gravity.vertical(), VerticalAlignment::Bottom);
        assert_eq!(cell.margins.left, 4.0);
        assert_eq!(cell.margins.start, Some(12.0));
        assert_eq!(cell.visibility, Visibility::Gone);
    }

    #[test]
    fn parses_padding() {
        let table = table_of(
            r#"<TableLayout android:padding="8dp" android:paddingTop="2dp"
                            android:paddingEnd="6dp" />"#,
        );
        assert_eq!(table.padding.left, 8.0);
        assert_eq!(table.padding.top, 2.0);
        assert_eq!(table.padding.bottom, 8.0);
        assert_eq!(table.padding.end, Some(6.0));
    }

    #[test]
    fn non_table_row_child_is_a_full_width_row() {
        let table = table_of(
            r#"<TableLayout>
                 <TextView android:id="@+id/banner" />
                 <TableRow><Button /><Button /></TableRow>
               </TableLayout>"#,
        );
        assert_eq!(table.row_count(), 2);
        assert!(table.rows[0].promoted);
        assert_eq!(table.rows[0].cells.len(), 1);
        assert_eq!(table.rows[0].cells[0].span, None);
        assert!(!table.rows[1].promoted);
    }

    #[test]
    fn nested_table_is_a_cell_and_a_table() {
        let xml = r#"
            <TableLayout>
                <TableRow>
                    <TableLayout>
                        <TableRow><TextView /></TableRow>
                    </TableLayout>
                </TableRow>
            </TableLayout>"#;
        let layout = parse(xml);
        assert_eq!(layout.tables.len(), 2);
        assert_eq!(layout.tables[0].rows[0].cells[0].tag, "TableLayout");
        assert_eq!(layout.tables[1].rows[0].cells[0].tag, "TextView");
    }

    #[test]
    fn malformed_xml_never_panics() {
        for xml in [
            "",
            "<",
            "<<<>>>",
            "<TableLayout><TableRow><TextView></TableLayout>",
            "<TableLayout><TableRow></TableLayout></TableRow>",
            "</TableLayout>",
            "<TableLayout",
            "<TableLayout><TableRow><TextView android:id=@+id/x /></TableRow></TableLayout>",
            "<TableLayout><!-- unterminated",
            "<TableLayout><![CDATA[ unterminated",
            "<TableLayout><TableRow><TextView a='b' c=d e /></TableRow></TableLayout>",
        ] {
            let layout = parse(xml);
            // No panic is the assertion; a table may or may not be recovered.
            let _ = layout.len();
        }
    }

    #[test]
    fn deep_nesting_is_capped() {
        let xml = format!(
            "<TableLayout><TableRow><TextView />{}{}</TableRow></TableLayout>",
            "<FrameLayout>".repeat(MAX_XML_DEPTH + 10),
            "</FrameLayout>".repeat(MAX_XML_DEPTH + 10)
        );
        let layout = parse(&xml);
        assert!(layout
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::TooDeep));
        assert_eq!(layout.tables.len(), 1);
        // The shallow cell is kept; only the wrappers beyond the cap are
        // skipped, so the first wrapper is recovered as an unclosed element.
        let row = &layout.tables[0].rows[0];
        assert_eq!(row.cells[0].tag, "TextView");
        assert!(row.cells.len() <= 2);
    }

    #[test]
    fn duplicate_ids_are_reported_when_solved() {
        let table = table_of(
            r#"<TableLayout>
                 <TableRow><TextView android:id="@+id/x" /><Button android:id="@+id/x" /></TableRow>
               </TableLayout>"#,
        );
        let solution = solve(&table, 300.0, 200.0, &[], &SolveOptions::default());
        assert!(solution
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::DuplicateId));
    }

    #[test]
    fn entities_are_decoded() {
        let table = table_of(
            r#"<TableLayout android:id="@+id/a&amp;b">
                 <TableRow><TextView android:id="@+id/c&quot;d" /></TableRow>
               </TableLayout>"#,
        );
        assert_eq!(table.id.as_deref(), Some("a&b"));
        assert_eq!(table.rows[0].cells[0].id.as_deref(), Some("c\"d"));
    }

    #[test]
    fn parse_of_unrelated_xml_is_empty() {
        let layout = parse("<LinearLayout><TextView /></LinearLayout>");
        assert!(layout.is_empty());
    }

    // ---- Column selection ----------------------------------------------

    #[test]
    fn columns_parse_and_serialize() {
        let (columns, unknown) = Columns::parse("2,0 2");
        assert!(unknown.is_empty());
        assert_eq!(columns.xml().as_deref(), Some("0,2"));
        assert!(columns.contains(0, 3));
        assert!(!columns.contains(1, 3));
        assert_eq!(columns.len(), 2);

        let (star, _) = Columns::parse("*");
        assert!(star.contains(400, 500));
        assert_eq!(star.xml().as_deref(), Some("*"));

        let (empty, _) = Columns::parse("");
        assert!(empty.is_empty());
        assert_eq!(empty.xml(), None);
    }

    // ---- Solving --------------------------------------------------------

    #[test]
    fn column_widths_come_from_measurements() {
        let table = table_of(
            r#"<TableLayout>
                 <TableRow><TextView android:id="@+id/a" /><TextView android:id="@+id/b" /></TableRow>
               </TableLayout>"#,
        );
        let measurements = [measurement("a", 40.0, 20.0), measurement("b", 90.0, 20.0)];
        let solution = solve(&table, 200.0, 100.0, &measurements, &SolveOptions::default());
        assert_eq!(solution.columns, vec![40.0, 90.0]);
        assert_eq!(solution.content_width(), 130.0);
        assert_eq!(solution.rect("b").unwrap().left, 40.0);
    }

    #[test]
    fn stretch_columns_fill_leftover_width() {
        let table = table_of(
            r#"<TableLayout android:stretchColumns="1">
                 <TableRow><TextView android:id="@+id/a" /><TextView android:id="@+id/b" /></TableRow>
               </TableLayout>"#,
        );
        let measurements = [measurement("a", 40.0, 20.0), measurement("b", 40.0, 20.0)];
        let solution = solve(&table, 200.0, 100.0, &measurements, &SolveOptions::default());
        assert_eq!(solution.columns[0], 40.0);
        assert_eq!(solution.columns[1], 160.0);
        assert_eq!(solution.rect("b").unwrap().width(), 160.0);
    }

    #[test]
    fn stretch_all_columns_splits_leftover() {
        let table = table_of(
            r#"<TableLayout android:stretchColumns="*">
                 <TableRow><TextView /><TextView /></TableRow>
               </TableLayout>"#,
        );
        let solution = solve(&table, 100.0, 50.0, &[], &SolveOptions::default());
        assert_eq!(solution.columns, vec![50.0, 50.0]);
    }

    #[test]
    fn shrink_columns_reduce_width() {
        let table = table_of(
            r#"<TableLayout android:shrinkColumns="0,1">
                 <TableRow><TextView android:id="@+id/a" /><TextView android:id="@+id/b" /></TableRow>
               </TableLayout>"#,
        );
        let measurements = [measurement("a", 100.0, 10.0), measurement("b", 100.0, 10.0)];
        let solution = solve(&table, 120.0, 50.0, &measurements, &SolveOptions::default());
        assert!((solution.content_width() - 120.0).abs() < 0.01);
        assert_eq!(solution.columns[0], 60.0);
        assert_eq!(solution.columns[1], 60.0);
    }

    #[test]
    fn overflow_is_reported_without_shrinkable_columns() {
        let table = table_of(
            r#"<TableLayout>
                 <TableRow><TextView android:id="@+id/a" /></TableRow>
               </TableLayout>"#,
        );
        let measurements = [measurement("a", 300.0, 10.0)];
        let solution = solve(&table, 100.0, 50.0, &measurements, &SolveOptions::default());
        assert_eq!(solution.columns[0], 300.0);
        assert!(solution
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::Overflow));
    }

    #[test]
    fn collapsed_column_has_zero_width() {
        let table = table_of(
            r#"<TableLayout android:collapseColumns="1">
                 <TableRow>
                   <TextView android:id="@+id/a" />
                   <TextView android:id="@+id/b" />
                   <TextView android:id="@+id/c" />
                 </TableRow>
               </TableLayout>"#,
        );
        let measurements = [
            measurement("a", 20.0, 10.0),
            measurement("b", 50.0, 10.0),
            measurement("c", 30.0, 10.0),
        ];
        let solution = solve(&table, 0.0, 0.0, &measurements, &SolveOptions::default());
        assert_eq!(solution.columns[1], 0.0);
        assert_eq!(solution.rect("b").unwrap().width(), 0.0);
        assert_eq!(solution.rect("c").unwrap().left, 20.0);
    }

    #[test]
    fn spanning_cell_widens_columns() {
        let table = table_of(
            r#"<TableLayout>
                 <TableRow><TextView android:id="@+id/a" android:layout_span="2" /></TableRow>
               </TableLayout>"#,
        );
        let measurements = [measurement("a", 100.0, 10.0)];
        let solution = solve(&table, 0.0, 0.0, &measurements, &SolveOptions::default());
        assert_eq!(solution.columns, vec![50.0, 50.0]);
        assert_eq!(solution.rect("a").unwrap().width(), 100.0);
    }

    #[test]
    fn row_heights_follow_tallest_cell() {
        let table = table_of(
            r#"<TableLayout>
                 <TableRow>
                   <TextView android:id="@+id/a" />
                   <TextView android:id="@+id/b" />
                 </TableRow>
               </TableLayout>"#,
        );
        let measurements = [measurement("a", 10.0, 20.0), measurement("b", 10.0, 45.0)];
        let solution = solve(&table, 0.0, 0.0, &measurements, &SolveOptions::default());
        assert_eq!(solution.rows, vec![45.0]);
        assert_eq!(solution.rect("a").unwrap().height(), 20.0);
    }

    #[test]
    fn gravity_centers_cell() {
        let table = table_of(
            r#"<TableLayout>
                 <TableRow>
                   <TextView android:id="@+id/a" android:layout_gravity="center"
                             android:layout_width="20dp" />
                 </TableRow>
               </TableLayout>"#,
        );
        let measurements = [measurement("a", 20.0, 10.0)];
        let solution = solve(&table, 0.0, 0.0, &measurements, &SolveOptions::default());
        // Column is as wide as the measured cell, so centring keeps it at 0.
        assert_eq!(solution.rect("a").unwrap().left, 0.0);

        let table = table_of(
            r#"<TableLayout android:stretchColumns="*">
                 <TableRow>
                   <TextView android:id="@+id/a" android:layout_gravity="center"
                             android:layout_width="20dp" />
                 </TableRow>
               </TableLayout>"#,
        );
        let solution = solve(&table, 100.0, 50.0, &measurements, &SolveOptions::default());
        assert_eq!(solution.rect("a").unwrap().left, 40.0);
    }

    #[test]
    fn rtl_swaps_start_and_end_margins() {
        let table = table_of(
            r#"<TableLayout>
                 <TableRow>
                   <TextView android:id="@+id/a" android:layout_marginStart="10dp"
                             android:layout_marginEnd="6dp" />
                 </TableRow>
               </TableLayout>"#,
        );
        let measurements = [measurement("a", 30.0, 10.0)];
        let ltr = solve(&table, 0.0, 0.0, &measurements, &SolveOptions::default());
        assert_eq!(ltr.rect("a").unwrap().left, 10.0);
        let rtl = solve(
            &table,
            0.0,
            0.0,
            &measurements,
            &SolveOptions {
                direction: Direction::Rtl,
            },
        );
        assert_eq!(rtl.rect("a").unwrap().left, 6.0);
    }

    #[test]
    fn match_parent_fills_cell() {
        let table = table_of(
            r#"<TableLayout android:stretchColumns="*">
                 <TableRow>
                   <TextView android:id="@+id/a" android:layout_width="match_parent"
                             android:layout_height="match_parent" />
                 </TableRow>
               </TableLayout>"#,
        );
        let measurements = [measurement("a", 10.0, 10.0)];
        let solution = solve(&table, 80.0, 60.0, &measurements, &SolveOptions::default());
        let rect = solution.rect("a").unwrap();
        assert_eq!(rect.width(), 80.0);
        assert_eq!(rect.height(), 10.0);
    }

    #[test]
    fn fixed_length_widens_column() {
        let table = table_of(
            r#"<TableLayout>
                 <TableRow><TextView android:id="@+id/a" android:layout_width="500dp" /></TableRow>
               </TableLayout>"#,
        );
        let measurements = [measurement("a", 40.0, 10.0)];
        let solution = solve(&table, 0.0, 0.0, &measurements, &SolveOptions::default());
        // A fixed width is measured as an exact spec, so the column follows it.
        assert_eq!(solution.columns[0], 500.0);
        assert_eq!(solution.rect("a").unwrap().width(), 500.0);
    }

    #[test]
    fn wrap_content_uses_measurement() {
        let table = table_of(
            r#"<TableLayout>
                 <TableRow><TextView android:id="@+id/a" /></TableRow>
               </TableLayout>"#,
        );
        let solution = solve(
            &table,
            0.0,
            0.0,
            &[measurement("a", 33.0, 12.0)],
            &SolveOptions::default(),
        );
        assert_eq!(solution.rect("a").unwrap().width(), 33.0);
        assert_eq!(solution.rect("a").unwrap().height(), 12.0);
    }

    #[test]
    fn gone_cells_are_skipped_and_invisible_kept() {
        let table = table_of(
            r#"<TableLayout>
                 <TableRow>
                   <TextView android:id="@+id/a" android:visibility="gone" />
                   <TextView android:id="@+id/b" android:visibility="invisible" />
                 </TableRow>
               </TableLayout>"#,
        );
        let measurements = [measurement("a", 70.0, 10.0), measurement("b", 30.0, 10.0)];
        let solution = solve(&table, 0.0, 0.0, &measurements, &SolveOptions::default());
        assert_eq!(solution.columns, vec![30.0]);
        assert!(solution.placement("a").is_none());
        assert_eq!(solution.rect("b").unwrap().left, 0.0);
        assert_eq!(
            solution.placement("b").unwrap().visibility,
            Visibility::Invisible
        );
    }

    #[test]
    fn explicit_column_places_cell() {
        let table = table_of(
            r#"<TableLayout>
                 <TableRow>
                   <TextView android:id="@+id/a" android:layout_column="2" />
                 </TableRow>
               </TableLayout>"#,
        );
        let solution = solve(
            &table,
            0.0,
            0.0,
            &[measurement("a", 10.0, 10.0)],
            &SolveOptions::default(),
        );
        assert_eq!(solution.columns.len(), 3);
        assert_eq!(solution.rect("a").unwrap().left, 0.0);
        assert_eq!(solution.placement("a").unwrap().column, 2);
    }

    #[test]
    fn auto_placement_advances_by_span() {
        let table = table_of(
            r#"<TableLayout>
                 <TableRow>
                   <TextView android:id="@+id/a" android:layout_span="2" />
                   <TextView android:id="@+id/b" />
                 </TableRow>
               </TableLayout>"#,
        );
        let measurements = [measurement("a", 20.0, 10.0), measurement("b", 10.0, 10.0)];
        let solution = solve(&table, 0.0, 0.0, &measurements, &SolveOptions::default());
        assert_eq!(solution.placement("b").unwrap().column, 2);
        assert_eq!(solution.rect("b").unwrap().left, 20.0);
    }

    #[test]
    fn promoted_row_spans_whole_table() {
        let table = table_of(
            r#"<TableLayout>
                 <TableRow><TextView /><TextView /><TextView /></TableRow>
                 <TextView android:id="@+id/banner" />
               </TableLayout>"#,
        );
        let solution = solve(
            &table,
            120.0,
            0.0,
            &[measurement("banner", 10.0, 10.0)],
            &SolveOptions::default(),
        );
        assert_eq!(solution.placement("banner").unwrap().span, 3);
        assert_eq!(solution.rect("banner").unwrap().width(), 10.0);
    }

    #[test]
    fn padding_offsets_content() {
        let table = table_of(
            r#"<TableLayout android:padding="10dp">
                 <TableRow><TextView android:id="@+id/a" /></TableRow>
               </TableLayout>"#,
        );
        let solution = solve(
            &table,
            0.0,
            0.0,
            &[measurement("a", 20.0, 5.0)],
            &SolveOptions::default(),
        );
        assert_eq!(solution.content.left, 10.0);
        assert_eq!(solution.content.top, 10.0);
        assert_eq!(solution.rect("a").unwrap().left, 10.0);
        assert_eq!(solution.rect("a").unwrap().top, 10.0);
        assert_eq!(solution.bounds.width(), 40.0);
        assert_eq!(solution.bounds.height(), 25.0);
    }

    #[test]
    fn empty_table_solves_to_padding_box() {
        let table = Table::new("TableLayout");
        let solution = solve(&table, 100.0, 50.0, &[], &SolveOptions::default());
        assert_eq!(solution.columns.len(), 0);
        assert_eq!(solution.rows.len(), 0);
        assert!(solution.placements.is_empty());
        assert_eq!(solution.bounds.width(), 100.0);
        assert_eq!(solution.bounds.height(), 50.0);
    }

    #[test]
    fn overlapping_cells_are_reported() {
        let table = table_of(
            r#"<TableLayout>
                 <TableRow>
                   <TextView android:id="@+id/a" android:layout_column="1" />
                   <TextView android:id="@+id/b" android:layout_column="1" />
                 </TableRow>
               </TableLayout>"#,
        );
        let solution = solve(&table, 0.0, 0.0, &[], &SolveOptions::default());
        assert!(solution
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::Overlap));
    }

    #[test]
    fn hostile_numbers_do_not_panic() {
        let mut table = Table::new("TableLayout");
        let mut row = Row::new("TableRow");
        row.add_cell(Cell::new("TextView").with_id("a").with_size(
            Length::Fixed(f32::NAN),
            Length::Fixed(f32::INFINITY),
        ));
        row.add_cell(
            Cell::new("TextView")
                .with_id("b")
                .with_margins(Margins::uniform(-50.0)),
        );
        table.add_row(row);
        let measurements = [measurement("a", f32::NAN, -3.0), measurement("b", f32::MAX, 1e30)];
        let solution = solve(
            &table,
            f32::NAN,
            f32::INFINITY,
            &measurements,
            &SolveOptions::default(),
        );
        for column in &solution.columns {
            assert!(column.is_finite() && *column >= 0.0);
        }
        for row in &solution.rows {
            assert!(row.is_finite() && *row >= 0.0);
        }
        for placement in &solution.placements {
            assert!(placement.rect.left.is_finite());
            assert!(placement.rect.top.is_finite());
        }
    }

    #[test]
    fn huge_span_is_clamped() {
        let table = table_of(
            r#"<TableLayout>
                 <TableRow><TextView android:id="@+id/a" android:layout_span="999999" /></TableRow>
               </TableLayout>"#,
        );
        assert_eq!(table.rows[0].cells[0].span, Some(MAX_SPAN));
        let solution = solve(&table, 0.0, 0.0, &[], &SolveOptions::default());
        assert!(solution.columns.len() <= MAX_SPAN);
    }

    #[test]
    fn no_measurement_means_zero_size() {
        let table = table_of(
            r#"<TableLayout><TableRow><TextView android:id="@+id/a" /></TableRow></TableLayout>"#,
        );
        let solution = solve(&table, 0.0, 0.0, &[], &SolveOptions::default());
        assert_eq!(solution.columns, vec![0.0]);
        assert_eq!(solution.rows, vec![0.0]);
        assert_eq!(solution.rect("a").unwrap().width(), 0.0);
    }

    #[test]
    fn solution_lookup_helpers() {
        let table = table_of(
            r#"<TableLayout>
                 <TableRow><TextView android:id="@+id/a" /></TableRow>
               </TableLayout>"#,
        );
        let solution = solve(
            &table,
            0.0,
            0.0,
            &[measurement("a", 12.0, 7.0)],
            &SolveOptions::default(),
        );
        assert_eq!(solution.column_count(), 1);
        assert_eq!(solution.row_count(), 1);
        assert_eq!(solution.column_width(0), 12.0);
        assert_eq!(solution.row_height(0), 7.0);
        assert_eq!(solution.column_width(9), 0.0);
        assert!(solution.rect("missing").is_none());
    }

    // ---- Serialization and editing -------------------------------------

    #[test]
    fn serialization_keeps_attributes() {
        let table = table_of(
            r#"<TableLayout android:id="@+id/grid" android:stretchColumns="1"
                            android:collapseColumns="2" android:padding="4dp">
                 <TableRow android:id="@+id/head">
                   <TextView android:id="@+id/title" android:layout_width="20dp"
                             android:layout_span="2" android:visibility="invisible" />
                 </TableRow>
               </TableLayout>"#,
        );
        let xml = table.to_xml();
        assert!(xml.contains("android:stretchColumns=\"1\""));
        assert!(xml.contains("android:collapseColumns=\"2\""));
        assert!(xml.contains("android:padding=\"4dp\""));
        assert!(xml.contains("android:id=\"@+id/head\""));
        assert!(xml.contains("android:layout_span=\"2\""));
        assert!(xml.contains("android:visibility=\"invisible\""));
        // The serialized document parses back to the same model.
        let reparsed = table_of(&xml);
        assert_eq!(reparsed.stretch, table.stretch);
        assert_eq!(reparsed.rows[0].cells[0].span, Some(2));
    }

    #[test]
    fn editing_operations_work() {
        let mut table = Table::new("TableLayout");
        let mut row = Row::new("TableRow");
        assert!(row.add_cell(Cell::new("TextView").with_id("a")));
        assert!(row.add_cell(Cell::new("Button").with_id("b")));
        assert_eq!(row.find_cell("b"), Some(1));
        assert_eq!(row.remove_cell(0).map(|cell| cell.tag), Some("TextView".to_string()));
        assert!(table.add_row(row));
        assert!(table.add_row(Row::new("TableRow")));
        assert_eq!(table.row_count(), 2);
        assert!(table.move_row(1, 0));
        assert_eq!(table.row(0).unwrap().tag, "TableRow");
        assert!(table.remove_row(0).is_some());
        assert_eq!(table.row_count(), 1);
        assert_eq!(table.find_row("missing"), None);
        assert!(!table.move_row(0, 9));
    }

    #[test]
    fn layout_lookup_helpers() {
        let layout = parse(
            r#"<TableLayout android:id="@+id/one" /><TableLayout android:id="@+id/two" />"#,
        );
        assert_eq!(layout.len(), 2);
        assert_eq!(layout.table(1).unwrap().id.as_deref(), Some("two"));
        assert_eq!(layout.first_table().unwrap().id.as_deref(), Some("one"));
        assert!(layout.find_table("two").is_some());
        assert!(layout.find_table("three").is_none());
        let mut layout = layout;
        assert!(layout.table_mut(0).is_some());
    }

    #[test]
    fn invalid_attributes_are_reported_not_silent() {
        let layout = parse(
            r#"<TableLayout>
                 <TableRow>
                   <TextView android:layout_width="wide"
                             android:layout_column="x"
                             android:layout_span="0"
                             android:layout_gravity="sideways"
                             android:layout_margin="soon"
                             android:visibility="sometimes" />
                 </TableRow>
               </TableLayout>"#,
        );
        let kinds: Vec<IssueKind> = layout.issues.iter().map(|issue| issue.kind).collect();
        for expected in [
            IssueKind::InvalidDimension,
            IssueKind::InvalidColumn,
            IssueKind::InvalidSpan,
            IssueKind::InvalidGravity,
            IssueKind::InvalidMargin,
            IssueKind::InvalidVisibility,
        ] {
            assert!(kinds.contains(&expected), "missing {:?} in {:?}", expected, kinds);
        }
    }

    #[test]
    fn unclosed_tags_are_reported_and_recovered() {
        let layout = parse("<TableLayout><TableRow><TextView /></TableLayout>");
        assert!(layout
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::UnclosedTag));
        assert_eq!(layout.tables.len(), 1);
        assert_eq!(layout.tables[0].rows[0].cells.len(), 1);
    }

    #[test]
    fn gravity_parse_and_serialize() {
        let (gravity, unknown) = Gravity::parse("start|center_vertical");
        assert!(unknown.is_empty());
        assert_eq!(
            gravity.horizontal(Direction::Ltr),
            HorizontalAlignment::Left
        );
        assert_eq!(
            gravity.horizontal(Direction::Rtl),
            HorizontalAlignment::Right
        );
        assert_eq!(gravity.vertical(), VerticalAlignment::Center);
        assert_eq!(gravity.xml(), "start|center_vertical");

        let (gravity, unknown) = Gravity::parse("warp");
        assert!(gravity.is_empty());
        assert_eq!(unknown, vec!["warp".to_string()]);
    }

    #[test]
    fn margins_uniform_and_sides() {
        let mut margins = Margins::uniform(8.0);
        assert_eq!(margins.physical(Direction::Ltr), (8.0, 8.0, 8.0, 8.0));
        margins.set("Left", "2dp").unwrap();
        margins.set("Top", "3dp").unwrap();
        margins.set("Right", "4dp").unwrap();
        margins.set("Bottom", "5dp").unwrap();
        assert_eq!(margins.physical(Direction::Ltr), (2.0, 3.0, 4.0, 5.0));
        assert_eq!(margins.horizontal(Direction::Ltr), 6.0);
        assert_eq!(margins.vertical(), 8.0);
        assert!(margins.set("Diagonal", "1dp").is_err());
        assert!(margins.set("Left", "wide").is_err());
    }

    #[test]
    fn length_parse_and_serialize() {
        assert_eq!(Length::parse("match_parent"), Some(Length::MatchParent));
        assert_eq!(Length::parse("fill_parent"), Some(Length::MatchParent));
        assert_eq!(Length::parse("wrap_content"), Some(Length::WrapContent));
        assert_eq!(Length::parse("12dp"), Some(Length::Fixed(12.0)));
        assert_eq!(Length::parse("12dp").unwrap().xml(), "12dp");
        assert_eq!(Length::parse("1.50dp"), Some(Length::Fixed(1.5)));
        assert_eq!(Length::parse("12sp"), None);
        assert_eq!(Length::parse(""), None);
        assert_eq!(parse_dp("8"), Some(8.0));
        assert_eq!(parse_dp("8dip"), Some(8.0));
        assert_eq!(parse_dp("8px"), None);
        assert_eq!(parse_dp("NaNdp"), None);
    }

    #[test]
    fn rect_helpers() {
        let rect = Rect::new(0.0, 0.0, 10.0, 20.0);
        assert_eq!(rect.width(), 10.0);
        assert_eq!(rect.height(), 20.0);
        assert_eq!(rect.center_x(), 5.0);
        assert_eq!(rect.center_y(), 10.0);
        assert!(!rect.is_empty());
        assert!(rect.contains(Rect::new(1.0, 1.0, 9.0, 19.0)));
        assert!(!rect.contains(Rect::new(1.0, 1.0, 11.0, 19.0)));
        assert!(Rect::default().is_empty());
        assert_eq!(Rect::new(f32::NAN, 0.0, 1.0, 1.0).left, 0.0);
    }

    #[test]
    fn visibility_helpers() {
        assert_eq!(Visibility::parse("gone"), Some(Visibility::Gone));
        assert_eq!(Visibility::parse("nope"), None);
        assert!(Visibility::Gone.is_gone());
        assert!(!Visibility::Gone.takes_space());
        assert!(Visibility::Invisible.takes_space());
        assert_eq!(Visibility::Invisible.xml(), "invisible");
        assert_eq!(Visibility::default(), Visibility::Visible);
    }

    #[test]
    fn direction_helpers() {
        assert!(!Direction::default().is_rtl());
        assert!(Direction::Rtl.is_rtl());
        assert_eq!(Direction::Ltr.flipped(), Direction::Rtl);
        assert_eq!(Direction::Rtl.flipped(), Direction::Ltr);
    }

    #[test]
    fn issue_labels_are_unique() {
        let kinds = [
            IssueKind::InvalidDimension,
            IssueKind::InvalidGravity,
            IssueKind::InvalidMargin,
            IssueKind::InvalidColumnList,
            IssueKind::InvalidColumn,
            IssueKind::InvalidSpan,
            IssueKind::InvalidVisibility,
            IssueKind::InvalidBoolean,
            IssueKind::UnexpectedCloseTag,
            IssueKind::UnclosedTag,
            IssueKind::TooDeep,
            IssueKind::TooManyRows,
            IssueKind::TooManyCells,
            IssueKind::TooManyTables,
            IssueKind::DuplicateId,
            IssueKind::ColumnOutOfRange,
            IssueKind::Overlap,
            IssueKind::Overflow,
        ];
        let mut labels: Vec<&str> = kinds.iter().map(|kind| kind.label()).collect();
        labels.sort();
        labels.dedup();
        assert_eq!(labels.len(), kinds.len());
    }
}
