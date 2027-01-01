## Phase 16F | 29 December 2026

Phase 16F signed off. The accepted set is target/p16f/selection16f.json. Use the filtered analysis commands in the report. No further repetitions are outstanding. The earlier official GPU probe lacked serial verification and one GPU shutdown returned 1073741845. Both were replaced. Default software hash preserved. No production changes or test reruns. Baseline 636/0/10 carried forward.

[Competitive benchmark and reproduction](COMPETITIVE_EMULATOR_BENCHMARK.md) supersedes the unverified Phase 16E competitive figures. Software saved 68.10% active CPU and 39.99% active private commit, with 35.94% higher idle CPU. Accelerated active CPU rose 45.84% and private commit fell 18.00%. Median HWUI rates fell 33.03% and 14.10%, respectively. Both modes had higher jank. The 30% primary and 60% stretch targets were met only on selected metrics.

---

## Phase 13R–14 verification

28 December 2026. Start with DEVELOPER_PLATFORM_FINAL_REPORT.md and RELEASE_ARTIFACT_MANIFEST.md. Current candidates are q14r, 633 passed, 0 failed, 10 ignored per variant. Final software restored. Native attach, Gradle edits, Flutter reload/restart, package-set preflight and accelerated recording verified with scoped evidence. Keep release conditional. Recheck NotificationShade ANRs, TSC fallback, jank and large deployment latency before wider distribution. No Rust Studio changes. Earlier milestone headlines are historical.

---

# Current checkpoint | Phase 10G.2 (Multi-Instance COMPLETE) | 27 December 2026

**Phase 10G.2 COMPLETE: Simultaneous independent Android 17 instances verified live!** See **[MULTI_INSTANCE_PERFORMANCE_REPORT.md](MULTI_INSTANCE_PERFORMANCE_REPORT.md)** and [MULTI_INSTANCE_HANDOFF.md](MULTI_INSTANCE_HANDOFF.md).

- **Implemented:** `crates/remu-cli/src/instances.rs` (`create`, `list`, `status`, `stop`, `InstanceConfig`, `InstanceLock` with stale-lock recovery, `validate_instance_id` blocking traversal, `ensure_writable_disks` sharing read-only `super_gpt.img` / `ramdisk-adb.cpio` / `bzImage`), `remu_adb::pick_free_port()`, and `--instance <id>` in `developer.rs::start()`. Existing no-`--instance` workflow unchanged.
- **Live 2-instance proof (`target/p10g2/multi_test.py`):** `inst_a` (`15555`) and `inst_b` (`15557`) booted **simultaneously** in **`39.92s` wall**, both `Enforcing` + `encrypted`, duplicate launch rejected (`rc=2`), strict marker isolation (`ONLY_IN_A` vs `ONLY_IN_B`), combined **`3157.25 MiB` priv / `3109.97 MiB` WS**, stopping `inst_a` left `inst_b` alive & responsive, both exited `0`.
- **Gates (`target/p10g2/gates.log`):** `cargo fmt --all -- --check`, strict Clippy (`-D warnings`), locked offline tests (**620 passed, 0 failed, 10 ignored** on both default and `--features gfxstream`, +4 new multi-instance tests), and release builds passed. Restored default `target/release/remu.exe` & `target/p10g2/sw.exe`: **`1,922,560` B** (`16B5E28F4B64A85D2C3B7AC9F814AB3F7A246386C238DD38D22C850FFF13B664`); `target/p10g2/gfx.exe`: **`2,278,400` B** (`3A5B2ECDD555DA6A72B1F22E377DAA34FE2F2E8C94961D295D5F51DD37680A46`).

# Historical checkpoint | Phase 10G.1 (Multi-Instance Audit COMPLETE) | 27 December 2026

**Phase 10G.1 architecture & isolation audit COMPLETE!** See **[MULTI_INSTANCE_HANDOFF.md](MULTI_INSTANCE_HANDOFF.md)**.
- **Design:** Process-per-instance isolation (independent WHPX partitions, in-process `gfxstream_backend.dll`, `smoltcp` NAT), shared read-only `super_gpt.img` / `ramdisk-adb.cpio` / `bzImage`, per-instance writable `userdata.img` / `metadata.img` / `aux_gpt.img` + OS `instance.lock` + `instance.json`, auto-allocated loopback ADB ports (`15555, 15557, ...`).
- **Zero source, kernel, image, or dependency changes.** Preserved verified **616 passed, 0 failed, 10 ignored** baseline (default `target/release/remu.exe` `1,854,464` B `2E0EE40788F32ED567BA7A6476C21C52E3083EFD188613290E58BC5D9A4F9132`, `gfx.exe` `2,208,768` B `EA609A2E8911C3F0D1C8E394BE8B2CC4BA55F2945F22955E632103052AC0F3A1`).

**Ready for Phase 10G.2** (implement `--instance <id>`, `instance.lock`, `pick_free_port()`, and live 2-instance verification).

# Historical checkpoint | Phase 10F.1 (ARM64 Feasibility COMPLETE — NO-GO for v1.0) | 27 December 2026

**Phase 10F.1 assessment COMPLETE!** See **[ARM64_COMPATIBILITY_HANDOFF.md](ARM64_COMPATIBILITY_HANDOFF.md)**.
- **Decision:** **NO-GO for initial release** (do not block v1.0). REMU retains native `x86_64`, Java/Kotlin-only, and multi-ABI APK support with explicit `INSTALL_FAILED_NO_MATCHING_ABIS` reporting (`crates/remu-adb/src/lib.rs:513-534`).
- **Best future legitimate path:** AOSP **Berberis** (Apache-2.0) as an optional, separately packaged guest Native Bridge overlay (not proprietary Houdini/`libndk_translation`, not QEMU, not a custom Rust DBT).
- **Zero source, kernel, image, or dependency changes.** Preserved verified Phase 10E.4E–F baseline (**616 passed, 0 failed, 10 ignored**, default `target/release/remu.exe` `1,854,464` B `2E0EE40788F32ED567BA7A6476C21C52E3083EFD188613290E58BC5D9A4F9132`, `gfx.exe` `2,208,768` B `EA609A2E8911C3F0D1C8E394BE8B2CC4BA55F2945F22955E632103052AC0F3A1`).

# Historical checkpoint | Phase 10E.4E–F (Memory Optimization COMPLETE) | 27 December 2026

**Phase 10E.4 (Advanced Memory Optimization) COMPLETE!** See **[MEMORY_PERFORMANCE_REPORT.md](MEMORY_PERFORMANCE_REPORT.md)** for full measurements, recommended profiles, reproduction commands, and rollback instructions. Ordinary defaults remain unchanged (`1 vCPU`, `2048 MiB`, `software-2d`, original `guest/android/artifacts/bzImage`, balloon disabled).

- **Live gfxstream policy bug fixed:** `crates/remu-machine/src/machine.rs` now checks `gpu_lab_base.is_some()` so live RTX 5070 Ti `gfxstream` selects the exact **`32 MiB`** cap (verified live: `[balloon-auto] policy vcpus=2 gpu_accel=true max_reclaim_mib=32`).
- **Live Android 17 verification (`target/p10e4ef/`):**
  - `auto_gfx2_cap32` (2 VP RTX 5070 Ti): capped cleanly at **`32 MiB`** (`33,554,432 B` reclaimed, `skipped_dma=0`, `stats_updates=31`, synced `227 ms`, exit `0`).
  - `auto_pressure_v1` (1 VP 2048 MiB sw): reached full **`256 MiB`** cap automatically (`268,435,456 B` reclaimed, `priv=1839.93 MiB`, `ws=1825.07 MiB`, `avail=730.20 MiB`, Settings `Status: ok`, `skipped_dma=0`, `stats_updates=48`, synced `221 ms`, exit `0`).
  - `matched_1536_auto` (1 VP 1536 MiB sw): **live automatic inflation → automatic pressure deflation → 100% restoration** (`16→96 MiB`, `1484.93 MiB` priv / `1483.11 MiB` WS → `avail=507 MiB` triggered `96→32→0 MiB`, `reclaimed_bytes=0`, `skipped_dma=0`, synced `185 ms`, exit `0`).
- **Gates (`target/p10e4ef/gates.log`):** `cargo fmt --all -- --check`, strict Clippy (`-D warnings`), locked offline tests (**616 passed, 0 failed, 10 ignored** on both default and `--features gfxstream`, zero warnings), and release builds passed. Restored default `target/release/remu.exe` & `target/p10e4ef/sw.exe`: **`1,854,464` B** (`2E0EE40788F32ED567BA7A6476C21C52E3083EFD188613290E58BC5D9A4F9132`); `target/p10e4ef/gfx.exe`: **`2,208,768` B** (`EA609A2E8911C3F0D1C8E394BE8B2CC4BA55F2945F22955E632103052AC0F3A1`).

**Ready for Phase 10F (ARM64 Application Compatibility) when authorized.**

# Historical checkpoint | Phase 10E.4D | 27 December 2026

**MILESTONE COMPLETE: Conservative automatic memory-pressure ballooning (`--balloon-auto`) driven by live `stats_vq` guest telemetry (zero ADB polling) verified across 1-vCPU software, 2-vCPU software, and 2-vCPU RTX 5070 Ti `gfxstream`!** Ordinary defaults remain unchanged (`1 vCPU`, `2048 MiB`, `software-2d`, original `guest/android/artifacts/bzImage`, balloon disabled). See [MEMORY_OPTIMIZATION_HANDOFF.md](MEMORY_OPTIMIZATION_HANDOFF.md).

- **`stats_vq` (`VIRTIO_BALLOON_F_STATS_VQ`) & `BalloonPolicy` (`crates/remu-virtio/src/balloon/policy.rs`):** Parses standard 10-byte packed LE `virtio_balloon_stat` entries (`AVAIL`, `MEMTOT`, `MEMFREE`, `CACHES`, `SWAP_IN/OUT`, `MAJFLT/MINFLT`). Pure state machine enforces `min_guest_available_mib=512`, `inflate_headroom_mib=128` (hysteresis), `severe_available_mib=384` (emergency deflate to 0), `cooldown=5s`, `stats_max_age=10s` (stale blocks inflation; >20s deflates one step), incremental `16 MiB` inflate, rapid `64 MiB` deflate, and strict profile caps (`256 MiB` 1-vCPU, `64 MiB` 2-vCPU sw, `32 MiB` 2-vCPU gfxstream). Zero ADB polling.
- **Live Android 17 verification (`target/p10e4d/`):**
  - `auto_v1` (1 VP sw, `--balloon-auto`): `boot=29.13s`, `Enforcing`, `encrypted`, **`31` `stats_vq` updates**, Settings `Status: ok`, smooth automatic steps `16→176 MiB` (`184,549,376 B` reclaimed, `priv=1919.42 MiB`, **`-175.28 MiB`** vs `2094.7 MiB` baseline, `avail=797.54 MiB`), `skipped_dma=0`, synced `161 ms`, exit `0`.
  - `auto_v2` (2 VP sw, `--balloon-auto`): `boot=35.2s`, **`32` `stats_vq` updates**, Settings `Status: ok`, automatic `16→32→48→64 MiB` (`67,108,864 B` reclaimed, `priv=2030.56 MiB`, **`-64.14 MiB`** vs `2094.7 MiB` baseline, `avail=867.81 MiB`), `skipped_dma=0`, synced `165 ms`, exit `0`.
  - `auto_gfx2` (2 VP RTX 5070 Ti, `--balloon-auto`): `boot=37.09s`, **`32` `stats_vq` updates**, Settings `Status: ok`, automatic `16→32→48→64 MiB` (`67,108,864 B` reclaimed, `priv=2232.27 MiB`, **`-63.8 MiB`** vs `2296.1 MiB` baseline, `avail=897.89 MiB`), `skipped_dma=0`, synced `225 ms`, exit `0`. *(Note: `gfxstream_live` used the 2-vCPU `64 MiB` cap cleanly because `BootConfig::gpu_backend` remained default when `gfxstream_live` was set directly in `boot.rs`; tighten that flag before larger accelerated targets.)*
- **Gates (`target/p10e4d/gates_final.log`):** `cargo fmt --all -- --check`, strict Clippy (`-D warnings`), locked offline tests (**615 passed, 0 failed, 10 ignored** on both default and `--features gfxstream`, +5 new policy tests), and release builds passed. Restored default `target/release/remu.exe` & `target/p10e4d/sw.exe`: **`1,853,440` B** (`CD7FD8C5A989CB2D2BB5F11B3019B15FC13FE751EC5B63FF18402FA2E821A6C2`); `target/p10e4d/gfx.exe`: **`2,208,256` B** (`FF8E01A525A95835B27AC4AAD97A10F0B994B3AB7BFD370EE14EE191B13B9245`).

**Stop checkpoint:** Ready for **Phase 10E.4E–F** (final matched memory optimization benchmark and profile selection).

# Historical checkpoint | Phase 10E.4C.3B | 27 December 2026

**MILESTONE COMPLETE: First live, repeatable Android 17 physical host RAM reclamation & restoration verified across 1-vCPU software (`256 MiB`), 2-vCPU software (`64 MiB`), and 2-vCPU RTX 5070 Ti `gfxstream` (`32 MiB`)!** Default REMU launches remain completely unchanged (`1 vCPU`, `2048 MiB`, `software-2d`, original `guest/android/artifacts/bzImage`, balloon disabled). See [MEMORY_OPTIMIZATION_HANDOFF.md](MEMORY_OPTIMIZATION_HANDOFF.md) for exact opt-in commands and rollback instructions.

- **Separate candidate kernel built:** `target/balloon-kernel-candidate/bzImage` (**`15,754,240` B**, SHA-256 `8fc142139a834d2c2e24bc9f3379dc3f7ee4723433e7cbe7b985a5fcdd783860`), `kernel.config` (SHA-256 `811f8377e9f6aa0a3b24603fa0c3884f96bf691acf3b2de53c1a6da0f2c463fb`). Verified **1-line config diff** vs `guest/android/kernel.config`: `CONFIG_VIRTIO_BALLOON=m => CONFIG_VIRTIO_BALLOON=y`. Original kernel untouched.
- **Opt-in live integration:** Added `--balloon` and `--balloon-control <path>` (`crates/remu-cli/src/boot.rs`, `crates/remu-machine/src/machine.rs`, `crates/remu-virtio/src/{balloon.rs, device.rs, mmio.rs}`, `crates/remu-core/src/{dma.rs, hypervisor.rs}`, `crates/remu-whpx/src/vm.rs`). Allocates the next free `virtio-mmio` slot dynamically (slot `11` / `0xD000_B000` / GSI `3` in headless `--balloon` tests; slot `13` / `0xD000_D000` / shared GSI `9` when all 12 dedicated GSIs including slot `12` `virtio-snd` are occupied). Drains balloon ops **before** `sync_interrupts()` and vCPU re-entry; enforces `DmaRegistry` pins and `reclaim_pages`/`restore_pages`. Only low 1 MiB (`[0, 0x100)`) is statically reserved (Linux frees `.init` and initrd after boot).
- **Live Android 17 verification (`target/p10e4c3b/`):**
  - `qualify_disabled` (candidate kernel, balloon off): `boot=30.64s`, `Enforcing`, `encrypted`, `virtio_balloon` built in, synced `211 ms`, exit `0`.
  - `balloon_v1` (1 vCPU sw, `0→16→32→64→128→256→0→64→0 MiB`): `boot=29.40s`, exact physical commit **`2094.19 → 2078.92 → 2063.04 → 2031.17 → 1967.43 → 1839.89 → 2095.89 MiB`** (`268,435,456 B` reclaimed, **`-254.30 MiB`**, `0 B` left after deflate), `ops=38764`, `skipped_dma=0`, synced `235 ms`, exit `0`.
  - `balloon_v2` (2 vCPU sw, `0→32→64→0 MiB`): `boot=41.68s`, **`2094.50 → 2062.54 → 2030.64 → 2094.64 MiB`** (`-63.86 MiB`, 100% restored), `ops=7840`, `skipped_dma=0`, synced `465 ms`, exit `0`.
  - `balloon_gfx2` (2 vCPU RTX 5070 Ti, `0→32→0 MiB`): `boot=42.11s`, **`2295.39 → 2263.46 → 2295.37 MiB`** (`-31.93 MiB`, 100% restored), `ops=156`, `skipped_dma=0`, synced `271 ms`, exit `0`.
- **Gates (`target/p10e4c3b/gates_final.log`):** `cargo fmt --all -- --check`, strict Clippy (`-D warnings`), locked offline tests (**610 passed, 0 failed, 10 ignored** on both default and `--features gfxstream`, zero warnings), and release builds passed. Restored default `target/release/remu.exe` & `target/p10e4c3b/sw.exe`: **`1,844,224` B** (`178D2E03ED900FACCF25976B70EA58F11FE9CD2730F5287FCFC8364068A8A154`); `target/p10e4c3b/gfx.exe`: **`2,200,064` B** (`7081FD098481ED1489CC4133A572F896EF76524B2E7D92B675864F5472EA5D41`).

**Stop checkpoint:** Ready for **Phase 10E.4D** (controlled automatic memory-pressure policy / guest stats) when authorized.

# Historical checkpoint | Phase 10E.4C.3A | 27 December 2026

**All 3 production balloon wiring gaps RESOLVED and verified on WHPX hardware. Ordinary Android reclamation remains disabled; next is building the separate `CONFIG_VIRTIO_BALLOON=y` Linux 6.12.123 kernel candidate once Docker Desktop is running.** See [MEMORY_OPTIMIZATION_HANDOFF.md](MEMORY_OPTIMIZATION_HANDOFF.md) for details and exact continuation steps.

- **Gap A (`VmMemory` DMA wiring):** `BootConfig::reclaimable_ram` (default `false`) switches all 9 `VmMemory::new(&*vm, active_dma)` sites in `crates/remu-machine/src/machine.rs` to active `DmaRegistry::pin()` (fail-closed, zero fallback to `Ok(None)`). Default dense RAM remains zero-overhead.
- **Gap B (`WhpxVm` reclaim/restore backend):** Promoted `PageGate::transition`, `HostAllocation::enable_gate`, `decommit_range`, and `recommit_zeroed_range` (exact-address check + explicit zero-fill). Added `WhpxVm::enable_reclaimable_ram`, `reclaim_pages`, and `restore_pages` enforcing `dma.try_begin_reclaim()` → `acquire_exclusive_execution()` → `gate.transition()`, unmap-before-decommit rollback, original-flag remap rollback on restore, and `dma.record_reclaimed/remove_reclaimed`.
- **Gap C (generalized `VirtioBalloon`):** Added production-capable `VirtioBalloon<B>`, `BalloonBackend`, and `DynamicPages` (`64 KiB` bitmap for `2048 MiB` / `524,288` PFNs, reserved range exclusion, contiguous run coalescing, atomic rollback on partial multi-run inflate failure, `config_generation` + `take_config_changed()`). Advertises only `VIRTIO_F_VERSION_1 | VIRTIO_BALLOON_F_MUST_TELL_HOST`. Candidate slot `0xD000_D000` (slot 12) still awaits live kernel verification (slots `0..=11` occupy GSIs `11,12,13,14,15,10,9,7,6,5,1,3`).
- **Gates (`target/p10e4c3a/gates.log`):** `cargo fmt --all -- --check`, strict Clippy (`-D warnings`), locked offline tests (**610 passed, 0 failed, 10 ignored** on both default and `--features gfxstream`, +3 new tests including real WHPX hardware `reclaim_and_restore_pages_enforce_dma_pins_and_sparse_faults`), and release builds passed. Restored default `target/release/remu.exe` & `target/p10e4c3a/sw.exe`: **`1,800,192` B** (`FF6F21412A2D598FAF32B937B8E296EB7A54465107C1B14DC27DB7ECF7848BB8`); `target/p10e4c3a/gfx.exe`: **`2,158,080` B** (`3BAB656759E5015C7E71DF0230E882F12DB2824370CCFB828DED1E829EDFA310`).
- **Android regressions (`target/p10e4c3a/android.txt`, balloon disabled):** **12/12 exact pixel checks passed** across all 3 runs! `sw1in` (`33.328s`, `Enforcing`, `encrypted`, `PASS workload sw1in`, sync `111 ms`), `sw2` (`30.89s`, `Enforcing`, `encrypted`, `PASS workload sw2`, sync `112 ms`), `gfx2` (`42.703s`, RTX 5070 Ti `Vulkan 1.4.357` / `GLES 3.2`, `Enforcing`, `encrypted`, `PASS workload gfx2`, 535 flushes, sync `188 ms`). Encrypted 256 KiB file SHA-256 `ea07a930...` survived all 3 boots and was removed.

Defaults remain `1 vCPU`, `2048 MiB`, `software-2d`. **Remaining dependency:** Start Docker Desktop to build `target/balloon-kernel-candidate/` (`CONFIG_VIRTIO_BALLOON=y`), then qualify with balloon disabled before live 1-vCPU inflation.

# Historical checkpoint | Phase 10E.4C.3 (Blocked) | 27 December 2026

**Phase 10E.4C.3 stopped at readiness audit before kernel build or live reclamation.** Preserved the verified Phase 10E.4C.2B baseline (**607 passed, 0 failed, 10 ignored**, `target/release/remu.exe` `1,794,048` B `AA498205...`, `gfx.exe` `2,152,448` B `EA3F1A79...`, zero source/kernel/image changes).

**Exact blockers documented in [MEMORY_OPTIMIZATION_HANDOFF.md](MEMORY_OPTIMIZATION_HANDOFF.md):**
1. **Docker Desktop stopped:** `docker-desktop` WSL2 distro is `Stopped` and `npipe:////./pipe/dockerDesktopLinuxEngine` is absent, so the isolated `remu-guest-builder` Linux 6.12.123 `CONFIG_VIRTIO_BALLOON=y` candidate cannot be built until Docker Desktop is started.
2. **Live balloon production wiring incomplete (3 gaps):**
   - `remu-machine/src/machine.rs::VmMemory` does not yet hold `&DmaRegistry` — `VmMemory::pin_guest()` still inherits `Ok(None)` even though `dma_registry` is created in `run_boot()` for `classify_fault()`.
   - `remu-whpx/src/memory.rs::PageGate` (`enable_gate`, `transition`) is `#[cfg(test)]` only; `WhpxVm` has no production fallible `reclaim_pages` / `restore_pages` backend yet.
   - `remu-virtio/src/balloon.rs` is gated behind `#[cfg(any(test, feature = "balloon-lab"))]` and hardcoded to synthetic PFNs `16..528` (2 MiB, `[u64; 8]`), not generalized for 2048 MiB guest RAM or registered on a `virtio-mmio` slot (`0xD000_D000`) with config-change IRQ propagation.

Defaults remain `1 vCPU`, `2048 MiB`, `software-2d`. **Resume 10E.4C.3** after starting Docker Desktop and implementing those 3 opt-in production pieces.

# Historical checkpoint | Phase 10E.4C.2B | 27 December 2026

**Production memory safety & machine integration COMPLETE. Ready for Phase 10E.4C.3 (separate `CONFIG_VIRTIO_BALLOON=y` kernel candidate). Live Android reclamation remains disabled.** [Memory handoff](MEMORY_OPTIMIZATION_HANDOFF.md) records the complete DMA pin coverage, sparse-fault classification, fallible quiescence/teardown ordering, hashes, live regressions, and exact 4C.3 recipe.

- **Retained DMA protection finished:** `VirtQueue::pin_rings()` pins descriptor/avail/used rings for the ready epoch (fails closed on rejection; released on `reset()`); `VirtioNet::pending_chain_pin` protects parked RX chains; `VirtioGpu::backing_pins` pins attached 2D scatter/gather ranges via `Gpu2d::backing_ranges()` (zero new crate deps; fails closed by detaching + returning `ERR_INVALID_PARAMETER` if pinning fails; cleared after `session.reset()` and `gpu.reset()`). `DmaRegistry::DEFAULT_MAX_PINS` raised to `4096`.
- **Sparse fault handling & fallible teardown:** `SparseAccessKind` (`Mmio`, `ReclaimedRam`, `TransitionalRam`, `InvalidGpa`) classifies `ExitReason::MemoryAccess` **before** ordinary MMIO dispatch. `VirtualCpu::try_quiesce()` adds a 2-second deadline-bounded, fail-closed barrier in `remu-whpx/src/vm/smp.rs::Group` (`quiesce_failed` blocks further runs). `run_boot()` orders teardown: `try_quiesce()` → join completed shutdown hook → stop network → drop watchdog → drop vCPUs → propagate error. `run_selective()` fast path preserved.
- **Gates (`target/p10e4c2b/gates.log`):** `cargo fmt --all -- --check`, strict Clippy (`-D warnings`), locked offline tests (**607 passed, 0 failed, 10 ignored** on both default and `--features gfxstream`, +3 new tests), and release builds passed. Restored default `target/release/remu.exe` & `target/p10e4c2b/sw.exe`: `1,794,048` B (`AA498205DE4F15364EC9E9EBFA3BDF732FA88F3DE72F42BE546DD96651EC0D60`); `target/p10e4c2b/gfx.exe`: `2,152,448` B (`EA3F1A79A21D0D4F6144A5E4015BE904A2257A649B880E93C3E30F77EA5657A2`).
- **Android regressions (`target/p10e4c2b/android.txt`, balloon disabled):** `sw1in` (`35.594s`, `Enforcing`, `encrypted`, `PASS workload sw1in`, sync `111 ms`), `sw2` (`18.094s`, `Enforcing`, `encrypted`, `PASS workload sw2`, sync `81 ms`), `gfx2` (`20.281s`, RTX 5070 Ti `Vulkan 1.4.357` / `GLES 3.2`, `Enforcing`, `encrypted`, `PASS 4/4 tapped=true`, 278 flushes, sync `186 ms`; note `glprobe0` captured post-tap swapped order after early `native space`). Encrypted 256 KiB file SHA-256 `4b030db2...` survived all 3 boots and was removed. Zero leftover processes or listeners on `15555`.

Defaults remain `1 vCPU`, `2048 MiB`, `software-2d`. **Next: Phase 10E.4C.3** using the isolated Linux 6.12.123 `CONFIG_VIRTIO_BALLOON=y` builder recipe in `MEMORY_OPTIMIZATION_HANDOFF.md`.

# Historical checkpoint | Phase 10E.4C.2A | 27 December 2026

**Durable DMA ownership foundation verified. Stay in 4C.2; live reclamation remains disabled.** [Memory handoff](MEMORY_OPTIMIZATION_HANDOFF.md) records the new RAII pinning model, protected vs. remaining paths, hashes and tests. Added `crates/remu-core/src/dma.rs` (`DmaRegistry`, `DmaPin`, `ReclaimGuard`, monotonic `u64` pin IDs, leaf-lock ordering, `DEFAULT_MAX_PINS = 1024`), wired optional `pin_guest` through `GuestMemoryIo` / `GuestMemory` / `QueueMemory` (default `Ok(None)`), and attached durable `DmaPin` tokens to `VirtioSound` (`PendingTx`/`PendingRx`) and `VirtioGpu` (`lab::Deferred`). Zero overhead on dense RAM.

Default and `--features gfxstream` each passed `cargo fmt --all -- --check`, strict Clippy (`-D warnings`), locked offline tests (**604 passed, 0 failed, 10 ignored**, +4 new `remu-core::dma::tests`), and offline release builds (`target/p10e4c2a/gates.log`). Restored default `target/release/remu.exe` (`1,760,768` B, SHA-256 `4B32BE7F238EB26C06E03A665EABF832BB2447B6A542A9C323D07498B29EB105`); saved `target/p10e4c2a/gfx.exe` (`2,120,192` B, SHA-256 `2D76BABC6CD6D714C0020779EA5D76879C677343CA566589740457B0C885E72E`).

Before 4C.3, complete Phase 10E.4C.2B: pin `net.rs::pending_chain`, `VirtQueue` ring metadata (`table`/`avail`/`used`), and `remu-gpu::protocol::Backing`; add fallible machine-level `Group` quiescence, sparse-memory fault dispatch, and fallible teardown. No Android reclamation, kernel rebuild, or signed image changes. Keep defaults at `1 vCPU`, `2048 MiB`, `software-2d`.

# Historical checkpoint | Phase 10E.4C.2 | 27 December 2026

**Verified partial checkpoint. Stay in 4C.2.** [Memory handoff](MEMORY_OPTIMIZATION_HANDOFF.md) records the audit, remaining lifetime work, hashes and tests. Shared WHPX RAM copies now support checked lifetime guards. Only the isolated lab installs them. Real balloon queues drove 1 MiB release and zeroed RW/NX restoration in nine persistent-worker cycles across 1/2/4 VPs. No Android inflation.

Default and gfxstream each retained all 597 passing names and passed 600 with 0 failures and 10 ignored. Formatting, strict Clippy, release builds and Android SW1/SW2/GFX2 passed, including native touch, 12 exact pixel checks and encrypted persistence. Synced shutdown 117/215/193 ms. Software restored, images released. Evidence under `target/p10e4c2/`.

Before 4C.3, pin retained device addresses and rings, add reset generations and fallible persistent Group quiescence, and validate sparse fault dispatch and teardown. The 6.18.32 module remains incompatible with the 6.12.123 guest. No kernel or signed image changes. Keep one VP, 2048 MiB and software-2d.

# Historical checkpoint | Phase 10E.4C.1 | 27 December 2026

**Isolated virtio-balloon protocol verified. Live use blocked.** [Memory handoff](MEMORY_OPTIMIZATION_HANDOFF.md) corrects the 4A module inventory. The active system_dlkm_a contains virtio_balloon.ko built for Android 6.18.32. REMU runs patched 6.12.123 with VIRTIO_BALLOON=m. No compatible loader path was established. Do not force-load. A separate built-in candidate is the simplest reproducible guest option.

Nine new test-only protocol tests passed. Both configurations preserved 588 previous passes and finished at 597 passed, 0 failed, 10 ignored. Formatting, strict Clippy and both releases passed. Software restored. Evidence under `target/p10e4c1/`. No new dependencies, guest changes, Android runs or live RAM release. Defaults stay one VP, 2048 MiB and software-2d.

Stop before 4C.2. Require persistent VP and DMA protection, restoration before completion and a trusted guest driver. The mock grants no right to touch live memory.

# Historical checkpoint | Phase 10E.4B | 27 December 2026

**Host reclamation verified only in the isolated WHPX diagnostic.** [Memory handoff](MEMORY_OPTIMIZATION_HANDOFF.md) covers the private ledger, access audit, rollback, measurements and current hashes. Released and restored 4 KiB, 32 MiB and 48 MiB with matching private commit drops and zero target residency while absent. Three cycles per 1/2/4 VP count used joined workers. Both builds retained all 583 passing tests and added five. Formatting, strict Clippy, locked offline tests (588/0/10 each) and release builds passed. Software release restored. Evidence in `target/p10e4b/`.

Stop before 4C. No Android reclaim, live DMA leases or balloon device. Require trusted guest support, persistent VP quiescence and DMA lifetime protection first. No shared production memory changes or Android runs. Defaults remain 2048 MiB, one VP and software-2d.

# Historical checkpoint | Phase 10E.4A | 27 December 2026

**10E.4A preparation complete. Android reclamation remains blocked.** [Memory handoff](MEMORY_OPTIMIZATION_HANDOFF.md) records the design, measurements and safety gates. An isolated WHPX partition released 32 MiB of private commit and all 8192 target pages left residency after subrange unmap and decommit. Exact-address recommit, zero verification and remap preserved adjacent data. No guest ran in that probe.

One-VP software idle WS/private medians were 1592.6/1582.3 MiB at 1536 and 2072.2/2095.0 MiB at 2048. Balanced had 969.8 MiB available but 77.6 MiB free. The guest lacks a verified loadable balloon driver and virtio-mem is unset. Keep 2048 MiB, software-2d and one VP as defaults. Next is test-only 10E.4B backing control and DMA safety. No production or signed-image changes. Reused the 583/0/10 baseline from 3D.2 and 3E. Local evidence in `target/p10e4a/`.

---

# Historical checkpoint | Phase 10E.3D.3 & 10E.3E | 27 December 2026

**Phase 10E.3D.3 (extended 10-min accelerated SMP soaks) & Phase 10E.3E (matched 6-config benchmark) COMPLETE.** Zero production source code changes; verified exact Phase 10E.3D.2 binaries (`target/release/remu.exe` & `target/p10e3d2/sw.exe`: `1,741,824 B`, `EB0E718D...`; `target/p10e3d2/gfx.exe`: `2,098,176 B`, `B37EA197...`; **583 passed, 0 failed, 10 ignored**). Default remains 1 vCPU with `software-2d`.

- **`gfx-soak-v2` (2 vCPUs + RTX 5070 Ti, `613.09s`, 46 cycles, 16 APK cycles)**: `ok=true`, `errors=[]`, `boot=20.19s`, **`clocksource: tsc`**, **`ratio=1.00006`**, `host_cpu=43.95%` (lower than `sw-v2`'s `56.34%`), `sf=699`/`ss=863` stable, `gpu_fatal=false`, `gfx_errors=0`, `dropped=0`, `IRQ0=80/80`, `priv 2837.0→3114.5 MiB` (plateaued), `threads 70→102`, synced `214 ms`.
- **`gfx-soak-v4` (4 vCPUs + RTX 5070 Ti, `602.03s`, 45 cycles, 15 APK cycles)**: `ok=true`, `errors=[]`, `boot=22.62s`, **`clocksource: tsc`**, **`ratio=0.99998`**, `host_cpu=52.93%` (< half of `sw-v4`'s `116.52%`), `sf=736`/`ss=900` stable, `gpu_fatal=false`, `gfx_errors=0`, `dropped=0`, `IRQ0=95/95`, `priv 2825.3→3001.0 MiB` (plateaued), `threads 67→99`, synced `160 ms`.
- **6-config benchmark (`target/p10e3d3/bench_6cfg.json`, 6/6 `tsc`, 0 `dropped`)**:
  - `sw-v1` (`18.50s`, idle `13.27%`, `4t=0.375s`), `sw-v2` (`18.73s`, idle `19.08%`, `4t=0.359s`), `sw-v4` (`29.89s`, idle `47.67%`, `4t=0.375s`).
  - `gfx-v1` (`18.41s`, idle `13.16%`, `4t=0.406s`), `gfx-v2` (`19.67s`, idle `19.88%`, `4t=0.344s`), `gfx-v4` (`21.23s`, idle `25.25%`, **`4t=0.250s`** — 1.62× faster than `gfx-v1`).

See **[SMP_PERFORMANCE_REPORT.md](SMP_PERFORMANCE_REPORT.md)** and [MULTI_VCPU_HANDOFF.md](MULTI_VCPU_HANDOFF.md). **Ready for Phase 10E.4 (Advanced Memory Optimization).**

---

# Historical checkpoint | Phase 10E.3D.2 | 27 December 2026

**Phase 10E.3D COMPLETE (both software SMP and physical NVIDIA RTX 5070 Ti `gfxstream` SMP verified at 2 and 4 vCPUs).** Default remains 1 vCPU with `software-2d`.

Enabled safe multi-vCPU `LiveWhpxAperture` with synchronized exclusive execution barriers:
- `crates/remu-whpx/src/vm.rs`: added `aperture_handles: AtomicUsize` (explicit `Clone` + `Drop` auto-unmaps remaining slots on the last owner) and `cancel_occupied_vcpus()` + `acquire_exclusive_execution()` so `map_external()` / `unmap_external()` cancel any running workers before acquiring `execution.write()`. Added `live_aperture_supports_smp_with_tracked_refcounts_and_unmaps_on_drop` (serialized via `APERTURE_TEST_LOCK`).
- `crates/remu-whpx/src/vm/smp.rs`: `Group::create()` validates `Arc::strong_count(p) == 1 + p.aperture_handles` (allows tracked apertures while rejecting unexpected clones).
- `crates/remu-cli/src/boot.rs`: lifted the blanket `vcpus > 1 && gfxstream_live` restriction for validated 1/2/4-vCPU configurations (`--gpu-backend gfxstream` remains opt-in).
- `crates/remu-whpx/tests/whpx_integration.rs`: updated `exclusive_slots_reject_stale_kicks_and_aperture_aliases` (diagnostic `with_vcpu_workers()` still rejects issued apertures).

- **`gfx-v2` (2 vCPUs + RTX 5070 Ti, 65.67s, 7 cycles)**: `ok=true`, `errors=[]`, **`boot=21.16s`**, **`clocksource: tsc` (0 skew)**, **`elapsed_ratio=1.00043`**, `sf=695`/`ss=853` stable, `screencap=114,468–114,772 B`, `IRQ0=81/81`, `dropped=0`, `gpu_fatal=false`, `gfx_errors=0`, `ap_ok=true`, `local_io=92.9%`, `quiesce_ms=3,416.1 (3.8%)`, synced `204 ms`.
- **`gfx-v4` (4 vCPUs + RTX 5070 Ti, 65.80s, 7 cycles)**: `ok=true`, `errors=[]`, **`boot=22.72s`**, **`clocksource: tsc` (0 skew)**, **`elapsed_ratio=0.99959`**, `sf=746`/`ss=905` stable, `screencap=114,371–114,807 B`, `IRQ0=95/95`, `dropped=0`, `gpu_fatal=false`, `gfx_errors=0`, `ap_ok=true`, `local_io=93.1%`, `quiesce_ms=9,457.0 (10.2%)`, synced `210 ms`.

**Gates (`target/p10e3d2/gates.log`):** fmt, strict Clippy (`-D warnings`), locked offline tests (**583 passed, 0 failed, 10 ignored**, zero warnings), and release builds passed on both default (`1,741,824 B`, `EB0E718D7AE440BEF16EE7F9052970DA3E3CAEFE143A13575557D8F80667BEEA`) and `--features gfxstream` (`2,098,176 B`, `B37EA19737B9EC32ECC6E0E4890FFE40EE848A28A40A78C2E10E4EC3575CC5E5`). Default 1-vCPU software binary restored. **Ready for Phase 10E.3E** (matched CPU performance benchmarking). See [MULTI_VCPU_HANDOFF.md](MULTI_VCPU_HANDOFF.md).

---

# Historical checkpoint | Phase 10E.3D.1 | 27 December 2026

**Software SMP validation COMPLETE (10-min soaks passed on both 2 and 4 vCPUs; 0 errors, 0 restarts, flat memory, ±0.015% timekeeping). Overall Phase 10E.3D remains PARTIAL** solely pending **Phase 10E.3D.2 (multi-vCPU `LiveWhpxAperture` / `gfxstream` integration)**.

Zero production source code changes; verified exact Phase 10E.3C.12 executable (`target/release/remu.exe` & `target/p10e3c12/sw.exe`: `1,741,312 B`, `1EB1A0611747CB513C92276181DFF1E4FD8BE0E5A69C3DC96E289D32B234C8C4`; **582 passed, 0 failed, 10 ignored**).

- **`soak-v2` (2 vCPUs, `602.78s`, 44 cycles, 15 APK install/uninstalls, 44 file SHA-256 roundtrips, 44 screencaps)**: `ok=true`, `errors=[]`, `boot=19.12s`, **`clocksource: tsc` (0 skew)**, **`elapsed_ratio=1.00015`**, `sf=695`/`ss=868` stable, `priv 2094.6→2104.0 MiB`, `threads 12→10`, `IRQ0=81/81`, `dropped=0`, `max_backlog=1`, `local_io=2,180,496` (**97.2%** of `IoPort`), `quiesce_ms=9,155.0` (**1.47%**), `cancel_retries=0`, `host_cpu=56.34%` (of 1 core), `battery=42`, `marker_ok=true`, synced `109 ms`.
- **`soak-v4` (4 vCPUs, `610.06s`, 48 cycles, 16 APK install/uninstalls, 48 file SHA-256 roundtrips, 48 screencaps)**: `ok=true`, `errors=[]`, `boot=37.48s`, **`elapsed_ratio=0.99995`**, `sf=757`/`ss=902` stable, `priv 2085.2→2110.0 MiB`, `threads 16→12`, `local_io=2,168,952` (**94.6%** of `IoPort`), `cancel_retries=0`, `host_cpu=116.52%`, `battery=42`, `marker_ok=true`, synced `194 ms`. *Honest anomaly:* LAPIC verification failed at boot (`lapic_fail=true`), ran on PIT IRQ0 (`161,881/161,881` exact retirement), `42 ms` skew demoted `tsc` → `refined-jiffies`, `max_backlog=32` / `dropped=319` (0.2% of 162,220 ticks), `quiesce_ms=58,461.4` (9.0%).
- Cleanup verified: zero orphaned `remu`/`sw`/`gfx` processes, zero port `15555` listeners. Note: `toybox wget` is absent in Android 17 guest; network check skipped via `wget` error string (not a host failure).

Keep 1 vCPU with `software-2d` as default. **Next: Phase 10E.3D.2** (multi-vCPU `LiveWhpxAperture` / `gfxstream`). See [MULTI_VCPU_HANDOFF.md](MULTI_VCPU_HANDOFF.md) and `target/p10e3d1/`.

---

# Historical checkpoint | Phase 10E.3D | 27 December 2026

**Software SMP validated 12/12 with `clocksource: tsc`, zero skew, zero dropped ticks, and ±0.40% timekeeping; 10E.3D remains PARTIAL** solely because multi-VP live `gfxstream` is explicitly gated off by design (`crates/remu-cli/src/boot.rs:265`, `crates/remu-whpx/src/vm.rs:968`), and mixed-workload runs were 90s (not 10–15 min).

Zero source code changes in 10E.3D; verified exact Phase 10E.3C.12 binaries (`target/release/remu.exe` & `target/p10e3c12/sw.exe`: `1,741,312 B`, `1EB1A061...`; `target/p10e3c12/gfx.exe`: `2,096,128 B`, `2F859C7F...`; **582 passed, 0 failed, 10 ignored**).

- **9/9 cold boots (`target/p10e3d/boot_matrix.json`)** — all `ok`, `Enforcing`, `ro.adb.secure=1`, `encrypted`, all AP SHA-256s matched, **9/9 `clocksource: tsc` (0 skew)**, **0 `LAPIC` fails**, **0 `dropped`**, exact `IRQ0`, synced shutdown:
  - 1 vCPU (×3): `18.09–19.20s`, `IDLE 1.0004–1.0022`, `IRQ0 83/83`, WS `1894.8–1904.9 MiB`, 10 threads, sync `135–169 ms`.
  - 2 vCPUs (×3): `18.11–20.28s`, `IDLE 0.9973–1.0017`, `IRQ0 80/80`, WS `2022.4–2066.8 MiB`, 12 threads, sync `135–213 ms`.
  - 4 vCPUs (×3): `20.44–21.61s`, `IDLE 1.0008–1.0040`, `IRQ0 95/95`, WS `2067.0–2071.4 MiB`, 14 threads, sync `61–201 ms`.
- **Mixed workloads (`target/p10e3d/mixed_and_gfx.json`)**:
  - `mixed-v2` (98.77s, 10 cycles): `boot=18.09s`, `tsc`, **`ratio=0.9999`**, `sf=697`/`ss=867` stable, `priv 2080.6→2096.0 MiB`, `threads 12→11`, `local_io=628,354` (93.5% of `IoPort`), `quiesce_ms=2,327.6` (2.0%), synced `170 ms`.
  - `mixed-v4` (96.45s, 10 cycles): `boot=19.38s`, `tsc`, **`ratio=1.0007`**, `sf=740`/`ss=910` stable, `priv 2091.1→2096.1 MiB`, `threads 14→13`, `local_io=617,576` (93.6% of `IoPort`), `quiesce_ms=6,971.6` (6.0%), synced `218 ms`.
- **1-vCPU `gfxstream` regression (`gfx-v1-reg`)**: `boot=18.14s`, RTX 5070 Ti `Vulkan 1.4.357`, `Enforcing`, `encrypted`, `screencap=756,740 B`, synced `135 ms`.

Keep 1 vCPU with `software-2d` as default. Remaining before full 10E.3D sign-off: multi-VP `LiveWhpxAperture` / `gfxstream` design & verification, plus a 10–15 min SMP soak. See [MULTI_VCPU_HANDOFF.md](MULTI_VCPU_HANDOFF.md).

---

# Historical checkpoint | Phase 10E.3C.12 | 27 December 2026

**Selective SMP quiescence implemented and live-verified: 2-vCPU boot dropped `27.05s → 17.94s` (−33.7%, faster than 1 vCPU!) and 4-vCPU boot dropped `32.64s → 21.44s` (−34.3%).**

Added `VirtualCpu::run_selective()` and `quiesce()` (`crates/remu-core/src/hypervisor.rs`, `crates/remu-whpx/src/vm/smp.rs`), `Platform::uart_irq_asserted()` (`crates/remu-machine/src/platform.rs`), and an explicit `is_local_io_exit()` allowlist (`crates/remu-machine/src/machine.rs`: non-string COM1 UART byte R/W, POST code `0x80` byte OUT, non-Qword ACPI PM timer IN; batch cap 64). Unconditionally calls `vcpu.quiesce()` before returning to the global loop (`MMIO`/DMA, `host_notify`, `inject_routed`/LAPIC snapshots, `map_memory`/`unmap_memory`, `ApicEoi`, `Halt`, `Canceled`, reset, shutdown). All `unsafe` and `partition.execution` invariants unchanged.

- **`c12-one` (1 vCPU)**: `boot=19.23s`, **`clocksource: tsc` (0 skew)**, `IDLE ratio=1.0032`, `IRQ0=83/83`, `dropped=0`, synced `140 ms`.
- **`c12-two` (2 vCPUs)**: **`boot=17.94s`** (was `27.05s`), **`clocksource: tsc`** (`IDLE ratio=0.9946`), `quiesce_calls` **`−60.0%`**, `quiesce_ms` **`5,080.8 → 1,583.6 ms` (−68.8%)**, `cancel_reqs` **`−60.0%`**, `local_io=329,823`, `dropped=0`, `IRQ0=80/80`, synced `185 ms`. (Note: benign post-promotion `tsc-early` handoff log 4 ms after `Switched to clocksource tsc`.)
- **`c12-four` (4 vCPUs)**: **`boot=21.44s`** (was `32.64s`), **`clocksource: tsc` (0 skew)**, `IDLE ratio=0.9990`, `quiesce_calls` **`−56.6%`**, `quiesce_ms` **`12,623.2 → 5,219.1 ms` (−58.7%)**, `cancel_reqs` **`−56.6%`**, `local_io=339,674`, `dropped=0`, `IRQ0=95/95`, synced `192 ms`.

**Gates (`target/p10e3c12/gates.log`):** `cargo fmt --all -- --check`, strict workspace Clippy (`-D warnings`), locked offline workspace tests (**582 passed, 0 failed, 10 ignored**, +1 new test `selective_local_io_allowlist_excludes_ram_and_control_ports`; `whpx_integration` 16/16, `kernel_boot` 7/7), and offline release builds passed on both default and `--features gfxstream`. Default 1-vCPU software binary restored; keep 1 vCPU with `software-2d` as default. See [MULTI_VCPU_HANDOFF.md](MULTI_VCPU_HANDOFF.md).

---

# Historical checkpoint | Phase 10E.3C.11 | 27 December 2026

**SMP cancellation breakdown quantified; all 3 counts kept `clocksource: tsc` within 0.5% of wall clock.**

Added zero-overhead pure-memory counters (`smp_stats`, `exits_io`, `exits_eoi`, `exits_mmio`, `exits_halt`, `quiesce_calls`, `quiesce_ms`, `cancel_reqs`, `cancel_retries`, `peer_natural`) printed only at shutdown under `REMU_TIMER_TRACE=1`. No execution semantics, watchdog, timer, or barrier rules changed.

- **`c11-one` (1 vCPU)**: `boot=18.09s`, **`clocksource: tsc` (0 skew)**, `IDLE ratio=1.0001`, `IRQ0=83/83/83`, `dropped=0`, synced `187 ms`.
- **`c11-two` (2 vCPUs)**: `boot=27.05s`, **`clocksource: tsc` (0 skew)**, `IDLE ratio=1.0047`, `IRQ0=76/76/76`, `dropped=0`, **`quiesce_ms=5,080.8 (15.3%)`**, `cancel_reqs=610,288` (`retries=0`), `exits_io=378,134 (56.2%)`, `exits_mmio=257,654 (38.3%)`, synced `110 ms`.
- **`c11-four` (4 vCPUs)**: `boot=32.64s`, **`clocksource: tsc` (0 skew)**, `IDLE ratio=0.9955`, `IRQ0=84/84/84`, `dropped=0`, **`quiesce_ms=12,623.2 (32.5%)`**, `cancel_reqs=1,606,887` (`retries=0`), `exits_io=384,941 (64.3%)`, `exits_mmio=178,152 (29.8%)`, synced `86 ms`.

**Exact cause & next step (for Codex):** `100%` of `cancel_reqs` are bulk-synchronous peer-exit cancellations in `Group::run()` (`cancel_retries=0`). **`IoPort` (`56.2%–64.3%`) never touches guest RAM**, yet cancels all `N-1` peers and consumes **32.5% of 4-vCPU wall time**. Safely skipping peer quiescence on `IoPort` requires separating RAM-free local exit servicing from `host_notify` / `VmMemory` / parked-LAPIC `is_vector_busy` barriers (see design in [MULTI_VCPU_HANDOFF.md](MULTI_VCPU_HANDOFF.md)).

**Gates (`target/p10e3c11/gates.log`):** fmt, strict Clippy (`-D warnings`), locked offline tests (**581 passed, 0 failed, 10 ignored**), and release builds passed on both default (`1,737,216 B`, `218A948A08DBACF4A219C888457ADD36C913DEDB4B2AA0901B0AB1AC18F0ECAD`) and `--features gfxstream` (`2,092,544 B`, `4C54E1352960C90ECB7E1799163631A9C8E3BACF6DE08EA57D486D2BEC68EE50`). Default 1-vCPU software binary restored; keep 3D blocked pending the `IoPort` quiescence bypass.

---

# Historical checkpoint | Phase 10E.3C.10 | 27 December 2026

**Diagnostic-induced TSC demotion isolated and fixed; 4-vCPU still occasionally skews under `Group::run()` cancellation load.**

Controlled 6-vs-6 early-boot probes on unchanged `target/p10e3c8/sw.exe` proved `REMU_TIMER_TRACE=1`'s synchronous `eprintln!("[pit] ...")` every 100 ms on the VM coordinator thread triggered TSC demotion:
- Without `REMU_TIMER_TRACE=1`: **6/6 `TSC_OK`** (`0%` demoted; 1 `LONG_SKIP`).
- With `REMU_TIMER_TRACE=1`: **3/6 `DEMOTED`** (`132/119/80 ms` skew) + 1 `LONG_SKIP`.

Updated `crates/remu-machine/src/machine.rs` so `REMU_TIMER_TRACE=1` buffers up to 256 samples in memory and flushes after the VM loop exits (`REMU_TIMER_TRACE=live` preserves live 100 ms stderr output for explicit bracketing). No changes to LAPIC, PIT, IRQ0, queue cap, watchdog, or guest clocks.

- **`c10-one` (1 vCPU, `REMU_TIMER_TRACE=1`)**: `boot=20.05s`, **`clocksource: tsc` (0 skew)**, `IDLE ratio=1.0023`, `LOC_HZ=[408.1]`, `IRQ0=83/83/83`, `dropped=0`, synced `167 ms`.
- **`c10-two` (2 vCPUs, `REMU_TIMER_TRACE=1`)**: `boot=28.59s`, **`clocksource: tsc` (0 skew)**, `IDLE ratio=1.0003`, `LOC_HZ=[313.4, 330.7]`, `IRQ0=76/76/76`, `dropped=0`, synced `212 ms`.
- **`c10-four` (4 vCPUs, `REMU_TIMER_TRACE=1`)**: `boot=33.22s`, `refined-jiffies` (`88 ms` skew), `IDLE ratio=0.9503`, `LOC_HZ=[230.8, 236.1, 239.8, 239.0]`, `IRQ0=83/83/83`, `dropped=0`, `worker_canceled=1,645,218` (`41.3k/s`), synced `212 ms`.

**Gates (`target/p10e3c10/gates.log`):** `cargo fmt --all -- --check`, strict workspace Clippy (`-D warnings`), locked offline workspace tests, and offline release builds passed on **both** default and `--features gfxstream`: **581 passed, 0 failed, 10 ignored** (including `whpx_integration` 16/16 with `lapic_periodic_timekeeping_under_exits` and `kernel_boot` 7/7). Restored default `target/release/remu.exe` & `target/p10e3c10/sw.exe`: `1,736,192 B` (`539736A9BC05AA09248963AE5BCE05ECF2B5D84B5D721815F6064CDFCEBC5433`). `target/p10e3c10/gfx.exe`: `2,090,496 B` (`47043157D4E2EB18858B8C3E64DC90F264CE32ABA43C202A97E296CA3A3E3410`). Keep 1 vCPU with `software-2d` as default; keep 3D blocked until 4-vCPU `tsc` selection is reliable under `Group::run()`. See [MULTI_VCPU_HANDOFF.md](MULTI_VCPU_HANDOFF.md).

---

# Historical checkpoint | Phase 10E.3C.9 | 27 December 2026

**No 3C.8 LAPIC regression found; zero production code changes.** WHPX native 250 Hz periodic LAPIC timer probe (`lapic_periodic_timekeeping_under_exits` in `crates/remu-whpx/tests/whpx_integration.rs`) confirmed `249.4 / 249.6 / 245.7 / 247.8 / 246.5 Hz` across 1/2/4 VPs even under ~4,800 peer exits/sec. Re-running the **exact unchanged preserved `target/p10e3c8/sw.exe` (`D589D5A8...`)** passed **both LAPIC verification and TSC watchdog verification** at 1, 2, and 4 vCPUs (`Switched to clocksource tsc`, **zero skew**):

- **1-vCPU (`c8-one`)**: `boot=18.08s`, `IDLE ratio=1.0014`, `LOC_HZ=[435.6]`, `IRQ0=83`, synced `136 ms`.
- **2-vCPU (`c8-two`)**: `boot=53.08s`, `IDLE ratio=0.9972`, `LOC_HZ=[290.3, 275.6]`, `IRQ0=76`, synced `269 ms`.
- **4-vCPU (`c8-four`)**: `boot=31.80s`, `IDLE ratio=0.9976`, `LOC_HZ=[291.6, 268.6, 258.0, 268.9]`, `IRQ0=84`, synced `142 ms`.

**Exact cause of 3C.8's `0.9350`/`0.8100` ratios:** On boots where Linux's early-boot (~`1.4s`) watchdog intermittently demotes `tsc-early` to `refined-jiffies` (`156/72 ms` skew), monotonic uptime falls back to raw `jiffies` (which can lag real time under host contention). When `tsc` stays selected, all three counts track wall time within **0.3%** (`0.9972–1.0014`). Next: measure and reduce the intermittent early-boot watchdog skew window on SMP so `tsc` selection is repeatable before starting 3D. Keep 1 vCPU with `software-2d` as default. See [MULTI_VCPU_HANDOFF.md](MULTI_VCPU_HANDOFF.md) and `target/p10e3c9/`.

No production code changed; `target/release/remu.exe` matches `target/p10e3c8/sw.exe` (`1,733,632 B`, `D589D5A8AAA0C5E4F45D27FB94299FC4BC7F770529D43FB966736ABB1E2344EA`). `cargo fmt --all -- --check`, `cargo clippy -p remu-whpx --all-targets --offline -- -D warnings`, and the new WHPX probe test passed.

---

# Historical checkpoint | Phase 10E.3C.8 | 27 December 2026

**Partial checkpoint. Keep 3D blocked.** Short watchdog waits and timed channel 2 I/O restored one-VP PIT calibration. A bounded path serves repeated channel 2 reads while IF is initially clear on one VP. Linux measured the expected 25 jiffies in four verbose kernel checks after the watchdog change, versus 55 before it. The 32-tick queue, IRQ0 snapshot rules and guest clock checks are unchanged.

Final 1/2/4-VP Android boots took 29.86/46.42/67.02 s. No LAPIC verification failure appeared. Peak queue depths were 3/1/1 with zero overflow and Linux IRQ0 counts exactly matching 104/85/97 retired requests. One VP retained TSC. SMP switched to refined-jiffies after 156/72 ms skew. Four VPs also logged a failed fast TSC probe before using the existing WHPX frequency hint. Idle guest/host ratios were 0.9983/0.9350/0.8100. **SMP time progression regressed** from 3C.7. Next measure periodic LAPIC delivery and VP run gaps after the PIT stops. See [the 3C.8 handoff](MULTI_VCPU_HANDOFF.md) and `target/p10e3c8/`.

Both configurations passed 580 tests with 0 failures and 10 ignored. All 577 earlier passing tests remain. Formatting, strict Clippy and releases passed. Authenticated ADB, enforcing SELinux, encrypted storage, pinned AP hashes and cleanup passed. Synced shutdown took 173/315/552 ms. The software release is restored and one VP remains the default.

---

# Historical checkpoint | Phase 10E.3C.7 | 27 December 2026

**IRQ0 coalescing corrected. Timing remains open before 3D.** WHPX denied the previous IRR/ISR register reads (0xC0350006). The boolean helper silently treated errors as idle. A parked State2 snapshot showed immediate IRR visibility, and an unguarded double submission yielded one guest handler at 1/2/4 VPs. REMU now tracks one observed IRQ0 route until both IRR and ISR clear. The IOAPIC retains a blocked edge and services other pins. No watchdog, queue cap or guest clock changes.

All nine Linux IRQ0 readings landed inside the corresponding host submission windows. Android booted at 1/2/4 VPs in 24.44/34.16/43.36 s with idle ratios 0.9928/0.9924/0.9977 and synced shutdown in 162/141/246 ms. LAPIC timer verification failed on all three. One VP failed PIT calibration with and without tracing. Two and four VPs reported 36/90 ms skew. All three overflowed the bounded queue (118/95/31 ticks). Next isolate sustained LAPIC busy periods and calibration timing using [the 3C.7 handoff](MULTI_VCPU_HANDOFF.md).

Both configurations passed 577 tests with 0 failures and 10 ignored, retaining all 574 prior passes. Formatting, strict Clippy, releases and 15 hardware tests passed. The one-VP panic did not recur in ten targeted boots. The software release remains the one-VP default. Evidence and hashes are in `target/p10e3c7/` and the handoff.

---

# Historical checkpoint | Phase 10E.3C.6 | 27 December 2026

**1-vCPU clocksource fixed; SMP skew reduced 6.1x (2-vCPU) and 2.7x (4-vCPU).**

Fixed collapsed PIT ticks in `Platform::advance()` (`crates/remu-machine/src/platform.rs`: bounded `pending_timer_ticks` cap 32, one edge per unacknowledged cycle, immediate `next_deadline` while catching up, mask clears backlog) and stale pre-run `now` in `run_boot()` (`crates/remu-machine/src/machine.rs`: fresh `exit_now = start.elapsed()` passed to `handle_io` and 1-vCPU post-exit `advance_with_irq0_busy`). Added `VirtualCpu::is_vector_busy()` (`crates/remu-core/src/hypervisor.rs`, `crates/remu-whpx/src/vm.rs`, `vm/smp.rs`) and opt-in `REMU_TIMER_TRACE=1` telemetry.

- **1-vCPU (`one-fix2`)**: `boot_completed=30.48s` (was `33.000s`), **promoted to permanent `clocksource: tsc`** (`1996.730 MHz`, **zero skew**, **zero `TSC found unstable`**), `idle_time` ratio **`0.9965`** (`5.060s/5.078s`), `IO-APIC 0-edge timer=8851` (**249 Hz**), synced shutdown `253 ms`.
- **2-vCPU (`two-trace`)**: **passed LAPIC timer verification** (zero `APIC timer disabled`), `boot_completed=33.61s` (was `55.33s`), `idle_time` ratio **`0.9054`** (`post_work` `1.0638`), `tsc-early` skew **`73 ms`** (was `445 ms`), `edges=103 unmasked_ticks=95 dropped=0 max_backlog=7 busy_skips=0`, pinned AP1 SHA-256 matched, synced shutdown `212 ms`.
- **4-vCPU (`four-trace`)**: `boot_completed=93.22s`, CPUs `0-3` online, all 3 AP SHA-256s matched, `idle_time` ratio **`0.8206`** (`post_work` `0.9451`), `tsc-early` skew **`67 ms`** (was `179 ms`), `edges=25493 unmasked_ticks=25482 dropped=0 max_backlog=9 busy_skips=0`, synced shutdown `494 ms`.

**Remaining open item before Phase 10E.3D:** In SMP, Linux counted `82/103` (`79.6%`, 2-vCPU) and `19,806/~24,900` (`79.5%`, 4-vCPU) of emitted IRQ0 edges with `busy_skips=0`, pointing to asynchronous `WHvRequestInterrupt` pending-slot coalescing on peer exits before VP 0 enters `WHvRunVirtualProcessor`. Do not disable clock checks; keep 1 vCPU with `software-2d` as default.

**Gates (`target/p10e3c6/gates.log`):** `cargo fmt --all -- --check`, strict workspace Clippy (`-D warnings`), locked offline workspace tests, and offline release builds passed on **both** default and `--features gfxstream`: **574 passed, 0 failed, 10 ignored** (2 new tests: `pit_catchup_preserves_missed_ticks_up_to_cap_and_drops_when_masked`, `pit_catchup_respects_irq0_busy_without_coalescing`; `kernel_boot` 7/7, `whpx_integration` 14/14). Default `target/release/remu.exe` and `target/p10e3c6/sw.exe`: `1,725,952 B` (`39C156402614F6043C45AD4D0723F1B882F49EAD6A26EAAF180CCE27AEA18B45`). `target/p10e3c6/gfx.exe`: `2,081,792 B` (`A425CD1F255F1518D23EBB7B6074BD45C11E8402640EDB0E821B75EBDE96CC92`). See [MULTI_VCPU_HANDOFF.md](MULTI_VCPU_HANDOFF.md).

---

Earlier checkpoints below are historical.

# Historical checkpoint | Phase 10E.3C | 27 December 2026

Experimental software `start --vcpus 2` and `--vcpus 4` reached Android boot completion with CPUs 0–1 and 0–3 online, matching cpuinfo, authenticated ADB, SELinux Enforcing, encrypted storage and pinned work on every AP. Shutdown synced in 342/494 ms. Keep one VP and software graphics as defaults. Multi-VP live gfxstream is blocked.

The 3B xAPIC timeout came from AP startup suspension after direct register seeding. Native INIT/SIPI, duplicate SIPI, restart, directed IPI, AP timers, cancellation and the shared-memory barrier passed hardware checks. MADT follows VM size. Workers run concurrently and the controller drains peers before device service or host RAM access.

**Timing remains open.** Both SMP boots failed LAPIC timer verification and switched to refined-jiffies after 445/179 ms watchdog skew. One single-VP kernel test panicked during IRQ0 verification and the unchanged suite passed on rerun. Investigate PIT deadlines, missed ticks and cross-CPU time before full 3D validation. Do not disable clock checks. See [the 3C handoff](MULTI_VCPU_HANDOFF.md) for evidence, hashes and next steps.

Final software and gfxstream gates each passed 572 tests with 0 failures and 10 ignored. All 567 prior passing tests remain. Both one-VP regressions passed native input and pixels, networking and cross-boot encrypted persistence. Shutdown synced in 242/152 ms. Default software executable restored. Evidence under `target/p10e3c/`.

---

Earlier checkpoints below are historical.

# Historical checkpoint | Phase 10E.3B | 27 December 2026

**10E.3B complete for synthetic WHPX execution.** Two rounds at 1/2/4 VPs passed shared-RAM rendezvous, guest CPUID identification, register isolation, targeted cancellation and joined teardown. The worker scope excludes host RAM and GPU aperture access. The direct-entry diagnostic uses xAPIC off. A two-VP xAPIC-on attempt timed out at the rendezvous. Separate LAPIC identity and BSP checks passed. AP startup is unverified.

Both builds retained all 561 prior passes with six additions (567 passed, 0 failed, 10 ignored, no warnings). One-vCPU Android software and NVIDIA boots passed native input, exact pixels, secure ADB, networking, encrypted marker persistence, synced shutdown and cleanup. Default software restored. Evidence and hashes in [MULTI_VCPU_HANDOFF.md](MULTI_VCPU_HANDOFF.md) and `target/p10e3b/`.

**Next is 10E.3C.** Start with the xAPIC startup state and controlled AP trampoline instructions in the handoff. Keep Android at one VP. Preserve graphics §40 and existing uncommitted work. No CLI SMP support yet.

## Previous checkpoint | Phase 10E.2E.5G.2 | 27 December 2026

**10E.2E.5 complete.** The 660 s accelerated gate passed 29 cycles (669.08 s including final checks). All 15 workload GLES captures matched exactly, ten Settings captures were nonblank and both native window color checks passed. Zero context rejections, invalid readbacks or framework restarts. Contexts started at 13, peaked at 16/22 and ended at 13 before reset. Active ASG rings rose 20 to 45 and process private commit grew 107.38 MiB. Long-session growth remains a limitation. Reset cleared tracked GPU resources. Synced shutdown, encrypted software persistence, disk release and process/port cleanup passed. See [graphics handoff](GPU_ACCELERATION_HANDOFF.md) §40.

Reused the §39 binaries and 561/0/10 test baseline per configuration. `target/release/remu.exe` remains software. Accelerated build and evidence in `target/p10e2e5g1/`. Next is [10E.3B WHPX multi-vCPU foundation](MULTI_VCPU_HANDOFF.md). No SMP implementation started. Treat earlier pending soak instructions as historical.

## Historical checkpoint | Phase 10E.2E.5G.1 | 26 December 2026

The first failure was CTX_CREATE OOM at 16 resident contexts. The subsequent 0x1204 readbacks correctly rejected a missing context. `crates/remu-gpu/src/experimental.rs` now bounds opt-in live Android at 22 simultaneous contexts, keeping the isolated lab at 16. Three regressions in `crates/remu-virtio/src/gpu/lab/tests.rs` cover shared readback under pressure, admission limits and stale fence isolation. Both configurations passed fmt, strict Clippy, locked tests **561/0/10** (all 558 prior passes retained) and release builds. Default `target/release/remu.exe` restored. Accelerated `target/p10e2e5g1/gfx.exe` preserved.

An interim 20-context build failed two concurrent captures. The final audited session reached 22 contexts, passed 12/12 exact quadrant screenshots over four launches and force-stops, stable SurfaceFlinger/system_server 669/859, 1077 flushes, clean reset and synced shutdown (88 ms). The quota is finite. The original 660-second soak remains partial. **Next is 10E.2E.5G.2** for the full soak, resource and cleanup checks, final documentation and completion decision. See [GPU_ACCELERATION_HANDOFF.md section 39](GPU_ACCELERATION_HANDOFF.md) for hashes, logs and commands. Preserve the completed 10E.3A plan in `MULTI_VCPU_HANDOFF.md`. No SMP changes.

## Historical graphics checkpoint

### Phase 10E.2E.5 — 26 December 2026 (color fix, 558/0/10, 3v3 benchmark, Vulkan 256/256; soak partial at cycle 20)

Read `GPU_ACCELERATION_HANDOFF.md` §38 first. All automated gates (**558/0/10** on both configs, `missing=[]` vs 551 baseline), the software-2D R↔B color fix (`swAhost.png` verified exact `[R,G,B,Y]`), 3v3 matched benchmark, native input/resize/minimize/rotation/Vulkan checks (**256/256 magenta**), and encrypted userdata persistence **PASS**. The 660s soak is **PARTIAL (20 cycles / 455.8s)** due to cycle-20 `[gpu-lab] FROM_HOST_ERR ctx=20 id=679..681 -> 0x1204` (`ERR_INVALID_CONTEXT_ID`).

- Default `target/release/remu.exe` & `target/p10e2e5/sw.exe`: **`1,622,016` B**, SHA-256 `B926EB5B1271784EE065140B0C6E0F49C605695227C3DBA03B811F4E16D9585A`.
- Gfxstream `target/p10e2e5/gfx.exe`: **`1,975,296` B**, SHA-256 `39490EF54FA8C702ED0DF7112B18B2A1F3213D6E81AB1BE371300EEB20440F6E`.
- Pinned `gfxstream_backend.dll`: **`7,817,216` B**, SHA-256 `F8234FA5BF235C6C792725526F00C25E233D363BA0371DD369F8BA72F0EFE7BC`.
- Next step: diagnose cycle-20 `FROM_HOST_ERR ctx=20 id=679..681 -> 0x1204`, close the full 660s soak, then proceed to Phase 10E.3 (multi-vCPU). Do not commit or push.

Earlier status claims below are historical.

# REMU handoff - Phase 10E.2E.3, 25 December 2026

Read GPU_ACCELERATION_HANDOFF.md section 35 first. Final evidence
is under target/p10e2e3/final/. Default target/release/remu.exe
remains software-2d. Use final/feature.exe in a fresh process for
opt-in acceleration. Leave the pinned DLL loaded until process exit.
Preserve the uncommitted workspace. No commits or pushes.

- Both configurations passed 551, failed 0, ignored 10. All 542
  earlier passes retained. Formatting, strict Clippy and locked
  release gates passed. Default 1,621,504 bytes, feature 1,953,280.
- All eight startup errors were valid Linux GEM operations on software
  IDs 2 and 3. Track their owners without native calls. Preserve the
  scanout, backing, fence and quiescent staging fixes in section 35.
- An earlier extended run lost guest services under fragmentation.
  The exact guest crash cause remains unknown. Only the live sparse
  region grew to 96 MiB. Final peak mapped 69.21 MiB. Do not shrink
  it to the isolated lab size. Keep allocation limits and RW/NX.
- Final 1807 s run passed 81 cycles, 41/41 GLES checks, native touch,
  HTTP and stable service PIDs. 19,443 frames at 1.573 ms host work
  per frame. Reset balanced all 391 maps and 1361 ColorBuffers.
  Default Android passed display, authenticated ADB, enforcing SELinux,
  encrypted marker recovery and synced shutdown.
- Threads 74 to 103 and private commit 2895.69 to 3042.00 MiB.
  The system_server context retained 37 rings, up from four. Growth
  slowed late. No demonstrated permanent plateau or safe forced trim.
  Next isolate system-owned ASG creation and supported retirement.
  Keep Windows dedicated counters separate from device totals.
  Guest Thread HAL aborts remain independent. Stop at this checkpoint.

### Phase 10E.2E.3B - Persistent ASG Resource Identification (26 December 2026, COMPLETE)

Investigated why the persistent system_server context creates and retains 33
additional ASG rings (thread count 74→103, private commit +146.31 MiB).

**Instrumentation added** (all opt-in via `REMU_GPU_AUDIT=1`, bounded to 256
ring events, no stderr flooding):
- `crates/remu-gpu/src/experimental/audit.rs`: `RingEvent`/`RingOp` enum
  (Create, Map, Unmap, Unref, Start, Destroy), `RingState` tracking per-ring
  lifecycle (created_ms, last_activity_ms, mapped, started, attached, retired),
  bounded `VecDeque<RingEvent>` (cap 256), `record_ring_event()` method, ring
  summary in `[gpu-audit]` reports (live_rings, mapped_rings,
  started_rings, retired_rings, ring_owners).
- `crates/remu-gpu/src/experimental.rs`: `context_hints: BTreeMap<u32,
  &'static str>` field populated on CTX_CREATE from guest debug name
  (surfaceflinger→compositor, system_server→system, etc.), ring destroy
  events on CTX_DESTROY.
- `crates/remu-gpu/src/experimental/blobs.rs`: ring create/map/unmap/unref/
  start events recorded at each virtio-gpu blob protocol transition.

**Finding**: The additional ASG rings are **expected guest caching**, not a host
lifecycle defect. The Android system_server creates ASG rings (via
`CREATE_BLOB` with blob_id=0) for long-lived graphics contexts and retains them
for the process lifetime. The guest does not send `CTX_DESTROY` or `UNREF`
for these persistent contexts. REMU correctly retires all resources on
`RESET` and `UNREF`; no resources are leaked. Ring counts grow early in the
session (guest initialization) and plateau (system_server added only 1 ring
from cycles 60-80).

**No code fix required** - the behavior is correct guest-side caching. Documented
honestly instead of implementing a dangerous workaround (forced ring eviction,
thread termination, or aperture reduction would violate ownership and safety
constraints).

All gates preserved: fmt pass, clippy 0 warnings, **551 passed, 0 failed,
10 ignored**, release build pass. Default software renderer unchanged.

### Phase 10E.2E.4 - GPU Readback and Presentation Efficiency (26 December 2026, COMPLETE)

Reduced unnecessary GPU-to-CPU framebuffer readbacks and native presentation
overhead while preserving exact rendering correctness. No graphics subsystem
redesign; no speculative DXGI/Vulkan zero-copy interop.

**Two optimizations:**

1. **Skip RESOURCE_FLUSH readback for non-scanout resources**
   (`crates/remu-virtio/src/gpu.rs`): If the flushed resource ID does not
   match the active scanout resource from `HostDisplay::scanout()`, the flush
   returns `OK_NODATA` without readback or presentation.

2. **Eliminate scratch-buffer copy in readback**
   (`crates/remu-gpu/src/experimental.rs`):
   `read_scanout_pixels_profiled()` now reads RGBA bytes directly into the
   output vector's memory and converts to `0xFFRRGGBB` in-place, eliminating
   one full-frame memory copy per flush.

All gates preserved: fmt pass, clippy 0 warnings, **551 passed, 0 failed,
10 ignored**, release build pass. Default software renderer unchanged.

## Historical Phase 10E.2E.2, 25 December 2026

Read GPU_ACCELERATION_HANDOFF.md section 34 first. This checkpoint
supersedes the E.1B owner-count and SUBMIT workaround. The pinned DLL
and guest images are unchanged. Keep software-2d as the default and
run accelerated sessions in fresh processes. The current executable
paths are target/release/remu.exe and target/p10e2e2/final/feature.exe.

- Live CREATE clears the native RGBA8 image before publication.
  Keep the completion checks and quarantine retired ColorBuffer IDs.
  Live DRM context exit detaches the consumer without retiring a GEM
  object still held by the driver. Unmap/unref or reset release it.
- Packed conversion and owned framebuffer exchange retain frame order.
  No scanout caching by resource ID. The six cold boots in section 34.3
  predate the shared interrupt and GEM lifetime corrections.
- GSI 9 is wired OR for touch and audio. With sound enabled the GL
  fixture saw the native tap. Both captures matched all four quadrant
  centers before and after the red/green swap.
- Current evidence is in target/p10e2e2/final/. The parent directory
  contains earlier measurements and the incomplete 764 s stress run.
  Preserve this uncommitted tree. No commit or push.

**Final verification passed.** Both builds passed 542 tests with 0 failed
and 10 ignored, formatting, strict Clippy and locked release builds.
Default 1,621,504 bytes, accelerated 1,917,952. Read verified-*.log
for the final checks. Earlier feature-test.log predates the test lock.
The corrected 905.52 s run completed 41 cycles with stable PIDs,
21 exact probe screenshots, native input, network and synced shutdown.
The subsequent software boot confirmed encrypted persistence and removed
the marker. See section 34.7 for the exact evidence and limitations.

**Next priority** is ASG mapping and native thread retention. Mapped
peak 61,972,480 bytes. Threads rose 70 to 94 and private memory rose
113.15 MiB. Process GPU counters exceeded device-wide use. Resolve
eight startup attachment errors and keep the separate guest Thread
HAL aborts visible. Preserve synchronization and the software fallback.

## Historical handoff - 25 December 2026 (10E.2E.1B COMPLETE — Guest screencap matches native RTX 5070 Ti window!)

- **Root cause**: `[gpu-lab] FROM_HOST uninit id=37 ctx=65566 owners={65540, 65566} len=4608000` — `SurfaceFlinger`'s `RenderEngine` (`65540`) rendered directly via the ASG shared-memory ring without a virtio `SUBMIT_3D` (`0x207`), leaving `t.initialized == false`, so `FROM_HOST` zero-filled the 4.6 MB screenshot.
- **Minimal principled fix** (`crates/remu-gpu/src/experimental.rs`, `blobs.rs`):
  - Single-owner uninitialized live textures still return explicit zeros; isolated lab mode still returns `INVALID`.
  - Live `ColorBuffer`s mark `initialized = true` on GPU `SUBMIT` (`Ping`, `0x9000`, `0xa002`, `0xf002`, `0xa000`) for attached contexts, and `FROM_HOST` may read live `ColorBuffer`s shared across `>= 2` contexts (`RenderEngine` + `screencap/minigbm`).
- **Verified live (`target/p10e2d/e1_verify.py`)**: `BOOT_COMPLETED=1 (24.25s)`, `sf=669`, `ss=832`, **`restarts=0`**, `e1-guest-scrolled.png` (**`129,953 B`, `720x1600`, `1,348` colors**, `10:04`), `e1-guest-end.png` (**`130,214 B`, `720x1600`, `1,370` colors**, `10:05`), matching `e1-host-end.png` (**`1,712` colors**, `10:05`), `shutdown synced (183 ms)`, `HOST_EXIT=0`. (First `GUEST_SETTINGS` right after `am start` was `4,588 B` / `1` color before the second context rendered.)
- **Gates**: `fmt --check` pass; strict `clippy -D warnings` pass (`remu-gpu`, `remu-virtio`); `remu-gpu --features gpu-lab --lib`: **40/40 passed** (2 new tests: `live_from_host_zero_fills_before_submit_then_reads_gpu_pixels`, `live_shared_two_context_from_host_reads_asg_rendered_pixels`).
- **Default release**: `target/release/remu.exe` = **`1,619,968` B**, SHA-256 `3102CF2E92CD05B5ADA9C5FC9ECD3346632CAD1E4E2ABE1662BFD08582AD0BFA`.
- **Gfxstream release**: `target/p10e2d/live.exe` = **`1,914,368` B**, SHA-256 `43E09C70ED0E657132E786EB9F4ACB9EDC588B46C24A469F2B7116512511BD66`.
Do not commit or push.

## Historical 10E.2E.1 checkpoint

**P0 STABILITY RESOLVED**: Fixed the recurring `SurfaceFlinger` `SIGABRT` in accelerated Android 17 mode!
- **Exact root cause**: `tombstone_96` showed `RenderEngine` aborting inside `GaneshBackendTexture::GaneshBackendTexture` (`Failed to create a valid texture. [720,1600] isProtected:0 isWriteable:1 format:1`). Unconditional `CREATE_3D_ERR` logging caught the exact rejected `RESOURCE_CREATE_3D` (`0x204`): `bind=0x5014000a 720x1600x1 fmt=67 -> 0x1205`. `ALLOWED_BIND` in `crates/remu-gpu/src/experimental.rs` was `0x14_000a`, missing the two staging/SW bits `0x1000_0000 | 0x4000_0000` requested by Android minigbm for `screencap`.
- **Minimal fix**: Added `0x1000_0000 | 0x4000_0000` to `ALLOWED_BIND` in `crates/remu-gpu/src/experimental.rs` and updated `live_mode_uses_guest_id_reclaims_memory_and_supports_wc_blobs` to cover `0x5014_000A`. Added unconditional `CREATE_3D_ERR` logging in `crates/remu-virtio/src/gpu.rs`.
- **120s live verification (`target/p10e2d/e1_verify.py`, `e1-stable.log`)**:
  - `BOOT_COMPLETED=1 (24.22s)`, `sf=663` and `ss=823` held **identical PIDs for the entire 120+ seconds (`STABILITY_RESULT restarts=0`)**.
  - Zero `CREATE_3D_ERR`, zero `Service 'surfaceflinger' SIGABRT`, zero `gfxstream error:`.
  - Unlocked Settings stayed visible and scrollable: `target/p10e2d/e1-host-end.png` (`746x1711`, `1,709` colors — `System`, `About phone`, `Security & privacy`, `Location`, `Passwords & passkeys`, `Accounts and backup`, `Safety & emergency`, `Accessibility`, `9:55`).
  - `prof flushes=520 bytes_read=2396160000 readback_ms=769.368 convert_ms=520.904 present_ms=111.939 allocs=1`, `shutdown synced (190 ms)`, `HOST_EXIT=0`.
  - `screencap -p` no longer times out (returns in `0.16s–0.26s`). **Honest remaining detail for next Codex turn**: the returned guest PNG is `4,588` B (`720x1600`, `1` color — blank/transparent), because the guest `SW_READ` mapping on the `0x5014_000A` buffer is not yet populated from the host ColorBuffer.
- **Gates (modified crates)**: `fmt --check` pass; strict `clippy -D warnings` pass (`remu-gpu`, `remu-virtio`, default & `--features gpu-lab`); `remu-gpu --features gpu-lab`: **38/38 passed**; `remu-virtio --features gpu-lab`: **98/98 passed**.
- **Default release**: `target/release/remu.exe` = **`1,619,968` B**, SHA-256 `EF4E099E8B003827FA846A7F6A6FA10D64298A07427126E1F12A3F8BD2F4C358`.
- **Gfxstream release**: `target/p10e2d/live.exe` = **`1,912,320` B**, SHA-256 `E09C95D3FB040340C34341D79AEC6F877F43D2E387F75B89F9068D9C2ACC9CE3`.
- **Next steps**: (1) Populate guest `SW_READ` readback for `0x5014_000A` so `screencap -p` matches host window pixels; (2) complete full 3-run `gfxstream` benchmark & Vulkan/GLES APK pixel proof; (3) optimize `convert_ms` (39.5%) and `readback_ms` (52.4%).
Do not commit or push.

## Historical 10E.2D.5 checkpoint

Continue at **Phase 10E.2E** using `GPU_ACCELERATION_HANDOFF.md` §31.4.
- **Unlocked Android 17 Settings verified live on RTX 5070 Ti**: `target/p10e2d/d5-host-settings.png` (`746x1711`, sharp Material You UI, `9:28`, charging battery). `VKJSON` reports Vulkan 1.4.0 (`apiVersion: 4210688`).
- **Root cause of `screencap -p` timeout & restart identified**: `init: Service 'surfaceflinger' received SIGABRT` repeats every ~25s under accelerated mode, restarting `zygote`/`system_server` and timing out `screencap -p` (`RC=124`). Fixed all `0x207` `0x1205` errors via validated `Backend::submit_raw` (`0x9000`, `0xa002`, `0xf002`, `0xa000`). Rate-limited `live ASG ping:` (shrank boot log `9.99 MB` -> **`740 KB`**, **13.5x**).
- **WHPX `kernel_boot` flake**: `WHPX_TEST_LOCK` is per-binary only; under parallel `cargo test --workspace` load, 8254 PIT-to-IO-APIC calibration can miss its edge. Not treated as solved by retry.
- **Exact profiling (`[gpu-lab] prof`, 392 live 720x1600 frames = 1.806 GB)**: `allocs=1`, `readback_ms=493.258` (`1.258 ms/frame`, **52.4%**), `convert_ms=371.710` (`0.948 ms/frame`, **39.5%**), `present_ms=76.861` (`0.196 ms/frame`, **8.2%**).
- **Matched benchmark (2048 MiB, 720x1600, 24 logical CPUs)**: `gfxstream` (n=1) vs `software-2d` (median, n=3): boot **`24.22s`** vs `24.20s`; idle CPU **`20.42%`** vs `63.33%` of 1 core (**`0.85%`** vs `2.64%` total host — **3.1x lower**); WS **`2,591.8 MiB`** vs `2,069.5 MiB`; flushes **`393`** vs `256` (**+54%**); Settings `TotalTime` **`628 ms`** vs `580 ms`; shutdown **`703 ms`** vs `328 ms`.
- **Gates**: `fmt --check` pass; strict `clippy -D warnings` pass (both builds); **`535 passed, 0 failed, 10 ignored`** (`--features gfxstream`, 2 new regression tests in `crates/remu-gpu/src/experimental.rs`).
- **Default release**: `target/release/remu.exe` = **`1,619,968` B**, SHA-256 `560A6E16CE662C6B35671D28ED856FFC3D67ACA3DBA92E4D96788CF52985A202`.
- **Gfxstream release**: `target/p10e2d/live.exe` = **`1,911,296` B**, SHA-256 `9C3B1B60B8002F6AFB8893B8E34382A0E7B999EDFB82EF7E63433BB173B8875E`.
Do not commit or push.

## Historical 10E.2D.4B checkpoint

**MILESTONE ACHIEVED — PHASE 10E.2D.4B COMPLETE**: Real, live, SELinux-`Enforcing`,
file-encrypted **Android 17 Launcher and Lock Screen** are now rendering directly
on the **physical NVIDIA GeForce RTX 5070 Ti Laptop GPU (`Vulkan 1.4.357`,
`OpenGL ES 3.2`, `ANGLE`, `gfxstream`)** inside REMU's native Rust Win32
`RemuDisplayWindowClass` window!

## Verified live evidence (`target/p10e2d/windowed-gfxstream.log`)
- `BOOT_COMPLETED=1`, `PROPS: [b'1', b'Enforcing', b'encrypted', b'file']`.
- `SurfaceFlinger`: `GLES: Google Inc. (NVIDIA), ANGLE (NVIDIA, Vulkan 1.4.357 (NVIDIA Virtio-GPU GFXStream (NVIDIA GeForce RTX 5070 Ti Laptop GPU) (0x00002F58)), gfxstream (NVIDIA)-26.0.129.35), OpenGL ES 3.2`.
- **`accel-host-launcher.png`**: razor-sharp 720x1600 portrait Android 17 Launcher (`25,006` unique colors, exact colors, no inversion/black bars).
- **`accel-host-settings.png`**: razor-sharp 720x1600 Android 17 Lock Screen (`14,320` unique colors, `09:03`, `85%` battery charging).
- **`gpu panel 720x1600 connected=true scanout=503 rect 720x1600+0+0 enabled=true flushes=1832 pixels=2110464000`**.
- **Zero `gfxstream error:`**, **zero `[gpu-lab] FATAL`**, **zero `0x1201`/`0x1205`/`0x103`/`0x104`/`0x106`/`0x10c`/`0x204`/`0x208` errors**.
- **`shutdown synced (165 ms)`**, **`HOST_EXIT=0`**.

## Key fixes landed in 10E.2D.4B
1. **Live resource reclamation & limits** (`crates/remu-gpu/src/experimental.rs`, `blobs.rs`): raised live mode caps (`LIVE_MAX_BYTES = 256 MiB`, `LIVE_MAX_RESOURCES = 256`, `LIVE_MAX_ENTRIES = 2048`) and decremented `committed` on `UNREF` when `allow_shared_attachments == true` (isolated single-owner lab limits unchanged). Eliminated all `0x1201` OOM and `0x106` errors.
2. **Nonzero `blob_id` host3D blobs** (`crates/remu-gpu/src/experimental.rs`, `blobs.rs`, `crates/remu-gfxstream/src/backend.rs`, `backend/shared.rs`): implemented `Backend::create_blob_host` / `new_host_blob` so Vulkan host-visible blobs (`blob_id != 0`) create and map into WHPX without zero-filling host memory or accepting ASG `SUBMIT`.
3. **Guest `res_id` as ColorBuffer handle** (`crates/remu-gpu/src/experimental.rs`): in live mode, contexts/blobs allocate starting at `0x1_0000` while 3D textures (`0x204`) use guest `res_id` directly (`< 0x1_0000`), fixing `Failed to query if ColorBuffer:11 exported to GL`.
4. **Write-combined `MAP_BLOB` (`map_info = 1..=3`)** (`crates/remu-gfxstream/src/backend/shared.rs`, `backend.rs`, `experimental.rs`, `blobs.rs`): accepted `VIRTIO_GPU_MAP_CACHE_WC` (`3`) and returned the actual renderer `map_info` in `0x1106`.
5. **3D ColorBuffer `SET_SCANOUT` (`0x103`) / `RESOURCE_FLUSH` (`0x104`) presentation** (`crates/remu-gpu/src/protocol.rs`, `experimental.rs`, `crates/remu-virtio/src/gpu.rs`): added `Gpu2d::display_mut()`, `Gpu3d::texture_size()`, `Gpu3d::read_scanout_pixels()`, and routed live 3D scanout/flush commands to `HostDisplay::set_scanout`/`flush` (preserving `flags` and `fence_id`).
6. **Diagnostic hardening** (`crates/remu-virtio/src/gpu.rs`, `gpu/lab.rs`): capped successful `0x207` traces to 5 so errors are never evicted; added explicit `[gpu-lab] FATAL` logging on `session.failure()`.

## Verified build & test checkpoint
- `cargo fmt --all -- --check`: pass.
- `cargo clippy --workspace --all-targets --offline -- -D warnings`: pass (default & `--features gfxstream`).
- Tests: **`533 passed, 0 failed, 10 ignored`** (default & `--features gfxstream`; `android_kernel_receives_bootconfig_trailer` retried once due to transient parallel WHPX IO-APIC timer race and passed in `4.30s`).
- Default release: `target/release/remu.exe` = **`1,619,968` B**, SHA-256 `289EB155EEA4DECABE6839257E2D139C27944BB9239429C6F33EC0454A1B8662`.
- Gfxstream release: `target/p10e2d/live.exe` = **`1,907,200` B**, SHA-256 `F36AD5B58A244841D1C1A8CCA02624163CF0A99AF13AB0603E84CCCCCCE122CC`.
- Default software regression (`target/p10e2d/sw_verify.py`): `USERDATA_OK`, `720x1600`, `763,097` B, **`24,625` colors**, `virgl_advertised=no`, `capsets_advertised=no`, synced shutdown `140 ms`, `EXIT=0`.
- Next phase: **Phase 10E.2E** (optimize presentation path away from CPU readback if needed, add unit tests for live reclamation / nonzero `blob_id` / WC `map_info`, investigate why guest `screencap` timed out while host window updated smoothly at 1,832 frames, and run Vulkan/GLES APK pixel proof).
Do not commit or push.

## Historical 10E.2D.4 windowed RTX 5070 Ti boot checkpoint

Continue at **10E.2D.4B (accelerated frame presentation / `SET_SCANOUT_BLOB`)**
using `GPU_ACCELERATION_HANDOFF.md` section 29.
- **Windowed live gfxstream boot verified**: `target/p10e2d/live.exe start
  --gpu-backend gfxstream --gfxstream-dll <dll>` (no `--headless`) boots
  Android 17 to `BOOT_COMPLETED=1` with `SurfaceFlinger` on **NVIDIA GeForce
  RTX 5070 Ti Laptop GPU (`Vulkan 1.4.357`, `OpenGL ES 3.2`,
  `EGL_ANDROID_native_fence_sync`)**, `Enforcing`, `encrypted`/`file`,
  `ro.adb.secure=1`, **`6,579` live ASG/control requests (`errors=0`,
  `needs_reset=0`, `avail=6579`, `used=6579`)**.
- **New `LiveWhpxAperture` test**: `vm::tests::live_aperture_rejects_invalid_bounds_and_alignment`
  in `crates/remu-whpx/src/vm.rs` (null, zero size, unaligned, out-of-aperture,
  overflow, overlap, exact unmap, double unmap).
- **Honest gap (next step)**: `screencap` returned `0` bytes (`presents=1`
  was only the initial fbdev clear) because `Gpu3d` does not yet handle
  nonzero `blob_id` `CREATE_BLOB` / `GFXSTREAM_RESOURCE_CREATE_3D` (`0xa003`)
  / `SET_SCANOUT_BLOB` (`0x20a`) / presenting the rendered gfxstream color
  buffer onto `FramebufferDisplay`.
- Default release restored: **`1,619,968` B** (`B5E189825D967063230F34519B44DAAFFCA75309BFD71700F9F7F776467DCCFF`).
- Live gfxstream binary saved: `target/p10e2d/live.exe` (**`1,900,032` B**, `6DCF375F...`).
- Both default and `--features gfxstream` gates passed fmt, strict Clippy
  (`-D warnings`), and locked workspace tests (**`533 passed, 0 failed, 10 ignored`**).
- Awake default software regression verified: `USERDATA_OK`, `720x1600`,
  `783,512` B, **`18,000` colors**, `Enforcing`, `encrypted`/`file`,
  `ro.adb.secure=1`, zero 3D capsets, synced shutdown `116 ms`, `EXIT=0`.
Do not commit or push.

## Historical 10E.2D.3 complete checkpoint

**MILESTONE ACHIEVED**: Real, SELinux-`Enforcing`, encrypted Android 17
`SurfaceFlinger` is now **rendering live on the physical NVIDIA GeForce RTX
5070 Ti Laptop GPU (`0x10de:0x2f58`)** through REMU's Rust `VirtioGpu` +
WHPX `LiveWhpxAperture` `[0xD800_0000, 0xDC00_0000)` + pinned
`gfxstream_backend.dll`!

Verified `dumpsys SurfaceFlinger` (`target/p10e2d/live-android-gfxstream.log`):
`GLES: Google Inc. (NVIDIA), ANGLE (NVIDIA, Vulkan 1.4.357 (NVIDIA Virtio-GPU
GFXStream (NVIDIA GeForce RTX 5070 Ti Laptop GPU) (0x00002F58)), gfxstream
(NVIDIA)-26.0.129.35), OpenGL ES 3.2`, `EGL_ANDROID_native_fence_sync`,
`BOOT_COMPLETED=1`, `live MAP_BLOB id=18 gpa=0xd8000000 len=1060864 cache=1`
(`0x1106`), `live ASG create: ring 18 ready`, **`33,061+` bytes consumed**,
`state=Rendering`, `err=0`, synced shutdown `351 ms`, `EXIT=0`.

- Default release restored: **`1,619,968` B** (`26EBDC40C0EEC97E4D94BB68EF5D2A49A11D6C190256E948B82750EF62ABDA8B`).
- Live gfxstream binary saved: `target/p10e2d/live.exe` (**`1,890,304` B**, `DA5A39FB...`).
- Both default and `--features gfxstream` gates passed fmt, strict Clippy
  (`-D warnings`), and locked workspace tests (**`532 passed, 0 failed, 10 ignored`**).
- Awake default software regression verified: `USERDATA_OK`, `720x1600`,
  `761,378` B, **`13,752` colors**, `Enforcing`, `encrypted`/`file`,
  `ro.adb.secure=1`, zero 3D capsets, synced shutdown `116 ms`, `EXIT=0`.
- **Next (10E.2D.4–5)**: native window `SET_SCANOUT_BLOB` presentation +
  Vulkan/GLES test APK pixel proof + balanced 2048 MiB comparison vs
  `software-2d`. See `GPU_ACCELERATION_HANDOFF.md` section 28. Do not commit or push.

## Historical 10E.2D.3 ASG selection checkpoint

Continue at **10E.2D.3 live Android-VM `MAP_BLOB`** using
`GPU_ACCELERATION_HANDOFF.md` section 27.
**Root cause solved**: `HostConnection.cpp:103-114` forces
`HOST_CONNECTION_VIRTIO_GPU_PIPE` when `ro.hardware.egl=emulation`. Keeping
`androidboot.hardware.egl=angle` with `androidboot.hardware.vulkan=ranchu` and
`androidboot.hardware.gltransport=virtio-gpu-asg` selects **pure ASG**
(`HOST_CONNECTION_VIRTIO_GPU_ADDRESS_SPACE`), completely eliminating
`virtio-gpu-pipe`!

**Live Android 17 ASG proof** (`target/p10e2d/live-android-gfxstream.log`):
- `op=0x200 ctx=4 id=14 len=96 -> 0x1100(24)`
- `op=0x10c ctx=4 id=4 mem=2 flags=1 nent=0 blob_id=0 size=1060864 -> 0x1100`
- `op=0x208 ctx=0 id=4 len=40 -> 0x0(0)` (exact remaining task: map gfxstream
  ring pointer directly into the live Android VM via `WHvMapGpaRange` at
  `[0xD800_0000, 0xDC00_0000)` instead of `Native::vm`'s 32 KiB lab probe!)

- Default release restored: **`1,619,968` B** (`B267502F044CA20C46B5F6F4D63030AB7B374AC0B5D76B0E79EED051CD53D4F9`).
- Live gfxstream binary saved: `target/p10e2d/live.exe` (**`1,881,088` B**, `4F55114E...`).
- Both default and `--features gfxstream` gates passed fmt, strict Clippy
  (`-D warnings`), and locked workspace tests (**`532 passed, 0 failed, 10 ignored`**).
- Awake default Android 17 software regression verified (`sw_verify.py`):
  `USERDATA_OK`, `ATTEMPT=1 bytes=751248 size=(720, 1600) colors=12992`,
  `Enforcing`, `encrypted`/`file`, `ro.adb.secure=1`, zero 3D capsets,
  synced shutdown `113 ms`, `EXIT=0`. Do not commit or push.

## Historical 10E.2D.3 multi-ctx / pipe blocker checkpoint

Continue at **10E.2D.3 (`virtio-gpu-pipe` / live `MAP_BLOB`)** using
`GPU_ACCELERATION_HANDOFF.md` section 26.
- **Task 1 (multi-context `0x202`) DONE & VERIFIED LIVE**: `Texture.owners`
  upgraded to `BTreeSet<u32>` (gated by `set_shared_attachments(true)` in
  opt-in live mode). Zero `0x202` errors across all 5 Android contexts
  (`1,2,3,4,5`). Regression test: `multi_context_shared_attachment_and_destroy`.
- **Task 2 (`0x206` readback) DONE & VERIFIED LIVE**: fixed `[gpu-lab]` wire
  decoding (`resource_id` at offset `56`, not `24`). Confirmed valid
  `720x1600@0,0 off=0 lvl=0 stride=0` readback before first upload; added safe
  zero-fill without calling native `transfer_read_iov`. Zero `0x206`/`0x205`
  errors in `[gpu-lab]`.
- **Task 4 (`ranchu`/`emulation` live boot) — EXACT BLOCKER CAPTURED**:
  Reversible bootprops (`androidboot.hardware.egl=emulation`,
  `vulkan=ranchu`, `gltransport=virtio-gpu-asg`, feature-gated) confirmed
  Linux `6.12.123` negotiated **`Host memory window: 0xd8000000 +0x4000000`,
  `+virgl +resource_blob +host_visible +context_init`, `cap sets: 3`**.
  However, the installed `libEGL_emulation.so` / `vulkan.ranchu.so` opened
  the **`virtio-gpu-pipe` transport** instead of ASG:
  `op=0x204 target=0 fmt=64 bind=0x20000 1048576x1x1` + partial 1D `0x205`
  (`14x1@0,0`, `4x1@14,0`, `16x1@18,0`) and `0x206` (`1024x1@0,0`, `4x1@0,0`,
  `8x1@0,0`), causing `EARLY_EXIT=1`.
- Default release restored: **`1,619,968` B** (`DC0717CB50064FAA4676EC678EB3F04751290E894EF3F0B3A30227B4ABE7FB37`).
- Live gfxstream binary saved: `target/p10e2d/live.exe` (**`1,880,576` B**, `D551AC4D...`).
- Both default and `--features gfxstream` gates passed fmt, strict Clippy
  (`-D warnings`), and locked workspace tests (**`532 passed, 0 failed, 10 ignored`**).
- Default Android 17 software regression boot completed (`USERDATA_OK`,
  `Enforcing`, `encrypted`/`file`, `ro.adb.secure=1`, `EXIT=0`); screen
  capture saw `colors=1` (asleep/pre-launcher flake after prior reboot).
Do not commit or push.

## Historical 10E.2D.3 0x204 checkpoint

Continue at **10E.2D.3** using `GPU_ACCELERATION_HANDOFF.md` section 25.
**New milestone**: 5 real Android 17 Cuttlefish `720x1600` RGBA8
`RESOURCE_CREATE_3D` (`0x204`) surfaces (`id=4,5,6,7,8`, `target=2`,
`fmt=67`, `bind=1310730 = 0x14000A`) **succeeded with `0x1100` (`OK_NODATA`)**
directly on the physical **NVIDIA GeForce RTX 5070 Ti Laptop GPU** inside the
live SELinux-`Enforcing` VM (`target/p10e2d/live-android-gfxstream.log`), and
all `ATTACH_BACKING` (`0x106`) requests on those IDs succeeded.

- Default release restored: **`1,619,968` B** (`3AC329E533D7270DB56D155C0092A38B65312061A5F5E7D9EED3AD934BD4A367`).
- Live gfxstream binary saved: `target/p10e2d/live.exe` (**`1,869,312` B**, `72E64CC1...`).
- Both default and `--features gfxstream` gates passed fmt, strict Clippy
  (`-D warnings`), and locked workspace tests (**`531 passed, 0 failed, 10 ignored`**).
- **Exact next live blockers (isolated in `[gpu-lab]` trace)**:
  1. Multi-context shared attachment: `op=0x202 ctx=4 id=6 -> 0x1205` (real
     Android shares color buffers across producer/SurfaceFlinger/HWC/fbdev).
  2. `op=0x206 ctx=5 id=0 len=72 -> 0x1205` (`TRANSFER_FROM_HOST_3D` before
     upload / partial box).
  3. Live Android-VM `WHvMapGpaRange` external mapping for `MAP_BLOB` + boot
     with reversible `ro.boot.hardware.vulkan=ranchu` / `egl=emulation`.
  Android UI is still on ANGLE/SwiftShader until items 1–3 land. Do not commit or push.

## Historical 10E.2D.1–D.2 live Android negotiation checkpoint

Continue at **10E.2D.3** using `GPU_ACCELERATION_HANDOFF.md` section 24.
**Milestone**: a real, SELinux-`Enforcing` Android 17 Cuttlefish VM booted to
`sys.boot_completed=1` (`37.86 s`, synced shutdown `295 ms`, exit `0`) wired
directly to `gfxstream_backend.dll` on the physical **NVIDIA GeForce RTX 5070
Ti Laptop GPU (Vulkan 1.4.357)** via `--gpu-backend gfxstream --gfxstream-dll`.
Real Linux `6.12.123` `virtio_gpu` negotiated:
`+virgl -edid +resource_blob +host_visible`, `number of cap sets: 3`,
`id 3 (120 B)`, `id 8 (16 B)`, `id 9 (16 B)`.

- Default release restored: **`1,619,968` B** (`A84690900B3810AE356BBB34443C9D9CB9F952D9924740784805F5C98234572C`).
- Live gfxstream binary saved: `target/p10e2d/live.exe` (**`1,868,288` B**, `9E5368F2...`).
- Both default and `--features gfxstream` gates passed fmt, strict Clippy
  (`-D warnings`), and locked workspace tests (**`531 passed, 0 failed, 10 ignored`**).
- Default Android 17 software regression boot passed (`720x1600`, `14,262`
  colors, `Enforcing`, `encrypted`/`file`, `ro.adb.secure=1`, zero 3D capsets,
  synced shutdown `85 ms`).
- **Exact next blocker caught live**: once `VIRGL` is negotiated, `minigbm` /
  `drm_hwcomposer` sends `RESOURCE_CREATE_3D` (`0x204`) for display surfaces;
  our strict lab allowlist rejected it with `0x1205` (causing subsequent
  `0x1203` responses). Next concrete actions: log/support minigbm's exact
  `0x204` format/bind/target parameters + print `VirtioGpu::diagnostics()` in
  summary + wire live Android-VM `WHvMapGpaRange` for `MAP_BLOB` + test
  `ro.boot.hardware.vulkan=ranchu` / `egl=emulation`. Do not commit or push.

## Historical 10E.2D.1/2 foundation checkpoint

Continue at **10E.2D live VM subprocess wiring & 10E.2D.3 Android Vulkan
rendering** using `GPU_ACCELERATION_HANDOFF.md` section 23. Default release
is restored at **`1,619,968` B** (`BB4B95F7D44CAB12BE053CD2CCFDC24AB012E8A3E7A6F5597ACB9FED5C33DB1A`).
The feature executable (`1,839,104` B, `FEC3F14E...`) and hardware log are in
`target/p10e2d/`. Both default and `--features gfxstream` gates passed fmt,
strict Clippy (`-D warnings`), and locked workspace tests (**`531 passed,
0 failed, 10 ignored`** — all 529 prior tests preserved plus 2 new tests).
Verified: `GPU_SHM_BASE = 0xD800_0000` / `GPU_SHM_SIZE = 64 MiB` compile-time
isolation in `boot.rs`, `VirtioGpu::poll_lab_deferred()` / `lab_needs_reset()`
/ `lab_pending_fences()`, real `VirtioMmio` SHM region-1 & reset test (default
`software-2d` stays at `SHM_LEN = u64::MAX`, `NUM_CAPSETS = 0`), and
`112`-byte vs `120`-byte Vulkan capset compatibility (`min(user, host)` copy
in Linux `virtgpu_ioctl.c`, tail words 28/29 safely ignored by guest).
Fresh NVIDIA RTX 5070 Ti worker passed (`active ASG` `+2.21 MiB` private /
`+1.47 MiB` WS / `+1` thread). **Honest status**: Android 17 still runs on
`software-2d`; live accelerated VM boot and guest Vulkan/GLES rendering are
the remaining **10E.2D.1–3** work. Do not commit or push.

## Historical 10E.2C.4 checkpoint

Continue at **10E.2D** (opt-in Android hardware trial) using
`GPU_ACCELERATION_HANDOFF.md` section 22. Default release is restored at
**`1,619,968` B** (`0D88310D2F8DDC907823CFB95C4FD4928D2A776F1A8AEE2B30142F1462A9F20B`).
The feature executable (`1,839,104` B, `242B8372...`) and hardware/boot evidence
are in `target/p10e2c4/`. Both default and `--features gfxstream` gates passed
fmt, strict Clippy (`-D warnings`), and locked workspace tests (**`529 passed,
0 failed, 10 ignored`** — all 522 prior tests preserved plus 7 new tests). Two
fresh NVIDIA RTX 5070 Ti Laptop GPU workers verified WHPX blob exchanges,
`RingConfig`/`HostState` snapshots, 2 sequential ASG pings, and **3 concurrent
outstanding fences** (`global`, `ring 0`, `ring 1`) across both clean and live
reset cycles. Default Android 17 software regression boot passed (`720x1600`,
`14,145` colors, `Enforcing`, `encrypted`/`file`, `ro.adb.secure=1`, zero 3D
capsets, synced shutdown `141 ms`). **Honest gap**: real guest-originated
shader/triangle rendering still requires a live guest `vulkan_enc` encoder
stream over ASG (Phase 10E.2D). Preserve `software-2d` and the untracked tree.
Do not commit or push.

## Historical 10E.2C.3 checkpoint

Continue at **10E.2C.4** using GPU_ACCELERATION_HANDOFF.md section 21.
Default release is restored, 1,619,968 bytes. The feature executable
and evidence are in target/p10e2c3/. Both gates retained 509 prior tests
and added 13 passes (522 total, 10 ignored). Two fresh NVIDIA workers
verified a worker-local WHPX producer, four ASG handshakes and both
context rings serially. Reuse the pinned DLL. No same-process restart.
The VK prefix check covers the ASG fields only. No live Android GPU
negotiation, arbitrary guest ring access or accelerated scanout. Preserve
software-2d and the untracked tree. Do not commit or push.

## Historical 10E.2C.1 and C.2 checkpoint

Next is **10E.2C.3**. Read GPU_ACCELERATION_HANDOFF.md section 20.
One pinned DLL and native init per diagnostic worker. Device reset retires
resources, clears negotiation and preserves monotonic host IDs and quotas.
Two RTX 5070 Ti workers each verified three queue epochs, including live reset.
Both builds passed 509 tests, 10 ignored. Logs and feature.exe are under
target/p10e2c/. Default remu.exe remains software-only. The lab is private
to the diagnostic. Do not enable Android acceleration. Ranchu requests
two rings and a 112-byte Vulkan v0 capset while this host provides 120 bytes.
Prove prefix semantics, shared memory, ASG lifetimes and ordered fences next.
No commit or push. Stay in rust-emulator and preserve the untracked tree.

## Historical 10E.2B handoff

Resume at **10E.2C**, following GPU_ACCELERATION_HANDOFF.md section 19.
The optional Windows x64 Rust probe passed two fresh-process NVIDIA runs.
Do not reinitialize in place. Reusing color buffer 2 failed with -22 after
teardown. Prove resource retirement and WHPX mapping ownership first.
Android 17 still runs software-2d. No guest acceleration is enabled.
Both configurations passed 495 tests, 10 ignored. The release binary is
the default build. Feature build and evidence are under target/p10e2b/.
No commit or push. Preserve the untracked tree and stay inside rust-emulator.

## Historical Phase 10D.2 handoff

Self-contained handoff for the next coding agent inside
`D:\codes\rust-studio\rust-emulator`. No commits/pushes were made; never modify
outer Rust Studio files. Phase 10D.2 is complete and verified on the local
Windows 11 x86-64 / WHPX machine. The next work item is **Phase 10E hardware
GPU acceleration** (handoff at the end of this section).

## Final verified state (25 December 2026)

- Tree: no commits yet (`git status` shows the project untracked); nothing was
  committed or pushed.
- `cargo fmt --all -- --check`: pass (exit 0, `target/p10d2/gate-fmt.log`).
- `cargo clippy --workspace --all-targets --offline -- -D warnings`: pass,
  0 warnings (`target/p10d2/gate-clippy.log`).
- `cargo test --locked --offline --workspace`: **480 passed, 0 failed,
  10 ignored** (`target/p10d2/gate-test.log`). Preserves the 462-passed
  baseline; adds 18 passing tests and 1 ignored live host-webcam test
  (`webcam::tests::live_host_webcam_enumeration_and_capture`).
- `cargo build --release --offline`: pass (`target/p10d2/gate-release.log`).
  `target/release/remu.exe` = **1,610,240 B** (`+340,992 B` vs the Phase 10D
  baseline `1,269,248 B`), SHA-256
  `89BB787E05B8865FEAB586209726056EA010DB299BE71C2108102E787A9AC54E`
  (built 2026-12-25 00:27:11; release gate confirmed the artifact up to date).
- Live panel verification `python -u target\p10d2\verify_panel_live.py`:
  **ALL_LIVE_PANEL_CHECKS_PASSED**, **113 `[PASS]` checks, 0 failures**
  (`target/p10d2/verify-panel-live.out`, host log
  `target/p10d2/verify-panel-live.log`).
- 15-minute soak + settled idle benchmark `python -u target\p10d2\soak_15min.py`:
  **PASS** (`target/p10d2/soak-summary.json`, `target/p10d2/soak-samples.csv`,
  `target/p10d2/soak-15min.out`, host log `target/p10d2/soak-15min.log`).
- No new external crates. `DEPENDENCIES.md` records the reused
  `windows = "0.62.2"` features for `remu-control` (Media Foundation/COM),
  `remu-window` and `remu-cli`.

### Live panel verification (`target/p10d2/verify_panel_live.py`)

Windowed release binary `target\release\remu.exe start --timeout 900
--audio-volume 60`; Android 17 Cuttlefish build `17174557`, SELinux `Enforcing`,
authenticated ADB `127.0.0.1:15555`. Booted windowed in 28.84 s.

- Toolbar `Settings` button id `1010`; panel opens `RemuControlPanelClass` at
  `(607, 52, 2273, 1747)` = client `1640x1624` at 192 DPI. Header shows
  `Android 17 (Cuttlefish build 17174557) / 720x1600 @ 320 DPI | RAM 2048 MiB |
  ADB 127.0.0.1:15555`, restart-required notice, VM/ADB status and uptime,
  profile `Balanced (2048 MiB)`, fullscreen control.
- Battery auto-query `85% Charging AC=on USB=on temp=25.0 C`, control seeding,
  periodic refresh preserving an unsaved edit, Apply 42% / Charging / AC on /
  USB off / temp 31.5 C reflected in guest `dumpsys battery`, Refresh, Reset to
  guest defaults.
- GPS Apply reflected in Android mock location `37.421998,-122.084000
  hAcc=3.0 ... mock` plus `SIMULATED` indicator; Clear restores
  `MOCK_LOCATION: default` and removes the mock provider.
- CSV route load (3 waypoints), Start, 3/3 emitted, final
  `37.423000,-122.086000` active in mock provider; Stop/Clear labels.
- Sensor Apply label, orientation `Landscape right (270 deg)` sets Android
  `user_rotation=3` with auto-rotate disabled, Reset restores `user_rotation=0`
  and portrait defaults.
- Audio volume 35 Set, Mute/Unmute, microphone opt-in with permission label,
  microphone disabled again.
- Webcam opt-in off by default, Android blocker text shown, Start refused
  without opt-in, opt-in acknowledged, `ASUS FHD webcam` enumerated, local-only
  preview active (`640x480 @ 15 fps`, frames/drops), Stop releases device and
  returns to synthetic preview, unchecking opt-in releases active capture,
  Start blocked again, Synthetic source switch.
- Explicit component launch `com.android.settings/.Settings` confirmed by guest
  `ResumedActivity`; status `OK: Launched component`.
- APK install via panel (`dev.remu.hwprobe`, `Success`), package list and guest
  `pm list packages -3` confirm, package launch from listbox.
- Live `SensorManager` callbacks from panel state: `SENSOR name=ACCEL ... last=
  1.250,-2.500,9.750` (plus GYRO/MAG, `SENSORS_DONE`); second apply
  `ACC 4.00,5.00,6.00` reaches live `SensorManager` as
  `last=4.000,5.000,6.000` without VM restart; clean unsubscribe.
- `CAMERA` permission denial `CAM_DENIED`; synthetic Camera2 still capture
  camera 0 `CAM_DONE id=0 jpeg_bytes=9252 soi=true nonzero=8431` and camera 1
  `CAM_DONE id=1 jpeg_bytes=8926 soi=true nonzero=8070`; both `CAM_CLOSED`
  confirmed by bounded logcat polling (script no longer uses fixed sleeps).
- Uninstall modal confirmation: No cancels (`Uninstall cancelled`), package
  remains; Yes uninstalls, removed from guest and panel listbox.
- File upload to `/sdcard/Download/panel-upload.txt` (44 B), download matches
  checksum/content; Android screenshot saved (`767,250 B`, copied to
  `target/p10d2/live-android-screenshot.png`).
- Panel resize reflows right column (1624 -> 1841 px), message loop responsive
  during an ADB job (0.0 ms), route injection stops immediately when panel
  closes, panel reopens with a new HWND with route stopped and webcam opt-in
  back to off.
- Main window closes cleanly (`rc=0`), shutdown log has `shutdown    synced`,
  `cleanup     released`, `result      SUCCESS`, panel destroyed with main window.
- Screenshots inspected in `target/p10d2/`: `live-main.png`,
  `live-panel-initial.png`, `live-panel-battery.png`, `live-panel-gps.png`,
  `live-panel-route.png`, `live-panel-sensors.png`, `live-panel-webcam-host.png`
  (real host camera image in local preview), `live-panel-apps.png`,
  `live-panel-files.png`, `live-panel-resized.png`, `live-panel-reopened.png`,
  `live-android-screenshot.png`.

### 15-minute soak + settled idle benchmark (`target/p10d2/soak_15min.py`)

Run: 60 s post-boot settle, 60.06 s idle measurement (10 s sampling, panel
closed), then 900 s mixed-workload soak (actual 901.52 s, 78 resource samples)
on the windowed release binary with the real Android 17 guest. Test APKs
`dev.remu.hwprobe` and `dev.remu.audioprobe` installed via authenticated ADB.

Settled idle resources (60 s after settle, 60.06 s window):

| Metric | Value |
| --- | --- |
| CPU | avg **9.755%** of one core (max 18.72%); **0.406%** of 24-logical-CPU capacity |
| Working set | 2,175,819,776 - 2,176,532,480 B (avg 2,176,221,769 B, ~2.03 GiB); delta +684,032 B (+0.65 MiB) |
| Private commit | max 2,202,267,648 B (avg 2,202,219,666 B); delta -155,648 B (-0.15 MiB) |
| Threads | 6-11 (avg 9.43); delta -5 |
| Logical CPUs | 24 |

Mixed-workload soak (901.52 s, 78 samples):

| Metric | Value |
| --- | --- |
| CPU | avg **20.428%** of one core (max 82.468%); **0.851%** of 24-logical-CPU capacity |
| Working set | 2,177,757,184 - 2,219,257,856 B (avg 2,200,504,162 B); first-to-last **+26,722,304 B (+25.5 MiB)** |
| Private commit | max 2,219,773,952 B (avg 2,205,705,504 B); first-to-last **+2,502,656 B (+2.39 MiB)** |
| Threads | 7-14 (avg 12.14); delta +4 |
| Errors / missing actions | `[]` / `[]` |
| Clean shutdown | `true`, exit code 0, `result: PASS` |

Workload coverage (action counts):

- `graphics_input` x15: guest `input tap`, `KEYCODE_BACK`, `screencap` PNG
  validated > 5 KB.
- `apk_execution` x15: launch `dev.remu.hwprobe` sensors mode, wait for
  `SENSORS_DONE` and live `ACCEL` callback.
- `audio_playback` x15: launch `dev.remu.audioprobe --es mode play`, wait for
  `PLAY_DONE frames=`.
- `network` x15: `dumpsys connectivity` contains `VALIDATED`, guest address
  `10.0.2.15`, gateway `ping -c 1 10.0.2.2` 0% loss.
- `gps_apply` x30 / `gps_clear` x30: each apply checked in `dumpsys location`
  as mock at the applied coordinates; each clear checked that the mock provider
  is gone.
- `sensors` x30, `battery_apply` x20 / `battery_reset` x5, `orientation` x20 /
  `orientation_reset` x6, `audio` x30 (volume/mute/mic), `package_refresh` x30,
  `route_playback` x10, `file_upload` x7, `screenshot` x4, `panel_reopen` x7,
  `webcam_enumerate` x8.
- Encrypted userdata / guest security verified start and end:
  `sys.boot_completed=1`, `ro.adb.secure=1`, `ro.crypto.state=encrypted`,
  `ro.crypto.type=file`, `getenforce=Enforcing`. Marker file
  `/data/local/tmp/remu_soak_marker.txt` (`REMU_SOAK_PERSIST_20261225`)
  persisted through the soak; uploaded `/sdcard/Download/panel-upload.txt`
  persisted with exact content. Guest state restored and test APKs/marker/files
  removed during cleanup.

Note: CPU percentages include real WHPX guest execution of the running Android
17 image; idle was measured after the 60 s post-boot settle so the benchmark
reflects settled steady state, not transient boot work.

## Implemented code (present in the uncommitted workspace)

- **New internal crate `crates/remu-control`** (GUI-independent public API,
  workspace member; depends on `remu-adb`, `remu-machine`, `remu-virtio`, and on
  Windows reuses `windows = "0.62"` features `Win32_Foundation`,
  `Win32_Media_MediaFoundation`, `Win32_System_Com`; no new external crates):
  - `src/lib.rs`: `DeviceControl` (battery, GPS mock set/clear, CSV/GPX
    `RoutePlayback`, live sensor vectors and orientation presets via
    `SensorsHandle`, audio volume/mute/microphone opt-in via `AudioControl`,
    webcam preview selection, APK install/list/launch/uninstall, file push/pull,
    Android screenshot), `DeviceSummary`, `PROFILES`, `OrientationPreset`,
    bounded single-worker `WorkQueue`, `parse_battery_dump`/`format_battery`,
    `simulated_fix`, `webcam_android_blocker()`.
  - `src/webcam.rs`: Windows Media Foundation host camera enumeration
    (`enumerate_webcams()`) and capture (`MediaFoundationWebcam::open()`) with a
    bounded frame ring, `convert_rgb32_to_rgb24`, synthetic frame fallback,
    `WebcamPreview` (`synthetic`/`host`), opt-in only, local preview only.
- **`crates/remu-window/src/panel.rs`**: native Win32 top-level settings panel
  (`RemuControlPanelClass`) owned by the main window and pumped by the existing
  `GetMessageW` loop; one bounded single-flight worker queue; DPI-scaled
  two-column standard-control layout (`GetDpiForWindow`, 820x812 logical client
  centered in the work area); 250 ms timer for live labels/preview/route ticks
  and a 5 s battery refresh; modal `MessageBoxW` uninstall confirmation; clean
  timer stop, route stop, webcam release and worker join on `WM_DESTROY`,
  posting `WM_APP_PANEL_CLOSED`. Controls: device/session header, profile,
  Fullscreen (F11), restart notice, status/uptime; battery level/status/temp/AC/
  USB Apply/Reset/Refresh; GPS lat/lon/accuracy Apply/Clear + `SIMULATED`;
  CSV/GPX route Browse/Load/interval/Start/Stop/Clear; accel/gyro/mag Apply,
  orientation Apply/Reset; audio volume Set/Mute/mic opt-in; webcam opt-in/
  Enumerate/camera/width/height/fps/Start/Stop/Synthetic + local preview +
  Android blocker text; APK path/Browse/Install + package listbox (double-click
  launch) + Refresh/Launch/Uninstall + explicit component launch; file upload/
  download and Android screenshot; Status/Busy labels. Audit fixes:
  `WM_COMMAND` notification decoded from `HIWORD(wParam)`, battery edit
  preservation, pending webcam opt-in recheck, timer-error teardown,
  prior-host-stream release on Start, route stop when ADB is disabled,
  `WM_SIZE` reflow, work-area centering.
- **`crates/remu-window/src/win32.rs` / `src/lib.rs`**: `WindowConfig.
  device_control: Option<Arc<remu_control::DeviceControl>>`; toolbar `Settings`
  (`CMD_SETTINGS = 1010`, only when `device_control` is `Some`);
  `CMD_FULLSCREEN = 1014`; panel handle tracked and destroyed with the main
  window; `WM_APP_PANEL_CLOSED = WM_APP + 4`; `run_with_window` posts
  `WM_APP_SHUTDOWN` then resumes panic if the VM worker panics.
- **`crates/remu-virtio/src/snd.rs`**: shared `AudioControl`,
  `VirtioSound::new_with_control`, `control()`, `sync_control()`,
  `AudioBackend::set_microphone_enabled`, test
  `live_audio_control_updates_volume_mute_and_mic`.
- **`crates/remu-cli/src/audio_win.rs`**: runtime microphone opt-in lifecycle
  (never opens `HWAVEIN` until capture is explicitly enabled; closes/releases
  on disable), test
  `runtime_mic_opt_in_controls_capture_without_opening_until_capture`.
- **`crates/remu-machine/src/machine.rs`**: `BootOptions.sensors` /
  `BootOptions.audio_control`; live `SensorsHandle` with wake/emit hooks.
- **`crates/remu-cli/src/boot.rs`**: windowed `remu start` creates shared
  `AudioControl`, `SensorsHandle` and `DeviceControl` and passes them to both the
  panel/window and `BootOptions`; headless path shares `AudioControl` too.
- **Docs updated**: `AI_HANDOFF.md`, `EMULATOR_PROGRESS.md` section 33e,
  `ROADMAP.md` Phase 10D, `INTEGRATION.md` Phase 10D.2, `DEPENDENCIES.md`,
  `README.md`.

## Webcam blocker (honest limitation)

Host webcam enumeration and local preview work through **Windows Media
Foundation** in `remu-control::webcam` and are verified live, but **live
host-webcam frames inside Android are NOT implemented**. The stock Google
Emulated Camera Provider HAL (`com.google.emulated.camera.provider.hal.apex`,
v4 AIDL, process `android.hardware.camera.provider@2.7-service-google`)
synthesizes frames in-guest from JSON configs (`libgooglecamerahal`); there is no
`/dev/video*` or host-shared camera transport, and the only vsock payload path
carries authenticated ADB. Live host webcam into Android requires a new
virtio-camera/v4l2 guest path or modifying/replacing the protected guest HAL
APEX; no new transport was attempted in Phase 10D.2. The panel shows this
blocker text and labels host preview as local-only. Synthetic guest Camera2
remains the Android camera.

## Other limitations

- Host webcam preview is local-only, opt-in per run, off by default, with no
  recording or transmission; device is released on Stop, opt-in clear, panel
  close and shutdown.
- Profile, resolution/DPI and camera-source changes require a REMU restart; the
  panel displays current configuration and the restart notice.
- Device controls that use ADB require an authenticated ADB endpoint
  (`127.0.0.1:15555`); without ADB the panel degrades gracefully (battery auto
  refresh stops, ADB actions report errors).
- Microphone capture opens only after explicit opt-in and closes on disable.
- No snapshots and no hardware 3D GPU acceleration; real-Gradle/device tests
  stay ignored and workspace gates are offline on this host.

## Phase 10E handoff: hardware GPU acceleration

**Phase 10E.1A (GPU acceleration preparation) is COMPLETE.** See
`GPU_ACCELERATION_HANDOFF.md` for the self-contained Codex handoff: measured
host/guest graphics capabilities, verified backend comparison, baseline, the
minimal infrastructure, the recommended backend (upstream Apache-2.0 gfxstream
built from source — never the Android SDK DLL), exact change surface, protocol
extensions, guest kernel/userspace changes, dependency/licensing, blockers, a
sequential Codex plan, and acceptance criteria proving physical GPU rendering.
The accelerated renderer itself is NOT implemented; the default remains the
verified software 2D backend (`software-2d`), no guest GLES/Vulkan capability is
advertised, and `remu info` reports `guest_gles_accel=no guest_vulkan_accel=no
virgl_advertised=no capsets_advertised=no`.

Current graphics path: virtio-gpu 2D device (`remu-gpu` +
`remu-virtio::gpu`) and Win32 framebuffer window. The Android 17 guest renders
through guest `minigbm` + `ANGLE` + `SwiftShader/Pastel` + `drm_hwcomposer`
(software rendering inside the guest); the host only presents the framebuffer.
There is no host OpenGL/Vulkan/D3D acceleration yet.

Read first before changing anything:

- `GRAPHICS_ARCHITECTURE.md` sections 2-3, 10-12, 13+ (GPU correctness fixes
  and platform proof) plus the appended Phase 10E.1A section.
- `EMULATOR_PROGRESS.md` around lines 842-905 (graphics/GPU assessment and
  blocker table) and the appended Phase 10E.1A section.
- `ROADMAP.md` Phase 4 open GPU items and the appended Phase 10E.1A status.
- `GPU_ACCELERATION_HANDOFF.md` sections 7-13 (recommendation, exact change
  surface, protocol extensions, guest changes, dependencies, blockers, plan,
  acceptance criteria).
- `DEPENDENCIES.md` before adding any crate/download (license policy, pinned
  `windows = "0.62.2"` baseline, no unapproved guest image or APEX changes).

Constraints for the next session:

- Keep the working 2D path, `remu-window` toolbar/Settings panel and public
  `remu-control` API intact; preserve the passing tests and existing live
  scripts under `target/p10d2/` and `target/p10e/`.
- Do not claim GPU acceleration without live Android 17 user-visible evidence;
  record exact host/guest renderer diagnostics and pixel checks.
- Work inside `rust-emulator` only, preserve uncommitted work and guest
  artifacts, do not commit/push unless explicitly asked.

Gate results for Phase 10E.1A (`target/p10e/gate-*.log`): `cargo fmt --all
-- --check` exit 0; `cargo clippy --workspace --all-targets --offline -- -D
warnings` exit 0 with 0 warnings; `cargo test --locked --offline --workspace`
**485 passed, 0 failed, 10 ignored**; `cargo build --release --offline` exit 0;
`target/release/remu.exe` rebuilt (1,618,432 B). `remu info` Graphics section
shows `Selected software-2d`, Host present yes, Virtio-gpu 2D yes, Guest GLES
accel no, Guest Vulkan accel no, VIRGL advert no, Capsets advert no;
`--gpu-backend gfxstream` (and the other unimplemented names) fail explicitly.

### Phase 10E.2A — Windows gfxstream build & validation (25 December 2026, GO)

Build/compat experiment only; no Rust FFI, no virtio-gpu 3D, no guest changes.

- Pinned source: `https://github.com/google/gfxstream` @
  `f2a035a1d2cbc05f77c235b4ea6654f0c2610ae5` (Apache-2.0), shallow clone at
  `target/p10e2/gfxstream`; build script `target/p10e2/build_gfxstream_windows.ps1`.
- ClangCL 19.1.5 (x86_64-pc-windows-msvc) installed at
  `VC\Tools\Llvm\x64\bin\clang-cl.exe` (required by upstream Windows build).
- CMake configure (ClangCL, x64, VS 2022 generator, `-T ClangCL`): SUCCEEDED.
- Build `gfxstream_backend_static` + `gfxstream_backend` (ClangCL): SUCCEEDED
  (warnings only).
- Artifacts: `gfxstream_backend.dll` 7,817,216 B; `gfxstream_backend_static.lib`
  14,196,962 B at `target/p10e2/build_clang/Release/`.
- All `stream_renderer_*` C API exports present (verified via `dumpbin /exports`).
- Runtime validation (LoadLibrary/GetProcAddress + init/teardown smoke test):
  `stream_renderer_init` returned 0; debug log shows
  `Selecting Vulkan device: NVIDIA GeForce RTX 5070 Ti Laptop GPU, Version: 1.4.357`
  via host `vulkan-1.dll`; no SwiftShader/llvmpipe/lavapipe; `stream_renderer_teardown`
  clean; DLL freed.
- Runtime deps: MSVC CRT + `vulkan-1.dll` (system, dynamic). No Android Emulator
  binaries.

Go/No-Go: **GO.** Upstream gfxstream builds and initializes on the physical NVIDIA
GPU with ClangCL (`-A x64 -T ClangCL`). Ready for 10E.2B Rust FFI integration
(feature-gated, off by default, upstream source only — never the Android SDK DLL).

## Useful commands

```powershell
# Build and gates (offline)
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --offline -- -D warnings
cargo test --locked --offline --workspace
cargo build --release --offline

# Windowed Android 17 with toolbar Settings panel
target\release\remu.exe start --timeout 900 --audio-volume 60

# Live panel verification and 15-minute soak (outputs in target\p10d2\)
python -u target\p10d2\verify_panel_live.py
python -u target\p10d2\soak_15min.py
```

---

# Historical handoff — 24 December 2026 (Motion Sensors + Camera2 Verified)

Self-contained handoff for the next coding agent inside
`D:\codes\rust-studio\rust-emulator`. No commits/pushes; never modify outer
Rust Studio files.

**Verified baseline (Windows 11 x86-64 / WHPX, SELinux `Enforcing`):**
- `cargo fmt --all -- --check`: pass
- `cargo clippy --workspace --all-targets --offline -- -D warnings`: pass (0 warnings)
- `cargo test --locked --offline --workspace`: **`462 passed, 0 failed, 9 ignored`**
- `cargo build --release --offline`: pass — `target/release/remu.exe` =
  **`1,269,248` B**, SHA-256
  `C299D6819C7767E2A87100D0AF6ACDF97D7207B8B5F1833310971836D0FE5CD4`
- Android kernel: `guest/android/artifacts/bzImage` = **`15,750,144` B**,
  SHA-256 `7307a78f0726446fd12127968df1a8b5455303cac2b2d1d05902846697344ac0`.

## Latest completed & verified work

- **Motion sensors periodic delivery (`10D.2C`) — VERIFIED LIVE** (`guest/android/hw-test-app`,
  `dev.remu.hwprobe`, `target/p10/verify_sensors_only.py`):
  - Root causes found and fixed in `crates/remu-machine/src/machine.rs`:
    1. Sensor event frames must be sent on `SENSORS_DATA_PORT` (`19`), not
       `SENSORS_CTRL_PORT` (`18`), with `RawMessage` request word 0
       (`SENSORS_CMD_UPDATE_HAL = 2`, without response bit `1 << 31`).
    2. Each line (`acceleration:`, `gyroscope:`, `magnetic:`, `sync:<ts>`) must
       be sent as its own `RawMessage` through a bounded `sensors_data_queue`
       (`MAX_SENSORS_DATA_QUEUE = 16`), using `magnetic:` (matching goldfish
       `multihal_sensors_qemu.cpp`).
    3. `handle_sensors_ctrl()` queues initial events for port `19` instead of
       writing them onto port `18`.
  - Live `SensorManager` callbacks (`BOOTED=True elapsed=33.84s`, SELinux
    `Enforcing`, `sensors_replies=1 sensors_emitted=194`):
    - `ACCEL count=38 dt_ns=2466679000 last=0.000,9.807,0.000` (matches 66.67 ms period)
    - `GYRO count=12 dt_ns=2200000000 last=0.000,0.000,0.000` (matches 200 ms period)
    - `MAG count=12 dt_ns=2200000000 last=0.000,40.000,0.000` (matches 200 ms period)
  - `dumpsys sensorservice` confirms clean subscribe (`+ 0x0/0x1/0x2`) and
    unsubscribe (`- 0x0/0x1/0x2`) for `dev.remu.hwprobe.MainActivity`; unit test
    proves `sensors_handle.next_due().is_none()` when `sensors_active_mask == 0`
    (zero periodic wakeups when unsubscribed).
- **Camera2 synthetic camera (`10D.2D`) — VERIFIED LIVE** (`guest/android/hw-test-app`,
  `dev.remu.hwprobe`, `target/p10/verify_sensors_cam.py`):
  - Permission denied: `REMU_HW : CAM_DENIED`.
  - Back camera (`id=0`, `facing=1`): `CAM_IDS count=3`,
    `CAM_DONE id=0 jpeg_bytes=8985 soi=true nonzero=8057`.
  - Front camera (`id=1`, `facing=0`): `CAM_IDS count=3`,
    `CAM_DONE id=1 jpeg_bytes=8976 soi=true nonzero=8188`.
  - Zero host webcam permissions required; stock
    `com.google.emulated.camera.provider.hal.apex` (`android.hardware.camera.provider@2.7-service-google`).
- **Audio (`10D.1B`), Battery (`10D.2A`), GPS (`10D.2B`)**: all previously verified
  and preserved (`AudioTrack`/`AudioRecord`, `dumpsys battery`, `gps-route` +
  `gps-clear` restoring `MOCK_LOCATION: default`).

## Exact next steps

1. Expose runtime `SensorState` mutation from CLI/GUI if live host-driven
   tilt/shake injection is needed (optional proximity/ambient light sensors).
2. Add optional opt-in Windows webcam input (`10D.2D`, disabled by default).
3. Add compact native Win32 device-settings panel (`10D.2E`) exposing Battery,
   GPS/route, Sensors, Camera/webcam toggle, and Audio volume.
4. Run 60 s settled idle CPU benchmark and 15-minute mixed-workload soak.

## Historical Phase 10D.2 checkpoint (preserved)

Self-contained handoff for OpenCode DeepSeek or another coding agent continuing
REMU inside `D:\codes\rust-studio\rust-emulator`. No commits/pushes; never
modify outer Rust Studio files.

**Verified baseline (Windows 11 x86-64 / WHPX, SELinux `Enforcing`):**
- `cargo fmt --all -- --check`: pass
- `cargo clippy --workspace --all-targets --offline -- -D warnings`: pass (0 warnings)
- `cargo test --locked --offline --workspace`: **`462 passed, 0 failed, 9 ignored`**
- `cargo build --release --offline`: pass — `target/release/remu.exe` =
  **`1,266,176` B**, SHA-256
  `AA8601430FFD27D45BE806C1F59C3637F546816ED3180FBE6784416C2409E104`
- Android kernel: `guest/android/artifacts/bzImage` = **`15,750,144` B**,
  SHA-256 `7307a78f0726446fd12127968df1a8b5455303cac2b2d1d05902846697344ac0`
  (Linux `6.12.123`, `CONFIG_SND_VIRTIO=y`, `POLICYDB_CAP_MEMFD_CLASS=1`).
- Guest image: unmodified signed AOSP Cuttlefish `aosp_cf_x86_64_only_phone-userdebug`
  build `17174557` (`CP4A.261205.010`).

## Completed in Phase 10D.2 (this checkpoint)

- **Battery (`10D.2A`)** — verified live via `dumpsys battery`:
  - `crates/remu-adb/src/lib.rs`: `BatteryState`, `validate()`, `Adb::set_battery()`, `Adb::reset_battery()`.
  - `crates/remu-cli/src/developer.rs`: `remu app battery-set <level> <status> <ac> <usb> <temp>`, `remu app battery-reset`.
- **GPS (`10D.2B`)** — verified live via Android mock-location provider:
  - `crates/remu-adb/src/lib.rs`: `LocationFix`, `parse_route_csv()`, `parse_route_gpx()`, `Adb::set_mock_location()`, `Adb::clear_mock_location()` (restores `com.android.shell` `android:mock_location` AppOp to `default` and removes test provider).
  - `crates/remu-cli/src/developer.rs`: `remu app gps`, `remu app gps-route <csv|gpx>`, `remu app gps-clear`.
  - Live evidence (`target/p10/verify_10d2_final.py`): 3-waypoint CSV replayed to `Location[gps 37.423000,-122.086000 hAcc=5.0 et=+38s711ms mock]`, `gps-clear` printed `APPOPS_AFTER_CLEAR: MOCK_LOCATION: default` and `MOCK_PROVIDER_REMOVED`.
  - **Honest limitation**: Android 17's `cmd location providers set-test-provider-location` shell command only accepts `--location` and `--accuracy`; `altitude_m`, `speed_mps`, and `bearing_deg` are validated locally but not forwarded by the shell command.
- **Motion sensors (`10D.2C`)** — discovery & `RawMessage` framing verified:
  - `crates/remu-machine/src/machine.rs`: public `SensorState` (`accel`, `gyro`, `mag`, `parse_vec3()`), `CuttlefishConsoleBackend` handles `list-sensors` -> `7\n`, `time:<ns>`, `set-delay:<ms>`, `set:acceleration|gyroscope|magnetic-field:0|1`, and emits `kUpdateHal | (1 << 31)` frames (`acceleration:...`, `gyroscope:...`, `magnetic-field:...`, `sync:<monotonic_ts>\n`).
  - Live evidence: `dumpsys sensorservice` exposes 3 h/w sensors + 8 AOSP derived sensors (11 total); `WindowOrientationListener` actively subscribed to `Goldfish 3-axis Accelerometer` (`samplingPeriod=66667us`).
  - Focused unit tests: `sensor_state_parse_vec3_validates_values`, `cuttlefish_console_emits_monotonic_sensor_events_on_enable` (+ existing `cuttlefish_console_*` tests).
  - **Remaining sensor work**: wire periodic emission onto `/dev/hvc19` (or verify whether `sensors_hal_proxy` reads data frames from `hvc18` or `hvc19`) + expose live runtime `SensorState` mutation from CLI/GUI + add `proximity` & `light` + verify changing values inside a disposable `SensorManager` test APK.
- **Audio (`10D.1` + `10D.1B`)** — **already complete & verified app-level**:
  - `AudioTrack` (`PLAY_DONE frames=72000 maxVol=15`, `AudioOut_D` `Total writes: 25`, `Frames written: 102400`, `partial=0 empty=0`), `RECORD_AUDIO` denied (`RECORD_DENIED`), `AudioRecord` granted (`RECORD_DONE frames=49152 nonzero=87387 rms=228.01`), `VirtioSound` `playback_drops=0 errors=0`.

## Remaining work for the next agent (recommended order)

1. **Sensors periodic streaming + `SensorManager` APK test**:
   - Confirm in Android 17 whether `sensors_hal_proxy` reads `acceleration:...` / `sync:...` on `hvc18` or `hvc19`; add periodic host emission paced by `sensors_delay_ms` (reusing `machine.rs`'s existing VM loop) and verify changing values via a disposable `SensorManager` APK.
2. **Camera2 preview/capture verification (`10D.2D`)**:
   - Stock HAL already running: `android.hardware.camera.provider@2.7-service-google` (`com.google.emulated.camera.provider.hal.apex`).
   - Enumerates 3 cameras: `Device 0` (Back, flash, orientation `90`), `Device 1` (Front), `Device 2` (Back). Zero `/dev/video*` nodes required.
   - Build a disposable Camera2 test APK (mirror `guest/android/audio-test-app/`) to verify enumeration, preview frames, still JPEG capture, front/back switching, `CAMERA` permission denial, and clean close/release.
3. **Optional Windows webcam capture (`10D.2D`)**:
   - Keep disabled by default behind explicit user opt-in; respect Windows & Android permissions; release capture handle immediately on camera close.
4. **Compact native Win32 device-settings dialog (`10D.2E`)**:
   - Reuse existing `remu-window` Win32 chrome (no Electron/WebView/heavy GUI crates) to expose Battery, GPS/route, Sensors, Camera/webcam toggle, and Audio volume controls via the existing `remu-adb` / `remu-machine` APIs.
5. **Final benchmarks & soak**:
   - Run a 60 s settled idle CPU benchmark post-`memfd_class` and a continuous 15-minute mixed-workload stability soak.

## Key constraints

- Work strictly inside `D:\codes\rust-studio\rust-emulator`.
- Do not commit/push or modify outer Rust Studio files.
- Preserve SELinux `Enforcing`, `dm-default-key`, `fscrypt`, AVB, and `ro.adb.secure=1`.
- Never fabricate test results or claim `SensorManager` / Camera2 live behavior without running a real Android app.

## Historical Phase 10D.2 initial checkpoint (preserved)

**Verified on Windows 11 x86-64 / WHPX (`460 passed, 0 failed, 9 ignored`,
`target/release/remu.exe` = `1,257,984 B`, SHA-256
`7DFC5EE11952A6E5E23E522C8D6630FDD44F78CEC6576C8CFA533B980C0C6C8B`).**
- **10D.2A Battery (verified via `dumpsys battery`)**: `BatteryState` + validation
  + `Adb::set_battery`/`reset_battery` (`remu app battery-set`, `battery-reset`).
  Verified `42% / status 3 / AC=false / USB=false / temp=315` and clean reset
  to `85% / status 2 / AC=true`.
- **10D.2B GPS (verified via Android mock-location provider)**: `LocationFix` +
  `parse_route_csv`/`parse_route_gpx` + `Adb::set_mock_location`/`clear_mock_location`
  (`remu app gps`, `gps-clear`, `gps-route`). Verified
  `Location[gps 37.421998,-122.084000 hAcc=3.0 mock]` and clean clear.
- **10D.2C Sensors (11 sensors registered via `/dev/hvc18`)**:
  `CuttlefishConsoleBackend` now replies `7\n` (Accelerometer, Gyroscope,
  Magnetic field) and parses `set-delay:<ms>`. `dumpsys sensorservice` exposes
  all 3 h/w sensors + 8 fusion/derived sensors (`Gravity`, `Linear Acceleration`,
  `Rotation Vector`, `Orientation`, etc.).
- **10D.2D Synthetic Camera (stock HAL enumerated)**:
  `com.google.emulated.camera.provider.hal.apex` enumerates 3 cameras
  (`Device 0` Back, `Device 1` Front).
- **Still deferred / honest gaps**: continuous host-driven sensor event injection
  on `/dev/hvc19`, proximity/light sensors, disposable Camera2 preview/capture
  APK test, optional Windows webcam capture, native Win32 device-settings
  dialog, 60 s settled CPU benchmark, and 15-min soak.
Full details in `EMULATOR_PROGRESS.md` section 33.

- Work only in `D:\codes\rust-studio\rust-emulator`; no commits/pushes or
  outer Rust Studio edits.

## Historical Phase 10D.1B Android app audio checkpoint (preserved)

**Verified on Windows 11 x86-64 / WHPX (`458 passed, 0 failed, 9 ignored`,
`target/release/remu.exe` = `1,198,592 B`, SHA-256
`51C9A552B90EF15EB97F6FA10D28216C207C7EC12CDE309AA1FD08E46971DFFB`).**
Ordinary Android application audio playback (`AudioTrack`) and microphone
recording (`AudioRecord`) now run **end-to-end through the unmodified, signed
Android 17 Cuttlefish build `17174557` framework** (`AudioFlinger` →
`android.hardware.audio.service-aidl.example` `StreamPrimary`/`StreamAlsa` →
ALSA `/dev/snd/pcmC0D0p` + `/dev/snd/pcmC0D0c` → `virtio_snd` → REMU Rust
`VirtioSound` → Windows `waveOut`/`waveIn`) under strict **SELinux
`Enforcing`**:
1. Backported `POLICYDB_CAP_MEMFD_CLASS` (`13`) + `SECCLASS_MEMFD_FILE` via
   `guest/android/patches/selinux-memfd-class.pl` in `guest/android/build-kernel.sh`
   (`bzImage` = `15,750,144 B`, SHA-256
   `7307a78f0726446fd12127968df1a8b5455303cac2b2d1d05902846697344ac0`;
   backup `bzImage.pre-memfd` preserved). Eliminated all `unknown policy
   capability` warnings (`memfd_class=1`, `netlink_xperm=1`,
   `functionfs_seclabel=1`) and all `memfd:MessageQueue` denials across
   `hal_audio_default`, `audioserver`, `hal_sensors_default`,
   `hal_power_default`, and `mediaswcodec`.
2. Set `hda_fn_nid = 0` for both playback and capture streams in
   `crates/remu-virtio/src/snd.rs` so Linux exposes a single duplex ALSA PCM
   device (`pcmC0D0p` + `pcmC0D0c`).
3. Live verification via disposable `guest/android/audio-test-app`
   (`dev.remu.audioprobe`):
   - `AudioTrack`: `PLAY_DONE frames=72000 maxVol=15`, `AudioOut_D`
     `Total writes: 25`, `Frames written: 102400`, `partial=0 empty=0`.
   - `RECORD_AUDIO` denied: `RECORD_DENIED`.
   - `AudioRecord` granted (`--microphone`):
     `RECORD_DONE frames=49152 nonzero=87387 min=-1199 max=1234 rms=228.01`.
   - `REMU VirtioSound`:
     `control_reqs=32 playback_bytes=618496 capture_bytes=229376 playback_drops=0 capture_silence_xfers=4 errors=0`.
Full details in `EMULATOR_PROGRESS.md` section 32.

- Work only in `D:\codes\rust-studio\rust-emulator`; no commits/pushes or
  outer Rust Studio edits.

## Historical Phase 10D.1 ALSA-level checkpoint (preserved)

**Verified on Windows 11 x86-64 / WHPX (`458 passed, 0 failed, 9 ignored`,
`target/release/remu.exe` = `1,198,592 B`, SHA-256
`CBF0E8D9FE09D185D9CCBC73994D47B5F539F2D1AA9564557B89017910887F80`).**
Phase 10D.1 rebuilt `guest/android/artifacts/bzImage` (`15,750,144 B`, SHA-256
`081def365c90a0c022f63774da1915b933834547b096b76fe870e580373f2945`) with
`CONFIG_SND_VIRTIO=y` (backup `bzImage.pre-snd` preserved), added real-time
period pacing + lock-free `SoundStatsHandle` telemetry in `remu-virtio::snd` and
`remu-machine`, completed the 4-slot `InSlot` `waveInAddBuffer` capture ring in
`WindowsAudioBackend` (removing duplicate volume scaling), and verified live
Android 17 ALSA playback (`tinyplay` 440 Hz stereo 48 kHz S16_LE,
`playback_drops=0`, `errors=0`), default-disabled silence (`nonzero=0`,
`rms=0.0`), opt-in `--microphone` capture (`90,112` frames, `169,198` non-zero
samples, `min=-1128`, `max=1213`, `rms=262.08`), and shared level-triggered GSI
`9` (`virtio6, virtio12` alongside `virtio11` input). **Remaining guest HAL
gap**: prebuilt Cuttlefish Android 17 build `17174557` ships the AOSP stub AIDL
v4 Audio HAL (`android.hardware.audio.service-aidl.example`,
`ro.hardware.audio.primary=goldfish`) without ALSA wired to `IModule/default`,
so `dumpsys media.audio_flinger` stays empty while direct ALSA
(`/dev/snd/pcmC0D0p`, `/dev/snd/pcmC0D1c`, `tinyplay`, `tinycap`) works
end-to-end. Full details in `EMULATOR_PROGRESS.md` section 31.

- Work only in `D:\codes\rust-studio\rust-emulator`; no commits/pushes or
  outer Rust Studio edits.

## Historical Phase 10D.1 pre-rebuild checkpoint (preserved)

**Verified on Windows 11 x86-64 / WHPX (`455 passed, 0 failed, 9 ignored`,
`target/release/remu.exe` = `1,187,328 B`, SHA-256
`F96E414A0CB8D3752431C6A7204489630665A238CDDB0BEA7C0CDC2F48CFBE51`).**
Implemented `remu-virtio::snd` (Virtio 1.2 device ID 25, 4 queues, S16_LE
44.1/48 kHz mono/stereo, `AudioBackend` trait, 3 unit tests), pure-Rust
`WindowsAudioBackend` (`winmm` `waveOut`/`waveIn` via cached `windows = "0.62"`
`Win32_Media_Audio`, zero new external crates), CLI flags (`--no-audio`,
`--microphone`, `--audio-volume`), and updated `guest/android/build-kernel.sh`
with `-e SND_VIRTIO` (`bzImage.pre-snd` backup saved). **Remaining blocker**:
Docker Desktop daemon is stopped (`docker-desktop` WSL2 state: `Stopped`), so
the `CONFIG_SND_VIRTIO=y` kernel rebuild and live PCM playback/capture test
await Docker Desktop startup; `WindowsAudioBackend::read_capture()` also needs
its `waveInAddBuffer` completion ring wired for live mic input. Full details in
`EMULATOR_PROGRESS.md` section 31.

- Work only in `D:\codes\rust-studio\rust-emulator`; no commits/pushes or
  outer Rust Studio edits.

## Historical Phase 10 extended checkpoint (preserved)

**Verified on Windows 11 x86-64 / WHPX (`452 passed, 0 failed, 9 ignored`,
`target/release/remu.exe` = `1,162,752 B`, SHA-256
`58C5A5796009FCB02F6AE229756CFDA6966FE3BD9A38613EA204F351F814C848`).**
Added native multi-select APK picker (`APK` button / `Ctrl+O`), single-flight
install guard, multi-file drag-and-drop (`.apk` → split/single install; ordinary
files → `/sdcard/Download/`), explicit `Ctrl+Shift+V` clipboard paste,
`remu app pull` / `paste` / `battery`, dual-slot multitouch
(`InputEvent::TouchSlot` with `active_slot` deduplication), and
`Ctrl` + Mouse Wheel two-finger pinch-to-zoom. Live verification
`target/p10/report_ext.json`: **6/6 passed** (`24.77 s` boot, `422 ms` stop,
`synced 214 ms`). Deferred: audio (`CONFIG_SND_VIRTIO` unset), camera/GPS/sensor
simulation, WHPX snapshots/quick boot, and 15-min single-session soak. Full
details in `EMULATOR_PROGRESS.md` section 30.

- Work only in `D:\codes\rust-studio\rust-emulator`; no commits/pushes or
  outer Rust Studio edits.

## Historical Phase 10A–10C checkpoint (preserved)

**Phases 0–9 and Phase 10A–10C are verified on Windows 11 x86-64 / WHPX.**
Latest additions: APK drag-and-drop install (`WM_DROPFILES` + native dialogs),
split APK install (`remu app install-split`), `clear_data` (`remu app clear`),
host-to-guest `push` (`remu app push`), readable `INSTALL_*` error
classification, expanded native toolbar (**Back | Home | Apps | Vol- | Vol+ |
Pwr | Rot | Shot**), `F2`/`F3`/`F4`/`F11` (borderless fullscreen), and live
verification (`target/p10/report.json`: **10/10 passed**). Phase 10B Play
Store compatibility assessed and deferred (zero Play/GMS packages in AOSP
Cuttlefish; proprietary/licensing blockers). Full details in
`EMULATOR_PROGRESS.md` section 29.

- `cargo fmt --all -- --check`: pass.
- `cargo clippy --workspace --all-targets --offline -- -D warnings`: pass (0 warnings).
- `cargo test --locked --offline --workspace`: **451 passed, 0 failed, 9 ignored**.
- `cargo build --release --offline`: pass — `target/release/remu.exe`
  **1,127,424 B**, SHA-256
  `83C838CEEB7DAB4CDD7F63986F162C53A512CA77B9CA57D5A74602B505156787`.
- Next phases not started: 10D (virtual hardware), 10E (multi-vCPU/3D/balloon),
  10F (ARM64 investigation), 10G (snapshots/multi-instance), 10H (15-min soak).
- Work only in `D:\codes\rust-studio\rust-emulator`; no commits/pushes or
  outer Rust Studio edits.

## Historical Phase 9 checkpoint (preserved)

**Phases 0–8E and Phase 9A–9D are verified on Windows 11 x86-64 / WHPX.**
Default Android 17 launch is now a real **720×1600 @ 320 DPI portrait phone**
with zero black margins, DPI-aware Win32 window, slim native toolbar (`Back`,
`Home`, `Power`, `Rotate`, `Shot`), configurable display profiles
(`lightweight` `576×1280@240`, `balanced` `720×1600@320`, `high-res`
`1080×2400@480`, `landscape` `1024×768@160`, custom `--display-size`/`--display-dpi`),
portable path resolution (`REMU_HOME`/`REMU_DATA_DIR`, exe-relative bundle,
workspace fallback), `remu reset-userdata --yes`, `scripts/Start-REMU.bat`,
`scripts/package-release.ps1`, and `RELEASE_NOTES.md`. Full details in
`EMULATOR_PROGRESS.md` sections 27–28.

- `cargo fmt --all -- --check`: pass.
- `cargo clippy --workspace --all-targets --offline -- -D warnings`: pass (0 warnings).
- `cargo test --locked --offline --workspace`: **450 passed, 0 failed, 9 ignored**.
- `cargo build --release --offline`: pass — `target/release/remu.exe`
  **1,080,320 B**, SHA-256
  `C0AC26D747DAE11DA38B3509A8E794F3370D9E27B52A0B99BA8D3736B2FA2351`.
- Phase 9C confirmed zero Play Store / Play Services packages in AOSP
  Cuttlefish; proprietary Google Play images deferred pending licensing.
- Work only in `D:\codes\rust-studio\rust-emulator`; no commits/pushes or
  outer Rust Studio edits.

## Historical Phase 8 verification (preserved)

## Phase 8 final verification (24 December 2026)

- `cargo fmt --all -- --check`: pass (exit 0).
- `cargo clippy --workspace --all-targets --offline -- -D warnings`: pass, 0 warnings.
- `cargo test --locked --offline --workspace`: **447 passed, 0 failed, 9 ignored**
  (+4 new regression tests over 443).
- `cargo build --release --offline`: pass. Final `target/release/remu.exe` is
  **1,038,848 B**, SHA-256
  `E0BB29E1F8ECE94FDB4BCBB1D647A10A3796DE35ADBEA03B9E0D86D24A1F4E13`.
- **Phase 8C durable shutdown live**: repeated `WM_CLOSE` (`synced 136 ms`,
  SHA-256 `5fbcb6a6...` persisted), repeated control-stdin (`synced 221 ms`,
  SHA-256 `f3568943...` persisted), managed `remu-adb` `deploy.exe`
  (`synced 128 ms`), disconnected ADB (`FAILED / FORCED 62 ms`, honest error).
  All exited `0`, `cleanup=released`, exclusive disk reopen OK, zero orphans.
- **Phase 8C settled 60 s balanced idle CPU (`2048 MiB`, 10 s sample)**:
  WS `2,099.65 MiB`, private `2,100.49 MiB`, `6` threads, `136` handles,
  **`14.37%`** of one core (`main`/`remu-vm` `12.81%`, `remu-watchdog` `1.72%`,
  all 4 other threads `0.00%`).
- **Phase 8D live dirty-region rendering**: visually verified crisp Settings,
  pillarbox (`960x600`), letterbox (`720x680`), and minimize/restore captures
  in `target/p8/verify8cd/` (zero corruption/seams). Note: 2 script assertions
  tripped solely due to non-DPI-aware `ImageGrab.grab`.
- **Phase 8E 19-boot reliability matrix (`target/p8/phase8e/matrix_report.json`, zero retries)**:
  `balanced` (`2048 MiB`) **10/10** (median `33.78 s`, stop `0.47 s`),
  `low-memory` (`1536 MiB`) **3/3** (median `30.77 s`, stop `0.34 s`),
  `performance` (`4096 MiB`) **3/3** (median `32.16 s`, stop `0.48 s`),
  `balanced-load` (`2048 MiB`, 2 CPU burners) **3/3** (median `38.77 s`, stop
  `0.50 s`). **0 stall-watch events**, **19/19 `shutdown synced`**.
- **Remaining honest gaps**: the 15-minute single-session mixed-workload
  stability run was not executed separately (19-boot matrix totaled `15 m 5 s`;
  prior Phase 4 single-session run was `320 s`); official emulator benchmark
  was not re-run (Phase 8A reference retained); DPI-aware capture assertion
  and partial-blit byte counters not yet automated.

## Historical Phase 8A–8C notes (preserved)

## Phase 8 what changed

- **Boot payload memory reduction** (justified by the 15.7 MB kernel and
  48.2 MB initrd copies):
  - `BootConfig::encode_initrd_trailer` in
    `crates/remu-boot/src/bootconfig.rs` builds only the trailer and rejects
    an existing trailer; `append_to_initrd` delegates to it.
  - `load_guest_with_trailer` in `crates/remu-machine/src/boot.rs` writes
    initrd bytes + trailer as two adjacent guest writes (no combined clone);
    `load_guest` delegates with an empty trailer.
  - `BootConfig::release_payload_buffers` and
    `boot_owned_with_options` in `crates/remu-machine/src/machine.rs` drop
    kernel/initrd/bootconfig after the guest copy; windowed and headless
    `remu boot`/`remu start` paths in `crates/remu-cli/src/boot.rs` use the
    owned path. `boot_with_options(&BootConfig)` remains for API
    compatibility.
- **RAM profiles** in `crates/remu-cli/src/developer.rs` and help in
  `crates/remu-cli/src/main.rs`: `remu start --profile
  low-memory|balanced|performance` maps to **1536 / 2048 (default) / 4096
  MiB**; `--ram-mib N` (32..=65536) overrides the profile.
- Four regression tests added:
  `encoded_trailer_equals_appended_suffix` (`remu-boot`),
  `load_guest_with_trailer_writes_adjacent_initrd_regions` and
  `releasing_boot_payloads_keeps_machine_configuration` (`remu-machine`),
  `start_profiles_select_ram_and_ram_override_wins` (`remu-cli`).

## Phase 8C what changed

- **Durable shutdown** (`crates/remu-machine/src/machine.rs`,
  `crates/remu-cli/src/boot.rs`):
  - `BootOptions` gained `shutdown` (`Option<Arc<dyn Fn() + Send + Sync>>`)
    and `shutdown_deadline` (`Duration`, default 10 s) fields.
  - `run_boot` enters a bounded drain when host-initiated stop is detected:
    runs the shutdown hook on a separate thread, keeps the VM running so guest
    `sync`/flush reaches virtio-blk and the host filesystem, then forces stop
    after the deadline.
  - `remu start`/`remu boot --control-stdin` and the window close path provide
    a shutdown hook that runs `adb shell sync` when `--adb-port` is configured.
- Two new tests: `boot_options_defaults_include_shutdown_settings` and
  `boot_options_shutdown_hook_is_send_and_sync` (`remu-machine`).
- **Graphics dirty-region tracking / partial blitting** (`crates/remu-gpu/
  src/backend.rs`, `crates/remu-window/src/win32.rs`):
  - `Rect::union()` computes the smallest rectangle covering two rects.
  - `FramebufferState` tracks `dirty_rect`; `FramebufferDisplay::flush()`
    accumulates dirty rects and passes the union to the `on_flush` notifier
    (`Arc<dyn Fn(Rect) + Send + Sync>`).
  - `FramebufferHandle::dirty_rect()` exposes the accumulated dirty region.
  - Native Win32 window invalidates only the dirty rect (mapped through
    `aspect_fit_rect`) instead of the full client area on every frame.
  - `WM_PAINT` uses `ps.rcPaint` to blit only the changed panel region via
    `StretchDIBits` with source sub-rectangle, instead of copying the full
    3 MiB framebuffer on every repaint.
- Graphics test updated: `notifier_fires_outside_lock_and_with_pixels_reads_in_place`
  verifies the dirty rect is passed to the notifier.
- **Boot reliability diagnostics** (`crates/remu-machine/src/machine.rs`):
  - Stall watch: every 1000 iterations, if no serial output/interrupt/MMIO
    for 1000+ iterations, emits a diagnostic event with silence counts.
  - Timeout diagnostics include stall watch silence counts.
  - `BoundedBytes::len()` added.

### Memory before/after (4096 MiB guest)

- Pre-optimization baseline, 3 runs, 20 s settle: idle WS 2380.64 MiB,
  private 4257.54 MiB; boot peak WS/private 1935.69/4247.07 MiB.
- Final optimized, 3 runs, 60 s settle, performance profile: idle WS
  2269.50 MiB, private 4150.31 MiB; boot peak WS/private 1815.24/4138.84 MiB.
- Same-settle 20 s single post-change run: idle WS 2241.67 MiB, private
  4150.24 MiB. Net saving ~107 MiB private commit and ~111-139 MiB idle WS.
- Host private commit is now guest RAM + ~50 MiB overhead (1536 -> 1585.41,
  2048 -> 2098.30, 3072 -> 3124.34, 4096 -> 4150.31 MiB). Host WS tracks
  touched guest page cache (idle median 1.59 GiB at 1536, 2.08 GiB at 2048,
  2.19 GiB at 3072, 2.27 GiB at 4096).
- Audit: WHPX guest RAM is a single `VirtualAlloc(MEM_COMMIT|MEM_RESERVE)` +
  `WHvMapGpaRange`; GPU limits are bounded (64 resources / 64 MiB each /
  256 MiB total; 3 MiB panel framebuffer; ~7.9 MiB flush scratch; 64 KiB
  transfer scratch); virtio-gpu 64 descriptors/256 KiB request; block queue
  256 descriptors + reusable 64 KiB buffer; net 256 descriptors, bounded
  frames/queues, 32 TCP/32 UDP defaults. Guest background services are
  image workload, not host duplication.
- Rejected with evidence: lazy/partial WHPX decommit (unsafe/speculative);
  virtio-balloon and zram/zsmalloc (`CONFIG_*` kernel options exist, but
  modules are absent from the guest images, `/sys/module` has no balloon and
  `/sys/block` no zram, `modprobe_zram` exits 1, `swapon_all` fails,
  `/proc/swaps` SELinux-denied, no `CONFIG_ZSWAP`/`VIRTIO_MEM`); Android
  `ro.config.low_ram`/`ro.lowram_device`/`ro.boot.lowram` are empty;
  aggressive GPU trimming (small bounded overhead, correctness risk).

## Phase 8 benchmark summary

Harness: `scripts/phase8_bench.py`; raw evidence `target/p8/`. Both emulators
used 1 vCPU, 1024x768/160 dpi, Android 17/sdk 37, encrypted file `/data`,
SELinux Enforcing, `ro.adb.secure=1`. The comparison is **unequal** and not a
normalized ranking: REMU ran AOSP Cuttlefish
`aosp_cf_x86_64_only_phone-userdebug` build `17174557` (security patch
2026-12-05, native 2D virtio-gpu, no swap, headless); official ran
`emulator.exe` 37.2.13.0 with SDK `android-37.0/google_apis_playstore/x86_64`
rev 7 (security patch 2026-08-05, user release keys, Play/Google services,
2935.2 MiB guest swap, `-gpu swiftshader_indirect -no-window -no-snapshot
-no-snapshot-save -cores 1 -memory 4096`). Formal 4096 runs used 60 s settle;
1536/2048/3072/1024 and baseline/post 4096 used 20 s.

4096 MiB formal 3-run medians (min-max in progress doc):

| Metric | REMU (3/3) | Official Android 17 (3/3) |
| --- | --- | --- |
| Boot to ADB / boot_completed / responsive (s) | 15.44 / 35.77 / 40.73 | 17.03 / 51.25 / 54.50 |
| Boot peak WS / private (MiB) | 1815.24 / 4138.84 | 2940.41 / 5456.17 |
| Idle WS / private (MiB) | 2269.50 / 4150.31 | 4489.42 / 5571.82 |
| Idle CPU / threads / handles | 12.87% of core / 6 / 126 | 206.10% / 286 / 1887 |
| Active peak WS / private (MiB) | 2310.90 / 4174.59 | 5369.95 / 5947.54 |
| Internet peak WS / private (MiB) | 2431.29 / 4172.45 | 5473.84 / 6081.00 |
| Probe install / launch / Settings launch | 0.30 s / 1000 ms / 908 ms | 2.89 s / 4236 ms / 5720 ms |
| UI fps / jank / p95 | 15.35 / 10.64% / 53 ms (run 1 outlier 89.39% jank) | 3.47 / 11.76% / 4950 ms (only 1/3 runs had frames) |
| Internet probe / HTTPS / throughput | 8.27 s / 188 ms / 53,773 kbps | 10.25 s / 411 ms / 24,528 kbps |
| Runtime disk delta | 0.0 MiB | 56.5 MiB |

Official background load was much higher (guest loadavg ~30-48, idle CPU
139-209%, 266-286 threads, 5.53-5.59 GiB private). Official `gfxinfo` was
empty in 2/3 runs, so its UI fps/jank is low-confidence. REMU tracked runtime
images total 10,660.75 MiB (+61.03 MiB base inputs); `work/` is 19,118.38 MiB
including a duplicate `super.raw`. Official AVD allocated 5534.24 MiB after
run 3 (including a fully allocated 4096.06 MiB `snapshots/default_boot/ram.img`
created/retained despite no-snapshot flags) + 2710.31 MiB SDK `sysdir` +
22.4 MiB base inputs = 8266.95 MiB. Disk variants are not normalized.

## RAM profile results and recommendation

All successful configs booted real Android 17, reached a responsive launcher,
installed/launched the probe, launched Settings, completed the internet/WebView
workload (8/8 concurrency, `WEBVIEW_DONE title_received=1`) and stopped cleanly
(0.0 MiB runtime disk delta).

| Guest RAM | Outcome | Idle WS / private (MiB) | Guest available (MiB) | Notes |
| --- | --- | --- | --- | --- |
| 1024 | **0/3 usable** | ~1097.5 / ~1093.8 | ~92.5 | Boots `boot_completed=1` but Settings launch times out, no UI frames, nettest fails (0 HTTP requests), install/launch 19.3 s/9.5 s, CPU thrash ~109%. Not a profile. |
| 1536 (low-memory) | 3/3 usable | 1588.14 / 1585.41 | ~430.2 | Lowest fully usable; slower launches (probe 2048 ms, Settings 1528 ms); UI fps 16.49, jank 16.31%. |
| 2048 (balanced, default) | 3/3 usable | 2080.75 / 2098.30 | ~956.0 | **Recommended default**; probe 996 ms, Settings 1028 ms, fps 15.28, jank 13.77%. |
| 3072 | 3/3 usable | 2194.02 / 3124.34 | ~1893.8 | `--ram-mib 3072`; fps 16.00, jank 10.76%. |
| 4096 (performance, 60 s) | 3/3 usable | 2269.50 / 4150.31 | ~2848.3 | fps 15.35, jank 10.64% (one outlier). |

The 2 GiB guest / ~1-1.5 GiB host WS engineering target is **not met** by the
current architecture (2048 -> ~2.08 GiB idle WS); 1536 is the lowest usable
profile at ~1.59 GiB WS. Evidence: `target/p8/remu-baseline-4096.json`,
`remu-post-4096.json`, `remu-final-4096-60s.json`, `official-android17-4096.json`,
`remu-1536-3run.json`, `remu-2048-3run.json`, `remu-3072-3run.json`,
`remu-1024-confirm.json`, `remu-ram1024.json` (and per-run json/log/netlog
files).

## Regression and cleanup

`target/p8/final_regression.py` -> `target/p8/final-regression.json`: 44
records (41 assertions + 3 informational values), `overall.failed_checks: []`.
- Windowed default/balanced 2048 MiB: boot 32.88 s; native HWND
  1024x768 (`RemuDisplayWindowClass`); `remu-touch` and `remu-keyboard`;
  Settings search opened by native Win32 tap and native keyboard typed `net`
  verified in `uiautomator dump` (`reg-ui.xml`); before/after PNG screenshots
  differ; SELinux Enforcing, encrypted file `/data`, `ro.adb.secure=1`,
  Android 17/sdk 37; `remu app ready/connect/deploy/logs/list/screenshot`;
  nettest DNS/HTTP/HTTPS/WebView passed; probe APK logged
  `RemuProbe: Opened, saved=false`; clean exit 0 (`cleanup released`, post
  code `0x00`), no process/port.
- Managed `remu-adb` Session API: compiled `deploy` example windowed REMU,
  detected prompt, deployed/ran probe, logged `RemuProbe: Opened, saved=false`,
  stopped on newline, exit 0, summary `SUCCESS - guest reported a clean exit`.
  `target/managed-boot.log` preserved (470,639 B); log in
  `target/p8/reg-managed-boot.log`.
- Persistence across reboot: after guest `sync` before cooperative stop,
  marker `REMU_P8_PERSIST_20261224` and both disposable APK paths survived
  reboot; network validated; 48 guest encryption-policy lines; disposable
  APKs/markers uninstalled/removed afterwards, existing
  `/data/local/tmp/remu_persist.txt` and `sc.png` preserved.
- **Cooperative stop caveat**: host stdin byte/EOF or `WM_CLOSE` exits
  immediately and releases resources (`SUCCESS - guest reported a clean exit`)
  but does not perform an ACPI poweroff/unmount and does not flush guest
  filesystem page cache. The earlier failed persistence check was caused by
  stopping immediately after writes with no guest `sync`; guest `sync` before
  stop makes persistence deterministic (`target/p8/persist-probe.json`). This
  is a shutdown-durability limitation for Phase 8C, not an encryption/SELinux
  regression.
- Initial failed regression draft archived in `target/p8/attempt1/`; do not
  delete evidence. `target/p8/persist-probe*`, `window-input-probe*`,
  `probe-input-*.png/.xml`, `reg-*`, `final-checks.txt` preserved.
- Official disposable AVD remains at
  `C:\Users\devha\AppData\Local\Temp\remu-tools\avd-home\remu-android17.avd`
  (with retained `snapshots/default_boot/ram.img`); do not delete unless asked.

## Phase 8 limitations and proposed Phase 8C (not started)

Unequal official config (Play Store/Google services/swap/SwiftShader vs AOSP
userdebug/no swap/native GPU), official UI stats only 1/3 runs, host noise/UI
outliers, 20 s vs 60 s settle across configs, harness `am start -W` sometimes
reports `LaunchState: UNKNOWN (0)` (fields/logs must be inspected, not only
`success`), 1024 unusable, host WS target unmet, disk footprint not normalized,
cooperative stop lacks guest sync/quiesce. Real Gradle/SDK/device opt-in tests
remain `#[ignore]`d; no 3D/GPU acceleration or multi-vCPU added.

Proposed Phase 8C: (1) durable host-initiated shutdown (request/await guest
sync or graceful Android quiesce, regression for writes/installs immediately
before close/stop); (2) evaluate a real guest-cooperation memory path
(verified balloon/virtio-mem module + safe WHPX decommit, only then revisit
1-1.5 GiB WS target); (3) validated zram/swap or low-RAM integration if
pursued (not property toggles); (4) performance headroom (multi-vCPU / host
GPU acceleration) with fair matched comparisons; (5) benchmark automation and
regression thresholds preserving all security properties.

## Historical Phase 7 handoff

### Phase 7 final verification (24 December 2026)

- `cargo fmt --all` and `cargo fmt --all -- --check`: pass.
- `cargo clippy --workspace --all-targets -- -D warnings`: pass
  (`target/p7-final-clippy.log`).
- `cargo test --locked --workspace`: **437 passed, 0 failed, 9 ignored**
  (`target/p7-final-tests.log`), including the `remu-machine` windowed GSI test
  `virtio_mmio_gsi_uses_twelve_unique_legacy_irqs`.
- `cargo build --release`: pass. Final `target/release/remu.exe` is 980,992 B,
  SHA-256 `7c8374364eb7f7135258805499130a9d8da2c32c96b0764c78d2b73761397c05`
  (rebuilt after formatting; the Android verification runs used the same-size
  pre-format binary `deefa8c6fd8b227a811f84f0dbbf0a3c2f70db0275d215430659b74dcb86faa0`).
- Temporary HTTP test server on `127.0.0.1:18080`: not listening; no Python
  process remains. No `remu.exe` process remains and port 15555 is not listening.

Do not re-run the Android tests unless a later change touches the guest or
network code. Phase 8 has not been started.

### Phase 7 what works

- `crates/remu-net`: single event-driven `remu-net` worker using `smoltcp` 0.14.0
  (0BSD) and `mio` 1.2.4 (MIT). Handles DHCP, gateway ICMP echo, UDP NAT, DNS
  forwarding, ARP, and guest TCP terminated by smoltcp and bridged to
  non-blocking host sockets.
- `crates/remu-virtio/src/net.rs`: modern virtio-net over virtio-mmio with MAC,
  status, RX/TX queues, bounded queues, validation, reset/shutdown and detached
  link-down mode.
- Cuttlefish needs three NICs: two detached NICs appear as `eth0`/`eth1` (the
  guest renames `eth0` to `buried_eth0` and restricts `eth1`), and the active NIC
  appears as unrestricted `eth2`, which DHCP configures and Android validates.
  This needs no Android image, vbmeta or SELinux changes.
- Device slots: headless 0..9, windowed 0..11. Slots 0..9 use GSIs
  11,12,13,14,15,10,9,7,6,5. Slots 10/11 use legacy IRQs 1/3 because the guest
  kernel only exposes IRQ descriptors 0..15. This fixed windowed virtio-net
  probe error -22.
- Kernel rebuilt with `CONFIG_VIRTIO_NET=y`: `bzImage` 15,733,760 B, SHA-256
  `33791e9839582dfceb10a7e4fe14c940ec299d69ef3c30d611aa6994345e5f5a`; backup
  `bzImage.pre-net` preserved.
- CLI: `remu start` enables networking by default. `--no-net` disables it;
  `--net-host-loopback` explicitly maps gateway `10.0.2.2:port` to host
  `127.0.0.1:port`; `--net-dns LIST` sets upstream DNS. Generic `remu boot`
  requires `--net` to enable networking. ADB remains on its independent vsock.
- Rust API: `NetworkConfig`, `NetworkBackend`, `NetworkHandle`, `NetworkPort`,
  `NetworkStatus`. Default limits: 32 TCP connections and 32 UDP flows. Default
  policy blocks loopback/private/link-local/multicast/broadcast; inbound guest
  exposure is off. Port forwarding is deferred.
- Final Android evidence (final release binary, 980,992 B):
  - Default headless: `eth2` `10.0.2.15/24`, route via `10.0.2.2`, active
    default network 100, `VALIDATED`, DNS `example.com` resolved to
    `172.66.147.243`; `nc 10.0.2.2 18080` refused and controlled server log
    unchanged; shutdown `running=false tcp=0 udp=0`.
  - Host-loopback headless probe: `HTTP_SMALL 200 REMU_P7_OK`;
    `HTTPS_EXAMPLE 200` with TLS_AES_128_GCM_SHA256; `CONCURRENT 8/8`;
    reconnect failure and recovery passed; three 1 MiB throughput rounds
    104,857/123,361/95,325 kbps with SHA-256 OK; latency 16,001/0/8,000 us;
    WebView loaded `https://example.com/` with title `Example Domain`; `DONE`.
    SELinux `Enforcing`, `ro.crypto.state=encrypted` (`file`), `ro.adb.secure=1`,
    marker `REMU_PERSIST_20261224_BOOT29` persisted.
  - Windowed: default network 100 `VALIDATED`; active `virtio11` on IRQ 3;
    native Win32 touch and keyboard typed `net` in Settings search; screenshots
    `target/p7-window-before-input.png` and
    `target/p7-window-input-final.png`; `WM_CLOSE` clean exit and network
    `running=false`.
  - No-network: boot succeeds, no default network, clean exit.
- Evidence: `target/p7-evidence-default.log`, `target/p7-evidence-nettest.log`,
  `target/p7-evidence-window.log`, `target/p7-evidence-cleanup.log`,
  `target/p7-evidence-idle.log`, `target/p7-measure-nonet.json`,
  `target/p7-measure-net.json`, `target/p7-measure-window.json`,
  `target/p7-threads-net.json`, `target/p7-threads-window.json`,
  `target/p7-tests-final.log`, `target/p7-boot.log`, `target/p7-window.log`.
- Resource summary: release 980,992 B (Phase 6: 826,880 B, +154,112 B).
  Headless `--no-net`: 2332.30 MiB WS, 4257.25 MiB private, 4 threads, 12.16%
  CPU (one 10 s sample). Headless default net: 2346.11-2346.17 MiB WS,
  4257.88 MiB private, 6 threads, 16.67-16.82% CPU in the final two 10 s samples
  (an earlier boot sample measured 3.27%; guest background services vary).
  Windowed with Settings search open: 2468.02 MiB WS, 4269.70 MiB private,
  9 threads, 14.19% CPU. Idle `remu-net`: 0.00-0.39% CPU. Guest throughput and
  latency above are from the controlled host-loopback endpoint, not synthetic
  tests.
- Limitations: no IPv6 service (only kernel link-local addresses), no external
  ICMP echo forwarding (gateway echo only), no inbound guest exposure or
  host-to-guest port forwarding, host loopback requires the explicit flag.
- Modified/added source: `Cargo.toml`, `Cargo.lock`, new crate
  `crates/remu-net/{Cargo.toml,src/lib.rs,src/backend.rs,src/packet.rs,src/dhcp.rs,src/tests.rs}`,
  `crates/remu-virtio/src/{net.rs,lib.rs}`, `crates/remu-machine/src/machine.rs`,
  `crates/remu-cli/src/{main.rs,boot.rs,developer.rs}`,
  `guest/android/{build-kernel.sh,kernel.config,artifacts/bzImage,artifacts/bzImage.pre-net}`.
  Dependencies added: `smoltcp` 0.14.0 (0BSD), plus its locked dependencies
  `bitflags` 1.3.2, `byteorder` 1.5.1, `cfg-if` 1.0.5, `heapless` 0.9.4 and
  `managed` 0.8.0; `mio` 1.2.4 remains shared with ADB.

## Historical Phase 6 handoff

**Phase 6 is complete.** Phase 5C is complete. Final verification is recorded
in `EMULATOR_PROGRESS.md` section 23. Read `EMULATOR_PROGRESS.md` sections 22–24
and `INTEGRATION.md` sections 9–9A for current details.

## What works

- **6A** Official standalone platform-tools 37.0.0 on PATH. Real authenticated
  ADB reached Android 17 over Rust loopback TCP to virtio-vsock, with shell,
  devices, logcat, push, pull, install, uninstall and independent reconnect.
  The user explicitly authorized remembering this PC in this guest. The
  fingerprint was checked and the Android prompt accepted. Keep the same
  Windows account and platform-tools keys. Another physical device was listed.
  Always target `adb -s 127.0.0.1:15555`. Never kill the shared ADB server.
- **6B** Disposable `dev.remu.probe/.MainActivity` verified. Typed and saved
  `remusix` with Win32 messages, relaunched after VM restart and recovered the
  value. Verified update, screenshot, logs, stop, ABI errors and uninstall.
  The fixture is currently uninstalled. x86_64 native loaded. Android advertises
  ARM64 but dlopen failed. Do not infer compatibility from install success.
- **6C** `remu-adb` library, `remu start`, `remu app` and a compiled example
  exist. CLI and the managed `Session::start` / `wait_ready` / `shutdown`
  headless example were verified end to end. The optional supervisor pipe
  stops on EOF or one byte.
- Latest checks passed fmt, strict Clippy, offline build and **416 passed,
  0 failed, 9 ignored**. Release `target/release/remu.exe` is 826,880 B.

## Final verification results (24 December 2026)

All Phase 6 acceptance criteria passed on the 826,880 B release executable with
no code changes after the mio fix. `cargo fmt --all -- --check`, strict
Clippy, `cargo test --locked --offline --workspace` (416 passed, 0 failed,
9 ignored examples) and `cargo build --release --offline` passed.

- **CPU fix verified.** Connected idle `remu-adb` worker: 0.0000 CPU seconds in
  both 5 s windowed and managed headless samples. Windowed connected idle:
  2395.69 MiB working set, 4264.34 MiB private committed, 4 threads, 193
  handles, 4.66% of one core (remu-vm 2.80%, remu-watchdog 1.87%, remu-adb
  0.00%). Managed headless: 2419.27 MiB working set, 4259.47 MiB private
  committed, 4 threads, 134 handles, 5.6% of one core (remaining worker 0.00%).
- **ADB and transfer.** First connect 223.98 ms; reconnect 139.52 ms. A
  697,856 B push/pull matched SHA-256
  `e63f3f7124f94e0e113bab292996b99addb56873b2e9f428978dc52256ebcde6`. New
  screenshot `target/p6-recheck-screen.png` (812,292 B valid PNG).
- **Guest and APK.** `ro.adb.secure=1`, SELinux Enforcing, boot completed 1,
  encrypted file-based `/data`, marker `REMU_PERSIST_20261224_BOOT29`.
  `v1.apk` (12,685 B) installed Success, `am start -W` Status ok for
  `dev.remu.probe/.MainActivity`, logcat `Opened, saved=false`, then uninstall
  Success and empty third-party list.
- **Managed API and cleanup.** Windowed `WM_CLOSE` at 273.14 s and managed
  headless example shutdown at 191.39 s both returned exit 0, SUCCESS,
  cleanup released, no loopback ADB entry, and unlocked metadata/aux/userdata
  images.

Evidence: `target/p6-recheck.log`, `target/managed-boot.log`,
`target/p6-final-tests.log`, `target/p6-pulled-recheck.bin`,
`target/p6-recheck-screen.png`. Do not clean target while evidence or the
disposable signing key `target/remu-probe/fixture.jks` is needed. The guest
uses `ramdisk-adb.cpio` created from `ramdisk-cutf.cpio` with
`python guest/android/tools/secure_adb.py`; keep `ro.adb.secure=1` and SELinux
Enforcing. The kernel backup is `guest/android/artifacts/bzImage.pre-vsock`.
The old `boot-cutf.ps1` remains the non-ADB launcher. If local fixtures are
absent, run `python guest/android/test-app/build.py`.

## Verification commands

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --offline -- -D warnings
cargo test --locked --offline --workspace
cargo build --release --offline
```

## Historical Phase 5 handoff

The original notes below are preserved for background. Phase 5C and early
Phase 6 work supersede their status, test counts and next steps.

# AI Handoff â€” REMU (`rust-emulator`)

> Self-contained engineering handoff for continuing **REMU** in **OpenAI Codex**
> without access to prior Antigravity conversations.
>
> - **Working directory:** `D:\codes\rust-studio\rust-emulator`
> - **Last verified date:** `2026-12-24`
> - **Current milestone:** Phase 5C native input complete. Read
>   `EMULATOR_PROGRESS.md` section 22 first. The remaining notes below are
>   the historical Phase 5B handoff, including the original input plan.
> - **Outer repository warning:** Do **not** modify any files outside
>   `D:\codes\rust-studio\rust-emulator` (outer `D:\codes\rust-studio` is the
>   Rust Studio IDE repo).

---

## 1. Project Objective & Architectural Principles

REMU (`remu`) is an independent, lightweight, predominantly Rust Android
emulator built directly on hardware-assisted virtualization (Windows Hypervisor
Platform / **WHPX** on Windows 10/11 x86-64).

Core principles:

1. **Independent runtime:** Zero runtime dependency on Google's `emulator.exe`,
   QEMU, `crosvm`, Cuttlefish host package (`cvd-host_package`), Electron, Qt,
   or any IDE.
2. **Hardware-assisted virtualization first:** Native WHPX today; KVM /
   Hypervisor.framework planned behind `remu-core`'s traits. No cross-arch CPU
   translation.
3. **Strict layering:**
   - `remu-core` has zero OS/WHPX calls and zero GUI dependencies.
   - All WHPX APIs/HRESULTs/`VirtualAlloc` stay inside `remu-whpx`.
   - `remu-window` is a standalone front-end crate separate from the VM engine.
   - `remu-machine` stays backend-agnostic and `VirtualMachine` stays non-`Send`
     (created/run/torn down on one thread).
4. **Minimal, audited `unsafe`:** `unsafe_op_in_unsafe_fn = "deny"` workspace-wide.
   Every `unsafe` block requires a `SAFETY` comment. `unsafe` is confined to
   `crates/remu-whpx/` and minimal Win32 FFI in `crates/remu-window/src/win32.rs`.
5. **Security & honesty:** Never bypass SELinux `Enforcing`, `dm-default-key`,
   `fscrypt`, AVB, or KeyMint/keystore. Never fabricate HAL responses, fake
   success markers, or screenshots standing in for real host display output.
6. **Bounded resources & zero busy-waiting:** Bounded buffers, queues,
   aggregate GPU budget (`256 MiB` default), event-driven window loop
   (`GetMessageW`), no continuous polling loops or unnecessary background
   threads.
7. **Minimal dependencies:** Reuse already-pinned crates (`thiserror = "2.0"`,
   `windows = "0.62"`). Do not add heavy GUI/browser frameworks.

---

## 2. Phase Status (Phase 0 through Phase 5B)

| Phase | Status | Key Verified Evidence |
| --- | --- | --- |
| **0 â€” Foundation** | Complete | Standalone Cargo workspace, traits, docs, CPUID detection |
| **1 â€” Virtualization (WHPX)** | Complete | Partition/GPA/vCPU lifecycle, exit translation, RAII cleanup, `remu smoke` |
| **2 â€” Linux/Android boot foundation** | Complete | bzImage/e820/boot_params, ACPI PM timer (`100/100` idle & `100/100` loaded cold boots), Android boot/vendor_boot v0â€“v4 parsers |
| **3 â€” Core devices & virtio** | Complete | 8259A PIC, 8254 PIT, 16550 UART, 82093AA I/O APIC, modern virtio-mmio v2, split virtqueue, virtio-blk (ext4 read/write/persist/ro), sparse/GPT/`super` (liblp) parsers |
| **4 â€” Android boot & live 2D graphics** | Complete | Cuttlefish Android 17 (`17174557`) boots to `sys.boot_completed=1`, SELinux `Enforcing`, live UI via `remu-gpu` / `remu-virtio::gpu` 2D, persistent encrypted `/data` (`REMU_PERSIST_20261224_BOOT29`), 5-min stability (`boot31-final.log`, `320 s`), Settings launch (`boot38-settings-unlock.log`), `10/10` live-rendered boots (`reliability_10.py`) |
| **4E â€” GPU correctness & DRM/KMS proof** | Complete | Fixed `TRANSFER_TO_HOST_2D` row stride, 8-format validation/alpha forcing, scanout-isolated `RESOURCE_FLUSH`, clamped display stride, sub-dword config reads; verified real Linux 6.12 DRM/KMS atomic multi-buffer rendering |
| **4F.1 â€” Shared Android prerequisites** | Complete | Standard 20-byte `#BOOTCONFIG\n` trailer (`remu-boot::bootconfig`), generalized `assemble_ramdisk.py`, split low/high RAM around `[0xD000_0000, 0x1_0000_0000)` verified at 4 GiB |
| **4F.2 â€” Guest strategy assessment** | Complete | Selected **Option A** (prebuilt `aosp_cf_x86_64_only_phone-userdebug` with guest software rendering) over local AOSP build |
| **5A â€” Baseline verification** | Complete | `p5a-baseline.log`: `sys.boot_completed=1`, `Enforcing`, persistent marker, `flushes=228`, `nonzero=786432/786432` |
| **5B â€” Native emulator window** | Complete | Standalone `remu-window` Win32 crate, opt-in `--window`, zero new external crates, live Android 17 Settings visually verified (`p5b-window.png`), graceful close via `BootOptions::stop` |
| **5C â€” Input integration** | **Not started** | Next milestone (see Section 11) |
| **6+ â€” Audio, net, ADB, IPC, snapshots, 3D** | Planned | Not started |

Detailed history lives in [EMULATOR_PROGRESS.md](EMULATOR_PROGRESS.md)
(especially Sections 15â€“21) and [GRAPHICS_ARCHITECTURE.md](GRAPHICS_ARCHITECTURE.md)
(Sections 11â€“16).

---

## 3. Workspace Structure (10 Rust Crates)

Root manifest: [Cargo.toml](Cargo.toml) (`edition = "2021"`, `resolver = "2"`,
`[profile.release] lto = "thin", codegen-units = 1`).

| Crate | Path | Responsibility | Key Entry Points / Types |
| --- | --- | --- | --- |
| `remu-core` | `crates/remu-core` | Platform-neutral traits, value types, errors, CPUID, smoke runner | `Hypervisor`, `VirtualMachine`, `VirtualCpu`, `ExitReason`, `MemoryRegion`, `Error` |
| `remu-devices` | `crates/remu-devices` | Legacy x86 platform devices & I/O APIC | `uart16550`, `pic8259`, `pit8254`, `cmos`, `acpi_pm`, `ioapic` |
| `remu-storage` | `crates/remu-storage` | Disk image abstraction & Android partition parsers | `DiskImage`, `RawDiskImage`, `SparseImage`, `gpt`, `SuperPartition` (liblp), `sha256` |
| `remu-virtio` | `crates/remu-virtio` | Split virtqueue, virtio-mmio v2 transport, devices | `queue`, `device`, `mmio::VirtioMmio`, `block::VirtioBlock`, `console::VirtioConsole`, `gpu::VirtioGpu` |
| `remu-gpu` | `crates/remu-gpu` | Virtio-GPU 2D command protocol, pixel formats, host display boundary | `Gpu2d`, `PixelFormat` (8x 32-bit), `DisplayPanel`, `Scanout`, `HostDisplay`, `FramebufferDisplay` (`set_notifier`/`clear_notifier`), `FramebufferHandle` (`with_pixels`) |
| `remu-boot` | `crates/remu-boot` | Linux/Android image loaders & bootconfig | `linux::BzImage`, `e820`, `android` (boot/vendor_boot v0â€“v4), `bootconfig::BootConfig` |
| `remu-machine` | `crates/remu-machine` | Platform assembly, ACPI, split RAM layout, boot loop, Cuttlefish console backend | `machine.rs`: `BootConfig`, `BootOptions`, `boot_with_options`, `virtio_mmio_gsi`, `CuttlefishConsoleBackend`; `boot.rs`: `BootLayout`; `platform.rs`: `Platform` |
| `remu-whpx` | `crates/remu-whpx` | Windows Hypervisor Platform backend & integration tests | `WhpxHypervisor`, `WhpxVm`, `WhpxVcpu`, `memory.rs`, `convert.rs`, `tests/kernel_boot.rs`, `tests/whpx_integration.rs` |
| `remu-window` | `crates/remu-window` | Standalone native Win32 framebuffer viewer (no VM core coupling) | `lib.rs`: `WindowConfig`, `RectI`, `aspect_fit_rect`, `WindowNotifier`, `run_with_window`; `win32.rs`: `GetMessageW` loop, `StretchDIBits` |
| `remu-cli` | `crates/remu-cli` | Standalone CLI (`remu.exe`) | `info`, `check`, `smoke`, `boot` (`--gpu`, `--window`, `--console-ports`, `--dump-fb`, `--bootconfig`, `--bootprop`, `--disk`, `--ram-mib`) |

---

## 4. Android 17 Image, Kernel, Patches & Artifacts

### Guest image (local, large, do not commit)
- **Product:** `aosp_cf_x86_64_only_phone-userdebug` (Cuttlefish Android 17)
- **Build ID:** `17174557`
- **Fingerprint:** `generic/aosp_cf_x86_64_only_phone/vsoc_x86_64_only:17/CP4A.261205.010/17174557:userdebug/test-keys`
- **Source URL:** `https://ci.android.com/builds/submitted/17174557/aosp_cf_x86_64_only_phone-userdebug/latest/raw/`
- **Zip:** `aosp_cf_x86_64_only_phone-img-17174557.zip` (`1,382,687,685` B, SHA-256 `08fb01061d87741336e027e1e46cfb3c5244a484b62e07aa0550687937923d74`)
- **Extracted:** `guest/android/images/cuttlefish-17174557/extracted/` (`2,162,908,575` B) â€” no `cvd-host_package` downloaded or used.
- **Working images (`guest/android/images/cuttlefish-17174557/work/`):**
  - `super_gpt.img` (`8,592,031,744` B, read-only)
  - `metadata.img` (`67,108,864` B)
  - `aux_gpt.img` (`84,934,656` B â€” stock `misc`, `vbmeta*`, `boot_a`, `init_boot_a`, plus 1 MiB zeroed `frp` at LBA `159744..161791`)
  - `userdata.img` (`2,147,483,648` B â€” persistent `dm-default-key` + `fscrypt` `/data`)
  - `ramdisk-cutf.cpio` (`48,228,564` B â€” assembled from `init_boot.cpio` + `vendor_boot.cpio`)
- **Legacy Ranchu images preserved:** `guest/android/images/aosp-34` (do not delete).

### Android kernel (`guest/android/artifacts/bzImage`)
- **Base source:** Linux `6.12.123` (`linux-6.12.123.tar.xz` cached in `guest/cache/`, SHA-256 `392e4f76ff9c70efabf4dc6d35ed340934b8b8c58e1c02fe8e19c53d842d37d5`).
- **Build script:** `guest/android/build-kernel.sh` (runs inside Docker image `remu-guest-builder`).
- **Current artifact:** `guest/android/artifacts/bzImage` (`15,680,512` B, SHA-256 `959d246f277867269ecf4b707441c6ec8446dd49420f44be514cd010a65570f1`).
- **Backups (keep all!):** `bzImage.pre-drm`, `bzImage.pre-bpf`, `bzImage.pre-hvc`, `bzImage.pre-dmabuf`, `bzImage.pre-dumb`, `bzImage.pre-fmt`.
- **Key enabled config:** `VIRTIO_MMIO`, `VIRTIO_MMIO_CMDLINE_DEVICES`, `VIRTIO_BLK`, `DRM_VIRTIO_GPU`, `DRM_VIRTIO_GPU_KMS`, `DMABUF_HEAPS`, `DMABUF_HEAPS_SYSTEM`, `DM_DEFAULT_KEY`, `VIRTIO_CONSOLE`, `VSOCKETS`, `VSOCKETS_LOOPBACK`, `DEBUG_INFO_BTF`.
- **Key disabled config (important for Phase 5C):** `PCI=n`, `VIRTIO_PCI=n`, `VIRTIO_NET=n`, **`VIRTIO_INPUT=n`** (line 160 of `build-kernel.sh`).
- **Patches in `guest/android/patches/`:**
  1. `dm-default-key.c` â€” GPL-2.0 Android common kernel metadata encryption target (see `THIRD_PARTY_NOTICES.md`).
  2. `bpf-get-netns-cookie-skb.pl` â€” backports `bpf_get_netns_cookie(skb)` for Android 17 `NetBpfLoad`.
  3. `hvc-max-ports.pl` â€” raises `MAX_NR_HVC_CONSOLES` (16â†’32) and `HVC_ALLOC_TTY_ADAPTERS` (8â†’32) for `/dev/hvc0..hvc19`.
  4. `drm-render-allow-dumb.pl` â€” adds `DRM_RENDER_ALLOW` to `CREATE_DUMB`, `MAP_DUMB`, `DESTROY_DUMB` only (no modeset/master ioctls), enabling `minigbm` on `/dev/dri/renderD128`.
  5. `virtgpu-formats.pl` â€” exposes & translates all 8 REMU-supported 32-bit `VIRTIO_GPU_FORMAT_*` formats in `virtgpu_plane.c` / `virtgpu_display.c` while preserving `XR24`.
- **Note on `pahole 1.24`:** `build-kernel.sh` adds `--skip_encoding_btf_vars` automatically so `.BTF` generation succeeds on Debian bookworm.

### Dependencies
- Root workspace external deps: `thiserror = "2.0"`, `windows = "0.62"`.
- **Zero** new external crates were added for Phase 5B.
- Linux fixture kernel/initramfs: `guest/artifacts/bzImage`, `guest/artifacts/initramfs.cpio.gz` (used by `remu-whpx/tests/kernel_boot.rs`).

---

## 5. Major Technical Decisions & Resolved Blockers

1. **Virtio-MMIO instead of PCI:** Kept `CONFIG_PCI=n` and exposed all devices through `virtio-mmio` cmdline windows (`0xD000_0000 + slot * 0x1000`). `virtio_mmio_gsi(slot)` in `crates/remu-machine/src/machine.rs` maps slots `0..=4` to GSIs `11..=15` and slots `5..=9` to unused legacy ISA GSIs `10, 9, 7, 6, 5`.
2. **Option A (prebuilt Cuttlefish) over Ranchu/local AOSP:** Ranchu API 34/37 graphics HALs hard-depend on `goldfish_pipe`/`goldfish_sync`; building AOSP locally needs 400â€“500 GB SSD + 64 GB RAM + native Linux. Cuttlefish Android 17 provides coherent `minigbm` + `drm_hwcomposer` + `ANGLE` + `SwiftShader`/`Pastel`.
3. **Resolved HWC framebuffer `-ENOENT`/`-EINVAL`:** Mainline Linux 6.12 `virtgpu_plane.c` only exposes `XR24`. Patching all 8 32-bit formats into `virtgpu_plane.c`/`virtgpu_display.c` (`virtgpu-formats.pl`) matched REMU's existing `PixelFormat` and unlocked full-color Android 17 UI (`0` `BAD_DISPLAY` errors).
4. **Resolved `minigbm` render-node allocation:** `drm-render-allow-dumb.pl` allows dumb-buffer ioctls on `/dev/dri/renderD128` without exposing modeset/master privileges.
5. **Resolved Cuttlefish `sensors`/`oemlock` `/dev/hvc*` dependencies:** Added `VirtioConsole` (`crates/remu-virtio/src/console.rs`) with `VIRTIO_CONSOLE_F_MULTIPORT` and `CuttlefishConsoleBackend` in `machine.rs` speaking Cuttlefish's `RawMessage` protocol on `/dev/hvc18` (honestly replying `"0\n"` to `"list-sensors"`), keeping `/dev/hvc10` (oemlock) and `/dev/hvc19` (sensors data) connected.
6. **Resolved `PersistentDataBlockService` crash:** Added 1 MiB zeroed `frp` partition inside `aux_gpt.img`.
7. **Resolved `HWUI` renderer & bootconfig:** Passed `androidboot.hardware.guest_hwui_renderer=skiagl`, `androidboot.vsock_lights_port=6900`, `androidboot.selinux=enforcing`, and standard 20-byte `#BOOTCONFIG\n` trailer.
8. **Resolved `ExitReason::Halt` missed IRQ wake:** `run_boot` now checks `platform.pending_ioapic_interrupt()` alongside `platform.pending_interrupt()` before sleeping.
9. **Zero-copy native Win32 blit:** `remu-gpu`'s `u32` `0xAARRGGBB` pixel buffer (`[B, G, R, A]` little-endian) matches Win32 `BITMAPINFOHEADER` top-down 32-bit `BI_RGB` (`biHeight = -(height as i32)`) directly.

---

## 6. Current Boot & Native Window Implementation

- **Display notification path (`crates/remu-gpu/src/backend.rs`):**
  - `FramebufferState.on_flush: Option<Arc<dyn Fn() + Send + Sync>>`
  - `FramebufferDisplay::set_notifier` / `clear_notifier` (callback invoked **outside** mutex after `flush()` completes so it cannot deadlock).
  - `FramebufferHandle::with_pixels(|panel, pixels| ...)` reads the locked pixel slice in place with zero copy.
- **Window loop (`crates/remu-window/src/win32.rs`):**
  - Runs on the calling thread with blocking `GetMessageW` (zero busy-waiting).
  - Coalesces frame updates with `AtomicBool` `dirty` + `PostMessageW(WM_APP_FRAME_READY)`.
  - `WM_ERASEBKGND => 1` + border-only black `fill_black_margins` avoids flicker.
  - `WM_GETMINMAXINFO` enforces minimum client area `320x240`.
  - `aspect_fit_rect(src_w, src_h, dst_w, dst_h)` computes centered letterbox/pillarbox destination rect.
  - `StretchDIBits` blits straight from `with_pixels`.
  - `WM_CLOSE` / `WM_DESTROY` sets `stop = true`; `WM_APP_SHUTDOWN` closes the window when the VM worker finishes.
- **VM shutdown wiring (`crates/remu-machine/src/machine.rs`):**
  - `BootOptions { display: Option<FramebufferDisplay>, stop: Option<Arc<AtomicBool>> }` passed to `boot_with_options`.
  - Loop exits cleanly with `BootResult::Success` when `stop` is true; `ExitReason::Halt` sleep is capped at `10 ms` when `stop` is set.
- **CLI wiring (`crates/remu-cli/src/boot.rs`):**
  - `--window` implies `--gpu`.
  - Moves `WhpxHypervisor::new().create_vm(...)` + `boot_with_options` into the `remu-vm` worker thread so WHPX partition creation, execution, and teardown stay on one thread.
  - Prints `display     native window` and `cleanup     released`.

---

## 7. Exact Build, Test & Launch Commands

Run from `D:\codes\rust-studio\rust-emulator`:

```powershell
# Format, lint, full test suite, release build
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --offline -- -D warnings
cargo test --locked --offline --workspace
cargo build --release --offline

# Launch Android 17 Cuttlefish in native window (recommended)
powershell -ExecutionPolicy Bypass -File guest\android\images\cuttlefish-17174557\work\boot-cutf.ps1 -LogName my-session.log -Timeout 300 -UseAux -Window

# Launch Android 17 Cuttlefish headless (omit -Window)
powershell -ExecutionPolicy Bypass -File guest\android\images\cuttlefish-17174557\work\boot-cutf.ps1 -LogName my-headless.log -Timeout 300 -UseAux

# Rebuild Android kernel (inside Docker remu-guest-builder; use KEEP_KSRC=1 for incremental)
docker run --rm -v "D:\codes\rust-studio\rust-emulator:/work" -w /work remu-guest-builder bash guest/android/build-kernel.sh

# Linux smoke / GPU / DRM checks
target\release\remu.exe smoke
target\release\remu.exe boot --gpu --kernel guest/artifacts/bzImage --initrd guest/artifacts/initramfs.cpio.gz --ram-mib 512 --cmdline "console=ttyS0 earlyprintk=serial,ttyS0,115200 remu.test=gpu"
target\release\remu.exe boot --gpu --kernel guest/artifacts/bzImage --initrd guest/artifacts/initramfs.cpio.gz --ram-mib 512 --cmdline "console=ttyS0 earlyprintk=serial,ttyS0,115200 remu.test=drm"
```

---

## 8. Latest Verified Test Counts & Resource Measurements

### Automated tests (verified `2026-12-24`)
- `cargo fmt --all -- --check`: **PASS**
- `cargo clippy --workspace --all-targets --offline -- -D warnings`: **PASS** (0 warnings)
- `cargo test --locked --offline --workspace`: **`395 passed, 0 failed, 9 ignored`** across 22 suites (includes all 7 real-kernel `remu-whpx` tests, 5 `remu-window` tests, `remu-gpu` notifier/`with_pixels` test, `remu-cli` `--window` test)
- `cargo build --release --offline`: **PASS** â€” `target\release\remu.exe` = **`600,576` B** (`+27,136` B over headless `573,440` B)

### Resource measurements (Android 17, 4096 MiB guest RAM)

| Metric | Headless (`boot31` steady state) | Windowed (`p5b-window`, Settings open) | Delta |
| --- | --- | --- | --- |
| Release `remu.exe` | `573,440` B | `600,576` B | `+27,136` B (`+26.5 KiB`) |
| Working set | `2,360.71 MiB` | `2,392.19 MiB` | `+31.48 MiB` |
| Private committed | `4,260.16 MiB` | `4,257.88 MiB` | `-2.28 MiB` |
| Host threads | `3` | `6` | `+3` |
| CPU (% of 1 core) | `6.6%` (`0.33 s / 5.0 s`) | `5.0%` | `-1.6 pp` |

### Key live Android 17 evidence
- `boot31-final.log` (`320 s`): zero crashes for `zygote64`, `system_server`, `surfaceflinger`, `systemui`, `launcher3`, `settings`.
- `boot37-liveui.png` / `boot38-settings-unlock.png`: live lockscreen and unlocked Settings app.
- `p5a-baseline.log`: `sys.boot_completed=1`, `Enforcing`, `REMU_PERSIST_20261224_BOOT29`, `flushes=228`, `nonzero=786432/786432`.
- `p5b-window.log` / `p5b-window.png` (`105.4 s`): `hwnd=657756`, `display native window`, `cleanup released`, `flushes=331`, `pixels=260,308,992`, `nonzero=786395/786432`, crisp full-color Settings UI.

---

## 9. Known Bugs, Intermittent Stalls & Remaining Limitations

1. **Intermittent pre-zygote / `post-fs-data` stall:** Observed in earlier boots (`boot24`, `boot32`, `boot33`, `boot35`) and in `p5a-baseline.log` `attempt=1` (while Cargo was compiling concurrently). Did **not** recur in `boot36..38` or `rel-01..10` after adding `pending_ioapic_interrupt()` to `ExitReason::Halt`. Root cause under heavy host contention is not fully eliminated; keep an eye on it when running concurrent builds.
2. **UART `gsi4` timing (`rel-09`):** In `reliability_10.py 10 95`, `10/10` booted and rendered live Android 17 frames, `9/10` passed the automated serial echo check, and `rel-09` missed the 18 s echo probe with UART `gsi4` vector `39` pending.
3. **Non-fatal background HAL crash loops:** `vendor.dlkm_loader` (oneshot GKI module mismatch) and `vendor.threadnetwork_hal` (`node_id=0`) restart harmlessly.
4. **No input yet (Phase 5C):** Window is display-only.
5. **No networking / ADB / audio / host 3D:** Guest uses software rendering (`ANGLE` â†’ `SwiftShader`) on 1 vCPU.
6. **Windows-only window backend:** `remu-window` returns `ErrorKind::Unsupported` on non-Windows targets.
7. **Unverified direct `WM_CLOSE` manual test:** The `WM_CLOSE`/`WM_DESTROY` â†’ `stop = true` â†’ `cleanup released` path is implemented and clean, and `p5b-window.log` verified `cleanup released` on VM completion, but add a short automated window-close test during Phase 5C.

---

## 10. Uncommitted Changes & Local Artifacts

`git status -sb` inside `D:\codes\rust-studio\rust-emulator` shows:
`## No commits yet on main` â€” the entire workspace is currently untracked/uncommitted. **Do not commit or push unless explicitly requested.**

`.gitignore` currently only ignores `/target`, `**/*.rs.bk`, `*.log`, `.vscode/`, `.idea/`. Be careful **never** to `git add` these large local/binary directories:
- `guest/android/images/` (multi-GB Cuttlefish `17174557` and `aosp-34` images, `work/*.img`, `*.cpio`, `*.ppm`, `*.png`, `*.log`)
- `guest/android/artifacts/` (`bzImage` and all `bzImage.pre-*` backups, `first_stage_trace`)
- `guest/cache/` (`linux-6.12.123.tar.xz`)
- `guest/artifacts/` (Linux fixture `bzImage`, `initramfs.cpio.gz`, `disk.img`)
- `target/`

Notable verification artifacts in `guest/android/images/cuttlefish-17174557/work/`:
- `boot31-final.log`, `boot37-liveui.png`, `boot38-settings-unlock.png`, `p5a-baseline.log`, `p5b-window.log`, `p5b-window.png`
- `boot-cutf.ps1`, `p5b_window_test.py`, `reliability_10.py`, `run_cutf.py`

---

## 11. Detailed Implementation Plan â€” Phase 5C (Input Integration)

### Step 1: Enable `VIRTIO_INPUT` in the Android kernel
1. Back up `guest/android/artifacts/bzImage` to `guest/android/artifacts/bzImage.pre-input`.
2. In `guest/android/build-kernel.sh` line 160, change `-d VIRTIO_INPUT` to `-e VIRTIO_INPUT` (verify `CONFIG_INPUT_EVDEV=y` and `CONFIG_INPUT_MULTITOUCH` / `evdev` support in `kernel-base.config`).
3. Rebuild via Docker `remu-guest-builder` (`bash guest/android/build-kernel.sh`). Confirm `dmesg` shows `virtio_input` devices bound and `/dev/input/event*` created.

### Step 2: Implement Virtio-Input devices (`crates/remu-virtio/src/input.rs`)
Follow the Virtio 1.2 Input Device specification (device ID `18`) and match `console.rs` / `gpu.rs` style:
1. Export `pub mod input;` in `crates/remu-virtio/src/lib.rs`.
2. Two queues: `eventq` (queue `0`, deviceâ†’guest `virtio_input_event`: `{ type_: u16, code: u16, value: u32 }`, 8 bytes LE) and `statusq` (queue `1`, guestâ†’device LEDs/ack â€” drain cleanly).
3. Config space (`VIRTIO_INPUT_CFG_*` select/subsel/size/data):
   - **Touchscreen device** (`remu-touch`): `ID_NAME`, `ID_DEVIDS`, `PROP_BITS` (`INPUT_PROP_DIRECT`), `EV_BITS` (`EV_ABS`, `EV_KEY`, `EV_SYN`), `ABS_INFO` for `ABS_MT_SLOT`, `ABS_MT_TRACKING_ID`, `ABS_MT_POSITION_X` (`0..=32767`), `ABS_MT_POSITION_Y` (`0..=32767`), `BTN_TOUCH`.
   - **Keyboard device** (`remu-keyboard`): `ID_NAME`, `ID_DEVIDS`, `EV_BITS` (`EV_KEY`, `EV_SYN`, plus key bitmask for standard Linux `KEY_*` codes: letters, digits, Backspace, Enter, Escape, Tab, Space, Arrows, Home/Back/Power).
4. Bounded pending event ring (`VecDeque`, e.g. `1024` events; drop oldest or reject safely without blocking the UI thread).
5. When `eventq` has available buffers and events are queued, write 8-byte events, push to used ring, and raise the level-style virtio-mmio interrupt.

### Step 3: Wire devices & normalized input sink (`crates/remu-machine/src/machine.rs`)
1. Define a platform-neutral `InputEvent` enum (aligned with `INTEGRATION.md` section 7):
   - `Touch { action: PointerAction, x: f32, y: f32, pointer_id: u32 }` (normalized `0.0..=1.0`)
   - `Key { action: KeyAction, code: u16 }` (Linux `KEY_*` code)
2. Add a thread-safe `InputQueue` (`Arc<Mutex<VecDeque<InputEvent>>>` or bounded channel) passed via `BootOptions` so `remu-window` pushes events without touching `VirtualMachine`.
3. Attach touchscreen and keyboard on the next free `virtio-mmio` slots (slots `6` and `7`, which already map via `virtio_mmio_gsi()` to GSIs `9` and `7` â€” zero IRQ exhaustion!).
   - Verify Android's `boot_devices` / `virtio_mmio.device=` cmdline entries include the new slots.
4. Drain `InputQueue` inside the `run_boot` loop (and wake a halted vCPU promptly when events arrive, using the existing `stop`/interrupt wake pattern â€” do **not** add busy-polling).

### Step 4: Native Win32 input translation (`crates/remu-window/src/win32.rs`)
1. Store the latest `aspect_fit_rect` inside `WindowState` (or recompute on event from `GetClientRect` + panel dimensions).
2. Add a pure, unit-tested helper in `crates/remu-window/src/lib.rs`:
   `map_client_point(rect: RectI, px: i32, py: i32) -> Option<(f32, f32)>`
   - Returns `None` for clicks inside black letterbox/pillarbox margins.
   - Clamps/normalizes clicks inside the rendered panel to `[0.0, 1.0]`.
3. Handle Win32 messages in `window_proc`:
   - `WM_LBUTTONDOWN` (call `SetCapture`), `WM_MOUSEMOVE` (only while captured/pressed), `WM_LBUTTONUP` (`ReleaseCapture`) â†’ `InputEvent::Touch` with `pointer_id = 0`.
   - `WM_KEYDOWN` / `WM_KEYUP` (and `WM_SYSKEYDOWN`/`WM_SYSKEYUP` if needed) â†’ map Win32 virtual keys / scan codes to Linux `KEY_*` codes (`InputEvent::Key`). Skip auto-repeat noise if desired or emit standard press/repeat/release.
4. Release held touch/keys on `WM_KILLFOCUS` / `WM_CANCELMODE` so the guest never gets stuck with a pressed pointer or key.
5. Add unit tests for `map_client_point` (exact match, pillarbox, letterbox, margin rejection) and keycode mapping, plus a `virtio-input` config-space & event-queue unit test suite.

### Step 5: Real Android verification
1. Confirm `dumpsys input` / `getevent -l` inside Android sees both `remu-touch` and `remu-keyboard`.
2. Verify in the real `--window` session:
   - Lockscreen swipe unlock.
   - Tap to open Settings / scroll / navigate Back/Home.
   - Keyboard typing into Settings search box.
   - Clicks in pillarbox/letterbox margins are ignored.
   - Closing the window gracefully shuts down the VM (`cleanup released`).
3. Re-run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --offline -- -D warnings`, `cargo test --locked --offline --workspace`, and `cargo build --release --offline`.
4. Update `EMULATOR_PROGRESS.md`, `ROADMAP.md`, `README.md`, `ARCHITECTURE.md`, and `INTEGRATION.md`.

---

## 12. Future Roadmap (Post Phase 5C)

- **ADB & APK installation (Phase 5/6):** Implement `virtio-vsock` (or `virtio-net` NAT via `smoltcp`) to carry ADB traffic without external QEMU/`cvd` daemons; add `adb install` / launch orchestration.
- **Audio:** Lightweight host backend (e.g., `cpal`) with bounded buffers.
- **Optimization (Phase 9):** Multi-vCPU support (biggest speedup for `ANGLE`/`SwiftShader`), dirty-rect host blitting, boot latency & working-set tuning, host 3D acceleration evaluation (`rutabaga_gfx` / `gfxstream`).
- **Rust Studio integration (Phase 7):** Expose versioned JSON IPC + shared-memory framebuffer (`INTEGRATION.md`) so Rust Studio embeds or drives REMU without linking `remu-whpx` or `remu-window` internals.

---

## 13. Mistakes & Failed Approaches â€” Do Not Repeat

1. **Do not try to make Ranchu API 34/37 graphics work via properties alone:** Its allocator/mapper/EGL/Vulkan hard-depend on `goldfish_pipe`/`goldfish_sync`/`goldfish_address_space`.
2. **Do not assume mainline Linux 6.12 `virtio_gpu` supports ABGR/XBGR:** It only exposes `XR24` without `guest/android/patches/virtgpu-formats.pl`.
3. **Do not allocate new virtio-mmio slots on GSI 16+ without checking x86 IRQ limits:** Use `virtio_mmio_gsi()` (slots `5..=9` reuse GSIs `10, 9, 7, 6, 5`).
4. **Do not pass `VirtualMachine` across threads:** Create, run, and shut down WHPX partitions on the single `remu-vm` worker thread.
5. **Do not invoke `FramebufferDisplay`'s notifier callback while holding the mutex:** Keep it outside the lock to avoid deadlocking `WM_PAINT` â†’ `with_pixels`.
6. **Do not run `cargo build --release` concurrently with a live boot test:** It hits `target\release\remu.exe (Access is denied)` and increases contention that can trigger the pre-zygote stall.
7. **Do not use `msync` alone to test Linux fbdev damage:** `guest/init/init.c` needs `pwrite` for fbdev damage, and `remu.test=drm` tests direct DRM/KMS atomic commits separately.
8. **Do not delete `guest/android/artifacts/bzImage.pre-*` backups:** Always save a backup before rebuilding the Android kernel.
9. **Do not repeat 100-run benchmarks or full AOSP builds** without explicit user approval.

---

## 14. Project Constraints, Security & Acceptance Criteria

- Work exclusively inside `D:\codes\rust-studio\rust-emulator`. Never touch outer Rust Studio files.
- Never commit or push unless asked.
- Never bypass SELinux `Enforcing`, `dm-default-key`, `fscrypt`, AVB, or KeyMint.
- Keep `unsafe_op_in_unsafe_fn = "deny"` and document every `unsafe` block with a `SAFETY` comment.
- Do not fabricate HAL responses, screenshots, test counts, or resource numbers.
- **Definition of done for any milestone:**
  1. `cargo fmt --all -- --check` passes.
  2. `cargo clippy --workspace --all-targets --offline -- -D warnings` passes.
  3. `cargo test --locked --offline --workspace` passes (preserve existing `395` passing tests + add focused regressions).
  4. `cargo build --release --offline` passes.
  5. Real guest verification matches the milestone claim (for Phase 5C: real Android tap, swipe, unlock, and typing in `--window`).
  6. Documentation (`EMULATOR_PROGRESS.md`, `ROADMAP.md`, etc.) updated accurately.

## 2026-12-26 | Phase 10E.3A multi-vCPU preparation (design only)

Read [MULTI_VCPU_HANDOFF.md](MULTI_VCPU_HANDOFF.md) before 10E.3B. Keep one vCPU as default. The Android image supports SMP with NR_CPUS=32. Only one CPU is verified live. Next qualify indexed WHPX workers, cancellation and guest-memory exclusion with synthetic tests. Phase 10E.2E.5 remains open at the partial graphics soak.


## Phase 18D Final Checkpoint (2026-12-29)

- **Standalone Beta Readiness:** **READY FOR STANDALONE BETA** (see `FINAL_OPTIMIZATION_AND_QUALIFICATION_REPORT.md` Section 5).
- **Source state:** No production Rust changes since `p18` (`637 passed, 0 failed, 10 ignored` both configs, `fmt`/`clippy` clean, both `dist/remu-{sw,gfx}-p18.zip` live-verified).
- **New tooling:** `scripts/clean_host_bench.py` and `scripts/run-clean-host-benchmark.ps1` (one-command clean-host benchmark runner with readiness check, resume, A/B, 3-rep matrix, and `summary.json`).
- **Deferred:** Clean-host benchmark while owner's `vodka.exe` is active; Windows 10, Intel iGPU, physical low-end laptops; DXGI/Vulkan presenter, accelerated ballooning, ARM64 translation, full snapshots, Rust Studio integration.


## Phase 19A/19B Checkpoint (2026-12-29)
- See `GPU_PRESENTATION_HANDOFF.md` (verified `gfxstream_backend.dll` exports `gfxstream_backend_setup_window` + `stream_renderer_flush` + `stream_renderer_export_blob`; added `PresentationMode` + `PresentationStats` in `remu-gpu`).
- See `VIRTIO_EXECUTION_OPTIMIZATION_HANDOFF.md` (eliminated per-request heap allocations in `VirtioBlock` and `VirtioGpu` via safe `std::mem::take` scratch buffers with `reset()` shrinking; retained mandatory global quiescence for `QUEUE_NOTIFY`).
- Verified `p18` binaries/ZIPs remain untouched; full release rebuild & clean-host benchmark deferred while owner's `vodka.exe` runs.


## Phase 19C/19D Checkpoint (2026-12-29)
- See `STORAGE_OPTIMIZATION_HANDOFF.md` (`TRANSFER_CHUNK` 64→256 KiB, `BlockStats` zero-alloc telemetry, verified Phase 19B scratch buffers restored on all paths & shrunk on `reset()`).
- See `IDLE_AND_TIMER_OPTIMIZATION_HANDOFF.md` (`deferred_signal: Arc<AtomicBool>` gates periodic `gpu_lab_base` `host_notify` + `sync_interrupts` polling so idle/non-deferred iterations skip unnecessary scans).
- Verified `p18` binaries/ZIPs remain untouched; full release rebuild & clean-host benchmark deferred while `vodka.exe` runs.


## Phase 19E/19F Checkpoint — Phase 19 Complete (2026-12-29)
- See `MEMORY_EFFICIENCY_HANDOFF.md` and `FINAL_PHASE19_HANDOFF.md`.
- Added `ProfileRecommendation::reason`, `recommend_profile_for_instances()`, additive `"reason"` in `remu capabilities`, and full simulated host profile tests (`4/6/8/16/32 GiB`, low avail, missing gfxstream, limited CPU, `0/0`, multi-instance).
- Audited accelerated ballooning DMA paths; fail-closed guard retained.
- Verified `p18` artifacts preserved untouched; Phase 20 full workspace gates, release rebuild, and clean-host benchmark deferred until `vodka.exe` is idle.


## Phase 20 Final Qualified Release (`p20`, 2026-12-29)
- **Status:** **READY FOR STANDALONE RELEASE (`p20`) AND RUST STUDIO INTEGRATION.** See `FINAL_ENGINE_QUALIFICATION_REPORT.md`.
- **Gates:** `639 passed, 0 failed, 10 ignored` (both default & `--features gfxstream`), `fmt`, strict `clippy -D warnings`.
- **Artifacts:** `dist/remu-sw-p20.zip` (`1,058,223 B`, `0D0A5999...`), `dist/remu-gfx-p20.zip` (`1,207,193 B`, `C33AC772...`); `p18` preserved as fallback; `target/release/remu.exe` is `p20/sw.exe`.
- **All 4 clean-host live checks passed:** `p20_sw_zip` (`35.77 s`), `p20_gfx_zip` + full APK matrix (`flutter_71mb` `2.362 s`), `p20_lowend_aff2` (`25.01 s`), `p20_amd890m` (`40.02 s`).


## Phase 20B Evidence Closure (2026-12-29)
- Closed `n=3` (12/12 valid) in `target/p20/clean_bench/summary_n3.json`; `official_sw_r3` / `official_gfx_r3` originally failed only on `rc=1073741845`.
- Simultaneous `p20` multi-instance (`mi_sw` + `mi_gfx`) + 256 KiB `dd/sync/sha256` + `SurfaceFlinger` stability: **PASS** (`target/p20/multi_inst/result.json`).
- `NativeWindow` remains **deferred** (not verified production). All `p20`/`p18` SHA-256 hashes re-verified.
