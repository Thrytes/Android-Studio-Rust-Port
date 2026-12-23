# Writing a plugin manifest

A Rust Studio plugin is a directory containing a `plugin.toml` manifest (plus
optional assets). The manifest is read by `src/pluginmanifest.rs`, loaded by
`src/pluginregistry.rs` and installed under
`%APPDATA%\RustStudio\plugins\<id>\`. Nothing is compiled and no plugin code
runs inside the IDE: every contribution describes a child process or a file
mapping.

For the plugin system as a whole see [`plugins.md`](plugins.md); for the
Dart/Flutter walkthrough see [`flutter.md`](flutter.md).

## Manifest syntax

The reader is a small, line-oriented TOML subset kept to `std`:

- `#` comments (a `#` inside a double-quoted string is not a comment) and
  blank lines;
- `key = "value"` - double-quoted strings, with `\"`, `\\`, `\n`, `\t`, `\r`
  unescaped (an unknown escape such as `\q` stays literal);
- `key = 1` - unsigned integers only;
- `key = ["a", "b"]` - arrays of quoted strings (empty array and trailing
  comma allowed);
- `[table.header]` lines.

A UTF-8 BOM is stripped and CRLF line endings parse the same as LF.

Table headers are comment-stripped too, so a language key containing `#` (e.g. `c#`) is invalid - use `csharp`.
Bare TOML keys cannot contain `#` anyway, and quoted keys are not supported by the parser.

Unknown keys and unknown tables are **ignored**, not rejected, so a manifest
written for a newer host still loads on an older one. Values the reader does
not understand (booleans, inline tables) are only skipped when their key is
unknown; a known key with a bad value is an error.

## Top-level fields

| Field | Required | Type | Meaning |
| --- | --- | --- | --- |
| `id` | yes | string | Unique plugin id, e.g. `dart-flutter`. Must be non-empty after trimming. |
| `name` | no | string | Display name. Defaults to `id` when omitted. |
| `version` | no | string | Plugin version, e.g. `0.1.0`. Defaults to the empty string. |
| `api` | yes | integer | Host plugin API the manifest was written against. See [API version](#api-version). |
| `capabilities` | no | array of strings | Permissions the host should enforce, e.g. `["spawn", "project-read"]`. Parsed and kept; enforcement is still planned (M4). |

Only these five keys exist in the parsed schema. Anything else at the top
level - `description`, `author`, `legacy_intellij_id`, a boolean - is skipped
without error and is not stored in the manifest.

`id` and `api` are the only required fields. A manifest with both is valid
even if it contributes nothing:

```toml
id = "hello-lsp"
api = 305
```

Here `name` becomes `hello-lsp` and `version` is empty. The parser and the
registry accept that, but `src/plugininstall.rs` (`list`, `set_enabled` and
`install_from`) needs a non-empty `id` **and** `version`: `list` skips a
manifest with an empty version, and `install_from` refuses it with
`<path> is not a valid plugin manifest`. Give an installed plugin a version
such as `0.1.0`.

## API version

The API number packs a major and a minor as `<major> * 100 + <minor>`. The host
version is `HOST_PLUGIN_API = 305` in `src/pluginlifecycle.rs` - API 3.5.

Compatibility is decided per major line, i.e. by `api / 100`:

- `pluginregistry::load_dir` accepts a manifest when
  `api / 100 == HOST_PLUGIN_API / 100`, so any `300`-`399` manifest loads on
  the 3.5 host. A mismatch is skipped **silently** - no dialog entry, no error.
- `pluginmanifest::compatible(manifest, host_api)` is stricter: it also
  requires `manifest.api <= host_api`, so a `399` plugin is skipped by that
  helper on a `305` host even though the registry would load it.
- `pluginlifecycle::install` refuses a plugin from another major line when
  plugins are already installed:
  `plugin 'b' targets API 400, installed 'a' targets API 300`.

Write `api = 305` unless you deliberately target an older minor of the 3.x
line.

## Contribution tables

Except for the single `[contributes.filetypes]` table, each contribution is a
table whose header key becomes the contribution's language or id. A key may
itself contain dots - everything after the table prefix is joined back, so
`[contributes.lsp.foo.bar]` is language `foo.bar`. Repeating the same table
merges into one contribution.

### `[contributes.lsp.<language>]` - language server

| Key | Required | Type | Meaning |
| --- | --- | --- | --- |
| `command` | yes | string | Executable to start. |
| `args` | no | array | Arguments passed to it. |

```toml
[contributes.lsp.dart]
command = "dart"
args = ["language-server", "--protocol=lsp"]
```

A contribution without `command` is rejected at parse time. A table with no
language suffix (`[contributes.lsp]`) is ignored.

### `[contributes.dap.<language>]` - debug adapter

Same keys as `lsp`.

```toml
[contributes.dap.dart]
command = "flutter"
args = ["debug-adapter"]
```

### `[contributes.run.<id>]` - run configuration

| Key | Required | Type | Meaning |
| --- | --- | --- | --- |
| `label` | no | string | Label in the run menu. Defaults to the table key. |
| `command` | yes | string | Command template; expands `{device}` and `{project}` only. |
| `requires` | no | array | Inputs that must exist before the run. Only `device` is enforced today. |

```toml
[contributes.run.flutter]
label = "Flutter Run"
command = "flutter run -d {device}"
requires = ["device"]
```

Run commands expand only `{device}` (the selected device serial, or empty when
none is selected) and `{project}` (the project root). `requires = ["device"]`
refuses a run with `Select a device first.` while no device is selected. Any
other placeholder - for example `{file}` - is an error:
`unknown placeholder '{file}'`. Doubled braces `{{` and `}}` are literal braces.

### `[contributes.templates.<id>]` - project template

| Key | Required | Type | Meaning |
| --- | --- | --- | --- |
| `label` | no | string | Label in the new-project wizard. Defaults to the table key. |
| `command` | yes | string | Command template; expands `{org}`, `{name}`, `{project}` and `{device}`. |

```toml
[contributes.templates.flutter_app]
label = "Flutter App"
command = "flutter create --org {org} {name}"
```

Template commands expand `{org}` (the package name without its last segment),
`{name}` (the app name, which must be a valid lowercase Dart package name),
`{project}` (the destination folder) and `{device}` (always empty: a template
creates a project rather than deploying one). Any other placeholder is rejected
with `unknown placeholder '{name}'`.

### `[contributes.commands.<id>]` - named command

| Key | Required | Type | Meaning |
| --- | --- | --- | --- |
| `label` | no | string | Display label. Defaults to the table key. |
| `command` | yes | string | Command text. Stored as written; not executed yet. |

```toml
[contributes.commands.flutter_hot_reload]
label = "Flutter Hot Reload"
command = "flutter hot-reload"
```

A contribution without `command` is rejected with
``command contribution `contributes.commands.<id>` is missing the required `command` field``;
repeating the table merges. Commands are parsed, validated and written back by
`to_text`, but they are not registered in `Registry`, not expanded, and not
listed in any UI (no command palette or run-picker entry yet). The manifest
`summary` does not count commands either.

### `[contributes.filetypes]` - extension to language

Every key is a file extension, every value a language id (quoted string).

```toml
[contributes.filetypes]
dart = "dart"
kt = "kotlin"
```

The built-in extension table and how it interacts with this one are listed
under [Supported language ids](#supported-language-ids).

### Not contribution kinds (yet)

`[contributes.toolwindows.*]`, `[contributes.grammars.*]` and a settings
surface are **not** parsed. They fall into the unknown-table bucket and are
ignored; grammar, tool-window and settings support is planned for M3 in
[`plugins.md`](plugins.md). The parsed `[contributes.commands.*]` table (above)
is only stored in the manifest model and is not wired to any UI yet.

## Supported language ids

Routing a file to a language server uses two tables:

- the extension-to-language table in `language_id` (`src/lsp.rs`), and
- the plugin's `[contributes.filetypes]`, which takes precedence for its
  declared extensions: `src/studio.rs::plugin_lsp_for` calls
  `pluginlsp::language_matches_with_filetypes` over the registry servers with
  the registry's filetypes, and `lsp_did_open` sends `server.language`. The
  function consults the plugin table first, and if any entry matches the path's
  extension (compared case-insensitively) only those entries decide - an
  extension claimed for another language does not fall back to the built-in
  table. Without an entry, `language_id` decides.
  One exception: `lsp_did_open` (`src/studio.rs`) checks
  `crate::lsp::language_id(path) == Some("kotlin")` before `plugin_lsp_for`,
  so a plugin filetype cannot preempt the Kotlin server for `.kt`/`.kts`.
  `pluginlsp::language_matches` is the same check with no plugin table, i.e.
  built-in only.

A language id is the same key used by `[contributes.lsp.<language>]` and
`[contributes.dap.<language>]`, so a `kotlin` file is offered to the `kotlin`
server. The built-in table currently maps these extension families (the
extension is lowercased first, so `.JSON` matches `json`):

| Extensions | Language id |
| --- | --- |
| `kt`, `kts` | `kotlin` |
| `java` | `java` |
| `xml` | `xml` |
| `gradle` | `groovy` |
| `dart` | `dart` |
| `py` | `python` |
| `ts`, `tsx` | `typescript` |
| `js`, `jsx`, `mjs`, `cjs` | `javascript` |
| `json`, `jsonc` | `json` |
| `yaml`, `yml` | `yaml` |
| `html`, `htm` | `html` |
| `css` | `css` |
| `md`, `markdown` | `markdown` |
| `rs` | `rust` |
| `cpp`, `cc`, `cxx`, `hpp`, `hh` | `cpp` |
| `c` | `c` |
| `sh` | `shellscript` |
| `toml` | `toml` |
| `go` | `go` |
| `rb` | `ruby` |
| `php` | `php` |
| `swift` | `swift` |
| `cs` | `csharp` |
| `lua` | `lua` |
| `sql` | `sql` |
| `vue` | `vue` |
| `svelte` | `svelte` |
| `scss` | `scss` |
| `less` | `less` |
| `Dockerfile` (file name, no extension) | `dockerfile` |

The file-name match is also case-insensitive, but exact: `docker/Dockerfile`
maps to `dockerfile`, while `Dockerfile.dev` does not. Any other unknown
extension, and a file with no extension, is `None`: no language id is assigned,
so no language server is matched for it.

## Install location

Plugins live in `<home>\RustStudio\plugins\<id>\`. On Windows the home is
`%APPDATA%` (`src/studio.rs::plugins_dir`), so the full path is:

```text
%APPDATA%\RustStudio\plugins\<plugin-id>\plugin.toml
```

`src/plugininstall.rs::plugins_dir` builds the same path as
`home/RustStudio/plugins`. For a manual install the directory name does not
have to match `id`; `install_from` copies into `dir/<id>` and rejects ids that
are not safe directory names (empty, leading `.`, containing `..` or any of
`/ \ : < > " | ? *`) with
`plugin id '<id>' is not a safe directory name`.

The folder is scanned at startup (`load_default_plugins` in
`src/studio.rs`, called from `src/bin/rust_studio.rs`). The Plugins dialog's
Reload button rescans it without a restart (`Studio::reload_plugins` ->
`Registry::reload_from_dir`): host adapters survive, a `disabled` folder stays
skipped, and Reload reports in the main studio banner (`Plugins reloaded.` on
success, or the error text on failure), not inside the Plugins window. A
manifest parse error is recorded in the registry error list and returned as the
error; an unreadable path returns `Err` and keeps the old registry.

### The `disabled` marker

A file literally named `disabled` next to `plugin.toml` turns the plugin off:

- `disabled` present -> `Registry::load_dir` skips the folder before parsing;
  nothing is registered and no process is launched. The skip is silent.
- `disabled` absent -> the plugin is loaded at startup.

`src/plugininstall.rs` manages the marker: `list` reports `enabled: false`
when it exists, `set_enabled` creates or removes it, and `install_from`
preserves it on an update so upgrading never silently re-enables a plugin the
user turned off.

Separately, the extension listing kept in `workspace.json` (the
`pluginlifecycle` line format `id version api=305 enabled|disabled`) carries
its own per-line flag; `parse` treats a missing flag as enabled and `to_text`
always writes one.

## Minimal complete example

A working manifest with one language server, one run target and one filetype:

```toml
id = "hello-lsp"
name = "Hello LSP"
version = "0.1.0"
api = 305
capabilities = ["spawn"]

[contributes.lsp.hello]
command = "hello-langserver"
args = ["--stdio"]

[contributes.run.hello]
label = "Hello File"
command = "hello {project}/main.hello"

[contributes.filetypes]
hello = "hello"
```

## Checking a manifest

`pluginmanifest` exposes the pure functions:

- `parse(&str) -> Result<Manifest, String>` - errors carry a 1-based line
  number for syntax problems (`line 2: ...`) or a plain message for missing
  required data.
- `to_text(&Manifest) -> String` - canonical TOML; re-parsing it returns the
  same manifest.
- `summary(&Manifest) -> String` - e.g.
  `dart-flutter 0.1.0 (api 305): 1 lsp, 1 dap, 1 run, 1 template, 1 filetype`.
  Commands are not included in the counts.
- `compatible(&Manifest, host_api) -> bool`.

The loaded registry summarises as
`N plugin(s), N server(s), N error(s)` in the Plugins dialog.

## Troubleshooting

| Symptom | Cause | Fix |
| --- | --- | --- |
| Plugins dialog lists `<path>: line N: ...` or a missing-field message | **Parse error**. Malformed TOML subset, a known key with the wrong type, missing `id` or `api`, or a contribution table without `command`. The scan continues with the other folders. | Read the line number in the message. Common ones: `` expected `key = value` ``, `` table header is missing the closing `]` ``, `` `api` must be a number, e.g. api = 1 ``, `` `capabilities` must be an array of quoted strings, e.g. ["a", "b"] ``. Add the missing field or fix the line. |
| Plugin missing from the dialog, no error shown | **API mismatch**. `api / 100` is not the host's major line (`305 / 100 == 3`), so the folder is skipped silently. Or the `disabled` marker exists (also silent). | Set `api = 305` (or another 3.x value) and delete `%APPDATA%\RustStudio\plugins\<id>\disabled`, then restart. |
| Plugin loads but its server never starts | **Server not starting**. The executable named by `command` is not on `PATH` or cannot be spawned; the studio records `could not start language server: ...`. On Windows `.bat`/`.cmd` shims are resolved through `PATHEXT`. | Check `command`, put it on `PATH`, or use an absolute path. Restart and retry. |
| Second plugin folder with the same `id` never loads | **Duplicate id**. Folders are scanned in sorted order and the first id wins; the later folder is skipped silently. `install_from` refuses the same or an older version (`plugin '<id>' <v> is already installed, source has <v>`), and `pluginlifecycle::install` returns `plugin '<id>' is already installed`. | Remove the old folder (or bump the new manifest's `version`) before installing. |
| `plugin '<id>' targets API ..., installed '...' targets API ...` on install | The new plugin is on another API major line than the already installed set. | Install only plugins on the same major line, or remove the incompatible ones first. |

See also [`plugins.md`](plugins.md) for the registry rules and security model,
and [`flutter.md`](flutter.md) for the Dart/Flutter setup.
