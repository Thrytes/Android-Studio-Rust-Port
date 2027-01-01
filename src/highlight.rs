//! Minimal, original syntax colouring for the editor.
//!
//! Deliberately simple: a single pass that classifies comments, strings, numbers,
//! keywords and annotations for Java, and tags/attributes/strings for XML. It is
//! not a parser; it keeps the demo readable without pulling in a grammar engine.

use eframe::egui::text::LayoutJob;
use eframe::egui::{Color32, FontId, TextFormat};

const BASE: Color32 = Color32::from_rgb(0xA9, 0xB7, 0xC6);
const KEYWORD: Color32 = Color32::from_rgb(0xCF, 0x8E, 0x6D);
const STRING: Color32 = Color32::from_rgb(0x6A, 0x87, 0x59);
const COMMENT: Color32 = Color32::from_rgb(0x7A, 0x7E, 0x85);
const NUMBER: Color32 = Color32::from_rgb(0x2A, 0xAC, 0xB8);
const ANNOTATION: Color32 = Color32::from_rgb(0xB3, 0xAE, 0x60);
const TAG: Color32 = Color32::from_rgb(0xE8, 0xBF, 0x6A);
const ATTR: Color32 = Color32::from_rgb(0xBA, 0xBA, 0xBA);
const INJECTION: Color32 = Color32::from_rgb(0xC6, 0x7D, 0xB0);

const JAVA_KEYWORDS: &[&str] = &[
    "abstract",
    "assert",
    "boolean",
    "break",
    "byte",
    "case",
    "catch",
    "char",
    "class",
    "const",
    "continue",
    "default",
    "do",
    "double",
    "else",
    "enum",
    "extends",
    "final",
    "finally",
    "float",
    "for",
    "goto",
    "if",
    "implements",
    "import",
    "instanceof",
    "int",
    "interface",
    "long",
    "native",
    "new",
    "package",
    "private",
    "protected",
    "public",
    "return",
    "short",
    "static",
    "strictfp",
    "super",
    "switch",
    "synchronized",
    "this",
    "throw",
    "throws",
    "transient",
    "try",
    "void",
    "volatile",
    "while",
    "var",
    "record",
    "sealed",
    "yield",
    "true",
    "false",
    "null",
];

const RUST_KEYWORDS: &[&str] = &[
    "as",
    "async",
    "await",
    "break",
    "const",
    "continue",
    "crate",
    "dyn",
    "else",
    "enum",
    "extern",
    "false",
    "fn",
    "for",
    "if",
    "impl",
    "in",
    "let",
    "loop",
    "match",
    "mod",
    "move",
    "mut",
    "pub",
    "ref",
    "return",
    "self",
    "Self",
    "static",
    "struct",
    "super",
    "trait",
    "true",
    "type",
    "unsafe",
    "use",
    "where",
    "while",
    "union",
    "macro_rules",
    "u8",
    "u16",
    "u32",
    "u64",
    "u128",
    "usize",
    "i8",
    "i16",
    "i32",
    "i64",
    "i128",
    "isize",
    "f32",
    "f64",
    "bool",
    "char",
    "str",
    "String",
    "Option",
    "Some",
    "None",
    "Result",
    "Ok",
    "Err",
    "Vec",
    "Box",
];

const DART_KEYWORDS: &[&str] = &[
    "abstract",
    "as",
    "assert",
    "async",
    "await",
    "base",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "covariant",
    "default",
    "deferred",
    "do",
    "dynamic",
    "else",
    "enum",
    "export",
    "extends",
    "extension",
    "external",
    "factory",
    "false",
    "final",
    "finally",
    "for",
    "get",
    "hide",
    "if",
    "implements",
    "import",
    "in",
    "interface",
    "is",
    "late",
    "library",
    "mixin",
    "new",
    "null",
    "of",
    "on",
    "operator",
    "part",
    "required",
    "rethrow",
    "return",
    "sealed",
    "set",
    "show",
    "static",
    "super",
    "switch",
    "sync",
    "this",
    "throw",
    "true",
    "try",
    "type",
    "typedef",
    "var",
    "void",
    "when",
    "while",
    "with",
    "yield",
    "bool",
    "double",
    "int",
    "num",
    "String",
    "Object",
    "List",
    "Map",
    "Set",
    "Iterable",
    "Future",
    "Stream",
    "Null",
    "Never",
];

const KOTLIN_KEYWORDS: &[&str] = &[
    "actual",
    "abstract",
    "annotation",
    "as",
    "break",
    "by",
    "catch",
    "class",
    "companion",
    "const",
    "constructor",
    "continue",
    "crossinline",
    "data",
    "do",
    "else",
    "enum",
    "expect",
    "external",
    "false",
    "final",
    "finally",
    "for",
    "fun",
    "get",
    "if",
    "import",
    "in",
    "infix",
    "init",
    "inline",
    "inner",
    "interface",
    "internal",
    "is",
    "lateinit",
    "noinline",
    "null",
    "object",
    "open",
    "operator",
    "out",
    "override",
    "package",
    "private",
    "protected",
    "public",
    "reified",
    "return",
    "sealed",
    "set",
    "super",
    "suspend",
    "tailrec",
    "this",
    "throw",
    "true",
    "try",
    "typealias",
    "typeof",
    "val",
    "var",
    "vararg",
    "when",
    "where",
    "while",
    "Boolean",
    "Byte",
    "Char",
    "Double",
    "Float",
    "Int",
    "Long",
    "Nothing",
    "Short",
    "String",
    "Unit",
];

const TYPESCRIPT_KEYWORDS: &[&str] = &[
    "abstract",
    "any",
    "as",
    "asserts",
    "async",
    "await",
    "bigint",
    "boolean",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "constructor",
    "continue",
    "debugger",
    "declare",
    "default",
    "delete",
    "do",
    "else",
    "enum",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "from",
    "function",
    "get",
    "if",
    "implements",
    "import",
    "in",
    "infer",
    "instanceof",
    "interface",
    "is",
    "keyof",
    "let",
    "module",
    "namespace",
    "never",
    "new",
    "null",
    "number",
    "object",
    "of",
    "override",
    "package",
    "private",
    "protected",
    "public",
    "readonly",
    "require",
    "return",
    "satisfies",
    "set",
    "static",
    "string",
    "super",
    "switch",
    "symbol",
    "this",
    "throw",
    "true",
    "try",
    "type",
    "typeof",
    "undefined",
    "unknown",
    "var",
    "void",
    "while",
    "with",
    "yield",
];

const JAVASCRIPT_KEYWORDS: &[&str] = &[
    "async",
    "await",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "debugger",
    "default",
    "delete",
    "do",
    "else",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "from",
    "function",
    "get",
    "if",
    "import",
    "in",
    "instanceof",
    "let",
    "new",
    "null",
    "of",
    "return",
    "set",
    "static",
    "super",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "undefined",
    "var",
    "void",
    "while",
    "with",
    "yield",
];

const PYTHON_KEYWORDS: &[&str] = &[
    "False", "None", "True", "and", "as", "assert", "async", "await", "break", "case", "class",
    "cls", "continue", "def", "del", "dict", "elif", "else", "except", "finally", "float", "for",
    "from", "global", "if", "import", "in", "int", "is", "lambda", "list", "match", "nonlocal",
    "not", "or", "pass", "raise", "return", "self", "set", "str", "tuple", "try", "while", "with",
    "yield",
];

const GO_KEYWORDS: &[&str] = &[
    "append",
    "bool",
    "break",
    "byte",
    "cap",
    "case",
    "chan",
    "close",
    "complex128",
    "complex64",
    "const",
    "continue",
    "copy",
    "default",
    "defer",
    "delete",
    "else",
    "error",
    "fallthrough",
    "false",
    "float32",
    "float64",
    "for",
    "func",
    "go",
    "goto",
    "if",
    "import",
    "int",
    "int16",
    "int32",
    "int64",
    "int8",
    "interface",
    "iota",
    "len",
    "make",
    "map",
    "new",
    "nil",
    "package",
    "range",
    "return",
    "rune",
    "select",
    "string",
    "struct",
    "switch",
    "true",
    "type",
    "uint",
    "uint16",
    "uint32",
    "uint64",
    "uint8",
    "uintptr",
    "var",
];

const C_CPP_KEYWORDS: &[&str] = &[
    "alignas",
    "alignof",
    "auto",
    "bool",
    "break",
    "case",
    "catch",
    "char",
    "class",
    "const",
    "constexpr",
    "continue",
    "co_await",
    "co_return",
    "co_yield",
    "decltype",
    "default",
    "delete",
    "do",
    "double",
    "else",
    "enum",
    "explicit",
    "export",
    "extern",
    "false",
    "final",
    "float",
    "for",
    "friend",
    "goto",
    "if",
    "inline",
    "int",
    "long",
    "mutable",
    "namespace",
    "new",
    "noexcept",
    "nullptr",
    "operator",
    "override",
    "private",
    "protected",
    "public",
    "register",
    "requires",
    "restrict",
    "return",
    "short",
    "signed",
    "sizeof",
    "static",
    "struct",
    "switch",
    "template",
    "this",
    "throw",
    "true",
    "try",
    "typedef",
    "typeid",
    "typename",
    "union",
    "unsigned",
    "using",
    "virtual",
    "void",
    "volatile",
    "wchar_t",
    "while",
    "size_t",
    "string",
    "vector",
];

const CSHARP_KEYWORDS: &[&str] = &[
    "abstract",
    "as",
    "async",
    "await",
    "base",
    "bool",
    "break",
    "byte",
    "case",
    "catch",
    "char",
    "checked",
    "class",
    "const",
    "continue",
    "decimal",
    "default",
    "delegate",
    "do",
    "double",
    "dynamic",
    "else",
    "enum",
    "event",
    "explicit",
    "extern",
    "false",
    "finally",
    "fixed",
    "float",
    "for",
    "foreach",
    "goto",
    "if",
    "implicit",
    "in",
    "init",
    "int",
    "interface",
    "internal",
    "is",
    "lock",
    "long",
    "namespace",
    "new",
    "null",
    "object",
    "operator",
    "out",
    "override",
    "params",
    "private",
    "protected",
    "public",
    "readonly",
    "record",
    "ref",
    "return",
    "sbyte",
    "sealed",
    "short",
    "sizeof",
    "stackalloc",
    "static",
    "string",
    "struct",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "uint",
    "ulong",
    "unchecked",
    "unsafe",
    "ushort",
    "using",
    "var",
    "virtual",
    "void",
    "volatile",
    "while",
    "with",
];

const PHP_KEYWORDS: &[&str] = &[
    "abstract",
    "and",
    "array",
    "as",
    "bool",
    "break",
    "callable",
    "case",
    "catch",
    "class",
    "clone",
    "const",
    "continue",
    "declare",
    "default",
    "do",
    "echo",
    "else",
    "elseif",
    "empty",
    "enum",
    "eval",
    "exit",
    "extends",
    "false",
    "final",
    "finally",
    "float",
    "fn",
    "for",
    "foreach",
    "function",
    "global",
    "goto",
    "if",
    "implements",
    "include",
    "instanceof",
    "int",
    "interface",
    "isset",
    "iterable",
    "list",
    "match",
    "mixed",
    "namespace",
    "never",
    "new",
    "null",
    "object",
    "or",
    "parent",
    "print",
    "private",
    "protected",
    "public",
    "readonly",
    "require",
    "return",
    "self",
    "static",
    "string",
    "switch",
    "throw",
    "trait",
    "true",
    "try",
    "unset",
    "use",
    "var",
    "void",
    "while",
    "xor",
    "yield",
];

const SWIFT_KEYWORDS: &[&str] = &[
    "Any",
    "Self",
    "actor",
    "any",
    "as",
    "associatedtype",
    "async",
    "await",
    "break",
    "case",
    "catch",
    "class",
    "continue",
    "convenience",
    "default",
    "defer",
    "deinit",
    "do",
    "dynamic",
    "else",
    "enum",
    "extension",
    "fallthrough",
    "false",
    "fileprivate",
    "final",
    "for",
    "func",
    "guard",
    "if",
    "import",
    "in",
    "indirect",
    "init",
    "inout",
    "internal",
    "is",
    "lazy",
    "let",
    "mutating",
    "nil",
    "nonmutating",
    "open",
    "operator",
    "optional",
    "override",
    "private",
    "protocol",
    "public",
    "repeat",
    "required",
    "rethrows",
    "return",
    "self",
    "some",
    "static",
    "struct",
    "subscript",
    "super",
    "switch",
    "throw",
    "throws",
    "true",
    "try",
    "typealias",
    "unowned",
    "var",
    "weak",
    "where",
    "while",
];

const LUA_KEYWORDS: &[&str] = &[
    "and", "break", "do", "else", "elseif", "end", "false", "for", "function", "goto", "if", "in",
    "local", "nil", "not", "or", "repeat", "return", "then", "true", "until", "while",
];

const RUBY_KEYWORDS: &[&str] = &[
    "BEGIN",
    "END",
    "alias",
    "and",
    "attr_accessor",
    "attr_reader",
    "attr_writer",
    "begin",
    "break",
    "case",
    "class",
    "def",
    "defined?",
    "do",
    "else",
    "elsif",
    "end",
    "ensure",
    "extend",
    "false",
    "for",
    "if",
    "in",
    "include",
    "module",
    "next",
    "nil",
    "not",
    "or",
    "redo",
    "require",
    "require_relative",
    "rescue",
    "retry",
    "return",
    "self",
    "super",
    "then",
    "true",
    "undef",
    "unless",
    "until",
    "when",
    "while",
    "yield",
];

const SHELL_KEYWORDS: &[&str] = &[
    "alias", "break", "case", "cd", "continue", "declare", "do", "done", "echo", "elif", "else",
    "esac", "eval", "exec", "exit", "export", "false", "fi", "for", "function", "if", "in",
    "local", "printf", "pwd", "read", "readonly", "return", "select", "set", "shift", "source",
    "then", "time", "true", "trap", "typeset", "unset", "until", "wait", "while",
];

const SQL_KEYWORDS: &[&str] = &[
    "all",
    "alter",
    "and",
    "as",
    "asc",
    "avg",
    "begin",
    "between",
    "by",
    "case",
    "cast",
    "check",
    "coalesce",
    "commit",
    "constraint",
    "count",
    "create",
    "default",
    "delete",
    "desc",
    "distinct",
    "drop",
    "else",
    "end",
    "exists",
    "false",
    "foreign",
    "from",
    "full",
    "group",
    "having",
    "if",
    "in",
    "index",
    "inner",
    "insert",
    "into",
    "is",
    "join",
    "key",
    "left",
    "like",
    "limit",
    "max",
    "min",
    "not",
    "null",
    "offset",
    "on",
    "or",
    "order",
    "outer",
    "over",
    "partition",
    "primary",
    "procedure",
    "recursive",
    "references",
    "replace",
    "returns",
    "right",
    "rollback",
    "select",
    "set",
    "sum",
    "table",
    "then",
    "transaction",
    "trigger",
    "true",
    "union",
    "unique",
    "update",
    "values",
    "view",
    "when",
    "where",
    "window",
    "with",
];

const YAML_KEYWORDS: &[&str] = &["false", "no", "null", "off", "on", "true", "yes"];
const TOML_KEYWORDS: &[&str] = &["false", "inf", "nan", "true"];
const JSON_KEYWORDS: &[&str] = &["false", "null", "true"];
const HCL_KEYWORDS: &[&str] = &[
    "data",
    "false",
    "for",
    "if",
    "in",
    "locals",
    "module",
    "null",
    "output",
    "provider",
    "resource",
    "terraform",
    "true",
    "variable",
];
const PROTO_KEYWORDS: &[&str] = &[
    "bool",
    "bytes",
    "double",
    "enum",
    "extend",
    "extensions",
    "false",
    "fixed32",
    "fixed64",
    "float",
    "import",
    "int32",
    "int64",
    "map",
    "max",
    "message",
    "oneof",
    "option",
    "optional",
    "package",
    "public",
    "repeated",
    "required",
    "reserved",
    "returns",
    "rpc",
    "service",
    "sfixed32",
    "sfixed64",
    "sint32",
    "sint64",
    "stream",
    "string",
    "syntax",
    "to",
    "true",
    "uint32",
    "uint64",
    "weak",
];
const GRAPHQL_KEYWORDS: &[&str] = &[
    "directive",
    "enum",
    "extend",
    "false",
    "fragment",
    "implements",
    "input",
    "interface",
    "mutation",
    "null",
    "on",
    "query",
    "repeatable",
    "scalar",
    "schema",
    "subscription",
    "true",
    "type",
    "union",
];

/// Comment syntax the shared scanner understands.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum CommentStyle {
    /// `//` line comments and `/* ... */` block comments (C-like languages).
    Slash,
    /// `#` line comments (Python, Ruby, YAML, TOML, HCL).
    Hash,
    /// `#` line comments that only start at a shell word boundary.
    ShellHash,
    /// `--` line comments (SQL, Lua).
    Dash,
}

/// Keyword table and comment style selected by file extension or language id.
struct LanguageSpec {
    keywords: &'static [&'static str],
    style: CommentStyle,
    case_insensitive: bool,
}

/// A grammar contributed by a plugin manifest (`[contributes.grammars.<lang>]`).
struct PluggedGrammar {
    language: String,
    keywords: &'static [&'static str],
    style: CommentStyle,
}

static PLUGGED_GRAMMARS: std::sync::OnceLock<std::sync::Mutex<Vec<PluggedGrammar>>> =
    std::sync::OnceLock::new();

fn pluggged_grammars() -> &'static std::sync::Mutex<Vec<PluggedGrammar>> {
    PLUGGED_GRAMMARS.get_or_init(|| std::sync::Mutex::new(Vec::new()))
}

/// Replace the plugin-contributed grammar tables. Called when the plugin
/// registry reloads; grammars are leaked for the lifetime of the process, so
/// repeated reloads accumulate a handful of static keyword tables (bounded by
/// the total number of distinct plugin grammar languages ever loaded).
pub fn set_plugged_grammars(grammars: impl IntoIterator<Item = (String, Vec<String>, u8)>) {
    let mut stored = pluggged_grammars().lock().unwrap();
    stored.clear();
    for (language, keywords, comment) in grammars {
        let keywords: Box<[&'static str]> = keywords
            .into_iter()
            .map(|word| Box::leak(word.into_boxed_str()) as &'static str)
            .collect::<Vec<_>>()
            .into_boxed_slice();
        let style = match comment {
            1 => CommentStyle::Hash,
            2 => CommentStyle::Dash,
            _ => CommentStyle::Slash,
        };
        stored.push(PluggedGrammar {
            language,
            keywords: Box::leak(keywords),
            style,
        });
    }
}

fn language_spec(extension: &str) -> Option<LanguageSpec> {
    let (keywords, style, case_insensitive) = match extension {
        "java" => (JAVA_KEYWORDS, CommentStyle::Slash, false),
        "kt" | "kts" | "kotlin" => (KOTLIN_KEYWORDS, CommentStyle::Slash, false),
        "gradle" => (JAVA_KEYWORDS, CommentStyle::Slash, false),
        "rs" | "rust" => (RUST_KEYWORDS, CommentStyle::Slash, false),
        "dart" => (DART_KEYWORDS, CommentStyle::Slash, false),
        "ts" | "tsx" | "typescript" => (TYPESCRIPT_KEYWORDS, CommentStyle::Slash, false),
        "js" | "jsx" | "mjs" | "cjs" | "javascript" => {
            (JAVASCRIPT_KEYWORDS, CommentStyle::Slash, false)
        }
        "py" | "python" => (PYTHON_KEYWORDS, CommentStyle::Hash, false),
        "go" => (GO_KEYWORDS, CommentStyle::Slash, false),
        "c" | "h" | "cpp" | "cc" | "cxx" | "hpp" | "hh" | "c++" => {
            (C_CPP_KEYWORDS, CommentStyle::Slash, false)
        }
        "cs" | "csharp" => (CSHARP_KEYWORDS, CommentStyle::Slash, false),
        "php" => (PHP_KEYWORDS, CommentStyle::Slash, false),
        "swift" => (SWIFT_KEYWORDS, CommentStyle::Slash, false),
        "lua" => (LUA_KEYWORDS, CommentStyle::Dash, false),
        "rb" | "ruby" => (RUBY_KEYWORDS, CommentStyle::Hash, false),
        "sh" | "bash" | "zsh" | "shellscript" => (SHELL_KEYWORDS, CommentStyle::ShellHash, false),
        "sql" => (SQL_KEYWORDS, CommentStyle::Dash, true),
        "yaml" | "yml" => (YAML_KEYWORDS, CommentStyle::Hash, false),
        "toml" => (TOML_KEYWORDS, CommentStyle::Hash, false),
        "json" | "jsonc" => (JSON_KEYWORDS, CommentStyle::Slash, false),
        "tf" | "hcl" | "terraform" => (HCL_KEYWORDS, CommentStyle::Hash, false),
        "proto" | "protobuf" => (PROTO_KEYWORDS, CommentStyle::Slash, false),
        "graphql" | "gql" => (GRAPHQL_KEYWORDS, CommentStyle::Slash, false),
        "css" | "scss" | "less" => (&[] as &[&str], CommentStyle::Slash, false),
        _ => {
            // Plugin-declared grammars extend the built-in table.
            let grammars = pluggged_grammars().lock().unwrap();
            let grammar = grammars.iter().find(|g| g.language == extension)?;
            return Some(LanguageSpec {
                keywords: grammar.keywords,
                style: grammar.style,
                case_insensitive: false,
            });
        }
    };
    Some(LanguageSpec {
        keywords,
        style,
        case_insensitive,
    })
}

fn is_keyword(word: &str, keywords: &[&str], case_insensitive: bool) -> bool {
    if case_insensitive {
        keywords.iter().any(|k| k.eq_ignore_ascii_case(word))
    } else {
        keywords.contains(&word)
    }
}

fn format(font: &FontId, color: Color32) -> TextFormat {
    TextFormat {
        font_id: font.clone(),
        color,
        ..Default::default()
    }
}

/// Build a laid-out, coloured job for `text`.
pub fn layout(text: &str, extension: &str, font: FontId) -> LayoutJob {
    if is_markup(extension) {
        return xml(text, font);
    }
    let Some(spec) = language_spec(extension) else {
        let mut job = LayoutJob::default();
        job.append(text, 0.0, format(&font, BASE));
        return job;
    };
    code_styled(text, font, spec.keywords, spec.style, spec.case_insensitive)
}

/// Extensions rendered by the tag/attribute colourer.
fn is_markup(extension: &str) -> bool {
    matches!(extension, "xml" | "html" | "htm" | "vue" | "svelte")
}

fn push(job: &mut LayoutJob, font: &FontId, text: &str, color: Color32) {
    if text.is_empty() {
        return;
    }
    job.append(text, 0.0, format(font, color));
}

#[cfg(test)]
fn code(text: &str, font: FontId, keywords: &[&str]) -> LayoutJob {
    code_styled(text, font, keywords, CommentStyle::Slash, false)
}

/// Shared C-like/code scanner. `style` selects which comment markers are
/// recognised so Python floor division (`//`) or shell `${#var}` are not
/// mistaken for comments.
fn code_styled(
    text: &str,
    font: FontId,
    keywords: &[&str],
    style: CommentStyle,
    case_insensitive: bool,
) -> LayoutJob {
    let mut job = LayoutJob::default();
    let bytes: Vec<char> = text.chars().collect();
    let mut i = 0;

    while i < bytes.len() {
        let c = bytes[i];

        // Line comment for the selected style.
        let line_comment = match style {
            CommentStyle::Slash => c == '/' && bytes.get(i + 1) == Some(&'/'),
            CommentStyle::Hash => c == '#',
            CommentStyle::ShellHash => {
                c == '#'
                    && (i == 0
                        || bytes[i - 1].is_whitespace()
                        || matches!(bytes[i - 1], ';' | '&' | '|' | '(' | ')'))
            }
            CommentStyle::Dash => c == '-' && bytes.get(i + 1) == Some(&'-'),
        };
        if line_comment {
            let start = i;
            while i < bytes.len() && bytes[i] != '\n' {
                i += 1;
            }
            push(
                &mut job,
                &font,
                &bytes[start..i].iter().collect::<String>(),
                COMMENT,
            );
            continue;
        }
        // Block comment (C-like and SQL/Lua style `--` languages that also
        // allow `/* ... */`; Python/Ruby/YAML/HCL do not).
        if matches!(style, CommentStyle::Slash | CommentStyle::Dash)
            && c == '/'
            && bytes.get(i + 1) == Some(&'*')
        {
            let start = i;
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == '*' && bytes[i + 1] == '/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            // Newlines stay uncoloured so one-shot layout matches the
            // incremental line-based lexer, which emits `ws:\n` per line.
            let slice: String = bytes[start..i].iter().collect();
            for (n, part) in slice.split('\n').enumerate() {
                if n > 0 {
                    push(&mut job, &font, "\n", BASE);
                }
                push(&mut job, &font, part, COMMENT);
            }
            continue;
        }
        // Triple-quoted multiline string (Dart, Kotlin, Java text blocks,
        // Swift): runs until the closing `"""`, across newlines.
        if c == '"' && bytes.get(i + 1) == Some(&'"') && bytes.get(i + 2) == Some(&'"') {
            let start = i;
            i += 3;
            while i < bytes.len() {
                if bytes[i] == '\\' && i + 1 < bytes.len() {
                    i += 2;
                    continue;
                }
                if bytes[i] == '"'
                    && bytes.get(i + 1) == Some(&'"')
                    && bytes.get(i + 2) == Some(&'"')
                {
                    i += 3;
                    break;
                }
                i += 1;
            }
            let slice: String = bytes[start..i].iter().collect();
            // Newlines stay uncoloured so one-shot layout matches the
            // incremental line-based lexer (which emits `ws:\n` per line).
            for (n, part) in slice.split('\n').enumerate() {
                if n > 0 {
                    push(&mut job, &font, "\n", BASE);
                }
                push(&mut job, &font, part, STRING);
            }
            continue;
        }
        // String or char literal (single line, which is enough for the demo).
        if c == '"' || c == '\'' {
            let quote = c;
            let start = i;
            i += 1;
            while i < bytes.len() && bytes[i] != quote && bytes[i] != '\n' {
                if bytes[i] == '\\' && i + 1 < bytes.len() {
                    i += 1;
                }
                i += 1;
            }
            if i < bytes.len() {
                i += 1;
            }
            let slice: String = bytes[start..i].iter().collect();
            push(&mut job, &font, &slice, STRING);
            continue;
        }
        // Annotation.
        if c == '@' {
            let start = i;
            i += 1;
            while i < bytes.len() && (bytes[i].is_alphanumeric() || bytes[i] == '_') {
                i += 1;
            }
            let slice: String = bytes[start..i].iter().collect();
            push(&mut job, &font, &slice, ANNOTATION);
            continue;
        }
        // Number.
        if c.is_ascii_digit() {
            let start = i;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == '.' || bytes[i] == '_')
            {
                i += 1;
            }
            let slice: String = bytes[start..i].iter().collect();
            push(&mut job, &font, &slice, NUMBER);
            continue;
        }
        // Identifier or keyword.
        if c.is_alphabetic() || c == '_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_alphanumeric() || bytes[i] == '_') {
                i += 1;
            }
            let word: String = bytes[start..i].iter().collect();
            let color = if is_keyword(&word, keywords, case_insensitive) {
                KEYWORD
            } else {
                BASE
            };
            push(&mut job, &font, &word, color);
            continue;
        }

        // Everything else, one character at a time.
        let mut buf = [0u8; 4];
        push(&mut job, &font, c.encode_utf8(&mut buf), BASE);
        i += 1;
    }

    job
}

/// Coloured job for `text` built from tokens maintained by
/// [`tokens_for_lines`]/[`incremental`].
///
/// Falls back to [`layout`] when the tokens do not reconstruct `text`, so a
/// one-frame-stale cache can never garble the editor.
pub fn layout_tokens(tokens: &[String], text: &str, extension: &str, font: FontId) -> LayoutJob {
    if tokens_text(tokens) != text {
        return layout(text, extension, font);
    }
    // SQL/JSON embedded in Kotlin strings is resolved to its own token kinds;
    // the token text stays identical, so the host string is never changed.
    let tokens = if matches!(extension, "kt" | "kts") {
        retag_injections(tokens, text)
    } else {
        tokens.to_vec()
    };
    match extension {
        "xml" | "html" | "htm" | "vue" | "svelte" => xml_tokens(&tokens, font),
        "java" | "gradle" => code_tokens(&tokens, font, JAVA_KEYWORDS, false),
        "rs" => code_tokens(&tokens, font, RUST_KEYWORDS, false),
        "kt" | "kts" | "kotlin" => code_tokens(&tokens, font, KOTLIN_KEYWORDS, false),
        _ => {
            let Some(spec) = language_spec(extension) else {
                let mut job = LayoutJob::default();
                job.append(text, 0.0, format(&font, BASE));
                return job;
            };
            let comments_differ = matches!(
                spec.style,
                CommentStyle::Hash | CommentStyle::ShellHash | CommentStyle::Dash
            );
            if comments_differ {
                // The incremental lexer only knows `//` and `/* */`. If those
                // appeared in a hash/`--` language they were mis-tagged, so use
                // the language-aware one-shot scanner for this frame.
                if tokens.iter().any(|t| t.starts_with("cmt:")) {
                    return layout(text, extension, font);
                }
                let retagged = retag_comments(&tokens, spec.style);
                code_tokens(&retagged, font, spec.keywords, spec.case_insensitive)
            } else {
                code_tokens(&tokens, font, spec.keywords, spec.case_insensitive)
            }
        }
    }
}

/// Re-tag `#` / `--` line comments in a generic token stream so the cached
/// path colours the same characters as [`layout`]. Newlines stay `ws` tokens
/// and end a comment; token text is never changed.
fn retag_comments(tokens: &[String], style: CommentStyle) -> Vec<String> {
    let mut out = Vec::with_capacity(tokens.len());
    let mut in_comment = false;
    let mut boundary = true;
    let mut i = 0;
    while i < tokens.len() {
        let (kind, text) = tokens[i].split_once(':').unwrap_or(("raw", &tokens[i]));
        if in_comment {
            if text.contains('\n') {
                out.push(tokens[i].clone());
                in_comment = false;
                boundary = true;
            } else {
                out.push(format!("cmt:{text}"));
            }
            i += 1;
            continue;
        }
        let marker = match style {
            CommentStyle::Hash => kind == "punct" && text == "#",
            CommentStyle::ShellHash => kind == "punct" && text == "#" && boundary,
            CommentStyle::Dash => {
                kind == "punct"
                    && text == "-"
                    && i + 1 < tokens.len()
                    && tokens[i + 1]
                        .split_once(':')
                        .map(|(k, t)| k == "punct" && t == "-")
                        .unwrap_or(false)
            }
            CommentStyle::Slash => false,
        };
        if marker {
            in_comment = true;
            if style == CommentStyle::Dash {
                out.push("cmt:-".to_string());
                out.push("cmt:-".to_string());
                i += 2;
            } else {
                out.push("cmt:#".to_string());
                i += 1;
            }
            continue;
        }
        out.push(tokens[i].clone());
        if text.contains('\n') {
            boundary = true;
        } else {
            boundary = kind == "ws"
                || (style == CommentStyle::ShellHash
                    && kind == "punct"
                    && matches!(text, ";" | "&" | "|" | "(" | ")"));
        }
        i += 1;
    }
    out
}

/// Colour a token stream from the incremental lexer.
fn code_tokens(
    tokens: &[String],
    font: FontId,
    keywords: &[&str],
    case_insensitive: bool,
) -> LayoutJob {
    let mut job = LayoutJob::default();
    for token in tokens {
        let (kind, text) = token.split_once(':').unwrap_or(("raw", token));
        let color = match kind {
            "cmt" => COMMENT,
            "raw" | "str" => STRING,
            "ann" => ANNOTATION,
            "num" => NUMBER,
            "injkw" => INJECTION,
            "injnum" => NUMBER,
            "injstr" => STRING,
            "id" if is_keyword(text, keywords, case_insensitive) => KEYWORD,
            _ => BASE,
        };
        push(&mut job, &font, text, color);
    }
    job
}

/// Overlay injected-language token kinds on a Kotlin token stream.
///
/// `tokens` must reconstruct `text` exactly (the caller checks). Characters
/// covered by a detected injection are re-tagged (`injkw`, `injnum`,
/// `injstr`, `inj`) so the layouter can colour the embedded language
/// differently. Only the tag changes; every token's text is preserved, so the
/// host string is never edited.
fn retag_injections(tokens: &[String], text: &str) -> Vec<String> {
    let ranges = crate::injections::highlight_ranges(text);
    if ranges.is_empty() {
        return tokens.to_vec();
    }
    let total = text.chars().count();
    let mut overrides: Vec<Option<&str>> = vec![None; total];
    for (start, end, kind) in ranges {
        let tag = match kind.as_str() {
            "keyword" => "injkw",
            "number" => "injnum",
            "string" => "injstr",
            _ => "inj",
        };
        for slot in overrides.iter_mut().take(end.min(total)).skip(start) {
            *slot = Some(tag);
        }
    }

    let mut out = Vec::with_capacity(tokens.len());
    let mut offset = 0;
    for token in tokens {
        let (kind, body) = token.split_once(':').unwrap_or(("raw", token.as_str()));
        let mut run = String::new();
        let mut run_kind: Option<String> = None;
        for ch in body.chars() {
            let tag = overrides.get(offset).copied().flatten().unwrap_or(kind);
            if run_kind.as_deref() != Some(tag) {
                if let Some(previous) = run_kind.take() {
                    out.push(format!("{previous}:{run}"));
                    run.clear();
                }
                run_kind = Some(tag.to_string());
            }
            run.push(ch);
            offset += 1;
        }
        if let Some(previous) = run_kind {
            out.push(format!("{previous}:{run}"));
        }
    }
    out
}

/// Colour an XML token stream: tags inside `<...>`, attribute names outside.
fn xml_tokens(tokens: &[String], font: FontId) -> LayoutJob {
    let mut job = LayoutJob::default();
    let mut inside_tag = false;
    for token in tokens {
        let (kind, text) = token.split_once(':').unwrap_or(("raw", token));
        match kind {
            "cmt" => push(&mut job, &font, text, COMMENT),
            "str" => push(&mut job, &font, text, STRING),
            "punct" if text == "<" => {
                inside_tag = true;
                push(&mut job, &font, text, TAG);
            }
            "punct" if text == ">" => {
                inside_tag = false;
                push(&mut job, &font, text, TAG);
            }
            "id" | "num" => push(&mut job, &font, text, if inside_tag { TAG } else { ATTR }),
            _ => push(&mut job, &font, text, BASE),
        }
    }
    job
}

fn xml(text: &str, font: FontId) -> LayoutJob {
    let mut job = LayoutJob::default();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    let mut inside_tag = false;

    while i < chars.len() {
        let c = chars[i];

        if c == '<' && chars.get(i + 1) == Some(&'!') && chars.get(i + 2) == Some(&'-') {
            let start = i;
            while i + 3 < chars.len()
                && !(chars[i] == '-' && chars[i + 1] == '-' && chars[i + 2] == '>')
            {
                i += 1;
            }
            i = (i + 3).min(chars.len());
            push(
                &mut job,
                &font,
                &chars[start..i].iter().collect::<String>(),
                COMMENT,
            );
            continue;
        }

        if c == '<' {
            inside_tag = true;
            push(&mut job, &font, "<", TAG);
            i += 1;
            continue;
        }
        if c == '>' {
            inside_tag = false;
            push(&mut job, &font, ">", TAG);
            i += 1;
            continue;
        }
        if c == '"' {
            let start = i;
            i += 1;
            while i < chars.len() && chars[i] != '"' {
                i += 1;
            }
            if i < chars.len() {
                i += 1;
            }
            push(
                &mut job,
                &font,
                &chars[start..i].iter().collect::<String>(),
                STRING,
            );
            continue;
        }
        if c.is_alphanumeric() || c == '_' || c == ':' || c == '.' || c == '-' {
            let start = i;
            while i < chars.len()
                && (chars[i].is_alphanumeric()
                    || matches!(chars[i], '_' | ':' | '.' | '-' | '/' | '='))
            {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            push(&mut job, &font, &word, if inside_tag { TAG } else { ATTR });
            continue;
        }

        let mut buf = [0u8; 4];
        push(&mut job, &font, c.encode_utf8(&mut buf), BASE);
        i += 1;
    }

    job
}

// ---------------------------------------------------------------------------
// Incremental highlighting (std only)
// ---------------------------------------------------------------------------
//
// The GUI highlighter above builds an egui `LayoutJob`, so it cannot run
// without a render context. The incremental path works on plain tokens and is
// therefore std-only (and testable on its own).
//
// A token is the string `"<kind>:<text>"` where `<kind>` is one of `cmt`
// (comment), `raw` (raw string), `str` (string or char literal), `ann`
// (annotation), `num`, `id`, `ws` (a whitespace run, including the newline that
// terminates a line) or `punct`. Tokens are line local: no token contains a
// newline except the trailing `ws` newline token, so joining the text of one
// line's tokens reproduces that line exactly.
//
// ## Why multi-line tokens widen the dirty range
//
// A block comment or raw string spans several lines and the colour of a line
// inside it depends on the state left behind by the lines above. Editing a line
// that opens, closes or moves such a token changes the highlighting of every
// line up to the token's end even though only one line of text changed. If the
// splice only replaced the edited line it would keep stale `cmt`/`raw` tokens for
// the rest of the construct. `incremental` therefore widens the dirty range to
// the whole construct in both the old and the new text before splicing.

/// A changed line range reported by [`dirty_range`].
///
/// Both fields are 1-based and inclusive and both refer to lines of the OLD
/// text. For a pure insertion nothing is removed from the old text, so
/// `end_line == start_line` and the range denotes an empty old-side span at
/// that line; [`incremental`] detects that case from the texts themselves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DirtyRange {
    pub start_line: usize,
    pub end_line: usize,
}

/// Lexer state carried from one line to the next.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ScanState {
    Normal,
    BlockComment {
        depth: usize,
    },
    RawString {
        hashes: usize,
    },
    /// Inside a `"""..."""` multiline string (Dart, Kotlin, Java).
    TripleString,
}

/// Iterate `(1-based line number, line text without '\n', has newline)`.
fn lines(text: &str) -> impl Iterator<Item = (usize, &str, bool)> {
    let mut parts = text.split('\n').peekable();
    let mut number = 0usize;
    std::iter::from_fn(move || {
        let line = parts.next()?;
        number += 1;
        Some((number, line, parts.peek().is_some()))
    })
}

/// 1-based line number containing char position `index` (clamped to the text).
fn line_of(chars: &[char], index: usize) -> usize {
    let end = index.min(chars.len());
    1 + chars[..end].iter().filter(|c| **c == '\n').count()
}

/// Common prefix and suffix lengths, measured in chars.
fn common_prefix_suffix(old: &[char], new: &[char]) -> (usize, usize) {
    let mut prefix = 0;
    while prefix < old.len() && prefix < new.len() && old[prefix] == new[prefix] {
        prefix += 1;
    }
    let mut suffix = 0;
    let max = old.len().min(new.len()) - prefix;
    while suffix < max && old[old.len() - 1 - suffix] == new[new.len() - 1 - suffix] {
        suffix += 1;
    }
    (prefix, suffix)
}

fn push_token(tokens: &mut Vec<String>, kind: &str, text: &[char]) {
    if text.is_empty() {
        return;
    }
    // Build "kind:text" in one allocation. `text.len()` is a char count, which
    // is exactly the byte length for ASCII; multibyte text may grow once.
    let mut token = String::with_capacity(kind.len() + 1 + text.len());
    token.push_str(kind);
    token.push(':');
    token.extend(text.iter());
    tokens.push(token);
}

/// The source text carried by a token (everything after the first ':').
fn token_text(token: &str) -> &str {
    token.split_once(':').map_or(token, |(_, text)| text)
}

fn tokens_text(tokens: &[String]) -> String {
    tokens.iter().map(|t| token_text(t)).collect()
}

/// Does the quote at `index` close a raw string with `hashes` '#' characters?
fn raw_closes(chars: &[char], index: usize, hashes: usize) -> bool {
    chars.get(index) == Some(&'"')
        && (0..hashes).all(|offset| chars.get(index + 1 + offset) == Some(&'#'))
}

/// Tokenise one line into `tokens`, carrying multi-line state in `state`.
fn scan_line(line: &str, state: &mut ScanState, tokens: &mut Vec<String>) {
    if line.is_ascii() {
        scan_line_ascii(line, state, tokens);
    } else {
        scan_line_chars(line, state, tokens);
    }
}

/// Tokenise one ASCII line with byte indexing.
///
/// ASCII characters are one byte each, so this is exactly [`scan_line_chars`]
/// without the per-line `Vec<char>` allocation and without Unicode table
/// lookups: every char predicate below reduces to its ASCII byte equivalent.
fn scan_line_ascii(line: &str, state: &mut ScanState, tokens: &mut Vec<String>) {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match *state {
            ScanState::BlockComment { mut depth } => {
                let start = i;
                while i < bytes.len() && depth > 0 {
                    if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
                        depth += 1;
                        i += 2;
                    } else if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                        depth -= 1;
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
                push_token_str(tokens, "cmt", &line[start..i]);
                *state = if depth == 0 {
                    ScanState::Normal
                } else {
                    ScanState::BlockComment { depth }
                };
            }
            ScanState::RawString { hashes } => {
                let start = i;
                let mut closed = false;
                while i < bytes.len() {
                    if raw_closes_bytes(bytes, i, hashes) {
                        i += 1 + hashes;
                        closed = true;
                        break;
                    }
                    i += 1;
                }
                push_token_str(tokens, "raw", &line[start..i]);
                *state = if closed {
                    ScanState::Normal
                } else {
                    ScanState::RawString { hashes }
                };
            }
            ScanState::TripleString => {
                let start = i;
                let mut closed = false;
                while i < bytes.len() {
                    if bytes[i] == b'\\' && i + 1 < bytes.len() {
                        i += 2;
                        continue;
                    }
                    if bytes[i] == b'"'
                        && bytes.get(i + 1) == Some(&b'"')
                        && bytes.get(i + 2) == Some(&b'"')
                    {
                        i += 3;
                        closed = true;
                        break;
                    }
                    i += 1;
                }
                push_token_str(tokens, "raw", &line[start..i]);
                if closed {
                    *state = ScanState::Normal;
                }
            }
            ScanState::Normal => {
                let c = bytes[i];
                // Line comment.
                if c == b'/' && bytes.get(i + 1) == Some(&b'/') {
                    let start = i;
                    i = bytes.len();
                    push_token_str(tokens, "cmt", &line[start..i]);
                    continue;
                }
                // Block comment (nested).
                if c == b'/' && bytes.get(i + 1) == Some(&b'*') {
                    let start = i;
                    i += 2;
                    let mut depth = 1usize;
                    while i < bytes.len() && depth > 0 {
                        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
                            depth += 1;
                            i += 2;
                        } else if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                            depth -= 1;
                            i += 2;
                        } else {
                            i += 1;
                        }
                    }
                    push_token_str(tokens, "cmt", &line[start..i]);
                    if depth > 0 {
                        *state = ScanState::BlockComment { depth };
                    }
                    continue;
                }
                // Raw string: r"..." / r#"..."# (also br#"..."#).
                let raw_at = if c == b'r' {
                    Some(i)
                } else if c == b'b' && bytes.get(i + 1) == Some(&b'r') {
                    Some(i + 1)
                } else {
                    None
                };
                if let Some(raw_at) = raw_at {
                    let mut hashes_at = raw_at + 1;
                    while bytes.get(hashes_at) == Some(&b'#') {
                        hashes_at += 1;
                    }
                    if bytes.get(hashes_at) == Some(&b'"') {
                        let hashes = hashes_at - raw_at - 1;
                        let start = i;
                        i = hashes_at + 1;
                        let mut closed = false;
                        while i < bytes.len() {
                            if raw_closes_bytes(bytes, i, hashes) {
                                i += 1 + hashes;
                                closed = true;
                                break;
                            }
                            i += 1;
                        }
                        push_token_str(tokens, "raw", &line[start..i]);
                        if !closed {
                            *state = ScanState::RawString { hashes };
                        }
                        continue;
                    }
                }
                // Triple-quoted multiline string (Dart, Kotlin, Java).
                if c == b'"' && bytes.get(i + 1) == Some(&b'"') && bytes.get(i + 2) == Some(&b'"') {
                    let start = i;
                    i += 3;
                    let mut closed = false;
                    while i < bytes.len() {
                        if bytes[i] == b'\\' && i + 1 < bytes.len() {
                            i += 2;
                            continue;
                        }
                        if bytes[i] == b'"'
                            && bytes.get(i + 1) == Some(&b'"')
                            && bytes.get(i + 2) == Some(&b'"')
                        {
                            i += 3;
                            closed = true;
                            break;
                        }
                        i += 1;
                    }
                    push_token_str(tokens, "raw", &line[start..i]);
                    if !closed {
                        *state = ScanState::TripleString;
                    }
                    continue;
                }
                // String or char literal. Normal strings do not span lines.
                if c == b'"' || c == b'\'' {
                    let quote = c;
                    let start = i;
                    i += 1;
                    while i < bytes.len() && bytes[i] != quote {
                        if bytes[i] == b'\\' && i + 1 < bytes.len() {
                            i += 1;
                        }
                        i += 1;
                    }
                    if i < bytes.len() {
                        i += 1;
                    }
                    push_token_str(tokens, "str", &line[start..i]);
                    continue;
                }
                // Annotation.
                if c == b'@' {
                    let start = i;
                    i += 1;
                    while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_')
                    {
                        i += 1;
                    }
                    push_token_str(tokens, "ann", &line[start..i]);
                    continue;
                }
                // Number.
                if c.is_ascii_digit() {
                    let start = i;
                    while i < bytes.len()
                        && (bytes[i].is_ascii_alphanumeric()
                            || bytes[i] == b'.'
                            || bytes[i] == b'_')
                    {
                        i += 1;
                    }
                    push_token_str(tokens, "num", &line[start..i]);
                    continue;
                }
                // Identifier.
                if c.is_ascii_alphabetic() || c == b'_' {
                    let start = i;
                    while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_')
                    {
                        i += 1;
                    }
                    push_token_str(tokens, "id", &line[start..i]);
                    continue;
                }
                // Horizontal whitespace.
                if ascii_whitespace(c) {
                    let start = i;
                    while i < bytes.len() && ascii_whitespace(bytes[i]) {
                        i += 1;
                    }
                    push_token_str(tokens, "ws", &line[start..i]);
                    continue;
                }
                // Punctuation.
                push_token_str(tokens, "punct", &line[i..i + 1]);
                i += 1;
            }
        }
    }
}

/// `char::is_whitespace` for an ASCII byte (vertical tab included).
fn ascii_whitespace(byte: u8) -> bool {
    byte.is_ascii_whitespace() || byte == 0x0B
}

/// Does the quote at `index` close a raw string with `hashes` '#' characters?
fn raw_closes_bytes(bytes: &[u8], index: usize, hashes: usize) -> bool {
    bytes.get(index) == Some(&b'"')
        && (0..hashes).all(|offset| bytes.get(index + 1 + offset) == Some(&b'#'))
}

/// Push `kind:text` for an already-sliced `&str` (the ASCII path).
fn push_token_str(tokens: &mut Vec<String>, kind: &str, text: &str) {
    if text.is_empty() {
        return;
    }
    let mut token = String::with_capacity(kind.len() + 1 + text.len());
    token.push_str(kind);
    token.push(':');
    token.push_str(text);
    tokens.push(token);
}

/// Tokenise one line into `tokens` using `char` indexing (nonzero-width
/// characters; the ASCII fast path is [`scan_line_ascii`]).
fn scan_line_chars(line: &str, state: &mut ScanState, tokens: &mut Vec<String>) {
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match *state {
            ScanState::BlockComment { mut depth } => {
                let start = i;
                while i < chars.len() && depth > 0 {
                    if chars[i] == '/' && chars.get(i + 1) == Some(&'*') {
                        depth += 1;
                        i += 2;
                    } else if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                        depth -= 1;
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
                push_token(tokens, "cmt", &chars[start..i]);
                *state = if depth == 0 {
                    ScanState::Normal
                } else {
                    ScanState::BlockComment { depth }
                };
            }
            ScanState::RawString { hashes } => {
                let start = i;
                let mut closed = false;
                while i < chars.len() {
                    if raw_closes(&chars, i, hashes) {
                        i += 1 + hashes;
                        closed = true;
                        break;
                    }
                    i += 1;
                }
                push_token(tokens, "raw", &chars[start..i]);
                *state = if closed {
                    ScanState::Normal
                } else {
                    ScanState::RawString { hashes }
                };
            }
            ScanState::TripleString => {
                let start = i;
                let mut closed = false;
                while i < chars.len() {
                    if chars[i] == '\\' && i + 1 < chars.len() {
                        i += 2;
                        continue;
                    }
                    if chars[i] == '"'
                        && chars.get(i + 1) == Some(&'"')
                        && chars.get(i + 2) == Some(&'"')
                    {
                        i += 3;
                        closed = true;
                        break;
                    }
                    i += 1;
                }
                push_token(tokens, "raw", &chars[start..i]);
                if closed {
                    *state = ScanState::Normal;
                }
            }
            ScanState::Normal => {
                let c = chars[i];
                // Line comment.
                if c == '/' && chars.get(i + 1) == Some(&'/') {
                    let start = i;
                    i = chars.len();
                    push_token(tokens, "cmt", &chars[start..i]);
                    continue;
                }
                // Block comment (nested).
                if c == '/' && chars.get(i + 1) == Some(&'*') {
                    let start = i;
                    i += 2;
                    let mut depth = 1usize;
                    while i < chars.len() && depth > 0 {
                        if chars[i] == '/' && chars.get(i + 1) == Some(&'*') {
                            depth += 1;
                            i += 2;
                        } else if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                            depth -= 1;
                            i += 2;
                        } else {
                            i += 1;
                        }
                    }
                    push_token(tokens, "cmt", &chars[start..i]);
                    if depth > 0 {
                        *state = ScanState::BlockComment { depth };
                    }
                    continue;
                }
                // Raw string: r"..." / r#"..."# (also br#"..."#).
                let raw_at = if c == 'r' {
                    Some(i)
                } else if c == 'b' && chars.get(i + 1) == Some(&'r') {
                    Some(i + 1)
                } else {
                    None
                };
                if let Some(raw_at) = raw_at {
                    let mut hashes_at = raw_at + 1;
                    while chars.get(hashes_at) == Some(&'#') {
                        hashes_at += 1;
                    }
                    if chars.get(hashes_at) == Some(&'"') {
                        let hashes = hashes_at - raw_at - 1;
                        let start = i;
                        i = hashes_at + 1;
                        let mut closed = false;
                        while i < chars.len() {
                            if raw_closes(&chars, i, hashes) {
                                i += 1 + hashes;
                                closed = true;
                                break;
                            }
                            i += 1;
                        }
                        push_token(tokens, "raw", &chars[start..i]);
                        if !closed {
                            *state = ScanState::RawString { hashes };
                        }
                        continue;
                    }
                }
                // Triple-quoted multiline string (Dart, Kotlin, Java).
                if c == '"' && chars.get(i + 1) == Some(&'"') && chars.get(i + 2) == Some(&'"') {
                    let start = i;
                    i += 3;
                    let mut closed = false;
                    while i < chars.len() {
                        if chars[i] == '\\' && i + 1 < chars.len() {
                            i += 2;
                            continue;
                        }
                        if chars[i] == '"'
                            && chars.get(i + 1) == Some(&'"')
                            && chars.get(i + 2) == Some(&'"')
                        {
                            i += 3;
                            closed = true;
                            break;
                        }
                        i += 1;
                    }
                    push_token(tokens, "raw", &chars[start..i]);
                    if !closed {
                        *state = ScanState::TripleString;
                    }
                    continue;
                }
                // String or char literal. Normal strings do not span lines.
                if c == '"' || c == '\'' {
                    let quote = c;
                    let start = i;
                    i += 1;
                    while i < chars.len() && chars[i] != quote {
                        if chars[i] == '\\' && i + 1 < chars.len() {
                            i += 1;
                        }
                        i += 1;
                    }
                    if i < chars.len() {
                        i += 1;
                    }
                    push_token(tokens, "str", &chars[start..i]);
                    continue;
                }
                // Annotation.
                if c == '@' {
                    let start = i;
                    i += 1;
                    while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                        i += 1;
                    }
                    push_token(tokens, "ann", &chars[start..i]);
                    continue;
                }
                // Number.
                if c.is_ascii_digit() {
                    let start = i;
                    while i < chars.len()
                        && (chars[i].is_ascii_alphanumeric() || chars[i] == '.' || chars[i] == '_')
                    {
                        i += 1;
                    }
                    push_token(tokens, "num", &chars[start..i]);
                    continue;
                }
                // Identifier.
                if c.is_alphabetic() || c == '_' {
                    let start = i;
                    while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                        i += 1;
                    }
                    push_token(tokens, "id", &chars[start..i]);
                    continue;
                }
                // Horizontal whitespace.
                if c.is_whitespace() {
                    let start = i;
                    while i < chars.len() && chars[i].is_whitespace() {
                        i += 1;
                    }
                    push_token(tokens, "ws", &chars[start..i]);
                    continue;
                }
                // Punctuation.
                push_token(tokens, "punct", &chars[i..i + 1]);
                i += 1;
            }
        }
    }
}

/// Grammar key the editor should use for `path`.
///
/// Conventional names have no useful extension, so they map to the grammar
/// key contributed for their language (`Makefile` -> `mk`, `BUILD` -> `bazel`).
pub fn grammar_key_for_path(path: &std::path::Path) -> String {
    if let Some(name) = crate::lsp::file_name_of(path) {
        match crate::lsp::special_basename_language(name) {
            Some("dockerfile") => return "dockerfile".to_string(),
            Some("makefile") => return "mk".to_string(),
            Some("cmake") => return "cmake".to_string(),
            Some("editorconfig") => return "editorconfig".to_string(),
            Some("bash") => return "bash".to_string(),
            Some("starlark") => return "bazel".to_string(),
            _ => {}
        }
    }
    path.extension()
        .map(|extension| extension.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

/// Tokenise lines `start_line..=end_line` (1-based, inclusive, clamped).
///
/// Earlier lines are still scanned so a requested line that begins inside a
/// block comment or raw string gets the correct token kind; only the requested
/// lines are collected. The trailing newline of a line is returned as a `ws`
/// token, so joining the tokens of a range reproduces that range exactly.
pub fn tokens_for_lines(text: &str, start_line: usize, end_line: usize) -> Vec<String> {
    let mut tokens = Vec::new();
    if start_line == 0 || end_line < start_line {
        return tokens;
    }
    let mut state = ScanState::Normal;
    if start_line == 1 {
        // The range starts at the first line, so every scanned token belongs to
        // the result: scan straight into `tokens` instead of collecting each
        // line into a scratch vector and moving it over.
        for (number, line, has_newline) in lines(text) {
            scan_line(line, &mut state, &mut tokens);
            if has_newline {
                tokens.push("ws:\n".to_string());
            }
            if number >= end_line {
                break;
            }
        }
        return tokens;
    }
    let mut line_tokens = Vec::new();
    for (number, line, has_newline) in lines(text) {
        line_tokens.clear();
        scan_line(line, &mut state, &mut line_tokens);
        if has_newline {
            line_tokens.push("ws:\n".to_string());
        }
        if number >= start_line && number <= end_line {
            tokens.append(&mut line_tokens);
        }
        if number >= end_line {
            break;
        }
    }
    tokens
}

/// Grow `start..=end` until it fully contains every multi-line token it touches.
///
/// Scans only until the range is settled: once past `end` with no open token
/// the remaining lines cannot affect the answer, so a one-line edit at the top
/// of a large file costs one line, not the whole document.
fn widen_range(text: &str, start: usize, end: usize) -> (usize, usize) {
    let mut start = start.max(1);
    let mut end = end.max(start);
    let mut state = ScanState::Normal;
    let mut open: Option<usize> = None;
    let mut sink = Vec::new();
    let mut last = 1;

    for (number, line, _) in lines(text) {
        last = number;
        let before = state;
        sink.clear();
        scan_line(line, &mut state, &mut sink);
        let inside = before != ScanState::Normal || state != ScanState::Normal;
        if inside {
            if open.is_none() {
                open = Some(number);
            }
        } else if let Some(span_start) = open.take() {
            // Only spans overlapping the requested range can widen it.
            if span_start <= end && number > start {
                start = start.min(span_start);
                end = end.max(number - 1);
            }
        }
        if number > end && state == ScanState::Normal && open.is_none() {
            break;
        }
    }
    if let Some(span_start) = open {
        if span_start <= end && last >= start {
            start = start.min(span_start);
            end = end.max(last);
        }
    }
    (start, end)
}

/// Line range touched by the edit that turns `old` into `new`.
///
/// Prefix and suffix are compared as CHARS (multi-byte text is never split)
/// and then converted to 1-based line numbers. `end_line` is the last touched
/// line of the OLD text; when nothing was removed it equals `start_line` and
/// denotes an empty old-side span.
pub fn dirty_range(old: &str, new: &str) -> Option<DirtyRange> {
    if old == new {
        return None;
    }
    let old_chars: Vec<char> = old.chars().collect();
    let new_chars: Vec<char> = new.chars().collect();
    let (prefix, suffix) = common_prefix_suffix(&old_chars, &new_chars);
    let start_line = line_of(&old_chars, prefix);
    let old_changed = old_chars.len() - suffix - prefix;
    let end_line = if old_changed == 0 {
        start_line
    } else {
        line_of(&old_chars, old_chars.len() - suffix - 1)
    };
    Some(DirtyRange {
        start_line,
        end_line,
    })
}

/// Index of the first token of 1-based `line`, or `None` if the token stream
/// does not have a clean line boundary there (for example a token spanning it).
fn token_index_at_line(tokens: &[String], line: usize) -> Option<usize> {
    if line <= 1 {
        return Some(0);
    }
    let target = line - 1;
    let mut newlines = 0;
    for (index, token) in tokens.iter().enumerate() {
        let count = token.matches('\n').count();
        if count > 0 {
            let before = newlines;
            newlines += count;
            if target > before && target < newlines {
                return None;
            }
            if newlines >= target {
                return Some(index + 1);
            }
        }
    }
    None
}

/// Index just past the last token of 1-based `line`.
fn token_index_after_line(tokens: &[String], line: usize) -> Option<usize> {
    let mut newlines = 0;
    for (index, token) in tokens.iter().enumerate() {
        let count = token.matches('\n').count();
        if count > 0 {
            let before = newlines;
            newlines += count;
            if line > before && line < newlines {
                return None;
            }
            if newlines >= line {
                return Some(index + 1);
            }
        }
    }
    if line > newlines {
        Some(tokens.len())
    } else {
        None
    }
}

/// Re-highlight only the lines changed between `old_text` and `new_text`.
///
/// `old_tokens` must be the tokens of `old_text` as produced by
/// [`tokens_for_lines`] (or by an earlier [`incremental`] call). Tokens outside
/// the dirty range are reused unchanged; the dirty lines are tokenised again
/// from `new_text`. If the kept tokens cannot be aligned with `new_text` -- for
/// example when the edit added or removed lines inside a multi-line token --
/// the function falls back to tokenising all of `new_text`, so the result is
/// always the full tokenisation of `new_text`.
pub fn incremental(old_tokens: &[String], new_text: &str, old_text: &str) -> Vec<String> {
    if old_text == new_text {
        return old_tokens.to_vec();
    }
    let old_chars: Vec<char> = old_text.chars().collect();
    let new_chars: Vec<char> = new_text.chars().collect();
    let (prefix, suffix) = common_prefix_suffix(&old_chars, &new_chars);
    let Some(dirty) = dirty_range(old_text, new_text) else {
        return old_tokens.to_vec();
    };
    let start_line = dirty.start_line;
    let at_line_start = prefix == 0 || old_chars[prefix - 1] == '\n';
    let old_changed = old_chars.len() - suffix - prefix;
    let new_changed = new_chars.len() - suffix - prefix;

    // Old-side and new-side dirty lines. An insertion at a line start removes
    // nothing; an insertion inside a line must re-highlight that whole line.
    let mut old_end = if old_changed == 0 {
        if at_line_start {
            start_line - 1
        } else {
            start_line
        }
    } else {
        line_of(&old_chars, old_chars.len() - suffix - 1)
    };
    let mut new_end = if new_changed == 0 {
        if at_line_start {
            start_line - 1
        } else {
            start_line
        }
    } else {
        line_of(&new_chars, new_chars.len() - suffix - 1)
    };
    let mut start = start_line;

    // Multi-line tokens: widen to the whole construct in both texts.
    let probe_end = old_end.max(new_end).max(start_line);
    let (span_start_old, span_end_old) = widen_range(old_text, start_line, probe_end);
    let (span_start_new, span_end_new) = widen_range(new_text, start_line, probe_end);
    if span_start_old < start_line
        || span_start_new < start_line
        || span_end_old > probe_end
        || span_end_new > probe_end
    {
        start = span_start_old.min(span_start_new);
        old_end = old_end.max(span_end_old);
        new_end = new_end.max(span_end_new);
    }

    let old_line_count = old_chars.iter().filter(|c| **c == '\n').count() + 1;
    let new_line_count = new_chars.iter().filter(|c| **c == '\n').count() + 1;
    old_end = old_end.min(old_line_count);
    new_end = new_end.min(new_line_count);
    if old_end < start {
        old_end = start - 1;
    }
    if new_end < start {
        new_end = start - 1;
    }

    // With equal line counts the suffix lines line up, so both sides can be
    // re-highlighted up to the same line even if only one construct moved.
    if old_line_count == new_line_count {
        let end = old_end.max(new_end);
        old_end = end;
        new_end = end;
    }

    let Some(old_start_index) = token_index_at_line(old_tokens, start) else {
        return tokens_for_lines(new_text, 1, new_line_count);
    };
    let old_end_index = if old_end >= start {
        match token_index_after_line(old_tokens, old_end) {
            Some(index) => index,
            None => return tokens_for_lines(new_text, 1, new_line_count),
        }
    } else {
        old_start_index
    };

    let mut result = Vec::with_capacity(old_tokens.len());
    result.extend_from_slice(&old_tokens[..old_start_index]);
    result.extend(tokens_for_lines(new_text, start, new_end));
    result.extend_from_slice(&old_tokens[old_end_index..]);

    // The splice is only kept when it reproduces the new text exactly.
    if tokens_text(&result) == new_text {
        result
    } else {
        tokens_for_lines(new_text, 1, new_line_count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn colors(job: &LayoutJob) -> Vec<Color32> {
        job.sections.iter().map(|s| s.format.color).collect()
    }

    fn all_tokens(text: &str) -> Vec<String> {
        tokens_for_lines(text, 1, text.split('\n').count())
    }

    fn per_char_colors(job: &LayoutJob) -> Vec<(char, Color32)> {
        let mut out = Vec::new();
        for section in &job.sections {
            let text = &job.text[section.byte_range.start.0..section.byte_range.end.0];
            out.extend(text.chars().map(|c| (c, section.format.color)));
        }
        out
    }

    fn char_color(job: &LayoutJob, needle: &str) -> Option<Color32> {
        let chars = per_char_colors(job);
        let needle: Vec<char> = needle.chars().collect();
        chars
            .windows(needle.len())
            .find(|w| w.iter().map(|(c, _)| *c).eq(needle.iter().copied()))
            .map(|w| w[0].1)
    }

    #[test]
    fn java_keywords_and_strings_are_coloured() {
        let job = code(
            "public class A { String s = \"hi\"; // note",
            FontId::monospace(13.0),
            JAVA_KEYWORDS,
        );
        let colors = colors(&job);
        assert!(colors.contains(&KEYWORD));
        assert!(colors.contains(&STRING));
        assert!(colors.contains(&COMMENT));
    }

    #[test]
    fn rust_files_are_highlighted_through_the_layout_entry_point() {
        let job = layout(
            "fn main() { let s = \"hi\"; // note",
            "rs",
            FontId::monospace(13.0),
        );
        let colors = colors(&job);
        assert!(colors.contains(&KEYWORD));
        assert!(colors.contains(&STRING));
        assert!(colors.contains(&COMMENT));
    }

    #[test]
    fn xml_tags_and_strings_are_coloured() {
        let job = xml(
            "<string name=\"greeting\">Hello</string>",
            FontId::monospace(13.0),
        );
        let colors = colors(&job);
        assert!(colors.contains(&TAG));
        assert!(colors.contains(&STRING));
    }

    #[test]
    fn unknown_extensions_stay_plain() {
        let job = layout("hello", "txt", FontId::monospace(13.0));
        assert_eq!(colors(&job), vec![BASE]);
    }

    #[test]
    fn dirty_range_is_none_for_identical_text() {
        assert_eq!(dirty_range("a\nb", "a\nb"), None);
    }

    #[test]
    fn dirty_range_reports_the_edited_line() {
        let range = dirty_range("one\ntwo\nthree", "one\nTWO\nthree").unwrap();
        assert_eq!(
            range,
            DirtyRange {
                start_line: 2,
                end_line: 2
            }
        );
    }

    #[test]
    fn dirty_range_spans_a_multiline_replacement() {
        let range = dirty_range("a\nb\nc\nd\ne", "a\nX\nY\nZ\ne").unwrap();
        assert_eq!(
            range,
            DirtyRange {
                start_line: 2,
                end_line: 4
            }
        );
    }

    #[test]
    fn dirty_range_handles_insertion_and_deletion() {
        let insertion = dirty_range("a\nb", "a\nX\nb").unwrap();
        assert_eq!(insertion.start_line, 2);
        assert_eq!(insertion.end_line, 2); // empty old-side span at line 2
        let deletion = dirty_range("a\nX\nb", "a\nb").unwrap();
        assert_eq!(
            deletion,
            DirtyRange {
                start_line: 2,
                end_line: 2
            }
        );
    }

    #[test]
    fn dirty_range_counts_chars_not_bytes() {
        let range = dirty_range("hÃƒÂ©llo\nwÃƒÂ¶rld", "hÃƒÂ©llo\nwXrld").unwrap();
        assert_eq!(
            range,
            DirtyRange {
                start_line: 2,
                end_line: 2
            }
        );
    }

    #[test]
    fn tokens_for_lines_rebuilds_only_the_requested_lines() {
        let text = "fn a() {}\nlet b = 2;\n// done";
        let tokens = tokens_for_lines(text, 2, 2);
        assert_eq!(tokens_text(&tokens), "let b = 2;\n");
    }

    #[test]
    fn tokens_for_lines_keeps_comment_state_from_earlier_lines() {
        let text = "/* start\nmiddle\nend */\nlet x = 1;";
        let tokens = tokens_for_lines(text, 2, 2);
        assert_eq!(tokens, vec!["cmt:middle".to_string(), "ws:\n".to_string()]);
    }

    #[test]
    fn tokens_for_lines_clamps_out_of_range_requests() {
        assert!(tokens_for_lines("a\nb", 3, 5).is_empty());
        assert!(tokens_for_lines("a\nb", 0, 1).is_empty());
        assert!(tokens_for_lines("a\nb", 2, 1).is_empty());
    }

    #[test]
    fn tokens_reconstruct_the_text() {
        let text = "let s = r#\"raw\nstring\"#; // tail\n";
        assert_eq!(tokens_text(&all_tokens(text)), text);
    }

    #[test]
    fn block_comment_content_is_not_reinterpreted() {
        let tokens = tokens_for_lines("/* \"not a string\" // no */\nlet x = 1;", 1, 1);
        assert_eq!(tokens_text(&tokens), "/* \"not a string\" // no */\n");
        assert!(tokens.iter().all(|t| t.starts_with("cmt:") || t == "ws:\n"));
    }

    #[test]
    fn raw_strings_respect_hash_counts() {
        let text = "let s = r#\"a \" b\"#;\nlet t = 1;";
        let tokens = tokens_for_lines(text, 1, 1);
        assert_eq!(tokens_text(&tokens), "let s = r#\"a \" b\"#;\n");
        assert!(tokens.iter().any(|t| t.starts_with("raw:")));
    }

    #[test]
    fn layout_tokens_colours_cached_keywords_and_strings() {
        let text = "public class A { String s = \"hi\"; }";
        let tokens = all_tokens(text);
        let job = layout_tokens(&tokens, text, "java", FontId::monospace(13.0));
        let colors = colors(&job);
        assert!(colors.contains(&KEYWORD));
        assert!(colors.contains(&STRING));
    }

    #[test]
    fn layout_tokens_falls_back_when_the_cache_is_stale() {
        let tokens = all_tokens("let a = 1;");
        let job = layout_tokens(&tokens, "let b = 2;", "rs", FontId::monospace(13.0));
        // The job always covers exactly the text it was asked to lay out.
        assert_eq!(job.text, "let b = 2;");
    }

    #[test]
    fn layout_tokens_colours_xml_tags_and_attributes() {
        let text = "<string name=\"greeting\">Hello</string>";
        let tokens = all_tokens(text);
        let job = layout_tokens(&tokens, text, "xml", FontId::monospace(13.0));
        let colors = colors(&job);
        assert!(colors.contains(&TAG));
        assert!(colors.contains(&STRING));
    }

    #[test]
    fn incremental_returns_the_old_tokens_when_nothing_changed() {
        let text = "let a = 1;\n";
        let tokens = all_tokens(text);
        assert_eq!(incremental(&tokens, text, text), tokens);
    }

    #[test]
    fn incremental_matches_full_tokenisation_for_common_edits() {
        let old_text = "class A {\n    int x = 1;\n    // note\n    String s = \"hi\";\n}\n";
        let old_tokens = all_tokens(old_text);
        let cases = [
            "class A {\n    int x = 2;\n    // note\n    String s = \"hi\";\n}\n",
            "class A {\n    int x = 1;\n    // note\n    String s = \"hi\";\n    void f() {}\n}\n",
            "class A {\n    // note\n    String s = \"hi\";\n}\n",
            "class A {\n    int x = 1;\n    // note changed\n    String s = \"hi\";\n}\n",
            "class A {\n    int x = 1;\n    String s = \"hi\";\n",
        ];
        for new_text in cases {
            assert_eq!(
                incremental(&old_tokens, new_text, old_text),
                all_tokens(new_text),
                "case: {new_text:?}"
            );
        }
    }

    #[test]
    fn incremental_handles_empty_documents() {
        assert_eq!(incremental(&[], "hello", ""), all_tokens("hello"));
        assert_eq!(
            incremental(&all_tokens("hello"), "", "hello"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn incremental_reuses_tokens_outside_the_edit() {
        let old_text: String = (1..=40)
            .map(|i| format!("let value_{i} = {i};\n"))
            .collect();
        let old_tokens = all_tokens(&old_text);
        let new_text = old_text.replacen("let value_2 = 2;", "let value_2 = 22;", 1);
        let new_tokens = incremental(&old_tokens, &new_text, &old_text);
        assert_eq!(new_tokens, all_tokens(&new_text));

        let dirty = dirty_range(&old_text, &new_text).unwrap();
        let start = token_index_at_line(&old_tokens, dirty.start_line).unwrap();
        let end = token_index_after_line(&old_tokens, dirty.end_line).unwrap();
        assert_eq!(&new_tokens[..start], &old_tokens[..start]);
        assert_eq!(
            &new_tokens[new_tokens.len() - (old_tokens.len() - end)..],
            &old_tokens[end..]
        );
    }

    #[test]
    fn editing_near_the_top_of_a_large_file_only_rebuilds_that_line() {
        let old_text: String = (0..200).map(|i| format!("let v{i} = {i};\n")).collect();
        let old_tokens = all_tokens(&old_text);
        let new_text = old_text.replacen("let v3 = 3;", "let v3 = 300;", 1);
        let new_tokens = incremental(&old_tokens, &new_text, &old_text);
        assert_eq!(new_tokens, all_tokens(&new_text));

        let dirty = dirty_range(&old_text, &new_text).unwrap();
        assert_eq!(dirty.start_line, 4);
        let start = token_index_at_line(&old_tokens, dirty.start_line).unwrap();
        let end = token_index_after_line(&old_tokens, dirty.end_line).unwrap();
        assert_eq!(&new_tokens[..start], &old_tokens[..start]);
        assert_eq!(
            &new_tokens[new_tokens.len() - (old_tokens.len() - end)..],
            &old_tokens[end..]
        );
        // Only the edited line's number token changed; the token count is stable.
        assert_eq!(new_tokens.len(), old_tokens.len());
    }

    #[test]
    fn incremental_widens_across_a_block_comment() {
        let old_text = "let a = 1;\n/* start\nmiddle\nend */\nlet b = 2;\n";
        let old_tokens = all_tokens(old_text);
        // Closing the comment early re-colours every following line.
        let new_text = "let a = 1;\n// start\nmiddle\nend */\nlet b = 2;\n";
        let new_tokens = incremental(&old_tokens, new_text, old_text);
        assert_eq!(new_tokens, all_tokens(new_text));
        assert!(new_tokens.iter().any(|t| t == "id:middle"));
        assert!(!new_tokens.iter().any(|t| t == "cmt:middle"));
    }

    #[test]
    fn incremental_widens_across_a_raw_string() {
        let old_text = "let s = r#\"\nraw\nlines\n\"#;\nlet t = 1;\n";
        let old_tokens = all_tokens(old_text);
        // Dropping the hash turns the raw string into a one-line string.
        let new_text = "let s = \"\nraw\nlines\n\";\nlet t = 1;\n";
        let new_tokens = incremental(&old_tokens, new_text, old_text);
        assert_eq!(new_tokens, all_tokens(new_text));
        assert!(new_tokens.iter().any(|t| t == "id:raw"));
        assert!(!new_tokens.iter().any(|t| t == "raw:raw"));
    }

    #[test]
    fn incremental_falls_back_when_old_tokens_do_not_match() {
        let old_tokens = vec!["id:zzz".to_string(), "ws:\n".to_string()];
        let result = incremental(&old_tokens, "abc\nXef", "abc\ndef");
        assert_eq!(result, all_tokens("abc\nXef"));
    }

    #[test]
    fn kotlin_sql_injection_is_retagged_without_changing_text() {
        let text = "val q = \"\"\"SELECT id FROM users\"\"\"\n";
        let tokens = all_tokens(text);
        let retagged = retag_injections(&tokens, text);
        // Only the tags around the SQL change; every character is preserved.
        assert_eq!(tokens_text(&retagged), text);
        assert!(retagged.iter().any(|t| t == "injkw:SELECT"), "{retagged:?}");
        assert!(retagged.iter().any(|t| t == "injkw:FROM"), "{retagged:?}");
        assert!(retagged.iter().any(|t| t == "inj:id"), "{retagged:?}");

        let job = layout_tokens(&tokens, text, "kt", FontId::monospace(13.0));
        assert!(colors(&job).contains(&INJECTION));
    }

    #[test]
    fn sql_in_strings_is_only_retagged_for_kotlin() {
        let text = "val q = \"SELECT id\"\n";
        let tokens = all_tokens(text);
        let kotlin = layout_tokens(&tokens, text, "kt", FontId::monospace(13.0));
        assert!(colors(&kotlin).contains(&INJECTION));
        let java = layout_tokens(&tokens, text, "java", FontId::monospace(13.0));
        assert!(!colors(&java).contains(&INJECTION));
    }

    #[test]
    fn retag_preserves_text_with_multibyte_chars() {
        let text = "val ÃƒÂ© = \"\"\"\nSELECT 'ÃƒÂ¼' FROM t\n\"\"\"\n";
        let tokens = all_tokens(text);
        let retagged = retag_injections(&tokens, text);
        assert_eq!(tokens_text(&retagged), text);
        assert!(retagged.iter().any(|t| t.starts_with("injkw:SELECT")));
    }

    #[test]
    fn conventional_file_names_map_to_grammar_keys() {
        use std::path::Path;
        for (path, key) in [
            ("Dockerfile", "dockerfile"),
            ("Dockerfile.dev", "dockerfile"),
            ("Dockerfile.json", "dockerfile"),
            ("Makefile", "mk"),
            ("GNUmakefile", "mk"),
            ("CMakeLists.txt", "cmake"),
            (".editorconfig", "editorconfig"),
            (".bashrc", "bash"),
            (".bash_profile", "bash"),
            ("BUILD", "bazel"),
            ("WORKSPACE", "bazel"),
            ("C:\\work\\Makefile", "mk"),
            ("notes.txt", "txt"),
        ] {
            assert_eq!(grammar_key_for_path(Path::new(path)), key, "{path}");
        }
    }

    #[test]
    fn plugin_declared_grammars_colour_keywords_and_comments() {
        set_plugged_grammars(vec![(
            "glorn".to_string(),
            vec!["wibble".to_string(), "zap".to_string()],
            0,
        )]);
        let text = "wibble x = 's' // note\nzap\n";
        let font = FontId::monospace(13.0);
        let job = layout(text, "glorn", font.clone());
        assert_eq!(char_color(&job, "wibble"), Some(KEYWORD));
        assert_eq!(char_color(&job, "zap"), Some(KEYWORD));
        assert_eq!(char_color(&job, "'s'"), Some(STRING));
        assert_eq!(char_color(&job, "// note"), Some(COMMENT));

        let cached = layout_tokens(&all_tokens(text), text, "glorn", font);
        assert_eq!(per_char_colors(&cached), per_char_colors(&job));
    }

    #[test]
    fn plugin_grammars_are_removed_when_the_registry_is_cleared() {
        set_plugged_grammars(vec![("glorn".to_string(), vec!["wibble".to_string()], 0)]);
        set_plugged_grammars(std::iter::empty());
        let job = layout("wibble", "glorn", FontId::monospace(13.0));
        assert_eq!(char_color(&job, "wibble"), Some(BASE));
    }

    #[test]
    fn plugin_grammars_support_hash_and_dash_comment_styles() {
        set_plugged_grammars(vec![
            ("hlog".to_string(), vec!["wibble".to_string()], 1),
            ("dlog".to_string(), vec!["wibble".to_string()], 2),
        ]);
        let font = FontId::monospace(13.0);
        let hash = layout("wibble # note", "hlog", font.clone());
        assert_eq!(char_color(&hash, "# note"), Some(COMMENT));
        let dash = layout("wibble -- note", "dlog", font);
        assert_eq!(char_color(&dash, "-- note"), Some(COMMENT));
    }

    #[test]
    fn dart_keywords_comments_strings_annotations_and_numbers_are_coloured() {
        let text = "class Point {\n  @override\n  void draw() {\n    final label = 'p';\n    return 42; // note\n  }\n}\n";
        let font = FontId::monospace(13.0);
        let job = layout(text, "dart", font.clone());
        assert_eq!(char_color(&job, "class"), Some(KEYWORD));
        assert_eq!(char_color(&job, "void"), Some(KEYWORD));
        assert_eq!(char_color(&job, "final"), Some(KEYWORD));
        assert_eq!(char_color(&job, "@override"), Some(ANNOTATION));
        assert_eq!(char_color(&job, "'p'"), Some(STRING));
        assert_eq!(char_color(&job, "42"), Some(NUMBER));
        assert_eq!(char_color(&job, "// note"), Some(COMMENT));

        let cached = layout_tokens(&all_tokens(text), text, "dart", font);
        assert_eq!(per_char_colors(&cached), per_char_colors(&job));
    }

    #[test]
    fn dart_triple_quoted_strings_are_coloured_across_lines() {
        let text = "final s = \"\"\"\nline one\nline two\"\"\";\nfinal n = 1;\n";
        let font = FontId::monospace(13.0);
        let job = layout(text, "dart", font.clone());
        assert_eq!(char_color(&job, "line one"), Some(STRING));
        assert_eq!(char_color(&job, "line two"), Some(STRING));
        assert_eq!(char_color(&job, "final"), Some(KEYWORD));
        assert_eq!(char_color(&job, "s ="), Some(BASE));
        assert_eq!(char_color(&job, "1"), Some(NUMBER));

        let cached = layout_tokens(&all_tokens(text), text, "dart", font);
        assert_eq!(per_char_colors(&cached), per_char_colors(&job));
        assert!(
            all_tokens(text)
                .iter()
                .any(|token| token.starts_with("raw:")),
            "triple strings share the multi-line raw token kind"
        );
    }

    #[test]
    fn unterminated_triple_quoted_string_keeps_the_rest_as_string() {
        let text = "final s = \"\"\"unfinished\nfinal n = 1;\n";
        let font = FontId::monospace(13.0);
        let job = layout(text, "dart", font.clone());
        assert_eq!(char_color(&job, "unfinished"), Some(STRING));
        assert_eq!(char_color(&job, "final n"), Some(STRING));
        let cached = layout_tokens(&all_tokens(text), text, "dart", font);
        assert_eq!(per_char_colors(&cached), per_char_colors(&job));
    }

    #[test]
    fn incremental_tracks_a_triple_quoted_string_being_closed() {
        let old_text = "final s = \"\"\"one\ntwo\n";
        let new_text = "final s = \"\"\"one\ntwo\"\"\";\nfinal n = 1;\n";
        let old_tokens = all_tokens(old_text);
        let expected = all_tokens(new_text);
        assert_eq!(incremental(&old_tokens, new_text, old_text), expected);
        let font = FontId::monospace(13.0);
        let cached = layout_tokens(&expected, new_text, "dart", font.clone());
        let job = layout(new_text, "dart", font);
        assert_eq!(per_char_colors(&cached), per_char_colors(&job));
    }

    #[test]
    fn kotlin_triple_quoted_multiline_sql_is_still_retagged() {
        let text = "val q = \"\"\"\nSELECT id\nFROM users\n\"\"\"\n";
        let tokens = all_tokens(text);
        assert!(
            tokens.iter().any(|t| t.starts_with("raw:\"\"\"")),
            "{tokens:?}"
        );
        let retagged = retag_injections(&tokens, text);
        assert_eq!(tokens_text(&retagged), text);
        assert!(
            retagged.iter().any(|t| t.starts_with("injkw:SELECT")),
            "{retagged:?}"
        );
        assert!(
            retagged.iter().any(|t| t.starts_with("injkw:FROM")),
            "{retagged:?}"
        );
        let font = FontId::monospace(13.0);
        let cached = layout_tokens(&tokens, text, "kt", font);
        assert!(colors(&cached).contains(&INJECTION));
    }

    #[test]
    fn dart_block_comments_and_doc_comments_are_coloured() {
        let text = "/// doc\n/* block\n   still */\nclass A {}\n";
        let font = FontId::monospace(13.0);
        let job = layout(text, "dart", font.clone());
        assert_eq!(char_color(&job, "/// doc"), Some(COMMENT));
        assert_eq!(char_color(&job, "/* block"), Some(COMMENT));
        assert_eq!(char_color(&job, "still */"), Some(COMMENT));
        assert_eq!(char_color(&job, "class"), Some(KEYWORD));

        let cached = layout_tokens(&all_tokens(text), text, "dart", font);
        assert_eq!(per_char_colors(&cached), per_char_colors(&job));
    }

    #[test]
    fn python_hash_comments_are_coloured_and_floor_division_is_not_a_comment() {
        let font = FontId::monospace(13.0);
        let text = "x = 1  # note\ny = \"# not comment\"\n";
        let job = layout(text, "py", font.clone());
        assert_eq!(char_color(&job, "# note"), Some(COMMENT));
        assert_eq!(char_color(&job, "\"# not comment\""), Some(STRING));
        let cached = layout_tokens(&all_tokens(text), text, "py", font.clone());
        assert_eq!(per_char_colors(&cached), per_char_colors(&job));

        let division = "def half(x):  # trailing\n    return x // 2\n";
        let job = layout(division, "py", font.clone());
        assert_eq!(char_color(&job, "def"), Some(KEYWORD));
        assert_eq!(char_color(&job, "# trailing"), Some(COMMENT));
        assert_eq!(char_color(&job, "//"), Some(BASE));
        let cached = layout_tokens(&all_tokens(division), division, "py", font);
        assert_eq!(per_char_colors(&cached), per_char_colors(&job));
    }

    #[test]
    fn sql_keywords_are_case_insensitive_and_dash_comments_are_coloured() {
        let text = "SELECT id FROM t -- note\nwhere x = 1";
        let font = FontId::monospace(13.0);
        let job = layout(text, "sql", font.clone());
        assert_eq!(char_color(&job, "SELECT"), Some(KEYWORD));
        assert_eq!(char_color(&job, "FROM"), Some(KEYWORD));
        assert_eq!(char_color(&job, "where"), Some(KEYWORD));
        assert_eq!(char_color(&job, "-- note"), Some(COMMENT));
        assert_eq!(char_color(&job, "1"), Some(NUMBER));

        let cached = layout_tokens(&all_tokens(text), text, "sql", font);
        assert_eq!(per_char_colors(&cached), per_char_colors(&job));
    }

    #[test]
    fn shell_hash_comments_respect_word_boundaries() {
        let text = "echo \"x\" # note\nlen=${#arr}\n";
        let font = FontId::monospace(13.0);
        let job = layout(text, "sh", font.clone());
        assert_eq!(char_color(&job, "echo"), Some(KEYWORD));
        assert_eq!(char_color(&job, "# note"), Some(COMMENT));
        assert_eq!(char_color(&job, "${#arr}"), Some(BASE));

        let cached = layout_tokens(&all_tokens(text), text, "sh", font);
        assert_eq!(per_char_colors(&cached), per_char_colors(&job));
    }

    #[test]
    fn html_is_coloured_by_the_markup_highlighter() {
        let job = layout("<p class=\"x\">hi</p>", "html", FontId::monospace(13.0));
        let colors = colors(&job);
        assert!(colors.contains(&TAG));
        assert!(colors.contains(&STRING));
    }

    #[test]
    fn plugin_languages_have_keyword_highlighting() {
        let cases = [
            ("dart", "class"),
            ("kt", "fun"),
            ("rust", "fn"),
            ("py", "def"),
            ("ts", "interface"),
            ("js", "function"),
            ("go", "func"),
            ("cpp", "template"),
            ("cs", "namespace"),
            ("php", "function"),
            ("swift", "func"),
            ("lua", "local"),
            ("rb", "def"),
            ("sh", "if"),
            ("sql", "select"),
            ("yaml", "true"),
            ("toml", "true"),
            ("json", "true"),
            ("tf", "resource"),
            ("proto", "message"),
            ("graphql", "query"),
        ];
        for (ext, word) in cases {
            let job = layout(word, ext, FontId::monospace(13.0));
            assert_eq!(
                char_color(&job, word),
                Some(KEYWORD),
                "{ext} should colour {word}"
            );
        }
    }
}
