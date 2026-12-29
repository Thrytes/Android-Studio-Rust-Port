# REMU graphics architecture

**Current as of 10E.2E.2.** The default build runs Android on software-2d.
The explicit Windows gfxstream path runs ANGLE over host Vulkan.
See the final section and GPU_ACCELERATION_HANDOFF.md section 34.
Earlier compatibility assessments describe their original milestones.

Historical status (10E.2C.3). Android 17 boots using software rendering. The
feature-gated renderer runs an isolated VirtioGpu split control queue. See the last section.

Original Linux milestone. 2D virtio-gpu is implemented (`remu-gpu` + `remu-virtio::gpu`) and
verified end to end with a real Linux 6.12 guest: the guest creates a 1024x768
framebuffer, sets scanout, transfers and flushes it twice, and the host verifies
exact pixels. The Android graphics compatibility assessment is complete and the
selected approach is recorded in section 12. Full Android graphics
(EGL/GLES/gralloc) is not implemented yet, so Android boot is not complete.

## 1. What the existing images actually require (measured)

From the AOSP API 34 x86-64 image (`system-images;android-34;default;x86_64`),
read through the serial shell on REMU:

| Item | Value |
| --- | --- |
| Gralloc HAL | `/vendor/lib64/hw/gralloc.default.so` |
| EGL/GLES drivers | `/vendor/lib64/egl/libEGL_emulation.so`, `libGLESv2_emulation.so`, `libGLESv1_CM_emulation.so` (plus ANGLE variants) |
| Properties | `ro.hardware.egl=emulation`, `ro.hardware.gralloc=ranchu`, `debug.hwui.renderer=opengl` |
| Guest graphics devices | none (no DRM/GPU node; the kernel has no virtio-gpu device from REMU) |

The same structure exists in the Android 17 SDK image. The EGL "emulation"
driver is the goldfish/ranchu GLES emulation, which on the official emulator
talks to the host renderer (gfxstream/SwiftShader) through the emulator's
transport. SurfaceFlinger aborts on REMU with
`no suitable EGLConfig found, giving up`.

Zygote is *not* independently broken: stopping SurfaceFlinger as root keeps
`init.svc.zygote` at `running` for the whole observation window, and the
restarts coincide with SurfaceFlinger's `onrestart` actions. Disabling GL
preload alone did not help, because the restarts come from SurfaceFlinger.
Graphics is therefore the confirmed framework blocker.

## 2. Candidate host graphics stacks

| Component | License | Windows x86-64 | Notes |
| --- | --- | --- | --- |
| Rutabaga GFX (`rutabaga_gfx`) | Apache-2.0/BSD-3 | builds, but backends are the question | crosvm's Rust graphics abstraction; clean fit for a Rust VMM |
| Gfxstream (`gfxstream`) | Apache-2.0 | partial (host GL via ANGLE on Windows) | used by the Android emulator and cuttlefish; large C++ codebase |
| Virglrenderer | MIT | no upstream Windows support | Mesa virgl guest + host renderer |
| Virtio-GPU (device) | Linux/AOSP, BSD-3 in Rust implementations | device side is portable | standardized guest interface (`virtio_gpu.ko`, minigbm) |
| Goldfish/Ranchu transport | Apache-2.0 (AOSP goldfish HALs) | tied to the emulator's pipe | what the current image expects |
| Mesa (llvmpipe) | MIT | builds with MSVC but not a supported configuration | software GL/EGL on the host |
| SwiftShader | Apache-2.0 | yes (Vulkan/GLES software implementation) | mature software renderer |
| ANGLE | BSD-3 | yes (GLES on D3D11) | hardware path on Windows |

## 3. Two principal architectures

### A. Support the existing Ranchu image

Implement the goldfish pipe transport plus a host GLES/EGL emulation layer
that the image's `libEGL_emulation.so` can use, with SwiftShader or ANGLE as
the renderer.

- Pro: works with the image that already boots to the framework on REMU.
- Con: the goldfish transport is emulator-specific, undocumented outside the
  emulator sources, and would tie REMU to one image family. It also needs a
  full GLES emulation layer (hundreds of entry points) plus gralloc buffers.

### B. Standardize on Virtio-GPU

Implement virtio-gpu in Rust (2D now, 3D later through a pluggable backend such
as `rutabaga_gfx`), and use an AOSP guest configured for virtio-gpu.

- Pro: standardized, documented interface; the device side is portable and
  testable in Rust; aligns with crosvm; reusable for application testing.
- Con: the currently installed images are built for ranchu/goldfish, so a
  different AOSP guest product would be required for Android to use it.

### Decision

**Virtio-GPU is the selected architecture.** It keeps REMU's engine
predominantly Rust, has a documented guest contract, is testable without a
guest, and does not depend on the emulator's private transport. The Ranchu
approach is rejected as the primary architecture (image-locked and much larger
surface), but the existing images remain supported for non-graphics boot work.

The guest image question is separate: the ranchu images will not use a
virtio-gpu device. A virtio-gpu-enabled AOSP guest is required for Android on
this path; that is a guest-image decision documented in
`EMULATOR_PROGRESS.md`.

## 4. Implemented 2D device (verified)

`crates/remu-gpu` implements the host-facing part of the virtio-gpu control
protocol in safe Rust:

- `Gpu2d::process` parses `virtio_gpu_ctrl_hdr` commands and answers with
  correctly typed responses (display info, 2D resource create/unref, attach and
  detach backing, set scanout, transfer to host, flush).
- Guest memory is accessed through the `GuestMemory` trait, so the device is
  independent of the virtqueue/MMIO transport.
- Virtual display state is independent of guest resources: `DisplayPanel`
  (1024x768 connected by default) supplies GET_DISPLAY_INFO, while `Scanout`
  stores the active resource id, rectangle and enabled state. GET_DISPLAY_INFO
  returns the 408-byte Linux 6.12 layout (header + one display + 16 connectors).
- `HostDisplay` is the backend boundary. `FramebufferDisplay` / `FramebufferHandle`
  keep the exact pixels and statistics for verification; `RecordingDisplay`
  retains lightweight statistics without pixel storage; `TestDisplay` is the
  simple headless backend.
- `Limits` bounds per-resource size, resource count, dimensions and the
  aggregate graphics budget (`max_total_bytes`, default 256 MiB). Accounting is
  checked, released on resource destruction, cleared on reset and not leaked by
  failed allocations.
- `remu-gpu` has 20 tests covering: display info, transfer+flush publishing
  exact pixels, partial transfers/flushes and offset scanout rectangles,
  invalid resource ids, oversized resources, truncated commands, backing
  outside guest memory, unsupported 3D commands, fence/flag echoing, budget and
  reset behavior.
- `remu-virtio::gpu::VirtioGpu` implements the `VirtioDevice` trait (control and
  cursor queues, bounded request assembly, response write-back, config space,
  reset). Malformed guest requests produce protocol errors or mark the device
  for reset; they do not terminate the VM. The SHM region registers answer
  "no region".
- `remu boot --gpu` wires the device through the existing virtio-mmio transport
  and prints a `gpu` summary line with panel, scanout, flush, pixel and memory
  statistics.

Real Linux guest proof (2026-12-23): with the Linux 6.12 fixture
(`CONFIG_DRM_VIRTIO_GPU=y`, fbdev emulation, no fbcon), the guest reports
`REMU_GPU_INFO 1024x768 bpp=32`, sets the mode (`REMU_GPU_MODESET`), restores
fbdev scanout by opening/closing `/dev/dri/card0` once (`REMU_GPU_KMS`), writes a
new pixel pattern and calls `pwrite` to trigger fbdev damage (`REMU_GPU_COMMIT`).
The host observes 16 control commands with 0 errors, 1 resource (3,145,728
bytes), scanout resource 2 enabled at 1024x768+0+0, 5 flushes and 3,932,160
flushed pixels. The automated test `linux_gpu_boot_renders_guest_pattern`
asserts repeated flushes and exact pass-1 pixels, including `(0,0)=0xff00ff00`,
`(1,0)=0xff00ff01`, `(0,1)=0xff01ff00`, `(500,300)=0xff2cfff4` and
`(1023,767)=0xffffffff`. This proves real guest-generated pixels reach the host;
it does not imply Android graphics support.

## 5. Rust modules

```text
crates/remu-gpu/
â”œâ”€â”€ src/lib.rs        crate documentation and exports
â”œâ”€â”€ src/protocol.rs   virtio-gpu control commands, resources, transfer/flush
â””â”€â”€ src/backend.rs    HostDisplay boundary, Limits, DisplayPanel, Rect, Scanout,
                     FramebufferDisplay, RecordingDisplay, TestDisplay
crates/remu-virtio/
â””â”€â”€ src/gpu.rs        VirtioGpu (virtio-mmio transport glue, queues, reset)
```

Next modules (milestones): a window/presenter backend, external framebuffer
access, and a 3D backend adapter.

## 6. Guest compatibility requirements

- Kernel: `CONFIG_DRM_VIRTIO_GPU` (guest Android kernel), plus
  `CONFIG_DRM` and framebuffer emulation.
- Android: a product built for virtio-gpu (`aosp_*` products with
  `BOARD_USES_VIRTIO_GPU`, or cuttlefish-style images), minigbm `virtio_gpu`
  gralloc, Mesa virgl/ANGLE guest drivers for GLES.
- The currently installed ranchu images need the goldfish stack instead and are
  not expected to use virtio-gpu.

## 7. Implementation milestones

1. **Done**: 2D protocol processor with panel/scanout separation, bounded
   aggregate accounting and unit tests.
2. **Done**: `remu-virtio::gpu::VirtioGpu` implementing `VirtioDevice` (control
   and cursor queues, bounded request assembly, response write-back, config
   space, reset), registered through the existing virtio-mmio transport.
3. **Done**: device wired into `Platform`/`BootConfig` (`remu boot --gpu`),
   with a headless `FramebufferDisplay` that records exact pixels and a
   `RecordingDisplay` that records only statistics.
4. **Done**: Linux guest proof. The Linux fixture (`CONFIG_DRM_VIRTIO_GPU`,
   fbdev emulation, no fbcon) initializes DRM/fbdev, shows a connected
   1024x768 panel, sets the mode, transfers and flushes two pixel-pattern
   passes, and the host verifies exact pixels in the automated guest graphics
   integration test. Host diagnostics also show correct SET_SCANOUT,
   TRANSFER_TO_HOST_2D and RESOURCE_FLUSH handling with 0 errors.
5. **Open**: Android proof with a virtio-gpu-enabled AOSP guest (see section 11).
6. **Open**: 3D backend (`rutabaga_gfx` with virglrenderer/gfxstream) behind
   `HostDisplay`, evaluated for Windows.

## 8. Security considerations

- Guest input is untrusted: command lengths, resource ids, backing windows and
  rectangles are validated; allocations are bounded by `Limits`
  (resource count, bytes, width/height).
- No `unsafe` code in `remu-gpu`; a future 3D adapter must wrap native
  libraries in safe abstractions with documented safety invariants.
- The host display backend owns the framebuffer; the guest never receives host
  pointers.
- SELinux enforcement, encrypted userdata, APEX verification and dm-verity are
  untouched by the graphics path.

## 9. Resource efficiency

- The 2D path copies only flushed rectangles, not whole resources.
- Resource memory is bounded by `Limits` (default 64 MiB per resource, 64
  resources, 4096x4096, aggregate 256 MiB).
- No background threads and no polling: the device is driven by guest
  virtqueue notifications.
- The headless state backend keeps a 3 MiB framebuffer for a 1024x768 scanout;
  the retained resource backing is 3 MiB. Measured release-boot overhead with
  the GPU path is about +9 to +12 MiB peak working set versus the default boot
  (41.6-44.6 MiB vs 32.3-32.4 MiB), both with 5 threads. See
  `EMULATOR_PROGRESS.md` section 9.

## 10. Remaining blockers

- No virtio-gpu-enabled Android guest image is installed; the ranchu images
  need the goldfish stack (architecture A), which is rejected as primary.
- Android's EGL/GLES stack needs either a compatible guest-side software
  renderer (selected first milestone, section 12) or a host 3D backend
  (virgl/gfxstream, later acceleration); Windows host support for those host
  renderers is the main open technical question.
- Android boot completion is not achieved: SurfaceFlinger aborts with
  `no suitable EGLConfig found`, and zygote restarts without graphics.
- The Linux 2D guest proof is complete. Android 3D/EGL/GLES/gralloc integration
  has not started and is not implied by the Linux 2D result.

## 11. Android compatibility requirements (not implemented)

This section records the baseline Android graphics requirements. The detailed
local inspection, approach comparison and selected implementation plan are in
section 12. None of the Android graphics work below is implemented, and none of
it should be inferred from the verified Linux 2D guest path.

### Kernel support

- The Android guest kernel must enable `CONFIG_DRM`, `CONFIG_DRM_VIRTIO_GPU`
  and the related virtio-gpu KMS support. The current Android kernel config
  (`guest/android/kernel.config`) has `CONFIG_DRM=y` but
  `# CONFIG_DRM_VIRTIO_GPU is not set` and `# CONFIG_DRM_FBDEV_EMULATION is not
  set`; `guest/android/build-kernel.sh` does not enable them yet. The Linux
  test fixture enables `CONFIG_DRM_VIRTIO_GPU=y` and fbdev emulation, which is
  why it can use the device now.
- Enabling the options is a small, justified kernel change, but it is not
  useful without a matching Android userspace graphics stack; the kernel was
  not rebuilt during the Linux 2D milestone.

### Android graphics HALs, EGL/GLES and gralloc

- The installed ranchu/goldfish images expect the goldfish transport:
  `/vendor/lib64/hw/gralloc.default.so` (gralloc ranchu/default),
  `/vendor/lib64/egl/libEGL_emulation.so` and `libGLESv2_emulation.so`, with
  `ro.hardware.egl=emulation`, `ro.hardware.gralloc=ranchu` and
  `debug.hwui.renderer=opengl`. Those drivers use the emulator pipe, not
  virtio-gpu.
- A virtio-gpu Android product needs a virtio-gpu-compatible gralloc (minigbm
  `virtio_gpu` backend or a cuttlefish-style HAL), a matching EGL/GLES driver
  (Mesa virgl or ANGLE guest stack, as used by cuttlefish-style products), and
  SurfaceFlinger configured to use them. Merely enabling the kernel driver
  leaves SurfaceFlinger without an EGLConfig.
- The current images must either be replaced by a virtio-gpu-enabled AOSP
  product or adapted with an explicit, documented HAL/gralloc/EGL stack. No new
  Android image or AOSP build was downloaded or started for this milestone.

### Windows-compatible 3D backend options

- ANGLE (BSD-3-Clause) over D3D11 is the most practical Windows hardware path,
  but requires a guest EGL/GLES integration path and GLES command translation.
- SwiftShader (Apache-2.0) is a mature software Vulkan/GLES renderer that can
  run on Windows, with a CPU cost.
- `gfxstream` (Apache-2.0) has partial Windows host GL support through ANGLE but
  is a large C++ codebase; integrating it moves away from the native-Rust goal.
- `virglrenderer` (MIT) has no upstream Windows support; `rutabaga_gfx` alone
  is only a command frontend and still needs a renderer backend.
- The renderer choice affects license notices and packaging; any adopted
  non-Rust renderer must be added to `DEPENDENCIES.md` and
  `THIRD_PARTY_NOTICES.md`.

### Remaining risks

- Android framework graphics requires 3D/EGL/GLES/gralloc, not only the 2D
  control plane verified on Linux. Completing Linux 2D does not complete Android
  graphics or Android boot.
- The ranchu images currently used for boot bring-up are built for the goldfish
  stack; switching guest images also reopens the Android boot/kernel verification
  path.
- Windows host 3D support, performance and packaging are unresolved; software
  rendering may be too slow for a usable Android UI.
- No Android boot completion (`sys.boot_completed=1`) has been achieved yet.

## 12. Phase 4 Android graphics assessment and selected architecture (2026-12-23)

### 12.1 Local guest image and kernel inspection

Installed images found locally:

- `guest/android/images/aosp-34`: AOSP API 34 `default` x86_64 ranchu image
  (`sdk_phone64_x86_64/emu64x`, userdebug/test-keys, `ro.product.board=goldfish_x86_64`,
  `ro.kernel.qemu=1`). `system.img` is a GPT disk with `vbmeta` (LBA 2048-4095)
  and `super` (from LBA 4096, five EROFS logical partitions). `vendor.img` is a
  GPT disk with one ext4 partition at LBA 2048.
- The Android 17 Play Store x86_64 SDK image is also installed locally and has
  the same ranchu/goldfish graphics layout.
- No Cuttlefish or other virtio-gpu-enabled Android image is installed locally.

Vendor image evidence (AOSP API 34):

| Item | Observed |
| --- | --- |
| Gralloc allocator | `/vendor/bin/hw/android.hardware.graphics.allocator@3.0-service.ranchu`, `group graphics drmrpc` |
| Gralloc mapper/module | `/vendor/lib64/hw/android.hardware.graphics.mapper@3.0-impl-ranchu.so`, `/vendor/lib64/hw/gralloc.default.so` |
| HWC | `/vendor/bin/hw/android.hardware.graphics.composer3-service.ranchu` (`RanchuHWC`); `hwc3.rc` |
| EGL/GLES | `/vendor/lib64/egl/libEGL_emulation.so`, `libGLESv2_emulation.so`, `libGLESv1_CM_emulation.so`, plus `libEGL_angle.so`, `libGLESv2_angle.so`, `libGLESv1_CM_angle.so` |
| Vulkan | `/vendor/lib64/hw/vulkan.ranchu.so` only; no `vulkan.pastel.so` |
| Properties | `ro.hardware.gralloc=ranchu`, `ro.hardware.vulkan=ranchu`; `init.ranchu.rc` sets `ro.hardware.egl` from `ro.boot.hardwareegl` default `emulation`; `debug.hwui.renderer=opengl` |
| Goldfish dependencies | allocator, mapper, EGL and Vulkan import `goldfish_pipe`/`goldfish_pipe_dprctd`, `goldfish_sync`, `goldfish_address_space`; video codecs also use goldfish |
| DRM nodes | `ueventd.rc` already sets `/dev/dri/card0 0660 system graphics`, `/dev/dri/controlD64 0660 system graphics`, `/dev/dri/renderD128 0666 system graphics` |

The ranchu allocator uses `GoldfishAddressSpaceBlockProvider` and
`GoldfishAddressSpaceHostMemoryAllocator`; the ranchu mapper uses
`GoldfishMapper`; `gralloc.default.so` uses `ashmem_create_region`; the
emulation EGL driver reports `both vsock and goldfish_pipe paths failed` and
`Failed to establish connection with the host`; `vulkan.ranchu.so` uses gfxstream
Vulkan encoders and `HostConnection`. None of these work with a 2D-only
virtio-gpu device.

The ranchu composer binary does contain a DRM backend (`drmModeAddFB2`,
`drmModeAtomicCommit`, `drmPrimeFDToHandle`, `Failed to initialize DRM backend`)
and uses `ro.vendor.hwcomposer.display_finder_mode` to choose displays. It still
first tries the Goldfish primary display and the image is not configured for
DRM display discovery. No `mapper.minigbm.so`, `libminigbm_gralloc.so`,
allocator service for minigbm, `drm_hwcomposer`, or `vulkan.pastel.so` exists in
the vendor image. The system image contains only SELinux file-context strings
for minigbm paths, not the libraries; `libGLESv2_angle.so` references exist in
system binaries, but there is no SwiftShader/Pastel guest Vulkan library.

Kernel configuration evidence (`guest/android/kernel.config`):

| Option | Current value | Requirement / meaning |
| --- | --- | --- |
| `CONFIG_DRM` | `y` | Present |
| `CONFIG_DRM_KMS_HELPER` | `y` | Present |
| `CONFIG_DRM_GEM_SHMEM_HELPER` | `y` | Present |
| `CONFIG_VIRTIO`, `CONFIG_VIRTIO_MMIO`, `CONFIG_VIRTIO_MMIO_CMDLINE_DEVICES` | `y` | Present |
| `CONFIG_DRM_VIRTIO_GPU` | not set | Required for `/dev/dri/card0` and `renderD128` |
| `CONFIG_DRM_VIRTIO_GPU_KMS` | not set | Required for KMS/scanout |
| `CONFIG_DRM_FBDEV_EMULATION` | not set | Not required for HWC/DRM; the Linux fixture used it for fbdev |
| `CONFIG_SYNC_FILE` | `y` | Present (native fences) |
| `CONFIG_UDMABUF` | `y` | Present |
| `CONFIG_DMABUF_HEAPS` | `y` | Framework present |
| `CONFIG_DMABUF_HEAPS_SYSTEM` / `_CMA` | not set | No `/dev/dma_heap/system`; may be needed by media, not by minigbm's DRM path |
| `CONFIG_SW_SYNC` | not set | Software sync device absent |
| `CONFIG_MODULES` | `y` | But `build-kernel.sh` builds only `bzImage`; no modules are installed |

Reversible config-resolution experiment: in a throwaway Docker container using
the cached Linux 6.12.123 tarball, the `kernel-base.config` plus the existing
`build-kernel.sh` adaptations and `-e DRM_VIRTIO_GPU -e DRM_VIRTIO_GPU_KMS` ran
`make olddefconfig` with no warnings. Result: `CONFIG_DRM_VIRTIO_GPU=y`,
`CONFIG_DRM_VIRTIO_GPU_KMS=y`, `CONFIG_VIRTIO_DMA_SHARED_BUFFER=y`,
`CONFIG_PCI` still off, `CONFIG_DRM_FBDEV_EMULATION` still off. No project files
were changed. The vendor `/lib/modules/virtio-gpu.ko` (149,848 bytes) is built
for the image's 6.1.23 kernel and cannot be used with REMU's 6.12.123 kernel, so
the driver must be built in (`=y`).


### 12.2 Component requirements for Android on virtio-gpu

| Component | Requirement | Local status |
| --- | --- | --- |
| Virtio-GPU DRM driver | `CONFIG_DRM_VIRTIO_GPU=y`, `CONFIG_DRM_VIRTIO_GPU_KMS=y`; exposes `/dev/dri/card0` (KMS/scanout) and `/dev/dri/renderD128` (allocation/render); existing `CONFIG_DRM`, KMS helper, GEM shmem helper, virtio-mmio and `SYNC_FILE`/`UDMABUF` | Driver missing from kernel config; config resolution verified; nodes/permissions already present in vendor `ueventd.rc` |
| Gralloc allocator/mapper | minigbm allocator and mapper (`android.hardware.graphics.allocator-service.minigbm`, `mapper.minigbm`, `libminigbm_gralloc.so`) using the minigbm `virtio_gpu` backend; allocates DRM GEM/dumb buffers with linear modifiers and exports DMA-BUF FDs | Missing from the installed ranchu image; only SELinux path strings in system image |
| Hardware Composer HAL | `android.hardware.graphics.composer3` HWC using DRM display discovery on `/dev/dri/card0` (Cuttlefish packages `com.android.hardware.graphics.composer.drm_hwcomposer` and `com.android.hardware.graphics.composer.ranchu`), with `display_finder_mode=drm`, `vendor.hwc.drm.device=/dev/dri/card0` and `ro.vendor.hwc.drm.present_fence_not_reliable=true` for fast virtio-gpu scanout | Ranchu HWC binary has a DRM backend, but the image runs the Goldfish primary display path and has no minigbm/drm_hwcomposer files |
| EGL / OpenGL ES | EGL driver and GLES 3.x implementation; selected guest-side path uses ANGLE (`ro.hardware.egl=angle`) over guest Vulkan (SwiftShader/Pastel or Mesa Lavapipe), as in Cuttlefish `guest_swiftshader` mode | `libEGL_angle.so`/`libGLESv2_angle.so` exist in vendor; emulation EGL/GLES require goldfish pipe; no SwiftShader/Pastel guest Vulkan library |
| Vulkan | Guest Vulkan driver matching `ro.hardware.vulkan`; `pastel` (SwiftShader) or `ranchu` (gfxstream host-streamed Vulkan) | `vulkan.ranchu.so` exists but streams through goldfish/gfxstream host connection; `vulkan.pastel.so` missing |
| SurfaceFlinger | System SurfaceFlinger (`/system/bin/surfaceflinger`) needs a suitable EGLConfig, an HWC service, and a working gralloc allocator/mapper. It uses GLES for client composition and hands buffers to HWC | Present; currently aborts with `no suitable EGLConfig found, giving up` because emulation EGL has no host connection |
| Buffer sharing and synchronization | Gralloc DMA-BUF FDs via PRIME import/export; Android native fences backed by `sync_file`; DRM atomic commit with `drmModeAddFB2`/`drmPrimeFDToHandle`; virtio-gpu 2D `SET_SCANOUT` + `TRANSFER_TO_HOST_2D` + `RESOURCE_FLUSH` for scanout. Guest SwiftShader path needs no host 3D capset; `SW_SYNC` and `/dev/dma_heap/system` are not on the critical 2D scanout path but may be needed by media/camera components | `SYNC_FILE=y`, `UDMABUF=y`, `DRM=y`; `DMABUF_HEAPS_SYSTEM` and `SW_SYNC` not set; host 2D commands already implemented and Linux-verified on fbdev |
| Device nodes and SELinux | `/dev/dri/card0` 0660 `system:graphics`; `/dev/dri/renderD128` 0666 `system:graphics`; `/dev/dri/controlD64` optional; HAL services run as `system` with group `graphics drmrpc`; vendor SELinux policy and VINTF manifest must match the chosen HALs; SELinux stays enforcing | Device permissions exist in vendor `ueventd.rc`; existing policy is written for the ranchu services and may need the Cuttlefish-compatible policy/init fragments |

### 12.3 Approach comparison

| Approach | Android compatibility | Windows host compatibility | Host CPU / memory | Guest CPU / memory | Required dependencies | Licensing | Complexity | Ordinary apps | Future acceleration |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| **A. Virtio-GPU 2D + compatible Android userspace + guest-side software rendering** (ANGLE over SwiftShader/Pastel Vulkan, minigbm gralloc, DRM HWC; Cuttlefish `guest_swiftshader`-style) | High if a Cuttlefish-compatible guest product is used; this is a supported upstream Cuttlefish graphics mode | High: REMU's existing 2D virtio-gpu and headless framebuffer work on Windows; no Windows 3D driver needed | Low: current host 2D path is ~42-45 MiB peak WS with a 3 MiB framebuffer | High: SwiftShader renders on guest CPU; needs a larger guest RAM budget (Android plus renderer) and will be slow on REMU's single vCPU | Guest image with minigbm, ANGLE, SwiftShader/Pastel Vulkan, Cuttlefish-compatible HWC/init/SELinux; host: no new runtime dependency | Guest open source: AOSP Apache-2.0, minigbm BSD-3-Clause, ANGLE BSD-3-Clause, SwiftShader Apache-2.0; kernel GPL-2.0 | Medium: kernel config is small; main work is obtaining/adapting a compatible guest image and verifying DRM atomic scanout | Yes in principle, with software performance; Cuttlefish uses this mode for Android UI | Modular: keep the same guest userspace and later add host-streamed gfxstream/Virgl acceleration behind `HostDisplay` |
| **B. Virtio-GPU + Windows accelerated renderer** | Needs a guest with gfxstream or Mesa/virgl drivers and an extra virtio-gpu 3D capset/command stream; current ranchu image will not use it | Partial: ANGLE/D3D11 or SwiftShader can render on Windows; gfxstream host builds for Windows but needs ANGLE/Vulkan libraries and integration; virglrenderer has no upstream Windows support | Medium-high: host renderer, GPU driver and shared buffers; adds threads | Lower than A for GLES/Vulkan workloads; still needs Android memory | gfxstream (C++), ANGLE and/or SwiftShader host, Vulkan/EGL headers; guest gfxstream/virgl libraries; REMU must implement context/capset/blob/fence commands | Apache-2.0 (gfxstream/SwiftShader), BSD-3 (ANGLE), MIT (virglrenderer); notices required | High: protocol extensions, C/C++ host integration, Windows validation | Yes, with better performance if the Windows renderer is stable | Good, but the large non-Rust dependency conflicts with the lightweight native-Rust goal |
| **C. gfxstream or rutabaga_gfx backend** | Same guest requirements as B; needs Cuttlefish-style gfxstream guest images and virtio-gpu contexts/capsets (gfxstream Vulkan/GLES/composer), resource UUID/blob, fences | Partial: `rutabaga_gfx` is cross-platform Rust, but it is only a frontend; gfxstream host still needs C++ build and Windows EGL/Vulkan/ANGLE libs | Medium-high; intended for hardware acceleration | Lower for GL workloads; higher guest memory for gfxstream | `rutabaga_gfx` crate + gfxstream host (`libgfxstream_backend`), ANGLE/SwiftShader/Vulkan; guest gfxstream APEX/libraries | BSD-3/Apache-2.0 mix; full notices and source obligations | Very high for first Android boot; best as a later acceleration phase | Yes with Cuttlefish-like image | Best long-term path to host GPU acceleration |
| **D. Minimal compatible Android guest product with existing open-source HALs** | High if based on an AOSP Cuttlefish product: it already packages minigbm, DRM/ranchu HWC, ANGLE and SwiftShader/Vulkan; ranchu AOSP 34 is not suitable without replacing its vendor graphics stack | High when paired with A; REMU boots the kernel and presents the 2D framebuffer | Host same as A; build-time cost high | Same as A (or B/C later) | AOSP Cuttlefish product/image build or an official Cuttlefish prebuilt image; adapt fstab/bootconfig to REMU virtio-mmio disks; possibly additional cuttlefish HAL stubs | Same open-source guest components as A; full AOSP source availability obligations if binaries are redistributed | Medium-high: obtaining/building the image is the gate; adaptation and bring-up are incremental | Yes; this is the implementation vehicle for A/B/C | Same as A/B/C depending on mode chosen |

Key conclusions from the comparison:

- ANGLE and SwiftShader alone do not implement the virtio-gpu protocol. They are
  GLES/Vulkan implementations/translators. In approach A they run entirely in the
  guest and only use virtio-gpu through the standard kernel DRM/minigbm/DRM-HWC
  path; in approaches B/C they would be inside a gfxstream host renderer behind a
  3D virtio-gpu command stream.
- The existing ranchu image cannot be made to work by only enabling
  `CONFIG_DRM_VIRTIO_GPU`: its gralloc, EGL, Vulkan and HWC display discovery are
  all configured for goldfish. Overlaying only a few libraries into its vendor
  partition would also require vendor init property changes, VINTF manifest
  updates and SELinux policy changes, and would still depend on a SwiftShader
  guest library that is not installed. A Cuttlefish-compatible guest product is
  the lower-risk source of a coherent userspace.
- Guest-side SwiftShader avoids a native Windows 3D backend for the first
  Android boot milestone. It is genuinely software-rendered on the guest CPU and
  must not be presented as the final optimized graphics path.

### 12.4 Selected architecture

**Select approach A, implemented through a minimal Cuttlefish-compatible Android
guest product (approach D), for the first Android framework-boot milestone.**

```
Android guest (Cuttlefish-compatible AOSP x86_64 product)
  SurfaceFlinger --EGL/GLES--> ANGLE --> SwiftShader/Pastel Vulkan (guest CPU)
        |                                      |
        +--> gralloc (minigbm virtio_gpu) <----+   /dev/dri/renderD128
        |
        +--> HWC3 (DRM display discovery) --> /dev/dri/card0
                    |
                    v
        Linux 6.12 DRM virtio_gpu (built-in, virtio-mmio)
                    |
                    v
REMU remu-virtio::gpu + remu-gpu (existing Rust 2D device)
        |
        +--> HostDisplay / FramebufferDisplay (headless host framebuffer)
```

Why this choice:

1. It gives a genuine Android framework path without pretending the Linux 2D
   proof is Android graphics. Cuttlefish upstream documents and ships a
   `guest_swiftshader` mode with virtio-gpu, minigbm, ANGLE and SwiftShader.
2. It reuses REMU's verified Rust 2D virtio-gpu device and host framebuffer. No
   new host runtime dependency or Windows 3D driver is needed for the first
   milestone.
3. It keeps Android security mechanisms intact: no SELinux permissive mode, no
   disabled dm-verity/AVB, no plaintext `/data`.
4. It is modular. The same `HostDisplay` boundary can later receive a gfxstream
   or Virgl host backend for hardware acceleration, or the guest can move to a
   gfxstream-enabled Cuttlefish mode, without discarding the Rust 2D code.

The initial milestone is deliberately software-rendered on the guest CPU. It is
expected to be slow for ordinary apps, especially with REMU's single vCPU. It
does not solve hardware acceleration.

### 12.5 Concrete implementation plan

1. **Kernel configuration (small, local).** In `guest/android/build-kernel.sh`
   add `-e DRM_VIRTIO_GPU -e DRM_VIRTIO_GPU_KMS`; add both options to the
   required-options guard. Consider `-e DMABUF_HEAPS_SYSTEM` if media/camera
   components need `/dev/dma_heap/system`; it is not required for the minigbm
   DRM dumb-buffer path. Keep the driver built in (`=y`): REMU's Android kernel
   build produces only `bzImage` and cannot use the image's 6.1.23 modules.
   `CONFIG_DRM_FBDEV_EMULATION`, `CONFIG_PCI` and the existing security options
   stay unchanged. Rebuild the Android kernel only after the guest-image path
   below is approved.
2. **Guest image (needs approval: large download or AOSP build).**
   Preferred: obtain an official Cuttlefish x86_64 userdebug image (or build a
   minimal Cuttlefish-derived AOSP product) with minigbm, DRM/ranchu HWC, ANGLE
   and SwiftShader/Pastel Vulkan. Adapt its fstab and bootconfig to REMU's
   virtio-mmio disks and serial console:
   - kernel cmdline/bootconfig properties: `androidboot.hardware=cuttlefish`
     or an equivalent ranchu-compatible hardware name; `androidboot.hardware.gralloc=minigbm`;
     `androidboot.hardware.hwcomposer=ranchu`;
     `androidboot.hardware.hwcomposer.display_finder_mode=drm`;
     `androidboot.hardware.hwcomposer.display_framebuffer_format=rgba` (verify
     the host BGRA/RGBA byte order); `androidboot.hardware.egl=angle`;
     `androidboot.hardware.vulkan=pastel`;
     `androidboot.opengles.version=196609`.
   - vendor/init properties: `ro.hardware.gralloc=minigbm`,
     `ro.hardware.hwcomposer=ranchu`,
     `ro.vendor.hwcomposer.display_finder_mode=drm`,
     `vendor.hwc.drm.device=/dev/dri/card0`,
     `ro.vendor.hwc.drm.present_fence_not_reliable=true`,
     `service.sf.prime_shader_cache=0`, `ro.hardware.egl=angle`,
     `ro.hardware.vulkan=pastel`.
   - keep SELinux enforcing, dm-verity/AVB and encrypted userdata.
   Do not overlay random libraries onto the existing ranchu vendor image as the
   primary plan; it lacks a coherent policy/init/property set.
3. **Host virtio-gpu 2D validation before or with image bring-up.**
   Keep `remu-gpu` and `remu-virtio::gpu`. Verify the DRM/KMS atomic path used by
   HWC/minigbm, not only the fbdev damage path:
   - `RESOURCE_CREATE_2D` / dumb-buffer formats used by minigbm: `ABGR8888`,
     `ARGB8888`, `XBGR8888`, `XRGB8888`, `RGB565`; confirm host format and
     byte-order mapping for the selected `display_framebuffer_format`.
   - PRIME FD import/export and multiple resource lifetimes: SET_SCANOUT with a
     framebuffer resource, TRANSFER_TO_HOST_2D on atomic plane update,
     RESOURCE_FLUSH damage, resource destruction/unref, reset.
   - Verify `SET_SCANOUT`/`TRANSFER_TO_HOST_2D`/`RESOURCE_FLUSH` are emitted on a
     pure DRM atomic commit (the Linux fixture used fbdev damage). Add a Linux
     DRM/KMS dumb-buffer atomic test or an early Android log check.
   - No 3D capset, context or blob commands are required for the guest
     SwiftShader path; keep reporting zero capsets and 2D-only resources. Keep
     the aggregate 256 MiB budget; Android with 1024x768 buffers should fit
     easily, but measure actual host framebuffer and resource bytes.
4. **Bring up and verify Android.** Boot with `remu boot --gpu`, the adapted
   image and the updated Android kernel. Capture serial log and logcat through
   the serial shell. Success evidence:
   - `/dev/dri/card0` and `/dev/dri/renderD128` exist with correct owners/modes;
   - `virtio_gpu` DRM probe succeeds, connector/mode 1024x768 connected;
   - `vendor.gralloc-3-0`/minigbm allocator and `vendor.hwcomposer-3` run;
   - `surfaceflinger` initializes EGLConfig successfully and stays running;
   - `dumpsys SurfaceFlinger` reports the primary display and HWC composition;
   - `sys.boot_completed=1`, host `gpu` statistics show scanout/flush/pixel
     activity, and the host framebuffer contains the expected Android frame;
   - launch one ordinary app from the serial shell and check it remains alive.
   Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --
   -D warnings`, `cargo test --locked --workspace` (preserve at least the
   366-test baseline) and `cargo build --release`; measure default and GPU boot
   resources.
5. **Licensing and notices.** Any adopted guest-image or host component must be
   added to `DEPENDENCIES.md` and `THIRD_PARTY_NOTICES.md`: AOSP Apache-2.0,
   minigbm BSD-3-Clause, ANGLE BSD-3-Clause, SwiftShader Apache-2.0, Linux
   kernel and dm-default-key GPL-2.0. Do not redistribute proprietary SDK
   images. If gfxstream/rutabaga/Virgl is adopted later, document its C++
   source and ANGLE/SwiftShader/Vulkan dependencies and license texts.

### 12.6 Expected build/download requirements and approval gates

- No download, AOSP build, Android image switch or host component installation
  was performed in this assessment session.
- The config-resolution check used the cached Linux 6.12.123 tarball and the
  existing `remu-guest-builder` Docker image only.
- Required before implementation: approval for a Cuttlefish x86_64 image
  download (large, likely multiple gigabytes) or a minimal AOSP product build
  (full AOSP source and build infrastructure; much larger, hours to days). This
  is the main gate. Building a full AOSP product on this Windows host is not
  currently a supported workflow; evaluate an official prebuilt image first.
- Later, if host acceleration is chosen, approval is needed for gfxstream
  source/build (C++ CMake/Clang/Vulkan/ANGLE/SwiftShader dependencies on
  Windows).

### 12.7 Major technical risks

- **Guest image availability and platform mismatch:** no Cuttlefish/virtio-gpu
  image is installed; Cuttlefish products expect their own HALs, fstab and
  `androidboot` properties. Adapting disk layout to REMU's four virtio-mmio
  disks and bringing up a Cuttlefish image can expose new Android boot issues.
- **SELinux/VINTF/init compatibility:** minigbm, HWC and ANGLE services need the
  right vendor policy, init fragments and VINTF entries. Keeping SELinux
  enforcing is mandatory, so policy gaps must be fixed properly rather than
  disabled.
- **Software rendering cost:** SwiftShader on the guest CPU with one vCPU may be
  too slow for interactive apps; boot timeouts and test expectations must be
  realistic. This is an initial compatibility milestone, not a performance
  solution.
- **Virtio-GPU 2D protocol gaps on the HWC path:** minigbm multi-buffer
  allocation, PRIME import, format modifiers, DRM atomic commits and fences
  may expose missing 2D behavior. Validate with a Linux DRM/KMS atomic test
  before attributing failures to Android.
- **No hardware acceleration:** approach A does not provide GPU acceleration;
  ordinary app compatibility (especially games or Vulkan-heavy apps) is
  unproven until tested, and later gfxstream/Virgl work remains a substantial
  project.
- **Image licensing and redistribution:** Cuttlefish/AOSP images include
  Apache-2.0/BSD-3-Clause/Apache-2.0 components plus GPL-2.0 kernel code; a
  redistributable build must carry the corresponding notices and source
  obligations. Existing SDK Play Store images must stay local-only.
- **Android boot completion remains unachieved:** no result in this assessment
  changes `sys.boot_completed`; Phase 4 stays incomplete until it is observed.

## 13. GPU correctness fixes, DRM/KMS proof and Android platform prerequisites (2026-12-23)

### 13.1 Corrected virtio-gpu 2D defects (verified)
1. **`TRANSFER_TO_HOST_2D` row stride**: updated `crates/remu-gpu/src/protocol.rs`
   to advance guest backing rows by `resource.width * bpp` (per Virtio-GPU 1.x
   and QEMU/Linux `virtgpu`), validate `rect` bounds and `backing_len` strictly
   with checked arithmetic, add a full-resource direct read fast path, and reuse
   a bounded `transfer_scratch` buffer (`64 KiB` retention cap).
2. **Explicit `PixelFormat` validation and conversion**: added `PixelFormat` for
   all 8 standardized 32-bit `enum virtio_gpu_formats` discriminants (`1, 2, 3,
   4, 67, 68, 121, 134`). Unknown format IDs are rejected with
   `ERR_INVALID_PARAMETER`; `X` formats force alpha to `0xFF`; all formats
   convert to canonical host `0xAARRGGBB`.
3. **Scanout isolation and `RESOURCE_FLUSH` offset mapping**: offscreen flushes
   complete as `OK_NODATA` without modifying the host framebuffer; active
   scanout flushes intersect with `scanout_rect`, shift by `(-scanout_rect.x,
   -scanout_rect.y)`, validate bounds strictly, and reuse a bounded
   `flush_scratch` buffer (`1920 * 1080` pixels retention cap).
4. **Display clamping source stride**: fixed `FramebufferDisplay::flush` and
   `TestDisplay::flush` (`crates/remu-gpu/src/backend.rs`) to preserve the
   source `rect.width` stride when clamping to panel dimensions.
5. **Transport config space**: `VirtioGpu::read_config` / `write_config`
   (`crates/remu-virtio/src/gpu.rs`) now slice a 16-byte little-endian config
   image with overflow/bounds checks, fixing sub-dword and cross-field access.

### 13.2 Empirical Linux 6.12 DRM/KMS atomic findings
- Non-virgl 2D `virtio_gpu` primary plane in Linux 6.12 advertises **only one
  format: `XR24` (`DRM_FORMAT_XRGB8888`)** (`REMU_DRM_FORMATS count=1 XR24`).
  Android `minigbm`/HWC on a 2D-only kernel must account for this (no
  `ABGR8888`/`RGB565` primary plane scanout without virgl or kernel changes).
- Direct DRM/KMS atomic modeset (`fb_a`), page-flip (`fb_b`), `FB_DAMAGE_CLIPS`
  partial damage `(100,80,200,120)`, offscreen `fb_a` `DIRTYFB`, and inactive
  `fb_a` destruction all succeed with `errors=0` and exact host pixels in
  `linux_drm_kms_atomic_renders_multi_buffer_and_partial_damage`.
- Note on efficiency/behavior: Linux 6.12 still issued 3 full 1024x768 flushes
  (`2,359,296` pixels) during the atomic commit sequence even with
  `FB_DAMAGE_CLIPS`; exact host pixel isolation and `X=0x00 -> 0xFF` alpha
  forcing are verified by the automated test.

### 13.3 Android platform prerequisites (mandatory vs. optional)

| Subsystem | Current REMU status | Mandatory for `sys.boot_completed=1`? | Notes |
| --- | --- | --- | --- |
| **Android `bootconfig` trailer** | `remu-boot::android::VendorBootImage` *parses* `bootconfig`; kernel has `CONFIG_BOOT_CONFIG=y`; `remu-machine::boot` does **not** append the `#BOOTCONFIG\n` trailer or pass `bootconfig` on cmdline | **Yes** (for Cuttlefish / Android 13+ `vendor_boot` v4) | Required to deliver `androidboot.*` / `ro.boot.*` cleanly without relying solely on cmdline. |
| **Generalized ramdisk / fstab** | `guest/android/tools/assemble_ramdisk.py` hardcodes `fstab.ranchu` and single uncompressed cpio input | **Yes** | Needs multi-ramdisk merging (`init_boot` + `vendor_boot`), arbitrary `fstab.<hardware>`, and optional bootconfig trailer emission. |
| **Guest RAM ceiling & MMIO hole** | `VIRTIO_MMIO_BASE = 0xD000_0000` (3.25 GiB) with no e820 hole; `boot.rs` caps RAM `< 4 GiB` (`machine.rs:36,475`, `boot.rs:107`) | **Yes** if >3.25 GiB RAM needed (Cuttlefish + SwiftShader typically needs 4+ GiB) | Split e820 around `0xD000_0000..0x1_0000_0000` and map high RAM above 4 GiB while keeping boot structures/initrd <4 GiB. |
| **PCI vs. `virtio-mmio`** | No PCI bridge; `build-kernel.sh` fails if `CONFIG_PCI=y` | **Decision gate**: Yes for unmodified Cuttlefish; No for a patched `virtio-mmio` guest | Minimal PCI/ECAM + `virtio-pci` avoids brittle guest fstab/rc patches; `virtio-mmio` keeps host smaller. |
| **`virtio-console` (`hvc*`)** | Not implemented; disabled in `build-kernel.sh` | **Yes** for Cuttlefish; **No** for minimal `ttyS0` AOSP | Cuttlefish `init`/logging/control/tombstone channels expect `hvc*`. |
| **`virtio-vsock`** | Not implemented; disabled in `build-kernel.sh` | **Yes** for Cuttlefish daemons/ADB-over-vsock; **No** for minimal boot | Required if Cuttlefish KeyMint/Gatekeeper/proxy/ADB services depend on vsock. |
| **`virtio-net`** | Not implemented; disabled in `build-kernel.sh` | **No** for initial boot completion | Needed later for networking and ADB-over-TCP. |
| **`virtio-input`** | Not implemented; disabled in `build-kernel.sh` | **No** for initial boot completion | Mandatory later for interactive touch/keyboard/mouse. |
| **Cuttlefish HALs (non-graphics)** | Not supported on host | **Depends on image** | Prebuilt Cuttlefish images package AIDL/APEX HALs (e.g., KeyMint, Gatekeeper, sensors, radio, tombstone) expecting host channels; must audit which are fatal vs. non-fatal. |
| **Multi-vCPU (SMP)** | Single vCPU (`machine.rs:494`) | **Optional** for boot, **strongly recommended** for SwiftShader | Software rendering + `system_server` on 1 vCPU risks severe slowdown or ANR/watchdog timeouts. Needs thread-safe guest memory, per-vCPU threads, LAPIC/SIPI/IPI, and SMP MADT. |
| **Kernel `CONFIG_DRM_VIRTIO_GPU`** | Disabled in `guest/android/build-kernel.sh` (not modified yet) | **Yes** | Built-in (`=y`) required; vendor `.ko` modules won't match REMU's 6.12.123 kernel. Account for `XR24`-only 2D primary plane. |

### 13.4 Prebuilt Cuttlefish vs. leaner compatible AOSP guest
- **Option 1 â€” Adapt prebuilt Cuttlefish x86-64**: Fastest path to a coherent
  `guest_swiftshader` userspace on Windows (no multi-hour AOSP build), **but**
  pulls in the widest host device surface (`bootconfig`, PCI or patched fstab,
  `hvc*`, `virtio-vsock`, Cuttlefish HAL audit, high RAM above 3.25 GiB).
- **Option 2 â€” Build a leaner AOSP guest product (`virtio-mmio`, `ttyS0`)**:
  Smallest runtime RAM/CPU and minimal emulator device set (no PCI, `hvc*`, or
  vsock required for boot), **but** requires a Linux AOSP build host (large
  source checkout + hours/days build time; not supported natively on Windows).
- **Recommended path**: Do **not** download Cuttlefish yet until the shared
  low-cost prerequisites are approved and built in Rust (`bootconfig` trailer,
  generalized ramdisk/fstab tool, and e820 MMIO hole for >=4 GiB RAM). Then
  choose based on available build infrastructure: if staying Windows-only,
  implement minimal `virtio-console` (and evaluate `virtio-pci` vs. fstab
  patching + `virtio-vsock`) and test one prebuilt Cuttlefish image; if a
  Linux/WSL2 AOSP build environment is available, a leaner `virtio-mmio` AOSP
  product yields the lowest long-term complexity and footprint.

### 13.5 Unresolved risks
- Android `sys.boot_completed=1` has not been achieved; Phase 4 remains open.
- Linux 6.12 2D-only `virtio_gpu` primary plane exposes only `XR24`; Android
  minigbm/HWC format negotiation must be confirmed on the real Android guest.
- Single-vCPU SwiftShader performance and Cuttlefish non-graphics HAL failures
  remain untested until a compatible guest image is approved.

## 14. Phase 4F.1 Android guest strategy and `XR24` analysis (2026-12-23)

### 14.1 Source-verified `XR24`-only primary-plane constraint
Direct inspection of `drivers/gpu/drm/virtio/virtgpu_plane.c` from the cached
`linux-6.12.123.tar.xz` confirms:
- `virtio_gpu_formats[]` exposes **only** `DRM_FORMAT_HOST_XRGB8888` (`XR24`).
- `virtio_gpu_cursor_formats[]` exposes `DRM_FORMAT_HOST_ARGB8888` (`AR24`).
- `virtio_gpu_translate_format()` handles only `XRGB8888 -> B8G8R8X8_UNORM`,
  `ARGB8888 -> B8G8R8A8_UNORM`, `BGRX8888 -> X8R8G8B8_UNORM`, and
  `BGRA8888 -> A8R8G8B8_UNORM` (matching `remu-gpu::PixelFormat` identically).
  Neither `DRM_FORMAT_ABGR8888` (`RGBA_8888`) nor `DRM_FORMAT_XBGR8888`
  (`RGBX_8888`) nor `RGB565` is listed in mainline 6.12.123.

**Does this block Android boot?**
- **No, not fundamentally**: SurfaceFlinger can perform client composition via
  ANGLE + SwiftShader into a single opaque primary display target using `XR24`
  (`XRGB8888`), which `virtio_gpu` scans out natively via atomic commits.
- **Concrete caveat**: if `minigbm` or HWC3 attempts `drmModeAddFB2` with
  `ABGR8888`/`XBGR8888` directly on the primary plane instead of negotiating
  `XR24` from the plane's format list, mainline Linux 6.12.123 rejects it with
  `EINVAL`. Resolution options are (1) ensure HWC/minigbm targets `XR24` on the
  primary plane (preferred, zero kernel diff) or (2) add a minimal kernel patch
  exposing `ABGR8888`/`XBGR8888` (REMU's host `PixelFormat` already supports
  and tests both).

### 14.2 Option A vs. Option B comparison

| Requirement | Option A: Prebuilt Cuttlefish x86-64 | Option B: Leaner `virtio-mmio` AOSP product |
| --- | --- | --- |
| **Bootconfig trailer** | Mandatory (`vendor_boot` v4) â€” **DONE in 4F.1** | Mandatory/recommended â€” **DONE in 4F.1** |
| **Generalized ramdisk / fstab** | Mandatory (`init_boot` + `vendor_boot`, `fstab.cf.*`) â€” **DONE in 4F.1** | Mandatory â€” **DONE in 4F.1** |
| **>= 4 GiB guest RAM / MMIO hole** | Mandatory for Cuttlefish + SwiftShader â€” **DONE in 4F.1** | Recommended (2â€“4 GiB) â€” **DONE in 4F.1** |
| **PCI & `virtio-pci`** | **Mandatory** for unmodified Cuttlefish (or brittle guest fstab/rc/kernel patching) | **Not required** (uses existing `virtio-mmio`) |
| **`virtio-console` (`hvc*`)** | **Mandatory** (Cuttlefish init/logcat/kernel/tombstone/control channels) | **Not required** (uses existing 8250 `ttyS0`) |
| **`virtio-vsock`** | **Mandatory** for unmodified Cuttlefish daemons/ADB-over-vsock | **Not required** for boot (`adb` can use TCP later) |
| **`virtio-net`** | Optional for initial boot; required for network/TCP ADB | Optional for initial boot; required for network/TCP ADB |
| **`virtio-input`** | Optional for boot completion; mandatory for UI interaction | Optional for boot completion; mandatory for UI interaction |
| **Non-graphics HALs** | Must audit/satisfy Cuttlefish HALs expecting host channels (KeyMint, Gatekeeper, sensors, tombstone, etc.) | Ship only software KeyMint/Gatekeeper + minimal stubs in product makefile |
| **Graphics stack & `XR24`** | Coherent upstream `guest_swiftshader` (`minigbm` + `drm_hwcomposer`/`ranchu` + ANGLE + SwiftShader/Pastel); verify `XR24` primary plane negotiation | Same open-source components configured cleanly for `virtio-mmio` and `XR24` |
| **Multi-vCPU (SMP)** | Strongly recommended (SwiftShader + full Cuttlefish services) | Optional for boot, recommended for responsive SwiftShader |
| **Guest RAM footprint** | High (4+ GiB typical) | Lower (2â€“4 GiB feasible) |
| **Build / download cost** | Multi-GB prebuilt download; **no AOSP build host needed** | Full AOSP checkout + Linux/WSL2 host + hours/days build (unsupported natively on Windows) |

### 14.3 Recommendation and implementation order
**Recommended strategy: Option B (leaner `virtio-mmio` AOSP guest) for long-term
complexity and footprint, *if* a Linux/WSL2 AOSP build host is available;
otherwise Option A (one prebuilt Cuttlefish x86-64 image) strictly as a staged
bring-up vehicle on this Windows-only host.**

Exact remaining prerequisites in order (do not implement until approved):
1. **Approve guest image path** (Option A prebuilt download vs. Option B Linux
   AOSP build).
2. **Enable `CONFIG_DRM_VIRTIO_GPU=y` and `CONFIG_DRM_VIRTIO_GPU_KMS=y`** in
   `guest/android/build-kernel.sh` (and keep `CONFIG_BOOT_CONFIG=y`).
3. **Only if Option A is chosen**:
   - Add minimal `virtio-console` (`hvc*`) and audit Cuttlefish's fatal vs.
     optional `virtio-vsock`/HAL dependencies.
   - Decide between a minimal PCI/ECAM bridge + `virtio-pci` transport vs.
     repacking Cuttlefish's fstab/init for `virtio-mmio`.
4. **Add SMP / multi-vCPU support** if single-vCPU SwiftShader boot hits ANR
   or watchdog timeouts (shared thread-safe memory, per-vCPU threads, LAPIC
   SIPI/IPI, SMP MADT entries).
5. **Add `virtio-input` and `virtio-net`** after `sys.boot_completed=1` for
   interactive testing and ADB.

## 15. Phase 4F.2 guest strategy and host build feasibility (2026-12-23)

### 15.1 Measured host environment (read-only inspection)
| Resource | Measured on this host | Implication |
| --- | --- | --- |
| CPU | AMD Ryzen AI 9 HX 370 w/ Radeon 890M (`12` cores / `24` logical CPUs) | Strong for emulation & single-image testing |
| Physical RAM | **`31.12 GiB`** (`9.45 GiB` free during check; Docker VM `23.6 GiB` / `6` CPUs) | Fine for 4 GiB VM; below AOSP's 64 GB build recommendation |
| GPUs | AMD Radeon 890M + NVIDIA GeForce RTX 5070 Ti Laptop GPU | Ample for future host 3D acceleration |
| Free SSD space | `C:` `129.9 GB`, `D:` `255.6 GB`, `G:` `402.4 GB` | Only `G:` approaches AOSP's 400â€“500 GB requirement |
| WSL2 | Running (`docker-desktop` v2 only; no standalone Ubuntu dev distro) | No native Linux AOSP build environment present |
| Docker | `29.5.2`, `overlayfs`, `23.6 GiB` limit, `6` CPUs | Good for kernel/initramfs builds, not full AOSP |

*(Note: actual measured hardware differs from the prompt's conservative
16 GB / Ryzen 9 270 / RTX 5060 baseline; conclusions still hold.)*

### 15.2 Three-way evaluation

| Criterion | Option A: Prebuilt Cuttlefish x86-64 | Option B: Lean custom AOSP (`virtio-mmio`) | Option C: Prebuilt components / third-party |
| --- | --- | --- | --- |
| **Source** | Official `ci.android.com` `aosp_cf_x86_64_only_phone-userdebug` (`-img-<ID>.zip`, no `cvd-host_package` used) | Full AOSP repo sync + custom `virtio-mmio` product makefile | GSI + existing `vendor.img`, GSI + Cuttlefish `vendor.img`, Waydroid/ReDroid, Bliss OS |
| **Download / disk** | **~0.7â€“1.2 GB** zip, **~3â€“5 GB** extracted | **200â€“250 GB** source + **100â€“150 GB** `out/` (**400â€“500 GB** free SSD) | Varies (1â€“3 GB); **does not reduce vendor mismatch** |
| **Host build RAM / time** | **None** | **64 GB** official min (32 GB fragile w/ swap, 16 GB infeasible); **1â€“3+ hr** Linux build | None (but manual integration burden) |
| **Graphics coherence** | **High**: single build ID ships matching `minigbm`, HWC, ANGLE, SwiftShader/`pastel`, VINTF, SELinux | **High**: custom-built for `virtio-mmio` + `XR24` | **Lowâ€“Broken**: GSI lacks vendor HALs; Ranchu vendor stays goldfish-only; Waydroid/ReDroid are LXC containers, not VMs; Bliss OS targets PC/EFI/PCI |
| **Host devices required** | `virtio-blk`, `virtio-gpu` 2D, `bootconfig`, 4 GiB RAM (**done**); audit `hvc*` (`virtio-console`), `vsock`, and PCI vs. `virtio-mmio` fstab adaptation; `virtio-net`/`virtio-input` optional for boot | `virtio-blk`, `virtio-gpu` 2D, `ttyS0`, `bootconfig` (**all done**); no PCI/`hvc*`/vsock required | Same as whichever `vendor.img` is chosen, plus ABI/VINTF/SELinux breakage |
| **SELinux / security** | Enforcing, coherent policy, AOSP open-source (no Play Store bloat) | Enforcing, minimal policy | High risk of SELinux/VINTF/APEX failure if mixing images or transplanting libs |
| **Independent REMU runtime** | **Yes** (`remu` boots images directly; zero QEMU/`crosvm`/`cvd`) | **Yes** | Yes for VM images; No for Waydroid/ReDroid |
| **Future host 3D accel** | **Yes** (`HostDisplay` seam, Cuttlefish supports gfxstream/virgl) | **Yes** | Uncertain |

### 15.3 Option A: Cuttlefish `virtio-mmio` feasibility & service audit
- **Can it adapt to `virtio-mmio`?** Partially and plausibly for boot bring-up:
  - First-stage mount & `/dev/block/by-name/*` already work on `virtio-mmio` via
    `assemble_ramdisk.py` (`--hardware cuttlefish` + `androidboot.boot_devices`).
  - Graphics (`minigbm` / DRM HWC) opens `/dev/dri/card0` & `renderD128` via DRM
    nodes and does not strictly require PCI.
  - `hvc*` (`virtio-console`) and `virtio-vsock` are used by Cuttlefish
    logging/control/tombstone/modem/proxy daemons; non-graphics HALs that block
    boot vs. fail non-fatally must be audited on the actual downloaded image
    before implementing any new host device.
  - `virtio-net` and `virtio-input` are optional for reaching
    `sys.boot_completed=1` (needed later for networking/TCP ADB and UI input).

### 15.4 Option B: Partial builds?
- Partial AOSP builds cannot substitute for a coherent first boot image because
  `system`, `vendor`, `product`, `system_ext`, VINTF manifests, APEX graphics
  HALs, and SELinux policy must match one consistent build tree.

### 15.5 Option C: Why rejected
- **GSI + Ranchu `vendor.img`**: graphics HALs live in `vendor.img`, so Ranchu
  remains goldfish-only with no `minigbm` or `vulkan.pastel.so`.
- **GSI + Cuttlefish `vendor.img`**: inherits all Cuttlefish vendor device
  requirements while adding cross-build VINTF/SELinux mismatch risk.
- **Waydroid / ReDroid**: container-based (shared host kernel), incompatible
  with REMU's independent hypervisor VM architecture.
- **Bliss OS**: PC/GRUB/EFI/PCI-oriented community ISO with divergent graphics
  and SELinux setup.
- **Library transplantation**: explicitly rejected (ABI/VNDK/VINTF/SELinux
  incompatibility).

### 15.6 Selected approach & implementation order
**Select Option A â€” one pinned official prebuilt `aosp_cf_x86_64_only_phone`
(`userdebug`, `guest_swiftshader` mode, without `cvd-host_package.tar.gz`) as
the practical bring-up vehicle on this host.** Revisit Option B only if a
dedicated Linux build workstation/cloud VM (`>= 64 GB RAM`, `>= 500 GB SSD`) is
later available to produce a leaner `virtio-mmio`-only AOSP product.

Ordered next steps (awaiting approval before step 1):
1. Download one pinned `aosp_cf_x86_64_only_phone-img-<BUILD_ID>.zip` (record
   exact build ID and SHA-256; local-only, not committed).
2. Read-only offline inspection of `vendor.img`, `vendor_boot.img`, and
   `super.img` (`fstab`, `bootconfig`, `init.*.rc`, graphics HALs, and every
   `hvc*` / `vsock` / PCI dependency).
3. Enable `CONFIG_DRM_VIRTIO_GPU=y` and `CONFIG_DRM_VIRTIO_GPU_KMS=y` in
   `guest/android/build-kernel.sh` (keeping `CONFIG_PCI` off initially) and
   rebuild `guest/android/artifacts/bzImage`.
4. Repack ramdisk/fstab with `assemble_ramdisk.py --hardware cuttlefish` for
   `virtio-mmio` and capture first boot logs.
5. Implement **only** the host devices proven fatal by boot logs (likely a
   minimal `virtio-console` sink first; evaluate `virtio-vsock` or minimal
   `virtio-pci` only if truly required).
6. Verify `sys.boot_completed=1`, `dumpsys SurfaceFlinger`, host framebuffer
   pixels, and one APK launch; evaluate SMP/multi-vCPU if SwiftShader stalls;
   then add `virtio-input` and `virtio-net`.

## 16. Verified Android 17 Virtio-GPU 2D display (2026-12-24)

Android 17 Cuttlefish (`17174557`) now renders live, full-color UI output
through REMU's existing Rust `remu-gpu` / `remu-virtio::gpu` 2D implementation
using guest-side software rendering (`minigbm` -> `ANGLE 2.1` -> `Vulkan 1.3.0
SwiftShader` -> `OpenGL ES 3.1` -> `drm_hwcomposer` -> `virtio_gpu` 2D KMS).

Key kernel/guest fixes required for end-to-end Android 17 presentation:

- `androidboot.hardware.guest_hwui_renderer=skiagl` (SwiftShader exposes 1
  Vulkan queue; `skiavk` aborts in `RenderThread::requireVkContext`).
- `CONFIG_DMABUF_HEAPS=y` + `CONFIG_DMABUF_HEAPS_SYSTEM=y` (fixes
  `C2AllocatorIon` null dereference and stops `minigbm` falling back to
  `memfd`, which SELinux `Enforcing` legitimately denies to `priv_app` /
  `platform_app`).
- `guest/android/patches/drm-render-allow-dumb.pl`: adds `DRM_RENDER_ALLOW`
  solely to `CREATE_DUMB`, `MAP_DUMB`, and `DESTROY_DUMB` so `minigbm` can
  allocate buffers on `/dev/dri/renderD128` without exposing modesetting or
  display-master ioctls.
- `guest/android/patches/virtgpu-formats.pl`: exposes and translates all 8
  standardized 32-bit `VIRTIO_GPU_FORMAT_*` formats supported by
  `remu-gpu::PixelFormat` in `virtgpu_plane.c` and `virtgpu_display.c`, fixing
  `drm_hwcomposer`'s `could not create drm fb -2` / `BAD_DISPLAY` rejections.

Verified evidence (`EMULATOR_PROGRESS.md` section 20):

- `boot37-liveui.log`: `flushes=239`, `pixels=187,957,248`, `100.0%` non-black
  (`807` sampled RGB colors), `0` `BAD_DISPLAY` errors; crisp Android 17
  lockscreen verified visually (`boot37-liveui.png`).
- `boot38-settings-unlock.log`: `flushes=394`, `pixels=309,854,208`,
  `786,170/786,432` (`100.0%`) pixels changed vs. lockscreen; crisp Android 17
  Settings UI and taskbar verified visually (`boot38-settings-unlock.png`).
- `rel-01..10`: `10/10` consecutive no-retry boots produced live rendered
  Android 17 frames (`flushes=198â€“287`, `resources=28`, `39.5 MiB` GPU memory).

## 17. Native input and display coordinates (Phase 5C)

The Win32 window hit-tests against the same aspect-fit rectangle used for
StretchDIBits. At 960x600 the 1024x768 display occupies 800x600 beginning at
x=80. A click at (538,256) reached Android at (587.0,328.2) and selected
Settings. At 720x680 the content starts at y=70. A click at (184,118)
selected the search field. Screen capture and InputReader evidence is in
`EMULATOR_PROGRESS.md` section 22. The guest remains responsible for display
orientation. No framebuffer copy is needed to translate a pointer.

## 18. Phase 6 application evidence

The existing virtio-gpu and input devices rendered and accepted input in
`dev.remu.probe/.MainActivity`. Native Win32 captures `p6-save.png` and
`p6-persist.png` show a message retained after restarting the VM.
`p6-screen.png` is independent guest output from adb exec-out screencap.
See EMULATOR_PROGRESS.md section 23. No graphics backend changes were made.

## 17. Phase 8D dirty-region fixes and live verification (2026-12-24)

- Fixed `FramebufferDisplay::flush` stride regression (`source_stride = rect.width`)
  and empty-rect handling in `Rect::union` (`crates/remu-gpu/src/backend.rs`).
- Fixed `WM_APP_FRAME_READY` mixing panel and client coordinates and eliminated
  the `notify_frame` / `WM_APP_FRAME_READY` lost-rect race using pure helpers
  `panel_to_client_rect` and `client_to_panel_blit_rects`
  (`crates/remu-window/src/lib.rs`, `win32.rs`).
- Live Android 17 window captures (`target/p8/verify8cd/`): verified Settings,
  pillarbox (`960x600`), letterbox (`720x680`), scrolling, and minimize/restore
  with zero corruption or 1 px seams. Two automated assertions tripped solely
  due to non-DPI-aware `ImageGrab.grab`.

## 18. Phase 9 portrait phone display verification (2026-12-24)

- Android 17 Cuttlefish defaults to `720×1600 @ 320 DPI` (`DisplayProfile::Balanced`)
  at the real Virtio-GPU DRM/KMS level, filling the native window client area
  with zero black margins.
- Verified `576×1280 @ 240 DPI` (changed from `540×1200` after DRM/KMS aligned
  `540` down to `536`), `720×1600 @ 320 DPI`, and `1080×2400 @ 480 DPI` on live
  Android 17 (`wm size` / `wm density`).

## 19. Phase 10E.1A GPU acceleration preparation (2026-12-25)

Scope: host/guest graphics inspection, verified backend comparison, graphics
performance baseline, minimal backend-separation/capability-reporting
infrastructure, and the Codex handoff `GPU_ACCELERATION_HANDOFF.md`. Stopping
before a full accelerated renderer; the default stays `software-2d` and no guest
GLES/Vulkan capability is advertised.

### 19.1 Measured host (evidence under `target/p10e/`)

- NVIDIA GeForce RTX 5070 Ti Laptop GPU (`10de:2f58`, driver 32.0.16.2147,
  Vulkan 1.4.357/conformance 1.4.3.3, D3D12 FL 12_2/WDDM 3.2,
  11,944 MB dedicated VRAM) + AMD Radeon 890M (`1002:150e`, driver
  32.0.13062.3005, Vulkan 1.3.302/conformance 1.3.9.2, 288 MB dedicated). No
  Intel adapter. No host EGL/GLES/GL vendor ICD DLLs (`opengl32.dll` is the
  Microsoft GDI generic path); `d3d11`/`d3d12`/`vulkan-1`/DXGI/Opengl32 present
  in System32; Vulkan loader 1.4.357 with external memory/semaphore/timeline
  semaphore/sync2 extensions; 10 implicit layers.
- Android SDK Emulator 37.2.13 ships proprietary `libgfxstream_backend.dll`
  (observation only; prohibited as a dependency by `DEPENDENCIES.md` rule 5;
  different `gfxstream_backend_*` wrapper ABI from upstream `stream_renderer_*`).
- CMake 3.31.6 exists in VS BuildTools (not on PATH); no `clang-cl`; cargo
  cache has `wgpu 30.0.2`/`glow 0.17.0`, no `rutabaga_gfx`/`gfxstream`/
  `virglrenderer`/`ash`/`vulkano` crates.

### 19.2 Measured guest (Android 17 Cuttlefish 17174557, kernel 6.12.123)

- `ro.hardware.egl=angle`, `gralloc=minigbm`, `vulkan=pastel`,
  `hwcomposer=drm` (client mode), `debug.hwui.renderer=skiagl`; GLES 3.1,
  Vulkan 1.3.0 via SwiftShader CPU device (`0x1AE0:0xC0DE`); ANGLE on
  SwiftShader; no `/vendor/etc/vulkan`/ICD JSONs.
- Unused gfxstream guest userspace already present: `vulkan.ranchu.so`,
  `libEGL_emulation.so`/`libGLESv2_emulation.so` (GFXSTREAM/VirtGpuDevice/
  `VirtioGpuPipeStream`), no goldfish ASG nodes (`/dev/goldfish_address_space`
  absent).
- virtio-gpu exposes only `VIRTIO_F_VERSION_1`; debugfs all features `no`,
  capsets 0, host-visible region invalid, 0 DRM planes, AB24 format, one CRTC/
  connector; `GETPARAM` all 3D/capset params 0.
- Kernel config already has `CONFIG_DRM_VIRTIO_GPU/KMS`, `DMABUF_HEAPS`,
  `UDMABUF`, `VIRTIO_MMIO`; existing patches `virtgpu-formats.pl`,
  `drm-render-allow-dumb.pl` must stay applied.

### 19.3 Baseline (four profiles; same workload per run; `target/p10e/baseline_graphics.py`)

| Profile | Panel | Boot | Session | Idle CPU avg/max | Workload CPU avg/max | Settings janky | Launcher janky |
| --- | --- | --- | --- | --- | --- | --- | --- |
| lightweight | 576x1280 @320dpi | 20.64s | 88.81s | 55.02% / 154.4% | 73.71% / 103.1% | 29/194 = 14.95% | 53/204 = 25.98% |
| balanced | 720x1600 @320dpi | 21.19s | 89.74s | 53.31% / 143.8% | 83.49% / 109.0% | 36/206 = 17.48% | 68/136 = 50.00% |
| high-res | 1080x2400 @320dpi | 34.44s | 112.75s | 107.95% / 124.4% | 94.59% / 109.4% | 97/117 = 82.91% | 94/97 = 96.91% |
| landscape | 1024x768 @213dpi | 34.66s | 88.08s | 107.93% / 118.7% | 83.57% / 106.2% | 90/99 = 90.91% | 95/107 = 88.79% |

Host 2D pipeline work per session (transfer+flush+present): 0.72s / 1.22s /
5.11s / 1.34s out of 88-113s — small vs WHPX guest execution, confirming guest
software rendering, not host present, is the bottleneck. Framebuffer transfer
volume: 1.60 / 2.39 / 5.13 / 1.73 GiB per session; each frame is a full-screen
copy (no partial-damage reuse). Caveat: `remu start --display` sets panel
resolution but not `androidboot.lcd_density` (guest reports 320 DPI portrait /
213 DPI landscape); not fixed in 10E.1A.

### 19.4 Verified backend comparison

Only `software-2d` is implemented. Recommended path: upstream Apache-2.0
`google/gfxstream` host renderer built from source (`stream_renderer_*` C API)
plus the already-shipped gfxstream guest stack in the Android 17 image,
decoupled from the 2D software path via `HostDisplay`. Rejected/defers:
`rutabaga_gfx` (Rust frontend only, still needs native gfxstream renderer,
uncached, no Windows renderer), virglrenderer/Venus (no verified Windows
support; guest lacks Mesa virgl/venus drivers/ICDs), ANGLE (translator, not a
guest command-stream transport), wgpu (host presentation only, no guest
GLES/Vulkan virtualization), Android SDK `libgfxstream_backend.dll` (prohibited
by dependency policy).

### 19.5 Code changes (all std-only; no new external crates)

- `crates/remu-gpu/src/backend.rs`: `GpuBackendKind { Software2d }` default;
  `parse()` accepts `software`/`software-2d`, rejects
  `gfxstream|virgl|virglrenderer|venus|rutabaga|wgpu|angle` explicitly;
  `BackendCapabilities` + `summary()` report no guest 3d; `HostDisplay`/
  `FramebufferDisplay` boundary unchanged; test
  `software_backend_is_default_and_reports_no_guest_3d`.
- `crates/remu-gpu/src/protocol.rs`: `GpuStats`/`GpuStatsHandle` telemetry
  (relaxed atomics + `Instant`); `Gpu2d::new_with_stats` returns
  `(Self, GpuStatsHandle)`; `backend()`/`capabilities()`/`stats()`/
  `stats_handle()`/`reset()` accessors; telemetry test
  `telemetry_counts_transfers_flushes_and_resets`.
- `crates/remu-virtio/src/gpu.rs`: `VirtioGpu::{new,with_backend,new_with_stats,
  backend,capabilities,stats,telemetry,commands}`; `device_features` still only
  `VIRTIO_F_VERSION_1`; `NUM_CAPSETS` config = 0; `diagnostics()` extended;
  tests `only_implemented_features_are_advertised` and new
  `software_backend_capabilities_and_telemetry_are_reported`.
- `crates/remu-virtio/src/mmio.rs`/`device.rs`/`queue.rs`: SHM registers read
  as absent/zero; `VirtioDevice` trait unchanged (SHM hook deferred to 10E.2);
  `GuestMemory` trait unchanged.
- `crates/remu-machine/src/machine.rs`: `BootConfig.gpu_backend`; `GpuOutcome`
  gains `backend`/`capabilities`/`stats`; GPU setup captures telemetry;
  diagnostics/outcome snapshot.
- `crates/remu-cli/src/boot.rs`: `--gpu-backend` parsing/application; boot
  outcome and `print_outcome` add `gpu caps`/`gpu stats` lines; test
  `gpu_backend_defaults_to_software_and_rejects_unimplemented_backends`.
- `crates/remu-cli/src/developer.rs`: `--gpu-backend` forwarded; `PROPS`
  unchanged (angle/pastel/drm/minigbm/skiagl); `androidboot.lcd_density` only
  from `remu developer profile()`; test
  `start_gpu_backend_defaults_to_software_and_rejects_unimplemented`.
- `crates/remu-cli/src/info.rs`/`main.rs`: Graphics backend section in
  `remu info`; `--gpu-backend` in HELP.

### 19.6 Gates

`cargo fmt --all -- --check` exit 0; `cargo clippy --workspace --all-targets
--offline -- -D warnings` exit 0, 0 warnings; `cargo test --locked --offline
--workspace` **485 passed, 0 failed, 10 ignored**; `cargo build --release
--offline` exit 0; `target/release/remu.exe` rebuilt (1,618,432 B). Logs under
`target/p10e/gate-*.log`. No commits/pushes; outer Rust Studio untouched;
evidence under gitignored `target/p10e/`.

### 19.7 Sequential Codex plan (summary)

1. Host gfxstream Windows spike (build upstream source, verify physical GPU
   init on NVIDIA/AMD — go/no-go before protocol work).
2. Feature-gated gfxstream FFI wrapper + `GpuBackendKind::Gfxstream` off by
   default.
3. virtio-mmio SHM region + host-visible memory window; guest-visible SHM
   registers.
4. Virtio-gpu feature bits (VIRGL, RESOURCE_BLOB, CONTEXT_INIT, UUID), capsets
   (GFXSTREAM_VULKAN=3, GFXSTREAM_GLES=8), config `NUM_CAPSETS`, blob protocol.
5. 3D command routing (`CTX_*`, `RESOURCE_CREATE_3D`, `TRANSFER_*_3D`,
   `SUBMIT_3D`, blob map/unmap/scanout) with fence completion.
6. Blob scanout/host present; pixel verification against existing DRM/KMS tests.
7. Opt-in Android 17 gfxstream guest properties (`egl=emulation`,
   `vulkan=ranchu`), SELinux Enforcing, transport verification; no guest image
   or APEX modification unless required.
8. Re-run 4-profile baseline + host GPU utilisation counters; update docs;
   run offline gates; do not commit/push.

Acceptance criteria (full list in `GPU_ACCELERATION_HANDOFF.md` section 15):
renderer init must name the physical NVIDIA/AMD adapter (never SwiftShader/
lavapipe while claiming acceleration); guest `dumpsys SurfaceFlinger`/`dumpsys
gpu`/`vkjson` must show the host-backed gfxstream renderer instead of
SwiftShader; guest debugfs must show `virgl: yes`/`resource blob: yes`/`cap
sets: N>0`; Windows GPU engine counters must show physical-GPU activity during
a guest GPU workload; screenshot pixel checks must pass; software-2d default
must remain unchanged with all existing tests green.

## Phase 10E.2B verified host operations

`remu renderer` defaults to software-2d. Only explicit gfxstream or auto
diagnostics can launch the native worker. The info command reports build
support without loading a library. HostDisplay remains the presentation
interface. Android still sees VERSION_1, zero capsets and the 2D command set.

The fixed probe creates Vulkan context 1 and a 64×64 RGBA8 render target,
attaches it, obtains per-resource Vulkan UUIDs, writes a deterministic pattern,
clears the iovec backing, reads it back and compares every byte. A separate
HOST3D mappable ring blob (blob ID 0) tests cached host mapping. The sole
submitted opcode is GFXSTREAM_PLACEHOLDER_COMMAND_VK (0xf002). Its global
fence tests completion delivery without outstanding rendering work. These
checks establish transfers, command dispatch and callback delivery. They do
not prove shader execution, asynchronous GPU ordering or Android acceleration.
Capset discovery alone does not establish working guest GLES or composer.
See section 19 of GPU_ACCELERATION_HANDOFF.md for the implementation sequence.

## Phase 10E.2C.2 development queue

The diagnostic sends split control descriptors through VirtioGpu, VirtQueue,
GuestMemory, add_used and the existing notify return path. Its private
synthetic selection models VIRGL and CONTEXT_INIT. Public features remain
VERSION_1 and config offset 12 stays zero. No incomplete capset is offered.
The harness does not exercise WHPX interrupt injection.

The processor in remu-gpu/src/experimental.rs handles capability metadata
and data, context create/destroy and attach/detach, 3D resource create,
unref, scatter/gather backing attach/detach and transfers both ways.
Only level-zero full RGBA8 render targets with tight rows are implemented.
The offset selects the first byte in the backing list. Global fence requests
wait for the native callback before used-ring publication. A lost callback
leaves the chain pending and requires a restart. No asynchronous queue,
ring-indexed fences, submit, guest blob commands, scanout or ASG are exposed.

Two release workers each passed three epochs with guest ID reuse. Fresh
native IDs avoid relying on prompt color-buffer deletion. Actual guest DRM
capset prefixes, two-ring requests and both candidate stream paths are
recorded in GPU_ACCELERATION_HANDOFF.md section 20.

## Phase 10E.2C.3 shared memory and ASG

The private split queue exercises CREATE_BLOB, MAP_BLOB, UNMAP_BLOB,
attachment, unref and SUBMIT_3D create/ping in addition to the C.2 path.
A worker-local WHPX test CPU uses a real ID-zero gfxstream ring. Only a
fixed type-1 clientFlags write reaches the consumer. The split queue and
probe are separate producers. Android has no renderer session, host window,
capsets or 3D feature bits. The production display remains software-2d.

A single pending chain holds validated output descriptors until the exact
global or context/ring callback arrives. The harness drives completion
without another kick. Guest IRQ wakeup, multiple in-flight submissions,
general ASG traffic, guest imports and accelerated scanout remain open.
See GPU_ACCELERATION_HANDOFF.md section 21 for protocol and evidence.

## Phase 10E.2E.2 live presentation and ownership

Software-2d remains the default. Explicit live gfxstream runs Android
ANGLE over the physical Vulkan device. Keep section 34 of
GPU_ACCELERATION_HANDOFF.md as the current reference. The live queue
uses native zero initialization before attachment, explicit transfer
results, quarantined IDs and synchronized full-image reads. A packed
portable loop converts RGBA to opaque Win32 pixels. Full-panel buffers
exchange under the display lock without a second host copy. ASG may
rewrite the same ID at any time, so neither repeated IDs nor shared
ownership justify skipping a read or inferring producer completion.

Live Android GEM release can follow context exit. Detach the ASG
consumer independently from its mapped resource. Refuse new submissions
on the detached stream, and revoke backing on unmap/unref or reset.
Guest scanout data can change without a new virtio SUBMIT. Never use
resource ID equality as a substitute for synchronization. The six-run
measurement before the teardown and IRQ corrections put median readback,
conversion and host handoff at 1.5555, 0.2799 and 0.0453 ms per frame.
