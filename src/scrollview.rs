//! Scroll container measurement rules for the layout editor (catalog RS-121).
//!
//! `ScrollView`, `HorizontalScrollView` and `NestedScrollView` are the
//! single-child containers that let content grow beyond the screen. They look
//! simple, but the details decide whether a layout scrolls or clips: the child
//! is measured with an *unbounded* spec on the scroll axis (so `match_parent`
//! cannot work there), `android:fillViewport` stretches a short child to the
//! viewport, and the scroll range is the child size minus the padded viewport.
//! The design surface has to reproduce those rules to draw, validate and edit a
//! layout, so this module is the headless half: it parses the container out of
//! layout XML, measures the child into concrete rectangles and exposes the
//! scroll state the editor drives.
//!
//! Everything is `std`-only and free of crate references, so the file compiles
//! and tests on its own as a crate root.
//!
//! # 1. Layout XML subset
//!
//! [`parse`] is a tolerant XML reader. Comments, CDATA sections, declarations,
//! processing instructions, single or double quotes, unquoted attribute values,
//! valueless attributes, self-closing tags and unclosed tags are all accepted.
//! Every element whose local name is `ScrollView`, `HorizontalScrollView` or
//! `NestedScrollView` (`android.widget.ScrollView`, `androidx.core.widget.
//! NestedScrollView`, ...) starts a [`Group`]. A nested scroll container is both
//! the child of its parent and a group of its own.
//!
//! A scroll view is documented to hold one direct child. The first element
//! child becomes [`Group::child`]; further children are counted in
//! [`Group::extra_children`] and reported as an [`Issue`]. Malformed input is
//! reported as an [`Issue`], never a panic, and nesting deeper than
//! [`MAX_XML_DEPTH`] is reported and flattened.
//!
//! Attribute names are matched by local part, preferring the `android:`
//! namespace, then `app:`, then an unqualified name. `tools:*` design-time
//! attributes and `xmlns:*` declarations are ignored.
//!
//! # 2. Container attributes
//!
//! ```text
//! android:id="@+id/root"                    group id
//! android:layout_width="match_parent"      match_parent | wrap_content | Ndp
//! android:layout_height="match_parent"     (same grammar)
//! android:padding="8dp"                    padding*, also Start/End
//! android:fillViewport="true"              stretch a short child (default false)
//! android:clipToPadding="true"             clip drawing to the padding box (default true)
//! android:scrollbars="vertical"            none | vertical | horizontal | both
//! android:fadeScrollbars="true"            fade the bars out (default false)
//! android:overScrollMode="ifContentScrolls" never | ifContentScrolls | always
//! android:nestedScrollingEnabled="true"    default true only for NestedScrollView
//! ```
//!
//! Lengths accept `dp`, `dip` and bare numbers only; `px`, `sp`, `pt`, `in` and
//! `mm` need the display density and are reported as invalid instead of being
//! silently reinterpreted.
//!
//! # 3. Child attributes
//!
//! ```text
//! android:id="@+id/title"                  view id (@+id/, @id/ or bare)
//! android:layout_width="48dp"             match_parent | wrap_content | Ndp
//! android:layout_height="wrap_content"    (same grammar)
//! android:layout_margin="8dp"             all four sides, also Start/End
//! android:minWidth="64dp"                 lower bound after measuring
//! android:minHeight="32dp"                (same grammar)
//! android:visibility="gone"               visible | invisible | gone
//! ```
//!
//! `start`/`end` insets resolve against [`Direction`]: in LTR `start` is the
//! left edge, in RTL it is the right one. Physical `left`/`right` values always
//! stay physical.
//!
//! # 4. Measuring
//!
//! [`solve`] measures one group inside a container box:
//!
//! - On the **scroll axis** the child is measured with an unbounded spec. Its
//!   desired size comes from the [`Measurement`] table (keyed by view id, zero
//!   when absent). A fixed `Ndp` length is used as written and `match_parent`
//!   is measured like `wrap_content` *plus* a
//!   [`IssueKind::MatchParentOnScrollAxis`] issue, because Android gives that
//!   child an `UNSPECIFIED` spec and it cannot match the viewport.
//! - On the **cross axis** the child follows `ViewGroup.getChildMeasureSpec`:
//!   `match_parent` fills the content box minus margins, `wrap_content` is
//!   capped at that space, and a fixed length is used as written.
//! - `android:fillViewport` raises the measured main size to the content size
//!   when it came out smaller, exactly like the second measure pass of
//!   `ScrollView.onMeasure`.
//! - `android:minWidth` / `android:minHeight` are applied after measuring.
//!
//! The scroll range is `max(0, child + main margins - content)`, where
//! `content` is the container minus padding. This is the classic
//! `getScrollRange()` formula. The child sits at `padding + margin - scroll`
//! and is clipped by the padding box (`clipToPadding`) or the whole viewport.
//!
//! # 5. Scrolling
//!
//! [`ScrollState`] is the editor-side scroll model: it clamps offsets to the
//! range, consumes drag deltas, reports `at_start` / `at_end`, and can reveal a
//! span that is currently outside the viewport. A scroll container scrolls on
//! its own axis only; the cross offset is always zero.
//!
//! # 6. Guarantees
//!
//! All arithmetic saturates: non-finite numbers are treated as zero, sizes are
//! clamped at zero, and a document however malformed cannot panic the parser or
//! the solver.

/// Most issues kept per document or solution; further issues are dropped.
pub const MAX_ISSUES: usize = 200;

/// Deepest XML nesting kept; deeper elements are reported and flattened.
pub const MAX_XML_DEPTH: usize = 128;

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
    fn default() -> Direction {
        Direction::Ltr
    }
}

/// `android:visibility` of a child.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visibility {
    /// Drawn and measured.
    Visible,
    /// Measured and placed but not drawn.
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
}

impl Default for Visibility {
    fn default() -> Visibility {
        Visibility::Visible
    }
}

// ---------------------------------------------------------------------------
// Lengths and insets
// ---------------------------------------------------------------------------

/// A parsed Android length: a fixed size in dp, `match_parent` or
/// `wrap_content`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Length {
    /// `match_parent` / `fill_parent`: fill the available box.
    MatchParent,
    /// `wrap_content`: hug the content.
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
/// Negative values are accepted because margins may be negative; callers that
/// need a non-negative size clamp the result. Physical units (`px`, `sp`,
/// `pt`, `in`, `mm`) are rejected because turning them into dp needs the
/// display density, which is another module's job.
pub fn parse_dp(value: &str) -> Option<f32> {
    let text = value.trim();
    if text.is_empty() {
        return None;
    }
    let split = text
        .find(|character: char| character.is_ascii_alphabetic())
        .unwrap_or(text.len());
    let (number, unit) = text.split_at(split);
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

/// Margins or padding: physical sides plus optional direction-aware ones.
///
/// `start` and `end` override `left`/`right` depending on [`Direction`], just
/// like `android:paddingStart` does.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Insets {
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

impl Insets {
    /// Apply one `android:...padding`/`margin` suffix (`""`, `Left`, `Start`,
    /// `Horizontal`, ...) with a raw attribute value.
    pub fn set(&mut self, suffix: &str, value: &str) -> Result<(), String> {
        let parsed = parse_dp(value).ok_or_else(|| format!("{:?} is not a dp length", value))?;
        match suffix {
            "" => {
                self.left = parsed;
                self.top = parsed;
                self.right = parsed;
                self.bottom = parsed;
            }
            "Left" => self.left = parsed,
            "Top" => self.top = parsed,
            "Right" => self.right = parsed,
            "Bottom" => self.bottom = parsed,
            "Start" => self.start = Some(parsed),
            "End" => self.end = Some(parsed),
            "Horizontal" => {
                self.left = parsed;
                self.right = parsed;
            }
            "Vertical" => {
                self.top = parsed;
                self.bottom = parsed;
            }
            other => return Err(format!("unknown inset {:?}", other)),
        }
        Ok(())
    }

    /// Physical `(left, top, right, bottom)` after resolving `start`/`end`.
    pub fn physical(&self, direction: Direction) -> (f32, f32, f32, f32) {
        let (left, right) = if direction.is_rtl() {
            (self.end.unwrap_or(self.right), self.start.unwrap_or(self.left))
        } else {
            (self.start.unwrap_or(self.left), self.end.unwrap_or(self.right))
        };
        (left, self.top, right, self.bottom)
    }
}

/// Horizontal edges of an inset that only has a left/right pair.
fn horizontal(insets: &Insets, direction: Direction) -> (f32, f32) {
    let (left, _, right, _) = insets.physical(direction);
    (left, right)
}

/// Vertical edges of an inset that only has a top/bottom pair.
fn vertical(insets: &Insets) -> (f32, f32) {
    (insets.top, insets.bottom)
}

// ---------------------------------------------------------------------------
// Axis, scrollbars and over-scroll
// ---------------------------------------------------------------------------

/// The axis a scroll container scrolls on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    /// `HorizontalScrollView`: the main axis is width.
    Horizontal,
    /// `ScrollView` / `NestedScrollView`: the main axis is height.
    Vertical,
}

impl Axis {
    /// The axis of a scroll tag, if `tag` names one.
    pub fn from_tag(tag: &str) -> Option<Axis> {
        match local_name(tag) {
            "HorizontalScrollView" => Some(Axis::Horizontal),
            "ScrollView" | "NestedScrollView" => Some(Axis::Vertical),
            _ => None,
        }
    }

    /// Whether this is the vertical axis.
    pub fn is_vertical(self) -> bool {
        self == Axis::Vertical
    }

    /// Whether this is the horizontal axis.
    pub fn is_horizontal(self) -> bool {
        self == Axis::Horizontal
    }

    /// The main-axis size of a `width` x `height` box.
    pub fn main(self, width: f32, height: f32) -> f32 {
        if self.is_vertical() {
            height
        } else {
            width
        }
    }

    /// The cross-axis size of a `width` x `height` box.
    pub fn cross(self, width: f32, height: f32) -> f32 {
        if self.is_vertical() {
            width
        } else {
            height
        }
    }
}

impl Default for Axis {
    fn default() -> Axis {
        Axis::Vertical
    }
}

/// Which scrollbars a container shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Scrollbars {
    /// Vertical bar enabled.
    pub vertical: bool,
    /// Horizontal bar enabled.
    pub horizontal: bool,
}

impl Scrollbars {
    /// No scrollbars.
    pub fn none() -> Scrollbars {
        Scrollbars::default()
    }

    /// The platform default for a scroll axis: vertical for `ScrollView`,
    /// horizontal for `HorizontalScrollView`.
    pub fn for_axis(axis: Axis) -> Scrollbars {
        match axis {
            Axis::Vertical => Scrollbars {
                vertical: true,
                horizontal: false,
            },
            Axis::Horizontal => Scrollbars {
                vertical: false,
                horizontal: true,
            },
        }
    }

    /// Parse `android:scrollbars` (`none`, `vertical`, `horizontal` or both
    /// separated by `|`).
    pub fn parse(value: &str) -> Option<Scrollbars> {
        let mut bars = Scrollbars::none();
        for token in value.split('|') {
            match token.trim() {
                "" | "none" => {}
                "vertical" => bars.vertical = true,
                "horizontal" => bars.horizontal = true,
                _ => return None,
            }
        }
        Some(bars)
    }

    /// The attribute value for these bars.
    pub fn xml(self) -> String {
        match (self.vertical, self.horizontal) {
            (false, false) => "none".to_string(),
            (true, false) => "vertical".to_string(),
            (false, true) => "horizontal".to_string(),
            (true, true) => "vertical|horizontal".to_string(),
        }
    }

    /// Whether no bar is enabled.
    pub fn is_none(self) -> bool {
        !self.vertical && !self.horizontal
    }
}

/// `android:overScrollMode` of a scroll container.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverScrollMode {
    /// Never show the glow.
    Never,
    /// Show it only when the content is larger than the viewport.
    IfContentScrolls,
    /// Always show it.
    Always,
}

impl OverScrollMode {
    /// Parse an `android:overScrollMode` value.
    pub fn parse(value: &str) -> Option<OverScrollMode> {
        match value.trim() {
            "never" => Some(OverScrollMode::Never),
            "ifContentScrolls" => Some(OverScrollMode::IfContentScrolls),
            "always" => Some(OverScrollMode::Always),
            _ => None,
        }
    }

    /// The attribute value for this mode.
    pub fn xml(self) -> &'static str {
        match self {
            OverScrollMode::Never => "never",
            OverScrollMode::IfContentScrolls => "ifContentScrolls",
            OverScrollMode::Always => "always",
        }
    }
}

impl Default for OverScrollMode {
    fn default() -> OverScrollMode {
        OverScrollMode::IfContentScrolls
    }
}

// ---------------------------------------------------------------------------
// Issues
// ---------------------------------------------------------------------------

/// Kind of problem found while parsing or solving.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IssueKind {
    /// Unterminated markup, mismatched close tag or a tag without a name.
    MalformedXml,
    /// Nesting exceeded [`MAX_XML_DEPTH`]; the element was flattened.
    TooDeep,
    /// A scroll view had more than one direct child.
    MultipleChildren,
    /// A scroll view had no child at all.
    NoChild,
    /// A length could not be parsed.
    InvalidLength,
    /// A padding or margin value was not a dp length.
    InvalidInset,
    /// A boolean, enum or visibility value was not recognised.
    InvalidValue,
    /// `match_parent` was used on the axis a scroll view measures unbounded.
    MatchParentOnScrollAxis,
}

/// One problem found while parsing or solving.
#[derive(Clone, Debug, PartialEq)]
pub struct Issue {
    /// What went wrong.
    pub kind: IssueKind,
    /// View id the issue belongs to, when the element declared one.
    pub id: Option<String>,
    /// Human-readable explanation for the problems panel.
    pub message: String,
}

impl Issue {
    /// Build an issue.
    pub fn new(kind: IssueKind, id: Option<String>, message: impl Into<String>) -> Issue {
        Issue {
            kind,
            id,
            message: message.into(),
        }
    }
}

/// Keep an issue unless the cap was reached.
fn push_issue(issues: &mut Vec<Issue>, issue: Issue) {
    if issues.len() < MAX_ISSUES {
        issues.push(issue);
    }
}

// ---------------------------------------------------------------------------
// Model
// ---------------------------------------------------------------------------

/// One direct child of a scroll container.
#[derive(Clone, Debug, PartialEq)]
pub struct Child {
    /// XML tag, e.g. `TextView` or `android.widget.LinearLayout`.
    pub tag: String,
    /// View id without the `@+id/` prefix.
    pub id: Option<String>,
    /// `android:layout_width`.
    pub width: Length,
    /// `android:layout_height`.
    pub height: Length,
    /// `android:layout_margin*`.
    pub margin: Insets,
    /// `android:minWidth` in dp.
    pub min_width: f32,
    /// `android:minHeight` in dp.
    pub min_height: f32,
    /// `android:visibility`.
    pub visibility: Visibility,
}

/// One scroll container element.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    /// XML tag as written, e.g. `ScrollView`.
    pub tag: String,
    /// Container id without the `@+id/` prefix.
    pub id: Option<String>,
    /// Axis this container scrolls on.
    pub axis: Axis,
    /// `android:layout_width` of the container itself.
    pub width: Length,
    /// `android:layout_height` of the container itself.
    pub height: Length,
    /// `android:padding*`.
    pub padding: Insets,
    /// `android:fillViewport`.
    pub fill_viewport: bool,
    /// `android:clipToPadding`.
    pub clip_to_padding: bool,
    /// `android:scrollbars`.
    pub scrollbars: Scrollbars,
    /// `android:fadeScrollbars`.
    pub fade_scrollbars: bool,
    /// `android:overScrollMode`.
    pub over_scroll: OverScrollMode,
    /// `android:nestedScrollingEnabled`.
    pub nested_scrolling: bool,
    /// The first direct child, if any.
    pub child: Option<Child>,
    /// Direct children after the first one; they are ignored and reported.
    pub extra_children: usize,
}

impl Group {
    /// Content width inside the horizontal padding.
    pub fn content_width(&self, width: f32, direction: Direction) -> f32 {
        let (left, right) = horizontal(&self.padding, direction);
        (finite_or_zero(width).max(0.0) - left.max(0.0) - right.max(0.0)).max(0.0)
    }

    /// Content height inside the vertical padding.
    pub fn content_height(&self, height: f32) -> f32 {
        let (top, bottom) = vertical(&self.padding);
        (finite_or_zero(height).max(0.0) - top.max(0.0) - bottom.max(0.0)).max(0.0)
    }

    /// Whether the container scrolls horizontally.
    pub fn is_horizontal(&self) -> bool {
        self.axis.is_horizontal()
    }
}

/// Result of parsing one layout document.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    /// Scroll containers in document order (pre-order, so a parent comes
    /// before the containers nested inside it).
    pub groups: Vec<Group>,
    /// Parse problems.
    pub issues: Vec<Issue>,
}

impl Layout {
    /// The group at `index`.
    pub fn group(&self, index: usize) -> Option<&Group> {
        self.groups.get(index)
    }

    /// The first group with `id`; `@+id/name`, `@id/name` and `name` all match.
    pub fn group_by_id(&self, id: &str) -> Option<&Group> {
        let wanted = normalize_id(id).unwrap_or_else(|| id.trim().to_string());
        self.groups
            .iter()
            .find(|group| group.id.as_deref() == Some(wanted.as_str()))
    }

    /// Whether no scroll container was found.
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }
}

/// Measured size of one child, supplied by the renderer's text/bitmap pass.
#[derive(Clone, Debug, PartialEq)]
pub struct Measurement {
    /// View id the size belongs to (normalised, without `@+id/`).
    pub id: String,
    /// Measured width in dp.
    pub width: f32,
    /// Measured height in dp.
    pub height: f32,
}

impl Measurement {
    /// A measurement with non-finite values clamped to zero.
    pub fn new(id: impl Into<String>, width: f32, height: f32) -> Measurement {
        Measurement {
            id: id.into(),
            width: finite_or_zero(width).max(0.0),
            height: finite_or_zero(height).max(0.0),
        }
    }
}

/// Options for [`solve`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SolveOptions {
    /// Direction of the preview, used by `start`/`end` insets.
    pub direction: Direction,
    /// Requested horizontal scroll offset in dp (horizontal containers only).
    pub scroll_x: f32,
    /// Requested vertical scroll offset in dp (vertical containers only).
    pub scroll_y: f32,
}

impl Default for SolveOptions {
    fn default() -> SolveOptions {
        SolveOptions {
            direction: Direction::Ltr,
            scroll_x: 0.0,
            scroll_y: 0.0,
        }
    }
}

// ---------------------------------------------------------------------------
// Rectangles and solutions
// ---------------------------------------------------------------------------

/// Axis-aligned rectangle in dp. Edges are half-open for hit testing:
/// `left <= x < right`, `top <= y < bottom`.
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
            left,
            top,
            right,
            bottom,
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

    /// Area, never negative.
    pub fn area(&self) -> f32 {
        self.width() * self.height()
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

    /// Overlap with `other`; empty when the rectangles do not touch.
    pub fn intersect(self, other: Rect) -> Rect {
        let left = self.left.max(other.left);
        let top = self.top.max(other.top);
        let right = self.right.min(other.right);
        let bottom = self.bottom.min(other.bottom);
        if right < left || bottom < top {
            return Rect {
                left,
                top,
                right: left,
                bottom: top,
            };
        }
        Rect {
            left,
            top,
            right,
            bottom,
        }
    }

    /// Whether the point lies inside the half-open rectangle.
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }

    /// Translate the rectangle.
    pub fn offset(self, dx: f32, dy: f32) -> Rect {
        Rect {
            left: self.left + dx,
            top: self.top + dy,
            right: self.right + dx,
            bottom: self.bottom + dy,
        }
    }
}

/// One measured child of a scroll container.
#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    /// XML tag of the child.
    pub tag: String,
    /// View id of the child.
    pub id: Option<String>,
    /// Laid-out rectangle in container coordinates; it may extend above or
    /// below the viewport when the container is scrolled.
    pub rect: Rect,
    /// Part of `rect` that survives clipping.
    pub visible: Rect,
    /// Measured width in dp.
    pub measured_width: f32,
    /// Measured height in dp.
    pub measured_height: f32,
    /// Visibility of the child.
    pub visibility: Visibility,
    /// Whether `fillViewport` stretched the child on the scroll axis.
    pub fill_applied: bool,
}

impl Placement {
    /// Whether the whole child is inside the clip rectangle.
    pub fn is_fully_visible(&self) -> bool {
        !self.rect.is_empty() && self.visible == self.rect
    }

    /// Fraction of the child area that survives clipping, in `0.0..=1.0`.
    pub fn visible_fraction(&self) -> f32 {
        let area = self.rect.area();
        if area <= 0.0 {
            return 0.0;
        }
        (self.visible.area() / area).clamp(0.0, 1.0)
    }
}

/// Result of solving one scroll container.
#[derive(Clone, Debug, PartialEq)]
pub struct Solution {
    /// Axis of the container.
    pub axis: Axis,
    /// The whole container box.
    pub viewport: Rect,
    /// The padding box.
    pub content: Rect,
    /// Rectangle the child is clipped to: the padding box when
    /// `clipToPadding`, otherwise the viewport.
    pub clip: Rect,
    /// The measured child, if it is not `gone`.
    pub child: Option<Placement>,
    /// Resolved horizontal scroll offset.
    pub scroll_x: f32,
    /// Resolved vertical scroll offset.
    pub scroll_y: f32,
    /// Largest horizontal scroll offset.
    pub max_scroll_x: f32,
    /// Largest vertical scroll offset.
    pub max_scroll_y: f32,
    /// Measurement problems.
    pub issues: Vec<Issue>,
}

impl Solution {
    /// The measured child.
    pub fn placement(&self) -> Option<&Placement> {
        self.child.as_ref()
    }

    /// The laid-out rectangle of the child.
    pub fn rect(&self) -> Option<Rect> {
        self.child.as_ref().map(|placement| placement.rect)
    }

    /// Whether the container can scroll horizontally.
    pub fn can_scroll_x(&self) -> bool {
        self.max_scroll_x > 0.0
    }

    /// Whether the container can scroll vertically.
    pub fn can_scroll_y(&self) -> bool {
        self.max_scroll_y > 0.0
    }

    /// Whether the container can scroll on either axis.
    pub fn can_scroll(&self) -> bool {
        self.can_scroll_x() || self.can_scroll_y()
    }

    /// Whether the offset is at the start of both axes.
    pub fn at_start(&self) -> bool {
        self.scroll_x <= 0.0 && self.scroll_y <= 0.0
    }

    /// Whether the offset is at the end of both axes.
    pub fn at_end(&self) -> bool {
        self.scroll_x >= self.max_scroll_x && self.scroll_y >= self.max_scroll_y
    }

    /// Offset along the container's own axis, in `0.0..=1.0`.
    pub fn scroll_fraction(&self) -> f32 {
        match self.axis {
            Axis::Horizontal => fraction(self.scroll_x, self.max_scroll_x),
            Axis::Vertical => fraction(self.scroll_y, self.max_scroll_y),
        }
    }

    /// Whether the child was cut by the clip rectangle.
    pub fn clipped(&self) -> bool {
        match &self.child {
            Some(placement) => placement.visible != placement.rect,
            None => false,
        }
    }
}

// ---------------------------------------------------------------------------
// Scroll state
// ---------------------------------------------------------------------------

/// Editor-side scroll model: a clamped offset per axis plus the range.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScrollState {
    /// Current horizontal offset.
    pub x: f32,
    /// Current vertical offset.
    pub y: f32,
    /// Largest horizontal offset.
    pub max_x: f32,
    /// Largest vertical offset.
    pub max_y: f32,
}

impl ScrollState {
    /// A state at the start of a `max_x` x `max_y` scroll range.
    pub fn new(max_x: f32, max_y: f32) -> ScrollState {
        let mut state = ScrollState {
            x: 0.0,
            y: 0.0,
            max_x,
            max_y,
        };
        state.clamp();
        state
    }

    /// The state that starts where `solution` was solved.
    pub fn from_solution(solution: &Solution) -> ScrollState {
        let mut state = ScrollState {
            x: solution.scroll_x,
            y: solution.scroll_y,
            max_x: solution.max_scroll_x,
            max_y: solution.max_scroll_y,
        };
        state.clamp();
        state
    }

    /// Clamp the range and the offsets to sane finite values.
    pub fn clamp(&mut self) {
        self.max_x = finite_or_zero(self.max_x).max(0.0);
        self.max_y = finite_or_zero(self.max_y).max(0.0);
        self.x = clamp_scroll(self.x, self.max_x);
        self.y = clamp_scroll(self.y, self.max_y);
    }

    /// Jump to `(x, y)`, clamped to the range.
    pub fn scroll_to(&mut self, x: f32, y: f32) {
        self.x = clamp_scroll(x, self.max_x);
        self.y = clamp_scroll(y, self.max_y);
    }

    /// Apply a drag delta and return how much of it was consumed.
    ///
    /// A delta that would leave the range is partially consumed, so a fling
    /// handler can tell when the edge was reached. Non-finite deltas are
    /// treated as zero.
    pub fn scroll_by(&mut self, dx: f32, dy: f32) -> (f32, f32) {
        self.clamp();
        let before = (self.x, self.y);
        self.x = clamp_scroll(self.x + finite_or_zero(dx), self.max_x);
        self.y = clamp_scroll(self.y + finite_or_zero(dy), self.max_y);
        (self.x - before.0, self.y - before.1)
    }

    /// Whether the offset is at the start of both axes.
    pub fn at_start(&self) -> bool {
        self.x <= 0.0 && self.y <= 0.0
    }

    /// Whether the offset is at the end of both axes.
    pub fn at_end(&self) -> bool {
        self.x >= self.max_x && self.y >= self.max_y
    }

    /// Horizontal progress in `0.0..=1.0`.
    pub fn fraction_x(&self) -> f32 {
        fraction(self.x, self.max_x)
    }

    /// Vertical progress in `0.0..=1.0`.
    pub fn fraction_y(&self) -> f32 {
        fraction(self.y, self.max_y)
    }

    /// Offset on one axis.
    pub fn offset(&self, axis: Axis) -> f32 {
        match axis {
            Axis::Horizontal => self.x,
            Axis::Vertical => self.y,
        }
    }

    /// Range on one axis.
    pub fn max_offset(&self, axis: Axis) -> f32 {
        match axis {
            Axis::Horizontal => self.max_x,
            Axis::Vertical => self.max_y,
        }
    }

    /// Set the offset on one axis, clamped.
    pub fn set_offset(&mut self, axis: Axis, value: f32) {
        match axis {
            Axis::Horizontal => self.x = clamp_scroll(value, self.max_x),
            Axis::Vertical => self.y = clamp_scroll(value, self.max_y),
        }
    }

    /// Scroll just enough to show `start..end` inside a `viewport`-long port.
    ///
    /// Coordinates are in the scrolled content's space: content start is
    /// `0` and the offset is how far the port has moved into it. Returns the
    /// resulting offset on `axis`. Non-finite arguments leave the state alone.
    pub fn reveal(&mut self, axis: Axis, start: f32, end: f32, viewport: f32) -> f32 {
        let current = self.offset(axis);
        if !start.is_finite() || !end.is_finite() || !viewport.is_finite() || viewport < 0.0 {
            return current;
        }
        let (low, high) = if start <= end {
            (start, end)
        } else {
            (end, start)
        };
        let target = if low < current {
            low
        } else if high > current + viewport {
            high - viewport
        } else {
            current
        };
        self.set_offset(axis, target);
        self.offset(axis)
    }
}

// ---------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------

/// Treat a non-finite float as zero.
fn finite_or_zero(value: f32) -> f32 {
    if value.is_finite() {
        value
    } else {
        0.0
    }
}

/// Clamp a scroll offset into `0..=max`, treating invalid input as zero.
pub fn clamp_scroll(offset: f32, max: f32) -> f32 {
    let max = finite_or_zero(max).max(0.0);
    if !offset.is_finite() {
        return 0.0;
    }
    offset.clamp(0.0, max)
}

/// Progress of `offset` through `max`, in `0.0..=1.0`.
fn fraction(offset: f32, max: f32) -> f32 {
    if max > 0.0 {
        (offset / max).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Clamp insets to finite, non-negative values.
fn sanitize_insets(values: (f32, f32, f32, f32)) -> (f32, f32, f32, f32) {
    (
        finite_or_zero(values.0).max(0.0),
        finite_or_zero(values.1).max(0.0),
        finite_or_zero(values.2).max(0.0),
        finite_or_zero(values.3).max(0.0),
    )
}

/// Local part of an XML name: `androidx.core.widget.NestedScrollView` becomes
/// `NestedScrollView`.
fn local_name(tag: &str) -> &str {
    tag.rsplit(|character| character == '.' || character == ':')
        .next()
        .unwrap_or(tag)
}

/// Normalise a view id: `@+id/title` and `@id/title` become `title`.
///
/// A bare `title` is accepted as-is. Empty values and references to other
/// resource types (`@android:id/list`, `@string/x`, `foo/bar`) are rejected.
pub fn normalize_id(value: &str) -> Option<String> {
    let text = value.trim();
    let rest = text
        .strip_prefix("@+id/")
        .or_else(|| text.strip_prefix("@id/"))
        .unwrap_or(text);
    if rest.is_empty() || rest.starts_with('@') || rest.contains('/') {
        None
    } else {
        Some(rest.to_string())
    }
}

/// Decode the XML entities Android uses in attribute values.
pub fn decode_entities(value: &str) -> String {
    if !value.contains('&') {
        return value.to_string();
    }
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(position) = rest.find('&') {
        out.push_str(&rest[..position]);
        let after = &rest[position..];
        let decoded = after
            .find(';')
            .and_then(|semi| decode_entity(&after[1..semi]).map(|character| (character, semi)));
        match decoded {
            Some((character, semi)) => {
                out.push(character);
                rest = &after[semi + 1..];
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

/// One entity name or numeric reference between `&` and `;`.
fn decode_entity(entity: &str) -> Option<char> {
    match entity {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => {
            let code = if let Some(hex) = entity
                .strip_prefix("#x")
                .or_else(|| entity.strip_prefix("#X"))
            {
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

/// Escape a string for use inside a double-quoted XML attribute.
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

/// Shortest decimal form of a number, `"0"` for non-finite input.
pub fn trim_number(value: f32) -> String {
    if !value.is_finite() || value == 0.0 {
        return "0".to_string();
    }
    value.to_string()
}

// ---------------------------------------------------------------------------
// XML parsing
// ---------------------------------------------------------------------------

/// One element of the tolerant tree.
struct Node {
    tag: String,
    attrs: Vec<(String, String)>,
    children: Vec<Node>,
}

/// Inset suffixes `android:padding*` and `android:layout_margin*` understand.
const INSET_SUFFIXES: [&str; 9] = [
    "",
    "Left",
    "Top",
    "Right",
    "Bottom",
    "Start",
    "End",
    "Horizontal",
    "Vertical",
];

/// Parse an Android layout document into scroll containers.
///
/// See the module docs for the accepted XML subset and attributes.
pub fn parse(xml: &str) -> Layout {
    let mut issues = Vec::new();
    let roots = parse_nodes(xml, &mut issues);
    let mut groups = Vec::new();
    for root in &roots {
        collect_groups(root, &mut groups, &mut issues);
    }
    Layout { groups, issues }
}

/// Parse the document into a tree of elements.
fn parse_nodes(text: &str, issues: &mut Vec<Issue>) -> Vec<Node> {
    let mut roots: Vec<Node> = Vec::new();
    let mut stack: Vec<Node> = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let Some(relative) = text[i..].find('<') else {
            break;
        };
        i += relative;
        let rest = &text[i..];
        if rest.starts_with("<!--") {
            match rest.find("-->") {
                Some(end) => i += end + 3,
                None => {
                    push_issue(
                        issues,
                        Issue::new(IssueKind::MalformedXml, None, "unterminated XML comment"),
                    );
                    break;
                }
            }
        } else if rest.starts_with("<![CDATA[") {
            match rest.find("]]>") {
                Some(end) => i += end + 3,
                None => {
                    push_issue(
                        issues,
                        Issue::new(IssueKind::MalformedXml, None, "unterminated CDATA section"),
                    );
                    break;
                }
            }
        } else if rest.starts_with("<?") {
            match rest.find("?>") {
                Some(end) => i += end + 2,
                None => {
                    push_issue(
                        issues,
                        Issue::new(
                            IssueKind::MalformedXml,
                            None,
                            "unterminated processing instruction",
                        ),
                    );
                    break;
                }
            }
        } else if rest.starts_with("<!") {
            match rest.find('>') {
                Some(end) => i += end + 1,
                None => {
                    push_issue(
                        issues,
                        Issue::new(IssueKind::MalformedXml, None, "unterminated declaration"),
                    );
                    break;
                }
            }
        } else if rest.starts_with("</") {
            let Some(end) = rest.find('>') else {
                push_issue(
                    issues,
                    Issue::new(IssueKind::MalformedXml, None, "unterminated close tag"),
                );
                break;
            };
            let name = text[i + 2..i + end].trim().to_string();
            i += end + 1;
            close_tag(&mut stack, &mut roots, &name, issues);
        } else {
            match parse_start_tag(text, i, issues) {
                Some((node, self_closing, next)) => {
                    i = next;
                    if stack.len() >= MAX_XML_DEPTH {
                        push_issue(
                            issues,
                            Issue::new(
                                IssueKind::TooDeep,
                                None,
                                format!("<{}> is deeper than {} elements", node.tag, MAX_XML_DEPTH),
                            ),
                        );
                        match stack.last_mut() {
                            Some(parent) => parent.children.push(node),
                            None => roots.push(node),
                        }
                    } else if self_closing {
                        match stack.last_mut() {
                            Some(parent) => parent.children.push(node),
                            None => roots.push(node),
                        }
                    } else {
                        stack.push(node);
                    }
                }
                None => break,
            }
        }
    }
    while !stack.is_empty() {
        close_top(&mut stack, &mut roots);
    }
    roots
}

/// Pop the open element and attach it to its parent.
fn close_top(stack: &mut Vec<Node>, roots: &mut Vec<Node>) {
    if let Some(node) = stack.pop() {
        match stack.last_mut() {
            Some(parent) => parent.children.push(node),
            None => roots.push(node),
        }
    }
}

/// Handle `</name>`, tolerating mismatches.
fn close_tag(stack: &mut Vec<Node>, roots: &mut Vec<Node>, name: &str, issues: &mut Vec<Issue>) {
    if stack.last().map(|node| node.tag == name).unwrap_or(false) {
        close_top(stack, roots);
        return;
    }
    if !stack.iter().any(|node| node.tag == name) {
        return; // Stray close tag: tolerate it.
    }
    push_issue(
        issues,
        Issue::new(
            IssueKind::MalformedXml,
            None,
            format!("</{}> closes elements left open before it", name),
        ),
    );
    loop {
        let matches = stack.last().map(|node| node.tag == name).unwrap_or(false);
        if stack.is_empty() {
            break;
        }
        close_top(stack, roots);
        if matches {
            break;
        }
    }
}

/// Bytes allowed in an XML name.
fn is_name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.' | b':')
}

/// Parse one start tag at `start` (which points at `<`).
///
/// Returns the element, whether it was self-closing, and the index just after
/// it. Malformed tags are reported and, where possible, still returned so the
/// caller keeps the rest of the document.
fn parse_start_tag(
    text: &str,
    start: usize,
    issues: &mut Vec<Issue>,
) -> Option<(Node, bool, usize)> {
    let bytes = text.as_bytes();
    let mut i = start + 1;
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    let name_start = i;
    while i < bytes.len() && is_name_byte(bytes[i]) {
        i += 1;
    }
    if i == name_start {
        push_issue(
            issues,
            Issue::new(IssueKind::MalformedXml, None, "start tag without a name"),
        );
        return None;
    }
    let tag = text[name_start..i].to_string();
    let mut attrs: Vec<(String, String)> = Vec::new();
    loop {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            push_issue(
                issues,
                Issue::new(
                    IssueKind::MalformedXml,
                    None,
                    format!("<{}> is not closed", tag),
                ),
            );
            return Some((
                Node {
                    tag,
                    attrs,
                    children: Vec::new(),
                },
                false,
                i,
            ));
        }
        match bytes[i] {
            b'>' => {
                i += 1;
                return Some((
                    Node {
                        tag,
                        attrs,
                        children: Vec::new(),
                    },
                    false,
                    i,
                ));
            }
            b'/' => {
                if i + 1 < bytes.len() && bytes[i + 1] == b'>' {
                    i += 2;
                    return Some((
                        Node {
                            tag,
                            attrs,
                            children: Vec::new(),
                        },
                        true,
                        i,
                    ));
                }
                i += 1;
                continue;
            }
            _ => {}
        }
        let attr_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && !matches!(bytes[i], b'=' | b'>' | b'/')
        {
            i += 1;
        }
        let name = text[attr_start..i].to_string();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut value = String::new();
        if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
                let quote = bytes[i];
                i += 1;
                let value_start = i;
                match bytes[i..].iter().position(|byte| *byte == quote) {
                    Some(relative) => {
                        value = text[value_start..value_start + relative].to_string();
                        i = value_start + relative + 1;
                    }
                    None => {
                        value = text[value_start..].to_string();
                        i = bytes.len();
                        push_issue(
                            issues,
                            Issue::new(
                                IssueKind::MalformedXml,
                                None,
                                format!("attribute {:?} of <{}> has an unterminated value", name, tag),
                            ),
                        );
                    }
                }
            } else {
                let value_start = i;
                while i < bytes.len()
                    && !bytes[i].is_ascii_whitespace()
                    && !matches!(bytes[i], b'>' | b'/')
                {
                    i += 1;
                }
                value = text[value_start..i].to_string();
            }
        }
        if !name.is_empty() {
            attrs.push((name, decode_entities(&value)));
        }
    }
}

/// Read an attribute by local name, preferring `android:`, then `app:`, then
/// an unqualified name.
fn attr<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    for prefix in ["android:", "app:", ""] {
        if let Some((_, value)) = attrs
            .iter()
            .find(|(key, _)| key.strip_prefix(prefix) == Some(name))
        {
            return Some(value.as_str());
        }
    }
    None
}

/// Normalised `android:id` of an element.
fn id_of(attrs: &[(String, String)]) -> Option<String> {
    attr(attrs, "id").and_then(normalize_id)
}

/// Parse a boolean attribute.
fn parse_bool(value: &str) -> Option<bool> {
    match value.trim() {
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ => None,
    }
}

/// Read a boolean attribute with a default and an issue for invalid values.
fn bool_attr(
    attrs: &[(String, String)],
    name: &str,
    default: bool,
    issues: &mut Vec<Issue>,
    id: &Option<String>,
) -> bool {
    match attr(attrs, name) {
        Some(value) => match parse_bool(value) {
            Some(flag) => flag,
            None => {
                push_issue(
                    issues,
                    Issue::new(
                        IssueKind::InvalidValue,
                        id.clone(),
                        format!("{:?} is not a boolean for {}", value, name),
                    ),
                );
                default
            }
        },
        None => default,
    }
}

/// Read a length attribute with a default and an issue for invalid values.
fn length_attr(
    attrs: &[(String, String)],
    name: &str,
    default: Length,
    issues: &mut Vec<Issue>,
    id: &Option<String>,
) -> Length {
    match attr(attrs, name) {
        Some(value) => match Length::parse(value) {
            Some(length) => length,
            None => {
                push_issue(
                    issues,
                    Issue::new(
                        IssueKind::InvalidLength,
                        id.clone(),
                        format!("{:?} is not a length for {}", value, name),
                    ),
                );
                default
            }
        },
        None => default,
    }
}

/// Read a dp attribute, clamped at zero, with an issue for invalid values.
fn dp_attr(
    attrs: &[(String, String)],
    name: &str,
    issues: &mut Vec<Issue>,
    id: &Option<String>,
) -> f32 {
    match attr(attrs, name) {
        Some(value) => match parse_dp(value) {
            Some(dp) => dp.max(0.0),
            None => {
                push_issue(
                    issues,
                    Issue::new(
                        IssueKind::InvalidLength,
                        id.clone(),
                        format!("{:?} is not a dp length for {}", value, name),
                    ),
                );
                0.0
            }
        },
        None => 0.0,
    }
}

/// Collect every inset attribute with `base` (`android:padding` or
/// `android:layout_margin`) into `insets`.
fn inset_attrs(
    attrs: &[(String, String)],
    base: &str,
    insets: &mut Insets,
    issues: &mut Vec<Issue>,
    id: &Option<String>,
) {
    for (key, value) in attrs {
        let Some(suffix) = key.strip_prefix(base) else {
            continue;
        };
        if !INSET_SUFFIXES.contains(&suffix) {
            continue;
        }
        if let Err(message) = insets.set(suffix, value) {
            push_issue(
                issues,
                Issue::new(IssueKind::InvalidInset, id.clone(), message),
            );
        }
    }
}

/// Read `android:scrollbars` with the axis default.
fn scrollbars_attr(
    attrs: &[(String, String)],
    axis: Axis,
    issues: &mut Vec<Issue>,
    id: &Option<String>,
) -> Scrollbars {
    match attr(attrs, "scrollbars") {
        Some(value) => match Scrollbars::parse(value) {
            Some(bars) => bars,
            None => {
                push_issue(
                    issues,
                    Issue::new(
                        IssueKind::InvalidValue,
                        id.clone(),
                        format!("{:?} is not a scrollbars value", value),
                    ),
                );
                Scrollbars::for_axis(axis)
            }
        },
        None => Scrollbars::for_axis(axis),
    }
}

/// Read `android:overScrollMode`.
fn over_scroll_attr(
    attrs: &[(String, String)],
    issues: &mut Vec<Issue>,
    id: &Option<String>,
) -> OverScrollMode {
    match attr(attrs, "overScrollMode") {
        Some(value) => match OverScrollMode::parse(value) {
            Some(mode) => mode,
            None => {
                push_issue(
                    issues,
                    Issue::new(
                        IssueKind::InvalidValue,
                        id.clone(),
                        format!("{:?} is not an over-scroll mode", value),
                    ),
                );
                OverScrollMode::default()
            }
        },
        None => OverScrollMode::default(),
    }
}

/// Build a child from an element.
fn child_from_node(node: &Node, issues: &mut Vec<Issue>) -> Child {
    let id = id_of(&node.attrs);
    let width = length_attr(
        &node.attrs,
        "layout_width",
        Length::WrapContent,
        issues,
        &id,
    );
    let height = length_attr(
        &node.attrs,
        "layout_height",
        Length::WrapContent,
        issues,
        &id,
    );
    let mut margin = Insets::default();
    inset_attrs(&node.attrs, "android:layout_margin", &mut margin, issues, &id);
    let visibility = match attr(&node.attrs, "visibility") {
        Some(value) => Visibility::parse(value).unwrap_or_else(|| {
            push_issue(
                issues,
                Issue::new(
                    IssueKind::InvalidValue,
                    id.clone(),
                    format!("{:?} is not a visibility", value),
                ),
            );
            Visibility::Visible
        }),
        None => Visibility::Visible,
    };
    let min_width = dp_attr(&node.attrs, "minWidth", issues, &id);
    let min_height = dp_attr(&node.attrs, "minHeight", issues, &id);
    Child {
        tag: node.tag.clone(),
        id,
        width,
        height,
        margin,
        min_width,
        min_height,
        visibility,
    }
}

/// Build a group from a scroll container element.
fn group_from_node(node: &Node, axis: Axis, issues: &mut Vec<Issue>) -> Group {
    let id = id_of(&node.attrs);
    let width = length_attr(
        &node.attrs,
        "layout_width",
        Length::MatchParent,
        issues,
        &id,
    );
    let height = length_attr(
        &node.attrs,
        "layout_height",
        Length::MatchParent,
        issues,
        &id,
    );
    let mut padding = Insets::default();
    inset_attrs(&node.attrs, "android:padding", &mut padding, issues, &id);
    let fill_viewport = bool_attr(&node.attrs, "fillViewport", false, issues, &id);
    let clip_to_padding = bool_attr(&node.attrs, "clipToPadding", true, issues, &id);
    let scrollbars = scrollbars_attr(&node.attrs, axis, issues, &id);
    let fade_scrollbars = bool_attr(&node.attrs, "fadeScrollbars", false, issues, &id);
    let over_scroll = over_scroll_attr(&node.attrs, issues, &id);
    let nested_default = local_name(&node.tag) == "NestedScrollView";
    let nested_scrolling = bool_attr(
        &node.attrs,
        "nestedScrollingEnabled",
        nested_default,
        issues,
        &id,
    );

    let mut child = None;
    let mut extra_children = 0;
    for element in &node.children {
        if child.is_none() {
            child = Some(child_from_node(element, issues));
        } else {
            extra_children += 1;
        }
    }
    if extra_children > 0 {
        push_issue(
            issues,
            Issue::new(
                IssueKind::MultipleChildren,
                id.clone(),
                format!(
                    "a scroll view holds one child; {} extra element(s) ignored",
                    extra_children
                ),
            ),
        );
    }
    if child.is_none() {
        push_issue(
            issues,
            Issue::new(
                IssueKind::NoChild,
                id.clone(),
                "scroll view without a child",
            ),
        );
    }

    Group {
        tag: node.tag.clone(),
        id,
        axis,
        width,
        height,
        padding,
        fill_viewport,
        clip_to_padding,
        scrollbars,
        fade_scrollbars,
        over_scroll,
        nested_scrolling,
        child,
        extra_children,
    }
}

/// Walk the tree, collecting a group for every scroll tag.
fn collect_groups(node: &Node, groups: &mut Vec<Group>, issues: &mut Vec<Issue>) {
    if let Some(axis) = Axis::from_tag(&node.tag) {
        groups.push(group_from_node(node, axis, issues));
    }
    for child in &node.children {
        collect_groups(child, groups, issues);
    }
}

// ---------------------------------------------------------------------------
// Solving
// ---------------------------------------------------------------------------

/// Look up the intrinsic size of a child id.
fn measurement_of(measurements: &[Measurement], id: Option<&str>) -> (f32, f32) {
    let Some(id) = id else {
        return (0.0, 0.0);
    };
    match measurements.iter().find(|measurement| measurement.id == id) {
        Some(measurement) => (
            finite_or_zero(measurement.width).max(0.0),
            finite_or_zero(measurement.height).max(0.0),
        ),
        None => (0.0, 0.0),
    }
}

/// Measure one scroll container inside a `container_width` x
/// `container_height` box.
///
/// `measurements` supplies the `wrap_content` sizes (missing entries measure
/// zero) and `options` carries the direction and the requested scroll offset.
/// The returned [`Solution`] has the placed child, the resolved offset, the
/// scroll range and any measurement issues. See the module docs for the rules.
pub fn solve(
    group: &Group,
    container_width: f32,
    container_height: f32,
    measurements: &[Measurement],
    options: &SolveOptions,
) -> Solution {
    let mut issues: Vec<Issue> = Vec::new();
    let width = finite_or_zero(container_width).max(0.0);
    let height = finite_or_zero(container_height).max(0.0);
    let viewport = Rect::new(0.0, 0.0, width, height);
    let (pad_left, pad_top, pad_right, pad_bottom) =
        sanitize_insets(group.padding.physical(options.direction));
    let content = Rect::new(
        pad_left,
        pad_top,
        (width - pad_right).max(pad_left),
        (height - pad_bottom).max(pad_top),
    );
    let clip = if group.clip_to_padding {
        content
    } else {
        viewport
    };
    let horizontal = group.axis.is_horizontal();

    let (pad_main_lead, pad_cross_lead) = if horizontal {
        (pad_left, pad_top)
    } else {
        (pad_top, pad_left)
    };
    let content_main = if horizontal {
        content.width()
    } else {
        content.height()
    };
    let content_cross = if horizontal {
        content.height()
    } else {
        content.width()
    };

    let mut child = None;
    let mut max_scroll_x = 0.0;
    let mut max_scroll_y = 0.0;
    let mut scroll_x = 0.0;
    let mut scroll_y = 0.0;

    if let Some(view) = group.child.as_ref() {
        if !view.visibility.is_gone() {
            let (margin_left, margin_top, margin_right, margin_bottom) =
                sanitize_insets(view.margin.physical(options.direction));
            let (margin_main_lead, margin_main_trail, margin_cross_lead, margin_cross_trail) =
                if horizontal {
                    (margin_left, margin_right, margin_top, margin_bottom)
                } else {
                    (margin_top, margin_bottom, margin_left, margin_right)
                };
            let (intrinsic_width, intrinsic_height) =
                measurement_of(measurements, view.id.as_deref());
            let (main_length, cross_length) = if horizontal {
                (view.width, view.height)
            } else {
                (view.height, view.width)
            };
            let intrinsic_main = if horizontal {
                intrinsic_width
            } else {
                intrinsic_height
            };
            let intrinsic_cross = if horizontal {
                intrinsic_height
            } else {
                intrinsic_width
            };
            let main_margins = margin_main_lead + margin_main_trail;
            let cross_margins = margin_cross_lead + margin_cross_trail;

            let mut measured_main = match main_length {
                Length::Fixed(value) => {
                    if value < 0.0 {
                        push_issue(
                            &mut issues,
                            Issue::new(
                                IssueKind::InvalidLength,
                                view.id.clone(),
                                format!("negative layout size {}dp clamped to zero", value),
                            ),
                        );
                    }
                    value.max(0.0)
                }
                Length::WrapContent => intrinsic_main,
                Length::MatchParent => {
                    push_issue(
                        &mut issues,
                        Issue::new(
                            IssueKind::MatchParentOnScrollAxis,
                            view.id.clone(),
                            "match_parent on the scroll axis is measured as wrap_content"
                                .to_string(),
                        ),
                    );
                    intrinsic_main
                }
            };
            let min_main = if horizontal {
                view.min_width
            } else {
                view.min_height
            };
            measured_main = measured_main.max(min_main);

            let min_cross = if horizontal {
                view.min_height
            } else {
                view.min_width
            };
            let measured_cross = match cross_length {
                Length::Fixed(value) => value.max(0.0),
                Length::MatchParent => (content_cross - cross_margins).max(0.0),
                Length::WrapContent => {
                    intrinsic_cross.min((content_cross - cross_margins).max(0.0))
                }
            }
            .max(min_cross);

            let fill_applied = group.fill_viewport && measured_main < content_main;
            if fill_applied {
                measured_main = content_main;
            }

            let max_scroll = (measured_main + main_margins - content_main).max(0.0);
            let requested = if horizontal {
                options.scroll_x
            } else {
                options.scroll_y
            };
            let scroll = clamp_scroll(requested, max_scroll);

            let main_origin = pad_main_lead + margin_main_lead - scroll;
            let cross_origin = pad_cross_lead + margin_cross_lead;
            let rect = if horizontal {
                Rect::new(
                    main_origin,
                    cross_origin,
                    main_origin + measured_main,
                    cross_origin + measured_cross,
                )
            } else {
                Rect::new(
                    cross_origin,
                    main_origin,
                    cross_origin + measured_cross,
                    main_origin + measured_main,
                )
            };
            let visible = rect.intersect(clip);
            child = Some(Placement {
                tag: view.tag.clone(),
                id: view.id.clone(),
                rect,
                visible,
                measured_width: if horizontal {
                    measured_main
                } else {
                    measured_cross
                },
                measured_height: if horizontal {
                    measured_cross
                } else {
                    measured_main
                },
                visibility: view.visibility,
                fill_applied,
            });
            if horizontal {
                max_scroll_x = max_scroll;
                scroll_x = scroll;
            } else {
                max_scroll_y = max_scroll;
                scroll_y = scroll;
            }
        }
    }

    Solution {
        axis: group.axis,
        viewport,
        content,
        clip,
        child,
        scroll_x,
        scroll_y,
        max_scroll_x,
        max_scroll_y,
        issues,
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    fn one_group(xml: &str) -> Group {
        let layout = parse(xml);
        assert!(
            layout.issues.is_empty(),
            "unexpected issues: {:?}",
            layout.issues
        );
        assert_eq!(layout.groups.len(), 1, "expected one group");
        layout.groups.into_iter().next().unwrap()
    }

    fn solved(
        xml: &str,
        width: f32,
        height: f32,
        measurements: &[Measurement],
        scroll: (f32, f32),
    ) -> Solution {
        let layout = parse(xml);
        assert_eq!(layout.groups.len(), 1, "issues: {:?}", layout.issues);
        let options = SolveOptions {
            direction: Direction::Ltr,
            scroll_x: scroll.0,
            scroll_y: scroll.1,
        };
        solve(&layout.groups[0], width, height, measurements, &options)
    }

    // -- parsing ----------------------------------------------------------

    #[test]
    fn parses_scroll_view_with_child() {
        let xml = r#"
<ScrollView xmlns:android="http://schemas.android.com/apk/res/android"
    android:id="@+id/root"
    android:layout_width="match_parent"
    android:layout_height="match_parent">
    <TextView
        android:id="@+id/title"
        android:layout_width="match_parent"
        android:layout_height="wrap_content" />
</ScrollView>"#;
        let layout = parse(xml);
        assert!(layout.issues.is_empty(), "{:?}", layout.issues);
        assert_eq!(layout.groups.len(), 1);
        let group = &layout.groups[0];
        assert_eq!(group.id.as_deref(), Some("root"));
        assert_eq!(group.tag, "ScrollView");
        assert_eq!(group.axis, Axis::Vertical);
        assert_eq!(group.width, Length::MatchParent);
        assert_eq!(group.height, Length::MatchParent);
        assert!(group.fill_viewport == false);
        assert!(group.clip_to_padding);
        assert_eq!(group.extra_children, 0);
        let child = group.child.as_ref().unwrap();
        assert_eq!(child.id.as_deref(), Some("title"));
        assert_eq!(child.tag, "TextView");
        assert_eq!(child.width, Length::MatchParent);
        assert_eq!(child.height, Length::WrapContent);
    }

    #[test]
    fn horizontal_scroll_view_uses_width() {
        let group = one_group(
            r#"<HorizontalScrollView><View android:layout_width="match_parent" /></HorizontalScrollView>"#,
        );
        assert_eq!(group.axis, Axis::Horizontal);
        assert!(group.is_horizontal());
        assert!(group.scrollbars.horizontal);
        assert!(!group.scrollbars.vertical);
        assert!(!group.nested_scrolling);
    }

    #[test]
    fn nested_scroll_view_enables_nested_scrolling() {
        let group = one_group(
            r#"<androidx.core.widget.NestedScrollView><View /></androidx.core.widget.NestedScrollView>"#,
        );
        assert_eq!(group.axis, Axis::Vertical);
        assert_eq!(group.tag, "androidx.core.widget.NestedScrollView");
        assert!(group.nested_scrolling);
        assert_eq!(group.scrollbars, Scrollbars::for_axis(Axis::Vertical));
    }

    #[test]
    fn nested_groups_keep_document_order() {
        let xml = r#"<ScrollView android:id="@+id/outer">
            <ScrollView android:id="@+id/inner">
                <View android:id="@+id/leaf" />
            </ScrollView>
        </ScrollView>"#;
        let layout = parse(xml);
        assert_eq!(layout.groups.len(), 2);
        assert_eq!(layout.groups[0].id.as_deref(), Some("outer"));
        assert_eq!(
            layout.groups[0].child.as_ref().unwrap().id.as_deref(),
            Some("inner")
        );
        assert_eq!(layout.groups[1].id.as_deref(), Some("inner"));
        assert_eq!(
            layout.groups[1].child.as_ref().unwrap().id.as_deref(),
            Some("leaf")
        );
    }

    #[test]
    fn multiple_children_are_reported() {
        let layout = parse(
            r#"<ScrollView><View android:id="@+id/a" /><View android:id="@+id/b" /></ScrollView>"#,
        );
        assert_eq!(
            layout.groups[0].child.as_ref().unwrap().id.as_deref(),
            Some("a")
        );
        assert_eq!(layout.groups[0].extra_children, 1);
        assert!(layout
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::MultipleChildren));
    }

    #[test]
    fn missing_child_is_reported() {
        let layout = parse("<ScrollView />");
        assert_eq!(layout.groups.len(), 1);
        assert!(layout.groups[0].child.is_none());
        assert!(layout
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::NoChild));
    }

    #[test]
    fn unclosed_tags_are_tolerated() {
        let layout = parse("<ScrollView><TextView>");
        assert_eq!(layout.groups.len(), 1);
        assert_eq!(layout.groups[0].child.as_ref().unwrap().tag, "TextView");
    }

    #[test]
    fn stray_close_tag_is_ignored() {
        let layout = parse("</ScrollView>");
        assert!(layout.groups.is_empty());
        assert!(layout.issues.is_empty());
    }

    #[test]
    fn malformed_input_never_panics() {
        let samples = [
            "",
            "<",
            "<<<",
            "<ScrollView",
            "<ScrollView android:",
            "<ScrollView android:id=>",
            "<!-- unterminated",
            "<![CDATA[ unterminated",
            "<?xml",
            "<!DOCTYPE",
            "<ScrollView></Wrong>",
            "<ScrollView><View></ScrollView>",
            "<ScrollView android:id=\"unterminated",
            "\u{1F600}<ScrollView/>",
            "<ScrollView><ScrollView>",
        ];
        for sample in samples {
            let layout = parse(sample);
            let _ = layout.groups.len();
            let _ = layout.issues.len();
            let _ = layout.is_empty();
            for group in &layout.groups {
                let solution = solve(group, 320.0, 480.0, &[], &SolveOptions::default());
                let _ = solution.placement();
            }
        }
    }

    #[test]
    fn deep_nesting_is_flattened_not_fatal() {
        let deep = format!(
            "{}{}",
            "<ScrollView>".repeat(400),
            "</ScrollView>".repeat(400)
        );
        let layout = parse(&deep);
        assert!(layout
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::TooDeep));
        assert!(!layout.groups.is_empty());
    }

    #[test]
    fn decodes_xml_entities() {
        assert_eq!(
            decode_entities("a &amp; b &lt;c&gt; &quot;d&quot; &apos;e&apos;"),
            "a & b <c> \"d\" 'e'"
        );
        assert_eq!(decode_entities("&#65;&#x1F600;"), "A\u{1F600}");
        assert_eq!(decode_entities("&unknown; &"), "&unknown; &");
        assert_eq!(decode_entities("plain"), "plain");
        assert_eq!(escape_attribute("a<b>&\"'"), "a&lt;b&gt;&amp;&quot;&apos;");
    }

    #[test]
    fn parses_layout_lengths() {
        assert_eq!(Length::parse("16dp"), Some(Length::Fixed(16.0)));
        assert_eq!(Length::parse("1.5dip"), Some(Length::Fixed(1.5)));
        assert_eq!(Length::parse("match_parent"), Some(Length::MatchParent));
        assert_eq!(Length::parse("fill_parent"), Some(Length::MatchParent));
        assert_eq!(Length::parse("wrap_content"), Some(Length::WrapContent));
        assert_eq!(Length::parse("8"), Some(Length::Fixed(8.0)));
        assert_eq!(Length::parse("12sp"), None);
        assert_eq!(Length::parse("16px"), None);
        assert_eq!(Length::parse(""), None);
    }

    #[test]
    fn parses_dp_units() {
        assert_eq!(parse_dp("16dp"), Some(16.0));
        assert_eq!(parse_dp("16dip"), Some(16.0));
        assert_eq!(parse_dp(" 8 "), Some(8.0));
        assert_eq!(parse_dp("-4dp"), Some(-4.0));
        assert_eq!(parse_dp("16sp"), None);
        assert_eq!(parse_dp("px"), None);
        assert_eq!(parse_dp("NaN"), None);
        assert_eq!(parse_dp("inf"), None);
    }

    #[test]
    fn invalid_lengths_fall_back_and_report() {
        let layout = parse(
            r#"<ScrollView android:layout_width="wide"><View android:layout_height="tall" /></ScrollView>"#,
        );
        assert_eq!(layout.groups[0].width, Length::MatchParent);
        assert_eq!(
            layout.groups[0].child.as_ref().unwrap().height,
            Length::WrapContent
        );
        assert_eq!(
            layout
                .issues
                .iter()
                .filter(|issue| issue.kind == IssueKind::InvalidLength)
                .count(),
            2
        );
    }

    #[test]
    fn padding_resolves_direction() {
        let group = one_group(
            r#"<ScrollView android:padding="8dp" android:paddingStart="4dp" android:paddingEnd="12dp" android:paddingTop="2dp"><View /></ScrollView>"#,
        );
        assert_eq!(group.padding.physical(Direction::Ltr), (4.0, 2.0, 12.0, 8.0));
        assert_eq!(group.padding.physical(Direction::Rtl), (12.0, 2.0, 4.0, 8.0));
        assert_eq!(group.content_width(360.0, Direction::Ltr), 344.0);
        assert_eq!(group.content_height(640.0), 630.0);
    }

    #[test]
    fn invalid_padding_is_reported() {
        let layout = parse(r#"<ScrollView android:padding="wide"><View /></ScrollView>"#);
        assert!(layout
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::InvalidInset));
        assert_eq!(layout.groups[0].padding, Insets::default());
    }

    #[test]
    fn unknown_inset_suffix_is_rejected() {
        let mut insets = Insets::default();
        assert!(insets.set("Mode", "1").is_err());
        assert_eq!(insets, Insets::default());
    }

    #[test]
    fn tools_attributes_are_ignored() {
        let group = one_group(
            r#"<ScrollView xmlns:tools="http://schemas.android.com/tools" tools:fillViewport="true" android:fillViewport="false"><View /></ScrollView>"#,
        );
        assert!(!group.fill_viewport);
    }

    #[test]
    fn scrollbars_and_over_scroll_parse() {
        assert_eq!(Scrollbars::parse("none"), Some(Scrollbars::none()));
        assert_eq!(
            Scrollbars::parse("vertical|horizontal"),
            Some(Scrollbars {
                vertical: true,
                horizontal: true
            })
        );
        assert_eq!(Scrollbars::parse("diagonal"), None);
        assert_eq!(OverScrollMode::parse("always"), Some(OverScrollMode::Always));
        assert_eq!(OverScrollMode::parse("sometimes"), None);
        let group = one_group(
            r#"<ScrollView android:scrollbars="none" android:overScrollMode="never"><View /></ScrollView>"#,
        );
        assert!(group.scrollbars.is_none());
        assert_eq!(group.over_scroll, OverScrollMode::Never);
    }

    #[test]
    fn xml_values_round_trip() {
        assert_eq!(Length::Fixed(12.0).xml(), "12dp");
        assert_eq!(Length::MatchParent.xml(), "match_parent");
        assert_eq!(Length::WrapContent.xml(), "wrap_content");
        assert_eq!(Visibility::Gone.xml(), "gone");
        assert_eq!(
            Scrollbars {
                vertical: true,
                horizontal: true
            }
            .xml(),
            "vertical|horizontal"
        );
        assert_eq!(OverScrollMode::IfContentScrolls.xml(), "ifContentScrolls");
        assert_eq!(trim_number(8.0), "8");
        assert_eq!(trim_number(f32::NAN), "0");
        assert_eq!(normalize_id("@+id/title"), Some("title".to_string()));
        assert_eq!(normalize_id("@id/title"), Some("title".to_string()));
        assert_eq!(normalize_id("title"), Some("title".to_string()));
        assert_eq!(normalize_id("@+id/"), None);
        assert_eq!(normalize_id("@android:id/list"), None);
    }

    // -- measuring --------------------------------------------------------

    #[test]
    fn fill_viewport_stretches_short_child() {
        let solution = solved(
            r#"<ScrollView android:fillViewport="true"><View android:id="@+id/c" android:layout_width="match_parent" android:layout_height="100dp" /></ScrollView>"#,
            360.0,
            640.0,
            &[Measurement::new("c", 200.0, 100.0)],
            (0.0, 0.0),
        );
        let placement = solution.placement().unwrap();
        assert_eq!(placement.measured_height, 640.0);
        assert!(placement.fill_applied);
        assert_eq!(solution.max_scroll_y, 0.0);
        assert!(!solution.can_scroll_y());
    }

    #[test]
    fn fill_viewport_does_not_shrink_tall_child() {
        let solution = solved(
            r#"<ScrollView android:fillViewport="true"><View android:id="@+id/c" android:layout_height="800dp" /></ScrollView>"#,
            360.0,
            640.0,
            &[Measurement::new("c", 100.0, 800.0)],
            (0.0, 0.0),
        );
        let placement = solution.placement().unwrap();
        assert_eq!(placement.measured_height, 800.0);
        assert!(!placement.fill_applied);
        assert_eq!(solution.max_scroll_y, 160.0);
    }

    #[test]
    fn fill_viewport_respects_padding() {
        let solution = solved(
            r#"<ScrollView android:fillViewport="true" android:padding="20dp"><View android:id="@+id/c" android:layout_height="100dp" /></ScrollView>"#,
            360.0,
            640.0,
            &[Measurement::new("c", 100.0, 100.0)],
            (0.0, 0.0),
        );
        assert_eq!(solution.placement().unwrap().measured_height, 600.0);
        assert_eq!(solution.max_scroll_y, 0.0);
    }

    #[test]
    fn wrap_content_uses_measurement() {
        let solution = solved(
            r#"<ScrollView><View android:id="@+id/c" android:layout_height="wrap_content" /></ScrollView>"#,
            360.0,
            640.0,
            &[Measurement::new("c", 100.0, 700.0)],
            (0.0, 0.0),
        );
        let placement = solution.placement().unwrap();
        assert_eq!(placement.measured_height, 700.0);
        assert_eq!(placement.measured_width, 100.0);
        assert_eq!(solution.max_scroll_y, 60.0);
    }

    #[test]
    fn match_parent_on_scroll_axis_reports_issue() {
        let solution = solved(
            r#"<ScrollView><View android:id="@+id/c" android:layout_height="match_parent" /></ScrollView>"#,
            360.0,
            640.0,
            &[Measurement::new("c", 200.0, 500.0)],
            (0.0, 0.0),
        );
        assert_eq!(solution.placement().unwrap().measured_height, 500.0);
        assert!(solution
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::MatchParentOnScrollAxis));
    }

    #[test]
    fn min_size_is_applied() {
        let solution = solved(
            r#"<ScrollView><View android:id="@+id/c" android:minHeight="200dp" android:layout_height="wrap_content" /></ScrollView>"#,
            360.0,
            640.0,
            &[Measurement::new("c", 50.0, 50.0)],
            (0.0, 0.0),
        );
        assert_eq!(solution.placement().unwrap().measured_height, 200.0);
    }

    #[test]
    fn negative_fixed_length_is_clamped() {
        let solution = solved(
            r#"<ScrollView><View android:id="@+id/c" android:layout_height="-10dp" /></ScrollView>"#,
            360.0,
            640.0,
            &[],
            (0.0, 0.0),
        );
        assert_eq!(solution.placement().unwrap().measured_height, 0.0);
        assert!(solution
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::InvalidLength));
    }

    #[test]
    fn cross_axis_match_parent_fills_content() {
        let solution = solved(
            r#"<ScrollView android:padding="10dp"><View android:layout_width="match_parent" android:layout_height="50dp" /></ScrollView>"#,
            360.0,
            640.0,
            &[],
            (0.0, 0.0),
        );
        let rect = solution.rect().unwrap();
        assert_eq!(rect.left, 10.0);
        assert_eq!(rect.right, 350.0);
        assert_eq!(rect.width(), 340.0);
    }

    #[test]
    fn scroll_offset_moves_and_clips_child() {
        let solution = solved(
            r#"<ScrollView><View android:id="@+id/c" android:layout_width="match_parent" android:layout_height="800dp" /></ScrollView>"#,
            360.0,
            640.0,
            &[],
            (0.0, 100.0),
        );
        let placement = solution.placement().unwrap();
        assert_eq!(solution.max_scroll_y, 160.0);
        assert_eq!(solution.scroll_y, 100.0);
        assert_eq!(placement.rect.top, -100.0);
        assert_eq!(placement.rect.bottom, 700.0);
        assert_eq!(placement.visible, Rect::new(0.0, 0.0, 360.0, 640.0));
        assert_eq!(placement.visible_fraction(), 0.8);
        assert!(solution.clipped());
        assert!(!solution.at_end());
        assert!(solution.at_start() == false);
        assert!(close(solution.scroll_fraction(), 0.625));
    }

    #[test]
    fn scroll_offset_is_clamped() {
        let solution = solved(
            r#"<ScrollView><View android:layout_width="match_parent" android:layout_height="800dp" /></ScrollView>"#,
            360.0,
            640.0,
            &[],
            (0.0, 10_000.0),
        );
        assert_eq!(solution.scroll_y, 160.0);
        assert!(solution.at_end());
        assert_eq!(solution.rect().unwrap().top, -160.0);
        assert_eq!(solution.placement().unwrap().visible, Rect::new(0.0, 0.0, 360.0, 640.0));
        assert!(solution.clipped());
    }

    #[test]
    fn clip_to_padding_controls_visible_rect() {
        let xml = r#"<ScrollView android:padding="10dp" android:clipToPadding="true"><View android:id="@+id/c" android:layout_width="match_parent" android:layout_height="800dp" /></ScrollView>"#;
        let solution = solved(xml, 360.0, 640.0, &[], (0.0, 100.0));
        assert_eq!(solution.clip, Rect::new(10.0, 10.0, 350.0, 630.0));
        assert_eq!(
            solution.placement().unwrap().visible,
            Rect::new(10.0, 10.0, 350.0, 630.0)
        );

        let xml = r#"<ScrollView android:padding="10dp" android:clipToPadding="false"><View android:id="@+id/c" android:layout_width="match_parent" android:layout_height="800dp" /></ScrollView>"#;
        let solution = solved(xml, 360.0, 640.0, &[], (0.0, 100.0));
        assert_eq!(solution.clip, Rect::new(0.0, 0.0, 360.0, 640.0));
        assert_eq!(
            solution.placement().unwrap().visible,
            Rect::new(10.0, 0.0, 350.0, 640.0)
        );
    }

    #[test]
    fn horizontal_scroll_uses_width() {
        let solution = solved(
            r#"<HorizontalScrollView><View android:id="@+id/c" android:layout_width="1000dp" android:layout_height="match_parent" /></HorizontalScrollView>"#,
            640.0,
            360.0,
            &[],
            (50.0, 50.0),
        );
        assert_eq!(solution.max_scroll_x, 360.0);
        assert_eq!(solution.scroll_x, 50.0);
        assert_eq!(solution.scroll_y, 0.0);
        assert_eq!(solution.rect().unwrap(), Rect::new(-50.0, 0.0, 950.0, 360.0));
    }

    #[test]
    fn gone_child_is_not_placed() {
        let solution = solved(
            r#"<ScrollView><View android:id="@+id/c" android:visibility="gone" android:layout_height="800dp" /></ScrollView>"#,
            360.0,
            640.0,
            &[],
            (0.0, 100.0),
        );
        assert!(solution.placement().is_none());
        assert_eq!(solution.max_scroll_y, 0.0);
        assert_eq!(solution.scroll_y, 0.0);
    }

    #[test]
    fn invisible_child_is_placed_but_flagged() {
        let solution = solved(
            r#"<ScrollView><View android:id="@+id/c" android:visibility="invisible" android:layout_height="100dp" /></ScrollView>"#,
            360.0,
            640.0,
            &[],
            (0.0, 0.0),
        );
        let placement = solution.placement().unwrap();
        assert_eq!(placement.visibility, Visibility::Invisible);
        assert_eq!(placement.measured_height, 100.0);
    }

    #[test]
    fn invalid_visibility_falls_back() {
        let layout = parse(
            r#"<ScrollView><View android:visibility="hidden" /></ScrollView>"#,
        );
        assert_eq!(
            layout.groups[0].child.as_ref().unwrap().visibility,
            Visibility::Visible
        );
        assert!(layout
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::InvalidValue));
    }

    #[test]
    fn non_finite_inputs_are_sanitized() {
        let solution = solved(
            r#"<ScrollView><View android:id="@+id/c" android:layout_height="wrap_content" /></ScrollView>"#,
            f32::NAN,
            f32::INFINITY,
            &[Measurement::new("c", f32::NAN, f32::INFINITY)],
            (f32::NAN, f32::NAN),
        );
        assert!(solution.viewport.width().is_finite());
        assert!(solution.viewport.height().is_finite());
        assert_eq!(solution.viewport.width(), 0.0);
        assert_eq!(solution.viewport.height(), 0.0);
        assert_eq!(solution.scroll_x, 0.0);
        assert_eq!(solution.scroll_y, 0.0);
        assert_eq!(solution.max_scroll_x, 0.0);
        assert_eq!(solution.max_scroll_y, 0.0);
        assert!(solution.rect().unwrap().width().is_finite());
    }

    #[test]
    fn no_child_solves_empty() {
        let layout = parse("<ScrollView />");
        let solution = solve(
            &layout.groups[0],
            320.0,
            480.0,
            &[],
            &SolveOptions::default(),
        );
        assert!(solution.placement().is_none());
        assert!(!solution.can_scroll());
        assert!(solution.at_start());
        assert!(solution.at_end());
        assert_eq!(solution.scroll_fraction(), 0.0);
    }

    // -- utilities --------------------------------------------------------

    #[test]
    fn rect_operations() {
        let a = Rect::new(0.0, 0.0, 10.0, 10.0);
        let b = Rect::new(5.0, 5.0, 20.0, 20.0);
        assert_eq!(a.intersect(b), Rect::new(5.0, 5.0, 10.0, 10.0));
        assert!(a.intersect(Rect::new(20.0, 20.0, 30.0, 30.0)).is_empty());
        assert!(a.contains(0.0, 0.0));
        assert!(!a.contains(10.0, 10.0));
        assert_eq!(a.offset(2.0, 3.0), Rect::new(2.0, 3.0, 12.0, 13.0));
        assert_eq!(a.area(), 100.0);
        assert_eq!(a.center_x(), 5.0);
        assert_eq!(a.center_y(), 5.0);
    }

    #[test]
    fn scroll_state_clamps_and_consumes() {
        let mut state = ScrollState::new(100.0, 50.0);
        assert_eq!(state.scroll_by(0.0, -10.0), (0.0, 0.0));
        assert_eq!(state.scroll_by(0.0, 20.0), (0.0, 20.0));
        assert!(close(state.fraction_y(), 0.4));
        assert_eq!(state.scroll_by(0.0, 100.0), (0.0, 30.0));
        assert!(!state.at_end());
        assert_eq!(state.scroll_by(10.0, 0.0), (10.0, 0.0));
        assert!(close(state.fraction_x(), 0.1));
        assert_eq!(state.scroll_by(0.0, f32::NAN), (0.0, 0.0));
        state.scroll_to(100.0, 50.0);
        assert!(state.at_end());
        state.scroll_to(-5.0, -5.0);
        assert!(state.at_start());
        assert_eq!(state.offset(Axis::Horizontal), 0.0);
        assert_eq!(state.max_offset(Axis::Vertical), 50.0);
        state.set_offset(Axis::Vertical, 25.0);
        assert_eq!(state.offset(Axis::Vertical), 25.0);
    }

    #[test]
    fn reveal_brings_a_span_into_view() {
        let mut state = ScrollState::new(0.0, 400.0);
        assert_eq!(state.reveal(Axis::Vertical, 300.0, 350.0, 100.0), 250.0);
        assert_eq!(state.reveal(Axis::Vertical, 50.0, 80.0, 100.0), 50.0);
        assert_eq!(state.reveal(Axis::Vertical, 0.0, 20.0, 100.0), 0.0);
        assert_eq!(state.reveal(Axis::Vertical, 50.0, 80.0, 100.0), 0.0);
        assert_eq!(state.reveal(Axis::Horizontal, 10.0, 20.0, 100.0), 0.0);
        assert_eq!(state.reveal(Axis::Vertical, f32::NAN, 20.0, 100.0), 0.0);
    }

    #[test]
    fn layout_helpers() {
        let layout = parse(r#"<ScrollView android:id="@+id/root"><View /></ScrollView>"#);
        assert!(!layout.is_empty());
        assert_eq!(
            layout.group_by_id("@+id/root").unwrap().id.as_deref(),
            Some("root")
        );
        assert_eq!(layout.group_by_id("root").unwrap().id.as_deref(), Some("root"));
        assert!(layout.group_by_id("missing").is_none());
        assert_eq!(layout.group(0).unwrap().axis, Axis::Vertical);
        assert!(layout.group(1).is_none());
    }

    #[test]
    fn realistic_activity_layout() {
        let xml = r#"
<ScrollView xmlns:android="http://schemas.android.com/apk/res/android"
    android:id="@+id/scroll"
    android:layout_width="match_parent"
    android:layout_height="match_parent"
    android:fillViewport="true"
    android:paddingHorizontal="16dp"
    android:clipToPadding="true">
    <LinearLayout
        android:id="@+id/content"
        android:layout_width="match_parent"
        android:layout_height="wrap_content"
        android:orientation="vertical" />
</ScrollView>"#;
        let layout = parse(xml);
        assert!(layout.issues.is_empty(), "{:?}", layout.issues);
        let measurements = [Measurement::new("content", 328.0, 1200.0)];
        let solution = solve(
            &layout.groups[0],
            360.0,
            640.0,
            &measurements,
            &SolveOptions::default(),
        );
        let placement = solution.placement().unwrap();
        assert_eq!(placement.measured_width, 328.0);
        assert_eq!(placement.measured_height, 1200.0);
        assert_eq!(solution.max_scroll_y, 560.0);
        assert!(solution.can_scroll_y());
        assert_eq!(solution.scroll_fraction(), 0.0);
        assert_eq!(solution.clip, Rect::new(16.0, 0.0, 344.0, 640.0));

        let mut state = ScrollState::from_solution(&solution);
        assert_eq!(state.scroll_by(0.0, 560.0), (0.0, 560.0));
        assert!(state.at_end());
        assert_eq!(state.reveal(Axis::Vertical, 0.0, 100.0, 640.0), 0.0);
    }

    #[test]
    fn two_roots_are_independent_groups() {
        let layout = parse(
            r#"<ScrollView android:id="@+id/a"><View /></ScrollView>
               <HorizontalScrollView android:id="@+id/b"><View /></HorizontalScrollView>"#,
        );
        assert_eq!(layout.groups.len(), 2);
        assert_eq!(layout.groups[0].axis, Axis::Vertical);
        assert_eq!(layout.groups[1].axis, Axis::Horizontal);
    }
}
