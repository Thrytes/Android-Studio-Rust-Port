//! Local symbol index: finds declarations in a file without a language server.
//!
//! Android Studio's Go to Class / Go to Symbol fall back to a plain scan when no
//! language server is running. This is deliberately not a compiler front end:
//! it is a line scanner for the declaration shapes Kotlin, Java and Groovy
//! developers navigate to. Comments and string literal bodies are blanked out
//! first, so a `class` inside a comment or a `"fun fake("` string never becomes
//! a symbol.

use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SymbolKind {
    Class,
    Interface,
    Enum,
    Function,
    Field,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Declaration {
    pub name: String,
    pub kind: SymbolKind,
    pub path: PathBuf,
    /// 1-based line in the file.
    pub line: usize,
}

/// Declarations found in `text`, tagged with `path`. Lines are 1-based.
pub fn declarations_in(path: &Path, text: &str) -> Vec<Declaration> {
    let mut out = Vec::new();
    let mut state = ScanState::default();
    for (index, raw) in text.lines().enumerate() {
        let code = code_only(raw, &mut state);
        if let Some(declaration) = declaration_on(code.trim(), path, index + 1) {
            out.push(declaration);
        }
    }
    out
}

/// Case-insensitive substring search on the symbol name. An empty query keeps
/// everything, so the caller can show the whole index while the user types.
pub fn matching<'a>(entries: &'a [Declaration], query: &str) -> Vec<&'a Declaration> {
    let needle = query.to_lowercase();
    entries
        .iter()
        .filter(|entry| needle.is_empty() || entry.name.to_lowercase().contains(&needle))
        .collect()
}

/// Keywords that introduce statements, not declarations. Used to reject
/// `if (`, `return foo(` and friends before they are mistaken for methods.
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
    "when",
    "super",
    "this",
];

fn is_control(word: &str) -> bool {
    CONTROL.contains(&word)
}

/// Words that can sit before a declared name: primitives, `var`/`def`, common
/// modifiers and any capitalised type name.
fn is_type_like(word: &str) -> bool {
    matches!(
        word,
        "void"
            | "boolean"
            | "byte"
            | "char"
            | "short"
            | "int"
            | "long"
            | "float"
            | "double"
            | "var"
            | "def"
            | "public"
            | "private"
            | "protected"
            | "internal"
            | "override"
    ) || word
        .chars()
        .next()
        .map(|c| c.is_uppercase())
        .unwrap_or(false)
}

/// What survives across lines while blanking comments and strings.
#[derive(Default)]
struct ScanState {
    block_comment: bool,
    triple_string: bool,
}

/// Blank out comments and string/char literal bodies, keeping the rest of the
/// line intact. Block comments and Kotlin triple-quoted strings continue across
/// lines, so the caller carries the state from one line to the next.
fn code_only(line: &str, state: &mut ScanState) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if state.block_comment {
            if c == '*' && chars.get(i + 1) == Some(&'/') {
                state.block_comment = false;
                i += 2;
            } else {
                i += 1;
            }
            // One space keeps neighbouring tokens apart.
            out.push(' ');
            continue;
        }
        if state.triple_string {
            if c == '"' && chars.get(i + 1) == Some(&'"') && chars.get(i + 2) == Some(&'"') {
                state.triple_string = false;
                i += 3;
            } else {
                i += 1;
            }
            out.push(' ');
            continue;
        }
        if c == '/' && chars.get(i + 1) == Some(&'/') {
            break; // the rest of the line is a comment
        }
        if c == '/' && chars.get(i + 1) == Some(&'*') {
            state.block_comment = true;
            i += 2;
            out.push(' ');
            continue;
        }
        if c == '"' && chars.get(i + 1) == Some(&'"') && chars.get(i + 2) == Some(&'"') {
            state.triple_string = true;
            i += 3;
            out.push(' ');
            continue;
        }
        if c == '"' || c == '\'' {
            let quote = c;
            i += 1;
            while i < chars.len() {
                if chars[i] == '\\' {
                    i += 2;
                    continue;
                }
                if chars[i] == quote {
                    i += 1;
                    break;
                }
                i += 1;
            }
            out.push(' ');
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

/// Identifier words with their char position in the line.
fn words(code: &str) -> Vec<(usize, String)> {
    let chars: Vec<char> = code.chars().collect();
    let mut out = Vec::new();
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

fn declaration_on(line: &str, path: &Path, number: usize) -> Option<Declaration> {
    if line.is_empty() {
        return None;
    }
    let tokens = words(line);
    if tokens.is_empty() {
        return None;
    }
    let chars: Vec<char> = line.chars().collect();

    // First matching shape wins; a line declares one thing in practice.
    let (name, kind) = if let Some(found) = type_declaration(line, &tokens) {
        found
    } else if let Some(name) = kotlin_function(&tokens, &chars) {
        (name, SymbolKind::Function)
    } else if let Some(name) = kotlin_property(&tokens, &chars) {
        (name, SymbolKind::Field)
    } else if let Some(name) = method_name(line, &tokens) {
        (name, SymbolKind::Function)
    } else if let Some(name) = field_like(line, &tokens) {
        (name, SymbolKind::Field)
    } else {
        return None;
    };

    Some(Declaration {
        name,
        kind,
        path: path.to_path_buf(),
        line: number,
    })
}

/// `class`, `interface`, `enum`, `record` and Kotlin `object`.
fn type_declaration(line: &str, tokens: &[(usize, String)]) -> Option<(String, SymbolKind)> {
    let chars: Vec<char> = line.chars().collect();
    for (index, (position, word)) in tokens.iter().enumerate() {
        let kind = match word.as_str() {
            "class" => SymbolKind::Class,
            "interface" => SymbolKind::Interface,
            "enum" => SymbolKind::Enum,
            "record" => SymbolKind::Class,
            "object" => SymbolKind::Class, // Kotlin object / companion object
            _ => continue,
        };
        // `Foo.class` and `Some::class` reference a type, they do not declare one.
        if *position > 0 && matches!(chars.get(position - 1), Some('.') | Some(':')) {
            continue;
        }
        // `enum class Color`: the name follows the second keyword.
        let mut next = index + 1;
        while tokens.get(next).map(|(_, w)| w.as_str()) == Some("class") {
            next += 1;
        }
        let Some((name_position, name)) = tokens.get(next) else {
            continue;
        };
        let keyword_end = tokens[next - 1].0 + tokens[next - 1].1.chars().count();
        // `object : Runnable` has no name; only whitespace may sit between the
        // keyword and the identifier.
        if chars[keyword_end..*name_position]
            .iter()
            .any(|c| !c.is_whitespace())
        {
            continue;
        }
        if !name
            .chars()
            .next()
            .map(|c| c.is_alphabetic())
            .unwrap_or(false)
        {
            continue;
        }
        return Some((name.clone(), kind));
    }
    None
}

/// Kotlin `fun name(`; extension functions (`fun String.foo(`) resolve to the
/// word right before the paren.
fn kotlin_function(tokens: &[(usize, String)], chars: &[char]) -> Option<String> {
    let fun = tokens.iter().position(|(_, w)| w == "fun")?;
    let fun_position = tokens[fun].0;
    let open = chars
        .iter()
        .enumerate()
        .position(|(i, c)| *c == '(' && i > fun_position)?;
    let name = tokens
        .iter()
        .filter(|(p, _)| *p > fun_position && *p < open)
        .last()
        .map(|(_, w)| w.clone())?;
    // `fun interface Foo` is a type declaration, handled before this.
    if name == "interface" {
        return None;
    }
    Some(name)
}

/// Kotlin `val name` / `var name`.
fn kotlin_property(tokens: &[(usize, String)], chars: &[char]) -> Option<String> {
    for (index, (position, word)) in tokens.iter().enumerate() {
        if word != "val" && word != "var" {
            continue;
        }
        let Some((name_position, name)) = tokens.get(index + 1) else {
            continue;
        };
        let end = position + word.chars().count();
        // `val (a, b) = pair` destructures; a `(` sits before the names.
        if chars[end..*name_position]
            .iter()
            .any(|c| !c.is_whitespace())
        {
            continue;
        }
        return Some(name.clone());
    }
    None
}

/// Java/Groovy-style method: a type-like word followed by `name(`. Works at any
/// depth because it does not track braces.
fn method_name(line: &str, tokens: &[(usize, String)]) -> Option<String> {
    let chars: Vec<char> = line.chars().collect();
    let open = chars.iter().position(|c| *c == '(')?;
    let prefix: Vec<&(usize, String)> = tokens
        .iter()
        .filter(|(p, _)| *p < open && (*p == 0 || chars[*p - 1] != '@'))
        .collect();
    if prefix.len() < 2 {
        return None;
    }
    let name = prefix[prefix.len() - 1].1.as_str();
    let before = prefix[prefix.len() - 2].1.as_str();
    let first = prefix[0].1.as_str();
    if is_control(first) || is_control(name) || !is_type_like(before) {
        return None;
    }
    if !name
        .chars()
        .next()
        .map(|c| c.is_alphabetic())
        .unwrap_or(false)
    {
        return None;
    }
    // Assignments and fluent calls are expressions, not declarations.
    if chars[..open].iter().any(|c| matches!(c, '=' | '.')) {
        return None;
    }
    Some(name.to_string())
}

/// Field-like `type name = value` (Java fields, Groovy `def name = ...`).
fn field_like(line: &str, tokens: &[(usize, String)]) -> Option<String> {
    let chars: Vec<char> = line.chars().collect();
    let equals = chars.iter().position(|c| *c == '=')?;
    // `==`, `!=`, `<=` and `>=` compare; they declare nothing.
    let before_equals = equals.checked_sub(1).map(|i| chars[i]);
    if matches!(
        before_equals,
        Some('=') | Some('!') | Some('<') | Some('>')
    ) || chars.get(equals + 1) == Some(&'=')
    {
        return None;
    }
    if chars[..equals]
        .iter()
        .any(|c| matches!(c, '(' | '.'))
    {
        return None;
    }
    let prefix: Vec<&(usize, String)> = tokens.iter().filter(|(p, _)| *p < equals).collect();
    if prefix.len() < 2 {
        return None;
    }
    let name = prefix[prefix.len() - 1].1.as_str();
    let before = prefix[prefix.len() - 2].1.as_str();
    let first = prefix[0].1.as_str();
    if is_control(first) || is_control(name) || !is_type_like(before) {
        return None;
    }
    Some(name.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kotlin_class_object_function_and_property_are_found() {
        let source = "\
package demo

// class Ghost
class Screen {
    companion object Names {
        const val TITLE = \"Hi\"
    }

    fun show(count: Int): Boolean {
        val label = \"class Fake\"
        return true
    }
}
";
        let found = declarations_in(Path::new("Screen.kt"), source);
        let names: Vec<&str> = found.iter().map(|d| d.name.as_str()).collect();
        let screen = found.iter().find(|d| d.name == "Screen").unwrap();
        assert_eq!(screen.kind, SymbolKind::Class);
        assert_eq!(screen.line, 4);
        assert!(names.contains(&"Names"), "{names:?}");
        assert!(names.contains(&"TITLE"), "{names:?}");
        assert!(names.contains(&"show"), "{names:?}");
        assert!(names.contains(&"label"), "{names:?}");
        assert!(!names.contains(&"Ghost"), "{names:?}");
        assert!(!names.contains(&"Fake"), "{names:?}");
    }

    #[test]
    fn java_types_interfaces_enums_and_methods_are_found() {
        let source = "\
public class MainActivity extends Activity {
    private static final String TAG = \"Main\";

    @Override
    protected void onCreate(Bundle state) {
        if (state != null) {
            super.onCreate(state);
        }
    }

    int add(int a, int b) {
        return a + b;
    }
}

interface Shape {
    double area();
}

enum Color { RED, GREEN }
";
        let found = declarations_in(Path::new("MainActivity.java"), source);
        let names: Vec<&str> = found.iter().map(|d| d.name.as_str()).collect();
        assert!(names.contains(&"MainActivity"), "{names:?}");
        assert!(names.contains(&"TAG"), "{names:?}");
        assert!(names.contains(&"onCreate"), "{names:?}");
        assert!(names.contains(&"add"), "{names:?}");
        assert!(names.contains(&"Shape"), "{names:?}");
        assert!(names.contains(&"area"), "{names:?}");
        assert!(names.contains(&"Color"), "{names:?}");
        assert!(!names.contains(&"if"), "{names:?}");
        assert!(!names.contains(&"super"), "{names:?}");

        let kind = |name: &str| found.iter().find(|d| d.name == name).unwrap().kind;
        assert_eq!(kind("MainActivity"), SymbolKind::Class);
        assert_eq!(kind("Shape"), SymbolKind::Interface);
        assert_eq!(kind("Color"), SymbolKind::Enum);
        assert_eq!(kind("add"), SymbolKind::Function);
        assert_eq!(kind("TAG"), SymbolKind::Field);
    }

    #[test]
    fn comments_and_string_bodies_do_not_produce_symbols() {
        let source = "// class Hidden\n/* fun hidden() {\n val nope = 1\n} */\nclass Visible\n";
        let found = declarations_in(Path::new("a.kt"), source);
        let names: Vec<&str> = found.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, vec!["Visible"]);
    }

    #[test]
    fn matching_is_case_insensitive_and_empty_query_returns_all() {
        let entries = vec![
            Declaration {
                name: "MainActivity".to_string(),
                kind: SymbolKind::Class,
                path: PathBuf::from("a.java"),
                line: 1,
            },
            Declaration {
                name: "onCreate".to_string(),
                kind: SymbolKind::Function,
                path: PathBuf::from("a.java"),
                line: 5,
            },
        ];
        assert_eq!(matching(&entries, "main").len(), 1);
        assert_eq!(matching(&entries, "CREATE")[0].name, "onCreate");
        assert_eq!(matching(&entries, "").len(), 2);
        assert!(matching(&entries, "missing").is_empty());
    }
}
