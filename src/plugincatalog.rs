//! Built-in plugin catalog: ready-made manifests for major languages.
//!
//! Installing a catalog entry writes its `plugin.toml` into
//! `<home>/RustStudio/plugins/<id>/` - the same folder scan the registry
//! already reads - so no code, download or restart is needed. Each entry names
//! the language server binary it expects on `PATH`, so the Plugins dialog can
//! say whether the toolchain is ready before the user opens a file.

use crate::pluginmanifest;

pub use crate::plugincatalog_data::{
    extra_native_binaries, managed_tools_root, metadata, native_binary,
    plugin_for_vscode_extension, setup_state, Category, EntryMetadata, InstallCommand,
    InstallMethod, NativeBinary, SetupState, Verification,
};

/// One ready-made plugin manifest in the catalog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CatalogEntry {
    /// Plugin id, also the install folder name and the manifest `id`.
    pub id: &'static str,
    /// Display name shown in the Plugins dialog.
    pub name: &'static str,
    /// Primary language id the plugin claims.
    pub language: &'static str,
    /// Language server executable expected on `PATH`.
    pub server: &'static str,
    /// How to install the server when it is missing.
    pub hint: &'static str,
    /// Complete `plugin.toml` text written by an install.
    pub manifest: &'static str,
}

const DART_FLUTTER: &str = r#"id = "dart-flutter"
name = "Dart & Flutter"
version = "0.1.0"
api = 305
capabilities = ["spawn", "project-read", "project-write"]

[contributes.lsp.dart]
command = "dart"
args = ["language-server", "--protocol=lsp"]

[contributes.dap.dart]
command = "flutter"
args = ["debug-adapter"]

[contributes.run.flutter]
label = "Flutter Run"
command = "flutter run -d {device}"
requires = ["device"]

[contributes.templates.flutter_app]
label = "Flutter App"
command = "flutter create --org {org} {name}"

[contributes.toolwindows.devtools]
label = "Flutter DevTools"
command = "dart devtools --no-launch-browser --machine {vm_service}"
requires = ["vm_service"]

[contributes.toolwindows.pub_get]
label = "Flutter Pub Get"
command = "flutter pub get"
requires = ["project"]

[contributes.toolwindows.pub_upgrade]
label = "Flutter Pub Upgrade"
command = "flutter pub upgrade"
requires = ["project"]

[contributes.toolwindows.analyze]
label = "Flutter Analyze"
command = "flutter analyze"
requires = ["project"]

[contributes.toolwindows.doctor]
label = "Flutter Doctor"
command = "flutter doctor"

[contributes.filetypes]
dart = "dart"
"#;

const PYTHON: &str = r#"id = "python-lsp"
name = "Python"
version = "0.1.0"
api = 305
capabilities = ["spawn", "project-read", "project-write"]

[contributes.lsp.python]
command = "pyright-langserver"
args = ["--stdio"]

[contributes.run.python]
label = "Python File"
command = "python {project}/main.py"

[contributes.filetypes]
py = "python"
pyi = "python"
"#;

const TYPESCRIPT: &str = r#"id = "typescript-lsp"
name = "TypeScript & JavaScript"
version = "0.1.0"
api = 305
capabilities = ["spawn", "project-read", "project-write"]

[contributes.lsp.typescript]
command = "typescript-language-server"
args = ["--stdio"]

[contributes.lsp.javascript]
command = "typescript-language-server"
args = ["--stdio"]

[contributes.run.typescript]
label = "TypeScript (Node)"
command = "node {project}/index.js"

[contributes.filetypes]
ts = "typescript"
tsx = "typescript"
js = "javascript"
jsx = "javascript"
mjs = "javascript"
cjs = "javascript"
"#;

const GO: &str = r#"id = "gopls"
name = "Go"
version = "0.1.0"
api = 305
capabilities = ["spawn", "project-read", "project-write"]

[contributes.lsp.go]
command = "gopls"
args = []

[contributes.run.go]
label = "Go Run"
command = "go run {project}"

[contributes.filetypes]
go = "go"
"#;

const RUST: &str = r#"id = "rust-analyzer"
name = "Rust"
version = "0.1.0"
api = 305
capabilities = ["spawn", "project-read", "project-write"]

[contributes.lsp.rust]
command = "rust-analyzer"
args = []

[contributes.run.cargo]
label = "Cargo Run"
command = "cargo run --manifest-path {project}/Cargo.toml"

[contributes.filetypes]
rs = "rust"
"#;

const CPP: &str = r#"id = "clangd"
name = "C/C++"
version = "0.1.0"
api = 305
capabilities = ["spawn", "project-read", "project-write"]

[contributes.lsp.cpp]
command = "clangd"
args = []

[contributes.run.cmake]
label = "CMake Build"
command = "cmake --build {project}"

[contributes.filetypes]
cpp = "cpp"
cc = "cpp"
cxx = "cpp"
hpp = "cpp"
hh = "cpp"
c = "cpp"
"#;

const JAVA: &str = r#"id = "java-lsp"
name = "Java"
version = "0.1.0"
api = 305
capabilities = ["spawn", "project-read", "project-write"]

[contributes.lsp.java]
command = "jdtls"
args = []

[contributes.filetypes]
java = "java"
"#;

const KOTLIN: &str = r#"id = "kotlin-lsp"
name = "Kotlin"
version = "0.1.0"
api = 305
capabilities = ["spawn", "project-read", "project-write"]

[contributes.lsp.kotlin]
command = "kotlin-language-server"
args = []

[contributes.filetypes]
kt = "kotlin"
kts = "kotlin"
"#;

const RUBY: &str = r#"id = "ruby-lsp"
name = "Ruby"
version = "0.1.0"
api = 305
capabilities = ["spawn", "project-read", "project-write"]

[contributes.lsp.ruby]
command = "solargraph"
args = ["stdio"]

[contributes.filetypes]
rb = "ruby"
"#;

const PHP: &str = r#"id = "php-lsp"
name = "PHP"
version = "0.1.0"
api = 305
capabilities = ["spawn", "project-read", "project-write"]

[contributes.lsp.php]
command = "intelephense"
args = ["--stdio"]

[contributes.filetypes]
php = "php"
"#;

const SWIFT: &str = r#"id = "swift-lsp"
name = "Swift"
version = "0.1.0"
api = 305
capabilities = ["spawn", "project-read", "project-write"]

[contributes.lsp.swift]
command = "sourcekit-lsp"
args = []

[contributes.filetypes]
swift = "swift"
"#;

const CSHARP: &str = r#"id = "csharp-lsp"
name = "C#"
version = "0.1.0"
api = 305
capabilities = ["spawn", "project-read", "project-write"]

[contributes.lsp.csharp]
command = "omnisharp"
args = ["--languageserver"]

[contributes.filetypes]
cs = "csharp"
"#;

const LUA: &str = r#"id = "lua-lsp"
name = "Lua"
version = "0.1.0"
api = 305
capabilities = ["spawn", "project-read", "project-write"]

[contributes.lsp.lua]
command = "lua-language-server"
args = []

[contributes.filetypes]
lua = "lua"
"#;

const YAML: &str = r#"id = "yaml-lsp"
name = "YAML"
version = "0.1.0"
api = 305
capabilities = ["spawn", "project-read", "project-write"]

[contributes.lsp.yaml]
command = "yaml-language-server"
args = ["--stdio"]

[contributes.filetypes]
yaml = "yaml"
yml = "yaml"
"#;

const JSON: &str = r#"id = "json-lsp"
name = "JSON"
version = "0.1.0"
api = 305
capabilities = ["spawn", "project-read", "project-write"]

[contributes.lsp.json]
command = "vscode-json-language-server"
args = ["--stdio"]

[contributes.filetypes]
json = "json"
jsonc = "json"
"#;

const HTML: &str = r#"id = "html-lsp"
name = "HTML"
version = "0.1.0"
api = 305
capabilities = ["spawn", "project-read", "project-write"]

[contributes.lsp.html]
command = "vscode-html-language-server"
args = ["--stdio"]

[contributes.filetypes]
html = "html"
htm = "html"
"#;

const CSS: &str = r#"id = "css-lsp"
name = "CSS"
version = "0.1.0"
api = 305
capabilities = ["spawn", "project-read", "project-write"]

[contributes.lsp.css]
command = "vscode-css-language-server"
args = ["--stdio"]

[contributes.filetypes]
css = "css"
scss = "scss"
less = "less"
"#;

const SHELL: &str = r#"id = "shellscript-lsp"
name = "Shell (Bash)"
version = "0.1.0"
api = 305
capabilities = ["spawn", "project-read", "project-write"]

[contributes.lsp.shellscript]
command = "bash-language-server"
args = ["start"]

[contributes.filetypes]
sh = "shellscript"
bash = "shellscript"
"#;

const SQL: &str = r#"id = "sql-lsp"
name = "SQL"
version = "0.1.0"
api = 305
capabilities = ["spawn", "project-read", "project-write"]

[contributes.lsp.sql]
command = "sqls"
args = []

[contributes.filetypes]
sql = "sql"
"#;

const TOML: &str = r#"id = "toml-lsp"
name = "TOML"
version = "0.1.0"
api = 305
capabilities = ["spawn", "project-read", "project-write"]

[contributes.lsp.toml]
command = "taplo"
args = ["lsp", "stdio"]

[contributes.filetypes]
toml = "toml"
"#;

const XML: &str = r#"id = "xml-lsp"
name = "XML"
version = "0.1.0"
api = 305
capabilities = ["spawn", "project-read", "project-write"]

[contributes.lsp.xml]
command = "lemminx"
args = []

[contributes.filetypes]
xml = "xml"
"#;

const MARKDOWN: &str = r#"id = "markdown-lsp"
name = "Markdown"
version = "0.1.0"
api = 305
capabilities = ["spawn", "project-read", "project-write"]

[contributes.lsp.markdown]
command = "marksman"
args = ["server"]

[contributes.filetypes]
md = "markdown"
markdown = "markdown"
"#;

const GRAPHQL: &str = r#"id = "graphql-lsp"
name = "GraphQL"
version = "0.1.0"
api = 305
capabilities = ["spawn", "project-read", "project-write"]

[contributes.lsp.graphql]
command = "graphql-lsp"
args = ["server", "--method", "stream"]

[contributes.filetypes]
graphql = "graphql"
gql = "graphql"
"#;

const PROTOBUF: &str = r#"id = "protobuf-lsp"
name = "Protocol Buffers"
version = "0.1.0"
api = 305
capabilities = ["spawn", "project-read", "project-write"]

[contributes.lsp.proto]
command = "protols"
args = []

[contributes.filetypes]
proto = "proto"
"#;

const TERRAFORM: &str = r#"id = "terraform-lsp"
name = "Terraform"
version = "0.1.0"
api = 305
capabilities = ["spawn", "project-read", "project-write"]

[contributes.lsp.terraform]
command = "terraform-ls"
args = ["serve"]

[contributes.filetypes]
tf = "terraform"
tfvars = "terraform"
"#;

const DOCKERFILE: &str = r#"id = "dockerfile-lsp"
name = "Dockerfile"
version = "0.1.0"
api = 305
capabilities = ["spawn", "project-read", "project-write"]

[contributes.lsp.dockerfile]
command = "docker-langserver"
args = ["--stdio"]

[contributes.filetypes]
dockerfile = "dockerfile"
"#;

const KTLINT: &str = r#"id = "ktlint"
name = "ktlint"
version = "0.1.0"
api = 305
capabilities = ["spawn", "project-read", "project-write"]

[contributes.toolwindows.ktlint]
label = "ktlint"
command = "ktlint {project}"
requires = ["project"]
"#;

const DETEKT: &str = r#"id = "detekt"
name = "detekt"
version = "0.1.0"
api = 305
capabilities = ["spawn", "project-read", "project-write"]

[contributes.toolwindows.detekt]
label = "detekt"
command = "detekt --input {project}"
requires = ["project"]
"#;

const CHECKSTYLE: &str = r#"id = "checkstyle"
name = "Checkstyle"
version = "0.1.0"
api = 305
capabilities = ["spawn", "project-read", "project-write"]

[contributes.toolwindows.checkstyle]
label = "Checkstyle"
command = "checkstyle -c /google_checks.xml {project}"
requires = ["project"]
"#;

const PLANTUML: &str = r#"id = "plantuml"
name = "PlantUML"
version = "0.1.0"
api = 305
capabilities = ["spawn", "project-read", "project-write"]

[contributes.toolwindows.plantuml]
label = "PlantUML"
command = "plantuml -tsvg {project}"
requires = ["project"]
"#;

const SQLFLUFF: &str = r#"id = "sqlfluff"
name = "SQLFluff"
version = "0.1.0"
api = 305
capabilities = ["spawn", "project-read", "project-write"]

[contributes.toolwindows.sqlfluff]
label = "SQLFluff Lint"
command = "sqlfluff lint {project}"
requires = ["project"]
"#;

const YAMLLINT: &str = r#"id = "yamllint"
name = "yamllint"
version = "0.1.0"
api = 305
capabilities = ["spawn", "project-read", "project-write"]

[contributes.toolwindows.yamllint]
label = "yamllint"
command = "yamllint {project}"
requires = ["project"]
"#;

/// Every catalog entry, in the order the Plugins dialog lists them.
///
/// The original 32 entries are listed first, followed by the entries from
/// [`crate::plugincatalog_data`]. The combined slice is built once.
pub fn entries() -> &'static [CatalogEntry] {
    static ALL: std::sync::OnceLock<Vec<CatalogEntry>> = std::sync::OnceLock::new();
    ALL.get_or_init(|| {
        let mut all = base_entries().to_vec();
        all.extend_from_slice(crate::plugincatalog_data::extra_entries());
        // For every id that has a generated native manifest, marketplace
        // installation writes the native manifest and the shared executable.
        // The original external manifest stays available through
        // [`external_manifest`] and is preserved as `plugin.external.toml`.
        for entry in &mut all {
            if let Some(native) = crate::plugincatalog_data::native_manifest(entry.id) {
                entry.manifest = native;
                entry.server = "rstudio-lang-lsp";
                entry.hint = "Install the catalog plugin; the verified rstudio-lang-lsp executable is copied into the Rust Studio tools folder.";
            } else if let Some(native) = crate::plugincatalog_data::native_tool_manifest(entry.id) {
                entry.manifest = native;
                entry.server = "rstudio-devtools";
                entry.hint = "Install the catalog plugin; the verified rstudio-devtools executable is copied into the Rust Studio tools folder.";
            } else if let Some(native) = crate::plugincatalog_data::native_dart_manifest(entry.id) {
                entry.manifest = native;
                entry.server = "dart-rust-lsp";
                entry.hint = "Install the catalog plugin; verified dart-rust-lsp, dart-rust-dap, and dart-rust executables are copied into the Rust Studio tools folder. Official Flutter SDK remains available for production builds.";
            }
        }
        all
    })
}

/// The original catalog manifest for `id` before the native override.
///
/// Marketplace installation stores this text as `plugin.external.toml` when it
/// differs from the installed native manifest, so uninstall can restore the
/// external provider. Returns `None` for an unknown id.
pub fn external_manifest(id: &str) -> Option<&'static str> {
    base_entries()
        .iter()
        .chain(crate::plugincatalog_data::extra_entries().iter())
        .find(|entry| entry.id == id)
        .map(|entry| entry.manifest)
}

/// The original 32 curated entries.
fn base_entries() -> &'static [CatalogEntry] {
    &[
        CatalogEntry {
            id: "dart-flutter",
            name: "Dart & Flutter",
            language: "dart",
            server: "dart",
            hint: "Install the Flutter SDK and put dart and flutter on PATH.",
            manifest: DART_FLUTTER,
        },
        CatalogEntry {
            id: "python-lsp",
            name: "Python",
            language: "python",
            server: "pyright-langserver",
            hint: "npm install -g pyright",
            manifest: PYTHON,
        },
        CatalogEntry {
            id: "typescript-lsp",
            name: "TypeScript & JavaScript",
            language: "typescript",
            server: "typescript-language-server",
            hint: "npm install -g typescript typescript-language-server",
            manifest: TYPESCRIPT,
        },
        CatalogEntry {
            id: "gopls",
            name: "Go",
            language: "go",
            server: "gopls",
            hint: "go install golang.org/x/tools/gopls@latest",
            manifest: GO,
        },
        CatalogEntry {
            id: "rust-analyzer",
            name: "Rust",
            language: "rust",
            server: "rust-analyzer",
            hint: "rustup component add rust-analyzer",
            manifest: RUST,
        },
        CatalogEntry {
            id: "clangd",
            name: "C/C++",
            language: "cpp",
            server: "clangd",
            hint: "Install LLVM (clangd) and put clangd on PATH.",
            manifest: CPP,
        },
        CatalogEntry {
            id: "java-lsp",
            name: "Java",
            language: "java",
            server: "jdtls",
            hint: "Install Eclipse JDT Language Server (jdtls) and put it on PATH.",
            manifest: JAVA,
        },
        CatalogEntry {
            id: "kotlin-lsp",
            name: "Kotlin",
            language: "kotlin",
            server: "kotlin-language-server",
            hint: "Install kotlin-language-server and put it on PATH.",
            manifest: KOTLIN,
        },
        CatalogEntry {
            id: "ruby-lsp",
            name: "Ruby",
            language: "ruby",
            server: "solargraph",
            hint: "gem install solargraph",
            manifest: RUBY,
        },
        CatalogEntry {
            id: "php-lsp",
            name: "PHP",
            language: "php",
            server: "intelephense",
            hint: "npm install -g intelephense",
            manifest: PHP,
        },
        CatalogEntry {
            id: "swift-lsp",
            name: "Swift",
            language: "swift",
            server: "sourcekit-lsp",
            hint: "Install the Swift toolchain (sourcekit-lsp) and put it on PATH.",
            manifest: SWIFT,
        },
        CatalogEntry {
            id: "csharp-lsp",
            name: "C#",
            language: "csharp",
            server: "omnisharp",
            hint: "Download OmniSharp (OmniSharp.exe on Windows) and put it on PATH.",
            manifest: CSHARP,
        },
        CatalogEntry {
            id: "lua-lsp",
            name: "Lua",
            language: "lua",
            server: "lua-language-server",
            hint: "Install lua-language-server and put it on PATH.",
            manifest: LUA,
        },
        CatalogEntry {
            id: "yaml-lsp",
            name: "YAML",
            language: "yaml",
            server: "yaml-language-server",
            hint: "npm install -g yaml-language-server",
            manifest: YAML,
        },
        CatalogEntry {
            id: "json-lsp",
            name: "JSON",
            language: "json",
            server: "vscode-json-language-server",
            hint: "npm install -g vscode-langservers-extracted",
            manifest: JSON,
        },
        CatalogEntry {
            id: "html-lsp",
            name: "HTML",
            language: "html",
            server: "vscode-html-language-server",
            hint: "npm install -g vscode-langservers-extracted",
            manifest: HTML,
        },
        CatalogEntry {
            id: "css-lsp",
            name: "CSS",
            language: "css",
            server: "vscode-css-language-server",
            hint: "npm install -g vscode-langservers-extracted",
            manifest: CSS,
        },
        CatalogEntry {
            id: "shellscript-lsp",
            name: "Shell (Bash)",
            language: "shellscript",
            server: "bash-language-server",
            hint: "npm install -g bash-language-server",
            manifest: SHELL,
        },
        CatalogEntry {
            id: "sql-lsp",
            name: "SQL",
            language: "sql",
            server: "sqls",
            hint: "go install github.com/sqls-server/sqls@latest",
            manifest: SQL,
        },
        CatalogEntry {
            id: "toml-lsp",
            name: "TOML",
            language: "toml",
            server: "taplo",
            hint: "cargo install taplo-cli --locked",
            manifest: TOML,
        },
        CatalogEntry {
            id: "xml-lsp",
            name: "XML",
            language: "xml",
            server: "lemminx",
            hint: "Install Eclipse LemMinX and put lemminx on PATH.",
            manifest: XML,
        },
        CatalogEntry {
            id: "markdown-lsp",
            name: "Markdown",
            language: "markdown",
            server: "marksman",
            hint: "Install marksman and put marksman on PATH.",
            manifest: MARKDOWN,
        },
        CatalogEntry {
            id: "graphql-lsp",
            name: "GraphQL",
            language: "graphql",
            server: "graphql-lsp",
            hint: "npm install -g graphql-language-service-cli",
            manifest: GRAPHQL,
        },
        CatalogEntry {
            id: "protobuf-lsp",
            name: "Protocol Buffers",
            language: "proto",
            server: "protols",
            hint: "cargo install protols",
            manifest: PROTOBUF,
        },
        CatalogEntry {
            id: "terraform-lsp",
            name: "Terraform",
            language: "terraform",
            server: "terraform-ls",
            hint: "Install HashiCorp terraform-ls and put terraform-ls on PATH.",
            manifest: TERRAFORM,
        },
        CatalogEntry {
            id: "dockerfile-lsp",
            name: "Dockerfile",
            language: "dockerfile",
            server: "docker-langserver",
            hint: "npm install -g dockerfile-language-server-nodejs",
            manifest: DOCKERFILE,
        },
        CatalogEntry {
            id: "ktlint",
            name: "ktlint",
            language: "kotlin",
            server: "ktlint",
            hint: "Install ktlint and put ktlint on PATH.",
            manifest: KTLINT,
        },
        CatalogEntry {
            id: "detekt",
            name: "detekt",
            language: "kotlin",
            server: "detekt",
            hint: "Install detekt CLI and put detekt on PATH.",
            manifest: DETEKT,
        },
        CatalogEntry {
            id: "checkstyle",
            name: "Checkstyle",
            language: "java",
            server: "checkstyle",
            hint: "Install Checkstyle CLI and put checkstyle on PATH.",
            manifest: CHECKSTYLE,
        },
        CatalogEntry {
            id: "plantuml",
            name: "PlantUML",
            language: "plantuml",
            server: "plantuml",
            hint: "Install PlantUML and put plantuml on PATH (needs Java).",
            manifest: PLANTUML,
        },
        CatalogEntry {
            id: "sqlfluff",
            name: "SQLFluff",
            language: "sql",
            server: "sqlfluff",
            hint: "pip install sqlfluff",
            manifest: SQLFLUFF,
        },
        CatalogEntry {
            id: "yamllint",
            name: "yamllint",
            language: "yaml",
            server: "yamllint",
            hint: "pip install yamllint",
            manifest: YAMLLINT,
        },
    ]
}

/// The catalog entry with `id`, if one exists.
pub fn entry(id: &str) -> Option<&'static CatalogEntry> {
    entries().iter().find(|entry| entry.id == id)
}

/// Whether the entry's language server executable is on `PATH`.
///
/// Uses the same resolver as the language-server launcher, so a `.bat`/`.cmd`
/// shim found through `PATHEXT` counts as available.
pub fn server_available(entry: &CatalogEntry) -> bool {
    crate::pluginlsp::resolve(entry.server).is_some()
}

/// The parsed manifest of `entry`; catalog manifests are validated by tests.
pub fn manifest(entry: &CatalogEntry) -> pluginmanifest::Manifest {
    pluginmanifest::parse(entry.manifest).expect("catalog manifests are valid")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn every_catalog_entry_parses_and_resolves_in_the_registry() {
        let mut ids = HashSet::new();
        for entry in entries() {
            assert!(ids.insert(entry.id), "duplicate catalog id {}", entry.id);
            let manifest = pluginmanifest::parse(entry.manifest)
                .unwrap_or_else(|error| panic!("{}: {error}", entry.id));
            assert_eq!(manifest.id, entry.id, "manifest id mismatch");
            assert_eq!(manifest.api, 305, "{}", entry.id);
            let mut registry = crate::pluginregistry::Registry::new();
            registry.add_manifest(&manifest);
            if manifest.lsp.is_empty() {
                if !manifest.toolwindows.is_empty() {
                    // Tool-window-only plugin: its executable is the tool window's
                    // command, and the registry must expose the window.
                    let window = &manifest.toolwindows[0];
                    assert_eq!(
                        window.command.split_whitespace().next(),
                        Some(entry.server),
                        "{} tool window command does not start with its server",
                        entry.id
                    );
                    assert!(
                        registry.tool_window(&window.key).is_some(),
                        "{} did not resolve a tool window",
                        entry.id
                    );
                } else {
                    assert!(
                        !manifest.themes.is_empty()
                            || !manifest.icons.is_empty()
                            || !manifest.formatters.is_empty()
                            || !manifest.commands.is_empty(),
                        "{} contributes nothing",
                        entry.id
                    );
                    assert!(
                        registry.themes().iter().any(|t| t.plugin == entry.id)
                            || registry.icons().iter().any(|i| i.plugin == entry.id)
                            || registry.formatters().iter().any(|f| f.plugin == entry.id)
                            || registry.commands().iter().any(|c| c.plugin == entry.id),
                        "{} did not register any contribution",
                        entry.id
                    );
                }
                continue;
            }
            assert!(
                manifest
                    .lsp
                    .iter()
                    .any(|lsp| lsp.language == entry.language && lsp.command == entry.server),
                "{} does not declare its server for {}",
                entry.id,
                entry.language
            );
            assert!(
                manifest
                    .filetypes
                    .iter()
                    .any(|(_, language)| language == entry.language),
                "{} has no filetype for {}",
                entry.id,
                entry.language
            );
            let server = registry
                .lsp_for(entry.language)
                .unwrap_or_else(|| panic!("{} did not resolve a server", entry.id));
            assert_eq!(server.command, entry.server, "{}", entry.id);
            assert_eq!(server.plugin, entry.id, "{}", entry.id);
        }
        assert!(entries().len() >= 15, "catalog covers the major languages");
    }

    #[test]
    fn catalog_lookup_and_manifest_round_trip() {
        let dart = entry("dart-flutter").expect("Dart & Flutter is in the catalog");
        assert_eq!(dart.language, "dart");
        let manifest = manifest(dart);
        assert_eq!(manifest.toolwindows.len(), 5);
        assert_eq!(manifest.runs.len(), 2);
        assert_eq!(manifest.templates.len(), 1);
        let text = pluginmanifest::to_text(&manifest);
        assert_eq!(pluginmanifest::parse(&text).unwrap(), manifest);
        assert!(entry("not-a-plugin").is_none());
    }

    #[test]
    fn availability_reports_missing_server_binaries() {
        let missing = CatalogEntry {
            id: "missing",
            name: "Missing",
            language: "missing",
            server: "rstudio-catalog-missing-server-xyz",
            hint: "",
            manifest: "",
        };
        assert!(!server_available(&missing));
    }
}
