# Rust Studio Plugin SDK & Custom Plugins

Rust Studio keeps plugins isolated from the IDE executable: manifests are
declarative `plugin.toml` files (API `305`), custom plugin state lives under
`%APPDATA%\RustStudio\plugins\<id>\`, and custom repository settings live in
`%APPDATA%\RustStudio\plugin-repos.json`.

## Package Format (`.rstudio-plugin`)

A `.rstudio-plugin` archive is a deterministic, self-contained file handled by
`src/pluginpackage.rs` (zero external archive crates):

```text
RSTPLG01\n
<json-header-byte-length>\n
<canonical JSON header with schema, id, version, api, payload_sha256, files[]>
<concatenated file bytes in sorted relative path order>
```

On inspect, unpack, and install:
- Magic header and schema (`1`) are verified.
- Absolute paths, `..` traversal, backslashes, and duplicates are rejected.
- Every file SHA-256 and the total payload SHA-256 are verified.
- Manifest `id`, `version`, and API compatibility (`api <= host_api` and same
  major line) are checked.
- `disabled` markers survive plugin updates.

## SDK CLI Commands

```powershell
rstudio plugin new my-plugin --name "My Plugin" --template basic-tool --out .\my-plugin
rstudio plugin validate .\my-plugin
rstudio plugin check .\my-plugin
rstudio plugin test .\my-plugin
rstudio plugin pack .\my-plugin .\my-plugin-0.1.0.rstudio-plugin
rstudio plugin inspect .\my-plugin-0.1.0.rstudio-plugin
rstudio plugin install .\my-plugin-0.1.0.rstudio-plugin
rstudio plugin update .\my-plugin-0.2.0.rstudio-plugin
rstudio plugin enable my-plugin
rstudio plugin disable my-plugin
rstudio plugin uninstall my-plugin
rstudio plugin list
```

Templates: `basic-tool`, `lsp`, `theme-pack`, `rust-cli`.

## Custom Repositories (`plugin-repos.json`)

```json
{
  "schema": 1,
  "name": "Team Plugins",
  "description": "Internal Rust Studio plugin index",
  "plugins": [
    {
      "id": "my-plugin",
      "name": "My Plugin",
      "version": "1.0.0",
      "api": 305,
      "description": "Adds team checks.",
      "author": "Team",
      "category": "Build & Productivity",
      "platforms": ["windows", "linux", "macos"],
      "capabilities": ["project-read"],
      "tags": ["lint"],
      "package": "packages/my-plugin-1.0.0.rstudio-plugin",
      "sha256": "<64-char hex sha256>"
    }
  ]
}
```

```powershell
rstudio plugin repo add team D:\team-plugins
rstudio plugin repo list
rstudio plugin repo browse
rstudio plugin repo install D:\team-plugins my-plugin
rstudio plugin repo remove team
```

Remote `http://` and `https://` catalog URLs are rejected cleanly in offline
mode so no unexpected network traffic occurs.

## Contribution Tables (API 305)

- `[contributes.lsp.<lang>]`
- `[contributes.dap.<lang>]`
- `[contributes.run.<key>]`
- `[contributes.templates.<key>]`
- `[contributes.commands.<key>]`
- `[contributes.toolwindows.<key>]`
- `[contributes.filetypes]`
- `[contributes.settings.<key>]`
- `[contributes.grammars.<lang>]`
- `[contributes.themes.<key>]` (`label`, `mode`, `file`, `accent`, `background`, `panel`, `text`)
- `[contributes.icons.<key>]` (`label`, `style`, `path`)
- `[contributes.formatters.<lang>]` (`label`, `command`, `args`, `extensions`)

Optional top-level metadata: `description`, `author`, `license`, `homepage`,
`category`, `platforms`, `tags`.

## Working Examples

1. `examples/plugins/android-lint-helper` — tool window, command, settings.
2. `examples/plugins/midnight-slate-theme` — dark theme, `theme.json`, icon pack.
3. `examples/plugins/toml-toolkit-lsp` — LSP, formatter, filetype, grammar.
4. `examples/plugins/project-stats-rs` — native Rust companion CLI plugin.
