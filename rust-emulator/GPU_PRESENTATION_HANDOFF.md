# REMU — GPU Presentation Handoff (Phase 19A)

Date: 2026-12-29
Workspace: `D:\codes\rust-studio\rust-emulator`
Pinned renderer DLL: `target/p10e2/build_clang/Release/gfxstream_backend.dll` (`f2a035a1d2cbc05f77c235b4ea6654f0c2610ae5`).

## 1. Verified Renderer Export Inventory (`dumpbin /EXPORTS`)

No upstream `gfxstream_backend.dll` rebuild is required. The pinned DLL already exports:
- **Approach A (Direct native child-window presentation):**
  - `gfxstream_backend_setup_window(void* native_window_handle, int32_t x, int32_t y, int32_t w, int32_t h, int32_t fb_w, int32_t fb_h)`
  - `stream_renderer_flush(uint32_t res_handle)`
  - `gfxstream_backend_set_screen_mask(...)`, `gfxstream_backend_set_screen_background(...)`
- **Approach B (Vulkan/external handle export):**
  - `stream_renderer_export_blob(uint32_t res_handle, struct stream_renderer_handle* handle)`
  - `stream_renderer_export_fence(uint64_t fence_id, struct stream_renderer_handle* handle)`
  - `stream_renderer_resource_get_info(int res_handle, struct stream_renderer_resource_info* info)`
  - `stream_renderer_resource_get_allocation_size(uint32_t res_handle, uint64_t* size)`
  - `stream_renderer_resource_sync_linear(uint32_t res_handle)`

## 2. Current Pipeline & Bottleneck
`crates/remu-gfxstream/src/lib.rs` initializes `stream_renderer_init` with:
```rust
Param { key: 2, value: 32 | 8 | 2 } // Vulkan, surfaceless, thread sync
```
Because `surfaceless` (`8`) is set and `remu-window` blits CPU `0xFFRRGGBB` slices via Win32 DIB, every accelerated frame runs a `~2.15 ms` GPU→CPU readback (`4.6 MiB` at `720x1600`), `~0.24 ms` in-place conversion (`allocs=1`), and `~0.0002 ms` host presentation.

## 3. Selected Architecture & Completed Phase 19A Work
- **Selected target architecture:** Approach A (`gfxstream_backend_setup_window` + `stream_renderer_flush` on a dedicated child HWND inside `remu-window`), keeping `FramebufferDisplay` as the safe fallback and explicit readback path for screenshots/capture/pixel verification.
- **Implemented & unit-tested in this checkpoint:**
  - Added `PresentationMode` (`Framebuffer` default; `NativeWindow` experimental opt-in) and `PresentationStats` (`frames_submitted`, `frames_presented`, `coalesced`, `readbacks`, `readback_bytes`, `readback_us`, `convert_us`, `present_us`, `allocations`, `sync_waits`) in `crates/remu-gpu/src/backend.rs` and re-exported from `crates/remu-gpu/src/lib.rs`.
  - Added unit test `presentation_mode_and_stats_track_readbacks_and_coalescing`.
- **Deferred (requires clean-host Win32 visual & resize verification without `vodka.exe` contention):**
  - Removing `surfaceless` (`8`), binding `gfxstream_backend_setup_window` / `stream_renderer_flush` in `crates/remu-gfxstream/src/ffi.rs` + `backend.rs`, and hosting a child HWND in `crates/remu-window` with resize, minimize/restore, DPI, input hit-test, and multi-instance isolation checks.

## 4. Safety Invariants Preserved
- Default mode remains `PresentationMode::Framebuffer` (`software-2d` default backend).
- No stale framebuffer reuse; explicit readback remains available for `screencap`, screen recording, and pixel assertions.
- No unsafe GPU resource eviction or DLL rebuild.

## 5. Deferred Qualification Commands (Run When Host Is Idle)
```powershell
.\scripts\run-clean-host-benchmark.ps1 -CheckOnly
.\scripts\run-clean-host-benchmark.ps1 -All -Resume
```
