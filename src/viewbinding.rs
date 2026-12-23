//! View binding navigation: jump from a generated binding field to its XML view.
//!
//! A generated binding class exposes one field per id in a layout
//! (`public final TextView title;` or `val title: TextView`), and the layout XML
//! declares the same ids on tags (`android:id="@+id/title"`). Matching the two
//! lets the editor offer "go to declaration" from a binding field to the exact
//! view, and lets a check report fields whose type no longer matches the tag.
//!
//! This module is std-only and self-contained so it can be compiled and tested
//! on its own (`rustc --test src/viewbinding.rs`).

/// One field of a generated view binding class, e.g. `title: TextView`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BindingField {
    /// Field name, which is the view id without the `@+id/` prefix.
    pub name: String,
    /// Simple view type as written in the binding, e.g. `TextView`.
    pub view_type: String,
}

/// Fields of a generated binding class, sorted by name.
///
/// Both generated shapes are understood: Java (`public final TextView title;`)
/// and Kotlin (`val title: TextView`). Package lines, imports, the class header
/// and methods are not fields. A name declared twice keeps its first
/// declaration, so navigation always lands on the same field.
pub fn parse_binding(text: &str) -> Vec<BindingField> {
    let mut fields: Vec<BindingField> = Vec::new();
    for line in text.lines() {
        // A trailing comment is not part of the declaration.
        let line = line.split("//").next().unwrap_or(line).trim();
        if line.is_empty() || line.starts_with('*') || line.starts_with("/*") {
            continue;
        }
        let Some(field) = java_field(line).or_else(|| kotlin_field(line)) else {
            continue;
        };
        if !fields.iter().any(|known| known.name == field.name) {
            fields.push(field);
        }
    }
    fields.sort_by(|a, b| a.name.cmp(&b.name));
    fields
}

/// Ids declared in a layout XML, in document order.
///
/// Each entry is `(id, tag)` for a tag carrying `android:id="@+id/..."`. A
/// repeated id keeps its first tag: `<include>` can repeat a view, but the
/// binding field points at the first declaration.
pub fn parse_layout(xml: &str) -> Vec<(String, String)> {
    layout_views(xml)
        .into_iter()
        .map(|(id, tag, _)| (id, tag))
        .collect()
}

/// Character offset of the start tag declaring `id`, for the editor jump.
pub fn view_offset(xml: &str, id: &str) -> Option<usize> {
    layout_views(xml)
        .into_iter()
        .find(|(view_id, _, _)| view_id == id)
        .map(|(_, _, offset)| offset)
}

/// Ids, tags and start offsets of every view with an `android:id`.
fn layout_views(xml: &str) -> Vec<(String, String, usize)> {
    let mut views: Vec<(String, String, usize)> = Vec::new();
    let mut rest = xml;
    let mut consumed = 0usize;
    while let Some(open) = rest.find('<') {
        // `consumed` counts characters before `rest`; after stepping over the
        // `<` the tag starts one character back.
        consumed += rest[..open].chars().count() + 1;
        rest = &rest[open + 1..];
        let tag_start = consumed - 1;
        if rest.starts_with("!--") {
            // Comments may contain markup that is not a real view.
            let end = rest.find("-->").map(|end| end + 3).unwrap_or(rest.len());
            consumed += rest[..end].chars().count();
            rest = &rest[end..];
            continue;
        }
        if rest.starts_with('!') || rest.starts_with('?') || rest.starts_with('/') {
            // Declarations, processing instructions and closing tags carry no id.
            continue;
        }
        let name_end = rest
            .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
            .unwrap_or(rest.len());
        if name_end == 0 {
            continue;
        }
        let Some(close) = tag_end(rest) else {
            break;
        };
        let tag = &rest[..name_end];
        if let Some(id) = android_id(&rest[name_end..close]) {
            if !views.iter().any(|(known, _, _)| *known == id) {
                views.push((id, tag.to_string(), tag_start));
            }
        }
        let advance = close + 1;
        consumed += rest[..advance].chars().count();
        rest = &rest[advance..];
    }
    views
}

/// The binding field declared on the caret's line, if any.
///
/// `caret` is a character offset, matching the editor model.
pub fn field_at(text: &str, caret: usize) -> Option<BindingField> {
    let chars: Vec<char> = text.chars().collect();
    let caret = caret.min(chars.len());
    let start = chars[..caret]
        .iter()
        .rposition(|c| *c == '\n')
        .map(|index| index + 1)
        .unwrap_or(0);
    let end = chars[caret..]
        .iter()
        .position(|c| *c == '\n')
        .map(|index| caret + index)
        .unwrap_or(chars.len());
    let line: String = chars[start..end].iter().collect();
    let line = line.split("//").next().unwrap_or(&line).trim();
    java_field(line).or_else(|| kotlin_field(line))
}

/// Resolve a binding field to its layout view.
///
/// Returns `(field, id, tag)` only when both the field and the id exist, so a
/// deleted view and a stale field both report as unresolved.
pub fn resolve<'a>(
    fields: &'a [BindingField],
    layout: &[(String, String)],
    field: &str,
) -> Option<(&'a BindingField, String, String)> {
    let binding = fields.iter().find(|candidate| candidate.name == field)?;
    let (id, tag) = layout.iter().find(|(id, _)| id.as_str() == field)?;
    Some((binding, id.clone(), tag.clone()))
}

/// Fields whose id exists in the layout but whose type differs from the tag.
///
/// Entries look like `title: field TextView, layout Button`. Tags can be fully
/// qualified or a subclass, so the comparison is a simple suffix match on the
/// last dotted segment (`android.widget.TextView` matches `TextView`,
/// `MaterialButton` matches `Button`).
pub fn mismatched(fields: &[BindingField], layout: &[(String, String)]) -> Vec<String> {
    let mut found = Vec::new();
    for field in fields {
        let Some((_, tag)) = layout
            .iter()
            .find(|(id, _)| id.as_str() == field.name.as_str())
        else {
            continue;
        };
        if !types_match(&field.view_type, tag) {
            found.push(format!(
                "{}: field {}, layout {}",
                field.name, field.view_type, tag
            ));
        }
    }
    found
}

/// One-line field count: `3 field(s): 2 TextView, 1 Button`.
///
/// Types appear in first-seen order; an empty list prints just `0 field(s)`.
pub fn summary(fields: &[BindingField]) -> String {
    let header = format!("{} field(s)", fields.len());
    let mut counts: Vec<(&str, usize)> = Vec::new();
    for field in fields {
        match counts
            .iter_mut()
            .find(|(view_type, _)| *view_type == field.view_type.as_str())
        {
            Some((_, count)) => *count += 1,
            None => counts.push((&field.view_type, 1)),
        }
    }
    if counts.is_empty() {
        return header;
    }
    let parts: Vec<String> = counts
        .iter()
        .map(|(view_type, count)| format!("{count} {view_type}"))
        .collect();
    format!("{header}: {}", parts.join(", "))
}

/// Parse a Java field declaration: `[modifiers] Type name;`.
fn java_field(line: &str) -> Option<BindingField> {
    let declaration = line.strip_suffix(';')?;
    // Methods, class headers and initializers are not fields.
    if declaration.contains(['(', ')', '{', '}']) {
        return None;
    }
    let tokens: Vec<&str> = declaration.split_whitespace().collect();
    if tokens.len() < 2 {
        return None;
    }
    let name = tokens[tokens.len() - 1];
    let view_type = tokens[tokens.len() - 2];
    if !is_ident(name) || !is_ident(view_type) {
        return None;
    }
    Some(BindingField {
        name: name.to_string(),
        view_type: view_type.to_string(),
    })
}

/// Parse a Kotlin property: `[modifiers] val name: Type`.
fn kotlin_field(line: &str) -> Option<BindingField> {
    let tokens: Vec<&str> = line.split_whitespace().collect();
    let start = tokens
        .iter()
        .position(|token| *token == "val" || *token == "var")?;
    let declaration = tokens[start + 1..].join(" ");
    let (name, rest) = declaration.split_once(':')?;
    let name = name.trim();
    // Nullability and an initializer (`= binding.title`) are not part of the type.
    let view_type = rest.split_whitespace().next()?.trim_end_matches('?');
    if !is_ident(name) || !is_ident(view_type) {
        return None;
    }
    Some(BindingField {
        name: name.to_string(),
        view_type: view_type.to_string(),
    })
}

/// Value of `android:id` in an attribute list, without the `@+id/` prefix.
fn android_id(attrs: &str) -> Option<String> {
    let mut rest = attrs;
    while let Some(pos) = rest.find("android:id") {
        let before = &rest[..pos];
        let after = &rest[pos + "android:id".len()..];
        rest = after;
        // Require a real attribute boundary, not `xmlns:android:id`.
        let starts_attribute = before.is_empty() || before.ends_with(|c: char| c.is_whitespace());
        let ends_name = !after.starts_with(|c: char| c.is_alphanumeric() || c == '_' || c == ':');
        if !starts_attribute || !ends_name {
            continue;
        }
        let after = after.trim_start();
        let Some(after) = after.strip_prefix('=') else {
            continue;
        };
        let after = after.trim_start();
        let Some(quote) = after.chars().next().filter(|c| *c == '"' || *c == '\'') else {
            continue;
        };
        let value = after[quote.len_utf8()..].split(quote).next().unwrap_or("");
        return value.strip_prefix("@+id/").map(str::to_string);
    }
    None
}

/// Index of the `>` that closes the tag, ignoring `>` inside attribute values.
fn tag_end(text: &str) -> Option<usize> {
    let mut quote = None;
    for (index, ch) in text.char_indices() {
        match quote {
            Some(open) if ch == open => quote = None,
            Some(_) => {}
            None => match ch {
                '"' | '\'' => quote = Some(ch),
                '>' => return Some(index),
                _ => {}
            },
        }
    }
    None
}

/// Whether a binding field type names the layout tag.
fn types_match(field_type: &str, tag: &str) -> bool {
    let field_type = simple_type(field_type.trim_end_matches('?'));
    let tag = simple_type(tag);
    // The tag can be fully qualified or a subclass of the declared type.
    !field_type.is_empty() && tag.ends_with(field_type)
}

/// Last dotted segment of a type name: `android.widget.TextView` -> `TextView`.
fn simple_type(view_type: &str) -> &str {
    view_type.rsplit('.').next().unwrap_or(view_type)
}

/// Whether `text` is a plain identifier.
fn is_ident(text: &str) -> bool {
    let mut chars = text.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(pairs: &[(&str, &str)]) -> Vec<BindingField> {
        pairs
            .iter()
            .map(|(name, view_type)| BindingField {
                name: name.to_string(),
                view_type: view_type.to_string(),
            })
            .collect()
    }

    fn layout(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(id, tag)| (id.to_string(), tag.to_string()))
            .collect()
    }

    #[test]
    fn parses_java_binding_fields() {
        let text = "\
public final class ActivityMainBinding implements ViewBinding {
    public final TextView title;
    private Button save;
    public ActivityMainBinding(View root) { }
}";
        assert_eq!(
            parse_binding(text),
            fields(&[("save", "Button"), ("title", "TextView")])
        );
    }

    #[test]
    fn parses_kotlin_binding_fields() {
        let text = "val title: TextView\nlateinit var save: Button";
        assert_eq!(
            parse_binding(text),
            fields(&[("save", "Button"), ("title", "TextView")])
        );
    }

    #[test]
    fn parses_layout_ids_in_document_order() {
        let xml = r#"<LinearLayout xmlns:android="http://schemas.android.com/apk/res/android">
    <TextView android:id="@+id/title" android:text="Hello" />
    <Button
        android:id = "@+id/save" />
    <TextView android:id="@+id/title" />
    <!-- <ImageView android:id="@+id/ghost" /> -->
    <ImageView android:id='@+id/icon' />
</LinearLayout>"#;
        assert_eq!(
            parse_layout(xml),
            layout(&[
                ("title", "TextView"),
                ("save", "Button"),
                ("icon", "ImageView"),
            ])
        );
    }

    #[test]
    fn resolve_finds_field_and_view() {
        let fields = fields(&[("title", "TextView"), ("save", "Button")]);
        let layout = layout(&[("title", "TextView"), ("save", "Button")]);
        let (field, id, tag) = resolve(&fields, &layout, "title").unwrap();
        assert_eq!(field.name, "title");
        assert_eq!(field.view_type, "TextView");
        assert_eq!(id, "title");
        assert_eq!(tag, "TextView");
    }

    #[test]
    fn resolve_missing_field_or_id_is_none() {
        let fields = fields(&[("title", "TextView")]);
        let layout = layout(&[("title", "TextView")]);
        assert!(resolve(&fields, &layout, "save").is_none());
        assert!(resolve(&fields, &[], "title").is_none());
    }

    #[test]
    fn mismatched_reports_id_with_different_tag() {
        let fields = fields(&[("title", "TextView"), ("save", "Button")]);
        let layout = layout(&[("title", "Button"), ("save", "Button")]);
        assert_eq!(
            mismatched(&fields, &layout),
            vec!["title: field TextView, layout Button".to_string()]
        );
    }

    #[test]
    fn mismatched_ignores_matching_types() {
        let fields = fields(&[("title", "TextView"), ("save", "Button")]);
        let layout = layout(&[
            ("title", "android.widget.TextView"),
            ("save", "MaterialButton"),
        ]);
        assert!(mismatched(&fields, &layout).is_empty());
    }

    #[test]
    fn summary_counts_types_in_first_seen_order() {
        let fields = fields(&[
            ("title", "TextView"),
            ("subtitle", "TextView"),
            ("save", "Button"),
        ]);
        assert_eq!(summary(&fields), "3 field(s): 2 TextView, 1 Button");
    }

    #[test]
    fn empty_inputs_have_empty_results() {
        assert!(parse_binding("").is_empty());
        assert!(parse_layout("").is_empty());
        assert_eq!(summary(&[]), "0 field(s)");
        assert!(mismatched(&[], &[]).is_empty());
    }

    #[test]
    fn field_at_finds_the_declaration_under_the_caret() {
        let text =
            "public final class B {\n    public final TextView title;\n    private Button save;\n}";
        let caret = text.find("save").unwrap();
        assert_eq!(
            field_at(text, caret).map(|f| f.name),
            Some("save".to_string())
        );
        let caret = text.find("class").unwrap();
        assert_eq!(field_at(text, caret), None);
        assert_eq!(field_at(text, text.len()), None);
    }

    #[test]
    fn view_offset_points_at_the_tag() {
        let xml = "<LinearLayout>\n    <TextView android:id=\"@+id/title\" />\n</LinearLayout>";
        let offset = view_offset(xml, "title").unwrap();
        assert_eq!(offset, xml.find("<TextView").unwrap());
        assert_eq!(view_offset(xml, "missing"), None);
        // Character offsets, not byte offsets: the emoji is one character.
        let unicode = "<!-- 😀 -->\n<Button android:id=\"@+id/save\" />";
        let expected = unicode[..unicode.find("<Button").unwrap()].chars().count();
        assert_eq!(view_offset(unicode, "save"), Some(expected));
    }
}
