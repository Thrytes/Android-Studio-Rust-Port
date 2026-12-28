//! Language registry for the file-languages plugin.
//!
//! Declares 26 language IDs, maps file names and extensions to
//! them, and renders the `plugin.toml` manifest the Rust Studio host reads.
//! The registry is built once (lazily) and shared by the server.

use crate::engine::RegexEngine;
use crate::lang::LangOps;
use crate::types::CommentStyle;
use std::sync::OnceLock;

/// LSP SymbolKind constants (subset used by the symbol rules below).
pub const CLASS: u64 = 5;
pub const FUNCTION: u64 = 12;
pub const VARIABLE: u64 = 13;
pub const NAMESPACE: u64 = 3;
pub const MODULE: u64 = 2;
pub const KEY: u64 = 20;

/// One symbol rule: a regex whose first capture group holds the symbol name.
#[derive(Clone, Copy, Debug)]
pub struct SymbolRule {
    pub pattern: &'static str,
    pub kind: u64,
    pub line_anchored: bool,
}

/// Configuration shared between the regex engine and the manifest renderer.
/// All fields are `Copy` so configs can be `static`.
#[derive(Clone, Copy, Debug)]
pub struct LanguageConfig {
    pub id: &'static str,
    pub extensions: &'static [&'static str],
    pub comment: CommentStyle,
    pub keywords: &'static [&'static str],
    pub symbols: &'static [SymbolRule],
}

/// One registered language.
pub struct Language {
    pub id: &'static str,
    pub extensions: &'static [&'static str],
    pub comment: CommentStyle,
    pub keywords: &'static [&'static str],
    pub ops: Box<dyn LangOps>,
}

/// Host plugin API the manifest targets. Rust Studio is API 305 (3.5).
pub const MANIFEST_API: u32 = 305;

const fn cfg(
    id: &'static str,
    extensions: &'static [&'static str],
    comment: CommentStyle,
    keywords: &'static [&'static str],
    symbols: &'static [SymbolRule],
) -> LanguageConfig {
    LanguageConfig {
        id,
        extensions,
        comment,
        keywords,
        symbols,
    }
}

/// INI / Properties / EditorConfig shared header-or-key rule.
const INI_RULE: SymbolRule = SymbolRule {
    pattern: r"^\s*(?:\[([^\]]+)\]|([^#;=\s][^=\r\n]*?)\s*=)",
    kind: NAMESPACE,
    line_anchored: true,
};

// ---------------------------------------------------------------------------
// Language configurations (all static, all `Copy`).
// ---------------------------------------------------------------------------

static JSON_CFG: LanguageConfig = cfg(
    "json",
    &["json", "jsonc"],
    CommentStyle::Slash,
    &["true", "false", "null"],
    &[SymbolRule {
        pattern: r#""((?:[^"\\]|\\.)*)"\s*:"#,
        kind: KEY,
        line_anchored: false,
    }],
);

static YAML_CFG: LanguageConfig = cfg(
    "yaml",
    &["yaml", "yml"],
    CommentStyle::Hash,
    &["true", "false", "null", "yes", "no", "on", "off"],
    &[SymbolRule {
        pattern: r#"^\s*(?:-\s+)?("[^"]+"|'[^']+'|[^#:"'\s][^:"'\n]*?):(?:\s|$)"#,
        kind: KEY,
        line_anchored: true,
    }],
);

static TOML_CFG: LanguageConfig = cfg(
    "toml",
    &["toml"],
    CommentStyle::Hash,
    &[
        "true",
        "false",
        "dependencies",
        "package",
        "versions",
        "libraries",
        "plugins",
    ],
    &[
        SymbolRule {
            pattern: r"^\s*\[\[?([^\]]+)\]\]?\s*$",
            kind: NAMESPACE,
            line_anchored: true,
        },
        SymbolRule {
            pattern: r"^\s*([^#=\s][^=\r\n]*?)\s*=",
            kind: VARIABLE,
            line_anchored: true,
        },
    ],
);

static INI_CFG: LanguageConfig = cfg(
    "ini",
    &["ini", "cfg"],
    CommentStyle::Hash,
    &["true", "false", "yes", "no", "on", "off"],
    &[INI_RULE],
);

static XML_CFG: LanguageConfig = cfg(
    "xml",
    &["xml", "xsd", "xsl", "svg"],
    CommentStyle::Slash,
    &["xmlns", "version", "encoding", "android"],
    &[SymbolRule {
        pattern: r"<([\p{L}_:][\w.:-]*)",
        kind: CLASS,
        line_anchored: false,
    }],
);

static MARKDOWN_CFG: LanguageConfig = cfg(
    "markdown",
    &["md", "markdown", "mdx"],
    CommentStyle::Hash,
    &["TODO", "NOTE", "WARNING", "IMPORTANT"],
    &[SymbolRule {
        pattern: r"^ {0,3}#{1,6}\s+(.+?)\s*#*\s*$",
        kind: NAMESPACE,
        line_anchored: true,
    }],
);

static HTML_CFG: LanguageConfig = cfg(
    "html",
    &["html", "htm"],
    CommentStyle::Slash,
    &[
        "html", "head", "title", "body", "div", "span", "script", "style", "class", "href",
    ],
    &[
        SymbolRule {
            pattern: r#"<([\p{L}_:][\w.:-]*)"#,
            kind: 5,
            line_anchored: true,
        },
        SymbolRule {
            pattern: r#"(?i)\sid\s*=\s*["']([^"']+)["']"#,
            kind: 13,
            line_anchored: true,
        },
    ],
);

static CSS_CFG: LanguageConfig = cfg(
    "css",
    &["css"],
    CommentStyle::Slash,
    &[
        "display",
        "position",
        "color",
        "background",
        "margin",
        "padding",
        "font",
        "flex",
        "grid",
        "width",
        "height",
    ],
    &[
        SymbolRule {
            pattern: r#"^[ \t]*([^{};/\s][^{};\n]*?)\s*\{"#,
            kind: 5,
            line_anchored: true,
        },
        SymbolRule {
            pattern: r#"(--[\w-]+)\s*:"#,
            kind: 7,
            line_anchored: true,
        },
    ],
);

static DOCKERFILE_CFG: LanguageConfig = cfg(
    "dockerfile",
    &["dockerfile"],
    CommentStyle::Hash,
    &[
        "FROM",
        "RUN",
        "COPY",
        "ADD",
        "WORKDIR",
        "ARG",
        "ENV",
        "EXPOSE",
        "CMD",
        "ENTRYPOINT",
        "USER",
        "LABEL",
        "AS",
        "HEALTHCHECK",
        "VOLUME",
    ],
    &[
        SymbolRule {
            pattern: r"(?i)^\s*FROM\s+\S+\s+AS\s+(\S+)",
            kind: NAMESPACE,
            line_anchored: true,
        },
        SymbolRule {
            pattern: r"(?i)^\s*(?:ARG|ENV|LABEL)\s+([\w.-]+)",
            kind: VARIABLE,
            line_anchored: true,
        },
    ],
);

static MAKEFILE_CFG: LanguageConfig = cfg(
    "makefile",
    &["mk", "mak"],
    CommentStyle::Hash,
    &[
        "include", "ifeq", "ifneq", "ifdef", "ifndef", "else", "endif", "define", "endef",
        "export", "override",
    ],
    &[SymbolRule {
        pattern: r"^([^#\s:=]+)\s*(?::|[+?]?=)",
        kind: FUNCTION,
        line_anchored: true,
    }],
);

static BASH_CFG: LanguageConfig = cfg(
    "bash",
    &["sh", "bash"],
    CommentStyle::Hash,
    &[
        "if", "then", "else", "elif", "fi", "for", "in", "do", "done", "case", "esac", "function",
        "local", "export", "while", "return",
    ],
    &[
        SymbolRule {
            pattern: r"^\s*function\s+([\w-]+)",
            kind: FUNCTION,
            line_anchored: true,
        },
        SymbolRule {
            pattern: r"^\s*([\w-]+)\s*\(\s*\)",
            kind: FUNCTION,
            line_anchored: true,
        },
        SymbolRule {
            pattern: r"^(?:export\s+)?(\w+)=",
            kind: VARIABLE,
            line_anchored: true,
        },
    ],
);

static SQL_CFG: LanguageConfig = cfg(
    "sql",
    &["sql", "ddl"],
    CommentStyle::Dash,
    &[
        "SELECT", "FROM", "WHERE", "JOIN", "ON", "INSERT", "INTO", "UPDATE", "DELETE", "CREATE",
        "TABLE", "VIEW", "INDEX", "GROUP", "BY", "ORDER", "AS", "VALUES", "NULL", "AND", "OR",
    ],
    &[SymbolRule {
        pattern: r#"(?i)\bCREATE\s+(?:TABLE|VIEW|FUNCTION|PROCEDURE|INDEX|SCHEMA|TRIGGER)\s+(?:IF\s+NOT\s+EXISTS\s+)?(\w+)"#,
        kind: CLASS,
        line_anchored: false,
    }],
);

static GRAPHQL_CFG: LanguageConfig = cfg(
    "graphql",
    &["graphql", "gql", "graphqls"],
    CommentStyle::Hash,
    &[
        "type",
        "query",
        "mutation",
        "subscription",
        "fragment",
        "on",
        "schema",
        "enum",
        "input",
        "interface",
        "union",
        "scalar",
        "extend",
        "implements",
    ],
    &[SymbolRule {
        pattern: r"^\s*(?:extend\s+)?(?:type|query|mutation|subscription|fragment|enum|input|interface|union|scalar)\s+(\w+)",
        kind: CLASS,
        line_anchored: true,
    }],
);

static LUA_CFG: LanguageConfig = cfg(
    "lua",
    &["lua"],
    CommentStyle::Dash,
    &[
        "local", "function", "end", "return", "if", "then", "elseif", "else", "for", "in", "do",
        "while", "repeat", "until", "nil", "true", "false",
    ],
    &[
        SymbolRule {
            pattern: r"^\s*(?:local\s+)?function\s+([\w.:]+)",
            kind: FUNCTION,
            line_anchored: true,
        },
        SymbolRule {
            pattern: r"^\s*(?:local\s+)?(\w+)\s*=",
            kind: VARIABLE,
            line_anchored: true,
        },
    ],
);

static HCL_CFG: LanguageConfig = cfg(
    "hcl",
    &["hcl", "tf", "tfvars"],
    CommentStyle::Hash,
    &[
        "resource",
        "provider",
        "module",
        "variable",
        "output",
        "locals",
        "data",
        "terraform",
        "default",
        "type",
        "value",
    ],
    &[
        SymbolRule {
            pattern: r#"^\s*\w+\s+"[^"]+"\s+"([^"]+)"#,
            kind: CLASS,
            line_anchored: true,
        },
        SymbolRule {
            pattern: r#"^\s*(?:variable|output|provider|module)\s+"([^"]+)"#,
            kind: MODULE,
            line_anchored: true,
        },
        SymbolRule {
            pattern: r"^\s*([\w-]+)\s*[={]",
            kind: VARIABLE,
            line_anchored: true,
        },
    ],
);

static PROTOBUF_CFG: LanguageConfig = cfg(
    "protobuf",
    &["proto"],
    CommentStyle::Slash,
    &[
        "syntax", "package", "import", "message", "enum", "service", "rpc", "returns", "repeated",
        "optional", "required", "oneof", "string", "int32", "bool",
    ],
    &[SymbolRule {
        pattern: r"\b(?:package|message|enum|service|rpc|oneof)\s+([\w.]+)",
        kind: NAMESPACE,
        line_anchored: false,
    }],
);

static CMAKE_CFG: LanguageConfig = cfg(
    "cmake",
    &["cmake"],
    CommentStyle::Hash,
    &[
        "cmake_minimum_required",
        "project",
        "set",
        "add_executable",
        "add_library",
        "target_link_libraries",
        "include",
        "function",
        "endfunction",
        "if",
        "endif",
        "find_package",
    ],
    &[SymbolRule {
        pattern: r#"(?i)^\s*(?:project|set|add_executable|add_library|function|macro|option)\s*\(\s*"?([\w.-]+)"#,
        kind: FUNCTION,
        line_anchored: true,
    }],
);

static PROPERTIES_CFG: LanguageConfig = cfg(
    "properties",
    &["properties"],
    CommentStyle::Hash,
    &["true", "false", "org", "android", "sdk", "version"],
    &[SymbolRule {
        pattern: r#"^\s*((?:\\.|[^\s#!:=\\])+)\s*(?:[:=]|\s)"#,
        kind: KEY,
        line_anchored: true,
    }],
);

static CSV_CFG: LanguageConfig = cfg("csv", &["csv"], CommentStyle::Hash, &["true", "false"], &[]);

static TSV_CFG: LanguageConfig = cfg(
    "tsv",
    &["tsv", "tab"],
    CommentStyle::Hash,
    &["true", "false"],
    &[],
);

static EDITORCONFIG_CFG: LanguageConfig = cfg(
    "editorconfig",
    &["editorconfig"],
    CommentStyle::Hash,
    &[
        "root",
        "indent_style",
        "indent_size",
        "tab_width",
        "end_of_line",
        "charset",
        "trim_trailing_whitespace",
        "insert_final_newline",
        "space",
        "tab",
        "true",
        "false",
    ],
    &[INI_RULE],
);

static MERMAID_CFG: LanguageConfig = cfg(
    "mermaid",
    &["mmd", "mermaid"],
    CommentStyle::Hash,
    &[
        "graph",
        "flowchart",
        "subgraph",
        "end",
        "sequenceDiagram",
        "participant",
        "classDiagram",
        "stateDiagram",
        "erDiagram",
        "gantt",
        "TD",
        "LR",
    ],
    &[
        SymbolRule {
            pattern: r#"^\s*(?:subgraph|participant|actor|class)\s+([\w-]+)"#,
            kind: 3,
            line_anchored: true,
        },
        SymbolRule {
            pattern: r#"([\w-]+)\s*[\[({]"#,
            kind: 13,
            line_anchored: true,
        },
        SymbolRule {
            pattern: r#"^\s*([\w]+)\s*-->"#,
            kind: 13,
            line_anchored: true,
        },
    ],
);

static DOT_CFG: LanguageConfig = cfg(
    "dot",
    &["dot", "gv"],
    CommentStyle::Slash,
    &[
        "strict", "graph", "digraph", "subgraph", "node", "edge", "label", "shape", "color",
        "rankdir",
    ],
    &[
        SymbolRule {
            pattern: r#"(?i)\b(?:digraph|graph|subgraph)\s+(?:"([^"]+)"|([\w.-]+))\s*\{"#,
            kind: 3,
            line_anchored: true,
        },
        SymbolRule {
            pattern: r#"^\s*(?:"([^"]+)"|([\w.-]+))\s*(?:\[|;)"#,
            kind: 13,
            line_anchored: true,
        },
    ],
);

static GLSL_CFG: LanguageConfig = cfg(
    "glsl",
    &["glsl", "vert", "frag", "geom", "tesc", "tese", "comp"],
    CommentStyle::Slash,
    &[
        "void",
        "vec2",
        "vec3",
        "vec4",
        "float",
        "uniform",
        "in",
        "out",
        "mat4",
        "layout",
        "struct",
        "sampler2D",
        "return",
    ],
    &[SymbolRule {
        pattern: r#"^\s*(?:layout\s*\([^)]*\)\s*)?(?:uniform|in|out|const)?\s*\w+\s+(\w+)\s*[=({;]"#,
        kind: VARIABLE,
        line_anchored: true,
    }],
);

static WGSL_CFG: LanguageConfig = cfg(
    "wgsl",
    &["wgsl"],
    CommentStyle::Slash,
    &[
        "fn", "let", "var", "struct", "const", "override", "return", "vec2", "vec3", "vec4", "f32",
        "u32", "i32", "vertex", "fragment", "compute",
    ],
    &[SymbolRule {
        pattern: r"\b(?:fn|struct|let|var(?:<[^>]+>)?|const|override)\s+(\w+)",
        kind: FUNCTION,
        line_anchored: false,
    }],
);

static STARLARK_CFG: LanguageConfig = cfg(
    "starlark",
    &["bzl", "star", "bazel"],
    CommentStyle::Hash,
    &[
        "def", "load", "if", "else", "elif", "in", "for", "return", "True", "False", "None",
        "rule", "struct", "select", "deps", "name",
    ],
    &[
        SymbolRule {
            pattern: r#"^\s*load\s*\(\s*"[^"]+"\s*,\s*"([^"]+)"#,
            kind: FUNCTION,
            line_anchored: true,
        },
        SymbolRule {
            pattern: r"^\s*def\s+(\w+)",
            kind: FUNCTION,
            line_anchored: true,
        },
        SymbolRule {
            pattern: r#"name\s*=\s*"([^"]+)"#,
            kind: VARIABLE,
            line_anchored: true,
        },
        SymbolRule {
            pattern: r"^\s*(\w+)\s*=",
            kind: VARIABLE,
            line_anchored: true,
        },
    ],
);

// ---------------------------------------------------------------------------
// Lazy registry.
// ---------------------------------------------------------------------------

fn build_languages() -> Vec<Language> {
    [
        JSON_CFG,
        YAML_CFG,
        TOML_CFG,
        INI_CFG,
        XML_CFG,
        MARKDOWN_CFG,
        HTML_CFG,
        CSS_CFG,
        DOCKERFILE_CFG,
        MAKEFILE_CFG,
        BASH_CFG,
        SQL_CFG,
        GRAPHQL_CFG,
        LUA_CFG,
        HCL_CFG,
        PROTOBUF_CFG,
        CMAKE_CFG,
        PROPERTIES_CFG,
        CSV_CFG,
        TSV_CFG,
        EDITORCONFIG_CFG,
        MERMAID_CFG,
        DOT_CFG,
        GLSL_CFG,
        WGSL_CFG,
        STARLARK_CFG,
    ]
    .into_iter()
    .map(|config| Language {
        id: config.id,
        extensions: config.extensions,
        keywords: config.keywords,
        comment: config.comment,
        ops: Box::new(RegexEngine::new(config)),
    })
    .collect()
}

static REGISTRY: OnceLock<Vec<Language>> = OnceLock::new();
fn registry() -> &'static [Language] {
    REGISTRY.get_or_init(build_languages)
}

/// Map a file path to its language.
///
/// Special filenames are matched by name before extensions so extensionless
/// files such as `Dockerfile`, `Makefile`, `CMakeLists.txt`, `.editorconfig`,
/// `BUILD` and `WORKSPACE` are detected correctly.
pub fn detect(path: &str) -> Option<&'static Language> {
    let name = path.rsplit(['/', '\\']).next()?.to_ascii_lowercase();
    let ext = match name.as_str() {
        "cmakelists.txt" => "cmake",
        "gnumakefile" => "makefile",
        "makefile" => "makefile",
        "dockerfile" => "dockerfile",
        ".editorconfig" => "editorconfig",
        "build" => "starlark",
        ".bashrc" | ".bash_profile" => "bash",
        "build.bazel" | "workspace.bazel" | "module.bazel" | "workspace" => "starlark",
        _ if name.starts_with("dockerfile.") => "dockerfile",
        _ => name.rsplit('.').next()?,
    };
    registry()
        .iter()
        .find(|lang| lang.extensions.contains(&ext) || lang.id == ext)
}

/// Find a registered language by its id.
pub fn find_by_id(id: &str) -> Option<&'static Language> {
    registry().iter().find(|lang| lang.id == id)
}

/// All registered languages, in manifest order.
pub fn all() -> &'static [Language] {
    registry()
}

/// Render the `plugin.toml` manifest the host reads.
///
/// Every language contributes one `[contributes.lsp.<id>]` server entry
/// (command `rstudio-files`, no args), one filetype row per extension, and one
/// grammar row per extension for the built-in highlighter.
pub fn manifest() -> String {
    let mut out = String::from(
        "id = \"rstudio-files\"\nname = \"Native file languages and formatters\"\n\
        version = \"0.1.0\"\napi = 305\ncapabilities = [\"spawn\", \"project-read\"]\n\n\
        [contributes.filetypes]\n",
    );
    for lang in registry() {
        for ext in lang.extensions {
            out.push_str(&format!("{ext} = \"{}\"\n", lang.id));
        }
    }
    for lang in registry() {
        out.push_str(&format!(
            "\n[contributes.lsp.{}]\ncommand = \"rstudio-files\"\nargs = []\n",
            lang.id
        ));
    }
    for lang in registry() {
        for ext in lang.extensions {
            let words = lang.keywords.join("\", \"");
            let words = if words.is_empty() {
                String::from("[]")
            } else {
                format!("[\"{words}\"]")
            };
            out.push_str(&format!(
                "\n[contributes.grammars.{ext}]\nkeywords = {words}\ncomment = \"{}\"\n",
                comment_name(lang.comment)
            ));
        }
    }
    out
}

fn comment_name(style: CommentStyle) -> &'static str {
    match style {
        CommentStyle::Slash => "slash",
        CommentStyle::Hash => "hash",
        CommentStyle::Dash => "dash",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_matches_extensions() {
        assert_eq!(detect("a.json").map(|l| l.id), Some("json"));
        assert_eq!(detect("a.yaml").map(|l| l.id), Some("yaml"));
        assert_eq!(detect("a.toml").map(|l| l.id), Some("toml"));
        assert_eq!(detect("a.xml").map(|l| l.id), Some("xml"));
        assert_eq!(detect("a.md").map(|l| l.id), Some("markdown"));
        assert_eq!(detect("a.html").map(|l| l.id), Some("html"));
        assert_eq!(detect("a.css").map(|l| l.id), Some("css"));
        assert_eq!(detect("a.sql").map(|l| l.id), Some("sql"));
    }

    #[test]
    fn detect_matches_special_filenames() {
        assert_eq!(detect("Dockerfile").map(|l| l.id), Some("dockerfile"));
        assert_eq!(detect("Dockerfile.dev").map(|l| l.id), Some("dockerfile"));
        assert_eq!(detect("Makefile").map(|l| l.id), Some("makefile"));
        assert_eq!(detect("CMakeLists.txt").map(|l| l.id), Some("cmake"));
        assert_eq!(detect(".editorconfig").map(|l| l.id), Some("editorconfig"));
        assert_eq!(detect("BUILD").map(|l| l.id), Some("starlark"));
        assert_eq!(detect("WORKSPACE").map(|l| l.id), Some("starlark"));
        assert_eq!(detect("workspace.bzl").map(|l| l.id), Some("starlark"));
    }

    #[test]
    fn detect_returns_none_for_unknown() {
        assert!(detect("a.unknown").is_none());
        assert!(detect("README").is_none());
    }

    #[test]
    fn manifest_contains_api_and_capabilities() {
        let text = manifest();
        assert!(text.contains("api = 305"));
        assert!(text.contains("capabilities = [\"spawn\", \"project-read\"]"));
        assert!(text.contains("command = \"rstudio-files\""));
    }

    #[test]
    fn manifest_registers_every_language_as_a_server() {
        let text = manifest();
        for lang in registry() {
            assert!(
                text.contains(&format!("[contributes.lsp.{}]", lang.id)),
                "missing lsp server for {}",
                lang.id
            );
            assert!(
                text.contains("command = \"rstudio-files\""),
                "missing server command"
            );
        }
    }

    #[test]
    fn manifest_registers_filetypes_for_every_extension() {
        let text = manifest();
        for lang in registry() {
            for ext in lang.extensions {
                assert!(
                    text.contains(&format!("{ext} = \"{}\"", lang.id)),
                    "missing filetype {ext} -> {}",
                    lang.id
                );
            }
        }
    }
}
