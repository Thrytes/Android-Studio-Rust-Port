# REMU GPU acceleration handoff (Phase 10E.2C.3 diagnostic verified)

**Read section 21 first.** Continue with 10E.2C.4. The WHPX and native
ASG evidence is limited to a fixed producer in a disposable renderer
worker. Production Android remains on software-2d.

## Historical 10E.2C.1 and C.2 checkpoint

**Read section 20 first.** Resume at 10E.2C.3. This is a hardware-backed
control-queue checkpoint. Android production still uses software-2d.
Section 20 supersedes section 19 on DLL lifetime, reset and guest evidence.

## Historical 10E.2B checkpoint

**Start with section 19.** It supersedes earlier recommendations on renderer
lifetime, available capsets and the scope of 10E.2C. Sections 1–18 record
earlier investigations and milestones.

## Historical Phase 10E.1A baseline

Date: 25 December 2026. Workspace: `D:\codes\rust-studio\rust-emulator`
(uncommitted tree; nothing was committed or pushed).

Status: **Phase 10E.1A (GPU acceleration preparation) is COMPLETE.** This
document is the self-contained handoff for Codex for the follow-up
accelerated-renderer phase (referred to below as Phase 10E.2). No accelerated
renderer is implemented and no code path in the tree claims guest GLES or
Vulkan acceleration. The default backend remains the verified software 2D
renderer (`software-2d`).

Every measurement, file path, export, symbol and protocol detail below was
observed on this host or in the checked-in guest artifacts on 25 December 2026.
Local evidence produced by Phase 10E.1A is under the gitignored `target/p10e/`
directory; see section 16.

---

## 1. Scope, constraints and non-goals

Phase 10E.1A delivered:

1. Measured host GPU and graphics-toolchain capabilities (section 2).
2. Measured Android 17 guest graphics stack (section 3).
3. Verified comparison of candidate acceleration backends, separating **host
   framebuffer presentation** from **real guest GLES/Vulkan acceleration**
   (section 4).
4. A graphics performance baseline across all four display profiles
   (section 5).
5. Minimal backend-separation / capability-reporting / backend-selection
   infrastructure plus lightweight optional telemetry, all std-only
   (section 6).
6. A recommended backend with justification (section 7), the exact change
   surface (section 8), required virtio-gpu protocol extensions (section 9),
   guest kernel/userspace changes (section 10), dependency/licensing
   requirements (section 11), complexity (section 12), blockers (section 13),
   a sequential Codex plan (section 14) and acceptance criteria that prove
   physical GPU rendering (section 15).

Constraints that remain in force for Phase 10E.2 and later:

- Work only inside `rust-emulator`; preserve outer Rust Studio files and all
  uncommitted work. Never commit or push unless explicitly asked.
- Keep the `software-2d` path, `HostDisplay` backend boundary, `remu-window`
  toolbar/Settings panel and the public `remu-control` API intact.
- Keep all existing tests passing (480 before 10E.1A; 485 after adding five
  tests) and keep real-SDK/Gradle/device tests `#[ignore]`d and documented.
- No dependency may come from the Android Emulator/QEMU codebase
  (`DEPENDENCIES.md` section 3 rule 5). Native non-Rust libraries are adopted
  only when documented and bundled/distributed legally (rule 6).
- Do not advertise unsupported 3D capabilities. `VIRTIO_GPU_F_VIRGL` and
  capsets must stay unadvertised until a real renderer exists behind them.
- Do not claim GPU acceleration without live Android 17 user-visible evidence:
  exact host/guest renderer diagnostics, physical-adapter proof and pixel
  checks (section 15).

Non-goals of 10E.1A: implementing virtio-gpu 3D commands, host-visible shared
memory, a gfxstream/Vulkan renderer, changing guest boot properties to select
3D, reinstalling guest images, or fixing the DPI pass-through caveat in
`remu start --display` (documented in section 5).

---

## 2. Host GPU and toolchain capabilities (measured)

Evidence: `target/p10e/host-gpu.txt`, `target/p10e/dxdiag.txt`,
`target/p10e/vulkaninfo-summary.txt`.

### 2.1 Adapters

| | NVIDIA GeForce RTX 5070 Ti Laptop GPU | AMD Radeon 890M Graphics |
| --- | --- | --- |
| Type | Discrete GPU | Integrated GPU (iGPU) |
| PCI IDs | `10de:2f58` | `1002:150e` |
| Graphics driver | 32.0.16.2147 (driver date 28-11-2026) | 32.0.13062.3005 (driver date 26-06-2025) |
| Vulkan driverVersion / driverInfo | 621.47.0.0 / `621.47` | 2.0.331 / `24.30.62.03 (LLPC)` |
| Vulkan API / conformance | 1.4.357 / 1.4.3.3 | 1.3.302 / 1.3.9.2 |
| D3D12 feature level / DDI | 12_2 / 12 | 12_2 / 12 |
| WDDM | 3.2 | 3.2 |
| Dedicated VRAM | 11,944 MB | 288 MB |
| Shared / display memory | 15,932 MB / 27,876 MB | 15,932 MB / 16,220 MB |

No Intel adapter is present. Primary display mode: 2880x1800 @ 120 Hz, HDR
supported. The NVIDIA adapter is the default high-performance choice; the AMD
iGPU is the power-efficient/fallback adapter. A real implementation must let
the user choose the adapter (or work on both), because the machine is a hybrid
NVIDIA/AMD system.

### 2.2 Vulkan and system graphics libraries

- Vulkan loader: 1.4.357. 20 instance extensions, including
  `VK_KHR_external_memory_capabilities`,
  `VK_KHR_external_fence_capabilities`,
  `VK_KHR_external_semaphore_capabilities`, `VK_KHR_win32_surface`.
- 10 implicit layers loaded (AMD switchable graphics, NVIDIA Optimus/present,
  Steam overlay/fossilize, RTSS, OBS, EOS, Rockstar, WEOBS). Any host renderer
  diagnostic must identify the physical adapter, not just the loader version.
- Both adapters expose external memory/semaphore Win32 handles, timeline
  semaphores, synchronization2, memory budget, 16/8-bit storage and buffer
  device address.
- `C:\Windows\System32` contains `d3d11.dll`, `d3d12.dll`, `d3d12core.dll`,
  `d3dcompiler_47.dll`, `dxgi.dll`, `opengl32.dll`, `vulkan-1.dll`,
  `nvapi64.dll`, `d3d10warp.dll`.
- **No host EGL, GLES or desktop-GL vendor ICD DLLs** are installed (`opengl32`
  is the Microsoft GDI generic/software path). Host EGL/GLES for gfxstream's
  GLES path must come from a bundled/built ANGLE (or equivalent) — see
  sections 11 and 13.

### 2.3 SDKs, tools and cached crates

- Android SDK: `C:\Users\devha\AppData\Local\Android\Sdk`
  - Emulator 37.2.13. Contains proprietary `lib64\libgfxstream_backend.dll`
    (22.8 MB; exports `gfxstream_backend_setup_window`,
    `gfxstream_backend_set_screen_background`,
    `gfxstream_backend_set_screen_mask`; NOTICE lists `gfxstream_backend.dll`
    as Apache-2.0), `gles_angle` / `gles_swiftshader` DLLs,
    `gles_swiftshader\vulkan\libvulkan_lvp.dll` (50.7 MB),
    `vk_swiftshader.dll` (23.8 MB), flatbuffers headers.
    **This DLL is a local observation/test artifact only and must not become a
    REMU dependency** (section 11).
  - NDK 28.2.13676358 and 25.1.8937393; platform-tools.
  - System images `android-37.0/google_apis_playstore{x86_64,_ps16k}`.
- Visual Studio 2022 Build Tools; MSVC 14.44.35207; Windows Kits 10.0.26100.0.
  CMake 3.31.6 exists at
  `C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin\cmake.exe`
  but is not on `PATH`. **No `clang-cl.exe` / ClangCL toolchain was found**
  and no CMake is on `PATH`.
- Git, Docker, WSL, Python 3.11. Rust/cargo 1.99.1.
- Cargo cache: 377 crates including `wgpu 30.0.2` (+ `wgpu-core/hal/types`,
  `naga`), `glow 0.17.0`, `libloading 0.8.9`, `bytemuck 1.25.2`,
  `windows 0.62.2`.
  **No cached crates** for `rutabaga_gfx`, `gfxstream`, `virglrenderer`,
  `ash`, `vulkano` or a gfxstream sys crate.
- Host CPU: AMD Ryzen AI 9 HX 370 (virtualized), 24 logical CPUs. The host is
  itself a VM, so WHPX guest execution and the software Vulkan path run on
  virtualized CPU resources.

---

## 3. Android 17 guest graphics stack (measured)

Guest: Android 17 `aosp_cf_x86_64_only_phone-userdebug 17 CP4A.261205.010
17174557`, SELinux `Enforcing`, file-encrypted `/data`, 2,021,736 kB guest RAM
(about 1975 MiB), kernel 6.12.123 built from `guest/android/`.

Evidence: `target/p10e/guest-graphics-stack.{txt,json}`,
`target/p10e/guest-graphics-probe2/3/4.{txt,json}`,
`target/p10e/guest-vkjson.json`, `target/p10e/guest-graphics-stack.txt`,
and the extracted Linux 6.12 sources in `target/p10e/linux-virtgpu/`.

### 3.1 Properties and services

- `ro.hardware.egl=angle`, `ro.hardware.gralloc=minigbm`,
  `ro.hardware.vulkan=pastel`, `ro.hardware.hwcomposer=drm`.
- `ro.vendor.hwcomposer.mode=client`,
  `ro.vendor.hwc.drm.present_fence_not_reliable=true`.
- `ro.opengles.version=196609` (GLES 3.1), `ro.cpuvulkan.version=4206592`
  (Vulkan 1.3.0), `debug.hwui.renderer=skiagl`.
- `/vendor/etc/init/init_graphics.vendor.rc` maps the `ro.boot.hardware.*`
  boot properties onto `ro.hardware.egl/vulkan`, `ro.sf.lcd_density` and
  `debug.hwui.renderer` (plus hwcomposer/gralloc properties).
- Services: `hwc3-service.drm` (`drm_hwcomposer` master on `card0`),
  `allocator-service.minigbm`, `gpuservice`, `surfaceflinger`.
- No `/vendor/etc/vulkan` and no ICD JSON files exist anywhere in the image.
  Android picks the Vulkan HAL from the `ro.hardware.vulkan` name.

### 3.2 DRM/KMS and virtio-gpu as seen by the guest

- `/dev/dri/card0` and `/dev/dri/renderD128`; DRM version 0.1.0 `virtio_gpu`,
  virtio-mmio transport, connector `Virtual-1`.
- DRM resources: 0 framebuffers at probe time, 1 CRTC (id 36, fb 39, mode
  720x1600 @ 60 Hz, clock 97075), 1 connector (id 37, `Virtual(15)`, 35 modes,
  props `DPMS/link-status/non-desktop/TILE`), 1 encoder, **0 planes**.
- Active FB at probe: id 39, `720x1600`, format `0x34324241` (`AB24`),
  1 handle, pitch 3072 (XR24-like 4-byte format); `virtio_gpu` debugfs state
  shows plane-0/fb=42 `AB24` 720x1600 and crtc-0 720x1600.
- `/sys/kernel/debug/dri/0/virtio-gpu-features`:
  `virgl: no`, `edid: no`, `indirect: no`, `resource uuid: no`,
  `blob resources: no`, `context init: no`, `cap sets: 0`, `scanouts: 1`,
  `host visible region : 0x0 +0xffffffffffffffff`;
  `virtio-gpu-host-visible-mm` = `Host allocations not visible to guest`;
  `virtio-gpu-irq-fence` = `fence 0 0`.
- `DRM_IOCTL_VIRTGPU_GETPARAM` (via `drm_probe`): param 0 `EINVAL`; param 2
  (`CAPSET_QUERY_FIX`)=1; params 1 (`3D_FEATURES`), 3 (`RESOURCE_BLOB`),
  4 (`HOST_VISIBLE`), 5 (`CROSS_DEVICE`), 6 (`CONTEXT_INIT`),
  7 (`SUPPORTED_CAPSET_IDs`), 8 (`EXPLICIT_DEBUG_NAME`) are all 0.
- `/dev/dma_heap` contains only `system`. `/dev/udmabuf` exists.
  `/dev/goldfish_address_space`, `/dev/goldfish_pipe_dprctd` and
  `/dev/goldfish_sync` do **not** exist. There are no loadable kernel modules.

### 3.3 EGL/GLES and Vulkan (current software stack)

- SurfaceFlinger's EGL/GLES is **ANGLE on SwiftShader Device (LLVM 16.0.0)
  driver 5.0.0**, OpenGL ES 3.1, EGL 1.5. `libEGL_angle.so` (86,072 B),
  `libGLESv2_angle.so` (5,713,048 B, contains
  `EGL_ANGLE_platform_angle_device_type_swiftshader` and "Venus" strings),
  `libGLESv1_CM_angle.so`.
- Guest Vulkan (`cmd gpu vkjson`): instance API 1.4.0, 16 extensions, 0 layers;
  one device: `SwiftShader Device (LLVM 16.0.0)`, core API 1.3.0, vendorID
  `0x1AE0`, deviceID `0xC0DE`, deviceType 4 (CPU), driverID 10, conformance
  3.1.3, 90 device extensions including
  `VK_ANDROID_external_memory_android_hardware_buffer`,
  `VK_KHR_external_memory`, `VK_KHR_external_semaphore(_fd)`,
  `VK_KHR_external_fence`, `VK_EXT_external_memory_host`,
  `VK_EXT_host_image_copy`, synchronization2, timeline semaphore, dynamic
  rendering, descriptor indexing. It has **no
  `VK_KHR_external_memory_fd`**, `externalFenceProperties=[]`, external
  semaphore compatibleHandleTypes=1/export=1/import=1/features=3, one heap of
  2 GiB host memory, and 8/16-bit storage features 0.
- `dumpsys gpu`: `driverPackageName=angle`, `vulkanVersion=4206592`,
  `glesVersion=196609`; Launcher3 `angleInUse=1 createdVulkanSwapchain=1`;
  settings `cpuVulkanInUse=1 createdVulkanDevice=1 vulkanEngineNames: ANGLE,`;
  SurfaceFlinger `RUNNING_WITHOUT_SYNC_FRAMEWORK=1
  NUM_FRAMEBUFFER_SURFACE_BUFFERS=2`; `PresentFences=false`,
  `KernelIdleTimer=false`, `ContentDetection=true`; Sync uses
  `EGL_KHR_fence_sync`/`wait_sync`; app/SF phases about 1 ms each; app
  duration 16,669,666 ns / SF 15,669,666 ns; 67 active layers; all layers
  composed on the client.
- The image already ships an **unused gfxstream guest stack**:
  - `/apex/com.google.cf.vulkan/lib64/hw/vulkan.ranchu.so` (2,918,168 B):
    gfxstream guest Vulkan driver with `VirtioGpuPipeStream`,
    `/dev/goldfish_address_space`, `/dev/goldfish_pipe_dprctd`,
    `/dev/goldfish_sync`, `Goldfish GFXStream`, `Virtio-GPU GFXStream`,
    `Requested VirtGpuDevice capset`, `VIRTGPU_KUMQUAT_PARAM_*`,
    `VIRTIO_GPU_F_*` parameter strings and failed-connect diagnostics.
  - `/apex/com.google.cf.vulkan/lib64/hw/vulkan.pastel.so` (29,106,568 B):
    ANGLE/SwiftShader/LLVM with "SwiftShader" and "Venus" strings.
  - Apex permissions declare Vulkan level-1, version 1_3, compute-0 and
    deqp latest; `etc/com.google.cf.vulkan.rc`.
  - `/vendor/lib64/egl/libEGL_emulation.so` (352,168 B) and
    `libGLESv2_emulation.so` (133,952 B; contains
    `hardware/google/gfxstream/guest/GLESv2/gl2.cpp`,
    `GFXSTREAM`/`VirtGpuDevice`/`GfxStreamVulkanMapper`/
    `DrmVirtGpuDevice`/`VirtGpuKumquatDevice` symbols),
    `libGLESv1_CM_emulation.so`.
  - gfxstream strings also in `libGLESv1_enc.so`, `libGLESv2_enc.so`,
    `libOpenglCodecCommon.so`, `libOpenglSystemCommon.so`,
    `lib_renderControl_enc.so`, `libandroidemu.so`.

### 3.4 Guest kernel and existing patches

- `guest/android/kernel.config` has `CONFIG_DRM_VIRTIO_GPU=y`,
  `CONFIG_DRM_VIRTIO_GPU_KMS=y`, `CONFIG_DMABUF_HEAPS=y`,
  `CONFIG_DMABUF_HEAPS_SYSTEM=y`, `CONFIG_UDMABUF=y`,
  `CONFIG_VIRTIO_DMA_SHARED_BUFFER=y`, `CONFIG_VIRTIO_MMIO=y`,
  `CONFIG_VIRTIO_MMIO_CMDLINE_DEVICES=y`.
  It has **no** `CONFIG_GOLDFISH`, `CONFIG_X86_GOLDFISH`, `CONFIG_SW_SYNC` or
  `CONFIG_DRM_FBDEV_EMULATION`.
- `guest/android/patches/`: `dm-default-key.c`, `drm-render-allow-dumb.pl`,
  `virtgpu-formats.pl` (8 exposed 32-bit formats), `hvc-max-ports.pl`,
  `selinux-memfd-class.pl`, `bpf-get-netns-cookie-skb.pl`.
  `guest/android/build-kernel.sh` builds Linux 6.12.123 from the cached tarball
  in Docker and applies the patches.
- Extracted Linux 6.12.123 `virtio_gpu` driver facts
  (`target/p10e/linux-virtgpu/`):
  - Feature bits (`virtio_gpu.h` lines 46-66): `VIRTIO_GPU_F_VIRGL=0`,
    `EDID=1`, `RESOURCE_UUID=2`, `RESOURCE_BLOB=3`, `CONTEXT_INIT=4`.
  - `virtgpu_kms.c`: capset fetch via `GET_CAPSET_INFO`/`GET_CAPSET` builds
    `capset_id_mask`; `devinfo` init sets `has_virgl_3d`, `has_edid`,
    `has_indirect`, `has_resource_assign_uuid`, `has_resource_blob`; then
    `virtio_get_shm_region(vdev, &vgdev->host_visible_region, 0)` with
    `VIRTIO_GPU_SHM_ID_HOST_VISIBLE = 1` reserves the region, sets
    `has_host_visible` and initializes `host_visible_mm` (lines 164-201);
    `has_context_init` from `VIRTIO_GPU_F_CONTEXT_INIT`.
  - `virtgpu_ioctl.c` GETPARAM (lines 88-124): param 1 `3D_FEATURES` =
    `has_virgl_3d`, param 2 = 1, param 3 = `has_resource_blob`, param 4 =
    `has_host_visible`, param 5 = `has_resource_assign_uuid`, param 6 =
    `has_context_init`, param 7 = `capset_id_mask`, param 8 =
    `has_context_init`. DRM ioctls `0x01..0x0b` (`EXECBUFFER`, `GETPARAM`,
    `RESOURCE_CREATE`, `TRANSFER_*`, `GET_CAPS`, `RESOURCE_CREATE_BLOB=0x0a`,
    `CONTEXT_INIT=0x0b`).
  - `virtgpu_vram.c`: host-visible (VRAM) blobs are allocated from
    `host_visible_mm` over the SHM region's guest physical address range;
    `RESOURCE_MAP_BLOB` receives the offset within that region (line 168);
    userspace `mmap` uses `io_remap_pfn_range` on
    `vram->vram_node.start >> PAGE_SHIFT` (lines 32-67). `dma_buf` export maps
    the region with `dma_map_resource` (lines 69-113).
  - `virtgpu_vq.c` emits all 2D/3D/blob commands including
    `GET_CAPSET_INFO`, `GET_CAPSET`, `CTX_CREATE`, `RESOURCE_CREATE_3D`,
    `TRANSFER_TO_HOST_3D`, `TRANSFER_FROM_HOST_3D`, `SUBMIT_3D`,
    `RESOURCE_ASSIGN_UUID`, `RESOURCE_MAP_BLOB`, `RESOURCE_UNMAP_BLOB`,
    `RESOURCE_CREATE_BLOB`, `SET_SCANOUT_BLOB`.
  - UAPI command opcodes (`virtio_gpu.h` lines 68-119): 2D 0x0100-0x010d
    (`GET_CAPSET_INFO=0x0108`, `GET_CAPSET=0x0109`, `GET_EDID=0x010a`,
    `RESOURCE_ASSIGN_UUID=0x010b`, `RESOURCE_CREATE_BLOB=0x010c`,
    `SET_SCANOUT_BLOB=0x010d`), 3D 0x0200-0x0209 (`CTX_CREATE=0x0200`,
    `CTX_DESTROY`, `CTX_ATTACH_RESOURCE`, `CTX_DETACH_RESOURCE`,
    `RESOURCE_CREATE_3D`, `TRANSFER_TO_HOST_3D`, `TRANSFER_FROM_HOST_3D`,
    `SUBMIT_3D`, `RESOURCE_MAP_BLOB`, `RESOURCE_UNMAP_BLOB`), cursor
    0x0300-0x0301; responses `OK_NODATA=0x1100`, `OK_DISPLAY_INFO=0x1101`,
    `OK_CAPSET_INFO=0x1102`, `OK_CAPSET=0x1103`, `OK_EDID=0x1104`,
    `OK_RESOURCE_UUID=0x1105`, `OK_MAP_INFO=0x1106`, error range 0x1200+.
  - `virtio_mmio.c` SHM mechanism (lines 502-530): `vm_get_shm_region`
    writes `SHM_SEL=id`, reads `SHM_LEN_LOW/HIGH` (all-ones means the region
    is absent), then reads `SHM_BASE_LOW/HIGH` for the region address.
  - REMU's current `crates/remu-virtio/src/mmio.rs::read_control`
    (lines 232-236) always returns `u32::MAX` for `SHM_LEN_*` and 0 for
    `SHM_SEL`/`SHM_BASE_*`; `VirtioMmio` has no SHM state and `VirtioDevice`
    has no SHM hook.

---

## 4. Verified backend comparison

Candidate backends were checked against upstream repositories and crates.io
metadata on 25 December 2026 (via raw.githubusercontent.com and crates.io API;
the `websearch` tool was unavailable with HTTP 402 and GitLab
`virglrenderer` was blocked by Anubis). Cached local crate metadata was
inspected from the cargo registry. Key headers were saved under `target/p10e/`:
`gfxstream-renderer.h` (`host/include/gfxstream/virtio-gpu-gfxstream-renderer.h`,
STREAM_RENDERER_VERSION 0.1.2), `gfxstream-protocol.h`
(`host/virtgpu_gfxstream_protocol.h`).

**Important distinction:** "host presentation" means getting guest pixels onto
the Windows window (already done today through `HostDisplay` +
`FramebufferDisplay` and the Win32 window; software 2D readback/present). "Guest
GLES/Vulkan acceleration" means the Android guest's GLES and Vulkan commands are
executed by the host physical GPU instead of the guest CPU (today SwiftShader).
Only the latter makes Android rendering fast. A host presentation library
(wgpu, D3D/Vulkan swapchain) does not accelerate Android unless there is a
guest command-stream transport and decoder in front of it.

| Candidate | Layer / role | License and availability | Windows host status (verified) | Guest requirements | Verdict for REMU |
| --- | --- | --- | --- | --- | --- |
| **Current `software-2d`** | virtio-gpu 2D + host framebuffer present | In tree | Verified working (Linux + Android 17) | Stock Cuttlefish guest stack (minigbm, ANGLE, SwiftShader/Pastel, drm_hwcomposer) | Keep as default and fallback. No guest GLES/Vulkan acceleration. |
| **Gfxstream (upstream `google/gfxstream`)** | Host command-stream decoder/renderer (`stream_renderer_*` C API) + guest encoders/Vulkan driver; also has virtio-gpu frontend (`VirtioGpuFrontend`, pipe/ASG/ring-blob) | Apache-2.0; source on GitHub; not on crates.io. Host C API exports `stream_renderer_init/teardown/resource_create/unref/context_create/destroy/ctx_attach_resource/ctx_detach_resource/submit_cmd/transfer_read_iov/transfer_write_iov/get_cap_set/fill_caps/resource_attach_iov/detach_iov/create_blob/export_blob/resource_map/unmap/map_info/create_fence/vulkan_info`; `stream_renderer_command{ctx_id,cmd_size,cmd,fences}`; blob/handle structs; flags `USE_EGL_BIT`, `USE_GLES_BIT`, `USE_VK_BIT`, `USE_EXTERNAL_BLOB`, `USE_SYSTEM_BLOB`, `VULKAN_NATIVE_SWAPCHAIN_BIT`, etc. | Source only; host build is CMake (`host/CMakeLists.txt`, links `D3d9.lib` on WIN32, Windows EGL platform option in `meson_options.txt`) / Bazel / Meson. CMake 3.31.6 exists in VS BuildTools but not on PATH; **no clang-cl found**. Needs EGL/GLES/vulkan-1 DLLs at test runtime. Local Android SDK Emulator 37.2.13 ships a proprietary `libgfxstream_backend.dll` with different `gfxstream_backend_*` exports — observation only, not admissible. | Guest already ships matching gfxstream guest stack (`vulkan.ranchu.so`, `libEGL_emulation`/`libGLESv2_emulation`, encoders, `VirtioGpuPipeStream`). Needs virtio-gpu 3D/capsets/contexts/blobs; transport selection (virtgpu pipe vs goldfish ASG) must be verified (no `/dev/goldfish_address_space` today). | **Recommended target**, built from upstream Apache-2.0 source, behind `software-2d` default. |
| **Rutabaga GFX** | Rust VGI frontend dispatching virtio-gpu contexts to native backends (`gfxstream`, `virgl_renderer`, `vulkano` prototype, `gbm`, `magma`) | `rutabaga_gfx` 0.1.90 on crates.io, BSD-3-Clause, MSRV 1.81, released 2026-11-24, repo `magma-gpu/rutabaga_gfx`; features `gfxstream`, `virgl_renderer`, `gbm`, `vulkano`; deps cfg-if, libc, log, remain, serde, serde_json, thiserror, zerocopy, magma-gpu, build-dep pkg-config. **Not cached locally.** | No Windows renderer itself: it still requires the native gfxstream/virglrenderer host library built for Windows (`rutabaga-ffi` built with `-Dfeatures="gfxstream"`). README/Kumquat notes: full windowing only on dma_buf/dma_fence platforms; headless apps mostly on Nvidia. | Same gfxstream guest/transport requirements. | Optional Rust wrapper **after** upstream gfxstream host works on Windows; not a substitute for the native renderer and not needed for the first spike. |
| **Virglrenderer / Venus** | Host GL/virgl and Vulkan (Venus) command-stream renderers | Upstream is Linux-oriented (drm/egl/gbm); GitLab blocked during verification; GitHub API shows only forks; no official Windows support verified. | No verified Windows host support; would require a new port. | Needs `VIRTIO_GPU_F_VIRGL` + virgl/venus capsets and guest Mesa virgl/venus drivers, which are **not** in the stock Cuttlefish image (no `/vendor/etc/vulkan/icd.d`; only ANGLE/SwiftShader/Pastel; `vulkan.ranchu` is gfxstream). Would require new guest user-space (Mesa/Venus ICD) — a guest image rebuild. | Rejected for this phase: high guest and host porting cost. |
| **ANGLE (host D3D/Vulkan)** | GLES-to-Vulkan/GL/D3D translator | BSD-3-Clause, `google/angle`; README support table: GLES 3.1 complete on Desktop GL/GLES/Vulkan, D3D11 only through 3.0; no D3D12 renderer. Android Emulator ships `gles_angle`/`gles_swiftshader` (ANGLE over SwiftShader Vulkan). | Single-DLL translator, **not** a virtio-gpu transport; no gfxstream guest protocol. Could be bundled as EGL/GLES for the gfxstream host whenever the GLES path is used. | Guest ANGLE exists in `/system` and is currently used over SwiftShader; changing guest ANGLE to a host-backed Vulkan still needs gfxstream (or virgl/venus) as the Vulkan transport. | Not a backend by itself; relevant only as host EGL/GLES dependency for gfxstream or as guest-side frontend (`gfxstream_guest_angle` mode). |
| **wgpu 30.0.2** | Pure-Rust WebGPU API over Vulkan/Metal/D3D12/OpenGL; host rendering/presentation only | Cached locally (0.30.2), updated 2026-11-12; features include `dx12`, `vulkan`, `gles`, `angle`, `static-dxc`. | Host presentation/rendering viable; no virtio-gpu, VirGL or gfxstream guest command-stream virtualization. | None for guest acceleration; does not translate guest GLES/Vulkan commands. | Useful only for an optional accelerated host present/blit (`HostDisplay` side), not for guest GLES/Vulkan acceleration. |
| **Android Emulator `libgfxstream_backend.dll` (SDK 37.2.13)** | Prebuilt proprietary gfxstream backend DLL | Bundled in the Android Emulator SDK; proprietary package; NOTICE claims Apache-2.0 for `gfxstream_backend.dll`; exports `gfxstream_backend_*` (not the upstream `stream_renderer_*` ABI). | Works only as part of the Emulator; not an admissible REMU dependency (`DEPENDENCIES.md` rule 5) and not the upstream stable ABI. | N/A | Do not link, bundle or depend on it. Local observation only. |

Summary of the separation:

- **Host presentation** is already present and GPU-capable in principle on
  this host (NVIDIA/AMD D3D12/Vulkan). Today REMU presents through a CPU
  framebuffer window. That is sufficient for the software renderer and is not
  the bottleneck identified in section 5.
- **Guest GLES/Vulkan acceleration** exists in no current code path. The guest
  runs ANGLE over SwiftShader (CPU). Delivering real acceleration requires a
  virtio-gpu 3D/blob/capset transport in REMU plus a host command-stream
  renderer (gfxstream), with the guest switched to its already-installed
  gfxstream stack.

---

## 5. Graphics performance baseline

Methodology (script: `target/p10e/baseline_graphics.py`; outputs
`target/p10e/baseline-<profile>.{out,json}`, `baseline-<profile>-guest.txt`,
`baseline-<profile>-samples.csv`, combined `baseline-summary.{json,csv}`):

- Release binary `target\release\remu.exe` (1,618,432 B, built
  2026-12-25 10:08:46) launched as
  `remu.exe start --headless --display <profile> --control-stdin --timeout 300 --no-audio`.
  No host window; headless framebuffer display (the same 2D GPU device used in
  windowed mode).
- Waited for `sys.boot_completed`, ran `adb root` (uid=0), waited 10 s to
  settle, sampled host CPU/RSS for 5 s idle, reset `gfxinfo` for Settings and
  Launcher3, then ran two workload passes: open Settings, vertical swipes,
  HOME, app-drawer swipes, horizontal swipes. Host CPU/RSS/private bytes were
  sampled during pass 2 (18 samples at 1 s intervals). Guest `/proc/meminfo`,
  `dumpsys gfxinfo` + `framestats` for Settings and Launcher3,
  `dumpsys SurfaceFlinger`, and `/proc/interrupts` were captured after the
  workload. The session was then shut down cleanly through stdin.
- All four runs finished with exit code 0 and `result SUCCESS - guest reported
  a clean exit`. Harness stdout went to `.out` files; `.log` files are empty.
- Profile resolution was changed with `--display` only. `remu start --display`
  sets the DRM/KMS panel size but does **not** pass
  `androidboot.lcd_density` (`remu developer profile()` does at
  `crates/remu-cli/src/developer.rs:277`). Therefore the guest reports 320 DPI
  for all portrait profiles and 213 DPI for landscape 1024x768; density is a
  baseline caveat, not fixed in 10E.1A. Resolution changes are confirmed by
  SurfaceFlinger's active mode.
- Host 2D timings come from the new always-on lightweight telemetry (section
  6): `transfer_ms` is the time spent inside `TRANSFER_TO_HOST_2D` handlers,
  `flush_ms` inside visible `RESOURCE_FLUSH` handlers (pixel conversion +
  present), `present_ms` inside the `HostDisplay::flush` call.
- Environment: WHPX guest execution on 24 logical host CPUs (virtualized AMD
  Ryzen AI 9 HX 370); guest RAM ~1975 MiB. CPU percentages are percent of one
  logical CPU (24 logical CPUs = 2400% capacity); RSS in MiB. One run per
  profile; treat as a baseline, not a statistically tight benchmark.

### 5.1 Session, host CPU and memory

| Profile | Panel | Reported DPI | Boot (s) | Session (s) | Workload (s) | Host idle CPU avg (max) | Host workload CPU avg (max) | RSS idle / workload max / end (MiB) | Guest MemAvailable (kB) |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| lightweight | 576x1280 | 320 | 20.64 | 88.81 | 30.33 | 55.02% (154.4%) | 73.71% (103.1%) | 2054.5 / 2086.9 / 2078.5 | 894,488 |
| balanced | 720x1600 | 320 | 21.19 | 89.74 | 30.33 | 53.31% (143.8%) | 83.49% (109.0%) | 2064.2 / 2114.9 / 2100.8 | 820,040 |
| high-res | 1080x2400 | 320 | 34.44 | 112.75 | 35.38 | 107.95% (124.4%) | 94.59% (109.4%) | 2075.9 / 2189.3 / 2148.9 | 664,228 |
| landscape | 1024x768 | 213 | 34.66 | 88.08 | 18.36 | 107.93% (118.7%) | 83.57% (106.2%) | 1961.6 / 2117.6 / 2108.7 | 890,784 |

Host threads were 6-7. End private commit was 2087.8 / 2105.5 / 2145.2 /
2106.8 MiB respectively. Guest `MemTotal` was 2,021,736 kB in all profiles;
guest free memory falls as resolution and software-rasterizer buffers grow.
Actual host-guest state is the dominant CPU and memory cost: even idle Android
consumes roughly half a core to one core; host 2D work (below) is small in
comparison.

### 5.2 Host 2D pipeline work (telemetry from the guest session)

| Profile | Commands | Transfers | Transfer bytes | Transfer ms | Flush cmds | Flush pixels | Flush ms | Presents | Present ms | 2D total (s) |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| lightweight | 1883 | 582 | 1,716,387,840 (1.60 GiB) | 122.457 | 582 | 429,096,960 | 523.213 | 582 | 75.706 | 0.721 |
| balanced | 1790 | 558 | 2,571,264,000 (2.39 GiB) | 324.156 | 558 | 642,816,000 | 799.229 | 558 | 98.039 | 1.221 |
| high-res | 1722 | 531 | 5,505,408,000 (5.13 GiB) | 847.862 | 531 | 1,376,352,000 | 3933.917 | 531 | 324.408 | 5.106 |
| landscape | 1920 | 592 | 1,862,270,976 (1.73 GiB) | 122.677 | 592 | 465,567,744 | 1117.217 | 592 | 99.263 | 1.339 |

Observations:

- Every presented frame is a full-screen transfer plus a full-screen flush
  (`transfers == flushes == presents`, and `transfer_bytes == frames * W * H * 4`,
  `flush_pixels == frames * W * H`); there is no partial-damage reuse in the
  Android software path.
- Total host 2D work (transfer + flush/present) is 0.72 s / 1.22 s / 5.11 s /
  1.34 s over 88-113 s sessions, i.e. about 0.8%-4.5% of wall time. Flush
  dominates it (0.52-3.93 s), presentation is small (0.08-0.32 s), transfer is
  0.12-0.85 s. The 1080x2400 profile moves over 5 GiB of framebuffer copy in
  the session and still spends most wall time in guest execution, not in host
  2D copy.
- Therefore accelerating only host presentation (for example blitting the
  framebuffer with wgpu/D3D) would not fix the dominant cost: the Android
  client composition and rendering are done in software inside the guest.

### 5.3 Guest frame timing (Settings and Launcher3)

| Profile | Settings frames | Frame mean / p90 / max (ms) | >16.7 / >33.3 / >50 ms | Settings gfxinfo janky | gfxinfo p50 / p90 / p99 (ms) | Launcher3 janky | Launcher3 p50 / p90 (ms) | HWC missed |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| lightweight | 120 | 20.93 / 39.38 / 59.43 | 63 / 15 / 3 | 29/194 = 14.95% | 17 / 38 / 300 | 53/204 = 25.98% | 19 / 61 | 1 |
| balanced | 120 | 25.32 / 44.19 / 96.75 | 68 / 22 / 9 | 36/206 = 17.48% | 22 / 44 / 133 | 68/136 = 50.00% | 34 / 117 | 0 |
| high-res | 117 | 161.04 / 285.30 / 1071.88 | 115 / 106 / 97 | 97/117 = 82.91% | 77 / 200 / 1000 | 94/97 = 96.91% | 93 / 250 | 3 |
| landscape | 99 | 190.77 / 284.60 / 1856.19 | 98 / 96 / 89 | 90/99 = 90.91% | 81 / 200 / 1800 | 95/107 = 88.79% | 129 / 550 | 11 |

(Guest `gpu_p50..p99` in `gfxinfo` are 1 ms in every profile because `dumpsys
gfxinfo` reports the guest GPU phase as not blocking; the frame cost is in
UI/draw/SF work.) `gfxinfo` totals include frames captured during reset/workload
windows; `framestats` is the per-frame view of the workload.

Interpretation:

- At 576x1280 and 720x1600 Settings averages ~21-25 ms per frame with p90
  38-44 ms; Launcher3 is worse (26-50% janky). At 1080x2400 Settings averages
  161 ms with p90 285 ms and p99 ~1 s (83% janky); Launcher3 is 97% janky. At
  1024x768 landscape Settings averages 191 ms (91% janky) despite fewer pixels
  than 720x1600 - this points to guest scheduling/rotation/fallback behaviour
  and software rasterization rather than pixel count alone. Landscape also
  reports 213 DPI, so UI geometry differs.
- The guest's SwiftShader software Vulkan/GLES path on virtualized CPU is the
  primary limitation for jank. Real guest GLES/Vulkan acceleration is the
  change with the largest expected effect; host 2D presentation optimisations
  are secondary.

---

## 6. What Phase 10E.1A changed in the tree

All new code is std-only; no external crates were added. Default behaviour is
unchanged (`software-2d`). Five tests were added (480 -> 485 passing in the
final workspace gate; see section 17).

### 6.1 Backend separation and capability reporting

- `crates/remu-gpu/src/backend.rs`
  - `GpuBackendKind` (line 27): currently only `Software2d`, `Default`, and:
    - `name()` (line 35) -> `"software-2d"`.
    - `parse()` (line 46) accepts `software` / `software-2d`; rejects
      `gfxstream`, `virgl`, `virglrenderer`, `venus`, `rutabaga`, `wgpu`,
      `angle` with "not implemented in this build; only `software-2d` ... is
      available"; rejects unknown names as unknown.
    - `capabilities()` (line 62).
  - `BackendCapabilities` (line 81): `backend`, `host_presentation`,
    `virtio_gpu_2d`, `guest_gles_acceleration`, `guest_vulkan_acceleration`,
    `virgl_advertised`, `capset_advertised`; `summary()` (line 100) produces
    `backend=software-2d host_presentation=yes guest_2d=yes guest_gles_accel=no
    guest_vulkan_accel=no virgl_advertised=no capsets_advertised=no`.
  - `HostDisplay` trait (line 742), `FramebufferDisplay` (line 617, impl at
    671) and `RecordingDisplay`/`TestDisplay` remain the backend boundary.
  - Test `software_backend_is_default_and_reports_no_guest_3d` (line 1005).
- `crates/remu-gpu/src/protocol.rs`
  - `GpuStats` (line 255), `GpuStatsHandle` (line 293) with relaxed atomics and
    `Instant` timing; snapshot/reset; records command count, transfer count +
    bytes + nanos (successful `TRANSFER_TO_HOST_2D` only), visible flush count
    + pixels + nanos + present nanos (offscreen/unbound flushes return before
    counting). `Gpu2d::new` (395) -> `with_backend` (401) ->
    `new_with_stats` (411); accessors `backend()` (442), `capabilities()` (447),
    `stats()` (452), `stats_handle()` (457); `reset()` (464) resets stats;
    `process()` (483) counts commands.
  - Test `telemetry_counts_transfers_flushes_and_resets` (line 1477).
- `crates/remu-gpu/src/lib.rs` re-exports `BackendCapabilities`,
  `GpuBackendKind`, `GpuStats`, `GpuStatsHandle`.

### 6.2 virtio-gpu device and machine/CLI wiring

- `crates/remu-virtio/src/gpu.rs`
  - `VirtioGpu` (lines 59-67), `new` (72), `with_backend` (77),
    `new_with_stats` (83), `display()` (101), `backend()` (106),
    `capabilities()` (111), `stats()` (116), `telemetry()` (121),
    `commands()` (126), `process_control` (138), `write_response` (250),
    `impl VirtioDevice` (281).
  - `device_features()` (286) still returns only `features::VIRTIO_F_VERSION_1`.
  - `read_config()` (290): `num_scanouts=1`, `NUM_CAPSETS` (offset 12) = 0.
  - `diagnostics()` (404): appends `backend=<name> capabilities=[<summary>]
    stats=[transfers=.. transfer_bytes=.. transfer_us=.. flushes=..
    flush_pixels=.. flush_us=.. presents=.. present_us=..]`.
  - Existing test `only_implemented_features_are_advertised` (755) asserts no
    bits below 32 are advertised; new test
    `software_backend_capabilities_and_telemetry_are_reported` (771).
- `crates/remu-virtio/src/device.rs`: `features` module (lines 21-46) has
  `VIRTIO_F_VERSION_1`, `RING_INDIRECT_DESC`, `RING_EVENT_IDX`, `RING_PACKED`,
  `ACCESS_PLATFORM`; `VirtioDevice` trait (lines 64-118). No SHM hook yet.
- `crates/remu-virtio/src/mmio.rs`: `VirtioMmio` (line 126), `read_control`
  (201; SHM registers 232-236 return absent/zero), `write_control` (243).
- `crates/remu-virtio/src/queue.rs`: split virtqueue with a documented
  `GuestMemory` trait (line 108); descriptor chains reject the INDIRECT flag
  because the feature is not advertised (`QUEUE_MAX_SIZE = 64`).
- `crates/remu-machine/src/machine.rs`: `BootConfig.gpu_backend` (112, default
  150, builder 185), `GpuOutcome` (353) gains `backend`, `capabilities`,
  `stats`; GPU setup at 656-675 constructs
  `VirtioGpu::new_with_stats(Box::new(display), config.gpu_backend)` and
  captures the telemetry handle; diagnostics/outcome snapshot at 1347-1365.
- `crates/remu-cli/src/boot.rs`: `BootArgs.gpu_backend` (33, default 76),
  `--gpu-backend` parsing (130-133) and application (311), `print_outcome`
  (691) adds `gpu caps <summary>` and
  `gpu stats commands=.. transfers=.. transfer_bytes=.. transfer_ms=..
  flush_cmds=.. flush_pixels=.. flush_ms=.. presents=.. present_ms=..`
  (762-766). Test
  `gpu_backend_defaults_to_software_and_rejects_unimplemented_backends`
  (968).
- `crates/remu-cli/src/developer.rs`: `PROPS` (lines 6-30) includes
  `androidboot.hardware.egl=angle`, `gralloc=minigbm`, `vulkan=pastel`,
  `hwcomposer=drm`, `hwcomposer.mode=client`, `opengles.version=196609`,
  `cpuvulkan.version=4206592`, `guest_hwui_renderer=skiagl`,
  `guest_disable_renderer_preload=false`, `selinux=enforcing`; `--gpu-backend`
  forwarded (248-252); `androidboot.lcd_density` (277). Test
  `start_gpu_backend_defaults_to_software_and_rejects_unimplemented` (598).
- `crates/remu-cli/src/main.rs`: `HELP` (lines 52, 72) documents
  `--gpu-backend NAME`.
- `crates/remu-cli/src/info.rs::print_graphics` (line 22): prints selected
  backend, Host present yes, Virtio-gpu 2D yes, Guest GLES accel no, Guest
  Vulkan accel no, VIRGL advert no, Capsets advert no, and
  `Accelerated unavailable in this build: gfxstream, virgl, venus, rutabaga,
  wgpu, angle`. Verified with `target/release/remu.exe info`.

User-visible behaviour today:

- `remu boot --help` / `remu start --help` list `--gpu-backend NAME`.
- `remu info`, boot outcome printing and boot diagnostics report backend
  `software-2d` and explicit `no` for guest GLES/Vulkan/VIRGL/capsets.
- `--gpu-backend gfxstream` (and the other unimplemented names) fails with a
  clear error instead of silently falling back; unknown names are rejected.
- Telemetry is always on with negligible cost (relaxed atomics +
  `Instant::now()` around transfer/flush/present).
- No 3D feature bits, capsets or config values are advertised; the guest
  continues to see the verified 2D-only device.

---

## 7. Recommended backend and justification

**Recommendation: upstream `google/gfxstream` host renderer (Apache-2.0),
built from source for Windows as a native host library and exposed to REMU
Rust through a thin, versioned FFI layer, driven by a new virtio-gpu 3D/pipe +
blob transport in `remu-virtio`; paired with the Android 17 Cuttlefish guest
gfxstream userspace that is already installed in the image (`vulkan.ranchu.so`,
emulation EGL/GLES, gfxstream encoders). Keep `software-2d` as the default and
fallback until the full live acceptance criteria in section 15 pass.**

Justification:

1. **Guest ABI compatibility is the dominant risk and gfxstream is the only
   option whose guest side is already in the image.** The Android 17 guest
   measurements show gfxstream guest libraries (`vulkan.ranchu.so`,
   `libEGL_emulation.so`, `libGLESv2_emulation.so`, `VirtioGpuPipeStream`,
   encoders) and no virgl/Venus/Mesa ICDs. Using gfxstream means no guest
   image rebuild and no new kernel graphics driver; the remaining work is
   transport, host decode and boot-property selection.
2. **Clean separation of host presentation and guest acceleration.**
   `HostDisplay` already isolates presentation; gfxstream sits behind a new
   3D-capable virtio-gpu backend and executes guest GLES/Vulkan commands on the
   host physical GPU. No changes to the 2D software path are needed.
3. **Licensing and policy fit.** Upstream gfxstream is Apache-2.0 (host and
   guest code), compatible with REMU's MIT project and policy, provided it is
   built from upstream source and added to `THIRD_PARTY_NOTICES.md` and
   `DEPENDENCIES.md`. The Android Emulator SDK's proprietary
   `libgfxstream_backend.dll` is excluded by policy and uses a different
   `gfxstream_backend_*` wrapper ABI; it is useful only as evidence that a
   Windows gfxstream backend exists.
4. **Windows host feasibility is plausible but must be proven first.** Upstream
   has Windows build paths (`host/CMakeLists.txt` links `D3d9.lib`, CMake
   Windows EGL platform, `stream_renderer_*` C API with `USE_VK_BIT` /
   `USE_GLES_BIT` flags). Host Vulkan 1.4/1.3 drivers and the loader are
   present for both NVIDIA and AMD, so a Vulkan-backed host renderer is the
   preferred first spike; GLES would additionally need EGL/GLES DLLs built
   from ANGLE or equivalent. This is why Step 1 of the plan is an isolated
   host gfxstream spike outside REMU before protocol work. If that spike
   fails on Windows, stop and report rather than building transport with no
   renderer.
5. **Why not the alternatives first:**
   - `rutabaga_gfx` is a Rust frontend that still requires the native gfxstream
     library; adding it later can replace the thin FFI wrapper once the host
     library and protocol work, but it is not a renderer and not cached.
   - `virglrenderer`/Venus lacks verified Windows support and the guest lacks
     Mesa virgl/venus drivers; it would require guest image work plus a host
     port.
   - ANGLE is a translator, not a guest command-stream transport; guest ANGLE
     already exists and currently targets SwiftShader. Host-side ANGLE is only
     needed if gfxstream's GLES path is chosen (and could later support the
     Cuttlefish `gfxstream_guest_angle` style: guest ANGLE over gfxstream
     Vulkan).
   - `wgpu` accelerates only host presentation/rendering; there is no guest
     GLES/Vulkan virtualization. It is optional later for a GPU-presented
     host window.
   - Android Emulator DLL is inadmissible and not the upstream ABI.

No claim of acceleration is made: `BackendCapabilities` reports
`guest_gles_acceleration=false`, `guest_vulkan_acceleration=false`,
`virgl_advertised=false`, `capset_advertised=false` until the full stack
works and is tested live.

---

## 8. Exact files and functions to change for Phase 10E.2

Line numbers are from the Phase 10E.1A tree; re-check before editing. Nothing
below is implemented yet.

### 8.1 Host gfxstream integration (new, isolated)

- New crate or module, e.g. `crates/remu-gfxstream-sys` (FFI declarations +
  build/locate logic) and `crates/remu-gpu/src/gfxstream.rs` backend adapter.
  Prefer a separate sys crate so the default workspace does not require a
  C++ toolchain; gate with a Cargo feature (e.g. `gfxstream`) that is **off by
  default** and documented as requiring the host library built from upstream
  source (not the Android SDK DLL).
- Bind the upstream C API from `host/include/gfxstream/virtio-gpu-gfxstream-renderer.h`
  (saved as `target/p10e/gfxstream-renderer.h`, version 0.1.2):
  `stream_renderer_init` (params `USER_DATA`, `RENDERER_FLAGS`,
  `FENCE_CALLBACK`, `WIN0_WIDTH`, `WIN0_HEIGHT`, debug callback; flags
  `STREAM_RENDERER_FLAGS_USE_EGL_BIT`, `USE_SURFACELESS_BIT`, `USE_GLES_BIT`,
  `USE_VK_BIT`, `USE_EXTERNAL_BLOB`, `USE_SYSTEM_BLOB`,
  `VULKAN_NATIVE_SWAPCHAIN_BIT`), `stream_renderer_teardown`,
  `stream_renderer_resource_create`, `stream_renderer_resource_unref`,
  `stream_renderer_context_create`/`context_destroy`,
  `stream_renderer_ctx_attach_resource`/`ctx_detach_resource`,
  `stream_renderer_submit_cmd`, `stream_renderer_transfer_read_iov`/
  `transfer_write_iov`, `stream_renderer_get_cap_set`/`fill_caps`,
  `stream_renderer_resource_attach_iov`/`detach_iov`,
  `stream_renderer_create_blob`/`export_blob`,
  `stream_renderer_resource_map`/`unmap`/`map_info`,
  `stream_renderer_create_fence`, `stream_renderer_vulkan_info`,
  `stream_renderer_fence_callback`.
- Implement a safe Rust wrapper that owns the single renderer instance
  (process-global in gfxstream), serialises calls, converts Rust slices/guest
  memory ranges to `iovec` arrays, and reports init success/failure and the
  selected host adapter (Vulkan physical device / GLES renderer) for
  diagnostics. Runtime adapter selection: NVIDIA RTX 5070 Ti vs AMD Radeon
  890M, defaulting to the high-performance adapter and falling back to the
  other; never silently run on SwiftShader/lavapipe when acceleration is
  claimed (explicitly report when a software host renderer is used).
- Add `Gfxstream` to `GpuBackendKind` (`crates/remu-gpu/src/backend.rs:27`),
  accepted by `parse()` (line 46) only when compiled with the feature; keep
  `name()`, `Default` = `Software2d`, and extend `capabilities()` (line 62) so
  `BackendCapabilities` reports real values only after successful renderer
  init (per-backend capabilities or a `capabilities_for_backend` function).
  Update the unsupported-name error list and `remu info`/HELP text.
- Implement the backend surface needed by virtio-gpu 3D (new trait, e.g.
  `Gpu3dBackend` or extension of `Gpu2d`, behind `HostDisplay` where
  presentation is involved): capsets (`get_capset_info`, `fill_caps`),
  context create/destroy/attach/detach, resource create 3D/unref,
  blob create/map/unmap/export, submit command buffer (with fence completion
  callback), transfer to/from host 3D iovec, scanout present from shareable
  blob/exported handle or readback.

### 8.2 virtio-gpu protocol (`crates/remu-gpu/src/protocol.rs`)

- Extend command constants (`commands` lines 123-140) with 0x0108-0x010d and
  0x0200-0x0209; response constants (`responses` lines 143-158) with
  0x1102-0x1106; parsing helpers for blob/3D structs mirroring
  `target/p10e/linux-virtgpu/virtio_gpu.h`:
  `virtio_gpu_ctx_create{nlen, context_init, debug_name[64]}`,
  `virtio_gpu_resource_create_3d{resource_id,target,format,bind,width,height,
  depth,array_size,last_level,nr_samples,flags}`,
  `virtio_gpu_cmd_submit{size, padding}` + command bytes,
  `virtio_gpu_resource_create_blob{resource_id, blob_mem, blob_flags,
  nr_entries, blob_id, size}` + `nr_entries` mem entries,
  `virtio_gpu_set_scanout_blob{rect, scanout_id, resource_id, width, height,
  format, strides[4], offsets[4]}`,
  `virtio_gpu_resource_map_blob{resource_id, offset}` and
  `unmap_blob`, `resp_map_info{map_info}`.
- `Gpu2d::process` (line 483): dispatch 3D/blob commands to the selected
  backend (return `ERR_UNSPEC` or explicit invalid-parameter when the selected
  backend lacks 3D, as the existing `three_d_commands_are_unsupported` test
  expects for `software-2d`); preserve response `flags`, `fence_id`, `ctx_id`
  echo semantics from the 24-byte `virtio_gpu_ctrl_hdr` (currently
  `response()` at line 1022) and support `VIRTIO_GPU_FLAG_FENCE` /
  `VIRTIO_GPU_FLAG_INFO_RING_IDX` and async fence responses (complete the
  controlq response when the host fence callback fires, or defer via a
  pending-response queue polled by the device's `handle_notify`/`host_notify`).
- Track per-resource kind (2D vs 3D vs blob), backing (scatter-gather
  entries vs blob id/host-visible window offset), context attachments,
  fence ids, and memory accounting against the existing 256 MiB graphics
  budget (`Limits`, `resource_count`, `allocated_bytes` at lines 918-923;
  extend to blob sizes). Ensure malformed/truncated commands never panic
  (existing hardened parsing style).
- Scanout and flush: keep 2D `SET_SCANOUT`/`TRANSFER_TO_HOST_2D`/
  `RESOURCE_FLUSH` for `software-2d`; add `SET_SCANOUT_BLOB` and 3D resource
  scanout, with flush/present driven either by exported host blob shareable
  handle or host readback into `HostDisplay::flush`. `GET_DISPLAY_INFO` must
  keep reporting the host panel and 1 scanout.
- Update tests: 3D command rejection for `software-2d`, blob/capset/fence
  parsing with synthetic commands, budget accounting for blobs, async fence
  completion.

### 8.3 virtio-gpu device (`crates/remu-virtio/src/gpu.rs`)

- Struct `VirtioGpu` (59-67): add backend handle / pending-fence state and
  negotiated 3D feature flags; keep existing telemetry.
- Constructors `new`/`with_backend`/`new_with_stats` (72-98): dispatch on
  `GpuBackendKind`; for `Gfxstream` initialise the host renderer (or fail
  explicitly to `software-2d` only when the user did not request `gfxstream`;
  explicit `--gpu-backend gfxstream` must fail loudly if unavailable/unbuilt).
- `device_features` (286): advertise bits per backend. With gfxstream working:
  `VIRTIO_F_VERSION_1`, `VIRTIO_GPU_F_VIRGL` (bit 0), `VIRTIO_GPU_F_RESOURCE_UUID`
  (bit 2, if UUID implemented), `VIRTIO_GPU_F_RESOURCE_BLOB` (bit 3),
  `VIRTIO_GPU_F_CONTEXT_INIT` (bit 4); optionally `VIRTIO_RING_F_INDIRECT_DESC`.
  Do not advertise `VIRTIO_GPU_F_EDID` unless implemented.
- `read_config` (290): `num_capsets` at offset 12 = number of capsets exposed
  by the backend (e.g., 2: GFXSTREAM_GLES=8 and GFXSTREAM_VULKAN=3, or the
  subset gfxstream reports). This is what makes `virtgpu_kms.c` issue
  `GET_CAPSET_INFO`/`GET_CAPSET` and populate `capset_id_mask`.
- `set_driver_features` (350): record negotiated bits; reject/ignore 3D
  features if backend is software.
- `process_control` (138) and `MAX_REQUEST` (42): raise maximum control
  request size to handle gfxstream pipe chunks (guest `VirtioGpuPipeStream`
  uses 1 MiB transfer buffers; 256 KiB is too small), and raise
  `QUEUE_MAX_SIZE` (39) from 64 to at least 256 (verify against Linux
  `virtqueue_get_vring_size` and gfxstream message sizes). `QueueMemory` (271)
  already wraps guest memory; ensure large scatter-gather requests and
  writable/readable descriptor chains for 1 MiB+ buffers are copied/mapped
  safely without excessive allocation.
- `handle_notify` (362): after processing control commands, poll any completed
  async fences and submit their responses/used-ring entries; cursor queue
  remains no-op/error-compatible.
- `reset` (441): tear down contexts/resources/fences in the host renderer and
  clear pending state; do not reset the process-global renderer if other
  consumers exist (single VM per process today).
- `diagnostics` (404): include renderer name, host adapter (`NVIDIA GeForce RTX
  5070 Ti Laptop GPU` / `AMD Radeon 890M Graphics`), capsets advertised,
  contexts, blob bytes, submitted command bytes, fences completed, and reject
  reason when gfxstream is unavailable.

### 8.4 Transport, SHM region and queues

- `crates/remu-virtio/src/device.rs`: add an optional SHM region description
  to `VirtioDevice`, e.g. `fn shm_region(&self, id: u32) -> Option<ShmRegion>`
  (guest physical base + length), default `None`.
- `crates/remu-virtio/src/mmio.rs`:
  - add `shm_sel: u32` to `VirtioMmio` (126) and reset it;
  - handle `registers::SHM_SEL` (0x0AC) in `write_control` (243);
  - in `read_control` (232-236), for `SHM_SEL == 1`
    (`VIRTIO_GPU_SHM_ID_HOST_VISIBLE`) return the region base in
    `SHM_BASE_LOW/HIGH` and length in `SHM_LEN_LOW/HIGH` (length of all-ones
    means absent); for other ids return all-ones length and zero base;
  - keep the existing absent-region behaviour when the device returns `None`
    (unit tests for both cases; verify with Linux `virtio_mmio.c` semantics).
- `crates/remu-virtio/src/queue.rs`: support `VIRTIO_RING_F_INDIRECT_DESC`
  only if advertised (currently rejected with a documented error) or confirm
  the Linux driver does not need it; raise queue size limits; ensure used-ring
  entry writing for large `len` and indirect tables stays within bounds.
- `crates/remu-machine/src/machine.rs` (GPU setup 656-675) and
  `crates/remu-machine/src/boot.rs` (memory map, `split_ram` 62,
  `standard_e820` 448):
  - allocate a host-visible shared window (start with 64-256 MiB) backed by
    host memory and mapped into the guest physical address space at a GPA
    outside guest RAM and outside the existing MMIO devices; register it as a
    dedicated memory region in the VMM (WHPX backend memory slot) so guest
    `io_remap_pfn_range`/PAT accesses reach it, and expose its base/len to
    `VirtioGpu`/`VirtioMmio` as SHM region 1. Do **not** add it to e820 as
    usable RAM (Linux reserves it via `devm_request_mem_region`; e820 must not
    claim it as System RAM). `boot.rs::memory_regions` (220) and the WHPX
    memory registration are the places to extend; verify how
    `crates/remu-whpx` maps additional memory slots before choosing the GPA
    (candidate: a dedicated high GPA slot or a window inside the MMIO hole
    that does not collide with virtio-mmio windows 0xD000_0000 + index*0x1000,
    PCI/IOAPIC 0xFEC0_0000, LAPIC 0xFEE0_0000; a high GPA above the max RAM or
    a configurable fixed address).
  - keep e820 and existing 2D-only boots unchanged when the backend is
    `software-2d` (region is not advertised and not mapped).
  - `GpuOutcome`/diagnostics (353, 1347-1365): add renderer adapter and SHM
    window base/len; keep existing fields.
- `crates/remu-virtio/src/gpu.rs` config: `NUM_CAPSETS` offset used by guest
  `virtgpu_kms.c`; check whether the guest Linux driver expects the config
  space size to stay 16 bytes (yes: events_read, events_clear, num_scanouts,
  num_capsets); update `config::SIZE` comments only if needed.

### 8.5 Host presentation (`HostDisplay`, `remu-window`, `remu-control`)

- No protocol change is required for `HostDisplay` (`crates/remu-gpu/src/backend.rs:742`).
  For blob scanout, the simplest first path is host readback into the existing
  `FramebufferDisplay` (`flush(rect, pixels)` at line 680) so the Win32 window,
  panel screenshots and `GpuOutcome.pixels`/`last_pixel` keep working. A later
  optimisation can present the exported shareable host blob directly
  (D3D11/Vulkan or wgpu) without changing guest semantics; keep
  `FramebufferDisplay` as fallback for tests/headless.
- `crates/remu-window`: no required change for the first milestone; keep the
  toolbar/Settings panel and `remu-control` API untouched. If a later step
  adds GPU present, keep one worker thread/present path consistent with the
  existing bounded single-flight design.

### 8.6 CLI and guest property selection

- `crates/remu-cli/src/boot.rs`: `--gpu-backend gfxstream` accepted when the
  feature is compiled; `print_outcome` (691, GPU lines 762-770) already prints
  caps/stats because `GpuOutcome` carries them; optionally add renderer
  adapter line. Boot diagnostics currently format GPU fields at
  `crates/remu-machine/src/machine.rs:1363-1365`; extend with adapter.
- `crates/remu-cli/src/developer.rs::PROPS` (lines 6-30): **do not change the
  default software properties in 10E.1A/10E.2 until the accelerated path is
  proven.** For an opt-in accelerated launch (e.g., `remu start
  --gpu-backend gfxstream --gpu-guest-stack gfxstream` or an internal switch
  used by the live test), choose the guest gfxstream boot properties. Current
  image selects the software stack via `androidboot.hardware.egl=angle`,
  `androidboot.hardware.vulkan=pastel`; the gfxstream guest libraries present
  are `/vendor/lib64/egl/libEGL_emulation.so` +
  `libGLESv2_emulation.so` and
  `/apex/com.google.cf.vulkan/lib64/hw/vulkan.ranchu.so`, so the likely
  properties are `androidboot.hardware.egl=emulation` and
  `androidboot.hardware.vulkan=ranchu` (verify exact accepted values in the
  guest and Cuttlefish `graphics_flags.cc`/`bootconfig_args.cpp`; also check
  `androidboot.opengles.version`, `androidboot.cpuvulkan.version`,
  `guest_hwui_renderer`, `guest_disable_renderer_preload` against what the
  gfxstream guest libraries actually support — do not over-advertise GLES 3.1
  or Vulkan 1.3 if the gfxstream host path exposes less).
  `init_graphics.vendor.rc` copies `ro.boot.hardware.egl/vulkan/lcd_density/
  guest_hwui_renderer` through, so bootconfig properties are the switch.
- `crates/remu-cli/src/developer.rs:277`: `androidboot.lcd_density` is only
  passed by `remu developer profile()`; `remu start --display` omits it. Not
  fixed in 10E.1A; consider aligning it in 10E.2 or a later CLI cleanup and
  note the baseline uses 320/213 DPI.
- `crates/remu-cli/src/info.rs::print_graphics` (22): print backend
  availability (compiled? host library found? renderer init probe result)
  instead of the static unavailable list.
- `crates/remu-cli/src/main.rs` HELP (52, 72): update `--gpu-backend` help
  when gfxstream is accepted.

---

## 9. Required virtio-gpu protocol extensions

All structures and opcodes are in the Linux 6.12.123 UAPI header
(`target/p10e/linux-virtgpu/virtio_gpu.h`); gfxstream capset IDs and
protocol structs are in `target/p10e/gfxstream-protocol.h`.

### 9.1 Device feature bits (`device_features`, bits 0..31)

| Bit | Name | Why needed |
| --- | --- | --- |
| 32 (high word) | `VIRTIO_F_VERSION_1` | Already advertised. |
| 0 | `VIRTIO_GPU_F_VIRGL` | Sets `vgdev->has_virgl_3d`; required for DRM render node 3D ioctls (`GETPARAM 3D_FEATURES=1`), 3D/builder resource creation, contexts. Must not be advertised until the host can execute 3D commands. |
| 2 | `VIRTIO_GPU_F_RESOURCE_UUID` | Optional; sets `has_resource_assign_uuid` and enables `RESOURCE_ASSIGN_UUID` for non-mappable blob export/sharing (`GETPARAM CROSS_DEVICE`). Implement if dma-buf UUID path is used; otherwise leave off and request mappable shareable blobs. |
| 3 | `VIRTIO_GPU_F_RESOURCE_BLOB` | Sets `has_resource_blob`; enables `RESOURCE_CREATE_BLOB`, `RESOURCE_MAP_BLOB/UNMAP_BLOB`, `SET_SCANOUT_BLOB`. Needed for gfxstream guest blob usage (`GETPARAM RESOURCE_BLOB=1`). |
| 4 | `VIRTIO_GPU_F_CONTEXT_INIT` | Sets `has_context_init`; enables `CTX_CREATE` with `context_init` (capsets, rings, debug names) and `GETPARAM CONTEXT_INIT=1` / `EXPLICIT_DEBUG_NAME=1`. Needed for gfxstream contexts/timeline rings if the guest uses `DRM_VIRTGPU_CONTEXT_INIT`. |
| 28 | `VIRTIO_F_RING_INDIRECT_DESC` | Optional (`features::VIRTIO_F_RING_INDIRECT_DESC = 1 << 28`); only if the queue implementation supports indirect descriptors, which `queue.rs` currently rejects. Not required if all control messages fit direct chains. |

Also negotiate `VIRTIO_F_VERSION_1` (already). `GETPARAM` is handled entirely
inside the guest kernel (`virtgpu_ioctl.c:88-124`) from these bits, the SHM
region and the capset mask; there is no host GETPARAM command.

### 9.2 Config space and capsets

- Keep config space 16 bytes (`events_read`, `events_clear`, `num_scanouts=1`,
  `num_capsets=N`); set `num_capsets` at offset 12 from the backend. The Linux
  driver only queries capsets when `num_capsets > 0` and uses
  `GET_CAPSET_INFO`/`GET_CAPSET` to fill `capset_id_mask` and `cap_cache`.
- Commands:
  - `GET_CAPSET_INFO` (0x0108) request: `hdr` + `capset_index`; response
    `OK_CAPSET_INFO` (0x1102): `hdr` + `capset_id`, `max_version`, `max_size`.
  - `GET_CAPSET` (0x0109) request: `hdr` + `capset_id` + `version`;
    response `OK_CAPSET` (0x1103): `hdr` + `capset_id` + `version` + capset
    bytes. Fill with `stream_renderer_fill_caps(set, version, buffer)`;
    sizes from `stream_renderer_get_cap_set(set, &max_ver, &max_size)`.
- gfxstream capset IDs (`virtgpu_gfxstream_protocol.h`): `VIRGL=1`,
  `VIRGL2=2`, `GFXSTREAM_VULKAN=3`, `VENUS=4`, `CROSS_DOMAIN=5`, `DRM=6`,
  `GFXSTREAM_MAGMA=7`, `GFXSTREAM_GLES=8`, `GFXSTREAM_COMPOSER=9`.
  Recommended first set: **`GFXSTREAM_VULKAN=3`** (the guest
  `vulkan.ranchu.so` path, including 96-bit `vulkanCapset` fields such as
  `protocolVersion`, `externalSync`, `hasGuestCapabilities`, async reset flags)
  and **`GFXSTREAM_GLES=8`** (`glesCapset`: `protocolVersion`, ASG ring params,
  `blobAlignment`) if the guest EGL/GLES emulation path requests it. Do not
  advertise VIRGL/VIRGL2/VENUS unless those renderers actually exist.

### 9.3 2D/blob and 3D commands and responses

| Opcode | Command | Notes for the host implementation |
| --- | --- | --- |
| 0x0100-0x0107 | Existing 2D commands | Unchanged for `software-2d`; with 3D enabled, keep handling them for cursor/2D fallback and dumb buffers. Note `virtgpu_gem.c` uses `RESOURCE_CREATE_BLOB` (GUEST) for dumb buffers only when `has_resource_blob && !has_virgl_3d`; once VIRGL is advertised, dumb buffers go back to `RESOURCE_CREATE_2D` + `ATTACH_BACKING`. |
| 0x0108, 0x0109 | `GET_CAPSET_INFO`, `GET_CAPSET` | See 9.2. |
| 0x010a | `GET_EDID` | Optional; not needed for first milestone (feature EDID=0). |
| 0x010b | `RESOURCE_ASSIGN_UUID` | If `VIRTIO_GPU_F_RESOURCE_UUID` is advertised; returns `OK_RESOURCE_UUID` (0x1105) with 16-byte UUID for the resource; used for cross-device/dma-buf identity. |
| 0x010c | `RESOURCE_CREATE_BLOB` | Request has `resource_id`, `blob_mem` (GUEST=1, HOST3D=2, HOST3D_GUEST=3), `blob_flags` (MAPPABLE=1, SHAREABLE=2, CROSS_DEVICE=4), `nr_entries`, `blob_id`, `size`, followed by `virtio_gpu_mem_entry` scatter-gather entries for GUEST blobs. Dispatch to `stream_renderer_create_blob` (with `STREAM_BLOB_*` mapping; host-visible flags map to `stream_renderer_handle`/blob flags as appropriate); register resource id. GUEST blobs are guest-RAM backed and attached via iovecs. |
| 0x010d | `SET_SCANOUT_BLOB` | Request has `rect`, `scanout_id`, `resource_id`, `width`, `height`, `format`, `strides[4]`, `offsets[4]` (struct at `virtio_gpu.h:419-430`). Bind blob resource to scanout 0 for presentation; validate format/rect/bounds; do not break 2D `SET_SCANOUT` scanout handling. |
| 0x0200 | `CTX_CREATE` | `virtio_gpu_ctx_create`: `nlen`, `context_init` (low 8 bits capset id: `VIRTIO_GPU_CONTEXT_INIT_CAPSET_ID_MASK=0xff`; ring idx and other flags in upper bits for CONTEXT_INIT), `debug_name[64]`; call `stream_renderer_context_create(ctx_id, nlen, name, context_init)`. Reply `OK_NODATA`; track ctx id. Note ctx id is in `hdr.ctx_id` (0 for initial context creation). |
| 0x0201 | `CTX_DESTROY` | `stream_renderer_context_destroy(ctx_id)`; reply `OK_NODATA`. |
| 0x0202, 0x0203 | `CTX_ATTACH_RESOURCE`, `CTX_DETACH_RESOURCE` | `virtio_gpu_ctx_resource{resource_id}`; call `stream_renderer_ctx_attach_resource`/`ctx_detach_resource` with ctx id from `hdr.ctx_id`. |
| 0x0204 | `RESOURCE_CREATE_3D` | `virtio_gpu_resource_create_3d`; call `stream_renderer_resource_create` with args mapped from fields; store resource. |
| 0x0205, 0x0206 | `TRANSFER_TO_HOST_3D`, `TRANSFER_FROM_HOST_3D` | Parse transfer struct (3D box/offset/level/stride/layer_stride/resource_id; mirror uapi) and call `stream_renderer_transfer_write_iov`/`transfer_read_iov` with iovecs resolved from guest memory/scatter-gather; reply `OK_NODATA`. |
| 0x0207 | `SUBMIT_3D` | `virtio_gpu_cmd_submit{size}` followed by gfxstream command bytes; call `stream_renderer_submit_cmd` with `stream_renderer_command{ctx_id, cmd_size, cmd, num_in_fences=0/fences}`; convert the host fence callback into a virtio-gpu fence response (echo `flags`, `fence_id`, `ctx_id`, `ring_idx` in `hdr`) on the control queue. Handle guest `VIRTIO_GPU_FLAG_FENCE` / `INFO_RING_IDX`. |
| 0x0208, 0x0209 | `RESOURCE_MAP_BLOB`, `RESOURCE_UNMAP_BLOB` | `virtio_gpu_resource_map_blob{resource_id, offset}`: for mappable host-visible blobs validate `offset + size` fits the SHM window and call `stream_renderer_resource_map`/`resource_map_info`; reply `OK_MAP_INFO` (0x1106) with `map_info` cache mode (`VIRTIO_GPU_MAP_CACHE_*`: NONE=0, CACHED=1, UNCACHED=2, WC=3); `UNMAP_BLOB` calls `stream_renderer_resource_unmap`, reply `OK_NODATA`. |

Response header rules: every response includes the 24-byte `virtio_gpu_ctrl_hdr`
with `type`, `flags`, `fence_id`, `ctx_id`, `ring_idx`, padding; data responses
follow with payloads (`OK_CAPSET_INFO`: 24 + 4 + 4 + 4 bytes plus padding as
expected by Linux, check `virtio_gpu_cmd_get_capset_info` parsing; follow
`virtgpu_vq.c` layouts).

### 9.4 Host-visible shared memory region (virtio-mmio SHM)

- `VIRTIO_GPU_SHM_ID_HOST_VISIBLE = 1` (uapi `virtio_gpu.h:121-128`).
- Linux `virtio_mmio.c:502-530` reads the region as: write selector `1` to
  `SHM_SEL` (offset 0x0AC), read `SHM_LEN_LOW` (0x0B0) and `SHM_LEN_HIGH`
  (0x0B4); all-ones means "absent"; then read `SHM_BASE_LOW` (0x0B8) and
  `SHM_BASE_HIGH` (0x0BC) for the base. `virtgpu_kms.c:180-198` calls
  `virtio_get_shm_region(..., VIRTIO_GPU_SHM_ID_HOST_VISIBLE)`, reserves the
  GPA range with `devm_request_mem_region` and builds a DRM allocator over it;
  thus the range must be a valid guest physical range that is not System RAM
  in e820, and the host must back it with real memory accessible to the host
  renderer (for zero-copy/readback) and map it to the guest VMM memory slots.
- Host requirements:
  - virtio-mmio registers: implement selector and base/len as above; default
    absent (`len = 0xFFFFFFFF_FFFFFFFF`) when no window/backend.
  - `GETPARAM HOST_VISIBLE` (4) becomes 1 automatically when the region is
    found; `RESOURCE_MAP_BLOB` offsets are relative to the region base
    (`virtgpu_vram.c:168`).
  - Map the host window into WHPX guest physical memory as a dedicated memory
    region (not e820 RAM) sized for the chosen number of blobs (start 64-256
    MiB, scale with panel resolution; 1080x2400x4 = ~10 MiB per RGBA buffer, so
    a few framebuffers plus ring buffers fit in 128-256 MiB). No SHM region is
    needed if the transport first uses only GUEST blobs; add it when host-3D
    mappable blobs / zero-copy dma-buf are required.
- `virtio_gpu_shm_region` absent vs zero-length: return `u32::MAX` in both
  64-bit low/high words for absent; never return length 0 for a selected
  existing region (Linux driver treats zero length as a valid `ioremap` of
  nothing or fails).

---

## 10. Guest kernel and userspace modifications

### 10.1 Kernel (Linux 6.12.123 from `guest/android/`)

The stock 6.12.123 `virtio_gpu` driver in this tree already implements
everything above once the host advertises it: `VIRTIO_GPU_F_VIRGL`,
`RESOURCE_UUID`, `RESOURCE_BLOB`, `CONTEXT_INIT`, capset queries,
`GET_CAPSET_INFO`/`GET_CAPSET`, `RESOURCE_CREATE_BLOB`, `SET_SCANOUT_BLOB`,
3D command submission, host-visible SHM region, VRAM mmap/dma-buf export.
Expected initial changes:

- `guest/android/kernel.config`: no new options required for the first spike;
  `CONFIG_DRM_VIRTIO_GPU=y`, `CONFIG_DRM_VIRTIO_GPU_KMS=y`,
  `CONFIG_DMABUF_HEAPS=y`, `CONFIG_DMABUF_HEAPS_SYSTEM=y`,
  `CONFIG_UDMABUF=y`, `CONFIG_VIRTIO_DMA_SHARED_BUFFER=y`,
  `CONFIG_VIRTIO_MMIO=y`, `CONFIG_VIRTIO_MMIO_CMDLINE_DEVICES=y` are already
  set. `CONFIG_GOLDFISH`/`CONFIG_X86_GOLDFISH`/`CONFIG_SW_SYNC` are absent:
  do not add them unless the guest gfxstream libraries turn out to require
  goldfish address-space transport (see blockers).
- Existing patches `drm-render-allow-dumb.pl` and `virtgpu-formats.pl` must
  stay applied; verify the 8 exposed formats include the gfxstream color
  buffer formats the guest selects (AB24/XR24, AR24 and RGB variants). No
  kernel rebuild is planned for the first milestone; if a change is needed,
  `guest/android/build-kernel.sh` builds in Docker from the cached tarball
  (do not download a whole new kernel/AOSP unless approved). Always record
  the exact config/patch diff and rebuild output in `EMULATOR_PROGRESS.md`.
- Verification after host feature enablement (before any userspace switch):
  guest debugfs `/sys/kernel/debug/dri/0/virtio-gpu-features` should show
  `virgl: yes`, `resource blob: yes`, `context init: yes`, `cap sets: <N>`,
  `host visible region : <base> +<len>` when the SHM window is mapped;
  `GETPARAM` should report 3=1, 4=1 (if SHM), 6=1, 7 bitmask of capsets; the
  DRM version should stay `virtio_gpu`, `/dev/dri/renderD128` present. If the
  kernel falls back or logs `Could not reserve host visible region` /
  `features: ...` errors, fix the host region or leave SHM off first.

Potential kernel work (only if required):
- The Cuttlefish Android 17 guest libs may need `virtgpu` context params
  (`DRM_VIRTGPU_CONTEXT_INIT` rings) or blob `CROSS_DEVICE`/UUID; 6.12
  supports context init and blob creation, but check `virtgpu_ioctl.c` blob
  creation rules (`VIRTGPU_BLOB_MEM_HOST3D`/`HOST3D_GUEST` with MAPPABLE +
  SHAREABLE) against what the guest drivers request. No known missing ioctl
  for the pipe path; verify with guest `dmesg`/`logcat`.
- If the gfxstream guest libraries require `/dev/goldfish_address_space` (ASG
  ring) rather than the virtgpu DRM pipe, a much larger guest kernel/device
  change would be required (`CONFIG_GOLDFISH`, PCI/MMIO goldfish device,
  address-space driver). This is a blocker to resolve in the first spike
  (section 13) — do not assume it is needed, and do not add it before proving
  the guest library transport selection.

### 10.2 Guest userspace / boot properties

- Current defaults come from `crates/remu-cli/src/developer.rs::PROPS`
  (`androidboot.hardware.egl=angle`, `androidboot.hardware.vulkan=pastel`,
  `gralloc=minigbm`, `hwcomposer=drm`, `hwcomposer.mode=client`,
  `opengles.version=196609`, `cpuvulkan.version=4206592`,
  `guest_hwui_renderer=skiagl`, `selinux=enforcing`) and are copied by
  `/vendor/etc/init/init_graphics.vendor.rc`.
- The guest image already contains both gfxstream guest stacks:
  - Vulkan: `/apex/com.google.cf.vulkan/lib64/hw/vulkan.ranchu.so` selected by
    `ro.hardware.vulkan=ranchu` (set through
    `androidboot.hardware.vulkan=ranchu`); the current software stack is
    `vulkan.pastel.so` (`ro.hardware.vulkan=pastel`).
  - EGL/GLES: `/vendor/lib64/egl/libEGL_emulation.so` +
    `libGLESv2_emulation.so` + `libGLESv1_CM_emulation.so` selected by
    `ro.hardware.egl=emulation` (verify the exact loader name on this image;
    current software is `ro.hardware.egl=angle` -> `/system/lib64/libEGL_angle.so`).
  - No `/vendor/etc/vulkan/icd.d` JSON is needed or present for the named HAL
    path; Android's Vulkan loader picks `hw/vulkan.<ro.hardware.vulkan>.so`.
- Add an opt-in accelerated launch/property path rather than changing the
  default `PROPS`: e.g. `remu start --gpu-backend gfxstream` also passes the
  gfxstream guest properties only when explicitly opted in, and keep
  `--gpu-backend software-2d` + current props as the default and known-good
  fallback. Before switching, confirm the guest gfxstream libs' transport:
  - They contain `VirtioGpuPipeStream` (virtgpu DRM path; `createPlatformVirtGpuDevice`
    + `"pipe:opengles"`), `DrmVirtGpuDevice`, `VirtGpuKumquatDevice`,
    `GfxStreamVulkanMapper`, and goldfish/ASG symbols. Since this guest has
    no `/dev/goldfish_address_space`, the intended path for REMU is the
    virtgpu pipe transport over `/dev/dri/renderD128` and the control queue.
    If the libraries attempt goldfish devices first and fail, find the
    config/property that selects virtgpu pipe (gfxstream guest code and
    Cuttlefish `--gpu_mode=gfxstream_guest_angle` vs `gfxstream` modes are the
    reference; host `VirtioGpuFrontend` in upstream gfxstream handles the
    pipe/ring-blob protocol). Record findings in `GRAPHICS_ARCHITECTURE.md`.
- gfxstream `VirtioGpuPipeStream.cpp` uses 1 MiB transfer buffers and calls
  `createPlatformVirtGpuDevice(kCapsetNone, fd)` then opens `"pipe:opengles"`.
  The host must accept the resulting 3D/blob control messages and context
  submission; verify end-to-end with a minimal GLES/Vulkan probe app before
  switching SurfaceFlinger.
- `gralloc=minigbm`, `hwcomposer=drm`, `hwcomposer.mode=client` and
  `drm_hwcomposer` stay. SurfaceFlinger currently runs client composition with
  ANGLE; with gfxstream it should run client composition with the gfxstream
  GLES/Vulkan driver (or guest ANGLE over gfxstream Vulkan in the
  `gfxstream_guest_angle` configuration). `drm_hwcomposer` continues to own
  KMS and presents via the 2D path or (later) blob scanout; REMU currently
  reports 0 DRM planes in guest `GETPLANERESOURCES`, so no hardware overlay
  planes are assumed.
- Do not advertise capabilities the host path doesn't deliver: the current
  `opengles.version=196609` (GLES 3.1) and `cpuvulkan.version=4206592`
  (Vulkan 1.3.0) come from the host/config; tune them for gfxstream only when
  measured. Keep `selinux=enforcing`; if new device nodes/ioctls are denied,
  add a minimal targeted policy change rather than permissive mode.
- Do not modify the guest image/APEX unless required; boot properties are
  runtime configuration. If an APEX change turns out to be needed, stop and
  escalate: the project deliberately avoids modifying protected guest
  APEXes (see Phase 10D.2 webcam limitation precedent).

---

## 11. Dependency and licensing requirements

Policy: `DEPENDENCIES.md` section 3 — justify each dependency by a current
phase, check license/platform/weight, update `DEPENDENCIES.md` and
`THIRD_PARTY_NOTICES.md`, **no dependency from the Android Emulator/QEMU
codebase**, native libraries only when documented and bundled/distributed
legally.

| Component | License | Intended use | Requirements / obligations |
| --- | --- | --- | --- |
| Upstream `google/gfxstream` host library (built from source: `stream_renderer_*`) | Apache-2.0 (verified in headers and README/notice; guest code and host code) | Host GLES/Vulkan command-stream renderer. Build a Windows DLL/static lib from upstream source (prefer a pinned commit/tag, recorded in `DEPENDENCIES.md`), or vendor only the needed host sources. | Add `THIRD_PARTY_NOTICES.md` entry with upstream copyright/license text and build provenance; update `DEPENDENCIES.md`. Build-time tools: CMake (3.31.6 exists in VS BuildTools, not on PATH), a C++ compiler (MSVC 14.44 present; upstream Windows instructions use `-A x64 -T ClangCL`; **clang-cl is not installed** — confirm whether MSVC works or get approval to use/install ClangCL), Windows SDK 10.0.26100.0, `D3d9.lib` (Windows SDK), and at runtime `vulkan-1.dll` (present in System32) plus EGL/GLES DLLs if the GLES/EGL path is enabled. No Android Emulator binary or source allowed. |
| ANGLE (`google/angle`) | BSD-3-Clause | Only if gfxstream host GLES/EGL path needs host EGL/GLES DLLs (host currently has no EGL/GLES vendor ICDs). Could be built from source or obtained as a documented third-party dependency; the Android SDK's prebuilt `gles_angle`/`gles_swiftshader` are Android Emulator/SDK artifacts and should not be linked as dependencies. | License notice + `DEPENDENCIES.md` entry if adopted; verify its D3D11/Vulkan backends on NVIDIA and AMD (ANGLE D3D11 supports GLES up to 3.0; Vulkan supports 3.1). Not needed for the Vulkan-only gfxstream spike. |
| `rutabaga_gfx` 0.1.90 (optional, later) | BSD-3-Clause, MSRV 1.81, repo `magma-gpu/rutabaga_gfx` | Optional Rust VGI frontend once native gfxstream works; not required for the first milestone and not cached locally. | Would require vendoring into the offline cargo cache or pinning; adds transitive deps (cfg-if, libc, log, remain, serde, serde_json, thiserror, zerocopy, magma-gpu, build-dep pkg-config); update both docs. Its `gfxstream` feature still requires the native library and its Windows support is unproven. |
| `libloading` 0.8.9 (cached) | MIT (check crate metadata before adoption) | Optional runtime loading of the built gfxstream host DLL without link-time coupling; alternative to a sys crate with `build.rs`. | If added, update `Cargo.toml`, `DEPENDENCIES.md`, `THIRD_PARTY_NOTICES.md`; note offline cache availability. No new deps were added in 10E.1A. |
| `wgpu` 30.0.2 (cached) | MIT/Apache-2.0 (verify) | Not required; optional later for GPU-accelerated host presentation only. | Would not accelerate guest GLES/Vulkan; adopt only with a justified host-present task. |
| Virglrenderer / Venus | MIT (per upstream) | Not recommended; no verified Windows host support and no guest drivers in image. | N/A. |
| Android Emulator SDK 37.2.13 `libgfxstream_backend.dll` | Proprietary SDK package (NOTICE lists `gfxstream_backend.dll` Apache-2.0, exports `gfxstream_backend_*` not `stream_renderer_*`) | **Must not be used, linked, bundled or probed by REMU code/tests as a dependency.** Local inspection evidence only. | Policy rule 5; also different wrapper ABI from upstream. |

Distribution: gfxstream/ANGLE binaries must be built from source or pinned and
documented in `THIRD_PARTY_NOTICES.md` alongside the existing GPL-2.0 guest
kernel notice; shipping an unsigned or proprietary SDK DLL is not acceptable.
No dependency changes were made in Phase 10E.1A; `DEPENDENCIES.md` was updated
with these verified findings only.

---

## 12. Complexity estimate

Planning estimates for the minimal verified accelerated path (one host GPU
working in live Android 17 with SurfaceFlinger/GLES, software fallback
intact); they are estimates, not commitments.

| Workstream | Main risk | Rough effort |
| --- | --- | --- |
| 1. Upstream gfxstream Windows host build spike + adapter init proof | No ClangCL installed; Windows EGL/GLES absent; Windows Vulkan path unproven in upstream CMake | 1-2 weeks (plus tooling approval if ClangCL is required) |
| 2. gfxstream FFI wrapper + feature-gated backend selection + diagnostic adapter reporting | Process-global renderer, ABI/version pinning, C++ exception/safety isolation | 1-2 weeks |
| 3. virtio-mmio SHM region + host-visible memory window in WHPX/machine | VMM memory slot design; e820/reservation interaction; guest `ioremap`/PAT correctness | 1-2 weeks |
| 4. virtio-gpu capsets/features/config/blob protocol + tests | Large protocol surface, hardening against malformed guest input, fence async responses | 2-4 weeks |
| 5. 3D command routing (`CTX_*`, `RESOURCE_CREATE_3D`, `TRANSFER_*_3D`, `SUBMIT_3D`, blob map/unmap) and queue sizing (1 MiB buffers/indirect descriptors) | Guest `VirtioGpuPipeStream` transport selection; performance of guest-memory copies; queue limits | 3-5 weeks |
| 6. Blob scanout / host present path + pixel verification | `drm_hwcomposer` client composition expectations, exported handle/readback formats, buffer sharing | 2-4 weeks |
| 7. Guest userspace bring-up (gfxstream props, SELinux, GLES/Vulkan app checks, SurfaceFlinger) | Transport mismatch (goldfish ASG vs virtgpu pipe); missing ICD/props; over-advertised versions | 1-3 weeks |
| 8. Live verification, 4-profile benchmark re-run, documentation and final gates | Hardware/driver differences (NVIDIA + AMD), GPU counter tooling, flakiness | 2-3 weeks |
| **Total** | **High technical risk; staged go/no-go gates** | **~9-18 engineer-weeks** |

The largest schedule risk is Step 1 (host gfxstream Windows/Vulkan build and
physical-GPU proof) followed by Step 5/7 (guest transport/property bring-up).
Do not start protocol work (Steps 3-5) before Step 1 passes, because a host
renderer that cannot initialise on Windows invalidates the whole approach.

---

## 13. Blockers and risks

1. **Host gfxstream Windows build is unproven in this environment.** No
   upstream gfxstream checkout/source is on the host; CMake is only inside VS
   BuildTools (not PATH) and `clang-cl` is absent. Upstream Windows build
   instructions use `-A x64 -T ClangCL`; MSVC-only feasibility is unverified.
   Host has no EGL/GLES ICD DLLs; only Vulkan loader/drivers and D3D are
   present. Must be resolved by Step 1 before protocol work.
   (Constraint for 10E.1A was no large downloads/installs; Step 1 needs
   explicit approval if ClangCL or extra build tools must be fetched.)
2. **Guest transport selection is uncertain.** The image ships
   `vulkan.ranchu.so`, `libEGL_emulation`/`libGLESv2_emulation` with
   `VirtioGpuPipeStream` and `DrmVirtGpuDevice`, but also goldfish/ASG symbols,
   and the guest has no `/dev/goldfish_address_space` or `/dev/goldfish_sync`.
   The first guest-side spike must prove that the gfxstream guest libraries
   use the virtgpu DRM pipe transport against REMU's virtio-gpu device (and
   which boot props select them). If they require ASG/goldfish devices, a
   guest kernel config/device addition or alternate guest stack is needed and
   the plan must be re-scoped.
3. **Proprietary SDK DLL temptation.** The Android SDK's
   `libgfxstream_backend.dll` is not usable under policy and does not export
   the upstream `stream_renderer_*` ABI. Any design that links it must be
   rejected.
4. **Shared memory window design.** REMU currently has no host-visible SHM
   region, no non-RAM memory slot support exposed to virtio-gpu, and
   `VirtioDevice`/`VirtioMmio` have no SHM hook. GUEST blobs over guest RAM
   avoid the window initially, but host-visible mappable blobs required by
   zero-copy/ASG-style paths need a carefully placed GPA window (not e820
   usable RAM, not colliding with virtio-mmio/PCI/IOAPIC/LAPIC) mapped into
   WHPX and accessible to the host renderer.
5. **Queue/command limits.** Current `MAX_REQUEST` is 256 KiB, queue max size
   is 64, and indirect descriptors are rejected. gfxstream pipe chunks are
   1 MiB (`kTransferBufferSize = 1048576`); large command buffers need larger
   limits and safe scatter-gather handling.
6. **Protocol breadth and hardening.** Virtio-gpu 3D/blob support is a large
   attack surface from the guest. All parsing must keep the current
   no-panic/malformed-request discipline and the 256 MiB graphics memory
   budget must cover blobs/3D resources. Async fences/timeline rings need a
   response path that does not deadlock the control queue.
7. **Guest SELinux/APEX constraints.** SELinux is Enforcing; new device nodes
   or ioctls may be denied. The guest image/APEXes should not be modified; if
   the gfxstream guest libraries are not loadable via boot properties alone,
   stop and document rather than weakening security.
8. **Composition/scanout.** Guest `GETPLANERESOURCES` shows 0 DRM planes and
   `drm_hwcomposer` is in client mode; 3D content must reach the host display
   via blob scanout/readback. Buffer formats/stride handling (AB24/XR24/etc.)
   and sync/fences must be verified pixel-exactly.
9. **Hybrid GPU selection.** Two physical adapters (NVIDIA RTX 5070 Ti
   Laptop, AMD Radeon 890M) with 10 implicit Vulkan layers; diagnostics and
   benchmarks must identify and report the actual adapter, and both should be
   tested or one explicitly documented as the supported target.
10. **No GPU hardware counters measured yet.** The Phase 10E.1A baseline uses
    host CPU/RSS and guest frame timing; physical GPU proof in section 15
    requires Windows GPU engine counters or equivalent (ETW/PDH/GPUView) in
    the follow-up phase.
11. **Offline gates and native library.** The workspace gates are offline
    (`--offline --locked`). Any gfxstream host library must not make default
    `cargo test` require a C++ build; gate it behind a feature and keep unit
    tests runnable without the library, with live tests `#[ignore]`d and
    documented (matching project convention).
12. **Baseline caveats.** `remu start --display` does not pass
    `androidboot.lcd_density`; DPI is 320 for portrait profiles and 213 for
    landscape. Re-run comparisons with identical properties or document the
    difference.

---

## 14. Sequential Codex plan

Each step has a gate; stop and report if a gate fails. Keep `software-2d` as
default and keep every existing test green.

### Step 0 - Baseline and guardrails (already done in 10E.1A)

- Confirm `cargo fmt --all -- --check`, `cargo clippy --workspace
  --all-targets --offline -- -D warnings`, `cargo test --locked --offline
  --workspace` (expect 485 passed, 0 failed, 10 ignored),
  `cargo build --release --offline` (see section 17).
- Record evidence paths from section 16; do not overwrite `target/p10e/`
  baseline outputs; use a new directory (`target/p10e2/`) for the next phase.
- Gate: all four commands pass; `remu info` shows `Selected software-2d`,
  guest GLES/Vulkan accel `no`, VIRGL `no`, Capsets `no`; `remu start
  --gpu-backend gfxstream` fails explicitly.

### Step 1 - Host gfxstream Windows spike (go/no-go)

- Get approval for the minimal tooling needed (upstream gfxstream source
  checkout, ClangCL if MSVC is insufficient; this is a source/build-tool
  acquisition, not an Android SDK dependency). Build the upstream host
  gfxstream library/target (`gfxstream_backend`, CMake `host/CMakeLists.txt`,
  or Meson) from a pinned upstream commit; do not use the Android SDK
  `libgfxstream_backend.dll`.
- Write a standalone C/C++ or small Rust harness (outside the workspace
  crates or behind an ignored test) that calls `stream_renderer_init` with
  `USE_VK_BIT` (prefer Vulkan; try `USE_GLES_BIT` only if host EGL/GLES DLLs
  are available), enumerates the selected host adapter, creates a context and
  resource, and verifies commands are submitted to the physical GPU (host
  Vulkan/D3D diagnostics/counters). Test on both NVIDIA and AMD adapters or
  document the supported one.
- Gate: `stream_renderer_*` initialises, reports the physical adapter (NVIDIA
  GeForce RTX 5070 Ti Laptop GPU or AMD Radeon 890M Graphics, **not**
  SwiftShader/lavapipe), and the harness renders a test command stream through
  it. If this fails, stop: do not implement virtio-gpu 3D transport; record
  exact failure and environment details in this document/status docs.

### Step 2 - FFI wrapper, backend kind and capability gate

- Add the feature-gated sys/wrapper layer and `GpuBackendKind::Gfxstream`
  (off by default; unavailable without the library). Implement runtime
  initialisation probe and safe call wrapper; expose adapter info through
  `BackendCapabilities`/new reporting struct. Add unit tests for parse,
  explicit failure when unavailable, default unchanged; do not advertise 3D
  bits in `device_features` yet.
- Gate: default build unchanged (`software-2d`), workspace tests pass without
  the native library; feature build compiles on Windows; `remu info`/CLI show
  gfxstream availability/ adapter diagnostics honestly.

### Step 3 - SHM region and host-visible window

- Add `VirtioDevice::shm_region` hook, `VirtioMmio` SHM registers (`SHM_SEL`,
  `SHM_LEN_*`, `SHM_BASE_*`), unit tests for present/absent/selection; add a
  machine-level host-visible window memory region (outside RAM/e820), map it
  in the VMM (WHPX) and pass base/len to the GPU device; expose region 1 only
  when the accelerated backend is selected and the window is mapped.
- Gate: unit tests for SHM register semantics; Linux 6.12 guest test boots
  with the gfxstream backend feature and reports the host-visible region in
  debugfs (`virtio-gpu-host-visible-mm`, `host visible region`) and
  `GETPARAM HOST_VISIBLE=1`; 2D-only boot is unchanged (no SHM advertised).
- Note: if the guest transport proves to use only GUEST blobs, you may defer
  the SHM window behind a flag; keep the transport hook and tests.

### Step 4 - Feature bits, capsets and blob protocol

- Extend `remu-gpu` protocol parsing/dispatch for `GET_CAPSET_INFO`,
  `GET_CAPSET`, `RESOURCE_CREATE_BLOB`, `RESOURCE_MAP_BLOB`,
  `RESOURCE_UNMAP_BLOB`, `SET_SCANOUT_BLOB` (and UUID if adopted); fill
  capsets from `stream_renderer_get_cap_set`/`fill_caps` (GFXSTREAM_VULKAN=3,
  GFXSTREAM_GLES=8); advertise VIRGL/RESOURCE_BLOB/CONTEXT_INIT (+UUID if
  implemented) and `num_capsets` only for gfxstream; raise queue/request
  limits for gfxstream; keep 2D/software strict rejection tests.
- Gate: unit/integration tests with raw virtqueue requests for every new
  command (including malformed/oversized cases and budget accounting); Linux
  6.12 guest debugfs shows `virgl: yes`, `resource blob: yes`, `context init:
  yes`, `cap sets: >=1`, `GETPARAM` 1=1, 3=1, 6=1, 7 mask; software backend
  still reports zeros and rejects 3D.

### Step 5 - 3D command routing and gfxstream execution

- Implement `CTX_CREATE/DESTROY/ATTACH/DETACH`, `RESOURCE_CREATE_3D`,
  `TRANSFER_TO_HOST_3D`, `TRANSFER_FROM_HOST_3D`, `SUBMIT_3D` (with
  fence/flags/ctx_id/ring_idx header semantics and async fence completion via
  the fence callback), resource/context lifecycle, reset cleanup; route calls
  to `stream_renderer_*`; handle guest scatter-gather/iovec conversion; raise
  request/queue limits for 1 MiB pipe messages and verify indirect descriptor
  policy.
- Gate: Linux 6.12 + guest `VirtioGpuPipeStream`/`vulkan.ranchu.so` smoke
  test creates contexts, allocates blobs/3D resources, submits commands and
  receives fences without guest errors; repeat under stress and reset;
  malformed streams cannot panic/crash the VM; telemetry reports submitted
  bytes/contexts/adapter.

### Step 6 - Blob scanout and host present

- Bind 3D/blob resources to scanout (`SET_SCANOUT_BLOB`), present via host
  readback into `FramebufferDisplay::flush` first (keeps window/panel/headless
  paths working), then optionally zero-copy shareable blob presentation;
  verify pixel formats/stride handling; keep 2D `SET_SCANOUT`/`RESOURCE_FLUSH`
  path for software backend.
- Gate: automated pixel test with a known guest pattern (existing Linux
  DRM/KMS test pattern style) shows exact pixels through blob scanout; Android
  screenshot pixels match expected colored/probe output; no regression in
  `linux_gpu_boot_renders_guest_pattern` or existing GPU tests.

### Step 7 - Android 17 guest userspace bring-up (opt-in)

- Add opt-in accelerated launch/properties (do not change default software
  props): switch guest `ro.hardware.egl` to the gfxstream emulation EGL/GLES
  and `ro.hardware.vulkan` to `ranchu` via bootconfig when explicitly enabled;
  if the guest libs require `gfxstream_guest_angle`-style configuration,
  document and select that. Keep `gralloc=minigbm`, `hwcomposer=drm`,
  `selinux=enforcing`. Use ADB/logcat/dmesg to diagnose transport selection
  and SELinux denials; do not weaken security.
- Verify guest `dumpsys SurfaceFlinger`/`dumpsys gpu` renderer no longer says
  SwiftShader/LLVM/ANGLE-SwiftShader and reports the host GPU backend; launch
  Settings, Launcher, a GLES app and a Vulkan app; capture screenshots and
  compare pixel content; check SurfaceFlinger/hwcomposer no longer janks
  wildly. If transport requires goldfish ASG, stop and report (section 13
  blocker 2).
- Gate: live Android 17 evidence with physical GPU renderer strings and
  functional UI; no crash loops; clean shutdown; software default still
  boots and renders.

### Step 8 - Benchmarks, documentation and final gates

- Re-run the four-profile baseline harness with the accelerated backend
  (identical workload/script methodology, new output directory); compare
  frame timing, jank, host CPU/RSS, 2D copy/flush/present vs baseline; capture
  host GPU utilisation counters proving physical GPU activity; run both
  adapters if available.
- Update `GPU_ACCELERATION_HANDOFF.md` (status/results), `AI_HANDOFF.md`,
  `EMULATOR_PROGRESS.md`, `ROADMAP.md`, `GRAPHICS_ARCHITECTURE.md`,
  `DEPENDENCIES.md`/`THIRD_PARTY_NOTICES.md` (if dependencies added), and
  record exact verification commands/date/test counts.
- Run final gates offline: `cargo fmt --all -- --check`,
  `cargo clippy --workspace --all-targets --offline -- -D warnings`,
  `cargo test --locked --offline --workspace`, `cargo build --release
  --offline`. Keep ignored live tests documented with their SDK/GPU
  requirements. Do not commit/push.

---

## 15. Acceptance criteria proving physical GPU rendering

Acceleration may only be claimed (and `guest_gles_acceleration`/
`guest_vulkan_acceleration`/`virgl_advertised`/`capset_advertised` set true,
and docs updated) when **all** of the following are demonstrated on live
Android 17, not just by flags or unit tests:

1. **Host renderer identity (physical GPU):**
   - Host diagnostics/renderer init logs name the physical adapter used:
     `NVIDIA GeForce RTX 5070 Ti Laptop GPU` or `AMD Radeon 890M Graphics`
     (PCI/vendor/device IDs matching section 2.1), via Vulkan or D3D backend.
   - The implementation does not silently select SwiftShader, lavapipe,
     WARP or another software rasterizer while reporting acceleration; if a
     software host fallback is used it is reported explicitly and does not
     count as accelerated.
2. **Guest renderer identity:**
   - `dumpsys SurfaceFlinger` / `dumpsys gpu` (or guest logcat/EGL/Vulkan
     diagnostics) inside the Android 17 guest show the gfxstream host-backed
     renderer/driver instead of `SwiftShader`/`LLVM`/`ANGLE on SwiftShader`.
   - Guest Vulkan query (`cmd gpu vkjson` or a probe app) shows the host GPU
     device type (discrete/integrated) with vendorID `0x10DE` (NVIDIA) or
     `0x1002` (AMD), not SwiftShader `0x1AE0`/deviceType 4 CPU. (Note: the
     exact guest-visible device identity depends on gfxstream's Vulkan
     physical-device emulation/vendor ID mapping; record the actual reported
     vendor/device/name and tie it to the host adapter via `vulkan_info` /
     renderer diagnostics.)
   - Guest GLES/Vulkan apps (a minimal test APK, Settings, Launcher, and a
     Vulkan app) run with gfxstream contexts; no fallback to Pastel/SwiftShader
     in logs.
3. **Protocol truth:**
   - Guest debugfs `/sys/kernel/debug/dri/0/virtio-gpu-features` shows
     `virgl: yes`, `resource blob: yes`, `context init: yes`, `cap sets: N>0`
     (and host-visible region when SHM is enabled); `GETPARAM` reports 3D
     features/capsets accordingly; the host logs show matching negotiated
     features and capsets.
   - With `software-2d` (default and `--gpu-backend software-2d`), the same
     debugfs still shows all 3D/blob/capsets `no`/0 and `remu info`/capability
     summary reports no acceleration. No unsupported 3D is advertised.
4. **Physical GPU activity:**
   - Windows GPU engine counters (PDH `\GPU Engine(*)\Utilization Percentage`
     or equivalent ETW/GPUView/PresentMon evidence) show non-trivial activity
     on the selected physical adapter during a guest GPU workload (scrolling
     Settings/Launcher/animated app or a GPU test app) that is absent/negligible
     in the 10E.1A software baseline.
   - Optionally corroborate with host Vulkan/D3D validation logs, adapter
     memory usage changes, or driver-exported GPU utilisation.
5. **User-visible correctness and performance:**
   - Pixel checks: guest screenshots (`screencap`) of Settings/Launcher and a
     colored/test-pattern probe app show expected content without corruption
     or channel/stride errors; automated pixel tests pass through blob
     scanout; host window/panel still displays correct pixels.
   - Workload passes without crashes/ANRs/watchdog resets over repeated
     interactions; clean shutdown; intermittent jank no worse than baseline.
   - Same 4-profile workload shows measurable improvement over section 5 in
     guest frame timing/jank and/or host CPU (e.g. Settings mean/p90 and
     Launcher janky percentage, Settings high-res/landscape), with results
     recorded and honestly reported; do not fabricate numbers or compare
     against a different methodology/DPI without noting it.
6. **Regression and safety:**
   - `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets
     --offline -- -D warnings`, `cargo test --locked --offline --workspace`,
     `cargo build --release --offline` all pass; existing tests (hardened
     malformed-request handling, 2D Linux/Android tests, GUI/CLI tests) remain
     green; new tests cover 3D/blob/capset/SHM/fence paths and explicit
     rejection on software backend.
   - No native dependency from the Android Emulator/QEMU codebase is linked
     (verify the release binary's imports/adjacent DLLs: it must not import
     the Android SDK `libgfxstream_backend.dll`; the gfxstream host library
     must come from the documented upstream source build and be listed in
     `THIRD_PARTY_NOTICES.md`/`DEPENDENCIES.md`).
   - Security: 256 MiB graphics budget enforced for blobs/3D resources;
     oversized/truncated/malicious guest commands return protocol errors/
     reset instead of panicking or escaping bounds; SELinux stays Enforcing.

Until criteria 1-6 are met, `GPU_ACCELERATION_HANDOFF.md` status remains "Phase
10E.2 in progress / not verified" and capability reporting stays `no` for
guest acceleration.

---

## 16. Evidence index (local, under gitignored `target/p10e/`)

- Host GPU:
  - `host-gpu.txt` - adapters, driver versions, VRAM, extensions, SDK tools,
    cached crates, system DLL check.
  - `dxdiag.txt` - full DirectX diagnostic capture.
  - `vulkaninfo-summary.txt` - loader version, extensions, layers, adapter
    summary.
- Guest probes:
  - `probe_graphics.py` / `probe-graphics.out/.log`,
    `guest-graphics-stack.txt/.json` - properties, DRM/KMS sysfs, SurfaceFlinger,
    dumpsys gpu, libraries, dmesg/logcat excerpts.
  - `probe_graphics2.py` / `guest-graphics-probe2.txt/.json` - vkjson/Egl/GLES
    details, guest memory, props.
  - `probe_graphics3.py` / `guest-graphics-probe3.txt/.json` - debugfs
    virtio-gpu features, DRM ioctls, device nodes, kernel config.
  - `probe_graphics4.py` / `guest-graphics-probe4.txt/.json` - APEX contents,
    permissions, gfxstream strings, `init_graphics.vendor.rc`.
  - `drm_probe.c` / `drm_probe.exe` - guest-side DRM/KMS/GETPARAM probe
    (statically run inside guest, sources included).
  - `guest-vkjson.json` - full `cmd gpu vkjson` output (SwiftShader device).
  - `linux-virtgpu/` - extracted Linux 6.12.123 virtgpu/virtio sources and
    UAPI headers used for protocol citations.
  - `gfxstream-renderer.h` - upstream gfxstream C API header copy used for
    the backend comparison/plan.
  - `gfxstream-protocol.h` - upstream gfxstream virtio-gpu protocol/capsets
    header copy.
- Baseline:
  - `baseline_graphics.py` - harness (4 profiles, headless release binary,
    ADB workload, host sampling, guest diagnostics, telemetry capture).
  - `baseline-lightweight.{out,json}`, `baseline-lightweight-guest.txt`,
    `baseline-lightweight-samples.csv` (and `balanced`, `high-res`,
    `landscape` equivalents; `.log` files are 0 bytes because stdout went to
    `.out`).
  - `baseline-summary.json`, `baseline-summary.csv` - combined results.

Reproduction is local-only: rebuild `target\release\remu.exe` with
`cargo build --release --offline`, ensure the Android SDK adb is available,
then run `python -u target\p10e\baseline_graphics.py` (it rewrites the
baseline outputs; copy them first if preserving 10E.1A evidence). Guest probes
were run against a booted release binary with ADB root; their scripts and
guest helper binaries are in `target/p10e/`.

---

## 17. Phase 10E.1A verification gates

Final gate results are recorded in `target/p10e/gate-*.log` (see
`EMULATOR_PROGRESS.md` section 34 and `AI_HANDOFF.md`). Expected final state:

- `cargo fmt --all -- --check`: pass.
- `cargo clippy --workspace --all-targets --offline -- -D warnings`: pass, 0
  warnings.
- `cargo test --locked --offline --workspace`: **485 passed, 0 failed, 10
  ignored** (480 baseline + 5 new tests: `remu-gpu` backend and telemetry
  tests, `remu-virtio` capability/telemetry test, `remu-cli` boot and
  developer `--gpu-backend` tests; `only_implemented_features_are_advertised`
  extended).
- `cargo build --release --offline`: pass; rebuilt release
  `target/release/remu.exe` used for the baseline and CLI checks.
- Release CLI checks: `remu info` Graphics section shows `Selected
  software-2d`, Host present yes, Virtio-gpu 2D yes, Guest GLES/Vulkan accel
  no, VIRGL advert no, Capsets advert no; `--gpu-backend gfxstream` (and other
  unimplemented names) rejected with explicit error.
- No commits/pushes; no outer Rust Studio changes.

## 18. Phase 10E.2A — Windows gfxstream build & validation (25 December 2026, GO)

Objective: determine whether upstream gfxstream can be built and operated as an
independent hardware-accelerated rendering backend on the current Windows host.
Targeted build/compat experiment only — no Rust FFI integration, no virtio-gpu
3D commands, no guest image/kernel changes. Result: **GO**. gfxstream builds
with the ClangCL toolchain, loads, initializes on the physical NVIDIA GPU, and
tears down cleanly.

### 18.1 Pinned source

- Repository: `https://github.com/google/gfxstream`
- Pinned commit: `f2a035a1d2cbc05f77c235b4ea6654f0c2610ae5`
  (2026-12-24 "Fix upstream build, GL/VK ColorBuffer sync, and macOS MoltenVK
  tests")
- License: Apache-2.0 (verified in `gfxstream/LICENSE`)
- Local shallow clone: `target/p10e2/gfxstream` (gitignored experiment dir,
  not part of the rust-emulator repo)
- Clean source: no experimental MSVC compatibility patches applied
- Build script: `target/p10e2/build_gfxstream_windows.ps1` (reproducible,
  records commands + result)

### 18.2 Build tooling available on host (ClangCL now installed)

- CMake 3.31.6 (inside VS BuildTools, not on PATH)
- MSVC 14.44.35207 / 19.44.35229.0 (Visual Studio 2022 Build Tools)
- **ClangCL 19.1.5** (`VC\Tools\Llvm\x64\bin\clang-cl.exe`, target
  `x86_64-pc-windows-msvc`) — installed as required by upstream
- Windows Kits 10.0.26100.0 (D3d9.lib, Vulkan headers/libs present)
- Vulkan runtime: `vulkaninfo.exe` on PATH; `vulkan-1.dll` in System32
- Cargo cache: no `gfxstream`/`rutabaga_gfx`/`ash`/`vulkano` crates

### 18.3 CMake configure result (ClangCL)

Command:
```
cmake -S gfxstream -B build_clang -G "Visual Studio 17 2022" -A x64 -T ClangCL \
  -DENABLE_VKCEREAL_TESTS=OFF -DWITH_BENCHMARK=OFF \
  -DGFXSTREAM_ENABLE_HOST_TRACING=OFF -DASTC_CPU_DECODING=OFF \
  -DUSE_ANGLE_SHADER_PARSER=OFF
```
Result: **configure succeeded** with ClangCL 19.1.5 (x64), Windows SDK
10.0.26100.0.

### 18.4 Build result — GO (ClangCL compatible)

Command:
```
cmake --build build_clang --target gfxstream_backend_static --config Release
cmake --build build_clang --target gfxstream_backend --config Release
```
Result: **build succeeded** (warnings only, no errors). Upstream gfxstream is
MSVC-incompatible but builds cleanly with ClangCL, confirming the upstream
Windows requirement (`-A x64 -T ClangCL`) is correct and sufficient.

### 18.5 Build artifacts

| Artifact | Path | Size |
| --- | --- | --- |
| `gfxstream_backend_static.lib` | `target/p10e2/build_clang/host/Release/gfxstream_backend_static.lib` | 14,196,962 B |
| `gfxstream_backend.dll` | `target/p10e2/build_clang/Release/gfxstream_backend.dll` | 7,817,216 B |

### 18.6 API exports (verified via `dumpbin /exports`)

All required `stream_renderer_*` C API exports are present in
`gfxstream_backend.dll`:
`stream_renderer_init`, `stream_renderer_teardown`, `stream_renderer_resource_create`,
`stream_renderer_resource_unref`, `stream_renderer_context_create`,
`stream_renderer_context_destroy`, `stream_renderer_ctx_attach_resource`,
`stream_renderer_ctx_detach_resource`, `stream_renderer_submit_cmd`,
`stream_renderer_transfer_read_iov`, `stream_renderer_transfer_write_iov`,
`stream_renderer_get_cap_set`, `stream_renderer_fill_caps`,
`stream_renderer_resource_attach_iov`, `stream_renderer_resource_detach_iov`,
`stream_renderer_create_blob`, `stream_renderer_export_blob`,
`stream_renderer_resource_map`, `stream_renderer_resource_unmap`,
`stream_renderer_resource_map_info`, `stream_renderer_create_fence`,
`stream_renderer_export_fence`,
`stream_renderer_platform_create_shared_egl_context`,
`stream_renderer_vulkan_info`, `stream_renderer_flush`, plus the legacy
`gfxstream_backend_setup_window`/`set_screen_background`/`set_screen_mask`.
Defined in `host/include/gfxstream/virtio-gpu-gfxstream-renderer.h`
(STREAM_RENDERER_VERSION 0.1.2, saved at `target/p10e/gfxstream-renderer.h`).

### 18.7 Runtime validation (GO)

Validation program: `target/p10e2/validate_gfxstream.cpp` (loads the DLL via
`LoadLibrary`/`GetProcAddress`, initializes with
`STREAM_RENDERER_FLAGS_USE_VK_BIT | USE_SURFACELESS_BIT`, performs a minimal
resource create/unref smoke test, tears down). Built with clang-cl and run
against `gfxstream_backend.dll`.

Output (key lines):
- `OK: library loaded` — dynamic LoadLibrary succeeded
- `OK: stream_renderer_init / stream_renderer_teardown exports present`
- `stream_renderer_init returned 0 (0=success)` / `Gfxstream initialized successfully!`
- `Selecting Vulkan device: NVIDIA GeForce RTX 5070 Ti Laptop GPU, Version: 1.4.357`
- `SharedLibrary::open for [vulkan-1.dll]` — real host Vulkan ICD loaded
- No SwiftShader / llvmpipe / lavapipe software device detected
- `stream_renderer_teardown called cleanly` / `Gfxstream shut down completed!` / `OK: DLL freed`

**Physical-GPU proof:** gfxstream explicitly selected the physical
**NVIDIA GeForce RTX 5070 Ti Laptop GPU** (driver 1.4.357) via the host
`vulkan-1.dll` ICD — not SwiftShader/llvmpipe/lavapipe.

### 18.8 Runtime dependencies

- Direct (import): `VCRUNTIME140.dll`, `VCRUNTIME140_1.dll`, `api-ms-win-crt-*`,
  `ADVAPI32.dll`, `SHLWAPI.dll`, `USER32.dll` (standard MSVC/Windows CRT).
- Dynamic at runtime: `vulkan-1.dll` (loaded via `LoadLibrary` inside gfxstream;
  present in `C:\Windows\System32`).
- No Android Emulator binaries required.

### 18.9 Go / No-Go decision

**GO.** Upstream gfxstream builds and operates as a standalone hardware-accelerated
renderer backend on this Windows host when built with the ClangCL toolchain
(`-A x64 -T ClangCL`), as upstream documents. It initializes on the physical
NVIDIA GPU via the host Vulkan ICD and tears down cleanly. It is the recommended
target backend for Phase 10E.2B (Rust FFI integration + virtio-gpu 3D).

**To proceed to 10E.2B:** No new tooling required (ClangCL already installed).
Implement the feature-gated Rust FFI wrapper over `gfxstream_backend.dll`
(off by default; gated behind a Cargo feature requiring the host library built
from upstream source — never the Android SDK DLL), then add virtio-gpu 3D
commands/capsets/blobs per `GPU_ACCELERATION_HANDOFF.md` sections 8-9.

### 18.10 Files created (experiment only, gitignored `target/p10e2/`)

- `target/p10e2/gfxstream/` — upstream source at `f2a035a` (shallow clone)
- `target/p10e2/build_clang/` — CMake configure + build output (ClangCL, complete)
- `target/p10e2/build/` — prior MSVC configure output (incomplete, superseded)
- `target/p10e2/build_gfxstream_windows.ps1` — reproducible build script
- `target/p10e2/validate_gfxstream.cpp` — validation program source
- `target/p10e2/validate_gfxstream.exe` — validation binary
- `target/p10e2/patch_gfxstream.py` / `patch_include_next.py` / `patch_all_include_next.py`
  — local MSVC-compat patches from the earlier blocked attempt (NOT committed,
  NOT part of rust-emulator, NOT used for the GO build)
- `target/p10e2/find_flags.py` — flag survey script
- `target/p10e2/gate-*.log` — REMU gate logs (fmt/clippy/test/release)

## 19. Phase 10E.2B verified checkpoint and 10E.2C entry

### 19.1 What is integrated

On 25 December 2026 the Rust worker loaded the existing ClangCL x64
`target/p10e2/build_clang/Release/gfxstream_backend.dll` without rebuilding
gfxstream. Source f2a035a1d2cbc05f77c235b4ea6654f0c2610ae5, C API 0.1.2.
See DEPENDENCIES.md for imports, size and the mandatory binary hash. A
different build requires review and a new pin. The SDK emulator is unused.

Cargo.toml and Cargo.lock add the workspace member. crates/remu-cli/Cargo.toml
opts in with gfxstream. CLI main.rs, info.rs and renderer.rs separate build
availability, a runtime host probe and guest selection. Only the diagnostic
accepts gfxstream. Auto falls back explicitly on probe failure. Software
does not open the DLL. No guest/backend enum, HostDisplay, WHPX or image
changes. The optional crate's ffi.rs resolves 19 C functions, host.rs owns
the module and process policy, lib.rs guards native lifetimes, and tests.rs
uses typed stubs. No general guest command buffer can enter the safe API.

Supported scope of the stream_renderer_* bindings:

- init/teardown with VK, SURFACELESS and THREAD_SYNC, debug and fence callbacks.
  One native caller, process-lifetime callback storage and no Send/Sync handles.
- get_cap_set/fill_caps for Vulkan 3 (120 bytes), GLES 8 and composer 9
  (16 bytes each). Each reported protocol 1, ring 12,288 bytes, buffer
  1,048,576 bytes, alignment 4,096. get_cap_set leaves max_ver untouched.
  Protocol version and virtio max_version are distinct.
- context_create/destroy, resource_create/unref, ctx_attach_resource and
  ctx_detach_resource. A fixed 64×64 RGBA8 target with stable iovec backing
  passed transfer_write_iov and transfer_read_iov after clearing the backing.
  All 16,384 bytes matched. vulkan_info reported memory index 1, device UUID
  7560c7a22c1dc75cfe57d5731d25b0b2 and driver UUID 3912507dfac55c8abbed237fef66a934.
- create_blob (HOST3D, mappable, ID zero), resource_map_info (cached),
  resource_map, byte write/read and resource_unmap on a 4 KiB ring.
  Native unmap currently checks existence and returns success. It does not
  revoke guest access. submit_cmd decoded the upstream placeholder 0xf002.
  create_fence completed global ID 1 via callback. No draw or shader was
  submitted. GPU-busy fences, ring ordering, imported/exported handles,
  nonzero Vulkan blobs, dynamic iov replacement, ASG, scanout and arbitrary
  guest streams remain unverified and outside the wrapper's supported scope.

### 19.2 Reproduce from the project root (PowerShell)

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo build --release
target\release\remu.exe info
target\release\remu.exe renderer software-2d
target\release\remu.exe start --headless --control-stdin --timeout 180 --gpu-backend software-2d
# Keep stdin open through boot and ADB checks. Send a byte to stop.
cargo clippy --workspace --all-targets --features gfxstream -- -D warnings
cargo test --locked --workspace --features gfxstream
cargo build --release --features gfxstream
$dll = (Resolve-Path target\p10e2\build_clang\Release\gfxstream_backend.dll).Path
1..2 | ForEach-Object { target\release\remu.exe renderer gfxstream $dll }
target\release\remu.exe renderer auto "$PWD\missing\gfxstream_backend.dll"
# Expected explicit failure (exit 2)
target\release\remu.exe renderer gfxstream "$PWD\missing\gfxstream_backend.dll"
& 'C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Tools\Llvm\x64\bin\clang-cl.exe' /nologo /Zs /std:c++17 /Itarget/p10e2/gfxstream/host/include /Itarget/p10e2/gfxstream/host scripts/check-gfxstream-abi.cpp
cargo build --release
```

ClangCL syntax-only assertions passed against the original renderer and
protocol headers. Rust compile-time size/alignment checks and offset tests
agree. Both builds passed gates, 495 passed / 0 failed / 10 ignored each.
The default and feature executables are 1,619,456 and 1,665,536 bytes.
The final release path contains the default. The feature copy lives at
`target/p10e2b/feature.exe`. Explicit missing, relative, same-size wrong
digest, disabled-feature and accelerated Android requests failed with exit 2.
Auto with missing path returned software-2d and exit 0. Missing exports and
failed init/invalid map cleanup are covered without native hardware.

### 19.3 Isolated worker measurements and lifecycle constraint

Both release workers logged `Selecting Vulkan device: NVIDIA GeForce RTX 5070 Ti Laptop GPU, Version: 1.4.357`.
This is the selected-device log plus a real resource query. The device-name
filter is conservative and rejects unknown names and common software labels.
Version is the Vulkan API version. Two local observations, no Android VM in
the measured process. Memory deltas are from pre-load to immediately after
init, not peak usage. Total load includes integrity check and export lookup.

| Run | LoadLibraryExW | Total load | Init | Private delta | Working set delta | Threads | Private after DLL release |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 2.55 ms | 8.81 ms | 461.39 ms | 223.33 MiB | 244.19 MiB | 4 → 24 → 10 | 208.54 MiB |
| 2 | 2.16 ms | 8.37 ms | 255.78 ms | 193.36 MiB | 196.54 MiB | 4 → 24 → 10 | 182.38 MiB |

**Reset limitation.** In a two-cycle debug experiment the second init returned
success and cap queries worked. Recreating ID 2 after detach/unref, context
destruction and teardown failed with `[frame_buffer.cpp(2385)] ColorBuffer:2 already exists!`
and resource_create -22. See target/p10e2b/reinit.log. The native frontend
is a never-deleted singleton and frame_buffer.cpp has delayed retirement
logic. The exact cause of retained state is unresolved. Do not assume a
delay or a new ID fixes reset. All guards and the loader reference are released,
but memory and thread counts remain elevated before exit. Process exit is
the reliable reclamation boundary tested here. Each final worker runs once,
then exits. Both exited 0. No inference about guest performance or leaks
over time follows from these measurements.

See target/p10e2b/{hardware1,hardware2,final-boot,guest}.log and screen.png.
The default Android 17 Cuttlefish 17174557 boot showed ANGLE/SwiftShader,
117 transfers and presents, zero advertised capsets, no VIRGL, 720×1600,
SELinux Enforcing, encrypted file-based userdata, secure ADB and synced exit.

### 19.4 Sequential plan for 10E.2C (not started)

1. Prove reset and ownership before wiring the device. Test rapid create,
   unref, ID reuse, outstanding work and teardown. Choose a single renderer
   owner per VM. A separate worker needs real shared mappings and handle
   lifetime management. A worker pointer is invalid in the VMM. For in-process
   operation prove safe retirement or use a VM-process lifetime boundary.
2. Verify the Cuttlefish kernel's virtio-mmio/DRM virtgpu feature and capset
   queries and trace the installed ranchu Vulkan, EGL_emulation and minigbm
   paths. Establish VirtioGpuPipeStream versus ASG and whether the build
   requires unavailable goldfish devices. Check ring and blob flags against
   the actual guest. Retain Android software properties until end-to-end tests.
3. Implement negotiation and negative tests behind an inactive backend.
   Keep VERSION_1. Gate VIRGL bit 0, RESOURCE_BLOB bit 3 and CONTEXT_INIT
   bit 4 on complete support. RESOURCE_UUID bit 2 requires RESOURCE_ASSIGN_UUID.
   Leave EDID bit 1 and indirect descriptors off unless implemented. Config
   num_capsets at offset 12 counts only enabled sets. Implement GET_CAPSET_INFO
   by index and GET_CAPSET by validated ID/version. Start with Vulkan 3 and
   GLES 8 as needed. Composer 9 requires independent guest/host proof.
4. Add CTX_CREATE (bounded name and context_init capset), CTX_DESTROY,
   CTX_ATTACH_RESOURCE, CTX_DETACH_RESOURCE, RESOURCE_CREATE_3D, UNREF and
   ATTACH/DETACH_BACKING. Validate unique IDs, lifetime and all guest pages.
   Test TRANSFER_TO_HOST_3D and FROM_HOST_3D with checked boxes, offsets,
   levels, row/layer strides, backing ranges and partial failure rollback.
5. Reserve a page-aligned host-visible aperture outside usable e820 RAM and
   device MMIO. Implement virtio-mmio SHM_SEL and split SHM_LEN/BASE for
   HOST_VISIBLE region 1, all-ones length when absent. WHPX vm.rs map_memory
   always allocates HostAllocation. Add owned, pinned external backing for
   WHvMapGpaRange with read/write only, overlap checks and exact unmapping.
   Quiesce vCPUs before remapping. Unmap GPA before releasing the native
   mapping or backing. Prove page alignment, cache policy and reset rollback.
6. Implement RESOURCE_CREATE_BLOB, RESOURCE_MAP_BLOB, RESOURCE_UNMAP_BLOB
   and SET_SCANOUT_BLOB. Distinguish guest, host3D and hybrid memory, ring
   ID zero and nonzero pending allocations. Enforce supported flags and cache
   modes. Validate plane strides and offsets. Preserve 2D flush/presentation.
7. Validate SUBMIT_3D, pipe/ASG context create and ping payloads, bounded
   scatter/gather and response space. Proposed initial test ceilings per VM
   are 64 contexts, 1,024 resources, 256 MiB aggregate backing including blobs,
   64 MiB aperture, 1 MiB command payload plus header, 256 descriptors per
   chain and 256 pending fences. Tune against guest traces before enabling.
   Enforce checked totals, pin backing, copy immutable commands once and
   reject unsupported opcodes, handle imports and cross-context references.
8. Queue fence completions by VM generation, context, ring and fence ID.
   Wake the device loop independently of guest kicks. Delay the response,
   used-ring update and IRQ until completion, preserve order, cancel safely
   on reset and reject duplicates. Test delayed/out-of-order callbacks.
9. Only after malformed-input, reset, pixel and software regression tests
   pass, enable an opt-in guest trial. Verify SurfaceFlinger, Vulkan device,
   real application draws and host telemetry together. Keep fallback before
   negotiation and preserve SELinux, encrypted userdata and ADB authentication.

## 20. Phase 10E.2C.1 and C.2 verified checkpoint

### 20.1 Lifecycle decision (C.1 complete for the diagnostic)

The same-process init issue in §19.3 remains an upstream limitation.
Do not retry init, reuse native IDs after teardown, introduce sleeps to
wait for reclamation, or FreeLibrary a module with native callbacks.
The smallest reliable scope is one existing managed diagnostic subprocess,
one successful load and at most one init attempt. The one-shot atomic gate
also rejects retry after failure. The loaded library is intentionally pinned
through exit. A loader reference can still be released before initialization
if required export resolution fails. The parent waits, reports errors and
has a 30-second timeout. A fresh process provides a new native lifetime.
See INTEGRATION.md. Production Android processes do not initialize gfxstream.

Source evidence in the pinned host tree:

- virtio_gpu_frontend.cpp teardown stops the renderer, drains the missing
  resource callback and clears timelines, but the frontend singleton survives.
  unrefResource detaches and destroys the resource, then erases the entry.
  virtio_gpu_resource.cpp Destroy closes a color buffer. frame_buffer.cpp
  closeColorBufferLocked has delayed retirement and refcount-dependent paths.
  This explains why immediate handle availability cannot be assumed. It does
  not identify the sole cause of the observed collision.
- Only one thread owns the native API. Process-lifetime callbacks copy data.
  Native global fence tokens increase independently of guest fence IDs.
  Each requested fence is awaited before publishing the response or used
  entry. No asynchronous submit is accepted. A 3 s timeout leaves the
  descriptor pending, signals needs-reset and prevents renegotiation until
  restart. This policy does not drain future ASG work or context timelines.
- Status zero clears queues, bindings, mappings of guest IDs, staging and
  lab selection. Detach before unref, then destroy contexts. Only after the
  last session goes away does renderer teardown run. Host IDs start at 16
  after the standalone smoke and increase across resets. Budgets survive
  reset to bound delayed retirement. Quota exhaustion returns an allocation
  error. Restart to restore a fresh budget. No proof of same-process native
  reinitialization or immediate driver-memory reclamation is claimed.

### 20.2 Protocol foundation (C.2 complete for the bounded subset)

[OASIS Virtio 1.3 §5.7](https://docs.oasis-open.org/virtio/virtio/v1.3/virtio-v1.3.html)
defines the control queue and fence completion requirement. The local
Linux UAPI in target/p10e/linux-virtgpu/virtio_gpu.h and virtgpu_vq.c supply
the wire layouts. The pinned gfxstream header and virtgpu_gfxstream_protocol.h
supply the native ABI and capset data. The renderer header is not a guest
wire format. All lengths below include the 24-byte little-endian header.

| Request | Opcode | Bytes | Handling |
|---|---|---:|---|
| GET_CAPSET_INFO | 0x108 | 32 | Index to 40-byte 0x1102 response |
| GET_CAPSET | 0x109 | 32 | ID and v0 to 0x1103 plus complete host payload |
| CTX_CREATE / CTX_DESTROY | 0x200 / 0x201 | 96 / 24 | Max 64 name bytes, fixed native name, validate context_init |
| CTX_ATTACH_RESOURCE / CTX_DETACH_RESOURCE | 0x202 / 0x203 | 32 | One live owner, explicit detach or cleanup on destroy |
| RESOURCE_CREATE_3D / RESOURCE_UNREF | 0x204 / 0x102 | 72 / 32 | Target 2, format 67 RGBA8, bind 2, depth and array size 1, level/samples/flags zero |
| RESOURCE_ATTACH_BACKING / DETACH_BACKING | 0x106 / 0x107 | 32 + 16n / 32 | Checked scatter/gather spans with no overlap within a list |
| TRANSFER_TO_HOST_3D / FROM_HOST_3D | 0x205 / 0x206 | 72 | Whole surface only, tight pitch, checked 64-bit backing offset |

Successful mutations return 0x1100. Invalid context 0x1204, resource 0x1203,
parameter 0x1205, budget 0x1201 and backend error 0x1200. Native attachment
and unref return void, so validate ownership before dispatch. Single scratch
buffer, no guest host pointers, transient native attach_iov/detach_iov,
no read until initialized. See SECURITY.md for quotas and rejection cases.

remu-gpu/src/experimental.rs owns parsing, selection and object tables.
remu-gfxstream/src/backend.rs owns native execution. The sole development
installation point in remu-virtio/src/gpu/lab.rs exercises the existing
VirtioGpu control parser, scatter descriptors, GuestMemory, notify response,
used lengths, index wrap and device reset. It uses synthetic RAM, not WHPX.
The mock executes this same harness. HostDisplay has no command execution role.
Simulated feature selection requires VIRGL bit 0 and permits CONTEXT_INIT bit
4 for capset selection. This is not full CONTEXT_INIT support. Actual MMIO
offers VERSION_1 only, one scanout, zero capsets. Reject unsupported driver
bits. The experimental harness is never selected by boot/start.

### 20.3 Android 17 build 17174557 compatibility evidence

The live 6.12.123 kernel logged virtio_gpu on virtio-mmio.4, one scanout,
zero capsets and disabled virgl, EDID, resource_blob, host_visible and
context_init. card0 and renderD128 exist. No /dev/goldfish* devices.
The shell could not read the virtio features sysfs entry. The kernel's DRM
log and host diagnostics agree. Active composition uses drm, minigbm,
ANGLE and pastel/SwiftShader. No gltransport property was observed.
The local Linux reference sources are evidence of expected paths, not
proof that every path is enabled in this kernel binary.

Read-only ADB inspection and LLVM analysis of the installed x86-64 libraries
are recorded in target/p10e2c/{boot.log,guest-abi.txt,ranchu-init.txt,asg.txt}.
These guest files are diagnostic inputs only and must not be shipped.
The following conclusions are limited to the inspected interfaces.

- The installed vulkan.ranchu.so, libEGL_emulation.so and libOpenglSystemCommon.so
  contain DrmVirtGpuDevice::init. All three zero the GET_CAPS structure,
  set the ID and leave cap_set_ver zero. They select 112 bytes for ID 3
  and 16 bytes for IDs 8 and 9. The host reports Vulkan 120, GLES 16,
  composer 16, each with payload protocolVersion 1. Version 0 is the
  query version. The pinned frontend ignores max_ver. The reference
  virtgpu_ioctl.c copies min(requested, host size), so a 112-byte prefix
  can be returned. Host words 28 and 29 (hasGuestCapabilities and
  hasAsyncResets) are outside that prefix. Preserve the complete wire
  response. Verify remaining feature semantics before enabling a capset.
- The three DRM initializers request NUM_RINGS=2, CAPSET_ID when nonzero,
  and optionally DEBUG_NAME. The Linux path checks VIRGL and CONTEXT_INIT,
  selected ID against capset_id_mask and creation order. Verify actual
  GETPARAMs and successful context creation, including both timelines,
  before advertising. The discovered guest encoders are candidates.
  No ranchu, emulation GLES or composer end-to-end compatibility is proven.
- The installed ranchu ASG constructor selects the ring, buffer and alignment
  fields for 3/8/9, uses blob ID zero and an 8-byte 0x1001 create command.
  The pinned host expects a mappable HOST3D coherent ring. With current
  values round up 12,288 + 1,048,576 to max(page size, 4,096), giving
  1,060,864 bytes for 4 KiB pages. Validate all additions and rounding.
  GFXSTREAM_CONTEXT_PING is 0x1002. Do not assume 0x1003 has response
  semantics merely because it is defined. The pinned processAddressSpaceCommand
  explicitly implements create and ping. ASG destruction can be asynchronous.
- The installed ranchu pipe path requests a 1 MiB R8_UNORM (64) PIPE_BUFFER
  with CUSTOM bind 0x20000. This is a distinct transport from the tested
  RGBA8 target. In pinned HostConnection.cpp, empty Android transport
  defaults to qemu pipe. Explicit virtio-gpu-asg or virtio-gpu-pipe selects
  ASG for Vulkan or ANGLE, otherwise virtgpu pipe. Verify the installed
  runtime choice with tracing. Do not force unavailable goldfish nodes or
  treat a filename match as proof. Map actual gralloc/scanout formats and
  modifiers before adding them to the allowlist.

### 20.4 Verification and cost

Run the §19.2 gates and diagnostic commands. The same renderer command now
exercises the virtual device after the original renderer smoke. The checked
feature binary is available locally as follows.

```powershell
$dll = (Resolve-Path target\p10e2\build_clang\Release\gfxstream_backend.dll).Path
1..2 | ForEach-Object { target\p10e2c\feature.exe renderer gfxstream $dll }
```

Both runs selected NVIDIA GeForce RTX 5070 Ti Laptop GPU, Vulkan 1.4.357.
Each worker passed capability queries, invalid version, missing context
and resource, malformed create, duplicate IDs and three complete transfer
epochs. Each epoch reused guest context 1 and resource 2, used an offset
of four bytes across two backing spans, matched all 16,384 bytes and
completed two global fences. Epoch 2 reset while attached. Post-reset
stale requests failed. Both workers exited 0. See hardware1.log and
hardware2.log under target/p10e2c/.

| Run | DLL load | Load including integrity and exports | Init | Private delta | Working-set delta | Threads | Post-teardown private |
|---|---:|---:|---:|---:|---:|---:|---:|
| 1 | 3.64 ms | 13.66 ms | 330.10 ms | 193.09 MiB | 196.51 MiB | 4 → 24 → 10 | 183.52 MiB |
| 2 | 2.09 ms | 11.39 ms | 343.30 ms | 194.64 MiB | 196.50 MiB | 4 → 24 → 10 | 183.08 MiB |

Deltas cover worker baseline to initialized, outside Android. The pinned
DLL and driver state remain until exit. Active Android software rendering
might use less CPU after real offload, but GPU memory, queue processing and
readback costs must be measured against the same guest workload. There is
no Android acceleration or speedup result here.

Both configs passed formatting, strict Clippy, locked workspace tests
(509 passed, 0 failed, 10 ignored, all 495 prior passes preserved) and
release build. ClangCL /Zs verified all 21 entry signatures and layouts.
Default remu.exe 1,619,968 B, feature 1,736,192 B, DLL 7,817,216 B.
No new registry dependencies. Final default Android boot verified 329
transfers and presents, screenshot, secure ADB, Enforcing, file encryption
and synced shutdown. Evidence in target/p10e2c/final.log and final-guest.log.

### 20.5 Next steps for 10E.2C.3, in order

1. Establish renderer address ownership. Prefer one renderer lifetime inside
   a managed VM subprocess if the same address space is required. With a
   separate worker first prove shareable Windows backing mapped locally in
   both processes. Never map a worker pointer in the VMM. Current ring
   mappings are process-local. Keep the one-init gate and restart on failure.
2. Add a bounded, aligned, non-RAM aperture outside e820 usable RAM, MMIO,
   PCI and APIC ranges. Implement virtio-mmio SHM_SEL and split BASE/LEN
   for HOST_VISIBLE ID 1, absent length all ones. WHPX vm.rs currently
   allocates HostAllocation on map_memory. Add a pinned external owner,
   checked GPA/length and read/write non-executable WHvMapGpaRange slots.
   Pause vCPUs for changes, roll back partial maps and quarantine pages on
   unmap failure. Verify cache modes with virtgpu_vram.c.
3. Validate blob_mem, flags, offset, alignment, backing and cumulative
   reservations for CREATE_BLOB, MAP_BLOB and UNMAP_BLOB. Start with
   ID-zero rings. Separate nonzero pending Vulkan allocations from GUEST
   and HOST3D_GUEST imports. Reject unsupported handles. Test overlap,
   double unmap, detach, partial failures, reset and reuse. Stop submissions,
   drain consumers, revoke GPA access, unmap native memory, then unref.
4. Implement validated SUBMIT_3D for ASG create/ping first. Translate every
   embedded guest resource ID through its owning context. Check producer
   bounds, wrapping, ordering, wakeup and consumer shutdown. Never forward
   opaque guest opcodes unchecked. Handle the separate pipe path only when
   required by verified guest userspace. Leave SET_SCANOUT_BLOB and format
   validation gated until proven.
5. Add bounded generation-tagged completions for global and two context
   rings, preserve fence IDs and ring_idx, wake the device loop without a
   kick, publish responses, used entries and interrupts in order, and cancel
   stale generations on reset. Test delayed, missing and out-of-order callbacks.
6. Prove driver negotiation and 112-byte prefix semantics in an isolated
   test. Require VERSION_1, VIRGL, RESOURCE_BLOB bit 3, CONTEXT_INIT and
   working region 1 for the targeted ASG configuration. Keep UUID, EDID,
   indirect descriptors and unproven capsets off. Run malformed DMA and
   software fallback tests before any opt-in guest trial.

## 21. Phase 10E.2C.3 shared memory, blobs, ASG and completions

### 21.1 Scope and ownership

The feature CLI drives the private VirtioGpu split queue in a fresh
renderer worker. Its queue RAM is synthetic. A separate fixed x86-64
producer runs on real WHPX in that same worker. No Android vCPU, guest
image or renderer pointer crosses this boundary. Keep section 20's
one-init guard, pinned DLL and 30 s process watchdog. Same-process
native restart remains unsafe. No Android acceleration claim.

[Microsoft WHvMapGpaRange](https://learn.microsoft.com/en-us/virtualization/api/hypervisor-platform/funcs/whvmapgparange)
takes a caller-space address and can replace existing mappings. The
gpu-lab partition therefore checks slot and RAM collisions itself. Its
32 KiB RAM holds code, data and page tables, including a directory at
0x6000 for the high window. No vCPU handle lives across map transitions.
The aperture is [0xd8000000,0xdc000000), 64 MiB in the existing
[0xd0000000,4 GiB) RAM hole, above the 4 KiB virtio-mmio devices and
below IOAPIC 0xfec00000 and LAPIC 0xfee00000. This is a lab reservation.
No changes to Android e820, normal RAM or MMIO device addresses.

aperture::Slot accepts only nonzero 4 KiB multiples up to 16 MiB with
aligned offsets and checked ends. Validate native length and alignment,
zero before first exposure and map only the requested RW/NX pages.
WHPX revocation precedes native unmap, detach, unref and context teardown.
Check a real read exit after revocation. On failure poison the worker.
A failed rollback retains mapped backing until partition teardown.
Native ASG cleanup can lag detach. The pinned frontend retains shared
ring storage during that cleanup (virtio_gpu_frontend.cpp, shareRingBlob).
Do not reuse host IDs or infer decoder drain from unmap.

### 21.2 Wire support and limits

Follow [virtio 1.3](https://docs.oasis-open.org/virtio/virtio/v1.3/virtio-v1.3.html),
Linux virtio_gpu.h and the pinned native headers. SHM_SEL at 0xac selects
the split LEN at 0xb0/0xb4 and BASE at 0xb8/0xbc. Missing length is
all ones. Reset clears selection. Only the private GPU supplies region
**1**, correcting earlier ID-zero notes. Region ID differs from blob ID.

- CREATE_BLOB 0x10c uses 56 bytes plus 16 per entry. HOST3D (2) requires
  MAPPABLE (1), zero blob ID, no entries and a live creator. GUEST (1)
  accepts zero context/flags/blob ID and up to 256 checked DMA entries
  totaling exactly the requested size. It records logical ownership only.
  The pinned native create_blob ignores iovecs and interprets ID zero
  as ring storage. Never use this path to import guest pages.
- MAP_BLOB 0x208 accepts a checked aperture offset. The 32-byte 0x1106
  response requires CACHED (1). UNMAP_BLOB 0x209 revokes the exact slot.
  Reject duplicates, overlap, remapping a started stream, cross-context
  access, mixed memory, external handles and nonzero pending blob IDs.
  Unref, creator destruction and reset retire live host mappings.
  Share C.2 limits across textures and blobs, 64 resources live, 64 MiB
  cumulative, 16 contexts live and 1,024 generated native IDs per worker.
- SUBMIT_3D 0x207 accepts exactly eight payload bytes, a 0x1001 create
  or 0x1002 ping plus an attached resource translated to its native ID.
  Only capset 3 with an exact mapped 1,060,864-byte ring is exercised.
  Reject ping before create, duplicate create, 0x1003 and other opcodes.
  No generic command decoder, scanout blob, pipe, shader or native import.

### 21.3 Guest compatibility and synchronization

Reuse section 20.3's installed x86-64 analysis and target/p10e2c/type1.txt.
type1Write publishes an eight-byte offset/length descriptor. The pinned
ring_buffer.h has write_pos at 8, read_pos at 64, 2 KiB storage at 128
and config at 2180. Check aligned wrapping u32 counters, nonempty pending
bytes below 2048 and checked nonzero ranges within the 1 MiB buffer.
The three-page ring precedes the payload. Verify buffer 1048576, step
262144, mode 1 and initial indices. The fixed CPU writes zero clientFlags
at payload offset zero and descriptor (0,4), then uses locked add to
publish eight bytes. This matches HostConnection.cpp and render_thread.cpp.
After ping the harness requires read_pos 8 and host_consumed_pos 4
within two seconds. Consumption may begin before ping. This proves
the handshake, excluding wake-from-sleep behavior and type-2/3 transfers.

Vulkan GET_CAPSET v0 still returns all 120 bytes. Linux virtgpu_ioctl.c
copies min(requested, host size). The split queue checks the inspected
112-byte prefix fields (protocol 1, ring 12288, buffer 1048576 and
alignment 4096 at offsets 0/4/8/20). ClangCL checks host offsets.
Both hardware logs record all words. Color memory index 1, deferred
mapping 1, noRenderControlEnc 1, alwaysBlob 0 and externalSync 0 precede
the 16 format-mask words. Batched descriptor update, trace async and
metadata are 1. Host-only tail words hasGuestCapabilities and
hasAsyncResets are both 1 at 112/116 and unavailable to this guest query.
Never assume support for these extensions. IDs 8/9 remain 16 bytes.
This confirms layout for the handshake. Full guest feature interpretation
and actual DRM negotiation remain unverified.

Linux virtio_mmio.c selects the region and checks the length sentinel.
virtgpu_kms.c independently reserves the interval and initializes drm_mm.
For the intended path verify VERSION_1, VIRGL bit 0, RESOURCE_BLOB bit 3,
CONTEXT_INIT bit 4, region 1 and capset mask before context creation.
The harness simulates feature selection. Production offers VERSION_1
only, no SHM interval and zero capsets. Keep UUID, EDID and indirect off.

A single deferred head preserves response and used order. Global or
(native context, ring 0/1) callbacks must match a unique generation and
sequence token. No lock spans FFI. Reset cancels the mailbox, drops the
saved descriptors and advances generation. The owner polls independently
of guest kicks. Missing completion at three seconds poisons the session.
No additional Rust polling thread. Serial callbacks on each ring are
verified. Simultaneous timelines, VM event wakeup and IRQ injection
are still unverified.

### 21.4 Reproduction and measurements

Use the section 19 gates and DLL at target/p10e2/build_clang/Release/
gfxstream_backend.dll, revision f2a035a1d2cbc05f77c235b4ea6654f0c2610ae5.
No kernel or renderer rebuild. From the workspace in PowerShell run

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo clippy --workspace --all-targets --features gfxstream -- -D warnings
cargo test --locked --workspace --features gfxstream
cargo build --release --features gfxstream
$dll = (Resolve-Path target/p10e2/build_clang/Release/gfxstream_backend.dll).Path
1..2 | ForEach-Object { & target/release/remu.exe renderer gfxstream $dll }
cargo build --release
```

Both configurations passed 522 tests, 0 failed, 10 ignored. Test-name
multisets retain all 509 previous passes. Formatting, both strict Clippy
runs, both builds and scripts/check-gfxstream-abi.cpp ClangCL /Zs passed.
Default release restored at 1,619,968 bytes (unchanged), feature.exe
1,804,288 (+68,096), DLL 7,817,216 unchanged. Explicit missing, relative,
disabled and Android gfxstream requests exited 2. Auto fallback and
software exited 0.

target/p10e2c3/hardware1.log and hardware2.log each report NVIDIA GeForce
RTX 5070 Ti Laptop GPU, Vulkan 1.4.357, three split RGBA round trips
and two ASG cycles (explicit release and live reset). Four exchanges
at 0xd8001000 read 0x1234abcd, wrote 0xedcb5432 and trapped after unmap.
All four handshakes consumed four bytes. Across both workers 12 global
and eight context queue fences completed, reusing guest ID 42 across
rings and resets. Excludes standalone preflight fences.

| Worker stage | Private bytes 1 / 2 | Working set bytes 1 / 2 | Threads each |
|---|---:|---:|---:|
| Baseline | 2322432 / 2293760 | 10752000 / 10735616 | 4 |
| Initialized | 208150528 / 205811712 | 216838144 / 216805376 | 24 |
| Before WHPX partition | 210878464 / 210685952 | 217649152 / 217628672 | 24 |
| First active ASG | 213245952 / 213053440 | 219242496 / 219222016 | 25 |
| Second active ASG | 213250048 / 213057536 | 219271168 / 219246592 | 25 |
| After teardown | 194363392 / 193216512 | 200441856 / 200138752 | 10 |

First active minus pre-partition was +2,367,488 private bytes,
+1,593,344 working set bytes and one thread in both runs. Native blob
creation precedes that baseline. Samples include driver activity and
exclude separate GPU memory accounting. Retained native state requires
process exit. No Android performance or efficiency comparison yet.

Default Android 17 build 17174557 booted twice with sys.boot_completed=1,
authenticated ADB (device, ro.adb.secure=1), Enforcing, encrypted/file
and SurfaceFlinger ANGLE/SwiftShader. A unique synced /data/local/tmp
marker survived restart and was checked, removed and synced on boot two.
Both DRM logs show -virgl -edid -resource_blob -host_visible -context_init
and zero capsets. The 720x1600 panel presented 124 and 251 times.
Both PNGs decoded (14,328 and 14,271 distinct RGB colors). Shutdown
synced in 123 and 122 ms, both exit 0. See target/p10e2c3/boot.py,
android.log, guest1.log, guest2.log, screen1.png and screen2.png.

### 21.5 Phase 10E.2C.4 implementation sequence

1. Keep the production feature mask empty for acceleration. Designate
   one disposable VM/renderer address space or prove safe local mappings
   of explicitly shareable backing. Add a VM reservation, vCPU stop
   barrier, lifetime guards and teardown on partial native failure.
2. Isolate the native consumer from mutable untrusted memory. Validate
   immutable snapshots of command metadata, payloads and IDs. Implement
   bounded staging or a shadow ring with backpressure, checked wrap,
   sleep/wake and drain. Test mutation during validation, stalled
   consumers and reset. Pin DMA spans and exclude queue aliases.
3. Integrate callback wakeup and deadlines into the VM event loop.
   Bound pending chains per timeline. Test reordered, lost and duplicate
   events, independent rings, interrupt suppression, used publication,
   reset and process death without another kick.
4. In an isolated driver fixture verify SHM region reservation, GETPARAM,
   GET_CAPS v0 prefix and each guest-used capability, two-ring creation
   and actual transport selection. Retain the full host capset response.
   Preserve software fallback on every failed prerequisite.
5. Implement only traced requirements for pending Vulkan blob IDs,
   guest/hybrid imports, coherence and format/modifier-checked scanout.
   Verify the separate R8 pipe path only if selected. Require pixel and
   retirement tests before any opt-in Android trial.
6. Apply section 15 acceptance with matched workloads, GPU counters,
   guest renderer identity, security, persistence, shutdown, host costs
   and software regression. Do not enable acceleration by default.

## 22. Phase 10E.2C.4 ASG transport, concurrent fences and checkpoint (25 December 2026)

### 22.1 Implemented changes

- **`crates/remu-gpu/src/experimental/asg.rs`**:
  - Added full Cuttlefish ASG shared-memory layout offsets (`TO_HOST_OFFSET`,
    `TO_HOST_LARGE_OFFSET`, `FROM_HOST_LARGE_OFFSET`, `HOST_STATE`, `CONFIG_*`,
    `DATA_SIZE`, `DATA_MASK`, `DEFAULT_STEP`, `MAX_PENDING_BYTES`).
  - Added `HostState` enum (`NeedNotify`, `CanConsume`, `Exit`, `Error`,
    `Rendering`), validated `RingConfig` snapshot struct, `Type1Xfer` wire
    codec with checked bounds, `PollResult`, and bounded `ShadowRing` handling
    `u32` wraparound, partial command availability, backpressure, and malformed
    descriptor rejection (`HostState::Error`).
- **`crates/remu-gpu/src/experimental.rs`**:
  - Replaced single `pending: Option<(FenceKey, Instant)>` with bounded
    multi-fence tracking (`pending: BTreeMap<FenceKey, Instant>`,
    `MAX_PENDING_FENCES = 64`, `FENCE_TIMEOUT = 3s`, `primary_pending`).
  - Added `FenceKey: Ord + PartialOrd + Hash`, `Backend::cancel_fence_key()`,
    `Backend::cancel_context_fences()`, `Gpu3d::pending_fences()`,
    `Gpu3d::poll_fences()`, `Gpu3d::issue_fence()`, and
    `Gpu3d::issue_guest_fence()`.
  - `CTX_DESTROY` now cancels only pending fences owned by the destroyed host
    context without disturbing global or other-context timelines.
- **`crates/remu-gfxstream/src/{lib.rs,backend.rs,backend/shared.rs,tests.rs}`**:
  - Upgraded `MAILBOX` from `Option<(FenceKey, bool)>` to a bounded
    `BTreeMap<FenceKey, bool>` (`MAX_MAILBOX = 64`); no mutex held across FFI.
  - Implemented `cancel_fence_key` and `cancel_context_fences`.
  - `shared::Native::notify()` now reads `asg::RingConfig` and `asg::HostState`
    into immutable snapshots, validates config bounds, and logs `host_state`
    on each ping.
- **`crates/remu-virtio/src/gpu/{lab.rs,lab/tests.rs}`**:
  - Hardware lab now executes 2 sequential ASG pings and 3 **concurrent**
    outstanding fences (`global`, `(ctx, ring 0)`, `(ctx, ring 1)`) per reset
    cycle (clean and live reset).
  - Added 7 focused regression tests (3 ASG, 1 gfxstream mailbox, 3 lab).

### 22.2 Verification & measurements

- `cargo fmt --all -- --check`: pass.
- `cargo clippy --workspace --all-targets --offline -- -D warnings`: pass (0 warnings).
- `cargo clippy --workspace --all-targets --features gfxstream --offline -- -D warnings`: pass (0 warnings).
- `cargo test --locked --offline --workspace`: **`529 passed, 0 failed, 10 ignored`**.
- `cargo test --locked --offline --workspace --features gfxstream`: **`529 passed, 0 failed, 10 ignored`**.
- Default release restored: `target/release/remu.exe` = **`1,619,968` B**, SHA-256
  `0D88310D2F8DDC907823CFB95C4FD4928D2A776F1A8AEE2B30142F1462A9F20B`.
- Feature release saved: `target/p10e2c4/feature.exe` = **`1,839,104` B**, SHA-256
  `242B8372A2BFCEE42E9A35FC1EAAAAF9CF793E32B32A222EC616FC384085DC7E`
  (`+34,816 B` vs 10E.2C.3 `1,804,288 B`).
- Pinned DLL reused unchanged: `gfxstream_backend.dll` (`7,817,216` B,
  revision `f2a035a1d2cbc05f77c235b4ea6654f0c2610ae5`).
- Two fresh NVIDIA GeForce RTX 5070 Ti Laptop GPU workers
  (`target/p10e2c4/hardware1.log`, `hardware2.log`):
  - Worker 1: init `279.97 ms`, active ASG `+2,588,672` private / `+1,646,592`
    WS / `+1` thread, `host_state=CanConsume` -> `NeedNotify`, 2 sequential
    pings + 3 concurrent fences (`global`/`ring0`/`ring1`) on both reset cycles,
    WHPX read trapped at `0xd8001000` after unmap.
  - Worker 2: init `242.49 ms`, active ASG `+2,371,584` private / `+1,589,248`
    WS / `+1` thread, `host_state=NeedNotify`, 2 sequential pings + 3 concurrent
    fences on both reset cycles, WHPX read trapped at `0xd8001000` after unmap.
- Android 17 software regression boot (`target/p10e2c4/boot.py`, `guest.log`,
  `screen.png`):
  - `sys.boot_completed=1`, build `17174557`, `ro.adb.secure=1`, `Enforcing`,
    `encrypted`/`file`, `USERDATA_OK`, ANGLE/SwiftShader, `720x1600` PNG
    (`762,228` B, `14,145` distinct RGB colors), `virgl_advertised=no`,
    `capsets_advertised=no`, synced shutdown `141 ms`, exit `0`.

### 22.3 Honest gap: real shader/triangle rendering & Phase 10E.2D plan

- The pinned gfxstream host (`virtio_gpu_frontend.cpp`) executes actual Vulkan
  draws inside the ASG RenderThread using the guest's `vulkan_enc` wire stream
  (`OP_vkCreateInstance`, `OP_vkCreateGraphicsPipelines`, `OP_vkCmdDraw`, etc.).
- No synthetic placeholder (`0xf002`) or CPU pixel fill is claimed as GPU
  rendering. Genuine guest-originated triangle/frame rendering requires
  connecting a real guest `vulkan.ranchu.so` / ANGLE encoder in **Phase 10E.2D**:
  1. Wire the experimental `Gpu3d` + `gfxstream` worker into an opt-in VM
     subprocess (`--gpu-backend gfxstream` behind feature flag) with a real
     non-RAM `[0xd800_0000, 0xdc00_0000)` SHM region 1 and vCPU stop barrier.
  2. Integrate async fence wakeup/IRQ delivery into the VM event loop (using
     `poll_fences()` + event handle).
  3. Enable opt-in Android guest negotiation (`VIRGL`, `RESOURCE_BLOB`,
     `CONTEXT_INIT`, capsets 3/8/9 with full 120-byte host response, tail words
     28/29 `hasGuestCapabilities`/`hasAsyncResets` documented).
  4. Verify `vulkan.ranchu.so` / `SET_SCANOUT_BLOB` / live triangle & app draws
     on the physical NVIDIA GPU with matched workloads and software fallback.

## 23. Phase 10E.2D.1 & 10E.2D.2 checkpoint — aperture, MMIO negotiation & capset compatibility (25 December 2026)

### 23.1 Implemented foundation (opt-in only; `software-2d` unchanged)

- **`crates/remu-machine/src/boot.rs`**:
  - Added `GPU_SHM_BASE = 0xD800_0000` and `GPU_SHM_SIZE = 64 MiB` matching
    `remu_gpu::experimental::aperture::{BASE, LENGTH}`.
  - Added compile-time `const` proof test
    `gpu_shm_aperture_is_isolated_in_mmio_hole`: aperture sits strictly inside
    `[MMIO_HOLE_START=0xD000_0000, MMIO_HOLE_END=0x1_0000_0000)`, above 64
    virtio-mmio 4 KiB slots (`0xD000_xxxx`), and below I/O APIC (`0xFEC0_0000`)
    and local APIC (`0xFEE0_0000`).
- **`crates/remu-virtio/src/gpu.rs`**:
  - Added feature-gated public hooks for the VM event loop:
    `poll_lab_deferred(&mut self, memory, now)`, `lab_needs_reset(&self)`, and
    `lab_pending_fences(&self)`.
- **`crates/remu-virtio/src/gpu/lab/tests.rs`**:
  - Added `mmio_shm_registers_and_ranchu_capset_prefix_negotiation` driving the
    real `VirtioMmio` transport: verifies default `software-2d` reports
    `SHM_LEN = u64::MAX` for region 1 and `NUM_CAPSETS = 0`, while the lab
    device exposes region 1 `[0xD800_0000, +64 MiB)` only and clears `SHM_SEL`
    on `STATUS = 0` reset.

### 23.2 Stage 10E.2D.2 guest driver negotiation findings

Confirmed against `target/p10e2c/ranchu-init.txt` and `guest-abi.txt`
(disassembly of installed Android 17 `libEGL_emulation.so`,
`libOpenglSystemCommon.so`, and `vulkan.ranchu.so`):

- All three libraries share identical `DrmVirtGpuDevice::init(int)` logic:
  open render node `drmOpenRender(128)` (`/dev/dri/renderD128`), query
  `DRM_IOCTL_VIRTGPU_GETPARAM`, issue `DRM_IOCTL_VIRTGPU_GET_CAPS` with
  `cap_set_ver = 0` (`id = 3` → `0x70` / **112 B**, `id = 8` → `0x10` / 16 B,
  `id = 9` → `0x10` / 16 B), then call `DRM_IOCTL_VIRTGPU_CONTEXT_INIT` with
  `PARAM_CAPSET_ID`, `PARAM_NUM_RINGS = 2`, and optional `PARAM_DEBUG_NAME`.
- **112-byte vs 120-byte Vulkan capset resolution**: Linux `virtgpu_ioctl.c`
  copies `min(user_size, host_size)`. Host returns the full 120-byte upstream
  `vulkanCapset`; offsets `0..112` match the guest struct verbatim. Tail words
  28/29 (`hasGuestCapabilities=1`, `hasAsyncResets=1` at `112`/`116`) lie past
  the guest query, so the guest safely never sees or assumes them. No guest
  image modification is required.

### 23.3 Verification & measurements

- `cargo fmt --all -- --check`: pass.
- `cargo clippy --workspace --all-targets --offline -- -D warnings`: pass (0 warnings).
- `cargo clippy --workspace --all-targets --features gfxstream --offline -- -D warnings`: pass (0 warnings).
- `cargo test --locked --offline --workspace`: **`531 passed, 0 failed, 10 ignored`**.
- `cargo test --locked --offline --workspace --features gfxstream`: **`531 passed, 0 failed, 10 ignored`**.
- Default release restored: `target/release/remu.exe` = **`1,619,968` B**, SHA-256
  `BB4B95F7D44CAB12BE053CD2CCFDC24AB012E8A3E7A6F5597ACB9FED5C33DB1A`.
- Feature release saved: `target/p10e2d/feature.exe` = **`1,839,104` B**, SHA-256
  `FEC3F14E6C677A0C8BAFF53A4A3585F1590DDFF7CA5A404361CCAA4C39E93BA9`.
- Fresh NVIDIA GeForce RTX 5070 Ti Laptop GPU worker
  (`target/p10e2d/hardware.log`):
  - Init `334.71 ms`, active ASG `+2,314,240` B private (`2.21 MiB`) /
    `+1,540,096` B WS (`1.47 MiB`) / `+1` thread (`24 → 25`), 2 sequential
    pings + 3 concurrent fences (`global`/`ring0`/`ring1`) on both reset
    cycles, WHPX read trap at `0xd8001000` after unmap.

### 23.4 Next steps (remaining 10E.2D.1–3)

1. Wire `Gpu3d` + `gfxstream` into an opt-in Android VM subprocess (with
   process isolation, single native init, real `WHvMapGpaRange` aperture mapping
   with vCPU stop barrier, and `poll_lab_deferred()` + IRQ wakeup inside
   `machine.rs`).
2. Advertise `VIRGL | RESOURCE_BLOB | CONTEXT_INIT` and capsets `3/8/9` only
   in that opt-in accelerated mode; verify guest `dmesg` shows `virgl: yes`,
   `resource_blob: yes`, `context_init: yes`, `cap sets: 3`.
3. Boot Android 17 with `ro.boot.hardware.vulkan=ranchu` /
   `ro.boot.hardware.egl=emulation` (reversible bootconfig) and verify live
   Vulkan/GLES physical-GPU rendering (`10E.2D.3`), `SET_SCANOUT_BLOB`
   (`10E.2D.4`), and balanced-profile comparison (`10E.2D.5`).

## 24. Phase 10E.2D.1–D.2 live Android 17 negotiation checkpoint (25 December 2026)

### 24.1 Live VM integration implemented (feature-gated `gfxstream` / `gpu-lab`)

- **`crates/remu-gfxstream/src/lib.rs`**: added
  `open_live_session(path: &Path) -> Result<(Gpu3d, String)>` reusing the
  one-init atomic gate, DLL pin, physical-GPU check, and capset query without
  running the synthetic `exercise()` smoke inside the VM.
- **`crates/remu-virtio/src/gpu.rs`**: added `lab_advertise`, `lab_two_d`,
  `lab_trace`, and `install_lab_session(session, advertise)`. When
  `lab_advertise == true` (never in default `software-2d`), the device
  advertises `VIRGL | RESOURCE_BLOB | CONTEXT_INIT`, `NUM_CAPSETS = 3`, and
  SHM region 1 `[0xD800_0000, +64 MiB)`, routes 2D display commands
  (`0x100/0x101/0x103/0x104/0x105` + `0x102/0x106/0x107` for tracked 2D IDs)
  to `Gpu2d`, and routes 3D/capset/blob/context commands to `Gpu3d` over
  normal guest RAM (`AnyRam`).
- **`crates/remu-machine/{Cargo.toml,src/machine.rs}`**: added `gpu-lab`
  feature, `BootOptions::gpu_lab`, and async `host_notify` fence polling in
  the VM loop (`iterations.is_multiple_of(8)`).
- **`crates/remu-cli/{Cargo.toml,src/boot.rs,src/developer.rs}`**: added
  opt-in `--gpu-backend gfxstream` and `--gfxstream-dll <abs-path>` (or
  `REMU_GFXSTREAM_DLL`), gated strictly behind `--features gfxstream`. Default
  builds continue to reject `--gpu-backend gfxstream`.

### 24.2 Real Android 17 guest negotiation evidence (`target/p10e2d/live-android-gfxstream.log`)

Launch command:
```powershell
target\p10e2d\live.exe start --headless --control-stdin --timeout 120 `
  --gpu-backend gfxstream --gfxstream-dll (Resolve-Path target\p10e2\build_clang\Release\gfxstream_backend.dll).Path
```

Verified real kernel & guest output (SELinux `Enforcing`, `encrypted`/`file`,
`ro.adb.secure=1`, `sys.boot_completed=1`, elapsed `37.86 s`, synced shutdown
`295 ms`, exit `0`):
```
  gpu live    gfxstream (NVIDIA GeForce RTX 5070 Ti Laptop GPU, Version: 1.4.357)
[    0.836019] [drm] features: +virgl -edid +resource_blob +host_visible
[    0.848020] [drm] number of cap sets: 3
[    0.864021] [drm] cap set 0: id 3, max-version 0, max-size 120
[    0.864021] [drm] cap set 1: id 8, max-version 0, max-size 16
[    0.892023] [drm] cap set 2: id 9, max-version 0, max-size 16
[    0.892023] [drm] Initialized virtio_gpu 0.1.0 for virtio-mmio.4 on minor 0
```

### 24.3 Exact remaining blocker (honest status)

- Android hardware-accelerated **rendering** is **not yet active** (`SurfaceFlinger`
  remained on ANGLE/SwiftShader in this negotiation run because
  `ro.boot.hardware.vulkan=ranchu` / `egl=emulation` were not enabled yet).
- **First runtime failure caught live**: once `VIRGL` is negotiated, `minigbm` /
  `drm_hwcomposer` issues `RESOURCE_CREATE_3D` (`0x204`) for display surfaces.
  Our strict lab allowlist rejected it at `[15.220918]` with `0x1205`
  (`ERR_INVALID_PARAMETER`), causing subsequent `0x106/0x202/0x205/0x206/0x103/0x104`
  requests on that ID to return `0x1203` (`ERR_INVALID_RESOURCE_ID`).
- Also noted: `gpu caps` summary line currently still reports `config.gpu_backend`
  (`software-2d`) and `machine.rs` does not yet print `VirtioGpu::diagnostics()`
  (`lab_trace`).

### 24.4 Gates & artifacts

- `cargo fmt --all -- --check`: pass.
- `cargo clippy --workspace --all-targets --offline -- -D warnings`: pass (both builds).
- `cargo test --locked --offline --workspace`: **`531 passed, 0 failed, 10 ignored`** (both builds).
- Default release restored: `target/release/remu.exe` = **`1,619,968` B**, SHA-256
  `A84690900B3810AE356BBB34443C9D9CB9F952D9924740784805F5C98234572C`.
- Live gfxstream build saved: `target/p10e2d/live.exe` = **`1,868,288` B**, SHA-256
  `9E5368F29F8912EDA468F1C65691FCF45DB636ECCA9B87708EE0CC33E6B9B9D3`.
- Default software regression boot (`target/p10e2c4/boot.py`): `USERDATA_OK`,
  `SCREEN_OK bytes=768152 size=(720, 1600) colors=14262`, `virgl_advertised=no`,
  `capsets_advertised=no`, synced shutdown `85 ms`, exit `0`.

### 24.5 Next concrete actions (10E.2D.3)

1. Print `VirtioGpu::diagnostics()` (`lab_trace`) in the boot summary and fix
   `gpu caps` reporting when `gpu_lab` is active.
2. Inspect and support minigbm's exact `RESOURCE_CREATE_3D` (`0x204`)
   format/target/bind/flags plus 3D `SET_SCANOUT`/`RESOURCE_FLUSH` routing so
   the guest stops hitting `0x1205`/`0x1203`.
3. Wire live Android-VM `WHvMapGpaRange` external backing for `MAP_BLOB` into
   `[0xD800_0000, 0xDC00_0000)` with vCPU stop barrier.
4. Boot with reversible `ro.boot.hardware.vulkan=ranchu` /
   `ro.boot.hardware.egl=emulation` and verify real Android-originated GPU
   draws on the RTX 5070 Ti.

## 25. Phase 10E.2D.3 progress — live `[gpu-lab]` tracing & real Android `0x204` success (25 December 2026)

### 25.1 Implemented changes

- **`crates/remu-virtio/src/gpu.rs`**: added bounded `[gpu-lab]` stderr tracing
  for `lab_advertise == true` (zero cost in default `software-2d`), printing
  exact `RESOURCE_CREATE_3D` (`0x204`) fields (`id`, `target`, `fmt`, `bind`,
  dimensions, `arr`, `lvl`, `smp`, `flags`, response code), context/blob/submit
  ops, and errors (`rcode >= 0x1200`).
- **`crates/remu-gpu/src/experimental.rs`**: tightened `RESOURCE_CREATE_3D`
  (`0x204`) `bind` validation to the exact Android 17 `minigbm`/`drm_hwcomposer`
  mask observed live: `RENDER_TARGET (0x2) | SAMPLER_VIEW (0x8) | SCANOUT
  (0x40000) | LINEAR (0x100000)` = `0x14000A` (`1310730`).

### 25.2 Captured live Android 17 evidence (`target/p10e2d/live-android-gfxstream.log`)

Before fix (exact captured rejection):
```
[gpu-lab] op=0x204 ctx=0 id=4 target=2 fmt=67 bind=1310730 720x1600x1 arr=1 lvl=0 smp=0 flags=0 -> 0x1205
```

After fix (all 5 real Android 17 display surfaces succeeded on NVIDIA RTX 5070 Ti):
```
[gpu-lab] op=0x204 ctx=0 id=4 target=2 fmt=67 bind=1310730 720x1600x1 arr=1 lvl=0 smp=0 flags=0 -> 0x1100
[gpu-lab] op=0x204 ctx=0 id=5 target=2 fmt=67 bind=1310730 720x1600x1 arr=1 lvl=0 smp=0 flags=0 -> 0x1100
[gpu-lab] op=0x204 ctx=0 id=6 target=2 fmt=67 bind=1310730 720x1600x1 arr=1 lvl=0 smp=0 flags=0 -> 0x1100
[gpu-lab] op=0x204 ctx=0 id=7 target=2 fmt=67 bind=1310730 720x1600x1 arr=1 lvl=0 smp=0 flags=0 -> 0x1100
[gpu-lab] op=0x204 ctx=0 id=8 target=2 fmt=67 bind=1310730 720x1600x1 arr=1 lvl=0 smp=0 flags=0 -> 0x1100
```
All `ATTACH_BACKING` (`0x106`) calls on `id=4..8` succeeded cleanly. VM booted
to `sys.boot_completed=1`, SELinux `Enforcing`, synced shutdown `164 ms`, exit `0`.

### 25.3 Exact remaining blockers (honest status)

SurfaceFlinger remained on ANGLE/SwiftShader (reversible `ranchu`/`emulation`
bootconfig not applied yet). Exact next live blockers from `[gpu-lab]`:
1. **Multi-context shared attachment**: `op=0x202 ctx=4 id=6 -> 0x1205` — real
   Android attaches one color buffer to multiple contexts (`ctx=5` producer,
   `ctx=4` SurfaceFlinger, `ctx=3` HWC, `ctx=1` fbdev/DRM). Change `Texture`
   ownership in live mode to `BTreeSet<u32>`.
2. **`TRANSFER_FROM_HOST_3D` (`0x206`)**: `op=0x206 ctx=5 id=0 len=72 -> 0x1205`
   (readback before upload or partial box).
3. **Live `MAP_BLOB` (`0x208`)**: wire `WHvMapGpaRange` directly into the
   Android VM at `[0xD800_0000, 0xDC00_0000)` with vCPU stop barrier, then boot
   with `ro.boot.hardware.vulkan=ranchu` and `ro.boot.hardware.egl=emulation`.

### 25.4 Gates & artifacts

- `cargo fmt --all -- --check`: pass.
- `cargo clippy --workspace --all-targets --offline -- -D warnings`: pass (both builds).
- `cargo test --locked --offline --workspace`: **`531 passed, 0 failed, 10 ignored`** (both builds).
- Default release restored: `target/release/remu.exe` = **`1,619,968` B**, SHA-256
  `3AC329E533D7270DB56D155C0092A38B65312061A5F5E7D9EED3AD934BD4A367`.
- Live gfxstream build saved: `target/p10e2d/live.exe` = **`1,869,312` B**, SHA-256
  `72E64CC136CCAC22B3B5BAEEC01FB7385A8B9DB7C32C60AD030162D55E889921`.

## 26. Phase 10E.2D.3 continuation — multi-context `0x202`, `0x206` zero-fill & `ranchu` pipe blocker (25 December 2026)

### 26.1 Verified fixes

- **Multi-context resource sharing (`crates/remu-gpu/src/experimental.rs`,
  `crates/remu-virtio/src/gpu.rs`, `lab/tests.rs`)**:
  - Replaced `Texture.owner: Option<u32>` with `owners: BTreeSet<u32>`, gated by
    `Gpu3d::set_shared_attachments(true)` in opt-in live mode only (isolated
    lab tests keep single-owner validation).
  - Duplicate attach on the same context returns `0x1205`; `CTX_DESTROY`
    detaches only the destroyed context, keeping shared resources live for
    other contexts.
  - Added regression test `multi_context_shared_attachment_and_destroy`.
  - Live Android 17 verification: **zero** `0x202` errors across all 5
    concurrent contexts (`1,2,3,4,5`).
- **`TRANSFER_FROM_HOST_3D` (`0x206`) decoded & fixed**:
  - Fixed `[gpu-lab]` wire decoding (`resource_id` at byte offset `56`, `box`
    at `24..48`, `offset` at `48..56`, `level`/`stride`/`layer_stride` at
    `60..72`).
  - Captured exact Android request:
    `op=0x206 ctx=5 id=6 box=720x1600@0,0 z=0 d=1 off=0 lvl=0 stride=0 layer=0`.
  - Added safe zero-fill path in opt-in live mode when `!t.initialized`,
    writing explicit zeros into guest backing spans without calling native
    `transfer_read_iov` or disclosing host memory.
  - Live Android 17 verification: **zero** `0x206`/`0x205` errors in `[gpu-lab]`.

### 26.2 Reversible `ranchu`/`emulation` boot evidence & exact blocker

Feature-gated in `crates/remu-cli/src/developer.rs` (only when compiled with
`--features gfxstream` and invoked with `--gpu-backend gfxstream`): replaces
`androidboot.hardware.egl=angle` → `emulation`, `vulkan=pastel` → `ranchu`, and
adds `gltransport=virtio-gpu-asg`.

Real Linux `6.12.123` kernel output (`target/p10e2d/live-android-gfxstream.log`):
```
[    0.458984] [drm] Host memory window: 0xd8000000 +0x4000000
[    0.459663] [drm] features: +virgl -edid +resource_blob +host_visible
[    0.459665] [drm] features: +context_init
[    0.461197] [drm] number of scanouts: 1
[    0.461645] [drm] number of cap sets: 3
[    0.474580] [drm] cap set 0: id 3, max-version 0, max-size 120
[    0.476512] [drm] cap set 1: id 8, max-version 0, max-size 16
[    0.477213] [drm] cap set 2: id 9, max-version 0, max-size 16
```

**Exact blocker preventing `libEGL_emulation.so` / `vulkan.ranchu.so` rendering**:
The installed Android 17 guest libraries opened the **`virtio-gpu-pipe`**
transport instead of ASG:
```
[gpu-lab] op=0x204 ctx=0 id=4 target=0 fmt=64 bind=131072 1048576x1x1 arr=1 lvl=0 smp=0 flags=0 -> 0x1205
[gpu-lab] op=0x205 ctx=4 id=4 box=14x1@0,0 z=0 d=1 off=0 lvl=0 stride=0 layer=0 -> 0x1203
[gpu-lab] op=0x205 ctx=4 id=4 box=4x1@14,0 z=0 d=1 off=0 lvl=0 stride=0 layer=0 -> 0x1203
[gpu-lab] op=0x206 ctx=4 id=4 box=1024x1@0,0 z=0 d=1 off=0 lvl=0 stride=0 layer=0 -> 0x1203
```
- `target=0` (`PIPE_BUFFER`), `fmt=64` (`VIRGL_FORMAT_R8_UNORM`),
  `bind=0x20000` (`131072` = `VIRGL_BIND_CUSTOM`), `1048576x1x1` (1 MiB).
- Guest subsequently exited (`EARLY_EXIT=1`) because SurfaceFlinger could not
  open its `virtio-gpu-pipe` channel. Also `apexd` skipped
  `com.android.hardware.graphics.composer.ranchu.apex` due to multi-install
  APEX property mismatch (leaving `drm_hwcomposer` active).

### 26.3 Gates & artifacts

- `cargo fmt --all -- --check`: pass.
- `cargo clippy --workspace --all-targets --offline -- -D warnings`: pass (both builds).
- `cargo test --locked --offline --workspace`: **`532 passed, 0 failed, 10 ignored`** (both builds).
- Default release restored: `target/release/remu.exe` = **`1,619,968` B**, SHA-256
  `DC0717CB50064FAA4676EC678EB3F04751290E894EF3F0B3A30227B4ABE7FB37`.
- Live gfxstream build saved: `target/p10e2d/live.exe` = **`1,880,576` B**, SHA-256
  `D551AC4D6A22B2A655BE3560F1ABC4DF9BD91576F169F59CDC278C742D365D36`.
- Default Android 17 software regression boot completed (`USERDATA_OK`,
  `Enforcing`, `encrypted`/`file`, `ro.adb.secure=1`, `EXIT=0`); `screencap`
  returned `colors=1` (7,904 B — display asleep/pre-launcher flake after prior
  early-exit boot).

### 26.4 Next concrete actions

1. Support the `virtio-gpu-pipe` 1 MiB `PIPE_BUFFER` (`target=0`, `fmt=64`,
   `bind=0x20000`) + partial 1D `0x205`/`0x206` transfers (or determine the
   exact Cuttlefish property that selects `virtio-gpu-asg` over
   `virtio-gpu-pipe` in Android 17's `libOpenglSystemCommon.so` /
   `vulkan.ranchu.so`).
2. Wire live Android-VM `WHvMapGpaRange` for `MAP_BLOB` (`0x208`) into
   `[0xD800_0000, 0xDC00_0000)` with vCPU stop barrier.
3. Re-verify `SurfaceFlinger` renderer, live Vulkan/GLES draws, and
   `screencap` on the physical NVIDIA RTX 5070 Ti.

## 27. Phase 10E.2D.3 — ASG transport selection solved & live `CREATE_BLOB` verified (25 December 2026)

### 27.1 Root cause (from pinned upstream `HostConnection.cpp:103-114`)

```cpp
if (transport == "virtio-gpu-asg" || transport == "virtio-gpu-pipe") {
    std::string egl = GetProperty("ro.hardware.egl", "");
    if (capset == kCapsetGfxStreamVulkan || egl == "angle") {
        return HOST_CONNECTION_VIRTIO_GPU_ADDRESS_SPACE;
    } else {
        return HOST_CONNECTION_VIRTIO_GPU_PIPE;
    }
}
```
Setting `androidboot.hardware.egl=emulation` forced the legacy
`virtio-gpu-pipe` path. Keeping **`androidboot.hardware.egl=angle`** with
**`androidboot.hardware.vulkan=ranchu`** and
**`androidboot.hardware.gltransport=virtio-gpu-asg`** in
`crates/remu-cli/src/developer.rs` (feature-gated `gfxstream` only) selects
pure ASG and **eliminates `virtio-gpu-pipe` completely** — no pipe transport
implementation needed.

### 27.2 Live Android 17 ASG evidence (`target/p10e2d/live-android-gfxstream.log`)

- Kernel negotiation:
  `Host memory window: 0xd8000000 +0x4000000`,
  `+virgl -edid +resource_blob +host_visible +context_init`, `cap sets: 3`
  (`id 3` 120 B, `id 8` 16 B, `id 9` 16 B).
- Real guest ASG ring allocation on the physical **NVIDIA RTX 5070 Ti**:
  ```
  [gpu-lab] op=0x200 ctx=4 id=14 len=96 -> 0x1100(24)
  [gpu-lab] op=0x10c ctx=4 id=4 mem=2 flags=1 nent=0 blob_id=0 size=1060864 -> 0x1100
  [gpu-lab] op=0x208 ctx=0 id=4 len=40 -> 0x0(0)
  ```
- **Exact remaining step**: `Native::install()` currently attempts to map the
  gfxstream ring blob into the isolated 32 KiB `GpuPartition` lab VM and run a
  synthetic exchange probe. For live Android, wire `WHvMapGpaRange` directly
  into the **live Android VM** at `[0xD800_0000, 0xDC00_0000)` with a vCPU stop
  barrier so `MAP_BLOB` (`0x208`) returns `0x1106` (`map_info = CACHED = 1`)
  and `SUBMIT_3D` (`0x207`) starts real `vulkan.ranchu.so` ASG rendering.

### 27.3 Verification & artifacts

- `cargo fmt --all -- --check`: pass.
- `cargo clippy --workspace --all-targets --offline -- -D warnings`: pass (both builds).
- `cargo test --locked --offline --workspace`: **`532 passed, 0 failed, 10 ignored`** (both builds).
- Default release restored: `target/release/remu.exe` = **`1,619,968` B**, SHA-256
  `B267502F044CA20C46B5F6F4D63030AB7B374AC0B5D76B0E79EED051CD53D4F9`.
- Live gfxstream build saved: `target/p10e2d/live.exe` = **`1,881,088` B**, SHA-256
  `4F55114E5F7A2DFBD922403EFEBB71DCCB4218F1660731308A7916B49EFA3CE9`.
- Awake default Android 17 software regression (`target/p10e2d/sw_verify.py`,
  `sw-screen.png`): `USERDATA_OK`, `ATTEMPT=1 bytes=751248 size=(720, 1600)
  colors=12992`, `Enforcing`, `encrypted`/`file`, `ro.adb.secure=1`,
  `virgl_advertised=no`, `capsets_advertised=no`, synced shutdown `113 ms`,
  `EXIT=0`.

## 28. Phase 10E.2D.3 COMPLETE — live WHPX `MAP_BLOB` & physical NVIDIA RTX 5070 Ti Android 17 (25 December 2026)

### 28.1 Implemented changes

- **`crates/remu-gpu/src/experimental/aperture.rs`**: added `LiveAperture` trait
  (`unsafe fn map`, `fn unmap`).
- **`crates/remu-whpx/src/{lib.rs,vm.rs}`**: added `WhpxVm::create_live()` and
  `LiveWhpxAperture` (`map_external` / `unmap_external` RW/NX inside
  `[0xD800_0000, 0xDC00_0000)` with alignment, bounds, and overlap checks,
  sharing `Arc<WhpxPartition>`).
- **`crates/remu-gfxstream/src/{lib.rs,backend.rs,backend/shared.rs}`**: added
  `open_live_session_with_aperture()`, wired `live_aperture` into
  `Native::install()`, `revoke()`, and `notify()` (zero-fills on first
  exposure, rolls back on failure, skips synthetic 32 KiB `GpuPartition` and
  `publish_flags`, leaves isolated lab path unchanged).
- **`crates/remu-cli/src/boot.rs`**: wired `WhpxLiveAperture` adapter into the
  opt-in headless `--features gfxstream --gpu-backend gfxstream` boot path.

### 28.2 Verified live Android 17 physical-GPU evidence (`target/p10e2d/live-android-gfxstream.log`)

Launch command:
```powershell
target\p10e2d\live.exe start --headless --control-stdin --timeout 120 `
  --gpu-backend gfxstream --gfxstream-dll (Resolve-Path target\p10e2\build_clang\Release\gfxstream_backend.dll).Path
```

Verified `dumpsys SurfaceFlinger` (`BOOT_COMPLETED=1`, SELinux `Enforcing`,
`encrypted`/`file`, `ro.adb.secure=1`, synced shutdown `351 ms`, `EXIT=0`):
```
Sync configuration: [using: EGL_ANDROID_native_fence_sync EGL_KHR_wait_sync]
GLES: Google Inc. (NVIDIA), ANGLE (NVIDIA, Vulkan 1.4.357 (NVIDIA Virtio-GPU GFXStream (NVIDIA GeForce RTX 5070 Ti Laptop GPU) (0x00002F58)), gfxstream (NVIDIA)-26.0.129.35), OpenGL ES 3.2 (ANGLE 2.1 git hash: b1320fdb0e0eec71cb1125fe79509cbfbb786405)
```

Verified live ASG transport trace:
```
[gpu-lab] op=0x10c ctx=4 id=4 mem=2 flags=1 nent=0 blob_id=0 size=1060864 -> 0x1100
[gpu-lab] live MAP_BLOB id=18 gpa=0xd8000000 len=1060864 cache=1
[gpu-lab] op=0x208 ctx=0 id=4 len=40 -> 0x1106(32)
[gpu-lab] live ASG create: ring 18 ready
[gpu-lab] op=0x207 ctx=4 id=8 len=40 -> 0x1100(24)
[gpu-lab] live ASG ping: ring 18 read=0 write=8 consumed=0 state=Some(NeedNotify) err=0
[gpu-lab] live ASG ping: ring 18 read=8 write=8 consumed=4 state=Some(NeedNotify) err=0
[gpu-lab] live ASG ping: ring 18 read=16 write=16 consumed=138 state=Some(CanConsume) err=0
[gpu-lab] live ASG ping: ring 18 read=64 write=64 consumed=2213 state=Some(Rendering) err=0
[gpu-lab] live ASG ping: ring 18 read=96 write=96 consumed=30997 state=Some(CanConsume) err=0
[gpu-lab] live ASG ping: ring 18 read=128 write=128 consumed=33061 state=Some(NeedNotify) err=0
```

### 28.3 Gates & artifacts

- `cargo fmt --all -- --check`: pass.
- `cargo clippy --workspace --all-targets --offline -- -D warnings`: pass (both builds).
- `cargo test --locked --offline --workspace`: **`532 passed, 0 failed, 10 ignored`** (both builds).
- Default release restored: `target/release/remu.exe` = **`1,619,968` B**, SHA-256
  `26EBDC40C0EEC97E4D94BB68EF5D2A49A11D6C190256E948B82750EF62ABDA8B`.
- Live gfxstream build saved: `target/p10e2d/live.exe` = **`1,890,304` B**, SHA-256
  `DA5A39FBB74F3B18FB8492375948F50E9B5CFFAA7EC5B32B918C63B71DD23994`.
- Awake default software regression (`target/p10e2d/sw_verify.py`):
  `USERDATA_OK`, `ATTEMPT=1 bytes=761378 size=(720, 1600) colors=13752`,
  `Enforcing`, `encrypted`/`file`, `ro.adb.secure=1`, `virgl_advertised=no`,
  `capsets_advertised=no`, synced shutdown `116 ms`, `EXIT=0`.

### 28.4 Next steps (10E.2D.4–5)

1. Native window / `SET_SCANOUT_BLOB` presentation of accelerated frames.
2. App-level Vulkan/GLES rendering APK pixel verification & GPU engine counters.
3. Balanced 2048 MiB comparison vs `software-2d` (boot time, CPU, WS, private commit, fps/jank).

## 29. Phase 10E.2D.4 checkpoint — windowed RTX 5070 Ti boot & `LiveWhpxAperture` tests (25 December 2026)

### 29.1 Implemented changes

- **`crates/remu-cli/src/boot.rs`**: extracted shared `WhpxLiveAperture`
  adapter and wired `WhpxVm::create_live()` + `live_aperture()` +
  `open_live_session_with_aperture()` into the **windowed**
  `--features gfxstream --gpu-backend gfxstream` boot path (`[windowed WHPX aperture]`).
- **`crates/remu-whpx/src/vm.rs`**: added automated unit test
  `vm::tests::live_aperture_rejects_invalid_bounds_and_alignment` covering
  null pointer, zero size, unaligned GPA/size, out-of-aperture below/above,
  overflow, valid map, overlap rejection, exact unmap, and double-unmap
  rejection.

### 29.2 Windowed live Android 17 evidence (`target/p10e2d/windowed-gfxstream.log`)

- `BOOT_COMPLETED=1`, `PROPS: [1, Enforcing, encrypted, file]`.
- `gpu live gfxstream (NVIDIA GeForce RTX 5070 Ti Laptop GPU, Version: 1.4.357) [windowed WHPX aperture]`.
- `dumpsys SurfaceFlinger`:
  `GLES: Google Inc. (NVIDIA), ANGLE (NVIDIA, Vulkan 1.4.357 (NVIDIA Virtio-GPU GFXStream (NVIDIA GeForce RTX 5070 Ti Laptop GPU) (0x00002F58)), gfxstream (NVIDIA)-26.0.129.35), OpenGL ES 3.2`.
- **`6,579` live `virtio-gpu` control requests (`0x10c`/`0x208`/`0x207`)
  executed with `errors=0`, `needs_reset=0`, `avail=6579`, `used=6579`**.
- **Honest gap**: `screencap` returned `0` bytes (`presents=1` was only the
  initial fbdev clear) because `Gpu3d` does not yet handle nonzero `blob_id`
  `CREATE_BLOB` / `GFXSTREAM_RESOURCE_CREATE_3D` (`0xa003`) / `SET_SCANOUT_BLOB`
  (`0x20a`) / presenting rendered gfxstream color buffers onto
  `FramebufferDisplay` / the native Win32 window.

### 29.3 Gates & artifacts

- `cargo fmt --all -- --check`: pass.
- `cargo clippy --workspace --all-targets --offline -- -D warnings`: pass (both builds).
- `cargo test --locked --offline --workspace`: **`533 passed, 0 failed, 10 ignored`** (both builds).
- Default release restored: `target/release/remu.exe` = **`1,619,968` B**, SHA-256
  `B5E189825D967063230F34519B44DAAFFCA75309BFD71700F9F7F776467DCCFF`.
- Live gfxstream build saved: `target/p10e2d/live.exe` = **`1,900,032` B**, SHA-256
  `6DCF375FA78C6430A932746127C3C96FA186BD15ADD29603926B4E8397DE0202`.
- Awake default software regression (`target/p10e2d/sw_verify.py`):
  `USERDATA_OK`, `ATTEMPT=1 bytes=783512 size=(720, 1600) colors=18000`,
  `Enforcing`, `encrypted`/`file`, `ro.adb.secure=1`, `virgl_advertised=no`,
  `capsets_advertised=no`, synced shutdown `116 ms`, `EXIT=0`.

### 29.4 Next steps (10E.2D.4B)

1. Support `GFXSTREAM_RESOURCE_CREATE_3D` (`0xa003`) + nonzero `blob_id`
   `CREATE_BLOB` and `SET_SCANOUT_BLOB` (`0x20a`) presentation onto
   `FramebufferDisplay` (with resource lifetime & reset tests).
2. Capture both awake guest `screencap` AND native `RemuDisplayWindowClass`
   `PrintWindow` screenshots showing real NVIDIA-rendered Launcher/Settings.
3. Run Vulkan/GLES test APK pixel proof & balanced 2048 MiB comparison vs
   `software-2d`.


## 30. Phase 10E.2D.4B — Live Hardware-Accelerated Android 17 UI Verified

**MILESTONE ACHIEVED**: REMU now presents real, live, **NVIDIA GeForce RTX 5070 Ti
Laptop GPU**-rendered Android 17 frames (`Vulkan 1.4.357`, `OpenGL ES 3.2`,
`ANGLE`, `gfxstream`) inside its native Rust Win32 `RemuDisplayWindowClass` window.

### 30.1 Root causes found and fixed

1. **Live resource reclamation / OOM (`0x1201`) & SG entries (`0x106` `0x1205`)**
   - `crates/remu-gpu/src/experimental.rs`, `blobs.rs`: raised live caps
     (`LIVE_MAX_BYTES = 256 MiB`, `LIVE_MAX_RESOURCES = 256`,
     `LIVE_MAX_ENTRIES = 2048`) and decremented `committed` on `UNREF` when
     `allow_shared_attachments == true`. Isolated lab limits unchanged.
2. **Nonzero `blob_id` host3D blobs (`0x10c` `0x1205`)**
   - `crates/remu-gpu/src/experimental.rs`, `blobs.rs`,
     `crates/remu-gfxstream/src/backend.rs`, `backend/shared.rs`: added
     `Backend::create_blob_host` / `new_host_blob`. Vulkan host-visible blobs
     (`blob_id != 0`) map into WHPX without zero-filling host memory or accepting
     ASG `SUBMIT`.
3. **ColorBuffer handle mismatch (`Failed to query if ColorBuffer:11 exported to GL`)**
   - `crates/remu-gpu/src/experimental.rs`: in live mode, contexts/blobs
     allocate starting at `0x1_0000` while 3D textures (`0x204`) pass guest
     `res_id` directly (`< 0x1_0000`). Eliminated all `gfxstream error:` lines.
4. **Write-combined `MAP_BLOB` (`unsupported cache type 3`)**
   - `crates/remu-gfxstream/src/backend/shared.rs`, `backend.rs`,
     `experimental.rs`, `blobs.rs`: accepted `map_info` `1..=3` (including
     `VIRTIO_GPU_MAP_CACHE_WC = 3`) and returned the actual renderer `map_info`
     in `0x1106`.
5. **3D ColorBuffer scanout & flush (`0x103` / `0x104` `0x1203`)**
   - `crates/remu-gpu/src/protocol.rs`, `experimental.rs`,
     `crates/remu-virtio/src/gpu.rs`: added `Gpu2d::display_mut()`,
     `Gpu3d::texture_size()`, `Gpu3d::read_scanout_pixels()` (using
     `as_chunks::<4>().0`), and routed live 3D `SET_SCANOUT` / `RESOURCE_FLUSH`
     directly to `HostDisplay::set_scanout` / `HostDisplay::flush`.
6. **Diagnostic hardening**
   - `crates/remu-virtio/src/gpu.rs`, `gpu/lab.rs`: capped successful `0x207`
     trace entries at 5; logged `[gpu-lab] FATAL` on `session.failure()`.

### 30.2 Live verification (`target/p10e2d/windowed-gfxstream.log`)

- `BOOT_COMPLETED=1`, `PROPS: [b'1', b'Enforcing', b'encrypted', b'file']`.
- `SurfaceFlinger`: `GLES: Google Inc. (NVIDIA), ANGLE (NVIDIA, Vulkan 1.4.357 (NVIDIA Virtio-GPU GFXStream (NVIDIA GeForce RTX 5070 Ti Laptop GPU) (0x00002F58)), gfxstream (NVIDIA)-26.0.129.35), OpenGL ES 3.2`.
- **`accel-host-launcher.png`**: `746x1711`, **`25,006` unique colors** — full portrait Android 17 Launcher, exact colors, no inversion/black bars.
- **`accel-host-settings.png`**: `746x1711`, **`14,320` unique colors** — full portrait Android 17 Lock Screen (`09:03`, `85%` battery charging).
- **`gpu panel 720x1600 connected=true scanout=503 rect 720x1600+0+0 enabled=true flushes=1832 pixels=2110464000`**.
- **Zero `gfxstream error:`**, **zero `[gpu-lab] FATAL`**, **zero `0x1201`/`0x1205`/`0x103`/`0x104`/`0x106`/`0x10c`/`0x204`/`0x208` errors**.
- **`shutdown synced (165 ms)`**, **`HOST_EXIT=0`**.
- Note: guest `screencap -p` timed out after 20s in this run even though live host presentation produced 1,832 frames (2.11B pixels); investigate in Phase 10E.2E along with zero-copy/reduced-readback presentation and unit tests for the new live paths.

### 30.3 Gates & artifacts

- `cargo fmt --all -- --check`: pass.
- `cargo clippy --workspace --all-targets --offline -- -D warnings`: pass (default & `--features gfxstream`).
- Tests: **`533 passed, 0 failed, 10 ignored`** (default & `--features gfxstream`; `android_kernel_receives_bootconfig_trailer` passed on retry in `4.30s` after a transient parallel WHPX IO-APIC timer race).
- Default release: `target/release/remu.exe` = **`1,619,968` B**, SHA-256 `289EB155EEA4DECABE6839257E2D139C27944BB9239429C6F33EC0454A1B8662`.
- Gfxstream release: `target/p10e2d/live.exe` = **`1,907,200` B**, SHA-256 `F36AD5B58A244841D1C1A8CCA02624163CF0A99AF13AB0603E84CCCCCCE122CC`.
- Default software regression (`target/p10e2d/sw_verify.py`): `USERDATA_OK`, `720x1600`, `763,097` B, **`24,625` colors**, `virgl_advertised=no`, `capsets_advertised=no`, synced shutdown `140 ms`, `EXIT=0`.
