//! 198-entry native Rust Marketplace expansion (entries 303..=500).
//!
//! Brings the Rust Studio marketplace from **302** to **500** entries with:
//! - **164** pure-Rust developer tools served by shared `rstudio-devtools.exe` (Batches J–S)
//! - **24** pure-Rust lexical/structural LSP profiles served by shared `rstudio-lang-lsp.exe` (Batch L)
//! - **10** live native color theme packages (`[contributes.themes.*]`, Batch T)
//!
//! Zero new executables are added. Every entry is backed by real, tested Rust code.

use crate::plugincatalog::CatalogEntry;
use crate::plugincatalog_data::{Category, EntryMetadata, InstallMethod, Verification};

macro_rules! theme_500 {
    ($id:literal, $name:literal, $key:literal, $mode:literal, $accent:literal, $bg:literal, $panel:literal, $text:literal) => {
        concat!(
            "id = \"", $id, "\"\n",
            "name = \"", $name, "\"\n",
            "version = \"1.0.0\"\n",
            "api = 305\n",
            "category = \"Themes & Customization\"\n",
            "description = \"", $name, " live color palette contribution for Rust Studio.\"\n",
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

macro_rules! dt_entry {
    ($id:literal, $name:literal, $lang:literal) => {
        CatalogEntry {
            id: $id,
            name: $name,
            language: $lang,
            server: "rstudio-devtools",
            hint: "Bundled native Rust tool (rstudio-devtools.exe). Zero external runtime required.",
            manifest: include_str!(concat!("../native-toolchains/dev-tools/manifests/", $id, ".toml")),
        }
    };
}

macro_rules! lsp_entry {
    ($id:literal, $name:literal, $lang:literal) => {
        CatalogEntry {
            id: $id,
            name: $name,
            language: $lang,
            server: "rstudio-lang-lsp",
            hint: "Bundled native Rust LSP server (rstudio-lang-lsp.exe). Zero external runtime required.",
            manifest: include_str!(concat!("../native-toolchains/additional-languages/manifests/", $id, ".toml")),
        }
    };
}

/// Native `rstudio-devtools` manifest for any Batch J–S catalog ID (164 tools).
pub fn native_tool_manifest_500(id: &str) -> Option<&'static str> {
    devtools_entries()
        .iter()
        .find(|e| e.id == id)
        .map(|e| e.manifest)
}

/// Native `rstudio-lang-lsp` manifest for any Batch L catalog ID (24 LSP profiles).
pub fn native_lsp_manifest_500(id: &str) -> Option<&'static str> {
    lsp_entries()
        .iter()
        .find(|e| e.id == id)
        .map(|e| e.manifest)
}

/// All 198 new native catalog entries (164 devtools + 24 LSP + 10 live themes).
pub fn entries_500() -> &'static [CatalogEntry] {
    static ALL: std::sync::OnceLock<Vec<CatalogEntry>> = std::sync::OnceLock::new();
    ALL.get_or_init(|| {
        let mut v = Vec::with_capacity(198);
        v.extend_from_slice(devtools_entries());
        v.extend_from_slice(lsp_entries());
        v.extend_from_slice(theme_entries());
        v
    })
}

/// Metadata for all 198 new native catalog entries.
pub fn metadata_500(id: &str) -> Option<EntryMetadata> {
    let category = match id {
        // Batch J: Android & Mobile (25)
        "manifest-auditor" | "gradle-lint" | "compose-lint" | "compose-stability"
        | "proguard-lint" | "android-strings-lint" | "android-layout-lint"
        | "android-permissions-audit" | "version-catalog-lint" | "vector-drawable-lint"
        | "room-schema-lint" | "nav-graph-lint" | "network-sec-config"
        | "adaptive-icon-lint" | "deeplink-auditor" | "baseline-profile-lint"
        | "kotlin-coroutines-lint" | "anr-trace-parser" | "r8-rules-advisor"
        | "databinding-lint" | "workmanager-lint" | "gradle-wrapper-lint"
        | "colors-xml-lint" | "build-variants-audit" | "android-resource-names" => Category::AndroidJvm,
        // Batch K: Web & Frontend (25)
        "tsconfig-lint" | "package-json-lint" | "svg-optimizer-lint" | "aria-a11y-lint"
        | "pwa-manifest-lint" | "robots-txt-lint" | "sitemap-xml-lint" | "opengraph-lint"
        | "css-vars-audit" | "css-important-audit" | "tailwind-config-lint"
        | "vite-config-lint" | "nextjs-config-lint" | "nuxt-config-lint" | "astro-lint"
        | "svelte-a11y-lint" | "vue-template-lint" | "i18n-json-lint" | "bundle-budget"
        | "console-log-lint" | "js-eval-lint" | "web-vitals-hints" | "storybook-lint"
        | "postcss-config-lint" | "browserslist-lint" => Category::Web,
        // Batch M: Formatting & Linting (25)
        "trailing-ws-lint" | "bom-eol-check" | "json-lint" | "json-sort-check"
        | "toml-lint" | "ini-lint" | "csv-lint" | "tsv-lint" | "md-toc-check"
        | "md-table-lint" | "import-sort-check" | "license-header-check" | "naming-lint"
        | "line-length-lint" | "indent-check" | "comment-density" | "duplicate-lines"
        | "magic-number-lint" | "hardcoded-url-lint" | "absolute-path-lint"
        | "unused-css-var" | "todo-age-check" | "emoji-code-lint" | "unicode-bidi-lint"
        | "file-size-budget" => Category::FormattingLinting,
        // Batch N: Testing (20)
        "junit-report" | "lcov-check" | "cobertura-check" | "jacoco-check"
        | "tap-parser" | "go-test-json" | "cargo-test-audit" | "jest-summary"
        | "snapshot-drift" | "flaky-marker-scan" | "skipped-test-audit"
        | "focused-test-guard" | "empty-test-finder" | "test-naming-lint"
        | "mock-cleanup-lint" | "fixture-size-audit" | "bench-baseline-check"
        | "pact-contract-lint" | "openapi-example-lint" | "golden-file-audit" => Category::Testing,
        // Batch O: Build & Project Tooling (20)
        "cargo-toml-audit" | "npm-scripts-lint" | "makefile-targets" | "cmake-lint"
        | "bazel-build-lint" | "meson-lint" | "gha-workflow-lint" | "gitlab-ci-lint"
        | "circleci-lint" | "jenkinsfile-lint" | "docker-compose-lint" | "procfile-lint"
        | "skaffold-lint" | "nix-flake-lint" | "runtime-version-lint" | "monorepo-audit"
        | "deprecation-scan" | "gitignore-audit" | "semver-advisor" | "env-example-check" => Category::BuildProductivity,
        // Batch P: Databases (15)
        "sql-select-star" | "sql-keyword-case" | "sql-injection-lint" | "sql-index-advisor"
        | "sql-destructive-guard" | "migration-order-lint" | "prisma-schema-lint"
        | "graphql-schema-lint" | "redis-script-lint" | "mongo-query-lint"
        | "sql-ddl-audit" | "sql-tx-lint" | "db-conn-redactor" | "seed-data-audit"
        | "sql-erd-hint" => Category::Databases,
        // Batch Q: Git & Collaboration (15)
        "gitattributes-lint" | "codeowners-lint" | "branch-policy-check" | "changelog-lint"
        | "semantic-release-lint" | "renovate-lint" | "dependabot-lint"
        | "issue-template-lint" | "pr-template-lint" | "large-file-guard"
        | "conflict-marker-scan" | "mailmap-lint" | "gitmodules-lint"
        | "contributing-lint" | "code-of-conduct-check" => Category::GitCollaboration,
        // Batch R: Documentation (10)
        "mermaid-lint" | "plantuml-lint" | "graphviz-dot-lint" | "adr-lint"
        | "openapi-summary" | "md-badge-check" | "heading-hierarchy"
        | "md-anchor-check" | "readme-lint" | "glossary-lint" => Category::Documentation,
        // Batch S: Editor Productivity (9)
        "snippet-lint" | "keymap-conflict-lint" | "todo-extractor" | "regex-lint"
        | "base64-lint" | "uuid-validator" | "jwt-inspector" | "cron-lint"
        | "timestamp-lint" => Category::BuildProductivity,
        // Batch L: Language Intelligence LSPs (24)
        "mdx-lsp" | "json5-lsp" | "jsonc-lsp" | "hjson-lsp" | "properties-lsp"
        | "dotenv-lsp" | "editorconfig-lsp" | "ini-lsp" | "csv-lsp" | "capnp-lsp"
        | "flatbuffers-lsp" | "thrift-lsp" | "openapi-lsp" | "asyncapi-lsp"
        | "rego-lsp" | "kdl-lsp" | "ron-lsp" | "wit-lsp" | "glsl-lsp"
        | "hlsl-lsp" | "just-lsp" | "makefile-lsp" | "mermaid-lsp" | "plantuml-lsp" => Category::Backend,
        // Batch T: Themes (10)
        "theme-one-light" | "theme-tokyo-night-storm" | "theme-catppuccin-latte"
        | "theme-everforest-dark" | "theme-kanagawa-wave" | "theme-rose-pine"
        | "theme-monokai-pro" | "theme-ayu-mirage" | "theme-solarized-dark"
        | "theme-github-dark-default" => Category::ThemesCustomization,
        _ => return None,
    };

    let verification = if id.starts_with("theme-") {
        Verification::Server {
            date: "2027-01-01",
            capabilities: "live native color theme palette contribution ([contributes.themes.*]); zero restart",
        }
    } else if id.ends_with("-lsp") {
        Verification::Server {
            date: "2027-01-01",
            capabilities: "native shared rstudio-lang-lsp 0.1.0 (lexical/structural): init, diagnostics, hover, completion, definition, references, symbols, formatting, shutdown",
        }
    } else {
        Verification::Server {
            date: "2027-01-01",
            capabilities: "native shared rstudio-devtools 0.1.0 (offline Rust): real parsing, diagnostics, JSON/text reports, --self-test",
        }
    };

    Some(EntryMetadata {
        category,
        vscode_extension: "",
        verification,
        install: InstallMethod::Manual,
    })
}

fn devtools_entries() -> &'static [CatalogEntry] {
    static ENTRIES: std::sync::OnceLock<Vec<CatalogEntry>> = std::sync::OnceLock::new();
    ENTRIES.get_or_init(|| {
        vec![
            // Batch J: Android & Mobile (25)
            dt_entry!("manifest-auditor", "Android Manifest Auditor", "xml"),
            dt_entry!("gradle-lint", "Gradle Build Lint", "gradle"),
            dt_entry!("compose-lint", "Jetpack Compose Lint", "kotlin"),
            dt_entry!("compose-stability", "Compose Stability Analyzer", "kotlin"),
            dt_entry!("proguard-lint", "ProGuard & R8 Lint", "proguard"),
            dt_entry!("android-strings-lint", "Android Strings Lint", "xml"),
            dt_entry!("android-layout-lint", "Android Layout Lint", "xml"),
            dt_entry!("android-permissions-audit", "Android Permissions Audit", "xml"),
            dt_entry!("version-catalog-lint", "Gradle Version Catalog Lint", "toml"),
            dt_entry!("vector-drawable-lint", "Vector Drawable Lint", "xml"),
            dt_entry!("room-schema-lint", "Room Schema Lint", "json"),
            dt_entry!("nav-graph-lint", "Navigation Graph Lint", "xml"),
            dt_entry!("network-sec-config", "Network Security Config Lint", "xml"),
            dt_entry!("adaptive-icon-lint", "Adaptive Icon Lint", "xml"),
            dt_entry!("deeplink-auditor", "Android Deep Link Auditor", "xml"),
            dt_entry!("baseline-profile-lint", "Baseline Profile Lint", "text"),
            dt_entry!("kotlin-coroutines-lint", "Kotlin Coroutines Lint", "kotlin"),
            dt_entry!("anr-trace-parser", "ANR Trace Analyzer", "text"),
            dt_entry!("r8-rules-advisor", "R8 Keep Rules Advisor", "kotlin"),
            dt_entry!("databinding-lint", "Data Binding Lint", "xml"),
            dt_entry!("workmanager-lint", "WorkManager Lint", "kotlin"),
            dt_entry!("gradle-wrapper-lint", "Gradle Wrapper Lint", "properties"),
            dt_entry!("colors-xml-lint", "Android Colors XML Lint", "xml"),
            dt_entry!("build-variants-audit", "Build Variants Auditor", "gradle"),
            dt_entry!("android-resource-names", "Android Resource Name Lint", "xml"),
            // Batch K: Web & Frontend (25)
            dt_entry!("tsconfig-lint", "TSConfig Lint", "json"),
            dt_entry!("package-json-lint", "package.json Lint", "json"),
            dt_entry!("svg-optimizer-lint", "SVG Optimizer Lint", "svg"),
            dt_entry!("aria-a11y-lint", "ARIA Accessibility Lint", "html"),
            dt_entry!("pwa-manifest-lint", "PWA Manifest Lint", "json"),
            dt_entry!("robots-txt-lint", "robots.txt Lint", "text"),
            dt_entry!("sitemap-xml-lint", "Sitemap XML Lint", "xml"),
            dt_entry!("opengraph-lint", "OpenGraph Meta Lint", "html"),
            dt_entry!("css-vars-audit", "CSS Custom Properties Audit", "css"),
            dt_entry!("css-important-audit", "CSS !important Auditor", "css"),
            dt_entry!("tailwind-config-lint", "Tailwind Config Lint", "javascript"),
            dt_entry!("vite-config-lint", "Vite Config Lint", "typescript"),
            dt_entry!("nextjs-config-lint", "Next.js Config Lint", "javascript"),
            dt_entry!("nuxt-config-lint", "Nuxt Config Lint", "typescript"),
            dt_entry!("astro-lint", "Astro Frontmatter Lint", "astro"),
            dt_entry!("svelte-a11y-lint", "Svelte A11y Lint", "svelte"),
            dt_entry!("vue-template-lint", "Vue Template Lint", "vue"),
            dt_entry!("i18n-json-lint", "i18n Locale JSON Lint", "json"),
            dt_entry!("bundle-budget", "Asset Bundle Budget", "javascript"),
            dt_entry!("console-log-lint", "JS/TS Console Log Lint", "javascript"),
            dt_entry!("js-eval-lint", "JS Unsafe Pattern Lint", "javascript"),
            dt_entry!("web-vitals-hints", "Core Web Vitals Hints", "html"),
            dt_entry!("storybook-lint", "Storybook Stories Lint", "typescript"),
            dt_entry!("postcss-config-lint", "PostCSS Config Lint", "javascript"),
            dt_entry!("browserslist-lint", "Browserslist Lint", "text"),
            // Batch M: Formatting & Linting (25)
            dt_entry!("trailing-ws-lint", "Trailing Whitespace Lint", "text"),
            dt_entry!("bom-eol-check", "BOM & Line Ending Checker", "text"),
            dt_entry!("json-lint", "Native JSON Validator", "json"),
            dt_entry!("json-sort-check", "JSON Key Order Checker", "json"),
            dt_entry!("toml-lint", "Native TOML Validator", "toml"),
            dt_entry!("ini-lint", "Native INI Validator", "ini"),
            dt_entry!("csv-lint", "CSV Column Validator", "csv"),
            dt_entry!("tsv-lint", "TSV Column Validator", "tsv"),
            dt_entry!("md-toc-check", "Markdown TOC Checker", "markdown"),
            dt_entry!("md-table-lint", "Markdown Table Lint", "markdown"),
            dt_entry!("import-sort-check", "Import Sort Checker", "text"),
            dt_entry!("license-header-check", "License Header Checker", "text"),
            dt_entry!("naming-lint", "Filename Convention Lint", "text"),
            dt_entry!("line-length-lint", "Line Length Enforcer", "text"),
            dt_entry!("indent-check", "Indentation Consistency", "text"),
            dt_entry!("comment-density", "Comment Density Analyzer", "text"),
            dt_entry!("duplicate-lines", "Duplicate Line Detector", "text"),
            dt_entry!("magic-number-lint", "Magic Number Finder", "text"),
            dt_entry!("hardcoded-url-lint", "Hardcoded HTTP URL Lint", "text"),
            dt_entry!("absolute-path-lint", "Absolute Path Detector", "text"),
            dt_entry!("unused-css-var", "Unused CSS Var Checker", "css"),
            dt_entry!("todo-age-check", "Aged TODO Checker", "text"),
            dt_entry!("emoji-code-lint", "Emoji in Code Lint", "text"),
            dt_entry!("unicode-bidi-lint", "Unicode Bidi Checker", "text"),
            dt_entry!("file-size-budget", "File Line Budget Checker", "text"),
            // Batch N: Testing (20)
            dt_entry!("junit-report", "JUnit XML Report Analyzer", "xml"),
            dt_entry!("lcov-check", "LCOV Coverage Checker", "text"),
            dt_entry!("cobertura-check", "Cobertura Coverage Checker", "xml"),
            dt_entry!("jacoco-check", "JaCoCo XML Analyzer", "xml"),
            dt_entry!("tap-parser", "TAP Test Output Parser", "text"),
            dt_entry!("go-test-json", "Go Test JSON Analyzer", "json"),
            dt_entry!("cargo-test-audit", "Cargo Test Ignored Auditor", "rust"),
            dt_entry!("jest-summary", "Jest Coverage Summary", "json"),
            dt_entry!("snapshot-drift", "Snapshot Size Auditor", "text"),
            dt_entry!("flaky-marker-scan", "Flaky Test Scanner", "text"),
            dt_entry!("skipped-test-audit", "Skipped Test Auditor", "text"),
            dt_entry!("focused-test-guard", "Focused Test Guard", "text"),
            dt_entry!("empty-test-finder", "Empty Test Finder", "text"),
            dt_entry!("test-naming-lint", "Test File Naming Lint", "text"),
            dt_entry!("mock-cleanup-lint", "Mock Cleanup Lint", "typescript"),
            dt_entry!("fixture-size-audit", "Test Fixture Size Audit", "text"),
            dt_entry!("bench-baseline-check", "Benchmark Baseline Check", "json"),
            dt_entry!("pact-contract-lint", "Pact Contract Lint", "json"),
            dt_entry!("openapi-example-lint", "OpenAPI Examples Lint", "yaml"),
            dt_entry!("golden-file-audit", "Golden File Auditor", "text"),
            // Batch O: Build & Project Tooling (20)
            dt_entry!("cargo-toml-audit", "Cargo.toml Auditor", "toml"),
            dt_entry!("npm-scripts-lint", "NPM Scripts Lint", "json"),
            dt_entry!("makefile-targets", "Makefile Target Auditor", "makefile"),
            dt_entry!("cmake-lint", "CMakeLists Lint", "cmake"),
            dt_entry!("bazel-build-lint", "Bazel BUILD Lint", "starlark"),
            dt_entry!("meson-lint", "Meson Build Lint", "meson"),
            dt_entry!("gha-workflow-lint", "GitHub Actions Lint", "yaml"),
            dt_entry!("gitlab-ci-lint", "GitLab CI Lint", "yaml"),
            dt_entry!("circleci-lint", "CircleCI Config Lint", "yaml"),
            dt_entry!("jenkinsfile-lint", "Jenkinsfile Lint", "groovy"),
            dt_entry!("docker-compose-lint", "Docker Compose Lint", "yaml"),
            dt_entry!("procfile-lint", "Procfile Lint", "text"),
            dt_entry!("skaffold-lint", "Skaffold YAML Lint", "yaml"),
            dt_entry!("nix-flake-lint", "Nix Flake Lint", "nix"),
            dt_entry!("runtime-version-lint", "Runtime Version Pin Lint", "text"),
            dt_entry!("monorepo-audit", "Monorepo Config Audit", "yaml"),
            dt_entry!("deprecation-scan", "Deprecation Marker Scanner", "text"),
            dt_entry!("gitignore-audit", ".gitignore Audit", "text"),
            dt_entry!("semver-advisor", "SemVer Placeholder Check", "toml"),
            dt_entry!("env-example-check", ".env.example Secret Guard", "dotenv"),
            // Batch P: Databases (15)
            dt_entry!("sql-select-star", "SQL SELECT * Lint", "sql"),
            dt_entry!("sql-keyword-case", "SQL Keyword Case Lint", "sql"),
            dt_entry!("sql-injection-lint", "SQL Interpolation Lint", "sql"),
            dt_entry!("sql-index-advisor", "SQL Index Advisor", "sql"),
            dt_entry!("sql-destructive-guard", "SQL Destructive Guard", "sql"),
            dt_entry!("migration-order-lint", "SQL Migration Order Lint", "sql"),
            dt_entry!("prisma-schema-lint", "Prisma Schema Lint", "prisma"),
            dt_entry!("graphql-schema-lint", "GraphQL Schema Lint", "graphql"),
            dt_entry!("redis-script-lint", "Redis Script Lint", "redis"),
            dt_entry!("mongo-query-lint", "MongoDB Query Lint", "json"),
            dt_entry!("sql-ddl-audit", "SQL DDL Primary Key Audit", "sql"),
            dt_entry!("sql-tx-lint", "SQL Transaction Balance", "sql"),
            dt_entry!("db-conn-redactor", "DB Connection URL Guard", "dotenv"),
            dt_entry!("seed-data-audit", "SQL Seed Size Auditor", "sql"),
            dt_entry!("sql-erd-hint", "SQL Table Inventory", "sql"),
            // Batch Q: Git & Collaboration (15)
            dt_entry!("gitattributes-lint", ".gitattributes Lint", "text"),
            dt_entry!("codeowners-lint", "CODEOWNERS Validator", "text"),
            dt_entry!("branch-policy-check", "Branch Name Checker", "text"),
            dt_entry!("changelog-lint", "CHANGELOG Validator", "markdown"),
            dt_entry!("semantic-release-lint", "Semantic Release Lint", "json"),
            dt_entry!("renovate-lint", "Renovate Config Lint", "json"),
            dt_entry!("dependabot-lint", "Dependabot YAML Lint", "yaml"),
            dt_entry!("issue-template-lint", "Issue Template Lint", "markdown"),
            dt_entry!("pr-template-lint", "PR Template Lint", "markdown"),
            dt_entry!("large-file-guard", "Git Large File Guard", "text"),
            dt_entry!("conflict-marker-scan", "Merge Conflict Scanner", "text"),
            dt_entry!("mailmap-lint", ".mailmap Validator", "text"),
            dt_entry!("gitmodules-lint", ".gitmodules Lint", "ini"),
            dt_entry!("contributing-lint", "CONTRIBUTING Guide Lint", "markdown"),
            dt_entry!("code-of-conduct-check", "Code of Conduct Check", "markdown"),
            // Batch R: Documentation & Visualization (10)
            dt_entry!("mermaid-lint", "Mermaid Diagram Lint", "mermaid"),
            dt_entry!("plantuml-lint", "PlantUML Syntax Lint", "plantuml"),
            dt_entry!("graphviz-dot-lint", "Graphviz DOT Lint", "dot"),
            dt_entry!("adr-lint", "ADR Document Lint", "markdown"),
            dt_entry!("openapi-summary", "OpenAPI Structure Check", "yaml"),
            dt_entry!("md-badge-check", "Markdown Badge Checker", "markdown"),
            dt_entry!("heading-hierarchy", "Heading Hierarchy Lint", "markdown"),
            dt_entry!("md-anchor-check", "Markdown Anchor Check", "markdown"),
            dt_entry!("readme-lint", "README Completeness Lint", "markdown"),
            dt_entry!("glossary-lint", "Glossary Structure Lint", "markdown"),
            // Batch S: Editor Productivity (9)
            dt_entry!("snippet-lint", "Snippet JSON Validator", "json"),
            dt_entry!("keymap-conflict-lint", "Keymap Conflict Checker", "json"),
            dt_entry!("todo-extractor", "TODO/FIXME Extractor", "text"),
            dt_entry!("regex-lint", "Regex ReDoS Lint", "text"),
            dt_entry!("base64-lint", "Base64 Validator", "text"),
            dt_entry!("uuid-validator", "UUID Format Validator", "text"),
            dt_entry!("jwt-inspector", "JWT Literal Guard", "text"),
            dt_entry!("cron-lint", "Cron Expression Validator", "text"),
            dt_entry!("timestamp-lint", "ISO-8601 Timestamp Check", "json"),
        ]
    })
}

fn lsp_entries() -> &'static [CatalogEntry] {
    static ENTRIES: std::sync::OnceLock<Vec<CatalogEntry>> = std::sync::OnceLock::new();
    ENTRIES.get_or_init(|| {
        vec![
            lsp_entry!("mdx-lsp", "MDX Language Server", "mdx"),
            lsp_entry!("json5-lsp", "JSON5 Language Server", "json5"),
            lsp_entry!("jsonc-lsp", "JSONC Language Server", "jsonc"),
            lsp_entry!("hjson-lsp", "Hjson Language Server", "hjson"),
            lsp_entry!("properties-lsp", "Properties Language Server", "properties"),
            lsp_entry!("dotenv-lsp", "Dotenv Language Server", "dotenv"),
            lsp_entry!("editorconfig-lsp", "EditorConfig Language Server", "editorconfig"),
            lsp_entry!("ini-lsp", "INI Language Server", "ini"),
            lsp_entry!("csv-lsp", "CSV / TSV Language Server", "csv"),
            lsp_entry!("capnp-lsp", "Cap'n Proto Language Server", "capnp"),
            lsp_entry!("flatbuffers-lsp", "FlatBuffers Language Server", "flatbuffers"),
            lsp_entry!("thrift-lsp", "Apache Thrift Language Server", "thrift"),
            lsp_entry!("openapi-lsp", "OpenAPI Language Server", "openapi"),
            lsp_entry!("asyncapi-lsp", "AsyncAPI Language Server", "asyncapi"),
            lsp_entry!("rego-lsp", "Rego (OPA) Language Server", "rego"),
            lsp_entry!("kdl-lsp", "KDL Language Server", "kdl"),
            lsp_entry!("ron-lsp", "RON Language Server", "ron"),
            lsp_entry!("wit-lsp", "WIT (WebAssembly) Language Server", "wit"),
            lsp_entry!("glsl-lsp", "GLSL Language Server", "glsl"),
            lsp_entry!("hlsl-lsp", "HLSL Language Server", "hlsl"),
            lsp_entry!("just-lsp", "Justfile Language Server", "just"),
            lsp_entry!("makefile-lsp", "Makefile Language Server", "makefile"),
            lsp_entry!("mermaid-lsp", "Mermaid Language Server", "mermaid"),
            lsp_entry!("plantuml-lsp", "PlantUML Language Server", "plantuml"),
        ]
    })
}

fn theme_entries() -> &'static [CatalogEntry] {
    &[
        CatalogEntry { id: "theme-one-light", name: "One Light", language: "theme", server: "built-in", hint: "Live built-in color theme.", manifest: theme_500!("theme-one-light", "One Light", "one_light", "light", "#4078f2", "#fafafa", "#eaeaea", "#383a42") },
        CatalogEntry { id: "theme-tokyo-night-storm", name: "Tokyo Night Storm", language: "theme", server: "built-in", hint: "Live built-in color theme.", manifest: theme_500!("theme-tokyo-night-storm", "Tokyo Night Storm", "tokyo_night_storm", "dark", "#7aa2f7", "#24283b", "#1f2335", "#c0caf5") },
        CatalogEntry { id: "theme-catppuccin-latte", name: "Catppuccin Latte", language: "theme", server: "built-in", hint: "Live built-in color theme.", manifest: theme_500!("theme-catppuccin-latte", "Catppuccin Latte", "catppuccin_latte", "light", "#1e66f5", "#eff1f5", "#e6e9ef", "#4c4f69") },
        CatalogEntry { id: "theme-everforest-dark", name: "Everforest Dark", language: "theme", server: "built-in", hint: "Live built-in color theme.", manifest: theme_500!("theme-everforest-dark", "Everforest Dark", "everforest_dark", "dark", "#a7c080", "#2d353b", "#232a2e", "#d3c6aa") },
        CatalogEntry { id: "theme-kanagawa-wave", name: "Kanagawa Wave", language: "theme", server: "built-in", hint: "Live built-in color theme.", manifest: theme_500!("theme-kanagawa-wave", "Kanagawa Wave", "kanagawa_wave", "dark", "#7e9cd8", "#1f1f28", "#16161d", "#dcd7ba") },
        CatalogEntry { id: "theme-rose-pine", name: "Rosé Pine", language: "theme", server: "built-in", hint: "Live built-in color theme.", manifest: theme_500!("theme-rose-pine", "Rosé Pine", "rose_pine", "dark", "#ebbcba", "#191724", "#1f1d2e", "#e0def4") },
        CatalogEntry { id: "theme-monokai-pro", name: "Monokai Pro", language: "theme", server: "built-in", hint: "Live built-in color theme.", manifest: theme_500!("theme-monokai-pro", "Monokai Pro", "monokai_pro", "dark", "#ffd866", "#2d2a2e", "#221f22", "#fcfcfa") },
        CatalogEntry { id: "theme-ayu-mirage", name: "Ayu Mirage", language: "theme", server: "built-in", hint: "Live built-in color theme.", manifest: theme_500!("theme-ayu-mirage", "Ayu Mirage", "ayu_mirage", "dark", "#ffcc66", "#1f2430", "#171b24", "#cbccc6") },
        CatalogEntry { id: "theme-solarized-dark", name: "Solarized Dark", language: "theme", server: "built-in", hint: "Live built-in color theme.", manifest: theme_500!("theme-solarized-dark", "Solarized Dark", "solarized_dark", "dark", "#268bd2", "#002b36", "#073642", "#93a1a1") },
        CatalogEntry { id: "theme-github-dark-default", name: "GitHub Dark Default", language: "theme", server: "built-in", hint: "Live built-in color theme.", manifest: theme_500!("theme-github-dark-default", "GitHub Dark Default", "github_dark_default", "dark", "#58a6ff", "#0d1117", "#161b22", "#c9d1d9") },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pluginmanifest;

    #[test]
    fn entries_500_contains_198_valid_unique_native_plugins() {
        assert_eq!(devtools_entries().len(), 164);
        assert_eq!(lsp_entries().len(), 24);
        assert_eq!(theme_entries().len(), 10);
        assert_eq!(entries_500().len(), 198);
        assert_eq!(crate::plugincatalog::entries().len(), 500);

        let mut seen = std::collections::HashSet::new();
        for e in crate::plugincatalog::entries() {
            assert!(seen.insert(e.id), "duplicate id '{}'", e.id);
        }
        for e in entries_500() {
            let m = pluginmanifest::parse(e.manifest).unwrap_or_else(|err| panic!("{}: {err}", e.id));
            assert_eq!(m.id, e.id);
            assert_eq!(m.api, 305);
            assert!(metadata_500(e.id).is_some(), "missing metadata for {}", e.id);
        }
    }
}
