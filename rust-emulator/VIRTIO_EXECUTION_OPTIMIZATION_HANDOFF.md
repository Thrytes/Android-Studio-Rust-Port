# REMU — Virtio Queue & SMP Execution Optimization Handoff (Phase 19B)

Date: 2026-12-29
Workspace: `D:\codes\rust-studio\rust-emulator`

## 1. QUEUE_NOTIFY Classification & Safety Decision

| MMIO / Queue Op | Guest RAM | DMA / Pins | Renderer / Disk / Net | IRQ Change | Synchronization Required |
|---|---|---|---|---|---|
| `INTERRUPT_STATUS` (`+0x60` R) | No | No | No | No | Local (`NoRamGuestMemory`) |
| `INTERRUPT_ACK` (`+0x64` W) | No | No | No | Level drop via `sync_interrupts()` | Local (`NoRamGuestMemory`) |
| `QUEUE_NOTIFY` (`+0x50` W) | Yes (rings/payloads) | Yes | Yes (blk/gpu/net/console/snd) | Yes (used ring IRQ) | **Mandatory global quiescence** |
| `QUEUE_READY`, `STATUS`, `SHM_*`, config | Setup/reset | Pin/unpin | Reset/map | Yes | **Mandatory global quiescence** |
| `IOAPIC` (`0xFEC0_0000`) & `EOI` | No | No | No | Yes (`remote_irr`) | **Mandatory global quiescence** |

Because `QUEUE_NOTIFY` accesses guest descriptors, DMA buffers, disks, network sockets, and the native GPU renderer, **global quiescence is strictly retained** for all `QUEUE_NOTIFY` exits. No unsafe concurrency or lock-free shortcuts were introduced.

## 2. Completed Phase 19B Host-Only Optimizations (Zero `unsafe`)
- **`crates/remu-virtio/src/block.rs` (`VirtioBlock`):**
  - Replaced per-request `let mut descriptors = Vec::new();` with reusable `descriptors: Vec<Descriptor>` scratch storage using `std::mem::take` + restore on **all** success and error paths.
  - Cleared and `shrink_to(32)` on `VirtioBlock::reset()` to bound retained memory.
- **`crates/remu-virtio/src/gpu.rs` (`VirtioGpu`):**
  - Replaced per-controlq-request `readable`, `writable`, and `request` `Vec::new()` allocations with reusable `scratch_readable`, `scratch_writable`, and `scratch_request` fields.
  - Preserved `try_reserve_exact` bounded by `MAX_REQUEST` on `scratch_request` growth (protects against malformed guest descriptors).
  - Properly restores scratch buffers on normal, error, and `deferred` fence paths; clears and shrinks (`32`/`32`/`4096`) on `VirtioGpu::reset()`.

## 3. Remaining Optimization Opportunities (Next Phase)
- Reuse scratch descriptor `Vec` in `crates/remu-virtio/src/net.rs` and `console.rs` if profiling shows meaningful allocation counts.
- Investigate safe host-side batching of already-pending `avail` ring entries within a single quiescent `QUEUE_NOTIFY` turn without violating virtio ring ordering or notification suppression.
- Keep `4 vCPUs` opt-in only (Phase 18B verified `quiesce_calls` −37.7% vs Phase 15H, but `QUEUE_NOTIFY` still drives `dropped=29` / `71.78%` jank).

## 4. Verification Status
- **Implemented & targeted checks:** `cargo fmt --all -- --check`, `cargo clippy -p remu-gpu -p remu-virtio --all-targets [--features gpu-lab] --locked --offline -- -D warnings`, and `cargo test -p remu-gpu -p remu-virtio [--features gpu-lab] --locked --offline`.
- **Pending full clean-host qualification (when `vodka.exe` is idle):** Full workspace release rebuild (`sw.exe` + `gfx.exe`), 1/2/4-vCPU live checks, and `.\scripts\run-clean-host-benchmark.ps1 -All -Resume`.
- **Verified `p18` artifacts preserved untouched:** `target/p18/{sw,gfx}.exe` and `dist/remu-{sw,gfx}-p18.zip`.
