# Rust Studio native file languages

`rstudio-files` is a Rust 2021 stdio language server. One executable handles 25 language entries (26 IDs including TSV) and five formatter entries. Editing needs no network, SDK, language runtime or external formatter. The server uses in-memory open documents and never saves files.

## Build and run

Use stable Rust with Cargo and an appropriate linker (MSVC build tools on Windows). Tested with Rust 1.99.1. The first build needs the crates listed in Cargo.lock or a populated Cargo cache. From this directory run

```powershell
cargo build --locked
cargo fmt --check
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo build --release --locked
python -B tests/wire.py target/release/rstudio-files.exe
python -B tests/measure.py target/release/rstudio-files.exe
```

Check each exit status before continuing. Python 3.11 is used only for acceptance and Windows measurements. For an offline build with cached dependencies add `--offline`. The crate includes the host JSON and XML token formatters from Rust Studio 85bed21 under the bundled MIT or Apache 2.0 licenses. The optional tests/host programs require a host checkout. The crate and its Cargo tests build independently.

For an example, run the wire test above. It launches a hidden server, opens an incomplete JSON buffer, receives diagnostics, replaces the text with `{"雪":true}`, checks the outline, hover and completion, and requests an edit. The server returns a whole-document replacement. The editor decides when to apply it. For interactive use see [INTEGRATION.md](INTEGRATION.md).

## File recognition and editing

The [manifest](plugin.toml) lists every declared suffix and grammar. Detection ignores ASCII case and accepts both path separators. A recognized languageId from the client takes precedence over URI detection. Additional server filenames include Dockerfile and Dockerfile.*, Makefile, GNUmakefile, CMakeLists.txt, .editorconfig, .bashrc, .bash_profile, BUILD, WORKSPACE, BUILD.bazel, WORKSPACE.bazel and MODULE.bazel. See the host routing exceptions in INTEGRATION.md.

The server returns flat declaration outlines with identifier ranges. Hover shows the language, name and declaration line or a keyword label. Completion filters local symbols and language vocabulary by the typed prefix. Definition resolves the first matching spelling in the document. References use declaration spans and unmasked words. This is lexical navigation without scope inference, import resolution or cross-file indexing. Quoted strings and comments are generally masked. Repeated keys share a spelling. Keys, headings and column headers have declaration targets even when there is no use site. Table cells have no inferred foreign keys. Tokenization is a library API. Studio highlighting uses manifest keyword/comment tables and its built-in grammars.

| Files | Coverage and limits |
|---|---|
| json, jsonc | Nested string keys, strict serde_json syntax. JSONC comments and trailing commas produce errors. Escapes retain source spelling. |
| yaml, yml | YAML concrete syntax tree keys and anchors, lexical aliases, fallback outline on incomplete input. Semi-tolerant parser. The conservative parser budget rejects over 48 flow openers per file, over 48 indentation bytes or over 24 sequence markers on a line. |
| toml | TOML parser validation with line-based tables and assignments. Dotted keys remain together. Multiline strings and escaped key components have limited outline support. |
| ini, cfg, editorconfig, properties | Sections, globs, assignments and escaped Properties separators. Diagnostics cover unfinished sections and trailing continuation escapes. No glob evaluation or continuation joining. |
| xml, xsd, xsl, svg | roxmltree validation and qualified start tags. No schema validation or entity lookup. |
| csv, tsv, tab | Header spans, strict quote checking and fixed record width. Comma and tab delimiters are distinct. The first physical record supplies header names, retaining doubled quotes. |
| md, markdown, mdx | ATX headings outside backtick/tilde fences. Unclosed fences reported. No Setext, MDX expression or embedded-language analysis. |
| html, htm, css | Start tags, quoted IDs, simple selectors and custom properties. Checks unfinished tags or delimiters. No DOM repair, complex script parsing or CSS cascade. |
| mmd, mermaid, dot, gv | Flowchart nodes, subgraphs, named graphs, explicit nodes and lexical edge references. Checks dangling Mermaid arrows and DOT delimiters. No diagram layout or general sequence grammar. |
| dockerfile, mk, mak | FROM … AS stages, first ARG/ENV binding, simple targets and assignments. Checks missing instruction arguments and incomplete include/ifeq lines. Recipe tabs are excluded from declarations. No macro expansion. |
| sh, bash, cmake, bzl, star, bazel | Shell functions/assignments, CMake projects, targets and functions, Starlark def, first double-quoted load binding and named targets. Checks unfinished shell function headers and CMake/Starlark balance. No heredoc, macro or BUILD evaluation. |
| sql, ddl, graphql, gql, graphqls | Simple unquoted CREATE names, GraphQL types, operations and fragments. No dialect, schema or execution checks. |
| lua, hcl, tf, tfvars, proto | Locals and functions, Terraform block labels and assignments, protobuf packages, messages, enums, services and RPCs. No long-bracket variants, template evaluation or schema linking. |
| glsl, vert, frag, geom, tesc, tese, comp, wgsl | Simple structs, functions and bindings. No preprocessing, type checks or shader compilation. |

The last three groups check balanced parentheses, brackets and braces outside common comments and strings. Regex rules cover common single-line declarations. Complex quoting, embedded languages and multiline declarations can produce missing or extra results. Diagnostics currently cover the document. They are editing hints.

## Formatting behavior

Formatting uses fixed defaults regardless of tabSize and insertSpaces. Invalid, unsupported or unchanged input returns an empty edit list. Line endings and final newlines are preserved for uniform LF and CRLF files.

* CSV/TSV removes redundant quotes from nonempty simple fields and compares decoded records before returning an edit. BOM, embedded line endings, delimiters, escaped quotes, blank lines and trailing columns survive. Ragged records or broken quotes decline formatting.
* JSON validates before token-based four-space indentation. Source order, duplicate keys, number tokens and strings survive. Parser depth and numeric limits apply.
* XML uses four spaces and reparses output. CDATA, DOCTYPE, xml:space, mixed text, sensitive leaf whitespace and nested Android string/item content suppress edits. Whitespace between structural child elements is treated as indentation.
* YAML collapses runs of plain spaces in whitespace tokens immediately following mapping colons and reparses. It preserves comments, block scalar tokens, quoted content, anchors and document markers.
* Markdown normalizes ATX heading separators to one space outside fenced and indented code. Documents with a leading --- or +++, any < or an unclosed fence are skipped. Other lines retain their original whitespace, including hard breaks, lists and tables.
