# REMU — Storage & APK Deployment Optimization Handoff (Phase 19C)

Date: 2026-12-29
Workspace: `D:\codes\rust-studio\rust-emulator`

## 1. Confirmed Pipeline Characteristics
- `crates/remu-storage/src/raw.rs` already uses positional I/O (`seek_read`/`seek_write` on Windows, `read_at`/`write_at` on Unix) with exclusive VM ownership for writable images, avoiding seek-cursor races.
- `crates/remu-adb/src/apk.rs` hardened ZIP32 ABI preflight runs in `~34 ms` on the `71.56 MB` Flutter APK (not the bottleneck).
- `crates/remu-virtio/src/block.rs` previously used `TRANSFER_CHUNK = 64 * 1024`, causing 4× more host syscalls and guest-memory transfers per megabyte than a 256 KiB staging buffer.

## 2. Implemented Phase 19C Changes (Zero `unsafe`)
- **4× larger reusable staging buffer (`TRANSFER_CHUNK: 64 KiB → 256 KiB`)** in `crates/remu-virtio/src/block.rs`, cutting `seek_read`/`seek_write` and `read_guest`/`write_guest` calls 4× on sequential APK/image I/O (only `+192 KiB` per disk device).
- **Bounded, zero-allocation `BlockStats` telemetry** (`read_requests`, `write_requests`, `flushes`, `bytes_read`, `bytes_written`, `errors`, `summary()`) exposed via `VirtioBlock::stats()`, reset on `VirtioBlock::reset()`. No synchronous logging on hot paths.
- **Preserved invariants:** Request ordering, synchronous `FLUSH` semantics, read-only disk protection, bounds checking, malformed descriptor rejection, encrypted userdata, and APK ABI/signature/downgrade checks.

## 3. Phase 19B Scratch-Buffer Safety Review
- Verified `VirtioBlock::descriptors` and `VirtioGpu::scratch_readable`/`scratch_writable`/`scratch_request`:
  - Restored on **every** success, error, and deferred-fence path via `std::mem::take`.
  - Cleared before reuse so stale guest descriptors can never leak across requests.
  - Bounded capacity on `reset()` (`shrink_to(32)` for descriptor buffers, `shrink_to(4096)` for GPU request buffer).
  - `try_reserve_exact` bounded by `MAX_REQUEST` preserved on `VirtioGpu::scratch_request`.
- Added unit test `block_stats_track_io_and_clear_on_reset` in `crates/remu-virtio/src/block.rs`.

## 4. Deferred Clean-Host Deployment Benchmark
Expected benefit (4× fewer host I/O syscalls on sequential transfers) is **not yet measured on an idle host**. Run when `vodka.exe` is idle:
```powershell
.\scripts\run-clean-host-benchmark.ps1 -All -Resume
```
Plus the APK matrix (`java_small`, `native_x64` v1→v2, `flutter_71mb` fresh + update, `arm64-only` rejection).
