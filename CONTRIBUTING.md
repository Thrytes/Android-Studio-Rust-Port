# Contributing

Thanks for helping Rust Studio. This repository is a Windows-first Rust
workspace: the library lives in `src/lib.rs`, the tested CLI in `src/main.rs`,
and the GUI in `src/bin/rust_studio.rs` plus `src/gui.rs`.

## Before you start

- Read [`AGENTS.md`](AGENTS.md) for the current state and conventions.
- Use `cargo check --locked` and `cargo test --locked --lib` before sending a change.
- Keep the crate headless core free of `egui` types: UI code belongs in `gui.rs`.

## Pull requests

1. One change per pull request, with a short description of the user-visible effect.
2. Add or update a test that fails before the change and passes after it.
3. Run `cargo fmt --all -- --check` and `cargo clippy --locked --workspace --all-targets`.
4. Do not weaken assertions, delete tests or change catalog criteria to make a check pass.
5. Never commit secrets, signing keys, machine-specific settings or build output.

If a change needs a device, emulator, JDK or Android SDK that you do not have,
mark the test `#[ignore]` with the exact requirement instead of faking a pass,
and say so in the pull request.

## Catalog work

The 800-target feature catalog is tracked in the port catalogs and in
`.coding-progress/features.json` (local, untracked). A row is only complete when
the acceptance check has evidence; a module declaration or a green aggregate
test count is not proof.

## Code of conduct

Be respectful and specific. Report security issues privately as described in
[`SECURITY.md`](SECURITY.md).
