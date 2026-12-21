//! Variables view: expand one object level at a time.
//!
//! A debugger value such as `Foo(a=1, b=Bar(c=2))` is only text. Expanding it
//! must not eagerly walk the whole object graph: on a real device every field
//! is a round trip, and graphs can be huge or shared. `one_level` therefore
//! parses just the direct fields and leaves nested values as collapsed text;
//! `flatten` and `find` follow only what the user actually expanded.

/// One row in the variables tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variable {
    pub name: String,
    pub value: String,
    pub expanded: bool,
    pub children: Vec<Variable>,
}

/// Build a collapsed variable from a debugger value string.
///
/// Only the direct fields of a call value are read. A nested value such as
/// `c=Bar(d=2)` stays text, so creating the root row never touches the rest of
/// the graph. Scalars like `42` simply have no children.
pub fn from_debug_value(name: &str, text: &str) -> Variable {
    Variable {
        name: name.to_string(),
        value: text.to_string(),
        expanded: false,
        children: parse_fields(text),
    }
}

/// Expand exactly one level: mark the row open and read its direct fields.
///
/// Children are built collapsed, so expanding a parent never reads a
/// grandchild. The fields are re-parsed from the value instead of trusting the
/// cached children because a row may have been collapsed and reopened.
pub fn one_level(variable: &Variable) -> Variable {
    let mut expanded = variable.clone();
    expanded.expanded = true;
    expanded.children = parse_fields(&variable.value);
    expanded
}

/// Close a row and drop everything below it.
///
/// Clearing the children is the point: keeping them would let a later
/// `flatten` or `find` walk a branch the user has closed.
pub fn collapse(variable: &Variable) -> Variable {
    let mut collapsed = variable.clone();
    collapsed.expanded = false;
    collapsed.children = Vec::new();
    collapsed
}

/// Visible rows as `(depth, "name = value")`, in display order.
///
/// Recursion stops at collapsed rows, so the output matches what the user can
/// actually see in the tree.
pub fn flatten(variables: &[Variable]) -> Vec<(usize, String)> {
    let mut rows = Vec::new();
    for variable in variables {
        flatten_into(variable, 0, &mut rows);
    }
    rows
}

/// Number of direct children, ignoring anything below them.
pub fn field_count(variable: &Variable) -> usize {
    variable.children.len()
}

/// Find a variable by name, depth-first.
///
/// The search only enters expanded nodes, mirroring `flatten`: a name hidden
/// behind a collapsed row is not found. The collapsed row itself is visible
/// and can still match.
pub fn find<'a>(variables: &'a [Variable], name: &str) -> Option<&'a Variable> {
    variables
        .iter()
        .find_map(|variable| find_in(variable, name))
}

fn flatten_into(variable: &Variable, depth: usize, rows: &mut Vec<(usize, String)>) {
    rows.push((depth, format!("{} = {}", variable.name, variable.value)));
    if !variable.expanded {
        return;
    }
    for child in &variable.children {
        flatten_into(child, depth + 1, rows);
    }
}

fn find_in<'a>(variable: &'a Variable, name: &str) -> Option<&'a Variable> {
    if variable.name == name {
        return Some(variable);
    }
    if !variable.expanded {
        return None;
    }
    variable
        .children
        .iter()
        .find_map(|child| find_in(child, name))
}

/// Direct fields of a call value, as collapsed children.
fn parse_fields(text: &str) -> Vec<Variable> {
    let Some(body) = call_body(text) else {
        return Vec::new();
    };
    let mut children = Vec::new();
    for field in split_fields(body) {
        let field = field.trim();
        if field.is_empty() {
            continue;
        }
        let (name, value) = match split_assignment(field) {
            Some((name, value)) if !name.trim().is_empty() => {
                (name.trim().to_string(), value.trim().to_string())
            }
            // A positional entry (array element or tuple slot) has no name;
            // label it with the index the variables view shows instead of
            // dropping it.
            _ => (format!("[{}]", children.len()), field.to_string()),
        };
        children.push(Variable {
            name,
            value,
            expanded: false,
            children: Vec::new(),
        });
    }
    children
}

/// Text between the outermost parentheses of a call value.
///
/// `Foo(a=1)` yields `a=1`; `42` or `[1, 2]` yield nothing. Trailing text after
/// the closing parenthesis means this is not a single call, so it is kept whole
/// rather than half-parsed.
fn call_body(text: &str) -> Option<&str> {
    let text = text.trim();
    // A string scalar can contain parentheses; it is never a call.
    if text.starts_with('"') || text.starts_with('\'') {
        return None;
    }
    let open = text.find('(')?;
    let close = text.rfind(')')?;
    if close <= open || !text[close + 1..].trim().is_empty() {
        return None;
    }
    Some(&text[open + 1..close])
}

/// Split a field list on commas that are not nested in brackets or quotes.
///
/// Debug values are arbitrary text: a comma inside `Bar(x=1, y=2)` or inside
/// `"a, b"` belongs to the value, not to the field list.
fn split_fields(text: &str) -> Vec<&str> {
    let mut fields = Vec::new();
    let mut start = 0;
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (index, ch) in text.char_indices() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                fields.push(&text[start..index]);
                start = index + ch.len_utf8();
            }
            _ => {}
        }
    }
    fields.push(&text[start..]);
    fields
}

/// Split `field` on its first `=` that is not nested or quoted.
///
/// The name comes before that `=`; a `=` inside `Bar(d=2)` must not turn `c`
/// into just `Bar(d`.
fn split_assignment(field: &str) -> Option<(&str, &str)> {
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (index, ch) in field.char_indices() {
        if let Some(open) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            '=' if depth == 0 => return Some((&field[..index], &field[index + 1..])),
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leaf(name: &str, value: &str) -> Variable {
        Variable {
            name: name.to_string(),
            value: value.to_string(),
            expanded: false,
            children: Vec::new(),
        }
    }

    fn child<'a>(variable: &'a Variable, name: &str) -> &'a Variable {
        variable
            .children
            .iter()
            .find(|child| child.name == name)
            .expect("child field")
    }

    #[test]
    fn scalar_has_no_children() {
        let value = from_debug_value("count", "42");
        assert_eq!(value.name, "count");
        assert_eq!(value.value, "42");
        assert!(!value.expanded);
        assert!(value.children.is_empty());
    }

    #[test]
    fn object_reads_three_children() {
        let value = from_debug_value("foo", r#"Foo(a=1, b="x", c=Bar(d=2))"#);
        assert_eq!(
            value.children,
            vec![leaf("a", "1"), leaf("b", "\"x\""), leaf("c", "Bar(d=2)")]
        );
    }

    #[test]
    fn nested_value_stays_text() {
        let value = from_debug_value("foo", "Foo(c=Bar(d=2))");
        let c = child(&value, "c");
        assert_eq!(c.value, "Bar(d=2)");
        assert!(c.children.is_empty());
    }

    #[test]
    fn one_level_expands_without_grandchildren() {
        let value = from_debug_value("foo", "Foo(c=Bar(d=2))");
        let expanded = one_level(&value);
        assert!(expanded.expanded);
        assert_eq!(expanded.children.len(), 1);
        let c = child(&expanded, "c");
        assert_eq!(c.value, "Bar(d=2)");
        assert!(!c.expanded);
        assert!(c.children.is_empty());
    }

    #[test]
    fn flatten_respects_expansion() {
        let value = from_debug_value("foo", "Foo(a=1, b=2)");
        assert_eq!(
            flatten(std::slice::from_ref(&value)),
            vec![(0, "foo = Foo(a=1, b=2)".to_string())]
        );
        assert_eq!(
            flatten(&[one_level(&value)]),
            vec![
                (0, "foo = Foo(a=1, b=2)".to_string()),
                (1, "a = 1".to_string()),
                (1, "b = 2".to_string()),
            ]
        );
    }

    #[test]
    fn collapse_clears_expansion() {
        let expanded = one_level(&from_debug_value("foo", "Foo(a=1)"));
        let collapsed = collapse(&expanded);
        assert!(!collapsed.expanded);
        assert!(collapsed.children.is_empty());
        assert_eq!(collapsed.value, "Foo(a=1)");
    }

    #[test]
    fn field_count_counts_direct_children_only() {
        let value = from_debug_value("foo", "Foo(a=1, b=Bar(c=2, d=3))");
        assert_eq!(field_count(&value), 2);
        assert_eq!(field_count(child(&value, "b")), 0);
        assert_eq!(field_count(&one_level(child(&value, "b"))), 2);
    }

    #[test]
    fn find_walks_expanded_nodes() {
        let mut root = one_level(&from_debug_value("foo", "Foo(b=Bar(c=2))"));
        assert!(find(&[root.clone()], "c").is_none());
        let b = one_level(&root.children[0]);
        root.children[0] = b;
        let roots = [root];
        let found = find(&roots, "c").expect("c is visible once b is expanded");
        assert_eq!(found.value, "2");
    }

    #[test]
    fn find_misses_child_of_collapsed_node() {
        let root = one_level(&from_debug_value("foo", "Foo(b=Bar(c=2))"));
        // `b` is a visible row even while collapsed...
        assert!(find(std::slice::from_ref(&root), "b").is_some());
        // ...but `c` is behind it and must not be reached.
        assert!(find(&[root], "c").is_none());
    }

    #[test]
    fn commas_inside_quotes_or_calls_do_not_split_fields() {
        let value = from_debug_value("foo", r#"Foo(text="a, b", nested=Bar(x=1, y=2))"#);
        assert_eq!(value.children.len(), 2);
        assert_eq!(child(&value, "text").value, "\"a, b\"");
        assert_eq!(child(&value, "nested").value, "Bar(x=1, y=2)");
    }
}
