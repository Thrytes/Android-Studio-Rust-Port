# Plugin Marketplace

The **Marketplace** dialog (Build panel → Plugin Registry → **Marketplace**)
is the one-click way to find and install plugins, in the spirit of VS Code's
Extensions view:

- a search box filters by name, id, publisher, description or tag;
- each result shows name, publisher, version, description, tags and an
  **Install** button;
- installed entries are marked **Installed**;
- installing writes the plugin's `plugin.toml` into the per-user plugin folder
  and reloads the registry, so the plugin is live immediately.

## Sources

The default listing is the built-in catalog (`src/plugincatalog.rs`): 32
plugins (26 language servers, 6 tool-window tools). An external listing is
merged in when the `RUSTUDIO_MARKETPLACE` environment variable points at a
JSON file:

```json
{
  "plugins": [
    {
      "id": "my-plugin",
      "name": "My Plugin",
      "publisher": "acme",
      "version": "1.0.0",
      "description": "Does things.",
      "tags": ["lsp", "go"],
      "manifest": "id = \"my-plugin\"\napi = 305\ncapabilities = [\"spawn\", \"project-read\", \"project-write\"]\n..."
    }
  ]
}
```

Each entry needs `id`, `name`, `publisher`, `version`, `description` and one
of:

- `manifest` — the inline `plugin.toml` text, or
- `download_url` — a URL that returns a `plugin.toml`, fetched with `curl.exe`
  (Windows ships it) at install time.

The manifest is parsed and validated before it is written, and an existing
plugin folder is never overwritten.

## Headless

The MCP server exposes `search_plugins` (query + installed state) in addition
to `plugin_catalog`, `install_plugin` and `list_plugins`.

## Notes

A marketplace entry is a manifest: the actual language server / tool binary is
still expected on PATH (or in the plugin's own folder). Binary plugin packages
and signing are not part of the marketplace yet.
