//! CoordinatorLayout, AppBarLayout and CollapsingToolbarLayout model for the
//! layout editor (catalog RS-121).
//!
//! `CoordinatorLayout` is the container that coordinates its children through
//! layout parameters and behaviors: an `AppBarLayout` collapses while a
//! scrolling view consumes nested scroll, a `CollapsingToolbarLayout` pins or
//! parallaxes its children, and anchors keep one child positioned relative to
//! another. A design surface has to reproduce that model to preview a screen,
//! so this module is the headless half: it parses the relevant XML, keeps the
//! parameters, computes the app-bar ranges and offsets and resolves the anchor
//! graph. No egui, no Android SDK, no file access.
//!
//! Everything is `std`-only and free of crate references, so the file compiles
//! and tests on its own as a crate root.
//!
//! # 1. XML subset
//!
//! [`parse`] is a tolerant XML reader. Comments, CDATA sections, declarations,
//! processing instructions, `DOCTYPE`, single or double quotes, unquoted
//! attribute values, valueless attributes, self-closing tags and unclosed tags
//! are all accepted. The five predefined entities and numeric character
//! references are decoded. Malformed input is reported as an [`Issue`], never
//! a panic, and nesting deeper than [`MAX_XML_DEPTH`] is reported and ignored.
//!
//! Attribute names may be written with or without their namespace prefix
//! (`android:layout_height` and `layout_height` are the same rule); a fully
//! qualified name wins over a bare one.
//!
//! # 2. Recognised elements
//!
//! The local name after the last dot decides the element type, so
//! `androidx.coordinatorlayout.widget.CoordinatorLayout` and
//! `CoordinatorLayout` are the same container.
//!
//! ```text
//! CoordinatorLayout         container; its direct children are layout params
//! AppBarLayout              app bar; its direct children are collapsible views
//! CollapsingToolbarLayout   a child of AppBarLayout, usually with pin/parallax
//! <anything else>           an ordinary child
//! ```
//!
//! # 3. Attributes
//!
//! ```text
//! android:id="@+id/name"                          view id (@+id/, @id/ or bare)
//! android:layout_height="256dp"                  measured height, dp or bare
//! android:minHeight="56dp"                       minimum visible height
//! android:layout_margin="8dp"                    top and bottom margins
//! android:layout_marginVertical="8dp"            top and bottom margins
//! android:layout_marginTop="4dp"                 one side
//! android:layout_marginBottom="4dp"              one side
//! android:visibility="gone"                     visible | invisible | gone
//! app:layout_scrollFlags="scroll|enterAlways"    AppBarLayout scroll flags
//! app:layout_collapseMode="pin"                  none | pin | parallax
//! app:layout_collapseParallaxMultiplier="0.5"    parallax speed, clamped [0,1]
//! app:layout_behavior="...ScrollingViewBehavior" class name, kept verbatim
//! app:layout_anchor="@id/app_bar"                view this child is anchored to
//! app:layout_anchorGravity="top|start"           where the anchor attaches
//! app:layout_keyline="1"                        Coordinator keyline index
//! app:liftOnScroll="true"                        AppBarLayout lifted state
//! ```
//!
//! Lengths accept `dp`, `dip` and bare numbers; `match_parent`,
//! `wrap_content`, `fill_parent`, `@dimen/...` and `?attr/...` are kept as
//! "measured elsewhere" - the renderer supplies the concrete size, so they are
//! not reported as errors. Any other unit is [`IssueKind::InvalidLength`].
//!
//! # 4. Scroll flags
//!
//! ```text
//! scroll                  the view scrolls off with the content
//! enterAlways             the view returns immediately when scrolling down
//! exitUntilCollapsed      collapse down to the minimum height, then stop
//! enterAlwaysCollapsed    the quick return first shows only the minimum height
//! snap                    snap to expanded or collapsed after a fling
//! snapMargins             snap against the margins
//! noScroll                clears every flag parsed so far
//! ```
//!
//! Tokens separated by `|`, `,` or whitespace; unknown tokens are ignored.
//!
//! # 5. App-bar ranges
//!
//! Offsets follow the nested-scroll convention of AppBarLayout: `0` is fully
//! expanded and `-total_scroll_range()` is fully collapsed.
//!
//! - [`AppBar::total_scroll_range`] sums the leading children that carry
//!   `scroll` (stopping at the first child that does not), caps the sum at the
//!   app-bar height and subtracts the minimum height.
//! - [`AppBar::down_pre_scroll_range`] is the part that expands immediately
//!   when dragging down: the trailing run of quick-return children
//!   (`scroll|enterAlways`), counting `enterAlwaysCollapsed` as the minimum
//!   height only. It never exceeds the total scroll range.
//! - [`AppBar::up_pre_scroll_range`] equals the total scroll range: scrolling
//!   up collapses the bar before the content moves.
//! - [`AppBar::offset_for_scroll`] moves an offset by a scroll delta `dy`
//!   (positive = content scrolls up = collapse).
//! - [`AppBar::snap_target`] rounds an offset to the nearer end when a child
//!   declares `snap`.
//! - [`AppBar::child_translation`] gives each child's screen-space y offset
//!   from its expanded position: the bar offset for `none`, a fraction of it
//!   for `parallax`, and a top-pinned value for `pin`.
//! - [`AppBar::collapse_fraction`] and [`AppBar::title_scale`] drive the
//!   collapsing title.
//!
//! # 6. Anchor graph
//!
//! [`Document::anchors`] pairs every anchored child with its target,
//! [`Document::anchor_order`] topologically orders them (an anchor before the
//! views that depend on it) and [`Document::anchor_cycle`] reports a circular
//! dependency as the cycle path, because CoordinatorLayout rejects one at
//! runtime. An anchor whose target has no `android:id` in the same document is
//! reported as [`IssueKind::UnresolvedAnchor`].

/// Deepest XML nesting kept; deeper elements are reported and ignored.
pub const MAX_XML_DEPTH: usize = 128;

/// Most issues kept for one document; further issues are dropped.
pub const MAX_ISSUES: usize = 200;

// ---------------------------------------------------------------------------
// Issues
// ---------------------------------------------------------------------------

/// What went wrong while reading a document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IssueKind {
    /// A start tag never got a matching close tag.
    UnclosedTag,
    /// A close tag did not match anything that is open.
    UnexpectedCloseTag,
    /// A start tag ran to the end of the input before `>`.
    UnterminatedTag,
    /// `<!--` without a closing `-->`.
    UnterminatedComment,
    /// `<![CDATA[` without a closing `]]>`.
    UnterminatedCdata,
    /// A quoted attribute value ran to the end of the input.
    UnterminatedQuote,
    /// Nesting deeper than [`MAX_XML_DEPTH`].
    TooDeep,
    /// The same attribute appears twice on one element.
    DuplicateAttribute,
    /// A second root element after the first one.
    ExtraRootElement,
    /// A length attribute is not a dp-compatible dimension.
    InvalidLength,
    /// A numeric attribute such as `layout_keyline` is not a number.
    InvalidNumber,
    /// An unknown `layout_collapseMode` value.
    InvalidCollapseMode,
    /// An anchor points at a view id that is not declared here.
    UnresolvedAnchor,
}

/// One diagnostic with the line it happened on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Issue {
    pub kind: IssueKind,
    /// 1-based line in the input.
    pub line: usize,
    /// Human-readable detail, for example the offending tag or value.
    pub detail: String,
}

fn push_issue(issues: &mut Vec<Issue>, kind: IssueKind, line: usize, detail: String) {
    if issues.len() < MAX_ISSUES {
        issues.push(Issue {
            kind,
            line,
            detail,
        });
    }
}

// ---------------------------------------------------------------------------
// Lengths
// ---------------------------------------------------------------------------

/// Parse an Android dimension written in dp space.
///
/// Accepts a number with the `dp` or `dip` unit, or a bare number, and returns
/// `None` for anything else - including `match_parent`, `wrap_content`,
/// resource references and other units, which the caller resolves before the
/// model is solved.
pub fn parse_dp(text: &str) -> Option<f32> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let split = text
        .find(|c: char| c.is_ascii_alphabetic())
        .unwrap_or(text.len());
    let (number, unit) = text.split_at(split);
    let value: f32 = number.trim().parse().ok()?;
    if !value.is_finite() {
        return None;
    }
    match unit.trim().to_ascii_lowercase().as_str() {
        "" | "dp" | "dip" => Some(value),
        _ => None,
    }
}

/// Values that stand for a size the renderer measures later.
fn is_measured_elsewhere(value: &str) -> bool {
    matches!(
        value.trim(),
        "match_parent" | "wrap_content" | "fill_parent" | ""
    ) || value.trim().starts_with('@')
        || value.trim().starts_with('?')
}

/// Parse a length attribute, reporting literal values that are not dp.
fn length_attr(
    value: &str,
    name: &str,
    line: usize,
    issues: &mut Vec<Issue>,
) -> Option<f32> {
    if is_measured_elsewhere(value) {
        return None;
    }
    match parse_dp(value) {
        Some(v) => Some(v),
        None => {
            push_issue(
                issues,
                IssueKind::InvalidLength,
                line,
                format!("{name}=\"{}\" is not a dp length", value.trim()),
            );
            None
        }
    }
}

fn number_attr<T: std::str::FromStr>(
    value: &str,
    name: &str,
    line: usize,
    issues: &mut Vec<Issue>,
) -> Option<T> {
    match value.trim().parse::<T>() {
        Ok(v) => Some(v),
        Err(_) => {
            push_issue(
                issues,
                IssueKind::InvalidNumber,
                line,
                format!("{name}=\"{}\" is not a number", value.trim()),
            );
            None
        }
    }
}

// ---------------------------------------------------------------------------
// Visibility
// ---------------------------------------------------------------------------

/// Android view visibility.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visibility {
    Visible,
    Invisible,
    Gone,
}

impl Visibility {
    /// Parse `visible`, `invisible` or `gone` (case-insensitive, trimmed).
    /// Anything else is `visible`, matching Android's default.
    pub fn parse(text: &str) -> Visibility {
        match text.trim().to_ascii_lowercase().as_str() {
            "gone" => Visibility::Gone,
            "invisible" => Visibility::Invisible,
            _ => Visibility::Visible,
        }
    }

    /// `gone` children take no space in the layout.
    pub fn is_gone(self) -> bool {
        self == Visibility::Gone
    }

    /// Whether the view occupies space (`visible` or `invisible`).
    pub fn takes_space(self) -> bool {
        !self.is_gone()
    }

    /// The attribute spelling written back to XML.
    pub fn as_str(self) -> &'static str {
        match self {
            Visibility::Visible => "visible",
            Visibility::Invisible => "invisible",
            Visibility::Gone => "gone",
        }
    }
}

impl Default for Visibility {
    fn default() -> Self {
        Visibility::Visible
    }
}

// ---------------------------------------------------------------------------
// Gravity
// ---------------------------------------------------------------------------

/// Android gravity bits, used by `layout_anchorGravity`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gravity(pub u32);

impl Gravity {
    pub const TOP: u32 = 1 << 0;
    pub const BOTTOM: u32 = 1 << 1;
    /// `left` as well as `start`.
    pub const START: u32 = 1 << 2;
    /// `right` as well as `end`.
    pub const END: u32 = 1 << 3;
    pub const CENTER_VERTICAL: u32 = 1 << 4;
    pub const CENTER_HORIZONTAL: u32 = 1 << 5;
    pub const FILL: u32 = 1 << 6;

    /// Parse a `|`-separated gravity list. Unknown names are ignored.
    pub fn parse(text: &str) -> Gravity {
        let mut bits = 0u32;
        for token in text.split('|') {
            match token.trim().to_ascii_lowercase().as_str() {
                "top" => bits |= Self::TOP,
                "bottom" => bits |= Self::BOTTOM,
                "left" | "start" => bits |= Self::START,
                "right" | "end" => bits |= Self::END,
                "center_vertical" => bits |= Self::CENTER_VERTICAL,
                "center_horizontal" => bits |= Self::CENTER_HORIZONTAL,
                "center" => bits |= Self::CENTER_VERTICAL | Self::CENTER_HORIZONTAL,
                "fill" | "fill_vertical" | "fill_horizontal" => bits |= Self::FILL,
                _ => {}
            }
        }
        Gravity(bits)
    }

    pub fn bits(self) -> u32 {
        self.0
    }

    pub fn contains(self, bits: u32) -> bool {
        self.0 & bits == bits
    }
}

impl Default for Gravity {
    fn default() -> Self {
        Gravity(0)
    }
}

// ---------------------------------------------------------------------------
// Scroll flags
// ---------------------------------------------------------------------------

/// The `app:layout_scrollFlags` bit set of an AppBarLayout child.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScrollFlags(u32);

impl ScrollFlags {
    pub const SCROLL: u32 = 1;
    pub const ENTER_ALWAYS: u32 = 2;
    pub const EXIT_UNTIL_COLLAPSED: u32 = 4;
    pub const ENTER_ALWAYS_COLLAPSED: u32 = 8;
    pub const SNAP: u32 = 16;
    pub const SNAP_MARGINS: u32 = 32;

    /// Parse `|`-separated flag names; unknown tokens are ignored and
    /// `noScroll` clears everything parsed before it.
    pub fn parse(text: &str) -> ScrollFlags {
        let mut bits = 0u32;
        for token in text.split(|c: char| c == '|' || c == ',' || c.is_whitespace()) {
            match token.trim() {
                "" => {}
                "scroll" => bits |= Self::SCROLL,
                "enterAlways" => bits |= Self::ENTER_ALWAYS,
                "exitUntilCollapsed" => bits |= Self::EXIT_UNTIL_COLLAPSED,
                "enterAlwaysCollapsed" => bits |= Self::ENTER_ALWAYS_COLLAPSED,
                "snap" => bits |= Self::SNAP,
                "snapMargins" => bits |= Self::SNAP_MARGINS,
                "noScroll" => bits = 0,
                _ => {}
            }
        }
        ScrollFlags(bits)
    }

    pub fn bits(self) -> u32 {
        self.0
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub fn contains(self, flag: u32) -> bool {
        self.0 & flag == flag
    }

    /// `scroll|enterAlways`: the view returns immediately when scrolling down.
    pub fn quick_return(self) -> bool {
        self.contains(Self::SCROLL) && self.contains(Self::ENTER_ALWAYS)
    }
}

impl Default for ScrollFlags {
    fn default() -> Self {
        ScrollFlags(0)
    }
}

// ---------------------------------------------------------------------------
// Collapse mode
// ---------------------------------------------------------------------------

/// How a child of a CollapsingToolbarLayout moves while the app bar collapses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CollapseMode {
    /// Moves with the app bar.
    None,
    /// Stays pinned at the top edge.
    Pin,
    /// Moves at a fraction of the app bar's speed.
    Parallax,
}

impl CollapseMode {
    /// Parse `none`, `pin` or `parallax` (case-insensitive). Unknown values
    /// are `none`; the XML reader reports them separately.
    pub fn parse(text: &str) -> CollapseMode {
        match text.trim().to_ascii_lowercase().as_str() {
            "pin" => CollapseMode::Pin,
            "parallax" => CollapseMode::Parallax,
            _ => CollapseMode::None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            CollapseMode::None => "none",
            CollapseMode::Pin => "pin",
            CollapseMode::Parallax => "parallax",
        }
    }
}

impl Default for CollapseMode {
    fn default() -> Self {
        CollapseMode::None
    }
}

// ---------------------------------------------------------------------------
// Sanitising float helpers
// ---------------------------------------------------------------------------

/// A finite, non-negative dimension; NaN and infinities become zero.
fn san(value: f32) -> f32 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    }
}

/// Clamp that never panics: tolerates NaN input and reversed bounds.
fn clampf(value: f32, low: f32, high: f32) -> f32 {
    if low > high {
        return low;
    }
    if value.is_nan() {
        low
    } else if value < low {
        low
    } else if value > high {
        high
    } else {
        value
    }
}

// ---------------------------------------------------------------------------
// Child
// ---------------------------------------------------------------------------

/// One direct child of a CoordinatorLayout or AppBarLayout and its parameters.
///
/// `height` and `min_height` are measured sizes: XML literal lengths seed them,
/// and a renderer fills in what `match_parent` / `wrap_content` resolve to.
#[derive(Clone, Debug, PartialEq)]
pub struct Child {
    /// Tag exactly as written, for example `com.google.android.material.appbar.AppBarLayout`.
    pub tag: String,
    pub id: Option<String>,
    /// Measured height in dp.
    pub height: f32,
    /// Minimum height the view keeps when collapsed.
    pub min_height: f32,
    pub top_margin: f32,
    pub bottom_margin: f32,
    pub visibility: Visibility,
    pub scroll_flags: ScrollFlags,
    pub collapse_mode: CollapseMode,
    /// Parallax speed, default `0.5` like CollapsingToolbarLayout.LayoutParams.
    pub parallax_multiplier: f32,
    /// `app:layout_behavior`, kept verbatim (a class or resource name).
    pub behavior: Option<String>,
    /// `app:layout_anchor` target id.
    pub anchor: Option<String>,
    pub anchor_gravity: Gravity,
    /// `app:layout_keyline` index.
    pub keyline: Option<i32>,
}

impl Child {
    /// A child with Android's defaults: visible, no flags, no margins.
    pub fn new(tag: &str) -> Child {
        Child {
            tag: tag.to_string(),
            id: None,
            height: 0.0,
            min_height: 0.0,
            top_margin: 0.0,
            bottom_margin: 0.0,
            visibility: Visibility::Visible,
            scroll_flags: ScrollFlags::default(),
            collapse_mode: CollapseMode::None,
            parallax_multiplier: 0.5,
            behavior: None,
            anchor: None,
            anchor_gravity: Gravity::default(),
            keyline: None,
        }
    }

    /// The local tag name, after the last dot.
    pub fn local_name(&self) -> &str {
        local_name(&self.tag)
    }

    /// Total vertical space the child occupies in a stack: height and margins.
    /// `gone` children take none.
    pub fn vertical_extent(&self) -> f32 {
        if self.visibility.is_gone() {
            return 0.0;
        }
        san(self.height) + san(self.top_margin) + san(self.bottom_margin)
    }
}

impl Default for Child {
    fn default() -> Self {
        Child::new("View")
    }
}

// ---------------------------------------------------------------------------
// AppBar
// ---------------------------------------------------------------------------

/// One AppBarLayout: the height that can collapse and the children that do it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AppBar {
    pub id: Option<String>,
    /// Measured height in dp.
    pub height: f32,
    /// Height that stays visible when fully collapsed (usually the toolbar).
    pub min_height: f32,
    /// `app:liftOnScroll` on the AppBarLayout.
    pub lifted: bool,
    pub children: Vec<Child>,
}

impl AppBar {
    pub fn new(height: f32, min_height: f32) -> AppBar {
        AppBar {
            id: None,
            height,
            min_height,
            lifted: false,
            children: Vec::new(),
        }
    }

    pub fn push(&mut self, child: Child) {
        self.children.push(child);
    }

    /// First child whose id is `id`; `@+id/` and `@id/` prefixes are accepted.
    pub fn child(&self, id: &str) -> Option<&Child> {
        let wanted = strip_id_prefix(id);
        self.children
            .iter()
            .find(|child| child.id.as_deref() == Some(wanted))
    }

    /// How far the app bar can collapse: `0` when nothing scrolls.
    ///
    /// The leading run of children with `scroll` counts; the run stops at the
    /// first child without it. The sum is capped at the app-bar height and the
    /// minimum height is subtracted.
    pub fn total_scroll_range(&self) -> f32 {
        let height = san(self.height);
        let min_height = san(self.min_height).min(height);
        let mut run = 0.0f32;
        for child in &self.children {
            if child.visibility.is_gone() {
                continue;
            }
            if !child.scroll_flags.contains(ScrollFlags::SCROLL) {
                break;
            }
            run += san(child.height) + san(child.top_margin) + san(child.bottom_margin);
        }
        (run.min(height) - min_height).max(0.0)
    }

    /// The immediate-expansion part of a downward scroll: the trailing run of
    /// quick-return children, never more than the total scroll range.
    pub fn down_pre_scroll_range(&self) -> f32 {
        let total = self.total_scroll_range();
        let mut range = 0.0f32;
        for child in self.children.iter().rev() {
            if child.visibility.is_gone() {
                continue;
            }
            if child.scroll_flags.quick_return() {
                range += san(child.top_margin) + san(child.bottom_margin);
                if child.scroll_flags.contains(ScrollFlags::ENTER_ALWAYS_COLLAPSED) {
                    range += san(child.min_height).min(san(child.height));
                } else {
                    range += san(child.height);
                }
            } else if range > 0.0 {
                break;
            }
        }
        range.min(total).max(0.0)
    }

    /// Collapsing consumes the whole scroll range before the content moves.
    pub fn up_pre_scroll_range(&self) -> f32 {
        self.total_scroll_range()
    }

    /// Clamp an offset to `[-total_scroll_range, 0]`.
    pub fn clamp_offset(&self, offset: f32) -> f32 {
        let total = self.total_scroll_range();
        clampf(offset, -total, 0.0)
    }

    /// Move an offset by a nested-scroll delta.
    ///
    /// `dy` is positive when the content scrolls up (the app bar collapses)
    /// and negative when it scrolls down (the app bar expands). Expansion from
    /// the fully collapsed offset is limited to [`AppBar::down_pre_scroll_range`];
    /// a partially expanded bar expands all the way to `0`.
    pub fn offset_for_scroll(&self, offset: f32, dy: f32) -> f32 {
        let total = self.total_scroll_range();
        let current = self.clamp_offset(offset);
        if !dy.is_finite() || dy == 0.0 {
            return current;
        }
        if dy > 0.0 {
            clampf(current - dy, -total, 0.0)
        } else {
            let target = current - dy;
            let ceiling = if current <= -total {
                -total + self.down_pre_scroll_range()
            } else {
                0.0
            };
            clampf(target, current, ceiling)
        }
    }

    /// Whether a child asks for snap behaviour.
    pub fn can_snap(&self) -> bool {
        self.children.iter().any(|child| {
            !child.visibility.is_gone() && child.scroll_flags.contains(ScrollFlags::SNAP)
        })
    }

    /// Snap an offset to the nearer end (`0` or `-total`) when snapping is
    /// enabled; otherwise the clamped offset is returned unchanged.
    pub fn snap_target(&self, offset: f32) -> f32 {
        let total = self.total_scroll_range();
        let current = self.clamp_offset(offset);
        if total <= 0.0 || !self.can_snap() {
            return current;
        }
        if current >= -total / 2.0 {
            0.0
        } else {
            -total
        }
    }

    /// Collapse progress: `0` expanded, `1` fully collapsed.
    ///
    /// A bar with nothing to collapse always reports `0`.
    pub fn collapse_fraction(&self, offset: f32) -> f32 {
        let total = self.total_scroll_range();
        let current = self.clamp_offset(offset);
        if total <= 0.0 {
            0.0
        } else {
            clampf(-current / total, 0.0, 1.0)
        }
    }

    /// Title scale between `1.0` expanded and `collapsed_scale` collapsed.
    pub fn title_scale(&self, offset: f32, collapsed_scale: f32) -> f32 {
        let target = clampf(collapsed_scale, 0.0, 1.0);
        let fraction = self.collapse_fraction(offset);
        1.0 + (target - 1.0) * fraction
    }

    /// Screen-space y translation of one child relative to its expanded spot.
    ///
    /// - `none`: the whole app-bar offset.
    /// - `parallax`: the offset times the parallax multiplier.
    /// - `pin`: the offset, but never so far that the child's top leaves the
    ///   screen - it stops at the top edge.
    pub fn child_translation(&self, index: usize, offset: f32) -> Option<f32> {
        let child = self.children.get(index)?;
        let offset = self.clamp_offset(offset);
        Some(match child.collapse_mode {
            CollapseMode::None => offset,
            CollapseMode::Parallax => {
                let multiplier = clampf(child.parallax_multiplier, 0.0, 1.0);
                offset * multiplier
            }
            CollapseMode::Pin => {
                let mut top = 0.0f32;
                for previous in &self.children[..index] {
                    top += previous.vertical_extent();
                }
                offset.max(-top)
            }
        })
    }
}

// ---------------------------------------------------------------------------
// Document
// ---------------------------------------------------------------------------

/// One anchor relation: `child` is positioned relative to `anchor`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct AnchorEdge {
    pub child: String,
    pub anchor: String,
}

/// A parsed CoordinatorLayout file.
#[derive(Clone, Debug, Default)]
pub struct Document {
    /// Direct children of every CoordinatorLayout, in document order.
    pub children: Vec<Child>,
    /// Every AppBarLayout that is a root or a CoordinatorLayout child.
    pub app_bars: Vec<AppBar>,
    /// Diagnostics collected while reading.
    pub issues: Vec<Issue>,
}

impl Document {
    pub fn app_bar(&self, index: usize) -> Option<&AppBar> {
        self.app_bars.get(index)
    }

    /// App bar whose id is `id` (`@+id/` and `@id/` accepted).
    pub fn app_bar_named(&self, id: &str) -> Option<&AppBar> {
        let wanted = strip_id_prefix(id);
        self.app_bars
            .iter()
            .find(|app_bar| app_bar.id.as_deref() == Some(wanted))
    }

    /// Every `layout_anchor` relation, sorted by child then anchor.
    pub fn anchors(&self) -> Vec<AnchorEdge> {
        let mut edges: Vec<AnchorEdge> = self
            .children
            .iter()
            .filter_map(|child| match (&child.id, &child.anchor) {
                (Some(child_id), Some(anchor)) => Some(AnchorEdge {
                    child: child_id.clone(),
                    anchor: anchor.clone(),
                }),
                _ => None,
            })
            .collect();
        edges.sort();
        edges.dedup();
        edges
    }

    /// Anchors first, dependents after; nodes in a cycle are omitted.
    ///
    /// Ties keep first-appearance order, so a file with no dependencies lists
    /// its ids in document order.
    pub fn anchor_order(&self) -> Vec<String> {
        let edges = self.anchors();
        let mut nodes: Vec<String> = Vec::new();
        let mut index: std::collections::BTreeMap<String, usize> = Default::default();
        let mut adjacency: Vec<Vec<usize>> = Vec::new();
        let mut indegree: Vec<usize> = Vec::new();

        fn intern(
            name: &str,
            nodes: &mut Vec<String>,
            index: &mut std::collections::BTreeMap<String, usize>,
            adjacency: &mut Vec<Vec<usize>>,
            indegree: &mut Vec<usize>,
        ) -> usize {
            if let Some(&i) = index.get(name) {
                return i;
            }
            let i = nodes.len();
            nodes.push(name.to_string());
            index.insert(name.to_string(), i);
            adjacency.push(Vec::new());
            indegree.push(0);
            i
        }

        for edge in &edges {
            let child = intern(
                &edge.child,
                &mut nodes,
                &mut index,
                &mut adjacency,
                &mut indegree,
            );
            let anchor = intern(
                &edge.anchor,
                &mut nodes,
                &mut index,
                &mut adjacency,
                &mut indegree,
            );
            adjacency[anchor].push(child);
            indegree[child] += 1;
        }

        let mut queue: std::collections::VecDeque<usize> = (0..nodes.len())
            .filter(|i| indegree[*i] == 0)
            .collect();
        let mut order = Vec::with_capacity(nodes.len());
        while let Some(node) = queue.pop_front() {
            order.push(nodes[node].clone());
            for &next in &adjacency[node] {
                indegree[next] -= 1;
                if indegree[next] == 0 {
                    queue.push_back(next);
                }
            }
        }
        order
    }

    /// The first anchor cycle as a closed path (`a, b, a`), if one exists.
    pub fn anchor_cycle(&self) -> Option<Vec<String>> {
        let edges = self.anchors();
        if edges.is_empty() {
            return None;
        }
        let mut adjacency: std::collections::BTreeMap<&str, &str> = Default::default();
        for edge in &edges {
            adjacency
                .entry(edge.child.as_str())
                .or_insert(edge.anchor.as_str());
        }
        let mut done: std::collections::BTreeSet<&str> = Default::default();
        for start in adjacency.keys().copied() {
            if done.contains(start) {
                continue;
            }
            let mut seen: std::collections::BTreeMap<&str, usize> = Default::default();
            let mut path: Vec<&str> = Vec::new();
            let mut current = start;
            loop {
                if let Some(&at) = seen.get(current) {
                    let mut cycle: Vec<String> =
                        path[at..].iter().map(|node| node.to_string()).collect();
                    cycle.push(current.to_string());
                    return Some(cycle);
                }
                if done.contains(current) {
                    break;
                }
                seen.insert(current, path.len());
                path.push(current);
                match adjacency.get(current) {
                    Some(next) => current = next,
                    None => break,
                }
            }
            for node in path {
                done.insert(node);
            }
        }
        None
    }
}

// ---------------------------------------------------------------------------
// XML reading
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct RawElement {
    tag: String,
    attrs: Vec<(String, String)>,
    children: Vec<RawElement>,
    line: usize,
}

struct Scanner<'a> {
    chars: &'a [char],
    pos: usize,
    line: usize,
}

impl<'a> Scanner<'a> {
    fn new(chars: &'a [char]) -> Scanner<'a> {
        Scanner {
            chars,
            pos: 0,
            line: 1,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<char> {
        self.chars.get(self.pos + offset).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += 1;
        if c == '\n' {
            self.line += 1;
        }
        Some(c)
    }

    fn starts_with(&self, text: &str) -> bool {
        let mut i = self.pos;
        for c in text.chars() {
            if self.chars.get(i) != Some(&c) {
                return false;
            }
            i += 1;
        }
        true
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(c) if c.is_whitespace()) {
            self.bump();
        }
    }

    /// Advance past `terminator`; false when the input ends first.
    fn skip_until(&mut self, terminator: &str) -> bool {
        while self.peek().is_some() {
            if self.starts_with(terminator) {
                for _ in terminator.chars() {
                    self.bump();
                }
                return true;
            }
            self.bump();
        }
        false
    }

    fn read_name(&mut self) -> String {
        let mut out = String::new();
        while let Some(c) = self.peek() {
            if c.is_whitespace() || matches!(c, '=' | '>' | '/' | '<' | '"' | '\'') {
                break;
            }
            out.push(c);
            self.bump();
        }
        out
    }

    fn read_value(&mut self, issues: &mut Vec<Issue>) -> String {
        match self.peek() {
            Some(quote @ ('"' | '\'')) => {
                let open_line = self.line;
                self.bump();
                let mut out = String::new();
                loop {
                    match self.bump() {
                        None => {
                            push_issue(
                                issues,
                                IssueKind::UnterminatedQuote,
                                open_line,
                                "quoted attribute value is never closed".to_string(),
                            );
                            break;
                        }
                        Some(c) if c == quote => break,
                        Some(c) => out.push(c),
                    }
                }
                decode_entities(&out)
            }
            _ => {
                let mut out = String::new();
                while let Some(c) = self.peek() {
                    if c.is_whitespace() || c == '>' {
                        break;
                    }
                    if c == '/' && self.peek_at(1) == Some('>') {
                        break;
                    }
                    out.push(c);
                    self.bump();
                }
                decode_entities(&out)
            }
        }
    }
}

/// Decode the five predefined entities and numeric character references.
/// Unknown or invalid references are kept literally.
pub fn decode_entities(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        match after.find(';') {
            Some(semi) => {
                let name = &after[..semi];
                let decoded = match name {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    _ => {
                        if let Some(hex) = name
                            .strip_prefix("#x")
                            .or_else(|| name.strip_prefix("#X"))
                        {
                            u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
                        } else if let Some(dec) = name.strip_prefix('#') {
                            dec.parse::<u32>().ok().and_then(char::from_u32)
                        } else {
                            None
                        }
                    }
                };
                match decoded {
                    Some(c) => {
                        out.push(c);
                        rest = &after[semi + 1..];
                    }
                    None => {
                        out.push('&');
                        rest = after;
                    }
                }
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

fn local_name(tag: &str) -> &str {
    tag.rsplit('.').next().unwrap_or(tag)
}

fn attach(
    element: RawElement,
    stack: &mut Vec<RawElement>,
    root: &mut Option<RawElement>,
    issues: &mut Vec<Issue>,
) {
    if let Some(parent) = stack.last_mut() {
        parent.children.push(element);
    } else if root.is_none() {
        *root = Some(element);
    } else {
        push_issue(
            issues,
            IssueKind::ExtraRootElement,
            element.line,
            format!("extra root element <{}>", element.tag),
        );
    }
}

fn read_xml(text: &str) -> (Option<RawElement>, Vec<Issue>) {
    let chars: Vec<char> = text.chars().collect();
    let mut scanner = Scanner::new(&chars);
    let mut issues: Vec<Issue> = Vec::new();
    let mut stack: Vec<RawElement> = Vec::new();
    let mut suppressed: Vec<String> = Vec::new();
    let mut root: Option<RawElement> = None;

    while let Some(c) = scanner.peek() {
        if c != '<' {
            scanner.bump();
            continue;
        }
        if scanner.starts_with("<!--") {
            let line = scanner.line;
            for _ in 0..4 {
                scanner.bump();
            }
            if !scanner.skip_until("-->") {
                push_issue(
                    &mut issues,
                    IssueKind::UnterminatedComment,
                    line,
                    "comment is never closed".to_string(),
                );
            }
        } else if scanner.starts_with("<![CDATA[") {
            let line = scanner.line;
            for _ in 0..9 {
                scanner.bump();
            }
            if !scanner.skip_until("]]>") {
                push_issue(
                    &mut issues,
                    IssueKind::UnterminatedCdata,
                    line,
                    "CDATA section is never closed".to_string(),
                );
            }
        } else if scanner.starts_with("<?") {
            scanner.bump();
            scanner.bump();
            scanner.skip_until("?>");
        } else if scanner.starts_with("<!") {
            scanner.bump();
            scanner.bump();
            scanner.skip_until(">");
        } else if scanner.starts_with("</") {
            scanner.bump();
            scanner.bump();
            let line = scanner.line;
            let tag = scanner.read_name();
            scanner.skip_ws();
            if scanner.peek() == Some('>') {
                scanner.bump();
            } else {
                push_issue(
                    &mut issues,
                    IssueKind::UnterminatedTag,
                    line,
                    format!("close tag </{tag}> is not terminated"),
                );
            }
            match stack.iter().rposition(|element| element.tag == tag) {
                Some(position) => {
                    while let Some(open) = suppressed.pop() {
                        push_issue(
                            &mut issues,
                            IssueKind::UnclosedTag,
                            line,
                            format!("<{open}> is never closed"),
                        );
                    }
                    while stack.len() > position + 1 {
                        let open = stack.pop().expect("stack is not empty");
                        push_issue(
                            &mut issues,
                            IssueKind::UnclosedTag,
                            open.line,
                            format!("<{}> is never closed", open.tag),
                        );
                        attach(open, &mut stack, &mut root, &mut issues);
                    }
                    let open = stack.pop().expect("stack is not empty");
                    attach(open, &mut stack, &mut root, &mut issues);
                }
                None => {
                    if suppressed.last().map(String::as_str) == Some(tag.as_str()) {
                        suppressed.pop();
                    } else {
                        push_issue(
                            &mut issues,
                            IssueKind::UnexpectedCloseTag,
                            line,
                            format!("unexpected close tag </{tag}>"),
                        );
                    }
                }
            }
        } else {
            // Start tag.
            scanner.bump();
            let line = scanner.line;
            let tag = scanner.read_name();
            if tag.is_empty() {
                // A stray '<': skip it rather than loop forever.
                continue;
            }
            let mut attrs: Vec<(String, String)> = Vec::new();
            let mut self_closing = false;
            loop {
                scanner.skip_ws();
                match scanner.peek() {
                    None => {
                        push_issue(
                            &mut issues,
                            IssueKind::UnterminatedTag,
                            line,
                            format!("<{tag}> is not terminated"),
                        );
                        break;
                    }
                    Some('>') => {
                        scanner.bump();
                        break;
                    }
                    Some('/') => {
                        scanner.bump();
                        if scanner.peek() == Some('>') {
                            scanner.bump();
                            self_closing = true;
                            break;
                        }
                    }
                    Some(_) => {
                        let name = scanner.read_name();
                        if name.is_empty() {
                            scanner.bump();
                            continue;
                        }
                        scanner.skip_ws();
                        let value = if scanner.peek() == Some('=') {
                            scanner.bump();
                            scanner.skip_ws();
                            scanner.read_value(&mut issues)
                        } else {
                            String::new()
                        };
                        if attrs.iter().any(|(existing, _)| *existing == name) {
                            push_issue(
                                &mut issues,
                                IssueKind::DuplicateAttribute,
                                line,
                                format!("duplicate attribute {name} on <{tag}>"),
                            );
                            if let Some(slot) =
                                attrs.iter_mut().find(|(existing, _)| *existing == name)
                            {
                                slot.1 = value;
                            }
                        } else {
                            attrs.push((name, value));
                        }
                    }
                }
            }
            let element = RawElement {
                tag,
                attrs,
                children: Vec::new(),
                line,
            };
            if stack.len() >= MAX_XML_DEPTH {
                push_issue(
                    &mut issues,
                    IssueKind::TooDeep,
                    line,
                    format!("<{}> exceeds the nesting limit", element.tag),
                );
                if !self_closing {
                    suppressed.push(element.tag);
                }
            } else if self_closing {
                attach(element, &mut stack, &mut root, &mut issues);
            } else {
                stack.push(element);
            }
        }
    }

    while let Some(open) = stack.pop() {
        push_issue(
            &mut issues,
            IssueKind::UnclosedTag,
            open.line,
            format!("<{}> is never closed", open.tag),
        );
        attach(open, &mut stack, &mut root, &mut issues);
    }
    for open in suppressed {
        push_issue(
            &mut issues,
            IssueKind::UnclosedTag,
            0,
            format!("<{open}> is never closed"),
        );
    }
    (root, issues)
}

// ---------------------------------------------------------------------------
// Model parsing
// ---------------------------------------------------------------------------

/// Find an attribute by full name, then by local name ignoring the prefix.
fn attr<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    if let Some((_, value)) = attrs.iter().find(|(key, _)| key == name) {
        return Some(value);
    }
    let wanted = name.rsplit(':').next().unwrap_or(name);
    attrs
        .iter()
        .find(|(key, _)| key.rsplit(':').next() == Some(wanted))
        .map(|(_, value)| value.as_str())
}

fn strip_id_prefix(id: &str) -> &str {
    id.trim()
        .strip_prefix("@+id/")
        .or_else(|| id.trim().strip_prefix("@id/"))
        .unwrap_or_else(|| id.trim())
}

/// Turn an id attribute value into a plain view id.
///
/// ```text
/// @+id/title        title
/// @id/title         title
/// @android:id/list  list
/// title             title   (bare, tolerated)
/// @string/app_name  None
/// @null             None
/// ```
pub fn view_id(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() || value == "@null" {
        return None;
    }
    if let Some(rest) = value.strip_prefix('@') {
        let rest = rest.strip_prefix('+').unwrap_or(rest);
        let (kind, name) = rest.rsplit_once('/')?;
        if !name.is_empty() && (kind == "id" || kind.ends_with(":id")) {
            Some(name.to_string())
        } else {
            None
        }
    } else {
        Some(value.to_string())
    }
}

fn parse_bool(text: &str) -> bool {
    matches!(text.trim(), "true" | "1")
}

fn child_from_element(element: &RawElement, issues: &mut Vec<Issue>) -> Child {
    let mut child = Child::new(&element.tag);
    let attrs = &element.attrs;
    let line = element.line;

    if let Some(value) = attr(attrs, "android:id").or_else(|| attr(attrs, "id")) {
        child.id = view_id(value);
    }
    if let Some(value) = attr(attrs, "android:layout_height") {
        if let Some(height) = length_attr(value, "layout_height", line, issues) {
            child.height = height.max(0.0);
        }
    }
    if let Some(value) = attr(attrs, "android:minHeight") {
        if let Some(height) = length_attr(value, "minHeight", line, issues) {
            child.min_height = height.max(0.0);
        }
    }

    // General margins first, then the per-side overrides, matching Android's
    // precedence regardless of attribute order.
    if let Some(value) = attr(attrs, "android:layout_margin") {
        if let Some(margin) = length_attr(value, "layout_margin", line, issues) {
            child.top_margin = margin;
            child.bottom_margin = margin;
        }
    }
    if let Some(value) = attr(attrs, "android:layout_marginVertical") {
        if let Some(margin) = length_attr(value, "layout_marginVertical", line, issues) {
            child.top_margin = margin;
            child.bottom_margin = margin;
        }
    }
    if let Some(value) = attr(attrs, "android:layout_marginTop") {
        if let Some(margin) = length_attr(value, "layout_marginTop", line, issues) {
            child.top_margin = margin;
        }
    }
    if let Some(value) = attr(attrs, "android:layout_marginBottom") {
        if let Some(margin) = length_attr(value, "layout_marginBottom", line, issues) {
            child.bottom_margin = margin;
        }
    }

    if let Some(value) = attr(attrs, "android:visibility") {
        child.visibility = Visibility::parse(value);
    }
    if let Some(value) = attr(attrs, "app:layout_scrollFlags") {
        child.scroll_flags = ScrollFlags::parse(value);
    }
    if let Some(value) = attr(attrs, "app:layout_collapseMode") {
        let parsed = CollapseMode::parse(value);
        if value.trim().to_ascii_lowercase() != parsed.as_str()
            && !value.trim().is_empty()
        {
            push_issue(
                issues,
                IssueKind::InvalidCollapseMode,
                line,
                format!("unknown collapse mode \"{}\"", value.trim()),
            );
        }
        child.collapse_mode = parsed;
    }
    if let Some(value) = attr(attrs, "app:layout_collapseParallaxMultiplier") {
        match value.trim().parse::<f32>() {
            Ok(multiplier) if multiplier.is_finite() => {
                child.parallax_multiplier = clampf(multiplier, 0.0, 1.0);
            }
            _ => {
                push_issue(
                    issues,
                    IssueKind::InvalidNumber,
                    line,
                    format!("layout_collapseParallaxMultiplier=\"{value}\""),
                );
            }
        }
    }
    if let Some(value) = attr(attrs, "app:layout_behavior") {
        let value = value.trim();
        if !value.is_empty() {
            child.behavior = Some(value.to_string());
        }
    }
    if let Some(value) = attr(attrs, "app:layout_anchor") {
        child.anchor = view_id(value);
    }
    if let Some(value) = attr(attrs, "app:layout_anchorGravity") {
        child.anchor_gravity = Gravity::parse(value);
    }
    if let Some(value) = attr(attrs, "app:layout_keyline") {
        child.keyline = number_attr::<i32>(value, "layout_keyline", line, issues);
    }
    child
}

fn app_bar_from_element(element: &RawElement, issues: &mut Vec<Issue>) -> AppBar {
    let mut app_bar = AppBar::new(0.0, 0.0);
    let attrs = &element.attrs;
    let line = element.line;
    if let Some(value) = attr(attrs, "android:id") {
        app_bar.id = view_id(value);
    }
    let mut explicit_height = false;
    if let Some(value) = attr(attrs, "android:layout_height") {
        if let Some(height) = length_attr(value, "layout_height", line, issues) {
            app_bar.height = height.max(0.0);
            explicit_height = true;
        }
    }
    if let Some(value) = attr(attrs, "android:minHeight") {
        if let Some(height) = length_attr(value, "minHeight", line, issues) {
            app_bar.min_height = height.max(0.0);
        }
    }
    if let Some(value) = attr(attrs, "app:liftOnScroll") {
        app_bar.lifted = parse_bool(value);
    }
    for child in &element.children {
        app_bar.push(child_from_element(child, issues));
    }
    if !explicit_height {
        // wrap_content estimate; a renderer may replace it with a measured height.
        app_bar.height = app_bar
            .children
            .iter()
            .map(Child::vertical_extent)
            .sum::<f32>();
    }
    app_bar
}

fn walk(
    element: &RawElement,
    parent: Option<&str>,
    document: &mut Document,
    issues: &mut Vec<Issue>,
) {
    let local = local_name(&element.tag);
    if parent == Some("CoordinatorLayout") {
        document.children.push(child_from_element(element, issues));
    }
    if local == "AppBarLayout" && (parent.is_none() || parent == Some("CoordinatorLayout")) {
        document
            .app_bars
            .push(app_bar_from_element(element, issues));
    }
    for child in &element.children {
        walk(child, Some(local), document, issues);
    }
}

/// Parse a CoordinatorLayout document.
///
/// Never fails: an empty or unreadable input yields an empty [`Document`]
/// with the problems in [`Document::issues`].
pub fn parse(text: &str) -> Document {
    let (root, mut issues) = read_xml(text);
    let mut document = Document::default();
    if let Some(root) = root {
        walk(&root, None, &mut document, &mut issues);
    }

    // Anchors can point forward, so check them after the whole tree is read.
    let mut known: std::collections::BTreeSet<String> = Default::default();
    for child in &document.children {
        if let Some(id) = &child.id {
            known.insert(id.clone());
        }
    }
    for app_bar in &document.app_bars {
        if let Some(id) = &app_bar.id {
            known.insert(id.clone());
        }
    }
    for child in &document.children {
        if let Some(anchor) = &child.anchor {
            if !known.contains(anchor) {
                push_issue(
                    &mut issues,
                    IssueKind::UnresolvedAnchor,
                    0,
                    format!("anchor @id/{anchor} is not declared in this layout"),
                );
            }
        }
    }
    document.issues = issues;
    document
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn close(actual: f32, expected: f32) -> bool {
        (actual - expected).abs() < 1e-3
    }

    const SAMPLE: &str = r#"
<androidx.coordinatorlayout.widget.CoordinatorLayout
    xmlns:android="http://schemas.android.com/apk/res/android"
    xmlns:app="http://schemas.android.com/apk/res-auto"
    android:layout_width="match_parent"
    android:layout_height="match_parent">

    <!-- Collapsing header -->
    <com.google.android.material.appbar.AppBarLayout
        android:id="@+id/app_bar"
        android:layout_width="match_parent"
        android:layout_height="256dp"
        app:liftOnScroll="true">

        <com.google.android.material.appbar.CollapsingToolbarLayout
            android:id="@+id/collapsing"
            android:layout_width="match_parent"
            android:layout_height="200dp"
            app:layout_scrollFlags="scroll|exitUntilCollapsed"
            app:layout_collapseMode="pin"/>

        <androidx.appcompat.widget.Toolbar
            android:id="@+id/toolbar"
            android:layout_width="match_parent"
            android:layout_height="56dp"
            app:layout_scrollFlags="scroll|enterAlways"
            app:layout_collapseMode="pin"/>

        <com.google.android.material.tabs.TabLayout
            android:id="@+id/tabs"
            android:layout_width="match_parent"
            android:layout_height="48dp"/>
    </com.google.android.material.appbar.AppBarLayout>

    <androidx.recyclerview.widget.RecyclerView
        android:id="@+id/list"
        android:layout_width="match_parent"
        android:layout_height="match_parent"
        app:layout_behavior="com.google.android.material.appbar.AppBarLayout$ScrollingViewBehavior"
        app:layout_anchor="@id/app_bar"
        app:layout_anchorGravity="top|start"
        app:layout_keyline="1"/>
</androidx.coordinatorlayout.widget.CoordinatorLayout>
"#;

    fn sample_app_bar() -> AppBar {
        parse(SAMPLE).app_bars.remove(0)
    }

    #[test]
    fn parses_coordinator_layout_fixture() {
        let document = parse(SAMPLE);
        assert!(document.issues.is_empty(), "{:?}", document.issues);
        assert_eq!(document.children.len(), 2);
        assert_eq!(document.children[0].local_name(), "AppBarLayout");
        assert_eq!(document.children[0].id.as_deref(), Some("app_bar"));
        assert_eq!(document.children[1].id.as_deref(), Some("list"));
        assert_eq!(
            document.children[1].behavior.as_deref(),
            Some("com.google.android.material.appbar.AppBarLayout$ScrollingViewBehavior")
        );
        assert_eq!(document.children[1].anchor.as_deref(), Some("app_bar"));
        assert_eq!(document.children[1].keyline, Some(1));
        assert!(document.children[1]
            .anchor_gravity
            .contains(Gravity::TOP | Gravity::START));
        assert_eq!(document.app_bars.len(), 1);
        let app_bar = document.app_bar(0).expect("app bar");
        assert_eq!(app_bar.id.as_deref(), Some("app_bar"));
        assert!(close(app_bar.height, 256.0));
        assert!(app_bar.lifted);
        assert_eq!(app_bar.children.len(), 3);
    }

    #[test]
    fn app_bar_height_falls_back_to_children() {
        let xml = r#"
<AppBarLayout android:id="@+id/bar">
    <View android:layout_height="40dp"/>
    <View android:layout_height="24dp" android:layout_marginTop="4dp"/>
</AppBarLayout>"#;
        let document = parse(xml);
        let app_bar = document.app_bar(0).expect("app bar");
        assert!(close(app_bar.height, 68.0));
        assert!(document.issues.is_empty(), "{:?}", document.issues);
    }

    #[test]
    fn total_scroll_range_uses_scroll_prefix_and_min_height() {
        let mut app_bar = AppBar::new(256.0, 56.0);
        app_bar.push(Child {
            height: 200.0,
            scroll_flags: ScrollFlags::parse("scroll|exitUntilCollapsed"),
            ..Child::new("CollapsingToolbarLayout")
        });
        app_bar.push(Child {
            height: 56.0,
            scroll_flags: ScrollFlags::parse("scroll|enterAlways"),
            ..Child::new("Toolbar")
        });
        assert!(close(app_bar.total_scroll_range(), 200.0));
    }

    #[test]
    fn total_scroll_range_stops_at_first_non_scroll_child() {
        let mut app_bar = AppBar::new(300.0, 0.0);
        app_bar.push(Child {
            height: 100.0,
            scroll_flags: ScrollFlags::parse("scroll"),
            ..Child::new("View")
        });
        app_bar.push(Child {
            height: 50.0,
            ..Child::new("Tabs")
        });
        app_bar.push(Child {
            height: 100.0,
            scroll_flags: ScrollFlags::parse("scroll"),
            ..Child::new("View")
        });
        assert!(close(app_bar.total_scroll_range(), 100.0));
    }

    #[test]
    fn gone_children_are_skipped_in_ranges() {
        let mut app_bar = AppBar::new(200.0, 0.0);
        app_bar.push(Child {
            height: 80.0,
            visibility: Visibility::Gone,
            scroll_flags: ScrollFlags::parse("scroll"),
            ..Child::new("View")
        });
        app_bar.push(Child {
            height: 100.0,
            scroll_flags: ScrollFlags::parse("scroll"),
            ..Child::new("View")
        });
        assert!(close(app_bar.total_scroll_range(), 100.0));
        assert!(close(app_bar.child_translation(0, -100.0).unwrap(), -100.0));
        // A gone child contributes nothing to the pin top of the next one.
        assert!(close(app_bar.child_translation(1, -100.0).unwrap(), -100.0));
    }

    #[test]
    fn down_pre_scroll_range_counts_quick_return_children() {
        let app_bar = sample_app_bar();
        assert!(close(app_bar.down_pre_scroll_range(), 56.0));
        assert!(close(app_bar.up_pre_scroll_range(), 256.0));
    }

    #[test]
    fn down_pre_scroll_range_is_clamped_to_total() {
        let mut app_bar = AppBar::new(40.0, 0.0);
        app_bar.push(Child {
            height: 100.0,
            scroll_flags: ScrollFlags::parse("scroll|enterAlways"),
            ..Child::new("Toolbar")
        });
        assert!(close(app_bar.total_scroll_range(), 40.0));
        assert!(close(app_bar.down_pre_scroll_range(), 40.0));
    }

    #[test]
    fn enter_always_collapsed_counts_min_height_only() {
        let mut app_bar = AppBar::new(200.0, 0.0);
        app_bar.push(Child {
            height: 120.0,
            min_height: 56.0,
            scroll_flags: ScrollFlags::parse("scroll|enterAlways|enterAlwaysCollapsed"),
            ..Child::new("Toolbar")
        });
        assert!(close(app_bar.down_pre_scroll_range(), 56.0));
    }

    #[test]
    fn offset_for_scroll_collapses_and_expands() {
        let app_bar = sample_app_bar();
        assert!(close(app_bar.offset_for_scroll(0.0, 100.0), -100.0));
        assert!(close(app_bar.offset_for_scroll(-200.0, 100.0), -256.0));
        // Fully collapsed: a downward drag expands by the quick-return range.
        assert!(close(app_bar.offset_for_scroll(-256.0, -30.0), -226.0));
        assert!(close(app_bar.offset_for_scroll(-256.0, -100.0), -200.0));
        // Partially expanded: a downward drag expands by the drag amount.
        assert!(close(app_bar.offset_for_scroll(-100.0, -50.0), -50.0));
        assert!(close(app_bar.offset_for_scroll(-100.0, -500.0), 0.0));
    }

    #[test]
    fn offset_for_scroll_never_exceeds_bounds() {
        let app_bar = sample_app_bar();
        assert!(close(app_bar.offset_for_scroll(0.0, -500.0), 0.0));
        assert!(close(app_bar.offset_for_scroll(-256.0, 500.0), -256.0));
        assert!(close(app_bar.offset_for_scroll(0.0, f32::NAN), 0.0));
        // An infinite offset clamps to expanded before the scroll is applied.
        assert!(close(app_bar.offset_for_scroll(f32::INFINITY, 10.0), -10.0));
        assert_eq!(app_bar.offset_for_scroll(-10.0, 0.0), -10.0);
    }

    #[test]
    fn snap_needs_a_snap_flag() {
        let app_bar = sample_app_bar();
        assert!(!app_bar.can_snap());
        assert!(close(app_bar.snap_target(-200.0), -200.0));
        let mut snapping = app_bar.clone();
        snapping.children[0].scroll_flags = ScrollFlags::parse("scroll|snap");
        assert!(snapping.can_snap());
        assert!(close(snapping.snap_target(-200.0), -256.0));
        assert!(close(snapping.snap_target(-100.0), 0.0));
    }

    #[test]
    fn snap_target_picks_the_nearest_end() {
        let mut app_bar = AppBar::new(100.0, 0.0);
        app_bar.push(Child {
            height: 100.0,
            scroll_flags: ScrollFlags::parse("scroll|snap"),
            ..Child::new("View")
        });
        assert!(close(app_bar.snap_target(-49.0), 0.0));
        assert!(close(app_bar.snap_target(-51.0), -100.0));
        assert!(close(app_bar.snap_target(-50.0), 0.0));
    }

    #[test]
    fn child_translation_for_collapse_modes() {
        let scroll = ScrollFlags::parse("scroll");
        let mut app_bar = AppBar::new(300.0, 0.0);
        app_bar.push(Child {
            height: 100.0,
            scroll_flags: scroll,
            collapse_mode: CollapseMode::None,
            ..Child::new("View")
        });
        app_bar.push(Child {
            height: 100.0,
            scroll_flags: scroll,
            collapse_mode: CollapseMode::Pin,
            ..Child::new("Toolbar")
        });
        app_bar.push(Child {
            height: 100.0,
            scroll_flags: scroll,
            collapse_mode: CollapseMode::Parallax,
            parallax_multiplier: 0.5,
            ..Child::new("Image")
        });
        // None: follows the bar.
        assert!(close(app_bar.child_translation(0, -50.0).unwrap(), -50.0));
        // Pin: moves freely until its top reaches the screen edge (top = 100).
        assert!(close(app_bar.child_translation(1, -50.0).unwrap(), -50.0));
        assert!(close(app_bar.child_translation(1, -150.0).unwrap(), -100.0));
        // Parallax: half the offset.
        assert!(close(app_bar.child_translation(2, -100.0).unwrap(), -50.0));
        assert_eq!(app_bar.child_translation(3, -100.0), None);
    }

    #[test]
    fn collapse_fraction_and_title_scale() {
        let mut app_bar = AppBar::new(100.0, 0.0);
        app_bar.push(Child {
            height: 100.0,
            scroll_flags: ScrollFlags::parse("scroll"),
            ..Child::new("View")
        });
        assert!(close(app_bar.collapse_fraction(0.0), 0.0));
        assert!(close(app_bar.collapse_fraction(-50.0), 0.5));
        assert!(close(app_bar.collapse_fraction(-100.0), 1.0));
        assert!(close(app_bar.collapse_fraction(-150.0), 1.0));
        assert!(close(app_bar.title_scale(-50.0, 0.5), 0.75));
        assert!(close(app_bar.title_scale(0.0, 0.5), 1.0));
    }

    #[test]
    fn visibility_parse() {
        assert_eq!(Visibility::parse("gone"), Visibility::Gone);
        assert_eq!(Visibility::parse(" INVISIBLE "), Visibility::Invisible);
        assert_eq!(Visibility::parse("visible"), Visibility::Visible);
        assert_eq!(Visibility::parse("junk"), Visibility::Visible);
        assert!(Visibility::Gone.is_gone());
        assert!(!Visibility::Invisible.is_gone());
        assert!(Visibility::Invisible.takes_space());
        assert_eq!(Visibility::parse("gone").as_str(), "gone");
    }

    #[test]
    fn gravity_parse() {
        let gravity = Gravity::parse("top|start");
        assert!(gravity.contains(Gravity::TOP));
        assert!(gravity.contains(Gravity::START));
        assert!(!gravity.contains(Gravity::BOTTOM));
        let centered = Gravity::parse("center");
        assert!(centered.contains(Gravity::CENTER_HORIZONTAL));
        assert!(centered.contains(Gravity::CENTER_VERTICAL));
        assert_eq!(Gravity::parse("nonsense").bits(), 0);
        assert_eq!(Gravity::default().bits(), 0);
    }

    #[test]
    fn scroll_flags_parse() {
        let flags = ScrollFlags::parse("scroll|enterAlways|snap");
        assert!(flags.contains(ScrollFlags::SCROLL));
        assert!(flags.contains(ScrollFlags::ENTER_ALWAYS));
        assert!(flags.contains(ScrollFlags::SNAP));
        assert!(flags.quick_return());
        assert!(!flags.contains(ScrollFlags::EXIT_UNTIL_COLLAPSED));
        // Commas and spaces are separators too, unknown tokens are ignored.
        let loose = ScrollFlags::parse("scroll, exitUntilCollapsed unknown");
        assert!(loose.contains(ScrollFlags::SCROLL));
        assert!(loose.contains(ScrollFlags::EXIT_UNTIL_COLLAPSED));
        // noScroll clears what came before it.
        assert!(ScrollFlags::parse("scroll|noScroll").is_empty());
        assert!(ScrollFlags::default().is_empty());
    }

    #[test]
    fn collapse_mode_parse() {
        assert_eq!(CollapseMode::parse("pin"), CollapseMode::Pin);
        assert_eq!(CollapseMode::parse("Parallax"), CollapseMode::Parallax);
        assert_eq!(CollapseMode::parse("none"), CollapseMode::None);
        assert_eq!(CollapseMode::parse("other"), CollapseMode::None);
        assert_eq!(CollapseMode::Pin.as_str(), "pin");
    }

    #[test]
    fn parse_dp_accepts_dp_and_bare_numbers() {
        assert_eq!(parse_dp("16dp"), Some(16.0));
        assert_eq!(parse_dp("1.5dp"), Some(1.5));
        assert_eq!(parse_dp("-8dip"), Some(-8.0));
        assert_eq!(parse_dp(" 42 "), Some(42.0));
        assert_eq!(parse_dp("12sp"), None);
        assert_eq!(parse_dp("match_parent"), None);
        assert_eq!(parse_dp(""), None);
        assert_eq!(parse_dp("NaN"), None);
        assert_eq!(parse_dp("inf"), None);
    }

    #[test]
    fn view_id_forms() {
        assert_eq!(view_id("@+id/title").as_deref(), Some("title"));
        assert_eq!(view_id("@id/title").as_deref(), Some("title"));
        assert_eq!(view_id("@android:id/list").as_deref(), Some("list"));
        assert_eq!(view_id("@+android:id/list").as_deref(), Some("list"));
        assert_eq!(view_id("title").as_deref(), Some("title"));
        assert_eq!(view_id("@string/app_name"), None);
        assert_eq!(view_id("@null"), None);
        assert_eq!(view_id(""), None);
        assert_eq!(strip_id_prefix("@+id/x"), "x");
    }

    #[test]
    fn attribute_entities_are_decoded() {
        assert_eq!(decode_entities("a &amp; b"), "a & b");
        assert_eq!(decode_entities("&lt;tag&gt;"), "<tag>");
        assert_eq!(decode_entities("&quot;q&quot; &apos;a&apos;"), "\"q\" 'a'");
        assert_eq!(decode_entities("&#65;&#x42;"), "AB");
        assert_eq!(decode_entities("&unknown; &"), "&unknown; &");
        // A surrogate reference is invalid and must not panic.
        assert_eq!(decode_entities("&#xD800;"), "&#xD800;");
        let document = parse(
            r#"<CoordinatorLayout><View android:id="@+id/a&amp;b"/></CoordinatorLayout>"#,
        );
        assert_eq!(document.children[0].id.as_deref(), Some("a&b"));
    }

    #[test]
    fn single_quotes_and_unquoted_values_parse() {
        let xml = "<CoordinatorLayout>\n<View id='@+id/single' visibility=gone layout_marginTop=8dp/>\n</CoordinatorLayout>";
        let document = parse(xml);
        assert_eq!(document.children[0].id.as_deref(), Some("single"));
        assert_eq!(document.children[0].visibility, Visibility::Gone);
        assert!(close(document.children[0].top_margin, 8.0));
    }

    #[test]
    fn duplicate_attributes_are_reported() {
        let xml = r#"<CoordinatorLayout><View android:id="@+id/first" android:id="@+id/second"/></CoordinatorLayout>"#;
        let document = parse(xml);
        assert_eq!(
            document.issues[0].kind,
            IssueKind::DuplicateAttribute
        );
        // The later value wins, matching a map assignment.
        assert_eq!(document.children[0].id.as_deref(), Some("second"));
    }

    #[test]
    fn unclosed_tags_are_reported_and_kept() {
        let xml = "<CoordinatorLayout>\n<AppBarLayout android:id=\"@+id/bar\">\n<View android:layout_height=\"10dp\"/>\n</CoordinatorLayout>";
        let document = parse(xml);
        assert!(document
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::UnclosedTag));
        let app_bar = document.app_bar(0).expect("app bar survives");
        assert_eq!(app_bar.children.len(), 1);
    }

    #[test]
    fn stray_close_tag_is_reported() {
        let document = parse("</NotOpen><CoordinatorLayout/>");
        assert!(document
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::UnexpectedCloseTag));
        // The coordinator root is still read.
        assert!(document.issues.len() >= 1);
    }

    #[test]
    fn deep_nesting_is_capped() {
        let mut xml = String::new();
        for _ in 0..(MAX_XML_DEPTH + 20) {
            xml.push_str("<View>");
        }
        for _ in 0..(MAX_XML_DEPTH + 20) {
            xml.push_str("</View>");
        }
        let document = parse(&xml);
        assert!(document
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::TooDeep));
    }

    #[test]
    fn unterminated_constructs_do_not_panic() {
        let document = parse("<!-- never closed");
        assert!(document
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::UnterminatedComment));
        let document = parse("<![CDATA[ never closed");
        assert!(document
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::UnterminatedCdata));
        let document = parse("<CoordinatorLayout><View id=\"never closed");
        assert!(document
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::UnterminatedQuote));
        let document = parse("<CoordinatorLayout><View");
        assert!(document
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::UnterminatedTag));
    }

    #[test]
    fn garbage_input_never_panics() {
        for input in [
            "",
            "   ",
            "<",
            ">",
            "</>",
            "<>>>>",
            "&&&;;;",
            "\0\u{1}\u{fffd}",
            "<a b=c d='e' f=\"g\">",
            "<!-- --> <CoordinatorLayout/> <!-- -->",
            "<?xml version=\"1.0\"?><CoordinatorLayout/>",
            "<!DOCTYPE x><CoordinatorLayout/>",
            "<CoordinatorLayout><<View>></CoordinatorLayout>",
            "<CoordinatorLayout><View/></CoordinatorLayout><Extra/>",
        ] {
            let document = parse(input);
            let _ = document.anchor_order();
            let _ = document.anchor_cycle();
            for app_bar in &document.app_bars {
                let _ = app_bar.total_scroll_range();
                let _ = app_bar.down_pre_scroll_range();
                let _ = app_bar.offset_for_scroll(0.0, -10.0);
                let _ = app_bar.snap_target(-1.0);
                let _ = app_bar.collapse_fraction(-1.0);
                let _ = app_bar.title_scale(-1.0, 0.5);
                let _ = app_bar.child_translation(0, -1.0);
            }
        }
    }

    #[test]
    fn empty_input_is_an_empty_document() {
        let document = parse("");
        assert!(document.children.is_empty());
        assert!(document.app_bars.is_empty());
        assert!(document.issues.is_empty());
        assert!(document.anchor_order().is_empty());
        assert!(document.anchor_cycle().is_none());
    }

    #[test]
    fn anchors_are_collected() {
        let document = parse(SAMPLE);
        let edges = document.anchors();
        assert_eq!(
            edges,
            vec![AnchorEdge {
                child: "list".to_string(),
                anchor: "app_bar".to_string(),
            }]
        );
    }

    #[test]
    fn anchor_order_places_anchors_first() {
        let xml = r#"
<CoordinatorLayout>
    <View android:id="@+id/third" app:layout_anchor="@id/second"/>
    <View android:id="@+id/first"/>
    <View android:id="@+id/second" app:layout_anchor="@id/first"/>
</CoordinatorLayout>"#;
        let document = parse(xml);
        let order = document.anchor_order();
        let position = |id: &str| order.iter().position(|node| node == id).expect(id);
        assert!(position("first") < position("second"));
        assert!(position("second") < position("third"));
        assert!(document.anchor_cycle().is_none());
    }

    #[test]
    fn anchor_cycle_is_detected() {
        let xml = r#"
<CoordinatorLayout>
    <View android:id="@+id/a" app:layout_anchor="@id/b"/>
    <View android:id="@+id/b" app:layout_anchor="@id/a"/>
</CoordinatorLayout>"#;
        let document = parse(xml);
        let cycle = document.anchor_cycle().expect("cycle");
        assert_eq!(cycle.first(), cycle.last());
        assert!(cycle.len() >= 3);
        // Cyclic nodes do not appear in the topological order.
        assert!(document.anchor_order().is_empty());
    }

    #[test]
    fn unresolved_anchor_is_reported() {
        let xml = r#"<CoordinatorLayout><View android:id="@+id/a" app:layout_anchor="@id/missing"/></CoordinatorLayout>"#;
        let document = parse(xml);
        assert!(document
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::UnresolvedAnchor));
    }

    #[test]
    fn behavior_and_keyline_are_kept() {
        let document = parse(SAMPLE);
        let list = &document.children[1];
        assert!(list.behavior.as_deref().unwrap().contains("ScrollingViewBehavior"));
        assert_eq!(list.keyline, Some(1));
        let xml = r#"<CoordinatorLayout><View app:layout_keyline="oops"/></CoordinatorLayout>"#;
        let document = parse(xml);
        assert!(document
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::InvalidNumber));
    }

    #[test]
    fn nan_and_negative_dimensions_are_safe() {
        let mut app_bar = AppBar::new(f32::NAN, -10.0);
        app_bar.push(Child {
            height: f32::INFINITY,
            scroll_flags: ScrollFlags::parse("scroll|enterAlways"),
            ..Child::new("View")
        });
        assert_eq!(app_bar.total_scroll_range(), 0.0);
        assert_eq!(app_bar.down_pre_scroll_range(), 0.0);
        assert_eq!(app_bar.clamp_offset(f32::NAN), 0.0);
        assert_eq!(app_bar.collapse_fraction(-10.0), 0.0);
        assert!(app_bar.title_scale(-10.0, f32::NAN).is_finite());
        assert!(app_bar.child_translation(0, -10.0).unwrap().is_finite());
    }

    #[test]
    fn child_lookup_by_id() {
        let app_bar = sample_app_bar();
        assert_eq!(app_bar.child("toolbar").map(|c| c.local_name()), Some("Toolbar"));
        assert_eq!(app_bar.child("@+id/toolbar").map(|c| c.local_name()), Some("Toolbar"));
        assert_eq!(app_bar.child("@id/toolbar").map(|c| c.local_name()), Some("Toolbar"));
        assert!(app_bar.child("missing").is_none());
        let document = parse(SAMPLE);
        assert_eq!(
            document.app_bar_named("@+id/app_bar").and_then(|bar| bar.child("tabs")).map(|c| c.local_name()),
            Some("TabLayout")
        );
        assert!(document.app_bar_named("nope").is_none());
    }
}
