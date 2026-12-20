# Your first contribution

Rust Studio is a Windows-first Rust project: one crate with a headless core
(`src/lib.rs`), a CLI (`src/main.rs`) and an egui GUI (`src/gui.rs`,
`src/bin/rust_studio.rs`). You do not need an Android SDK, a device or Gradle
for the library test suite.

Read these next to the guide:

- [`CONTRIBUTING.md`](../CONTRIBUTING.md) - pull request rules.
- [`ARCHITECTURE.md`](../ARCHITECTURE.md) - layers and process rules.
- [`docs/WIRING-QUEUE.md`](WIRING-QUEUE.md) - what is waiting on shared files.
- [`AGENTS.md`](../AGENTS.md) - repository state and local conventions.
- [`DEVELOPING.md`](../DEVELOPING.md) - longer environment notes.

## Setup

1. Install a current stable Rust toolchain with `rustup` (PowerShell works
   natively; the repository is developed on Windows first).
2. Clone the repository and open its root in a terminal.
3. Check that the crate compiles before changing anything:

```powershell
cargo check --locked
```

An Android project, emulator or JDK is only needed for the `#[ignore]`d
integration tests; a first contribution normally touches a std-only module and
needs none of that.

## The fastest verification loop

Use a module filter instead of the whole suite while you work:

```powershell
cargo check --locked
cargo test --locked --lib <module>
```

For example, `cargo test --locked --lib foldregions` runs only the tests whose
full name contains `foldregions`. Before opening a pull request, run the fast
gate and the repo-wide format/lint checks:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\scripts\verify.ps1
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets
```

The repository has pre-existing formatting and lint debt, so judge only the
files you touched and do not reformat unrelated files to make those commands
quiet.

Native processes in tests must never flash a console window on Windows: spawn
them hidden (`processext::hide_window`, or `Start-Process -WindowStyle Hidden`
in PowerShell helpers).

## Picking a starter task

`.coding-progress/features.json` is the feature catalog. Rows with state
`helper` are the small, independent tasks: a single module, a narrow acceptance
check and no shared-file ownership.

Do **not** start with a wiring row. Rows that need `src/studio.rs` or
`src/gui.rs` are single-owner files - only one worker edits one at a time - and
they wait in [`docs/WIRING-QUEUE.md`](WIRING-QUEUE.md). A green module test does
not prove such a row is wired.

Good starter shape: pick one helper row, read its module, and add the missing
module-level behaviour or regression test. One row per module, one module per
pull request.

## Five concrete starter tasks

Each task below is a real `helper` row from the catalog, plus a small
module-scoped slice you can finish without touching shared files.

### 1. RS-046 - Call hierarchy

- **File:** `src/callhierarchy.rs`
- **What to do:** Add a depth-limited expansion for one method (for example
  `expand(sites, method, direction, depth)`) on top of the existing
  `callers`/`callees`, and cover a recursive call graph so expansion terminates
  and never repeats the start method. Keep the current functions unchanged.
- **Acceptance check:**

```powershell
cargo test --locked --lib callhierarchy
```

### 2. RS-123 - ConstraintLayout editing

- **File:** `src/constraintedit.rs`
- **What to do:** Add a mutual-constraint test (view A anchored to B and B back
  to A) proving `resolve` terminates and `verify` reports the solved geometry
  consistently. If the fixed-point loop exposes a non-deterministic result,
  fix it there rather than changing the public signatures.
- **Acceptance check:**

```powershell
cargo test --locked --lib constraintedit
```

### 3. RS-128 - Constraint chains

- **File:** `src/constraintchains.rs`
- **What to do:** Add a test where the measured views are wider than the
  container. `positions` must stay monotonic (the last-view snap must not pull
  a view behind its predecessor) and inside the container. Fix the snap if the
  new test fails.
- **Acceptance check:**

```powershell
cargo test --locked --lib constraintchains
```

### 4. RS-149 - Compose preview screenshot tests

- **File:** `src/screenshottest.rs`
- **What to do:** Add a small `compare_preview` entry point that takes the
  preview name, an optional approved reference and the actual RGBA buffer:
  a missing reference is a new reference, an existing one goes through
  `compare`, and the result is reported with the existing `report` helper.
  Cover both branches and a mismatched buffer length.
- **Acceptance check:**

```powershell
cargo test --locked --lib screenshottest
```

### 5. RS-182 - Apply Changes

- **File:** `src/applychanges.rs`
- **What to do:** Add `rerun_reason(changes)` that explains *why* a full rerun
  is required (manifest edit, unsupported patch, signature change) with a
  stable priority order, and tests for each reason plus a supported-only list
  that returns `None`. Keep `requires_rerun` behaviour compatible.
- **Acceptance check:**

```powershell
cargo test --locked --lib applychanges
```

## Conventions that get a pull request accepted

- One change per pull request; one catalog row per module is a good scope.
- Add or update a `#[cfg(test)]` test that fails before the change and passes
  after it. Tests stay std-only - no Gradle, device or network needed.
- Never weaken an assertion, delete a test or change a catalog criterion to
  make a check pass.
- Spawn native processes hidden on Windows; never leave a visible console.
- Do not commit secrets, signing keys, machine-specific settings or build
  output.
- If a test truly needs a device, emulator, JDK or Android SDK, mark it
  `#[ignore]` with the exact requirement and say so in the pull request.
- Keep UI types out of the headless core: `egui` belongs in `gui.rs`.

## Where to ask for help

- Open an issue on the repository and say which row or module you are picking;
  for a large change, agree on the plan first.
- Issues labelled `good first issue` are curated entry points when you cannot
  choose a catalog row.
- Follow [`CODE_OF_CONDUCT.md`](../CODE_OF_CONDUCT.md). Report security issues
  privately as described in [`SECURITY.md`](../SECURITY.md), never in a public
  issue.
