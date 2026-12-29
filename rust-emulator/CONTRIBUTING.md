# Contributing

## Ground rules

- This project is independent. Never add a dependency on an IDE, on the Rust
  Studio repository, or on any other Thrytes product. Integration happens
  through the public API or IPC only.
- Keep `remu-core` free of platform-specific code. Windows/Linux/macOS APIs
  belong in the corresponding backend crate.
- Prefer correctness and clarity over feature count.

## Coding standards

- Rust edition 2021, formatted with `cargo fmt` (`rustfmt.toml`, max width 100).
- `cargo clippy --workspace --all-targets -- -D warnings` must pass.
- Public items have documentation; `#![warn(missing_docs)]` is enabled in every
  crate. Module-level docs explain the purpose of each file.
- Errors are values: return `remu_core::Error` (or a backend-specific mapping of
  it). Do not `unwrap`/`expect` on guest input or platform input in library
  code; panics are only acceptable for provable programmer errors and should be
  avoided even there.
- Use `#[non_exhaustive]` on public enums that may grow.
- Prefer ownership and RAII over manual cleanup. If a resource needs an explicit
  release path, provide it (like `VirtualMachine::shutdown`) and make `Drop` a
  safe best-effort fallback.
- Bounded buffers and queues only. No unbounded background threads.
- Do not add a dependency without updating `DEPENDENCIES.md` and
  `THIRD_PARTY_NOTICES.md`.

## `unsafe` policy

- Every `unsafe` block has a `// SAFETY:` comment stating the invariant that
  makes it sound, referencing the code that establishes it.
- `unsafe_op_in_unsafe_fn` is denied workspace-wide.
- Keep `unsafe` at the smallest possible scope and prefer a safe wrapper.
- Never expose a raw pointer in the public API.
- Guest-controlled lengths must be validated or clamped before pointer
  arithmetic.

## Architecture rules

- Backends implement the traits in `remu-core::hypervisor`; the engine never
  matches on a backend type.
- Front-ends (CLI, future IPC service, IDE adapters) depend on the engine, not
  the other way round.
- No GUI toolkit in the engine or backends.
- Platform details (HRESULTs, ioctls, Mach ports) stay inside their backend.

## Testing strategy

| Kind | Where | Rules |
| --- | --- | --- |
| Unit | `#[cfg(test)] mod tests` beside the code | Pure logic, no host requirements |
| Engine | `crates/remu-core/tests/` | Uses a scripted in-memory backend for control flow; never claims to be a real backend |
| Integration | `crates/remu-whpx/tests/` | Runs against real WHPX when available; prints `SKIPPED` with a reason otherwise |
| Manual | `remu info`, `remu check`, `remu smoke` | Diagnostic output recorded in `EMULATOR_PROGRESS.md` |

Rules:

- Never weaken or delete an assertion to make a test pass.
- Do not use a mock as a substitute for a production feature: the real path must
  be exercised by an integration test on supported hardware.
- Document actual results (pass/fail/skipped and why) in `EMULATOR_PROGRESS.md`.
- New user-visible behaviour needs a test that proves it, not just a module test.
- The real kernel boot tests live in `crates/remu-whpx/tests/kernel_boot.rs`.
  They require the guest fixture (`guest/build.sh`) and WHPX; without the
  fixture they print a skip reason. Boot timing is host-sensitive: use
  `scripts/boot-benchmark.ps1` when investigating reliability.

## Verification before handing off

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run -p remu-cli -- check
cargo run -p remu-cli -- smoke
```

WHPX integration tests are serialized because WHPX rejects parallel partitions
in one process; do not remove that lock.

## Commit and documentation conventions

- Imperative, descriptive commit summary ("Add WHPX memory mapping", not
  "stuff").
- Update the relevant document (`ARCHITECTURE.md`, `ROADMAP.md`,
  `EMULATOR_PROGRESS.md`) in the same change when behaviour or status changes.
- Never commit build output, local tool state or credentials. See `.gitignore`.
- Do not commit or push to a different project's repository.
