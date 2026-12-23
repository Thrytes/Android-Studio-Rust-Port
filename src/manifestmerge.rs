//! Merged-manifest inspection for the Android tool window.
//!
//! A variant's final manifest is the app manifest merged with every library
//! manifest, highest priority first. Debugging that merge needs two answers:
//! what the final document contains, and which manifest contributed each
//! attribute.
//!
//! Every definition of an attribute is kept in the merged tree, winner first.
//! That history is what `origins` and `conflicts` read; `to_xml` renders only
//! the first definition of each attribute, which is the one that won.
//!
//! This module is std-only and self-contained so it can be compiled and tested
//! on its own (`rustc --test src/manifestmerge.rs`).

const INDENT: &str = "    ";

/// One attribute definition and the manifest that contributed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attribute {
    pub name: String,
    pub value: String,
    pub origin: String,
}

/// A merged element.
///
/// `attributes` keeps every definition in priority order: the winner first,
/// then the definitions it shadowed. `children` are already merged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Element {
    pub tag: String,
    pub attributes: Vec<Attribute>,
    pub children: Vec<Element>,
}

/// Merge manifests given in priority order (first wins) into one tree.
///
/// The result always has a `manifest` root. Element identity is the tag plus
/// `android:name`, so two activities with different names stay separate while
/// their shared `application` parent is merged.
pub fn merge(manifests: &[(String, &str)]) -> Element {
    let mut root = Element {
        tag: "manifest".to_string(),
        attributes: Vec::new(),
        children: Vec::new(),
    };
    for (path, xml) in manifests {
        if let Some(parsed) = parse_manifest(path, xml) {
            merge_element(&mut root, parsed);
        }
    }
    root
}

/// Render the merged manifest as pretty-printed XML.
///
/// Four-space indentation, attributes in stored order, and self-closing tags
/// when an element has no children. `tools:` attributes are merge directives,
/// not part of the final manifest, so they are hidden.
pub fn to_xml(element: &Element) -> String {
    let mut out = String::new();
    write_element(element, 0, &mut out);
    out
}

/// Every manifest path that defined `attribute` on this element or below.
///
/// Paths are de-duplicated and kept in merge order: within one element the
/// winner comes first, then the definitions it shadowed.
pub fn origins(element: &Element, attribute: &str) -> Vec<String> {
    let mut out = Vec::new();
    collect_origins(element, attribute, &mut out);
    out
}

/// Attributes that were defined with more than one value.
///
/// Returns the path-qualified attribute name (`activity:android:label`) and
/// the distinct values in the order they were seen. Elements are walked
/// depth-first, so the qualification stays unique when the same tag appears in
/// different branches.
pub fn conflicts(element: &Element) -> Vec<(String, Vec<String>)> {
    let mut out = Vec::new();
    collect_conflicts(element, "", &mut out);
    out
}

/// Every element with this tag, depth-first from `element`.
pub fn find<'a>(element: &'a Element, tag: &str) -> Vec<&'a Element> {
    let mut out = Vec::new();
    collect_find(element, tag, &mut out);
    out
}

/// Per manifest, how many elements and attributes it defines.
///
/// The count is taken from the manifest as parsed, before merging, so it shows
/// how much each library contributed to the merge. Duplicate paths are summed
/// and the result is sorted by path.
pub fn library_origins(manifests: &[(String, &str)]) -> Vec<(String, usize)> {
    let mut out: Vec<(String, usize)> = Vec::new();
    for (path, xml) in manifests {
        let count = parse_manifest(path, xml)
            .map(|root| count_elements_and_attributes(&root))
            .unwrap_or(0);
        match out.iter_mut().find(|(existing, _)| existing == path) {
            Some(entry) => entry.1 += count,
            None => out.push((path.clone(), count)),
        }
    }
    out.sort();
    out
}

/// The final merged manifest as XML.
///
/// This is the merge result an AGP build would inspect: `merge` resolves the
/// tree, `to_xml` renders the winning definition of each attribute and drops
/// `tools:` merge directives.
pub fn final_merge_result(manifests: &[(String, &str)]) -> String {
    to_xml(&merge(manifests))
}

/// Parse AGP's `manifest-merger-blame-*.txt` report into the same tree.
///
/// The blame file is the final merged manifest where every line is prefixed
/// with its line number and some lines are followed by `line-->origin`
/// annotations. Attribute origins come from those annotations: the line that
/// defines the attribute first, then the element's start line, then `path`.
/// The result feeds `origins`, `conflicts`, `attribute_origin_trail` and the
/// Merged Manifest dialog with the real AGP merge instead of a local assembly.
pub fn parse_blame(path: &str, text: &str) -> Option<Element> {
    let mut xml = String::with_capacity(text.len());
    // Stripped XML byte offset -> the line number the report printed.
    let mut line_starts: Vec<(usize, usize)> = Vec::new();
    // Line number -> origins blamed on it, in report order.
    let mut origins: Vec<(usize, Vec<String>)> = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        let digits = raw.len() - raw.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let (number, rest) = if digits == 0 {
            (index + 1, raw)
        } else {
            match raw[..digits].parse() {
                Ok(number) => (number, &raw[digits..]),
                Err(_) => (index + 1, raw),
            }
        };
        if let Some(origin) = rest.strip_prefix("-->") {
            let origin = origin.trim();
            let list = match origins.iter_mut().find(|(line, _)| *line == number) {
                Some((_, list)) => list,
                None => {
                    origins.push((number, Vec::new()));
                    &mut origins.last_mut().expect("just pushed").1
                }
            };
            if !origin.is_empty() && !list.iter().any(|known| known == origin) {
                list.push(origin.to_string());
            }
            continue;
        }
        line_starts.push((xml.len(), number));
        xml.push_str(rest);
        xml.push('\n');
    }
    parse_with_origins(&xml, |tag_start, attribute_offset, _name| {
        blame_origin(&origins, &line_starts, attribute_offset)
            .or_else(|| blame_origin(&origins, &line_starts, tag_start))
            .unwrap_or_else(|| path.to_string())
    })
}

/// Trace `attribute` along `path` and report every element that defines it.
///
/// `path` uses the same colon-qualified tags as `conflicts`
/// (`manifest:application:activity`). A relative path is accepted too:
/// `application:activity` finds the same elements. An empty path walks the
/// whole tree. Each line is `qualified:attribute <- origin, origin`, winner
/// first, with duplicate origins collapsed.
pub fn attribute_origin_trail(merged: &Element, attribute: &str, path: &str) -> Vec<String> {
    let components: Vec<&str> = path.split(':').filter(|part| !part.is_empty()).collect();
    let mut out = Vec::new();
    collect_origin_trail(merged, attribute, &components, "", &mut out);
    out
}

/// One-line summary of a merge: manifests, merged elements and conflicts.
///
/// `2 manifest(s), 24 element(s), 8 conflict(s)`.
pub fn summary_with_libraries(manifests: &[(String, &str)]) -> String {
    let merged = merge(manifests);
    format!(
        "{} manifest(s), {} element(s), {} conflict(s)",
        manifests.len(),
        count_elements(&merged),
        conflicts(&merged).len()
    )
}

fn collect_find<'a>(element: &'a Element, tag: &str, out: &mut Vec<&'a Element>) {
    if element.tag == tag {
        out.push(element);
    }
    for child in &element.children {
        collect_find(child, tag, out);
    }
}

fn collect_origin_trail(
    element: &Element,
    attribute: &str,
    components: &[&str],
    prefix: &str,
    out: &mut Vec<String>,
) {
    let qualified = if prefix.is_empty() {
        element.tag.clone()
    } else {
        format!("{prefix}:{}", element.tag)
    };

    // An empty path means "everything below here".
    if components.is_empty() {
        push_origin_line(element, attribute, &qualified, out);
        for child in &element.children {
            collect_origin_trail(child, attribute, components, &qualified, out);
        }
        return;
    }

    if element.tag == components[0] {
        push_origin_line(element, attribute, &qualified, out);
        if components.len() == 1 {
            return;
        }
        for child in &element.children {
            collect_origin_trail(child, attribute, &components[1..], &qualified, out);
        }
        return;
    }

    // The path may start below this element, so keep looking with the full
    // component list instead of consuming one.
    for child in &element.children {
        collect_origin_trail(child, attribute, components, &qualified, out);
    }
}

fn push_origin_line(element: &Element, attribute: &str, qualified: &str, out: &mut Vec<String>) {
    let mut origins: Vec<&str> = Vec::new();
    for candidate in &element.attributes {
        if candidate.name == attribute && !origins.contains(&candidate.origin.as_str()) {
            origins.push(&candidate.origin);
        }
    }
    if !origins.is_empty() {
        out.push(format!("{qualified}:{attribute} <- {}", origins.join(", ")));
    }
}

fn count_elements(element: &Element) -> usize {
    let children: usize = element.children.iter().map(count_elements).sum();
    1 + children
}

fn count_elements_and_attributes(element: &Element) -> usize {
    let children: usize = element
        .children
        .iter()
        .map(count_elements_and_attributes)
        .sum();
    1 + element.attributes.len() + children
}

fn collect_origins(element: &Element, attribute: &str, out: &mut Vec<String>) {
    for candidate in &element.attributes {
        if candidate.name == attribute && !out.contains(&candidate.origin) {
            out.push(candidate.origin.clone());
        }
    }
    // A conflicting definition can sit on a nested element, so the trace has
    // to follow the whole subtree, not just this element.
    for child in &element.children {
        collect_origins(child, attribute, out);
    }
}

fn collect_conflicts(element: &Element, prefix: &str, out: &mut Vec<(String, Vec<String>)>) {
    let path = if prefix.is_empty() {
        element.tag.clone()
    } else {
        format!("{prefix}:{}", element.tag)
    };

    // Attribute names in first-seen order, then the distinct values for each.
    let mut names: Vec<&str> = Vec::new();
    for attribute in &element.attributes {
        if !names.contains(&attribute.name.as_str()) {
            names.push(&attribute.name);
        }
    }
    for name in names {
        let mut values: Vec<String> = Vec::new();
        for attribute in &element.attributes {
            if attribute.name == name && !values.contains(&attribute.value) {
                values.push(attribute.value.clone());
            }
        }
        if values.len() > 1 {
            out.push((format!("{path}:{name}"), values));
        }
    }

    for child in &element.children {
        collect_conflicts(child, &path, out);
    }
}

/// Append one element, its attributes and its children to `out`.
fn write_element(element: &Element, depth: usize, out: &mut String) {
    let indent = INDENT.repeat(depth);
    // Newline before every line except the first keeps the final document free
    // of a trailing blank line.
    if !out.is_empty() {
        out.push('\n');
    }
    out.push_str(&indent);
    out.push('<');
    out.push_str(&element.tag);

    // The history behind an attribute is only for tracing; a document can
    // carry one definition per name, and merge directives are not rendered.
    let mut seen: Vec<&str> = Vec::new();
    for attribute in &element.attributes {
        if attribute.name.starts_with("tools:") || seen.contains(&attribute.name.as_str()) {
            continue;
        }
        seen.push(&attribute.name);
        out.push(' ');
        out.push_str(&attribute.name);
        out.push_str("=\"");
        out.push_str(&escape(&attribute.value));
        out.push('"');
    }

    if element.children.is_empty() {
        out.push_str(" />");
        return;
    }

    out.push('>');
    for child in &element.children {
        write_element(child, depth + 1, out);
    }
    out.push('\n');
    out.push_str(&indent);
    out.push_str("</");
    out.push_str(&element.tag);
    out.push('>');
}

/// Escape a value for a double-quoted XML attribute.
fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            other => out.push(other),
        }
    }
    out
}

/// Merge one parsed manifest into an already merged element.
fn merge_element(target: &mut Element, incoming: Element) {
    // tools:replace is a directive of the manifest being merged, so read it
    // before its attributes are moved into the target.
    let replace = replace_names(&incoming);
    for attribute in incoming.attributes {
        merge_attribute(target, attribute, &replace);
    }

    for child in incoming.children {
        if let Some(existing) = target
            .children
            .iter_mut()
            .find(|existing| same_identity(existing, &child))
        {
            merge_element(existing, child);
        } else {
            target.children.push(child);
        }
    }
}

/// Attribute names listed by every `tools:replace` on this element.
fn replace_names(element: &Element) -> Vec<String> {
    element
        .attributes
        .iter()
        .filter(|attribute| attribute.name == "tools:replace")
        .flat_map(|attribute| attribute.value.split(','))
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect()
}

/// Merge one attribute definition into the target.
///
/// The first definition wins. Later definitions are kept behind the winner so
/// `origins` and `conflicts` can still see them. A forced replacement (from
/// `tools:replace`) promotes the later definition to winner and demotes the
/// old one to history.
fn merge_attribute(target: &mut Element, incoming: Attribute, replace: &[String]) {
    let forced = replace.iter().any(|name| name == &incoming.name);
    match target
        .attributes
        .iter()
        .position(|attribute| attribute.name == incoming.name)
    {
        Some(index) if forced => {
            let old = std::mem::replace(&mut target.attributes[index], incoming);
            target.attributes.push(old);
        }
        // Not forced: the definition is shadowed but stays traceable.
        Some(_) => target.attributes.push(incoming),
        None => target.attributes.push(incoming),
    }
}

/// Element identity: tag plus `android:name` when the element has one.
fn same_identity(left: &Element, right: &Element) -> bool {
    left.tag == right.tag && name_attribute(left) == name_attribute(right)
}

fn name_attribute(element: &Element) -> Option<&str> {
    element
        .attributes
        .iter()
        .find(|attribute| attribute.name == "android:name")
        .map(|attribute| attribute.value.as_str())
}

/// Parse one manifest into a tree, tagging every attribute with `path`.
fn parse_manifest(path: &str, xml: &str) -> Option<Element> {
    parse_with_origins(xml, |_, _, _| path.to_string())
}

/// Parse one manifest into a tree, asking `origin` for each attribute's origin.
///
/// `origin` receives the byte offsets of the start tag and of the attribute
/// name (both relative to `xml`) plus the attribute name. This is deliberately
/// a scanner, not a full XML parser: manifests only need start tags,
/// attributes, the element stack and comments to be understood.
fn parse_with_origins(
    xml: &str,
    mut origin: impl FnMut(usize, usize, &str) -> String,
) -> Option<Element> {
    let mut root: Option<Element> = None;
    let mut stack: Vec<Element> = Vec::new();
    let mut pos = 0;

    while pos < xml.len() {
        let Some(offset) = xml[pos..].find('<') else {
            break;
        };
        pos += offset;
        let rest = &xml[pos..];

        // Comments and declarations may contain `>` or even tag-like text, so
        // consume the whole construct before looking for the next element.
        if rest.starts_with("<!--") {
            let Some(end) = rest.find("-->") else { break };
            pos += end + 3;
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            let Some(end) = rest.find("]]>") else { break };
            pos += end + 3;
            continue;
        }
        if rest.starts_with("<?") {
            let Some(end) = rest.find("?>") else { break };
            pos += end + 2;
            continue;
        }
        if rest.starts_with("<!") {
            let Some(end) = find_doctype_end(rest) else {
                break;
            };
            pos += end;
            continue;
        }

        let Some(end) = find_tag_end(rest) else { break };
        let raw = &rest[..end];
        let tag_start = pos;
        pos += end;

        if raw.starts_with("</") {
            // Tolerant: pop one frame whatever the closing name says. A
            // half-typed manifest should still show what was parsed.
            if let Some(element) = stack.pop() {
                attach(&mut root, &mut stack, element);
            }
            continue;
        }

        let body = &raw[1..raw.len() - 1];
        let (tag, attributes, self_closing) = parse_start_tag(body);
        if tag.is_empty() {
            continue;
        }
        let element = Element {
            tag,
            attributes: attributes
                .into_iter()
                .map(|(name, value, offset)| Attribute {
                    origin: origin(tag_start, tag_start + 1 + offset, &name),
                    name,
                    value,
                })
                .collect(),
            children: Vec::new(),
        };
        if self_closing {
            attach(&mut root, &mut stack, element);
        } else {
            stack.push(element);
        }
    }

    // A truncated manifest leaves frames open; close them innermost first so
    // partial merges still show what was parsed.
    while let Some(element) = stack.pop() {
        attach(&mut root, &mut stack, element);
    }
    root
}

/// Attach a finished element to its parent, or make it the root.
fn attach(root: &mut Option<Element>, stack: &mut [Element], element: Element) {
    if let Some(parent) = stack.last_mut() {
        parent.children.push(element);
    } else if root.is_none() {
        *root = Some(element);
    }
}

/// Split a start-tag body into name, attributes and the self-closing flag.
///
/// Attribute offsets are byte positions of the attribute names inside `body`.
fn parse_start_tag(body: &str) -> (String, Vec<(String, String, usize)>, bool) {
    let trimmed = body.trim();
    let leading = body.len() - body.trim_start().len();
    let (body, self_closing) = match trimmed.strip_suffix('/') {
        Some(rest) => (rest.trim_end(), true),
        None => (trimmed, false),
    };
    let name_end = body.find(char::is_whitespace).unwrap_or(body.len());
    let tag = body[..name_end].to_string();
    let attributes = parse_attributes_at(&body[name_end..])
        .into_iter()
        .map(|(name, value, offset)| (name, value, leading + name_end + offset))
        .collect();
    (tag, attributes, self_closing)
}

/// Scan `name="value"` pairs, accepting single or double quotes.
///
/// Each entry also carries the byte offset of its name in `rest`, which the
/// blame parser needs to know which source line defined the attribute.
fn parse_attributes_at(mut rest: &str) -> Vec<(String, String, usize)> {
    let mut out = Vec::new();
    let mut position = 0usize;
    loop {
        let trimmed = rest.trim_start();
        position += rest.len() - trimmed.len();
        rest = trimmed;
        if rest.is_empty() {
            break;
        }

        let name_end = rest
            .find(|c: char| c.is_whitespace() || c == '=')
            .unwrap_or(rest.len());
        if name_end == 0 {
            // A stray `=` has no attribute name; consume it so malformed input
            // cannot spin this loop forever.
            rest = &rest[1..];
            position += 1;
            continue;
        }
        let name = &rest[..name_end];
        let name_position = position;
        rest = &rest[name_end..];
        position += name_end;

        let trimmed = rest.trim_start();
        position += rest.len() - trimmed.len();
        rest = trimmed;

        let Some(after_eq) = rest.strip_prefix('=') else {
            // Boolean attribute: XML wants a value, but tolerate it.
            out.push((name.to_string(), String::new(), name_position));
            continue;
        };
        rest = after_eq;
        position += 1;

        let trimmed = rest.trim_start();
        position += rest.len() - trimmed.len();
        rest = trimmed;

        match rest.chars().next() {
            Some(quote @ ('"' | '\'')) => {
                let after_quote = &rest[quote.len_utf8()..];
                match after_quote.find(quote) {
                    Some(end) => {
                        out.push((
                            name.to_string(),
                            after_quote[..end].to_string(),
                            name_position,
                        ));
                        rest = &after_quote[end + quote.len_utf8()..];
                        position += quote.len_utf8() + end + quote.len_utf8();
                    }
                    None => {
                        // Unterminated value: keep the text and stop.
                        out.push((name.to_string(), after_quote.to_string(), name_position));
                        break;
                    }
                }
            }
            Some(_) => {
                // Unquoted value, not valid XML but easy to tolerate.
                let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
                out.push((name.to_string(), rest[..end].to_string(), name_position));
                rest = &rest[end..];
                position += end;
            }
            None => break,
        }
    }
    out
}

/// Find the closing `>` of a tag, ignoring `>` inside quoted attributes.
fn find_tag_end(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut quote = None;

    for (index, &byte) in bytes.iter().enumerate().skip(1) {
        match quote {
            Some(q) if byte == q => quote = None,
            Some(_) => {}
            None => match byte {
                b'\'' | b'"' => quote = Some(byte),
                b'>' => return Some(index + 1),
                _ => {}
            },
        }
    }
    None
}

/// Find the end of `<!...>`, allowing a DOCTYPE internal subset to contain `>`.
fn find_doctype_end(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut quote = None;
    let mut brackets = 0usize;

    for (index, &byte) in bytes.iter().enumerate().skip(2) {
        match quote {
            Some(q) if byte == q => quote = None,
            Some(_) => {}
            None => match byte {
                b'\'' | b'"' => quote = Some(byte),
                b'[' => brackets += 1,
                b']' => brackets = brackets.saturating_sub(1),
                b'>' if brackets == 0 => return Some(index + 1),
                _ => {}
            },
        }
    }
    None
}

/// Printed line number for a byte offset in the stripped blame XML.
fn line_at(starts: &[(usize, usize)], offset: usize) -> usize {
    match starts.binary_search_by_key(&offset, |(start, _)| *start) {
        Ok(index) => starts[index].1,
        Err(0) => starts.first().map(|(_, line)| *line).unwrap_or(0),
        Err(index) => starts[index - 1].1,
    }
}

/// Joined origins blamed on the line at `offset`, if the report has any.
fn blame_origin(
    origins: &[(usize, Vec<String>)],
    starts: &[(usize, usize)],
    offset: usize,
) -> Option<String> {
    let line = line_at(starts, offset);
    origins
        .iter()
        .find(|(target, _)| *target == line)
        .map(|(_, list)| list.join(", "))
        .filter(|text| !text.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry<'a>(path: &str, xml: &'a str) -> (String, &'a str) {
        (path.to_string(), xml)
    }

    fn attribute<'a>(element: &'a Element, name: &str) -> &'a Attribute {
        element
            .attributes
            .iter()
            .find(|attribute| attribute.name == name)
            .unwrap_or_else(|| panic!("missing {name} on <{}>", element.tag))
    }

    #[test]
    fn first_manifest_wins_and_its_origin_is_recorded() {
        let merged = merge(&[
            entry(
                "app/AndroidManifest.xml",
                r#"<manifest package="com.example.app" android:versionCode="1">
                       <application android:label="App" />
                   </manifest>"#,
            ),
            entry(
                "lib/AndroidManifest.xml",
                r#"<manifest package="com.example.lib" android:versionCode="2">
                       <application android:label="Lib" />
                   </manifest>"#,
            ),
        ]);

        assert_eq!(merged.tag, "manifest");
        assert_eq!(attribute(&merged, "package").value, "com.example.app");
        assert_eq!(
            attribute(&merged, "package").origin,
            "app/AndroidManifest.xml"
        );
        assert_eq!(attribute(&merged, "android:versionCode").value, "1");

        let application = &merged.children[0];
        assert_eq!(application.tag, "application");
        assert_eq!(attribute(application, "android:label").value, "App");
        assert_eq!(
            attribute(application, "android:label").origin,
            "app/AndroidManifest.xml"
        );
    }

    #[test]
    fn missing_attributes_are_filled_from_later_manifests() {
        let merged = merge(&[
            entry(
                "app",
                r#"<manifest package="p"><application android:label="App" /></manifest>"#,
            ),
            entry(
                "lib",
                r#"<manifest><application android:label="Lib" android:icon="@drawable/icon" /></manifest>"#,
            ),
        ]);

        let application = &merged.children[0];
        assert_eq!(attribute(application, "android:label").value, "App");
        assert_eq!(
            attribute(application, "android:icon").value,
            "@drawable/icon"
        );
        assert_eq!(attribute(application, "android:icon").origin, "lib");
    }

    #[test]
    fn tools_replace_forces_the_later_value() {
        let merged = merge(&[
            entry(
                "app",
                r#"<manifest><application android:label="App" android:icon="@drawable/app" /></manifest>"#,
            ),
            entry(
                "lib",
                r#"<manifest xmlns:tools="http://schemas.android.com/tools"><application android:label="Lib" tools:replace="android:label" /></manifest>"#,
            ),
        ]);

        let application = &merged.children[0];
        assert_eq!(attribute(application, "android:label").value, "Lib");
        assert_eq!(attribute(application, "android:label").origin, "lib");
        // Attributes that were not listed keep the higher-priority value.
        assert_eq!(
            attribute(application, "android:icon").value,
            "@drawable/app"
        );
        assert_eq!(attribute(application, "android:icon").origin, "app");
        // The forced winner comes first, the shadowed definition stays traced.
        assert_eq!(
            origins(application, "android:label"),
            vec!["lib".to_string(), "app".to_string()]
        );
    }

    #[test]
    fn tools_replace_without_a_later_value_changes_nothing() {
        let merged = merge(&[
            entry(
                "app",
                r#"<manifest><application android:label="App" /></manifest>"#,
            ),
            entry(
                "lib",
                r#"<manifest xmlns:tools="http://schemas.android.com/tools"><application tools:replace="android:label" /></manifest>"#,
            ),
        ]);

        assert_eq!(attribute(&merged.children[0], "android:label").value, "App");
    }

    #[test]
    fn element_identity_includes_android_name() {
        let merged = merge(&[
            entry(
                "app",
                r#"<manifest><application>
                       <activity android:name=".Main" android:label="Main" />
                       <activity android:name=".Settings" />
                   </application></manifest>"#,
            ),
            entry(
                "lib",
                r#"<manifest><application>
                       <activity android:name=".Main" android:exported="true" />
                       <activity android:name=".Library" />
                   </application></manifest>"#,
            ),
        ]);

        let activities = find(&merged, "activity");
        assert_eq!(activities.len(), 3);
        assert_eq!(attribute(activities[0], "android:name").value, ".Main");
        assert_eq!(attribute(activities[0], "android:exported").value, "true");
        assert_eq!(attribute(activities[1], "android:name").value, ".Settings");
        assert_eq!(attribute(activities[2], "android:name").value, ".Library");
    }

    #[test]
    fn elements_without_android_name_merge_by_tag() {
        let merged = merge(&[
            entry(
                "app",
                r#"<manifest><application><activity android:name=".Main">
                       <intent-filter><action android:name="A" /></intent-filter>
                   </activity></application></manifest>"#,
            ),
            entry(
                "lib",
                r#"<manifest><application><activity android:name=".Main">
                       <intent-filter><category android:name="C" /></intent-filter>
                   </activity></application></manifest>"#,
            ),
        ]);

        let activity = find(&merged, "activity")[0];
        assert_eq!(activity.children.len(), 1);
        assert_eq!(activity.children[0].tag, "intent-filter");
        assert_eq!(activity.children[0].children.len(), 2);
    }

    #[test]
    fn to_xml_uses_four_space_indent_and_self_closing_empty_elements() {
        let merged = merge(&[entry(
            "app",
            r#"<manifest package="p">
                   <application android:label="App">
                       <activity android:name=".Main" />
                   </application>
               </manifest>"#,
        )]);

        assert_eq!(
            to_xml(&merged),
            "<manifest package=\"p\">\n    <application android:label=\"App\">\n        <activity android:name=\".Main\" />\n    </application>\n</manifest>"
        );
    }

    #[test]
    fn to_xml_hides_tools_attributes_and_shadowed_definitions() {
        let merged = merge(&[
            entry(
                "app",
                r#"<manifest><application android:label="App" /></manifest>"#,
            ),
            entry(
                "lib",
                r#"<manifest xmlns:tools="http://schemas.android.com/tools"><application android:label="Lib" tools:replace="android:label" /></manifest>"#,
            ),
        ]);

        let xml = to_xml(&merged);
        assert!(!xml.contains("tools:replace"));
        assert_eq!(xml.matches("android:label").count(), 1);
        assert!(xml.contains("android:label=\"Lib\""));
    }

    #[test]
    fn origins_walk_the_element_and_its_children() {
        let merged = merge(&[
            entry(
                "app",
                r#"<manifest><application android:label="App" /></manifest>"#,
            ),
            entry(
                "lib",
                r#"<manifest><application android:label="Lib" /></manifest>"#,
            ),
            entry(
                "feature",
                r#"<manifest><application android:label="Feature" /></manifest>"#,
            ),
        ]);

        assert_eq!(
            origins(&merged, "android:label"),
            vec!["app".to_string(), "lib".to_string(), "feature".to_string()]
        );
        assert!(origins(&merged, "android:missing").is_empty());
    }

    #[test]
    fn conflicts_report_distinct_values_per_attribute() {
        let merged = merge(&[
            entry(
                "app",
                r#"<manifest><application android:label="App">
                       <activity android:name=".Main" android:label="Main App" />
                   </application></manifest>"#,
            ),
            entry(
                "lib",
                r#"<manifest><application android:label="Lib">
                       <activity android:name=".Main" android:label="Main Lib" />
                   </application></manifest>"#,
            ),
        ]);

        assert_eq!(
            conflicts(&merged),
            vec![
                (
                    "manifest:application:android:label".to_string(),
                    vec!["App".to_string(), "Lib".to_string()]
                ),
                (
                    "manifest:application:activity:android:label".to_string(),
                    vec!["Main App".to_string(), "Main Lib".to_string()]
                ),
            ]
        );
    }

    #[test]
    fn identical_values_are_not_conflicts() {
        let merged = merge(&[
            entry(
                "app",
                r#"<manifest><application android:label="Same" /></manifest>"#,
            ),
            entry(
                "lib",
                r#"<manifest><application android:label="Same" /></manifest>"#,
            ),
        ]);

        assert!(conflicts(&merged).is_empty());
    }

    #[test]
    fn find_is_depth_first() {
        let merged = merge(&[entry(
            "app",
            r#"<manifest>
                   <application>
                       <activity android:name=".First">
                           <intent-filter><action android:name="A" /></intent-filter>
                       </activity>
                       <activity android:name=".Second">
                           <intent-filter><action android:name="B" /></intent-filter>
                       </activity>
                   </application>
               </manifest>"#,
        )]);

        let actions: Vec<&str> = find(&merged, "action")
            .iter()
            .map(|element| attribute(element, "android:name").value.as_str())
            .collect();
        assert_eq!(actions, vec!["A", "B"]);
        assert_eq!(find(&merged, "activity").len(), 2);
        assert!(find(&merged, "service").is_empty());
    }

    #[test]
    fn parses_comments_single_quotes_and_gt_inside_values() {
        let merged = merge(&[entry(
            "app",
            r#"<?xml version="1.0" encoding="utf-8"?>
               <!-- a comment with <tags> inside -->
               <manifest package='p'>
                   <application android:label="A > B">
                       <activity android:name=".Main" />
                   </application>
               </manifest>"#,
        )]);

        assert_eq!(attribute(&merged, "package").value, "p");
        assert_eq!(
            attribute(&merged.children[0], "android:label").value,
            "A > B"
        );
        assert_eq!(find(&merged, "activity").len(), 1);
    }

    #[test]
    fn empty_input_still_has_a_manifest_root() {
        let merged = merge(&[]);
        assert_eq!(merged.tag, "manifest");
        assert!(merged.attributes.is_empty());
        assert!(merged.children.is_empty());
        assert_eq!(to_xml(&merged), "<manifest />");
    }

    #[test]
    fn truncated_manifest_is_kept_as_far_as_parsed() {
        let merged = merge(&[entry(
            "app",
            r#"<manifest package="p"><application android:label="App">"#,
        )]);

        assert_eq!(attribute(&merged, "package").value, "p");
        assert_eq!(merged.children.len(), 1);
        assert_eq!(attribute(&merged.children[0], "android:label").value, "App");
    }

    #[test]
    fn library_origins_count_elements_and_attributes_per_manifest() {
        let manifests = [
            entry(
                "lib/AndroidManifest.xml",
                r#"<manifest><application android:icon="@drawable/icon" /></manifest>"#,
            ),
            entry(
                "app/AndroidManifest.xml",
                r#"<manifest package="p"><application android:label="App"><activity android:name=".Main" /></application></manifest>"#,
            ),
        ];

        // app: manifest + application + activity, package + android:label + android:name.
        // lib: manifest + application, android:icon.
        assert_eq!(
            library_origins(&manifests),
            vec![
                ("app/AndroidManifest.xml".to_string(), 6),
                ("lib/AndroidManifest.xml".to_string(), 3),
            ]
        );
    }

    #[test]
    fn library_origins_sum_duplicate_paths_and_count_empty_manifests_as_zero() {
        let manifests = [
            entry("app", r#"<manifest package="p" />"#),
            entry("empty", ""),
            entry(
                "app",
                r#"<manifest><application android:label="A" /></manifest>"#,
            ),
        ];

        assert_eq!(
            library_origins(&manifests),
            vec![("app".to_string(), 5), ("empty".to_string(), 0)]
        );
    }

    #[test]
    fn final_merge_result_is_the_merged_xml_without_tools_attributes() {
        let manifests = [
            entry(
                "app",
                r#"<manifest package="p"><application android:label="App" /></manifest>"#,
            ),
            entry(
                "lib",
                r#"<manifest xmlns:tools="http://schemas.android.com/tools"><application android:label="Lib" android:icon="@drawable/i" tools:replace="android:label" tools:node="merge" /></manifest>"#,
            ),
        ];

        let xml = final_merge_result(&manifests);
        assert!(!xml.contains("tools:replace"));
        assert!(!xml.contains("tools:node"));
        assert!(xml.contains("android:label=\"Lib\""));
        assert!(xml.contains("android:icon=\"@drawable/i\""));
        // One definition per attribute in the final document.
        assert_eq!(xml.matches("android:label").count(), 1);
        assert_eq!(xml, to_xml(&merge(&manifests)));
    }

    #[test]
    fn attribute_origin_trail_reports_every_element_on_the_path() {
        let merged = merge(&[
            entry(
                "app",
                r#"<manifest><application android:label="App"><activity android:name=".Main" android:label="Main App" /></application></manifest>"#,
            ),
            entry(
                "lib",
                r#"<manifest><application android:label="Lib"><activity android:name=".Main" android:label="Main Lib" /></application></manifest>"#,
            ),
        ]);

        assert_eq!(
            attribute_origin_trail(&merged, "android:label", "manifest:application"),
            vec!["manifest:application:android:label <- app, lib".to_string()]
        );
        assert_eq!(
            attribute_origin_trail(&merged, "android:label", "manifest:application:activity"),
            vec![
                "manifest:application:android:label <- app, lib".to_string(),
                "manifest:application:activity:android:label <- app, lib".to_string(),
            ]
        );
        // A relative path starts matching anywhere.
        assert_eq!(
            attribute_origin_trail(&merged, "android:label", "application:activity"),
            vec![
                "manifest:application:android:label <- app, lib".to_string(),
                "manifest:application:activity:android:label <- app, lib".to_string(),
            ]
        );
        assert!(attribute_origin_trail(&merged, "android:label", "manifest:service").is_empty());
    }

    #[test]
    fn attribute_origin_trail_with_no_path_walks_the_whole_tree() {
        let merged = merge(&[entry(
            "app",
            r#"<manifest><application android:label="App"><activity android:name=".Main" android:label="Main" /></application></manifest>"#,
        )]);

        assert_eq!(
            attribute_origin_trail(&merged, "android:label", ""),
            vec![
                "manifest:application:android:label <- app".to_string(),
                "manifest:application:activity:android:label <- app".to_string(),
            ]
        );
    }

    #[test]
    fn summary_with_libraries_counts_manifests_elements_and_conflicts() {
        let manifests = [
            entry(
                "app",
                r#"<manifest><application android:label="App" /></manifest>"#,
            ),
            entry(
                "lib",
                r#"<manifest><application android:label="Lib" /></manifest>"#,
            ),
        ];

        assert_eq!(
            summary_with_libraries(&manifests),
            "2 manifest(s), 2 element(s), 1 conflict(s)"
        );
        assert_eq!(
            summary_with_libraries(&[]),
            "0 manifest(s), 1 element(s), 0 conflict(s)"
        );
    }

    /// The real blame format: every line is prefixed with its line number and
    /// annotated lines are followed by `line-->origin`.
    const BLAME: &str = "\
1<?xml version=\"1.0\" encoding=\"utf-8\"?>
2<manifest xmlns:android=\"http://schemas.android.com/apk/res/android\"
3    package=\"com.example.app\"
3-->INJECTED
4    android:versionCode=\"1\" >
5
6    <application
6-->app/AndroidManifest.xml:2:5-20
7        android:label=\"App\"
7-->app/AndroidManifest.xml:3:9-41
8        android:icon=\"@drawable/icon\" >
9        <activity
9-->lib/AndroidManifest.xml:5:9-12:20
10            android:name=\".Main\"
10-->lib/AndroidManifest.xml:6:13-41
11            android:exported=\"true\" />
12    </application>
13</manifest>
";

    #[test]
    fn parse_blame_reads_the_final_manifest_with_origins() {
        let merged = parse_blame("blame.txt", BLAME).expect("blame report parses");

        assert_eq!(merged.tag, "manifest");
        assert_eq!(attribute(&merged, "package").value, "com.example.app");
        assert_eq!(attribute(&merged, "package").origin, "INJECTED");
        // No annotation on the attribute line: the element's origin is used.
        assert_eq!(
            attribute(&merged, "android:versionCode").origin,
            "blame.txt"
        );

        let application = find(&merged, "application")[0];
        assert_eq!(
            attribute(application, "android:label").origin,
            "app/AndroidManifest.xml:3:9-41"
        );
        assert_eq!(
            attribute(application, "android:icon").origin,
            "app/AndroidManifest.xml:2:5-20"
        );

        let activity = find(&merged, "activity")[0];
        assert_eq!(
            attribute(activity, "android:name").origin,
            "lib/AndroidManifest.xml:6:13-41"
        );
        assert_eq!(
            attribute(activity, "android:exported").origin,
            "lib/AndroidManifest.xml:5:9-12:20"
        );

        // The existing tracing helpers work on AGP's result unchanged.
        assert_eq!(
            origins(&merged, "android:label"),
            vec!["app/AndroidManifest.xml:3:9-41".to_string()]
        );
        assert_eq!(
            attribute_origin_trail(&merged, "android:label", "manifest:application"),
            vec![
                "manifest:application:android:label <- app/AndroidManifest.xml:3:9-41".to_string()
            ]
        );
        // The line-number prefixes are gone from the rendered document.
        let xml = to_xml(&merged);
        assert!(xml.starts_with("<manifest"));
        assert!(xml.contains("package=\"com.example.app\""));
        assert!(!xml.contains("-->"));
    }

    #[test]
    fn parse_blame_joins_multiple_origins_and_accepts_crlf() {
        let text = "\
1<manifest>
2    <application
2-->app
2-->lib
2-->app
3        android:label=\"A\" />
4</manifest>
";
        let merged = parse_blame("blame.txt", text).expect("blame report parses");
        // Two annotations on the element line: de-duplicated and joined.
        assert_eq!(
            attribute(&merged.children[0], "android:label").origin,
            "app, lib"
        );

        let crlf = BLAME.replace('\n', "\r\n");
        assert_eq!(
            parse_blame("blame.txt", &crlf),
            parse_blame("blame.txt", BLAME)
        );
    }

    #[test]
    fn parse_blame_tolerates_empty_and_annotation_only_input() {
        assert_eq!(parse_blame("blame.txt", ""), None);
        assert_eq!(parse_blame("blame.txt", "1-->INJECTED\n2-->app\n"), None);
        // A malformed prefix is kept as ordinary text, so nothing parses.
        assert_eq!(parse_blame("blame.txt", "x-->INJECTED\n"), None);
    }
}
