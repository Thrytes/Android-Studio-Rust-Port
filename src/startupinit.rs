//! AndroidX Startup initializer discovery.
//!
//! An app declares startup work as
//! `<meta-data android:name="..." android:value="androidx.startup"/>`. The
//! named class implements `Initializer` and lists its prerequisites in
//! `dependencies() = listOf(...)`. The IDE opens that implementation when the
//! declaration is clicked, so this module joins the metadata entry with the
//! source text and can order the initializers for display.
//!
//! The inputs are small XML and Kotlin snippets, so `std`-only hand-written
//! scanners are enough; bringing in an XML or Kotlin parser would be far more
//! machinery than the job needs.

/// One startup initializer declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Initializer {
    /// Initializer class as written in the metadata entry (fully qualified).
    pub class: String,
    /// Declaration key when the entry used `<initializer name="...">`.
    pub key: Option<String>,
    /// Dependency class names from the implementation's `dependencies()`.
    pub deps: Vec<String>,
}

/// Parse startup declarations and attach dependencies found in the same text.
pub fn parse(metadata_xml: &str) -> Vec<Initializer> {
    dependencies(metadata_xml)
}

/// Parse declarations, then attach `dependencies()` lists from implementations.
///
/// Keeping this separate from [`parse`] would only duplicate the entry scan;
/// [`parse`] simply delegates here. Entries are sorted by class so callers see
/// a stable order regardless of how the manifest was written.
pub fn dependencies(text: &str) -> Vec<Initializer> {
    let mut initializers = parse_entries(text);
    let implementations = implementations(text);
    for initializer in &mut initializers {
        // Implementation declarations usually use the simple class name while
        // the manifest uses the fully-qualified one, so compare suffix-wise.
        if let Some((_, deps)) = implementations
            .iter()
            .find(|(class, _)| class_matches(&initializer.class, class))
        {
            initializer.deps = deps.clone();
        }
    }
    initializers
}

/// Class -> dependency class names from `dependencies() = listOf(...)`.
///
/// Only classes that actually declare `dependencies()` are reported: parsing
/// every class in a file would flood callers with unrelated helpers. The
/// result is sorted by class name.
pub fn implementations(text: &str) -> Vec<(String, Vec<String>)> {
    let source = strip_comments(text);
    let mut found: Vec<(String, Vec<String>)> = Vec::new();
    let mut search = 0;

    while let Some(offset) = find_word(&source[search..], "class") {
        let keyword = search + offset;
        let after_keyword = keyword + "class".len();
        let Some((name, name_end)) = class_name(&source, after_keyword) else {
            search = after_keyword;
            continue;
        };

        // A body is required to hold `dependencies()`; a declaration without
        // one is not an initializer implementation we can inspect.
        let Some(open) = source[name_end..].find('{').map(|index| name_end + index) else {
            break;
        };
        // If another class starts first, this declaration had no body and the
        // brace we found belongs to that next class.
        if find_word(&source[name_end..open], "class").is_some() {
            search = name_end;
            continue;
        }
        let Some(close) = matching(&source, open, '{', '}') else {
            break;
        };

        let body = &source[open + 1..close];
        if let Some(deps) = dependencies_in(body) {
            if let Some(existing) = found.iter_mut().find(|(class, _)| class == name) {
                existing.1.extend(deps);
            } else {
                found.push((name.to_owned(), deps));
            }
        }
        search = close + 1;
    }

    found.sort_by(|left, right| left.0.cmp(&right.0));
    found
}

/// Resolve an initializer by simple name or fully-qualified class.
pub fn resolve<'a>(initializers: &'a [Initializer], entry: &str) -> Option<&'a Initializer> {
    let entry = entry.trim();
    initializers
        .iter()
        .find(|initializer| class_matches(&initializer.class, entry))
}

/// Topological order with dependencies first.
///
/// A manifest can contain a dependency cycle (or a stale dependency name that
/// closes one), so the walk must terminate. Nodes on a cycle are reported at
/// the end instead of being dropped: the caller still wants to see them, just
/// not as a valid order.
pub fn dependency_order(initializers: &[Initializer]) -> Vec<String> {
    let mut nodes: Vec<&Initializer> = initializers.iter().collect();
    nodes.sort_by(|left, right| left.class.cmp(&right.class));

    let mut adjacency = vec![Vec::new(); nodes.len()];
    for (index, initializer) in nodes.iter().enumerate() {
        for dependency in &initializer.deps {
            if let Some(target) = nodes
                .iter()
                .position(|candidate| class_matches(&candidate.class, dependency))
            {
                if !adjacency[index].contains(&target) {
                    adjacency[index].push(target);
                }
            }
        }
    }

    let mut state = vec![0u8; nodes.len()];
    let mut stack = Vec::new();
    let mut order = Vec::new();
    let mut cycle_member = vec![false; nodes.len()];
    for start in 0..nodes.len() {
        if state[start] == 0 {
            visit(
                start,
                &adjacency,
                &mut state,
                &mut stack,
                &mut order,
                &mut cycle_member,
            );
        }
    }

    let mut result = Vec::with_capacity(nodes.len());
    for index in order {
        if !cycle_member[index] {
            result.push(nodes[index].class.clone());
        }
    }
    // Appending in node order keeps the cycle report deterministic.
    for (index, node) in nodes.iter().enumerate() {
        if cycle_member[index] {
            result.push(node.class.clone());
        }
    }
    result
}

/// One-line count used by the startup tool window.
pub fn summary(initializers: &[Initializer]) -> String {
    let with_dependencies = initializers
        .iter()
        .filter(|initializer| !initializer.deps.is_empty())
        .count();
    format!(
        "{} initializer(s), {} with dependencies",
        initializers.len(),
        with_dependencies
    )
}

/// Depth-first visit with three colours: 0 unvisited, 1 on the stack, 2 done.
fn visit(
    node: usize,
    adjacency: &[Vec<usize>],
    state: &mut [u8],
    stack: &mut Vec<usize>,
    order: &mut Vec<usize>,
    cycle_member: &mut [bool],
) {
    state[node] = 1;
    stack.push(node);
    for &next in &adjacency[node] {
        match state[next] {
            0 => visit(next, adjacency, state, stack, order, cycle_member),
            1 => {
                // Back edge: everything from `next` to the current node on the
                // stack is part of a cycle, so keep it out of the normal order.
                if let Some(position) = stack.iter().position(|&item| item == next) {
                    for &member in &stack[position..] {
                        cycle_member[member] = true;
                    }
                }
            }
            _ => {}
        }
    }
    stack.pop();
    state[node] = 2;
    order.push(node);
}

/// Parse `<meta-data>` and `<initializer>` tags, sorted by class.
fn parse_entries(text: &str) -> Vec<Initializer> {
    let mut found = Vec::new();
    let mut rest = text;

    while let Some(start) = rest.find('<') {
        let tag = &rest[start..];
        let Some(end) = tag_end(tag) else {
            break;
        };
        let tag = &tag[..end];
        match tag_name(tag) {
            "meta-data" => {
                // Only entries that opt into AndroidX Startup are initializers;
                // other libraries also use `<meta-data>`.
                let value = attribute(tag, "android:value")
                    .or_else(|| attribute(tag, "value"))
                    .unwrap_or_default();
                if value.trim() == "androidx.startup" {
                    if let Some(class) =
                        attribute(tag, "android:name").or_else(|| attribute(tag, "name"))
                    {
                        found.push(Initializer {
                            class: class.to_owned(),
                            key: None,
                            deps: Vec::new(),
                        });
                    }
                }
            }
            "initializer" => {
                if let Some(class) =
                    attribute(tag, "value").or_else(|| attribute(tag, "android:value"))
                {
                    found.push(Initializer {
                        class: class.to_owned(),
                        key: attribute(tag, "name")
                            .or_else(|| attribute(tag, "android:name"))
                            .map(str::to_owned),
                        deps: Vec::new(),
                    });
                }
            }
            _ => {}
        }
        rest = &rest[start + end..];
    }

    found.sort_by(|left, right| left.class.cmp(&right.class));
    found
}

/// End of the tag starting at the first `<`, respecting quoted `>`.
fn tag_end(tag: &str) -> Option<usize> {
    let mut quote = None;
    for (index, character) in tag.char_indices() {
        match quote {
            Some(expected) => {
                if character == expected {
                    quote = None;
                }
            }
            None => match character {
                '"' | '\'' => quote = Some(character),
                '>' => return Some(index + 1),
                _ => {}
            },
        }
    }
    None
}

/// Element name without `<`, `/` or attributes.
fn tag_name(tag: &str) -> &str {
    let inner = tag.trim_start_matches('<').trim_start_matches('/');
    let end = inner
        .find(|character: char| character.is_whitespace() || character == '>' || character == '/')
        .unwrap_or(inner.len());
    &inner[..end]
}

/// Value of `key="..."` or `key='...'` in a tag.
///
/// Scans only outside quoted values so `name` does not match the `name` inside
/// `android:name`, and so an attribute value containing `key=` is ignored.
fn attribute<'a>(tag: &'a str, key: &str) -> Option<&'a str> {
    let bytes = tag.as_bytes();
    let mut index = 0;
    let mut quote: Option<u8> = None;

    while index < bytes.len() {
        let byte = bytes[index];
        if let Some(expected) = quote {
            if byte == expected {
                quote = None;
            }
            index += 1;
            continue;
        }
        if byte == b'"' || byte == b'\'' {
            quote = Some(byte);
            index += 1;
            continue;
        }
        if bytes[index..].starts_with(key.as_bytes()) {
            let end = index + key.len();
            let starts_token = index == 0 || !is_name_byte(bytes[index - 1]);
            let mut cursor = end;
            while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
            if starts_token && cursor < bytes.len() && bytes[cursor] == b'=' {
                cursor += 1;
                while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                    cursor += 1;
                }
                if cursor < bytes.len() && (bytes[cursor] == b'"' || bytes[cursor] == b'\'') {
                    let delimiter = bytes[cursor];
                    let value_start = cursor + 1;
                    if let Some(offset) = tag[value_start..].find(delimiter as char) {
                        return Some(&tag[value_start..value_start + offset]);
                    }
                }
            }
        }
        index += 1;
    }
    None
}

/// Whether `byte` can be part of an attribute name.
fn is_name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b':' | b'.')
}

/// Find `needle` as a whole identifier.
fn find_word(haystack: &str, needle: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(offset) = haystack[from..].find(needle) {
        let start = from + offset;
        let end = start + needle.len();
        let before_ok = start == 0 || !is_identifier(haystack.as_bytes()[start - 1]);
        let after_ok = end == haystack.len() || !is_identifier(haystack.as_bytes()[end]);
        if before_ok && after_ok {
            return Some(start);
        }
        from = end;
    }
    None
}

/// Whether `byte` can be part of a Kotlin identifier.
fn is_identifier(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Class name after the `class` keyword.
fn class_name(text: &str, from: usize) -> Option<(&str, usize)> {
    let bytes = text.as_bytes();
    let mut start = from;
    while start < bytes.len() && bytes[start].is_ascii_whitespace() {
        start += 1;
    }
    let mut end = start;
    while end < bytes.len() {
        let byte = bytes[end];
        if byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'$') {
            end += 1;
        } else {
            break;
        }
    }
    if end == start {
        None
    } else {
        Some((&text[start..end], end))
    }
}

/// Dependencies declared in a class body, or `None` when it has none.
fn dependencies_in(body: &str) -> Option<Vec<String>> {
    let at = find_word(body, "dependencies")?;
    let rest = &body[at + "dependencies".len()..];
    let list_at = find_word(rest, "listOf")?;
    let open = rest[list_at..].find('(').map(|index| list_at + index)?;
    let close = matching(rest, open, '(', ')')?;
    let arguments = &rest[open + 1..close];
    Some(
        split_arguments(arguments)
            .into_iter()
            .filter_map(dependency_name)
            .collect(),
    )
}

/// Split `listOf` arguments on top-level commas.
fn split_arguments(arguments: &str) -> Vec<&str> {
    let bytes = arguments.as_bytes();
    let mut parts = Vec::new();
    let mut start = 0;
    let mut depth = 0i32;
    let mut quote: Option<u8> = None;

    for (index, &byte) in bytes.iter().enumerate() {
        if let Some(expected) = quote {
            if byte == expected {
                quote = None;
            }
            continue;
        }
        match byte {
            b'"' | b'\'' => quote = Some(byte),
            b'(' | b'<' | b'[' | b'{' => depth += 1,
            b')' | b'>' | b']' | b'}' => depth -= 1,
            b',' if depth == 0 => {
                parts.push(&arguments[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    parts.push(&arguments[start..]);
    parts
}

/// Turn `com.app.Foo::class.java` (or `Foo()`) into `com.app.Foo`.
fn dependency_name(argument: &str) -> Option<String> {
    let argument = argument.trim();
    if argument.is_empty() {
        return None;
    }
    let cut = argument
        .find("::")
        .or_else(|| argument.find(".class"))
        .or_else(|| argument.find('('))
        .or_else(|| argument.find('<'))
        .unwrap_or(argument.len());
    let name = argument[..cut].trim().trim_end_matches('.');
    if name.is_empty() {
        None
    } else {
        Some(name.to_owned())
    }
}

/// Index of the `close` matching the `open` at `start`, skipping strings.
fn matching(text: &str, start: usize, open: char, close: char) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut quote: Option<u8> = None;
    let mut index = start;

    while index < bytes.len() {
        let byte = bytes[index];
        if let Some(expected) = quote {
            if byte == b'\\' {
                index += 2;
                continue;
            }
            if byte == expected {
                quote = None;
            }
        } else {
            match byte {
                b'"' | b'\'' => quote = Some(byte),
                _ if byte == open as u8 => depth += 1,
                _ if byte == close as u8 => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(index);
                    }
                }
                _ => {}
            }
        }
        index += 1;
    }
    None
}

/// Remove Kotlin line and block comments while preserving string contents.
fn strip_comments(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut characters = text.chars().peekable();
    let mut quote: Option<char> = None;
    let mut escaped = false;

    while let Some(character) = characters.next() {
        if let Some(expected) = quote {
            result.push(character);
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == expected {
                quote = None;
            }
            continue;
        }
        match character {
            '"' | '\'' => {
                quote = Some(character);
                result.push(character);
            }
            '/' if characters.peek() == Some(&'/') => {
                while let Some(&next) = characters.peek() {
                    if next == '\n' {
                        break;
                    }
                    characters.next();
                }
            }
            '/' if characters.peek() == Some(&'*') => {
                characters.next();
                let mut previous = '\0';
                for next in characters.by_ref() {
                    if previous == '*' && next == '/' {
                        break;
                    }
                    previous = next;
                }
            }
            _ => result.push(character),
        }
    }
    result
}

/// Whether two class references name the same class, allowing one to be simple.
fn class_matches(left: &str, right: &str) -> bool {
    let left = left.trim();
    let right = right.trim();
    if left.is_empty() || right.is_empty() {
        return left == right;
    }
    left == right || ends_with_segment(left, right) || ends_with_segment(right, left)
}

/// Whether `full` ends with `simple` as a dot-separated class segment.
fn ends_with_segment(full: &str, simple: &str) -> bool {
    full.len() > simple.len()
        && full.ends_with(simple)
        && full.as_bytes()[full.len() - simple.len() - 1] == b'.'
}

#[cfg(test)]
mod tests {
    use super::*;

    fn initializer(class: &str, deps: &[&str]) -> Initializer {
        Initializer {
            class: class.to_owned(),
            key: None,
            deps: deps.iter().map(|dep| (*dep).to_owned()).collect(),
        }
    }

    #[test]
    fn parses_startup_metadata() {
        let xml = r#"
            <application>
                <meta-data android:name="com.app.MyInitializer" android:value="androidx.startup"/>
                <meta-data android:name="com.other.Thing" android:value="not.startup"/>
            </application>
        "#;
        let parsed = parse(xml);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].class, "com.app.MyInitializer");
        assert_eq!(parsed[0].key, None);
        assert!(parsed[0].deps.is_empty());
    }

    #[test]
    fn parses_initializer_elements() {
        let xml = r#"<startup><initializer name="com.app.X" value="com.app.Y"/></startup>"#;
        assert_eq!(
            parse(xml),
            vec![Initializer {
                class: "com.app.Y".to_owned(),
                key: Some("com.app.X".to_owned()),
                deps: Vec::new(),
            }]
        );
    }

    #[test]
    fn parses_implementations() {
        let source = r#"
            class FirstInitializer : Initializer<Unit>() {
                override fun dependencies() = listOf(
                    SecondInitializer::class.java,
                    ThirdInitializer::class.java,
                )
            }

            class SecondInitializer : Initializer<Unit>() {
                override fun dependencies() = emptyList<Class<Initializer<*>>>()
            }
        "#;
        assert_eq!(
            implementations(source),
            vec![(
                "FirstInitializer".to_owned(),
                vec![
                    "SecondInitializer".to_owned(),
                    "ThirdInitializer".to_owned()
                ],
            )]
        );
    }

    #[test]
    fn attaches_dependencies_to_parsed_initializers() {
        let text = r#"
            <meta-data android:name="com.app.FirstInitializer" android:value="androidx.startup"/>
            class FirstInitializer : Initializer<Unit>() {
                override fun dependencies() = listOf(SecondInitializer::class.java)
            }
        "#;
        let parsed = parse(text);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].deps, vec!["SecondInitializer".to_owned()]);
    }

    #[test]
    fn resolves_simple_name_and_full_class() {
        let list = vec![initializer("com.app.MyInitializer", &[])];
        assert_eq!(
            resolve(&list, "MyInitializer").map(|item| item.class.as_str()),
            Some("com.app.MyInitializer")
        );
        assert_eq!(
            resolve(&list, "com.app.MyInitializer").map(|item| item.class.as_str()),
            Some("com.app.MyInitializer")
        );
        assert!(resolve(&list, "Other").is_none());
    }

    #[test]
    fn orders_dependencies_first() {
        let list = vec![
            initializer("C", &["B"]),
            initializer("B", &["A"]),
            initializer("A", &[]),
        ];
        assert_eq!(dependency_order(&list), vec!["A", "B", "C"]);
    }

    #[test]
    fn cycle_terminates_and_reports_members_at_end() {
        let list = vec![
            initializer("A", &["B"]),
            initializer("B", &["A"]),
            initializer("C", &["A"]),
        ];
        let order = dependency_order(&list);
        assert_eq!(order.len(), 3);
        assert_eq!(order, vec!["C", "A", "B"]);
    }

    #[test]
    fn summarizes_counts() {
        let list = vec![
            initializer("A", &[]),
            initializer("B", &["A"]),
            initializer("C", &["A"]),
        ];
        assert_eq!(summary(&list), "3 initializer(s), 2 with dependencies");
    }

    #[test]
    fn empty_inputs_are_empty() {
        assert!(parse("").is_empty());
        assert!(implementations("").is_empty());
        assert!(dependency_order(&[]).is_empty());
        assert!(resolve(&[], "Any").is_none());
        assert_eq!(summary(&[]), "0 initializer(s), 0 with dependencies");
    }
}
