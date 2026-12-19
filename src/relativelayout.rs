//! RelativeLayout rules for the layout editor (catalog RS-121).
//!
//! `RelativeLayout` positions each child by relating its edges to the parent or
//! to other children: "below the title", "aligned to the icon's top", "pinned
//! to the parent's end". Android Studio's design surface has to understand
//! those rules to draw the preview, to validate them, and to move a view
//! without breaking the XML. This module is the headless half of that: it
//! parses the rules out of layout XML, keeps an editable model, and solves the
//! dependency graph into concrete rectangles.
//!
//! Everything is `std`-only and free of crate references, so the file compiles
//! and tests on its own as a crate root.
//!
//! # 1. Layout XML subset
//!
//! [`parse`] is a tolerant XML reader. Comments, CDATA sections, declarations,
//! single or double quotes, unquoted attribute values, self-closing tags and
//! unclosed tags are all accepted. Every element whose local name is
//! `RelativeLayout` (`RelativeLayout`, `android.widget.RelativeLayout`, ...)
//! starts a [`Group`]; its direct element children become [`Child`] entries.
//! Nested RelativeLayouts appear both as a child of their parent group and as
//! a group of their own. Malformed input is reported as an [`Issue`], never a
//! panic.
//!
//! # 2. Child attributes
//!
//! ```text
//! android:id="@+id/title"                     view id (@+id/, @id/ or bare)
//! android:layout_width="48dp"                match_parent | wrap_content | Ndp
//! android:layout_height="wrap_content"       (same grammar)
//! android:layout_margin="8dp"                all four sides
//! android:layout_marginLeft="4dp"            one side, also Right/Top/Bottom
//! android:layout_marginStart="4dp"           start/end are direction-aware
//! android:layout_marginHorizontal="2dp"      left+right / top+bottom
//! android:layout_alignWithParentIfMissing="true"
//! android:layout_toRightOf="@id/icon"        relative rules, see below
//! android:visibility="gone"                 visible | invisible | gone
//! ```
//!
//! Lengths accept `dp`, `dip` and bare numbers only; other units are reported
//! as invalid instead of being silently reinterpreted.
//!
//! # 3. Rules
//!
//! | Attribute | Meaning |
//! |---|---|
//! | `alignParentTop/Bottom/Left/Right` | pin that edge to the parent |
//! | `alignParentStart/End` | direction-aware parent pin |
//! | `centerInParent`, `centerHorizontal`, `centerVertical` | centre |
//! | `above`, `below` | stack vertically relative to a view |
//! | `toLeftOf`, `toRightOf` | place beside a view (physical) |
//! | `toStartOf`, `toEndOf` | place beside a view (direction-aware) |
//! | `alignTop/Bottom/Left/Right` | share one physical edge |
//! | `alignStart/End` | share one direction-aware edge |
//! | `alignBaseline` | share a text baseline |
//!
//! Boolean rules are enabled by `"true"` and dropped by `"false"`. Target
//! rules normalise `@id/x`, `@+id/x`, `@android:id/x` and bare `x` to `x`.
//!
//! # 4. Solving
//!
//! [`solve`] computes each child's `left`, `right`, `top` and `bottom` edges
//! lazily, so a rule may point at a view that is itself positioned by rules.
//! The documented precedence for one edge is:
//!
//! 1. parent pins (`alignParent*`),
//! 2. stacking or alignment rules (`toRightOf`, `alignLeft`, ...),
//! 3. secondary rules that set the same edge from the opposite anchor
//!    (`alignRight` also fixes a left edge when no left rule exists),
//! 4. centring, but only when the axis has no other rule at all.
//!
//! Among rules of the same precedence the first one in document order wins.
//! When both edges of an axis resolve, the child spans them (the solved width
//! wins over the declared one, exactly like RelativeLayout's measure pass).
//! When only one resolves, the measured size is kept.
//!
//! `wrap_content` takes its size from the [`Measurement`] passed by the
//! renderer (zero when absent); `match_parent` fills the parent minus margins.
//!
//! Anchors that point at a `gone` view follow that view's own rule of the same
//! kind, up to [`MAX_ANCHOR_FOLLOW`] hops. A missing anchor is an
//! [`IssueKind::UnknownAnchor`] unless `alignWithParentIfMissing` substitutes
//! the parent. Cycles are detected and reported as [`IssueKind::AnchorCycle`]
//! instead of recursing forever, and every arithmetic result stays finite.

/// Most issues kept per document or solution; further issues are dropped.
pub const MAX_ISSUES: usize = 200;

/// How many `gone` views one anchor may follow before giving up.
pub const MAX_ANCHOR_FOLLOW: usize = 32;

/// Deepest edge dependency chain the solver follows.
pub const MAX_SOLVE_DEPTH: usize = 256;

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
    /// The Android resource qualifier (`ldltr` or `ldrtl`).
    pub fn qualifier(self) -> &'static str {
        match self {
            Direction::Ltr => "ldltr",
            Direction::Rtl => "ldrtl",
        }
    }

    /// The opposite direction.
    pub fn flipped(self) -> Direction {
        match self {
            Direction::Ltr => Direction::Rtl,
            Direction::Rtl => Direction::Ltr,
        }
    }

    /// Whether this is right-to-left.
    pub fn is_rtl(self) -> bool {
        self == Direction::Rtl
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
    /// Measured but not drawn; it still occupies space.
    Invisible,
    /// Not drawn and not measured; anchors treat it as absent.
    Gone,
}

impl Visibility {
    /// Parse an Android visibility value; unknown values are `None`.
    pub fn parse(value: &str) -> Option<Visibility> {
        match value.trim() {
            "visible" => Some(Visibility::Visible),
            "invisible" => Some(Visibility::Invisible),
            "gone" => Some(Visibility::Gone),
            _ => None,
        }
    }

    /// The value written back to XML.
    pub fn xml(self) -> &'static str {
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
// Lengths and margins
// ---------------------------------------------------------------------------

/// The `android:layout_width` / `android:layout_height` of a child.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Length {
    /// `match_parent` / `fill_parent`.
    MatchParent,
    /// `wrap_content`.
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

    /// The value written back to XML.
    pub fn xml(self) -> String {
        match self {
            Length::MatchParent => "match_parent".to_string(),
            Length::WrapContent => "wrap_content".to_string(),
            Length::Fixed(value) => format!("{}dp", trim_number(value)),
        }
    }
}

/// Parse a dp length: `16dp`, `16dip` or a bare number.
///
/// Returns `None` for an empty string, another unit (`sp`, `px`, ...) or a
/// non-finite number.
pub fn parse_dp(value: &str) -> Option<f32> {
    let value = value.trim();
    let number = if let Some(rest) = value.strip_suffix("dip") {
        rest
    } else if let Some(rest) = value.strip_suffix("dp") {
        rest
    } else {
        value
    };
    if number.is_empty() {
        return None;
    }
    number
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|parsed| parsed.is_finite())
}

/// Margins (or padding) of one side each, with optional start/end overrides.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Margins {
    /// Physical left margin.
    pub left: f32,
    /// Physical top margin.
    pub top: f32,
    /// Physical right margin.
    pub right: f32,
    /// Physical bottom margin.
    pub bottom: f32,
    /// `layout_marginStart` / `paddingStart`, when present.
    pub start: Option<f32>,
    /// `layout_marginEnd` / `paddingEnd`, when present.
    pub end: Option<f32>,
}

impl Margins {
    /// Set one side from an attribute suffix and value.
    ///
    /// `suffix` is the part after the common prefix: `""` for the shorthand
    /// (`layout_margin`), otherwise `Left`, `Right`, `Top`, `Bottom`, `Start`,
    /// `End`, `Horizontal` or `Vertical`.
    pub fn set(&mut self, suffix: &str, value: &str) -> Result<(), String> {
        let number = parse_dp(value)
            .ok_or_else(|| format!("expected a dp length, got {:?}", value))?;
        match suffix {
            "" => {
                self.left = number;
                self.right = number;
                self.top = number;
                self.bottom = number;
            }
            "Left" => self.left = number,
            "Right" => self.right = number,
            "Top" => self.top = number,
            "Bottom" => self.bottom = number,
            "Start" => self.start = Some(number),
            "End" => self.end = Some(number),
            "Horizontal" => {
                self.left = number;
                self.right = number;
            }
            "Vertical" => {
                self.top = number;
                self.bottom = number;
            }
            other => return Err(format!("unknown margin side {:?}", other)),
        }
        Ok(())
    }

    /// Margin attached to one physical edge.
    ///
    /// `start`/`end` win over `left`/`right` on the side they describe, so in
    /// RTL the start margin belongs to the right edge.
    fn edge(&self, edge: Edge, direction: Direction) -> f32 {
        match edge {
            Edge::Left => {
                if direction == Direction::Ltr {
                    self.start.unwrap_or(self.left)
                } else {
                    self.end.unwrap_or(self.left)
                }
            }
            Edge::Right => {
                if direction == Direction::Ltr {
                    self.end.unwrap_or(self.right)
                } else {
                    self.start.unwrap_or(self.right)
                }
            }
            Edge::Top => self.top,
            Edge::Bottom => self.bottom,
        }
    }

    /// The start margin for `direction` (`start`, falling back to the physical
    /// side that `start` maps to).
    pub fn leading(&self, direction: Direction) -> f32 {
        self.edge(edge_for_start(direction), direction)
    }

    /// The end margin for `direction`.
    pub fn trailing(&self, direction: Direction) -> f32 {
        self.edge(edge_for_start(direction).opposite_horizontal(), direction)
    }

    /// Margins resolved to physical `(left, top, right, bottom)`.
    pub fn physical(&self, direction: Direction) -> (f32, f32, f32, f32) {
        (
            self.edge(Edge::Left, direction),
            self.top,
            self.edge(Edge::Right, direction),
            self.bottom,
        )
    }
}

// ---------------------------------------------------------------------------
// Rules
// ---------------------------------------------------------------------------

/// One `android:layout_*` rule of a RelativeLayout child.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rule {
    /// `layout_alignParentTop`.
    AlignParentTop,
    /// `layout_alignParentBottom`.
    AlignParentBottom,
    /// `layout_alignParentLeft`.
    AlignParentLeft,
    /// `layout_alignParentRight`.
    AlignParentRight,
    /// `layout_alignParentStart`.
    AlignParentStart,
    /// `layout_alignParentEnd`.
    AlignParentEnd,
    /// `layout_centerInParent`.
    CenterInParent,
    /// `layout_centerHorizontal`.
    CenterHorizontal,
    /// `layout_centerVertical`.
    CenterVertical,
    /// `layout_above` a view.
    Above(String),
    /// `layout_below` a view.
    Below(String),
    /// `layout_toLeftOf` a view.
    ToLeftOf(String),
    /// `layout_toRightOf` a view.
    ToRightOf(String),
    /// `layout_toStartOf` a view.
    ToStartOf(String),
    /// `layout_toEndOf` a view.
    ToEndOf(String),
    /// `layout_alignTop` with a view.
    AlignTop(String),
    /// `layout_alignBottom` with a view.
    AlignBottom(String),
    /// `layout_alignLeft` with a view.
    AlignLeft(String),
    /// `layout_alignRight` with a view.
    AlignRight(String),
    /// `layout_alignStart` with a view.
    AlignStart(String),
    /// `layout_alignEnd` with a view.
    AlignEnd(String),
    /// `layout_alignBaseline` with a view.
    AlignBaseline(String),
}

/// Outcome of reading one attribute as a rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RuleParse {
    /// The attribute is a rule and it is enabled.
    Rule(Rule),
    /// The attribute is a boolean rule written as `"false"`.
    Disabled,
    /// The attribute does not name a rule at all.
    NotARule,
    /// The attribute names a rule but the value is not usable.
    Invalid(String),
}

/// The relation a target-taking rule expresses, independent of direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnchorKind {
    /// `layout_toLeftOf`.
    ToLeftOf,
    /// `layout_toRightOf`.
    ToRightOf,
    /// `layout_toStartOf`.
    ToStartOf,
    /// `layout_toEndOf`.
    ToEndOf,
    /// `layout_above`.
    Above,
    /// `layout_below`.
    Below,
    /// `layout_alignTop`.
    AlignTop,
    /// `layout_alignBottom`.
    AlignBottom,
    /// `layout_alignLeft`.
    AlignLeft,
    /// `layout_alignRight`.
    AlignRight,
    /// `layout_alignStart`.
    AlignStart,
    /// `layout_alignEnd`.
    AlignEnd,
    /// `layout_alignBaseline`.
    AlignBaseline,
}

impl AnchorKind {
    /// The attribute suffix that expresses this relation.
    pub fn attribute_suffix(self) -> &'static str {
        match self {
            AnchorKind::ToLeftOf => "toLeftOf",
            AnchorKind::ToRightOf => "toRightOf",
            AnchorKind::ToStartOf => "toStartOf",
            AnchorKind::ToEndOf => "toEndOf",
            AnchorKind::Above => "above",
            AnchorKind::Below => "below",
            AnchorKind::AlignTop => "alignTop",
            AnchorKind::AlignBottom => "alignBottom",
            AnchorKind::AlignLeft => "alignLeft",
            AnchorKind::AlignRight => "alignRight",
            AnchorKind::AlignStart => "alignStart",
            AnchorKind::AlignEnd => "alignEnd",
            AnchorKind::AlignBaseline => "alignBaseline",
        }
    }

    /// `(self edge, target edge)` this relation fixes for `direction`.
    fn edges(self, direction: Direction) -> (Edge, TargetEdge) {
        match self {
            AnchorKind::ToLeftOf => (Edge::Right, TargetEdge::Left),
            AnchorKind::ToRightOf => (Edge::Left, TargetEdge::Right),
            AnchorKind::ToStartOf => {
                if direction == Direction::Ltr {
                    (Edge::Right, TargetEdge::Left)
                } else {
                    (Edge::Left, TargetEdge::Right)
                }
            }
            AnchorKind::ToEndOf => {
                if direction == Direction::Ltr {
                    (Edge::Left, TargetEdge::Right)
                } else {
                    (Edge::Right, TargetEdge::Left)
                }
            }
            AnchorKind::Above => (Edge::Bottom, TargetEdge::Top),
            AnchorKind::Below => (Edge::Top, TargetEdge::Bottom),
            AnchorKind::AlignTop => (Edge::Top, TargetEdge::Top),
            AnchorKind::AlignBottom => (Edge::Bottom, TargetEdge::Bottom),
            AnchorKind::AlignLeft => (Edge::Left, TargetEdge::Left),
            AnchorKind::AlignRight => (Edge::Right, TargetEdge::Right),
            AnchorKind::AlignStart => {
                if direction == Direction::Ltr {
                    (Edge::Left, TargetEdge::Left)
                } else {
                    (Edge::Right, TargetEdge::Right)
                }
            }
            AnchorKind::AlignEnd => {
                if direction == Direction::Ltr {
                    (Edge::Right, TargetEdge::Right)
                } else {
                    (Edge::Left, TargetEdge::Left)
                }
            }
            AnchorKind::AlignBaseline => (Edge::Top, TargetEdge::Top),
        }
    }
}

impl Rule {
    /// Parse one attribute into a rule.
    ///
    /// `name` may carry the `android:` prefix or not.
    pub fn parse_rule(name: &str, value: &str) -> RuleParse {
        let name = name.strip_prefix("android:").unwrap_or(name);
        let suffix = match name.strip_prefix("layout_") {
            Some(suffix) => suffix,
            None => return RuleParse::NotARule,
        };
        let value = value.trim();
        let boolean = |variant| match value {
            "true" => RuleParse::Rule(variant),
            "false" => RuleParse::Disabled,
            other => RuleParse::Invalid(format!(
                "expected true or false, got {:?}",
                other
            )),
        };
        let target = |variant: fn(String) -> Rule| match normalize_id(value) {
            Some(id) => RuleParse::Rule(variant(id)),
            None => RuleParse::Invalid(format!("expected a view id, got {:?}", value)),
        };
        match suffix {
            "alignParentTop" => boolean(Rule::AlignParentTop),
            "alignParentBottom" => boolean(Rule::AlignParentBottom),
            "alignParentLeft" => boolean(Rule::AlignParentLeft),
            "alignParentRight" => boolean(Rule::AlignParentRight),
            "alignParentStart" => boolean(Rule::AlignParentStart),
            "alignParentEnd" => boolean(Rule::AlignParentEnd),
            "centerInParent" => boolean(Rule::CenterInParent),
            "centerHorizontal" => boolean(Rule::CenterHorizontal),
            "centerVertical" => boolean(Rule::CenterVertical),
            "above" => target(Rule::Above),
            "below" => target(Rule::Below),
            "toLeftOf" => target(Rule::ToLeftOf),
            "toRightOf" => target(Rule::ToRightOf),
            "toStartOf" => target(Rule::ToStartOf),
            "toEndOf" => target(Rule::ToEndOf),
            "alignTop" => target(Rule::AlignTop),
            "alignBottom" => target(Rule::AlignBottom),
            "alignLeft" => target(Rule::AlignLeft),
            "alignRight" => target(Rule::AlignRight),
            "alignStart" => target(Rule::AlignStart),
            "alignEnd" => target(Rule::AlignEnd),
            "alignBaseline" => target(Rule::AlignBaseline),
            _ => RuleParse::NotARule,
        }
    }

    /// The anchor relation, for the rules that reference another view.
    pub fn anchor_kind(&self) -> Option<AnchorKind> {
        match self {
            Rule::Above(_) => Some(AnchorKind::Above),
            Rule::Below(_) => Some(AnchorKind::Below),
            Rule::ToLeftOf(_) => Some(AnchorKind::ToLeftOf),
            Rule::ToRightOf(_) => Some(AnchorKind::ToRightOf),
            Rule::ToStartOf(_) => Some(AnchorKind::ToStartOf),
            Rule::ToEndOf(_) => Some(AnchorKind::ToEndOf),
            Rule::AlignTop(_) => Some(AnchorKind::AlignTop),
            Rule::AlignBottom(_) => Some(AnchorKind::AlignBottom),
            Rule::AlignLeft(_) => Some(AnchorKind::AlignLeft),
            Rule::AlignRight(_) => Some(AnchorKind::AlignRight),
            Rule::AlignStart(_) => Some(AnchorKind::AlignStart),
            Rule::AlignEnd(_) => Some(AnchorKind::AlignEnd),
            Rule::AlignBaseline(_) => Some(AnchorKind::AlignBaseline),
            _ => None,
        }
    }

    /// The referenced view id, if the rule takes one.
    pub fn target(&self) -> Option<&str> {
        match self {
            Rule::Above(target)
            | Rule::Below(target)
            | Rule::ToLeftOf(target)
            | Rule::ToRightOf(target)
            | Rule::ToStartOf(target)
            | Rule::ToEndOf(target)
            | Rule::AlignTop(target)
            | Rule::AlignBottom(target)
            | Rule::AlignLeft(target)
            | Rule::AlignRight(target)
            | Rule::AlignStart(target)
            | Rule::AlignEnd(target)
            | Rule::AlignBaseline(target) => Some(target),
            _ => None,
        }
    }

    /// Whether the rule positions along the horizontal axis.
    pub fn affects_axis(&self, horizontal: bool) -> bool {
        match self {
            Rule::CenterInParent | Rule::CenterHorizontal | Rule::CenterVertical => false,
            Rule::AlignParentTop
            | Rule::AlignParentBottom
            | Rule::Above(_)
            | Rule::Below(_)
            | Rule::AlignTop(_)
            | Rule::AlignBottom(_)
            | Rule::AlignBaseline(_) => !horizontal,
            _ => horizontal,
        }
    }

    /// Precedence of the rule while solving one edge; lower wins.
    fn priority(&self) -> u8 {
        match self {
            Rule::AlignParentTop
            | Rule::AlignParentBottom
            | Rule::AlignParentLeft
            | Rule::AlignParentRight
            | Rule::AlignParentStart
            | Rule::AlignParentEnd => 10,
            Rule::Above(_)
            | Rule::Below(_)
            | Rule::ToLeftOf(_)
            | Rule::ToRightOf(_)
            | Rule::ToStartOf(_)
            | Rule::ToEndOf(_) => 20,
            Rule::AlignTop(_)
            | Rule::AlignBottom(_)
            | Rule::AlignLeft(_)
            | Rule::AlignRight(_)
            | Rule::AlignStart(_)
            | Rule::AlignEnd(_)
            | Rule::AlignBaseline(_) => 30,
            Rule::CenterInParent | Rule::CenterHorizontal | Rule::CenterVertical => 90,
        }
    }

    /// The full attribute this rule came from, without a value.
    pub fn attribute_name(&self) -> String {
        match self {
            Rule::AlignParentTop => "android:layout_alignParentTop".to_string(),
            Rule::AlignParentBottom => "android:layout_alignParentBottom".to_string(),
            Rule::AlignParentLeft => "android:layout_alignParentLeft".to_string(),
            Rule::AlignParentRight => "android:layout_alignParentRight".to_string(),
            Rule::AlignParentStart => "android:layout_alignParentStart".to_string(),
            Rule::AlignParentEnd => "android:layout_alignParentEnd".to_string(),
            Rule::CenterInParent => "android:layout_centerInParent".to_string(),
            Rule::CenterHorizontal => "android:layout_centerHorizontal".to_string(),
            Rule::CenterVertical => "android:layout_centerVertical".to_string(),
            other => format!(
                "android:layout_{}",
                other.anchor_kind().map(|kind| kind.attribute_suffix()).unwrap_or("")
            ),
        }
    }

    /// The rule serialized as one XML attribute, e.g. `android:layout_below="@id/title"`.
    pub fn to_attribute(&self) -> String {
        let name = self.attribute_name();
        match self {
            Rule::AlignParentTop
            | Rule::AlignParentBottom
            | Rule::AlignParentLeft
            | Rule::AlignParentRight
            | Rule::AlignParentStart
            | Rule::AlignParentEnd
            | Rule::CenterInParent
            | Rule::CenterHorizontal
            | Rule::CenterVertical => format!("{}=\"true\"", name),
            other => format!(
                "{}=\"@id/{}\"",
                name,
                escape_attribute(other.target().unwrap_or(""))
            ),
        }
    }
}

/// Normalise a view id reference to its bare name.
///
/// Accepts `@+id/x`, `@id/x`, `@android:id/x` and `x`. `@null`, `@empty` and
/// an empty string are `None`.
pub fn normalize_id(value: &str) -> Option<String> {
    let value = value.trim().trim_matches('"').trim_matches('\'');
    if value.is_empty() || value == "@null" || value == "@empty" {
        return None;
    }
    let bare = value.rsplit('/').next().unwrap_or(value);
    if bare.is_empty() || bare == "null" {
        return None;
    }
    Some(bare.to_string())
}

// ---------------------------------------------------------------------------
// Child model
// ---------------------------------------------------------------------------

/// One direct child of a RelativeLayout, as seen by the editor.
#[derive(Clone, Debug, PartialEq)]
pub struct Child {
    /// View id without the `@+id/` prefix.
    pub id: Option<String>,
    /// Element name, e.g. `TextView`.
    pub tag: String,
    /// `android:layout_width`.
    pub width: Length,
    /// `android:layout_height`.
    pub height: Length,
    /// Margins of the four sides plus start/end overrides.
    pub margins: Margins,
    /// Rules in document order.
    pub rules: Vec<Rule>,
    /// `android:visibility`.
    pub visibility: Visibility,
    /// `android:layout_alignWithParentIfMissing`.
    pub align_with_parent_if_missing: bool,
}

impl Child {
    /// A child of `tag` with wrap-content size, no margins, no rules and
    /// visible.
    pub fn new(tag: impl Into<String>) -> Child {
        Child {
            id: None,
            tag: tag.into(),
            width: Length::WrapContent,
            height: Length::WrapContent,
            margins: Margins::default(),
            rules: Vec::new(),
            visibility: Visibility::Visible,
            align_with_parent_if_missing: false,
        }
    }

    /// The rule for one anchor relation, if present.
    pub fn rule(&self, kind: AnchorKind) -> Option<&Rule> {
        self.rules
            .iter()
            .find(|rule| rule.anchor_kind() == Some(kind))
    }

    /// Insert a rule, replacing any rule of the same variant.
    pub fn set_rule(&mut self, rule: Rule) {
        let slot = std::mem::discriminant(&rule);
        if let Some(existing) = self
            .rules
            .iter_mut()
            .find(|existing| std::mem::discriminant(*existing) == slot)
        {
            *existing = rule;
        } else {
            self.rules.push(rule);
        }
    }

    /// Remove the rule for one anchor relation.
    pub fn remove_rule(&mut self, kind: AnchorKind) -> Option<Rule> {
        let index = self
            .rules
            .iter()
            .position(|rule| rule.anchor_kind() == Some(kind))?;
        Some(self.rules.remove(index))
    }

    /// Follow a gone view's own rule of the same kind.
    fn follow_target(&self, kind: AnchorKind) -> Option<&str> {
        self.rule(kind).and_then(|rule| rule.target())
    }

    /// Every attribute of this child serialized into one XML fragment.
    pub fn xml_attributes(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if let Some(id) = &self.id {
            parts.push(format!("android:id=\"@+id/{}\"", escape_attribute(id)));
        }
        parts.push(format!("android:layout_width=\"{}\"", self.width.xml()));
        parts.push(format!("android:layout_height=\"{}\"", self.height.xml()));
        if self.visibility != Visibility::Visible {
            parts.push(format!(
                "android:visibility=\"{}\"",
                self.visibility.xml()
            ));
        }
        if self.align_with_parent_if_missing {
            parts.push(
                "android:layout_alignWithParentIfMissing=\"true\"".to_string(),
            );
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
        for rule in &self.rules {
            parts.push(rule.to_attribute());
        }
        parts.join(" ")
    }
}

// ---------------------------------------------------------------------------
// Groups and documents
// ---------------------------------------------------------------------------

/// One RelativeLayout element and its direct children.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    /// `android:id` of the RelativeLayout itself.
    pub id: Option<String>,
    /// Element name as written, e.g. `RelativeLayout`.
    pub tag: String,
    /// `android:padding*` of the container.
    pub padding: Margins,
    /// Direct element children, in document order.
    pub children: Vec<Child>,
}

impl Group {
    /// An empty group for `tag`.
    pub fn new(tag: impl Into<String>) -> Group {
        Group {
            id: None,
            tag: tag.into(),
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

    /// Serialize the group back to layout XML.
    ///
    /// The model is flat, so children are emitted self-closing even when the
    /// source nested views inside them.
    pub fn to_xml(&self) -> String {
        let mut out = String::new();
        out.push('<');
        out.push_str(&self.tag);
        if let Some(id) = &self.id {
            out.push_str(&format!(" android:id=\"@+id/{}\"", escape_attribute(id)));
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
            out.push_str(&format!(
                " android:paddingStart=\"{}dp\"",
                trim_number(start)
            ));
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

/// Parsed layout document: every RelativeLayout group plus parse issues.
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

    /// Find a group by its RelativeLayout id.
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

    /// Whether no RelativeLayout was found.
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }
}

// ---------------------------------------------------------------------------
// Issues
// ---------------------------------------------------------------------------

/// Category of a parse or solve problem.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IssueKind {
    /// A start tag was never closed.
    UnclosedTag,
    /// A closing tag had no matching open element.
    UnexpectedCloseTag,
    /// A width, height or margin was not a dp length.
    InvalidDimension,
    /// A margin attribute named an unknown side.
    InvalidMargin,
    /// A rule attribute had an unusable value.
    InvalidRule,
    /// Two children share one id.
    DuplicateId,
    /// A rule references a missing view.
    UnknownAnchor,
    /// Anchor rules depend on each other in a loop.
    AnchorCycle,
    /// The dependency chain exceeded [`MAX_SOLVE_DEPTH`].
    TooDeep,
}

impl IssueKind {
    /// Short human-readable label.
    pub fn label(self) -> &'static str {
        match self {
            IssueKind::UnclosedTag => "unclosed tag",
            IssueKind::UnexpectedCloseTag => "unexpected close tag",
            IssueKind::InvalidDimension => "invalid dimension",
            IssueKind::InvalidMargin => "invalid margin",
            IssueKind::InvalidRule => "invalid rule",
            IssueKind::DuplicateId => "duplicate id",
            IssueKind::UnknownAnchor => "unknown anchor",
            IssueKind::AnchorCycle => "anchor cycle",
            IssueKind::TooDeep => "dependency chain too deep",
        }
    }
}

/// One problem found while parsing or solving a layout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Issue {
    /// Category.
    pub kind: IssueKind,
    /// View id or element name the problem belongs to.
    pub element: Option<String>,
    /// Long-form explanation.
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

/// Push an issue unless the document already reached [`MAX_ISSUES`].
fn push_issue(issues: &mut Vec<Issue>, issue: Issue) {
    if issues.len() < MAX_ISSUES {
        issues.push(issue);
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
            .find(|ch: char| ch.is_whitespace())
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

/// Decode the five XML entities and numeric character references.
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
                    u32::from_str_radix(&entity[2..], 16)
                        .ok()
                        .and_then(char::from_u32)
                }
                _ if entity.starts_with('#') => {
                    entity[1..].parse::<u32>().ok().and_then(char::from_u32)
                }
                _ => None,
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
                rest = &after[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Escape one attribute value.
fn escape_attribute(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            other => out.push(other),
        }
    }
    out
}

/// Local element name: `android.widget.RelativeLayout` -> `RelativeLayout`.
fn local_name(name: &str) -> &str {
    name.rsplit(['.', ':']).next().unwrap_or(name)
}

// ---------------------------------------------------------------------------
// Parsing
// ---------------------------------------------------------------------------

/// Parse layout XML into RelativeLayout groups.
///
/// Every element whose local name is `RelativeLayout` becomes a [`Group`].
/// A nested RelativeLayout is both a child of its parent group and a group of
/// its own. Structural problems are collected in [`Layout::issues`] and never
/// abort parsing.
pub fn parse(xml: &str) -> Layout {
    let tags = scan_tags(xml);
    let mut layout = Layout::default();
    let mut stack: Vec<&str> = Vec::new();
    // (group index, nesting depth of the RelativeLayout element)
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
        // A direct child of the innermost open RelativeLayout.
        if let Some((group_index, group_depth)) = open_groups.last().copied() {
            if depth == group_depth + 1 {
                let child = parse_child(&tag, &mut layout.issues);
                layout.groups[group_index].children.push(child);
            }
        }

        if local_name(tag.name) == "RelativeLayout" {
            let group = parse_group(&tag, &mut layout.issues);
            layout.groups.push(group);
            if !tag.self_closing {
                open_groups.push((layout.groups.len() - 1, depth));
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

/// Build one child from its start tag.
fn parse_child(tag: &Tag<'_>, issues: &mut Vec<Issue>) -> Child {
    let mut child = Child::new(tag.name);
    for (name, raw) in &tag.attrs {
        let value = decode_entities(raw);
        match *name {
            "android:id" => child.id = normalize_id(&value),
            "android:layout_width" => match Length::parse(&value) {
                Some(length) => child.width = length,
                None => push_issue(
                    issues,
                    Issue::new(
                        IssueKind::InvalidDimension,
                        child.id.clone(),
                        format!("layout_width {:?} is not a length", value),
                    ),
                ),
            },
            "android:layout_height" => match Length::parse(&value) {
                Some(length) => child.height = length,
                None => push_issue(
                    issues,
                    Issue::new(
                        IssueKind::InvalidDimension,
                        child.id.clone(),
                        format!("layout_height {:?} is not a length", value),
                    ),
                ),
            },
            "android:visibility" => match Visibility::parse(&value) {
                Some(visibility) => child.visibility = visibility,
                None => push_issue(
                    issues,
                    Issue::new(
                        IssueKind::InvalidRule,
                        child.id.clone(),
                        format!("visibility {:?} is not visible, invisible or gone", value),
                    ),
                ),
            },
            "android:layout_alignWithParentIfMissing" => {
                child.align_with_parent_if_missing = value.trim() == "true";
            }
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
                } else {
                    match Rule::parse_rule(other, &value) {
                        RuleParse::Rule(rule) => child.rules.push(rule),
                        RuleParse::Disabled | RuleParse::NotARule => {}
                        RuleParse::Invalid(detail) => push_issue(
                            issues,
                            Issue::new(
                                IssueKind::InvalidRule,
                                child.id.clone(),
                                format!("{}: {}", other, detail),
                            ),
                        ),
                    }
                }
            }
        }
    }
    child
}

/// Build one group from a RelativeLayout start tag.
fn parse_group(tag: &Tag<'_>, issues: &mut Vec<Issue>) -> Group {
    let mut group = Group::new(tag.name);
    for (name, raw) in &tag.attrs {
        let value = decode_entities(raw);
        if *name == "android:id" {
            group.id = normalize_id(&value);
        } else if let Some(suffix) = name.strip_prefix("android:padding") {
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
    group
}

// ---------------------------------------------------------------------------
// Geometry
// ---------------------------------------------------------------------------

/// An axis-aligned rectangle in dp.
#[derive(Clone, Copy, Debug, PartialEq)]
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
    /// Build a rectangle from its edges.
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
        (self.left + self.right) / 2.0
    }

    /// Vertical centre.
    pub fn center_y(&self) -> f32 {
        (self.top + self.bottom) / 2.0
    }

    /// Whether a point lies inside (edges included).
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.left && x <= self.right && y >= self.top && y <= self.bottom
    }

    /// Whether two rectangles share any area.
    pub fn overlaps(&self, other: &Rect) -> bool {
        self.left < other.right
            && other.left < self.right
            && self.top < other.bottom
            && other.top < self.bottom
    }

    /// A copy shifted by `(dx, dy)`.
    pub fn offset(&self, dx: f32, dy: f32) -> Rect {
        Rect::new(
            self.left + dx,
            self.top + dy,
            self.right + dx,
            self.bottom + dy,
        )
    }
}

/// Internal edge selector.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

impl Edge {
    fn index(self) -> usize {
        match self {
            Edge::Left => 0,
            Edge::Right => 1,
            Edge::Top => 2,
            Edge::Bottom => 3,
        }
    }

    fn horizontal(self) -> bool {
        matches!(self, Edge::Left | Edge::Right)
    }

    fn opposite_horizontal(self) -> Edge {
        match self {
            Edge::Left => Edge::Right,
            Edge::Right => Edge::Left,
            other => other,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Edge::Left => "left",
            Edge::Right => "right",
            Edge::Top => "top",
            Edge::Bottom => "bottom",
        }
    }
}

/// The physical edge of the start side for `direction`.
fn edge_for_start(direction: Direction) -> Edge {
    match direction {
        Direction::Ltr => Edge::Left,
        Direction::Rtl => Edge::Right,
    }
}

/// Edge of an anchor view a rule reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TargetEdge {
    Left,
    Right,
    Top,
    Bottom,
}

impl TargetEdge {
    fn edge(self) -> Edge {
        match self {
            TargetEdge::Left => Edge::Left,
            TargetEdge::Right => Edge::Right,
            TargetEdge::Top => Edge::Top,
            TargetEdge::Bottom => Edge::Bottom,
        }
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
    /// Baseline offset from the top, for `alignBaseline`.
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

// ---------------------------------------------------------------------------
// Solving
// ---------------------------------------------------------------------------

/// Options for [`solve`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SolveOptions {
    /// Direction of the preview.
    pub direction: Direction,
    /// Default for children without an explicit
    /// `alignWithParentIfMissing` attribute.
    pub align_with_parent_if_missing: bool,
}

impl Default for SolveOptions {
    fn default() -> Self {
        SolveOptions {
            direction: Direction::Ltr,
            align_with_parent_if_missing: false,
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
}

/// Result of solving one group.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Solution {
    /// One placement per child, in document order.
    pub placements: Vec<Placement>,
    /// Reference and dependency problems.
    pub issues: Vec<Issue>,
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

    /// Whether no child was solved.
    pub fn is_empty(&self) -> bool {
        self.placements.is_empty()
    }
}

/// Solve one RelativeLayout group into rectangles.
///
/// `container_width` and `container_height` are the preview bounds in dp;
/// `measurements` supplies the `wrap_content` sizes (missing entries measure
/// zero). Non-finite container sizes are clamped to zero. The returned
/// [`Solution`] has one placement per child and reports unknown anchors,
/// duplicate ids and cycles.
pub fn solve(
    group: &Group,
    container_width: f32,
    container_height: f32,
    measurements: &[Measurement],
    options: &SolveOptions,
) -> Solution {
    let mut solver = Solver {
        group,
        width: finite_or_zero(container_width).max(0.0),
        height: finite_or_zero(container_height).max(0.0),
        direction: options.direction,
        default_align: options.align_with_parent_if_missing,
        sizes: Vec::with_capacity(group.children.len()),
        baselines: Vec::with_capacity(group.children.len()),
        states: vec![[State::Unknown; 4]; group.children.len()],
        issues: Vec::new(),
    };
    solver.prepare(measurements);

    let mut placements = Vec::with_capacity(group.children.len());
    for index in 0..group.children.len() {
        let rect = solver.rect(index, 0);
        placements.push(Placement {
            index,
            id: group.children[index].id.clone(),
            rect,
            visibility: group.children[index].visibility,
        });
    }

    Solution {
        placements,
        issues: solver.issues,
    }
}

/// Resolution state of one edge.
#[derive(Clone, Copy)]
enum State {
    Unknown,
    Visiting,
    Done(Option<f32>),
}

/// Mutable solver working through one group.
struct Solver<'a> {
    group: &'a Group,
    width: f32,
    height: f32,
    direction: Direction,
    default_align: bool,
    sizes: Vec<(f32, f32)>,
    baselines: Vec<Option<f32>>,
    states: Vec<[State; 4]>,
    issues: Vec<Issue>,
}

impl<'a> Solver<'a> {
    /// Resolve sizes and baselines once, before any edge.
    fn prepare(&mut self, measurements: &[Measurement]) {
        for index in 0..self.group.children.len() {
            let id = self.group.children[index].id.clone();
            if let Some(id) = &id {
                if self.group.children[..index]
                    .iter()
                    .any(|child| child.id.as_deref() == Some(id))
                {
                    push_issue(
                        &mut self.issues,
                        Issue::new(
                            IssueKind::DuplicateId,
                            Some(id.clone()),
                            format!("duplicate id @id/{}; the first element wins", id),
                        ),
                    );
                }
            }
            let measurement = id
                .as_deref()
                .and_then(|id| measurements.iter().find(|item| item.id == id));
            let inner = self.inner();
            let child = &self.group.children[index];
            let width = match child.width {
                Length::Fixed(value) => size_of(value),
                Length::MatchParent => {
                    let left = child.margins.edge(Edge::Left, self.direction);
                    let right = child.margins.edge(Edge::Right, self.direction);
                    size_of(inner.width() - left - right)
                }
                Length::WrapContent => measurement.map(|item| size_of(item.width)).unwrap_or(0.0),
            };
            let height = match child.height {
                Length::Fixed(value) => size_of(value),
                Length::MatchParent => {
                    let top = child.margins.edge(Edge::Top, self.direction);
                    let bottom = child.margins.edge(Edge::Bottom, self.direction);
                    size_of(inner.height() - top - bottom)
                }
                Length::WrapContent => measurement.map(|item| size_of(item.height)).unwrap_or(0.0),
            };
            self.sizes.push((width, height));
            self.baselines
                .push(measurement.and_then(|item| item.baseline));
        }
        // An explicit measurement for a view that is not in the group is not
        // an error: renderers measure the whole document, not one group.
    }

    /// Container bounds minus padding.
    fn inner(&self) -> Rect {
        let padding = &self.group.padding;
        let left = padding.edge(Edge::Left, self.direction);
        let top = padding.edge(Edge::Top, self.direction);
        let right = padding.edge(Edge::Right, self.direction);
        let bottom = padding.edge(Edge::Bottom, self.direction);
        Rect::new(
            left,
            top,
            (self.width - right).max(left),
            (self.height - bottom).max(top),
        )
    }

    /// Index of the first child with `id`.
    fn find_child(&self, id: &str) -> Option<usize> {
        self.group
            .children
            .iter()
            .position(|child| child.id.as_deref() == Some(id))
    }

    /// Find an anchor, following gone views through the same relation.
    fn resolve_anchor(&self, id: &str, kind: AnchorKind) -> Option<usize> {
        let mut current = self.find_child(id);
        for _ in 0..MAX_ANCHOR_FOLLOW {
            let index = current?;
            if self.group.children[index].visibility != Visibility::Gone {
                return Some(index);
            }
            current = self.group.children[index]
                .follow_target(kind)
                .and_then(|next| self.find_child(next));
        }
        None
    }

    /// Resolve one edge of one child, memoized and cycle-safe.
    fn edge(&mut self, index: usize, edge: Edge, depth: usize) -> Option<f32> {
        if index >= self.group.children.len() {
            return None;
        }
        match self.states[index][edge.index()] {
            State::Done(value) => return value,
            State::Visiting => {
                let element = self.group.children[index].id.clone();
                push_issue(
                    &mut self.issues,
                    Issue::new(
                        IssueKind::AnchorCycle,
                        element,
                        format!(
                            "anchor cycle while resolving the {} edge; rule ignored",
                            edge.name()
                        ),
                    ),
                );
                return None;
            }
            State::Unknown => {}
        }
        if depth > MAX_SOLVE_DEPTH {
            let element = self.group.children[index].id.clone();
            push_issue(
                &mut self.issues,
                Issue::new(
                    IssueKind::TooDeep,
                    element,
                    format!("dependency chain longer than {} while resolving {}", MAX_SOLVE_DEPTH, edge.name()),
                ),
            );
            return None;
        }
        self.states[index][edge.index()] = State::Visiting;
        let value = self.compute_edge(index, edge, depth);
        self.states[index][edge.index()] = State::Done(value);
        value
    }

    /// Compute one edge from the child's rules.
    fn compute_edge(&mut self, index: usize, edge: Edge, depth: usize) -> Option<f32> {
        let child = self.group.children[index].clone();
        let direction = self.direction;
        let inner = self.inner();
        let mut best: Option<(u8, f32)> = None;

        for rule in &child.rules {
            let priority = rule.priority();
            match rule {
                Rule::AlignParentLeft => {
                    if edge == Edge::Left {
                        offer(
                            &mut best,
                            priority,
                            inner.left + child.margins.edge(Edge::Left, direction),
                        );
                    }
                }
                Rule::AlignParentRight => {
                    if edge == Edge::Right {
                        offer(
                            &mut best,
                            priority,
                            inner.right - child.margins.edge(Edge::Right, direction),
                        );
                    }
                }
                Rule::AlignParentTop => {
                    if edge == Edge::Top {
                        offer(
                            &mut best,
                            priority,
                            inner.top + child.margins.edge(Edge::Top, direction),
                        );
                    }
                }
                Rule::AlignParentBottom => {
                    if edge == Edge::Bottom {
                        offer(
                            &mut best,
                            priority,
                            inner.bottom - child.margins.edge(Edge::Bottom, direction),
                        );
                    }
                }
                Rule::AlignParentStart => match direction {
                    Direction::Ltr => {
                        if edge == Edge::Left {
                            offer(
                                &mut best,
                                priority,
                                inner.left + child.margins.edge(Edge::Left, direction),
                            );
                        }
                    }
                    Direction::Rtl => {
                        if edge == Edge::Right {
                            offer(
                                &mut best,
                                priority,
                                inner.right - child.margins.edge(Edge::Right, direction),
                            );
                        }
                    }
                },
                Rule::AlignParentEnd => match direction {
                    Direction::Ltr => {
                        if edge == Edge::Right {
                            offer(
                                &mut best,
                                priority,
                                inner.right - child.margins.edge(Edge::Right, direction),
                            );
                        }
                    }
                    Direction::Rtl => {
                        if edge == Edge::Left {
                            offer(
                                &mut best,
                                priority,
                                inner.left + child.margins.edge(Edge::Left, direction),
                            );
                        }
                    }
                },
                Rule::CenterInParent | Rule::CenterHorizontal | Rule::CenterVertical => {}
                other => {
                    if let Some(kind) = other.anchor_kind() {
                        if let Some(target) = other.target() {
                            let (self_edge, target_edge) = kind.edges(direction);
                            if self_edge == edge {
                                let value = if kind == AnchorKind::AlignBaseline {
                                    self.baseline_value(index, &child, target, depth)
                                } else {
                                    self.anchor_value(
                                        &child, edge, kind, target, target_edge, depth,
                                    )
                                };
                                if let Some(value) = value {
                                    offer(&mut best, priority, value);
                                }
                            }
                        }
                    }
                }
            }
        }

        if let Some((_, value)) = best {
            return Some(value);
        }
        if self.center_applies(index, edge) {
            return Some(self.center_value(index, edge));
        }
        None
    }

    /// Value of an anchor-based edge.
    fn anchor_value(
        &mut self,
        child: &Child,
        edge: Edge,
        kind: AnchorKind,
        target: &str,
        target_edge: TargetEdge,
        depth: usize,
    ) -> Option<f32> {
        let margin = child.margins.edge(edge, self.direction);
        let anchor = match self.resolve_anchor(target, kind) {
            Some(anchor) => anchor,
            None => {
                if child.align_with_parent_if_missing || self.default_align {
                    return self.parent_value(edge, target_edge, margin);
                }
                push_issue(
                    &mut self.issues,
                    Issue::new(
                        IssueKind::UnknownAnchor,
                        child.id.clone(),
                        format!("anchor @id/{} does not exist", target),
                    ),
                );
                return None;
            }
        };
        let position = self.assembled_edge(anchor, target_edge.edge(), depth + 1)?;
        Some(match edge {
            Edge::Left | Edge::Top => position + margin,
            Edge::Right | Edge::Bottom => position - margin,
        })
    }

    /// One edge of an anchor as the final rectangle shows it.
    ///
    /// The raw edge may be unset while the opposite edge plus the measured
    /// size still determine it, exactly like [`Solver::rect`] assembles a
    /// child. Only the requested axis is touched, so resolving an anchor never
    /// invents dependencies on the other axis.
    fn assembled_edge(&mut self, index: usize, edge: Edge, depth: usize) -> Option<f32> {
        if let Some(value) = self.edge(index, edge, depth) {
            return Some(value);
        }
        let opposite = match edge {
            Edge::Left => Edge::Right,
            Edge::Right => Edge::Left,
            Edge::Top => Edge::Bottom,
            Edge::Bottom => Edge::Top,
        };
        let other = self.edge(index, opposite, depth)?;
        let size = if edge.horizontal() {
            self.sizes[index].0
        } else {
            self.sizes[index].1
        };
        Some(match edge {
            Edge::Left | Edge::Top => other - size,
            Edge::Right | Edge::Bottom => other + size,
        })
    }

    /// Value of an edge when the missing anchor falls back to the parent.
    fn parent_value(&self, edge: Edge, target_edge: TargetEdge, margin: f32) -> Option<f32> {
        let inner = self.inner();
        let position = match target_edge {
            TargetEdge::Left => inner.left,
            TargetEdge::Right => inner.right,
            TargetEdge::Top => inner.top,
            TargetEdge::Bottom => inner.bottom,
        };
        Some(match edge {
            Edge::Left | Edge::Top => position + margin,
            Edge::Right | Edge::Bottom => position - margin,
        })
    }

    /// Top edge from `alignBaseline`, falling back to top alignment.
    fn baseline_value(
        &mut self,
        index: usize,
        child: &Child,
        target: &str,
        depth: usize,
    ) -> Option<f32> {
        let anchor = match self.resolve_anchor(target, AnchorKind::AlignBaseline) {
            Some(anchor) => anchor,
            None => {
                if child.align_with_parent_if_missing || self.default_align {
                    return Some(self.inner().top);
                }
                push_issue(
                    &mut self.issues,
                    Issue::new(
                        IssueKind::UnknownAnchor,
                        child.id.clone(),
                        format!("baseline anchor @id/{} does not exist", target),
                    ),
                );
                return None;
            }
        };
        let target_top = self.assembled_edge(anchor, Edge::Top, depth + 1)?;
        match (self.baselines[anchor], self.baselines[index]) {
            (Some(target_baseline), Some(own)) => Some(target_top + target_baseline - own),
            _ => Some(target_top),
        }
    }

    /// Whether a centre rule decides this edge.
    fn center_applies(&self, index: usize, edge: Edge) -> bool {
        let child = &self.group.children[index];
        let horizontal = edge.horizontal();
        let has_center = child.rules.iter().any(|rule| match rule {
            Rule::CenterInParent => true,
            Rule::CenterHorizontal => horizontal,
            Rule::CenterVertical => !horizontal,
            _ => false,
        });
        if !has_center {
            return false;
        }
        !child
            .rules
            .iter()
            .any(|rule| rule.affects_axis(horizontal))
    }

    /// Centred coordinate for one edge.
    fn center_value(&self, index: usize, edge: Edge) -> f32 {
        let inner = self.inner();
        let (width, height) = self.sizes[index];
        match edge {
            Edge::Left => (inner.left + inner.right - width) / 2.0,
            Edge::Right => (inner.left + inner.right + width) / 2.0,
            Edge::Top => (inner.top + inner.bottom - height) / 2.0,
            Edge::Bottom => (inner.top + inner.bottom + height) / 2.0,
        }
    }

    /// Assemble one child's rectangle from its four edges.
    fn rect(&mut self, index: usize, depth: usize) -> Rect {
        let (width, height) = self.sizes[index];
        let left = self.edge(index, Edge::Left, depth);
        let right = self.edge(index, Edge::Right, depth);
        let top = self.edge(index, Edge::Top, depth);
        let bottom = self.edge(index, Edge::Bottom, depth);

        let (left, right) = match (left, right) {
            (Some(left), Some(right)) => (left, right),
            (Some(left), None) => (left, left + width),
            (None, Some(right)) => (right - width, right),
            (None, None) => {
                let inner = self.inner();
                let left = inner.left
                    + self.group.children[index]
                        .margins
                        .edge(Edge::Left, self.direction);
                (left, left + width)
            }
        };
        let (top, bottom) = match (top, bottom) {
            (Some(top), Some(bottom)) => (top, bottom),
            (Some(top), None) => (top, top + height),
            (None, Some(bottom)) => (bottom - height, bottom),
            (None, None) => {
                let inner = self.inner();
                let top = inner.top
                    + self.group.children[index]
                        .margins
                        .edge(Edge::Top, self.direction);
                (top, top + height)
            }
        };

        Rect::new(left, top, right.max(left), bottom.max(top))
    }
}

/// Keep the best (lowest priority number) candidate.
fn offer(best: &mut Option<(u8, f32)>, priority: u8, value: f32) {
    if best.map_or(true, |(current, _)| priority < current) {
        *best = Some((priority, value));
    }
}

/// Clamp a size to a finite non-negative number.
fn size_of(value: f32) -> f32 {
    finite_or_zero(value).max(0.0)
}

/// Replace non-finite floats with zero.
fn finite_or_zero(value: f32) -> f32 {
    if value.is_finite() {
        value
    } else {
        0.0
    }
}

/// Format a float without trailing zeros.
fn trim_number(value: f32) -> String {
    if !value.is_finite() {
        return "0".to_string();
    }
    let mut text = format!("{:.3}", value);
    while text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    if text == "-0" {
        text = "0".to_string();
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
<RelativeLayout xmlns:android="http://schemas.android.com/apk/res/android"
    android:id="@+id/root"
    android:layout_width="match_parent"
    android:layout_height="match_parent"
    android:padding="8dp">
    <ImageView
        android:id="@+id/icon"
        android:layout_width="48dp"
        android:layout_height="48dp"
        android:layout_alignParentTop="true"
        android:layout_alignParentStart="true" />
    <TextView
        android:id="@+id/title"
        android:layout_width="wrap_content"
        android:layout_height="wrap_content"
        android:layout_toEndOf="@id/icon"
        android:layout_alignTop="@id/icon"
        android:layout_marginStart="12dp" />
</RelativeLayout>
"#;

    fn solve_sample(
        xml: &str,
        width: f32,
        height: f32,
        measurements: &[Measurement],
        direction: Direction,
    ) -> Solution {
        let layout = parse(xml);
        let group = layout.first_group().expect("a RelativeLayout");
        let options = SolveOptions {
            direction,
            ..SolveOptions::default()
        };
        solve(group, width, height, measurements, &options)
    }

    fn rect_of(solution: &Solution, id: &str) -> Rect {
        solution
            .rect(id)
            .unwrap_or_else(|| panic!("missing placement for {id}"))
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.01
    }

    fn assert_rect(rect: Rect, left: f32, top: f32, right: f32, bottom: f32) {
        assert!(
            close(rect.left, left)
                && close(rect.top, top)
                && close(rect.right, right)
                && close(rect.bottom, bottom),
            "expected ({left}, {top}, {right}, {bottom}), got {:?}",
            rect
        );
    }

    // -- parsing ---------------------------------------------------------

    #[test]
    fn parses_group_and_direct_children() {
        let layout = parse(SAMPLE);
        assert_eq!(layout.len(), 1);
        let group = layout.first_group().unwrap();
        assert_eq!(group.id.as_deref(), Some("root"));
        assert_eq!(group.children.len(), 2);
        assert_eq!(group.children[0].id.as_deref(), Some("icon"));
        assert_eq!(group.children[1].id.as_deref(), Some("title"));
        assert_eq!(group.padding.left, 8.0);
    }

    #[test]
    fn nested_relative_layout_is_child_and_group() {
        let xml = r#"
            <RelativeLayout android:id="@+id/outer">
                <RelativeLayout android:id="@+id/inner">
                    <View android:id="@+id/leaf" />
                </RelativeLayout>
            </RelativeLayout>
        "#;
        let layout = parse(xml);
        assert_eq!(layout.groups.len(), 2);
        assert_eq!(layout.groups[0].children.len(), 1);
        assert_eq!(layout.groups[0].children[0].id.as_deref(), Some("inner"));
        assert_eq!(layout.groups[1].children[0].id.as_deref(), Some("leaf"));
    }

    #[test]
    fn comments_and_declarations_are_skipped() {
        let xml = r#"
            <?xml version="1.0" encoding="utf-8"?>
            <!-- <RelativeLayout><View android:id="@+id/ghost" /></RelativeLayout> -->
            <RelativeLayout>
                <![CDATA[ <View android:id="@+id/cdata" /> ]]>
                <View android:id="@+id/real" />
            </RelativeLayout>
        "#;
        let layout = parse(xml);
        assert_eq!(layout.groups.len(), 1);
        assert_eq!(layout.groups[0].children.len(), 1);
        assert_eq!(layout.groups[0].children[0].id.as_deref(), Some("real"));
    }

    #[test]
    fn self_closing_relative_layout_does_not_capture_siblings() {
        let xml = r#"
            <LinearLayout>
                <RelativeLayout android:id="@+id/empty" />
                <TextView android:id="@+id/outside" />
            </LinearLayout>
        "#;
        let layout = parse(xml);
        assert_eq!(layout.groups.len(), 1);
        assert!(layout.groups[0].children.is_empty());
    }

    #[test]
    fn unclosed_tags_are_reported_not_fatal() {
        let xml = r#"<RelativeLayout><View android:id="@+id/a">"#;
        let layout = parse(xml);
        assert_eq!(layout.groups.len(), 1);
        assert_eq!(layout.groups[0].children.len(), 1);
        assert!(layout
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::UnclosedTag));
    }

    #[test]
    fn unexpected_close_tag_is_reported() {
        let layout = parse("</RelativeLayout><RelativeLayout></RelativeLayout>");
        assert_eq!(layout.groups.len(), 1);
        assert!(layout
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::UnexpectedCloseTag));
    }

    #[test]
    fn single_quotes_and_unquoted_values_are_accepted() {
        let xml = "<RelativeLayout><View android:id='@+id/a' android:layout_width=40dp /></RelativeLayout>";
        let layout = parse(xml);
        let child = &layout.groups[0].children[0];
        assert_eq!(child.id.as_deref(), Some("a"));
        assert_eq!(child.width, Length::Fixed(40.0));
    }

    #[test]
    fn length_grammar() {
        assert_eq!(Length::parse("match_parent"), Some(Length::MatchParent));
        assert_eq!(Length::parse("fill_parent"), Some(Length::MatchParent));
        assert_eq!(Length::parse("wrap_content"), Some(Length::WrapContent));
        assert_eq!(Length::parse("16dp"), Some(Length::Fixed(16.0)));
        assert_eq!(Length::parse("8.5dip"), Some(Length::Fixed(8.5)));
        assert_eq!(Length::parse("-4dp"), Some(Length::Fixed(-4.0)));
        assert_eq!(Length::parse("12"), Some(Length::Fixed(12.0)));
        assert_eq!(Length::parse("16sp"), None);
        assert_eq!(Length::parse("dp"), None);
        assert_eq!(Length::parse(""), None);
        assert_eq!(Length::parse("NaNdp"), None);
        assert_eq!(Length::Fixed(8.0).xml(), "8dp");
        assert_eq!(Length::WrapContent.xml(), "wrap_content");
    }

    #[test]
    fn invalid_dimension_is_reported() {
        let xml = r#"<RelativeLayout><View android:id="@+id/a" android:layout_width="wide" /></RelativeLayout>"#;
        let layout = parse(xml);
        assert!(layout
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::InvalidDimension));
        assert_eq!(layout.groups[0].children[0].width, Length::WrapContent);
    }

    #[test]
    fn margins_shorthand_and_sides() {
        let xml = r#"
            <RelativeLayout>
                <View android:id="@+id/a"
                    android:layout_margin="8dp"
                    android:layout_marginTop="2dp"
                    android:layout_marginStart="12dp" />
            </RelativeLayout>
        "#;
        let layout = parse(xml);
        let child = &layout.groups[0].children[0];
        assert_eq!(child.margins.left, 8.0);
        assert_eq!(child.margins.right, 8.0);
        assert_eq!(child.margins.top, 2.0);
        assert_eq!(child.margins.bottom, 8.0);
        assert_eq!(child.margins.start, Some(12.0));
    }

    #[test]
    fn start_end_margins_follow_direction() {
        let margins = Margins {
            left: 4.0,
            right: 6.0,
            start: Some(10.0),
            end: Some(20.0),
            ..Margins::default()
        };
        assert_eq!(
            margins.physical(Direction::Ltr),
            (10.0, 0.0, 20.0, 0.0)
        );
        assert_eq!(
            margins.physical(Direction::Rtl),
            (20.0, 0.0, 10.0, 0.0)
        );
    }

    #[test]
    fn invalid_margin_is_reported() {
        let xml = r#"<RelativeLayout><View android:layout_margin="wide" /></RelativeLayout>"#;
        let layout = parse(xml);
        assert!(layout
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::InvalidMargin));
    }

    #[test]
    fn rule_parsing_boolean_and_target() {
        assert_eq!(
            Rule::parse_rule("android:layout_alignParentTop", "true"),
            RuleParse::Rule(Rule::AlignParentTop)
        );
        assert_eq!(
            Rule::parse_rule("layout_centerInParent", "true"),
            RuleParse::Rule(Rule::CenterInParent)
        );
        assert_eq!(
            Rule::parse_rule("android:layout_toRightOf", "@+id/icon"),
            RuleParse::Rule(Rule::ToRightOf("icon".to_string()))
        );
        assert_eq!(
            Rule::parse_rule("android:layout_below", "@id/title"),
            RuleParse::Rule(Rule::Below("title".to_string()))
        );
        assert_eq!(
            Rule::parse_rule("android:layout_alignStart", "hint"),
            RuleParse::Rule(Rule::AlignStart("hint".to_string()))
        );
        assert_eq!(
            Rule::parse_rule("android:text", "hello"),
            RuleParse::NotARule
        );
    }

    #[test]
    fn rule_false_is_disabled_and_bad_values_are_invalid() {
        assert_eq!(
            Rule::parse_rule("android:layout_alignParentTop", "false"),
            RuleParse::Disabled
        );
        assert!(matches!(
            Rule::parse_rule("android:layout_alignParentTop", "yes"),
            RuleParse::Invalid(_)
        ));
        assert!(matches!(
            Rule::parse_rule("android:layout_toRightOf", "@null"),
            RuleParse::Invalid(_)
        ));
    }

    #[test]
    fn invalid_rule_value_is_reported_and_dropped() {
        let xml = r#"<RelativeLayout><View android:id="@+id/a" android:layout_toRightOf="@null" /></RelativeLayout>"#;
        let layout = parse(xml);
        assert!(layout
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::InvalidRule));
        assert!(layout.groups[0].children[0].rules.is_empty());
    }

    #[test]
    fn rule_serializes_back_to_attribute() {
        assert_eq!(
            Rule::Below("title".to_string()).to_attribute(),
            "android:layout_below=\"@id/title\""
        );
        assert_eq!(
            Rule::CenterInParent.to_attribute(),
            "android:layout_centerInParent=\"true\""
        );
        let rule = Rule::ToEndOf("icon".to_string());
        assert_eq!(
            Rule::parse_rule(&rule.attribute_name(), "@id/icon"),
            RuleParse::Rule(rule)
        );
    }

    #[test]
    fn child_set_and_remove_rule() {
        let mut child = Child::new("View");
        child.set_rule(Rule::ToRightOf("a".to_string()));
        child.set_rule(Rule::ToRightOf("b".to_string()));
        assert_eq!(child.rules.len(), 1);
        assert_eq!(
            child.rule(AnchorKind::ToRightOf),
            Some(&Rule::ToRightOf("b".to_string()))
        );
        child.set_rule(Rule::Below("b".to_string()));
        assert_eq!(child.rules.len(), 2);
        assert_eq!(
            child.remove_rule(AnchorKind::ToRightOf),
            Some(Rule::ToRightOf("b".to_string()))
        );
        assert_eq!(child.remove_rule(AnchorKind::ToRightOf), None);
    }

    // -- solving ---------------------------------------------------------

    #[test]
    fn align_parent_top_and_left() {
        let xml = r#"
            <RelativeLayout>
                <View android:id="@+id/a" android:layout_width="40dp" android:layout_height="30dp"
                    android:layout_alignParentTop="true" android:layout_alignParentLeft="true" />
            </RelativeLayout>
        "#;
        let solution = solve_sample(xml, 200.0, 100.0, &[], Direction::Ltr);
        assert_rect(rect_of(&solution, "a"), 0.0, 0.0, 40.0, 30.0);
    }

    #[test]
    fn below_with_margin() {
        let xml = r#"
            <RelativeLayout>
                <View android:id="@+id/a" android:layout_width="40dp" android:layout_height="20dp"
                    android:layout_alignParentTop="true" />
                <View android:id="@+id/b" android:layout_width="40dp" android:layout_height="10dp"
                    android:layout_below="@id/a" android:layout_marginTop="8dp" />
            </RelativeLayout>
        "#;
        let solution = solve_sample(xml, 200.0, 100.0, &[], Direction::Ltr);
        assert_rect(rect_of(&solution, "b"), 0.0, 28.0, 40.0, 38.0);
    }

    #[test]
    fn to_right_of_uses_target_edge_and_margin() {
        let xml = r#"
            <RelativeLayout>
                <View android:id="@+id/a" android:layout_width="40dp" android:layout_height="20dp"
                    android:layout_alignParentLeft="true" />
                <View android:id="@+id/b" android:layout_width="30dp" android:layout_height="20dp"
                    android:layout_toRightOf="@id/a" android:layout_marginLeft="12dp" />
            </RelativeLayout>
        "#;
        let solution = solve_sample(xml, 200.0, 100.0, &[], Direction::Ltr);
        assert_rect(rect_of(&solution, "b"), 52.0, 0.0, 82.0, 20.0);
    }

    #[test]
    fn both_horizontal_edges_span() {
        let xml = r#"
            <RelativeLayout>
                <View android:id="@+id/a" android:layout_width="20dp" android:layout_height="20dp"
                    android:layout_alignParentLeft="true" android:layout_alignParentRight="true" />
            </RelativeLayout>
        "#;
        let solution = solve_sample(xml, 200.0, 100.0, &[], Direction::Ltr);
        assert_rect(rect_of(&solution, "a"), 0.0, 0.0, 200.0, 20.0);
    }

    #[test]
    fn center_in_parent() {
        let xml = r#"
            <RelativeLayout>
                <View android:id="@+id/a" android:layout_width="50dp" android:layout_height="20dp"
                    android:layout_centerInParent="true" />
            </RelativeLayout>
        "#;
        let solution = solve_sample(xml, 200.0, 100.0, &[], Direction::Ltr);
        assert_rect(rect_of(&solution, "a"), 75.0, 40.0, 125.0, 60.0);
    }

    #[test]
    fn center_is_ignored_when_axis_has_another_rule() {
        let xml = r#"
            <RelativeLayout>
                <View android:id="@+id/a" android:layout_width="50dp" android:layout_height="20dp"
                    android:layout_alignParentLeft="true" android:layout_centerInParent="true" />
            </RelativeLayout>
        "#;
        let solution = solve_sample(xml, 200.0, 100.0, &[], Direction::Ltr);
        let rect = rect_of(&solution, "a");
        assert!(close(rect.left, 0.0));
        assert!(close(rect.top, 40.0));
    }

    #[test]
    fn match_parent_uses_container() {
        let xml = r#"
            <RelativeLayout android:padding="10dp">
                <View android:id="@+id/a" android:layout_width="match_parent" android:layout_height="match_parent" />
            </RelativeLayout>
        "#;
        let solution = solve_sample(xml, 200.0, 100.0, &[], Direction::Ltr);
        assert_rect(rect_of(&solution, "a"), 10.0, 10.0, 190.0, 90.0);
    }

    #[test]
    fn wrap_content_uses_measurement() {
        let xml = r#"
            <RelativeLayout>
                <TextView android:id="@+id/t" android:layout_width="wrap_content"
                    android:layout_height="wrap_content" android:layout_alignParentTop="true" />
            </RelativeLayout>
        "#;
        let measurements = [Measurement::new("t", 90.0, 24.0)];
        let solution = solve_sample(xml, 200.0, 100.0, &measurements, Direction::Ltr);
        assert_rect(rect_of(&solution, "t"), 0.0, 0.0, 90.0, 24.0);
    }

    #[test]
    fn unknown_anchor_is_reported() {
        let xml = r#"
            <RelativeLayout>
                <View android:id="@+id/a" android:layout_width="10dp" android:layout_height="10dp"
                    android:layout_toRightOf="@id/ghost" />
            </RelativeLayout>
        "#;
        let solution = solve_sample(xml, 200.0, 100.0, &[], Direction::Ltr);
        assert!(solution
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::UnknownAnchor));
        assert_rect(rect_of(&solution, "a"), 0.0, 0.0, 10.0, 10.0);
    }

    #[test]
    fn align_with_parent_if_missing_uses_parent() {
        let xml = r#"
            <RelativeLayout android:padding="5dp">
                <View android:id="@+id/a" android:layout_width="10dp" android:layout_height="10dp"
                    android:layout_alignWithParentIfMissing="true"
                    android:layout_alignLeft="@id/ghost" />
            </RelativeLayout>
        "#;
        let solution = solve_sample(xml, 200.0, 100.0, &[], Direction::Ltr);
        assert!(solution.issues.is_empty());
        assert_rect(rect_of(&solution, "a"), 5.0, 5.0, 15.0, 15.0);
    }

    #[test]
    fn cycle_is_reported_and_terminates() {
        let xml = r#"
            <RelativeLayout>
                <View android:id="@+id/a" android:layout_width="10dp" android:layout_height="10dp"
                    android:layout_toRightOf="@id/b" />
                <View android:id="@+id/b" android:layout_width="10dp" android:layout_height="10dp"
                    android:layout_toRightOf="@id/a" />
            </RelativeLayout>
        "#;
        let solution = solve_sample(xml, 200.0, 100.0, &[], Direction::Ltr);
        assert!(solution
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::AnchorCycle));
        assert_eq!(solution.placements.len(), 2);
    }

    #[test]
    fn gone_anchor_follows_its_own_rule() {
        let xml = r#"
            <RelativeLayout>
                <View android:id="@+id/anchor" android:layout_width="40dp" android:layout_height="20dp"
                    android:layout_alignParentRight="true" />
                <View android:id="@+id/gone" android:layout_width="30dp" android:layout_height="20dp"
                    android:visibility="gone" android:layout_toLeftOf="@id/anchor" />
                <View android:id="@+id/child" android:layout_width="10dp" android:layout_height="20dp"
                    android:layout_toLeftOf="@id/gone" />
            </RelativeLayout>
        "#;
        let solution = solve_sample(xml, 200.0, 100.0, &[], Direction::Ltr);
        // gone follows to anchor, so child sits left of anchor.left = 160.
        assert_rect(rect_of(&solution, "child"), 150.0, 0.0, 160.0, 20.0);
    }

    #[test]
    fn baseline_alignment_uses_measurements() {
        let xml = r#"
            <RelativeLayout>
                <TextView android:id="@+id/a" android:layout_width="40dp" android:layout_height="40dp"
                    android:layout_alignParentTop="true" />
                <TextView android:id="@+id/b" android:layout_width="10dp" android:layout_height="20dp"
                    android:layout_alignBaseline="@id/a" />
            </RelativeLayout>
        "#;
        let measurements = [
            Measurement::new("a", 40.0, 40.0).with_baseline(30.0),
            Measurement::new("b", 10.0, 20.0).with_baseline(15.0),
        ];
        let solution = solve_sample(xml, 200.0, 100.0, &measurements, Direction::Ltr);
        assert_rect(rect_of(&solution, "b"), 0.0, 15.0, 10.0, 35.0);
    }

    #[test]
    fn rtl_mirrors_start_and_end() {
        let xml = r#"
            <RelativeLayout>
                <View android:id="@+id/a" android:layout_width="40dp" android:layout_height="20dp"
                    android:layout_alignParentStart="true" />
                <View android:id="@+id/b" android:layout_width="30dp" android:layout_height="20dp"
                    android:layout_toEndOf="@id/a" android:layout_marginStart="10dp" />
            </RelativeLayout>
        "#;
        let ltr = solve_sample(xml, 200.0, 100.0, &[], Direction::Ltr);
        assert_rect(rect_of(&ltr, "a"), 0.0, 0.0, 40.0, 20.0);
        assert_rect(rect_of(&ltr, "b"), 50.0, 0.0, 80.0, 20.0);

        let rtl = solve_sample(xml, 200.0, 100.0, &[], Direction::Rtl);
        assert_rect(rect_of(&rtl, "a"), 160.0, 0.0, 200.0, 20.0);
        assert_rect(rect_of(&rtl, "b"), 120.0, 0.0, 150.0, 20.0);
    }

    #[test]
    fn padding_is_respected() {
        let xml = r#"
            <RelativeLayout android:paddingLeft="10dp" android:paddingTop="4dp"
                android:paddingRight="20dp" android:paddingBottom="6dp">
                <View android:id="@+id/a" android:layout_width="match_parent"
                    android:layout_height="match_parent" />
            </RelativeLayout>
        "#;
        let solution = solve_sample(xml, 200.0, 100.0, &[], Direction::Ltr);
        assert_rect(rect_of(&solution, "a"), 10.0, 4.0, 180.0, 94.0);
    }

    #[test]
    fn duplicate_ids_reported_first_wins() {
        let xml = r#"
            <RelativeLayout>
                <View android:id="@+id/a" android:layout_width="10dp" android:layout_height="10dp" />
                <View android:id="@+id/a" android:layout_width="20dp" android:layout_height="20dp" />
            </RelativeLayout>
        "#;
        let solution = solve_sample(xml, 200.0, 100.0, &[], Direction::Ltr);
        assert!(solution
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::DuplicateId));
        assert_rect(rect_of(&solution, "a"), 0.0, 0.0, 10.0, 10.0);
    }

    #[test]
    fn long_dependency_chain_resolves() {
        let mut xml = String::from("<RelativeLayout>");
        xml.push_str(
            r#"<View android:id="@+id/v0" android:layout_width="10dp" android:layout_height="10dp" android:layout_alignParentLeft="true" />"#,
        );
        for index in 1..40 {
            xml.push_str(&format!(
                r#"<View android:id="@+id/v{index}" android:layout_width="10dp" android:layout_height="10dp" android:layout_toRightOf="@id/v{}" />"#,
                index - 1
            ));
        }
        xml.push_str("</RelativeLayout>");
        let solution = solve_sample(&xml, 1000.0, 100.0, &[], Direction::Ltr);
        assert!(solution.issues.is_empty(), "{:?}", solution.issues);
        assert_rect(rect_of(&solution, "v39"), 390.0, 0.0, 400.0, 10.0);
    }

    #[test]
    fn malformed_input_never_panics() {
        let inputs = [
            "",
            "<",
            "<<<>>>",
            "<RelativeLayout",
            "<RelativeLayout><View",
            "<!--",
            "<!-- -->",
            "<RelativeLayout><View android:id='x",
            "<RelativeLayout></View>",
            "<RelativeLayout><View a=\"b/>",
            "<RelativeLayout>\u{0}\u{1}</RelativeLayout>",
            "<RelativeLayout><View android:layout_width=\"\u{221e}dp\" /></RelativeLayout>",
            "<RelativeLayout><View android:layout_below=\"@id/missing\" /></RelativeLayout>",
            "<RelativeLayout><View android:layout_width=\"NaN\" /></RelativeLayout>",
        ];
        for input in inputs {
            let layout = parse(input);
            for group in &layout.groups {
                let _ = solve(
                    group,
                    f32::NAN,
                    f32::INFINITY,
                    &[Measurement::new("x", f32::NAN, -5.0)],
                    &SolveOptions::default(),
                );
            }
        }
    }

    #[test]
    fn xml_roundtrip_preserves_children_and_rules() {
        let layout = parse(SAMPLE);
        let group = layout.first_group().unwrap();
        let emitted = group.to_xml();
        let reparsed = parse(&emitted);
        let roundtrip = reparsed.first_group().unwrap();
        assert_eq!(roundtrip.children.len(), group.children.len());
        for (before, after) in group.children.iter().zip(&roundtrip.children) {
            assert_eq!(before.id, after.id);
            assert_eq!(before.width, after.width);
            assert_eq!(before.rules, after.rules);
        }
    }

    #[test]
    fn placement_lookup_by_id() {
        let xml = r#"
            <RelativeLayout>
                <View android:id="@+id/a" android:layout_width="10dp" android:layout_height="10dp" />
            </RelativeLayout>
        "#;
        let solution = solve_sample(xml, 100.0, 100.0, &[], Direction::Ltr);
        assert!(solution.placement("a").is_some());
        assert!(solution.placement("missing").is_none());
        assert_eq!(solution.placements[0].index, 0);
    }

    #[test]
    fn rect_helpers() {
        let rect = Rect::new(10.0, 20.0, 30.0, 50.0);
        assert_eq!(rect.width(), 20.0);
        assert_eq!(rect.height(), 30.0);
        assert_eq!(rect.center_x(), 20.0);
        assert_eq!(rect.center_y(), 35.0);
        assert!(rect.contains(20.0, 30.0));
        assert!(!rect.contains(0.0, 0.0));
        assert!(rect.overlaps(&Rect::new(25.0, 40.0, 60.0, 60.0)));
        assert!(!rect.overlaps(&Rect::new(0.0, 0.0, 5.0, 5.0)));
        assert_eq!(rect.offset(5.0, -5.0), Rect::new(15.0, 15.0, 35.0, 45.0));
    }

    #[test]
    fn entity_decoding() {
        assert_eq!(decode_entities("a &amp; b &lt;c&gt; &#65;"), "a & b <c> A");
        assert_eq!(decode_entities("&unknown; &"), "&unknown; &");
    }
}
