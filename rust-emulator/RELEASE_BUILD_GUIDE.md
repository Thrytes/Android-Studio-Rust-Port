# REMU Release Build Guide

## Prerequisites

- Windows 10/11 x86-64 with Rust toolchain (`rustc`/`cargo` 1.99.1) and MSVC build tools.
- Optional `--features gfxstream` builds require the pinned `gfxstream_backend.dll` at runtime via `--gfxstream-dll` or `REMU_GFXSTREAM_DLL`.

## Build & Quality Gates

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --offline -- -D warnings
cargo clippy --workspace --all-targets --offline --features gfxstream -- -D warnings
cargo test --workspace --locked --offline
cargo test --workspace --locked --offline --features gfxstream
cargo build --release --locked --offline --features gfxstream
cargo build --release --locked --offline
```

## Portable Engine-Only Packaging

```powershell
powershell -ExecutionPolicy Bypass -File scripts\package-release.ps1 -Run qual12 -Variant sw -Name remu-sw-qual12
```

Two PowerShell 5.1 compatibility fixes were applied to `scripts/package-release.ps1`:
1. Replaced .NET Core-only `[IO.Path]::GetRelativePath()` with `$_.FullName.Substring($root.Length + 1).Replace('\','/')`.
2. Normalized copied crate license file UTC timestamps (`2026-01-01T00:00:00Z`) so `Compress-Archive` accepts pre-1980 Cargo cache timestamps.
