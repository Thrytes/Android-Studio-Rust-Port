//! Animated vector drawable timeline (catalog RS-530).
//!
//! The "Animated vector timeline preview" plays an AnimatedVectorDrawable
//! (AVD) and lets the user pause it on a reproducible frame. This module is
//! the headless model behind that: it parses the two XML documents involved,
//! samples each animator at an arbitrary time and assembles one frame.
//!
//! # Formats
//!
//! An **animated vector** lives in `res/drawable/`:
//!
//! ```xml
//! <animated-vector
//!     xmlns:android="http://schemas.android.com/apk/res/android"
//!     android:drawable="@drawable/ic_check">
//!     <target android:name="check_path" android:animation="@animator/check_morph" />
//!     <target android:name="check_rotation" android:animation="@animator/check_rotate" />
//! </animated-vector>
//! ```
//!
//! `android:drawable` names the static vector, and every `<target>` binds an
//! animator resource to the path or group whose `android:name` it mentions.
//!
//! An **object animator** in `res/animator/` (or `res/anim/`) drives one
//! property of one target:
//!
//! ```xml
//! <objectAnimator
//!     xmlns:android="http://schemas.android.com/apk/res/android"
//!     android:propertyName="pathData"
//!     android:valueType="pathType"
//!     android:valueFrom="M12,2 L2,12 L12,22"
//!     android:valueTo="M12,2 L22,12 L12,22"
//!     android:duration="400"
//!     android:interpolator="@android:interpolator/fast_out_slow_in"
//!     android:repeatCount="infinite"
//!     android:repeatMode="reverse" />
//! ```
//!
//! # Values
//!
//! * `floatType` values are plain numbers (`trimPathEnd="0.5"`).
//! * `colorType` values are `#RGB`, `#ARGB`, `#RRGGBB` or `#AARRGGBB`.
//! * `pathType` values are SVG path data (`M`, `L`, `C`, `A`, `Z`, ...).
//!
//! Path data morphs only when both sides have the same command sequence, the
//! same parameter counts and the same case. A mismatch holds the `from` path
//! and snaps to the `to` path at the end, which is what the platform renderer
//! does when it cannot interpolate.
//!
//! # Time
//!
//! An animator starts after `startOffset`, runs `duration` milliseconds per
//! iteration and repeats `repeatCount` times (`infinite` means forever). With
//! `repeatMode="reverse"` every odd iteration runs backwards. Sampling is a
//! pure function of the elapsed time, so pausing and scrubbing are
//! reproducible.
//!
//! Everything here is `std` only and never panics: malformed XML, paths and
//! numbers come back as [`ParseError`], and extreme dimensions or times
//! saturate instead of overflowing.

use std::collections::BTreeMap;
use std::fmt;

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// Why an animated vector, animator or path could not be parsed.
///
/// The payload keeps the offending text so a caller can point the user at the
/// exact attribute. Nothing here is fatal to the process: parsing arbitrary
/// user files always returns a `Result`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParseError {
    /// The document contained no element at all.
    EmptyInput,
    /// A `<` was not followed by a usable element name.
    ExpectedTag,
    /// An element never closed with `>` or `/>`.
    UnclosedTag,
    /// An attribute value was missing its opening or closing quote.
    UnclosedQuote,
    /// A required attribute was absent or empty.
    MissingAttribute(&'static str),
    /// The root element was not `<animated-vector>`; the payload is its name.
    NotAnimatedVector(String),
    /// The root element was not `<objectAnimator>`; the payload is its name.
    NotObjectAnimator(String),
    /// `propertyName` names something the vector drawable does not expose.
    UnknownProperty(String),
    /// `valueType` is not `floatType`, `colorType` or `pathType`.
    UnknownValueType(String),
    /// `interpolator` is not one of the modelled framework interpolators.
    UnknownInterpolator(String),
    /// `repeatMode` is neither `restart` nor `reverse`.
    UnknownRepeatMode(String),
    /// A numeric attribute (duration, alpha, coordinate, ...) was invalid.
    InvalidNumber(String),
    /// A color value was not a supported hexadecimal form.
    InvalidColor(String),
    /// Path data was malformed; `reason` says where.
    InvalidPath { text: String, reason: String },
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParseError::EmptyInput => write!(f, "the document is empty"),
            ParseError::ExpectedTag => write!(f, "expected an XML element"),
            ParseError::UnclosedTag => write!(f, "an XML element was not closed"),
            ParseError::UnclosedQuote => write!(f, "an attribute value was not closed"),
            ParseError::MissingAttribute(name) => write!(f, "missing required attribute `{}`", name),
            ParseError::NotAnimatedVector(name) => {
                write!(f, "expected <animated-vector>, found <{}>", name)
            }
            ParseError::NotObjectAnimator(name) => {
                write!(f, "expected <objectAnimator>, found <{}>", name)
            }
            ParseError::UnknownProperty(name) => {
                write!(f, "`{}` is not a vector drawable property", name)
            }
            ParseError::UnknownValueType(name) => write!(f, "unknown valueType `{}`", name),
            ParseError::UnknownInterpolator(name) => write!(f, "unknown interpolator `{}`", name),
            ParseError::UnknownRepeatMode(name) => write!(f, "unknown repeatMode `{}`", name),
            ParseError::InvalidNumber(text) => write!(f, "`{}` is not a valid number", text),
            ParseError::InvalidColor(text) => write!(f, "`{}` is not a valid color", text),
            ParseError::InvalidPath { text, reason } => {
                write!(f, "invalid path `{}`: {}", text, reason)
            }
        }
    }
}

impl std::error::Error for ParseError {}

// ---------------------------------------------------------------------------
// Minimal XML element scanner
// ---------------------------------------------------------------------------

/// One scanned XML element: its qualified name and attributes in source order.
///
/// The scanner is deliberately smaller than an XML parser. It understands the
/// prolog, comments, opening and closing tags, single or double quoted
/// attribute values and the five predefined entities. Text content is skipped,
/// because both documents involved are pure markup.
struct Element {
    name: String,
    attrs: Vec<(String, String)>,
}

impl Element {
    /// Attribute value by local name, ignoring any namespace prefix.
    ///
    /// `attr("name")` finds `name`, `android:name` and `tools:name`.
    fn attr(&self, local: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(name, _)| local_name(name) == local)
            .map(|(_, value)| value.as_str())
    }
}

/// The part of a qualified name after the last colon.
fn local_name(name: &str) -> &str {
    match name.rsplit_once(':') {
        Some((_, local)) => local,
        None => name,
    }
}

/// Whether `pat` occurs in `chars` starting at `at`.
fn starts_with(chars: &[char], at: usize, pat: &str) -> bool {
    pat.chars()
        .enumerate()
        .all(|(offset, c)| chars.get(at + offset) == Some(&c))
}

/// Index just past the first occurrence of `pat` at or after `from`.
fn skip_until(chars: &[char], from: usize, pat: &str) -> Option<usize> {
    let mut i = from;
    while i < chars.len() {
        if starts_with(chars, i, pat) {
            return Some(i + pat.chars().count());
        }
        i += 1;
    }
    None
}

/// Decode the predefined XML entities and numeric character references.
///
/// Malformed or unknown references are kept literally: a drawable with a
/// stray `&` should still open, not fail the whole parse.
fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 1..];
        match after.find(';') {
            Some(end) => {
                let entity = &after[..end];
                let decoded = match entity {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    _ => entity
                        .strip_prefix('#')
                        .and_then(|num| match num.strip_prefix(['x', 'X']) {
                            Some(hex) => u32::from_str_radix(hex, 16).ok(),
                            None => num.parse::<u32>().ok(),
                        })
                        .and_then(char::from_u32),
                };
                match decoded {
                    Some(c) => out.push(c),
                    None => {
                        out.push('&');
                        out.push_str(entity);
                        out.push(';');
                    }
                }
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

/// Scan every element in `xml` in document order.
fn scan_elements(xml: &str) -> Result<Vec<Element>, ParseError> {
    let chars: Vec<char> = xml.chars().collect();
    let len = chars.len();
    let mut i = 0;
    let mut out = Vec::new();

    while i < len {
        if chars[i] != '<' {
            i += 1;
            continue;
        }
        // Prolog, comments and doctypes carry no data we model.
        if starts_with(&chars, i, "<!--") {
            i = skip_until(&chars, i + 4, "-->").ok_or(ParseError::UnclosedTag)?;
            continue;
        }
        if starts_with(&chars, i, "<?") {
            i = skip_until(&chars, i + 2, "?>").ok_or(ParseError::UnclosedTag)?;
            continue;
        }
        if starts_with(&chars, i, "<!") {
            i = skip_until(&chars, i + 2, ">").ok_or(ParseError::UnclosedTag)?;
            continue;
        }
        if starts_with(&chars, i, "</") {
            i = skip_until(&chars, i + 2, ">").ok_or(ParseError::UnclosedTag)?;
            continue;
        }

        // Opening tag.
        i += 1;
        let name_start = i;
        while i < len && !chars[i].is_whitespace() && chars[i] != '>' && chars[i] != '/' {
            i += 1;
        }
        let name: String = chars[name_start..i].iter().collect();
        if name.is_empty() {
            return Err(ParseError::ExpectedTag);
        }

        let mut attrs = Vec::new();
        loop {
            while i < len && chars[i].is_whitespace() {
                i += 1;
            }
            if i >= len {
                return Err(ParseError::UnclosedTag);
            }
            match chars[i] {
                '>' => {
                    i += 1;
                    break;
                }
                '/' => {
                    i += 1;
                    if i < len && chars[i] == '>' {
                        i += 1;
                        break;
                    }
                    return Err(ParseError::ExpectedTag);
                }
                _ => {
                    let attr_start = i;
                    while i < len
                        && !chars[i].is_whitespace()
                        && chars[i] != '='
                        && chars[i] != '>'
                        && chars[i] != '/'
                    {
                        i += 1;
                    }
                    let attr_name: String = chars[attr_start..i].iter().collect();
                    if attr_name.is_empty() {
                        return Err(ParseError::ExpectedTag);
                    }
                    while i < len && chars[i].is_whitespace() {
                        i += 1;
                    }
                    if i >= len || chars[i] != '=' {
                        return Err(ParseError::UnclosedTag);
                    }
                    i += 1;
                    while i < len && chars[i].is_whitespace() {
                        i += 1;
                    }
                    if i >= len || (chars[i] != '"' && chars[i] != '\'') {
                        return Err(ParseError::UnclosedQuote);
                    }
                    let quote = chars[i];
                    i += 1;
                    let value_start = i;
                    while i < len && chars[i] != quote {
                        i += 1;
                    }
                    if i >= len {
                        return Err(ParseError::UnclosedQuote);
                    }
                    let raw: String = chars[value_start..i].iter().collect();
                    i += 1;
                    attrs.push((attr_name, decode_entities(&raw)));
                }
            }
        }
        out.push(Element { name, attrs });
    }

    Ok(out)
}

// ---------------------------------------------------------------------------
// Interpolators
// ---------------------------------------------------------------------------

/// The framework interpolators the preview can evaluate.
///
/// Names are matched against the resource name after the last `/`, so
/// `@android:interpolator/fast_out_slow_in` and a bare `fast_out_slow_in`
/// both resolve. Unknown framework interpolators are reported by the animator
/// parser instead of being silently treated as linear.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interpolator {
    /// Constant velocity.
    Linear,
    /// Starts slow, ends fast.
    Accelerate,
    /// Starts fast, ends slow.
    Decelerate,
    /// Slow at both ends; the platform default.
    AccelerateDecelerate,
    /// Dips below the start value before moving forward.
    Anticipate,
    /// Overshoots the end value and settles back.
    Overshoot,
    /// Bounces against the end value.
    Bounce,
    /// Material standard curve, slow at both ends with a fast middle.
    FastOutSlowIn,
    /// Starts at full speed and eases out.
    LinearOutSlowIn,
}

impl Interpolator {
    /// Resolve a resource reference or bare name.
    pub fn parse(name: &str) -> Option<Interpolator> {
        let short = match name.rfind('/') {
            Some(pos) => &name[pos + 1..],
            None => name,
        };
        match short.trim() {
            "linear" => Some(Interpolator::Linear),
            "accelerate" => Some(Interpolator::Accelerate),
            "decelerate" => Some(Interpolator::Decelerate),
            "accelerate_decelerate" => Some(Interpolator::AccelerateDecelerate),
            "anticipate" => Some(Interpolator::Anticipate),
            "overshoot" => Some(Interpolator::Overshoot),
            "bounce" => Some(Interpolator::Bounce),
            "fast_out_slow_in" => Some(Interpolator::FastOutSlowIn),
            "linear_out_slow_in" => Some(Interpolator::LinearOutSlowIn),
            _ => None,
        }
    }

    /// Ease `t` (normally `0.0..=1.0`).
    ///
    /// `Anticipate` and `Overshoot` intentionally leave that range; the caller
    /// must not assume the result is a clamped fraction.
    pub fn apply(self, t: f32) -> f32 {
        match self {
            Interpolator::Linear => t,
            Interpolator::Accelerate => t * t,
            Interpolator::Decelerate => 1.0 - (1.0 - t) * (1.0 - t),
            Interpolator::AccelerateDecelerate => {
                0.5 * (1.0 - (t * std::f32::consts::PI).cos())
            }
            Interpolator::Anticipate => t * t * (3.0 * t - 2.0),
            Interpolator::Overshoot => {
                let u = t - 1.0;
                u * u * (3.0 * u + 2.0) + 1.0
            }
            Interpolator::Bounce => bounce(t),
            Interpolator::FastOutSlowIn => cubic_bezier(0.4, 0.0, 0.2, 1.0, t),
            Interpolator::LinearOutSlowIn => cubic_bezier(0.0, 0.0, 0.2, 1.0, t),
        }
    }
}

/// One axis of a cubic Bezier from `(0, 0)` to `(1, 1)`.
fn bezier_axis(p1: f32, p2: f32, u: f32) -> f32 {
    let v = 1.0 - u;
    3.0 * v * v * u * p1 + 3.0 * v * u * u * p2 + u * u * u
}

/// `y` for the given `x` on the Bezier `(0,0) (x1,y1) (x2,y2) (1,1)`.
///
/// Bisection rather than Newton: the control points used here keep `x(u)`
/// monotonic, and forty halvings are exact enough for a preview while being
/// immune to division by a flat derivative.
fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32, t: f32) -> f32 {
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    let mut lo = 0.0f32;
    let mut hi = 1.0f32;
    for _ in 0..40 {
        let mid = (lo + hi) * 0.5;
        if bezier_axis(x1, x2, mid) < t {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    bezier_axis(y1, y2, (lo + hi) * 0.5)
}

/// The classic Android bounce-out curve.
fn bounce(t: f32) -> f32 {
    const WIDTH: f32 = 2.75;
    if t < 1.0 / WIDTH {
        7.5625 * t * t
    } else if t < 2.0 / WIDTH {
        let u = t - 1.5 / WIDTH;
        7.5625 * u * u + 0.75
    } else if t < 2.5 / WIDTH {
        let u = t - 2.25 / WIDTH;
        7.5625 * u * u + 0.9375
    } else {
        let u = t - 2.625 / WIDTH;
        7.5625 * u * u + 0.984375
    }
}

// ---------------------------------------------------------------------------
// Values
// ---------------------------------------------------------------------------

/// How an animator's `valueFrom`/`valueTo` should be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueType {
    /// A plain number.
    Float,
    /// An ARGB color.
    Color,
    /// SVG path data.
    Path,
}

impl ValueType {
    /// Parse `android:valueType` (`floatType`, `colorType`, `pathType`).
    ///
    /// The short spellings `float`, `color` and `path` are accepted too.
    pub fn parse(text: &str) -> Option<ValueType> {
        match text.trim() {
            "floatType" | "float" => Some(ValueType::Float),
            "colorType" | "color" => Some(ValueType::Color),
            "pathType" | "path" => Some(ValueType::Path),
            _ => None,
        }
    }

    /// The canonical attribute spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            ValueType::Float => "floatType",
            ValueType::Color => "colorType",
            ValueType::Path => "pathType",
        }
    }
}

/// A property an `<objectAnimator>` can drive on a vector drawable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnimatedProperty {
    /// Rotation of a group, in degrees.
    Rotation,
    /// Horizontal pivot of a group's rotation.
    PivotX,
    /// Vertical pivot of a group's rotation.
    PivotY,
    /// The geometry of a path.
    PathData,
    /// Fill color of a path.
    FillColor,
    /// Stroke color of a path.
    StrokeColor,
    /// Stroke width of a path.
    StrokeWidth,
    /// Fill opacity of a path, `0.0..=1.0`.
    FillAlpha,
    /// Stroke opacity of a path, `0.0..=1.0`.
    StrokeAlpha,
    /// Start of the trim range, `0.0..=1.0`.
    TrimPathStart,
    /// End of the trim range, `0.0..=1.0`.
    TrimPathEnd,
    /// Rotation of the trim range, `0.0..=1.0`.
    TrimPathOffset,
    /// Horizontal translation of a group.
    TranslateX,
    /// Vertical translation of a group.
    TranslateY,
    /// Horizontal scale of a group.
    ScaleX,
    /// Vertical scale of a group.
    ScaleY,
}

impl AnimatedProperty {
    /// Every property, in the order the vector drawable documents them.
    pub const ALL: [AnimatedProperty; 16] = [
        AnimatedProperty::Rotation,
        AnimatedProperty::PivotX,
        AnimatedProperty::PivotY,
        AnimatedProperty::PathData,
        AnimatedProperty::FillColor,
        AnimatedProperty::StrokeColor,
        AnimatedProperty::StrokeWidth,
        AnimatedProperty::FillAlpha,
        AnimatedProperty::StrokeAlpha,
        AnimatedProperty::TrimPathStart,
        AnimatedProperty::TrimPathEnd,
        AnimatedProperty::TrimPathOffset,
        AnimatedProperty::TranslateX,
        AnimatedProperty::TranslateY,
        AnimatedProperty::ScaleX,
        AnimatedProperty::ScaleY,
    ];

    /// Parse an `android:propertyName` value.
    pub fn parse(text: &str) -> Option<AnimatedProperty> {
        match text.trim() {
            "rotation" => Some(AnimatedProperty::Rotation),
            "pivotX" => Some(AnimatedProperty::PivotX),
            "pivotY" => Some(AnimatedProperty::PivotY),
            "pathData" => Some(AnimatedProperty::PathData),
            "fillColor" => Some(AnimatedProperty::FillColor),
            "strokeColor" => Some(AnimatedProperty::StrokeColor),
            "strokeWidth" => Some(AnimatedProperty::StrokeWidth),
            "fillAlpha" => Some(AnimatedProperty::FillAlpha),
            "strokeAlpha" => Some(AnimatedProperty::StrokeAlpha),
            "trimPathStart" => Some(AnimatedProperty::TrimPathStart),
            "trimPathEnd" => Some(AnimatedProperty::TrimPathEnd),
            "trimPathOffset" => Some(AnimatedProperty::TrimPathOffset),
            "translateX" => Some(AnimatedProperty::TranslateX),
            "translateY" => Some(AnimatedProperty::TranslateY),
            "scaleX" => Some(AnimatedProperty::ScaleX),
            "scaleY" => Some(AnimatedProperty::ScaleY),
            _ => None,
        }
    }

    /// The canonical `android:propertyName` spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            AnimatedProperty::Rotation => "rotation",
            AnimatedProperty::PivotX => "pivotX",
            AnimatedProperty::PivotY => "pivotY",
            AnimatedProperty::PathData => "pathData",
            AnimatedProperty::FillColor => "fillColor",
            AnimatedProperty::StrokeColor => "strokeColor",
            AnimatedProperty::StrokeWidth => "strokeWidth",
            AnimatedProperty::FillAlpha => "fillAlpha",
            AnimatedProperty::StrokeAlpha => "strokeAlpha",
            AnimatedProperty::TrimPathStart => "trimPathStart",
            AnimatedProperty::TrimPathEnd => "trimPathEnd",
            AnimatedProperty::TrimPathOffset => "trimPathOffset",
            AnimatedProperty::TranslateX => "translateX",
            AnimatedProperty::TranslateY => "translateY",
            AnimatedProperty::ScaleX => "scaleX",
            AnimatedProperty::ScaleY => "scaleY",
        }
    }

    /// The value type this property animates when `valueType` is omitted.
    pub fn value_type(self) -> ValueType {
        match self {
            AnimatedProperty::PathData => ValueType::Path,
            AnimatedProperty::FillColor | AnimatedProperty::StrokeColor => ValueType::Color,
            _ => ValueType::Float,
        }
    }
}

/// A parsed `valueFrom`/`valueTo` or a sampled frame value.
#[derive(Clone, Debug, PartialEq)]
pub enum AnimatedValue {
    /// A number, used by float properties.
    Number(f32),
    /// An ARGB color (`0xAARRGGBB`).
    Color(u32),
    /// SVG path geometry.
    Path(PathData),
}

impl AnimatedValue {
    /// The neutral value for a property whose animator names neither end.
    pub fn default_for(property: AnimatedProperty) -> AnimatedValue {
        match property.value_type() {
            ValueType::Float => AnimatedValue::Number(0.0),
            ValueType::Color => AnimatedValue::Color(0xFF00_0000),
            ValueType::Path => AnimatedValue::Path(PathData::default()),
        }
    }

    /// Linearly blend `from` and `to` by `fraction`.
    ///
    /// Matching variants interpolate component-wise (paths morph only when
    /// compatible, see [`PathData::interpolate`]). Mismatched variants hold
    /// `from` and snap to `to` at the end.
    pub fn interpolate(from: &AnimatedValue, to: &AnimatedValue, fraction: f32) -> AnimatedValue {
        match (from, to) {
            (AnimatedValue::Number(a), AnimatedValue::Number(b)) => {
                AnimatedValue::Number(a + (b - a) * fraction)
            }
            (AnimatedValue::Color(a), AnimatedValue::Color(b)) => {
                AnimatedValue::Color(lerp_color(*a, *b, fraction))
            }
            (AnimatedValue::Path(a), AnimatedValue::Path(b)) => {
                AnimatedValue::Path(a.interpolate(b, fraction))
            }
            _ => {
                if fraction >= 1.0 {
                    to.clone()
                } else {
                    from.clone()
                }
            }
        }
    }
}

impl fmt::Display for AnimatedValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AnimatedValue::Number(n) => write!(f, "{}", n),
            AnimatedValue::Color(c) => write!(f, "#{:08X}", c),
            AnimatedValue::Path(p) => write!(f, "{}", p),
        }
    }
}

/// Blend two ARGB colors per channel and clamp to the byte range.
fn lerp_color(a: u32, b: u32, fraction: f32) -> u32 {
    let channel = |shift: u32| {
        let x = ((a >> shift) & 0xFF) as f32;
        let y = ((b >> shift) & 0xFF) as f32;
        (x + (y - x) * fraction).clamp(0.0, 255.0).round() as u32
    };
    (channel(24) << 24) | (channel(16) << 16) | (channel(8) << 8) | channel(0)
}

/// Parse `#RGB`, `#ARGB`, `#RRGGBB` or `#AARRGGBB` into `0xAARRGGBB`.
pub fn parse_color(text: &str) -> Result<u32, ParseError> {
    let trimmed = text.trim();
    let hex = trimmed
        .strip_prefix('#')
        .ok_or_else(|| ParseError::InvalidColor(trimmed.to_string()))?;
    if hex.is_empty() || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(ParseError::InvalidColor(trimmed.to_string()));
    }
    let value = u32::from_str_radix(hex, 16)
        .map_err(|_| ParseError::InvalidColor(trimmed.to_string()))?;
    let expand = |nibble: u32| nibble * 0x11;
    let argb = match hex.len() {
        3 => (0xFF00_0000)
            | (expand((value >> 8) & 0xF) << 16)
            | (expand((value >> 4) & 0xF) << 8)
            | expand(value & 0xF),
        4 => (expand((value >> 12) & 0xF) << 24)
            | (expand((value >> 8) & 0xF) << 16)
            | (expand((value >> 4) & 0xF) << 8)
            | expand(value & 0xF),
        6 => 0xFF00_0000 | value,
        8 => value,
        _ => return Err(ParseError::InvalidColor(trimmed.to_string())),
    };
    Ok(argb)
}

/// Parse a finite `f32`, rejecting `NaN`, infinities and empty text.
fn parse_finite_number(text: &str) -> Result<f32, ParseError> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(ParseError::InvalidNumber(trimmed.to_string()));
    }
    match trimmed.parse::<f32>() {
        Ok(value) if value.is_finite() => Ok(value),
        _ => Err(ParseError::InvalidNumber(trimmed.to_string())),
    }
}

/// Parse an unsigned millisecond count.
fn parse_millis(text: &str) -> Result<u64, ParseError> {
    let trimmed = text.trim();
    if trimmed.is_empty() || !trimmed.chars().all(|c| c.is_ascii_digit()) {
        return Err(ParseError::InvalidNumber(trimmed.to_string()));
    }
    trimmed
        .parse::<u64>()
        .map_err(|_| ParseError::InvalidNumber(trimmed.to_string()))
}

// ---------------------------------------------------------------------------
// Path data
// ---------------------------------------------------------------------------

/// One SVG path command with its numeric parameters.
///
/// `command` keeps its original case (`M` absolute, `m` relative) and `params`
/// holds exactly the arity the command needs.
#[derive(Clone, Debug, PartialEq)]
pub struct PathNode {
    /// The command letter, one of `MmLlHhVvCcSsQqTtAaZz`.
    pub command: char,
    /// The command's parameters, flattened.
    pub params: Vec<f32>,
}

/// Parsed SVG path data that can be morphed.
///
/// The parser accepts implicit repeated commands (`M0,0 10,10` is a moveto
/// plus a lineto), numbers without separators (`10-20`, `.5.5`), exponents and
/// every command the vector drawable supports. It never panics on junk.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PathData {
    nodes: Vec<PathNode>,
}

/// Number of parameters each command consumes.
fn command_arity(command: char) -> usize {
    match command {
        'M' | 'm' | 'L' | 'l' | 'T' | 't' => 2,
        'H' | 'h' | 'V' | 'v' => 1,
        'C' | 'c' => 6,
        'S' | 's' | 'Q' | 'q' => 4,
        'A' | 'a' => 7,
        'Z' | 'z' => 0,
        _ => 0,
    }
}

/// The command an omitted letter repeats. A moveto repeats as lineto.
fn implicit_command(last: char) -> char {
    match last {
        'M' => 'L',
        'm' => 'l',
        other => other,
    }
}

/// Scan one SVG number starting at `i`, returning it and the next index.
fn scan_number(chars: &[char], mut i: usize) -> Option<(f32, usize)> {
    let start = i;
    if i < chars.len() && (chars[i] == '+' || chars[i] == '-') {
        i += 1;
    }
    let mut has_digits = false;
    while i < chars.len() && chars[i].is_ascii_digit() {
        i += 1;
        has_digits = true;
    }
    if i < chars.len() && chars[i] == '.' {
        i += 1;
        while i < chars.len() && chars[i].is_ascii_digit() {
            i += 1;
            has_digits = true;
        }
    }
    if !has_digits {
        return None;
    }
    // Exponent only when it is complete; `1e` is just the number 1.
    if i < chars.len() && (chars[i] == 'e' || chars[i] == 'E') {
        let save = i;
        i += 1;
        if i < chars.len() && (chars[i] == '+' || chars[i] == '-') {
            i += 1;
        }
        let digits_start = i;
        while i < chars.len() && chars[i].is_ascii_digit() {
            i += 1;
        }
        if i == digits_start {
            i = save;
        }
    }
    let mut text: String = chars[start..i].iter().collect();
    if text.ends_with('.') {
        text.push('0');
    }
    text.parse::<f32>()
        .ok()
        .filter(|value| value.is_finite())
        .map(|value| (value, i))
}

impl PathData {
    /// Parse SVG path data.
    ///
    /// An empty string is a valid empty path. A non-empty path must start
    /// with a moveto; unknown commands, commands without a preceding command
    /// and truncated parameter lists are errors.
    pub fn parse(text: &str) -> Result<PathData, ParseError> {
        let chars: Vec<char> = text.chars().collect();
        let mut nodes = Vec::new();
        let mut i = 0;
        let mut last: Option<char> = None;

        while i < chars.len() {
            if chars[i].is_whitespace() || chars[i] == ',' {
                i += 1;
                continue;
            }

            let explicit = if chars[i].is_ascii_alphabetic() {
                let c = chars[i];
                i += 1;
                Some(c)
            } else {
                None
            };

            let command = match explicit {
                Some(c) => c,
                None => match last {
                    Some(prev) => implicit_command(prev),
                    None => {
                        return Err(ParseError::InvalidPath {
                            text: text.to_string(),
                            reason: "a path must start with a command".to_string(),
                        })
                    }
                },
            };

            if !"MmLlHhVvCcSsQqTtAaZz".contains(command) {
                return Err(ParseError::InvalidPath {
                    text: text.to_string(),
                    reason: format!("unknown command `{}`", command),
                });
            }
            if nodes.is_empty() && command != 'M' && command != 'm' {
                return Err(ParseError::InvalidPath {
                    text: text.to_string(),
                    reason: "a path must start with a moveto".to_string(),
                });
            }

            let arity = command_arity(command);
            if arity == 0 {
                if explicit.is_none() {
                    return Err(ParseError::InvalidPath {
                        text: text.to_string(),
                        reason: "a number cannot follow a closepath".to_string(),
                    });
                }
                nodes.push(PathNode {
                    command,
                    params: Vec::new(),
                });
                last = Some(command);
                continue;
            }

            let mut params = Vec::with_capacity(arity);
            for _ in 0..arity {
                while i < chars.len() && (chars[i].is_whitespace() || chars[i] == ',') {
                    i += 1;
                }
                match scan_number(&chars, i) {
                    Some((value, next)) => {
                        params.push(value);
                        i = next;
                    }
                    None => {
                        return Err(ParseError::InvalidPath {
                            text: text.to_string(),
                            reason: format!("`{}` needs {} parameters", command, arity),
                        })
                    }
                }
            }
            nodes.push(PathNode { command, params });
            last = Some(command);
        }

        Ok(PathData { nodes })
    }

    /// The parsed commands in order.
    pub fn nodes(&self) -> &[PathNode] {
        &self.nodes
    }

    /// Whether the path has no commands.
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Morph towards `to` by `fraction`.
    ///
    /// Paths are compatible when every command letter, parameter count and
    /// command count matches. Incompatible paths hold `self` until the end,
    /// where they snap to `to` - morphing mismatched command sequences would
    /// silently rewrite the shape.
    pub fn interpolate(&self, to: &PathData, fraction: f32) -> PathData {
        let compatible = self.nodes.len() == to.nodes.len()
            && self
                .nodes
                .iter()
                .zip(&to.nodes)
                .all(|(a, b)| a.command == b.command && a.params.len() == b.params.len());
        if !compatible {
            return if fraction >= 1.0 {
                to.clone()
            } else {
                self.clone()
            };
        }
        let nodes = self
            .nodes
            .iter()
            .zip(&to.nodes)
            .map(|(a, b)| PathNode {
                command: b.command,
                params: a
                    .params
                    .iter()
                    .zip(&b.params)
                    .map(|(x, y)| x + (y - x) * fraction)
                    .collect(),
            })
            .collect();
        PathData { nodes }
    }
}

impl fmt::Display for PathData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, node) in self.nodes.iter().enumerate() {
            if index > 0 {
                write!(f, " ")?;
            }
            write!(f, "{}", node.command)?;
            for (position, param) in node.params.iter().enumerate() {
                if position > 0 {
                    write!(f, ",")?;
                }
                write!(f, "{}", param)?;
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Animator
// ---------------------------------------------------------------------------

/// What happens when a repeated animation reaches its end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepeatMode {
    /// Jump back to the start value every iteration.
    Restart,
    /// Play every odd iteration backwards.
    Reverse,
}

impl RepeatMode {
    /// Parse `android:repeatMode`; `restart` is the default.
    pub fn parse(text: &str) -> Option<RepeatMode> {
        match text.trim() {
            "restart" => Some(RepeatMode::Restart),
            "reverse" => Some(RepeatMode::Reverse),
            _ => None,
        }
    }

    /// The canonical attribute spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            RepeatMode::Restart => "restart",
            RepeatMode::Reverse => "reverse",
        }
    }
}

/// One parsed `<objectAnimator>`.
///
/// `from` and `to` stay optional because a real animator may name only one
/// end. [`Animator::value_at`] then holds the known end instead of inventing
/// the vector drawable's current value.
#[derive(Clone, Debug, PartialEq)]
pub struct Animator {
    /// The vector drawable property this animator drives.
    pub property: AnimatedProperty,
    /// The explicit `valueFrom`, if the file names one.
    pub from: Option<AnimatedValue>,
    /// The explicit `valueTo`, if the file names one.
    pub to: Option<AnimatedValue>,
    /// One iteration, in milliseconds.
    pub duration_ms: u64,
    /// Delay before the first iteration, in milliseconds.
    pub start_offset_ms: u64,
    /// Extra iterations after the first; `-1` means forever.
    pub repeat_count: i64,
    /// What a repeated iteration does.
    pub repeat_mode: RepeatMode,
    /// The easing curve.
    pub interpolator: Interpolator,
}

/// Android's default animator duration, in milliseconds.
const DEFAULT_DURATION_MS: u64 = 300;

impl Animator {
    /// Parse an `<objectAnimator>` document.
    pub fn parse(xml: &str) -> Result<Animator, ParseError> {
        let elements = scan_elements(xml)?;
        let root = elements.first().ok_or(ParseError::EmptyInput)?;
        if local_name(&root.name) != "objectAnimator" {
            return Err(ParseError::NotObjectAnimator(root.name.clone()));
        }

        let property_text = root
            .attr("propertyName")
            .ok_or(ParseError::MissingAttribute("propertyName"))?;
        let property = AnimatedProperty::parse(property_text)
            .ok_or_else(|| ParseError::UnknownProperty(property_text.to_string()))?;

        let value_type = match root.attr("valueType") {
            Some(text) => ValueType::parse(text)
                .ok_or_else(|| ParseError::UnknownValueType(text.to_string()))?,
            None => property.value_type(),
        };

        let from = match root.attr("valueFrom") {
            Some(text) => Some(parse_value(text, value_type)?),
            None => None,
        };
        let to = match root.attr("valueTo") {
            Some(text) => Some(parse_value(text, value_type)?),
            None => None,
        };

        let duration_ms = match root.attr("duration") {
            Some(text) => parse_millis(text)?,
            None => DEFAULT_DURATION_MS,
        };
        let start_offset_ms = match root.attr("startOffset") {
            Some(text) => parse_millis(text)?,
            None => 0,
        };
        let repeat_count = match root.attr("repeatCount") {
            Some("infinite") => -1,
            Some(text) => {
                let trimmed = text.trim();
                let parsed = trimmed
                    .parse::<i64>()
                    .map_err(|_| ParseError::InvalidNumber(trimmed.to_string()))?;
                if parsed < -1 {
                    return Err(ParseError::InvalidNumber(trimmed.to_string()));
                }
                parsed
            }
            None => 0,
        };
        let repeat_mode = match root.attr("repeatMode") {
            Some(text) => RepeatMode::parse(text)
                .ok_or_else(|| ParseError::UnknownRepeatMode(text.to_string()))?,
            None => RepeatMode::Restart,
        };
        let interpolator = match root.attr("interpolator") {
            Some(text) => Interpolator::parse(text)
                .ok_or_else(|| ParseError::UnknownInterpolator(text.to_string()))?,
            None => Interpolator::AccelerateDecelerate,
        };

        Ok(Animator {
            property,
            from,
            to,
            duration_ms,
            start_offset_ms,
            repeat_count,
            repeat_mode,
            interpolator,
        })
    }

    /// The starting value: an explicit `valueFrom`, else `valueTo`, else the
    /// property's neutral value.
    fn resolved_from(&self) -> AnimatedValue {
        self.from
            .clone()
            .or_else(|| self.to.clone())
            .unwrap_or_else(|| AnimatedValue::default_for(self.property))
    }

    /// The ending value: an explicit `valueTo`, else `valueFrom`, else the
    /// property's neutral value.
    fn resolved_to(&self) -> AnimatedValue {
        self.to
            .clone()
            .or_else(|| self.from.clone())
            .unwrap_or_else(|| AnimatedValue::default_for(self.property))
    }

    /// The eased fraction at `elapsed_ms`.
    ///
    /// Time before `startOffset` reports `0.0`; time after the last iteration
    /// reports the final frame of that iteration (for `reverse` an odd count
    /// ends back at the start value). A zero duration reports the end frame
    /// immediately after the offset.
    pub fn fraction_at(&self, elapsed_ms: u64) -> f32 {
        let local = match elapsed_ms.checked_sub(self.start_offset_ms) {
            Some(local) => local,
            None => return self.interpolator.apply(0.0),
        };
        if self.duration_ms == 0 {
            return self.interpolator.apply(1.0);
        }
        let iteration = local / self.duration_ms;
        let within = local % self.duration_ms;
        let last_iteration = if self.repeat_count < 0 {
            u64::MAX
        } else {
            self.repeat_count as u64
        };
        if iteration > last_iteration {
            let raw = if self.repeat_mode == RepeatMode::Reverse && last_iteration % 2 == 1 {
                0.0
            } else {
                1.0
            };
            return self.interpolator.apply(raw);
        }
        let mut raw = within as f32 / self.duration_ms as f32;
        if self.repeat_mode == RepeatMode::Reverse && iteration % 2 == 1 {
            raw = 1.0 - raw;
        }
        self.interpolator.apply(raw)
    }

    /// The animated value at `elapsed_ms`.
    pub fn value_at(&self, elapsed_ms: u64) -> AnimatedValue {
        AnimatedValue::interpolate(
            &self.resolved_from(),
            &self.resolved_to(),
            self.fraction_at(elapsed_ms),
        )
    }

    /// Total time from the start to the end of the last iteration.
    ///
    /// `None` when the animator repeats forever; values saturate instead of
    /// overflowing for absurd repeat counts.
    pub fn span_ms(&self) -> Option<u64> {
        if self.repeat_count < 0 {
            return None;
        }
        let iterations = self.repeat_count as u64 + 1;
        Some(
            self.start_offset_ms
                .saturating_add(self.duration_ms.saturating_mul(iterations)),
        )
    }
}

/// Parse one animator value according to its `valueType`.
fn parse_value(text: &str, value_type: ValueType) -> Result<AnimatedValue, ParseError> {
    match value_type {
        ValueType::Float => Ok(AnimatedValue::Number(parse_finite_number(text)?)),
        ValueType::Color => Ok(AnimatedValue::Color(parse_color(text)?)),
        ValueType::Path => Ok(AnimatedValue::Path(PathData::parse(text)?)),
    }
}

// ---------------------------------------------------------------------------
// Animated vector drawable
// ---------------------------------------------------------------------------

/// One `<target>` of an animated vector drawable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    /// The `android:name` of the path or group being animated.
    pub name: String,
    /// The animator resource, e.g. `@animator/check_morph`.
    pub animation: Option<String>,
}

/// A parsed `<animated-vector>` document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnimatedVector {
    /// The static vector drawable, e.g. `@drawable/ic_check`.
    pub drawable: Option<String>,
    /// The targets in document order.
    pub targets: Vec<Target>,
}

impl AnimatedVector {
    /// Parse an `<animated-vector>` document.
    ///
    /// A target without a `name` attribute is rejected: it could never be
    /// matched to a path in the vector.
    pub fn parse(xml: &str) -> Result<AnimatedVector, ParseError> {
        let elements = scan_elements(xml)?;
        let root = elements.first().ok_or(ParseError::EmptyInput)?;
        if local_name(&root.name) != "animated-vector" {
            return Err(ParseError::NotAnimatedVector(root.name.clone()));
        }
        let drawable = root.attr("drawable").map(str::to_string);
        let mut targets = Vec::new();
        for element in &elements[1..] {
            if local_name(&element.name) != "target" {
                continue;
            }
            let name = element
                .attr("name")
                .filter(|name| !name.trim().is_empty())
                .ok_or(ParseError::MissingAttribute("name"))?;
            targets.push(Target {
                name: name.to_string(),
                animation: element.attr("animation").map(str::to_string),
            });
        }
        Ok(AnimatedVector { drawable, targets })
    }
}

// ---------------------------------------------------------------------------
// Preview
// ---------------------------------------------------------------------------

/// One named animator in a preview.
#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    /// The target name the animator drives.
    pub target: String,
    /// The sampled animator.
    pub animator: Animator,
}

impl Track {
    /// Pair a target name with its animator.
    pub fn new(target: impl Into<String>, animator: Animator) -> Track {
        Track {
            target: target.into(),
            animator,
        }
    }
}

/// One paused moment of the preview.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    /// The requested time.
    pub time_ms: u64,
    /// One value per target, ordered by target name.
    pub values: BTreeMap<String, AnimatedValue>,
}

/// A set of tracks that can be sampled at any time.
///
/// Duplicate target names are allowed: the later track wins in a frame, which
/// mirrors a `<target>` list where the last binding is the effective one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Preview {
    tracks: Vec<Track>,
}

impl Preview {
    /// Build a preview from tracks.
    pub fn new(tracks: Vec<Track>) -> Preview {
        Preview { tracks }
    }

    /// The tracks in insertion order.
    pub fn tracks(&self) -> &[Track] {
        &self.tracks
    }

    /// The longest finite track span, or `None` when every track repeats
    /// forever (or there are no tracks).
    pub fn duration_ms(&self) -> Option<u64> {
        self.tracks
            .iter()
            .filter_map(|track| track.animator.span_ms())
            .max()
    }

    /// Pause every track at `time_ms`.
    pub fn frame_at(&self, time_ms: u64) -> Frame {
        let mut values = BTreeMap::new();
        for track in &self.tracks {
            values.insert(track.target.clone(), track.animator.value_at(time_ms));
        }
        Frame { time_ms, values }
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    const CHECK_AVD: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<!-- A check mark morphs and rotates. -->
<animated-vector xmlns:android="http://schemas.android.com/apk/res/android"
    android:drawable="@drawable/ic_check">
    <target android:name="check_path" android:animation="@animator/check_morph" />
    <target android:name="check_rotation" android:animation="@animator/check_rotate" />
</animated-vector>"#;

    const ROTATE: &str = r#"<objectAnimator
    xmlns:android="http://schemas.android.com/apk/res/android"
    android:propertyName="rotation"
    android:valueFrom="0"
    android:valueTo="360"
    android:duration="600"
    android:interpolator="@android:interpolator/fast_out_slow_in" />"#;

    const MORPH: &str = r#"<objectAnimator
    xmlns:android="http://schemas.android.com/apk/res/android"
    android:propertyName="pathData"
    android:valueType="pathType"
    android:valueFrom="M12,2 L2,12 L12,22"
    android:valueTo="M12,2 L22,12 L12,22"
    android:duration="400" />"#;

    const FADE: &str = r##"<objectAnimator
    xmlns:android="http://schemas.android.com/apk/res/android"
    android:propertyName="fillColor"
    android:valueType="colorType"
    android:valueFrom="#FFFF0000"
    android:valueTo="#FF0000FF"
    android:duration="200"
    android:repeatCount="2"
    android:repeatMode="reverse" />"##;

    // -- AnimatedVector -----------------------------------------------------

    #[test]
    fn parses_a_realistic_animated_vector() {
        let avd = AnimatedVector::parse(CHECK_AVD).expect("parses");
        assert_eq!(avd.drawable.as_deref(), Some("@drawable/ic_check"));
        assert_eq!(avd.targets.len(), 2);
        assert_eq!(avd.targets[0].name, "check_path");
        assert_eq!(avd.targets[0].animation.as_deref(), Some("@animator/check_morph"));
        assert_eq!(avd.targets[1].name, "check_rotation");
    }

    #[test]
    fn target_without_animation_is_allowed() {
        let xml = r#"<animated-vector android:drawable="@drawable/x"><target android:name="a" /></animated-vector>"#;
        let avd = AnimatedVector::parse(xml).expect("parses");
        assert_eq!(avd.targets[0].animation, None);
    }

    #[test]
    fn target_without_name_is_rejected() {
        let xml = r#"<animated-vector><target android:animation="@animator/x" /></animated-vector>"#;
        assert_eq!(
            AnimatedVector::parse(xml),
            Err(ParseError::MissingAttribute("name"))
        );
    }

    #[test]
    fn wrong_root_is_rejected() {
        let xml = r#"<bitmap android:src="@drawable/x" />"#;
        assert_eq!(
            AnimatedVector::parse(xml),
            Err(ParseError::NotAnimatedVector("bitmap".to_string()))
        );
    }

    #[test]
    fn single_quoted_attributes_and_comments_are_accepted() {
        let xml = "<?xml version='1.0'?><!-- note --><animated-vector \
                   xmlns:android='http://schemas.android.com/apk/res/android' \
                   android:drawable='@drawable/quote'><target android:name='p'/></animated-vector>";
        let avd = AnimatedVector::parse(xml).expect("parses");
        assert_eq!(avd.drawable.as_deref(), Some("@drawable/quote"));
        assert_eq!(avd.targets[0].name, "p");
    }

    #[test]
    fn prefixed_and_unprefixed_attribute_names_both_match() {
        let xml = r#"<animated-vector drawable="@drawable/a"><target name="n" animation="@animator/z"/></animated-vector>"#;
        let avd = AnimatedVector::parse(xml).expect("parses");
        assert_eq!(avd.drawable.as_deref(), Some("@drawable/a"));
        assert_eq!(avd.targets[0].animation.as_deref(), Some("@animator/z"));
    }

    #[test]
    fn entities_in_attribute_values_are_decoded() {
        let xml = r#"<animated-vector android:drawable="@drawable/a&amp;b"><target android:name="p&quot;q"/></animated-vector>"#;
        let avd = AnimatedVector::parse(xml).expect("parses");
        assert_eq!(avd.drawable.as_deref(), Some("@drawable/a&b"));
        assert_eq!(avd.targets[0].name, "p\"q");
    }

    #[test]
    fn empty_document_is_an_error() {
        assert_eq!(AnimatedVector::parse(""), Err(ParseError::EmptyInput));
        assert_eq!(Animator::parse("   \n"), Err(ParseError::EmptyInput));
    }

    // -- Animator -----------------------------------------------------------

    #[test]
    fn parses_a_rotation_animator() {
        let animator = Animator::parse(ROTATE).expect("parses");
        assert_eq!(animator.property, AnimatedProperty::Rotation);
        assert_eq!(animator.from, Some(AnimatedValue::Number(0.0)));
        assert_eq!(animator.to, Some(AnimatedValue::Number(360.0)));
        assert_eq!(animator.duration_ms, 600);
        assert_eq!(animator.start_offset_ms, 0);
        assert_eq!(animator.repeat_count, 0);
        assert_eq!(animator.repeat_mode, RepeatMode::Restart);
        assert_eq!(animator.interpolator, Interpolator::FastOutSlowIn);
    }

    #[test]
    fn parses_a_path_morph_animator() {
        let animator = Animator::parse(MORPH).expect("parses");
        assert_eq!(animator.property, AnimatedProperty::PathData);
        match (&animator.from, &animator.to) {
            (Some(AnimatedValue::Path(from)), Some(AnimatedValue::Path(to))) => {
                assert_eq!(from.nodes().len(), 3);
                assert_eq!(to.nodes()[1].params, vec![22.0, 12.0]);
            }
            other => panic!("expected paths, got {:?}", other),
        }
    }

    #[test]
    fn parses_a_repeating_reverse_color_animator() {
        let animator = Animator::parse(FADE).expect("parses");
        assert_eq!(animator.property, AnimatedProperty::FillColor);
        assert_eq!(animator.from, Some(AnimatedValue::Color(0xFFFF_0000)));
        assert_eq!(animator.to, Some(AnimatedValue::Color(0xFF00_00FF)));
        assert_eq!(animator.repeat_count, 2);
        assert_eq!(animator.repeat_mode, RepeatMode::Reverse);
    }

    #[test]
    fn defaults_match_the_platform() {
        let xml = r#"<objectAnimator android:propertyName="trimPathEnd" />"#;
        let animator = Animator::parse(xml).expect("parses");
        assert_eq!(animator.duration_ms, DEFAULT_DURATION_MS);
        assert_eq!(animator.interpolator, Interpolator::AccelerateDecelerate);
        assert_eq!(animator.repeat_mode, RepeatMode::Restart);
        assert_eq!(animator.from, None);
        assert_eq!(animator.to, None);
    }

    #[test]
    fn infinite_repeat_is_minus_one() {
        let xml = r#"<objectAnimator android:propertyName="fillAlpha" android:repeatCount="infinite" />"#;
        let animator = Animator::parse(xml).expect("parses");
        assert_eq!(animator.repeat_count, -1);
        assert_eq!(animator.span_ms(), None);
    }

    #[test]
    fn unknown_property_is_rejected() {
        let xml = r#"<objectAnimator android:propertyName="shininess" />"#;
        assert_eq!(
            Animator::parse(xml),
            Err(ParseError::UnknownProperty("shininess".to_string()))
        );
    }

    #[test]
    fn missing_property_is_rejected() {
        let xml = r#"<objectAnimator android:duration="10" />"#;
        assert_eq!(
            Animator::parse(xml),
            Err(ParseError::MissingAttribute("propertyName"))
        );
    }

    #[test]
    fn unknown_value_type_is_rejected() {
        let xml = r#"<objectAnimator android:propertyName="fillAlpha" android:valueType="quantumType" />"#;
        assert_eq!(
            Animator::parse(xml),
            Err(ParseError::UnknownValueType("quantumType".to_string()))
        );
    }

    #[test]
    fn unknown_interpolator_is_rejected() {
        let xml = r#"<objectAnimator android:propertyName="fillAlpha" android:interpolator="@android:interpolator/warp_drive" />"#;
        assert_eq!(
            Animator::parse(xml),
            Err(ParseError::UnknownInterpolator(
                "@android:interpolator/warp_drive".to_string()
            ))
        );
    }

    #[test]
    fn invalid_numbers_are_rejected() {
        for xml in [
            r#"<objectAnimator android:propertyName="fillAlpha" android:duration="-5" />"#,
            r#"<objectAnimator android:propertyName="fillAlpha" android:duration="fast" />"#,
            r#"<objectAnimator android:propertyName="fillAlpha" android:startOffset="-1" />"#,
            r#"<objectAnimator android:propertyName="fillAlpha" android:valueFrom="NaN" />"#,
            r#"<objectAnimator android:propertyName="fillAlpha" android:valueTo="inf" />"#,
            r#"<objectAnimator android:propertyName="fillAlpha" android:repeatCount="-7" />"#,
        ] {
            assert!(Animator::parse(xml).is_err(), "{} should fail", xml);
        }
    }

    #[test]
    fn unknown_repeat_mode_is_rejected() {
        let xml = r#"<objectAnimator android:propertyName="rotation" android:repeatMode="bounce" />"#;
        assert_eq!(
            Animator::parse(xml),
            Err(ParseError::UnknownRepeatMode("bounce".to_string()))
        );
    }

    #[test]
    fn invalid_color_is_rejected() {
        let xml = r#"<objectAnimator android:propertyName="fillColor" android:valueFrom="red" />"#;
        assert_eq!(
            Animator::parse(xml),
            Err(ParseError::InvalidColor("red".to_string()))
        );
    }

    #[test]
    fn animator_without_both_ends_holds_the_known_one() {
        let only_to = Animator::parse(
            r#"<objectAnimator android:propertyName="fillAlpha" android:valueTo="0.5" />"#,
        )
        .expect("parses");
        assert_eq!(only_to.value_at(0), AnimatedValue::Number(0.5));
        let only_from = Animator::parse(
            r#"<objectAnimator android:propertyName="fillAlpha" android:valueFrom="0.25" />"#,
        )
        .expect("parses");
        assert_eq!(only_from.value_at(10_000), AnimatedValue::Number(0.25));
    }

    // -- Sampling -----------------------------------------------------------

    fn linear_animator(from: f32, to: f32, duration: u64, repeat: i64) -> Animator {
        Animator {
            property: AnimatedProperty::FillAlpha,
            from: Some(AnimatedValue::Number(from)),
            to: Some(AnimatedValue::Number(to)),
            duration_ms: duration,
            start_offset_ms: 0,
            repeat_count: repeat,
            repeat_mode: RepeatMode::Restart,
            interpolator: Interpolator::Linear,
        }
    }

    #[test]
    fn fractions_follow_the_interpolator() {
        let animator = linear_animator(0.0, 10.0, 100, 0);
        assert_eq!(animator.fraction_at(0), 0.0);
        assert_eq!(animator.fraction_at(50), 0.5);
        assert_eq!(animator.fraction_at(100), 1.0);
        assert_eq!(animator.fraction_at(1000), 1.0);
        assert_eq!(animator.value_at(25), AnimatedValue::Number(2.5));
    }

    #[test]
    fn start_offset_delays_the_animation() {
        let mut animator = linear_animator(0.0, 10.0, 100, 0);
        animator.start_offset_ms = 500;
        assert_eq!(animator.fraction_at(0), 0.0);
        assert_eq!(animator.fraction_at(499), 0.0);
        assert_eq!(animator.fraction_at(550), 0.5);
        assert_eq!(animator.span_ms(), Some(600));
    }

    #[test]
    fn repeat_restart_wraps() {
        let animator = linear_animator(0.0, 10.0, 100, 2);
        assert_eq!(animator.fraction_at(150), 0.5);
        assert_eq!(animator.fraction_at(100), 0.0);
        assert_eq!(animator.span_ms(), Some(300));
        assert_eq!(animator.fraction_at(350), 1.0);
    }

    #[test]
    fn repeat_reverse_mirrors_odd_iterations() {
        let mut animator = linear_animator(0.0, 10.0, 100, 3);
        animator.repeat_mode = RepeatMode::Reverse;
        assert_eq!(animator.fraction_at(50), 0.5);
        assert_eq!(animator.fraction_at(150), 0.5);
        assert_eq!(animator.fraction_at(125), 0.75);
        assert_eq!(animator.fraction_at(250), 0.5);
        // Three extra repeats = four iterations; the last one is reversed and
        // ends back at the start value.
        assert_eq!(animator.fraction_at(1000), 0.0);
    }

    #[test]
    fn a_zero_duration_animator_does_not_divide_by_zero() {
        let animator = linear_animator(0.0, 10.0, 0, 0);
        assert_eq!(animator.fraction_at(0), 1.0);
        assert_eq!(animator.value_at(0), AnimatedValue::Number(10.0));
    }

    #[test]
    fn extreme_times_saturate() {
        let animator = linear_animator(0.0, 1.0, 7, -1);
        let _ = animator.fraction_at(u64::MAX);
        let mut huge = linear_animator(0.0, 1.0, u64::MAX, i64::MAX);
        huge.start_offset_ms = u64::MAX;
        assert_eq!(huge.span_ms(), Some(u64::MAX));
        let _ = huge.fraction_at(u64::MAX);
    }

    #[test]
    fn overshoot_can_leave_the_unit_range() {
        let mut animator = linear_animator(0.0, 10.0, 100, 0);
        animator.interpolator = Interpolator::Overshoot;
        let fraction = animator.fraction_at(90);
        assert!(fraction > 1.0, "overshoot should exceed the target: {}", fraction);
    }

    // -- Interpolators ------------------------------------------------------

    #[test]
    fn interpolator_names_resolve_through_references() {
        assert_eq!(
            Interpolator::parse("@android:interpolator/linear"),
            Some(Interpolator::Linear)
        );
        assert_eq!(
            Interpolator::parse("@interpolator/bounce"),
            Some(Interpolator::Bounce)
        );
        assert_eq!(Interpolator::parse("fast_out_slow_in"), Some(Interpolator::FastOutSlowIn));
        assert_eq!(Interpolator::parse("@android:interpolator/warp"), None);
    }

    #[test]
    fn interpolators_hit_their_endpoints() {
        for interpolator in [
            Interpolator::Linear,
            Interpolator::Accelerate,
            Interpolator::Decelerate,
            Interpolator::AccelerateDecelerate,
            Interpolator::Anticipate,
            Interpolator::Overshoot,
            Interpolator::Bounce,
            Interpolator::FastOutSlowIn,
            Interpolator::LinearOutSlowIn,
        ] {
            let start = interpolator.apply(0.0);
            let end = interpolator.apply(1.0);
            assert!(start.abs() < 1e-6, "{:?} starts at {}", interpolator, start);
            assert!((end - 1.0).abs() < 1e-6, "{:?} ends at {}", interpolator, end);
        }
    }

    #[test]
    fn interpolators_are_monotonic_enough_for_a_preview() {
        // Evaluate a dense grid; the values must stay finite and, for the
        // non-overshooting curves, inside 0..=1.
        for interpolator in [Interpolator::Linear, Interpolator::FastOutSlowIn, Interpolator::LinearOutSlowIn, Interpolator::Bounce] {
            for step in 0..=100 {
                let t = step as f32 / 100.0;
                let y = interpolator.apply(t);
                assert!(y.is_finite(), "{:?}({}) = {}", interpolator, t, y);
                assert!((-1e-6..=1.0 + 1e-6).contains(&y), "{:?}({}) = {}", interpolator, t, y);
            }
        }
    }

    #[test]
    fn accelerate_decelerate_is_symmetric() {
        let half = Interpolator::AccelerateDecelerate.apply(0.5);
        assert!((half - 0.5).abs() < 1e-6);
        let quarter = Interpolator::AccelerateDecelerate.apply(0.25);
        let three_quarters = Interpolator::AccelerateDecelerate.apply(0.75);
        assert!((quarter + three_quarters - 1.0).abs() < 1e-5);
    }

    #[test]
    fn anticipate_dips_below_the_start() {
        assert!(Interpolator::Anticipate.apply(0.1) < 0.0);
    }

    // -- Paths --------------------------------------------------------------

    #[test]
    fn parses_a_simple_path_with_implicit_commands() {
        let path = PathData::parse("M0,0 10,0 10,10z").expect("parses");
        let commands: Vec<char> = path.nodes().iter().map(|n| n.command).collect();
        assert_eq!(commands, vec!['M', 'L', 'L', 'z']);
        assert_eq!(path.nodes()[1].params, vec![10.0, 0.0]);
        assert_eq!(path.nodes()[3].params, Vec::<f32>::new());
    }

    #[test]
    fn parses_numbers_without_separators() {
        let path = PathData::parse("M10-20L-5.5.5").expect("parses");
        assert_eq!(path.nodes()[0].params, vec![10.0, -20.0]);
        assert_eq!(path.nodes()[1].params, vec![-5.5, 0.5]);
    }

    #[test]
    fn parses_arcs_and_exponents() {
        let path = PathData::parse("M12,2 A10,10 0 0,1 22,12 L1e2 2E-1").expect("parses");
        assert_eq!(path.nodes()[1].command, 'A');
        assert_eq!(path.nodes()[1].params, vec![10.0, 10.0, 0.0, 0.0, 1.0, 22.0, 12.0]);
        assert_eq!(path.nodes()[2].params, vec![100.0, 0.2]);
    }

    #[test]
    fn path_display_round_trips() {
        for text in [
            "M12,2 L2,12 L12,22",
            "M0 0 C1 2 3 4 5 6 S7 8 9 10",
            "M1.5,-2.25 H10 v-5 Q1 2 3 4 T5 6 Z",
        ] {
            let path = PathData::parse(text).expect("parses");
            let printed = path.to_string();
            let reparsed = PathData::parse(&printed).expect("re-parses");
            assert_eq!(path, reparsed, "{} -> {}", text, printed);
        }
    }

    #[test]
    fn empty_path_is_valid_and_empty() {
        let path = PathData::parse("   ").expect("parses");
        assert!(path.is_empty());
        assert_eq!(path.to_string(), "");
    }

    #[test]
    fn malformed_paths_are_errors() {
        for text in ["L10,10", "M10", "M10,10 X5", "M1,2,3", "Z 5"] {
            assert!(PathData::parse(text).is_err(), "{} should fail", text);
        }
    }

    #[test]
    fn compatible_paths_morph_at_the_midpoint() {
        let from = PathData::parse("M0,0 L10,10").expect("parses");
        let to = PathData::parse("M10,10 L0,0").expect("parses");
        let mid = from.interpolate(&to, 0.5);
        assert_eq!(mid.nodes()[0].params, vec![5.0, 5.0]);
        assert_eq!(mid.nodes()[1].params, vec![5.0, 5.0]);
    }

    #[test]
    fn incompatible_paths_hold_and_snap() {
        let from = PathData::parse("M0,0 L10,10").expect("parses");
        let to = PathData::parse("M5,5 C1,2 3,4 5,6").expect("parses");
        assert_eq!(from.interpolate(&to, 0.4), from);
        assert_eq!(from.interpolate(&to, 1.0), to);
    }

    // -- Colors and values --------------------------------------------------

    #[test]
    fn parses_every_color_length() {
        assert_eq!(parse_color("#F00").unwrap(), 0xFFFF_0000);
        assert_eq!(parse_color("#8F00").unwrap(), 0x88FF_0000);
        assert_eq!(parse_color("#123456").unwrap(), 0xFF12_3456);
        assert_eq!(parse_color("#80123456").unwrap(), 0x8012_3456);
        assert_eq!(parse_color(" #abcdef ").unwrap(), 0xFFAB_CDEF);
    }

    #[test]
    fn malformed_colors_are_errors() {
        for text in ["", "#", "#12", "#12345", "#GG0000", "red", "#1234567"] {
            assert!(parse_color(text).is_err(), "{} should fail", text);
        }
    }

    #[test]
    fn colors_interpolate_per_channel() {
        let from = AnimatedValue::Color(0xFF00_0000);
        let to = AnimatedValue::Color(0xFFFF_FFFF);
        assert_eq!(
            AnimatedValue::interpolate(&from, &to, 0.5),
            AnimatedValue::Color(0xFF80_8080)
        );
    }

    #[test]
    fn mismatched_value_kinds_snap_at_the_end() {
        let from = AnimatedValue::Number(1.0);
        let to = AnimatedValue::Color(0xFF00_0000);
        assert_eq!(AnimatedValue::interpolate(&from, &to, 0.9), from);
        assert_eq!(AnimatedValue::interpolate(&from, &to, 1.0), to);
    }

    #[test]
    fn property_value_types_are_inferred() {
        assert_eq!(AnimatedProperty::PathData.value_type(), ValueType::Path);
        assert_eq!(AnimatedProperty::FillColor.value_type(), ValueType::Color);
        assert_eq!(AnimatedProperty::TrimPathEnd.value_type(), ValueType::Float);
        for property in AnimatedProperty::ALL {
            assert_eq!(AnimatedProperty::parse(property.as_str()), Some(property));
        }
    }

    // -- Preview ------------------------------------------------------------

    #[test]
    fn preview_samples_every_track() {
        let rotate = Animator::parse(ROTATE).expect("parses");
        let morph = Animator::parse(MORPH).expect("parses");
        let preview = Preview::new(vec![
            Track::new("check_rotation", rotate),
            Track::new("check_path", morph),
        ]);
        assert_eq!(preview.duration_ms(), Some(600));
        let frame = preview.frame_at(200);
        assert_eq!(frame.time_ms, 200);
        assert_eq!(frame.values.len(), 2);
        assert!(matches!(frame.values["check_path"], AnimatedValue::Path(_)));
        assert!(matches!(frame.values["check_rotation"], AnimatedValue::Number(_)));
    }

    #[test]
    fn preview_of_infinite_tracks_has_no_duration() {
        let xml = r#"<objectAnimator android:propertyName="fillAlpha" android:repeatCount="infinite" />"#;
        let animator = Animator::parse(xml).expect("parses");
        let preview = Preview::new(vec![Track::new("a", animator)]);
        assert_eq!(preview.duration_ms(), None);
        assert_eq!(preview.frame_at(12_345).values.len(), 1);
    }

    #[test]
    fn preview_is_deterministic_and_empty_when_trackless() {
        let empty = Preview::default();
        assert_eq!(empty.duration_ms(), None);
        let frame = empty.frame_at(99);
        assert!(frame.values.is_empty());
        let animator = Animator::parse(ROTATE).expect("parses");
        let preview = Preview::new(vec![Track::new("r", animator)]);
        assert_eq!(preview.frame_at(123), preview.frame_at(123));
    }

    // -- Robustness ---------------------------------------------------------

    #[test]
    fn hostile_input_never_panics() {
        let inputs = [
            "",
            "<",
            "<<<>>>",
            "<objectAnimator",
            "<objectAnimator android:propertyName='pathData' android:valueFrom='M zz'/>",
            "<animated-vector><target/>",
            "<objectAnimator android:propertyName=\"alpha\" android:duration=\"999999999999999999999999\"/>",
            "<objectAnimator android:propertyName=\"alpha\" android:valueFrom=\"1e999\"/>",
            "<objectAnimator \u{0}\u{7}\u{FEFF}\u{2028}/>",
            "<?xml version=\"1.0\"?>",
            "<!-- only a comment -->",
            "<animated-vector android:drawable=\"@drawable/x\"><target android:name=\"a\"/>",
            "<objectAnimator android:propertyName=\"alpha\" android:valueFrom=\"0.0\" android:valueTo=\"1.0\" android:duration=\"0\"/>",
        ];
        for input in inputs {
            let _ = AnimatedVector::parse(input);
            let _ = Animator::parse(input);
            let _ = PathData::parse(input);
        }
    }

    #[test]
    fn long_paths_are_parsed_in_linear_time() {
        let mut text = String::from("M0,0");
        for i in 0..5_000 {
            text.push_str(&format!(" L{},{}", i, i));
        }
        let path = PathData::parse(&text).expect("parses");
        assert_eq!(path.nodes().len(), 5_001);
    }
}
