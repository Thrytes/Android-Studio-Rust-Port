# Windows packaging

Local, reviewable packaging scripts for Rust Studio. This is a **candidate**, not a
release: nothing here publishes artifacts, signs binaries or installs anything.

## Release state (honest)

- **Unsigned candidate.** The executables are not code-signed.
- **No published release.** There is no GitHub release, feed or download page.
- **No signing credentials.** No certificate or signing step exists in this repository.
- **No installer toolchain.** No MSIX/Inno Setup/WiX project is configured; the portable
  payload described below is the input an installer would consume later.
- Version `0.1.0` is pre-release. Checksums prove integrity against corruption, not
  authenticity or publisher identity.

## What gets packaged

`portable.ps1` builds and stages a fixed whitelist:

| File | Source | Purpose |
| --- | --- | --- |
| `rust-studio.exe` | `target\release\` | GUI binary |
| `rstudio.exe` | `target\release\` | CLI build/deploy binary |
| `README.md` | repository root | usage and requirements |
| `LICENSE-MIT` | repository root | MIT license text |
| `LICENSE-APACHE` | repository root | Apache-2.0 license text |
| `VERSION` | generated | crate version, short git revision, build time, binary list, `signed=false` |

The **portable archive** is `rust-studio-<version>-portable.zip` plus a
`rust-studio-<version>-portable.zip.sha256` file (`<hash>  <filename>`, sha256sum format).
The **installer candidate** is the same staged payload: an installer would wrap these
files, but no installer is produced or tested here.

Intentionally excluded: `target/debug` output, `fixtures/`, `.freebuff/`,
`.coding-progress/`, the `fake-*` test binaries (`fake-adb`, `fake-gradle`, `fake-lsp`,
`fake-terminal`), `.pdb` symbols and benchmarks.

## Prerequisites

- Windows 10/11 with Windows PowerShell 5.1 or PowerShell 7+.
- Rust toolchain with `cargo` on `PATH` (a `--locked` build uses the committed
  `Cargo.lock`).
- Write access to the output directory (default `D:\BACKUPS\RUST-STUDIO-PORTABLE\`).
- `git` is optional: `VERSION` records `revision=unknown` when no revision is available.

If script execution is blocked by policy, run with
`powershell -NoProfile -ExecutionPolicy Bypass -File .\packaging\portable.ps1`.

## Usage

Plan without building or writing anything:

```powershell
.\packaging\portable.ps1 -DryRun
```

Full release build, package and checksum (hidden cargo window; slow machines can take
minutes):

```powershell
.\packaging\portable.ps1
```

Reuse an existing `target\release` build:

```powershell
.\packaging\portable.ps1 -SkipBuild
```

Custom output directory:

```powershell
.\packaging\portable.ps1 -SkipBuild -OutputDir D:\tmp\rust-studio-portable
```

Verify an archive (entry list, forbidden entries, required files, checksum):

```powershell
.\packaging\verify.ps1 -Archive D:\BACKUPS\RUST-STUDIO-PORTABLE\rust-studio-0.1.0-portable.zip
```

`verify.ps1` reads `<archive>.sha256` by default, or pass it explicitly as the second
argument. It exits `0` on PASS and `1` on any failure.

## Notes

- `portable.ps1` only ever stages the whitelist above and asserts the staging directory
  contains nothing else before compressing.
- `verify.ps1` rejects `fake-*`, `fixtures`, `.freebuff`, `.coding-progress`,
  `target/debug` and `.pdb` entries if they appear inside an archive.
- Build logs are written to `%TEMP%\rust-studio-portable-logs\`.
- The scripts do not commit, tag, upload or modify tracked files.
