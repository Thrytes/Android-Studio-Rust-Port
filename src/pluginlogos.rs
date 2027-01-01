//! Bundled plugin and language logos.
//!
//! Each logo is a 64x64 raw RGBA square (row-major) derived from an official
//! or appropriately licensed SVG source and embedded with `include_bytes!`, so
//! the normal UI shows logos offline with no network access. Logos keep their
//! aspect ratio inside a 52x52 box with a transparent background.
//!
//! Source URLs, providers and licenses for every file are recorded in
//! `assets/logos/MANIFEST.md`. Brand logos remain trademarks of their owners
//! and are used only to identify the matching language or tool.
//!
//! `PLUGIN_LOGOS` is the asset manifest mapping catalog/plugin ids to logo
//! keys. Plugins without an entry keep the painted letter badge fallback.

/// Side length in pixels of every bundled logo image.
pub const LOGO_SIDE: usize = 64;

/// One bundled logo asset and its provenance.
#[derive(Debug, Clone, Copy)]
pub struct LogoAsset {
    pub key: &'static str,
    pub source: &'static str,
    pub license: &'static str,
    pub bytes: &'static [u8],
}

impl LogoAsset {
    /// True when the embedded bytes describe a complete RGBA square.
    pub fn is_valid(&self) -> bool {
        self.bytes.len() == LOGO_SIDE * LOGO_SIDE * 4
    }
}

/// Embedded logo files, generated from `assets/logos/*.rgba`.
pub const LOGOS: &[LogoAsset] = &[
    LogoAsset {
        key: "dart",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/dart/dart-original.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/dart.rgba"),
    },
    LogoAsset {
        key: "python",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/python/python-original.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/python.rgba"),
    },
    LogoAsset {
        key: "typescript",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/typescript/typescript-original.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/typescript.rgba"),
    },
    LogoAsset {
        key: "go",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/go/go-original-wordmark.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/go.rgba"),
    },
    LogoAsset {
        key: "rust",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/rust/rust-original.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/rust.rgba"),
    },
    LogoAsset {
        key: "cplusplus",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/cplusplus/cplusplus-original.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/cplusplus.rgba"),
    },
    LogoAsset {
        key: "java",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/java/java-original.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/java.rgba"),
    },
    LogoAsset {
        key: "kotlin",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/kotlin/kotlin-original.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/kotlin.rgba"),
    },
    LogoAsset {
        key: "ruby",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/ruby/ruby-original.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/ruby.rgba"),
    },
    LogoAsset {
        key: "php",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/php/php-original.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/php.rgba"),
    },
    LogoAsset {
        key: "swift",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/swift/swift-original.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/swift.rgba"),
    },
    LogoAsset {
        key: "csharp",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/csharp/csharp-original.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/csharp.rgba"),
    },
    LogoAsset {
        key: "lua",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/lua/lua-original.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/lua.rgba"),
    },
    LogoAsset {
        key: "yaml",
        source: "https://cdn.jsdelivr.net/npm/simple-icons@latest/icons/yaml.svg",
        license: "CC0 1.0 (simple-icons)",
        bytes: include_bytes!("../assets/logos/yaml.rgba"),
    },
    LogoAsset {
        key: "json",
        source: "https://cdn.jsdelivr.net/npm/simple-icons@latest/icons/json.svg",
        license: "CC0 1.0 (simple-icons)",
        bytes: include_bytes!("../assets/logos/json.rgba"),
    },
    LogoAsset {
        key: "html",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/html5/html5-original.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/html.rgba"),
    },
    LogoAsset {
        key: "css",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/css3/css3-original.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/css.rgba"),
    },
    LogoAsset {
        key: "bash",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/bash/bash-original.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/bash.rgba"),
    },
    LogoAsset {
        key: "sql",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/sqlite/sqlite-original.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/sql.rgba"),
    },
    LogoAsset {
        key: "toml",
        source: "https://cdn.jsdelivr.net/npm/simple-icons@latest/icons/toml.svg",
        license: "CC0 1.0 (simple-icons)",
        bytes: include_bytes!("../assets/logos/toml.rgba"),
    },
    LogoAsset {
        key: "xml",
        source: "https://cdn.jsdelivr.net/npm/simple-icons@latest/icons/xml.svg",
        license: "CC0 1.0 (simple-icons)",
        bytes: include_bytes!("../assets/logos/xml.rgba"),
    },
    LogoAsset {
        key: "markdown",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/markdown/markdown-original.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/markdown.rgba"),
    },
    LogoAsset {
        key: "graphql",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/graphql/graphql-plain.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/graphql.rgba"),
    },
    LogoAsset {
        key: "terraform",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/terraform/terraform-original.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/terraform.rgba"),
    },
    LogoAsset {
        key: "docker",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/docker/docker-original.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/docker.rgba"),
    },
    LogoAsset {
        key: "vue",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/vuejs/vuejs-original.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/vue.rgba"),
    },
    LogoAsset {
        key: "svelte",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/svelte/svelte-original.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/svelte.rgba"),
    },
    LogoAsset {
        key: "astro",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/astro/astro-original.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/astro.rgba"),
    },
    LogoAsset {
        key: "scala",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/scala/scala-original.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/scala.rgba"),
    },
    LogoAsset {
        key: "elixir",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/elixir/elixir-original.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/elixir.rgba"),
    },
    LogoAsset {
        key: "haskell",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/haskell/haskell-original.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/haskell.rgba"),
    },
    LogoAsset {
        key: "zig",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/zig/zig-original.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/zig.rgba"),
    },
    LogoAsset {
        key: "nix",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/nixos/nixos-original.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/nix.rgba"),
    },
    LogoAsset {
        key: "ocaml",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/ocaml/ocaml-original.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/ocaml.rgba"),
    },
    LogoAsset {
        key: "fsharp",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/fsharp/fsharp-original.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/fsharp.rgba"),
    },
    LogoAsset {
        key: "clojure",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/clojure/clojure-original.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/clojure.rgba"),
    },
    LogoAsset {
        key: "latex",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/latex/latex-original.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/latex.rgba"),
    },
    LogoAsset {
        key: "typst",
        source: "https://cdn.jsdelivr.net/npm/simple-icons@latest/icons/typst.svg",
        license: "CC0 1.0 (simple-icons)",
        bytes: include_bytes!("../assets/logos/typst.rgba"),
    },
    LogoAsset {
        key: "prisma",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/prisma/prisma-original.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/prisma.rgba"),
    },
    LogoAsset {
        key: "gleam",
        source: "https://cdn.jsdelivr.net/npm/simple-icons@latest/icons/gleam.svg",
        license: "CC0 1.0 (simple-icons)",
        bytes: include_bytes!("../assets/logos/gleam.rgba"),
    },
    LogoAsset {
        key: "vim",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/vim/vim-original.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/vim.rgba"),
    },
    LogoAsset {
        key: "solidity",
        source: "https://cdn.jsdelivr.net/npm/simple-icons@latest/icons/solidity.svg",
        license: "CC0 1.0 (simple-icons)",
        bytes: include_bytes!("../assets/logos/solidity.rgba"),
    },
    LogoAsset {
        key: "cmake",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/cmake/cmake-original.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/cmake.rgba"),
    },
    LogoAsset {
        key: "r",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/r/r-original.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/r.rgba"),
    },
    LogoAsset {
        key: "perl",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/perl/perl-original.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/perl.rgba"),
    },
    LogoAsset {
        key: "elm",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/elm/elm-original.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/elm.rgba"),
    },
    LogoAsset {
        key: "purescript",
        source: "https://cdn.jsdelivr.net/npm/simple-icons@latest/icons/purescript.svg",
        license: "CC0 1.0 (simple-icons)",
        bytes: include_bytes!("../assets/logos/purescript.rgba"),
    },
    LogoAsset {
        key: "prettier",
        source: "https://cdn.jsdelivr.net/npm/simple-icons@latest/icons/prettier.svg",
        license: "CC0 1.0 (simple-icons)",
        bytes: include_bytes!("../assets/logos/prettier.rgba"),
    },
    LogoAsset {
        key: "eslint",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/eslint/eslint-original.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/eslint.rgba"),
    },
    LogoAsset {
        key: "biome",
        source: "https://cdn.jsdelivr.net/npm/simple-icons@latest/icons/biome.svg",
        license: "CC0 1.0 (simple-icons)",
        bytes: include_bytes!("../assets/logos/biome.rgba"),
    },
    LogoAsset {
        key: "ruff",
        source: "https://cdn.jsdelivr.net/npm/simple-icons@latest/icons/ruff.svg",
        license: "CC0 1.0 (simple-icons)",
        bytes: include_bytes!("../assets/logos/ruff.rgba"),
    },
    LogoAsset {
        key: "deno",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/denojs/denojs-original.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/deno.rgba"),
    },
    LogoAsset {
        key: "ansible",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/ansible/ansible-original.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/ansible.rgba"),
    },
    LogoAsset {
        key: "kubernetes",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/kubernetes/kubernetes-plain.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/kubernetes.rgba"),
    },
    LogoAsset {
        key: "helm",
        source: "https://cdn.jsdelivr.net/npm/simple-icons@latest/icons/helm.svg",
        license: "CC0 1.0 (simple-icons)",
        bytes: include_bytes!("../assets/logos/helm.rgba"),
    },
    LogoAsset {
        key: "git",
        source: "https://cdn.jsdelivr.net/gh/devicons/devicon@latest/icons/git/git-original.svg",
        license: "MIT (devicon); brand logo is a trademark of its owner",
        bytes: include_bytes!("../assets/logos/git.rgba"),
    },
    LogoAsset {
        key: "editorconfig",
        source: "https://cdn.jsdelivr.net/npm/simple-icons@latest/icons/editorconfig.svg",
        license: "CC0 1.0 (simple-icons)",
        bytes: include_bytes!("../assets/logos/editorconfig.rgba"),
    },
];

/// Plugin id (catalog entry or installed plugin) to logo key manifest.
pub const PLUGIN_LOGOS: &[(&str, &str)] = &[
    ("ansible-lint", "ansible"),
    ("astro", "astro"),
    ("bandit", "python"),
    ("biome", "biome"),
    ("black", "python"),
    ("cargo-clippy", "rust"),
    ("cargo-fmt", "rust"),
    ("checkstyle", "java"),
    ("clangd", "cplusplus"),
    ("clojure-lsp", "clojure"),
    ("cmake-lsp", "cmake"),
    ("cppcheck", "cplusplus"),
    ("csharp-lsp", "csharp"),
    ("css-lsp", "css"),
    ("dart-flutter", "dart"),
    ("deno-fmt", "deno"),
    ("deno-lint", "deno"),
    ("detekt", "kotlin"),
    ("djlint", "python"),
    ("doc8", "python"),
    ("dockerfile-lsp", "docker"),
    ("editorconfig-checker", "editorconfig"),
    ("elixir-ls", "elixir"),
    ("elm-lsp", "elm"),
    ("esbonio", "python"),
    ("eslint", "eslint"),
    ("flake8", "python"),
    ("fsharp-lsp", "fsharp"),
    ("gitleaks", "git"),
    ("gleam-lsp", "gleam"),
    ("gopls", "go"),
    ("graphql-lsp", "graphql"),
    ("hadolint", "docker"),
    ("haskell-hls", "haskell"),
    ("helm-lint", "helm"),
    ("html-lsp", "html"),
    ("htmlhint", "html"),
    ("isort", "python"),
    ("java-lsp", "java"),
    ("json-lsp", "json"),
    ("kotlin-lsp", "kotlin"),
    ("ktlint", "kotlin"),
    ("kubeconform", "kubernetes"),
    ("lua-lsp", "lua"),
    ("markdown-lsp", "markdown"),
    ("mypy", "python"),
    ("nix-nil", "nix"),
    ("ocaml-lsp", "ocaml"),
    ("oxlint", "biome"),
    ("perl-lsp", "perl"),
    ("php-lsp", "php"),
    ("phpcs", "php"),
    ("phpstan", "php"),
    ("pmd", "java"),
    ("prettier", "prettier"),
    ("prisma-lsp", "prisma"),
    ("purescript-lsp", "purescript"),
    ("pylint", "python"),
    ("pyright", "python"),
    ("python-lsp", "python"),
    ("r-lsp", "r"),
    ("rstcheck", "python"),
    ("rubocop", "ruby"),
    ("ruby-lsp", "ruby"),
    ("ruff", "ruff"),
    ("ruff-format", "ruff"),
    ("rust-analyzer", "rust"),
    ("scala-metals", "scala"),
    ("scalafmt", "scala"),
    ("shellscript-lsp", "bash"),
    ("solidity-lsp", "solidity"),
    ("sql-lsp", "sql"),
    ("sqlfluff", "python"),
    ("svelte", "svelte"),
    ("swift-lsp", "swift"),
    ("terraform-fmt", "terraform"),
    ("terraform-lsp", "terraform"),
    ("texlab", "latex"),
    ("tflint", "terraform"),
    ("tinymist", "typst"),
    ("toml-lsp", "toml"),
    ("tsc", "typescript"),
    ("typescript-lsp", "typescript"),
    ("vim-lsp", "vim"),
    ("vue", "vue"),
    ("xml-lsp", "xml"),
    ("yaml-lsp", "yaml"),
    ("yamllint", "yaml"),
    ("zig-fmt", "zig"),
    ("zig-zls", "zig"),
    // 200-entry expansion (2026-12-27).
    ("groovy-lsp", "java"),
    ("d-lsp", "cplusplus"),
    ("ada-lsp", "java"),
    ("nim-lsp", "python"),
    ("odin-lsp", "cplusplus"),
    ("dhall-lsp", "haskell"),
    ("racket-lsp", "clojure"),
    ("cairo-lsp", "rust"),
    ("pascal-lsp", "java"),
    ("puppet-lsp", "ansible"),
    ("powershell-lsp", "bash"),
    ("starlark-lsp", "go"),
    ("wgsl-lsp", "cplusplus"),
    ("haxe-lsp", "java"),
    ("fennel-lsp", "lua"),
    ("pycodestyle", "python"),
    ("pyflakes", "python"),
    ("autoflake", "python"),
    ("xenon", "python"),
    ("interrogate", "python"),
    ("sphinx-build", "python"),
    ("robot-framework", "python"),
    ("behave", "python"),
    ("standard", "typescript"),
    ("xo", "typescript"),
    ("jest", "typescript"),
    ("mocha", "typescript"),
    ("html-validate", "html"),
    ("dprint", "typescript"),
    ("svelte-check", "svelte"),
    ("vue-tsc", "vue"),
    ("npm-audit", "typescript"),
    ("madge", "typescript"),
    ("spotbugs", "java"),
    ("google-java-format", "java"),
    ("ktfmt", "kotlin"),
    ("cargo-deny", "rust"),
    ("cargo-audit", "rust"),
    ("cargo-nextest", "rust"),
    ("golangci-lint", "go"),
    ("staticcheck", "go"),
    ("gofmt", "go"),
    ("go-vet", "go"),
    ("go-test", "go"),
    ("shellcheck", "bash"),
    ("shfmt", "bash"),
    ("clang-tidy", "cplusplus"),
    ("cpplint", "cplusplus"),
    ("ctest", "cmake"),
    ("checkov", "ansible"),
    ("kube-linter", "kubernetes"),
    ("yamlfmt", "yaml"),
    ("trufflehog", "git"),
    ("semgrep", "python"),
    ("alex", "markdown"),
    ("textlint", "markdown"),
    ("asciidoctor", "markdown"),
    ("mermaid-cli", "markdown"),
    ("graphviz", "markdown"),
    ("d2", "markdown"),
    ("mdbook", "markdown"),
    ("hugo", "markdown"),
    ("chktex", "latex"),
    ("statix", "nix"),
    ("php-cs-fixer", "php"),
    ("phpunit", "php"),
    ("rspec", "ruby"),
    ("hlint", "haskell"),
    ("ormolu", "haskell"),
    ("clj-kondo", "clojure"),
    ("luacheck", "lua"),
    ("stylua", "lua"),
    ("solhint", "solidity"),
    ("perlcritic", "perl"),
    ("xmllint", "xml"),
    // 302-entry curated expansion (2026-12-31).
    ("tailwindcss-lsp", "css"),
    ("emmet-lsp", "html"),
    ("esbuild-cli", "typescript"),
    ("vite-cli", "typescript"),
    ("webpack-cli", "typescript"),
    ("rollup-cli", "typescript"),
    ("postcss-cli", "css"),
    ("sass-compiler", "css"),
    ("knip-checker", "typescript"),
    ("lightningcss-cli", "css"),
    ("oxfmt-cli", "biome"),
    ("storybook-cli", "typescript"),
    ("angular-cli", "typescript"),
    ("nextjs-cli", "typescript"),
    ("nuxt-cli", "vue"),
    ("uvicorn-cli", "python"),
    ("fastapi-cli", "python"),
    ("poetry-cli", "python"),
    ("uv-python", "python"),
    ("maven-cli", "java"),
    ("spring-boot-cli", "java"),
    ("air-go-reload", "go"),
    ("grpcurl-cli", "go"),
    ("sqlite3-cli", "sql"),
    ("psql-client", "sql"),
    ("mysql-client", "sql"),
    ("duckdb-cli", "sql"),
    ("sqlc-gen", "sql"),
    ("atlas-db", "sql"),
    ("flyway-cli", "sql"),
    ("liquibase-cli", "sql"),
    ("lazygit-cli", "git"),
    ("delta-diff", "git"),
    ("gh-cli", "git"),
    ("glab-cli", "git"),
    ("git-cliff", "git"),
    ("commitizen-cli", "git"),
    ("pre-commit-cli", "git"),
    ("lefthook-cli", "git"),
    ("playwright-cli", "typescript"),
    ("cypress-cli", "typescript"),
    ("k6-load", "typescript"),
    ("newman-cli", "json"),
    ("cargo-tarpaulin", "rust"),
    ("cargo-llvm-cov", "rust"),
    ("coverage-py", "python"),
    ("hypothesis-py", "python"),
    ("maestro-mobile", "yaml"),
    ("appium-cli", "typescript"),
    ("bundletool-cli", "java"),
    ("jadx-decompiler", "java"),
    ("apktool-cli", "java"),
    ("gradle-profiler", "java"),
    ("r8-retrace", "java"),
    ("aapt2-inspector", "java"),
    ("fastlane-mobile", "ruby"),
    ("detox-mobile", "typescript"),
    ("task-runner", "yaml"),
    ("mise-env", "toml"),
    ("direnv-cli", "bash"),
    ("watchexec-cli", "bash"),
    ("hyperfine-bench", "bash"),
    ("yq-yaml", "yaml"),
    ("pandoc-cli", "markdown"),
    ("marp-cli", "markdown"),
    ("typst-cli", "typst"),
    ("swagger-cli", "yaml"),
    ("docusaurus-cli", "markdown"),
];

/// Look up the logo key for a plugin or language server id.
pub fn logo_key_for_plugin(plugin_id: &str) -> Option<&'static str> {
    PLUGIN_LOGOS
        .iter()
        .find(|(id, _)| *id == plugin_id)
        .map(|(_, key)| *key)
}

/// Look up a bundled logo asset by key.
pub fn asset(key: &str) -> Option<&'static LogoAsset> {
    LOGOS.iter().find(|logo| logo.key == key)
}

/// Look up the bundled logo for a plugin id.
pub fn logo_for_plugin(plugin_id: &str) -> Option<&'static LogoAsset> {
    logo_key_for_plugin(plugin_id).and_then(asset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_plugin_logo_maps_to_a_valid_asset() {
        for (plugin_id, key) in PLUGIN_LOGOS {
            let asset = asset(key)
                .unwrap_or_else(|| panic!("plugin {plugin_id} maps to missing logo {key}"));
            assert!(
                asset.is_valid(),
                "logo {key} for {plugin_id} has {} bytes",
                asset.bytes.len()
            );
            assert!(!asset.source.is_empty(), "logo {key} lost its source");
            assert!(!asset.license.is_empty(), "logo {key} lost its license");
        }
    }

    #[test]
    fn every_bundled_asset_is_complete_and_has_provenance() {
        assert!(
            LOGOS.len() >= 40,
            "expected broad logo coverage, got {}",
            LOGOS.len()
        );
        for logo in LOGOS {
            assert!(logo.is_valid(), "logo {} is truncated", logo.key);
            assert!(
                logo.source.starts_with("https://"),
                "logo {} source",
                logo.key
            );
            assert!(!logo.license.is_empty(), "logo {} license", logo.key);
        }
    }

    #[test]
    fn known_plugins_resolve_real_logos_and_unknown_plugins_fall_back() {
        for (plugin_id, key) in [
            ("dart-flutter", "dart"),
            ("python-lsp", "python"),
            ("typescript-lsp", "typescript"),
            ("rust-analyzer", "rust"),
            ("gopls", "go"),
            ("dockerfile-lsp", "docker"),
            ("terraform-lsp", "terraform"),
            ("vue", "vue"),
            ("svelte", "svelte"),
            ("markdown-lsp", "markdown"),
        ] {
            let logo = logo_for_plugin(plugin_id).expect("bundled logo");
            assert_eq!(logo.key, key);
            assert!(logo.is_valid());
        }
        assert!(logo_key_for_plugin("unknown-local-plugin").is_none());
        assert!(logo_for_plugin("").is_none());
        assert!(asset("not-a-logo").is_none());
    }

    #[test]
    fn catalog_coverage_spans_most_of_the_catalog() {
        let entries = crate::plugincatalog::entries();
        let covered = entries
            .iter()
            .filter(|entry| logo_for_plugin(entry.id).is_some())
            .count();
        assert!(
            covered * 2 >= entries.len(),
            "only {covered} of {} catalog entries have logos",
            entries.len()
        );
    }
}
