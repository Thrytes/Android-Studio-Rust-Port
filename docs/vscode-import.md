# Importing VS Code settings

There is **no VS Code importer in Rust Studio**. What exists is a library
function that maps a VS Code `settings.json` into Rust Studio's portable
settings, plus the portable settings import in the Settings dialog. This page
documents both, and nothing else.

## What works today

### `vscodeimport::map_settings` (library function only)

`src/vscodeimport.rs` exposes `map_settings(json: &str) -> Result<Mapped, String>`.
It accepts VS Code's `settings.json` as JSONC (line and block comments,
trailing commas and a leading BOM are tolerated), requires a top-level JSON
object, and returns:

- `applied` - Rust Studio portable key -> stringified value, sorted by key;
- `skipped` - keys that were not applied, sorted by key.

Mapping table (exact - these are the only keys it maps):

| VS Code key | Rust Studio key |
| --- | --- |
| `editor.fontSize` | `editor.fontSize` |
| `editor.tabSize` | `editor.tabSize` |
| `editor.formatOnSave` | `editor.formatOnSave` |

Value and skip rules:

- Scalar values are stringified: a string as-is, a number as its JSON text
  (`14`, `13.5`), a boolean as `true` / `false`.
- A key is skipped when it is not in the mapping table - every other VS Code
  key, including near misses like `editor.wordWrap`.
- A key is also skipped when its value is an object, an array or `null`, even
  if the key is mapped (`{"editor.fontSize": {"value": 14}}` skips
  `editor.fontSize`).

Malformed JSON is `invalid VS Code settings JSON: ...`; valid JSON whose
top-level value is not an object (`[]`, `null`, `"text"`) is
`VS Code settings must be a JSON object.`.

No UI calls `map_settings`: there is no menu item, button or command for it.

### Portable settings import (Settings dialog)

Settings -> Portable settings -> Import applies Rust Studio's own format: a
flat JSON object whose values are all strings. Export in the same section
writes that format.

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

Tested by: `tests/vscode_import.rs` (10 tests).

## What does not work

- **No VS Code import UI** - no product code reads a VS Code user directory.
- **`keybindings.json` - not supported.** Keybindings are not imported.
- **Snippets (`snippets/*.json`) - not supported.** There is no snippet
  import.
- **Extensions (`extensions.json`) - not supported.** VS Code extensions do
  not run in Rust Studio; see [plugins.md](plugins.md).
- **No end-to-end conversion.** A real VS Code `settings.json` is rejected by
  the portable importer (non-string values, JSONC). `map_settings` handles it
  but is not wired to the importer, so the portable JSON has to be written by
  hand.

Dart/Flutter tooling is delivered differently, through Rust Studio plugins -
see [flutter.md](flutter.md).

## Worked example

`settings.json`:

```jsonc
// VS Code user settings
{
    "editor.fontSize": 14,
    "editor.tabSize": 4,
    "editor.formatOnSave": true,
    "editor.wordWrap": "on",
    "editor.lineNumbers": "relative",
    "editor.rulers": [80, 120],
    "workbench.colorTheme": "Default Dark Modern",
    "files.exclude": {
        "**/.git": true
    },
}
```

`map_settings` result:

applied (sorted):

| Rust Studio key | Value |
| --- | --- |
| `editor.fontSize` | `"14"` |
| `editor.formatOnSave` | `"true"` |
| `editor.tabSize` | `"4"` |

skipped (sorted): `editor.lineNumbers`, `editor.rulers`, `editor.wordWrap`,
`files.exclude`, `workbench.colorTheme`.

`applied` is already key -> string, the same shape the portable importer
accepts, so the portable file for those entries would be:

```json
{
  "editor.fontSize": "14",
  "editor.formatOnSave": "true",
  "editor.tabSize": "4"
}
```

No code writes that file for you.

## Troubleshooting

- **`editor.wordWrap` is skipped** - it is an enum (`off`, `on`,
  `wordWrapColumn`, `bounded`), while Rust Studio's nearest key
  `editor.softWrap` is a boolean. Not the same setting, so it is not guessed.
- **`workbench.colorTheme` is skipped** - it names a theme, while Rust
  Studio's `theme.light` is a boolean (and `preview.theme` is a different
  concept). No identical counterpart.
- **`files.exclude` is skipped** - it is a map of glob patterns used to hide
  files. Rust Studio's nearest key `search.excludes` is a semicolon-separated
  list of folder names for search, which is not the same setting. The value is
  also an object, so it would be skipped anyway.
- **`editor.fontSize must be a string value.`** - a real VS Code
  `settings.json` was given to the portable importer, which only takes string
  values.
- **Import fails on a file with comments** - portable import does not accept
  JSONC. Remove comments and trailing commas first, or read the file with
  `map_settings`, which does accept JSONC.
- **`Expected a JSON object of settings.`** - the file is an array, e.g.
  `keybindings.json` or `extensions.json`, or a top-level `null`/string.
- **`invalid VS Code settings JSON: ...`** - `map_settings` got malformed JSON
  (empty input, unbalanced braces, single-quoted keys).
- **`VS Code settings must be a JSON object.`** - `map_settings` got valid
  JSON whose top-level value is an array, `null` or a string.
- **Nothing changed after importing unknown keys** - unknown keys are ignored
  by design; the Settings dialog lists only what was applied.
