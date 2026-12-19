//! FrameLayout measurement and placement rules for the layout editor
//! (catalog RS-121).
//!
//! `FrameLayout` is the simplest and most nested Android `ViewGroup`: every
//! child is stacked in the same box and later children draw over earlier ones.
//! The design surface still has to reproduce the platform's measuring and
//! layout rules exactly, because a `FrameLayout` is the usual root of a screen
//! and the container of fragments, overlays and `include`d layouts. This module
//! is the headless half: it parses the rules out of layout XML, keeps an
//! editable model and solves the children into concrete rectangles.
//!
//! Everything is `std`-only and free of crate references, so the file compiles
//! and tests on its own as a crate root.
//!
//! # 1. Layout XML subset
//!
//! [`parse`] is a tolerant XML reader. Comments, CDATA sections, declarations,
//! processing instructions, single or double quotes, unquoted attribute values,
//! valueless attributes, self-closing tags and unclosed tags are all accepted.
//! Every element whose local name is `FrameLayout` (`FrameLayout`,
//! `android.widget.FrameLayout`, ...) starts a [`Group`]; its direct element
//! children become [`Child`] entries. A nested FrameLayout is both a child of
//! its parent group and a group of its own. Malformed input is reported as an
//! [`Issue`], never a panic, and nesting deeper than [`MAX_XML_DEPTH`] is
//! reported and ignored.
//!
//! Attributes may be written with the `android:` prefix or without a prefix
//! (`android:layout_width` and `layout_width` are the same rule). Attributes
//! from other namespaces (`app:`, `tools:`, `xmlns:`) are ignored.
//!
//! # 2. Container attributes
//!
//! ```text
//! android:id="@+id/root"                     group id
//! android:measureAllChildren="true"          measure and lay out gone children too
//! android:foreground="@drawable/bg"          foreground drawable reference
//! android:foregroundGravity="fill"           where the foreground is drawn
//! android:foregroundInsidePadding="true"     draw the foreground inside the padding
//! android:padding="8dp"                     padding*, also Start/End/Left/...
//! ```
//!
//! The foreground's intrinsic size and drawable padding are not derivable from
//! XML, so a renderer supplies them through [`Foreground`].
//!
//! # 3. Child attributes
//!
//! ```text
//! android:id="@+id/title"                    view id (@+id/, @id/ or bare)
//! android:layout_width="48dp"               match_parent | wrap_content | Ndp
//! android:layout_height="wrap_content"      (same grammar)
//! android:layout_gravity="center"            gravity inside the parent box
//! android:layout_margin="8dp"               all four sides
//! android:layout_marginStart="4dp"          start/end are direction-aware
//! android:layout_marginHorizontal="2dp"     left+right / top+bottom
//! android:visibility="gone"                visible | invisible | gone
//! ```
//!
//! Lengths accept `dp`, `dip` and bare numbers only; other units are reported as
//! invalid instead of being silently reinterpreted.
//!
//! # 4. Measuring
//!
//! [`solve`] measures one group inside an available box. The box is the parent
//! constraint described by [`SolveOptions`]: `Exactly` means the FrameLayout
//! itself is `match_parent` on that axis, `AtMost` means it is
//! `wrap_content`.
//!
//! - Each child's available box is the container minus the effective padding
//!   and its own margins.
//! - A fixed length is used exactly as written, so it may overflow.
//!   `wrap_content` uses the [`Measurement`] supplied by the renderer, clamped
//!   to the available box. `match_parent` uses the whole available box.
//! - The wanted size is the largest child extent (plus margins) plus padding,
//!   raised to the foreground's intrinsic size.
//! - With [`SpecMode::Exactly`] the frame is the container; with
//!   [`SpecMode::AtMost`] it is the wanted size clamped to the container.
//! - A `gone` child is skipped unless `measureAllChildren` is set; an
//!   `invisible` child keeps its space.
//!
//! # 5. Placing
//!
//! Children are placed in document order (the z-order), inside the content
//! box, following `FrameLayout.onLayout`:
//!
//! - The default child gravity is `top|start`.
//! - `center_horizontal` centres and offsets by `left margin - right margin`;
//!   `right` pins to the right edge minus the right margin; everything else
//!   (including `fill`) pins to the left edge plus the left margin.
//! - Vertically `center_vertical` centres with `top margin - bottom margin`,
//!   `bottom` pins to the bottom minus the bottom margin, everything else pins
//!   to the top plus the top margin.
//! - `start`/`end` resolve against [`Direction`]: in LTR `start` is the left
//!   edge, in RTL it is the right one. Physical `left`/`right` stay physical.
//!
//! A child that ends up outside the frame is still placed, and reported as
//! [`IssueKind::ChildOverflow`].

/// Most issues kept per document or solution; further issues are dropped.
pub const MAX_ISSUES: usize = 200;

/// Deepest XML nesting kept; deeper elements are reported and ignored.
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
    fn default() -> Self {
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

    /// Whether the child is `gone` (takes no space by default).
    pub fn is_gone(self) -> bool {
        self == Visibility::Gone
    }

    /// Whether the child occupies space in the layout.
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
// Lengths and margins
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
/// Physical units (`px`, `sp`, `pt`, `in`, `mm`) are rejected because turning
/// them into dp needs the display density, which is another module's job.
pub fn parse_dp(value: &str) -> Option<f32> {
    let text = value.trim();
    if text.is_empty() {
        return None;
    }
    let (number, unit) = match text.find(|character: char| character.is_ascii_alphabetic()) {
        Some(index) => (&text[..index], &text[index..]),
        None => (text, ""),
    };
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

/// One side of a rectangle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// Left edge.
    Left,
    /// Top edge.
    Top,
    /// Right edge.
    Right,
    /// Bottom edge.
    Bottom,
}

/// Margins or padding: physical sides plus optional direction-aware ones.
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
    /// Apply one `android:...margin`/`padding` suffix (`""`, `Left`, `Start`,
    /// `Horizontal`, ...) with a raw attribute value.
    pub fn set(&mut self, suffix: &str, value: &str) -> Result<(), String> {
        let parsed =
            parse_dp(value).ok_or_else(|| format!("{:?} is not a dp length", value.trim()))?;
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

    /// One physical edge in the given direction.
    pub fn edge(&self, side: Side, direction: Direction) -> f32 {
        match side {
            Side::Left => {
                if direction.is_rtl() {
                    self.left
                } else {
                    self.start.unwrap_or(self.left)
                }
            }
            Side::Right => {
                if direction.is_rtl() {
                    self.end.unwrap_or(self.right)
                } else {
                    self.right
                }
            }
            Side::Top => self.top,
            Side::Bottom => self.bottom,
        }
    }

    /// Physical `(left, top, right, bottom)` after resolving start/end.
    pub fn physical(&self, direction: Direction) -> (f32, f32, f32, f32) {
        if direction.is_rtl() {
            (
                self.end.unwrap_or(self.left),
                self.top,
                self.start.unwrap_or(self.right),
                self.bottom,
            )
        } else {
            (
                self.start.unwrap_or(self.left),
                self.top,
                self.end.unwrap_or(self.right),
                self.bottom,
            )
        }
    }

    /// Horizontal `(left, right)` insets after resolving start/end.
    pub fn horizontal(&self, direction: Direction) -> (f32, f32) {
        let (left, _, right, _) = self.physical(direction);
        (left, right)
    }

    /// Vertical `(top, bottom)` insets.
    pub fn vertical(&self) -> (f32, f32) {
        (self.top, self.bottom)
    }

    /// Whether every inset is zero or absent.
    pub fn is_zero(&self) -> bool {
        self.left == 0.0
            && self.top == 0.0
            && self.right == 0.0
            && self.bottom == 0.0
            && self.start.unwrap_or(0.0) == 0.0
            && self.end.unwrap_or(0.0) == 0.0
    }
}

// ---------------------------------------------------------------------------
// Gravity
// ---------------------------------------------------------------------------

/// Horizontal part of a resolved gravity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Horizontal {
    /// Pin to the left edge.
    Left,
    /// Pin to the right edge.
    Right,
    /// Centre horizontally.
    Center,
}

/// Vertical part of a resolved gravity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vertical {
    /// Pin to the top edge.
    Top,
    /// Pin to the bottom edge.
    Bottom,
    /// Centre vertically.
    Center,
}

/// Android gravity flags, optionally combined.
///
/// `start` and `end` are kept symbolic so [`Gravity::horizontal`] can resolve
/// them against the preview direction.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Gravity {
    bits: u16,
}

impl Gravity {
    /// Pin to the left edge.
    pub const LEFT: Gravity = Gravity { bits: 0x0001 };
    /// Pin to the right edge.
    pub const RIGHT: Gravity = Gravity { bits: 0x0002 };
    /// Pin to the top edge.
    pub const TOP: Gravity = Gravity { bits: 0x0004 };
    /// Pin to the bottom edge.
    pub const BOTTOM: Gravity = Gravity { bits: 0x0008 };
    /// Centre vertically.
    pub const CENTER_VERTICAL: Gravity = Gravity { bits: 0x0010 };
    /// Centre horizontally.
    pub const CENTER_HORIZONTAL: Gravity = Gravity { bits: 0x0020 };
    /// Centre on both axes (`center_horizontal|center_vertical`).
    pub const CENTER: Gravity = Gravity { bits: 0x0030 };
    /// Direction-aware leading edge.
    pub const START: Gravity = Gravity { bits: 0x0040 };
    /// Direction-aware trailing edge.
    pub const END: Gravity = Gravity { bits: 0x0080 };
    /// Stretch on both axes.
    pub const FILL: Gravity = Gravity { bits: 0x0100 };
    /// Stretch horizontally.
    pub const FILL_HORIZONTAL: Gravity = Gravity { bits: 0x0200 };
    /// Stretch vertically.
    pub const FILL_VERTICAL: Gravity = Gravity { bits: 0x0400 };

    /// The gravity FrameLayout gives a child that declares none: `top|start`.
    pub const TOP_START: Gravity = Gravity {
        bits: Gravity::TOP.bits | Gravity::START.bits,
    };

    /// Parse a `|`-separated gravity value.
    ///
    /// Known tokens are combined; unknown tokens are returned so the caller can
    /// report them. `clip_horizontal`/`clip_vertical` are accepted and ignored.
    pub fn parse(value: &str) -> (Gravity, Vec<String>) {
        let mut gravity = Gravity::default();
        let mut unknown = Vec::new();
        for token in value.split('|') {
            let token = token.trim();
            if token.is_empty() {
                continue;
            }
            let flag = match token {
                "left" => Gravity::LEFT,
                "right" => Gravity::RIGHT,
                "top" => Gravity::TOP,
                "bottom" => Gravity::BOTTOM,
                "center" => Gravity::CENTER,
                "center_horizontal" => Gravity::CENTER_HORIZONTAL,
                "center_vertical" => Gravity::CENTER_VERTICAL,
                "start" => Gravity::START,
                "end" => Gravity::END,
                "fill" => Gravity::FILL,
                "fill_horizontal" => Gravity::FILL_HORIZONTAL,
                "fill_vertical" => Gravity::FILL_VERTICAL,
                "clip_horizontal" | "clip_vertical" => continue,
                other => {
                    unknown.push(other.to_string());
                    continue;
                }
            };
            gravity = gravity.union(flag);
        }
        (gravity, unknown)
    }

    /// The attribute value for these flags.
    pub fn xml(self) -> String {
        let mut parts: Vec<&str> = Vec::new();
        if self.contains(Gravity::CENTER) {
            parts.push("center");
        } else {
            if self.contains(Gravity::CENTER_HORIZONTAL) {
                parts.push("center_horizontal");
            }
            if self.contains(Gravity::CENTER_VERTICAL) {
                parts.push("center_vertical");
            }
        }
        for (flag, name) in [
            (Gravity::LEFT, "left"),
            (Gravity::RIGHT, "right"),
            (Gravity::TOP, "top"),
            (Gravity::BOTTOM, "bottom"),
            (Gravity::START, "start"),
            (Gravity::END, "end"),
        ] {
            if self.contains(flag) {
                parts.push(name);
            }
        }
        if self.contains(Gravity::FILL) {
            parts.push("fill");
        } else {
            if self.contains(Gravity::FILL_HORIZONTAL) {
                parts.push("fill_horizontal");
            }
            if self.contains(Gravity::FILL_VERTICAL) {
                parts.push("fill_vertical");
            }
        }
        parts.join("|")
    }

    /// Whether no flag is set.
    pub fn is_empty(self) -> bool {
        self.bits == 0
    }

    /// Whether every flag of `other` is set.
    pub fn contains(self, other: Gravity) -> bool {
        self.bits & other.bits == other.bits
    }

    /// Both flag sets combined.
    pub fn union(self, other: Gravity) -> Gravity {
        Gravity {
            bits: self.bits | other.bits,
        }
    }

    /// Whether any horizontal positioning flag is set.
    pub fn has_horizontal(self) -> bool {
        self.bits
            & (Gravity::LEFT.bits
                | Gravity::RIGHT.bits
                | Gravity::START.bits
                | Gravity::END.bits
                | Gravity::CENTER_HORIZONTAL.bits
                | Gravity::FILL_HORIZONTAL.bits
                | Gravity::FILL.bits)
            != 0
    }

    /// Whether any vertical positioning flag is set.
    pub fn has_vertical(self) -> bool {
        self.bits
            & (Gravity::TOP.bits
                | Gravity::BOTTOM.bits
                | Gravity::CENTER_VERTICAL.bits
                | Gravity::FILL_VERTICAL.bits
                | Gravity::FILL.bits)
            != 0
    }

    /// Whether the box should be stretched horizontally.
    pub fn fills_horizontal(self) -> bool {
        self.contains(Gravity::FILL_HORIZONTAL) || self.contains(Gravity::FILL)
    }

    /// Whether the box should be stretched vertically.
    pub fn fills_vertical(self) -> bool {
        self.contains(Gravity::FILL_VERTICAL) || self.contains(Gravity::FILL)
    }

    /// Horizontal placement after resolving `start`/`end`.
    ///
    /// `center_horizontal` wins over a side. `fill` resolves to the left edge,
    /// matching the default branch of `FrameLayout.onLayout`.
    pub fn horizontal(self, direction: Direction) -> Horizontal {
        if self.contains(Gravity::CENTER_HORIZONTAL) {
            return Horizontal::Center;
        }
        let rtl = direction.is_rtl();
        let right = self.contains(Gravity::RIGHT)
            || (self.contains(Gravity::END) && !rtl)
            || (self.contains(Gravity::START) && rtl);
        if right {
            Horizontal::Right
        } else {
            Horizontal::Left
        }
    }

    /// Vertical placement.
    ///
    /// `center_vertical` wins over `bottom`, which wins over `top`.
    pub fn vertical(self) -> Vertical {
        if self.contains(Gravity::CENTER_VERTICAL) {
            Vertical::Center
        } else if self.contains(Gravity::BOTTOM) {
            Vertical::Bottom
        } else {
            Vertical::Top
        }
    }
}

impl std::ops::BitOr for Gravity {
    type Output = Gravity;

    fn bitor(self, other: Gravity) -> Gravity {
        self.union(other)
    }
}

// ---------------------------------------------------------------------------
// Rectangles
// ---------------------------------------------------------------------------

/// Axis-aligned rectangle in dp, in container coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    /// Left edge.
    pub left: f32,
    /// Top edge.
    pub top: f32,
    /// Right edge (may be smaller than `left` only if built that way).
    pub right: f32,
    /// Bottom edge.
    pub bottom: f32,
}

impl Rect {
    /// Build a rectangle from its edges.
    pub fn new(left: f32, top: f32, right: f32, bottom: f32) -> Rect {
        Rect {
            left: finite_or_zero(left),
            top: finite_or_zero(top),
            right: finite_or_zero(right),
            bottom: finite_or_zero(bottom),
        }
    }

    /// Width, clamped at zero.
    pub fn width(&self) -> f32 {
        (self.right - self.left).max(0.0)
    }

    /// Height, clamped at zero.
    pub fn height(&self) -> f32 {
        (self.bottom - self.top).max(0.0)
    }

    /// Whether the rectangle has no area.
    pub fn is_empty(&self) -> bool {
        self.width() == 0.0 || self.height() == 0.0
    }
}

// ---------------------------------------------------------------------------
// Foreground
// ---------------------------------------------------------------------------

/// The foreground drawable of a FrameLayout.
///
/// XML only names the drawable; the renderer knows its intrinsic size and
/// padding and can put them here. A default `Foreground` has zero size and no
/// reference.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Foreground {
    /// `@drawable/...` reference as written, when parsed from XML.
    pub reference: Option<String>,
    /// Intrinsic (minimum) width in dp.
    pub width: f32,
    /// Intrinsic (minimum) height in dp.
    pub height: f32,
    /// Drawable padding in dp.
    pub padding: Margins,
}

impl Foreground {
    /// A foreground with an intrinsic size and no reference or padding.
    pub fn new(width: f32, height: f32) -> Foreground {
        Foreground {
            reference: None,
            width: finite_or_zero(width).max(0.0),
            height: finite_or_zero(height).max(0.0),
            padding: Margins::default(),
        }
    }

    /// Attach a drawable reference.
    pub fn with_reference(mut self, reference: impl Into<String>) -> Foreground {
        self.reference = Some(reference.into());
        self
    }

    /// Attach drawable padding.
    pub fn with_padding(mut self, padding: Margins) -> Foreground {
        self.padding = padding;
        self
    }
}

// ---------------------------------------------------------------------------
// Children and groups
// ---------------------------------------------------------------------------

/// One direct child of a FrameLayout.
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
    /// `android:layout_gravity`; `None` means the FrameLayout default
    /// `top|start`.
    pub gravity: Option<Gravity>,
    /// `android:layout_margin*`.
    pub margins: Margins,
    /// `android:visibility`.
    pub visibility: Visibility,
}

impl Child {
    /// An empty child for `tag` (`wrap_content` on both axes, visible).
    pub fn new(tag: impl Into<String>) -> Child {
        Child {
            tag: tag.into(),
            id: None,
            width: Length::WrapContent,
            height: Length::WrapContent,
            gravity: None,
            margins: Margins::default(),
            visibility: Visibility::Visible,
        }
    }

    /// The gravity used to place this child: its own or `top|start`.
    pub fn effective_gravity(&self) -> Gravity {
        self.gravity.unwrap_or(Gravity::TOP_START)
    }
}

/// One FrameLayout container parsed from XML, with its direct children.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    /// Element name as written, e.g. `FrameLayout`.
    pub tag: String,
    /// `android:id` of the FrameLayout itself.
    pub id: Option<String>,
    /// `android:padding*`.
    pub padding: Margins,
    /// Foreground drawable, when declared.
    pub foreground: Option<Foreground>,
    /// `android:foregroundGravity` (Android default: `fill`).
    pub foreground_gravity: Gravity,
    /// `android:foregroundInsidePadding` (Android default: true).
    pub foreground_inside_padding: bool,
    /// `android:measureAllChildren`: measure and place `gone` children too.
    pub measure_all_children: bool,
    /// Direct element children in document order (the z-order).
    pub children: Vec<Child>,
}

impl Group {
    /// An empty group for `tag`.
    pub fn new(tag: impl Into<String>) -> Group {
        Group {
            tag: tag.into(),
            id: None,
            padding: Margins::default(),
            foreground: None,
            foreground_gravity: Gravity::FILL,
            foreground_inside_padding: true,
            measure_all_children: false,
            children: Vec::new(),
        }
    }

    /// The first direct child with this view id.
    pub fn child(&self, id: &str) -> Option<&Child> {
        self.children
            .iter()
            .find(|child| child.id.as_deref() == Some(id))
    }

    /// Effective padding in physical order `(left, top, right, bottom)`.
    ///
    /// When a foreground is present and it is not drawn inside the padding,
    /// each side is raised to the larger of the padding and the drawable
    /// padding, following `FrameLayout.getPaddingLeftWithForeground()`.
    pub fn effective_padding(&self, direction: Direction) -> (f32, f32, f32, f32) {
        let (mut left, mut top, mut right, mut bottom) = self.padding.physical(direction);
        if let Some(foreground) = &self.foreground {
            if !self.foreground_inside_padding {
                let (fl, ft, fr, fb) = foreground.padding.physical(direction);
                left = left.max(fl);
                top = top.max(ft);
                right = right.max(fr);
                bottom = bottom.max(fb);
            }
        }
        (
            left.max(0.0),
            top.max(0.0),
            right.max(0.0),
            bottom.max(0.0),
        )
    }
}

/// A parsed layout document: every FrameLayout group plus structural issues.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    /// Groups in document order.
    pub groups: Vec<Group>,
    /// Structural problems found while reading.
    pub issues: Vec<Issue>,
}

impl Layout {
    /// Parse layout XML.
    pub fn parse(xml: &str) -> Layout {
        parse(xml)
    }

    /// The first group, which is what a single-layout preview shows.
    pub fn first_group(&self) -> Option<&Group> {
        self.groups.first()
    }

    /// Find a group by its FrameLayout id.
    pub fn group(&self, id: &str) -> Option<&Group> {
        self.groups.iter().find(|group| group.id.as_deref() == Some(id))
    }

    /// Number of groups.
    pub fn len(&self) -> usize {
        self.groups.len()
    }

    /// Whether no FrameLayout was found.
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }
}

// ---------------------------------------------------------------------------
// Issues
// ---------------------------------------------------------------------------

/// What went wrong while reading or solving a layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IssueKind {
    /// A length attribute is not a supported dp length.
    InvalidDimension,
    /// A gravity token is unknown.
    InvalidGravity,
    /// A boolean attribute is not `true` or `false`.
    InvalidBoolean,
    /// `android:visibility` is unknown.
    InvalidVisibility,
    /// A margin or padding value is invalid.
    InvalidMargin,
    /// A closing tag has no matching open element.
    UnexpectedCloseTag,
    /// An element was never closed.
    UnclosedTag,
    /// Nesting is deeper than [`MAX_XML_DEPTH`].
    TooDeep,
    /// A placed child extends outside the FrameLayout frame.
    ChildOverflow,
}

/// One problem with the element that caused it.
#[derive(Clone, Debug, PartialEq, Eq)]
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

// ---------------------------------------------------------------------------
// Measurement and solving
// ---------------------------------------------------------------------------

/// The measured content size of one child, supplied by the renderer for
/// `wrap_content`.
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
    /// A measurement for a view id.
    pub fn new(id: impl Into<String>, width: f32, height: f32) -> Measurement {
        Measurement {
            id: id.into(),
            width: finite_or_zero(width).max(0.0),
            height: finite_or_zero(height).max(0.0),
        }
    }
}

/// How the FrameLayout's own size is constrained by its parent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpecMode {
    /// The FrameLayout is `match_parent`: it takes the whole container.
    Exactly,
    /// The FrameLayout is `wrap_content`: it takes at most the container.
    AtMost,
}

/// Options for [`solve`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SolveOptions {
    /// Direction of the preview, used by `start`/`end`.
    pub direction: Direction,
    /// Constraint on the FrameLayout's width.
    pub width_mode: SpecMode,
    /// Constraint on the FrameLayout's height.
    pub height_mode: SpecMode,
}

impl SolveOptions {
    /// A `wrap_content` FrameLayout inside the container, left-to-right.
    pub fn at_most() -> SolveOptions {
        SolveOptions {
            direction: Direction::Ltr,
            width_mode: SpecMode::AtMost,
            height_mode: SpecMode::AtMost,
        }
    }
}

impl Default for SolveOptions {
    fn default() -> Self {
        // The common case is a root FrameLayout that fills the preview device.
        SolveOptions {
            direction: Direction::Ltr,
            width_mode: SpecMode::Exactly,
            height_mode: SpecMode::Exactly,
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
    /// Solved rectangle in dp, container coordinates.
    pub rect: Rect,
    /// Visibility carried over from the child.
    pub visibility: Visibility,
    /// Gravity that was applied (`top|start` when the child declared none).
    pub gravity: Gravity,
}

/// Result of solving one group.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Solution {
    /// One placement per measured child, in document order.
    pub placements: Vec<Placement>,
    /// Measurement and overflow problems.
    pub issues: Vec<Issue>,
    /// The FrameLayout frame: `(0, 0)` to its measured size.
    pub frame: Rect,
    /// Content box inside the effective padding.
    pub content: Rect,
    /// Where the foreground is drawn, when there is one.
    pub foreground: Option<Rect>,
}

impl Solution {
    /// The placement of a view id (the first child with that id).
    pub fn placement(&self, id: &str) -> Option<&Placement> {
        self.placements
            .iter()
            .find(|placement| placement.id.as_deref() == Some(id))
    }

    /// The solved rectangle of a view id.
    pub fn rect(&self, id: &str) -> Option<Rect> {
        self.placement(id).map(|placement| placement.rect)
    }
}

/// Measure and place the children of `group` inside a container box.
///
/// `measurements` supplies the `wrap_content` sizes by view id; a missing
/// entry measures as zero. See the module documentation for the algorithm.
pub fn solve(
    group: &Group,
    container_width: f32,
    container_height: f32,
    measurements: &[Measurement],
    options: &SolveOptions,
) -> Solution {
    let direction = options.direction;
    let mut issues: Vec<Issue> = Vec::new();
    let container_w = finite_or_zero(container_width).max(0.0);
    let container_h = finite_or_zero(container_height).max(0.0);
    let (pad_left, pad_top, pad_right, pad_bottom) = group.effective_padding(direction);
    let available_w = (container_w - pad_left - pad_right).max(0.0);
    let available_h = (container_h - pad_top - pad_bottom).max(0.0);

    // First pass: measure every child that takes part.
    let mut sizes: Vec<Option<(f32, f32)>> = vec![None; group.children.len()];
    let mut wanted_w = 0.0f32;
    let mut wanted_h = 0.0f32;
    for (index, child) in group.children.iter().enumerate() {
        if !group.measure_all_children && child.visibility.is_gone() {
            continue;
        }
        let (margin_left, margin_top, margin_right, margin_bottom) =
            child.margins.physical(direction);
        let child_available_w = (available_w - margin_left - margin_right).max(0.0);
        let child_available_h = (available_h - margin_top - margin_bottom).max(0.0);
        let measured = child
            .id
            .as_deref()
            .and_then(|id| measurements.iter().find(|item| item.id == id));
        let width = resolve_length(
            child.width,
            measured.map(|item| item.width).unwrap_or(0.0),
            child_available_w,
        );
        let height = resolve_length(
            child.height,
            measured.map(|item| item.height).unwrap_or(0.0),
            child_available_h,
        );
        sizes[index] = Some((width, height));
        wanted_w = wanted_w.max(width + margin_left + margin_right);
        wanted_h = wanted_h.max(height + margin_top + margin_bottom);
    }

    wanted_w += pad_left + pad_right;
    wanted_h += pad_top + pad_bottom;
    if let Some(foreground) = &group.foreground {
        wanted_w = wanted_w.max(finite_or_zero(foreground.width));
        wanted_h = wanted_h.max(finite_or_zero(foreground.height));
    }

    let frame_w = match options.width_mode {
        SpecMode::Exactly => container_w,
        SpecMode::AtMost => wanted_w.min(container_w).max(0.0),
    };
    let frame_h = match options.height_mode {
        SpecMode::Exactly => container_h,
        SpecMode::AtMost => wanted_h.min(container_h).max(0.0),
    };
    let frame = Rect::new(0.0, 0.0, frame_w, frame_h);
    let content_left = pad_left.min(frame_w);
    let content_top = pad_top.min(frame_h);
    let content = Rect::new(
        content_left,
        content_top,
        (frame_w - pad_right).max(content_left),
        (frame_h - pad_bottom).max(content_top),
    );

    // Second pass: place each measured child.
    let mut placements = Vec::new();
    for (index, child) in group.children.iter().enumerate() {
        let Some((width, height)) = sizes[index] else {
            continue;
        };
        let (margin_left, margin_top, margin_right, margin_bottom) =
            child.margins.physical(direction);
        let gravity = child.effective_gravity();
        let offset_x = match gravity.horizontal(direction) {
            Horizontal::Center => {
                (content.width() - width) / 2.0 + margin_left - margin_right
            }
            Horizontal::Right => content.width() - width - margin_right,
            Horizontal::Left => margin_left,
        };
        let offset_y = match gravity.vertical() {
            Vertical::Center => {
                (content.height() - height) / 2.0 + margin_top - margin_bottom
            }
            Vertical::Bottom => content.height() - height - margin_bottom,
            Vertical::Top => margin_top,
        };
        let rect = Rect::new(
            content.left + offset_x,
            content.top + offset_y,
            content.left + offset_x + width,
            content.top + offset_y + height,
        );
        if rect.left < -0.01
            || rect.top < -0.01
            || rect.right > frame.right + 0.01
            || rect.bottom > frame.bottom + 0.01
        {
            push_issue(
                &mut issues,
                Issue::new(
                    IssueKind::ChildOverflow,
                    child.id.clone().or_else(|| Some(child.tag.clone())),
                    format!(
                        "child at ({}, {}) {}x{} dp exceeds the {}x{} dp frame",
                        trim_number(rect.left),
                        trim_number(rect.top),
                        trim_number(width),
                        trim_number(height),
                        trim_number(frame_w),
                        trim_number(frame_h)
                    ),
                ),
            );
        }
        placements.push(Placement {
            index,
            id: child.id.clone(),
            rect,
            visibility: child.visibility,
            gravity,
        });
    }

    let foreground = foreground_rect(group, frame, direction);
    Solution {
        placements,
        issues,
        frame,
        content,
        foreground,
    }
}

/// Resolve one length against an available box.
fn resolve_length(length: Length, measured: f32, available: f32) -> f32 {
    let available = finite_or_zero(available).max(0.0);
    match length {
        Length::Fixed(value) => finite_or_zero(value).max(0.0),
        Length::WrapContent => finite_or_zero(measured).max(0.0).min(available),
        Length::MatchParent => available,
    }
}

/// Where the foreground drawable lands inside `frame`.
fn foreground_rect(group: &Group, frame: Rect, direction: Direction) -> Option<Rect> {
    let foreground = group.foreground.as_ref()?;
    let area = if group.foreground_inside_padding {
        let (left, top, right, bottom) = group.padding.physical(direction);
        let left = left.max(0.0).min(frame.width());
        let top = top.max(0.0).min(frame.height());
        Rect::new(
            frame.left + left,
            frame.top + top,
            (frame.right - right.max(0.0)).max(frame.left + left),
            (frame.bottom - bottom.max(0.0)).max(frame.top + top),
        )
    } else {
        frame
    };
    let gravity = group.foreground_gravity;
    let width = if gravity.fills_horizontal() {
        area.width()
    } else {
        finite_or_zero(foreground.width).max(0.0)
    };
    let height = if gravity.fills_vertical() {
        area.height()
    } else {
        finite_or_zero(foreground.height).max(0.0)
    };
    let offset_x = match gravity.horizontal(direction) {
        Horizontal::Center => (area.width() - width) / 2.0,
        Horizontal::Right => area.width() - width,
        Horizontal::Left => 0.0,
    };
    let offset_y = match gravity.vertical() {
        Vertical::Center => (area.height() - height) / 2.0,
        Vertical::Bottom => area.height() - height,
        Vertical::Top => 0.0,
    };
    Some(Rect::new(
        area.left + offset_x,
        area.top + offset_y,
        area.left + offset_x + width,
        area.top + offset_y + height,
    ))
}

// ---------------------------------------------------------------------------
// XML parsing
// ---------------------------------------------------------------------------

/// Parse layout XML into a [`Layout`].
///
/// Tolerant: malformed fragments are reported as issues and skipped. See the
/// module documentation for the accepted subset.
pub fn parse(xml: &str) -> Layout {
    let tags = scan_tags(xml);
    let mut layout = Layout::default();
    let mut stack: Vec<&str> = Vec::new();
    // (group index, nesting depth of the FrameLayout element)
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
        // A direct child of the innermost open FrameLayout.
        if let Some((group_index, group_depth)) = open_groups.last().copied() {
            if depth == group_depth + 1 {
                let child = parse_child(&tag, &mut layout.issues);
                layout.groups[group_index].children.push(child);
            }
        }

        if local_name(tag.name) == "FrameLayout" {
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
        let value = decode_entities(raw);
        let Some(local) = android_name(name) else {
            continue;
        };
        match local {
            "id" => group.id = normalize_id(&value),
            "measureAllChildren" | "alwaysMeasureAllChildren" => match parse_bool(&value) {
                Some(flag) => group.measure_all_children = flag,
                None => push_issue(
                    issues,
                    Issue::new(
                        IssueKind::InvalidBoolean,
                        group.id.clone(),
                        format!("measureAllChildren {:?} is not true or false", value),
                    ),
                ),
            },
            "foregroundGravity" => {
                let (gravity, unknown) = Gravity::parse(&value);
                group.foreground_gravity = gravity;
                for token in unknown {
                    push_issue(
                        issues,
                        Issue::new(
                            IssueKind::InvalidGravity,
                            group.id.clone(),
                            format!("foregroundGravity token {:?} is unknown", token),
                        ),
                    );
                }
            }
            "foregroundInsidePadding" => match parse_bool(&value) {
                Some(flag) => group.foreground_inside_padding = flag,
                None => push_issue(
                    issues,
                    Issue::new(
                        IssueKind::InvalidBoolean,
                        group.id.clone(),
                        format!("foregroundInsidePadding {:?} is not true or false", value),
                    ),
                ),
            },
            "foreground" => {
                let mut foreground = group.foreground.take().unwrap_or_default();
                foreground.reference = Some(value);
                group.foreground = Some(foreground);
            }
            other => {
                if let Some(suffix) = other.strip_prefix("padding") {
                    if let Err(detail) = group.padding.set(suffix, &value) {
                        push_issue(
                            issues,
                            Issue::new(
                                IssueKind::InvalidMargin,
                                group.id.clone(),
                                format!("{}: {}", name, detail),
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
        let value = decode_entities(raw);
        let Some(local) = android_name(name) else {
            continue;
        };
        match local {
            "id" => child.id = normalize_id(&value),
            "layout_width" => parse_length(
                &mut child.width,
                &value,
                "layout_width",
                child.id.clone(),
                issues,
            ),
            "layout_height" => parse_length(
                &mut child.height,
                &value,
                "layout_height",
                child.id.clone(),
                issues,
            ),
            "layout_gravity" => {
                let (gravity, unknown) = Gravity::parse(&value);
                child.gravity = Some(gravity);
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
                        format!(
                            "visibility {:?} is not visible, invisible or gone",
                            value
                        ),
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
                                format!("{}: {}", name, detail),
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

/// The local part of an Android attribute name, or `None` for another
/// namespace.
///
/// `android:layout_width` and `layout_width` both yield `layout_width`;
/// `app:layout_width` and `xmlns:android` yield nothing.
fn android_name(name: &str) -> Option<&str> {
    match name.split_once(':') {
        Some(("android", local)) => Some(local),
        Some(_) => None,
        None => Some(name),
    }
}

/// The local element name: `android.widget.FrameLayout` -> `FrameLayout`.
fn local_name(name: &str) -> &str {
    name.rsplit(['.', ':']).next().unwrap_or(name)
}

/// Normalise an id reference (`@+id/x`, `@id/x`, `@android:id/x`, `x`) to `x`.
pub fn normalize_id(value: &str) -> Option<String> {
    let text = value.trim();
    if text.is_empty() || text == "@null" {
        return None;
    }
    let text = text.strip_prefix('@').unwrap_or(text);
    let text = text.strip_prefix('+').unwrap_or(text);
    let text = text.strip_prefix("id/").unwrap_or(text);
    let name = text.rsplit('/').next().unwrap_or(text).trim();
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

/// One scanned XML tag.
struct Tag<'a> {
    name: &'a str,
    attrs: Vec<(&'a str, &'a str)>,
    closing: bool,
    self_closing: bool,
}

/// Scan every tag of `xml`, skipping comments, CDATA and declarations.
///
/// The scanner is byte-oriented but only splits at ASCII delimiters, so
/// multi-byte UTF-8 content is preserved.
fn scan_tags(xml: &str) -> Vec<Tag<'_>> {
    let bytes = xml.as_bytes();
    let mut tags = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'<' {
            index += 1;
            continue;
        }
        let rest = &xml[index..];
        if rest.starts_with("<!--") {
            match rest[4..].find("-->") {
                Some(end) => {
                    index += 4 + end + 3;
                    continue;
                }
                None => break,
            }
        }
        if rest.starts_with("<![CDATA[") {
            match rest[9..].find("]]>") {
                Some(end) => {
                    index += 9 + end + 3;
                    continue;
                }
                None => break,
            }
        }
        if rest.starts_with("<!") || rest.starts_with("<?") {
            match rest.find('>') {
                Some(end) => {
                    index += end + 1;
                    continue;
                }
                None => break,
            }
        }

        // Find the closing '>' outside quotes.
        let mut cursor = index + 1;
        let mut quote: Option<u8> = None;
        while cursor < bytes.len() {
            let byte = bytes[cursor];
            match quote {
                Some(open) => {
                    if byte == open {
                        quote = None;
                    }
                }
                None => {
                    if byte == b'"' || byte == b'\'' {
                        quote = Some(byte);
                    } else if byte == b'>' {
                        break;
                    }
                }
            }
            cursor += 1;
        }
        if cursor >= bytes.len() {
            break;
        }
        let body = &xml[index + 1..cursor];
        index = cursor + 1;
        let trimmed = body.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(name) = trimmed.strip_prefix('/') {
            tags.push(Tag {
                name: name.trim(),
                attrs: Vec::new(),
                closing: true,
                self_closing: false,
            });
            continue;
        }

        let self_closing = trimmed.ends_with('/');
        let inner = if self_closing {
            trimmed[..trimmed.len() - 1].trim_end()
        } else {
            trimmed
        };
        let name_end = inner.find(char::is_whitespace).unwrap_or(inner.len());
        let name = &inner[..name_end];
        let mut position = name_end;
        let mut attrs: Vec<(&str, &str)> = Vec::new();
        while position < inner.len() {
            while position < inner.len() {
                let character = inner[position..].chars().next().unwrap();
                if !character.is_whitespace() {
                    break;
                }
                position += character.len_utf8();
            }
            if position >= inner.len() {
                break;
            }
            let attr_start = position;
            while position < inner.len() {
                let character = inner[position..].chars().next().unwrap();
                if character.is_whitespace() || character == '=' {
                    break;
                }
                position += character.len_utf8();
            }
            let attr_name = &inner[attr_start..position];
            if attr_name.is_empty() {
                // A stray '=' or similar: skip one character to make progress.
                let character = inner[position..].chars().next().unwrap();
                position += character.len_utf8();
                continue;
            }
            while position < inner.len() {
                let character = inner[position..].chars().next().unwrap();
                if !character.is_whitespace() {
                    break;
                }
                position += character.len_utf8();
            }
            if position < inner.len() && inner.as_bytes()[position] == b'=' {
                position += 1;
                while position < inner.len() {
                    let character = inner[position..].chars().next().unwrap();
                    if !character.is_whitespace() {
                        break;
                    }
                    position += character.len_utf8();
                }
                if position >= inner.len() {
                    attrs.push((attr_name, ""));
                    break;
                }
                let character = inner[position..].chars().next().unwrap();
                if character == '"' || character == '\'' {
                    let quote = character;
                    position += quote.len_utf8();
                    let value_start = position;
                    while position < inner.len() {
                        let character = inner[position..].chars().next().unwrap();
                        if character == quote {
                            break;
                        }
                        position += character.len_utf8();
                    }
                    attrs.push((attr_name, &inner[value_start..position]));
                    if position < inner.len() {
                        position += quote.len_utf8();
                    }
                } else {
                    let value_start = position;
                    while position < inner.len() {
                        let character = inner[position..].chars().next().unwrap();
                        if character.is_whitespace() {
                            break;
                        }
                        position += character.len_utf8();
                    }
                    attrs.push((attr_name, &inner[value_start..position]));
                }
            } else {
                // Valueless attribute: a tolerant reader treats it as true.
                attrs.push((attr_name, "true"));
            }
        }
        tags.push(Tag {
            name,
            attrs,
            closing: false,
            self_closing,
        });
    }
    tags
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

/// Zero for non-finite values, the value otherwise.
fn finite_or_zero(value: f32) -> f32 {
    if value.is_finite() {
        value
    } else {
        0.0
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

/// Append an issue unless the cap is reached.
fn push_issue(issues: &mut Vec<Issue>, issue: Issue) {
    if issues.len() < MAX_ISSUES {
        issues.push(issue);
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<FrameLayout xmlns:android="http://schemas.android.com/apk/res/android"
    android:id="@+id/root"
    android:paddingStart="12dp"
    android:paddingTop="4dp"
    android:measureAllChildren="true"
    android:foreground="@drawable/bg"
    android:foregroundGravity="center"
    android:foregroundInsidePadding="false">
    <TextView
        android:id="@+id/title"
        android:layout_width="match_parent"
        android:layout_height="wrap_content"
        android:layout_gravity="center_vertical"
        android:layout_marginStart="6dp"
        android:layout_marginBottom="2dp"
        android:text="Hello" />
    <Button
        android:id="@+id/action"
        android:layout_width="120dp"
        android:layout_height="48dp"
        android:visibility="gone" />
</FrameLayout>"#;

    fn group(xml: &str) -> Group {
        parse(xml)
            .first_group()
            .cloned()
            .expect("one FrameLayout")
    }

    fn solve_xml(xml: &str, width: f32, height: f32, measurements: &[Measurement]) -> Solution {
        solve(
            &group(xml),
            width,
            height,
            measurements,
            &SolveOptions::default(),
        )
    }

    fn solve_options(
        xml: &str,
        width: f32,
        height: f32,
        measurements: &[Measurement],
        options: &SolveOptions,
    ) -> Solution {
        solve(&group(xml), width, height, measurements, options)
    }

    fn close(actual: f32, expected: f32) -> bool {
        (actual - expected).abs() < 0.01
    }

    fn has_kind(issues: &[Issue], kind: IssueKind) -> bool {
        issues.iter().any(|issue| issue.kind == kind)
    }

    // -- basic models -------------------------------------------------------

    #[test]
    fn parse_dp_accepts_supported_units() {
        assert_eq!(parse_dp("16dp"), Some(16.0));
        assert_eq!(parse_dp("1.5dip"), Some(1.5));
        assert_eq!(parse_dp(" 8 "), Some(8.0));
        assert_eq!(parse_dp("-4dp"), Some(-4.0));
    }

    #[test]
    fn parse_dp_rejects_physical_units() {
        assert_eq!(parse_dp("12px"), None);
        assert_eq!(parse_dp("14sp"), None);
        assert_eq!(parse_dp("2pt"), None);
        assert_eq!(parse_dp("dp"), None);
        assert_eq!(parse_dp("nan"), None);
        assert_eq!(parse_dp(""), None);
    }

    #[test]
    fn length_round_trips() {
        for length in [
            Length::MatchParent,
            Length::WrapContent,
            Length::Fixed(24.0),
        ] {
            assert_eq!(Length::parse(&length.xml()), Some(length));
        }
        assert_eq!(Length::parse("fill_parent"), Some(Length::MatchParent));
        assert_eq!(Length::Fixed(4.0).fixed(), Some(4.0));
        assert_eq!(Length::WrapContent.fixed(), None);
    }

    #[test]
    fn visibility_round_trips() {
        for visibility in [Visibility::Visible, Visibility::Invisible, Visibility::Gone] {
            assert_eq!(Visibility::parse(visibility.xml()), Some(visibility));
        }
        assert!(Visibility::Gone.is_gone());
        assert!(!Visibility::Invisible.is_gone());
        assert!(Visibility::Invisible.takes_space());
        assert_eq!(Visibility::default(), Visibility::Visible);
        assert_eq!(Visibility::parse("hidden"), None);
    }

    #[test]
    fn margins_apply_suffixes() {
        let mut margins = Margins::default();
        margins.set("", "4dp").unwrap();
        assert_eq!(margins, Margins {
            left: 4.0,
            top: 4.0,
            right: 4.0,
            bottom: 4.0,
            start: None,
            end: None,
        });
        margins.set("Horizontal", "2dp").unwrap();
        assert_eq!((margins.left, margins.right), (2.0, 2.0));
        margins.set("Top", "6dp").unwrap();
        margins.set("Start", "8dp").unwrap();
        margins.set("End", "1dp").unwrap();
        assert_eq!(margins.top, 6.0);
        assert_eq!(margins.start, Some(8.0));
        assert_eq!(margins.end, Some(1.0));
        assert!(margins.set("Diagonal", "1dp").is_err());
        assert!(margins.set("Left", "1px").is_err());
        assert!(!margins.is_zero());
    }

    #[test]
    fn margins_resolve_direction() {
        let margins = Margins {
            left: 1.0,
            top: 2.0,
            right: 3.0,
            bottom: 4.0,
            start: Some(10.0),
            end: Some(20.0),
        };
        assert_eq!(margins.physical(Direction::Ltr), (10.0, 2.0, 20.0, 4.0));
        assert_eq!(margins.physical(Direction::Rtl), (20.0, 2.0, 10.0, 4.0));
        assert_eq!(margins.edge(Side::Left, Direction::Ltr), 10.0);
        assert_eq!(margins.edge(Side::Left, Direction::Rtl), 1.0);
        assert_eq!(margins.horizontal(Direction::Rtl), (20.0, 10.0));
        assert_eq!(margins.vertical(), (2.0, 4.0));
        assert_eq!(Direction::Ltr.flipped(), Direction::Rtl);
        assert!(Direction::Rtl.is_rtl());
    }

    #[test]
    fn gravity_parses_and_serializes() {
        let (gravity, unknown) = Gravity::parse("center|left|mystery|clip_horizontal");
        assert_eq!(unknown, vec!["mystery".to_string()]);
        assert!(gravity.contains(Gravity::CENTER));
        assert!(gravity.contains(Gravity::LEFT));
        assert!(gravity.has_horizontal());
        // `center` carries both a horizontal and a vertical flag.
        assert!(gravity.has_vertical());
        let (left_only, unknown) = Gravity::parse("left");
        assert!(unknown.is_empty());
        assert!(left_only.has_horizontal());
        assert!(!left_only.has_vertical());
        assert_eq!(gravity, Gravity::CENTER | Gravity::LEFT);
        assert_eq!(Gravity::TOP | Gravity::BOTTOM, Gravity {
            bits: Gravity::TOP.bits | Gravity::BOTTOM.bits
        });
        assert!(Gravity::parse(&gravity.xml()).1.is_empty());
        assert!(Gravity::default().is_empty());
    }

    #[test]
    fn gravity_resolves_rtl() {
        assert_eq!(Gravity::START.horizontal(Direction::Ltr), Horizontal::Left);
        assert_eq!(Gravity::START.horizontal(Direction::Rtl), Horizontal::Right);
        assert_eq!(Gravity::END.horizontal(Direction::Ltr), Horizontal::Right);
        assert_eq!(Gravity::END.horizontal(Direction::Rtl), Horizontal::Left);
        assert_eq!(Gravity::RIGHT.horizontal(Direction::Rtl), Horizontal::Right);
        assert_eq!(Gravity::FILL.horizontal(Direction::Ltr), Horizontal::Left);
        assert_eq!(
            Gravity::CENTER | Gravity::RIGHT,
            (Gravity::CENTER | Gravity::RIGHT).union(Gravity::default())
        );
        assert_eq!(
            (Gravity::CENTER | Gravity::RIGHT).horizontal(Direction::Ltr),
            Horizontal::Center
        );
    }

    #[test]
    fn gravity_vertical_center_wins() {
        assert_eq!(Gravity::TOP.vertical(), Vertical::Top);
        assert_eq!(Gravity::BOTTOM.vertical(), Vertical::Bottom);
        assert_eq!(
            (Gravity::BOTTOM | Gravity::CENTER_VERTICAL).vertical(),
            Vertical::Center
        );
        assert!(Gravity::FILL.fills_horizontal());
        assert!(Gravity::FILL.fills_vertical());
        assert!(Gravity::FILL_HORIZONTAL.fills_horizontal());
        assert!(!Gravity::FILL_HORIZONTAL.fills_vertical());
        assert_eq!(Gravity::TOP_START, Gravity::TOP | Gravity::START);
    }

    #[test]
    fn normalize_id_variants() {
        assert_eq!(normalize_id("@+id/title"), Some("title".to_string()));
        assert_eq!(normalize_id("@id/title"), Some("title".to_string()));
        assert_eq!(normalize_id("@android:id/title"), Some("title".to_string()));
        assert_eq!(normalize_id("title"), Some("title".to_string()));
        assert_eq!(normalize_id(" @+id/title "), Some("title".to_string()));
        assert_eq!(normalize_id("@null"), None);
        assert_eq!(normalize_id(""), None);
        assert_eq!(normalize_id("@id/"), None);
    }

    #[test]
    fn entities_decode() {
        assert_eq!(decode_entities("a &amp; b &lt;c&gt;"), "a & b <c>");
        assert_eq!(decode_entities("&#65;&#x42;"), "AB");
        assert_eq!(decode_entities("stray & and &#xZZ;"), "stray & and &#xZZ;");
        assert_eq!(escape_attribute("a\"<&>'"), "a&quot;&lt;&amp;&gt;&apos;");
        assert_eq!(trim_number(2.0), "2");
        assert_eq!(trim_number(2.5), "2.5");
        assert_eq!(trim_number(f32::NAN), "0");
    }

    // -- XML parsing --------------------------------------------------------

    #[test]
    fn parses_sample_layout() {
        let layout = parse(SAMPLE);
        assert_eq!(layout.len(), 1);
        assert!(layout.issues.is_empty(), "{:?}", layout.issues);
        let group = layout.first_group().unwrap();
        assert_eq!(group.id.as_deref(), Some("root"));
        assert!(group.measure_all_children);
        assert!(!group.foreground_inside_padding);
        assert_eq!(group.foreground_gravity, Gravity::CENTER);
        assert_eq!(
            group.foreground.as_ref().unwrap().reference.as_deref(),
            Some("@drawable/bg")
        );
        assert_eq!(group.padding.start, Some(12.0));
        assert_eq!(group.padding.top, 4.0);
        assert_eq!(group.children.len(), 2);

        let title = &group.children[0];
        assert_eq!(title.tag, "TextView");
        assert_eq!(title.id.as_deref(), Some("title"));
        assert_eq!(title.width, Length::MatchParent);
        assert_eq!(title.height, Length::WrapContent);
        assert_eq!(title.gravity, Some(Gravity::CENTER_VERTICAL));
        assert_eq!(title.margins.start, Some(6.0));
        assert_eq!(title.margins.bottom, 2.0);

        let action = &group.children[1];
        assert_eq!(action.visibility, Visibility::Gone);
        assert_eq!(action.width, Length::Fixed(120.0));
        assert_eq!(group.child("action").map(|c| c.tag.as_str()), Some("Button"));
        assert!(layout.group("root").is_some());
    }

    #[test]
    fn accepts_unprefixed_and_alias_attributes() {
        let layout = parse(
            r#"<FrameLayout id="@+id/root" measureAllChildren="true" padding="8dp">
                 <View layout_width="10dp" layout_height="12dp" />
               </FrameLayout>"#,
        );
        assert!(layout.issues.is_empty(), "{:?}", layout.issues);
        let group = layout.first_group().unwrap();
        assert_eq!(group.id.as_deref(), Some("root"));
        assert!(group.measure_all_children);
        assert_eq!(group.padding.left, 8.0);
        assert_eq!(group.children[0].width, Length::Fixed(10.0));
        assert_eq!(group.children[0].height, Length::Fixed(12.0));
    }

    #[test]
    fn nested_frame_is_child_and_group() {
        let layout = parse(
            r#"<FrameLayout android:id="@+id/outer">
                 <FrameLayout android:id="@+id/inner">
                   <TextView android:id="@+id/text" />
                 </FrameLayout>
               </FrameLayout>"#,
        );
        assert_eq!(layout.len(), 2);
        let outer = layout.group("outer").unwrap();
        assert_eq!(outer.children.len(), 1);
        assert_eq!(outer.children[0].tag, "FrameLayout");
        let inner = layout.group("inner").unwrap();
        assert_eq!(inner.children.len(), 1);
        assert_eq!(inner.children[0].tag, "TextView");
    }

    #[test]
    fn foreign_container_breaks_direct_child() {
        let layout = parse(
            r#"<FrameLayout android:id="@+id/outer">
                 <LinearLayout android:id="@+id/row">
                   <TextView android:id="@+id/text" />
                 </LinearLayout>
               </FrameLayout>"#,
        );
        assert_eq!(layout.len(), 1);
        let outer = layout.first_group().unwrap();
        assert_eq!(outer.children.len(), 1);
        assert_eq!(outer.children[0].tag, "LinearLayout");
    }

    #[test]
    fn self_closing_tags() {
        let layout = parse(r#"<FrameLayout android:id="@+id/a" /><FrameLayout android:id="@+id/b"/>"#);
        assert_eq!(layout.len(), 2);
        assert!(layout.groups.iter().all(|group| group.children.is_empty()));
    }

    #[test]
    fn comments_cdata_and_declarations_are_skipped() {
        let layout = parse(
            r#"<?xml version="1.0" encoding="utf-8"?>
               <!-- a comment with <tags> inside -->
               <![CDATA[raw <FrameLayout> text]]>
               <!DOCTYPE note>
               <FrameLayout android:id="@+id/root" />"#,
        );
        assert_eq!(layout.len(), 1);
        assert_eq!(layout.first_group().unwrap().id.as_deref(), Some("root"));
    }

    #[test]
    fn greater_than_inside_quotes() {
        let layout = parse(
            r#"<FrameLayout><TextView android:text="a > b" android:id="@+id/t" /></FrameLayout>"#,
        );
        assert_eq!(layout.len(), 1);
        let group = layout.first_group().unwrap();
        assert_eq!(group.children.len(), 1);
        assert_eq!(group.children[0].id.as_deref(), Some("t"));
    }

    #[test]
    fn unclosed_tag_is_reported() {
        let layout = parse("<FrameLayout><TextView>");
        assert_eq!(layout.len(), 1);
        assert_eq!(layout.first_group().unwrap().children.len(), 1);
        assert!(has_kind(&layout.issues, IssueKind::UnclosedTag));
    }

    #[test]
    fn unexpected_close_tag_is_reported() {
        let layout = parse("</FrameLayout>");
        assert!(layout.is_empty());
        assert!(has_kind(&layout.issues, IssueKind::UnexpectedCloseTag));
    }

    #[test]
    fn invalid_dimension_is_reported() {
        let layout = parse(
            r#"<FrameLayout>
                 <View android:layout_width="12px" android:layout_height="wrap" />
               </FrameLayout>"#,
        );
        let invalid: Vec<&Issue> = layout
            .issues
            .iter()
            .filter(|issue| issue.kind == IssueKind::InvalidDimension)
            .collect();
        assert_eq!(invalid.len(), 2);
        assert_eq!(
            layout.first_group().unwrap().children[0].width,
            Length::WrapContent
        );
    }

    #[test]
    fn invalid_gravity_boolean_visibility_are_reported() {
        let layout = parse(
            r#"<FrameLayout android:measureAllChildren="yes" android:foregroundGravity="center|sideways">
                 <View android:layout_gravity="wobble" android:visibility="hidden" />
               </FrameLayout>"#,
        );
        assert!(has_kind(&layout.issues, IssueKind::InvalidBoolean));
        assert!(has_kind(&layout.issues, IssueKind::InvalidGravity));
        assert!(has_kind(&layout.issues, IssueKind::InvalidVisibility));
        let group = layout.first_group().unwrap();
        assert!(!group.measure_all_children);
        assert_eq!(group.children[0].visibility, Visibility::Visible);
    }

    #[test]
    fn invalid_margin_is_reported() {
        let layout = parse(
            r#"<FrameLayout android:paddingLeft="2px">
                 <View android:layout_marginLeft="12px" />
               </FrameLayout>"#,
        );
        let count = layout
            .issues
            .iter()
            .filter(|issue| issue.kind == IssueKind::InvalidMargin)
            .count();
        assert_eq!(count, 2);
    }

    #[test]
    fn deep_nesting_is_capped() {
        let depth = MAX_XML_DEPTH + 5;
        let xml = format!(
            "{}{}",
            "<FrameLayout>".repeat(depth),
            "</FrameLayout>".repeat(depth)
        );
        let layout = parse(&xml);
        assert_eq!(layout.len(), MAX_XML_DEPTH);
        assert!(has_kind(&layout.issues, IssueKind::TooDeep));
    }

    #[test]
    fn valueless_attribute_is_true() {
        let layout = parse(
            r#"<FrameLayout measureAllChildren>
                 <View layout_width="5dp" layout_height="5dp" />
               </FrameLayout>"#,
        );
        let group = layout.first_group().unwrap();
        assert!(group.measure_all_children);
        assert_eq!(group.children[0].width, Length::Fixed(5.0));
    }

    #[test]
    fn malformed_input_never_panics() {
        let samples = [
            "",
            "<",
            "<<<",
            "<FrameLayout",
            "<FrameLayout android=",
            "<FrameLayout android:x='",
            "<!--",
            "<![CDATA[",
            "<?xml",
            "</>",
            "<FrameLayout><",
            "\u{1F600}<FrameLayout/>",
            "<FrameLayout>&#xZZ;</FrameLayout>",
            "<FrameLayout><View android:text=&quot;x&quot;></FrameLayout>",
            "<FrameLayout = = = />",
        ];
        for sample in samples {
            let layout = parse(sample);
            for group in &layout.groups {
                let _ = solve(
                    group,
                    320.0,
                    640.0,
                    &[Measurement::new("x", 10.0, 10.0)],
                    &SolveOptions::default(),
                );
                let _ = solve(
                    group,
                    f32::NAN,
                    -5.0,
                    &[],
                    &SolveOptions::at_most(),
                );
            }
        }
    }

    // -- solving ------------------------------------------------------------

    #[test]
    fn solve_single_child_top_left() {
        let solution = solve_xml(
            r#"<FrameLayout>
                 <TextView android:id="@+id/title"
                   android:layout_width="wrap_content"
                   android:layout_height="wrap_content" />
               </FrameLayout>"#,
            100.0,
            100.0,
            &[Measurement::new("title", 40.0, 20.0)],
        );
        assert_eq!(solution.placements.len(), 1);
        let rect = solution.rect("title").unwrap();
        assert!(close(rect.left, 0.0));
        assert!(close(rect.top, 0.0));
        assert!(close(rect.right, 40.0));
        assert!(close(rect.bottom, 20.0));
        assert!(close(solution.frame.width(), 100.0));
        assert!(solution.issues.is_empty(), "{:?}", solution.issues);
        assert_eq!(solution.placements[0].gravity, Gravity::TOP_START);
    }

    #[test]
    fn solve_wrap_frame_shrinks_to_content() {
        let solution = solve_options(
            r#"<FrameLayout android:padding="5dp">
                 <TextView android:id="@+id/title"
                   android:layout_width="wrap_content"
                   android:layout_height="wrap_content" />
               </FrameLayout>"#,
            100.0,
            100.0,
            &[Measurement::new("title", 40.0, 50.0)],
            &SolveOptions::at_most(),
        );
        assert!(close(solution.frame.width(), 50.0));
        assert!(close(solution.frame.height(), 60.0));
        assert!(close(solution.content.width(), 40.0));
        assert!(close(solution.content.height(), 50.0));
        let rect = solution.rect("title").unwrap();
        assert!(close(rect.left, 5.0));
        assert!(close(rect.top, 5.0));
    }

    #[test]
    fn solve_center_gravity() {
        let solution = solve_xml(
            r#"<FrameLayout>
                 <View android:id="@+id/v" android:layout_width="40dp"
                   android:layout_height="20dp" android:layout_gravity="center" />
               </FrameLayout>"#,
            100.0,
            100.0,
            &[],
        );
        let rect = solution.rect("v").unwrap();
        assert!(close(rect.left, 30.0));
        assert!(close(rect.top, 40.0));
        assert!(close(rect.right, 70.0));
        assert!(close(rect.bottom, 60.0));
    }

    #[test]
    fn solve_bottom_right_gravity() {
        let solution = solve_xml(
            r#"<FrameLayout>
                 <View android:id="@+id/v" android:layout_width="40dp"
                   android:layout_height="20dp" android:layout_gravity="bottom|right" />
               </FrameLayout>"#,
            100.0,
            100.0,
            &[],
        );
        let rect = solution.rect("v").unwrap();
        assert!(close(rect.left, 60.0));
        assert!(close(rect.top, 80.0));
        assert!(close(rect.right, 100.0));
        assert!(close(rect.bottom, 100.0));
    }

    #[test]
    fn solve_rtl_margins_and_gravity() {
        let xml = r#"<FrameLayout android:paddingStart="10dp" android:paddingEnd="20dp">
                       <View android:id="@+id/v" android:layout_width="40dp"
                         android:layout_height="20dp" android:layout_gravity="right"
                         android:layout_marginStart="5dp" />
                     </FrameLayout>"#;
        let rtl = solve_options(
            xml,
            100.0,
            100.0,
            &[],
            &SolveOptions {
                direction: Direction::Rtl,
                ..SolveOptions::default()
            },
        );
        let rect = rtl.rect("v").unwrap();
        // padding: left = end = 20, right = start = 10; start margin = right margin.
        assert!(close(rect.left, 45.0));
        assert!(close(rect.right, 85.0));

        let ltr = solve_xml(xml, 100.0, 100.0, &[]);
        let rect = ltr.rect("v").unwrap();
        // padding: left = start = 10, right = end = 20; start margin = left margin.
        assert!(close(rect.left, 40.0));
        assert!(close(rect.right, 80.0));
    }

    #[test]
    fn solve_match_parent_fills_container() {
        let solution = solve_xml(
            r#"<FrameLayout android:padding="10dp">
                 <View android:id="@+id/v" android:layout_width="match_parent"
                   android:layout_height="match_parent" />
               </FrameLayout>"#,
            100.0,
            100.0,
            &[],
        );
        let rect = solution.rect("v").unwrap();
        assert!(close(rect.left, 10.0));
        assert!(close(rect.top, 10.0));
        assert!(close(rect.right, 90.0));
        assert!(close(rect.bottom, 90.0));
    }

    #[test]
    fn solve_wrap_content_uses_measurement() {
        let solution = solve_xml(
            r#"<FrameLayout>
                 <View android:id="@+id/v" android:layout_width="wrap_content"
                   android:layout_height="wrap_content" />
               </FrameLayout>"#,
            100.0,
            100.0,
            &[Measurement::new("v", 500.0, 500.0)],
        );
        let rect = solution.rect("v").unwrap();
        // Clamped to the available box.
        assert!(close(rect.right, 100.0));
        assert!(close(rect.bottom, 100.0));

        let unmeasured = solve_xml(
            r#"<FrameLayout>
                 <View android:id="@+id/v" android:layout_width="wrap_content"
                   android:layout_height="wrap_content" />
               </FrameLayout>"#,
            100.0,
            100.0,
            &[],
        );
        let rect = unmeasured.rect("v").unwrap();
        assert!(close(rect.width(), 0.0));
        assert!(close(rect.height(), 0.0));
    }

    #[test]
    fn solve_padding_and_margins() {
        let solution = solve_xml(
            r#"<FrameLayout android:padding="10dp">
                 <View android:id="@+id/v" android:layout_width="40dp"
                   android:layout_height="20dp" android:layout_gravity="center"
                   android:layout_marginLeft="5dp" android:layout_marginTop="7dp" />
               </FrameLayout>"#,
            100.0,
            100.0,
            &[],
        );
        let rect = solution.rect("v").unwrap();
        assert!(close(rect.left, 35.0));
        assert!(close(rect.top, 47.0));
        assert!(close(rect.right, 75.0));
        assert!(close(rect.bottom, 67.0));
    }

    #[test]
    fn solve_gone_child_is_skipped() {
        let solution = solve_xml(
            r#"<FrameLayout>
                 <View android:id="@+id/g" android:layout_width="20dp"
                   android:layout_height="20dp" android:visibility="gone" />
               </FrameLayout>"#,
            100.0,
            100.0,
            &[Measurement::new("g", 20.0, 20.0)],
        );
        assert!(solution.placements.is_empty());
    }

    #[test]
    fn solve_measure_all_children_keeps_gone() {
        let solution = solve_xml(
            r#"<FrameLayout android:measureAllChildren="true">
                 <View android:id="@+id/g" android:layout_width="20dp"
                   android:layout_height="20dp" android:visibility="gone" />
               </FrameLayout>"#,
            100.0,
            100.0,
            &[],
        );
        assert_eq!(solution.placements.len(), 1);
        assert_eq!(solution.placements[0].visibility, Visibility::Gone);
        assert!(close(solution.rect("g").unwrap().width(), 20.0));
    }

    #[test]
    fn solve_fixed_child_overflow_is_reported() {
        let solution = solve_xml(
            r#"<FrameLayout>
                 <View android:id="@+id/big" android:layout_width="150dp"
                   android:layout_height="10dp" />
               </FrameLayout>"#,
            100.0,
            100.0,
            &[],
        );
        let rect = solution.rect("big").unwrap();
        assert!(close(rect.right, 150.0));
        assert!(has_kind(&solution.issues, IssueKind::ChildOverflow));
    }

    #[test]
    fn solve_children_stack_in_document_order() {
        let solution = solve_xml(
            r#"<FrameLayout>
                 <View android:id="@+id/a" android:layout_width="40dp"
                   android:layout_height="20dp" />
                 <View android:id="@+id/b" android:layout_width="30dp"
                   android:layout_height="50dp" />
               </FrameLayout>"#,
            100.0,
            100.0,
            &[],
        );
        assert_eq!(solution.placements.len(), 2);
        assert_eq!(solution.placements[0].id.as_deref(), Some("a"));
        assert_eq!(solution.placements[1].id.as_deref(), Some("b"));
        assert_eq!(solution.placements[0].index, 0);
        assert_eq!(solution.placements[1].index, 1);
        assert!(close(solution.rect("b").unwrap().bottom, 50.0));
    }

    #[test]
    fn solve_foreground_raises_minimum_size() {
        let solution = solve_options(
            r#"<FrameLayout android:foreground="@drawable/bg" />"#,
            100.0,
            100.0,
            &[],
            &SolveOptions::at_most(),
        );
        // The drawable has no intrinsic size yet.
        assert!(close(solution.frame.width(), 0.0));

        let mut parsed = group(r#"<FrameLayout android:foreground="@drawable/bg" />"#);
        parsed.foreground = Some(Foreground::new(80.0, 90.0));
        let solution = solve(
            &parsed,
            100.0,
            200.0,
            &[],
            &SolveOptions::at_most(),
        );
        assert!(close(solution.frame.width(), 80.0));
        assert!(close(solution.frame.height(), 90.0));

        let solution = solve(&parsed, 100.0, 100.0, &[], &SolveOptions::default());
        assert!(close(solution.frame.width(), 100.0));
        assert!(close(solution.frame.height(), 100.0));
    }

    #[test]
    fn solve_foreground_rect_and_gravity() {
        let mut parsed = group("<FrameLayout />");
        parsed.foreground = Some(Foreground::new(20.0, 10.0));
        parsed.foreground_gravity = Gravity::CENTER;
        let solution = solve(&parsed, 100.0, 100.0, &[], &SolveOptions::default());
        let rect = solution.foreground.unwrap();
        assert!(close(rect.left, 40.0));
        assert!(close(rect.top, 45.0));
        assert!(close(rect.right, 60.0));
        assert!(close(rect.bottom, 55.0));

        // The default gravity is fill.
        let mut parsed = group("<FrameLayout />");
        parsed.foreground = Some(Foreground::new(20.0, 10.0));
        let solution = solve(&parsed, 100.0, 100.0, &[], &SolveOptions::default());
        assert_eq!(solution.foreground, Some(Rect::new(0.0, 0.0, 100.0, 100.0)));
    }

    #[test]
    fn solve_foreground_padding_expands_padding() {
        let mut parsed = group(r#"<FrameLayout android:paddingLeft="4dp" />"#);
        let mut padding = Margins::default();
        padding.set("Left", "12dp").unwrap();
        parsed.foreground = Some(Foreground::new(0.0, 0.0).with_padding(padding));

        parsed.foreground_inside_padding = false;
        assert_eq!(parsed.effective_padding(Direction::Ltr), (12.0, 0.0, 0.0, 0.0));

        parsed.foreground_inside_padding = true;
        assert_eq!(parsed.effective_padding(Direction::Ltr), (4.0, 0.0, 0.0, 0.0));
    }
}
