# Third-party notices

`remu` is an independent Thrytes project. It contains no code from Google's
Android Emulator, QEMU, AOSP, gfxstream or the Rust Studio IDE.

The project depends on the following open-source crates. Exact resolved
versions are pinned in `Cargo.lock`; this file lists the attribution and license
obligations.

## Direct dependencies

### mio 1.2.4

- Copyright (c) 2014 Carl Lerche and other MIO contributors.
- MIT license. Used for event-driven loopback TCP via `net` and `os-poll` by
  the local ADB bridge and the Phase 7 `remu-net` worker.
- Upstream <https://github.com/tokio-rs/mio>
- Additional lockfile dependencies include Microsoft windows-sys 0.61.2
  (MIT OR Apache-2.0), libc 0.2.191 and wasi 0.11.1+wasi-snapshot-preview1
  for non-Windows targets. Standalone platform-tools are supplied separately.

### smoltcp 0.14.0

- Copyright (c) whitequark and smoltcp contributors.
- 0BSD license (BSD Zero Clause). Used with default features off for IPv4 ARP
  and guest TCP termination in the Phase 7 `remu-net` crate. The lockfile
  LICENSE-0BSD.txt text is distributed with the crate; no attribution is
  required by 0BSD, and this notice records it for clarity.
- Upstream <https://github.com/smoltcp-rs/smoltcp>.
- Locked transitive dependencies used with it: bitflags 1.3.2 (MIT OR
  Apache-2.0), byteorder 1.5.1 (Unlicense OR MIT), cfg-if 1.0.5 (MIT OR
  Apache-2.0), heapless 0.9.4 (MIT OR Apache-2.0) and managed 0.8.0 (0BSD).


### windows 0.62.2

- Copyright (c) Microsoft Corporation.
- License: MIT OR Apache-2.0.
- Upstream: <https://github.com/microsoft/windows-rs>
- Used for Win32/WHPX bindings.

### thiserror 2.0.21

- Copyright (c) David Tolnay and contributors.
- License: MIT OR Apache-2.0.
- Upstream: <https://github.com/dtolnay/thiserror>
- Used to derive `std::error::Error` for the structured error enum.

## Transitive dependencies

| Crate | Version | License | Copyright |
| --- | --- | --- | --- |
| windows-core | 0.62.2 | MIT OR Apache-2.0 | Microsoft Corporation |
| windows-collections | 0.3.2 | MIT OR Apache-2.0 | Microsoft Corporation |
| windows-future | 0.3.2 | MIT OR Apache-2.0 | Microsoft Corporation |
| windows-implement | 0.60.2 | MIT OR Apache-2.0 | Microsoft Corporation |
| windows-interface | 0.59.3 | MIT OR Apache-2.0 | Microsoft Corporation |
| windows-link | 0.2.1 | MIT OR Apache-2.0 | Microsoft Corporation |
| windows-numerics | 0.3.1 | MIT OR Apache-2.0 | Microsoft Corporation |
| windows-result | 0.4.1 | MIT OR Apache-2.0 | Microsoft Corporation |
| windows-strings | 0.5.1 | MIT OR Apache-2.0 | Microsoft Corporation |
| windows-threading | 0.2.1 | MIT OR Apache-2.0 | Microsoft Corporation |
| thiserror-impl | 2.0.21 | MIT OR Apache-2.0 | David Tolnay and contributors |
| proc-macro2 | 1.0.107 | MIT OR Apache-2.0 | David Tolnay and contributors |
| quote | 1.0.47 | MIT OR Apache-2.0 | David Tolnay and contributors |
| syn | 2.0.119, 3.0.10 | MIT OR Apache-2.0 | David Tolnay and contributors |
| unicode-ident | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 | David Tolnay and contributors; Unicode data copyright Unicode, Inc. |
| bitflags | 1.3.2 | MIT OR Apache-2.0 | The Rust Project Developers |
| byteorder | 1.5.1 | Unlicense OR MIT | Andrew Gallant |
| cfg-if | 1.0.5 | MIT OR Apache-2.0 | Alex Crichton |
| heapless | 0.9.4 | MIT OR Apache-2.0 | rust-embedded contributors |
| managed | 0.8.0 | 0BSD | whitequark and managed contributors |
| windows-sys | 0.61.2 | MIT OR Apache-2.0 | Microsoft Corporation |
| libc | 0.2.191 | MIT OR Apache-2.0 | The Rust Project Developers |
| wasi | 0.11.1+wasi-snapshot-preview1 | Apache-2.0 WITH LLVM-exception OR MIT OR Apache-2.0 WITH LLVM-exception | WASI contributors |

## Distribution obligations

- MIT and Apache-2.0 both require retaining the upstream copyright and license
  notices in source and binary distributions.
- 0BSD (`smoltcp`, `managed`) and the Unlicense option of `byteorder` have no
  attribution requirement; the notices are retained here. Where a crate is
  dual-licensed, the distributor may choose either license as stated by the
  crate. `wasi` uses the Apache-2.0 WITH LLVM-exception OR MIT OR
  Apache-2.0 WITH LLVM-exception terms.
- `unicode-ident` incorporates Unicode data under the Unicode License v3
  (Unicode-3.0); the Unicode copyright notice and license must be preserved.
- The upstream license texts are distributed with each crate in the Cargo
  registry/source distribution. Any binary release of `remu` must bundle this
  file together with the full upstream license texts for every dependency.
- Apart from the GPL-2.0 guest-kernel source file `guest/android/patches/dm-default-key.c`
  described below, all Rust dependencies are used as unmodified crates.

## Guest kernel source components (GPL-2.0)

The guest kernels built by `guest/build.sh` and `guest/android/build-kernel.sh`
are Linux kernel binaries under GPL-2.0. They are local test artifacts only and
are not distributed in this repository (`guest/.gitignore` excludes the guest
artifacts directories). The guest init program `guest/init/init.c` is
MIT-licensed, but the guest kernel is not: it must not be described as
MIT-licensed.

### dm-default-key.c

- File: `guest/android/patches/dm-default-key.c`
- Upstream: Android Common Kernel (`android16-6.12`), `drivers/md/dm-default-key.c`.
- Copyright (C) 2017 Google, Inc.
- License: GPL-2.0 (`SPDX-License-Identifier: GPL-2.0`); the upstream copyright
  and SPDX notice are preserved in the file.
- Modifications for REMU: adapted from the Android common kernel blk-crypto API
  to mainline Linux 6.12. Hardware-wrapped keys are rejected because mainline
  blk-crypto has no wrapped-key support; the Android-specific
  `bi_skip_dm_default_key` bio flag check is omitted because mainline has no such
  flag; `BLK_FEAT_ORDERED_HWQ` is not used. The changes are marked with `REMU:`
  comments in the source. `guest/android/build-kernel.sh` copies the file into the
  guest kernel tree as `drivers/md/dm-default-key.c`.

### Guest kernel patches (`guest/android/patches/`)

All files in `guest/android/patches/` are applied to the GPL-2.0 guest Linux
6.12.123 kernel tree by `guest/android/build-kernel.sh`:

- `dm-default-key.c` (described above, GPL-2.0, Copyright Google, Inc.).
- `bpf-get-netns-cookie-skb.pl`: backports `bpf_get_netns_cookie(skb)` to
  `sk_filter`, `tc_cls_act`, and `sk_skb` `func_proto` tables in
  `net/core/filter.c` for Android 17 `netbpfload`.
- `hvc-max-ports.pl`: raises `MAX_NR_HVC_CONSOLES` (16 -> 32) and
  `HVC_ALLOC_TTY_ADAPTERS` (8 -> 32) in `drivers/tty/hvc/hvc_console.h` so
  Cuttlefish multiport `/dev/hvc0..hvc19` nodes are exposed.
- `drm-render-allow-dumb.pl`: adds `DRM_RENDER_ALLOW` to
  `DRM_IOCTL_MODE_CREATE_DUMB`, `DRM_IOCTL_MODE_MAP_DUMB`, and
  `DRM_IOCTL_MODE_DESTROY_DUMB` in `drivers/gpu/drm/drm_ioctl.c` so `minigbm`
  can allocate dumb buffers via `/dev/dri/renderD128` without granting access
  to modesetting or display-master ioctls.
- `virtgpu-formats.pl`: exposes and translates all 8 standardized 32-bit
  `VIRTIO_GPU_FORMAT_*` pixel formats supported end-to-end by `remu-gpu` in
  `drivers/gpu/drm/virtio/virtgpu_plane.c` and `virtgpu_display.c`.

### Local Android guest test image (not redistributed)

For Phase 4 verification only, the official prebuilt Cuttlefish image
`aosp_cf_x86_64_only_phone-img-17174557.zip` (Android `17.0.0`,
`CP4A.261205.010`, build `17174557`, Apache-2.0/AOSP terms, SHA-256
`08fb01061d87741336e027e1e46cfb3c5244a484b62e07aa0550687937923d74`) was
downloaded locally into git-ignored `guest/android/images/cuttlefish-17174557/`
without `cvd-host_package`. It is not committed or redistributed by REMU.

### Guest kernel redistribution obligations

- The Linux kernel source (kernel.org or Android common kernel as applicable),
  `dm-default-key.c`, the build scripts and configs, and any REMU modifications
  are GPL-2.0. If a binary guest kernel built from them is redistributed, the
  distributor must provide the complete corresponding source code (the exact
  kernel source, configuration, build scripts and modified `dm-default-key.c`)
  under GPL-2.0, together with the GPL-2.0 license text and upstream copyright
  notices.
- GPL-2.0 applies to the guest kernel, not to the `remu` host emulator executable,
  which does not link against the guest kernel.

## Non-Rust components

| Component | License/terms | Use |
| --- | --- | --- |
| Windows Hypervisor Platform (`WinHvPlatform.dll`, `WinHvEmulation.dll`) | Microsoft Windows OS component | Invoked through documented APIs at runtime |
| Hyper-V hypervisor | Microsoft Windows OS component | Provides the virtualization platform on the host |
| Windows SDK headers | Microsoft SDK terms | Consulted for ABI documentation; not redistributed |
| Linux kernel 6.12.123 guest image | GPL-2.0 | Test fixture built from kernel.org source; it is a guest binary, not linked into remu, and is not distributed in this repository (local artifact only) |
| Android-capable Linux 6.12 guest kernel | GPL-2.0 | Local bring-up kernel built from mainline 6.12.123 plus `dm-default-key.c`; includes GPL-2.0 code and is not distributed in this repository |
| Debian bookworm-slim Docker base image | Debian free-software licenses | Build environment for the guest fixture only; not distributed |

The emulator is not affiliated with or endorsed by Google or the Android
Emulator project. "Android" is a trademark of Google LLC; this project does not
ship Android system images.

## Optional Windows renderer (Phase 10E.2B)

The Rust bindings describe the C interface of [google/gfxstream](https://github.com/google/gfxstream/tree/f2a035a1d2cbc05f77c235b4ea6654f0c2610ae5).
The Android Open Source Project, Apache License 2.0. The renderer and protocol
headers carry 2023 and 2022 copyrights respectively. The independently built
DLL is a local runtime input and is not bundled. Preserve upstream LICENSE,
applicable notices and attribution for any future distribution, and review
linked third-party components and runtime redistribution terms separately.
Microsoft windows-sys 0.61.2, listed above, is also a direct dependency of
remu-gfxstream under MIT OR Apache-2.0.

The C.3 compile-only ABI check also references the upstream gfxstream
host address_space ring_buffer.h (Copyright 2025 The Android Open Source
Project, Apache License 2.0) at the same pinned revision. The header and
guest diagnostic libraries are not bundled.
