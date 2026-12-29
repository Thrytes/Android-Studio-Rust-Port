# REMU — Memory & GPU Resource Efficiency Handoff (Phase 19E)

Date: 2026-12-29
Workspace: `D:\codes\rust-studio\rust-emulator`

## 1. Memory Architecture Breakdown
- **Guest RAM:** `2048 MiB` default (`1536 MiB` lightweight / `4096 MiB` explicit performance). Not avoidable emulator overhead.
- **Software staging & scratch buffers:**
  - `VirtioBlock::transfer`: raised `64 KiB → 256 KiB` in Phase 19C (`+192 KiB` per disk device; `+768 KiB` total for 4 disks — eliminates 4× host syscalls on sequential transfers, zero per-request allocation).
  - `VirtioBlock::descriptors`: reused via `std::mem::take` across chains, cleared before reuse, `shrink_to(32)` on `reset()`.
  - `VirtioGpu::scratch_readable` / `scratch_writable` / `scratch_request`: reused across controlq requests, `try_reserve_exact` bounded by `MAX_REQUEST`, shrunk on `reset()` (`32`/`32`/`4096`).
- **Accelerated GPU readback buffer:** Single reused `Vec<u32>` (`allocs=1`, `4.6 MiB` at `720x1600`) with in-place RGBA→BGRA conversion.
- **Disabled optional features:** Audio/mic and ballooning allocate no active polling buffers when disabled.

## 2. Accelerated Ballooning Audit (Fail-Closed Guard Retained)

| Native `gfxstream` Access Path | Ownership Status | Safe for Reclamation? |
|---|---|---|
| `VirtQueue` rings (avail/used/desc) | Fully pinned (`ring_pins`) | Yes |
| `VirtioGpu` 2D backing & deferred response | Fully pinned (`backing_pins`, `Deferred::_pins`) | Yes |
| `stream_renderer_create_blob` / ASG ring blobs | Mapped via `LiveWhpxAperture` | **No — native host pointer retained outside guest page pins** |
| `submit_cmd` / async native GPU ops | Asynchronously retained in native renderer | **No — ownership not yet proven across all opcodes** |
| `transfer_read_iov` / `transfer_write_iov` | Synchronously scoped (detach on both return paths) | Yes |
| Reset / shutdown teardown | Partition/aperture dropped before renderer teardown | Yes |

**Decision:** Retain the fail-closed guard in `crates/remu-machine/src/machine.rs`:
```rust
if gpu_lab_base.is_some() {
    return Err(Error::invalid_config("accelerated ballooning requires durable GPU pins"));
}
```
Do not enable accelerated memory reclamation until full native DMA ownership is proven and live-verified.
