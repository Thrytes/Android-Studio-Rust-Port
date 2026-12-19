//! Dynamic feature delivery modeling (parity catalog RS-541).
//!
//! A dynamic feature module ships a `<dist:module>` declaration in its
//! `AndroidManifest.xml`. The declaration tells the Play Store how the module
//! is delivered and which devices may receive it:
//!
//! ```xml
//! <manifest xmlns:dist="http://schemas.android.com/apk/distribution"
//!           package="com.example.camera">
//!   <dist:module dist:instant="false" dist:title="@string/title_camera">
//!     <dist:delivery>
//!       <dist:install-time>
//!         <dist:conditions>
//!           <dist:min-sdk dist:value="24" />
//!           <dist:max-sdk dist:value="34" />
//!           <dist:device-feature dist:name="android.hardware.camera" />
//!           <dist:user-countries dist:include="true">
//!             <dist:country dist:code="US" />
//!             <dist:country dist:code="GB" />
//!           </dist:user-countries>
//!         </dist:conditions>
//!       </dist:install-time>
//!       <dist:on-demand />
//!       <dist:fast-follow />
//!     </dist:delivery>
//!     <dist:fusing dist:include="true" />
//!   </dist:module>
//! </manifest>
//! ```
//!
//! # Format rules
//!
//! - Delivery modes are the child elements of `<dist:delivery>`:
//!   `<dist:install-time>`, `<dist:on-demand>` and `<dist:fast-follow>`.
//!   A module with no delivery element (or an empty one) is install-time.
//! - Each mode may carry a `<dist:conditions>` block. Conditions are a
//!   `min-sdk`, a `max-sdk`, any number of required `device-feature` names and
//!   an optional `user-countries` filter (`include="true"` allows only the
//!   listed countries, `include="false"` blocks them).
//! - `<dist:fusing dist:include="true" />` marks the module for universal APKs.
//!   Android's schema defaults `dist:include` to `false`.
//! - The legacy attribute `dist:onDemand="true"` on `<dist:module>` is still
//!   read and becomes an unconditional on-demand rule.
//!
//! Parsing is lenient about content and strict about structure: unknown
//! elements and attributes are ignored, a malformed `dist:value` is dropped,
//! but an unterminated element, an unterminated attribute quote, or a manifest
//! without `<dist:module>` is a [`ParseError`]. No input panics.
//!
//! The module is std only and has no dependency on the rest of the IDE.

/// Namespace URI declared by the `dist` prefix in a dynamic feature manifest.
pub const DIST_NAMESPACE: &str = "http://schemas.android.com/apk/distribution";

/// One Play Feature Delivery mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DeliveryKind {
    /// Delivered with the base APK at install time.
    InstallTime,
    /// Downloaded only when the user (or the app) requests it.
    OnDemand,
    /// Downloaded automatically right after the base install.
    FastFollow,
}

impl DeliveryKind {
    /// Every mode, in the order the model reports them.
    pub const ALL: [DeliveryKind; 3] = [
        DeliveryKind::InstallTime,
        DeliveryKind::OnDemand,
        DeliveryKind::FastFollow,
    ];

    /// Manifest element name, without angle brackets.
    pub fn element(self) -> &'static str {
        match self {
            DeliveryKind::InstallTime => "dist:install-time",
            DeliveryKind::OnDemand => "dist:on-demand",
            DeliveryKind::FastFollow => "dist:fast-follow",
        }
    }

    /// Human label used by summaries and tool windows.
    pub fn label(self) -> &'static str {
        match self {
            DeliveryKind::InstallTime => "install-time",
            DeliveryKind::OnDemand => "on-demand",
            DeliveryKind::FastFollow => "fast-follow",
        }
    }

    /// Recognize a manifest element name.
    pub fn parse(name: &str) -> Option<DeliveryKind> {
        match name.trim() {
            "dist:install-time" | "install-time" => Some(DeliveryKind::InstallTime),
            "dist:on-demand" | "on-demand" => Some(DeliveryKind::OnDemand),
            "dist:fast-follow" | "fast-follow" => Some(DeliveryKind::FastFollow),
            _ => None,
        }
    }
}

/// Country filter attached to a delivery rule.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UserCountries {
    /// `true` for an allow list, `false` for a block list.
    pub include: bool,
    /// Upper-case ISO country codes.
    pub countries: Vec<String>,
}

impl UserCountries {
    /// Whether a device in `country` passes this filter.
    ///
    /// An unknown country cannot prove membership of an allow list, so it
    /// fails that filter; it is not on a block list, so it passes that one.
    pub fn allows(&self, country: Option<&str>) -> bool {
        match country.map(str::trim).filter(|code| !code.is_empty()) {
            Some(code) => {
                let listed = self
                    .countries
                    .iter()
                    .any(|known| known.eq_ignore_ascii_case(code));
                if self.include {
                    listed
                } else {
                    !listed
                }
            }
            None => !self.include,
        }
    }

    /// One-line description for a summary.
    pub fn describe(&self) -> String {
        let list = if self.countries.is_empty() {
            "(none)".to_string()
        } else {
            self.countries.join(", ")
        };
        if self.include {
            format!("countries in {list}")
        } else {
            format!("countries not in {list}")
        }
    }
}

/// Device filters attached to one delivery rule.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Conditions {
    /// Minimum device SDK, inclusive.
    pub min_sdk: Option<u32>,
    /// Maximum device SDK, inclusive.
    pub max_sdk: Option<u32>,
    /// Hardware or software features the device must report.
    pub device_features: Vec<String>,
    /// Optional country filter.
    pub user_countries: Option<UserCountries>,
}

impl Conditions {
    /// No filter: every device matches.
    pub fn is_unrestricted(&self) -> bool {
        self.min_sdk.is_none()
            && self.max_sdk.is_none()
            && self.device_features.is_empty()
            && self.user_countries.is_none()
    }

    /// Whether `min-sdk` and `max-sdk` leave no SDK that could match.
    pub fn is_contradictory(&self) -> bool {
        match (self.min_sdk, self.max_sdk) {
            (Some(min), Some(max)) => min > max,
            _ => false,
        }
    }

    /// Whether `device` satisfies every condition that is present.
    pub fn matches(&self, device: &Device) -> bool {
        if let Some(min) = self.min_sdk {
            if device.sdk < min {
                return false;
            }
        }
        if let Some(max) = self.max_sdk {
            if device.sdk > max {
                return false;
            }
        }
        if !self
            .device_features
            .iter()
            .all(|feature| device.has_feature(feature))
        {
            return false;
        }
        if let Some(countries) = &self.user_countries {
            if !countries.allows(device.country.as_deref()) {
                return false;
            }
        }
        true
    }

    /// One-line description for a summary.
    pub fn describe(&self) -> String {
        let mut parts = Vec::new();
        if let Some(min) = self.min_sdk {
            parts.push(format!("min-sdk {min}"));
        }
        if let Some(max) = self.max_sdk {
            parts.push(format!("max-sdk {max}"));
        }
        for feature in &self.device_features {
            parts.push(format!("requires {feature}"));
        }
        if let Some(countries) = &self.user_countries {
            parts.push(countries.describe());
        }
        if parts.is_empty() {
            "any device".to_string()
        } else {
            parts.join(", ")
        }
    }
}

/// The device facts needed to evaluate delivery conditions.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Device {
    /// Device API level.
    pub sdk: u32,
    /// Features reported by the device, e.g. `android.hardware.camera`.
    pub features: Vec<String>,
    /// ISO country code of the user, when known.
    pub country: Option<String>,
}

impl Device {
    /// A device at API level `sdk` with no features and no country.
    pub fn new(sdk: u32) -> Device {
        Device {
            sdk,
            features: Vec::new(),
            country: None,
        }
    }

    /// Add a reported feature.
    pub fn with_feature(mut self, feature: impl Into<String>) -> Device {
        self.features.push(feature.into());
        self
    }

    /// Set the user's country.
    pub fn with_country(mut self, country: impl Into<String>) -> Device {
        self.country = Some(country.into());
        self
    }

    /// Whether the device reports `feature` (case-insensitive, trimmed).
    pub fn has_feature(&self, feature: &str) -> bool {
        let wanted = feature.trim();
        self.features
            .iter()
            .any(|known| known.trim().eq_ignore_ascii_case(wanted))
    }
}

/// One delivery mode together with its conditions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliveryRule {
    /// Delivery mode.
    pub kind: DeliveryKind,
    /// Device filter; unrestricted when empty.
    pub conditions: Conditions,
}

impl DeliveryRule {
    /// A rule of `kind` matching every device.
    pub fn new(kind: DeliveryKind) -> DeliveryRule {
        DeliveryRule {
            kind,
            conditions: Conditions::default(),
        }
    }

    /// Whether this rule applies to `device`.
    pub fn matches(&self, device: &Device) -> bool {
        self.conditions.matches(device)
    }
}

/// What happens when an app is installed on a device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeliveryDecision {
    /// Included in the base install.
    Install,
    /// Downloaded (fast-follow, or a requested on-demand module).
    Download,
    /// Available on demand but not requested.
    OnDemand,
    /// No delivery rule matches this device.
    Unavailable,
}

impl DeliveryDecision {
    /// Human label used by tool windows.
    pub fn label(self) -> &'static str {
        match self {
            DeliveryDecision::Install => "install",
            DeliveryDecision::Download => "download",
            DeliveryDecision::OnDemand => "on-demand",
            DeliveryDecision::Unavailable => "unavailable",
        }
    }
}

/// A malformed manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    /// Byte offset in the input where the problem was detected.
    pub offset: usize,
    /// What went wrong.
    pub message: String,
}

impl ParseError {
    fn new(offset: usize, message: impl Into<String>) -> ParseError {
        ParseError {
            offset,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{} at byte {}", self.message, self.offset)
    }
}

impl std::error::Error for ParseError {}

/// A parsed `<dist:module>` declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DynamicFeature {
    /// Gradle project path with one leading colon, e.g. `:feature:camera`.
    pub module: String,
    /// `package` attribute of the manifest, when present.
    pub package: Option<String>,
    /// `dist:title` attribute, usually `@string/...`.
    pub title: Option<String>,
    /// `dist:instant` attribute (default `false`).
    pub instant: bool,
    /// `dist:fusing dist:include` attribute (default `false`).
    pub fused: bool,
    /// Delivery modes in manifest order, one per mode.
    pub rules: Vec<DeliveryRule>,
}

impl DynamicFeature {
    /// Parse the `<dist:module>` declaration out of `manifest`.
    ///
    /// `module_path` is the Gradle project path, normalised by
    /// [`normalize_module_path`]. Structural problems are reported; unknown
    /// elements, attributes and unparsable numeric values are ignored.
    pub fn parse(module_path: &str, manifest: &str) -> Result<DynamicFeature, ParseError> {
        let module_tag = find_element(manifest, "dist:module", 0)?.ok_or_else(|| {
            ParseError::new(0, "manifest has no <dist:module> declaration")
        })?;

        let package = find_element(manifest, "manifest", 0)?
            .and_then(|root| attr(&root.attrs, "package").map(|value| value.trim().to_string()))
            .filter(|value| !value.is_empty());

        let mut feature = DynamicFeature {
            module: normalize_module_path(module_path),
            package,
            title: attr(&module_tag.attrs, "dist:title").map(|value| value.trim().to_string()),
            instant: attr(&module_tag.attrs, "dist:instant")
                .and_then(parse_bool)
                .unwrap_or(false),
            fused: false,
            rules: Vec::new(),
        };

        if let Some(fusing) = find_element(module_tag.body, "dist:fusing", 0)? {
            feature.fused = attr(&fusing.attrs, "dist:include")
                .and_then(parse_bool)
                .unwrap_or(false);
        }

        let mut from = 0;
        while let Some(delivery) = find_element(module_tag.body, "dist:delivery", from)? {
            feature.parse_delivery(delivery.body)?;
            from = delivery.end;
        }

        if attr(&module_tag.attrs, "dist:onDemand").and_then(parse_bool) == Some(true) {
            feature.push_rule(DeliveryRule::new(DeliveryKind::OnDemand));
        }

        if feature.rules.is_empty() {
            feature.push_rule(DeliveryRule::new(DeliveryKind::InstallTime));
        }
        Ok(feature)
    }

    /// Read every delivery mode out of one `<dist:delivery>` body.
    fn parse_delivery(&mut self, body: &str) -> Result<(), ParseError> {
        for kind in DeliveryKind::ALL {
            let mut from = 0;
            while let Some(element) = find_element(body, kind.element(), from)? {
                let conditions = parse_conditions(element.body)?;
                self.push_rule(DeliveryRule { kind, conditions });
                from = element.end;
            }
        }
        Ok(())
    }

    /// Keep the first rule of each mode; a repeated element is ignored.
    fn push_rule(&mut self, rule: DeliveryRule) {
        if self.rule(rule.kind).is_none() {
            self.rules.push(rule);
        }
    }

    /// The rule for `kind`, if the module declares it.
    pub fn rule(&self, kind: DeliveryKind) -> Option<&DeliveryRule> {
        self.rules.iter().find(|rule| rule.kind == kind)
    }

    /// Declared modes, in manifest order.
    pub fn kinds(&self) -> Vec<DeliveryKind> {
        self.rules.iter().map(|rule| rule.kind).collect()
    }

    /// Whether the module is delivered only on demand.
    pub fn is_on_demand(&self) -> bool {
        self.rule(DeliveryKind::OnDemand).is_some()
            && self.rule(DeliveryKind::InstallTime).is_none()
    }

    /// Whether the module is delivered at install time.
    pub fn is_install_time(&self) -> bool {
        self.rule(DeliveryKind::InstallTime).is_some()
    }

    /// Every rule whose conditions match `device`.
    pub fn matching_rules(&self, device: &Device) -> Vec<&DeliveryRule> {
        self.rules
            .iter()
            .filter(|rule| rule.matches(device))
            .collect()
    }

    /// What happens to this module when the app is installed on `device`.
    ///
    /// `requested` says whether the app asked for an on-demand module during
    /// this session. Install-time wins over every other mode, then fast-follow
    /// (which downloads without a request), then on-demand.
    pub fn decision(&self, device: &Device, requested: bool) -> DeliveryDecision {
        if self.matches_kind(device, DeliveryKind::InstallTime) {
            return DeliveryDecision::Install;
        }
        if self.matches_kind(device, DeliveryKind::FastFollow) {
            return DeliveryDecision::Download;
        }
        if self.matches_kind(device, DeliveryKind::OnDemand) {
            return if requested {
                DeliveryDecision::Download
            } else {
                DeliveryDecision::OnDemand
            };
        }
        DeliveryDecision::Unavailable
    }

    fn matches_kind(&self, device: &Device, kind: DeliveryKind) -> bool {
        self.rules
            .iter()
            .any(|rule| rule.kind == kind && rule.matches(device))
    }

    /// One-line description, e.g. `:feature:camera: install-time (min-sdk 24)`.
    pub fn summary(&self) -> String {
        let parts: Vec<String> = self
            .rules
            .iter()
            .map(|rule| format!("{} ({})", rule.kind.label(), rule.conditions.describe()))
            .collect();
        format!("{}: {}", self.module, parts.join("; "))
    }

    /// Render a manifest fragment that parses back to this model.
    pub fn to_manifest(&self) -> String {
        let mut out = String::new();
        out.push_str("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n");
        out.push_str("<manifest xmlns:dist=\"");
        out.push_str(DIST_NAMESPACE);
        out.push('"');
        if let Some(package) = &self.package {
            out.push_str(&format!(" package=\"{}\"", escape_attr(package)));
        }
        out.push_str(">\n");

        out.push_str(&format!(
            "    <dist:module dist:instant=\"{}\"",
            self.instant
        ));
        if let Some(title) = &self.title {
            out.push_str(&format!(" dist:title=\"{}\"", escape_attr(title)));
        }
        out.push_str(">\n");

        out.push_str("        <dist:delivery>\n");
        for rule in &self.rules {
            let has_conditions = !rule.conditions.is_unrestricted();
            if has_conditions {
                out.push_str(&format!("            <{}>\n", rule.kind.element()));
                out.push_str("                <dist:conditions>\n");
                if let Some(min) = rule.conditions.min_sdk {
                    out.push_str(&format!("                    <dist:min-sdk dist:value=\"{min}\" />\n"));
                }
                if let Some(max) = rule.conditions.max_sdk {
                    out.push_str(&format!("                    <dist:max-sdk dist:value=\"{max}\" />\n"));
                }
                for feature in &rule.conditions.device_features {
                    out.push_str(&format!(
                        "                    <dist:device-feature dist:name=\"{}\" />\n",
                        escape_attr(feature)
                    ));
                }
                if let Some(countries) = &rule.conditions.user_countries {
                    out.push_str(&format!(
                        "                    <dist:user-countries dist:include=\"{}\">\n",
                        countries.include
                    ));
                    for code in &countries.countries {
                        out.push_str(&format!(
                            "                        <dist:country dist:code=\"{}\" />\n",
                            escape_attr(code)
                        ));
                    }
                    out.push_str("                    </dist:user-countries>\n");
                }
                out.push_str("                </dist:conditions>\n");
                out.push_str(&format!("            </{}>\n", rule.kind.element()));
            } else {
                out.push_str(&format!("            <{} />\n", rule.kind.element()));
            }
        }
        out.push_str("        </dist:delivery>\n");
        out.push_str(&format!(
            "        <dist:fusing dist:include=\"{}\" />\n",
            self.fused
        ));
        out.push_str("    </dist:module>\n");
        out.push_str("</manifest>\n");
        out
    }
}

/// Gradle project path with exactly one leading colon.
///
/// `app`, `:app` and `app:` all become `:app`; an empty path stays empty.
pub fn normalize_module_path(path: &str) -> String {
    let trimmed = path.trim().trim_matches(':');
    if trimmed.is_empty() {
        String::new()
    } else {
        format!(":{}", trimmed.replace("::", ":"))
    }
}

// ---------------------------------------------------------------- XML scanner

/// One element located in the manifest text.
struct Element<'a> {
    /// Attributes of the start tag, in document order.
    attrs: Vec<(String, String)>,
    /// Text between the start and end tag; empty for a self-closing tag.
    body: &'a str,
    /// Offset just past the element.
    end: usize,
}

/// Find the next `<name ...>` element at or after `from`.
fn find_element<'a>(
    text: &'a str,
    name: &str,
    from: usize,
) -> Result<Option<Element<'a>>, ParseError> {
    let needle = format!("<{name}");
    let mut search = from.min(text.len());
    while search < text.len() {
        let Some(relative) = text[search..].find(&needle) else {
            return Ok(None);
        };
        let start = search + relative;
        let after_name = start + needle.len();
        let boundary = text[after_name..]
            .chars()
            .next()
            .map_or(false, |ch| ch.is_whitespace() || ch == '>' || ch == '/');
        if !boundary {
            search = after_name;
            continue;
        }

        let tag_close = tag_end(text, after_name)?;
        let self_closing = text[after_name..tag_close].trim_end().ends_with('/');
        let attrs_end = if self_closing { tag_close - 1 } else { tag_close };
        let attrs = parse_attributes(text, after_name, attrs_end)?;

        if self_closing {
            return Ok(Some(Element {
                attrs,
                body: "",
                end: tag_close + 1,
            }));
        }

        let closing = format!("</{name}>");
        let Some(relative_close) = text[tag_close + 1..].find(&closing) else {
            return Err(ParseError::new(
                start,
                format!("unterminated <{name}> element"),
            ));
        };
        let close_start = tag_close + 1 + relative_close;
        return Ok(Some(Element {
            attrs,
            body: &text[tag_close + 1..close_start],
            end: close_start + closing.len(),
        }));
    }
    Ok(None)
}

/// Index of the `>` that closes the start tag beginning at `from`.
fn tag_end(text: &str, from: usize) -> Result<usize, ParseError> {
    let mut quote: Option<char> = None;
    for (index, ch) in text[from..].char_indices() {
        match quote {
            Some(open) => {
                if ch == open {
                    quote = None;
                }
            }
            None => match ch {
                '"' | '\'' => quote = Some(ch),
                '>' => return Ok(from + index),
                _ => {}
            },
        }
    }
    Err(ParseError::new(from, "unterminated start tag"))
}

/// Parse `name="value"` pairs out of `text[from..to]`.
fn parse_attributes(
    text: &str,
    from: usize,
    to: usize,
) -> Result<Vec<(String, String)>, ParseError> {
    let bytes = text.as_bytes();
    let mut attrs = Vec::new();
    let mut index = from;
    while index < to {
        while index < to && (bytes[index] as char).is_whitespace() {
            index += 1;
        }
        if index >= to || bytes[index] == b'/' {
            break;
        }
        let name_start = index;
        while index < to && bytes[index] != b'=' && !(bytes[index] as char).is_whitespace() {
            index += 1;
        }
        let name = &text[name_start..index];
        while index < to && (bytes[index] as char).is_whitespace() {
            index += 1;
        }
        if index >= to || bytes[index] != b'=' {
            return Err(ParseError::new(
                name_start,
                format!("attribute `{name}` has no value"),
            ));
        }
        index += 1;
        while index < to && (bytes[index] as char).is_whitespace() {
            index += 1;
        }
        if index >= to || (bytes[index] != b'"' && bytes[index] != b'\'') {
            return Err(ParseError::new(
                index.min(to),
                format!("attribute `{name}` value is not quoted"),
            ));
        }
        let quote = bytes[index];
        index += 1;
        let value_start = index;
        while index < to && bytes[index] != quote {
            index += 1;
        }
        if index >= to {
            return Err(ParseError::new(
                value_start,
                format!("unterminated value for attribute `{name}`"),
            ));
        }
        attrs.push((
            name.to_string(),
            decode_entities(&text[value_start..index]),
        ));
        index += 1;
    }
    Ok(attrs)
}

/// Decode the XML entities Android writes into manifest attribute values.
///
/// Unknown or malformed entities are kept verbatim, so a stray `&` never
/// swallows the text after it.
fn decode_entities(value: &str) -> String {
    let mut decoded = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(amp) = rest.find('&') {
        decoded.push_str(&rest[..amp]);
        let after = &rest[amp..];
        let Some(semi) = after.find(';') else {
            decoded.push_str(after);
            return decoded;
        };
        let entity = &after[1..semi];
        let replacement = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => entity
                .strip_prefix("#x")
                .or_else(|| entity.strip_prefix("#X"))
                .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                .or_else(|| {
                    entity
                        .strip_prefix('#')
                        .and_then(|digits| digits.parse::<u32>().ok())
                })
                .and_then(char::from_u32),
        };
        match replacement {
            Some(ch) => decoded.push(ch),
            None => decoded.push_str(&after[..=semi]),
        }
        rest = &after[semi + 1..];
    }
    decoded.push_str(rest);
    decoded
}

/// Attribute by exact name, falling back to its local name after `:`.
fn attr<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    if let Some((_, value)) = attrs.iter().find(|(key, _)| key == name) {
        return Some(value);
    }
    attrs
        .iter()
        .find(|(key, _)| key.rsplit(':').next() == Some(name))
        .map(|(_, value)| value.as_str())
}

/// Read the first `<dist:conditions>` block of a delivery element body.
fn parse_conditions(body: &str) -> Result<Conditions, ParseError> {
    let mut conditions = Conditions::default();
    let Some(element) = find_element(body, "dist:conditions", 0)? else {
        return Ok(conditions);
    };
    let inner = element.body;

    if let Some(min) = find_element(inner, "dist:min-sdk", 0)? {
        conditions.min_sdk = attr(&min.attrs, "dist:value").and_then(|value| value.trim().parse().ok());
    }
    if let Some(max) = find_element(inner, "dist:max-sdk", 0)? {
        conditions.max_sdk = attr(&max.attrs, "dist:value").and_then(|value| value.trim().parse().ok());
    }

    let mut from = 0;
    while let Some(feature) = find_element(inner, "dist:device-feature", from)? {
        if let Some(name) = attr(&feature.attrs, "dist:name") {
            let name = name.trim();
            if !name.is_empty() && !conditions.device_features.iter().any(|known| known == name) {
                conditions.device_features.push(name.to_string());
            }
        }
        from = feature.end;
    }

    if let Some(countries) = find_element(inner, "dist:user-countries", 0)? {
        let include = attr(&countries.attrs, "dist:include")
            .and_then(parse_bool)
            .unwrap_or(true);
        let mut codes = Vec::new();
        let mut from = 0;
        while let Some(country) = find_element(countries.body, "dist:country", from)? {
            if let Some(code) = attr(&country.attrs, "dist:code") {
                let code = code.trim().to_ascii_uppercase();
                if !code.is_empty() && !codes.contains(&code) {
                    codes.push(code);
                }
            }
            from = country.end;
        }
        conditions.user_countries = Some(UserCountries {
            include,
            countries: codes,
        });
    }

    Ok(conditions)
}

/// `true` / `false`, case-insensitive; anything else is `None`.
fn parse_bool(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

/// Escape a value for a double-quoted XML attribute.
fn escape_attr(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            _ => escaped.push(ch),
        }
    }
    escaped
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<manifest xmlns:android="http://schemas.android.com/apk/res/android"
    xmlns:dist="http://schemas.android.com/apk/distribution"
    package="com.example.camera">

    <dist:module
        dist:instant="false"
        dist:title="@string/title_camera">
        <dist:delivery>
            <dist:install-time>
                <dist:conditions>
                    <dist:min-sdk dist:value="24" />
                    <dist:max-sdk dist:value="34" />
                    <dist:device-feature dist:name="android.hardware.camera" />
                    <dist:user-countries dist:include="true">
                        <dist:country dist:code="US" />
                        <dist:country dist:code="gb" />
                    </dist:user-countries>
                </dist:conditions>
            </dist:install-time>
            <dist:on-demand />
        </dist:delivery>
        <dist:fusing dist:include="true" />
    </dist:module>
</manifest>
"#;

    const ON_DEMAND_ONLY: &str = r#"<manifest xmlns:dist="http://schemas.android.com/apk/distribution">
  <dist:module dist:title="@string/title">
    <dist:delivery>
      <dist:on-demand>
        <dist:conditions>
          <dist:min-sdk dist:value="30" />
        </dist:conditions>
      </dist:on-demand>
    </dist:delivery>
  </dist:module>
</manifest>"#;

    fn supported_device() -> Device {
        Device::new(28)
            .with_feature("android.hardware.camera")
            .with_country("US")
    }

    #[test]
    fn full_sample_parses() {
        let feature = DynamicFeature::parse("feature:camera", SAMPLE).unwrap();
        assert_eq!(feature.module, ":feature:camera");
        assert_eq!(feature.package.as_deref(), Some("com.example.camera"));
        assert_eq!(feature.title.as_deref(), Some("@string/title_camera"));
        assert!(!feature.instant);
        assert!(feature.fused);
        assert_eq!(
            feature.kinds(),
            vec![DeliveryKind::InstallTime, DeliveryKind::OnDemand]
        );
        let install = feature.rule(DeliveryKind::InstallTime).unwrap();
        assert_eq!(install.conditions.min_sdk, Some(24));
        assert_eq!(install.conditions.max_sdk, Some(34));
        assert_eq!(
            install.conditions.device_features,
            vec!["android.hardware.camera".to_string()]
        );
        let countries = install.conditions.user_countries.as_ref().unwrap();
        assert!(countries.include);
        assert_eq!(countries.countries, vec!["US".to_string(), "GB".to_string()]);
    }

    #[test]
    fn install_time_is_the_default() {
        let feature = DynamicFeature::parse(
            ":app",
            r#"<manifest><dist:module /></manifest>"#,
        )
        .unwrap();
        assert_eq!(feature.kinds(), vec![DeliveryKind::InstallTime]);
        assert!(feature.is_install_time());
        assert!(!feature.is_on_demand());
        assert!(!feature.fused);
        assert_eq!(
            feature.decision(&Device::new(1), false),
            DeliveryDecision::Install
        );
    }

    #[test]
    fn on_demand_only_module() {
        let feature = DynamicFeature::parse(":feature", ON_DEMAND_ONLY).unwrap();
        assert!(feature.is_on_demand());
        assert!(!feature.is_install_time());
    }

    #[test]
    fn fast_follow_downloads_without_a_request() {
        let feature = DynamicFeature::parse(
            ":feature",
            r#"<manifest><dist:module><dist:delivery><dist:fast-follow /></dist:delivery></dist:module></manifest>"#,
        )
        .unwrap();
        assert_eq!(feature.kinds(), vec![DeliveryKind::FastFollow]);
        assert_eq!(
            feature.decision(&Device::new(21), false),
            DeliveryDecision::Download
        );
    }

    #[test]
    fn on_demand_requires_a_request_to_download() {
        let feature = DynamicFeature::parse(":feature", ON_DEMAND_ONLY).unwrap();
        let device = Device::new(30);
        assert_eq!(
            feature.decision(&device, false),
            DeliveryDecision::OnDemand
        );
        assert_eq!(feature.decision(&device, true), DeliveryDecision::Download);
    }

    #[test]
    fn install_time_wins_over_on_demand() {
        let feature = DynamicFeature::parse(":feature", SAMPLE).unwrap();
        assert_eq!(
            feature.decision(&supported_device(), false),
            DeliveryDecision::Install
        );
    }

    #[test]
    fn failed_conditions_fall_through_to_the_next_rule() {
        let feature = DynamicFeature::parse(":feature", SAMPLE).unwrap();
        // SDK 23 fails min-sdk 24, so only the unconditional on-demand rule matches.
        let young = Device::new(23)
            .with_feature("android.hardware.camera")
            .with_country("US");
        assert_eq!(feature.decision(&young, false), DeliveryDecision::OnDemand);
        assert_eq!(feature.decision(&young, true), DeliveryDecision::Download);
    }

    #[test]
    fn max_sdk_gates_the_device() {
        let feature = DynamicFeature::parse(":feature", SAMPLE).unwrap();
        let future = supported_device();
        let future = Device { sdk: 35, ..future };
        assert_eq!(
            feature.decision(&future, false),
            DeliveryDecision::OnDemand
        );
    }

    #[test]
    fn missing_device_feature_fails_the_rule() {
        let feature = DynamicFeature::parse(":feature", SAMPLE).unwrap();
        let no_camera = Device::new(28).with_country("US");
        assert!(!feature
            .rule(DeliveryKind::InstallTime)
            .unwrap()
            .matches(&no_camera));
    }

    #[test]
    fn country_allow_list_rejects_other_countries() {
        let feature = DynamicFeature::parse(":feature", SAMPLE).unwrap();
        let germany = Device::new(28)
            .with_feature("android.hardware.camera")
            .with_country("DE");
        assert!(!feature
            .rule(DeliveryKind::InstallTime)
            .unwrap()
            .matches(&germany));
    }

    #[test]
    fn unknown_country_fails_an_allow_list_but_passes_a_block_list() {
        let allow = UserCountries {
            include: true,
            countries: vec!["US".to_string()],
        };
        let block = UserCountries {
            include: false,
            countries: vec!["US".to_string()],
        };
        assert!(!allow.allows(None));
        assert!(block.allows(None));
        assert!(!allow.allows(Some("CA")));
        assert!(block.allows(Some("CA")));
    }

    #[test]
    fn country_block_list_blocks_listed_countries() {
        let feature = DynamicFeature::parse(
            ":feature",
            r#"<manifest><dist:module><dist:delivery><dist:on-demand>
                 <dist:conditions>
                   <dist:user-countries dist:include="false">
                     <dist:country dist:code="CN" />
                   </dist:user-countries>
                 </dist:conditions>
               </dist:on-demand></dist:delivery></dist:module></manifest>"#,
        )
        .unwrap();
        let rule = feature.rule(DeliveryKind::OnDemand).unwrap();
        assert!(!rule.matches(&Device::new(30).with_country("CN")));
        assert!(rule.matches(&Device::new(30).with_country("JP")));
    }

    #[test]
    fn unavailable_when_no_rule_matches() {
        let feature = DynamicFeature::parse(":feature", ON_DEMAND_ONLY).unwrap();
        assert_eq!(
            feature.decision(&Device::new(21), true),
            DeliveryDecision::Unavailable
        );
        assert!(feature.matching_rules(&Device::new(21)).is_empty());
    }

    #[test]
    fn fusing_defaults_to_false_and_can_be_disabled() {
        let default = DynamicFeature::parse(
            ":f",
            r#"<manifest><dist:module /></manifest>"#,
        )
        .unwrap();
        assert!(!default.fused);
        let disabled = DynamicFeature::parse(
            ":f",
            r#"<manifest><dist:module><dist:fusing dist:include="false" /></dist:module></manifest>"#,
        )
        .unwrap();
        assert!(!disabled.fused);
    }

    #[test]
    fn instant_flag_is_read() {
        let feature = DynamicFeature::parse(
            ":f",
            r#"<manifest><dist:module dist:instant="true" /></manifest>"#,
        )
        .unwrap();
        assert!(feature.instant);
    }

    #[test]
    fn legacy_on_demand_attribute_is_read() {
        let feature = DynamicFeature::parse(
            ":f",
            r#"<manifest><dist:module dist:onDemand="true" /></manifest>"#,
        )
        .unwrap();
        assert_eq!(feature.kinds(), vec![DeliveryKind::OnDemand]);
        assert!(feature.is_on_demand());
    }

    #[test]
    fn duplicate_delivery_elements_keep_the_first() {
        let feature = DynamicFeature::parse(
            ":f",
            r#"<manifest><dist:module><dist:delivery>
                 <dist:on-demand>
                   <dist:conditions><dist:min-sdk dist:value="21" /></dist:conditions>
                 </dist:on-demand>
                 <dist:on-demand>
                   <dist:conditions><dist:min-sdk dist:value="99" /></dist:conditions>
                 </dist:on-demand>
               </dist:delivery></dist:module></manifest>"#,
        )
        .unwrap();
        assert_eq!(feature.rules.len(), 1);
        assert_eq!(
            feature.rule(DeliveryKind::OnDemand).unwrap().conditions.min_sdk,
            Some(21)
        );
    }

    #[test]
    fn module_paths_are_normalized() {
        assert_eq!(normalize_module_path("app"), ":app");
        assert_eq!(normalize_module_path(":app"), ":app");
        assert_eq!(normalize_module_path("feature:camera:"), ":feature:camera");
        assert_eq!(normalize_module_path("  "), "");
    }

    #[test]
    fn single_quotes_and_windows_line_endings_parse() {
        let manifest = "<manifest>\r\n<dist:module dist:instant='true'>\r\n<dist:delivery><dist:on-demand /></dist:delivery>\r\n</dist:module>\r\n</manifest>";
        let feature = DynamicFeature::parse(":f", manifest).unwrap();
        assert!(feature.instant);
        assert!(feature.is_on_demand());
    }

    #[test]
    fn unknown_elements_and_attributes_are_ignored() {
        let feature = DynamicFeature::parse(
            ":f",
            r#"<manifest><dist:module dist:unknown="x">
                 <dist:mystery dist:value="1" />
                 <dist:delivery><dist:on-demand dist:extra="y" /></dist:delivery>
               </dist:module></manifest>"#,
        )
        .unwrap();
        assert_eq!(feature.kinds(), vec![DeliveryKind::OnDemand]);
    }

    #[test]
    fn invalid_numeric_condition_is_dropped() {
        let feature = DynamicFeature::parse(
            ":f",
            r#"<manifest><dist:module><dist:delivery><dist:install-time>
                 <dist:conditions><dist:min-sdk dist:value="twenty" /></dist:conditions>
               </dist:install-time></dist:delivery></dist:module></manifest>"#,
        )
        .unwrap();
        assert_eq!(
            feature.rule(DeliveryKind::InstallTime).unwrap().conditions.min_sdk,
            None
        );
    }

    #[test]
    fn contradictory_conditions_are_reported() {
        let conditions = Conditions {
            min_sdk: Some(30),
            max_sdk: Some(21),
            ..Conditions::default()
        };
        assert!(conditions.is_contradictory());
        assert!(!conditions.matches(&Device::new(25)));
        assert!(!Conditions::default().is_contradictory());
    }

    #[test]
    fn unrestricted_conditions_match_everything() {
        let conditions = Conditions::default();
        assert!(conditions.is_unrestricted());
        assert!(conditions.matches(&Device::default()));
        assert_eq!(conditions.describe(), "any device");
    }

    #[test]
    fn describe_lists_every_condition() {
        let feature = DynamicFeature::parse(":feature", SAMPLE).unwrap();
        let text = feature
            .rule(DeliveryKind::InstallTime)
            .unwrap()
            .conditions
            .describe();
        assert!(text.contains("min-sdk 24"), "{text}");
        assert!(text.contains("max-sdk 34"), "{text}");
        assert!(text.contains("requires android.hardware.camera"), "{text}");
        assert!(text.contains("countries in US, GB"), "{text}");
    }

    #[test]
    fn summary_names_module_and_rules() {
        let feature = DynamicFeature::parse(":feature:camera", SAMPLE).unwrap();
        let summary = feature.summary();
        assert!(summary.starts_with(":feature:camera: "), "{summary}");
        assert!(summary.contains("install-time"), "{summary}");
        assert!(summary.contains("on-demand"), "{summary}");
    }

    #[test]
    fn manifest_round_trips() {
        for manifest in [SAMPLE, ON_DEMAND_ONLY] {
            let feature = DynamicFeature::parse(":feature", manifest).unwrap();
            let rendered = feature.to_manifest();
            let again = DynamicFeature::parse(":feature", &rendered).unwrap();
            assert_eq!(feature, again, "rendered: {rendered}");
        }
    }

    #[test]
    fn manifest_rendering_escapes_attribute_values() {
        let feature = DynamicFeature::parse(
            ":f",
            r#"<manifest><dist:module dist:title="@string/a&amp;b" /></manifest>"#,
        )
        .unwrap();
        assert_eq!(feature.title.as_deref(), Some("@string/a&b"));
        let rendered = feature.to_manifest();
        assert!(rendered.contains("dist:title=\"@string/a&amp;b\""), "{rendered}");
        assert_eq!(DynamicFeature::parse(":f", &rendered).unwrap(), feature);
        // Numeric character references and a stray ampersand survive too.
        assert_eq!(decode_entities("a&#65;b&#x42;c"), "aAbBc");
        assert_eq!(decode_entities("100% & more"), "100% & more");
        assert_eq!(decode_entities("&unknown;"), "&unknown;");
    }

    #[test]
    fn missing_dist_module_is_an_error() {
        let error = DynamicFeature::parse(":f", "<manifest />").unwrap_err();
        assert!(error.message.contains("<dist:module>"), "{error}");
    }

    #[test]
    fn unterminated_module_is_an_error() {
        let error = DynamicFeature::parse(
            ":f",
            "<manifest><dist:module><dist:delivery></dist:module></manifest>",
        )
        .unwrap_err();
        assert!(error.message.contains("unterminated <dist:delivery>"), "{error}");
    }

    #[test]
    fn unterminated_attribute_value_is_an_error() {
        let error = DynamicFeature::parse(
            ":f",
            "<manifest><dist:module dist:title=\"oops></dist:module></manifest>",
        )
        .unwrap_err();
        assert!(error.message.contains("unterminated"), "{error}");
    }

    #[test]
    fn attribute_without_value_is_an_error() {
        let error = DynamicFeature::parse(
            ":f",
            "<manifest><dist:module dist:instant></dist:module></manifest>",
        )
        .unwrap_err();
        assert!(error.message.contains("no value"), "{error}");
    }

    #[test]
    fn truncated_and_garbage_input_never_panics() {
        for end in 0..=SAMPLE.len() {
            if !SAMPLE.is_char_boundary(end) {
                continue;
            }
            let _ = DynamicFeature::parse(":f", &SAMPLE[..end]);
        }
        for junk in [
            "",
            "<",
            "<<<>>>",
            "<dist:module",
            "<dist:module dist:title='",
            "<dist:module><dist:delivery><dist:install-time>",
            "\u{0}\u{1}\u{2}",
            "<manifest><dist:module><dist:conditions></dist:module></manifest>",
        ] {
            let _ = DynamicFeature::parse(":f", junk);
        }
    }
}
