# Native file plugins — final acceptance report

The existing native-file-plugins claim remains in place. Status covers the scoped offline server behavior. The IDE column records only proven headless Studio actions. The graphical interface has not been exercised. See [language limits](README.md) and [host routing and regression instructions](INTEGRATION.md).

All source paths are under src/, fixture names under fixtures/. Every language uses languages.rs and engine.rs with regex, plus server.rs, protocol.rs and types.rs with serde and serde_json. Additional paths include the structured handlers or their focused tests. Every language has fixture_languages in tests/behavior.rs and languages in tests/wire.py. tests/cases.json holds malformed cases and expected names. The formatting test uses inline input and exact output in tests/wire.py alongside the sample files. All formatters share the same server transport.

| # | Entry | Status | Source | Fixture | Test | Limitations / deps | Integration readiness | IDE proof |
|---|---|---|---|---|---|---|---|---|
| 1 | JSON | Implemented and tested | lang/json.rs | app.json | languages | strict syntax / serde_json | Declared suffixes | Hover |
| 2 | YAML | Implemented and tested | lang/yaml.rs | app.yaml | languages | bounded CST / yaml_parser | Declared suffixes | Hover |
| 3 | TOML | Implemented and tested | lang/toml.rs | app.toml | languages | line keys / toml | Declared suffixes | Hover |
| 4 | INI | Implemented and tested | engine.rs | app.ini | languages | section checks | Declared suffixes | Hover |
| 5 | XML | Implemented and tested | lang/xml.rs | app.xml | languages | qualified tags / roxmltree | Declared suffixes | Hover |
| 6 | Markdown | Implemented and tested | format.rs | guide.md | languages | ATX and fences | Declared suffixes | Hover |
| 7 | HTML | Implemented and tested | engine.rs | index.html | languages | tags and quoted IDs | Declared suffixes | Hover |
| 8 | CSS | Implemented and tested | engine.rs | theme.css | languages | simple selectors | Declared suffixes | Hover |
| 9 | Dockerfile | Implemented and tested | engine.rs | Dockerfile.dev | languages | first bindings | Dockerfile only or suffix | Hover Dockerfile |
| 10 | Makefile | Implemented and tested | engine.rs | GNUmakefile | languages | simple targets | mk / mak | Hover .mk |
| 11 | Bash | Implemented and tested | engine.rs | .bashrc | languages | function headers | sh / bash | Hover .sh |
| 12 | SQL | Implemented and tested | engine.rs | schema.sql | languages | unquoted DDL | Declared suffixes | Hover |
| 13 | GraphQL | Implemented and tested | engine.rs | app.graphql | languages | named operations | Declared suffixes | Hover |
| 14 | Lua | Implemented and tested | engine.rs | app.lua | languages | basic locals | Declared suffixes | Hover |
| 15 | HCL, including Terraform | Implemented and tested | engine.rs | main.tf | languages | literal labels | Declared suffixes | Hover |
| 16 | Protocol Buffers | Implemented and tested | engine.rs | api.proto | languages | schema names | Declared suffixes | Hover |
| 17 | CMake | Implemented and tested | engine.rs | CMakeLists.txt | languages | literal targets | cmake suffix | Hover .cmake |
| 18 | Properties files | Implemented and tested | engine.rs | app.properties | languages | escaped separators | Declared suffixes | Hover |
| 19 | CSV, including TSV language support | Implemented and tested | lang/csv.rs | app.csv, app.tsv | languages | headers / csv | Declared suffixes | Hover both |
| 20 | CSV/TSV formatter | Implemented and tested | format.rs | app.csv, app.tsv | formatting | fixed width / csv | Declared suffixes | Format both |
| 21 | JSON formatter | Implemented and tested | format.rs, jsonformat.rs | app.json | formatting | four spaces / serde_json | jsonc only | Format .jsonc only |
| 22 | XML formatter | Implemented and tested | format.rs, xmlformat.rs | app.xml | formatting | conservative / roxmltree | svg / xsd / xsl | Format .svg only |
| 23 | YAML formatter | Implemented and tested | format.rs, lang/yaml.rs | app.yaml | formatting | colon spaces / yaml_parser | Declared suffixes | Format .yaml |
| 24 | Markdown formatter | Implemented and tested | format.rs | guide.md | formatting | ATX spacing | Declared suffixes | Format .md |
| 25 | EditorConfig | Implemented and tested | engine.rs | .editorconfig | languages | glob sections | suffix only | Hover rules.editorconfig |
| 26 | Mermaid | Implemented and tested | engine.rs | flow.mmd | languages | flowcharts | Declared suffixes | Hover |
| 27 | DOT / Graphviz | Implemented and tested | engine.rs | net.dot | languages | explicit nodes | Declared suffixes | Hover |
| 28 | GLSL | Implemented and tested | engine.rs | scene.vert | languages | basic bindings | Declared suffixes | Hover |
| 29 | WGSL | Implemented and tested | engine.rs | scene.wgsl | languages | basic bindings | Declared suffixes | Hover |
| 30 | Starlark | Implemented and tested | engine.rs | BUILD.bazel | languages | first load binding | bazel / bzl / star | Hover BUILD.bazel |

## Verification

Phase 1 passed. Reproduced 62 errors, enabled TOML serde and unified registry. cargo build --locked, rustc --edition 2021 tests/host/check.rs -o target/host.exe then target/host.exe, python tests/wire.py (JSON) passed.

Phase 2 groups A, B, C and D passed cargo build --locked and python tests/wire.py cumulatively (26 files). Structural diagnostics for regex languages.

Phase 3 passed python tests/wire.py including edits, malformed frames, stale versions and multi-document isolation.

Phase 4 passed python tests/wire.py for six formatting IDs with second pass, Unicode, LF, CRLF, invalid input and isolation.

Phase 5 passed cargo fmt --check, cargo test --locked (39 library, 5 behavior and 1 manifest tests), cargo clippy --locked --all-targets -- -D warnings, cargo build --release --locked and python -B tests/wire.py target/release/rstudio-files.exe. Host cargo test --locked --lib filters plugin (253), lsp (104) and highlight (75) passed. The host registry check also covers duplicate IDs, competing providers and disabled markers.

Phase 6 rebuilt the source outside the checkout with target excluded. cargo build --offline --locked, cargo test --offline --locked --quiet and python -B tests/wire.py passed there. The host cargo test --locked --test plugins suite passed all 12 tests. tests/host/client.rs passed against the host rlib. Its studio_hover regression opens each file through Studio::open_tab and asserts Studio::lsp_hover_at_caret text. studio_format exercises Studio::lsp_format_active, checks the edited buffer and verifies the file on disk. The language rows are wired for the named hover routes. Rows 21 and 22 have partial IDE dispatch because .json and .xml use local formatters. The main integrator owns basename routing, provider changes, permissions and formatting dispatch in INTEGRATION.md.

## Windows release measurements

Run python -B tests/measure.py target/release/rstudio-files.exe. Windows AMD64 build 26300, AMD Family 26 Model 36, Rust 1.99.1, Python 3.11.0. A concurrent host compilation was running. Nine launches using perf_counter before Popen through the parsed initialize response, including Python pipe setup and reading, took 36.66, 33.56, 33.67, 36.30, 34.74, 42.54, 37.71, 35.30 and 33.53 ms. Median 35.30 ms.

A separate process measured by GetProcessMemoryInfo after initialize and after the last diagnostics notification for each stage gave these byte counts.

| Stage | Working set | Private bytes |
|---|---:|---:|
| Initialized | 4,235,264 | 700,416 |
| 26 open | 10,784,768 | 6,217,728 |
| All closed | 10,788,864 | 6,217,728 |

The process retains shared compiled language rules. The following 26 small fixtures total 1,965 bytes. The script reports each size at runtime.

.bashrc (61), .editorconfig (51), api.proto (124), app.csv (44), app.graphql (101), app.ini (28), app.json (38), app.lua (79), app.properties (40), app.toml (54), app.tsv (43), app.xml (96), app.yaml (63), BUILD.bazel (87), CMakeLists.txt (94), Dockerfile.dev (79), flow.mmd (77), GNUmakefile (51), guide.md (38), index.html (54), main.tf (105), net.dot (92), scene.vert (137), scene.wgsl (162), schema.sql (101), theme.css (66).
