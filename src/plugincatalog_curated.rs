//! Curated 100-entry Marketplace expansion (entries 203..=302).
//!
//! Organized into four 25-entry batches covering the ten target ecosystem
//! categories. Every entry honestly declares its real integration model:
//! external CLI/tool window, language server, or theme/icon package. Nothing
//! here fakes a native implementation or claims unverified upstream parity.

use crate::plugincatalog::CatalogEntry;
use crate::plugincatalog_data::{Category, EntryMetadata, InstallMethod, Verification};

macro_rules! lsp_curated {
    ($id:literal, $name:literal, $lang:literal, $cmd:literal, $args:literal, $cat:literal, [$($ext:literal),+ $(,)?]) => {
        concat!(
            "id = \"", $id, "\"\n",
            "name = \"", $name, "\"\n",
            "version = \"0.1.0\"\n",
            "api = 305\n",
            "category = \"", $cat, "\"\n",
            "platforms = [\"windows\", \"linux\", \"macos\"]\n",
            "capabilities = [\"spawn\", \"project-read\", \"project-write\"]\n\n",
            "[contributes.lsp.", $lang, "]\n",
            "command = \"", $cmd, "\"\n",
            $args,
            "\n[contributes.filetypes]\n",
            $( $ext, " = \"", $lang, "\"\n", )+
        )
    };
}

macro_rules! tool_curated {
    ($id:literal, $name:literal, $key:literal, $label:literal, $cmd:literal, $cat:literal) => {
        concat!(
            "id = \"", $id, "\"\n",
            "name = \"", $name, "\"\n",
            "version = \"0.1.0\"\n",
            "api = 305\n",
            "category = \"", $cat, "\"\n",
            "platforms = [\"windows\", \"linux\", \"macos\"]\n",
            "capabilities = [\"spawn\", \"project-read\", \"project-write\"]\n\n",
            "[contributes.toolwindows.", $key, "]\n",
            "label = \"", $label, "\"\n",
            "command = \"", $cmd, "\"\n",
            "requires = [\"project\"]\n"
        )
    };
}

macro_rules! theme_curated {
    ($id:literal, $name:literal, $key:literal, $mode:literal, $accent:literal, $bg:literal, $panel:literal, $text:literal) => {
        concat!(
            "id = \"", $id, "\"\n",
            "name = \"", $name, "\"\n",
            "version = \"1.0.0\"\n",
            "api = 305\n",
            "category = \"Themes & Customization\"\n",
            "description = \"", $name, " color palette contribution for Rust Studio.\"\n",
            "platforms = [\"windows\", \"linux\", \"macos\"]\n",
            "capabilities = []\n\n",
            "[contributes.themes.", $key, "]\n",
            "label = \"", $name, "\"\n",
            "mode = \"", $mode, "\"\n",
            "accent = \"", $accent, "\"\n",
            "background = \"", $bg, "\"\n",
            "panel = \"", $panel, "\"\n",
            "text = \"", $text, "\"\n"
        )
    };
}

macro_rules! icons_curated {
    ($id:literal, $name:literal, $key:literal, $style:literal) => {
        concat!(
            "id = \"", $id, "\"\n",
            "name = \"", $name, "\"\n",
            "version = \"1.0.0\"\n",
            "api = 305\n",
            "category = \"Themes & Customization\"\n",
            "description = \"", $name, " icon pack metadata for Rust Studio.\"\n",
            "platforms = [\"windows\", \"linux\", \"macos\"]\n",
            "capabilities = []\n\n",
            "[contributes.icons.", $key, "]\n",
            "label = \"", $name, "\"\n",
            "style = \"", $style, "\"\n"
        )
    };
}

/// All 100 curated entries across four batches of 25.
pub fn curated_entries() -> &'static [CatalogEntry] {
    static ALL: std::sync::OnceLock<Vec<CatalogEntry>> = std::sync::OnceLock::new();
    ALL.get_or_init(|| {
        let mut all = Vec::with_capacity(100);
        all.extend_from_slice(batch_1());
        all.extend_from_slice(batch_2());
        all.extend_from_slice(batch_3());
        all.extend_from_slice(batch_4());
        all
    })
}

/// Metadata for all 100 curated entries.
pub fn curated_metadata(id: &str) -> Option<EntryMetadata> {
    use Category::*;
    use InstallMethod::*;
    let (category, vscode_extension, install) = match id {
        // Batch 1: AI coding (10)
        "claude-code-cli" => (AiCoding, "anthropic.claude-code", Npm("@anthropic-ai/claude-code")),
        "codex-cli" => (AiCoding, "openai.chatgpt", Npm("@openai/codex")),
        "gemini-cli" => (AiCoding, "google.geminicodeassist", Npm("@google/gemini-cli")),
        "aider-ai" => (AiCoding, "", Pip("aider-chat")),
        "continue-dev" => (AiCoding, "continue.continue", Npm("@continuedev/cli")),
        "ollama-local" => (AiCoding, "", Winget("Ollama.Ollama")),
        "llm-cli" => (AiCoding, "", Pip("llm")),
        "fabric-ai" => (AiCoding, "", Go("github.com/danielmiessler/fabric/cmd/fabric@latest")),
        "goose-ai" => (AiCoding, "", Manual),
        "opencode-cli" => (AiCoding, "", Npm("opencode-ai")),
        // Batch 1: Web & Frontend (15)
        "tailwindcss-lsp" => (Web, "bradlc.vscode-tailwindcss", Npm("@tailwindcss/language-server")),
        "emmet-lsp" => (Web, "", Npm("emmet-ls")),
        "esbuild-cli" => (Web, "", Npm("esbuild")),
        "vite-cli" => (Web, "antfu.vite", Npm("vite")),
        "webpack-cli" => (Web, "", Npm("webpack-cli")),
        "rollup-cli" => (Web, "", Npm("rollup")),
        "postcss-cli" => (Web, "csstools.postcss", Npm("postcss-cli")),
        "sass-compiler" => (Web, "glenn2223.live-sass", Npm("sass")),
        "knip-checker" => (Web, "", Npm("knip")),
        "lightningcss-cli" => (Web, "", Npm("lightningcss-cli")),
        "oxfmt-cli" => (Web, "", Npm("oxfmt")),
        "storybook-cli" => (Web, "", Npm("storybook")),
        "angular-cli" => (Web, "angular.ng-template", Npm("@angular/cli")),
        "nextjs-cli" => (Web, "", Npm("next")),
        "nuxt-cli" => (Web, "nuxt.mdc", Npm("nuxi")),
        // Batch 2: Backend (10)
        "uvicorn-cli" => (Backend, "", Pip("uvicorn")),
        "fastapi-cli" => (Backend, "", Pip("fastapi-cli")),
        "poetry-cli" => (Backend, "", Pip("poetry")),
        "uv-python" => (Backend, "", Pip("uv")),
        "maven-cli" => (Backend, "vscjava.vscode-maven", Manual),
        "spring-boot-cli" => (Backend, "vmware.vscode-spring-boot", Manual),
        "air-go-reload" => (Backend, "", Go("github.com/air-verse/air@latest")),
        "grpcurl-cli" => (Backend, "", Go("github.com/fullstorydev/grpcurl/cmd/grpcurl@latest")),
        "bruno-cli" => (Backend, "bruno-api-client.bruno", Npm("@usebruno/cli")),
        "httpie-cli" => (Backend, "", Pip("httpie")),
        // Batch 2: Databases (10)
        "sqlite3-cli" => (Databases, "alexcvzz.vscode-sqlite", Winget("SQLite.SQLite")),
        "psql-client" => (Databases, "ckolkman.vscode-postgres", Manual),
        "mysql-client" => (Databases, "cweijan.vscode-mysql-client2", Manual),
        "redis-cli" => (Databases, "", Manual),
        "mongosh-cli" => (Databases, "mongodb.mongodb-vscode", Winget("MongoDB.Shell")),
        "duckdb-cli" => (Databases, "", Winget("DuckDB.cli")),
        "sqlc-gen" => (Databases, "", Go("github.com/sqlc-dev/sqlc/cmd/sqlc@latest")),
        "atlas-db" => (Databases, "", Manual),
        "flyway-cli" => (Databases, "", Manual),
        "liquibase-cli" => (Databases, "", Manual),
        // Batch 2+3: Git & Collaboration (8)
        "lazygit-cli" => (GitCollaboration, "", Go("github.com/jesseduffield/lazygit@latest")),
        "delta-diff" => (GitCollaboration, "", Cargo("git-delta")),
        "gh-cli" => (GitCollaboration, "github.vscode-pull-request-github", Winget("GitHub.cli")),
        "glab-cli" => (GitCollaboration, "gitlab.gitlab-workflow", Winget("GLab.GLab")),
        "git-cliff" => (GitCollaboration, "", Cargo("git-cliff")),
        "commitizen-cli" => (GitCollaboration, "", Pip("commitizen")),
        "pre-commit-cli" => (GitCollaboration, "", Pip("pre-commit")),
        "lefthook-cli" => (GitCollaboration, "", Go("github.com/evilmartians/lefthook@latest")),
        // Batch 3: Testing (12)
        "playwright-cli" => (Testing, "ms-playwright.playwright", Npm("@playwright/test")),
        "cypress-cli" => (Testing, "", Npm("cypress")),
        "k6-load" => (Testing, "", Winget("GrafanaLabs.k6")),
        "newman-cli" => (Testing, "", Npm("newman")),
        "hurl-cli" => (Testing, "", Cargo("hurl")),
        "venom-tests" => (Testing, "", Manual),
        "cargo-tarpaulin" => (Testing, "", Cargo("cargo-tarpaulin")),
        "cargo-llvm-cov" => (Testing, "", Cargo("cargo-llvm-cov")),
        "coverage-py" => (Testing, "", Pip("coverage")),
        "hypothesis-py" => (Testing, "", Pip("hypothesis")),
        "maestro-mobile" => (Testing, "", Manual),
        "appium-cli" => (Testing, "", Npm("appium")),
        // Batch 3: Android & Mobile (10)
        "adb-wireless" => (AndroidJvm, "", Manual),
        "bundletool-cli" => (AndroidJvm, "", Manual),
        "jadx-decompiler" => (AndroidJvm, "", Manual),
        "apktool-cli" => (AndroidJvm, "", Manual),
        "scrcpy-mirror" => (AndroidJvm, "", Winget("Genymobile.scrcpy")),
        "gradle-profiler" => (AndroidJvm, "", Manual),
        "r8-retrace" => (AndroidJvm, "", Manual),
        "aapt2-inspector" => (AndroidJvm, "", Manual),
        "fastlane-mobile" => (AndroidJvm, "", Gem("fastlane")),
        "detox-mobile" => (AndroidJvm, "", Npm("detox-cli")),
        // Batch 4: Build & Productivity (10)
        "just-runner" => (BuildProductivity, "skellock.just", Cargo("just")),
        "task-runner" => (BuildProductivity, "task.vscode-task", Go("github.com/go-task/task/v3/cmd/task@latest")),
        "mise-env" => (BuildProductivity, "", Cargo("mise")),
        "direnv-cli" => (BuildProductivity, "mkhl.direnv", Winget("direnv.direnv")),
        "watchexec-cli" => (BuildProductivity, "", Cargo("watchexec-cli")),
        "ripgrep-search" => (BuildProductivity, "", Cargo("ripgrep")),
        "fd-find" => (BuildProductivity, "", Cargo("fd-find")),
        "hyperfine-bench" => (BuildProductivity, "", Cargo("hyperfine")),
        "tokei-stats" => (BuildProductivity, "", Cargo("tokei")),
        "yq-yaml" => (BuildProductivity, "", Go("github.com/mikefarah/yq/v4@latest")),
        // Batch 4: Themes & Customization (10)
        "theme-one-dark-pro" => (ThemesCustomization, "zhuangtongfa.material-theme", Manual),
        "theme-tokyo-night" => (ThemesCustomization, "enkia.tokyo-night", Manual),
        "theme-catppuccin-mocha" => (ThemesCustomization, "catppuccin.catppuccin-vsc", Manual),
        "theme-dracula" => (ThemesCustomization, "dracula-theme.theme-dracula", Manual),
        "theme-nord" => (ThemesCustomization, "arcticicestudio.nord-visual-studio-code", Manual),
        "theme-gruvbox-dark" => (ThemesCustomization, "jdinhlife.gruvbox", Manual),
        "theme-github-light" => (ThemesCustomization, "github.github-vscode-theme", Manual),
        "theme-solarized-light" => (ThemesCustomization, "", Manual),
        "icons-material-outline" => (ThemesCustomization, "pkief.material-icon-theme", Manual),
        "icons-jetbrains-compact" => (ThemesCustomization, "vscode-icons-team.vscode-icons", Manual),
        // Batch 4: Documentation & Visualization (5)
        "pandoc-cli" => (Documentation, "chrischinchilla.vscode-pandoc", Winget("JohnMacFarlane.Pandoc")),
        "marp-cli" => (Documentation, "marp-team.marp-vscode", Npm("@marp-team/marp-cli")),
        "typst-cli" => (Documentation, "", Cargo("typst-cli")),
        "swagger-cli" => (Documentation, "42crunch.vscode-openapi", Npm("@redocly/cli")),
        "docusaurus-cli" => (Documentation, "", Npm("@docusaurus/core")),
        _ => return None,
    };
    Some(EntryMetadata {
        category,
        vscode_extension,
        verification: Verification::ManifestOnly,
        install,
    })
}

/// Batch 1: 10 AI coding integrations + 15 web/frontend tools.
pub fn batch_1() -> &'static [CatalogEntry] {
    &[
        CatalogEntry { id: "claude-code-cli", name: "Claude Code CLI", language: "ai", server: "claude", hint: "npm install -g @anthropic-ai/claude-code", manifest: tool_curated!("claude-code-cli", "Claude Code CLI", "claude_code", "Claude Code", "claude --project {project}", "AI Coding") },
        CatalogEntry { id: "codex-cli", name: "OpenAI Codex CLI", language: "ai", server: "codex", hint: "npm install -g @openai/codex", manifest: tool_curated!("codex-cli", "OpenAI Codex CLI", "codex_cli", "Codex CLI", "codex --cd {project}", "AI Coding") },
        CatalogEntry { id: "gemini-cli", name: "Gemini CLI", language: "ai", server: "gemini", hint: "npm install -g @google/gemini-cli", manifest: tool_curated!("gemini-cli", "Gemini CLI", "gemini_cli", "Gemini CLI", "gemini {project}", "AI Coding") },
        CatalogEntry { id: "aider-ai", name: "Aider", language: "ai", server: "aider", hint: "pip install aider-chat", manifest: tool_curated!("aider-ai", "Aider", "aider_ai", "Aider", "aider --read {project}", "AI Coding") },
        CatalogEntry { id: "continue-dev", name: "Continue CLI", language: "ai", server: "cn", hint: "npm install -g @continuedev/cli", manifest: tool_curated!("continue-dev", "Continue CLI", "continue_dev", "Continue", "cn {project}", "AI Coding") },
        CatalogEntry { id: "ollama-local", name: "Ollama Local LLM", language: "ai", server: "ollama", hint: "winget install Ollama.Ollama", manifest: tool_curated!("ollama-local", "Ollama Local LLM", "ollama_local", "Ollama Models", "ollama list", "AI Coding") },
        CatalogEntry { id: "llm-cli", name: "LLM CLI", language: "ai", server: "llm", hint: "pip install llm", manifest: tool_curated!("llm-cli", "LLM CLI", "llm_cli", "LLM Models", "llm models", "AI Coding") },
        CatalogEntry { id: "fabric-ai", name: "Fabric AI Patterns", language: "ai", server: "fabric", hint: "go install github.com/danielmiessler/fabric/cmd/fabric@latest", manifest: tool_curated!("fabric-ai", "Fabric AI Patterns", "fabric_ai", "Fabric Patterns", "fabric --listpatterns", "AI Coding") },
        CatalogEntry { id: "goose-ai", name: "Goose AI Agent", language: "ai", server: "goose", hint: "Install Goose CLI from GitHub releases and put goose on PATH.", manifest: tool_curated!("goose-ai", "Goose AI Agent", "goose_ai", "Goose Agent", "goose info", "AI Coding") },
        CatalogEntry { id: "opencode-cli", name: "OpenCode CLI", language: "ai", server: "opencode", hint: "npm install -g opencode-ai", manifest: tool_curated!("opencode-cli", "OpenCode CLI", "opencode_cli", "OpenCode", "opencode {project}", "AI Coding") },

        CatalogEntry { id: "tailwindcss-lsp", name: "Tailwind CSS IntelliSense", language: "tailwindcss", server: "tailwindcss-language-server", hint: "npm install -g @tailwindcss/language-server", manifest: lsp_curated!("tailwindcss-lsp", "Tailwind CSS IntelliSense", "tailwindcss", "tailwindcss-language-server", "args = [\"--stdio\"]\n", "Web & Frontend", ["tailwind"]) },
        CatalogEntry { id: "emmet-lsp", name: "Emmet Language Server", language: "emmet", server: "emmet-ls", hint: "npm install -g emmet-ls", manifest: lsp_curated!("emmet-lsp", "Emmet Language Server", "emmet", "emmet-ls", "args = [\"--stdio\"]\n", "Web & Frontend", ["emmet"]) },
        CatalogEntry { id: "esbuild-cli", name: "esbuild", language: "javascript", server: "esbuild", hint: "npm install -g esbuild", manifest: tool_curated!("esbuild-cli", "esbuild", "esbuild_cli", "esbuild", "esbuild --version", "Web & Frontend") },
        CatalogEntry { id: "vite-cli", name: "Vite", language: "javascript", server: "vite", hint: "npm install -g vite", manifest: tool_curated!("vite-cli", "Vite", "vite_cli", "Vite Build", "vite build {project}", "Web & Frontend") },
        CatalogEntry { id: "webpack-cli", name: "webpack CLI", language: "javascript", server: "webpack", hint: "npm install -g webpack-cli", manifest: tool_curated!("webpack-cli", "webpack CLI", "webpack_cli", "webpack", "webpack --mode production", "Web & Frontend") },
        CatalogEntry { id: "rollup-cli", name: "Rollup", language: "javascript", server: "rollup", hint: "npm install -g rollup", manifest: tool_curated!("rollup-cli", "Rollup", "rollup_cli", "Rollup", "rollup -c", "Web & Frontend") },
        CatalogEntry { id: "postcss-cli", name: "PostCSS CLI", language: "css", server: "postcss", hint: "npm install -g postcss-cli", manifest: tool_curated!("postcss-cli", "PostCSS CLI", "postcss_cli", "PostCSS", "postcss --version", "Web & Frontend") },
        CatalogEntry { id: "sass-compiler", name: "Dart Sass", language: "scss", server: "sass", hint: "npm install -g sass", manifest: tool_curated!("sass-compiler", "Dart Sass", "sass_compiler", "Sass Compile", "sass --version", "Web & Frontend") },
        CatalogEntry { id: "knip-checker", name: "Knip Unused Exports", language: "typescript", server: "knip", hint: "npm install -g knip", manifest: tool_curated!("knip-checker", "Knip Unused Exports", "knip_checker", "Knip Check", "knip --directory {project}", "Web & Frontend") },
        CatalogEntry { id: "lightningcss-cli", name: "Lightning CSS", language: "css", server: "lightningcss", hint: "npm install -g lightningcss-cli", manifest: tool_curated!("lightningcss-cli", "Lightning CSS", "lightningcss_cli", "Lightning CSS", "lightningcss --version", "Web & Frontend") },
        CatalogEntry { id: "oxfmt-cli", name: "Oxfmt", language: "typescript", server: "oxfmt", hint: "npm install -g oxfmt", manifest: tool_curated!("oxfmt-cli", "Oxfmt", "oxfmt_cli", "Oxfmt Check", "oxfmt --check {project}", "Web & Frontend") },
        CatalogEntry { id: "storybook-cli", name: "Storybook", language: "typescript", server: "storybook", hint: "npm install -g storybook", manifest: tool_curated!("storybook-cli", "Storybook", "storybook_cli", "Storybook", "storybook info", "Web & Frontend") },
        CatalogEntry { id: "angular-cli", name: "Angular CLI", language: "typescript", server: "ng", hint: "npm install -g @angular/cli", manifest: tool_curated!("angular-cli", "Angular CLI", "angular_cli", "Angular Version", "ng version", "Web & Frontend") },
        CatalogEntry { id: "nextjs-cli", name: "Next.js CLI", language: "typescript", server: "next", hint: "npm install -g next", manifest: tool_curated!("nextjs-cli", "Next.js CLI", "nextjs_cli", "Next.js Build", "next build {project}", "Web & Frontend") },
        CatalogEntry { id: "nuxt-cli", name: "Nuxt CLI", language: "vue", server: "nuxi", hint: "npm install -g nuxi", manifest: tool_curated!("nuxt-cli", "Nuxt CLI", "nuxt_cli", "Nuxt Build", "nuxi build {project}", "Web & Frontend") },
    ]
}

/// Batch 2: 10 backend tools + 10 database tools + 5 Git/collaboration tools.
pub fn batch_2() -> &'static [CatalogEntry] {
    &[
        CatalogEntry { id: "uvicorn-cli", name: "Uvicorn ASGI Server", language: "python", server: "uvicorn", hint: "pip install uvicorn", manifest: tool_curated!("uvicorn-cli", "Uvicorn ASGI Server", "uvicorn_cli", "Uvicorn", "uvicorn --version", "Backend & Languages") },
        CatalogEntry { id: "fastapi-cli", name: "FastAPI CLI", language: "python", server: "fastapi", hint: "pip install fastapi-cli", manifest: tool_curated!("fastapi-cli", "FastAPI CLI", "fastapi_cli", "FastAPI", "fastapi --version", "Backend & Languages") },
        CatalogEntry { id: "poetry-cli", name: "Poetry", language: "python", server: "poetry", hint: "pip install poetry", manifest: tool_curated!("poetry-cli", "Poetry", "poetry_cli", "Poetry Check", "poetry check --directory {project}", "Backend & Languages") },
        CatalogEntry { id: "uv-python", name: "uv Python Manager", language: "python", server: "uv", hint: "pip install uv", manifest: tool_curated!("uv-python", "uv Python Manager", "uv_python", "uv Sync", "uv pip list", "Backend & Languages") },
        CatalogEntry { id: "maven-cli", name: "Apache Maven", language: "java", server: "mvn", hint: "Install Apache Maven and put mvn on PATH.", manifest: tool_curated!("maven-cli", "Apache Maven", "maven_cli", "Maven Verify", "mvn -f {project}/pom.xml validate", "Backend & Languages") },
        CatalogEntry { id: "spring-boot-cli", name: "Spring Boot CLI", language: "java", server: "spring", hint: "Install Spring Boot CLI and put spring on PATH.", manifest: tool_curated!("spring-boot-cli", "Spring Boot CLI", "spring_boot_cli", "Spring CLI", "spring --version", "Backend & Languages") },
        CatalogEntry { id: "air-go-reload", name: "Air Live Reload", language: "go", server: "air", hint: "go install github.com/air-verse/air@latest", manifest: tool_curated!("air-go-reload", "Air Live Reload", "air_go_reload", "Air", "air -v", "Backend & Languages") },
        CatalogEntry { id: "grpcurl-cli", name: "gRPCurl", language: "proto", server: "grpcurl", hint: "go install github.com/fullstorydev/grpcurl/cmd/grpcurl@latest", manifest: tool_curated!("grpcurl-cli", "gRPCurl", "grpcurl_cli", "gRPCurl", "grpcurl --version", "Backend & Languages") },
        CatalogEntry { id: "bruno-cli", name: "Bruno API CLI", language: "http", server: "bru", hint: "npm install -g @usebruno/cli", manifest: tool_curated!("bruno-cli", "Bruno API CLI", "bruno_cli", "Bruno Run", "bru --version", "Backend & Languages") },
        CatalogEntry { id: "httpie-cli", name: "HTTPie", language: "http", server: "http", hint: "pip install httpie", manifest: tool_curated!("httpie-cli", "HTTPie", "httpie_cli", "HTTPie", "http --version", "Backend & Languages") },

        CatalogEntry { id: "sqlite3-cli", name: "SQLite CLI", language: "sql", server: "sqlite3", hint: "winget install SQLite.SQLite", manifest: tool_curated!("sqlite3-cli", "SQLite CLI", "sqlite3_cli", "SQLite CLI", "sqlite3 --version", "Databases") },
        CatalogEntry { id: "psql-client", name: "PostgreSQL psql", language: "sql", server: "psql", hint: "Install PostgreSQL client tools and put psql on PATH.", manifest: tool_curated!("psql-client", "PostgreSQL psql", "psql_client", "psql", "psql --version", "Databases") },
        CatalogEntry { id: "mysql-client", name: "MySQL Client", language: "sql", server: "mysql", hint: "Install MySQL client tools and put mysql on PATH.", manifest: tool_curated!("mysql-client", "MySQL Client", "mysql_client", "MySQL", "mysql --version", "Databases") },
        CatalogEntry { id: "redis-cli", name: "Redis CLI", language: "redis", server: "redis-cli", hint: "Install Redis tools and put redis-cli on PATH.", manifest: tool_curated!("redis-cli", "Redis CLI", "redis_cli", "Redis CLI", "redis-cli --version", "Databases") },
        CatalogEntry { id: "mongosh-cli", name: "MongoDB Shell", language: "mongodb", server: "mongosh", hint: "winget install MongoDB.Shell", manifest: tool_curated!("mongosh-cli", "MongoDB Shell", "mongosh_cli", "mongosh", "mongosh --version", "Databases") },
        CatalogEntry { id: "duckdb-cli", name: "DuckDB CLI", language: "sql", server: "duckdb", hint: "winget install DuckDB.cli", manifest: tool_curated!("duckdb-cli", "DuckDB CLI", "duckdb_cli", "DuckDB", "duckdb --version", "Databases") },
        CatalogEntry { id: "sqlc-gen", name: "sqlc SQL Compiler", language: "sql", server: "sqlc", hint: "go install github.com/sqlc-dev/sqlc/cmd/sqlc@latest", manifest: tool_curated!("sqlc-gen", "sqlc SQL Compiler", "sqlc_gen", "sqlc", "sqlc version", "Databases") },
        CatalogEntry { id: "atlas-db", name: "Atlas Schema Manager", language: "sql", server: "atlas", hint: "Install Atlas CLI from atlasgo.io and put atlas on PATH.", manifest: tool_curated!("atlas-db", "Atlas Schema Manager", "atlas_db", "Atlas", "atlas version", "Databases") },
        CatalogEntry { id: "flyway-cli", name: "Flyway Migrations", language: "sql", server: "flyway", hint: "Install Flyway CLI and put flyway on PATH.", manifest: tool_curated!("flyway-cli", "Flyway Migrations", "flyway_cli", "Flyway", "flyway -v", "Databases") },
        CatalogEntry { id: "liquibase-cli", name: "Liquibase Migrations", language: "sql", server: "liquibase", hint: "Install Liquibase CLI and put liquibase on PATH.", manifest: tool_curated!("liquibase-cli", "Liquibase Migrations", "liquibase_cli", "Liquibase", "liquibase --version", "Databases") },

        CatalogEntry { id: "lazygit-cli", name: "Lazygit", language: "git", server: "lazygit", hint: "go install github.com/jesseduffield/lazygit@latest", manifest: tool_curated!("lazygit-cli", "Lazygit", "lazygit_cli", "Lazygit", "lazygit --version", "Git & Collaboration") },
        CatalogEntry { id: "delta-diff", name: "git-delta", language: "git", server: "delta", hint: "cargo install git-delta", manifest: tool_curated!("delta-diff", "git-delta", "delta_diff", "git-delta", "delta --version", "Git & Collaboration") },
        CatalogEntry { id: "gh-cli", name: "GitHub CLI", language: "git", server: "gh", hint: "winget install GitHub.cli", manifest: tool_curated!("gh-cli", "GitHub CLI", "gh_cli", "GitHub CLI", "gh status", "Git & Collaboration") },
        CatalogEntry { id: "glab-cli", name: "GitLab CLI", language: "git", server: "glab", hint: "winget install GLab.GLab", manifest: tool_curated!("glab-cli", "GitLab CLI", "glab_cli", "GitLab CLI", "glab --version", "Git & Collaboration") },
        CatalogEntry { id: "git-cliff", name: "git-cliff Changelog", language: "git", server: "git-cliff", hint: "cargo install git-cliff", manifest: tool_curated!("git-cliff", "git-cliff Changelog", "git_cliff", "git-cliff", "git-cliff --version", "Git & Collaboration") },
    ]
}

/// Batch 3: 3 Git/collaboration + 12 testing + 10 Android/mobile tools.
pub fn batch_3() -> &'static [CatalogEntry] {
    &[
        CatalogEntry { id: "commitizen-cli", name: "Commitizen", language: "git", server: "cz", hint: "pip install commitizen", manifest: tool_curated!("commitizen-cli", "Commitizen", "commitizen_cli", "Commitizen", "cz version", "Git & Collaboration") },
        CatalogEntry { id: "pre-commit-cli", name: "pre-commit", language: "git", server: "pre-commit", hint: "pip install pre-commit", manifest: tool_curated!("pre-commit-cli", "pre-commit", "pre_commit_cli", "pre-commit", "pre-commit --version", "Git & Collaboration") },
        CatalogEntry { id: "lefthook-cli", name: "Lefthook", language: "git", server: "lefthook", hint: "go install github.com/evilmartians/lefthook@latest", manifest: tool_curated!("lefthook-cli", "Lefthook", "lefthook_cli", "Lefthook", "lefthook version", "Git & Collaboration") },

        CatalogEntry { id: "playwright-cli", name: "Playwright", language: "typescript", server: "playwright", hint: "npm install -g @playwright/test", manifest: tool_curated!("playwright-cli", "Playwright", "playwright_cli", "Playwright", "playwright --version", "Testing") },
        CatalogEntry { id: "cypress-cli", name: "Cypress", language: "javascript", server: "cypress", hint: "npm install -g cypress", manifest: tool_curated!("cypress-cli", "Cypress", "cypress_cli", "Cypress", "cypress --version", "Testing") },
        CatalogEntry { id: "k6-load", name: "Grafana k6", language: "javascript", server: "k6", hint: "winget install GrafanaLabs.k6", manifest: tool_curated!("k6-load", "Grafana k6", "k6_load", "k6", "k6 version", "Testing") },
        CatalogEntry { id: "newman-cli", name: "Postman Newman", language: "json", server: "newman", hint: "npm install -g newman", manifest: tool_curated!("newman-cli", "Postman Newman", "newman_cli", "Newman", "newman --version", "Testing") },
        CatalogEntry { id: "hurl-cli", name: "Hurl HTTP Tests", language: "http", server: "hurl", hint: "cargo install hurl", manifest: tool_curated!("hurl-cli", "Hurl HTTP Tests", "hurl_cli", "Hurl Test", "hurl --test {project}", "Testing") },
        CatalogEntry { id: "venom-tests", name: "Venom Integration Tests", language: "yaml", server: "venom", hint: "Install Venom from GitHub releases and put venom on PATH.", manifest: tool_curated!("venom-tests", "Venom Integration Tests", "venom_tests", "Venom", "venom version", "Testing") },
        CatalogEntry { id: "cargo-tarpaulin", name: "cargo-tarpaulin Coverage", language: "rust", server: "cargo", hint: "cargo install cargo-tarpaulin", manifest: tool_curated!("cargo-tarpaulin", "cargo-tarpaulin Coverage", "cargo_tarpaulin", "cargo tarpaulin", "cargo tarpaulin --version", "Testing") },
        CatalogEntry { id: "cargo-llvm-cov", name: "cargo-llvm-cov Coverage", language: "rust", server: "cargo", hint: "cargo install cargo-llvm-cov", manifest: tool_curated!("cargo-llvm-cov", "cargo-llvm-cov Coverage", "cargo_llvm_cov", "cargo llvm-cov", "cargo llvm-cov --version", "Testing") },
        CatalogEntry { id: "coverage-py", name: "Coverage.py", language: "python", server: "coverage", hint: "pip install coverage", manifest: tool_curated!("coverage-py", "Coverage.py", "coverage_py", "Coverage.py", "coverage --version", "Testing") },
        CatalogEntry { id: "hypothesis-py", name: "Hypothesis Runner", language: "python", server: "pytest", hint: "pip install hypothesis pytest", manifest: tool_curated!("hypothesis-py", "Hypothesis Runner", "hypothesis_py", "Hypothesis", "pytest --version", "Testing") },
        CatalogEntry { id: "maestro-mobile", name: "Maestro Mobile E2E", language: "yaml", server: "maestro", hint: "Install Maestro CLI and put maestro on PATH.", manifest: tool_curated!("maestro-mobile", "Maestro Mobile E2E", "maestro_mobile", "Maestro", "maestro --version", "Testing") },
        CatalogEntry { id: "appium-cli", name: "Appium", language: "javascript", server: "appium", hint: "npm install -g appium", manifest: tool_curated!("appium-cli", "Appium", "appium_cli", "Appium", "appium --version", "Testing") },

        CatalogEntry { id: "adb-wireless", name: "ADB Device Helper", language: "android", server: "adb", hint: "Install Android SDK Platform-Tools and put adb on PATH.", manifest: tool_curated!("adb-wireless", "ADB Device Helper", "adb_wireless", "ADB Devices", "adb devices -l", "Android & JVM") },
        CatalogEntry { id: "bundletool-cli", name: "Android Bundletool", language: "android", server: "bundletool", hint: "Download bundletool from GitHub releases and wrap it on PATH.", manifest: tool_curated!("bundletool-cli", "Android Bundletool", "bundletool_cli", "Bundletool", "bundletool version", "Android & JVM") },
        CatalogEntry { id: "jadx-decompiler", name: "JADX Decompiler", language: "android", server: "jadx", hint: "Install JADX from GitHub releases and put jadx on PATH.", manifest: tool_curated!("jadx-decompiler", "JADX Decompiler", "jadx_decompiler", "JADX", "jadx --version", "Android & JVM") },
        CatalogEntry { id: "apktool-cli", name: "Apktool", language: "android", server: "apktool", hint: "Install Apktool and put apktool on PATH.", manifest: tool_curated!("apktool-cli", "Apktool", "apktool_cli", "Apktool", "apktool --version", "Android & JVM") },
        CatalogEntry { id: "scrcpy-mirror", name: "scrcpy Screen Mirror", language: "android", server: "scrcpy", hint: "winget install Genymobile.scrcpy", manifest: tool_curated!("scrcpy-mirror", "scrcpy Screen Mirror", "scrcpy_mirror", "scrcpy", "scrcpy --version", "Android & JVM") },
        CatalogEntry { id: "gradle-profiler", name: "Gradle Profiler", language: "gradle", server: "gradle-profiler", hint: "Install Gradle Profiler from GitHub releases and put it on PATH.", manifest: tool_curated!("gradle-profiler", "Gradle Profiler", "gradle_profiler", "Gradle Profiler", "gradle-profiler --version", "Android & JVM") },
        CatalogEntry { id: "r8-retrace", name: "R8 Retrace", language: "android", server: "retrace", hint: "Install Android SDK Build-Tools/cmdline-tools and put retrace on PATH.", manifest: tool_curated!("r8-retrace", "R8 Retrace", "r8_retrace", "R8 Retrace", "retrace --version", "Android & JVM") },
        CatalogEntry { id: "aapt2-inspector", name: "AAPT2 Resource Tool", language: "android", server: "aapt2", hint: "Install Android SDK Build-Tools and put aapt2 on PATH.", manifest: tool_curated!("aapt2-inspector", "AAPT2 Resource Tool", "aapt2_inspector", "AAPT2", "aapt2 version", "Android & JVM") },
        CatalogEntry { id: "fastlane-mobile", name: "Fastlane", language: "ruby", server: "fastlane", hint: "gem install fastlane", manifest: tool_curated!("fastlane-mobile", "Fastlane", "fastlane_mobile", "Fastlane", "fastlane --version", "Android & JVM") },
        CatalogEntry { id: "detox-mobile", name: "Detox Mobile Tests", language: "javascript", server: "detox", hint: "npm install -g detox-cli", manifest: tool_curated!("detox-mobile", "Detox Mobile Tests", "detox_mobile", "Detox", "detox --version", "Android & JVM") },
    ]
}

/// Batch 4: 10 build/productivity + 10 themes/icons + 5 docs/visualization.
pub fn batch_4() -> &'static [CatalogEntry] {
    &[
        CatalogEntry { id: "just-runner", name: "just Command Runner", language: "just", server: "just", hint: "cargo install just", manifest: tool_curated!("just-runner", "just Command Runner", "just_runner", "just --list", "just --list", "Build & Productivity") },
        CatalogEntry { id: "task-runner", name: "Task (go-task)", language: "yaml", server: "task", hint: "go install github.com/go-task/task/v3/cmd/task@latest", manifest: tool_curated!("task-runner", "Task (go-task)", "task_runner", "Task List", "task --list", "Build & Productivity") },
        CatalogEntry { id: "mise-env", name: "mise Runtime Manager", language: "toml", server: "mise", hint: "cargo install mise", manifest: tool_curated!("mise-env", "mise Runtime Manager", "mise_env", "mise ls", "mise ls", "Build & Productivity") },
        CatalogEntry { id: "direnv-cli", name: "direnv", language: "shellscript", server: "direnv", hint: "winget install direnv.direnv", manifest: tool_curated!("direnv-cli", "direnv", "direnv_cli", "direnv status", "direnv status", "Build & Productivity") },
        CatalogEntry { id: "watchexec-cli", name: "watchexec", language: "shellscript", server: "watchexec", hint: "cargo install watchexec-cli", manifest: tool_curated!("watchexec-cli", "watchexec", "watchexec_cli", "watchexec", "watchexec --version", "Build & Productivity") },
        CatalogEntry { id: "ripgrep-search", name: "ripgrep", language: "text", server: "rg", hint: "cargo install ripgrep", manifest: tool_curated!("ripgrep-search", "ripgrep", "ripgrep_search", "ripgrep", "rg --version", "Build & Productivity") },
        CatalogEntry { id: "fd-find", name: "fd File Finder", language: "text", server: "fd", hint: "cargo install fd-find", manifest: tool_curated!("fd-find", "fd File Finder", "fd_find", "fd", "fd --version", "Build & Productivity") },
        CatalogEntry { id: "hyperfine-bench", name: "hyperfine Benchmark", language: "shellscript", server: "hyperfine", hint: "cargo install hyperfine", manifest: tool_curated!("hyperfine-bench", "hyperfine Benchmark", "hyperfine_bench", "hyperfine", "hyperfine --version", "Build & Productivity") },
        CatalogEntry { id: "tokei-stats", name: "tokei Code Stats", language: "text", server: "tokei", hint: "cargo install tokei", manifest: tool_curated!("tokei-stats", "tokei Code Stats", "tokei_stats", "tokei stats", "tokei {project}", "Build & Productivity") },
        CatalogEntry { id: "yq-yaml", name: "yq YAML Processor", language: "yaml", server: "yq", hint: "go install github.com/mikefarah/yq/v4@latest", manifest: tool_curated!("yq-yaml", "yq YAML Processor", "yq_yaml", "yq", "yq --version", "Build & Productivity") },

        CatalogEntry { id: "theme-one-dark-pro", name: "One Dark Pro Theme", language: "theme", server: "theme", hint: "Built-in theme manifest package; installs with one click.", manifest: theme_curated!("theme-one-dark-pro", "One Dark Pro Theme", "one_dark_pro", "dark", "#61AFEF", "#282C34", "#21252B", "#ABB2BF") },
        CatalogEntry { id: "theme-tokyo-night", name: "Tokyo Night Theme", language: "theme", server: "theme", hint: "Built-in theme manifest package; installs with one click.", manifest: theme_curated!("theme-tokyo-night", "Tokyo Night Theme", "tokyo_night", "dark", "#7AA2F7", "#1A1B26", "#16161E", "#C0CAF5") },
        CatalogEntry { id: "theme-catppuccin-mocha", name: "Catppuccin Mocha Theme", language: "theme", server: "theme", hint: "Built-in theme manifest package; installs with one click.", manifest: theme_curated!("theme-catppuccin-mocha", "Catppuccin Mocha Theme", "catppuccin_mocha", "dark", "#89B4FA", "#1E1E2E", "#181825", "#CDD6F4") },
        CatalogEntry { id: "theme-dracula", name: "Dracula Theme", language: "theme", server: "theme", hint: "Built-in theme manifest package; installs with one click.", manifest: theme_curated!("theme-dracula", "Dracula Theme", "dracula", "dark", "#BD93F9", "#282A36", "#21222C", "#F8F8F2") },
        CatalogEntry { id: "theme-nord", name: "Nord Theme", language: "theme", server: "theme", hint: "Built-in theme manifest package; installs with one click.", manifest: theme_curated!("theme-nord", "Nord Theme", "nord", "dark", "#88C0D0", "#2E3440", "#242933", "#D8DEE9") },
        CatalogEntry { id: "theme-gruvbox-dark", name: "Gruvbox Dark Theme", language: "theme", server: "theme", hint: "Built-in theme manifest package; installs with one click.", manifest: theme_curated!("theme-gruvbox-dark", "Gruvbox Dark Theme", "gruvbox_dark", "dark", "#FABD2F", "#282828", "#1D2021", "#EBDBB2") },
        CatalogEntry { id: "theme-github-light", name: "GitHub Light Theme", language: "theme", server: "theme", hint: "Built-in theme manifest package; installs with one click.", manifest: theme_curated!("theme-github-light", "GitHub Light Theme", "github_light", "light", "#0969DA", "#FFFFFF", "#F6F8FA", "#1F2328") },
        CatalogEntry { id: "theme-solarized-light", name: "Solarized Light Theme", language: "theme", server: "theme", hint: "Built-in theme manifest package; installs with one click.", manifest: theme_curated!("theme-solarized-light", "Solarized Light Theme", "solarized_light", "light", "#268BD2", "#FDF6E3", "#EEE8D5", "#586E75") },
        CatalogEntry { id: "icons-material-outline", name: "Material Outline Icons", language: "icons", server: "icons", hint: "Built-in icon pack metadata; installs with one click.", manifest: icons_curated!("icons-material-outline", "Material Outline Icons", "material_outline", "outline") },
        CatalogEntry { id: "icons-jetbrains-compact", name: "Compact IDE Icons", language: "icons", server: "icons", hint: "Built-in icon pack metadata; installs with one click.", manifest: icons_curated!("icons-jetbrains-compact", "Compact IDE Icons", "jetbrains_compact", "minimal") },

        CatalogEntry { id: "pandoc-cli", name: "Pandoc", language: "markdown", server: "pandoc", hint: "winget install JohnMacFarlane.Pandoc", manifest: tool_curated!("pandoc-cli", "Pandoc", "pandoc_cli", "Pandoc", "pandoc --version", "Documentation") },
        CatalogEntry { id: "marp-cli", name: "Marp Presentations", language: "markdown", server: "marp", hint: "npm install -g @marp-team/marp-cli", manifest: tool_curated!("marp-cli", "Marp Presentations", "marp_cli", "Marp CLI", "marp --version", "Documentation") },
        CatalogEntry { id: "typst-cli", name: "Typst Compiler", language: "typst", server: "typst", hint: "cargo install typst-cli", manifest: tool_curated!("typst-cli", "Typst Compiler", "typst_cli", "Typst", "typst --version", "Documentation") },
        CatalogEntry { id: "swagger-cli", name: "Redocly OpenAPI CLI", language: "yaml", server: "redocly", hint: "npm install -g @redocly/cli", manifest: tool_curated!("swagger-cli", "Redocly OpenAPI CLI", "swagger_cli", "Redocly", "redocly --version", "Documentation") },
        CatalogEntry { id: "docusaurus-cli", name: "Docusaurus", language: "markdown", server: "docusaurus", hint: "npm install -g @docusaurus/core", manifest: tool_curated!("docusaurus-cli", "Docusaurus", "docusaurus_cli", "Docusaurus", "docusaurus --version", "Documentation") },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugincatalog;
    use crate::pluginmanifest;
    use std::collections::HashSet;

    #[test]
    fn curated_batches_add_exactly_100_unique_entries_totalling_302() {
        assert_eq!(batch_1().len(), 25);
        assert_eq!(batch_2().len(), 25);
        assert_eq!(batch_3().len(), 25);
        assert_eq!(batch_4().len(), 25);
        assert_eq!(curated_entries().len(), 100);
        assert_eq!(plugincatalog::entries().len(), 500);

        let mut seen = HashSet::new();
        for entry in plugincatalog::entries() {
            assert!(seen.insert(entry.id), "duplicate catalog id '{}'", entry.id);
        }
        for entry in curated_entries() {
            let manifest = pluginmanifest::parse(entry.manifest)
                .unwrap_or_else(|e| panic!("{}: {e}", entry.id));
            assert_eq!(manifest.id, entry.id);
            assert_eq!(manifest.api, 305);
            assert!(
                curated_metadata(entry.id).is_some(),
                "missing metadata for {}",
                entry.id
            );
            let roundtrip = pluginmanifest::parse(&pluginmanifest::to_text(&manifest))
                .unwrap_or_else(|e| panic!("roundtrip {}: {e}", entry.id));
            assert_eq!(roundtrip, manifest, "roundtrip mismatch for {}", entry.id);
        }
    }

    #[test]
    fn marketplace_snapshot_builds_fast_for_302_entries() {
        let start = std::time::Instant::now();
        let snap = crate::plugin_discovery::DiscoverySnapshot::placeholder();
        let elapsed = start.elapsed();
        assert_eq!(snap.views.len(), 500);
        assert!(
            elapsed.as_millis() < 250,
            "placeholder snapshot took {}ms for 500 entries",
            elapsed.as_millis()
        );
    }
}
