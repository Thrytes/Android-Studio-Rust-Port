# REMU — Idle CPU & Timer Efficiency Handoff (Phase 19D)

Date: 2026-12-29
Workspace: `D:\codes\rust-studio\rust-emulator`

## 1. Confirmed Idle Polling Bottleneck
In `crates/remu-machine/src/machine.rs`:
- `sound` and `sensors` were already event-driven via `control.take_wake()` / `next_due()`.
- However, the live `gfxstream` loop unconditionally ran:
  ```rust
  if iterations.is_multiple_of(8) {
      platform.host_notify(base, &VmMemory::new(&*vm, active_dma))?;
      platform.sync_interrupts();
  }
  ```
  even when **no deferred fence** (`self.deferred`) existed — scanning every MMIO region and updating every IOAPIC pin every 8 iterations while idle.

## 2. Implemented Phase 19D Change (Zero `unsafe`)
- **`crates/remu-virtio/src/gpu.rs` & `gpu/lab.rs`:** Added `deferred_signal: Option<Arc<AtomicBool>>` and `with_deferred_signal()` builder:
  - Set `true` (`Ordering::Release`) when `self.deferred = Some(...)`.
  - Cleared `false` (`Ordering::Release`) when `self.deferred.take()` completes in `poll_deferred()` or in `VirtioGpu::reset()`.
- **`crates/remu-machine/src/machine.rs`:** Gated the periodic `gpu_lab_base` poll on `gpu_deferred_signal.load(Ordering::Acquire) && iterations.is_multiple_of(8)`.
- **Preserved invariants:** Whenever a deferred gfxstream fence IS pending, polling remains identical (`every 8 iterations`); when idle or no fence is pending, zero unnecessary `host_notify` + `sync_interrupts` scans execute. No forced `clocksource=tsc`, no watchdog changes, no arbitrary sleeps, and no delay to ADB/input/net/audio/alarms/shutdown.

## 3. Timekeeping Status
- 1-vCPU & 2-vCPU runs keep `max_backlog=1`, `dropped=0`.
- 4-vCPU `gfxstream` remains opt-in only due to `QUEUE_NOTIFY` barrier overhead (`dropped=29` in Phase 18B audit).

## 4. Deferred Clean-Host Verification
Measure settled idle CPU, wakeup counts, and clocksource selection after `vodka.exe` is idle:
```powershell
.\scripts\run-clean-host-benchmark.ps1 -CheckOnly
.\scripts\run-clean-host-benchmark.ps1 -All -Resume
```
Verified `p18` release artifacts remain preserved untouched until clean-host release rebuild.
