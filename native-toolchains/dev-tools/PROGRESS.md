# Native developer tools (`rstudio-devtools`) — progress

Date: 2026-12-30

| Measure | Count / status |
|---|---|
| Native tool-window entries | **98** (Batches C: 18 + D: 20 + E: 20 + F: 20 + G: 20) |
| Shared executable | `rstudio-devtools.exe` (v0.1.0, **1,363,456 bytes**, SHA-256 `51135e6f343977b6e870224476edb44579aae572ec49dd51f486adfaef4e9614`) |
| Generated manifests | **98** under `manifests/` |
| Crate tests (`cargo test --offline`) | **11 passed, 0 failed** |
| Self-test (`--self-test`) | **PASS: 98 tools** |
| External provider backups | Preserved as `plugin.external.toml` and restored on uninstall |

## Scope notes

- All 98 tools are offline Rust implementations of everyday rules, static heuristics, schema/cycle/clone checks, and conservative formatting.
- Full compiler/type-checker/AST parity remains outside this crate; original external providers stay preserved in `plugin.external.toml` and are restored on uninstall.
