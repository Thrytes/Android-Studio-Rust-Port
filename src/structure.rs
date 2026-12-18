//! A small file outline, used by the Structure tool window.
//!
//! This is deliberately not a compiler front end: it is a line-oriented scanner
//! that finds the declarations a developer looks for when navigating a file
//! (types, methods, Kotlin functions/properties and XML elements). It skips
//! comments and string literals so braces and keywords inside them are ignored.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemKind {
    Class,
    Interface,
    Enum,
    Method,
    Field,
    Element,
}

impl ItemKind {
    /// Single letter shown in the tool window; the bundled font has no icons.
    pub fn badge(self) -> &'static str {
        match self {
            ItemKind::Class => "C",
            ItemKind::Interface => "I",
            ItemKind::Enum => "E",
            ItemKind::Method => "M",
            ItemKind::Field => "F",
            ItemKind::Element => "<",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub label: String,
    pub kind: ItemKind,
    /// 1-based line in the file.
    pub line: usize,
    /// Nesting depth, used for indentation in the tool window.
    pub depth: usize,
}

/// Parse `text` into outline items. Unknown file types produce no items.
pub fn parse(text: &str, extension: &str) -> Vec<Item> {
    match extension {
        "xml" => xml(text),
        "java" | "kt" | "kts" | "gradle" => code(text, extension),
        _ => Vec::new(),
    }
}

/// Convert language-server document symbols into outline items. The server's
/// hierarchy becomes `depth`, and its 0-based lines become 1-based.
pub fn from_lsp_symbols(symbols: &[crate::lsp::DocumentSymbol]) -> Vec<Item> {
    fn walk(symbols: &[crate::lsp::DocumentSymbol], depth: usize, items: &mut Vec<Item>) {
        for symbol in symbols {
            items.push(Item {
                label: symbol.name.clone(),
                kind: kind_from_lsp(symbol.kind),
                line: symbol.line + 1,
                depth,
            });
            walk(&symbol.children, depth + 1, items);
        }
    }
    let mut items = Vec::new();
    walk(symbols, 0, &mut items);
    items
}

fn kind_from_lsp(kind: u64) -> ItemKind {
    match kind {
        5 | 23 => ItemKind::Class,          // Class, Struct
        11 => ItemKind::Interface,          // Interface
        10 => ItemKind::Enum,               // Enum
        6 | 9 | 12 => ItemKind::Method,     // Method, Constructor, Function
        7 | 8 | 13 | 14 => ItemKind::Field, // Property, Field, Variable, Constant
        1..=4 => ItemKind::Element,         // File, Module, Namespace, Package
        _ => ItemKind::Field,
    }
}

const CONTROL: &[&str] = &[
    "if",
    "for",
    "while",
    "switch",
    "catch",
    "return",
    "new",
    "else",
    "throw",
    "assert",
    "case",
    "do",
    "try",
    "synchronized",
    "yield",
];

/// Count `{` minus `}`, ignoring comments and string/char literals. A block
/// comment that continues on the next line is handled by `in_comment`.
fn brace_delta(line: &str, in_comment: &mut bool) -> i32 {
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    let mut delta = 0;
    let mut quote: Option<char> = None;
    while i < chars.len() {
        let c = chars[i];
        if *in_comment {
            if c == '*' && chars.get(i + 1) == Some(&'/') {
                *in_comment = false;
                i += 2;
                continue;
            }
            i += 1;
            continue;
        }
        if let Some(q) = quote {
            if c == '\\' {
                i += 2;
                continue;
            }
            if c == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if c == '/' && chars.get(i + 1) == Some(&'/') {
            break;
        }
        if c == '/' && chars.get(i + 1) == Some(&'*') {
            *in_comment = true;
            i += 2;
            continue;
        }
        if c == '"' || c == '\'' {
            quote = Some(c);
            i += 1;
            continue;
        }
        if c == '{' {
            delta += 1;
        } else if c == '}' {
            delta -= 1;
        }
        i += 1;
    }
    delta
}

/// Remove a trailing line comment so declarations can be matched on code only.
fn code_part(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i + 1 < bytes.len() {
        if bytes[i] == b'/' && bytes[i + 1] == b'/' {
            return &line[..i];
        }
        if bytes[i] == b'"' {
            // Skip the literal so `"http://"` is not cut in half.
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'"' {
                    break;
                }
                i += 1;
            }
        }
        i += 1;
    }
    line
}

fn words(code: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let chars: Vec<char> = code.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_alphabetic() || chars[i] == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            out.push((start, chars[start..i].iter().collect()));
        } else {
            i += 1;
        }
    }
    out
}

fn code(text: &str, extension: &str) -> Vec<Item> {
    let mut items = Vec::new();
    let mut depth: i32 = 0;
    let mut in_comment = false;

    for (index, raw) in text.lines().enumerate() {
        let line_number = index + 1;
        // A line that starts inside a block comment declares nothing until
        // the comment closes; only the text after `*/` is code.
        let visible = if in_comment {
            match raw.find("*/") {
                Some(end) => &raw[end + 2..],
                None => "",
            }
        } else {
            raw
        };
        let code = code_part(visible);
        let trimmed = code.trim();

        if !trimmed.is_empty() && !trimmed.starts_with('@') {
            let tokens = words(trimmed);
            let mut declared = false;

            // Type declarations: `class`, `interface`, `enum`, `record`, Kotlin `object`.
            for (position, word) in &tokens {
                let kind = match word.as_str() {
                    "class" => Some(ItemKind::Class),
                    "interface" => Some(ItemKind::Interface),
                    "enum" => Some(ItemKind::Enum),
                    "record" => Some(ItemKind::Class),
                    "object" if extension == "kt" => Some(ItemKind::Class),
                    _ => None,
                };
                let Some(kind) = kind else { continue };
                // `Foo.class` and `SomeClass::class` reference a class rather
                // than declaring one.
                if *position > 0 && trimmed.chars().nth(position - 1) == Some('.') {
                    continue;
                }
                // `enum class Color` and `companion object`: the keyword itself
                // is never the declared name, so take the token after it until
                // a real identifier appears.
                let Some((_, name)) = tokens.iter().filter(|(p, _)| p > position).find(|(_, w)| {
                    !matches!(w.as_str(), "class" | "interface" | "enum" | "record")
                }) else {
                    continue;
                };
                if !name
                    .chars()
                    .next()
                    .map(|c| c.is_alphabetic())
                    .unwrap_or(false)
                {
                    continue;
                }
                items.push(Item {
                    label: name.clone(),
                    kind,
                    line: line_number,
                    depth: depth.max(0) as usize,
                });
                declared = true;
                break;
            }

            // Kotlin `fun name(` / `val name` / `var name`.
            if !declared && extension == "kt" {
                if let Some((position, _)) = tokens.iter().find(|(_, w)| w == "fun") {
                    if let Some((_, name)) = tokens.iter().find(|(p, _)| p > position) {
                        items.push(Item {
                            label: format!("{}()", name),
                            kind: ItemKind::Method,
                            line: line_number,
                            depth: depth.max(0) as usize,
                        });
                        declared = true;
                    }
                } else if let Some((position, _)) =
                    tokens.iter().find(|(_, w)| w == "val" || w == "var")
                {
                    if let Some((_, name)) = tokens.iter().find(|(p, _)| p > position) {
                        items.push(Item {
                            label: name.clone(),
                            kind: ItemKind::Field,
                            line: line_number,
                            depth: depth.max(0) as usize,
                        });
                        declared = true;
                    }
                }
            }

            // Methods: a top-level `(` with an identifier before it, on a line
            // that closes a statement or opens a body.
            if !declared && depth > 0 {
                if let Some(open) = trimmed.find('(') {
                    let prefix = trimmed[..open].trim();
                    let closes = trimmed.ends_with('{')
                        || trimmed.ends_with(';')
                        || trimmed.ends_with(')')
                        || trimmed.contains(") {");
                    let first = prefix.split_whitespace().next().unwrap_or("");
                    let assignment = prefix.contains('=');
                    if closes && !assignment && !CONTROL.contains(&first) && !first.is_empty() {
                        if let Some(name) = prefix.split_whitespace().last() {
                            if !name.contains('"')
                                && !name.contains('>')
                                && name.chars().next().map(|c| c.is_alphabetic()) == Some(true)
                            {
                                items.push(Item {
                                    label: format!("{name}()"),
                                    kind: ItemKind::Method,
                                    line: line_number,
                                    depth: depth.max(0) as usize,
                                });
                                declared = true;
                            }
                        }
                    }
                }
            }

            // Fields: a declaration ending in `;` inside a type body.
            if !declared && depth > 0 {
                if trimmed.ends_with(';') && !trimmed.contains('(') {
                    let first = trimmed.split_whitespace().next().unwrap_or("");
                    if !CONTROL.contains(&first) && !first.starts_with('}') && trimmed.len() > 2 {
                        let label: String = trimmed.trim_end_matches(';').trim().to_string();
                        let label = if label.chars().count() > 48 {
                            format!("{}…", label.chars().take(48).collect::<String>())
                        } else {
                            label
                        };
                        items.push(Item {
                            label,
                            kind: ItemKind::Field,
                            line: line_number,
                            depth: depth.max(0) as usize,
                        });
                    }
                }
            }
        }

        depth = (depth + brace_delta(raw, &mut in_comment)).max(0);
    }

    items
}

fn xml(text: &str) -> Vec<Item> {
    let mut items = Vec::new();
    let mut stack: Vec<String> = Vec::new();

    for (index, line) in text.lines().enumerate() {
        let chars: Vec<char> = line.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            if chars[i] != '<' {
                i += 1;
                continue;
            }
            let mut j = i + 1;
            let closing = chars.get(j) == Some(&'/');
            if closing {
                j += 1;
            }
            // Skip declarations, processing instructions and comments.
            if matches!(chars.get(j), Some('?') | Some('!')) {
                i = j;
                continue;
            }
            let start = j;
            while j < chars.len()
                && (chars[j].is_alphanumeric() || matches!(chars[j], '_' | ':' | '-' | '.'))
            {
                j += 1;
            }
            let name: String = chars[start..j].iter().collect();
            let mut self_closing = false;
            while j < chars.len() && chars[j] != '>' {
                j += 1;
            }
            if chars.get(j) == Some(&'>') && j > 0 && chars[j - 1] == '/' {
                self_closing = true;
            }

            if closing {
                if stack.last().map(String::as_str) == Some(name.as_str()) {
                    stack.pop();
                }
            } else if !name.is_empty() {
                items.push(Item {
                    label: name.clone(),
                    kind: ItemKind::Element,
                    line: index + 1,
                    depth: stack.len(),
                });
                if !self_closing {
                    stack.push(name);
                }
            }
            i = j + 1;
        }
    }

    items
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn java_classes_and_methods_are_listed_in_order() {
        let source = "\
package dev.rstudio.fixture;

/** A demo activity. */
public class MainActivity extends Activity {
    private static final String TAG = \"Main\";

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        if (state != null) {
            return;
        }
    }

    int add(int a, int b) {
        return a + b;
    }
}
";
        let items = parse(source, "java");
        let labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
        assert_eq!(labels[0], "MainActivity");
        assert_eq!(items[0].kind, ItemKind::Class);
        assert_eq!(items[0].line, 4);
        assert!(
            labels.iter().any(|l| l.starts_with("onCreate")),
            "missing onCreate: {labels:?}"
        );
        assert!(
            !labels.iter().any(|l| l.starts_with("if")),
            "control flow leaked into the outline: {labels:?}"
        );
        assert!(
            labels.iter().any(|l| l.starts_with("add")),
            "missing add(): {labels:?}"
        );
        assert_eq!(items[0].depth, 0);
        assert!(items[1].depth >= 1);
    }

    #[test]
    fn braces_inside_strings_and_comments_do_not_change_depth() {
        let source = "class A {\n  String s = \"}\"; // }\n  /* } */\n  void f() { }\n}\n";
        let items = parse(source, "java");
        let labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
        assert_eq!(labels[0], "A");
        assert!(
            labels.iter().any(|l| l.starts_with("String s")),
            "{labels:?}"
        );
        let method = items.iter().find(|i| i.label == "f()").expect("f()");
        assert_eq!(
            method.depth, 1,
            "a brace inside a string or comment changed the nesting depth"
        );
    }

    #[test]
    fn kotlin_functions_and_properties_are_listed() {
        let source = "class Screen {\n  val title: String = \"Hi\"\n  fun show(): Boolean {\n    return true\n  }\n}\n";
        let items = parse(source, "kt");
        let labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
        assert!(labels.contains(&"Screen"), "{labels:?}");
        assert!(labels.contains(&"show()"), "{labels:?}");
        assert!(labels.contains(&"title"), "{labels:?}");
    }

    #[test]
    fn xml_elements_are_nested_by_tag() {
        let source = "<resources>\n  <string name=\"a\">One</string>\n  <plurals name=\"b\">\n    <item>Two</item>\n  </plurals>\n</resources>\n";
        let items = parse(source, "xml");
        let labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
        assert_eq!(labels, vec!["resources", "string", "plurals", "item"]);
        assert_eq!(items[0].depth, 0);
        assert_eq!(items[1].depth, 1);
        assert_eq!(items[3].depth, 2);
    }

    #[test]
    fn unknown_files_have_no_outline() {
        assert!(parse("hello", "txt").is_empty());
    }

    #[test]
    fn invalid_kotlin_keeps_surrounding_declarations_and_recovers() {
        // An unterminated call is what typing looks like mid-edit.
        let broken = "\
class Kept {
    fun before() {}

    fun half(   // missing close paren and body

    fun after() {}
}
";
        let items = parse(broken, "kt");
        let labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
        assert!(labels.contains(&"Kept"), "{labels:?}");
        assert!(labels.contains(&"before()"), "{labels:?}");
        assert!(labels.contains(&"half()"), "{labels:?}");
        assert!(labels.contains(&"after()"), "{labels:?}");

        // After the repair the outline still holds every declaration.
        let repaired = broken.replace(
            "fun half(   // missing close paren and body",
            "fun half() {}",
        );
        let items = parse(&repaired, "kt");
        let labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
        assert!(labels.contains(&"Kept"), "{labels:?}");
        assert!(labels.contains(&"before()"), "{labels:?}");
        assert!(labels.contains(&"half()"), "{labels:?}");
        assert!(labels.contains(&"after()"), "{labels:?}");
    }

    #[test]
    fn an_unterminated_comment_hides_its_span_and_recovers() {
        let broken = "\
class Outer {
    /* note without an end
    fun hidden() {}
}
fun after() {}
";
        let items = parse(broken, "kt");
        let labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
        assert!(labels.contains(&"Outer"), "{labels:?}");
        assert!(!labels.contains(&"hidden()"), "inside the comment: {labels:?}");
        assert!(
            !labels.contains(&"after()"),
            "an open comment runs to the end: {labels:?}"
        );

        // Repair: close the comment before the class brace.
        let repaired = broken.replace("}\nfun after", "*/\n}\nfun after");
        let items = parse(&repaired, "kt");
        let labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
        assert!(labels.contains(&"Outer"), "{labels:?}");
        assert!(!labels.contains(&"hidden()"), "still commented: {labels:?}");
        assert!(labels.contains(&"after()"), "{labels:?}");
    }

    #[test]
    fn pathological_kotlin_never_panics() {
        for source in [
            "class {\n",
            "fun \n",
            "}\n}\n}\n",
            "class A { val s = \"\"\"\n{\n",
            "/*\nclass Hidden\n",
            "\u{0}\u{1}class B {\n",
            "class É { fun ü() {} }\n",
            "class A { fun b( \n class C {\n",
            "class A<T {\n class B {\n",
            "import static a.b.;\nclass D {\n",
        ] {
            let _ = parse(source, "kt");
            let _ = parse(source, "java");
        }
    }

    #[test]
    fn incomplete_java_generics_nested_classes_and_a_bad_import_survive() {
        // Mid-edit Java: an unclosed generic, an incomplete call, a half-typed
        // static import, and a nested class.
        let broken = "\
package demo;
import static java.util.Collections.;
public class Box<T {
    void before() {}
    List<String> broken(
    class Nested {
        void inner() {}
    }
    void after() {}
}
";
        let items = parse(broken, "java");
        let labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
        assert!(labels.contains(&"Box"), "{labels:?}");
        assert!(labels.contains(&"before()"), "{labels:?}");
        assert!(labels.contains(&"Nested"), "{labels:?}");
        assert!(
            labels.iter().any(|label| label.starts_with("inner")),
            "{labels:?}"
        );
        assert!(labels.contains(&"after()"), "{labels:?}");

        let nested = items.iter().find(|i| i.label == "Nested").expect("Nested");
        let inner = items
            .iter()
            .find(|i| i.label.starts_with("inner"))
            .expect("inner");
        assert_eq!(nested.depth, 1, "nested class one level down");
        assert_eq!(inner.depth, 2, "method inside the nested class");

        // Repair the generic and the call: the outline keeps the old
        // declarations and gains the fixed one.
        let repaired = broken
            .replace("Box<T {", "Box<T> {")
            .replace("List<String> broken(", "List<String> broken() {");
        let items = parse(&repaired, "java");
        let labels: Vec<&str> = items.iter().map(|i| i.label.as_str()).collect();
        assert!(labels.contains(&"Box"), "{labels:?}");
        assert!(labels.contains(&"before()"), "{labels:?}");
        assert!(labels.contains(&"Nested"), "{labels:?}");
        assert!(labels.contains(&"after()"), "{labels:?}");
        assert!(
            labels.iter().any(|label| label.starts_with("broken")),
            "{labels:?}"
        );
    }

    #[test]
    fn lsp_symbols_become_a_nested_outline() {
        let symbols = vec![crate::lsp::DocumentSymbol {
            name: "Screen".to_string(),
            kind: 5,
            line: 3,
            children: vec![crate::lsp::DocumentSymbol {
                name: "show()".to_string(),
                kind: 6,
                line: 5,
                children: Vec::new(),
            }],
        }];
        let items = from_lsp_symbols(&symbols);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].label, "Screen");
        assert_eq!(items[0].kind, ItemKind::Class);
        assert_eq!(items[0].line, 4);
        assert_eq!(items[0].depth, 0);
        assert_eq!(items[1].kind, ItemKind::Method);
        assert_eq!(items[1].depth, 1);
    }
}
