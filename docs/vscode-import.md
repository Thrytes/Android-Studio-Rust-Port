# Importing VS Code settings

Rust Studio has a **VS Code import wizard** plus two library helpers:
`vscodeimport::map_settings` and `Studio::import_portable_settings` for Rust
Studio's own portable JSON format.

Open the wizard from the **Welcome → Projects** tile **Import from VS Code**
(works without an open project), **Welcome → Plugins**, **Welcome → Settings**,
**Settings → Portable & import → Import from VS Code...**, the Plugin Manager or
the Marketplace-adjacent plugin pages. Every entry point calls the same
`Studio::open_vscode_import` wizard. If no VS Code user folder is found, the
wizard stays open with a clear message and accepts a typed folder path (with
**Detect** and **Preview** buttons). VS Code extension packages are never
executed; only manifests mapped to the Rust Studio catalog are written.

## VS Code import wizard

`Studio::open_vscode_import` detects a user folder under `%APPDATA%` (`Code`,
`Code - Insiders`, `VSCodium`) or accepts a typed path. `preview_vscode_import`
reads these files when present and produces a `VscodeImportPlan`:

- `settings.json` - JSONC (comments, trailing commas, leading BOM) mapped with
  `vscodeimport::map_settings`.
- `keybindings.json` - supported commands mapped into the active keymap
  profile; removals, chords and unknown commands are skipped.
- `snippets/*.json` - parsed into user snippets; unsupported prefixes or
  invalid files become warnings or skipped items.
- `extensions.json` - extension ids matched against the Rust Studio catalog;
  unmatched extensions are listed with a reason.

The wizard lets you select which categories to apply. `apply_selected_vscode_import`
(or `apply_vscode_import(selection)`) applies each selected part through the
existing appliers, persists settings/keymaps/snippets, installs only the
matched catalog manifests, and returns a `VscodeImportReport` whose summary
shows applied and skipped counts. Missing or invalid files are reported as
warnings, and the other categories still import. Errors are shown in the
dialog; nothing is applied when no preview exists.

### Exact settings mapping

`vscodeimport::map_settings(json) -> Result<Mapped, String>` maps only keys
with identical meaning:

| VS Code key | Rust Studio key |
| --- | --- |
| `editor.fontSize` | `editor.fontSize` |
| `editor.tabSize` | `editor.tabSize` |
| `editor.formatOnSave` | `editor.formatOnSave` |

- Scalar values (string, number, boolean) are stringified. Objects, arrays and
  `null` skip the key, even when the key is mapped.
- Every other VS Code key is skipped (for example `editor.wordWrap`,
  `editor.lineNumbers`, `workbench.colorTheme`, `files.exclude`).
- Malformed JSON is `invalid VS Code settings JSON: ...`; a non-object top
  level is `VS Code settings must be a JSON object.`.
- `Mapped::applied` is a sorted map; `Mapped::skipped` is sorted.

## Portable settings import (Settings dialog)

**Settings → Portable & import → Import** applies Rust Studio's own format: a
flat JSON object whose values are all strings. **Export** writes that format.

```json
{
  "editor.fontSize": "16",
  "editor.tabSize": "2",
  "editor.formatOnSave": "true"
}
```

`Studio::import_portable_settings` behaviour:

- A non-string value is refused with `<key> must be a string value.` and
  nothing is applied.
- A top-level value that is not an object is refused with
  `Expected a JSON object of settings.`.
- Machine-local paths and secrets are refused (by key marker such as `token`
  or `jdk`, or by an absolute-path value).
- Unknown keys are ignored and keep the receiver's value.
- Known keys are applied (`editor.fontSize` clamps to 8..=28, `editor.tabSize`
  to 1..=8); the returned list holds only the keys the file named and that
  were applied, in sorted key order, and the Settings dialog shows
  `Imported N setting(s): key1, key2`.
- JSONC is **not** accepted here: comments and trailing commas are a parse
  error.

## What does not work

- VS Code extension code is not run. Extensions only map to Rust Studio
  catalog manifests where the wizard finds a supported equivalent; other
  extensions are reported as unsupported.
- Keybindings that use multi-key chords, removals or commands Rust Studio does
  not implement are skipped (not imported).
- Snippets keep Rust Studio's snippet format after conversion; VS Code-only
  snippet features that have no Rust Studio equivalent are not guaranteed.
- The portable JSON importer does not accept JSONC or non-string values; use
  the VS Code wizard for a real `settings.json`.

Dart/Flutter tooling is delivered through Rust Studio plugins - see
[flutter.md](flutter.md). Plugin catalogs and installation are described in
[plugins.md](plugins.md).

## Tests

- `tests/vscode_import.rs` - 16 tests covering settings/keybindings/snippets/
  extensions mapping, the preview/apply wizard, selection handling, missing
  folders and warnings, plus the portable importer format.
