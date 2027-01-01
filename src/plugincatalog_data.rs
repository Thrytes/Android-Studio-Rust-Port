//! Catalog metadata, setup state and additional catalog entries.
//!
//! The first 32 entries live in `plugincatalog.rs`. This module adds the
//! metadata every entry shares (category, VS Code equivalent, real-server
//! verification, install method) and the newer entries, written with small
//! manifest macros so the data stays compact and consistent.

use crate::plugincatalog::CatalogEntry;

/// One broad ecosystem group used by the marketplace filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    AndroidJvm,
    Web,
    Backend,
    Systems,
    Databases,
    Documentation,
    Infrastructure,
    Scripting,
    GameDev,
    FormattingLinting,
    AiCoding,
    GitCollaboration,
    Testing,
    BuildProductivity,
    ThemesCustomization,
}

impl Category {
    /// Filter order in the marketplace; "All" is added by the UI.
    pub const ALL: [Category; 15] = [
        Category::AndroidJvm,
        Category::Web,
        Category::Backend,
        Category::Systems,
        Category::Databases,
        Category::Documentation,
        Category::Infrastructure,
        Category::Scripting,
        Category::GameDev,
        Category::FormattingLinting,
        Category::AiCoding,
        Category::GitCollaboration,
        Category::Testing,
        Category::BuildProductivity,
        Category::ThemesCustomization,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Category::AndroidJvm => "Android & JVM",
            Category::Web => "Web & Frontend",
            Category::Backend => "Backend & Languages",
            Category::Systems => "Systems",
            Category::Databases => "Databases",
            Category::Documentation => "Documentation",
            Category::Infrastructure => "Infrastructure",
            Category::Scripting => "Scripting",
            Category::GameDev => "Game Development",
            Category::FormattingLinting => "Formatting & Linting",
            Category::AiCoding => "AI Coding",
            Category::GitCollaboration => "Git & Collaboration",
            Category::Testing => "Testing",
            Category::BuildProductivity => "Build & Productivity",
            Category::ThemesCustomization => "Themes & Customization",
        }
    }
}

/// How far an entry was actually verified.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verification {
    /// A real server or tool was started and answered requests on `date`.
    Server {
        date: &'static str,
        capabilities: &'static str,
    },
    /// Manifest parses and resolves; no real-server run was recorded yet.
    ManifestOnly,
}

impl Verification {
    pub fn is_server_verified(self) -> bool {
        matches!(self, Verification::Server { .. })
    }

    pub fn capabilities(self) -> &'static str {
        match self {
            Verification::Server { capabilities, .. } => capabilities,
            Verification::ManifestOnly => "",
        }
    }

    pub fn label(self) -> String {
        match self {
            Verification::Server { date, capabilities } => {
                format!("real server run verified {date}: {capabilities}")
            }
            Verification::ManifestOnly => {
                "manifest validated only; no real-server run recorded".to_string()
            }
        }
    }
}

/// One guided install command for a missing external tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallCommand {
    pub program: String,
    pub args: Vec<String>,
    pub display: String,
    /// Extra environment variables for the child process (for example GOBIN).
    pub env: Vec<(&'static str, String)>,
    /// True when the command installs into the Rust Studio managed tools folder.
    pub managed: bool,
}

/// How the required external tool for an entry can be installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallMethod {
    Npm(&'static str),
    Cargo(&'static str),
    Go(&'static str),
    Pip(&'static str),
    Gem(&'static str),
    Dotnet(&'static str),
    Winget(&'static str),
    /// SDK download or toolchain component; setup guidance only.
    Manual,
}

impl InstallMethod {
    /// Program whose presence is required before the guided command can run.
    pub fn toolchain_program(self) -> Option<&'static str> {
        match self {
            InstallMethod::Npm(_) => Some("npm"),
            InstallMethod::Cargo(_) => Some("cargo"),
            InstallMethod::Go(_) => Some("go"),
            InstallMethod::Pip(_) => Some("pip"),
            InstallMethod::Gem(_) => Some("gem"),
            InstallMethod::Dotnet(_) => Some("dotnet"),
            InstallMethod::Winget(_) => Some("winget"),
            InstallMethod::Manual => None,
        }
    }

    /// Short label for docs and the per-entry installation report.
    pub fn label(self) -> &'static str {
        match self {
            InstallMethod::Npm(_) => "npm (managed tools folder)",
            InstallMethod::Cargo(_) => "cargo (managed tools folder)",
            InstallMethod::Go(_) => "go install (managed tools folder)",
            InstallMethod::Pip(_) => "pip --prefix (managed tools folder)",
            InstallMethod::Gem(_) => "gem (managed tools folder)",
            InstallMethod::Dotnet(_) => "dotnet tool (managed tools folder)",
            InstallMethod::Winget(_) => "winget (system-wide, needs approval)",
            InstallMethod::Manual => "manual setup required",
        }
    }

    /// Guided command that installs the tool, or `None` for manual setups.
    ///
    /// Kept for callers that only need to know whether guided setup exists or
    /// want the plain command text. Installation itself uses
    /// [`InstallMethod::command_in`] so tools go into the IDE-managed folder.
    pub fn command(self) -> Option<InstallCommand> {
        let (program, args): (&str, Vec<String>) = match self {
            InstallMethod::Npm(spec) => {
                let mut args = vec!["install".to_string(), "-g".to_string()];
                args.extend(spec.split_whitespace().map(str::to_string));
                ("npm", args)
            }
            InstallMethod::Cargo(spec) => {
                let mut args = vec!["install".to_string()];
                args.extend(spec.split_whitespace().map(str::to_string));
                ("cargo", args)
            }
            InstallMethod::Go(spec) => ("go", vec!["install".to_string(), spec.to_string()]),
            InstallMethod::Pip(spec) => ("pip", vec!["install".to_string(), spec.to_string()]),
            InstallMethod::Gem(spec) => ("gem", vec!["install".to_string(), spec.to_string()]),
            InstallMethod::Dotnet(spec) => (
                "dotnet",
                vec![
                    "tool".to_string(),
                    "install".to_string(),
                    "--global".to_string(),
                    spec.to_string(),
                ],
            ),
            InstallMethod::Winget(id) => (
                "winget",
                vec![
                    "install".to_string(),
                    "--id".to_string(),
                    id.to_string(),
                    "-e".to_string(),
                    "--accept-source-agreements".to_string(),
                    "--accept-package-agreements".to_string(),
                ],
            ),
            InstallMethod::Manual => return None,
        };
        let display = format!("{program} {}", args.join(" "));
        Some(InstallCommand {
            program: program.to_string(),
            args,
            display,
            env: Vec::new(),
            managed: false,
        })
    }

    /// Guided command that installs into `root` (the Rust Studio managed
    /// tools folder) where the package manager supports a local prefix.
    ///
    /// `winget` always installs system-wide; its command keeps that behavior
    /// and is marked unmanaged, so the UI only runs it after the user clicks
    /// Install and shows that it changes the system.
    pub fn command_in(self, root: &std::path::Path) -> Option<InstallCommand> {
        match self {
            InstallMethod::Npm(spec) => {
                let prefix = root.join("npm");
                let mut args = vec![
                    "install".to_string(),
                    "--global".to_string(),
                    "--prefix".to_string(),
                    prefix.display().to_string(),
                ];
                args.extend(spec.split_whitespace().map(str::to_string));
                let display = format!("npm {}", args.join(" "));
                Some(InstallCommand {
                    program: "npm".to_string(),
                    args,
                    display,
                    env: vec![("npm_config_prefix", prefix.display().to_string())],
                    managed: true,
                })
            }
            InstallMethod::Pip(spec) => {
                let prefix = root.join("python");
                let args = vec![
                    "install".to_string(),
                    "--prefix".to_string(),
                    prefix.display().to_string(),
                    spec.to_string(),
                ];
                Some(InstallCommand {
                    program: "pip".to_string(),
                    args,
                    display: format!("pip install --prefix {}", prefix.display()),
                    env: Vec::new(),
                    managed: true,
                })
            }
            InstallMethod::Cargo(spec) => {
                let cargo_root = root.join("cargo");
                let mut args = vec![
                    "install".to_string(),
                    "--root".to_string(),
                    cargo_root.display().to_string(),
                ];
                args.extend(spec.split_whitespace().map(str::to_string));
                let display = format!("cargo {}", args.join(" "));
                Some(InstallCommand {
                    program: "cargo".to_string(),
                    args,
                    display,
                    env: Vec::new(),
                    managed: true,
                })
            }
            InstallMethod::Go(spec) => {
                let go_bin = root.join("go").join("bin");
                let args = vec!["install".to_string(), spec.to_string()];
                let display = format!("go {}", args.join(" "));
                Some(InstallCommand {
                    program: "go".to_string(),
                    args,
                    display,
                    env: vec![("GOBIN", go_bin.display().to_string())],
                    managed: true,
                })
            }
            InstallMethod::Gem(spec) => {
                let gem_root = root.join("gem");
                let gem_bin = gem_root.join("bin");
                let args = vec![
                    "install".to_string(),
                    "--install-dir".to_string(),
                    gem_root.display().to_string(),
                    "--bindir".to_string(),
                    gem_bin.display().to_string(),
                    spec.to_string(),
                ];
                let display = format!("gem {}", args.join(" "));
                Some(InstallCommand {
                    program: "gem".to_string(),
                    args,
                    display,
                    env: Vec::new(),
                    managed: true,
                })
            }
            InstallMethod::Dotnet(spec) => {
                let dotnet_root = root.join("dotnet");
                let args = vec![
                    "tool".to_string(),
                    "install".to_string(),
                    "--tool-path".to_string(),
                    dotnet_root.display().to_string(),
                    spec.to_string(),
                ];
                let display = format!("dotnet {}", args.join(" "));
                Some(InstallCommand {
                    program: "dotnet".to_string(),
                    args,
                    display,
                    env: Vec::new(),
                    managed: true,
                })
            }
            InstallMethod::Winget(_) => self.command().map(|mut command| {
                command.display = format!("{} (system-wide)", command.display);
                command
            }),
            InstallMethod::Manual => None,
        }
    }
}

/// Root folder for IDE-managed language servers and tools.
///
/// On Windows this is `%APPDATA%\RustStudio\tools`. Other platforms use
/// `$HOME/.rust-studio/tools`.
pub fn managed_tools_root() -> Option<std::path::PathBuf> {
    #[cfg(windows)]
    {
        let appdata = std::env::var_os("APPDATA")?;
        Some(
            std::path::PathBuf::from(appdata)
                .join("RustStudio")
                .join("tools"),
        )
    }
    #[cfg(not(windows))]
    {
        let home = std::env::var_os("HOME")?;
        Some(
            std::path::PathBuf::from(home)
                .join(".rust-studio")
                .join("tools"),
        )
    }
}

/// Shared metadata for a catalog entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EntryMetadata {
    pub category: Category,
    /// Comma-separated VS Code extension ids that this plugin replaces.
    pub vscode_extension: &'static str,
    pub verification: Verification,
    pub install: InstallMethod,
}

/// Where one catalog entry is in the setup sequence.
///
/// A written manifest is never reported as an installed server: the states
/// separate the manifest, the executable, the toolchain and a verified server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupState {
    NotInstalled,
    Disabled,
    ToolchainMissing(&'static str),
    InstalledServerMissing,
    ServerPresent,
    Ready,
}

impl SetupState {
    pub fn label(self) -> String {
        match self {
            SetupState::NotInstalled => "not installed".to_string(),
            SetupState::Disabled => "manifest installed (disabled)".to_string(),
            SetupState::ToolchainMissing(program) => format!(
                "manifest installed; server executable missing; toolchain '{program}' missing"
            ),
            SetupState::InstalledServerMissing => {
                "manifest installed; server executable missing".to_string()
            }
            SetupState::ServerPresent => {
                "manifest installed; server executable present; not yet verified".to_string()
            }
            SetupState::Ready => "ready for use (server initialized)".to_string(),
        }
    }

    pub fn is_ready(self) -> bool {
        matches!(self, SetupState::Ready)
    }

    pub fn manifest_installed(self) -> bool {
        !matches!(self, SetupState::NotInstalled)
    }

    pub fn toolchain_missing(self) -> Option<&'static str> {
        match self {
            SetupState::ToolchainMissing(program) => Some(program),
            _ => None,
        }
    }
}

/// Verified native executable shipped with a catalog entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NativeBinary {
    /// File name placed in the managed tools `bin` folder.
    pub file_name: &'static str,
    /// Executable bytes, embedded so marketplace installation works offline.
    pub executable: &'static [u8],
    /// Lowercase SHA-256 of `executable`, checked before writing.
    pub sha256: &'static str,
}

/// Generated native manifest for a catalog id served by the shared
/// `rstudio-lang-lsp` binary (74 manifests: 73 existing catalog ids plus the
/// approved `asciidoc-lsp` entry). The manifest text is the canonical output
/// of `rstudio-lang-lsp --emit-manifests` and is included from the crate.
pub fn native_manifest(id: &str) -> Option<&'static str> {
    Some(match id {
        "ada-lsp" => include_str!("../native-toolchains/additional-languages/manifests/ada-lsp.toml"),
        "asciidoc-lsp" => include_str!("../native-toolchains/additional-languages/manifests/asciidoc-lsp.toml"),
        "asm-lsp" => include_str!("../native-toolchains/additional-languages/manifests/asm-lsp.toml"),
        "astro" => include_str!("../native-toolchains/additional-languages/manifests/astro.toml"),
        "bicep-lsp" => include_str!("../native-toolchains/additional-languages/manifests/bicep-lsp.toml"),
        "cairo-lsp" => include_str!("../native-toolchains/additional-languages/manifests/cairo-lsp.toml"),
        "clangd" => include_str!("../native-toolchains/additional-languages/manifests/clangd.toml"),
        "clojure-lsp" => include_str!("../native-toolchains/additional-languages/manifests/clojure-lsp.toml"),
        "cmake-lsp" => include_str!("../native-toolchains/additional-languages/manifests/cmake-lsp.toml"),
        "csharp-lsp" => include_str!("../native-toolchains/additional-languages/manifests/csharp-lsp.toml"),
        "css-lsp" => include_str!("../native-toolchains/additional-languages/manifests/css-lsp.toml"),
        "cue-lsp" => include_str!("../native-toolchains/additional-languages/manifests/cue-lsp.toml"),
        "d-lsp" => include_str!("../native-toolchains/additional-languages/manifests/d-lsp.toml"),
        "dhall-lsp" => include_str!("../native-toolchains/additional-languages/manifests/dhall-lsp.toml"),
        "dockerfile-lsp" => include_str!("../native-toolchains/additional-languages/manifests/dockerfile-lsp.toml"),
        "elixir-ls" => include_str!("../native-toolchains/additional-languages/manifests/elixir-ls.toml"),
        "elm-lsp" => include_str!("../native-toolchains/additional-languages/manifests/elm-lsp.toml"),
        "erlang-ls" => include_str!("../native-toolchains/additional-languages/manifests/erlang-ls.toml"),
        "esbonio" => include_str!("../native-toolchains/additional-languages/manifests/esbonio.toml"),
        "fennel-lsp" => include_str!("../native-toolchains/additional-languages/manifests/fennel-lsp.toml"),
        "fortls" => include_str!("../native-toolchains/additional-languages/manifests/fortls.toml"),
        "fsharp-lsp" => include_str!("../native-toolchains/additional-languages/manifests/fsharp-lsp.toml"),
        "gleam-lsp" => include_str!("../native-toolchains/additional-languages/manifests/gleam-lsp.toml"),
        "gopls" => include_str!("../native-toolchains/additional-languages/manifests/gopls.toml"),
        "graphql-lsp" => include_str!("../native-toolchains/additional-languages/manifests/graphql-lsp.toml"),
        "groovy-lsp" => include_str!("../native-toolchains/additional-languages/manifests/groovy-lsp.toml"),
        "haskell-hls" => include_str!("../native-toolchains/additional-languages/manifests/haskell-hls.toml"),
        "haxe-lsp" => include_str!("../native-toolchains/additional-languages/manifests/haxe-lsp.toml"),
        "html-lsp" => include_str!("../native-toolchains/additional-languages/manifests/html-lsp.toml"),
        "java-lsp" => include_str!("../native-toolchains/additional-languages/manifests/java-lsp.toml"),
        "json-lsp" => include_str!("../native-toolchains/additional-languages/manifests/json-lsp.toml"),
        "jsonnet-lsp" => include_str!("../native-toolchains/additional-languages/manifests/jsonnet-lsp.toml"),
        "kotlin-lsp" => include_str!("../native-toolchains/additional-languages/manifests/kotlin-lsp.toml"),
        "lua-lsp" => include_str!("../native-toolchains/additional-languages/manifests/lua-lsp.toml"),
        "luau-lsp" => include_str!("../native-toolchains/additional-languages/manifests/luau-lsp.toml"),
        "markdown-lsp" => include_str!("../native-toolchains/additional-languages/manifests/markdown-lsp.toml"),
        "nim-lsp" => include_str!("../native-toolchains/additional-languages/manifests/nim-lsp.toml"),
        "nix-nil" => include_str!("../native-toolchains/additional-languages/manifests/nix-nil.toml"),
        "ocaml-lsp" => include_str!("../native-toolchains/additional-languages/manifests/ocaml-lsp.toml"),
        "odin-lsp" => include_str!("../native-toolchains/additional-languages/manifests/odin-lsp.toml"),
        "pascal-lsp" => include_str!("../native-toolchains/additional-languages/manifests/pascal-lsp.toml"),
        "perl-lsp" => include_str!("../native-toolchains/additional-languages/manifests/perl-lsp.toml"),
        "php-lsp" => include_str!("../native-toolchains/additional-languages/manifests/php-lsp.toml"),
        "powershell-lsp" => include_str!("../native-toolchains/additional-languages/manifests/powershell-lsp.toml"),
        "prisma-lsp" => include_str!("../native-toolchains/additional-languages/manifests/prisma-lsp.toml"),
        "protobuf-lsp" => include_str!("../native-toolchains/additional-languages/manifests/protobuf-lsp.toml"),
        "puppet-lsp" => include_str!("../native-toolchains/additional-languages/manifests/puppet-lsp.toml"),
        "purescript-lsp" => include_str!("../native-toolchains/additional-languages/manifests/purescript-lsp.toml"),
        "python-lsp" => include_str!("../native-toolchains/additional-languages/manifests/python-lsp.toml"),
        "r-lsp" => include_str!("../native-toolchains/additional-languages/manifests/r-lsp.toml"),
        "racket-lsp" => include_str!("../native-toolchains/additional-languages/manifests/racket-lsp.toml"),
        "robotframework-lsp" => include_str!("../native-toolchains/additional-languages/manifests/robotframework-lsp.toml"),
        "ruby-lsp" => include_str!("../native-toolchains/additional-languages/manifests/ruby-lsp.toml"),
        "rust-analyzer" => include_str!("../native-toolchains/additional-languages/manifests/rust-analyzer.toml"),
        "scala-metals" => include_str!("../native-toolchains/additional-languages/manifests/scala-metals.toml"),
        "shellscript-lsp" => include_str!("../native-toolchains/additional-languages/manifests/shellscript-lsp.toml"),
        "solidity-lsp" => include_str!("../native-toolchains/additional-languages/manifests/solidity-lsp.toml"),
        "sql-lsp" => include_str!("../native-toolchains/additional-languages/manifests/sql-lsp.toml"),
        "starlark-lsp" => include_str!("../native-toolchains/additional-languages/manifests/starlark-lsp.toml"),
        "svelte" => include_str!("../native-toolchains/additional-languages/manifests/svelte.toml"),
        "swift-lsp" => include_str!("../native-toolchains/additional-languages/manifests/swift-lsp.toml"),
        "terraform-lsp" => include_str!("../native-toolchains/additional-languages/manifests/terraform-lsp.toml"),
        "texlab" => include_str!("../native-toolchains/additional-languages/manifests/texlab.toml"),
        "tinymist" => include_str!("../native-toolchains/additional-languages/manifests/tinymist.toml"),
        "toml-lsp" => include_str!("../native-toolchains/additional-languages/manifests/toml-lsp.toml"),
        "typescript-lsp" => include_str!("../native-toolchains/additional-languages/manifests/typescript-lsp.toml"),
        "verilog-lsp" => include_str!("../native-toolchains/additional-languages/manifests/verilog-lsp.toml"),
        "vhdl-lsp" => include_str!("../native-toolchains/additional-languages/manifests/vhdl-lsp.toml"),
        "vim-lsp" => include_str!("../native-toolchains/additional-languages/manifests/vim-lsp.toml"),
        "vue" => include_str!("../native-toolchains/additional-languages/manifests/vue.toml"),
        "wgsl-lsp" => include_str!("../native-toolchains/additional-languages/manifests/wgsl-lsp.toml"),
        "xml-lsp" => include_str!("../native-toolchains/additional-languages/manifests/xml-lsp.toml"),
        "yaml-lsp" => include_str!("../native-toolchains/additional-languages/manifests/yaml-lsp.toml"),
        "zig-zls" => include_str!("../native-toolchains/additional-languages/manifests/zig-zls.toml"),
        "tailwindcss-lsp" => include_str!("../native-toolchains/additional-languages/manifests/tailwindcss-lsp.toml"),
        "emmet-lsp" => include_str!("../native-toolchains/additional-languages/manifests/emmet-lsp.toml"),
        _ => return crate::plugincatalog_500::native_lsp_manifest_500(id),
    })
}

/// One shared native executable serves all 100 additional language profiles.
const NATIVE_LANG_SHA256: &str =
    "ba74c8d88ba6ecafc3d8c03b77336a05f7391c91506823455757c2e98cd6b7a6";

/// Generated native manifest for a Batch C/D/E/F/G tool-window catalog id served by
/// the shared `rstudio-devtools` binary (98 entries).
pub fn native_tool_manifest(id: &str) -> Option<&'static str> {
    Some(match id {
        "alex" => include_str!("../native-toolchains/dev-tools/manifests/alex.toml"),
        "ansible-lint" => include_str!("../native-toolchains/dev-tools/manifests/ansible-lint.toml"),
        "autoflake" => include_str!("../native-toolchains/dev-tools/manifests/autoflake.toml"),
        "bandit" => include_str!("../native-toolchains/dev-tools/manifests/bandit.toml"),
        "biome" => include_str!("../native-toolchains/dev-tools/manifests/biome.toml"),
        "black" => include_str!("../native-toolchains/dev-tools/manifests/black.toml"),
        "buf" => include_str!("../native-toolchains/dev-tools/manifests/buf.toml"),
        "checkmake" => include_str!("../native-toolchains/dev-tools/manifests/checkmake.toml"),
        "checkstyle" => include_str!("../native-toolchains/dev-tools/manifests/checkstyle.toml"),
        "chktex" => include_str!("../native-toolchains/dev-tools/manifests/chktex.toml"),
        "clang-format" => include_str!("../native-toolchains/dev-tools/manifests/clang-format.toml"),
        "clang-tidy" => include_str!("../native-toolchains/dev-tools/manifests/clang-tidy.toml"),
        "clj-kondo" => include_str!("../native-toolchains/dev-tools/manifests/clj-kondo.toml"),
        "codespell" => include_str!("../native-toolchains/dev-tools/manifests/codespell.toml"),
        "cppcheck" => include_str!("../native-toolchains/dev-tools/manifests/cppcheck.toml"),
        "cpplint" => include_str!("../native-toolchains/dev-tools/manifests/cpplint.toml"),
        "cspell" => include_str!("../native-toolchains/dev-tools/manifests/cspell.toml"),
        "deno-fmt" => include_str!("../native-toolchains/dev-tools/manifests/deno-fmt.toml"),
        "deno-lint" => include_str!("../native-toolchains/dev-tools/manifests/deno-lint.toml"),
        "depcheck" => include_str!("../native-toolchains/dev-tools/manifests/depcheck.toml"),
        "detekt" => include_str!("../native-toolchains/dev-tools/manifests/detekt.toml"),
        "djlint" => include_str!("../native-toolchains/dev-tools/manifests/djlint.toml"),
        "doc8" => include_str!("../native-toolchains/dev-tools/manifests/doc8.toml"),
        "dprint" => include_str!("../native-toolchains/dev-tools/manifests/dprint.toml"),
        "editorconfig-checker" => include_str!("../native-toolchains/dev-tools/manifests/editorconfig-checker.toml"),
        "eslint" => include_str!("../native-toolchains/dev-tools/manifests/eslint.toml"),
        "flake8" => include_str!("../native-toolchains/dev-tools/manifests/flake8.toml"),
        "gitleaks" => include_str!("../native-toolchains/dev-tools/manifests/gitleaks.toml"),
        "go-vet" => include_str!("../native-toolchains/dev-tools/manifests/go-vet.toml"),
        "gofmt" => include_str!("../native-toolchains/dev-tools/manifests/gofmt.toml"),
        "golangci-lint" => include_str!("../native-toolchains/dev-tools/manifests/golangci-lint.toml"),
        "google-java-format" => include_str!("../native-toolchains/dev-tools/manifests/google-java-format.toml"),
        "hadolint" => include_str!("../native-toolchains/dev-tools/manifests/hadolint.toml"),
        "helm-lint" => include_str!("../native-toolchains/dev-tools/manifests/helm-lint.toml"),
        "hlint" => include_str!("../native-toolchains/dev-tools/manifests/hlint.toml"),
        "html-validate" => include_str!("../native-toolchains/dev-tools/manifests/html-validate.toml"),
        "htmlhint" => include_str!("../native-toolchains/dev-tools/manifests/htmlhint.toml"),
        "interrogate" => include_str!("../native-toolchains/dev-tools/manifests/interrogate.toml"),
        "isort" => include_str!("../native-toolchains/dev-tools/manifests/isort.toml"),
        "jscpd" => include_str!("../native-toolchains/dev-tools/manifests/jscpd.toml"),
        "ktfmt" => include_str!("../native-toolchains/dev-tools/manifests/ktfmt.toml"),
        "ktlint" => include_str!("../native-toolchains/dev-tools/manifests/ktlint.toml"),
        "kube-linter" => include_str!("../native-toolchains/dev-tools/manifests/kube-linter.toml"),
        "kubeconform" => include_str!("../native-toolchains/dev-tools/manifests/kubeconform.toml"),
        "luacheck" => include_str!("../native-toolchains/dev-tools/manifests/luacheck.toml"),
        "madge" => include_str!("../native-toolchains/dev-tools/manifests/madge.toml"),
        "markdown-link-check" => include_str!("../native-toolchains/dev-tools/manifests/markdown-link-check.toml"),
        "markdownlint-cli2" => include_str!("../native-toolchains/dev-tools/manifests/markdownlint-cli2.toml"),
        "mdformat" => include_str!("../native-toolchains/dev-tools/manifests/mdformat.toml"),
        "mypy" => include_str!("../native-toolchains/dev-tools/manifests/mypy.toml"),
        "ormolu" => include_str!("../native-toolchains/dev-tools/manifests/ormolu.toml"),
        "oxlint" => include_str!("../native-toolchains/dev-tools/manifests/oxlint.toml"),
        "perlcritic" => include_str!("../native-toolchains/dev-tools/manifests/perlcritic.toml"),
        "php-cs-fixer" => include_str!("../native-toolchains/dev-tools/manifests/php-cs-fixer.toml"),
        "phpcs" => include_str!("../native-toolchains/dev-tools/manifests/phpcs.toml"),
        "phpstan" => include_str!("../native-toolchains/dev-tools/manifests/phpstan.toml"),
        "pmd" => include_str!("../native-toolchains/dev-tools/manifests/pmd.toml"),
        "prettier" => include_str!("../native-toolchains/dev-tools/manifests/prettier.toml"),
        "protolint" => include_str!("../native-toolchains/dev-tools/manifests/protolint.toml"),
        "pycodestyle" => include_str!("../native-toolchains/dev-tools/manifests/pycodestyle.toml"),
        "pydocstyle" => include_str!("../native-toolchains/dev-tools/manifests/pydocstyle.toml"),
        "pyflakes" => include_str!("../native-toolchains/dev-tools/manifests/pyflakes.toml"),
        "pylint" => include_str!("../native-toolchains/dev-tools/manifests/pylint.toml"),
        "pyright" => include_str!("../native-toolchains/dev-tools/manifests/pyright.toml"),
        "radon" => include_str!("../native-toolchains/dev-tools/manifests/radon.toml"),
        "rstcheck" => include_str!("../native-toolchains/dev-tools/manifests/rstcheck.toml"),
        "rubocop" => include_str!("../native-toolchains/dev-tools/manifests/rubocop.toml"),
        "ruff" => include_str!("../native-toolchains/dev-tools/manifests/ruff.toml"),
        "ruff-format" => include_str!("../native-toolchains/dev-tools/manifests/ruff-format.toml"),
        "scalafmt" => include_str!("../native-toolchains/dev-tools/manifests/scalafmt.toml"),
        "shellcheck" => include_str!("../native-toolchains/dev-tools/manifests/shellcheck.toml"),
        "shfmt" => include_str!("../native-toolchains/dev-tools/manifests/shfmt.toml"),
        "solhint" => include_str!("../native-toolchains/dev-tools/manifests/solhint.toml"),
        "spectral" => include_str!("../native-toolchains/dev-tools/manifests/spectral.toml"),
        "spotbugs" => include_str!("../native-toolchains/dev-tools/manifests/spotbugs.toml"),
        "sqlfluff" => include_str!("../native-toolchains/dev-tools/manifests/sqlfluff.toml"),
        "standard" => include_str!("../native-toolchains/dev-tools/manifests/standard.toml"),
        "staticcheck" => include_str!("../native-toolchains/dev-tools/manifests/staticcheck.toml"),
        "statix" => include_str!("../native-toolchains/dev-tools/manifests/statix.toml"),
        "stylelint" => include_str!("../native-toolchains/dev-tools/manifests/stylelint.toml"),
        "stylua" => include_str!("../native-toolchains/dev-tools/manifests/stylua.toml"),
        "svelte-check" => include_str!("../native-toolchains/dev-tools/manifests/svelte-check.toml"),
        "terraform-fmt" => include_str!("../native-toolchains/dev-tools/manifests/terraform-fmt.toml"),
        "textlint" => include_str!("../native-toolchains/dev-tools/manifests/textlint.toml"),
        "tflint" => include_str!("../native-toolchains/dev-tools/manifests/tflint.toml"),
        "trufflehog" => include_str!("../native-toolchains/dev-tools/manifests/trufflehog.toml"),
        "tsc" => include_str!("../native-toolchains/dev-tools/manifests/tsc.toml"),
        "typos" => include_str!("../native-toolchains/dev-tools/manifests/typos.toml"),
        "vale" => include_str!("../native-toolchains/dev-tools/manifests/vale.toml"),
        "vue-tsc" => include_str!("../native-toolchains/dev-tools/manifests/vue-tsc.toml"),
        "vulture" => include_str!("../native-toolchains/dev-tools/manifests/vulture.toml"),
        "xenon" => include_str!("../native-toolchains/dev-tools/manifests/xenon.toml"),
        "xmllint" => include_str!("../native-toolchains/dev-tools/manifests/xmllint.toml"),
        "xo" => include_str!("../native-toolchains/dev-tools/manifests/xo.toml"),
        "yamale" => include_str!("../native-toolchains/dev-tools/manifests/yamale.toml"),
        "yamlfmt" => include_str!("../native-toolchains/dev-tools/manifests/yamlfmt.toml"),
        "yamllint" => include_str!("../native-toolchains/dev-tools/manifests/yamllint.toml"),
        "zig-fmt" => include_str!("../native-toolchains/dev-tools/manifests/zig-fmt.toml"),
        // Batch H (15 curated native developer tools)
        "ripgrep-search" => include_str!("../native-toolchains/dev-tools/manifests/ripgrep-search.toml"),
        "fd-find" => include_str!("../native-toolchains/dev-tools/manifests/fd-find.toml"),
        "tokei-stats" => include_str!("../native-toolchains/dev-tools/manifests/tokei-stats.toml"),
        "yq-yaml" => include_str!("../native-toolchains/dev-tools/manifests/yq-yaml.toml"),
        "git-cliff" => include_str!("../native-toolchains/dev-tools/manifests/git-cliff.toml"),
        "commitizen-cli" => include_str!("../native-toolchains/dev-tools/manifests/commitizen-cli.toml"),
        "pre-commit-cli" => include_str!("../native-toolchains/dev-tools/manifests/pre-commit-cli.toml"),
        "knip-checker" => include_str!("../native-toolchains/dev-tools/manifests/knip-checker.toml"),
        "oxfmt-cli" => include_str!("../native-toolchains/dev-tools/manifests/oxfmt-cli.toml"),
        "postcss-cli" => include_str!("../native-toolchains/dev-tools/manifests/postcss-cli.toml"),
        "lightningcss-cli" => include_str!("../native-toolchains/dev-tools/manifests/lightningcss-cli.toml"),
        "just-runner" => include_str!("../native-toolchains/dev-tools/manifests/just-runner.toml"),
        "task-runner" => include_str!("../native-toolchains/dev-tools/manifests/task-runner.toml"),
        "lefthook-cli" => include_str!("../native-toolchains/dev-tools/manifests/lefthook-cli.toml"),
        "direnv-cli" => include_str!("../native-toolchains/dev-tools/manifests/direnv-cli.toml"),
        // Batch I (15 curated native developer tools)
        "delta-diff" => include_str!("../native-toolchains/dev-tools/manifests/delta-diff.toml"),
        "hyperfine-bench" => include_str!("../native-toolchains/dev-tools/manifests/hyperfine-bench.toml"),
        "mise-env" => include_str!("../native-toolchains/dev-tools/manifests/mise-env.toml"),
        "watchexec-cli" => include_str!("../native-toolchains/dev-tools/manifests/watchexec-cli.toml"),
        "swagger-cli" => include_str!("../native-toolchains/dev-tools/manifests/swagger-cli.toml"),
        "marp-cli" => include_str!("../native-toolchains/dev-tools/manifests/marp-cli.toml"),
        "hurl-cli" => include_str!("../native-toolchains/dev-tools/manifests/hurl-cli.toml"),
        "venom-tests" => include_str!("../native-toolchains/dev-tools/manifests/venom-tests.toml"),
        "docusaurus-cli" => include_str!("../native-toolchains/dev-tools/manifests/docusaurus-cli.toml"),
        "poetry-cli" => include_str!("../native-toolchains/dev-tools/manifests/poetry-cli.toml"),
        "sqlc-gen" => include_str!("../native-toolchains/dev-tools/manifests/sqlc-gen.toml"),
        "flyway-cli" => include_str!("../native-toolchains/dev-tools/manifests/flyway-cli.toml"),
        "liquibase-cli" => include_str!("../native-toolchains/dev-tools/manifests/liquibase-cli.toml"),
        "typst-cli" => include_str!("../native-toolchains/dev-tools/manifests/typst-cli.toml"),
        "pandoc-cli" => include_str!("../native-toolchains/dev-tools/manifests/pandoc-cli.toml"),
        // Batch U (16 native conversions of previously external-only catalog entries)
        "mermaid-cli" => include_str!("../native-toolchains/dev-tools/manifests/mermaid-cli.toml"),
        "plantuml" => include_str!("../native-toolchains/dev-tools/manifests/plantuml.toml"),
        "graphviz" => include_str!("../native-toolchains/dev-tools/manifests/graphviz.toml"),
        "d2" => include_str!("../native-toolchains/dev-tools/manifests/d2.toml"),
        "asciidoctor" => include_str!("../native-toolchains/dev-tools/manifests/asciidoctor.toml"),
        "mdbook" => include_str!("../native-toolchains/dev-tools/manifests/mdbook.toml"),
        "mkdocs" => include_str!("../native-toolchains/dev-tools/manifests/mkdocs.toml"),
        "hugo" => include_str!("../native-toolchains/dev-tools/manifests/hugo.toml"),
        "sphinx-build" => include_str!("../native-toolchains/dev-tools/manifests/sphinx-build.toml"),
        "bruno-cli" => include_str!("../native-toolchains/dev-tools/manifests/bruno-cli.toml"),
        "httpie-cli" => include_str!("../native-toolchains/dev-tools/manifests/httpie-cli.toml"),
        "sass-compiler" => include_str!("../native-toolchains/dev-tools/manifests/sass-compiler.toml"),
        "esbuild-cli" => include_str!("../native-toolchains/dev-tools/manifests/esbuild-cli.toml"),
        "cargo-tarpaulin" => include_str!("../native-toolchains/dev-tools/manifests/cargo-tarpaulin.toml"),
        "cargo-llvm-cov" => include_str!("../native-toolchains/dev-tools/manifests/cargo-llvm-cov.toml"),
        "coverage-py" => include_str!("../native-toolchains/dev-tools/manifests/coverage-py.toml"),
        _ => return crate::plugincatalog_500::native_tool_manifest_500(id),
    })
}

/// One shared native executable serves the Batch C-U tool-window entries (308 tools).
const NATIVE_DEVTOOLS_SHA256: &str =
    "c734fc0a9dc2ec2c77a3471dc57343fab8f7d4187a180a9d4faaeb71a8d9ff13";

fn shared_devtools_binary() -> NativeBinary {
    NativeBinary {
        file_name: "rstudio-devtools.exe",
        executable: include_bytes!(
            "../native-toolchains/dev-tools/dist/rstudio-devtools.exe"
        ),
        sha256: NATIVE_DEVTOOLS_SHA256,
    }
}

fn shared_native_binary() -> NativeBinary {
    NativeBinary {
        file_name: "rstudio-lang-lsp.exe",
        executable: include_bytes!(
            "../native-toolchains/additional-languages/dist/rstudio-lang-lsp.exe"
        ),
        sha256: NATIVE_LANG_SHA256,
    }
}

/// Native manifest for `dart-flutter` serving `dart-rust-lsp`, `dart-rust-dap`,
/// and `dart-rust` while keeping official Flutter SDK commands intact.
pub fn native_dart_manifest(id: &str) -> Option<&'static str> {
    if id == "dart-flutter" {
        Some(include_str!("../native-toolchains/dart-flutter/plugin.toml"))
    } else {
        None
    }
}

const NATIVE_DART_LSP_SHA256: &str =
    "23e8f00d3e2b4b1d824517c6d2fcdb7791d2b9cd360e4f937b737ffc878f01d2";
const NATIVE_DART_DAP_SHA256: &str =
    "a9a0dbd317a6ed6b4827d9ba69c8e405c0d7cee15c02ea01f9a1306fff20a0e9";
const NATIVE_DART_VM_SHA256: &str =
    "32d3a554713974165fe50a4e46da602ae379dc98bfa02b595ec0495f42178aac";

/// Additional companion native binaries installed alongside a catalog entry's
/// primary binary into the shared managed tools folder (no per-plugin copies).
pub fn extra_native_binaries(id: &str) -> &'static [NativeBinary] {
    if id == "dart-flutter" {
        &[
            NativeBinary {
                file_name: "dart-rust-dap.exe",
                executable: include_bytes!(
                    "../native-toolchains/dart-flutter/dist/dart-rust-dap.exe"
                ),
                sha256: NATIVE_DART_DAP_SHA256,
            },
            NativeBinary {
                file_name: "dart-rust.exe",
                executable: include_bytes!(
                    "../native-toolchains/dart-flutter/dist/dart-rust.exe"
                ),
                sha256: NATIVE_DART_VM_SHA256,
            },
        ]
    } else {
        &[]
    }
}

/// Native binary distribution for `id`, if the catalog ships one.
///
/// All 100 additional language ids share one `rstudio-lang-lsp.exe` image, all
/// 292 Batch C-S tool-window ids share one `rstudio-devtools.exe` image, and
/// `dart-flutter` ships `dart-rust-lsp.exe` (plus `dart-rust-dap.exe` and
/// `dart-rust.exe` via [`extra_native_binaries`]).
pub fn native_binary(id: &str) -> Option<NativeBinary> {
    match id {
        "rstudio-files" => Some(NativeBinary {
            file_name: "rstudio-files.exe",
            executable: include_bytes!(
                "../native-toolchains/file-plugins/dist/rstudio-files.exe"
            ),
            sha256: "ebba56e0c88a6dc19e612e4be13c72099501502eb310b9976467c2df4a802cf2",
        }),
        "dart-flutter" => Some(NativeBinary {
            file_name: "dart-rust-lsp.exe",
            executable: include_bytes!(
                "../native-toolchains/dart-flutter/dist/dart-rust-lsp.exe"
            ),
            sha256: NATIVE_DART_LSP_SHA256,
        }),
        _ if native_manifest(id).is_some() => Some(shared_native_binary()),
        _ if native_tool_manifest(id).is_some() => Some(shared_devtools_binary()),
        _ => None,
    }
}

/// Verification recorded for the shared native language server after the host
/// integration tests ran against the bundled executable.
const NATIVE_LANG_VERIFICATION: Verification = Verification::Server {
    date: "2026-12-30",
    capabilities: "native shared server 0.1.0 (lexical/structural): init, diagnostics, hover, completion, definition, references, symbols, formatting, incremental sync, shutdown",
};

/// Verification recorded for the shared native developer tools bundle (Batch C).
const NATIVE_DEVTOOLS_VERIFICATION: Verification = Verification::Server {
    date: "2026-12-30",
    capabilities: "native shared devtools 0.1.0 (offline Rust): real parsing, diagnostics, formatting/check, JSON/text reports, --self-test",
};

/// Metadata for the shared native bundles: `rstudio-files` and the new
/// approved `asciidoc-lsp` entry. The other 73 native language ids already
/// have category metadata from the existing catalog tables.
fn metadata_native(id: &str) -> Option<EntryMetadata> {
    if id == "rstudio-files" {
        return Some(EntryMetadata {
            category: Category::FormattingLinting,
            vscode_extension: "",
            verification: Verification::Server {
                date: "2026-12-29",
                capabilities: "native binary distribution 0.1.0; init, diagnostics, hover, completion, definition, references, symbols, formatting, shutdown",
            },
            install: InstallMethod::Manual,
        });
    }
    if id == "asciidoc-lsp" {
        return Some(EntryMetadata {
            category: Category::Documentation,
            vscode_extension: "asciidoctor.asciidoctor-vscode",
            verification: NATIVE_LANG_VERIFICATION,
            install: InstallMethod::Manual,
        });
    }
    None
}

/// Verification recorded for the native Dart & Flutter bundle (2027-01-01).
const NATIVE_DART_VERIFICATION: Verification = Verification::Server {
    date: "2027-01-01",
    capabilities: "native dart-rust-lsp 0.1.0 + dart-rust-dap + dart-rust VM (18/18 exact match vs Dart 3.14.0): init, diagnostics, hover, completion, definition, references, symbols, formatting, breakpoints, stepping, dart:math/dart:convert/Future.wait; Flutter SDK kept for production builds",
};

/// Metadata for `id`, or `None` for an unknown id.
pub fn metadata(id: &str) -> Option<EntryMetadata> {
    metadata_core(id)
        .or_else(|| metadata_new_lsp(id))
        .or_else(|| metadata_new_cli(id))
        .or_else(|| metadata_expansion(id))
        .or_else(|| metadata_native(id))
        .or_else(|| crate::plugincatalog_curated::curated_metadata(id))
        .or_else(|| crate::plugincatalog_500::metadata_500(id))
        .map(|mut meta| {
            if native_manifest(id).is_some() && id != "rstudio-files" {
                // The host now ships and routes the verified native server for
                // these ids, so report the native verification evidence.
                meta.verification = NATIVE_LANG_VERIFICATION;
            } else if native_tool_manifest(id).is_some() {
                meta.verification = NATIVE_DEVTOOLS_VERIFICATION;
            } else if native_dart_manifest(id).is_some() {
                meta.verification = NATIVE_DART_VERIFICATION;
            } else if !meta.verification.is_server_verified() {
                if let Some(verified) = real_run_verification_2026_12_27(id) {
                    meta.verification = verified;
                }
            }
            meta
        })
}

/// Real-tool acceptance results backfilled from `target/acceptance/catalog-acceptance.json`
/// (2026-12-27 run: 200 entries | tested 71 | pass 48 | partial 23 | failed 0).
/// Only full `pass` entries are promoted to `Verification::Server`; the 13
/// historical 2026-12-24 entries keep their original evidence above.
fn real_run_verification_2026_12_27(id: &str) -> Option<Verification> {
    match id {
        "typescript-lsp" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities:
                "init, diagnostics, completion, hover, definition, symbols, formatting, shutdown",
        }),
        "ktlint" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 0)",
        }),
        "detekt" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 1)",
        }),
        "checkstyle" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 0)",
        }),
        "plantuml" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 0)",
        }),
        "sqlfluff" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 1)",
        }),
        "yamllint" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 1)",
        }),
        "prettier" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 1)",
        }),
        "eslint" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 1)",
        }),
        "biome" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 1)",
        }),
        "oxlint" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 0)",
        }),
        "black" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 1)",
        }),
        "ruff" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 1)",
        }),
        "ruff-format" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 1)",
        }),
        "isort" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 1)",
        }),
        "mypy" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 1)",
        }),
        "flake8" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 1)",
        }),
        "pylint" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 20)",
        }),
        "pyright" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 1)",
        }),
        "bandit" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 1)",
        }),
        "cargo-fmt" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 1)",
        }),
        "cargo-clippy" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 0)",
        }),
        "codespell" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 65)",
        }),
        "htmlhint" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 1)",
        }),
        "tsc" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 2)",
        }),
        "djlint" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 0)",
        }),
        "rstcheck" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 1)",
        }),
        "doc8" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 1)",
        }),
        "markdownlint-cli2" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 1)",
        }),
        "cspell" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 1)",
        }),
        "stylelint" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 2)",
        }),
        "markdown-link-check" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 1)",
        }),
        "spectral" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 1)",
        }),
        "pytest" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 0)",
        }),
        "vitest" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 0)",
        }),
        "jscpd" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 0)",
        }),
        "depcheck" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit -1)",
        }),
        "clang-format" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 1)",
        }),
        "mdformat" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 1)",
        }),
        "vulture" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 3)",
        }),
        "radon" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 0)",
        }),
        "yamale" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 1)",
        }),
        "mkdocs" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 0)",
        }),
        "pydocstyle" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 1)",
        }),
        "pycodestyle" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 1)",
        }),
        "pyflakes" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 1)",
        }),
        "sphinx-build" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 0)",
        }),
        "robot-framework" => Some(Verification::Server {
            date: "2026-12-27",
            capabilities: "tool window run passed (exit 0)",
        }),
        _ => None,
    }
}

/// The catalog entry whose VS Code extension id matches `vscode_id`.
pub fn plugin_for_vscode_extension(vscode_id: &str) -> Option<&'static CatalogEntry> {
    let wanted = vscode_id.trim();
    if wanted.is_empty() {
        return None;
    }
    crate::plugincatalog::entries().iter().find(|entry| {
        metadata(entry.id).is_some_and(|meta| {
            meta.vscode_extension
                .split(',')
                .any(|id| id.trim().eq_ignore_ascii_case(wanted))
        })
    })
}

/// Setup state for `entry` given whether its manifest folder exists.
pub fn setup_state(
    entry: &CatalogEntry,
    installed: bool,
    disabled: bool,
    verified_on_this_machine: bool,
) -> SetupState {
    let server_available = crate::plugincatalog::server_available(entry);
    setup_state_with(
        entry,
        installed,
        disabled,
        verified_on_this_machine,
        server_available,
        |program| crate::pluginlsp::resolve(program).is_some(),
    )
}

/// Like [`setup_state`], but with pre-resolved availability so a background
/// discovery pass can reuse its deduped resolver instead of probing PATH again
/// for every installed plugin.
pub fn setup_state_with(
    entry: &CatalogEntry,
    installed: bool,
    disabled: bool,
    verified_on_this_machine: bool,
    server_available: bool,
    mut toolchain_available: impl FnMut(&str) -> bool,
) -> SetupState {
    if !installed {
        return SetupState::NotInstalled;
    }
    if disabled {
        return SetupState::Disabled;
    }
    let meta = metadata(entry.id);
    if !server_available {
        if let Some(program) = meta
            .map(|meta| meta.install)
            .and_then(InstallMethod::toolchain_program)
        {
            if !toolchain_available(program) {
                return SetupState::ToolchainMissing(program);
            }
        }
        return SetupState::InstalledServerMissing;
    }
    if verified_on_this_machine {
        SetupState::Ready
    } else {
        SetupState::ServerPresent
    }
}

/// Additional entries: language servers first, then CLI tools.
pub fn extra_entries() -> &'static [CatalogEntry] {
    static ALL: std::sync::OnceLock<Vec<CatalogEntry>> = std::sync::OnceLock::new();
    ALL.get_or_init(|| {
        let mut all = extra_lsp_entries().to_vec();
        all.extend_from_slice(extra_cli_entries());
        all.extend_from_slice(expansion_lsp_entries());
        all.extend_from_slice(expansion_cli_entries());
        all.extend_from_slice(native_file_entries());
        all.extend_from_slice(native_language_entries());
        all.extend_from_slice(crate::plugincatalog_curated::curated_entries());
        all.extend_from_slice(crate::plugincatalog_500::entries_500());
        all
    })
}

/// The approved new `asciidoc-lsp` entry served by `rstudio-lang-lsp`.
fn native_language_entries() -> &'static [CatalogEntry] {
    &[CatalogEntry {
        id: "asciidoc-lsp",
        name: "AsciiDoc",
        language: "asciidoc",
        server: "rstudio-lang-lsp",
        hint: "Install the catalog plugin; the verified rstudio-lang-lsp executable is copied into the Rust Studio tools folder.",
        manifest: include_str!("../native-toolchains/additional-languages/manifests/asciidoc-lsp.toml"),
    }]
}

/// The shared native file-language bundle (`rstudio-files`).
fn native_file_entries() -> &'static [CatalogEntry] {
    &[CatalogEntry {
        id: "rstudio-files",
        name: "Native file languages and formatters",
        language: "json",
        server: "rstudio-files",
        hint: "Install the catalog bundle; the verified rstudio-files executable is copied into the Rust Studio tools folder.",
        manifest: include_str!("../native-toolchains/file-plugins/plugin.toml"),
    }]
}

macro_rules! lsp_manifest {
    ($id:literal, $name:literal, $lang:literal, $command:literal, $args:literal, [$($ext:literal),+ $(,)?]) => {
        concat!(
            "id = \"", $id, "\"\nname = \"", $name, "\"\nversion = \"0.1.0\"\napi = 305\n",
            "capabilities = [\"spawn\", \"project-read\", \"project-write\"]\n\n",
            "[contributes.lsp.", $lang, "]\ncommand = \"", $command, "\"\n",
            $args,
            "\n[contributes.filetypes]\n",
            $( $ext, " = \"", $lang, "\"\n", )+
        )
    };
}

macro_rules! tool_manifest {
    ($id:literal, $name:literal, $key:literal, $label:literal, $command:literal) => {
        concat!(
            "id = \"",
            $id,
            "\"\nname = \"",
            $name,
            "\"\nversion = \"0.1.0\"\napi = 305\n",
            "capabilities = [\"spawn\", \"project-read\", \"project-write\"]\n\n",
            "[contributes.toolwindows.",
            $key,
            "]\nlabel = \"",
            $label,
            "\"\n",
            "command = \"",
            $command,
            "\"\nrequires = [\"project\"]\n"
        )
    };
}

fn metadata_core(id: &str) -> Option<EntryMetadata> {
    use Category::*;
    use InstallMethod::*;
    use Verification::*;
    let server = |capabilities: &'static str| Server {
        date: "2026-12-24",
        capabilities,
    };
    let (category, vscode_extension, verification, install) = match id {
        "dart-flutter" => (
            AndroidJvm,
            "Dart.dart, Dart-Code.flutter",
            ManifestOnly,
            Manual,
        ),
        "python-lsp" => (
            Backend,
            "ms-python.python, ms-pyright.pyright",
            ManifestOnly,
            Npm("pyright"),
        ),
        "typescript-lsp" => (
            Web,
            "",
            ManifestOnly,
            Npm("typescript typescript-language-server"),
        ),
        "gopls" => (
            Backend,
            "golang.go",
            ManifestOnly,
            Go("golang.org/x/tools/gopls@latest"),
        ),
        "rust-analyzer" => (Systems, "rust-lang.rust-analyzer", ManifestOnly, Manual),
        "clangd" => (
            Systems,
            "llvm-vs-code-extensions.vscode-clangd",
            ManifestOnly,
            Manual,
        ),
        "java-lsp" => (AndroidJvm, "redhat.java", ManifestOnly, Manual),
        "kotlin-lsp" => (AndroidJvm, "fwcd.kotlin", ManifestOnly, Manual),
        "ruby-lsp" => (
            Backend,
            "castwide.solargraph",
            ManifestOnly,
            Gem("solargraph"),
        ),
        "php-lsp" => (
            Backend,
            "bmewburn.vscode-intelephense-client",
            ManifestOnly,
            Npm("intelephense"),
        ),
        "swift-lsp" => (Backend, "swiftlang.swift-vscode", ManifestOnly, Manual),
        "csharp-lsp" => (Backend, "ms-dotnettools.csharp", ManifestOnly, Manual),
        "lua-lsp" => (Scripting, "sumneko.lua", ManifestOnly, Manual),
        "yaml-lsp" => (
            Infrastructure,
            "redhat.vscode-yaml",
            ManifestOnly,
            Npm("yaml-language-server"),
        ),
        "json-lsp" => (Web, "", ManifestOnly, Npm("vscode-langservers-extracted")),
        "html-lsp" => (Web, "", ManifestOnly, Npm("vscode-langservers-extracted")),
        "css-lsp" => (Web, "", ManifestOnly, Npm("vscode-langservers-extracted")),
        "shellscript-lsp" => (
            Scripting,
            "mads-hartmann.bash-ide-vscode",
            ManifestOnly,
            Npm("bash-language-server"),
        ),
        "sql-lsp" => (
            Databases,
            "",
            ManifestOnly,
            Go("github.com/sqls-server/sqls@latest"),
        ),
        "toml-lsp" => (
            Backend,
            "tamasfe.even-better-toml",
            server("diagnostics, hover, document symbols"),
            Cargo("taplo-cli --locked"),
        ),
        "xml-lsp" => (
            Documentation,
            "redhat.vscode-xml",
            server("diagnostics, hover, document symbols"),
            Manual,
        ),
        "markdown-lsp" => (
            Documentation,
            "",
            server("document symbols, diagnostics"),
            Manual,
        ),
        "graphql-lsp" => (
            Web,
            "GraphQL.vscode-graphql",
            server("diagnostics, hover, document symbols"),
            Npm("graphql-language-service-cli"),
        ),
        "protobuf-lsp" => (
            Backend,
            "zxh404.vscode-proto3",
            server("diagnostics, hover, document symbols"),
            Cargo("protols"),
        ),
        "terraform-lsp" => (
            Infrastructure,
            "hashicorp.terraform",
            server("diagnostics, hover, document symbols"),
            Manual,
        ),
        "dockerfile-lsp" => (
            Infrastructure,
            "ms-azuretools.vscode-docker",
            server("hover"),
            Npm("dockerfile-language-server-nodejs"),
        ),
        "ktlint" => (
            FormattingLinting,
            "",
            server("lint report; exit code 0 with findings"),
            Manual,
        ),
        "detekt" => (
            FormattingLinting,
            "",
            server("lint report; exit code 1 on findings"),
            Manual,
        ),
        "checkstyle" => (
            FormattingLinting,
            "shengchen.vscode-checkstyle",
            server("lint report; exit code 0 with findings"),
            Manual,
        ),
        "plantuml" => (
            Documentation,
            "jebbs.plantuml",
            server("writes SVG; exit code 0"),
            Manual,
        ),
        "sqlfluff" => (
            FormattingLinting,
            "sqlfluff.vscode-sqlfluff",
            server("lint report; exit code 1 on findings"),
            Pip("sqlfluff"),
        ),
        "yamllint" => (
            FormattingLinting,
            "",
            server("lint report; exit code 1 on findings"),
            Pip("yamllint"),
        ),
        _ => return None,
    };
    Some(EntryMetadata {
        category,
        vscode_extension,
        verification,
        install,
    })
}

fn metadata_new_lsp(id: &str) -> Option<EntryMetadata> {
    use Category::*;
    use InstallMethod::*;
    use Verification::ManifestOnly;
    let (category, vscode_extension, install) = match id {
        "vue" => (Web, "Vue.volar", Npm("@vue/language-server")),
        "svelte" => (Web, "svelte.svelte-vscode", Npm("svelte-language-server")),
        "astro" => (
            Web,
            "astro-build.astro-vscode",
            Npm("@astrojs/language-server"),
        ),
        "scala-metals" => (AndroidJvm, "scalameta.metals", Manual),
        "elixir-ls" => (Backend, "JakeBecker.elixir-ls", Manual),
        "haskell-hls" => (Backend, "haskell.haskell", Manual),
        "zig-zls" => (Systems, "ziglang.vscode-zig", Manual),
        "nix-nil" => (Systems, "", Manual),
        "ocaml-lsp" => (Backend, "ocamllabs.ocaml-platform", Manual),
        "fsharp-lsp" => (Backend, "Ionide.ionide-fsharp", Dotnet("fsautocomplete")),
        "clojure-lsp" => (Backend, "betterthantomorrow.calva", Manual),
        "asm-lsp" => (Systems, "", Cargo("asm-lsp")),
        "texlab" => (Documentation, "efoerster.texlab", Cargo("texlab --locked")),
        "tinymist" => (Documentation, "myriad-dreamin.tinymist", Manual),
        "prisma-lsp" => (Databases, "Prisma.prisma", Npm("@prisma/language-server")),
        "fortls" => (Systems, "fortran-lang.linter-gfortran", Pip("fortls")),
        "gleam-lsp" => (Backend, "gleam.gleam", Manual),
        "vim-lsp" => (Scripting, "", Npm("vim-language-server")),
        "solidity-lsp" => (
            Backend,
            "NomicFoundation.hardhat-solidity",
            Npm("@nomicfoundation/solidity-language-server"),
        ),
        "esbonio" => (Documentation, "", Pip("esbonio")),
        "cmake-lsp" => (Systems, "", Pip("cmake-language-server")),
        "r-lsp" => (Backend, "REditorSupport.r", Manual),
        "perl-lsp" => (Scripting, "", Manual),
        "elm-lsp" => (
            Web,
            "Elmtooling.elm-ls-vscode",
            Npm("@elm-tooling/elm-language-server"),
        ),
        "purescript-lsp" => (
            Web,
            "nwolverson.ide-purescript",
            Npm("purescript-language-server"),
        ),
        "jsonnet-lsp" => (
            Infrastructure,
            "Grafana.vscode-jsonnet",
            Go("github.com/grafana/jsonnet-language-server@latest"),
        ),
        "cue-lsp" => (Infrastructure, "", Go("cuelang.org/go/cmd/cue@latest")),
        "robotframework-lsp" => (
            Backend,
            "robocorp.robotframework-lsp",
            Pip("robotframework-lsp"),
        ),
        "bicep-lsp" => (Infrastructure, "ms-azuretools.vscode-bicep", Manual),
        "luau-lsp" => (GameDev, "JohnnyMorganz.luau-lsp", Manual),
        "vhdl-lsp" => (Systems, "", Cargo("vhdl_ls")),
        "verilog-lsp" => (Systems, "", Manual),
        "erlang-ls" => (Backend, "erlang-ls.erlang-ls", Manual),
        _ => return None,
    };
    Some(EntryMetadata {
        category,
        vscode_extension,
        verification: ManifestOnly,
        install,
    })
}

fn metadata_new_cli(id: &str) -> Option<EntryMetadata> {
    use Category::*;
    use InstallMethod::*;
    use Verification::ManifestOnly;
    let (category, vscode_extension, install) = match id {
        "prettier" => (FormattingLinting, "esbenp.prettier-vscode", Npm("prettier")),
        "eslint" => (FormattingLinting, "dbaeumer.vscode-eslint", Npm("eslint")),
        "biome" => (FormattingLinting, "biomejs.biome", Npm("@biomejs/biome")),
        "oxlint" => (FormattingLinting, "", Npm("oxlint")),
        "black" => (FormattingLinting, "ms-python.black-formatter", Pip("black")),
        "ruff" => (FormattingLinting, "charliermarsh.ruff", Pip("ruff")),
        "ruff-format" => (FormattingLinting, "charliermarsh.ruff", Pip("ruff")),
        "isort" => (FormattingLinting, "ms-python.isort", Pip("isort")),
        "mypy" => (
            FormattingLinting,
            "ms-python.mypy-type-checker",
            Pip("mypy"),
        ),
        "flake8" => (FormattingLinting, "ms-python.flake8", Pip("flake8")),
        "pylint" => (FormattingLinting, "ms-python.pylint", Pip("pylint")),
        "pyright" => (FormattingLinting, "ms-pyright.pyright", Npm("pyright")),
        "bandit" => (FormattingLinting, "", Pip("bandit")),
        "rubocop" => (FormattingLinting, "misogi.ruby-rubocop", Gem("rubocop")),
        "cargo-fmt" => (FormattingLinting, "rust-lang.rust-analyzer", Manual),
        "cargo-clippy" => (FormattingLinting, "rust-lang.rust-analyzer", Manual),
        "tflint" => (Infrastructure, "", Winget("TerraformLinters.tflint")),
        "terraform-fmt" => (
            Infrastructure,
            "hashicorp.terraform",
            Winget("Hashicorp.Terraform"),
        ),
        "vale" => (
            Documentation,
            "ChrisChinchilla.vale-vscode",
            Winget("errata-ai.Vale"),
        ),
        "codespell" => (Documentation, "", Pip("codespell")),
        "typos" => (Documentation, "", Cargo("typos-cli --locked")),
        "editorconfig-checker" => (FormattingLinting, "EditorConfig.EditorConfig", Manual),
        "buf" => (Backend, "bufbuild.vscode-buf", Winget("bufbuild.buf")),
        "protolint" => (
            Backend,
            "yoheimuta.vscode-protolint",
            Go("github.com/yoheimuta/protolint/cmd/protolint@latest"),
        ),
        "zig-fmt" => (FormattingLinting, "ziglang.vscode-zig", Manual),
        "cppcheck" => (FormattingLinting, "", Manual),
        "ansible-lint" => (Infrastructure, "redhat.ansible", Pip("ansible-lint")),
        "htmlhint" => (FormattingLinting, "", Npm("htmlhint")),
        "phpcs" => (FormattingLinting, "", Manual),
        "phpstan" => (FormattingLinting, "", Manual),
        "scalafmt" => (FormattingLinting, "scalameta.metals", Manual),
        "deno-lint" => (
            FormattingLinting,
            "denoland.vscode-deno",
            Winget("DenoLand.Deno"),
        ),
        "deno-fmt" => (
            FormattingLinting,
            "denoland.vscode-deno",
            Winget("DenoLand.Deno"),
        ),
        "tsc" => (FormattingLinting, "", Npm("typescript")),
        "gitleaks" => (Infrastructure, "", Manual),
        "trivy-config" => (Infrastructure, "", Manual),
        "hadolint" => (Infrastructure, "", Manual),
        "pmd" => (FormattingLinting, "", Manual),
        "djlint" => (FormattingLinting, "", Pip("djlint")),
        "rstcheck" => (Documentation, "", Pip("rstcheck")),
        "doc8" => (Documentation, "", Pip("doc8")),
        "helm-lint" => (Infrastructure, "", Manual),
        "kubeconform" => (Infrastructure, "", Manual),
        "checkmake" => (FormattingLinting, "", Manual),
        "markdownlint-cli2" => (
            Documentation,
            "DavidAnson.vscode-markdownlint",
            Npm("markdownlint-cli2"),
        ),
        "cspell" => (
            Documentation,
            "streetsidesoftware.code-spell-checker",
            Npm("cspell"),
        ),
        "stylelint" => (
            FormattingLinting,
            "stylelint.vscode-stylelint",
            Npm("stylelint"),
        ),
        "markdown-link-check" => (Documentation, "", Npm("markdown-link-check")),
        "spectral" => (
            Backend,
            "stoplight.spectral",
            Npm("@stoplight/spectral-cli"),
        ),
        "pytest" => (Backend, "", Pip("pytest")),
        "vitest" => (Web, "vitest.explorer", Npm("vitest")),
        "jscpd" => (FormattingLinting, "", Npm("jscpd")),
        "depcheck" => (Web, "", Npm("depcheck")),
        "clang-format" => (FormattingLinting, "xaver.clang-format", Pip("clang-format")),
        "mdformat" => (Documentation, "", Pip("mdformat")),
        "vulture" => (FormattingLinting, "", Pip("vulture")),
        "radon" => (FormattingLinting, "", Pip("radon")),
        "yamale" => (Infrastructure, "", Pip("yamale")),
        "mkdocs" => (Documentation, "", Pip("mkdocs")),
        "pydocstyle" => (FormattingLinting, "", Pip("pydocstyle")),
        _ => return None,
    };
    Some(EntryMetadata {
        category,
        vscode_extension,
        verification: ManifestOnly,
        install,
    })
}

fn extra_lsp_entries() -> &'static [CatalogEntry] {
    &[
        CatalogEntry { id: "vue", name: "Vue", language: "vue", server: "vue-language-server", hint: "npm install -g @vue/language-server", manifest: lsp_manifest!("vue", "Vue", "vue", "vue-language-server", "args = [\"--stdio\"]\n", ["vue"]) },
        CatalogEntry { id: "svelte", name: "Svelte", language: "svelte", server: "svelteserver", hint: "npm install -g svelte-language-server", manifest: lsp_manifest!("svelte", "Svelte", "svelte", "svelteserver", "args = [\"--stdio\"]\n", ["svelte"]) },
        CatalogEntry { id: "astro", name: "Astro", language: "astro", server: "astro-ls", hint: "npm install -g @astrojs/language-server", manifest: lsp_manifest!("astro", "Astro", "astro", "astro-ls", "args = [\"--stdio\"]\n", ["astro"]) },
        CatalogEntry { id: "scala-metals", name: "Scala (Metals)", language: "scala", server: "metals", hint: "Install Coursier and run: cs install metals", manifest: lsp_manifest!("scala-metals", "Scala (Metals)", "scala", "metals", "args = []\n", ["scala", "sbt", "sc"]) },
        CatalogEntry { id: "elixir-ls", name: "Elixir (ElixirLS)", language: "elixir", server: "language_server", hint: "Install an ElixirLS release and add its folder to PATH (Windows: language_server.bat).", manifest: lsp_manifest!("elixir-ls", "Elixir (ElixirLS)", "elixir", "language_server", "args = []\n", ["ex", "exs"]) },
        CatalogEntry { id: "haskell-hls", name: "Haskell (HLS)", language: "haskell", server: "haskell-language-server-wrapper", hint: "Install GHCup and run: ghcup install hls", manifest: lsp_manifest!("haskell-hls", "Haskell (HLS)", "haskell", "haskell-language-server-wrapper", "args = [\"--lsp\"]\n", ["hs", "lhs"]) },
        CatalogEntry { id: "zig-zls", name: "Zig (ZLS)", language: "zig", server: "zls", hint: "Download a ZLS release and put zls on PATH.", manifest: lsp_manifest!("zig-zls", "Zig (ZLS)", "zig", "zls", "args = []\n", ["zig"]) },
        CatalogEntry { id: "nix-nil", name: "Nix (nil)", language: "nix", server: "nil", hint: "cargo install --git https://github.com/oxalica/nil nil", manifest: lsp_manifest!("nix-nil", "Nix (nil)", "nix", "nil", "args = []\n", ["nix"]) },
        CatalogEntry { id: "ocaml-lsp", name: "OCaml (ocaml-lsp)", language: "ocaml", server: "ocamllsp", hint: "opam install ocaml-lsp-server", manifest: lsp_manifest!("ocaml-lsp", "OCaml (ocaml-lsp)", "ocaml", "ocamllsp", "args = []\n", ["ml", "mli"]) },
        CatalogEntry { id: "fsharp-lsp", name: "F# (FsAutoComplete)", language: "fsharp", server: "fsautocomplete", hint: "dotnet tool install --global fsautocomplete", manifest: lsp_manifest!("fsharp-lsp", "F# (FsAutoComplete)", "fsharp", "fsautocomplete", "args = []\n", ["fs", "fsi", "fsx", "fsscript"]) },
        CatalogEntry { id: "clojure-lsp", name: "Clojure (clojure-lsp)", language: "clojure", server: "clojure-lsp", hint: "Install clojure-lsp from GitHub releases and put it on PATH.", manifest: lsp_manifest!("clojure-lsp", "Clojure (clojure-lsp)", "clojure", "clojure-lsp", "args = []\n", ["clj", "cljs", "cljc", "edn"]) },
        CatalogEntry { id: "asm-lsp", name: "Assembly (asm-lsp)", language: "asm", server: "asm-lsp", hint: "cargo install asm-lsp", manifest: lsp_manifest!("asm-lsp", "Assembly (asm-lsp)", "asm", "asm-lsp", "args = []\n", ["asm", "s"]) },
        CatalogEntry { id: "texlab", name: "LaTeX (texlab)", language: "latex", server: "texlab", hint: "cargo install texlab --locked", manifest: lsp_manifest!("texlab", "LaTeX (texlab)", "latex", "texlab", "args = []\n", ["tex", "bib", "sty", "cls"]) },
        CatalogEntry { id: "tinymist", name: "Typst (tinymist)", language: "typst", server: "tinymist", hint: "Install tinymist from GitHub releases and put it on PATH.", manifest: lsp_manifest!("tinymist", "Typst (tinymist)", "typst", "tinymist", "args = [\"lsp\"]\n", ["typ"]) },
        CatalogEntry { id: "prisma-lsp", name: "Prisma", language: "prisma", server: "prisma-language-server", hint: "npm install -g @prisma/language-server", manifest: lsp_manifest!("prisma-lsp", "Prisma", "prisma", "prisma-language-server", "args = [\"--stdio\"]\n", ["prisma"]) },
        CatalogEntry { id: "fortls", name: "Fortran (fortls)", language: "fortran", server: "fortls", hint: "pip install fortls", manifest: lsp_manifest!("fortls", "Fortran (fortls)", "fortran", "fortls", "args = []\n", ["f", "for", "f77", "f90", "f95", "f03", "f08"]) },
        CatalogEntry { id: "gleam-lsp", name: "Gleam", language: "gleam", server: "gleam", hint: "Install Gleam and put gleam on PATH.", manifest: lsp_manifest!("gleam-lsp", "Gleam", "gleam", "gleam", "args = [\"lsp\"]\n", ["gleam"]) },
        CatalogEntry { id: "vim-lsp", name: "Vimscript", language: "vim", server: "vim-language-server", hint: "npm install -g vim-language-server", manifest: lsp_manifest!("vim-lsp", "Vimscript", "vim", "vim-language-server", "args = [\"--stdio\"]\n", ["vim"]) },
        CatalogEntry { id: "solidity-lsp", name: "Solidity", language: "solidity", server: "nomicfoundation-solidity-language-server", hint: "npm install -g @nomicfoundation/solidity-language-server", manifest: lsp_manifest!("solidity-lsp", "Solidity", "solidity", "nomicfoundation-solidity-language-server", "args = [\"--stdio\"]\n", ["sol"]) },
        CatalogEntry { id: "esbonio", name: "reStructuredText (esbonio)", language: "rst", server: "esbonio", hint: "pip install esbonio (or pipx install esbonio)", manifest: lsp_manifest!("esbonio", "reStructuredText (esbonio)", "rst", "esbonio", "args = [\"server\"]\n", ["rst"]) },
        CatalogEntry { id: "cmake-lsp", name: "CMake", language: "cmake", server: "cmake-language-server", hint: "pip install cmake-language-server \"pygls<2\" (Python <=3.13 recommended; handles .cmake files; CMakeLists.txt routing is not automatic).", manifest: lsp_manifest!("cmake-lsp", "CMake", "cmake", "cmake-language-server", "args = []\n", ["cmake"]) },
        CatalogEntry { id: "r-lsp", name: "R", language: "r", server: "Rscript", hint: "Install R and run install.packages('languageserver').", manifest: lsp_manifest!("r-lsp", "R", "r", "Rscript", "args = [\"-e\", \"languageserver::run()\"]\n", ["r"]) },
        CatalogEntry { id: "perl-lsp", name: "Perl (Perl Navigator)", language: "perl", server: "perlnavigator", hint: "Install Perl Navigator (npm install -g perlnavigator-server) and put perlnavigator on PATH.", manifest: lsp_manifest!("perl-lsp", "Perl (Perl Navigator)", "perl", "perlnavigator", "args = [\"--stdio\"]\n", ["pl", "pm", "t"]) },
        CatalogEntry { id: "elm-lsp", name: "Elm", language: "elm", server: "elm-language-server", hint: "npm install -g @elm-tooling/elm-language-server", manifest: lsp_manifest!("elm-lsp", "Elm", "elm", "elm-language-server", "args = [\"--stdio\"]\n", ["elm"]) },
        CatalogEntry { id: "purescript-lsp", name: "PureScript", language: "purescript", server: "purescript-language-server", hint: "npm install -g purescript-language-server", manifest: lsp_manifest!("purescript-lsp", "PureScript", "purescript", "purescript-language-server", "args = [\"--stdio\"]\n", ["purs"]) },
        CatalogEntry { id: "jsonnet-lsp", name: "Jsonnet", language: "jsonnet", server: "jsonnet-language-server", hint: "go install github.com/grafana/jsonnet-language-server@latest", manifest: lsp_manifest!("jsonnet-lsp", "Jsonnet", "jsonnet", "jsonnet-language-server", "args = []\n", ["jsonnet", "libsonnet"]) },
        CatalogEntry { id: "cue-lsp", name: "CUE", language: "cue", server: "cue", hint: "go install cuelang.org/go/cmd/cue@latest", manifest: lsp_manifest!("cue-lsp", "CUE", "cue", "cue", "args = [\"lsp\"]\n", ["cue"]) },
        CatalogEntry { id: "robotframework-lsp", name: "Robot Framework", language: "robotframework", server: "robotframework_ls", hint: "pip install robotframework-lsp", manifest: lsp_manifest!("robotframework-lsp", "Robot Framework", "robotframework", "robotframework_ls", "args = []\n", ["robot"]) },
        CatalogEntry { id: "bicep-lsp", name: "Bicep", language: "bicep", server: "bicep-langserver", hint: "Install the Bicep CLI and the Bicep language server (bicep-langserver) with the Azure CLI or the VS Code Bicep extension, then put bicep-langserver on PATH.", manifest: lsp_manifest!("bicep-lsp", "Bicep", "bicep", "bicep-langserver", "args = []\n", ["bicep"]) },
        CatalogEntry { id: "luau-lsp", name: "Luau", language: "luau", server: "luau-lsp", hint: "Download luau-lsp from GitHub releases and put it on PATH.", manifest: lsp_manifest!("luau-lsp", "Luau", "luau", "luau-lsp", "args = [\"lsp\"]\n", ["luau"]) },
        CatalogEntry { id: "vhdl-lsp", name: "VHDL", language: "vhdl", server: "vhdl_ls", hint: "cargo install vhdl_ls", manifest: lsp_manifest!("vhdl-lsp", "VHDL", "vhdl", "vhdl_ls", "args = []\n", ["vhd", "vhdl"]) },
        CatalogEntry { id: "verilog-lsp", name: "Verilog / SystemVerilog", language: "verilog", server: "verible-verilog-ls", hint: "Install Verible from GitHub releases and put verible-verilog-ls on PATH.", manifest: lsp_manifest!("verilog-lsp", "Verilog / SystemVerilog", "verilog", "verible-verilog-ls", "args = []\n", ["v", "sv", "vh"]) },
        CatalogEntry { id: "erlang-ls", name: "Erlang (erlang_ls)", language: "erlang", server: "erlang_ls", hint: "Install Erlang/OTP and erlang_ls, then put erlang_ls on PATH.", manifest: lsp_manifest!("erlang-ls", "Erlang (erlang_ls)", "erlang", "erlang_ls", "args = []\n", ["erl", "hrl"]) },
    ]
}

fn extra_cli_entries() -> &'static [CatalogEntry] {
    &[
        CatalogEntry { id: "prettier", name: "Prettier", language: "javascript", server: "prettier", hint: "npm install -g prettier", manifest: tool_manifest!("prettier", "Prettier", "prettier", "Prettier", "prettier --check {project}") },
        CatalogEntry { id: "eslint", name: "ESLint", language: "javascript", server: "eslint", hint: "npm install -g eslint", manifest: tool_manifest!("eslint", "ESLint", "eslint", "ESLint", "eslint {project}") },
        CatalogEntry { id: "biome", name: "Biome", language: "javascript", server: "biome", hint: "npm install -g @biomejs/biome", manifest: tool_manifest!("biome", "Biome", "biome", "Biome", "biome check {project}") },
        CatalogEntry { id: "oxlint", name: "oxlint", language: "javascript", server: "oxlint", hint: "npm install -g oxlint", manifest: tool_manifest!("oxlint", "oxlint", "oxlint", "oxlint", "oxlint {project}") },
        CatalogEntry { id: "black", name: "Black", language: "python", server: "black", hint: "pip install black", manifest: tool_manifest!("black", "Black", "black", "Black", "black --check {project}") },
        CatalogEntry { id: "ruff", name: "Ruff", language: "python", server: "ruff", hint: "pip install ruff", manifest: tool_manifest!("ruff", "Ruff", "ruff", "Ruff lint", "ruff check {project}") },
        CatalogEntry { id: "ruff-format", name: "Ruff Format", language: "python", server: "ruff", hint: "pip install ruff", manifest: tool_manifest!("ruff-format", "Ruff Format", "ruff-format", "Ruff format", "ruff format --check {project}") },
        CatalogEntry { id: "isort", name: "isort", language: "python", server: "isort", hint: "pip install isort", manifest: tool_manifest!("isort", "isort", "isort", "isort", "isort --check-only {project}") },
        CatalogEntry { id: "mypy", name: "mypy", language: "python", server: "mypy", hint: "pip install mypy", manifest: tool_manifest!("mypy", "mypy", "mypy", "mypy", "mypy {project}") },
        CatalogEntry { id: "flake8", name: "Flake8", language: "python", server: "flake8", hint: "pip install flake8", manifest: tool_manifest!("flake8", "Flake8", "flake8", "Flake8", "flake8 {project}") },
        CatalogEntry { id: "pylint", name: "Pylint", language: "python", server: "pylint", hint: "pip install pylint", manifest: tool_manifest!("pylint", "Pylint", "pylint", "Pylint", "pylint {project}") },
        CatalogEntry { id: "pyright", name: "Pyright CLI", language: "python", server: "pyright", hint: "npm install -g pyright", manifest: tool_manifest!("pyright", "Pyright CLI", "pyright", "Pyright", "pyright {project}") },
        CatalogEntry { id: "bandit", name: "Bandit", language: "python", server: "bandit", hint: "pip install bandit", manifest: tool_manifest!("bandit", "Bandit", "bandit", "Bandit", "bandit -r {project}") },
        CatalogEntry { id: "rubocop", name: "RuboCop", language: "ruby", server: "rubocop", hint: "gem install rubocop", manifest: tool_manifest!("rubocop", "RuboCop", "rubocop", "RuboCop", "rubocop {project}") },
        CatalogEntry { id: "cargo-fmt", name: "cargo fmt", language: "rust", server: "cargo", hint: "rustup component add rustfmt", manifest: tool_manifest!("cargo-fmt", "cargo fmt", "cargo-fmt", "cargo fmt --check", "cargo fmt --manifest-path {project}/Cargo.toml -- --check") },
        CatalogEntry { id: "cargo-clippy", name: "cargo clippy", language: "rust", server: "cargo", hint: "rustup component add clippy", manifest: tool_manifest!("cargo-clippy", "cargo clippy", "cargo-clippy", "cargo clippy", "cargo clippy --manifest-path {project}/Cargo.toml") },
        CatalogEntry { id: "tflint", name: "TFLint", language: "terraform", server: "tflint", hint: "winget install TerraformLinters.tflint", manifest: tool_manifest!("tflint", "TFLint", "tflint", "TFLint", "tflint --chdir={project}") },
        CatalogEntry { id: "terraform-fmt", name: "terraform fmt", language: "terraform", server: "terraform", hint: "winget install Hashicorp.Terraform", manifest: tool_manifest!("terraform-fmt", "terraform fmt", "terraform-fmt", "terraform fmt --check", "terraform fmt -check -recursive {project}") },
        CatalogEntry { id: "vale", name: "Vale", language: "markdown", server: "vale", hint: "winget install errata-ai.Vale", manifest: tool_manifest!("vale", "Vale", "vale", "Vale", "vale {project}") },
        CatalogEntry { id: "codespell", name: "codespell", language: "markdown", server: "codespell", hint: "pip install codespell", manifest: tool_manifest!("codespell", "codespell", "codespell", "codespell", "codespell {project}") },
        CatalogEntry { id: "typos", name: "typos", language: "markdown", server: "typos", hint: "cargo install typos-cli --locked", manifest: tool_manifest!("typos", "typos", "typos", "typos", "typos {project}") },
        CatalogEntry { id: "editorconfig-checker", name: "EditorConfig Checker", language: "editorconfig", server: "editorconfig-checker", hint: "go install github.com/editorconfig-checker/editorconfig-checker/v3/cmd/editorconfig-checker@latest", manifest: tool_manifest!("editorconfig-checker", "EditorConfig Checker", "editorconfig-checker", "EditorConfig Checker", "editorconfig-checker {project}") },
        CatalogEntry { id: "buf", name: "Buf", language: "proto", server: "buf", hint: "winget install bufbuild.buf", manifest: tool_manifest!("buf", "Buf", "buf", "Buf lint", "buf lint {project}") },
        CatalogEntry { id: "protolint", name: "protolint", language: "proto", server: "protolint", hint: "go install github.com/yoheimuta/protolint/cmd/protolint@latest", manifest: tool_manifest!("protolint", "protolint", "protolint", "protolint", "protolint lint {project}") },
        CatalogEntry { id: "zig-fmt", name: "zig fmt", language: "zig", server: "zig", hint: "Install Zig and put zig on PATH.", manifest: tool_manifest!("zig-fmt", "zig fmt", "zig-fmt", "zig fmt --check", "zig fmt --check {project}") },
        CatalogEntry { id: "cppcheck", name: "Cppcheck", language: "cpp", server: "cppcheck", hint: "Install Cppcheck (winget install Cppcheck.Cppcheck) and put cppcheck on PATH.", manifest: tool_manifest!("cppcheck", "Cppcheck", "cppcheck", "Cppcheck", "cppcheck --enable=warning --quiet {project}") },
        CatalogEntry { id: "ansible-lint", name: "ansible-lint", language: "yaml", server: "ansible-lint", hint: "pip install ansible-lint", manifest: tool_manifest!("ansible-lint", "ansible-lint", "ansible-lint", "ansible-lint", "ansible-lint {project}") },
        CatalogEntry { id: "htmlhint", name: "HTMLHint", language: "html", server: "htmlhint", hint: "npm install -g htmlhint", manifest: tool_manifest!("htmlhint", "HTMLHint", "htmlhint", "HTMLHint", "htmlhint {project}") },
        CatalogEntry { id: "phpcs", name: "PHP_CodeSniffer", language: "php", server: "phpcs", hint: "composer global require squizlabs/php_codesniffer (put Composer's global bin on PATH).", manifest: tool_manifest!("phpcs", "PHP_CodeSniffer", "phpcs", "PHP_CodeSniffer", "phpcs {project}") },
        CatalogEntry { id: "phpstan", name: "PHPStan", language: "php", server: "phpstan", hint: "composer global require phpstan/phpstan (put Composer's global bin on PATH).", manifest: tool_manifest!("phpstan", "PHPStan", "phpstan", "PHPStan", "phpstan analyse {project}") },
        CatalogEntry { id: "scalafmt", name: "scalafmt", language: "scala", server: "scalafmt", hint: "Install scalafmt (cs install scalafmt) and put it on PATH.", manifest: tool_manifest!("scalafmt", "scalafmt", "scalafmt", "scalafmt --test", "scalafmt --test {project}") },
        CatalogEntry { id: "deno-lint", name: "Deno Lint", language: "typescript", server: "deno", hint: "winget install DenoLand.Deno", manifest: tool_manifest!("deno-lint", "Deno Lint", "deno-lint", "Deno lint", "deno lint {project}") },
        CatalogEntry { id: "deno-fmt", name: "Deno Format", language: "typescript", server: "deno", hint: "winget install DenoLand.Deno", manifest: tool_manifest!("deno-fmt", "Deno Format", "deno-fmt", "Deno fmt --check", "deno fmt --check {project}") },
        CatalogEntry { id: "tsc", name: "TypeScript (tsc)", language: "typescript", server: "tsc", hint: "npm install -g typescript", manifest: tool_manifest!("tsc", "TypeScript (tsc)", "tsc", "tsc --noEmit", "tsc --noEmit -p {project}/tsconfig.json") },
        CatalogEntry { id: "gitleaks", name: "Gitleaks", language: "secrets", server: "gitleaks", hint: "Install gitleaks from GitHub releases and put it on PATH.", manifest: tool_manifest!("gitleaks", "Gitleaks", "gitleaks", "Gitleaks", "gitleaks dir {project}") },
        CatalogEntry { id: "trivy-config", name: "Trivy Config", language: "infrastructure", server: "trivy", hint: "Install Trivy (winget install AquaSecurity.Trivy) and put trivy on PATH.", manifest: tool_manifest!("trivy-config", "Trivy Config", "trivy-config", "Trivy config", "trivy config {project}") },
        CatalogEntry { id: "hadolint", name: "hadolint", language: "dockerfile", server: "hadolint", hint: "Install hadolint from GitHub releases and put it on PATH (checks the project root Dockerfile).", manifest: tool_manifest!("hadolint", "hadolint", "hadolint", "hadolint", "hadolint {project}/Dockerfile") },
        CatalogEntry { id: "pmd", name: "PMD", language: "java", server: "pmd", hint: "Install Apache PMD (pmd.bat on Windows) and put it on PATH.", manifest: tool_manifest!("pmd", "PMD", "pmd", "PMD", "pmd check -d {project} -R rulesets/java/quickstart.xml") },
        CatalogEntry { id: "djlint", name: "djLint", language: "html", server: "djlint", hint: "pip install djlint", manifest: tool_manifest!("djlint", "djLint", "djlint", "djLint", "djlint --check {project}") },
        CatalogEntry { id: "rstcheck", name: "rstcheck", language: "rst", server: "rstcheck", hint: "pip install rstcheck", manifest: tool_manifest!("rstcheck", "rstcheck", "rstcheck", "rstcheck", "rstcheck -r {project}") },
        CatalogEntry { id: "doc8", name: "doc8", language: "rst", server: "doc8", hint: "pip install doc8", manifest: tool_manifest!("doc8", "doc8", "doc8", "doc8", "doc8 {project}") },
        CatalogEntry { id: "helm-lint", name: "Helm Lint", language: "yaml", server: "helm", hint: "Install Helm and put helm on PATH (run in a chart directory).", manifest: tool_manifest!("helm-lint", "Helm Lint", "helm-lint", "Helm lint", "helm lint {project}") },
        CatalogEntry { id: "kubeconform", name: "kubeconform", language: "yaml", server: "kubeconform", hint: "Install kubeconform and put it on PATH.", manifest: tool_manifest!("kubeconform", "kubeconform", "kubeconform", "kubeconform", "kubeconform {project}") },
        CatalogEntry { id: "checkmake", name: "checkmake", language: "makefile", server: "checkmake", hint: "Install checkmake and put it on PATH (checks the project root Makefile).", manifest: tool_manifest!("checkmake", "checkmake", "checkmake", "checkmake", "checkmake {project}/Makefile") },
        CatalogEntry { id: "markdownlint-cli2", name: "markdownlint-cli2", language: "markdown", server: "markdownlint-cli2", hint: "npm install -g markdownlint-cli2", manifest: tool_manifest!("markdownlint-cli2", "markdownlint-cli2", "markdownlint-cli2", "markdownlint-cli2", "markdownlint-cli2 {project}/README.md") },
        CatalogEntry { id: "cspell", name: "CSpell", language: "markdown", server: "cspell", hint: "npm install -g cspell", manifest: tool_manifest!("cspell", "CSpell", "cspell", "CSpell", "cspell --no-progress {project}/README.md") },
        CatalogEntry { id: "stylelint", name: "Stylelint", language: "css", server: "stylelint", hint: "npm install -g stylelint", manifest: tool_manifest!("stylelint", "Stylelint", "stylelint", "Stylelint", "stylelint {project}/style.css") },
        CatalogEntry { id: "markdown-link-check", name: "markdown-link-check", language: "markdown", server: "markdown-link-check", hint: "npm install -g markdown-link-check", manifest: tool_manifest!("markdown-link-check", "markdown-link-check", "markdown-link-check", "markdown-link-check", "markdown-link-check {project}/README.md") },
        CatalogEntry { id: "spectral", name: "Spectral", language: "yaml", server: "spectral", hint: "npm install -g @stoplight/spectral-cli", manifest: tool_manifest!("spectral", "Spectral", "spectral", "Spectral lint", "spectral lint {project}/openapi.yaml") },
        CatalogEntry { id: "pytest", name: "pytest", language: "python", server: "pytest", hint: "pip install pytest", manifest: tool_manifest!("pytest", "pytest", "pytest", "pytest", "pytest -q {project}") },
        CatalogEntry { id: "vitest", name: "Vitest", language: "typescript", server: "vitest", hint: "npm install -g vitest", manifest: tool_manifest!("vitest", "Vitest", "vitest", "Vitest run", "vitest run --root {project}") },
        CatalogEntry { id: "jscpd", name: "jscpd", language: "javascript", server: "jscpd", hint: "npm install -g jscpd", manifest: tool_manifest!("jscpd", "jscpd", "jscpd", "jscpd", "jscpd --silent --format javascript {project}") },
        CatalogEntry { id: "depcheck", name: "depcheck", language: "javascript", server: "depcheck", hint: "npm install -g depcheck", manifest: tool_manifest!("depcheck", "depcheck", "depcheck", "depcheck", "depcheck {project}") },
        CatalogEntry { id: "clang-format", name: "clang-format", language: "cpp", server: "clang-format", hint: "pip install clang-format", manifest: tool_manifest!("clang-format", "clang-format", "clang-format", "clang-format --dry-run", "clang-format --dry-run --Werror {project}/main.cpp") },
        CatalogEntry { id: "mdformat", name: "mdformat", language: "markdown", server: "mdformat", hint: "pip install mdformat (optional plugin: mdformat-gfm)", manifest: tool_manifest!("mdformat", "mdformat", "mdformat", "mdformat --check", "mdformat --check {project}/README.md") },
        CatalogEntry { id: "vulture", name: "Vulture", language: "python", server: "vulture", hint: "pip install vulture", manifest: tool_manifest!("vulture", "Vulture", "vulture", "Vulture", "vulture {project}") },
        CatalogEntry { id: "radon", name: "Radon", language: "python", server: "radon", hint: "pip install radon", manifest: tool_manifest!("radon", "Radon", "radon", "Radon complexity", "radon cc {project}") },
        CatalogEntry { id: "yamale", name: "Yamale", language: "yaml", server: "yamale", hint: "pip install yamale", manifest: tool_manifest!("yamale", "Yamale", "yamale", "Yamale validate", "yamale -s {project}/schema.yaml {project}/data.yaml") },
        CatalogEntry { id: "mkdocs", name: "MkDocs", language: "markdown", server: "mkdocs", hint: "pip install mkdocs", manifest: tool_manifest!("mkdocs", "MkDocs", "mkdocs", "MkDocs build", "mkdocs build --strict -f {project}/mkdocs.yml") },
        CatalogEntry { id: "pydocstyle", name: "pydocstyle", language: "python", server: "pydocstyle", hint: "pip install pydocstyle", manifest: tool_manifest!("pydocstyle", "pydocstyle", "pydocstyle", "pydocstyle", "pydocstyle {project}") },
    ]
}

/// Metadata for the 75-entry expansion (200-entry catalog, 2026-12-27).
fn metadata_expansion(id: &str) -> Option<EntryMetadata> {
    use Category::*;
    use InstallMethod::*;
    let verification = Verification::ManifestOnly;
    let (category, vscode_extension, install) = match id {
        // New language servers.
        "groovy-lsp" => (AndroidJvm, "", Manual),
        "d-lsp" => (Systems, "", Manual),
        "ada-lsp" => (Systems, "", Manual),
        "nim-lsp" => (Systems, "", Manual),
        "odin-lsp" => (Systems, "", Manual),
        "dhall-lsp" => (Infrastructure, "", Manual),
        "racket-lsp" => (Backend, "", Manual),
        "cairo-lsp" => (Backend, "StarkWare.cairo1", Manual),
        "pascal-lsp" => (Backend, "", Manual),
        "puppet-lsp" => (Infrastructure, "puppet.puppet-vscode", Manual),
        "powershell-lsp" => (Scripting, "ms-vscode.powershell", Manual),
        "starlark-lsp" => (Infrastructure, "BazelBuild.vscode-bazel", Manual),
        "wgsl-lsp" => (GameDev, "", Cargo("wgsl_analyzer")),
        "haxe-lsp" => (Backend, "nadako.vshaxe", Manual),
        "fennel-lsp" => (Backend, "", Manual),
        // Python tools.
        "pycodestyle" => (FormattingLinting, "", Pip("pycodestyle")),
        "pyflakes" => (FormattingLinting, "", Pip("pyflakes")),
        "autoflake" => (FormattingLinting, "", Pip("autoflake")),
        "xenon" => (FormattingLinting, "", Pip("xenon")),
        "interrogate" => (FormattingLinting, "", Pip("interrogate")),
        "sphinx-build" => (Documentation, "", Pip("sphinx")),
        "robot-framework" => (
            Backend,
            "robocorp.robotframework-lsp",
            Pip("robotframework"),
        ),
        "behave" => (Backend, "", Pip("behave")),
        // JavaScript and web tools.
        "standard" => (FormattingLinting, "", Npm("standard")),
        "xo" => (FormattingLinting, "", Npm("xo")),
        "jest" => (Web, "Orta.vscode-jest", Npm("jest")),
        "mocha" => (Web, "", Npm("mocha")),
        "html-validate" => (Web, "", Npm("html-validate")),
        "dprint" => (FormattingLinting, "dprint.dprint", Npm("dprint")),
        "svelte-check" => (Web, "svelte.svelte-vscode", Npm("svelte-check")),
        "vue-tsc" => (Web, "Vue.volar", Npm("vue-tsc")),
        "npm-audit" => (Infrastructure, "", Manual),
        "madge" => (Web, "", Npm("madge")),
        // JVM tools.
        "spotbugs" => (AndroidJvm, "", Manual),
        "google-java-format" => (AndroidJvm, "", Manual),
        "ktfmt" => (AndroidJvm, "", Manual),
        // Systems, Go, Rust and infrastructure tools.
        "cargo-deny" => (Infrastructure, "", Cargo("cargo-deny --locked")),
        "cargo-audit" => (Systems, "", Cargo("cargo-audit --locked")),
        "cargo-nextest" => (Systems, "", Cargo("cargo-nextest --locked")),
        "golangci-lint" => (
            FormattingLinting,
            "golang.go",
            Go("github.com/golangci/golangci-lint/cmd/golangci-lint@latest"),
        ),
        "staticcheck" => (
            FormattingLinting,
            "golang.go",
            Go("honnef.co/go/tools/cmd/staticcheck@latest"),
        ),
        "gofmt" => (FormattingLinting, "golang.go", Manual),
        "go-vet" => (FormattingLinting, "golang.go", Manual),
        "go-test" => (Backend, "golang.go", Manual),
        "shellcheck" => (
            FormattingLinting,
            "timonwong.shellcheck",
            Winget("koalaman.shellcheck"),
        ),
        "shfmt" => (FormattingLinting, "", Go("mvdan.cc/sh/v3/cmd/shfmt@latest")),
        "clang-tidy" => (
            FormattingLinting,
            "llvm-vs-code-extensions.vscode-clangd",
            Manual,
        ),
        "cpplint" => (FormattingLinting, "", Pip("cpplint")),
        "ctest" => (Systems, "", Manual),
        "checkov" => (Infrastructure, "Bridgecrew.checkov", Pip("checkov")),
        "kube-linter" => (
            Infrastructure,
            "",
            Go("golang.stackrox.io/kube-linter/cmd/kube-linter@latest"),
        ),
        "yamlfmt" => (
            FormattingLinting,
            "",
            Go("github.com/google/yamlfmt/cmd/yamlfmt@latest"),
        ),
        "trufflehog" => (
            Infrastructure,
            "",
            Go("github.com/trufflesecurity/trufflehog/v3@latest"),
        ),
        "semgrep" => (Infrastructure, "semgrep.semgrep", Pip("semgrep")),
        // Documentation, markup and diagram tools.
        "alex" => (Documentation, "", Npm("alex")),
        "textlint" => (Documentation, "taichi.vscode-textlint", Npm("textlint")),
        "asciidoctor" => (
            Documentation,
            "asciidoctor.asciidoctor-vscode",
            Gem("asciidoctor"),
        ),
        "mermaid-cli" => (Documentation, "", Npm("@mermaid-js/mermaid-cli")),
        "graphviz" => (Documentation, "", Manual),
        "d2" => (Documentation, "terrastruct.d2", Manual),
        "mdbook" => (Documentation, "", Cargo("mdbook --locked")),
        "hugo" => (
            Documentation,
            "budparr.language-hugo-vscode",
            Winget("Gohugoio.Hugo"),
        ),
        "chktex" => (Documentation, "James-Yu.latex-workshop", Manual),
        "statix" => (Systems, "", Cargo("statix --locked")),
        // Other language linters, formatters and test runners.
        "php-cs-fixer" => (FormattingLinting, "junstyle.php-cs-fixer", Manual),
        "phpunit" => (Backend, "emallin.phpunit", Manual),
        "rspec" => (Backend, "", Gem("rspec")),
        "hlint" => (FormattingLinting, "haskell.haskell", Manual),
        "ormolu" => (FormattingLinting, "haskell.haskell", Manual),
        "clj-kondo" => (FormattingLinting, "betterthantomorrow.calva", Manual),
        "luacheck" => (FormattingLinting, "sumneko.lua", Manual),
        "stylua" => (
            FormattingLinting,
            "JohnnyMorganz.stylua",
            Cargo("stylua --locked"),
        ),
        "solhint" => (Backend, "", Npm("solhint")),
        "perlcritic" => (FormattingLinting, "", Manual),
        "xmllint" => (FormattingLinting, "redhat.vscode-xml", Manual),
        _ => return None,
    };
    Some(EntryMetadata {
        category,
        vscode_extension,
        verification,
        install,
    })
}

fn expansion_lsp_entries() -> &'static [CatalogEntry] {
    &[
        CatalogEntry { id: "groovy-lsp", name: "Groovy", language: "groovy", server: "groovy-language-server", hint: "Install groovy-language-server from GitHub releases and put it on PATH.", manifest: lsp_manifest!("groovy-lsp", "Groovy", "groovy", "groovy-language-server", "args = []\n", ["groovy", "gradle", "gvy"]) },
        CatalogEntry { id: "d-lsp", name: "D (serve-d)", language: "d", server: "serve-d", hint: "Install serve-d (dub fetch serve-d) and put it on PATH.", manifest: lsp_manifest!("d-lsp", "D (serve-d)", "d", "serve-d", "args = []\n", ["d", "di"]) },
        CatalogEntry { id: "ada-lsp", name: "Ada", language: "ada", server: "ada_language_server", hint: "Install the Ada Language Server (ada_language_server) and put it on PATH.", manifest: lsp_manifest!("ada-lsp", "Ada", "ada", "ada_language_server", "args = []\n", ["adb", "ads", "ada"]) },
        CatalogEntry { id: "nim-lsp", name: "Nim", language: "nim", server: "nimlangserver", hint: "Install nimlangserver (nimble install nimlangserver) and put it on PATH.", manifest: lsp_manifest!("nim-lsp", "Nim", "nim", "nimlangserver", "args = [\"--stdio\"]\n", ["nim", "nims", "nimble"]) },
        CatalogEntry { id: "odin-lsp", name: "Odin", language: "odin", server: "ols", hint: "Install ols (the Odin language server) and put it on PATH.", manifest: lsp_manifest!("odin-lsp", "Odin", "odin", "ols", "args = []\n", ["odin"]) },
        CatalogEntry { id: "dhall-lsp", name: "Dhall", language: "dhall", server: "dhall-lsp-server", hint: "Install dhall-lsp-server (cabal install dhall-lsp-server) and put it on PATH.", manifest: lsp_manifest!("dhall-lsp", "Dhall", "dhall", "dhall-lsp-server", "args = []\n", ["dhall"]) },
        CatalogEntry { id: "racket-lsp", name: "Racket", language: "racket", server: "racket-langserver", hint: "Install racket-langserver (raco pkg install racket-langserver) and put it on PATH.", manifest: lsp_manifest!("racket-lsp", "Racket", "racket", "racket-langserver", "args = []\n", ["rkt", "scrbl"]) },
        CatalogEntry { id: "cairo-lsp", name: "Cairo", language: "cairo", server: "cairo-language-server", hint: "Install cairo-language-server (scarb) and put it on PATH.", manifest: lsp_manifest!("cairo-lsp", "Cairo", "cairo", "cairo-language-server", "args = []\n", ["cairo"]) },
        CatalogEntry { id: "pascal-lsp", name: "Pascal", language: "pascal", server: "pasls", hint: "Install Pascal Language Server (pasls) and put it on PATH.", manifest: lsp_manifest!("pascal-lsp", "Pascal", "pascal", "pasls", "args = []\n", ["pas", "dpr"]) },
        CatalogEntry { id: "puppet-lsp", name: "Puppet", language: "puppet", server: "puppet-languageserver", hint: "Install the Puppet Language Server (puppet-languageserver) and put it on PATH.", manifest: lsp_manifest!("puppet-lsp", "Puppet", "puppet", "puppet-languageserver", "args = [\"--stdio\"]\n", ["pp", "epp"]) },
        CatalogEntry { id: "powershell-lsp", name: "PowerShell", language: "powershell", server: "PowerShellEditorServices", hint: "Install PowerShell Editor Services and put PowerShellEditorServices on PATH.", manifest: lsp_manifest!("powershell-lsp", "PowerShell", "powershell", "PowerShellEditorServices", "args = [\"--startLanguageServer\"]\n", ["ps1", "psm1", "psd1"]) },
        CatalogEntry { id: "starlark-lsp", name: "Starlark / Bazel", language: "starlark", server: "starpls", hint: "Install starpls from GitHub releases and put it on PATH.", manifest: lsp_manifest!("starlark-lsp", "Starlark / Bazel", "starlark", "starpls", "args = [\"lsp\"]\n", ["bzl", "star"]) },
        CatalogEntry { id: "wgsl-lsp", name: "WGSL", language: "wgsl", server: "wgsl_analyzer", hint: "cargo install wgsl_analyzer", manifest: lsp_manifest!("wgsl-lsp", "WGSL", "wgsl", "wgsl_analyzer", "args = []\n", ["wgsl"]) },
        CatalogEntry { id: "haxe-lsp", name: "Haxe", language: "haxe", server: "haxe-language-server", hint: "Install haxe-language-server (haxelib install haxe-language-server) and put it on PATH.", manifest: lsp_manifest!("haxe-lsp", "Haxe", "haxe", "haxe-language-server", "args = []\n", ["hx"]) },
        CatalogEntry { id: "fennel-lsp", name: "Fennel", language: "fennel", server: "fennel-ls", hint: "Install fennel-ls from GitHub releases and put it on PATH.", manifest: lsp_manifest!("fennel-lsp", "Fennel", "fennel", "fennel-ls", "args = []\n", ["fnl"]) },
    ]
}

fn expansion_cli_entries() -> &'static [CatalogEntry] {
    &[
        // Python.
        CatalogEntry { id: "pycodestyle", name: "pycodestyle", language: "python", server: "pycodestyle", hint: "pip install pycodestyle", manifest: tool_manifest!("pycodestyle", "pycodestyle", "pycodestyle", "pycodestyle", "pycodestyle {project}") },
        CatalogEntry { id: "pyflakes", name: "pyflakes", language: "python", server: "pyflakes", hint: "pip install pyflakes", manifest: tool_manifest!("pyflakes", "pyflakes", "pyflakes", "pyflakes", "pyflakes {project}") },
        CatalogEntry { id: "autoflake", name: "autoflake", language: "python", server: "autoflake", hint: "pip install autoflake", manifest: tool_manifest!("autoflake", "autoflake", "autoflake", "autoflake --check", "autoflake --check -r {project}") },
        CatalogEntry { id: "xenon", name: "Xenon", language: "python", server: "xenon", hint: "pip install xenon", manifest: tool_manifest!("xenon", "Xenon", "xenon", "Xenon complexity", "xenon --max-absolute B {project}") },
        CatalogEntry { id: "interrogate", name: "interrogate", language: "python", server: "interrogate", hint: "pip install interrogate", manifest: tool_manifest!("interrogate", "interrogate", "interrogate", "interrogate", "interrogate -q {project}") },
        CatalogEntry { id: "sphinx-build", name: "Sphinx", language: "python", server: "sphinx-build", hint: "pip install sphinx", manifest: tool_manifest!("sphinx-build", "Sphinx", "sphinx-build", "Sphinx build", "sphinx-build -b html {project} {project}/_build/html") },
        CatalogEntry { id: "robot-framework", name: "Robot Framework Runner", language: "robotframework", server: "robot", hint: "pip install robotframework", manifest: tool_manifest!("robot-framework", "Robot Framework Runner", "robot-framework", "Robot tests", "robot {project}") },
        CatalogEntry { id: "behave", name: "Behave", language: "python", server: "behave", hint: "pip install behave", manifest: tool_manifest!("behave", "Behave", "behave", "Behave", "behave {project}") },
        // JavaScript and web.
        CatalogEntry { id: "standard", name: "StandardJS", language: "javascript", server: "standard", hint: "npm install -g standard", manifest: tool_manifest!("standard", "StandardJS", "standard", "StandardJS", "standard {project}") },
        CatalogEntry { id: "xo", name: "XO", language: "javascript", server: "xo", hint: "npm install -g xo", manifest: tool_manifest!("xo", "XO", "xo", "XO", "xo {project}") },
        CatalogEntry { id: "jest", name: "Jest", language: "javascript", server: "jest", hint: "npm install -g jest", manifest: tool_manifest!("jest", "Jest", "jest", "Jest", "jest --rootDir {project}") },
        CatalogEntry { id: "mocha", name: "Mocha", language: "javascript", server: "mocha", hint: "npm install -g mocha", manifest: tool_manifest!("mocha", "Mocha", "mocha", "Mocha", "mocha {project}") },
        CatalogEntry { id: "html-validate", name: "html-validate", language: "html", server: "html-validate", hint: "npm install -g html-validate", manifest: tool_manifest!("html-validate", "html-validate", "html-validate", "html-validate", "html-validate {project}") },
        CatalogEntry { id: "dprint", name: "dprint", language: "typescript", server: "dprint", hint: "npm install -g dprint", manifest: tool_manifest!("dprint", "dprint", "dprint", "dprint check", "dprint check {project}") },
        CatalogEntry { id: "svelte-check", name: "svelte-check", language: "svelte", server: "svelte-check", hint: "npm install -g svelte-check", manifest: tool_manifest!("svelte-check", "svelte-check", "svelte-check", "svelte-check", "svelte-check --workspace {project}") },
        CatalogEntry { id: "vue-tsc", name: "vue-tsc", language: "vue", server: "vue-tsc", hint: "npm install -g vue-tsc", manifest: tool_manifest!("vue-tsc", "vue-tsc", "vue-tsc", "vue-tsc", "vue-tsc --noEmit -p {project}/tsconfig.json") },
        CatalogEntry { id: "npm-audit", name: "npm audit", language: "javascript", server: "npm", hint: "Install Node.js and put npm on PATH.", manifest: tool_manifest!("npm-audit", "npm audit", "npm-audit", "npm audit", "npm audit --prefix {project}") },
        CatalogEntry { id: "madge", name: "Madge", language: "javascript", server: "madge", hint: "npm install -g madge", manifest: tool_manifest!("madge", "Madge", "madge", "Madge circular", "madge --circular {project}") },
        // JVM.
        CatalogEntry { id: "spotbugs", name: "SpotBugs", language: "java", server: "spotbugs", hint: "Install SpotBugs (spotbugs.bat on Windows) and put spotbugs on PATH.", manifest: tool_manifest!("spotbugs", "SpotBugs", "spotbugs", "SpotBugs", "spotbugs -textui {project}") },
        CatalogEntry { id: "google-java-format", name: "google-java-format", language: "java", server: "google-java-format", hint: "Download google-java-format from GitHub releases and put it on PATH.", manifest: tool_manifest!("google-java-format", "google-java-format", "google-java-format", "google-java-format --dry-run", "google-java-format --dry-run {project}") },
        CatalogEntry { id: "ktfmt", name: "ktfmt", language: "kotlin", server: "ktfmt", hint: "Download ktfmt from GitHub releases and put it on PATH.", manifest: tool_manifest!("ktfmt", "ktfmt", "ktfmt", "ktfmt --dry-run", "ktfmt --dry-run {project}") },
        // Systems, Go, Rust and infrastructure.
        CatalogEntry { id: "cargo-deny", name: "cargo deny", language: "rust", server: "cargo", hint: "cargo install cargo-deny --locked", manifest: tool_manifest!("cargo-deny", "cargo deny", "cargo-deny", "cargo deny", "cargo deny check --manifest-path {project}/Cargo.toml") },
        CatalogEntry { id: "cargo-audit", name: "cargo audit", language: "rust", server: "cargo", hint: "cargo install cargo-audit --locked", manifest: tool_manifest!("cargo-audit", "cargo audit", "cargo-audit", "cargo audit", "cargo audit --file {project}/Cargo.lock") },
        CatalogEntry { id: "cargo-nextest", name: "cargo nextest", language: "rust", server: "cargo", hint: "cargo install cargo-nextest --locked", manifest: tool_manifest!("cargo-nextest", "cargo nextest", "cargo-nextest", "cargo nextest", "cargo nextest run --manifest-path {project}/Cargo.toml") },
        CatalogEntry { id: "golangci-lint", name: "golangci-lint", language: "go", server: "golangci-lint", hint: "go install github.com/golangci/golangci-lint/cmd/golangci-lint@latest", manifest: tool_manifest!("golangci-lint", "golangci-lint", "golangci-lint", "golangci-lint", "golangci-lint run {project}/...") },
        CatalogEntry { id: "staticcheck", name: "staticcheck", language: "go", server: "staticcheck", hint: "go install honnef.co/go/tools/cmd/staticcheck@latest", manifest: tool_manifest!("staticcheck", "staticcheck", "staticcheck", "staticcheck", "staticcheck {project}/...") },
        CatalogEntry { id: "gofmt", name: "gofmt", language: "go", server: "gofmt", hint: "Install Go and put gofmt on PATH.", manifest: tool_manifest!("gofmt", "gofmt", "gofmt", "gofmt -l", "gofmt -l {project}") },
        CatalogEntry { id: "go-vet", name: "go vet", language: "go", server: "go", hint: "Install Go and put go on PATH.", manifest: tool_manifest!("go-vet", "go vet", "go-vet", "go vet", "go vet {project}/...") },
        CatalogEntry { id: "go-test", name: "go test", language: "go", server: "go", hint: "Install Go and put go on PATH.", manifest: tool_manifest!("go-test", "go test", "go-test", "go test", "go test {project}/...") },
        CatalogEntry { id: "shellcheck", name: "ShellCheck", language: "shellscript", server: "shellcheck", hint: "Install ShellCheck (winget install koalaman.shellcheck) and put shellcheck on PATH.", manifest: tool_manifest!("shellcheck", "ShellCheck", "shellcheck", "ShellCheck", "shellcheck {project}") },
        CatalogEntry { id: "shfmt", name: "shfmt", language: "shellscript", server: "shfmt", hint: "go install mvdan.cc/sh/v3/cmd/shfmt@latest", manifest: tool_manifest!("shfmt", "shfmt", "shfmt", "shfmt -d", "shfmt -d {project}") },
        CatalogEntry { id: "clang-tidy", name: "clang-tidy", language: "cpp", server: "clang-tidy", hint: "Install LLVM (clang-tidy) and put clang-tidy on PATH.", manifest: tool_manifest!("clang-tidy", "clang-tidy", "clang-tidy", "clang-tidy", "clang-tidy {project}/main.cpp --") },
        CatalogEntry { id: "cpplint", name: "cpplint", language: "cpp", server: "cpplint", hint: "pip install cpplint", manifest: tool_manifest!("cpplint", "cpplint", "cpplint", "cpplint", "cpplint {project}") },
        CatalogEntry { id: "ctest", name: "CTest", language: "cpp", server: "ctest", hint: "Install CMake and put ctest on PATH.", manifest: tool_manifest!("ctest", "CTest", "ctest", "CTest", "ctest --test-dir {project}") },
        CatalogEntry { id: "checkov", name: "Checkov", language: "infrastructure", server: "checkov", hint: "pip install checkov", manifest: tool_manifest!("checkov", "Checkov", "checkov", "Checkov", "checkov -d {project}") },
        CatalogEntry { id: "kube-linter", name: "kube-linter", language: "yaml", server: "kube-linter", hint: "go install golang.stackrox.io/kube-linter/cmd/kube-linter@latest", manifest: tool_manifest!("kube-linter", "kube-linter", "kube-linter", "kube-linter", "kube-linter lint {project}") },
        CatalogEntry { id: "yamlfmt", name: "yamlfmt", language: "yaml", server: "yamlfmt", hint: "go install github.com/google/yamlfmt/cmd/yamlfmt@latest", manifest: tool_manifest!("yamlfmt", "yamlfmt", "yamlfmt", "yamlfmt -lint", "yamlfmt -lint {project}") },
        CatalogEntry { id: "trufflehog", name: "TruffleHog", language: "secrets", server: "trufflehog", hint: "go install github.com/trufflesecurity/trufflehog/v3@latest", manifest: tool_manifest!("trufflehog", "TruffleHog", "trufflehog", "TruffleHog", "trufflehog filesystem {project}") },
        CatalogEntry { id: "semgrep", name: "Semgrep", language: "infrastructure", server: "semgrep", hint: "pip install semgrep", manifest: tool_manifest!("semgrep", "Semgrep", "semgrep", "Semgrep", "semgrep --config auto --quiet {project}") },
        // Documentation, markup and diagrams.
        CatalogEntry { id: "alex", name: "Alex", language: "markdown", server: "alex", hint: "npm install -g alex", manifest: tool_manifest!("alex", "Alex", "alex", "Alex", "alex {project}") },
        CatalogEntry { id: "textlint", name: "textlint", language: "markdown", server: "textlint", hint: "npm install -g textlint", manifest: tool_manifest!("textlint", "textlint", "textlint", "textlint", "textlint {project}") },
        CatalogEntry { id: "asciidoctor", name: "Asciidoctor", language: "asciidoc", server: "asciidoctor", hint: "gem install asciidoctor", manifest: tool_manifest!("asciidoctor", "Asciidoctor", "asciidoctor", "Asciidoctor", "asciidoctor {project}/index.adoc") },
        CatalogEntry { id: "mermaid-cli", name: "Mermaid CLI", language: "mermaid", server: "mmdc", hint: "npm install -g @mermaid-js/mermaid-cli", manifest: tool_manifest!("mermaid-cli", "Mermaid CLI", "mermaid-cli", "Mermaid diagram", "mmdc -i {project}/diagram.mmd -o {project}/diagram.svg") },
        CatalogEntry { id: "graphviz", name: "Graphviz", language: "graphviz", server: "dot", hint: "Install Graphviz and put dot on PATH.", manifest: tool_manifest!("graphviz", "Graphviz", "graphviz", "Graphviz diagram", "dot -Tsvg {project}/graph.dot -o {project}/graph.svg") },
        CatalogEntry { id: "d2", name: "D2", language: "d2", server: "d2", hint: "Install D2 from terrastruct.com and put d2 on PATH.", manifest: tool_manifest!("d2", "D2", "d2", "D2 diagram", "d2 {project}/diagram.d2 {project}/diagram.svg") },
        CatalogEntry { id: "mdbook", name: "mdBook", language: "markdown", server: "mdbook", hint: "cargo install mdbook --locked", manifest: tool_manifest!("mdbook", "mdBook", "mdbook", "mdBook build", "mdbook build {project}") },
        CatalogEntry { id: "hugo", name: "Hugo", language: "markdown", server: "hugo", hint: "winget install Gohugoio.Hugo", manifest: tool_manifest!("hugo", "Hugo", "hugo", "Hugo build", "hugo --source {project}") },
        CatalogEntry { id: "chktex", name: "ChkTeX", language: "latex", server: "chktex", hint: "Install ChkTeX (comes with TeX Live) and put chktex on PATH.", manifest: tool_manifest!("chktex", "ChkTeX", "chktex", "ChkTeX", "chktex -q {project}") },
        CatalogEntry { id: "statix", name: "Statix", language: "nix", server: "statix", hint: "cargo install statix --locked", manifest: tool_manifest!("statix", "Statix", "statix", "Statix", "statix check {project}") },
        // Other language linters, formatters and test runners.
        CatalogEntry { id: "php-cs-fixer", name: "PHP CS Fixer", language: "php", server: "php-cs-fixer", hint: "Install PHP CS Fixer (php-cs-fixer.phar) and put php-cs-fixer on PATH.", manifest: tool_manifest!("php-cs-fixer", "PHP CS Fixer", "php-cs-fixer", "PHP CS Fixer --dry-run", "php-cs-fixer fix --dry-run --diff {project}") },
        CatalogEntry { id: "phpunit", name: "PHPUnit", language: "php", server: "phpunit", hint: "Install PHPUnit and put phpunit on PATH.", manifest: tool_manifest!("phpunit", "PHPUnit", "phpunit", "PHPUnit", "phpunit {project}") },
        CatalogEntry { id: "rspec", name: "RSpec", language: "ruby", server: "rspec", hint: "gem install rspec", manifest: tool_manifest!("rspec", "RSpec", "rspec", "RSpec", "rspec {project}") },
        CatalogEntry { id: "hlint", name: "HLint", language: "haskell", server: "hlint", hint: "Install HLint (cabal install hlint) and put hlint on PATH.", manifest: tool_manifest!("hlint", "HLint", "hlint", "HLint", "hlint {project}") },
        CatalogEntry { id: "ormolu", name: "Ormolu", language: "haskell", server: "ormolu", hint: "Install Ormolu (cabal install ormolu) and put ormolu on PATH.", manifest: tool_manifest!("ormolu", "Ormolu", "ormolu", "Ormolu --mode check", "ormolu --mode check {project}") },
        CatalogEntry { id: "clj-kondo", name: "clj-kondo", language: "clojure", server: "clj-kondo", hint: "Install clj-kondo from GitHub releases and put it on PATH.", manifest: tool_manifest!("clj-kondo", "clj-kondo", "clj-kondo", "clj-kondo", "clj-kondo --lint {project}") },
        CatalogEntry { id: "luacheck", name: "Luacheck", language: "lua", server: "luacheck", hint: "Install Luacheck (luarocks install luacheck) and put luacheck on PATH.", manifest: tool_manifest!("luacheck", "Luacheck", "luacheck", "Luacheck", "luacheck {project}") },
        CatalogEntry { id: "stylua", name: "StyLua", language: "lua", server: "stylua", hint: "cargo install stylua --locked", manifest: tool_manifest!("stylua", "StyLua", "stylua", "StyLua --check", "stylua --check {project}") },
        CatalogEntry { id: "solhint", name: "Solhint", language: "solidity", server: "solhint", hint: "npm install -g solhint", manifest: tool_manifest!("solhint", "Solhint", "solhint", "Solhint", "solhint {project}") },
        CatalogEntry { id: "perlcritic", name: "Perl::Critic", language: "perl", server: "perlcritic", hint: "Install Perl::Critic (cpanm Perl::Critic) and put perlcritic on PATH.", manifest: tool_manifest!("perlcritic", "Perl::Critic", "perlcritic", "perlcritic", "perlcritic {project}") },
        CatalogEntry { id: "xmllint", name: "xmllint", language: "xml", server: "xmllint", hint: "Install libxml2 (xmllint) and put xmllint on PATH.", manifest: tool_manifest!("xmllint", "xmllint", "xmllint", "xmllint --noout", "xmllint --noout {project}") },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugincatalog;
    use std::collections::HashSet;

    #[test]
    fn catalog_reaches_100_entries_with_metadata() {
        assert!(
            plugincatalog::entries().len() >= 100,
            "catalog has {} entries",
            plugincatalog::entries().len()
        );
        let mut ids = HashSet::new();
        for entry in plugincatalog::entries() {
            assert!(ids.insert(entry.id), "duplicate id {}", entry.id);
            let meta = metadata(entry.id).unwrap_or_else(|| panic!("{} has no metadata", entry.id));
            assert!(!meta.category.label().is_empty());
            if let Some(command) = meta.install.command() {
                assert!(!command.program.is_empty());
                assert!(command.display.starts_with(&command.program));
            }
            if !meta.vscode_extension.is_empty() {
                assert!(!entry.name.is_empty());
            }
        }
    }

    #[test]
    fn only_real_run_entries_are_marked_server_verified() {
        let verified: Vec<&str> = plugincatalog::entries()
            .iter()
            .filter(|entry| {
                metadata(entry.id).is_some_and(|meta| meta.verification.is_server_verified())
            })
            .map(|entry| entry.id)
            .collect();
        assert!(verified.len() >= 55, "{verified:?}");
        for id in &verified {
            let meta = metadata(id).unwrap();
            assert!(!meta.verification.capabilities().is_empty(), "{id}");
            let label = meta.verification.label();
            assert!(
                label.contains("2026-12-24")
                    || label.contains("2026-12-27")
                    || label.contains("2026-12-29")
                    || label.contains("2026-12-30")
                    || label.contains("2026-12-31")
                    || label.contains("2027-01-01"),
                "{id}: {label}"
            );
        }
        // An entry outside the native shared bundles keeps its unverified state.
        assert!(metadata("checkov").unwrap().verification == Verification::ManifestOnly);
        // Every id with a generated native manifest reports the native evidence.
        let native: Vec<&str> = plugincatalog::entries()
            .iter()
            .filter(|entry| super::native_manifest(entry.id).is_some())
            .map(|entry| entry.id)
            .collect();
        assert_eq!(native.len(), 100, "{native:?}");
        for id in native {
            let meta = metadata(id).unwrap();
            assert!(
                matches!(
                    meta.verification,
                    Verification::Server {
                        date: "2026-12-30",
                        ..
                    }
                ),
                "{id}: {:?}",
                meta.verification
            );
        }
    }

    #[test]
    fn guided_install_commands_use_verified_distribution_methods() {
        let npm = InstallMethod::Npm("typescript typescript-language-server")
            .command()
            .unwrap();
        assert_eq!(npm.program, "npm");
        assert_eq!(
            npm.args,
            vec!["install", "-g", "typescript", "typescript-language-server"]
        );
        let winget = InstallMethod::Winget("DenoLand.Deno").command().unwrap();
        assert_eq!(winget.program, "winget");
        assert!(winget.args.contains(&"DenoLand.Deno".to_string()));
        assert!(InstallMethod::Dotnet("fsautocomplete")
            .command()
            .unwrap()
            .args
            .contains(&"--global".to_string()));
        assert!(InstallMethod::Manual.command().is_none());
        assert_eq!(InstallMethod::Pip("ruff").toolchain_program(), Some("pip"));
        assert_eq!(InstallMethod::Manual.toolchain_program(), None);
    }

    #[test]
    fn vscode_extensions_map_to_catalog_plugins() {
        assert_eq!(
            plugin_for_vscode_extension("redhat.java").map(|entry| entry.id),
            Some("java-lsp")
        );
        assert_eq!(
            plugin_for_vscode_extension("dbaeumer.vscode-eslint").map(|entry| entry.id),
            Some("eslint")
        );
        assert_eq!(
            plugin_for_vscode_extension("MS-PYTHON.PYTHON").map(|entry| entry.id),
            Some("python-lsp")
        );
        assert!(plugin_for_vscode_extension("unknown.extension").is_none());
        assert!(plugin_for_vscode_extension("").is_none());
    }

    #[test]
    fn setup_state_separates_manifest_server_and_toolchain() {
        let missing_manual = plugincatalog::CatalogEntry {
            id: "xml-lsp",
            name: "XML",
            language: "xml",
            server: "rstudio-missing-server-xyz",
            hint: "manual",
            manifest: "",
        };
        assert_eq!(
            setup_state(&missing_manual, false, false, false),
            SetupState::NotInstalled
        );
        assert_eq!(
            setup_state(&missing_manual, true, true, false),
            SetupState::Disabled
        );
        assert_eq!(
            setup_state(&missing_manual, true, false, false),
            SetupState::InstalledServerMissing
        );
        let label = SetupState::ToolchainMissing("npm").label();
        assert!(label.contains("manifest installed"), "{label}");
        assert!(label.contains("toolchain 'npm' missing"), "{label}");
        assert!(SetupState::Ready.is_ready());
        assert!(!SetupState::ServerPresent.is_ready());
        assert!(SetupState::ServerPresent.manifest_installed());
        assert_eq!(SetupState::ServerPresent.toolchain_missing(), None);
        assert_eq!(
            SetupState::ToolchainMissing("pip").toolchain_missing(),
            Some("pip")
        );
    }
}
