## Phase 13R–14 verification

Use explicit loopback serials and immutable trusted build artifacts. APK preflight bounds ZIP32 metadata, validates local names and fails closed. It cannot establish payload safety or defend a mutable path replaced between scan and SDK reopen. Package Manager retains signing authority. Keep guest-supplied text out of shell command strings. Developer verbs validate package, runner, PID and ports. Limit caller-selected pull destinations to fresh paths under trusted directories. ADB still owns transfer semantics. Bound command output and scope each forward to the owning session. No global forward removal. The recording bind exception is exact and live-only. No renderer flags are forwarded. SELinux, authenticated ADB, encryption and loopback restrictions remained enabled. Existing test image AVB warnings preclude claims of a verified production boot chain.

---

# Security

`remu` runs untrusted guest code on the host, so the hypervisor boundary and the
quality of the host-side code are the primary security concerns.

## Supported versions

| Version | Status |
| --- | --- |
| 0.1.x (Phase 7) | Android 17 boots with encrypted userdata, native input, optional local authenticated debugging and default-deny user-mode IPv4 networking through virtio-net. |

No stable release exists yet. Security fixes will be applied to the current
development line.

## Reporting a vulnerability

Do not open a public issue for a suspected vulnerability. Report it privately to
the maintainers (Thrytes) with:

- affected version/commit,
- host platform and hypervisor,
- a minimal reproduction (guest image, register state, command line),
- impact assessment (host escape, denial of service, information disclosure),
- whether a fix is already known.

The maintainers will acknowledge the report, investigate, and coordinate a fix
and disclosure timeline. A public security contact and advisory process will be
published before the first release; until then use the private channel provided
by Thrytes to the development team.

## Threat model

In scope:

- **Guest -> host breakout.** The guest is untrusted. All exits, register
  values, instruction bytes, guest addresses and lengths are attacker-controlled
  and must be validated. Boot images (Linux bzImage, Android boot/vendor_boot),
  initramfs contents and Android disk images (sparse, GPT, `super`/liblp) are
  untrusted input: parsers use checked arithmetic, bounds-check every slice and
  enforce entry/size limits (`remu-boot`, `remu-storage`). ACPI
  tables are also guest input: the kernel treats them as firmware data, and the
  emulator's PM block validates every port and access width.
- **Guest -> other guest.** Multiple emulator instances must not share guest
  memory, snapshots or device state.
- **Host -> guest denial of service.** A malformed guest must produce structured
  errors, not panics or hangs (bounded exit budgets, bounded buffers).
- **Local attacker -> emulator process.** The IPC service (future) must
  authenticate and authorize clients and must never deserialize into unsafe
  state.
- **Privilege handling.** The emulator must not silently request administrator
  rights or change host settings.
- **Guest -> host network.** The guest network stack is untrusted. Virtio-net
  descriptors, Ethernet frames, IP lengths, checksums, fragments and transport
  headers are validated and bounded. Guest-initiated destinations are filtered
  by the default-deny IPv4 policy, and no inbound guest port is exposed.

Out of scope for the current phase:

- Malicious host administrators (they already control the hypervisor).
- Side-channel attacks between tenants on shared hardware (documented for later
  mitigation).
- Physical access attacks.
- Vulnerabilities inside Microsoft's hypervisor or `windows` crate - report
  those upstream, though we will document mitigations on our side.

## Security design

1. **Least privilege.** The emulator only reads host capabilities. It never
   enables Windows features, changes firmware settings or elevates itself.
   WHPX partition creation may require running as an administrator or in the
   Hyper-V Administrators group; this is a deployment decision, documented, not
   silently requested.
2. **Validate everything from the guest.** Lengths are bounds-checked and
   clamped; GPA ranges are checked against owned mappings; no guest value is
   used as an unchecked pointer offset.
3. **Bounded resources.** Fixed-size instruction buffers, bounded exit counts
   (`step_limit`), one vCPU per VM in Phase 1, and no unbounded background
   threads.
4. **Structured errors, no panics on input.** The library returns
   `remu_core::Error`; panics are reserved for programmer errors and are absent
   from guest-controlled paths.
5. **Minimal `unsafe`.** Every block has a `SAFETY` comment stating its
   invariant; `unsafe_op_in_unsafe_fn` is denied workspace-wide. See
   `ARCHITECTURE.md` section 13.
6. **Memory isolation.** Guest RAM is host memory owned by the VM and mapped
   into the partition by WHPX; the guest cannot address host memory outside its
   second-level translation tables.
7. **Cleanup.** Partition deletion is guaranteed by `Drop` and verified by
   `shutdown()`; a leaked handle would keep host resources alive after exit.
8. **No secrets.** Guest images, credentials and tokens are not stored in the
   repository. Logs must not contain host credentials.
9. **Dependency hygiene.** Dependencies are evaluated for license and
   maintenance in `DEPENDENCIES.md`; no Android Emulator/QEMU code is used.
10. **Network isolation by default.** Outbound user-mode IPv4 networking uses
    one event-driven worker, bounded frame queues (`256` frames and `512 KiB` per
    direction), bounded TCP/UDP flow counts (default `32` each, range `1..=64`),
    and validated guest packets. Loopback, private, link-local, multicast,
    broadcast and other non-public destinations are blocked unless explicitly
    allowed. Inbound guest exposure is off. No host driver, firewall rule or
    administrator right is added.

## Known limitations (Phase 4)

- Only one vCPU, driven on the caller's thread; no SMP guest yet.
- Virtio-gpu guest input is untrusted and validated (command lengths, resource
  ids, backing windows, rectangles, checked aggregate 256 MiB budget), but the
  host framebuffer backend is headless; Android EGL/GLES/gralloc is not
  implemented and the Android guest graphics path is untested.
- The Android bring-up uses Google SDK system images locally for testing; they
  are not redistributed. The images are proprietary (Play Store flavour) or
  AOSP `default` builds, and the AOSP flavour is the intended final target.
- Bring-up never bypasses SELinux, AVB, dm-verity, APEX signature verification
  or metadata encryption to claim a successful boot. A temporary diagnostic
  run mounted `/data` as a plain ext4 only to prove where the boot stops; it
  used a throw-away copy of the images, is not a supported configuration and
  was not reported as a successful boot.
- The bring-up helper in `guest/android/tools/` is a temporary diagnostic
  (ptrace wrapper and image inspector). The final boot path does not depend on
  it; it is removed from the production path once bring-up is done.
- Host memory access (`read_memory`/`write_memory`) is only safe while no vCPU
  runs concurrently; the current single-threaded design enforces this by
  convention, not by the type system.
- No sandbox beyond the normal process boundary and WHPX.
- The IPC protocol and its authentication are not implemented yet.
- WHPX partition creation in one process is serialized in tests because of a
  platform quirk; the production model is one emulator process per device.

## Hardening roadmap

- Establish a fuzzing target for the boot image parser and device models
  (Phase 2+).
- Add `cargo-audit`/`cargo-deny` to CI once networking policy allows.
- Define IPC authentication (named pipe ACLs, per-user instances).
- Document the vCPU threading memory model before enabling multi-threaded
  execution.
- Add a security review checklist to the release process.

## Phase 7 network boundary

- **Safe defaults.** `remu start` enables user-mode IPv4 networking, but guest
  access to host-local services is blocked by default. `--net-host-loopback`
  is an explicit opt-in that maps guest connections to gateway `10.0.2.2:port`
  onto host `127.0.0.1:port`. Use it only with trusted guest code and test
  servers. Host-to-guest port forwarding is deferred; no inbound guest port is
  published by default.
- **No bypasses.** SELinux stays `Enforcing`, userdata stays encrypted
  (`ro.crypto.state=encrypted`, `ro.crypto.type=file`), AVB/boot properties are
  unchanged from the existing userdebug baseline, ADB authentication stays
  `ro.adb.secure=1`, and HTTPS certificate validation is performed by Android
  and is not bypassed or faked. ConnectivityManager validation is real Android
  validation, not a fabricated property.
- **Packet and resource validation.** Virtio-net checks feature negotiation,
  queue indices, descriptor chains, buffer lengths, Ethernet/IP/TCP/UDP lengths
  and checksums. Malformed or fragmented packets are rejected and counted.
  Queue memory, concurrent TCP connections and UDP flows are bounded; TCP proxy
  ports are bounded to the ephemeral range; host sockets are non-blocking and
  use event readiness, not a thread per connection or busy polling.
- **DNS and ICMP.** DNS is forwarded as UDP to the configured upstream servers
  (`8.8.8.8,1.1.1.1` by default, override with `--net-dns`). ICMP echo is
  answered only for the virtual gateway `10.0.2.2`; external ICMP echo is not
  forwarded. IPv6 is not implemented beyond kernel link-local addresses.
- **Windows host.** Networking uses ordinary user-mode sockets on the existing
  Windows network connection. It does not install a driver, request elevation,
  change Windows Firewall settings or add telemetry. `remu-net` is a separate
  crate and worker thread; ADB remains on its own virtio-vsock bridge.
- **Offline operation.** `--no-net` (or omitting `--net` for generic
  `remu boot`) attaches no virtio-net device and keeps ADB independent. The
  guest still boots with SELinux enforcing and encrypted userdata.

## Phase 6 debugging boundary

`remu start` enables a single local IPv4 loopback listener. Generic `boot`
requires explicit `--adb-port`. Local processes can reach this port. Keep the
guest authorization prompt and verify the host key fingerprint. The prepared
userdebug ramdisk explicitly sets `ro.adb.secure=1`. The bridge checks for an
initial AUTH message and rejects a direct CNXN greeting. This check does not
verify signatures. Android and platform-tools perform authentication.
Do not publish this port or rely on a local port as proof of guest identity.
Keep SELinux enforcing and protect the host ADB private key. Target commands
by serial. The test fixture and its disposable signing key are for local tests
only. Do not distribute the debug APK, writable images or keys.

## Phase 8C–8E security verification (2026-12-24)

All Phase 8C–8E live verification runs preserved SELinux `Enforcing`,
`dm-default-key` + `fscrypt` encrypted `/data`, `ro.adb.secure=1`, and
exclusive disk locking after teardown. Forced or disconnected-ADB shutdowns
are reported honestly (`FAILED / FORCED` or `TIMED OUT / FORCED`) rather than
masquerading as synced exits. No security checks were weakened or bypassed.

## Gfxstream diagnostic and future guest boundary (10E.2B)

Only supply an absolute path on a trusted local drive with operator-controlled
ancestors. The worker canonicalizes the filename, denies write/delete sharing
during verification and load, checks fixed length and pinned SHA-256, and
uses System32-only dependency search. No PATH or current-directory fallback.
Protect parent directories against replacement and control Vulkan layers,
driver installation and the launch environment. The worker contains crashes
and process-global state. It runs with the caller’s privileges and provides
no security sandbox. Its process timeout is 30 s, fence deadline 3 s. Inputs
are fixed to one context, one live resource at a time, 16 KiB of pixel
backing, a 4 KiB ring, one four-byte opcode and one fence. Native driver
allocations are additional and measured separately.

Before accepting guest work enforce negotiated commands, checked lengths,
offsets, strides, plane bounds, formats, flags, context ownership, unique IDs,
descriptor direction, GPA ranges and explicit per-VM quotas. Snapshot command
bytes before validation. Pin backing through completion, prohibit stale
mappings and raw guest host handles, forbid executable mappings and reject
overlap with RAM or MMIO. Use generation-tagged bounded completions, drain
or cancel on reset and revoke GPA access before unmap/unref. Exercise malformed
chains, partial failures, timeouts and reset races before feature advertisement.
Retain SELinux, authenticated ADB and encrypted userdata. Proposed initial
limits and staged compatibility checks are in GPU_ACCELERATION_HANDOFF.md §19.

## 10E.2C development renderer boundary

The fixed standalone checks precede a separate synthetic controlq test.
The private queue uses eight descriptors, disjoint request, response and
backing ranges and a 128 KiB RAM window for texture data. It rejects invalid
direction, unknown flags, overlapping writable descriptors and undersized
response headers before mutation. The shared queue parser still bounds input
to 256 KiB. Exact wire lengths and at most 256 backing entries are required.
Check the entire scatter/gather list, arithmetic, DMA ranges and offsets before
transfer. Readback requires a successful full upload, preventing disclosure
of uninitialized native pixels. No guest pointer, debug string, command stream
or OS handle reaches native code. Context attachment is exclusive.

Limits are 16 live contexts, 64 live textures, 2048 per dimension, one reusable
16 MiB maximum staging buffer, 64 MiB cumulative requested texture storage
and 1,024 host ID allocations per worker. Native driver overhead is additional.
Reset never recycles the latter two budgets. Failure to complete a global
fence blocks used publication and poisons the session across reset. Keep the
DLL loaded until worker exit. These controls do not establish safe operation
on arbitrary VM memory. Before enabling it, pin and revalidate RAM mappings,
protect queues from DMA aliasing, bind completions to generations and quiesce
vCPUs and ASG consumers before revoking shared memory. See the handoff §20.

## 10E.2C.3 diagnostic boundary

Only the fixed WHPX probe may write the native ASG allocation. Validating
a descriptor once cannot protect an asynchronous decoder from later
guest writes. Never connect arbitrary guest memory to this consumer.
Host pages are initialized before first exposure. Validate page alignment,
full extent, map_info CACHED, resource identity and disjoint GPA ranges
before mapping. Keep backing on failed revocation. The worker becomes
terminal and tears down the partition before the renderer. No address
from another process is accepted. No normal guest gets SHM region 1.

Textures and blobs share the 64 live resource and 64 MiB cumulative
budgets. Blobs are capped at 16 MiB each. Guest entries remain validated
lab DMA metadata. No handle export, native guest import or arbitrary
SUBMIT_3D is accepted. Reject stale generation/context/ring callbacks.
A missing fence poisons the worker after three seconds. The 30 s process
watchdog remains the outer bound for native hangs. See section 21 of
GPU_ACCELERATION_HANDOFF.md for risks before guest integration.

## Live graphics boundary in Phase 10E.2E.2

The opt-in gfxstream build runs native code and a real guest-writable
ASG ring in the VM process. The C.3 fixed-producer boundary describes
the historical diagnostic only. Use a trusted image and the pinned DLL.
Treat this larger native decode surface as experimental. Native renderer
reinitialization and untrusted guest isolation remain unresolved.

The live path clears entire native ColorBuffers before publication and
checks native transfer results. Context attachment count and generic
submissions grant no initialization state. Failed clears are unreferenced.
Failed uploads block later scanout and guest reads until a successful
upload. Direct guest ColorBuffer identifiers are quarantined for the
session including reset, since native retirement may be deferred. A
completed copy fence does not establish that future ASG work has already
been issued. Retain the producer's acquire/release dependencies and
renderer timeline synchronization. See GPU_ACCELERATION_HANDOFF.md
section 34 for code references, validation and remaining boundaries.

Live context exit does not transfer ownership of its ASG ring to a
recycled context ID. Native detach retains the backing needed by cleanup.
Existing GEM mappings stay charged and pinned through guest unmap/unref
or reset. No new mapping after creator exit. These rules supersede the
diagnostic-only retirement sequence for the opt-in Android path.

## Phase 10E.2E.3 | Graphics lifetime checks

Software GEM attachment requires an existing context and a live
software resource. Duplicate opens at the protocol level, unmatched
detaches, stale IDs and cross-class collisions fail. Software IDs never
reach native attachment functions. Fenced commands check available
pending capacity before mutating resources. Cancellation removes the
matching timeline keys. A late callback cannot authorize a replacement
context, publish a failed operation or release a mapping.

Keep the three-second deadline and fail closed on missing completion.
Retain checked WHPX revocation before native unmap, backing retention
for asynchronous ASG cleanup and the ColorBuffer quarantine. The DLL
stays pinned through process exit. No thread termination or cleanup
based on sampled inactivity. Optional GPU lifecycle diagnostics log
numeric IDs and counts without guest debug names, pixel data or raw
commands. Use only with the existing opt-in trusted development setup.
Guest Thread HAL failures are independent and remain unmodified.

Live region 1 now ends at 0xde000000 exclusive to allow fragmented
offsets in the reserved MMIO hole. This raises the live address-space
ceiling from 64 to 96 MiB. Only validated mappings are accessible.
Keep 4 KiB alignment, checked ends and overlap rejection, RW/NX,
16 MiB per blob, 256 live 3D resources and 256 MiB combined requests.
Isolated lab bounds and software feature negotiation stay unchanged.
The slow QSRI path reads only aligned fixed ASG counters inside a
published live mapping. The owner check uses the native context ID.
Diagnostic labels come from a fixed allowlist and have no authority.

## 10E.3B | WHPX worker safety

The backend accepts 1, 2 or 4 VPs. Android stays on one. A diagnostic
worker group holds exclusive VM access until every thread has joined.
It rejects outstanding partition references and VMs that issued an
external aperture. Multi-VP partitions cannot issue live GPU apertures.
The owner may read or change mapped RAM only outside the worker scope.
Guest code alone shares the mapped bytes during concurrent execution.

The native processor, register access and emulator pointer stay on their
creating thread. No unsafe Send or Sync implementation is needed. The
partition lifecycle lock protects slot reservation, deletion and indexed
cancellation against ID reuse. It is never held while executing guest code.
Command and reply queues have capacity one. On timeout, stop or unwind,
retain all mappings while cancelling and joining. A native call that fails
to return may stall teardown. Never reclaim live mappings to meet a timer.
This diagnostic boundary does not authorize concurrent virtio DMA, external
renderer memory or independent host access during a run.

## 10E.3C | 27 December 2026 | SMP boot boundary

Require an exclusive xAPIC partition and validate the initial APIC IDs,
BSP bit and startup suspension. Activity is read-only. Reject live gfxstream
with multiple VPs. Never issue a shared GPU aperture to a running group.
Partition execution takes shared access during WHPX runs and exclusive
access for GPA mapping changes, including external memory. This lock does
not protect RAM contents. Host RAM and device operations require all run
replies and stay on the owning thread. Workers get no device or RAM pointer.

Bound channels to one outstanding command per VP and N replies. Cancel
without holding a mapping writer or requiring device locks. Drain pending
runs and join before releasing VP owners or memory. A stuck native call
can delay teardown. A cancellation request alone never proves quiescence.
Validate unmasked IOAPIC routes before injection and consume only on
success. Guest timing remains experimental. Keep ADB authentication,
SELinux, encrypted storage and guest clock checks enabled.

## Guest page ownership | 10E.4B | 27 December 2026

Only the isolated WHPX test owner can select its synthetic RW pages. No CLI, Android request, idle statistic or guest free list authorizes decommit. The lab excludes boot memory, MMIO and the GPU aperture. A hole denies the entire host transfer, including any valid prefix. A guest access produces a WHPX memory exit. Recommit must zero the entire range before mapping with the original non-executable permissions.

Workers are gone before unmap and the lab has no devices or outstanding DMA. Ambiguous errors block all subsequent use. Delete the partition before releasing the reservation. If deletion cannot be proven, quarantine the backing until process exit. Live use remains blocked pending trusted guest cooperation, validation of untrusted PFNs, revocation of all access paths, persistent DMA pins, reset generations and safe completion ordering. See [the diagnostic evidence](MEMORY_OPTIMIZATION_HANDOFF.md).

## Balloon PFNs | 10E.4C.1 | 27 December 2026

The test-only device accepts only synthetic PFNs 16 through 527. The first 64 KiB hold transport data. Neither a PFN nor the guest's actual count authorizes revocation of DMA or physical release. A malformed chain, duplicate transition, failed backend transaction or ambiguous used publication stops queue processing and requests reset. Failed cleanup retains the ownership record and rejects renegotiation.

No live module loading or Android exposure. The packaged 6.18.32 module is outside the current 6.12.123 build. Preserve module checks, image integrity and SELinux. Validate driver origin, guest claims, host leases and completion order before any live release.

## Guarded copy boundary | 10E.4C.2 | 27 December 2026

Android RAM remains fully backed. The only gate installer and native balloon backend are WHPX tests. The optional `balloon-lab` feature exposes a synthetic candidate callback without mapping authority. Guest PFNs cannot select production RAM. Checked copies reject overflow, partial holes, busy transitions and poisoned locks before dereference. Only the private diagnostic controller may change backing. Uncertain native outcomes keep its worker admission closed until teardown.

A successful synchronous copy grants no future access. Pending network chains, sound completions, retained GPU backing, deferred writes and ring addresses must acquire durable protection or be invalidated before live use. Cross-device aliases must be covered even if the balloon queue itself is pinned. Never pass the diagnostic bitmap directly to a live decommit routine. See [the safety audit](MEMORY_OPTIMIZATION_HANDOFF.md).

## Durable DMA pinning | 10E.4C.2A | 27 December 2026

`remu-core::dma` enforces bounded (`DEFAULT_MAX_PINS = 1024`), overflow-checked, 4 KiB-granule page pinning via unique monotonic `u64` RAII tokens (`DmaPin`) and exclusive `ReclaimGuard` reservations. Overlapping reclaim and pin transitions are mutually exclusive. `VirtioSound` (`PendingTx`/`PendingRx`) and `VirtioGpu` (`lab::Deferred`) hold `DmaPin` tokens through completion, error, reset, or drop. Remaining unpinned retained paths (`net.rs::pending_chain`, `VirtQueue` rings, `remu-gpu::protocol::Backing`) plus machine-level fallible quiescence, sparse-memory fault handling, and fallible teardown remain mandatory gates before live Android reclamation may be enabled.

## Fail-closed DMA, fault & teardown barriers | 10E.4C.2B | 27 December 2026

All identified retained guest-address paths (`VirtQueue` rings, `net.rs::pending_chain`, `VirtioGpu` 2D backing, `VirtioSound` TX/RX, and `VirtioGpu` deferred responses) now fail closed when durable pins cannot be acquired. `ExitReason::MemoryAccess` classifies `ReclaimedRam` and `TransitionalRam` before ordinary MMIO dispatch, preventing reclaimed memory from being misinterpreted as device MMIO, zero-filled, or auto-restored. `Group::try_quiesce()` enforces a 2-second deadline and permanently blocks further execution on timeout or worker disconnect. Live Android reclamation remains disabled pending the separate `CONFIG_VIRTIO_BALLOON=y` kernel candidate in Phase 10E.4C.3.

## Reclaimable WHPX boundary | 10E.4C.3A | 27 December 2026

`WhpxVm::reclaim_pages()` and `restore_pages()` enforce `dma.try_begin_reclaim()` before `acquire_exclusive_execution()` and `PageGate::transition()`, preventing any active DMA pin, host copy, or running vCPU from racing unmap/decommit or recommit/remap. Restored pages are checked for exact address match and explicitly zeroed before remapping with their original permissions. `VirtioBalloon<B>` rejects reserved/out-of-range/duplicate PFNs, advertises only `VIRTIO_F_VERSION_1 | VIRTIO_BALLOON_F_MUST_TELL_HOST`, and rolls back partial multi-run inflations. Live Android exposure remains disabled until the compatible Linux 6.12.123 kernel candidate is built and qualified.

## Opt-in live ballooning | 10E.4C.3B | 27 December 2026

Experimental Android ballooning requires both the separate `CONFIG_VIRTIO_BALLOON=y` kernel candidate (`target/balloon-kernel-candidate/bzImage`, identical security config to `guest/android/kernel.config` — SELinux `Enforcing`, `encrypted` userdata, authenticated ADB preserved) and the explicit `--balloon` flag (which forces `reclaimable_ram = true` and active `DmaRegistry` pinning). Inflation failures on pinned pages leave those pages backed in RAM (`skipped_dma`), while deflation must restore zeroed backing with original permissions before any vCPU resumes. Ordinary default launches remain dense and un-reclaimed.

## Untrusted telemetry handling | 10E.4D | 27 December 2026

Guest `stats_vq` entries are parsed via fixed-size packed 10-byte chunks (`as_chunks::<10>()`), ignoring unknown tags and rejecting inconsistent snapshots (`mem_total == 0`, missing `AVAIL`, or `avail/free > total`). Missing, invalid, or stale telemetry blocks all further inflation and conservatively deflates when age exceeds `2 * stats_max_age`. No automatic policy runs unless `--balloon-auto` is explicitly requested.
