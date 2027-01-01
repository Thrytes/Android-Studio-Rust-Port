## Phase 13R–14 verification

APK inspection is a bounded ZIP32 metadata check. Unsupported encodings, ZIP64, encryption and excessive inputs fail closed. A compatible directory does not guarantee working ELF payloads, matching native libraries across ABIs, signatures or a valid split set. External SDK clients bypass preflight. Android advertises arm64-v8a with native bridge disabled. ARM64-only apps cannot run. Developer forwards can outlive the app. Remove owned endpoints before disconnect. One software animation recorded 44 janky frames of 51. Retain the accelerated balloon restriction. Quick Boot, ARM translation and webcam injection remain deferred.

---

# REMU Known Issues & Limitations

| Area | Severity | Description | Status / Workaround |
|---|---|---|---|
| **Accelerated ballooning** | High (guarded) | `gfxstream` ColorBuffer/ASG/guest-memory-import paths retain guest addresses outside durable `DmaRegistry` pins. | Explicitly **blocked** in `crates/remu-machine/src/machine.rs` (`accelerated ballooning requires durable GPU pins`). Use software ballooning or keep balloon disabled with `gfxstream`. |
| **Intermittent early PIT calibration / `refined-jiffies` fallback** | Medium | Observed in `2/5` Phase 12B boots (`balloon_live`, `gfx1`) and once on `dual1arestart` (`tsc: Unable to calibrate against PIT`), plus historical 4-vCPU software run. `3/5` Phase 12B boots (`sw1`, `sw2`, `gfx2`) selected `tsc`. | Boot still succeeds cleanly (~22–32s) with exit `0`. Do not force clocksource; document host-scheduling sensitivity. |
| **Live Android Quick Boot / Snapshots** | Medium | Only the validated header/checksum format (`remu-core::snapshot`, `REMUSNP1`) is implemented. Upstream `gfxstream` Vulkan/ColorBuffer handles cannot be serialized across processes. | Cold boot (~18–33s) remains the supported startup path. |
| **ARM64-only APKs** | Medium | No Native Bridge binary translator is shipped in v1.0 (`ARM64_COMPATIBILITY_HANDOFF.md` — NO-GO). | Install `x86_64`, Java/Kotlin-only, or multi-ABI APKs. |
| **Host webcam injection** | Low | Virtual synthetic camera works; live Windows Media Foundation webcam injection is deferred (1 ignored test requires hardware webcam). | Use synthetic camera in v1.0. |
| **Per-instance writable disk footprint** | Low | Writable `userdata.img`, `metadata.img`, and `aux_gpt.img` are copied per instance (`~2.14 GiB`). Read-only system images are shared. | Remove unused instances with `remu instances remove <id> --yes`. Sparse CoW overlays are future work. |
| **Post-boot vs settled idle CPU** | Info | Early `dual1` readings (`76–101%/core` at `61–73s`) reflected post-boot Android initialization. Settled idle (`settle=20s`, `measure=30s`) measures `12.1–12.9%/core` (`0.51–0.54%` host) on 1 VP and `23.1–23.4%/core` (`0.96–0.98%` host) on 2 VP for both SW and RTX 5070 Ti. | Wait ~20s after launcher unlock before sampling idle CPU. |
| **Snapshot checksum algorithm** | Low | `SnapshotHeader` uses 64-bit FNV-1a (accidental corruption detection only). | Do not load snapshot files from untrusted origins. |
| **No public guest image redistribution** | Info | Engine ZIP excludes proprietary Android system images and development keys. | Supply legitimate guest artifacts separately via `REMU_HOME`. |
