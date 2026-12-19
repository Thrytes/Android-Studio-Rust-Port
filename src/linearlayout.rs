//! LinearLayout measurement rules for the layout editor (catalog RS-121).
//!
//! `LinearLayout` is the most used ViewGroup in Android layouts, and its
//! children are not simply stacked: `android:layout_weight` hands the space that
//! is left on the main axis to the weighted children, `android:weightSum`
//! overrides the denominator, `android:gravity` and `android:layout_gravity`
//! decide where the line and each child sit, baselines align text in horizontal
//! lines, `measureWithLargestChild` equalises weighted children, and dividers
//! take space between them. The design surface has to reproduce all of that to
//! draw, validate and edit a layout, so this module is the headless half: it
//! parses the rules out of layout XML, keeps an editable model and solves the
//! line into concrete rectangles.
//!
//! Everything is `std`-only and free of crate references, so the file compiles
//! and tests on its own as a crate root.
//!
//! # 1. Layout XML subset
//!
//! [`parse`] is a tolerant XML reader. Comments, CDATA sections, declarations,
//! processing instructions, single or double quotes, unquoted attribute values,
//! valueless attributes, self-closing tags and unclosed tags are all accepted.
//! Every element whose local name is `LinearLayout` (`LinearLayout`,
//! `android.widget.LinearLayout`, ...) starts a [`Group`]; its direct element
//! children become [`Child`] entries. A nested LinearLayout is both a child of
//! its parent group and a group of its own. Malformed input is reported as an
//! [`Issue`], never a panic, and nesting deeper than [`MAX_XML_DEPTH`] is
//! reported and ignored.
//!
//! # 2. Container attributes
//!
//! ```text
//! android:id="@+id/root"                       group id
//! android:orientation="vertical"              horizontal (default) | vertical
//! android:gravity="center_horizontal"          where the line and children sit
//! android:weightSum="4"                        weight denominator override
//! android:baselineAligned="false"              horizontal baseline alignment
//! android:measureWithLargestChild="true"       equalise weighted children
//! android:showDividers="middle"                beginning | middle | end
//! android:divider="8dp"                       divider size, or a drawable name
//! android:padding="8dp"                       padding*, also Start/End
//! ```
//!
//! # 3. Child attributes
//!
//! ```text
//! android:id="@+id/title"                     view id (@+id/, @id/ or bare)
//! android:layout_width="48dp"                match_parent | wrap_content | Ndp
//! android:layout_height="wrap_content"       (same grammar)
//! android:layout_weight="1"                  share of the leftover main space
//! android:layout_gravity="center"             gravity inside the line
//! android:layout_margin="8dp"                all four sides
//! android:layout_marginStart="4dp"           start/end are direction-aware
//! android:layout_marginHorizontal="2dp"      left+right / top+bottom
//! android:visibility="gone"                 visible | invisible | gone
//! ```
//!
//! Lengths accept `dp`, `dip` and bare numbers only; other units are reported as
//! invalid instead of being silently reinterpreted. A `gone` child is skipped
//! entirely; an `invisible` child keeps its space.
//!
//! # 4. Measuring
//!
//! [`solve`] measures one group inside a container box, exactly like the
//! sibling RelativeLayout solver:
//!
//! - `match_parent` children fill the content box on that axis (minus margins),
//!   `wrap_content` children use the [`Measurement`] supplied by the renderer
//!   (zero when absent), and fixed lengths are used as written.
//! - The base main-axis size is the sum of the children plus margins plus
//!   dividers. The leftover space is `content - base` and may be negative.
//! - Every child with a positive weight receives `leftover * weight /
//!   weightSum` added to its main size (or is exactly that share when it was
//!   `0dp`). Negative leftover therefore shrinks weighted children, matching
//!   LinearLayout's second measure pass, and every size is clamped at zero.
//! - `weightSum` replaces the sum of weights when it is positive; a smaller
//!   value makes the shares exceed the leftover space (Android behaves the
//!   same way, so an overflow is reported instead of hidden).
//! - With `measureWithLargestChild`, weighted children are first raised to the
//!   largest child's main size, then the leftover is distributed.
//! - A horizontal line with `baselineAligned` aligns children that carry a
//!   baseline, and the line grows to fit the tallest ascent plus descent.
//!
//! Placement then follows Android's order: the container gravity positions the
//! whole line inside the content box, a child's `layout_gravity` wins over the
//! container gravity for that child's cross axis, and `fill` gravity stretches
//! the child. The main axis never reorders children - they are placed in
//! document order, separated by the requested dividers.
//!
//! # 5. Direction
//!
//! `start`/`end` margins and gravity resolve against [`Direction`]: in LTR
//! `start` is the left edge, in RTL it is the right one. Physical `left`/`right`
//! values always stay physical.

/// Most issues kept per document or solution; further issues are dropped.
pub const MAX_ISSUES: usize = 200;

/// Deepest XML nesting kept; deeper LinearLayouts are reported and ignored.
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

    /// Whether the child occupies space in the line.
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
    let number_end = text
        .rfind(|character: char| !character.is_ascii_alphabetic())
        .map(|index| index + 1)
        .unwrap_or(0);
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

/// Android gravity flags, optionally combined.
///
/// `start` and `end` are kept symbolic so [`Gravity::horizontal_offset`] can
/// resolve them against the preview direction.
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

    /// Whether the child should be stretched horizontally.
    pub fn fills_horizontal(self) -> bool {
        self.contains(Gravity::FILL_HORIZONTAL) || self.contains(Gravity::FILL)
    }

    /// Whether the child should be stretched vertically.
    pub fn fills_vertical(self) -> bool {
        self.contains(Gravity::FILL_VERTICAL) || self.contains(Gravity::FILL)
    }

    /// Offset of a `child`-wide box inside a `cell`-wide box.
    ///
    /// `center` wins over a side, and `right` wins over `left`, matching
    /// Android's `Gravity.apply`. `start`/`end` follow `direction`.
    pub fn horizontal_offset(self, cell: f32, child: f32, direction: Direction) -> f32 {
        let cell = cell.max(0.0);
        let child = child.max(0.0);
        if self.fills_horizontal() {
            return 0.0;
        }
        if self.contains(Gravity::CENTER_HORIZONTAL) {
            return (cell - child) / 2.0;
        }
        let rtl = direction.is_rtl();
        let right = self.contains(Gravity::RIGHT)
            || (self.contains(Gravity::END) && !rtl)
            || (self.contains(Gravity::START) && rtl);
        if right {
            cell - child
        } else {
            0.0
        }
    }

    /// Offset of a `child`-tall box inside a `cell`-tall box.
    pub fn vertical_offset(self, cell: f32, child: f32) -> f32 {
        let cell = cell.max(0.0);
        let child = child.max(0.0);
        if self.fills_vertical() {
            return 0.0;
        }
        if self.contains(Gravity::CENTER_VERTICAL) {
            return (cell - child) / 2.0;
        }
        if self.contains(Gravity::BOTTOM) {
            cell - child
        } else {
            0.0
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
// Orientation and dividers
// ---------------------------------------------------------------------------

/// `android:orientation` of a LinearLayout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Orientation {
    /// Children are placed left to right.
    Horizontal,
    /// Children are placed top to bottom.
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

    /// The attribute value for this orientation.
    pub fn xml(self) -> &'static str {
        match self {
            Orientation::Horizontal => "horizontal",
            Orientation::Vertical => "vertical",
        }
    }

    /// Whether children stack top to bottom.
    pub fn is_vertical(self) -> bool {
        self == Orientation::Vertical
    }
}

impl Default for Orientation {
    fn default() -> Self {
        // Android's LinearLayout defaults to horizontal.
        Orientation::Horizontal
    }
}

/// `android:showDividers` flags.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShowDividers {
    bits: u8,
}

impl ShowDividers {
    /// Draw a divider before the first child.
    pub const BEGINNING: ShowDividers = ShowDividers { bits: 0x01 };
    /// Draw a divider between children.
    pub const MIDDLE: ShowDividers = ShowDividers { bits: 0x02 };
    /// Draw a divider after the last child.
    pub const END: ShowDividers = ShowDividers { bits: 0x04 };

    /// Parse a `|`-separated value; unknown tokens are returned.
    pub fn parse(value: &str) -> (ShowDividers, Vec<String>) {
        let mut dividers = ShowDividers::default();
        let mut unknown = Vec::new();
        for token in value.split('|') {
            let token = token.trim();
            if token.is_empty() {
                continue;
            }
            let flag = match token {
                "beginning" => ShowDividers::BEGINNING,
                "middle" => ShowDividers::MIDDLE,
                "end" => ShowDividers::END,
                other => {
                    unknown.push(other.to_string());
                    continue;
                }
            };
            dividers = ShowDividers {
                bits: dividers.bits | flag.bits,
            };
        }
        (dividers, unknown)
    }

    /// The attribute value for these flags.
    pub fn xml(self) -> String {
        let mut parts: Vec<&str> = Vec::new();
        if self.contains(ShowDividers::BEGINNING) {
            parts.push("beginning");
        }
        if self.contains(ShowDividers::MIDDLE) {
            parts.push("middle");
        }
        if self.contains(ShowDividers::END) {
            parts.push("end");
        }
        parts.join("|")
    }

    /// Whether no divider position is requested.
    pub fn is_empty(self) -> bool {
        self.bits == 0
    }

    /// Whether every flag of `other` is set.
    pub fn contains(self, other: ShowDividers) -> bool {
        self.bits & other.bits == other.bits
    }
}

// ---------------------------------------------------------------------------
// Children and groups
// ---------------------------------------------------------------------------

/// One direct child of a LinearLayout.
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
    /// `android:layout_weight`; values `<= 0` take no share.
    pub weight: f32,
    /// `android:layout_gravity`.
    pub gravity: Gravity,
    /// `android:layout_margin*`.
    pub margins: Margins,
    /// `android:visibility`.
    pub visibility: Visibility,
}

impl Child {
    /// An empty child for `tag` (`wrap_content` on both axes).
    pub fn new(tag: impl Into<String>) -> Child {
        Child {
            tag: tag.into(),
            id: None,
            width: Length::WrapContent,
            height: Length::WrapContent,
            weight: 0.0,
            gravity: Gravity::default(),
            margins: Margins::default(),
            visibility: Visibility::Visible,
        }
    }

    /// Set the weight and return the child.
    pub fn with_weight(mut self, weight: f32) -> Child {
        self.weight = if weight.is_finite() && weight > 0.0 {
            weight
        } else {
            0.0
        };
        self
    }

    /// Set the child gravity and return the child.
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
        if self.weight > 0.0 {
            parts.push(format!(
                "android:layout_weight=\"{}\"",
                trim_number(self.weight)
            ));
        }
        if !self.gravity.is_empty() {
            parts.push(format!(
                "android:layout_gravity=\"{}\"",
                escape_attribute(&self.gravity.xml())
            ));
        }
        for (side, value) in [
            ("Left", self.margins.left),
            ("Top", self.margins.top),
            ("Right", self.margins.right),
            ("Bottom", self.margins.bottom),
        ] {
            if value != 0.0 {
                parts.push(format!(
                    "android:layout_margin{}=\"{}dp\"",
                    side,
                    trim_number(value)
                ));
            }
        }
        if let Some(start) = self.margins.start {
            parts.push(format!(
                "android:layout_marginStart=\"{}dp\"",
                trim_number(start)
            ));
        }
        if let Some(end) = self.margins.end {
            parts.push(format!(
                "android:layout_marginEnd=\"{}dp\"",
                trim_number(end)
            ));
        }
        if self.visibility != Visibility::Visible {
            parts.push(format!(
                "android:visibility=\"{}\"",
                self.visibility.xml()
            ));
        }
        parts.join(" ")
    }
}

/// One LinearLayout element and its direct children.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    /// Element name as written, e.g. `LinearLayout`.
    pub tag: String,
    /// `android:id` of the LinearLayout itself.
    pub id: Option<String>,
    /// `android:orientation`.
    pub orientation: Orientation,
    /// `android:gravity` of the container.
    pub gravity: Gravity,
    /// `android:weightSum`, when positive and finite.
    pub weight_sum: Option<f32>,
    /// `android:baselineAligned` (Android default: true).
    pub baseline_aligned: bool,
    /// `android:measureWithLargestChild`.
    pub measure_with_largest_child: bool,
    /// `android:showDividers`.
    pub show_dividers: ShowDividers,
    /// `android:divider` when it names a drawable instead of a size.
    pub divider: Option<String>,
    /// Divider size in dp when `android:divider` is a length.
    pub divider_size: f32,
    /// `android:padding*`.
    pub padding: Margins,
    /// Direct element children, in document order.
    pub children: Vec<Child>,
}

impl Group {
    /// An empty group for `tag`.
    pub fn new(tag: impl Into<String>) -> Group {
        Group {
            tag: tag.into(),
            id: None,
            orientation: Orientation::default(),
            gravity: Gravity::default(),
            weight_sum: None,
            baseline_aligned: true,
            measure_with_largest_child: false,
            show_dividers: ShowDividers::default(),
            divider: None,
            divider_size: 0.0,
            padding: Margins::default(),
            children: Vec::new(),
        }
    }

    /// Find a direct child by id.
    pub fn child(&self, id: &str) -> Option<&Child> {
        self.children
            .iter()
            .find(|child| child.id.as_deref() == Some(id))
    }

    /// The direct children in document order.
    pub fn children(&self) -> &[Child] {
        &self.children
    }

    /// Append a child and return its index.
    pub fn push_child(&mut self, child: Child) -> usize {
        self.children.push(child);
        self.children.len() - 1
    }

    /// Sum of the positive weights of the children that are not `gone`.
    pub fn total_weight(&self) -> f32 {
        self.children
            .iter()
            .filter(|child| child.visibility.takes_space())
            .map(|child| {
                if child.weight.is_finite() && child.weight > 0.0 {
                    child.weight
                } else {
                    0.0
                }
            })
            .sum()
    }

    /// The denominator used for weight distribution: `weightSum` when it is
    /// positive, otherwise [`Group::total_weight`].
    pub fn effective_weight_sum(&self) -> f32 {
        match self.weight_sum {
            Some(sum) if sum.is_finite() && sum > 0.0 => sum,
            _ => self.total_weight(),
        }
    }

    /// Serialize the group back to layout XML.
    ///
    /// The model is flat: children are emitted self-closing even when the
    /// source nested views inside them, and attributes the model does not keep
    /// (text, styles, ...) are dropped.
    pub fn to_xml(&self) -> String {
        let mut out = String::new();
        out.push('<');
        out.push_str(&self.tag);
        if let Some(id) = &self.id {
            out.push_str(&format!(" android:id=\"@+id/{}\"", escape_attribute(id)));
        }
        if self.orientation != Orientation::default() {
            out.push_str(&format!(
                " android:orientation=\"{}\"",
                self.orientation.xml()
            ));
        }
        if !self.gravity.is_empty() {
            out.push_str(&format!(
                " android:gravity=\"{}\"",
                escape_attribute(&self.gravity.xml())
            ));
        }
        if let Some(sum) = self.weight_sum {
            out.push_str(&format!(" android:weightSum=\"{}\"", trim_number(sum)));
        }
        if !self.baseline_aligned {
            out.push_str(" android:baselineAligned=\"false\"");
        }
        if self.measure_with_largest_child {
            out.push_str(" android:measureWithLargestChild=\"true\"");
        }
        if !self.show_dividers.is_empty() {
            out.push_str(&format!(
                " android:showDividers=\"{}\"",
                self.show_dividers.xml()
            ));
        }
        if let Some(divider) = &self.divider {
            out.push_str(&format!(" android:divider=\"{}\"", escape_attribute(divider)));
        } else if self.divider_size > 0.0 {
            out.push_str(&format!(
                " android:divider=\"{}dp\"",
                trim_number(self.divider_size)
            ));
        }
        for (side, value) in [
            ("Left", self.padding.left),
            ("Top", self.padding.top),
            ("Right", self.padding.right),
            ("Bottom", self.padding.bottom),
        ] {
            if value != 0.0 {
                out.push_str(&format!(
                    " android:padding{}=\"{}dp\"",
                    side,
                    trim_number(value)
                ));
            }
        }
        if let Some(start) = self.padding.start {
            out.push_str(&format!(" android:paddingStart=\"{}dp\"", trim_number(start)));
        }
        if let Some(end) = self.padding.end {
            out.push_str(&format!(" android:paddingEnd=\"{}dp\"", trim_number(end)));
        }
        out.push_str(">\n");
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

/// Parsed layout document: every LinearLayout group plus parse issues.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    /// Groups in document order.
    pub groups: Vec<Group>,
    /// Structural problems found while reading.
    pub issues: Vec<Issue>,
}

impl Layout {
    /// The first group, which is what a single-layout preview shows.
    pub fn first_group(&self) -> Option<&Group> {
        self.groups.first()
    }

    /// Find a group by its LinearLayout id.
    pub fn group(&self, id: &str) -> Option<&Group> {
        self.groups
            .iter()
            .find(|group| group.id.as_deref() == Some(id))
    }

    /// Every group in document order.
    pub fn groups(&self) -> &[Group] {
        &self.groups
    }

    /// Parse issues.
    pub fn issues(&self) -> &[Issue] {
        &self.issues
    }

    /// Number of groups.
    pub fn len(&self) -> usize {
        self.groups.len()
    }

    /// Whether no LinearLayout was found.
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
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
    /// `android:showDividers` has an unknown token.
    InvalidDivider,
    /// A boolean attribute is not `true` or `false`.
    InvalidBoolean,
    /// `android:visibility` is unknown.
    InvalidVisibility,
    /// A margin or padding value is invalid.
    InvalidMargin,
    /// A closing tag has no open element.
    UnexpectedCloseTag,
    /// An element was never closed.
    UnclosedTag,
    /// Two children share one id.
    DuplicateId,
    /// Nesting is deeper than [`MAX_XML_DEPTH`].
    TooDeep,
    /// The measured children do not fit the main axis.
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
            IssueKind::InvalidDivider => "invalid divider",
            IssueKind::InvalidBoolean => "invalid boolean",
            IssueKind::InvalidVisibility => "invalid visibility",
            IssueKind::InvalidMargin => "invalid margin",
            IssueKind::UnexpectedCloseTag => "unexpected closing tag",
            IssueKind::UnclosedTag => "unclosed tag",
            IssueKind::DuplicateId => "duplicate id",
            IssueKind::TooDeep => "too deep",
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

// ---------------------------------------------------------------------------
// Measuring
// ---------------------------------------------------------------------------

/// Measured size of one child, supplied by the renderer's text/bitmap pass.
#[derive(Clone, Debug, PartialEq)]
pub struct Measurement {
    /// View id the size belongs to.
    pub id: String,
    /// Measured width in dp.
    pub width: f32,
    /// Measured height in dp.
    pub height: f32,
    /// Baseline offset from the top, for baseline alignment.
    pub baseline: Option<f32>,
}

impl Measurement {
    /// A measurement without a baseline.
    pub fn new(id: impl Into<String>, width: f32, height: f32) -> Measurement {
        Measurement {
            id: id.into(),
            width: finite_or_zero(width).max(0.0),
            height: finite_or_zero(height).max(0.0),
            baseline: None,
        }
    }

    /// Attach a baseline offset.
    pub fn with_baseline(mut self, baseline: f32) -> Measurement {
        self.baseline = Some(finite_or_zero(baseline).max(0.0));
        self
    }
}

/// Options for [`solve`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SolveOptions {
    /// Direction of the preview, used by `start`/`end`.
    pub direction: Direction,
    /// Divider size in dp used when `android:divider` names a drawable.
    pub divider_size: f32,
}

impl Default for SolveOptions {
    fn default() -> Self {
        SolveOptions {
            direction: Direction::Ltr,
            divider_size: 0.0,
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
    /// Space the weight added to (or removed from) this child; zero when it
    /// has no weight.
    pub weight_share: f32,
}

/// Result of solving one group.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Solution {
    /// One placement per child that is not `gone`, in document order.
    pub placements: Vec<Placement>,
    /// Reference and measurement problems.
    pub issues: Vec<Issue>,
    /// Content box inside the container padding.
    pub content: Rect,
    /// Main-axis space consumed by children, margins and dividers.
    pub used_main: f32,
    /// Largest cross-axis child extent (or the content box when a child is
    /// `match_parent`).
    pub used_cross: f32,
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

    /// Whether nothing was placed.
    pub fn is_empty(&self) -> bool {
        self.placements.is_empty()
    }
}

/// One measured child during solving.
struct Entry {
    index: usize,
    id: Option<String>,
    visibility: Visibility,
    margins: (f32, f32, f32, f32),
    main: f32,
    cross: f32,
    baseline: Option<f32>,
    weight: f32,
    cross_match_parent: bool,
}

impl Entry {
    fn main_margins(&self, vertical: bool) -> f32 {
        if vertical {
            self.margins.1 + self.margins.3
        } else {
            self.margins.0 + self.margins.2
        }
    }

    fn cross_margins(&self, vertical: bool) -> f32 {
        if vertical {
            self.margins.0 + self.margins.2
        } else {
            self.margins.1 + self.margins.3
        }
    }
}

/// Solve one LinearLayout group into rectangles.
///
/// `container_width` and `container_height` are the box the group occupies in
/// the preview, in dp; `measurements` supplies the `wrap_content` sizes
/// (missing entries measure zero). Non-finite numbers are clamped to zero.
///
/// The returned [`Solution`] has one placement per non-`gone` child and
/// reports duplicate ids and main-axis overflow. See the module docs for the
/// measurement rules.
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
    let (pad_left, pad_top, pad_right, pad_bottom) = sanitize(
        group.padding.physical(options.direction),
    );
    let content = Rect::new(
        pad_left,
        pad_top,
        (width - pad_right).max(pad_left),
        (height - pad_bottom).max(pad_top),
    );
    let vertical = group.orientation.is_vertical();
    let content_main = if vertical {
        content.height()
    } else {
        content.width()
    };
    let content_cross = if vertical {
        content.width()
    } else {
        content.height()
    };

    // Duplicate ids are a document problem; report them once.
    let mut seen: Vec<&str> = Vec::new();
    for child in &group.children {
        if let Some(id) = child.id.as_deref() {
            if seen.contains(&id) {
                push_issue(
                    &mut issues,
                    Issue::new(
                        IssueKind::DuplicateId,
                        Some(id.to_string()),
                        format!("duplicate id @id/{}; the first element wins", id),
                    ),
                );
            }
            seen.push(id);
        }
    }

    // Measure every child that is not gone.
    let mut entries: Vec<Entry> = Vec::with_capacity(group.children.len());
    for (index, child) in group.children.iter().enumerate() {
        if child.visibility.is_gone() {
            continue;
        }
        let margins = sanitize(child.margins.physical(options.direction));
        let measurement = child
            .id
            .as_deref()
            .and_then(|id| measurements.iter().find(|item| item.id == id));
        let cross_length = if vertical { child.width } else { child.height };
        let main_length = if vertical { child.height } else { child.width };
        let cross_margin = if vertical {
            margins.0 + margins.2
        } else {
            margins.1 + margins.3
        };
        let main_margin = if vertical {
            margins.1 + margins.3
        } else {
            margins.0 + margins.2
        };
        let cross = match cross_length {
            Length::Fixed(value) => finite_or_zero(value).max(0.0),
            Length::MatchParent => (content_cross - cross_margin).max(0.0),
            Length::WrapContent => measurement
                .map(|item| {
                    let value = if vertical { item.width } else { item.height };
                    finite_or_zero(value).max(0.0)
                })
                .unwrap_or(0.0),
        };
        let main = match main_length {
            Length::Fixed(value) => finite_or_zero(value).max(0.0),
            Length::MatchParent => (content_main - main_margin).max(0.0),
            Length::WrapContent => measurement
                .map(|item| {
                    let value = if vertical { item.height } else { item.width };
                    finite_or_zero(value).max(0.0)
                })
                .unwrap_or(0.0),
        };
        let baseline = if !vertical && group.baseline_aligned {
            measurement.and_then(|item| item.baseline).map(|baseline| {
                finite_or_zero(baseline).max(0.0).min(cross)
            })
        } else {
            None
        };
        let weight = if child.weight.is_finite() && child.weight > 0.0 {
            child.weight
        } else {
            0.0
        };
        entries.push(Entry {
            index,
            id: child.id.clone(),
            visibility: child.visibility,
            margins,
            main,
            cross,
            baseline,
            weight,
            cross_match_parent: matches!(cross_length, Length::MatchParent),
        });
    }

    // measureWithLargestChild raises every weighted child to the largest one.
    if group.measure_with_largest_child {
        let largest = entries.iter().map(|entry| entry.main).fold(0.0, f32::max);
        for entry in &mut entries {
            if entry.weight > 0.0 {
                entry.main = largest;
            }
        }
    }

    // Divider space: only visible children count.
    let count = entries.len();
    let divider = if group.divider.is_some() || group.divider_size > 0.0 {
        let size = if group.divider_size > 0.0 {
            group.divider_size
        } else {
            options.divider_size
        };
        finite_or_zero(size).max(0.0)
    } else {
        0.0
    };
    let mut divider_count = 0usize;
    if count > 0 {
        if group.show_dividers.contains(ShowDividers::BEGINNING) {
            divider_count += 1;
        }
        if group.show_dividers.contains(ShowDividers::END) {
            divider_count += 1;
        }
    }
    if count > 1 && group.show_dividers.contains(ShowDividers::MIDDLE) {
        divider_count += count - 1;
    }

    let base_main: f32 = entries
        .iter()
        .map(|entry| entry.main + entry.main_margins(vertical))
        .sum::<f32>()
        + divider * divider_count as f32;
    let total_weight: f32 = entries.iter().map(|entry| entry.weight).sum();
    let weight_sum = match group.weight_sum {
        Some(sum) if sum.is_finite() && sum > 0.0 => sum,
        _ => total_weight,
    };
    let leftover = content_main - base_main;
    let mut shares: Vec<f32> = vec![0.0; entries.len()];
    if total_weight > 0.0 && weight_sum > 0.0 {
        for (slot, entry) in entries.iter_mut().enumerate() {
            if entry.weight > 0.0 {
                let share = leftover * entry.weight / weight_sum;
                shares[slot] = share;
                entry.main = (entry.main + share).max(0.0);
            }
        }
    }

    let used_main: f32 = entries
        .iter()
        .map(|entry| entry.main + entry.main_margins(vertical))
        .sum::<f32>()
        + divider * divider_count as f32;

    // Cross-axis extent, baseline adjustment for horizontal lines.
    let mut used_cross = entries
        .iter()
        .map(|entry| entry.cross + entry.cross_margins(vertical))
        .fold(0.0, f32::max);
    if entries.iter().any(|entry| entry.cross_match_parent) {
        used_cross = content_cross;
    }
    let mut max_baseline = 0.0f32;
    let mut max_descent = 0.0f32;
    let mut baseline_count = 0usize;
    for entry in &entries {
        if let Some(baseline) = entry.baseline {
            max_baseline = max_baseline.max(entry.margins.1 + baseline);
            max_descent = max_descent.max(entry.margins.3 + (entry.cross - baseline).max(0.0));
            baseline_count += 1;
        }
    }
    if baseline_count > 1 {
        used_cross = used_cross.max(max_baseline + max_descent);
    }

    // Container gravity positions the line inside the content box.
    let main_offset = if vertical {
        group.gravity.vertical_offset(content_main, used_main)
    } else {
        group
            .gravity
            .horizontal_offset(content_main, used_main, options.direction)
    }
    .max(0.0);
    let cross_offset = if vertical {
        group
            .gravity
            .horizontal_offset(content_cross, used_cross, options.direction)
    } else {
        group.gravity.vertical_offset(content_cross, used_cross)
    }
    .max(0.0);

    // Place children in document order.
    let main_start = if vertical { content.top } else { content.left };
    let cross_start = if vertical { content.left } else { content.top };
    let mut cursor = main_start + main_offset;
    if count > 0 && group.show_dividers.contains(ShowDividers::BEGINNING) {
        cursor += divider;
    }
    let mut placements: Vec<Placement> = Vec::with_capacity(entries.len());
    for (order, entry) in entries.iter().enumerate() {
        if order > 0 && group.show_dividers.contains(ShowDividers::MIDDLE) {
            cursor += divider;
        }
        let child = &group.children[entry.index];
        let (left, top, right, bottom) = entry.margins;

        // A child's fill gravity stretches it across the content box.
        let mut cross = entry.cross;
        let (cross_margin_start, cross_margin_end) = if vertical {
            (left, right)
        } else {
            (top, bottom)
        };
        if vertical && child.gravity.fills_horizontal() {
            cross = (content_cross - cross_margin_start - cross_margin_end).max(0.0);
        }
        if !vertical && child.gravity.fills_vertical() {
            cross = (content_cross - cross_margin_start - cross_margin_end).max(0.0);
        }

        let cross_gravity_base = if vertical {
            if child.gravity.has_horizontal() {
                child
                    .gravity
                    .horizontal_offset(content_cross, cross + cross_margin_start + cross_margin_end, options.direction)
            } else {
                cross_offset
            }
        } else if child.gravity.has_vertical() {
            child
                .gravity
                .vertical_offset(content_cross, cross + cross_margin_start + cross_margin_end)
        } else {
            cross_offset
        };
        let cross_position = cross_start + cross_gravity_base + cross_margin_start;

        let main_position = cursor + if vertical { top } else { left };
        let rect = if vertical {
            Rect::new(
                cross_position,
                main_position,
                cross_position + cross,
                main_position + entry.main,
            )
        } else {
            Rect::new(
                main_position,
                cross_position,
                main_position + entry.main,
                cross_position + cross,
            )
        };
        // Baseline alignment overrides the vertical position of text views.
        let rect = if !vertical && baseline_count > 1 {
            match entry.baseline {
                Some(baseline) => Rect::new(
                    rect.left,
                    content.top + cross_offset + (max_baseline - entry.margins.1 - baseline),
                    rect.right,
                    content.top
                        + cross_offset
                        + (max_baseline - entry.margins.1 - baseline)
                        + cross,
                ),
                None => rect,
            }
        } else {
            rect
        };
        placements.push(Placement {
            index: entry.index,
            id: entry.id.clone(),
            rect,
            visibility: entry.visibility,
            weight_share: shares[order],
        });
        cursor += if vertical {
            top + entry.main + bottom
        } else {
            left + entry.main + right
        };
    }
    if count > 0 && group.show_dividers.contains(ShowDividers::END) {
        cursor += divider;
    }
    let _ = cursor;

    if used_main > content_main + 0.5 {
        push_issue(
            &mut issues,
            Issue::new(
                IssueKind::Overflow,
                group.id.clone(),
                format!(
                    "children need {:.1}dp on the main axis but only {:.1}dp is available",
                    used_main, content_main
                ),
            ),
        );
    }

    Solution {
        placements,
        issues,
        content,
        used_main,
        used_cross,
    }
}

// ---------------------------------------------------------------------------
// XML scanning
// ---------------------------------------------------------------------------

/// One tag found by the scanner.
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
        let raw = &xml[index + 1..cursor];
        index = cursor + 1;
        if raw.is_empty() {
            continue;
        }
        let closing = raw.starts_with('/');
        let body = if closing { raw[1..].trim() } else { raw.trim() };
        let self_closing = body.ends_with('/');
        let body = if self_closing {
            body[..body.len() - 1].trim_end()
        } else {
            body
        };
        let name_end = body
            .find(|character: char| character.is_whitespace())
            .unwrap_or(body.len());
        let name = &body[..name_end];
        if name.is_empty() {
            continue;
        }
        let attrs = parse_attrs(&body[name_end..]);
        tags.push(Tag {
            name,
            attrs,
            closing,
            self_closing,
        });
    }
    tags
}

/// Parse `name="value"` pairs out of the attribute part of a start tag.
fn parse_attrs(input: &str) -> Vec<(&str, &str)> {
    let bytes = input.as_bytes();
    let mut attrs = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if index >= bytes.len() {
            break;
        }
        let name_start = index;
        while index < bytes.len()
            && !bytes[index].is_ascii_whitespace()
            && bytes[index] != b'='
            && bytes[index] != b'/'
        {
            index += 1;
        }
        let name = &input[name_start..index];
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if index >= bytes.len() || bytes[index] != b'=' {
            if !name.is_empty() {
                attrs.push((name, ""));
            }
            continue;
        }
        index += 1;
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if index >= bytes.len() {
            break;
        }
        let value;
        if bytes[index] == b'"' || bytes[index] == b'\'' {
            let quote = bytes[index];
            index += 1;
            let start = index;
            while index < bytes.len() && bytes[index] != quote {
                index += 1;
            }
            value = &input[start..index];
            if index < bytes.len() {
                index += 1;
            }
        } else {
            let start = index;
            while index < bytes.len() && !bytes[index].is_ascii_whitespace() {
                index += 1;
            }
            value = &input[start..index];
        }
        if !name.is_empty() {
            attrs.push((name, value));
        }
    }
    attrs
}

/// Local element name: `android.widget.LinearLayout` -> `LinearLayout`.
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
    let name = text.rsplit('/').next().unwrap_or(text);
    let name = name.rsplit(':').next().unwrap_or(name).trim();
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

// ---------------------------------------------------------------------------
// Parsing
// ---------------------------------------------------------------------------

/// Parse layout XML into LinearLayout groups.
///
/// Every element whose local name is `LinearLayout` becomes a [`Group`]. A
/// nested LinearLayout is both a child of its parent group and a group of its
/// own. Structural problems are collected in [`Layout::issues`] and never
/// abort parsing.
pub fn parse(xml: &str) -> Layout {
    let tags = scan_tags(xml);
    let mut layout = Layout::default();
    let mut stack: Vec<&str> = Vec::new();
    // (group index, nesting depth of the LinearLayout element)
    let mut open_groups: Vec<(usize, usize)> = Vec::new();

    for tag in tags {
        if tag.closing {
            match stack.iter().rposition(|open| *open == tag.name) {
                Some(position) => stack.truncate(position),
                None => {
                    if stack.len() < MAX_XML_DEPTH {
                        push_issue(
                            &mut layout.issues,
                            Issue::new(
                                IssueKind::UnexpectedCloseTag,
                                Some(tag.name.to_string()),
                                format!("closing tag </{}> has no open element", tag.name),
                            ),
                        );
                    }
                }
            }
            open_groups.retain(|(_, depth)| *depth < stack.len());
            continue;
        }

        let depth = stack.len();
        // A direct child of the innermost open LinearLayout.
        if let Some((group_index, group_depth)) = open_groups.last().copied() {
            if depth == group_depth + 1 {
                let child = parse_child(&tag, &mut layout.issues);
                layout.groups[group_index].children.push(child);
            }
        }

        if local_name(tag.name) == "LinearLayout" {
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
        match *name {
            "android:id" => group.id = normalize_id(&value),
            "android:orientation" => match Orientation::parse(&value) {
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
            "android:gravity" => {
                let (gravity, unknown) = Gravity::parse(&value);
                group.gravity = gravity;
                for token in unknown {
                    push_issue(
                        issues,
                        Issue::new(
                            IssueKind::InvalidGravity,
                            group.id.clone(),
                            format!("gravity token {:?} is unknown", token),
                        ),
                    );
                }
            }
            "android:weightSum" => match value.trim().parse::<f32>() {
                Ok(sum) if sum.is_finite() && sum > 0.0 => group.weight_sum = Some(sum),
                _ => push_issue(
                    issues,
                    Issue::new(
                        IssueKind::InvalidWeight,
                        group.id.clone(),
                        format!("weightSum {:?} is not a positive number", value),
                    ),
                ),
            },
            "android:baselineAligned" => match parse_bool(&value) {
                Some(flag) => group.baseline_aligned = flag,
                None => push_issue(
                    issues,
                    Issue::new(
                        IssueKind::InvalidBoolean,
                        group.id.clone(),
                        format!("baselineAligned {:?} is not true or false", value),
                    ),
                ),
            },
            "android:measureWithLargestChild" => match parse_bool(&value) {
                Some(flag) => group.measure_with_largest_child = flag,
                None => push_issue(
                    issues,
                    Issue::new(
                        IssueKind::InvalidBoolean,
                        group.id.clone(),
                        format!("measureWithLargestChild {:?} is not true or false", value),
                    ),
                ),
            },
            "android:showDividers" => {
                let (dividers, unknown) = ShowDividers::parse(&value);
                group.show_dividers = dividers;
                for token in unknown {
                    push_issue(
                        issues,
                        Issue::new(
                            IssueKind::InvalidDivider,
                            group.id.clone(),
                            format!("showDividers token {:?} is unknown", token),
                        ),
                    );
                }
            }
            "android:divider" => match parse_dp(&value) {
                Some(size) => {
                    group.divider = None;
                    group.divider_size = size.max(0.0);
                }
                None => {
                    group.divider = Some(value.clone());
                    group.divider_size = 0.0;
                }
            },
            other => {
                if let Some(suffix) = other.strip_prefix("android:padding") {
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
        let value = decode_entities(raw);
        match *name {
            "android:id" => child.id = normalize_id(&value),
            "android:layout_width" => {
                parse_length(&mut child.width, &value, "layout_width", child.id.clone(), issues)
            }
            "android:layout_height" => {
                parse_length(&mut child.height, &value, "layout_height", child.id.clone(), issues)
            }
            "android:layout_weight" => match value.trim().parse::<f32>() {
                Ok(weight) if weight.is_finite() && weight >= 0.0 => child.weight = weight,
                _ => push_issue(
                    issues,
                    Issue::new(
                        IssueKind::InvalidWeight,
                        child.id.clone(),
                        format!("layout_weight {:?} is not a non-negative number", value),
                    ),
                ),
            },
            "android:layout_gravity" => {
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
            "android:visibility" => match Visibility::parse(&value) {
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
                if let Some(suffix) = other.strip_prefix("android:layout_margin") {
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
            match character {
                Some(character) => Some((end + 1, character)),
                None => None,
            }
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

/// Zero every non-finite component.
fn sanitize(edges: (f32, f32, f32, f32)) -> (f32, f32, f32, f32) {
    (
        finite_or_zero(edges.0),
        finite_or_zero(edges.1),
        finite_or_zero(edges.2),
        finite_or_zero(edges.3),
    )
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
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<LinearLayout xmlns:android="http://schemas.android.com/apk/res/android"
    android:id="@+id/root"
    android:orientation="vertical"
    android:gravity="center_horizontal"
    android:weightSum="4"
    android:baselineAligned="false"
    android:measureWithLargestChild="true"
    android:showDividers="middle"
    android:divider="8dp"
    android:paddingStart="12dp"
    android:paddingTop="4dp">
    <TextView
        android:id="@+id/title"
        android:layout_width="match_parent"
        android:layout_height="wrap_content"
        android:layout_weight="1"
        android:layout_gravity="center_vertical"
        android:layout_marginStart="6dp"
        android:layout_marginBottom="2dp"
        android:text="Hello" />
    <Button
        android:id="@+id/action"
        android:layout_width="120dp"
        android:layout_height="48dp"
        android:visibility="gone" />
</LinearLayout>"#;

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
        let layout = parse(xml);
        let group = layout.first_group().expect("one LinearLayout");
        solve(group, width, height, measurements, options)
    }

    fn close(actual: f32, expected: f32) -> bool {
        (actual - expected).abs() < 0.01
    }

    #[test]
    fn parses_orientation_and_children() {
        let layout = parse(SAMPLE);
        assert_eq!(layout.len(), 1);
        let group = layout.first_group().unwrap();
        assert_eq!(group.id.as_deref(), Some("root"));
        assert_eq!(group.orientation, Orientation::Vertical);
        assert_eq!(group.children.len(), 2);
        assert_eq!(group.children[0].tag, "TextView");
        assert_eq!(group.children[0].id.as_deref(), Some("title"));
        assert_eq!(group.children[0].width, Length::MatchParent);
        assert_eq!(group.children[0].height, Length::WrapContent);
        assert!(close(group.children[0].weight, 1.0));
        assert!(group.children[1].visibility.is_gone());
        assert!(layout.issues.is_empty(), "{:?}", layout.issues);
    }

    #[test]
    fn orientation_defaults_to_horizontal() {
        let layout = parse("<LinearLayout><View /></LinearLayout>");
        assert_eq!(layout.first_group().unwrap().orientation, Orientation::Horizontal);
    }

    #[test]
    fn parses_gravity_weight_and_margins() {
        let xml = r#"<LinearLayout android:gravity="center|top">
            <View android:id="@+id/a" android:layout_weight="2"
                android:layout_gravity="end|bottom"
                android:layout_margin="4dp"
                android:layout_marginHorizontal="6dp" />
        </LinearLayout>"#;
        let layout = parse(xml);
        let group = layout.first_group().unwrap();
        assert!(group.gravity.contains(Gravity::CENTER_HORIZONTAL));
        assert!(group.gravity.contains(Gravity::TOP));
        let child = &group.children[0];
        assert!(close(child.weight, 2.0));
        assert!(child.gravity.contains(Gravity::END));
        assert!(child.gravity.contains(Gravity::BOTTOM));
        assert!(close(child.margins.top, 4.0));
        assert!(close(child.margins.left, 6.0));
        assert!(close(child.margins.right, 6.0));
        assert!(close(child.margins.bottom, 4.0));
    }

    #[test]
    fn parses_padding_dividers_and_flags() {
        let layout = parse(SAMPLE);
        let group = layout.first_group().unwrap();
        assert_eq!(group.show_dividers, ShowDividers::MIDDLE);
        assert!(close(group.divider_size, 8.0));
        assert_eq!(group.divider, None);
        assert!(!group.baseline_aligned);
        assert!(group.measure_with_largest_child);
        assert_eq!(group.weight_sum, Some(4.0));
        assert_eq!(group.padding.start, Some(12.0));
        assert!(close(group.padding.top, 4.0));
    }

    #[test]
    fn rtl_swaps_start_and_end_margins() {
        let xml = r#"<LinearLayout>
            <View android:id="@+id/a" android:layout_marginStart="5dp"
                android:layout_marginEnd="7dp" android:layout_marginLeft="1dp" />
        </LinearLayout>"#;
        let layout = parse(xml);
        let margins = layout.first_group().unwrap().children[0].margins;
        assert_eq!(margins.physical(Direction::Ltr), (5.0, 0.0, 7.0, 0.0));
        assert_eq!(margins.physical(Direction::Rtl), (7.0, 0.0, 5.0, 0.0));
    }

    #[test]
    fn weight_distributes_leftover_space() {
        let xml = r#"<LinearLayout android:orientation="vertical">
            <View android:id="@+id/a" android:layout_width="match_parent"
                android:layout_height="100dp" android:layout_weight="1" />
            <View android:id="@+id/b" android:layout_width="match_parent"
                android:layout_height="100dp" android:layout_weight="2" />
        </LinearLayout>"#;
        let solution = solve_xml(xml, 200.0, 300.0);
        let a = solution.rect("a").unwrap();
        let b = solution.rect("b").unwrap();
        assert!(close(a.height(), 133.333), "{:?}", a);
        assert!(close(b.height(), 166.667), "{:?}", b);
        assert!(close(b.top, a.bottom));
        assert!(close(solution.used_main, 300.0));
        assert!(solution.issues.is_empty(), "{:?}", solution.issues);
    }

    #[test]
    fn zero_sized_weighted_child_takes_its_share() {
        let xml = r#"<LinearLayout android:orientation="vertical">
            <View android:id="@+id/a" android:layout_width="match_parent"
                android:layout_height="0dp" android:layout_weight="1" />
            <View android:id="@+id/b" android:layout_width="match_parent"
                android:layout_height="100dp" />
        </LinearLayout>"#;
        let solution = solve_xml(xml, 200.0, 300.0);
        assert!(close(solution.rect("a").unwrap().height(), 200.0));
        assert!(close(solution.rect("b").unwrap().top, 200.0));
        assert!(close(
            solution.placement("a").unwrap().weight_share,
            200.0
        ));
    }

    #[test]
    fn weight_sum_overrides_the_denominator() {
        let xml = r#"<LinearLayout android:orientation="vertical" android:weightSum="4">
            <View android:id="@+id/a" android:layout_width="match_parent"
                android:layout_height="0dp" android:layout_weight="1" />
            <View android:id="@+id/b" android:layout_width="match_parent"
                android:layout_height="0dp" android:layout_weight="1" />
        </LinearLayout>"#;
        let solution = solve_xml(xml, 200.0, 300.0);
        assert!(close(solution.rect("a").unwrap().height(), 75.0));
        assert!(close(solution.rect("b").unwrap().height(), 75.0));
        assert!(close(solution.rect("b").unwrap().top, 75.0));
        assert!(close(solution.used_main, 150.0));
    }

    #[test]
    fn weights_shrink_when_children_overflow() {
        let xml = r#"<LinearLayout android:orientation="vertical">
            <View android:id="@+id/a" android:layout_width="match_parent"
                android:layout_height="80dp" android:layout_weight="1" />
            <View android:id="@+id/b" android:layout_width="match_parent"
                android:layout_height="80dp" android:layout_weight="1" />
        </LinearLayout>"#;
        let solution = solve_xml(xml, 200.0, 100.0);
        assert!(close(solution.rect("a").unwrap().height(), 50.0));
        assert!(close(solution.rect("b").unwrap().height(), 50.0));
        assert!(close(solution.rect("b").unwrap().top, 50.0));
        assert!(!solution
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::Overflow));
    }

    #[test]
    fn horizontal_weights_share_width() {
        let xml = r#"<LinearLayout android:orientation="horizontal">
            <View android:id="@+id/a" android:layout_width="0dp"
                android:layout_height="match_parent" android:layout_weight="1" />
            <View android:id="@+id/b" android:layout_width="0dp"
                android:layout_height="match_parent" android:layout_weight="1" />
        </LinearLayout>"#;
        let solution = solve_xml(xml, 300.0, 100.0);
        assert!(close(solution.rect("a").unwrap().width(), 150.0));
        assert!(close(solution.rect("b").unwrap().left, 150.0));
        assert!(close(solution.rect("b").unwrap().width(), 150.0));
    }

    #[test]
    fn container_gravity_positions_the_block() {
        let xml = r#"<LinearLayout android:orientation="vertical" android:gravity="center_vertical">
            <View android:id="@+id/a" android:layout_width="match_parent"
                android:layout_height="50dp" />
        </LinearLayout>"#;
        let solution = solve_xml(xml, 200.0, 200.0);
        assert!(close(solution.rect("a").unwrap().top, 75.0));
    }

    #[test]
    fn child_gravity_positions_inside_the_line() {
        let xml = r#"<LinearLayout android:orientation="vertical" android:gravity="left">
            <View android:id="@+id/a" android:layout_width="40dp"
                android:layout_height="20dp" android:layout_gravity="center_horizontal" />
        </LinearLayout>"#;
        let solution = solve_xml(xml, 200.0, 200.0);
        let rect = solution.rect("a").unwrap();
        assert!(close(rect.left, 80.0));
        assert!(close(rect.width(), 40.0));
    }

    #[test]
    fn match_parent_child_fills_the_content_box() {
        let xml = r#"<LinearLayout android:orientation="vertical">
            <View android:id="@+id/a" android:layout_width="match_parent"
                android:layout_height="match_parent"
                android:layout_marginLeft="10dp" android:layout_marginRight="10dp" />
        </LinearLayout>"#;
        let solution = solve_xml(xml, 200.0, 300.0);
        let rect = solution.rect("a").unwrap();
        assert!(close(rect.left, 10.0));
        assert!(close(rect.width(), 180.0));
        assert!(close(rect.height(), 300.0));
    }

    #[test]
    fn wrap_content_uses_supplied_measurements() {
        let xml = r#"<LinearLayout android:orientation="vertical">
            <View android:id="@+id/a" android:layout_width="wrap_content"
                android:layout_height="wrap_content" />
            <View android:id="@+id/b" android:layout_width="wrap_content"
                android:layout_height="wrap_content" />
        </LinearLayout>"#;
        let measurements = [
            Measurement::new("a", 33.0, 44.0),
            Measurement::new("b", 10.0, 20.0),
        ];
        let solution = solve_with(xml, 200.0, 300.0, &measurements, &SolveOptions::default());
        let a = solution.rect("a").unwrap();
        let b = solution.rect("b").unwrap();
        assert!(close(a.width(), 33.0));
        assert!(close(a.height(), 44.0));
        assert!(close(b.top, 44.0));
        // A child with no measurement collapses to zero.
        let solution = solve_xml(xml, 200.0, 300.0);
        assert!(close(solution.rect("a").unwrap().height(), 0.0));
    }

    #[test]
    fn gone_child_is_skipped_and_invisible_keeps_space() {
        let xml = r#"<LinearLayout android:orientation="vertical">
            <View android:id="@+id/a" android:layout_height="10dp" />
            <View android:id="@+id/b" android:layout_height="10dp"
                android:visibility="gone" />
            <View android:id="@+id/c" android:layout_height="10dp" />
        </LinearLayout>"#;
        let solution = solve_xml(xml, 100.0, 100.0);
        assert_eq!(solution.placements.len(), 2);
        assert!(solution.placement("b").is_none());
        assert!(close(solution.rect("c").unwrap().top, 10.0));

        let xml = xml.replace("gone", "invisible");
        let solution = solve_xml(&xml, 100.0, 100.0);
        assert_eq!(solution.placements.len(), 3);
        assert!(close(solution.rect("c").unwrap().top, 20.0));
        assert_eq!(
            solution.placement("b").unwrap().visibility,
            Visibility::Invisible
        );
    }

    #[test]
    fn baseline_alignment_shifts_text_children() {
        let xml = r#"<LinearLayout android:orientation="horizontal">
            <TextView android:id="@+id/a" android:layout_width="30dp"
                android:layout_height="wrap_content" />
            <TextView android:id="@+id/b" android:layout_width="30dp"
                android:layout_height="wrap_content" />
        </LinearLayout>"#;
        let measurements = [
            Measurement::new("a", 30.0, 20.0).with_baseline(15.0),
            Measurement::new("b", 30.0, 40.0).with_baseline(35.0),
        ];
        let solution = solve_with(xml, 100.0, 100.0, &measurements, &SolveOptions::default());
        assert!(close(solution.rect("a").unwrap().top, 20.0));
        assert!(close(solution.rect("b").unwrap().top, 0.0));
        assert!(close(solution.used_cross, 40.0));
    }

    #[test]
    fn measure_with_largest_child_equalises_weights() {
        let xml = r#"<LinearLayout android:orientation="vertical"
                android:measureWithLargestChild="true">
            <View android:id="@+id/a" android:layout_width="match_parent"
                android:layout_height="40dp" android:layout_weight="1" />
            <View android:id="@+id/b" android:layout_width="match_parent"
                android:layout_height="10dp" android:layout_weight="1" />
        </LinearLayout>"#;
        let solution = solve_xml(xml, 100.0, 100.0);
        assert!(close(solution.rect("a").unwrap().height(), 50.0));
        assert!(close(solution.rect("b").unwrap().height(), 50.0));

        let without = xml.replace(r#" android:measureWithLargestChild="true""#, "");
        let solution = solve_xml(&without, 100.0, 100.0);
        assert!(close(solution.rect("a").unwrap().height(), 65.0));
        assert!(close(solution.rect("b").unwrap().height(), 35.0));
    }

    #[test]
    fn dividers_take_space_between_children() {
        let xml = r#"<LinearLayout android:orientation="vertical"
                android:showDividers="middle" android:divider="10dp">
            <View android:id="@+id/a" android:layout_height="50dp" />
            <View android:id="@+id/b" android:layout_height="50dp" />
        </LinearLayout>"#;
        let solution = solve_xml(xml, 100.0, 200.0);
        assert!(close(solution.rect("a").unwrap().top, 0.0));
        assert!(close(solution.rect("b").unwrap().top, 60.0));
        assert!(close(solution.used_main, 110.0));

        let xml = xml.replace(r#"android:showDividers="middle""#, r#"android:showDividers="beginning|middle|end""#);
        let solution = solve_xml(&xml, 100.0, 200.0);
        assert!(close(solution.rect("a").unwrap().top, 10.0));
        assert!(close(solution.rect("b").unwrap().top, 70.0));
        assert!(close(solution.used_main, 130.0));
    }

    #[test]
    fn padding_is_subtracted_from_the_content_box() {
        let xml = r#"<LinearLayout android:orientation="vertical"
                android:paddingLeft="10dp" android:paddingTop="20dp"
                android:paddingRight="10dp" android:paddingBottom="20dp">
            <View android:id="@+id/a" android:layout_width="match_parent"
                android:layout_height="match_parent" />
        </LinearLayout>"#;
        let solution = solve_xml(xml, 200.0, 300.0);
        let rect = solution.rect("a").unwrap();
        assert!(close(rect.left, 10.0));
        assert!(close(rect.top, 20.0));
        assert!(close(rect.width(), 180.0));
        assert!(close(rect.height(), 260.0));
    }

    #[test]
    fn start_and_end_gravity_follow_direction() {
        let xml = r#"<LinearLayout android:orientation="vertical">
            <View android:id="@+id/a" android:layout_width="30dp"
                android:layout_height="10dp" android:layout_gravity="start" />
        </LinearLayout>"#;
        let ltr = solve_xml(xml, 100.0, 100.0);
        assert!(close(ltr.rect("a").unwrap().left, 0.0));
        let options = SolveOptions {
            direction: Direction::Rtl,
            ..SolveOptions::default()
        };
        let rtl = solve_with(xml, 100.0, 100.0, &[], &options);
        assert!(close(rtl.rect("a").unwrap().left, 70.0));
    }

    #[test]
    fn duplicate_ids_are_reported() {
        let xml = r#"<LinearLayout>
            <View android:id="@+id/a" android:layout_height="10dp" />
            <View android:id="@+id/a" android:layout_height="10dp" />
        </LinearLayout>"#;
        let solution = solve_xml(xml, 100.0, 100.0);
        assert!(solution
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::DuplicateId));
    }

    #[test]
    fn malformed_attributes_are_reported() {
        let xml = r#"<LinearLayout android:orientation="diagonal"
                android:gravity="middle_earth" android:showDividers="sideways">
            <View android:id="@+id/a" android:layout_width="12furlong"
                android:layout_weight="heavy" android:visibility="invisible-ish"
                android:layout_margin="wide" />
        </LinearLayout>"#;
        let layout = parse(xml);
        let kinds: Vec<IssueKind> = layout.issues.iter().map(|issue| issue.kind).collect();
        for expected in [
            IssueKind::InvalidOrientation,
            IssueKind::InvalidGravity,
            IssueKind::InvalidDivider,
            IssueKind::InvalidDimension,
            IssueKind::InvalidWeight,
            IssueKind::InvalidVisibility,
            IssueKind::InvalidMargin,
        ] {
            assert!(kinds.contains(&expected), "missing {:?} in {:?}", expected, kinds);
        }
    }

    #[test]
    fn malformed_xml_never_panics() {
        let inputs = [
            "",
            "<",
            "<<<<>>>>",
            "<LinearLayout",
            "<LinearLayout><",
            "</LinearLayout>",
            "<LinearLayout android:orientation=\"vertical\">",
            "<!DOCTYPE html><LinearLayout>&#x1F600;&bogus;</LinearLayout>",
            "<?xml version=\"1.0\"?><LinearLayout/>",
            "<LinearLayout><View android:layout_width='unterminated></LinearLayout>",
        ];
        for input in inputs {
            let layout = parse(input);
            if let Some(group) = layout.first_group() {
                let _ = solve(group, 100.0, 100.0, &[], &SolveOptions::default());
            }
        }

        let deep = format!(
            "{}<View />{}",
            "<LinearLayout>".repeat(300),
            "</LinearLayout>".repeat(300)
        );
        let layout = parse(&deep);
        assert!(layout
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::TooDeep));
    }

    #[test]
    fn xml_round_trip_preserves_the_model() {
        let layout = parse(SAMPLE);
        let group = layout.first_group().unwrap();
        let emitted = group.to_xml();
        let reparsed = parse(&emitted);
        assert!(reparsed.issues.is_empty(), "{:?}", reparsed.issues);
        assert_eq!(&reparsed.groups[0], group);
    }

    #[test]
    fn non_finite_inputs_are_clamped() {
        let mut child = Child::new("View");
        child.width = Length::Fixed(f32::NAN);
        child.height = Length::Fixed(f32::INFINITY);
        let mut group = Group::new("LinearLayout");
        group.children.push(child);
        let measurements = [Measurement::new("x", f32::NAN, f32::INFINITY)];
        let options = SolveOptions {
            direction: Direction::Ltr,
            divider_size: f32::NAN,
        };
        let solution = solve(&group, f32::NAN, f32::INFINITY, &measurements, &options);
        for placement in &solution.placements {
            assert!(placement.rect.left.is_finite());
            assert!(placement.rect.top.is_finite());
            assert!(placement.rect.right.is_finite());
            assert!(placement.rect.bottom.is_finite());
        }
        assert!(solution.used_main.is_finite());
        assert!(solution.used_cross.is_finite());
    }

    #[test]
    fn zero_container_produces_empty_rects() {
        let xml = r#"<LinearLayout android:orientation="vertical">
            <View android:id="@+id/a" android:layout_width="match_parent"
                android:layout_height="match_parent" />
        </LinearLayout>"#;
        let solution = solve_xml(xml, 0.0, 0.0);
        let rect = solution.rect("a").unwrap();
        assert!(rect.is_empty());
    }

    #[test]
    fn overflow_is_reported() {
        let xml = r#"<LinearLayout android:orientation="vertical">
            <View android:layout_height="80dp" />
            <View android:layout_height="80dp" />
        </LinearLayout>"#;
        let solution = solve_xml(xml, 100.0, 100.0);
        assert!(solution
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::Overflow));
    }

    #[test]
    fn decode_entities_handles_known_and_unknown() {
        assert_eq!(
            decode_entities("a&amp;b&lt;c&gt;d&quot;e&apos;f&#65;&#x42;&bogus;"),
            "a&b<c>d\"e'fAB&bogus;"
        );
    }

    #[test]
    fn length_and_dp_parsing() {
        assert_eq!(parse_dp("16dp"), Some(16.0));
        assert_eq!(parse_dp("1.5dip"), Some(1.5));
        assert_eq!(parse_dp("8"), Some(8.0));
        assert_eq!(parse_dp("-8dp"), Some(-8.0));
        assert_eq!(parse_dp("12px"), None);
        assert_eq!(parse_dp(""), None);
        assert_eq!(parse_dp("dp"), None);
        assert_eq!(Length::parse("match_parent"), Some(Length::MatchParent));
        assert_eq!(Length::parse("fill_parent"), Some(Length::MatchParent));
        assert_eq!(Length::parse("wrap_content"), Some(Length::WrapContent));
        assert_eq!(Length::parse("48dp"), Some(Length::Fixed(48.0)));
        assert_eq!(Length::Fixed(48.0).xml(), "48dp");
        assert_eq!(trim_number(133.3333), "133.333");
        assert_eq!(trim_number(2.0), "2");
        assert_eq!(trim_number(f32::NAN), "0");
    }

    #[test]
    fn gravity_parsing_and_offsets() {
        let (gravity, unknown) = Gravity::parse("center|top|bogus");
        assert_eq!(unknown, vec!["bogus".to_string()]);
        assert!(gravity.contains(Gravity::CENTER_HORIZONTAL));
        assert!(gravity.contains(Gravity::TOP));
        assert_eq!(gravity.horizontal_offset(100.0, 20.0, Direction::Ltr), 40.0);
        assert_eq!(gravity.vertical_offset(100.0, 20.0), 40.0);

        let (right, _) = Gravity::parse("right");
        assert_eq!(right.horizontal_offset(100.0, 20.0, Direction::Ltr), 80.0);
        let (start, _) = Gravity::parse("start");
        assert_eq!(start.horizontal_offset(100.0, 20.0, Direction::Ltr), 0.0);
        assert_eq!(start.horizontal_offset(100.0, 20.0, Direction::Rtl), 80.0);
        assert_eq!(Gravity::CENTER.xml(), "center");
        assert_eq!(Gravity::BOTTOM.vertical_offset(50.0, 10.0), 40.0);
    }
}
