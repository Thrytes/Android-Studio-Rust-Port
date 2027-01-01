## Phase 13R–14 verification

See DEVELOPER_PLATFORM_FINAL_REPORT.md for authoritative scope. Verified ZIP32 preflight, selected splits, native attach and step, Gradle rebuild, Flutter reload/restart, WebSocket relay, filtered streams, JDB and three accelerated recordings. Partial areas include profiler integration, launch-time native debugging, large APK speed, dual stress after the recording fix and framework breadth. Existing accelerated balloon restriction remains mandatory.

---

# REMU Feature Verification Matrix

| Feature | Status | Evidence / Notes |
|---|---|---|
| WHPX virtualization (1 / 2 / 4 vCPU) | **Verified** | Selective quiescence, reliable TSC on default/SMP boots; intermittent PIT calibration fallback observed once under heavy concurrent load (`dual1arestart`). |
| Android 17 Cuttlefish x86-64 boot | **Verified** | `sys.boot_completed=1`, SELinux `Enforcing`, encrypted persistent `userdata.img`, build `17174557`. |
| Software-2D display & native Win32 window | **Verified** | Portrait `720x1600`, exact quadrant pixel assertions, resize/fullscreen/orientation support. |
| Hardware GPU acceleration (`gfxstream`, opt-in) | **Verified** | Physical NVIDIA RTX 5070 Ti, Vulkan `1.4.357` / GLES `3.2`. Dual concurrent 11.45-min run (`dual1a`/`dual1b`): 18 cycles each, 72/72 pixel checks, zero issues. |
| Native touch, multitouch & keyboard | **Verified** | Verified inside automated dual-accelerated & software regressions. |
| Authenticated ADB & APK lifecycle | **Verified** | Loopback-only dynamic listener (`TcpListener` retained through `mio` registration), `INSTALL_FAILED_NO_MATCHING_ABIS` reporting for ARM64-only APKs. |
| User-mode virtual networking (`smoltcp`) | **Verified** | Per-process isolated NAT, HTTP connectivity checked in every cycle of `dual1a`/`dual1b`. |
| Audio playback & opt-in microphone | **Verified** | `virtio-snd` + Windows `waveOut`/`waveIn`, AudioTrack/AudioRecord verified in Phase 10D.1B. |
| Synthetic camera, GPS, battery, sensors | **Verified (prior)** | Stock Cuttlefish HALs & console channels verified in Phase 10D.2. |
| Multi-instance isolation & crash recovery | **Verified** | OS-held `.owner` lock, session-stamped stop, exclusive writable disks, hard-kill `crash_a` left `crash_b` alive; `crash_a` restarted in `18.16s` with `SURVIVED_CRASH` intact (`CRASH_RECOVERY_PASS`). |
| Case-collision, config validation & atomic save | **Verified** | 12 concurrent case-variant creates produced 1 winner; malformed/oversized/reserved IDs rejected; `remove` refuses running instances. |
| Software memory ballooning (opt-in) | **Verified (live Phase 12B)** | `1536 MiB`, 1 VP, `--balloon-auto`: `16→64→0 MiB`, `reclaimed_bytes=0`, **`reclaimed_spans=0`**, `skipped_dma=0`, `ops=4406`, `stats_updates=37`, synced `211 ms`. Accelerated ballooning remains blocked. |
| Integration JSON API (`protocol: 1`) | **Verified** | `remu capabilities`, structured `status` (with live `effective` runtime settings), `list`, finite envelope with Unicode escaping. |
| Portable engine-only ZIP packaging | **Verified (live Android boot)** | `dist/remu-sw-qual12.zip` (`1,012,708` B, 71 files, no guest images/keys) booted Android 17 twice from `D:\REMU Standalone Test Café` (`24.77s` / `22.66s`), persisted `ZIP_PERSIST_OK`, clean shutdown `rc=0`. |
| Live Android Quick Boot / Snapshots | **Deferred** | Validated `REMUSNP1` header format (`remu-core::snapshot`); full live save/restore deferred (blocked for `gfxstream`). |
| ARM64 binary translation | **Deferred (NO-GO v1.0)** | See `ARM64_COMPATIBILITY_HANDOFF.md`. |
| Live host webcam injection | **Deferred** | 1 ignored unit test requires live Windows Media Foundation webcam. |
