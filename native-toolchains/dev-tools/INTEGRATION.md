# Native developer tools (`rstudio-devtools`) — integration

Status: **Batches C–G integrated (98 tool-window entries)** into Rust Studio's catalog, marketplace installer, `pluginverify`, MCP server (`plugin_list_commands`, `plugin_verify`, `run_plugin`), and uninstall restoration path.

- Executable: `native-toolchains/dev-tools/dist/rstudio-devtools.exe` (**1,363,456 bytes**, SHA-256 `51135e6f343977b6e870224476edb44579aae572ec49dd51f486adfaef4e9614`), embedded once in `src/plugincatalog_data.rs`.
- Manifests: 98 generated TOML files under `native-toolchains/dev-tools/manifests/`, embedded via `native_tool_manifest(id)`.
- Every manifest declares both `[contributes.toolwindows.<key>]` and `[contributes.run.<key>]`.
- External manifests are preserved as `plugin.external.toml` and restored on uninstall.
