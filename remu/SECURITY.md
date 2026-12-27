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
