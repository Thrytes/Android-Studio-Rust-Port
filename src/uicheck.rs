//! Static UI checks for Android layout XML.
//!
//! This is the checker foundation for the Compose UI Check catalog item
//! (RS-145): it reports accessibility and layout problems in a rendered
//! preview by reading the layout source once, with no renderer involved.
//! Every issue carries a 1-based line, the element tag and a stable rule name
//! so an editor can jump straight to the offending view.
//!
//! The module is `std`-only and can be compiled as its own crate root.

use std::collections::HashMap;

/// Smallest readable text size, in scaled pixels.
const MIN_TEXT_SP: f32 = 12.0;

/// Smallest comfortable touch target, in density-independent pixels.
const MIN_TOUCH_TARGET_DP: f32 = 48.0;

/// One finding for a layout element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub severity: String,
    pub rule: String,
    pub message: String,
    pub element: String,
    pub line: usize,
}

/// Check every start tag in `xml` and return findings in document order.
///
/// Only start tags are inspected: closing tags, declarations and comments are
/// skipped, and attribute values are read with their quotes intact so a `>`
/// inside a value cannot end a tag early.
pub fn check(xml: &str) -> Vec<Issue> {
    let mut issues = Vec::new();
    let mut ids: HashMap<String, usize> = HashMap::new();

    for tag in start_tags(xml) {
        let local = local_name(&tag.name);

        // Images are the common accessibility trap: without a description a
        // screen reader has nothing to announce.
        if matches!(local, "ImageView" | "ImageButton" | "Image")
            && !has_value(&tag, "android:contentDescription")
            && !has_value(&tag, "tools:contentDescription")
        {
            issues.push(finding(
                "error",
                "missing-content-description",
                format!("{} has no content description", tag.name),
                &tag,
            ));
        }

        // An EditText with neither a hint nor an input type gives the user no
        // clue about what to type. The full touchable/text heuristic is left
        // for the renderer-backed checker; this is the useful static subset.
        if local == "EditText"
            && !has_value(&tag, "android:hint")
            && !has_value(&tag, "android:inputType")
        {
            issues.push(finding(
                "warning",
                "edit-text-hint",
                "EditText needs android:hint or android:inputType".to_string(),
                &tag,
            ));
        }

        if let Some(value) = attr(&tag, "android:textSize") {
            if let Some(size) = sp_value(value) {
                if size < MIN_TEXT_SP {
                    issues.push(finding(
                        "warning",
                        "small-text",
                        format!("textSize {value} is below 12sp"),
                        &tag,
                    ));
                }
            }
        }

        if is_clickable(&tag) {
            if let Some(side) = small_touch_side(&tag) {
                issues.push(finding(
                    "warning",
                    "touch-target",
                    format!("clickable view has {side} under 48dp"),
                    &tag,
                ));
            }
        }

        if let Some(id) = attr(&tag, "android:id")
            .map(str::trim)
            .filter(|id| !id.is_empty())
        {
            let key = id_key(id);
            if let Some(first_line) = ids.get(key).copied() {
                issues.push(finding(
                    "error",
                    "duplicate-id",
                    format!("id {id} is already used on line {first_line}"),
                    &tag,
                ));
            } else {
                ids.insert(key.to_string(), tag.line);
            }
        }

        let missing_width = !has_value(&tag, "android:layout_width");
        let missing_height = !has_value(&tag, "android:layout_height");
        if missing_width || missing_height {
            let mut missing = Vec::new();
            if missing_width {
                missing.push("android:layout_width");
            }
            if missing_height {
                missing.push("android:layout_height");
            }
            issues.push(finding(
                "error",
                "missing-layout-size",
                format!("missing {}", missing.join(" and ")),
                &tag,
            ));
        }

        if let Some(text) = attr(&tag, "android:text") {
            if !text.trim_start().starts_with('@') {
                issues.push(finding(
                    "info",
                    "hardcoded-text",
                    format!("hardcoded text {text:?}; use a @string resource"),
                    &tag,
                ));
            }
        }
    }

    issues
}

/// Short count line, e.g. `3 errors, 2 warnings, 1 info`.
///
/// All three severities are always shown so the line has a stable shape in the
/// status bar; `info` is invariant and `error`/`warning` are pluralized.
pub fn summary(issues: &[Issue]) -> String {
    let errors = count_severity(issues, "error");
    let warnings = count_severity(issues, "warning");
    let infos = count_severity(issues, "info");
    format!(
        "{}, {}, {}",
        plural(errors, "error", "errors"),
        plural(warnings, "warning", "warnings"),
        plural(infos, "info", "info")
    )
}

/// Group findings by severity: error, warning, info, dropping empty groups.
///
/// Within a group the original document order is preserved, so the UI can show
/// the first problem on a line before later ones.
pub fn by_severity(issues: &[Issue]) -> Vec<(String, Vec<&Issue>)> {
    let mut grouped = Vec::new();
    for severity in ["error", "warning", "info"] {
        let group: Vec<&Issue> = issues
            .iter()
            .filter(|issue| issue.severity == severity)
            .collect();
        if !group.is_empty() {
            grouped.push((severity.to_string(), group));
        }
    }
    grouped
}

/// Whether `issues` contains no errors. Warnings and infos still count as clean.
pub fn is_clean(issues: &[Issue]) -> bool {
    issues.iter().all(|issue| issue.severity != "error")
}

// ---------------------------------------------------------------------------
// Compose semantics tree
// ---------------------------------------------------------------------------

/// Compose composables that carry semantics for the tree checker.
const COMPOSE_TAGS: [&str; 5] = ["Text", "Button", "Image", "Icon", "TextField"];

/// One accessibility-relevant node of a Compose screen.
///
/// The tree is read from source text by [`parse_compose_tree`], so it is a
/// best-effort semantics tree, not a rendered one: `tag` is the composable
/// name, `modifiers` keeps the interesting `Modifier` entries and the two
/// option fields hold literal labels only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticsNode {
    pub tag: String,
    pub modifiers: Vec<String>,
    pub text: Option<String>,
    pub content_description: Option<String>,
}

/// Read Compose source text and return one node per `Text`, `Button`, `Image`,
/// `Icon` or `TextField` call, in document order.
///
/// String literals, character literals and comments are skipped, calls are
/// delimited by balanced brackets and nested composables (a `Text` inside a
/// `Button` lambda) become their own nodes. Each node keeps literal text,
/// literal content descriptions and the `contentDescription(...)`,
/// `clickable` and `size(...)` entries of its modifier chain.
pub fn parse_compose_tree(text: &str) -> Vec<SemanticsNode> {
    parse_compose_tree_located(text)
        .into_iter()
        .map(|(_, node)| node)
        .collect()
}

/// Like [`parse_compose_tree`], keeping each node's 1-based source line.
///
/// The line is where the composable name starts, so an editor can jump to a
/// finding even though the tree itself is not rendered.
pub fn parse_compose_tree_located(text: &str) -> Vec<(usize, SemanticsNode)> {
    let chars: Vec<char> = text.chars().collect();
    // Prefix count of newlines: the line of an index is 1 + newlines[index].
    let mut newlines: Vec<usize> = Vec::with_capacity(chars.len() + 1);
    newlines.push(0);
    for ch in &chars {
        let count = newlines.last().copied().unwrap_or(0) + usize::from(*ch == '\n');
        newlines.push(count);
    }
    let mut nodes = Vec::new();
    let mut index = 0;

    while index < chars.len() {
        match chars[index] {
            '"' => {
                index = skip_string(&chars, index);
                continue;
            }
            '\'' => {
                index = skip_char_literal(&chars, index);
                continue;
            }
            '/' if chars.get(index + 1) == Some(&'/') => {
                while index < chars.len() && chars[index] != '\n' {
                    index += 1;
                }
                continue;
            }
            '/' if chars.get(index + 1) == Some(&'*') => {
                index += 2;
                while index < chars.len()
                    && !(chars[index] == '*' && chars.get(index + 1) == Some(&'/'))
                {
                    index += 1;
                }
                index = (index + 2).min(chars.len());
                continue;
            }
            _ => {}
        }

        if !is_ident_start(chars[index]) {
            index += 1;
            continue;
        }

        let start = index;
        while index < chars.len() && is_ident_char(chars[index]) {
            index += 1;
        }
        let name: String = chars[start..index].iter().collect();
        if !COMPOSE_TAGS.contains(&name.as_str()) {
            continue;
        }

        let mut open = index;
        while open < chars.len() && chars[open].is_whitespace() {
            open += 1;
        }
        if chars.get(open) != Some(&'(') {
            continue;
        }
        let Some(close) = matching_delimiter(&chars, open) else {
            continue;
        };
        let args: String = chars[open + 1..close].iter().collect();

        // A trailing `{ ... }` lambda is part of the call body; Button text
        // usually lives there.
        let mut body = String::new();
        let mut after = close + 1;
        while after < chars.len() && chars[after].is_whitespace() {
            after += 1;
        }
        if chars.get(after) == Some(&'{') {
            if let Some(end) = matching_delimiter(&chars, after) {
                body = chars[after + 1..end].iter().collect();
            }
        }

        nodes.push((1 + newlines[start], build_node(&name, &args, &body)));
        // Continue inside the argument list so nested composables are found.
        index = open + 1;
    }

    nodes
}

/// Check a parsed Compose tree for accessibility and touch-target problems.
///
/// Rules: `Image`/`Icon` need a content description, a clickable node needs
/// text or a description, and a clickable node whose `size(...)` modifier is
/// under 48dp gets a touch-target warning. Findings carry line 0 because a
/// source-derived tree has no source position.
pub fn check_tree(nodes: &[SemanticsNode]) -> Vec<Issue> {
    nodes.iter().flat_map(|node| node_issues(node, 0)).collect()
}

/// Rules for one node, anchored at `line` (0 when the tree has no positions).
fn node_issues(node: &SemanticsNode, line: usize) -> Vec<Issue> {
    let mut issues = Vec::new();

    if matches!(node.tag.as_str(), "Image" | "Icon") && !has_description(node) {
        issues.push(tree_issue(
            "error",
            "missing-content-description",
            format!("{} has no content description", node.tag),
            node,
            line,
        ));
    }

    let clickable = is_clickable_node(node);
    if clickable && !has_label(node) {
        issues.push(tree_issue(
            "error",
            "clickable-without-label",
            format!("clickable {} has no text or content description", node.tag),
            node,
            line,
        ));
    }

    if clickable {
        if let Some(modifier) = small_touch_size(&node.modifiers) {
            issues.push(tree_issue(
                "warning",
                "touch-target",
                format!("clickable {} has {modifier} under 48dp", node.tag),
                node,
                line,
            ));
        }
    }

    issues
}

/// Short count line for a parsed tree, e.g. `3 nodes: 1 error, 0 warnings, 0 info`.
pub fn summary_tree(nodes: &[SemanticsNode]) -> String {
    let issues = check_tree(nodes);
    format!(
        "{}: {}",
        plural(nodes.len(), "node", "nodes"),
        summary(&issues)
    )
}

/// Settings of the rendered preview a Compose check runs against.
#[derive(Debug, Clone, PartialEq)]
pub struct PreviewConfig {
    /// Surface width in dp.
    pub width_dp: u32,
    /// Surface height in dp.
    pub height_dp: u32,
    /// Android font scale; 1.0 is the default.
    pub font_scale: f32,
}

impl Default for PreviewConfig {
    fn default() -> Self {
        Self {
            width_dp: 360,
            height_dp: 640,
            font_scale: 1.0,
        }
    }
}

/// Check Compose source as it would appear in a rendered preview.
///
/// Runs the tree rules with real source lines, resolves `@string/...` labels
/// against `resources` (reporting references the preview cannot resolve),
/// scales `fontSize(...)` by the preview font scale and flags fixed sizes that
/// do not fit the surface. Without a Compose runtime this is the closest the
/// checker gets: every finding is something the render would show.
pub fn check_preview(
    source: &str,
    resources: &[(String, String)],
    config: &PreviewConfig,
) -> Vec<Issue> {
    let mut issues = Vec::new();
    for (line, node) in parse_compose_tree_located(source) {
        issues.extend(node_issues(&node, line));

        for modifier in &node.modifiers {
            if let Some(inner) = modifier
                .strip_prefix("fontSize(")
                .and_then(|rest| rest.strip_suffix(')'))
            {
                if let Some(sp) = compose_sp(inner) {
                    let scaled = sp * config.font_scale;
                    if scaled < MIN_TEXT_SP {
                        issues.push(Issue {
                            severity: "warning".to_string(),
                            rule: "small-text".to_string(),
                            message: format!(
                                "fontSize {inner} is {scaled}sp at font scale {}",
                                config.font_scale
                            ),
                            element: node.tag.clone(),
                            line,
                        });
                    }
                }
            }
            if let Some((axis, dp)) = oversized(modifier, config) {
                issues.push(Issue {
                    severity: "warning".to_string(),
                    rule: "widget-too-large".to_string(),
                    message: format!(
                        "{modifier} puts {dp}dp on {axis}, larger than the {}x{}dp preview",
                        config.width_dp, config.height_dp
                    ),
                    element: node.tag.clone(),
                    line,
                });
            }
        }

        for label in [&node.text, &node.content_description]
            .into_iter()
            .flatten()
        {
            let Some(name) = label.strip_prefix("@string/") else {
                continue;
            };
            if !resources.iter().any(|(key, _)| key == name) {
                issues.push(Issue {
                    severity: "info".to_string(),
                    rule: "missing-resource".to_string(),
                    message: format!("@string/{name} is not in the preview resources"),
                    element: node.tag.clone(),
                    line,
                });
            }
        }
    }
    issues
}

/// The first fixed dimension in `modifier` that exceeds the preview surface.
fn oversized(modifier: &str, config: &PreviewConfig) -> Option<(String, f32)> {
    let (name, inner) = modifier.split_once('(')?;
    let inner = inner.strip_suffix(')')?;
    let limit = match name {
        "size" => config.width_dp.max(config.height_dp),
        "width" => config.width_dp,
        "height" => config.height_dp,
        _ => return None,
    };
    for part in split_top_level(inner, ',') {
        let value = part
            .rsplit_once('=')
            .map(|(_, value)| value)
            .unwrap_or(&part);
        if let Some(dp) = compose_dp(value) {
            if dp > limit as f32 {
                return Some((name.to_string(), dp));
            }
        }
    }
    None
}

/// Numeric part of a Compose `12.sp` font size.
fn compose_sp(value: &str) -> Option<f32> {
    let value = value.trim();
    let value = value.strip_suffix("sp")?.trim();
    let value = value.strip_suffix('.').unwrap_or(value);
    value.trim().parse().ok()
}

/// Turn one composable call into a node.
fn build_node(tag: &str, args: &str, body: &str) -> SemanticsNode {
    let parts = split_top_level(args, ',');
    let text = match tag {
        "Text" => positional_label(&parts).or_else(|| named_label(&parts, "text")),
        "TextField" => named_label(&parts, "value").or_else(|| positional_label(&parts)),
        "Button" => named_label(&parts, "text")
            .or_else(|| nested_text(body))
            .or_else(|| nested_text(args)),
        _ => None,
    };
    SemanticsNode {
        tag: tag.to_string(),
        modifiers: modifier_items(args),
        text,
        content_description: description_in(args).or_else(|| description_in(body)),
    }
}

/// Readable label of a Compose expression.
///
/// Literals are unquoted, `stringResource(R.string.x)` becomes the marker
/// `@string/x` so a preview can resolve it, and any other non-empty
/// expression is kept as written: the checker cannot prove such a label is
/// missing, so it must not report one.
fn label_expression(expr: &str) -> Option<String> {
    let expr = expr.trim();
    if expr.is_empty() {
        return None;
    }
    if let Some(literal) = as_string_literal(expr) {
        return Some(literal);
    }
    if let Some(reference) = string_resource(expr) {
        return Some(reference);
    }
    Some(expr.to_string())
}

/// `@string/name` for a `stringResource(R.string.name)` call.
fn string_resource(expr: &str) -> Option<String> {
    let inner = expr.strip_prefix("stringResource(")?.strip_suffix(')')?;
    let reference = inner.split(',').next()?.trim();
    let name = reference.strip_prefix("R.string.")?;
    Some(format!("@string/{name}"))
}

/// Readable content description: `null` or an empty value means none.
fn description_value(expr: &str) -> Option<String> {
    let expr = expr.trim();
    if expr.is_empty() || expr == "null" {
        return None;
    }
    label_expression(expr)
}

/// Keep the modifier entries the tree checker cares about, in source order.
fn modifier_items(expr: &str) -> Vec<String> {
    let chars: Vec<char> = expr.chars().collect();
    let mut items = Vec::new();
    let mut index = 0;

    while index < chars.len() {
        match chars[index] {
            '"' => {
                index = skip_string(&chars, index);
                continue;
            }
            '\'' => {
                index = skip_char_literal(&chars, index);
                continue;
            }
            _ => {}
        }
        if !is_ident_start(chars[index]) {
            index += 1;
            continue;
        }
        let start = index;
        while index < chars.len() && is_ident_char(chars[index]) {
            index += 1;
        }
        let name: String = chars[start..index].iter().collect();

        if name == "clickable" {
            items.push(name);
            continue;
        }

        let mut open = index;
        while open < chars.len() && chars[open].is_whitespace() {
            open += 1;
        }
        if !matches!(
            name.as_str(),
            "contentDescription" | "size" | "fontSize" | "width" | "height"
        ) || chars.get(open) != Some(&'(')
        {
            continue;
        }
        if let Some(close) = matching_delimiter(&chars, open) {
            let inner: String = chars[open + 1..close].iter().collect();
            items.push(format!("{name}({})", inner.trim()));
            index = close + 1;
        }
    }

    items
}

/// First `size(...)` modifier with a side under the 48dp touch minimum.
fn small_touch_size(modifiers: &[String]) -> Option<String> {
    for modifier in modifiers {
        let Some(inner) = modifier
            .strip_prefix("size(")
            .and_then(|rest| rest.strip_suffix(')'))
        else {
            continue;
        };
        let mut smallest: Option<f32> = None;
        for part in split_top_level(inner, ',') {
            let value = part
                .rsplit_once('=')
                .map(|(_, value)| value)
                .unwrap_or(&part);
            if let Some(dp) = compose_dp(value) {
                smallest = Some(match smallest {
                    Some(current) => current.min(dp),
                    None => dp,
                });
            }
        }
        if smallest.map(|dp| dp < MIN_TOUCH_TARGET_DP).unwrap_or(false) {
            return Some(modifier.clone());
        }
    }
    None
}

/// Numeric part of a Compose `40.dp` dimension.
fn compose_dp(value: &str) -> Option<f32> {
    let value = value.trim();
    let value = value.strip_suffix("dp")?.trim();
    let value = value.strip_suffix('.').unwrap_or(value);
    value.trim().parse().ok()
}

/// Whether the node reacts to taps: a Button always does, other nodes need a
/// `clickable` modifier.
fn is_clickable_node(node: &SemanticsNode) -> bool {
    node.tag == "Button"
        || node
            .modifiers
            .iter()
            .any(|modifier| modifier == "clickable" || modifier.starts_with("clickable("))
}

/// Whether the node has a non-blank content description.
fn has_description(node: &SemanticsNode) -> bool {
    node.content_description
        .as_deref()
        .map(|description| !description.trim().is_empty())
        .unwrap_or(false)
}

/// Whether the node has a non-blank text or content description.
fn has_label(node: &SemanticsNode) -> bool {
    has_description(node)
        || node
            .text
            .as_deref()
            .map(|text| !text.trim().is_empty())
            .unwrap_or(false)
}

/// Build one issue for a tree node at `line` (0 = no editor position).
fn tree_issue(
    severity: &str,
    rule: &str,
    message: String,
    node: &SemanticsNode,
    line: usize,
) -> Issue {
    Issue {
        severity: severity.to_string(),
        rule: rule.to_string(),
        message,
        element: node.tag.clone(),
        line,
    }
}

/// Split `text` at `separator` outside strings, comments and nested brackets.
fn split_top_level(text: &str, separator: char) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut depth = 0usize;
    let mut index = 0;

    while index < chars.len() {
        match chars[index] {
            '"' => {
                let end = skip_string(&chars, index);
                current.extend(&chars[index..end]);
                index = end;
                continue;
            }
            '\'' => {
                let end = skip_char_literal(&chars, index);
                current.extend(&chars[index..end]);
                index = end;
                continue;
            }
            '/' if chars.get(index + 1) == Some(&'/') => {
                while index < chars.len() && chars[index] != '\n' {
                    index += 1;
                }
                continue;
            }
            ch @ ('(' | '{' | '[') => {
                depth += 1;
                current.push(ch);
            }
            ch @ (')' | '}' | ']') => {
                depth = depth.saturating_sub(1);
                current.push(ch);
            }
            ch if ch == separator && depth == 0 => {
                parts.push(current.trim().to_string());
                current.clear();
            }
            ch => current.push(ch),
        }
        index += 1;
    }

    if !current.trim().is_empty() {
        parts.push(current.trim().to_string());
    }
    parts.retain(|part| !part.is_empty());
    parts
}

/// `name = value` split of one argument, when the left side is an identifier.
fn named_arg(part: &str) -> Option<(&str, &str)> {
    let (name, value) = part.split_once('=')?;
    let name = name.trim();
    if name.is_empty() || !name.chars().all(|ch| ch.is_alphanumeric() || ch == '_') {
        return None;
    }
    Some((name, value))
}

/// Readable label of the named argument `key`.
fn named_label(parts: &[String], key: &str) -> Option<String> {
    parts.iter().find_map(|part| {
        let (name, value) = named_arg(part)?;
        if name == key {
            label_expression(value)
        } else {
            None
        }
    })
}

/// First positional argument that has a readable label.
fn positional_label(parts: &[String]) -> Option<String> {
    parts
        .iter()
        .filter(|part| named_arg(part).is_none())
        .find_map(|part| label_expression(part))
}

/// Text of the first nested `Text(...)` call in a lambda body.
fn nested_text(region: &str) -> Option<String> {
    let chars: Vec<char> = region.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        match chars[index] {
            '"' => {
                index = skip_string(&chars, index);
                continue;
            }
            '\'' => {
                index = skip_char_literal(&chars, index);
                continue;
            }
            _ => {}
        }
        if !is_ident_start(chars[index]) {
            index += 1;
            continue;
        }
        let start = index;
        while index < chars.len() && is_ident_char(chars[index]) {
            index += 1;
        }
        let name: String = chars[start..index].iter().collect();
        if name != "Text" {
            continue;
        }
        let mut open = index;
        while open < chars.len() && chars[open].is_whitespace() {
            open += 1;
        }
        if chars.get(open) != Some(&'(') {
            continue;
        }
        if let Some(close) = matching_delimiter(&chars, open) {
            let args: String = chars[open + 1..close].iter().collect();
            let parts = split_top_level(&args, ',');
            if let Some(text) = positional_label(&parts).or_else(|| named_label(&parts, "text")) {
                return Some(text);
            }
            index = close + 1;
        }
    }
    None
}

/// Literal content description found in `text`, either as
/// `contentDescription = "..."` or as a `contentDescription("...")` modifier.
fn description_in(text: &str) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        match chars[index] {
            '"' => {
                index = skip_string(&chars, index);
                continue;
            }
            '\'' => {
                index = skip_char_literal(&chars, index);
                continue;
            }
            _ => {}
        }
        if !is_ident_start(chars[index]) {
            index += 1;
            continue;
        }
        let start = index;
        while index < chars.len() && is_ident_char(chars[index]) {
            index += 1;
        }
        let name: String = chars[start..index].iter().collect();
        if name != "contentDescription" {
            continue;
        }
        let mut cursor = index;
        while cursor < chars.len() && chars[cursor].is_whitespace() {
            cursor += 1;
        }
        let found = match chars.get(cursor) {
            Some('=') => {
                let rest: String = chars[cursor + 1..].iter().collect();
                description_value(&first_expression(&rest))
            }
            Some('(') => matching_delimiter(&chars, cursor).and_then(|close| {
                let inner: String = chars[cursor + 1..close].iter().collect();
                let parts = split_top_level(&inner, ',');
                parts.first().and_then(|part| description_value(part))
            }),
            _ => None,
        };
        if found.is_some() {
            return found;
        }
    }
    None
}

/// First expression after `=`, stopping at a top-level comma or closer.
fn first_expression(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut depth = 0usize;
    let mut index = 0;
    while index < chars.len() {
        match chars[index] {
            '"' => {
                let end = skip_string(&chars, index);
                out.extend(&chars[index..end]);
                index = end;
                continue;
            }
            ch @ ('(' | '{' | '[') => {
                depth += 1;
                out.push(ch);
            }
            ch @ (')' | '}' | ']') => {
                if depth == 0 {
                    break;
                }
                depth -= 1;
                out.push(ch);
            }
            ',' if depth == 0 => break,
            ch => out.push(ch),
        }
        index += 1;
    }
    out.trim().to_string()
}

/// The literal string when `expr` is exactly one string literal.
fn as_string_literal(expr: &str) -> Option<String> {
    let trimmed = expr.trim();
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.first() != Some(&'"') {
        return None;
    }
    let end = skip_string(&chars, 0);
    if end == 0 || end > chars.len() || chars[end - 1] != '"' {
        return None;
    }
    if chars[end..].iter().any(|ch| !ch.is_whitespace()) {
        return None;
    }
    if chars.len() >= 6 && chars[1] == '"' && chars[2] == '"' && chars[end - 3] == '"' {
        return Some(chars[3..end - 3].iter().collect());
    }
    let raw: String = chars[1..end - 1].iter().collect();
    Some(unescape(&raw))
}

/// Resolve the common Kotlin string escapes.
fn unescape(raw: &str) -> String {
    let mut out = String::new();
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('"') => out.push('"'),
            Some('\\') => out.push('\\'),
            Some('$') => out.push('$'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// Index just past a string literal starting at `start`, handling escapes and
/// triple-quoted strings.
fn skip_string(chars: &[char], start: usize) -> usize {
    if chars[start..].starts_with(&['"', '"', '"']) {
        let mut index = start + 3;
        while index < chars.len() {
            if chars[index..].starts_with(&['"', '"', '"']) {
                return index + 3;
            }
            index += 1;
        }
        return chars.len();
    }
    let mut index = start + 1;
    while index < chars.len() {
        match chars[index] {
            '\\' => index += 2,
            '"' => return index + 1,
            _ => index += 1,
        }
    }
    chars.len()
}

/// Index just past a Kotlin character literal starting at `start`.
fn skip_char_literal(chars: &[char], start: usize) -> usize {
    let mut index = start + 1;
    while index < chars.len() {
        match chars[index] {
            '\\' => index += 2,
            '\'' => return index + 1,
            '\n' => return index,
            _ => index += 1,
        }
    }
    chars.len()
}

/// Index of the bracket matching the opener at `open`, skipping strings,
/// character literals and comments.
fn matching_delimiter(chars: &[char], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut index = open;
    while index < chars.len() {
        match chars[index] {
            '"' => {
                index = skip_string(chars, index);
                continue;
            }
            '\'' => {
                index = skip_char_literal(chars, index);
                continue;
            }
            '/' if chars.get(index + 1) == Some(&'/') => {
                while index < chars.len() && chars[index] != '\n' {
                    index += 1;
                }
                continue;
            }
            '/' if chars.get(index + 1) == Some(&'*') => {
                index += 2;
                while index < chars.len()
                    && !(chars[index] == '*' && chars.get(index + 1) == Some(&'/'))
                {
                    index += 1;
                }
                index += 2;
                continue;
            }
            '(' | '{' | '[' => depth += 1,
            ')' | '}' | ']' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
        index += 1;
    }
    None
}

fn is_ident_start(ch: char) -> bool {
    ch.is_alphabetic() || ch == '_'
}

fn is_ident_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// One start tag in document order, with its 1-based source line.
#[derive(Debug)]
struct StartTag {
    name: String,
    attributes: Vec<(String, String)>,
    line: usize,
}

/// Scan `xml` once and collect every start tag.
///
/// Comments are skipped as a unit because they may contain `>` or even fake
/// tags. Attribute parsing is quote-aware; line numbers advance on `\n`, which
/// also covers CRLF input because the `\r` is just an ordinary character.
fn start_tags(xml: &str) -> Vec<StartTag> {
    let chars: Vec<char> = xml.chars().collect();
    let mut tags = Vec::new();
    let mut index = 0;
    let mut line = 1;

    while index < chars.len() {
        if chars[index] != '<' {
            if chars[index] == '\n' {
                line += 1;
            }
            index += 1;
            continue;
        }

        match chars.get(index + 1).copied() {
            Some('!') => {
                if chars[index..].starts_with(&['<', '!', '-', '-']) {
                    index += 4;
                    while index < chars.len() {
                        if chars[index] == '\n' {
                            line += 1;
                        }
                        if chars[index] == '-'
                            && chars.get(index + 1) == Some(&'-')
                            && chars.get(index + 2) == Some(&'>')
                        {
                            index += 3;
                            break;
                        }
                        index += 1;
                    }
                } else {
                    index = skip_tag_end(&chars, index, &mut line);
                }
            }
            Some('?') | Some('/') => {
                index = skip_tag_end(&chars, index, &mut line);
            }
            _ => {
                let tag_line = line;
                let mut cursor = index + 1;
                let mut name = String::new();
                while cursor < chars.len()
                    && !chars[cursor].is_whitespace()
                    && !matches!(chars[cursor], '>' | '/')
                {
                    name.push(chars[cursor]);
                    cursor += 1;
                }

                let mut attributes = Vec::new();
                while cursor < chars.len() {
                    while cursor < chars.len() && chars[cursor].is_whitespace() {
                        if chars[cursor] == '\n' {
                            line += 1;
                        }
                        cursor += 1;
                    }
                    if cursor >= chars.len() {
                        break;
                    }
                    if chars[cursor] == '>' {
                        cursor += 1;
                        break;
                    }
                    if chars[cursor] == '/' {
                        cursor += 1;
                        if chars.get(cursor) == Some(&'>') {
                            cursor += 1;
                        }
                        break;
                    }

                    let mut attribute = String::new();
                    while cursor < chars.len()
                        && !chars[cursor].is_whitespace()
                        && !matches!(chars[cursor], '=' | '>' | '/')
                    {
                        attribute.push(chars[cursor]);
                        cursor += 1;
                    }
                    if attribute.is_empty() {
                        cursor += 1;
                        continue;
                    }

                    while cursor < chars.len() && chars[cursor].is_whitespace() {
                        if chars[cursor] == '\n' {
                            line += 1;
                        }
                        cursor += 1;
                    }

                    let mut value = String::new();
                    if chars.get(cursor) == Some(&'=') {
                        cursor += 1;
                        while cursor < chars.len() && chars[cursor].is_whitespace() {
                            if chars[cursor] == '\n' {
                                line += 1;
                            }
                            cursor += 1;
                        }
                        if let Some(quote) = chars
                            .get(cursor)
                            .copied()
                            .filter(|ch| *ch == '"' || *ch == '\'')
                        {
                            cursor += 1;
                            while cursor < chars.len() && chars[cursor] != quote {
                                if chars[cursor] == '\n' {
                                    line += 1;
                                }
                                value.push(chars[cursor]);
                                cursor += 1;
                            }
                            if cursor < chars.len() {
                                cursor += 1;
                            }
                        } else {
                            while cursor < chars.len()
                                && !chars[cursor].is_whitespace()
                                && !matches!(chars[cursor], '>' | '/')
                            {
                                value.push(chars[cursor]);
                                cursor += 1;
                            }
                        }
                    }
                    attributes.push((attribute, value));
                }

                if !name.is_empty() {
                    tags.push(StartTag {
                        name,
                        attributes,
                        line: tag_line,
                    });
                }
                index = cursor;
            }
        }
    }

    tags
}

/// Advance past the next `>`, counting newlines on the way.
fn skip_tag_end(chars: &[char], mut index: usize, line: &mut usize) -> usize {
    while index < chars.len() && chars[index] != '>' {
        if chars[index] == '\n' {
            *line += 1;
        }
        index += 1;
    }
    if index < chars.len() {
        index += 1;
    }
    index
}

/// Local part of a tag name: `android.widget.TextView` -> `TextView`.
fn local_name(tag: &str) -> &str {
    let name = tag.rsplit(':').next().unwrap_or(tag);
    name.rsplit('.').next().unwrap_or(name)
}

/// First attribute named `name`.
fn attr<'a>(tag: &'a StartTag, name: &str) -> Option<&'a str> {
    tag.attributes
        .iter()
        .find(|(attribute, _)| attribute == name)
        .map(|(_, value)| value.as_str())
}

/// Whether `name` exists with a non-blank value.
fn has_value(tag: &StartTag, name: &str) -> bool {
    attr(tag, name)
        .map(|value| !value.trim().is_empty())
        .unwrap_or(false)
}

/// Numeric part of an `sp` dimension, if the value is a literal size.
fn sp_value(value: &str) -> Option<f32> {
    value.trim().strip_suffix("sp")?.trim().parse().ok()
}

/// Numeric part of a `dp`/`dip` dimension, if the value is a literal size.
fn dp_value(value: &str) -> Option<f32> {
    let value = value.trim();
    let number = value
        .strip_suffix("dip")
        .or_else(|| value.strip_suffix("dp"))?;
    number.trim().parse().ok()
}

/// Whether the view handles taps through an onClick handler or clickable=true.
fn is_clickable(tag: &StartTag) -> bool {
    attr(tag, "android:onClick").is_some()
        || attr(tag, "android:clickable")
            .map(|value| value.eq_ignore_ascii_case("true"))
            .unwrap_or(false)
}

/// The first layout side that is known to be under the 48dp touch minimum.
fn small_touch_side(tag: &StartTag) -> Option<&'static str> {
    for side in ["android:layout_width", "android:layout_height"] {
        if let Some(dp) = attr(tag, side).and_then(dp_value) {
            if dp < MIN_TOUCH_TARGET_DP {
                return Some(side);
            }
        }
    }
    None
}

/// Resource key for an id, so `@+id/title` and `@id/title` collide.
fn id_key(id: &str) -> &str {
    id.strip_prefix("@+id/")
        .or_else(|| id.strip_prefix("@id/"))
        .unwrap_or(id)
}

/// Build one issue anchored at `tag`.
fn finding(severity: &str, rule: &str, message: String, tag: &StartTag) -> Issue {
    Issue {
        severity: severity.to_string(),
        rule: rule.to_string(),
        message,
        element: tag.name.clone(),
        line: tag.line,
    }
}

/// Number of findings with exactly `severity`.
fn count_severity(issues: &[Issue], severity: &str) -> usize {
    issues
        .iter()
        .filter(|issue| issue.severity == severity)
        .count()
}

/// `1 error` / `2 errors`, with `info` passing the same word twice.
fn plural(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(xml: &str) -> Vec<(String, String)> {
        check(xml)
            .into_iter()
            .map(|issue| (issue.severity, issue.rule))
            .collect()
    }

    fn sample_issue(severity: &str, rule: &str) -> Issue {
        Issue {
            severity: severity.to_string(),
            rule: rule.to_string(),
            message: String::new(),
            element: "View".to_string(),
            line: 1,
        }
    }

    #[test]
    fn missing_content_description_is_an_error() {
        let xml = r#"<LinearLayout xmlns:android="http://schemas.android.com/apk/res/android"
    android:layout_width="match_parent"
    android:layout_height="match_parent">
    <ImageView
        android:layout_width="48dp"
        android:layout_height="48dp" />
</LinearLayout>"#;
        let issues = check(xml);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].severity, "error");
        assert_eq!(issues[0].rule, "missing-content-description");
        assert_eq!(issues[0].element, "ImageView");
        assert_eq!(issues[0].line, 4);
        assert!(!is_clean(&issues));

        let described = r#"<ImageView
    android:layout_width="48dp"
    android:layout_height="48dp"
    android:contentDescription="@string/photo" />"#;
        assert!(check(described).is_empty());

        let tools = r#"<ImageButton
    android:layout_width="48dp"
    android:layout_height="48dp"
    tools:contentDescription="@string/photo" />"#;
        assert!(check(tools).is_empty());
    }

    #[test]
    fn edit_text_without_hint_or_input_type_warns() {
        let xml = r#"<EditText android:layout_width="match_parent" android:layout_height="wrap_content" />"#;
        assert_eq!(
            rules(xml),
            vec![("warning".to_string(), "edit-text-hint".to_string())]
        );

        let with_hint = r#"<EditText android:hint="@string/name" android:layout_width="match_parent" android:layout_height="wrap_content" />"#;
        assert!(check(with_hint).is_empty());

        let with_input = r#"<EditText android:inputType="text" android:layout_width="match_parent" android:layout_height="wrap_content" />"#;
        assert!(check(with_input).is_empty());
    }

    #[test]
    fn small_text_size_warns() {
        let xml = r#"<TextView android:textSize="11sp" android:layout_width="wrap_content" android:layout_height="wrap_content" />"#;
        assert_eq!(
            rules(xml),
            vec![("warning".to_string(), "small-text".to_string())]
        );

        let just_enough = r#"<TextView android:textSize="12sp" android:layout_width="wrap_content" android:layout_height="wrap_content" />"#;
        assert!(check(just_enough).is_empty());

        let reference = r#"<TextView android:textSize="@dimen/caption" android:layout_width="wrap_content" android:layout_height="wrap_content" />"#;
        assert!(check(reference).is_empty());
    }

    #[test]
    fn clickable_view_under_48dp_warns() {
        let xml = r#"<Button android:onClick="save" android:layout_width="40dp" android:layout_height="48dp" />"#;
        assert_eq!(
            rules(xml),
            vec![("warning".to_string(), "touch-target".to_string())]
        );

        let clickable = r#"<View android:clickable="true" android:layout_width="48dp" android:layout_height="47dp" />"#;
        assert_eq!(
            rules(clickable),
            vec![("warning".to_string(), "touch-target".to_string())]
        );

        let big_enough = r#"<Button android:onClick="save" android:layout_width="48dp" android:layout_height="48dp" />"#;
        assert!(check(big_enough).is_empty());

        let not_clickable = r#"<View android:clickable="false" android:layout_width="20dp" android:layout_height="20dp" />"#;
        assert!(check(not_clickable).is_empty());
    }

    #[test]
    fn duplicate_id_is_reported_on_the_later_element() {
        let xml = r#"<LinearLayout android:layout_width="match_parent" android:layout_height="match_parent">
    <TextView android:id="@+id/title" android:layout_width="wrap_content" android:layout_height="wrap_content" />
    <TextView android:id="@+id/title" android:layout_width="wrap_content" android:layout_height="wrap_content" />
</LinearLayout>"#;
        let issues = check(xml);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].severity, "error");
        assert_eq!(issues[0].rule, "duplicate-id");
        assert_eq!(issues[0].element, "TextView");
        assert_eq!(issues[0].line, 3);
    }

    #[test]
    fn missing_layout_size_is_an_error() {
        let xml = r#"<View android:layout_width="match_parent" />"#;
        let issues = check(xml);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].severity, "error");
        assert_eq!(issues[0].rule, "missing-layout-size");
        assert_eq!(issues[0].line, 1);

        let empty = r#"<View android:layout_width="" android:layout_height="48dp" />"#;
        assert_eq!(check(empty)[0].rule, "missing-layout-size");
    }

    #[test]
    fn hardcoded_text_is_info() {
        let xml = r#"<TextView android:text="Hello" android:layout_width="wrap_content" android:layout_height="wrap_content" />"#;
        assert_eq!(
            rules(xml),
            vec![("info".to_string(), "hardcoded-text".to_string())]
        );

        let reference = r#"<TextView android:text="@string/greeting" android:layout_width="wrap_content" android:layout_height="wrap_content" />"#;
        assert!(check(reference).is_empty());
    }

    #[test]
    fn clean_layout_has_no_issues() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<LinearLayout xmlns:android="http://schemas.android.com/apk/res/android"
    android:layout_width="match_parent"
    android:layout_height="match_parent">
    <TextView
        android:text="@string/title"
        android:layout_width="wrap_content"
        android:layout_height="wrap_content" />
    <ImageView
        android:contentDescription="@string/icon"
        android:layout_width="48dp"
        android:layout_height="48dp" />
    <EditText
        android:hint="@string/name"
        android:layout_width="match_parent"
        android:layout_height="wrap_content" />
</LinearLayout>"#;
        let issues = check(xml);
        assert!(issues.is_empty());
        assert!(is_clean(&issues));
    }

    #[test]
    fn summary_counts_each_severity() {
        let issues = vec![
            sample_issue("error", "e1"),
            sample_issue("error", "e2"),
            sample_issue("error", "e3"),
            sample_issue("warning", "w1"),
            sample_issue("warning", "w2"),
            sample_issue("info", "i1"),
        ];
        assert_eq!(summary(&issues), "3 errors, 2 warnings, 1 info");
        assert_eq!(summary(&[]), "0 errors, 0 warnings, 0 info");
    }

    #[test]
    fn by_severity_keeps_order_and_drops_empty_groups() {
        let issues = vec![
            sample_issue("warning", "w1"),
            sample_issue("error", "e1"),
            sample_issue("info", "i1"),
            sample_issue("error", "e2"),
        ];
        let grouped = by_severity(&issues);
        assert_eq!(grouped.len(), 3);
        assert_eq!(grouped[0].0, "error");
        assert_eq!(
            grouped[0]
                .1
                .iter()
                .map(|issue| issue.rule.as_str())
                .collect::<Vec<_>>(),
            vec!["e1", "e2"]
        );
        assert_eq!(grouped[1].0, "warning");
        assert_eq!(grouped[1].1[0].rule, "w1");
        assert_eq!(grouped[2].0, "info");
        assert_eq!(grouped[2].1[0].rule, "i1");

        let warnings = [sample_issue("warning", "w")];
        let only_warning = by_severity(&warnings);
        assert_eq!(only_warning.len(), 1);
        assert_eq!(only_warning[0].0, "warning");
    }

    #[test]
    fn comments_are_skipped() {
        let xml = r#"<!--
<ImageView />
<EditText />
-->
<View android:layout_width="48dp" android:layout_height="48dp" />"#;
        assert!(check(xml).is_empty());

        let after_comment = r#"<!-- note -->
<ImageView android:layout_width="48dp" android:layout_height="48dp" />"#;
        let issues = check(after_comment);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].line, 2);
    }
}

#[cfg(test)]
mod tree_tests {
    use super::*;

    #[test]
    fn parses_text_call_with_modifiers() {
        let source = r#"
            Text(
                "Hello",
                modifier = Modifier
                    .contentDescription("Greeting")
                    .clickable
                    .size(40.dp)
            )
        "#;
        let nodes = parse_compose_tree(source);
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].tag, "Text");
        assert_eq!(nodes[0].text.as_deref(), Some("Hello"));
        assert_eq!(nodes[0].content_description.as_deref(), Some("Greeting"));
        assert_eq!(
            nodes[0].modifiers,
            vec![
                "contentDescription(\"Greeting\")".to_string(),
                "clickable".to_string(),
                "size(40.dp)".to_string(),
            ]
        );
    }

    #[test]
    fn parses_button_text_from_trailing_lambda() {
        let source = r#"
            Button(onClick = { save() }, modifier = Modifier.size(48.dp)) {
                Text("Save")
            }
        "#;
        let nodes = parse_compose_tree(source);
        assert_eq!(nodes.len(), 2);
        assert_eq!(nodes[0].tag, "Button");
        assert_eq!(nodes[0].text.as_deref(), Some("Save"));
        assert_eq!(nodes[0].modifiers, vec!["size(48.dp)".to_string()]);
        assert_eq!(nodes[1].tag, "Text");
        assert_eq!(nodes[1].text.as_deref(), Some("Save"));
    }

    #[test]
    fn parses_image_and_icon_descriptions() {
        let source = r#"
            Image(painter = painterResource(R.drawable.photo), contentDescription = "Photo")
            Icon(Icons.Default.Close, contentDescription = "Close")
            Icon(Icons.Default.Home, contentDescription = null)
        "#;
        let nodes = parse_compose_tree(source);
        assert_eq!(nodes.len(), 3);
        assert_eq!(nodes[0].content_description.as_deref(), Some("Photo"));
        assert_eq!(nodes[1].content_description.as_deref(), Some("Close"));
        assert_eq!(nodes[2].content_description, None);
    }

    #[test]
    fn parses_text_field_value() {
        let nodes = parse_compose_tree(r#"TextField(value = "Ada", onValueChange = { })"#);
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].tag, "TextField");
        assert_eq!(nodes[0].text.as_deref(), Some("Ada"));
    }

    #[test]
    fn parses_qualified_composable_calls() {
        let nodes = parse_compose_tree(r#"androidx.compose.material3.Text("Qualified")"#);
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].tag, "Text");
        assert_eq!(nodes[0].text.as_deref(), Some("Qualified"));
    }

    #[test]
    fn ignores_calls_inside_strings_and_comments() {
        let source = r#"
            // Text("not a node")
            /* Icon(Icons.Default.Home) */
            val label = "Button(\"fake\")"
            Text("Real")
        "#;
        let nodes = parse_compose_tree(source);
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].text.as_deref(), Some("Real"));
    }

    #[test]
    fn flags_image_and_icon_without_description() {
        let nodes = parse_compose_tree(
            r#"
            Image(painter = p)
            Icon(Icons.Default.Home)
            Icon(Icons.Default.Add, contentDescription = "Add")
        "#,
        );
        let issues = check_tree(&nodes);
        assert_eq!(issues.len(), 2);
        assert!(issues
            .iter()
            .all(|issue| issue.rule == "missing-content-description"));
        assert!(issues.iter().all(|issue| issue.severity == "error"));
        assert_eq!(issues[0].element, "Image");
        assert_eq!(issues[1].element, "Icon");
        assert!(issues.iter().all(|issue| issue.line == 0));
    }

    #[test]
    fn flags_clickable_without_label() {
        let nodes = parse_compose_tree(r#"Button(onClick = { })"#);
        assert_eq!(nodes.len(), 1);
        let issues = check_tree(&nodes);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].rule, "clickable-without-label");
        assert_eq!(issues[0].severity, "error");

        let described = parse_compose_tree(
            r#"Button(onClick = { }, modifier = Modifier.contentDescription("Save"))"#,
        );
        assert!(check_tree(&described).is_empty());
    }

    #[test]
    fn flags_small_touch_target() {
        let nodes = parse_compose_tree(
            r#"
            Button(onClick = { }, modifier = Modifier.size(40.dp)) { Text("Save") }
            Button(onClick = { }, modifier = Modifier.size(48.dp)) { Text("Save") }
            Button(onClick = { }, modifier = Modifier.size(width = 40.dp, height = 56.dp)) { Text("Wide") }
        "#,
        );
        let issues = check_tree(&nodes);
        let touch: Vec<&Issue> = issues
            .iter()
            .filter(|issue| issue.rule == "touch-target")
            .collect();
        assert_eq!(touch.len(), 2);
        assert_eq!(touch[0].severity, "warning");
        assert!(touch[0].message.contains("size(40.dp)"));
        assert!(touch[1].message.contains("width = 40.dp"));
    }

    #[test]
    fn clean_tree_has_no_issues() {
        let nodes = parse_compose_tree(
            r#"
            Text("Title")
            Image(painter = p, contentDescription = "Photo")
            Icon(Icons.Default.Add, contentDescription = "Add")
            Button(onClick = { }, modifier = Modifier.size(48.dp)) { Text("Save") }
        "#,
        );
        assert!(check_tree(&nodes).is_empty());
        assert_eq!(
            summary_tree(&nodes),
            "5 nodes: 0 errors, 0 warnings, 0 info"
        );
    }

    #[test]
    fn summary_tree_counts_nodes_and_issues() {
        let nodes = parse_compose_tree(
            r#"
            Text("Title")
            Image(painter = p)
            Button(onClick = { })
        "#,
        );
        assert_eq!(
            summary_tree(&nodes),
            "3 nodes: 2 errors, 0 warnings, 0 info"
        );
        assert_eq!(summary_tree(&[]), "0 nodes: 0 errors, 0 warnings, 0 info");
    }

    #[test]
    fn located_parse_keeps_source_lines() {
        let source = "Text(\"One\")\n\nButton(onClick = { }) {\n    Text(\"Two\")\n}\n";
        let located = parse_compose_tree_located(source);
        assert_eq!(
            located.iter().map(|(line, _)| *line).collect::<Vec<_>>(),
            vec![1, 3, 4]
        );
        assert_eq!(
            parse_compose_tree(source),
            located
                .into_iter()
                .map(|(_, node)| node)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn string_resource_labels_are_kept_and_resolved_by_the_preview() {
        let source = r#"
            Text(stringResource(R.string.title))
            Image(painter = p, contentDescription = stringResource(R.string.photo))
        "#;
        let nodes = parse_compose_tree(source);
        assert_eq!(nodes[0].text.as_deref(), Some("@string/title"));
        assert_eq!(
            nodes[1].content_description.as_deref(),
            Some("@string/photo")
        );
        // A resource-backed description is not a missing one.
        assert!(check_tree(&nodes).is_empty());

        let resources = vec![
            ("title".to_string(), "Hello".to_string()),
            ("photo".to_string(), "Photo".to_string()),
        ];
        let config = PreviewConfig::default();
        assert!(check_preview(source, &resources, &config).is_empty());

        // Unresolved references are reported against the preview resources.
        let issues = check_preview(source, &[], &config);
        assert_eq!(issues.len(), 2);
        assert!(issues.iter().all(|issue| issue.rule == "missing-resource"));
        assert_eq!(issues[0].line, 2);
    }

    #[test]
    fn unreadable_labels_are_not_reported_missing() {
        let nodes = parse_compose_tree("Button(onClick = { }) { Text(title) }");
        assert!(!check_tree(&nodes)
            .iter()
            .any(|issue| issue.rule == "clickable-without-label"));

        // An explicit null description is still a real finding.
        let nulled = parse_compose_tree(r#"Icon(Icons.Default.Close, contentDescription = null)"#);
        assert!(check_tree(&nulled)
            .iter()
            .any(|issue| issue.rule == "missing-content-description"));
    }

    #[test]
    fn preview_applies_font_scale_and_surface_size() {
        let small = r#"Text("Tiny", modifier = Modifier.fontSize(10.sp))"#;
        let config = PreviewConfig::default();
        let issues = check_preview(small, &[], &config);
        assert!(issues.iter().any(|issue| issue.rule == "small-text"));
        assert_eq!(issues[0].line, 1);

        // A larger font scale makes 10sp readable, so the finding goes away.
        let scaled = PreviewConfig {
            font_scale: 1.5,
            ..PreviewConfig::default()
        };
        assert!(!check_preview(small, &[], &scaled)
            .iter()
            .any(|issue| issue.rule == "small-text"));

        // A fixed width wider than the surface cannot fit the preview.
        let wide = "Button(onClick = { }, modifier = Modifier.width(400.dp)) { Text(\"Save\") }";
        assert!(check_preview(wide, &[], &config)
            .iter()
            .any(|issue| issue.rule == "widget-too-large"));
    }
}
