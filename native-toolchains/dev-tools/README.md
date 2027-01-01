# Native developer tools (`rstudio-devtools`)

Shared Rust CLI bundle providing offline, zero-external-runtime implementations for **98 catalog tool-window entries** (Batches C, D, E, F, G) in Rust Studio.

Release binary: `dist/rstudio-devtools.exe` (**1,363,456 bytes**, SHA-256 `51135e6f343977b6e870224476edb44579aae572ec49dd51f486adfaef4e9614`).

## Included batches (98)

- **Batch C (18):** `editorconfig-checker`, `markdownlint-cli2`, `markdown-link-check`, `mdformat`, `codespell`, `typos`, `alex`, `doc8`, `rstcheck`, `yamllint`, `yamlfmt`, `xmllint`, `htmlhint`, `html-validate`, `hadolint`, `gitleaks`, `checkmake`, `sqlfluff`.
- **Batch D (20):** `pycodestyle`, `pyflakes`, `flake8`, `autoflake`, `pydocstyle`, `interrogate`, `radon`, `xenon`, `bandit`, `isort`, `clang-format`, `google-java-format`, `ktfmt`, `ktlint`, `detekt`, `checkstyle`, `shellcheck`, `shfmt`, `stylelint`, `trufflehog`.
- **Batch E (20):** `cppcheck`, `cpplint`, `pmd`, `luacheck`, `stylua`, `solhint`, `chktex`, `statix`, `protolint`, `cspell`, `vale`, `textlint`, `jscpd`, `madge`, `kube-linter`, `ansible-lint`, `spectral`, `terraform-fmt`, `tflint`, `djlint`.
- **Batch F (20):** `prettier`, `eslint`, `biome`, `oxlint`, `standard`, `xo`, `depcheck`, `deno-lint`, `deno-fmt`, `dprint`, `vulture`, `pylint`, `yamale`, `helm-lint`, `kubeconform`, `perlcritic`, `scalafmt`, `zig-fmt`, `gofmt`, `ormolu`.
- **Batch G (20):** `hlint`, `clj-kondo`, `rubocop`, `phpcs`, `php-cs-fixer`, `phpstan`, `spotbugs`, `buf`, `golangci-lint`, `staticcheck`, `go-vet`, `clang-tidy`, `black`, `ruff`, `ruff-format`, `mypy`, `pyright`, `tsc`, `svelte-check`, `vue-tsc`.

## Usage

```bash
rstudio-devtools --version
rstudio-devtools --list
rstudio-devtools --self-test
rstudio-devtools --emit-manifests manifests
rstudio-devtools <tool> [--check|--fix|--json|--config PATH|--max-line-length N] [PATH...]
```

## Scope and honesty

All 98 tools are genuine offline Rust implementations of core parsing, static checks, duplicate/cycle analysis, schema validation, and conservative formatting. They do not claim full rule-by-rule parity with upstream AST, type-solver, schema, or network-enabled tools. Original external manifests remain preserved as `plugin.external.toml` and are restored on uninstall.
