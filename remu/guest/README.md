# Guest kernel + initramfs + test disk

A minimal x86-64 Linux guest for the Rust emulator: a `bzImage`, a tiny
initramfs whose PID 1 prints a deterministic marker on the 16550 serial console
and then asks the emulator to shut down by writing `0` to I/O port `0xF4`, and a
small ext4 disk image for the virtio-blk tests.

Everything here is built in Docker on Windows; nothing is committed except this
directory's sources and `kernel.config` (`guest/.gitignore` excludes the
downloaded kernel, the extracted tree and the artifacts).

## Layout

```
guest/
  Dockerfile      build environment (Debian bookworm-slim + toolchain)
  build.sh        downloads, configures, builds kernel + initramfs + disk image
  init/init.c     PID 1: prints REMU_BOOT_OK, optional disk/GPU test, writes port 0xF4
  kernel.config   the exact .config of the verified build (kept for reference)
  .gitignore      cache/, artifacts/, linux-*/
  cache/          kernel tarball cache               (created by build.sh, ignored)
  artifacts/      bzImage + initramfs + disk image    (created by build.sh, ignored)
```

## Pinned inputs

| Input | Value |
| --- | --- |
| Kernel | **6.12.123** (6.12.y LTS, the latest listed when this was written) |
| Source | https://cdn.kernel.org/pub/linux/kernel/v6.x/linux-6.12.123.tar.xz |
| Tarball sha256 | `392e4f76ff9c70efabf4dc6d35ed340934b8b8c58e1c02fe8e19c53d842d37d5` |
| Base image | `debian:bookworm-slim@sha256:8fc23199a66929a35c183c2592c022cd5a99f07fd512fc0e1b9cee4b7329fe2c` |

The version was discovered by listing
<https://cdn.kernel.org/pub/linux/kernel/v6.x/> and is pinned in `build.sh`;
the tarball checksum is verified against the value above (taken from the same
site's `sha256sums.asc`) on every build. Bump `KVER`/`KSHA256` together.

## Build

Requirements: Docker Desktop running, enough disk for the kernel tree
(several GB in the container).

From the `rust-emulator/` directory:

```powershell
docker build -t remu-guest-builder guest
docker run --rm -v "D:\codes\rust-studio\rust-emulator:/work" -w /work remu-guest-builder bash guest/build.sh
```

The container downloads the tarball into `guest/cache/` (bind mount, reused on
later runs), extracts it into `/build` inside the container, builds, and writes:

| Artifact | Size | sha256 |
| --- | --- | --- |
| `guest/artifacts/bzImage` | 1442816 bytes (local DRM/virtio-gpu fixture) | `1e52e1a3bde4e80ae091099f9e8033d5c95a026430d081695810bba1ed083197` |
| `guest/artifacts/initramfs.cpio.gz` | rebuilt with `drm`, `bootconfig`, `highmem` modes | `cadc516fafb5d45fbb000df635f76f8861637c3f94a8d9377b89a5074d49162a` |
| `guest/artifacts/disk.img` | 8388608 bytes | not reproducible / mutable, see below |

The build fixes `KBUILD_BUILD_TIMESTAMP`, `KBUILD_BUILD_USER`, `KBUILD_BUILD_HOST`
and the initramfs file mtimes, so kernel and initramfs rebuilds with the same image
and toolchain are expected to stay identical. A different compiler or Debian
package set may change them - the kernel source itself is always pinned and
verified.

The disk image is **not** bit-reproducible: `mke2fs` records the creation time and
a random directory hash seed. Its content is deterministic (ext4, label
`remudisk`, UUID `00000000-0000-4000-8000-000000000001`, `/hello.txt` containing
`REMU-DISK-V1`) and it is a mutable test artifact: the `remu.test=write` and
`persist` boots modify it, so its checksum changes by design.

`file` reports:

```
Linux kernel x86 boot executable bzImage, version 6.12.123 (remu@guest) #1 2026-01-01 00:00:00 UTC, RO-rootFS, Normal VGA
```

### bzImage header (verified)

| Field | Offset | Value |
| --- | --- | --- |
| `setup_sects` | 0x1F1 | 31 |
| boot flag `0xAA55` | 0x1FE | `55 AA` |
| header magic `HdrS` | 0x202 | `HdrS` |
| boot protocol version | 0x206 | 2.15 |
| version string `6.12.123` | 0x38A0 | `6.12.123` |

Note: the `MZ` signature at offset 0 is **not** present. In
`arch/x86/boot/header.S` the `"MZ"` DOS/PE header is emitted only
`#ifdef CONFIG_EFI_STUB`, and this kernel is deliberately built without EFI
(`CONFIG_EFI`/`CONFIG_EFI_STUB` are off). The region before the header is
0xFF-filled linker padding; real-mode entry is the `EB 6A` jump at 0x200. The
`HdrS` and `0xAA55` checks both hold.

## Kernel configuration

`kernel.config` is the full `.config`. The build starts from `make tinyconfig`
and enables only what the virtual platform needs, then runs `make olddefconfig`
three times; `build.sh` fails if a required option is missing or a forbidden one
is enabled.

| Area | Setting |
| --- | --- |
| Architecture | `CONFIG_X86_64=y`, `CONFIG_64BIT=y` (`ARCH=x86_64`) |
| Modules | `# CONFIG_MODULES is not set` |
| SMP | `# CONFIG_SMP is not set` |
| ACPI / PCI | `CONFIG_ACPI=y` (PM timer + MADT discovery), `# CONFIG_PCI is not set` |
| Block / storage | `CONFIG_BLOCK=y`, `CONFIG_EXT4_FS=y`, `CONFIG_EXT4_USE_FOR_EXT2=y` |
| Virtio | `CONFIG_VIRTIO_MENU=y`, `CONFIG_VIRTIO=y`, `CONFIG_VIRTIO_MMIO=y`, `CONFIG_VIRTIO_MMIO_CMDLINE_DEVICES=y`, `CONFIG_VIRTIO_BLK=y` |
| Graphics | `# CONFIG_VT is not set`, `VGA_CONSOLE` absent, no fbcon; `CONFIG_DRM=y`, `CONFIG_DRM_KMS_HELPER=y`, `CONFIG_DRM_FBDEV_EMULATION=y`, `CONFIG_DRM_GEM_SHMEM_HELPER=y`, `CONFIG_DRM_VIRTIO_GPU=y`, `CONFIG_DRM_VIRTIO_GPU_KMS=y` |
| Networking | `# CONFIG_NET is not set` |
| USB / input | `# CONFIG_USB_SUPPORT is not set`, `# CONFIG_INPUT is not set` |
| Firmware | `CONFIG_EFI` absent |
| KASLR / relocation | `RANDOMIZE_BASE` absent, `# CONFIG_RELOCATABLE is not set` |
| Virtualization guest | `# CONFIG_HYPERVISOR_GUEST is not set`, `KVM_GUEST`/`PARAVIRT` absent |
| Serial | `CONFIG_SERIAL_8250=y`, `CONFIG_SERIAL_8250_CONSOLE=y`, `CONFIG_SERIAL_CORE_CONSOLE=y`, `CONFIG_SERIAL_EARLYCON=y`, `CONFIG_EARLY_PRINTK=y`, 4 UARTs |
| Port I/O | `CONFIG_X86_IOPL_IOPERM=y` (needed for `ioperm`) |
| Initramfs | `CONFIG_BLK_DEV_INITRD=y`, `CONFIG_RD_GZIP=y` |
| Userspace | `CONFIG_BINFMT_ELF=y`, `CONFIG_DEVTMPFS=y`, `CONFIG_SHMEM=y`, `CONFIG_TMPFS=y`, `CONFIG_PROC_FS=y`, `CONFIG_SYSFS=y`, `CONFIG_MULTIUSER=y`, `CONFIG_PRINTK=y`, `CONFIG_TTY=y` |

Forced by the x86_64 Kconfig (cannot be disabled, verified in
`arch/x86/Kconfig`):

- `CONFIG_X86_LOCAL_APIC=y` - `def_bool y`, depends on `X86_64 || SMP || ...`
- `CONFIG_X86_IO_APIC=y` - `def_bool y`, depends on `X86_LOCAL_APIC`
- `CONFIG_HPET_TIMER=y` - `def_bool X86_64` (prompt only on X86_32)

The kernel still falls back to the legacy 8259 PIC when no APIC is present at
runtime. There is no `CONFIG_PIT` symbol in 6.12: `arch/x86/kernel/i8253.c` and
`i8259.c` are compiled unconditionally (visible in the build log).

ACPI is enabled so that the guest parses the emulator's firmware tables and
discovers the ACPI PM timer (I/O port 0x608) and the interrupt controllers. The
MADT describes the BSP local APIC and one I/O APIC (GSI 0-23), so Linux routes
ISA IRQs through the I/O APIC instead of staying in legacy PIC mode. The PM
timer is Linux's reference clock for TSC calibration (`using PMTIMER reference
calibration`), which is immune to host scheduling jitter - unlike the PIT-based
loop that could fail under load.

## Boot contract

- Load `bzImage` (it is a real-mode setup stub + compressed 64-bit kernel) and
  pass `initramfs.cpio.gz` as the initrd.
- Pass `console=ttyS0` on the command line (optionally `earlyprintk=serial` so
  early boot messages appear on the 16550 too). Without a serial console,
  `/dev/console` may not be backed by the UART.
- The default init is `/init` from the initramfs.
- For a disk or GPU, the emulator adds the appropriate
  `virtio_mmio.device=4K@<base>:<irq>` command-line parameters; without them
  the kernel finds no virtio-mmio device. The fixture disk is ext4 labelled
  `remudisk` with `/hello.txt` containing `REMU-DISK-V1`.
- For the graphics test use `--gpu` and `remu.test=gpu`. The kernel starts DRM,
  creates `/dev/fb0` via fbdev emulation (there is no fbcon), and the guest
  programs the mode, renders two pixel-pattern passes and commits them through
  fbdev damage. The init prints `REMU_GPU_INFO`, `REMU_GPU_PITCH`,
  `REMU_GPU_MODESET`, `REMU_GPU_KMS`, `REMU_GPU_WRITE`, `REMU_GPU_COMMIT` (twice)
  and `REMU_GPU_DONE`; `remu boot --gpu` prints the matching host `gpu` summary.
  The Linux guest kernel is built with the DRM options above; the Android
  bring-up kernel in `guest/android/` does not enable them yet.

`init/init.c` (PID 1):

1. best-effort mounts `proc`, `sysfs` and `devtmpfs`,
2. opens `/dev/console` (fallback `/dev/ttyS0`, then fd 1) and writes exactly
   `REMU_BOOT_OK\n` with a retrying write loop, then `tcdrain`s the tty,
3. when the command line has `remu.test=write|persist|ro` and `/dev/vda` exists,
   mounts the disk (`ro` read-only for `ro`) and runs the test:
   - `write`: verify `/hello.txt`, create `/written.txt`, `fsync`, unmount;
   - `persist`: verify `/written.txt` written by an earlier boot;
   - `ro`: verify a write fails with `EROFS`;
   it prints `REMU_DISK_MOUNT_OK`, `REMU_DISK_READ_OK` and the test-specific
   marker, or `REMU_DISK_FAIL:<stage>:<errno>`,
4. when the command line has `remu.test=gpu`, opens `/dev/fb0`, reads the
   variable/fixed screen info, sets the mode with `FBIOPUT_VSCREENINFO`,
   opens/closes `/dev/dri/card0` once so Linux restores and commits the fbdev
   scanout, then fills two pixel patterns and writes each full framebuffer with
   `pwrite` (handling short writes and errors) to trigger fbdev damage; it
   prints the `REMU_GPU_*` markers above,
5. when the command line has `remu.test=drm`, uses direct DRM/KMS ioctls
   (two-pass `GETCONNECTOR`, dumb buffers, atomic modeset, page-flip,
   `FB_DAMAGE_CLIPS` partial damage, offscreen `DIRTYFB`, inactive FB cleanup);
   when `remu.test=bootconfig`, prints `/proc/bootconfig` (verified with
   `guest/android/artifacts/bzImage`, which enables `CONFIG_BOOT_CONFIG=y`);
   when `remu.test=highmem`, prints `/proc/meminfo` total RAM, `/proc/iomem`
   `System RAM` ranges, and verifies a 16 MiB anonymous mapping,
6. calls `ioperm(0xF4, 1, 1)`; on success executes `outb <code>, 0xF4` (the
   emulator's shutdown port; `code` is 0 on success),
7. falls back to `reboot(RB_POWER_OFF)` (`LINUX_REBOOT_CMD_POWER_OFF`) and
   pauses forever.

## Licensing

- The kernel image is a build of the Linux kernel, **GPL-2.0** (see the kernel
  source's `COPYING`). It is a local build output, not committed here. The guest
  kernel must not be described as MIT-licensed; see `THIRD_PARTY_NOTICES.md`
  for the guest kernel and `dm-default-key.c` attribution and redistribution
  obligations.
- `init/init.c` is **MIT**, like the rest of this project.
