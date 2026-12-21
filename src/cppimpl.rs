//! C++ implementation generation for a declaration.
//!
//! The IDE offers "Generate implementation" on a C++ declaration: this module
//! parses the declaration, renders an out-of-line definition and checks that
//! the generated braces and parentheses are balanced. Everything is std-only
//! string surgery with no links into the rest of the crate, so the module also
//! compiles on its own with `rustc --test`.

/// Parse a declaration into `(return type, qualified name, parameters)`.
///
/// `parameters` holds `(type, name)` pairs; an unnamed parameter gets an empty
/// name. A line without a parenthesized parameter list is not a declaration we
/// can generate an implementation for, so it yields `None`.
/// `(return type, qualified name, parameters)` of a parsed declaration.
pub type ParsedDeclaration = (String, String, Vec<(String, String)>);

pub fn parse_declaration(line: &str) -> Option<ParsedDeclaration> {
    let line = line.trim();
    let open = line.find('(')?;
    let close = matching_close(line, open)?;

    let head = line[..open].trim();
    if head.is_empty() {
        return None;
    }
    let (return_type, name) = split_head(head);
    if name.is_empty() {
        return None;
    }

    Some((
        return_type.to_string(),
        name.to_string(),
        parse_params(&line[open + 1..close]),
    ))
}

/// Render an out-of-line definition with a placeholder body.
///
/// A name carrying template arguments (`Foo<T>::bar`) needs the template
/// parameter list repeated before the definition, otherwise the generated C++
/// would not compile as a member of a class template.
pub fn definition(decl: &(String, String, Vec<(String, String)>)) -> String {
    let (return_type, name, params) = decl;
    let params = params
        .iter()
        .map(|(ty, name)| match (ty.is_empty(), name.is_empty()) {
            (_, true) => ty.clone(),
            (true, false) => name.clone(),
            (false, false) => format!("{ty} {name}"),
        })
        .collect::<Vec<_>>()
        .join(", ");
    let signature = if return_type.is_empty() {
        format!("{name}({params})")
    } else {
        format!("{return_type} {name}({params})")
    };

    let mut result = String::new();
    let templates = template_params(name);
    if !templates.is_empty() {
        let list = templates
            .iter()
            .map(|param| format!("typename {param}"))
            .collect::<Vec<_>>()
            .join(", ");
        result.push_str(&format!("template <{list}>\n"));
    }
    result.push_str(&signature);
    result.push_str(" {\n    // TODO: implement\n}\n");
    result
}

/// Everything before the function name: `ns::Foo<T>` for `ns::Foo<T>::bar`.
///
/// Unqualified names have no namespace part and return `""`.
pub fn namespace_of(name: &str) -> &str {
    name.rsplit_once("::")
        .map_or("", |(namespace, _)| namespace)
}

/// The class segment of a qualified member name, if there is one.
///
/// `ns::Foo<T>::bar` yields `Foo<T>`. A namespaced free function (`ns::bar`)
/// and an unqualified function have no class, so they yield `None`.
pub fn class_of(name: &str) -> Option<&str> {
    let qualifier = namespace_of(name);
    if qualifier.is_empty() {
        return None;
    }
    if let Some((_, class)) = qualifier.rsplit_once("::") {
        return Some(class);
    }
    // A single qualifier segment is ambiguous (`ns::bar` vs `Widget::bar`).
    // Template arguments or a capitalized name mark it as a type.
    let looks_like_class =
        qualifier.contains('<') || qualifier.chars().next().is_some_and(char::is_uppercase);
    looks_like_class.then_some(qualifier)
}

/// Template parameter names from the first `<...>` group in `line`.
///
/// `typename` / `class` keywords and default arguments are dropped, so
/// `<typename T, typename U = int>` yields `["T", "U"]`.
pub fn template_params(line: &str) -> Vec<String> {
    let Some(open) = line.find('<') else {
        return Vec::new();
    };
    let Some(close) = matching_angle(line, open) else {
        return Vec::new();
    };
    split_top_level(&line[open + 1..close], ',')
        .into_iter()
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(template_name)
        .collect()
}

/// Whether braces and parentheses are balanced outside string and char
/// literals.
pub fn compiles(definition: &str) -> bool {
    let mut braces = 0i32;
    let mut parens = 0i32;
    let mut quote = None;
    let mut escaped = false;

    for character in definition.chars() {
        if let Some(delimiter) = quote {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == delimiter {
                quote = None;
            }
            continue;
        }
        match character {
            '"' | '\'' => quote = Some(character),
            '{' => braces += 1,
            '}' => {
                braces -= 1;
                if braces < 0 {
                    return false;
                }
            }
            '(' => parens += 1,
            ')' => {
                parens -= 1;
                if parens < 0 {
                    return false;
                }
            }
            _ => {}
        }
    }

    quote.is_none() && braces == 0 && parens == 0
}

/// One-line description of a generated definition, e.g. `3 line(s), balanced`.
pub fn summary(definition: &str) -> String {
    let state = if compiles(definition) {
        "balanced"
    } else {
        "unbalanced"
    };
    format!("{} line(s), {state}", definition.lines().count())
}

/// Split `head` into the return type and the qualified function name.
///
/// The name is the last whitespace-separated token; everything before it is the
/// return type (which may be empty for a constructor).
fn split_head(head: &str) -> (&str, &str) {
    match head.rfind(char::is_whitespace) {
        Some(index) => (head[..index].trim_end(), head[index..].trim_start()),
        None => ("", head),
    }
}

/// Parse a comma-separated parameter list.
fn parse_params(text: &str) -> Vec<(String, String)> {
    split_top_level(text, ',')
        .into_iter()
        .map(str::trim)
        .filter(|param| !param.is_empty() && *param != "void")
        .map(parse_param)
        .collect()
}

/// Split one parameter into its type and name.
///
/// `int *p` keeps the pointer with the type (`int*`, `p`) and a default
/// argument is dropped because the generated definition must not repeat it.
fn parse_param(param: &str) -> (String, String) {
    let param = split_top_level(param, '=')[0].trim();
    let Some(index) = param.rfind(char::is_whitespace) else {
        return (param.to_string(), String::new());
    };

    let ty = param[..index].trim_end();
    let (punctuation, name) = split_name(param[index..].trim_start());
    (format!("{ty}{punctuation}"), name.to_string())
}

/// Move leading `*` / `&` markers from a parameter name back onto its type.
fn split_name(name: &str) -> (&str, &str) {
    let end = name
        .find(|character: char| character != '*' && character != '&')
        .unwrap_or(name.len());
    (&name[..end], &name[end..])
}

/// Index of the `)` matching the `(` at `open`.
fn matching_close(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, character) in text[open..].char_indices() {
        match character {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + offset);
                }
            }
            _ => {}
        }
    }
    None
}

/// Index of the `>` matching the `<` at `open`.
fn matching_angle(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, character) in text[open..].char_indices() {
        match character {
            '<' => depth += 1,
            '>' => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + offset);
                }
            }
            _ => {}
        }
    }
    None
}

/// Split on `separator` while ignoring separators nested in `<...>`, `(...)`,
/// `[...]` or `{...}`.
fn split_top_level(text: &str, separator: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut start = 0;

    for (index, character) in text.char_indices() {
        match character {
            '<' | '(' | '[' | '{' => depth += 1,
            '>' | ')' | ']' | '}' => depth -= 1,
            _ if character == separator && depth == 0 => {
                parts.push(&text[start..index]);
                start = index + character.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);
    parts
}

/// Bare parameter name from one template parameter entry.
fn template_name(item: &str) -> String {
    let item = item.trim();
    for keyword in ["typename", "class"] {
        if let Some(rest) = item.strip_prefix(keyword) {
            if rest.starts_with(char::is_whitespace) {
                return rest.split_whitespace().next().unwrap_or("").to_string();
            }
        }
    }
    item.split_whitespace().next().unwrap_or("").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(ty: &str, name: &str) -> (String, String) {
        (ty.to_string(), name.to_string())
    }

    #[test]
    fn parses_namespaced_declaration() {
        assert_eq!(
            parse_declaration("void ns::Foo<T>::bar(int a, const std::string& b);"),
            Some((
                "void".to_string(),
                "ns::Foo<T>::bar".to_string(),
                vec![pair("int", "a"), pair("const std::string&", "b")],
            ))
        );
    }

    #[test]
    fn parses_free_function() {
        assert_eq!(
            parse_declaration("int add(int a, int b);"),
            Some((
                "int".to_string(),
                "add".to_string(),
                vec![pair("int", "a"), pair("int", "b")],
            ))
        );
    }

    #[test]
    fn parses_parameters() {
        assert_eq!(
            parse_declaration("void f(const std::string& name, int count);"),
            Some((
                "void".to_string(),
                "f".to_string(),
                vec![pair("const std::string&", "name"), pair("int", "count")],
            ))
        );
    }

    #[test]
    fn declaration_without_parentheses_is_none() {
        assert_eq!(parse_declaration("int value"), None);
    }

    #[test]
    fn empty_line_is_none() {
        assert_eq!(parse_declaration(""), None);
    }

    #[test]
    fn defines_namespaced_member() {
        let decl = parse_declaration("void ns::Foo<T>::bar(int a, const std::string& b);")
            .expect("declaration");
        assert_eq!(
            definition(&decl),
            "template <typename T>\nvoid ns::Foo<T>::bar(int a, const std::string& b) {\n    // TODO: implement\n}\n"
        );
    }

    #[test]
    fn defines_free_function() {
        let decl = parse_declaration("int add(int a, int b);").expect("declaration");
        assert_eq!(
            definition(&decl),
            "int add(int a, int b) {\n    // TODO: implement\n}\n"
        );
    }

    #[test]
    fn namespace_of_qualified_name() {
        assert_eq!(namespace_of("ns::Foo<T>::bar"), "ns::Foo<T>");
        assert_eq!(namespace_of("add"), "");
    }

    #[test]
    fn class_of_templated_member() {
        assert_eq!(class_of("ns::Foo<T>::bar"), Some("Foo<T>"));
    }

    #[test]
    fn class_of_free_function_is_none() {
        assert_eq!(class_of("add"), None);
        assert_eq!(class_of("ns::bar"), None);
    }

    #[test]
    fn extracts_template_params() {
        assert_eq!(template_params("<T>"), vec!["T".to_string()]);
        assert_eq!(
            template_params("<typename T, typename U>"),
            vec!["T".to_string(), "U".to_string()]
        );
        assert!(template_params("int add(int a, int b)").is_empty());
    }

    #[test]
    fn compiles_balanced_definition() {
        let decl = parse_declaration("int add(int a, int b);").expect("declaration");
        assert!(compiles(&definition(&decl)));
        // A brace inside a string literal is not a block.
        assert!(compiles("void f() {\n    const char* s = \"}\";\n}\n"));
    }

    #[test]
    fn rejects_unbalanced_definition() {
        assert!(!compiles("void f() {"));
        assert!(!compiles("void f()) {}"));
        assert!(!compiles("void f() { const char* s = \"}\";\n"));
    }

    #[test]
    fn summarizes_balanced_definition() {
        let decl = parse_declaration("int add(int a, int b);").expect("declaration");
        assert_eq!(summary(&definition(&decl)), "3 line(s), balanced");
    }
}
