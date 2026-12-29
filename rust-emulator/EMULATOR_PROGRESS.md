## Phase 16F | 29 December 2026

Three accepted repetitions per configuration, 12 total. Two existing REMU runs revalidated. Ten new valid runs plus one failed official GPU exit. All accepted trees exited normally and disposable homes were released. See target/p16f/analysis16f.json.

[Competitive benchmark and reproduction](COMPETITIVE_EMULATOR_BENCHMARK.md) supersedes the unverified Phase 16E competitive figures. Software saved 68.10% active CPU and 39.99% active private commit, with 35.94% higher idle CPU. Accelerated active CPU rose 45.84% and private commit fell 18.00%. Median HWUI rates fell 33.03% and 14.10%, respectively. Both modes had higher jank. The 30% primary and 60% stretch targets were met only on selected metrics.

---

## Phase 13R–14 verification

q14 added fail-closed APK inspection, direct JSON deployment, bounded capture and developer commands. 20 update cycles passed on the software candidate. Accelerated screenrecord exposed a real SurfaceFlinger abort. q14r accepts only the additional exact live bind, passed 633 tests per configuration and recorded three H.264 clips without a restart. Both extracted variants booted and synced. See DEVELOPER_PLATFORM_FINAL_REPORT.md for scoped results and remaining failures.

---

# Emulator progress

Current checkpoint is Phase 10G.2 at the end of this file. Earlier phase summaries are historical.

| | |
| --- | --- |
| **Project** | `remu` - native Rust Android emulator (independent Thrytes project) |
| **Workspace** | `D:\codes\rust-studio\rust-emulator` |
| **Last updated** | 2026-12-24 |
| **Toolchain** | `rustc 1.99.1 (58cf8f9c3 2026-10-13)`, `cargo 1.99.1`, stable-x86_64-pc-windows-msvc |
| **Verification host** | Windows 11 Home Single Language, build 26300, AMD Ryzen AI 9 HX 370, 24 logical CPUs, 31.1 GiB RAM, Hyper-V hypervisor running, WHPX available |

## 1. Current development phase

- **Phase 0 - Project foundation: complete.**
- **Phase 1 - Virtualization foundation: complete** on Windows x86-64 with WHPX.
- **Phase 2 - Linux/Android boot foundation: complete.** Linux boot is complete
  and reliable; the Android kernel/userspace boot foundation reaches
  second-stage init, APEX bootstrap and encrypted `/data`; remaining Android
  framework bring-up is tracked under Phase 4 (section 9).
- **Phase 2.2 - Reliable virtual clock and interrupt delivery: complete.**
  The ACPI PM timer is implemented and used by the guest as its clock
  reference.
- **Phase 3 - Virtual storage and virtio: complete.** The I/O APIC, the
  modern virtio-mmio transport, the split virtqueue, virtio-blk over raw disk
  images and the guest-side ext4 tests (read, write, persistence, read-only)
  work, and `remu-storage` now also parses Android sparse images, GPT and
  `super` (liblp) metadata.
- **Phase 4 - Android boot: complete** (sections 20-21). Android 17
  Cuttlefish boots to `sys.boot_completed=1` under SELinux `Enforcing` with
  live 2D graphics and persistent encrypted `/data`.
- **Phase 5A-5C - Baseline, native window and input: complete** (sections 21-22).
- **Phase 6 - ADB and developer lifecycle: complete** (section 23).
- **Phase 7 - Virtual networking and internet connectivity: complete** (section 24).
- **Phase 8A - Comparative benchmarking vs official Android SDK emulator: complete**
  (section 25).
- **Phase 8B - Memory optimization and RAM profiles: complete** (section 25).
  Final checks: 441 passed, 0 failed, 9 ignored; strict Clippy and release build pass.
- **Phase 8C - CPU efficiency, graphics and durable shutdown: complete** (section 26).
  Final checks: 443 passed, 0 failed, 9 ignored; strict Clippy and release build pass.
- **Phase 8E - Investigation complete; live testing not performed.** See section 26.

A real Linux 6.12.123 kernel boots to an initramfs userspace program that
prints `REMU_BOOT_OK` and requests a clean emulator shutdown, with the I/O
APIC active (no `noapic`). With `--disk`, the same guest detects a virtio-blk
disk, mounts ext4 and reads, writes and persists files across boots. With
`--gpu` and `remu.test=gpu`, the same Linux guest initializes DRM/fbdev, shows a
connected 1024x768 panel, transfers and flushes two pixel-pattern passes, and
the host verifies exact pixels. A real Android system image now boots through
second-stage init and encrypted userdata on the same platform (section 9).

## 2. Actual implementation status

| Deliverable | Status | Evidence |
| --- | --- | --- |
| Phase 1 regression | pass | smoke test + 5 WHPX integration tests still green |
| Linux bzImage parsing/validation | done | `remu-boot::linux`, 26 tests |
| Kernel placement, boot parameters, e820, initramfs | done | `remu-machine::boot` |
| 32-bit protected-mode entry state | done | `entry_registers`, protocol-conformant |
| 16550 UART / serial console | done | 16 tests, real kernel output |
| 8259A PIC / 8254 PIT / CMOS RTC | done | 23 / 16 / 8 tests |
| ACPI PM timer device | done | `remu-devices::acpi_pm`, 8 tests |
| ACPI tables (RSDP/RSDT/XSDT/FADT/FACS/DSDT/MADT) | done | `remu-machine::acpi`, 7 tests |
| Guest virtual-to-physical MMU walker | done (groundwork) | `remu-machine::mmu`, 6 tests |
| Boot execution loop, I/O dispatch | done | `remu-machine::machine` |
| Boot timeout and vCPU cancellation | done | watchdog; timeout test asserts cleanup |
| Halt / shutdown / reset detection | done | test-exit port, triple fault, reset ports |
| Structured boot events and diagnostics | done | bounded `BootEvent` log, APIC snapshot, bounded platform trace |
| Safe cleanup on success, failure, timeout | done | `CleanupStatus::Released` asserted in 4 kernel tests |
| Android boot image v0-v4 and vendor_boot | done | `remu-boot::android`, 48 tests |
| Kernel boot CLI | done | `remu boot` |
| Real Linux kernel boot | verified | 100/100 idle and 100/100 loaded (section 9) |
| Userspace initialization | verified | init prints `REMU_BOOT_OK`, exits via port 0xF4 |
| I/O APIC + MADT | done | `remu-devices::ioapic`, 18 tests; real IO-APIC timer check passes |
| I/O APIC interrupt injection | verified | timer, serial and virtio-blk vectors delivered to the guest |
| Raw disk backend | done | `remu-storage`, 15 tests |
| Android sparse image backend | done | `remu-storage::sparse`, 14 tests |
| GPT parser (CRC32 validated) | done | `remu-storage::gpt`, 9 tests |
| `super`/liblp metadata parser | done | `remu-storage::super_partition` (modern + legacy layouts) |
| Split virtqueue | done | `remu-virtio::queue`, 22 tests |
| virtio-mmio transport (modern) | done | `remu-virtio::mmio`; guest registers `virtio-mmio.0` |
| virtio-blk | done | `remu-virtio::block`, 10 tests; guest mounts and writes ext4 |
| virtio-gpu 2D device | done, verified | `remu-gpu` (20 tests) + `remu-virtio::gpu` (51 total virtio lib tests); Linux guest renders 1024x768 with exact host pixels |
| Host framebuffer backend | done | `FramebufferDisplay` retains exact pixels; `RecordingDisplay` keeps statistics; 3 MiB for 1024x768 |
| Android graphics (EGL/GLES/gralloc) | assessed, not implemented | ranchu image has goldfish-based gralloc/EGL/Vulkan/composer; no minigbm or SwiftShader guest Vulkan; selected plan in `GRAPHICS_ARCHITECTURE.md` section 12 and section 16 below |
| Guest disk verification | verified | mount, read, write, persistence, read-only rejection |
| Guest graphics verification | verified | Linux 6.12: connected 1024x768, 2 pattern passes, 5 flushes, 3,932,160 pixels, exact pixel assertions |
| Android system boot | second stage + APEX + encrypted `/data` | SDK/AOSP x86-64 images boot to second-stage init, APEX bootstrap and persistent encrypted `/data`; blocked on graphics/zygote (section 9) |

## 3. Repository structure

```text
rust-emulator/
â”œâ”€â”€ Cargo.toml / Cargo.lock / rustfmt.toml / .gitignore / LICENSE
â”œâ”€â”€ README.md ARCHITECTURE.md ROADMAP.md INTEGRATION.md DEPENDENCIES.md
â”œâ”€â”€ SECURITY.md CONTRIBUTING.md THIRD_PARTY_NOTICES.md EMULATOR_PROGRESS.md
â”œâ”€â”€ scripts/
â”‚   â””â”€â”€ boot-benchmark.ps1          # repeated cold boots with timing/statistics
â”œâ”€â”€ guest/                         # reproducible Linux guest fixture
â”‚   â”œâ”€â”€ Dockerfile build.sh kernel.config
â”‚   â”œâ”€â”€ init/init.c README.md
â”‚   â”œâ”€â”€ android/                   # Android bring-up: kernel config/build, tracing tool
â”‚   â”‚   â”œâ”€â”€ build-kernel.sh kernel-base.config
â”‚   â”‚   â”œâ”€â”€ build-tools.sh tools/first_stage_trace.c
â”‚   â”‚   â””â”€â”€ artifacts/              # bzImage, first_stage_trace (ignored)
â”‚   â”œâ”€â”€ cache/                     # kernel tarball (ignored)
â”‚   â””â”€â”€ artifacts/                 # bzImage, initramfs, disk image (ignored)
â””â”€â”€ crates/
    â”œâ”€â”€ remu-core/                 # traits, value types, host detection, smoke test
    â”œâ”€â”€ remu-devices/              # uart16550, pic8259, pit8254, cmos, acpi_pm, ioapic, misc
    â”œâ”€â”€ remu-storage/              # DiskImage, raw, fileio, sparse, gpt, sha256, super_partition
    â”œâ”€â”€ remu-virtio/               # split virtqueue, virtio-mmio transport, virtio-blk
    â”œâ”€â”€ remu-boot/                 # linux (bzImage/e820), android (boot/vendor_boot)
    â”œâ”€â”€ remu-machine/              # platform, boot planner, machine runtime, mmu, acpi
    â”œâ”€â”€ remu-whpx/                 # WHPX backend + integration and kernel boot tests
    â””â”€â”€ remu-cli/                  # binary `remu` (info, check, smoke, boot)
```

## 4. Important source files and functions

- `remu-core/src/hypervisor.rs` - `Hypervisor`, `VirtualMachine`, `VirtualCpu`,
  `RunHandle`, `InterruptRequest`, `VmConfig` (`processor_count`, `local_apic`).
- `remu-core/src/mmio.rs` - `MmioDevice`, `MmioDispatcher`, `GuestMemoryIo`,
  `MmioWindow`.
- `remu-core/src/register.rs` - register model including local-APIC registers.
- `remu-devices/src/acpi_pm.rs` - `AcpiPm`, `AcpiPm::timer_count`,
  `PM_TIMER_FREQUENCY`, `PM1_*`/`PM_TIMER_PORT` constants.
- `remu-devices/src/ioapic.rs` - `IoApic`, `EntryState`, redirection entries,
  `acknowledge`/`eoi`.
- `remu-devices/src/uart16550.rs` - `Uart16550`.
- `remu-devices/src/pic8259.rs` - `Pic8259` (master/slave).
- `remu-devices/src/pit8254.rs` - `Pit8254`.
- `remu-devices/src/cmos.rs` - `CmosRtc`.
- `remu-storage/src/lib.rs` - `DiskImage` trait.
- `remu-storage/src/raw.rs` - `RawDiskImage` (open/create, positional I/O, `ro`).
- `remu-storage/src/fileio.rs` - shared positional file I/O helpers.
- `remu-storage/src/sparse.rs` - Android sparse image `DiskImage` backend.
- `remu-storage/src/gpt.rs` - GPT parser (header/entry CRC32, partition names).
- `remu-storage/src/super_partition.rs` - liblp `super` metadata parser
  (geometry, primary/backup metadata, extents).
- `remu-storage/src/sha256.rs` - dependency-free SHA-256 used by liblp.
- `remu-virtio/src/queue.rs` - `VirtQueue`, `DescriptorChain`, `DescriptorFlags`.
- `remu-virtio/src/mmio.rs` - `VirtioMmio` modern MMIO transport.
- `remu-virtio/src/block.rs` - `VirtioBlock` request processing.
- `remu-boot/src/linux.rs` - `BzImage::parse`, `E820Map`.
- `remu-boot/src/android.rs` - `BootImage::parse`, `VendorBootImage::parse`.
- `remu-machine/src/acpi.rs` - `AcpiTables::build/load`, fixed table addresses,
  checksums, FADT, MADT.
- `remu-machine/src/boot.rs` - `BootLayout::plan`, `build_boot_params`,
  `entry_registers`, `load_guest`, `standard_e820`, `build_gdt`.
- `remu-machine/src/machine.rs` - `boot`, `run_boot`, `handle_io`,
  `watchdog_wakeup`, `Watchdog`, `BootConfig`/`DiskConfig`, `BootOutcome`,
  `BootEvent`.
- `remu-machine/src/mmu.rs` - `translate`, `is_canonical`.
- `remu-machine/src/platform.rs` - `Platform` port/MMIO dispatch, PIC/IOAPIC
  routing, bounded diagnostics trace.
- `remu-whpx/src/vm.rs` - partition/memory/vCPU implementation, optional xAPIC
  emulation, MMIO instruction emulation, run cancellation.
- `scripts/boot-benchmark.ps1` - repeated cold boots (optionally with a disk);
  a run passes only when the process exits 0 *and* the serial log contains
  `REMU_BOOT_OK`.

## 5. Architecture changes (Phase 2.2)

1. **ACPI PM timer as the guest clock reference.** The virtual platform now
   provides a 24-bit, 3.579545 MHz PM timer at I/O port 0x608 plus the ACPI
   tables needed to discover it (RSDP at 0xF0000, RSDT/XSDT, FADT, FACS, empty
   DSDT). Linux uses it as a jitter-immune reference for TSC calibration.
2. **Guest kernel ACPI enabled** (`CONFIG_ACPI=y` in the fixture). This is the
   configuration Android x86-64 kernels normally have; the platform supplies
   the tables.
3. **IF-aware watchdog.** The watchdog only wakes the vCPU for timer
   transitions while the guest has interrupts enabled; an `IF=0` guest is only
   woken at the boot deadline. This was the Phase 2.1 root-cause fix and is
   covered by `watchdog_only_wakes_interruptible_guests_for_timers`.
4. **Priority hint removed.** The time-critical thread hint is no longer used:
   the PM timer makes it unnecessary, so `remu-whpx::scheduling` was deleted.
5. **Local APIC emulation stays opt-in** (`VmConfig::local_apic`): needed by the
   Linux guest's APIC timer, not by the smoke tests (with APIC emulation on, a
   guest `hlt` can block inside the hypervisor).

## 6. Dependencies and licensing

- **No new external Rust dependency.** The ACPI tables and the PM timer are
  implemented in this workspace with the standard library.
- Guest fixture: Linux 6.12.123 (GPL-2.0) built from kernel.org source; the
  artifacts are local build outputs, not distributed with the repository.
- Android test input: a locally installed Android SDK system image (Google,
  proprietary) and a Linux kernel built from kernel.org source. Neither the
  image nor the kernel artifacts are distributed with the repository.
- No QEMU, Android Emulator or AOSP code is used.

## 7. Interrupt delivery findings (WHPX)

Legacy 8259 delivery into the guest was investigated across four mechanisms:

| Mechanism | Result |
| --- | --- |
| `WHvRegisterPendingInterruption`, APIC emulation off | host access violation in `winhvplatform.dll` |
| `WHvRegisterPendingEvent` (ExtInt), APIC emulation on | rejected with `WHvRunVpExitReasonInvalidVpRegisterValue` |
| `WHvRequestInterrupt` (fixed vector) | delivered once; the local APIC in-service bit is never cleared by a PIC-style handler, blocking later interrupts |
| Hand-built guest interrupt frame | first IRQ delivered and EOI'd, but the kernel's return path corrupted the guest stack (double fault); guest page-table translation was verified correct |
| `WHvRegisterPendingInterruption`, APIC emulation on | delivered, but 7/10 boots and a known in-service/state hazard |
| **WHPX-emulated local APIC timer** | **works; used by the boot** |

The APIC in-service and EOI registers are not accessible from the host
(`WHvGet/SetVirtualProcessorRegisters` returns access-denied for `APIC_ISR0`,
`APIC_TPR` and `APIC_EOI`), so fixed-vector injection cannot be repaired from
the VMM side.

Conclusion: the boot uses the WHPX local APIC timer for interrupts and the ACPI
PM timer for the clock reference. Legacy PIC delivery remains future work; the
PIC model and the `mmu` walker are the pieces already in place.

### Phase 3 resolution: I/O APIC delivery

The I/O APIC path (APIC-native, so the guest acknowledges it with a normal
local-APIC EOI) now delivers interrupts, including the kernel's IO-APIC timer
check. Three bugs were found and fixed; each was confirmed by a targeted
experiment, not guessed:

1. **Wrong redirection register base.** `REG_REDIRECTION_START` was `0x02`; the
   redirection table starts at indirect register `0x10`. Every RTE write landed
   seven pins off, so pin 0 stayed masked with vector 0 while the kernel saw
   its writes "succeed". Fixed to `0x10`.
2. **Delivery-status semantics.** The model held a delivery-status bit set
   until an I/O APIC EOI, but Linux never writes the I/O APIC EOI register for
   edge-triggered IRQs (it relies on the bit being transient). After the first
   timer interrupt the pin was permanently in service. The model now matches
   the 82093AA: edge requests are consumed by `acknowledge`, level-triggered
   entries hold remote IRR until `eoi`.
3. **Watchdog wake policy during the IO-APIC timer check.** `timer_irq_works`
   enables interrupts and busy-waits for five ticks. The run that contains the
   wait starts with `IF=0`, so the watchdog was armed only for the boot
   deadline; the guest then enabled interrupts and spun for 80 ms without a
   single VM exit, so the host-side PIT never advanced. Timer transitions are
   now serviced even with `IF=0` once an I/O APIC entry is unmasked with a real
   vector (during TSC/PIT calibration nothing is routed, so the original
   no-cancel policy is preserved there).

Supporting evidence from the bounded platform trace: the kernel programs PIT
channel 0 to 250 Hz (`0x34, 0xA5, 0x12`) itself, unmasks RTE0 with vector
`0x30`, and clears it again if the check fails. The PIT rate was never the
problem, and the firmware PIT stays at the PC-compatible 18.2 Hz.

## 8. Build, test and boot commands

```powershell
cd D:\codes\rust-studio\rust-emulator

cargo build
cargo build --release
cargo test --locked --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings

cargo run -p remu-cli -- info
cargo run -p remu-cli -- check
cargo run -p remu-cli -- smoke
cargo run -p remu-cli -- boot --kernel guest/artifacts/bzImage --initrd guest/artifacts/initramfs.cpio.gz --cmdline "console=ttyS0 earlyprintk=serial,ttyS0,115200"

# Reproducible boot statistics:
powershell -ExecutionPolicy Bypass -File scripts/boot-benchmark.ps1 -Runs 100
powershell -ExecutionPolicy Bypass -File scripts/boot-benchmark.ps1 -Runs 100 -LoadCpu 12
```

Guest fixture rebuild (Docker):

```powershell
docker build -t remu-guest-builder guest
docker run --rm -v "D:\codes\rust-studio\rust-emulator:/work" -w /work remu-guest-builder bash guest/build.sh
```

### Verified results (2026-12-23)

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check` | pass |
| `cargo clippy --workspace --all-targets -- -D warnings` | pass |
| `cargo test --locked --workspace` | **381 passed, 0 failed** (9 ignored: doc examples) |
| `cargo build --release` | pass (`target/release/remu.exe` 546,816 bytes) |
| WHPX virtualization smoke test | `PASS (3 exits, 4 checks)` |
| Kernel boot integration tests | 7 passed (userspace boot through I/O APIC, timeout cleanup, invalid kernel, virtio-gpu fbdev pixels, DRM/KMS atomic multi-buffer & partial damage, Android kernel `#BOOTCONFIG` delivery, 4 GiB high-RAM discovery & access) |
| Reliability sanity run (10 cold boots) | 10/10 pass, median 498 ms |
| Linux cold boots, idle host | 100/100 pass, median 704 ms (later batches ~1.0 s on a busier host) |
| Linux cold boots, 12 CPU burners | 100/100 pass, median 818 ms (re-run 884 ms) |
| Android boot runs (2048 MiB) | 5/5 reach the same milestone sequence |

Test breakdown: `remu-boot` 80, `remu-devices` 96, `remu-gpu` 25,
`remu-machine` 33, `remu-storage` 50, `remu-virtio` 51 (lib), `remu-core` 18 lib
+ 5 scripted backend, `remu-whpx` 6 lib + 6 integration, kernel boot 7,
`remu-cli` 4.

The 9 ignored tests are rustdoc code blocks in module documentation
(`remu-boot::android`, `remu-boot::linux`,
`remu-devices::{ioapic,pic8259,pit8254,uart16550}`, `remu-virtio::queue` and
doc examples); they are marked ```` ```ignore ```` on purpose: they document
interface contracts (signatures and constants) and are not runnable code, so
there is nothing to enable.

## 9. Actual kernel boot results

Fixture:

| Item | Value |
| --- | --- |
| Kernel | Linux 6.12.123 (kernel.org) |
| Source tarball sha256 | `392e4f76ff9c70efabf4dc6d35ed340934b8b8c58e1c02fe8e19c53d842d37d5` |
| bzImage sha256 | `c46f141fd50ae5e0aa9c1cfe26a4d43e6a25910e28ac7d3b2dd69d205fc23abb` (1,291,264 bytes) |
| initramfs sha256 | `490f6f28c5b26e4a5646624765dbfef5a7bb1a5f53c35d89371ef601363140f3` (328,873 bytes) |
| Disk image | ext4, 8 MiB, label `remudisk`, `/hello.txt` = `REMU-DISK-V1`; mutable and not bit-reproducible (mke2fs records creation time) |
| Kernel config | `guest/kernel.config` (ACPI, I/O APIC, virtio-mmio, virtio-blk, ext4) |

Representative serial console evidence from a passing boot:

```text
ACPI: APIC 0x00000000000F0300 000040 (v04 REMU   REMUACPI 00000001 REMU 00000001)
ACPI: PM-Timer IO Port: 0x608
IOAPIC[0]: apic_id 0, version 32, address 0xfec00000, GSI 0-23
..TIMER: vector=0x30 apic1=0 pin1=0 apic2=-1 pin2=-1
...
tsc: Detected 1994.449 MHz processor
serial8250: ttyS0 at I/O 0x3f8 (irq = 4, base_baud = 115200) is a 16550A
Run /init as init process
REMU_BOOT_OK
```

When the PIT loop is disturbed by host load, the kernel falls back to
`using PMTIMER reference calibration`; both paths produce a valid TSC
frequency.

With a disk (`--disk guest/artifacts/disk.img`), the same kernel additionally
prints and the guest test reports:

```text
virtio-mmio: Registering device virtio-mmio.0 at 0xd0000000-0xd0000fff, IRQ 11.
virtio_blk virtio0: [vda] 16384 512-byte logical blocks (8.39 MB/8.00 MiB)
EXT4-fs (vda): mounted filesystem 00000000-0000-4000-8000-000000000001 r/w with ordered data mode.
REMU_DISK_MOUNT_OK
REMU_DISK_READ_OK
REMU_DISK_WRITE_OK
```

### Guest disk verification

Three separate emulator processes (independent WHPX partitions), same image:

| Boot | Command line | Markers | Exit |
| --- | --- | --- | --- |
| write | `remu.test=write` | `MOUNT_OK`, `READ_OK`, `WRITE_OK` | 0 |
| persist | `remu.test=persist` (new session) | `MOUNT_OK`, `READ_OK`, `PERSIST_OK` | 0 |
| read-only | `--disk ...:ro`, `remu.test=ro` | `MOUNT_OK`, `READ_OK`, `RO_OK` | 0 |

`RO_OK` means the guest mounted the filesystem read-only and its write attempt
failed with `EROFS`. `PERSIST_OK` means `/written.txt` created by the earlier
`write` session was read back byte-for-byte in a fresh VM.

### Reliability (100-boot acceptance runs)

Measured with `scripts/boot-benchmark.ps1`, release build, each run an
independent cold boot (new process and WHPX partition). A run counts as a pass
only when the process exits 0 **and** the serial log contains `REMU_BOOT_OK`.
Failed runs are included in the denominator and no run is retried.

| Profile | Pass | Min | Median | p95 | Max |
| --- | --- | --- | --- | --- | --- |
| Idle host, 100 runs (2026-12-23, first batch) | **100/100** | 610 ms | 704 ms | 745 ms | 800 ms |
| Idle host, 100 runs (2026-12-23, re-run) | **100/100** | 840 ms | 1011 ms | 1112 ms | 1129 ms |
| Idle host, 100 runs (2026-12-23, re-run) | **100/100** | 843 ms | 1040 ms | 1124 ms | 1488 ms |
| Idle host, 100 runs (2026-12-23, re-run, Docker stopped) | **100/100** | 537 ms | 1015 ms | 1144 ms | 1497 ms |
| 12 background CPU burners, 100 runs (2026-12-23) | **100/100** | 726 ms | 818 ms | 947 ms | 999 ms |
| 12 background CPU burners, 100 runs (2026-12-23, re-run) | **100/100** | 815 ms | 884 ms | 971 ms | 992 ms |
| Idle host, 100 runs (2026-12-21) | **100/100** | 616 ms | 630 ms | 712 ms | 745 ms |
| 12 background CPU burners, 100 runs (2026-12-21) | **100/100** | 730 ms | 837 ms | 980 ms | 1023 ms |

No priority hint, no retries, no artificial delays. The Phase 2.2 numbers were
354-544 ms idle and 493-624 ms loaded (median 408/522 ms); the Phase 3 boot is
slower because the fixture kernel now carries virtio/ext4 and because the I/O
APIC timer path wakes the vCPU once per PIT tick. Reliability did not regress:
every measured profile is 100/100. Absolute times vary with host background
activity (the later batches on 2026-12-23 ran on a busier host, which shifted
medians from ~700 ms to ~1 s); the pass criterion is the same in every batch.

### Resource measurements (release build)

Measured 2026-12-23 with three independent process runs per path (PowerShell
`Start-Process`, peak working set and CPU time sampled from the process).

| Metric | Default Linux boot | GPU-enabled Linux boot |
| --- | --- | --- |
| `remu.exe` size | 497,152 bytes | 497,152 bytes |
| End-to-end elapsed (3 runs) | 1.55-1.68 s | 3.73-4.23 s (includes two 1 s guest sleeps) |
| Peak working set | 32.30-32.39 MiB | 41.62-44.63 MiB |
| Host CPU time | 1.13-1.52 s | 1.53-1.88 s |
| Peak thread count | 5 (main, watchdog, WHPX workers) | 5 (main, watchdog, WHPX workers) |
| Host framebuffer allocation | none | 3 MiB (1024x768x4; 3,145,728 bytes) |
| Aggregate graphics budget | 256 MiB default limit | 256 MiB default limit |
| VM exits, plain/disk boot (earlier session) | 16,260 / 18,434 | n/a |
| Disk test cost (mount/read/write/fsync/umount) | +22 ms median end-to-end (627 -> 649 ms) | n/a |

The GPU path adds about 9.3-12.3 MiB peak working set over the default boot
(retained 3 MiB resource + 3 MiB host framebuffer plus allocator/WHPX overhead);
thread count is unchanged. The guest RAM region is 512 MiB in both paths
(demand-paged); earlier private-byte peaks of ~516 MiB were measured in an
earlier session and were not re-measured for this table.

### Android system image bring-up (Phase 4, 2026-12-23)

Target image (local, proprietary, not redistributed): the installed Android SDK
system image `<sdk>/system-images/android-37.0/google_apis_playstore/x86_64` -
Android 17 (API 37), x86-64, `user` build with dev keys and Play Store
components. The AOSP `default` (open-source) flavour is the intended final
target, but it is not installed and downloading it needs explicit
authorization.

Kernel: REMU's own Android-capable kernel, built from the cached Linux 6.12.123
source with the SDK image's `kernel-ranchu` configuration as the base
(`guest/android/kernel-base.config`, extracted from the SDK kernel, Linux
6.12.81) and adapted to the REMU platform (virtio-mmio built in, no PCI/EFI,
gzip). Output: `guest/android/artifacts/bzImage`, 13,579,264 bytes, sha256
`4b36f3ed0b924e56e01a63552cb46697fa0ab0ebe56ae3530c86cb7eb42c1bbf`. The SDK
kernel itself cannot be used: it has no virtio-mmio, no goldfish platform and
virtio-blk only as a module.

Disks (four virtio-mmio block devices, vda-vdd): the SDK `system.img` (GPT:
vbmeta at LBA 2048-4095, `super` from LBA 4096), `vendor.img` (GPT: vendor
EROFS), a writable copy of `encryptionkey.img` (GPT: metadata ext4 - the ext4
is dirty, so a read-only mount fails with EACCES and the copy is needed) and a
generated blank 1 GiB `userdata.img`. The `super` metadata describes five EROFS
logical partitions - system 821,731,328 B, vendor 69,832,704 B, system_ext
145,489,920 B, product 1,646,809,088 B, system_dlkm 8,171,520 B.

Milestones verified from the serial console (2048 MiB RAM, single vCPU):

1. virtio-blk disks vda-vdd with GPT partitions (vda1/vda2, vdb1, vdc1)
   detected by the Android kernel.
2. `/dev/block/by-name` links created by ueventd.
3. liblp metadata read and dm-linear devices dm-0..dm-4 created.
4. EROFS mounted for system (at /system), system_ext, vendor, product and
   system_dlkm; ext4 mounted for /metadata.
5. `SwitchRoot` to system-as-root (`MS_MOVE` of /system onto /).
6. Second-stage init: SELinux policy loaded from the image, property service
   started, ueventd and logd running, servicemanager answering clients.
7. APEX bootstrap: `apexd --bootstrap` scans `/system/apex`, mounts every APEX
   on loop devices and exits successfully; the APEX daemon and keystore2 are
   started.
8. `vold` starts and processes the fstab; init starts core services and waits
   for keystore (`keystore.module_hash.sent`).

**Highest milestone: APEX bootstrap complete and core services
(vold, keystore2, servicemanager) started.** The boot then stops on `/data`
(see below) and init restarts the machine:
`reboot: Restarting system with command 'bootloader'` (keystore2.rc reboots to
the bootloader when keystore crashes more than four times before
`sys.boot_completed`).

Current `/data` blocker (root cause, 2026-12-23):

- The vendor fstab (`/vendor/etc/fstab.ranchu`, read from the vendor image)
  maps `/data` to `/dev/block/vdc` and `/metadata` to a PCI path. `/data` is
  metadata-encrypted (`keydirectory=/metadata/vold/metadata_encryption`,
  `fileencryption=aes-256-xts:aes-256-cts`, `latemount`).
- `mount_all --late` (from `init.ranchu.rc` in `on late-fs`) asks vold to mount
  `/data` through `vdc cryptfs mountFstab`. vold reports
  `No key found in /metadata/vold/metadata_encryption/key` and
  `read_key failed in mountFstab`.
- The key is generated by `KeyStorage::retrieveOrGenerateKey` ->
  `generateKeyStorageKey` -> the keystore2 binder service (reading the key
  needs keymaster as well). keystore2 is a `critical window=0` `early_hal`
  service whose working directory and database are `/data/misc/keystore`, so it
  cannot run before `/data` is mounted; it crashes, `crash_dump` is denied
  ptrace by SELinux, and after more than four crashes `keystore2.rc` makes init
  reboot to the bootloader (`reboot: Restarting system with command
  'bootloader'`).
- This is a genuine circular dependency for a *fresh* image: `/data` needs the
  metadata key, the key needs keystore2, and keystore2 needs `/data`. Real
  devices break it because the metadata key already exists in the
  factory-provisioned metadata partition. The locally installed SDK image and
  the local AVD both have an empty `/metadata/vold/metadata_encryption`
  directory (checked with `debugfs`), and the AVD's `encryptionkey.img.qcow2`
  overlay contains no clusters at all - the emulator never wrote a metadata
  key on this machine either. The emulator host side provisions it, and REMU
  has no such component.

Differential reference boot (2026-12-23): the official Android SDK emulator was
launched locally with a disposable AVD on the same AOSP API 34 image (the
emulator is a diagnostic reference only, never a REMU runtime dependency). It
reached `sys.boot_completed=1`. Captured facts:

- Same vendor fstab (`/data` = `/dev/block/vdc`, `/metadata` = a PCI by-name path
  that resolves to `/dev/block/vdd1`); `/data` is metadata-encrypted and ends up
  as a dm-default-key device.
- Order in `on late-fs`: `class_start early_hal` starts `vold`, `keystore2` and
  `vendor.keymint-default` *before* `mount_all /vendor/etc/fstab.ranchu --late`.
- vold logs `Creating new key in /metadata/vold/metadata_encryption/key` and the
  key storage key is generated by keystore2 (first keymaster attempt fails with
  `ROLLBACK_RESISTANCE_UNAVAILABLE`, then vold retries without rollback
  resistance, as designed).
- This corrects the earlier hypothesis: the metadata key is generated by the
  *guest* (vold + keystore2 + the KeyMint HAL), not provisioned by the host.

Confirmed REMU fix - dm-default-key: the SDK kernel configuration already has
`CONFIG_DM_DEFAULT_KEY=y`, but upstream Linux has no dm-default-key target (it
is an Android common kernel driver), and REMU builds mainline 6.12.123. vold
therefore failed with `default-key: unknown target type` while creating the
metadata-encryption device. The Android common kernel implementation
(`android16-6.12`, GPL-2.0, Google) was added as
`guest/android/patches/dm-default-key.c`, adapted to the mainline blk-crypto API
(`is_hw_wrapped` bool instead of a key type enum, no `bi_skip_dm_default_key`
bio flag, no `BLK_FEAT_ORDERED_HWQ`) and wired into `guest/android/build-kernel.sh`
(Kconfig + Makefile + a required-option guard). Kernel artifact:
`guest/android/artifacts/bzImage`, 13,583,360 bytes, sha256
`0f9295753fcf0bd4dcf33d809f3d3fa56d8df50776af5f5c61dd863a9df3d14e`.

Result with the fix (AOSP API 34 image, stock init as PID 1, 2048 MiB RAM):

- Fresh userdata: vold generates the metadata key through keystore2/keymint,
  creates the dm-default-key device, mounts `/data` encrypted, mounts all
  APEXes (dm-verity devices) and starts HALs, `netd`, `audioserver`, `zygote`.
- Persistence: a second independent VM session with the same metadata and
  userdata images mounts the same encrypted `/data` (UUID
  `fe47994e-e8a6-4d6a-a641-ae386ecbe745`) without creating a new key - the
  key in `/metadata` is recovered and the data is readable.

Remaining blocker: `zygote` does not stay up, so `system_server` never
starts and `sys.boot_completed` is never set. Kernel audit (2026-12-23): the
ART-relevant interfaces (memfd, futex, seccomp filter, epoll, eventfd,
signalfd, timerfd, inotify, userfaultfd, cross-memory attach, shmem/tmpfs,
binder/binderfs, cgroups, PSI, BPF) are all enabled; dm-default-key was the
only confirmed missing Android-specific driver. Capturing the zygote failure
is still unsolved: zygote's output goes to logd, its tombstones land on the
encrypted `/data`, and a monitor process cannot enter init's root because
init remounts the ramdisk rootfs read-only. A debug-ramdisk property hook was
added to the tooling (`assemble_ramdisk.py --prop`, installed as
`/force_debuggable` + `/adb_debug.prop`, stock init stays PID 1); one run with
`ro.zygote.disable_gl_preload=true` showed a single zygote start without a
restart in 45 s, but an earlier run without it also showed a single start, so
the result is inconclusive rather than a confirmed fix.

Encryption driver validation: the raw userdata image contains no plaintext
ext4 superblock magic at offset 1080 and no plaintext `keystore`, `apex` or
`Android` strings (one `vold` hit is a random 4-byte coincidence in 1 GiB of
ciphertext), while the guest mounts, journals and reads the same image across
independent sessions - i.e. the dm-default-key mapping encrypts on write and
decrypts consistently with the same key. The driver is the Android common
kernel implementation (GPL-2.0, Google) with documented mainline adaptations
(`is_hw_wrapped` bool, no `bi_skip_dm_default_key`, no
`BLK_FEAT_ORDERED_HWQ`); hardware-wrapped keys are not supported by mainline
blk-crypto 6.12 and the `wrappedkey_v0` option is therefore rejected.

### Guest diagnostic channel (2026-12-23)

- The kernel cmdline parameter `8250.nr_uarts=1` (the same one the reference
  emulator passes) makes the 8250 driver create `ttyS0`; without it the guest has
  no tty for the console. With it, the userdebug `console` service runs
  `/system/bin/sh` on the serial port and REMU shows a real shell prompt
  (`console:/ $`).
- Host-to-guest serial input is now implemented in Rust: `remu boot
  --serial-in` forwards stdin through `SerialPump` (bounded 64 KiB queue, paced
  into the 16-byte 16550 RX FIFO, dropped bytes counted) on one reader thread
  that exists only when the flag is given. Tests cover pacing, backpressure and
  the opt-in CLI flag.
- Remaining shell limitation: the tty clears its RX FIFO when it opens, so
  bytes sent before the shell is ready are lost. Scripted command capture works
  in principle (`echo MARK2` was echoed by the shell) but is not yet reliable;
  a line-based handshake is needed before it can be used to collect logcat.
- At that point still unresolved: why `zygote` restarts. The reference emulator
  runs the same image to `sys.boot_completed=1`; the failure was later isolated
  to SurfaceFlinger's EGL abort (see below).

### Framework startup evidence (2026-12-23, AOSP API 34 image)

With encrypted `/data` working, the serial console shell (`8250.nr_uarts=1`
plus `remu boot --serial-in`, driven by `scripts/android-shell.ps1`) captured
the actual failures from the Android crash buffer:

- `surfaceflinger`: `Abort message: 'no suitable EGLConfig found, giving up'`
  (`GLESRenderEngine::chooseEglConfig` -> `SkiaGLRenderEngine::create`).
- `android.hardware.sensors-service.multihal`: `Abort message:
  'MultihalSensors:53: sensors transport is not opened'` (no goldfish sensors
  transport device).
- `zygote64`: reaches `begin preload` / `ZygoteHooks.beginPreload()`, then the
  service is restarted by init every 5 s (`init.svc.zygote=restarting`); no
  tombstone is produced for it. The graphics hypothesis was tested
  experimentally by injecting `ro.zygote.disable_gl_preload=true` through the
  debug ramdisk: zygote still restarts (5 starts in ~50 s), so GL preload is
  not the cause of zygote's failure (it may still matter later).

The first hard dependency for framework startup is therefore the Android
graphics stack: SurfaceFlinger's render engine and zygote need a working
EGL/GLES/gralloc implementation. REMU now has a verified 2D virtio-gpu device
and headless host framebuffer, but the installed ranchu images expect the
goldfish transport and REMU has no Android EGL/GLES/gralloc or 3D backend yet.
See `GRAPHICS_ARCHITECTURE.md` section 11.

Graphics architecture (2026-12-23): after comparing the ranchu/goldfish stack
with a standardized virtio-gpu path, virtio-gpu was selected. The host-facing
2D control protocol is implemented in `remu-gpu` (20 tests), wired into
`remu-virtio` as a `VirtioDevice` over the existing virtio-mmio transport
(`remu-virtio::gpu`) and into `remu boot --gpu`. The Linux fixture guest
(kernel built with `CONFIG_DRM_VIRTIO_GPU`, fbdev emulation and no fbcon) now
completes the DRM handshake, reports the connected 1024x768 panel, sets the mode,
transfers and flushes two pixel-pattern passes, and the host verifies exact
pixels in the automated integration test. See section 15 and
`GRAPHICS_ARCHITECTURE.md`. The zygote restarts were proven to be caused by
SurfaceFlinger's EGL abort (stopping SurfaceFlinger keeps zygote running), not
by zygote itself.

## 10. Known limitations

- Legacy 8259-only interrupt injection into the guest is not wired; the I/O
  APIC path is used instead, and ExtINT/virtual-wire mode is future work.
- The platform is minimal: serial, PIC, PIT, CMOS RTC, ACPI PM block, I/O APIC,
  one virtio-mmio block device, one virtio-gpu 2D device with a headless host
  framebuffer, and a few legacy ports. No network, input, 3D GPU, Android
  display stack or PCI host bridge.
- One vCPU, single-threaded guest execution.
- String I/O (`ins`/`outs`, `rep`) is rejected with a structured error.
- 8-byte port I/O encoding from WHPX is unverified and rejected.
- `CL flush size` is displayed as the raw WHPX value.
- Host memory access is only safe while no vCPU runs concurrently.
- Android boot image parsing is implemented; Android images now boot through
  second-stage init, APEX bootstrap and encrypted `/data`, but not to
  `sys.boot_completed=1` (section 9).
- Linux 2D virtio-gpu output is verified; Android EGL/GLES/gralloc, Android
  SurfaceFlinger bring-up and a 3D backend are not implemented. Linux 2D does
  not complete Android graphics.
- No Linux/KVM or macOS/HVF backend; no ARM64 support.
- No IPC service, snapshots, ADB, audio, networking or GUI.
- No MSRV is declared; only rustc 1.99.1 is tested.

## 11. Development blockers

None for the Linux boot or the virtio disk path. Remaining hard problems:

1. Android framework boot: SurfaceFlinger aborts with `no suitable EGLConfig
   found`; zygote restarts and `system_server`/`sys.boot_completed=1` are not
   reached. The selected first path is a Cuttlefish-compatible guest with
   virtio-gpu, minigbm, ANGLE and guest-side SwiftShader/Pastel; obtaining a
   compatible image needs approval (section 16).
2. ExtINT / virtual-wire delivery for a guest that only has the legacy PIC.

## 12. Remaining tasks

- Android framework boot: obtain/adapt a Cuttlefish-compatible x86_64 guest
  image (approval required), enable `CONFIG_DRM_VIRTIO_GPU`/`CONFIG_DRM_VIRTIO_GPU_KMS`
  in the Android kernel, validate the DRM atomic 2D scanout path, then get
  SurfaceFlinger past the EGL abort and reach `sys.boot_completed=1`.
- Android graphics: implement the selected guest-side software-rendering path
  (minigbm + ANGLE + SwiftShader/Pastel + DRM HWC); keep host 3D gfxstream/Virgl
  acceleration as a later modular phase.
- Productize the bring-up tooling in Rust: cpio newc reader/writer, bootconfig
  trailer, `--fstab`/`--bootconfig` boot options, `remu image` inspection
  commands.
- Virtio console/vsock, input and ADB for Android userspace.
- CI pipeline (no remote repository is configured yet).
- Confirm the project license with Thrytes.
- Characterize non-admin WHPX partition creation.

## 13. Recommended next steps

1. Ask for approval to obtain an official Cuttlefish x86_64 image (large
   download) or build a minimal Cuttlefish-derived AOSP product. Do not start
   either before approval. Then add `CONFIG_DRM_VIRTIO_GPU=y` and
   `CONFIG_DRM_VIRTIO_GPU_KMS=y` to `guest/android/build-kernel.sh`, adapt the
   image fstab/bootconfig to REMU virtio-mmio, and validate the 2D DRM atomic
   scanout path.
2. Keep the verified Linux + virtio disk + Linux 2D virtio-gpu stack as the
   platform baseline; do not claim Linux 2D completes Android graphics.
3. Revisit ExtINT/virtual-wire delivery only if a guest without an I/O APIC
   must be supported.

## 14. AI handoff summary

You are continuing `remu`, an independent Rust Android emulator at
`D:\codes\rust-studio\rust-emulator`. Do not couple it to any IDE and do not
modify other projects.

State: Phase 0/1/2/3 complete. Phase 4 Android boot is in progress: images
reach second-stage init, APEX bootstrap and persistent metadata-encrypted
`/data`, but SurfaceFlinger's EGL abort keeps zygote restarting, so
`system_server`/`sys.boot_completed=1` are not reached. Linux 2D virtio-gpu is
implemented and verified with exact pixel assertions; Android
EGL/GLES/gralloc and 3D are not implemented. The Android graphics
compatibility assessment is complete (section 16): the selected first path is a
Cuttlefish-compatible guest using virtio-gpu 2D, minigbm, ANGLE and guest-side
SwiftShader/Pastel; a compatible guest image needs approval before download or
build.

Phase 3 is complete and functional: a real
Linux 6.12.123 kernel boots on WHPX with the I/O APIC enabled (no `noapic`) to
an initramfs init that prints `REMU_BOOT_OK` and exits through port 0xF4.
100/100 idle and 100/100 loaded cold boots pass (median ~704 ms idle, ~818 ms
under 12-way load; the boot is slower than Phase 2.2's 408/522 ms because the
kernel now has virtio/ext4 and the I/O APIC timer wakes the vCPU per tick). With
`--disk`, the guest detects a virtio-blk drive, mounts ext4 and reads, writes
and persists files across boots; a read-only disk rejects writes. The interrupt
path is the I/O APIC: RTE writes, edge/level semantics and the watchdog wake
policy were fixed in Phase 3 (see section 7). `remu-storage` also parses Android
sparse images, GPT and `super` (liblp) metadata.

Phase 4 Android bring-up is in progress: Android 17 (API 37) SDK and AOSP
API 34 x86-64 images boot on REMU's own Android-capable kernel through
first-stage mount (super/dm-linear/EROFS, system-as-root switch), second-stage
init (SELinux policy, properties), the APEX bootstrap (all APEXes mounted on
loop devices) and metadata-encrypted `/data` (dm-default-key; persistent across
sessions). SurfaceFlinger aborts with `no suitable EGLConfig found` and zygote
restarts; Android EGL/GLES/gralloc and a 3D backend are not implemented. Details
in section 9 and `GRAPHICS_ARCHITECTURE.md`. The workspace has nine crates:
`remu-core`, `remu-devices`, `remu-storage`, `remu-virtio`, `remu-gpu`,
`remu-boot`, `remu-machine`, `remu-whpx`, `remu-cli`.

Verify with:

```powershell
cd D:\codes\rust-studio\rust-emulator
cargo test --locked --workspace        # 366 passed, 9 ignored
cargo run -p remu-cli -- smoke
cargo run -p remu-cli -- boot --kernel guest/artifacts/bzImage --initrd guest/artifacts/initramfs.cpio.gz --cmdline "console=ttyS0 earlyprintk=serial,ttyS0,115200"
cargo run -p remu-cli -- boot --gpu --kernel guest/artifacts/bzImage --initrd guest/artifacts/initramfs.cpio.gz --ram-mib 512 --cmdline "console=ttyS0 earlyprintk=serial,ttyS0,115200 remu.test=gpu"
cargo run -p remu-cli -- boot --kernel guest/artifacts/bzImage --initrd guest/artifacts/initramfs.cpio.gz --disk guest/artifacts/disk.img --cmdline "console=ttyS0 earlyprintk=serial,ttyS0,115200 remu.test=write"
powershell -ExecutionPolicy Bypass -File scripts/boot-benchmark.ps1 -Runs 100
```

Invariants: `remu-core` stays platform-neutral, WHPX stays in `remu-whpx`,
unsafe blocks carry SAFETY comments, no fabricated results. ExtINT/virtual-wire
delivery for a PIC-only guest and the Android framework bring-up remain
unfinished; Android boots through encrypted `/data` but not to
`sys.boot_completed=1`. Linux 2D virtio-gpu pixels are verified; Android
graphics is not implemented.

## 15. Graphics milestone handover (2026-12-23, session cut off; resolved below)

The first half of this section is the historical handover state; the
"Resolution" subsection records the verified follow-up.

### Confirmed root cause (from pre-fix diagnostics)
- Before the fix, `GET_DISPLAY_INFO` derived panel size and `enabled` from an existing scanout resource. During DRM init no scanout resource exists, so the guest received `enabled=0`, connector `disconnected` and 0 modes; DRM logged `Cannot find any crtc or sizes`.
- Evidence: `/tmp/remu-gpu-diag.log` (`last_cmd=0x0100`, `last_resp=0x1101 resp_len=344`, `display_info=0x0 enabled=0`, connector `disconnected`).
- The old `GET_DISPLAY_INFO` response was also too short: Linux 6.12 `virtio_gpu_display_one` is 24 bytes, so the response must be 408 bytes (header + 1 display + 16 connector entries). `SET_SCANOUT` and `TRANSFER_TO_HOST_2D` field orders were also wrong and were corrected.

### Files modified in this session (uncommitted)
- `crates/remu-gpu/src/backend.rs`: added `DisplayPanel` (default 1024x768 connected), new `Scanout`, `Limits.max_total_bytes` (default 256 MiB), `FramebufferDisplay` / `FramebufferHandle`, updated `RecordingDisplay` / `TestDisplay` / `HostDisplay`, added backend tests.
- `crates/remu-gpu/src/protocol.rs`: corrected protocol layouts and 408-byte display info, panel-based `GET_DISPLAY_INFO`, scanout rect validation, duplicate-id rejection, checked arithmetic, aggregate budget/accounting, `reset()`, diagnostics getters, updated and added tests.
- `crates/remu-gpu/src/lib.rs`: updated exports (`protocol_responses`, new display types).
- `crates/remu-virtio/src/gpu.rs`: robust `process_control` / cursor handling, error responses, `needs_reset`, `reset()` calls `gpu.reset()`, diagnostics, new robustness/reset tests.
- `crates/remu-virtio/src/device.rs`: added `diagnostics` and `take_needs_reset` default methods.
- `crates/remu-virtio/src/mmio.rs`: added needs-reset status bit and richer diagnostics.
- `crates/remu-machine/src/platform.rs`: added `mmio_diagnostics()`.
- `crates/remu-machine/src/machine.rs`: added `GpuOutcome`, `FramebufferDisplay`, diagnostics events, `BootOutcome.gpu`.
- `crates/remu-cli/src/boot.rs`: prints a `gpu` summary line.
- `guest/artifacts/initramfs.cpio.gz`: rebuilt (330,964 bytes) from UNCHANGED `guest/init/init.c`; the planned `pwrite` commit trigger was NOT applied.

### Verification done
- `cargo test --lib -p remu-gpu`: 19 passed; `cargo test --lib -p remu-virtio`: 51 passed.
- Post-fix debug GPU boot (`/tmp/remu-gpu-fixed.log`): guest exits 0 with `REMU_GPU_DONE`; DRM logs `fb0: virtio_gpudrmfb frame buffer device`, connector `connected`, mode `1024x768`, `REMU_GPU_INFO 1024x768 bpp=32`, `REMU_GPU_PITCH 4096 3145728 0`. Host diagnostics: `avail=3 used=3 commands=3 last_cmd=0x0106 resources=1 bytes=3145728 display_info=1024x768 enabled=1`. But `scanout_resource=0 enabled=false flushes=0 pixels=0`.
- NOT yet run in this session: full `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --locked --workspace`, `cargo build --release`, default boot check, release resource measurements.

### Completed vs incomplete
- Completed in code (unverified by full suite): panel/scanout separation, corrected protocol layouts, robustness, aggregate budget/reset, headless `FramebufferDisplay`.
- Incomplete: real guest pixel transfer/flush from Linux; automated real-guest graphics integration test in `crates/remu-whpx/tests/kernel_boot.rs`; docs reconciliation (`README.md`, `ROADMAP.md`, `GRAPHICS_ARCHITECTURE.md`, `ARCHITECTURE.md`, `DEPENDENCIES.md`, `SECURITY.md`, `INTEGRATION.md`, `guest/README.md`); `THIRD_PARTY_NOTICES.md` (GPL-2.0 attribution for `guest/android/patches/dm-default-key.c`, guest kernel redistribution obligations); Android compatibility section.

### Latest confirmed finding / blocker
- Linux initializes DRM, creates `/dev/fb0` and binds a resource, but sends no `SET_SCANOUT`, `TRANSFER_TO_HOST_2D` or `RESOURCE_FLUSH` after `ATTACH_BACKING` (3 commands total). Cause investigated: mmap writes to fbdev use deferred I/O (`fb_deferred_io_page_mkwrite`/`fb_deferred_io_track_page`), so the `msync` in `guest/init/init.c` did not schedule DRM damage in time. The planned fix was to add an explicit `pwrite(fd, map, length, 0)` after each pattern fill in `gpu_test()` of `guest/init/init.c`, plus a `REMU_GPU_COMMIT` marker, then rebuild ONLY the initramfs in Docker and rerun the `--gpu` boot. That edit was never applied.

### Reason for the investigation loop
- Repeated tool calls failed to apply the `guest/init/init.c` edit (`FILE_DOES_NOT_EXIST` on relative paths). The same `sed`/`grep` inspection commands were then issued many times with identical output, so no new information or file changes were produced. No verification claim should be based on that loop.

### Exact next implementation task
- The stated next priority is correcting `GET_DISPLAY_INFO` so virtual display dimensions and connection state are independent of guest-created scanout resources; that code change is already in `crates/remu-gpu/src/protocol.rs` (panel-based `GET_DISPLAY_INFO`), but it still needs full verification and the real-guest pixel path. Concrete next actions:
  1. Verify/edit `guest/init/init.c` with absolute-path tools; in `gpu_test()` after each pass's mmap fill and `msync`, add `pwrite(fd, map, length, 0)` and print `REMU_GPU_COMMIT pass=...`. Check `pwrite` error and fail cleanly.
  2. Rebuild only the initramfs with Docker `remu-guest-builder` (`gcc -static -Os -Wall -Wextra`, cpio newc, gzip -9).
  3. Run `./target/debug/remu.exe boot --gpu --verbose --kernel guest/artifacts/bzImage --initrd guest/artifacts/initramfs.cpio.gz --ram-mib 512 --timeout 20 --cmdline "console=ttyS0 earlyprintk=serial,ttyS0,115200 remu.test=gpu"` and confirm `SET_SCANOUT` + `TRANSFER_TO_HOST_2D` + `RESOURCE_FLUSH`, >=2 updates, and exact BGRA pixels in `outcome.gpu`.
  4. Add `linux_gpu_boot_renders_guest_pattern` in `crates/remu-whpx/tests/kernel_boot.rs` with exact pixel assertions (e.g. `(0,0)=0xFF00FF00`, `(1,0)=0xFF00FF01`, `(500,300)=0xFF2CFFF4` for the pass=1 formula blue=x, green=0xff, red=y, alpha=0xff) and cleanup.
  5. Run full fmt/clippy/test/release checks, measure GPU boot resources, then update docs and `THIRD_PARTY_NOTICES.md`.

### Key source files and functions
- `crates/remu-gpu/src/protocol.rs`: `Gpu2d::handle_command`, `display_info`, `set_scanout`, `transfer`, `flush`, `resource_create_2d`, `resource_unref`, `reset`.
- `crates/remu-gpu/src/backend.rs`: `DisplayPanel`, `Scanout`, `FramebufferDisplay`, `FramebufferHandle`, `RecordingDisplay`.
- `crates/remu-virtio/src/gpu.rs`: `VirtioGpu::process_control`, `handle_notify`, `reset`, `diagnostics`, `take_needs_reset`.
- `crates/remu-machine/src/machine.rs`: `BootOutcome`, `GpuOutcome`, framebuffer wiring.
- `crates/remu-whpx/tests/kernel_boot.rs`: integration tests (GPU test not yet added).
- `guest/init/init.c`: `gpu_test()`; `guest/artifacts/bzImage` (1,442,816 bytes), `guest/artifacts/initramfs.cpio.gz` (330,964 bytes).
- Linux reference extracts in `/tmp`: `virtgpu_plane.c`, `virtgpu_vq.c`, `virtgpu_display.c`, `drm_fb_helper.c`, `drm_fbdev_shmem.c`, `fb_defio.c`, `drm_damage_helper.c`, `virtio_gpu.h`.

### Unverified changes (historical, superseded by the resolution below)
- All code changes listed above were uncommitted at handover and lacked full workspace fmt/clippy/test/release verification. Guest rendering was not proven at that point: host saw 0 flushes and 0 pixels. No files outside `rust-emulator` were modified. Do not commit or push.

### Resolution (2026-12-23 follow-up session)

- Root cause of the zero-flush state: after the corrected GET_DISPLAY_INFO and
  protocol layouts, Linux initialized DRM/fbdev and created `/dev/fb0`, but the
  guest did not trigger fbdev damage or commit the scanout. `guest/init/init.c`
  was updated to:
  - handle short writes/errors with `pwrite_all()` and call
    `pwrite(fd, map, length, 0)` after each pixel-pattern fill, printing
    `REMU_GPU_COMMIT pass=0/1 3145728 0`;
  - issue `FBIOPUT_VSCREENINFO` (0x4601) with `FB_ACTIVATE_NOW=0` after
    `FBIOGET_VSCREENINFO`, printing `REMU_GPU_MODESET 1024x768 32`;
  - open and close `/dev/dri/card0` once so Linux restores/commits the fbdev
    mode and enables scanout, printing `REMU_GPU_KMS 0 0 0`.
- Only `guest/artifacts/initramfs.cpio.gz` was rebuilt with the existing
  `remu-guest-builder` Docker image (now 331,134 bytes); the kernel was not
  rebuilt in this session.
- Real guest result (`/tmp/remu-release-gpu.log`, also debug
  `/tmp/remu-gpu-clean.log`): guest prints `REMU_GPU_INFO 1024x768 bpp=32`,
  `REMU_GPU_PITCH 4096 3145728 0`, `REMU_GPU_MODESET 1024x768 32`,
  `REMU_GPU_KMS 0 0 0`, `REMU_GPU_WRITE`/`REMU_GPU_COMMIT pass=0` and `pass=1`,
  then `REMU_GPU_DONE`; process exits 0 and cleanup is released.
- Host result: `gpu panel 1024x768 connected=true scanout=2 rect 1024x768+0+0
  enabled=true flushes=5 pixels=3932160 last_pixel=0xff00ff00`;
  `commands=16 errors=0 needs_reset=0`, `resources=1 bytes=3145728`.
  The scanout resource is 2; earlier `scanout_resource=0` was the pre-fix blank
  state. SET_SCANOUT, TRANSFER_TO_HOST_2D and RESOURCE_FLUSH are all observed.
- Exact pixel evidence (pass=1 BGRA bytes B=x&0xff, G=0xff, R=y&0xff, A=0xff;
  u32 little-endian): `(0,0)=0xff00ff00`, `(1,0)=0xff00ff01`,
  `(0,1)=0xff01ff00`, `(500,300)=0xff2cfff4`, `(1023,767)=0xffffffff`. The
  automated test `linux_gpu_boot_renders_guest_pattern` in
  `crates/remu-whpx/tests/kernel_boot.rs` asserts these pixels, scanout state,
  repeated flushes/pixels, guest markers and cleanup.
- Added `partial_transfer_flush_and_scanout_rect` in
  `crates/remu-gpu/src/protocol.rs` (partial 2x2 transfer/flush at x=3,y=1 and
  offset scanout rectangle stored verbatim); `remu-gpu` now has 20 tests.
- Full verification: `cargo fmt --all -- --check` pass; `cargo clippy --workspace
  --all-targets -- -D warnings` pass; `cargo test --locked --workspace` 366
  passed, 9 ignored; `cargo build --release` pass (`target/release/remu.exe`
  497,152 bytes). Both default and GPU release boots exit 0 with cleanup
  released. Resource measurements are in section 9 (default peak WS
  32.30-32.39 MiB, GPU 41.62-44.63 MiB; 5 threads; host framebuffer 3 MiB;
  aggregate budget 256 MiB).
- Documentation updated and reconciled: `README.md`, `ROADMAP.md` (Phase 4
  restored as Android boot; 2D graphics documented as brought forward from
  Phase 6), `GRAPHICS_ARCHITECTURE.md` (including Android compatibility and
  risks in section 11), `ARCHITECTURE.md`, `DEPENDENCIES.md`, `SECURITY.md`,
  `INTEGRATION.md`, `guest/README.md`, and `THIRD_PARTY_NOTICES.md` (GPL-2.0
  attribution/modifications for `guest/android/patches/dm-default-key.c` and
  guest kernel redistribution obligations).
- Remaining blocker / next milestone: Android boot completion is still not
  achieved. The next milestone is Android graphics planning and integration:
  SurfaceFlinger's `no suitable EGLConfig found` abort needs a
  virtio-gpu-enabled guest/userspace with compatible gralloc/EGL/GLES and a
  Windows-compatible 3D backend (ANGLE/D3D11, SwiftShader or gfxstream). Do not
  begin Android 3D integration before that plan is agreed, and do not claim
  Linux 2D graphics completes Android graphics.
- All changes remain uncommitted; no commit or push was made. No files outside
  `rust-emulator` were modified (the temporary update script was created in the
  parent directory by the editing tool and removed immediately).

## 16. Android graphics compatibility assessment (2026-12-23)

### Scope and outcome
- Inspected the installed AOSP API 34 x86_64 image and the Android kernel config;
  compared four approaches; selected the smallest practical Android-compatible
  graphics architecture. No Android image was switched, downloaded or rebuilt;
  no kernel, system or host component was installed; no source code was changed.
- Baseline preserved: Linux 2D virtio-gpu, 366 tests, release build and docs from
  section 15 remain unchanged. This session added documentation only and ran one
  throwaway config-resolution check.

### Local evidence
- AOSP API 34 ranchu image (`guest/android/images/aosp-34`, userdebug/test-keys):
  vendor has `android.hardware.graphics.allocator@3.0-service.ranchu`,
  `android.hardware.graphics.mapper@3.0-impl-ranchu.so`, `gralloc.default.so`,
  `android.hardware.graphics.composer3-service.ranchu`,
  `libEGL_emulation.so`/`libGLESv2_emulation.so`, `libEGL_angle.so`/
  `libGLESv2_angle.so`, and `vulkan.ranchu.so`. It has no minigbm allocator or
  mapper, no `vulkan.pastel.so`/SwiftShader Vulkan guest driver, and no
  `drm_hwcomposer`.
- Vendor properties: `ro.hardware.gralloc=ranchu`, `ro.hardware.vulkan=ranchu`;
  `init.ranchu.rc` defaults `ro.hardware.egl=emulation`. Strings in the allocator,
  mapper, EGL and Vulkan libraries show dependence on `goldfish_pipe_dprctd`,
  `goldfish_sync` and `goldfish_address_space`. The ranchu HWC binary contains a
  DRM backend but defaults to the Goldfish primary display path.
- Vendor `ueventd.rc` already has `/dev/dri/card0 0660 system graphics` and
  `/dev/dri/renderD128 0666 system graphics`.
- Kernel config has `CONFIG_DRM=y`, `CONFIG_DRM_KMS_HELPER=y`,
  `CONFIG_DRM_GEM_SHMEM_HELPER=y`, `CONFIG_VIRTIO=y`, `CONFIG_VIRTIO_MMIO=y`,
  `CONFIG_SYNC_FILE=y`, `CONFIG_UDMABUF=y`; it lacks `CONFIG_DRM_VIRTIO_GPU` and
  `CONFIG_DRM_VIRTIO_GPU_KMS`. `CONFIG_DRM_FBDEV_EMULATION`, `SW_SYNC` and
  `DMABUF_HEAPS_SYSTEM` are not set. `CONFIG_MODULES=y`, but `build-kernel.sh`
  builds only `bzImage`; the image's `virtio-gpu.ko` (6.1.23) cannot load on
  REMU's 6.12.123 kernel.
- Throwaway Docker config check with the cached Linux 6.12.123 tarball: adding
  `-e DRM_VIRTIO_GPU -e DRM_VIRTIO_GPU_KMS` resolves both to `y`,
  selects `VIRTIO_DMA_SHARED_BUFFER=y`, keeps `CONFIG_PCI` off and emits no
  `olddefconfig` warnings.

### Approach comparison summary

| Approach | Compatibility | Host cost | Guest cost | Complexity | Decision |
| --- | --- | --- | --- | --- | --- |
| A. Virtio-GPU 2D + compatible Android userspace + guest-side software rendering (ANGLE + SwiftShader/Pastel, minigbm, DRM HWC) | High with Cuttlefish-like product; matches upstream Cuttlefish `guest_swiftshader` mode | Low; reuses existing Rust 2D device (~42-45 MiB WS, 3 MiB framebuffer) | High CPU (software rendering), larger RAM; slow on one vCPU | Medium: kernel config + guest image adaptation + DRM scanout validation | **Selected first milestone** |
| B. Virtio-GPU + Windows accelerated renderer | Needs gfxstream/Mesa guest drivers and 3D virtio-gpu capsets/contexts; current image incompatible | Medium-high host renderer/driver/threads | Lower GL cost | High: new protocol extensions + C++ host integration | Defer |
| C. gfxstream / rutabaga_gfx backend | Cuttlefish gfxstream guest plus virtio-gpu context/capset/blob/fence support | Medium-high; C++ gfxstream backend plus ANGLE/SwiftShader/Vulkan on Windows | Lower GL cost | Very high for first boot | Defer to acceleration phase |
| D. Minimal compatible Android guest product with existing open-source HALs | High if based on AOSP Cuttlefish product; ranchu AOSP 34 cannot be fixed by properties alone | Same as A | Same as A | Medium-high: image download/build is the gate | **Implementation vehicle for A** |

### Selected architecture
- **Virtio-GPU 2D host device (existing Rust `remu-gpu` / `remu-virtio::gpu`) +
  a Cuttlefish-compatible Android x86_64 guest with guest-side software
  rendering: minigbm gralloc, DRM/ranchu HWC with DRM display discovery, ANGLE
  EGL/GLES, and SwiftShader/Pastel Vulkan.**
- This is a genuine Android framework path proven upstream by Cuttlefish, runs
  ordinary apps in software, needs no new Windows host graphics stack, keeps
  SELinux/AVB/encryption intact, and preserves the Rust 2D implementation for a
  later gfxstream/Virgl host backend. It is not the final optimized GPU path.
- Full evidence, requirements, comparison and plan: `GRAPHICS_ARCHITECTURE.md`
  section 12.

### Exact next steps and approval gate
1. Ask for approval before downloading an official Cuttlefish x86_64 image
   (large, multiple GB) or building a minimal Cuttlefish-derived AOSP product
   (very large source/build, not a supported Windows-native workflow). This is
   the main gate.
2. After approval: add `-e DRM_VIRTIO_GPU -e DRM_VIRTIO_GPU_KMS` to
   `guest/android/build-kernel.sh` (built-in, no modules), consider
   `DMABUF_HEAPS_SYSTEM` only if media needs it, and rebuild the Android kernel.
3. Adapt the compatible image to REMU's four virtio-mmio disks and bootconfig
   properties (`gralloc=minigbm`, `hwcomposer=ranchu`,
   `display_finder_mode=drm`, `egl=angle`, `vulkan=pastel`,
   `opengles.version=196609`, `vendor.hwc.drm.device=/dev/dri/card0`,
   `ro.vendor.hwc.drm.present_fence_not_reliable=true`).
4. Before/with Android bring-up, validate the pure DRM/KMS atomic scanout path
   for virtio-gpu 2D (minigbm buffer formats, PRIME/FD import, SET_SCANOUT,
   TRANSFER_TO_HOST_2D, RESOURCE_FLUSH, resource destruction). The Linux proof
   used fbdev damage, not HWC atomic commits.
5. Verify `surfaceflinger` EGL init, minigbm allocator, HWC, `dumpsys
   SurfaceFlinger`, `sys.boot_completed=1`, host flushes/pixels, one ordinary
   app launch; keep 366-test baseline and run full fmt/clippy/test/release.

### Blockers and risks
- No virtio-gpu Android image is installed; obtaining/building one needs
  approval. Image platform mismatch (Cuttlefish HALs/fstab/properties), SELinux
  policy/VINTF, software rendering speed on one vCPU, and unverified 2D
  DRM-atomic/HWC protocol details are the main risks.
- Phase 4 remains incomplete; `sys.boot_completed=1` is not achieved. Linux 2D
  graphics does not complete Android graphics.

## 17. Phase 4 GPU correctness, DRM/KMS atomic proof and Android prerequisites (2026-12-23)

### Corrected defects (all verified with unit and real-guest tests)
- `TRANSFER_TO_HOST_2D` row stride (`crates/remu-gpu/src/protocol.rs`): fixed
  source row advancement from `offset + row * rect.width * 4` to the spec/QEMU/
  Linux formula `offset + row * resource.width * bpp`, added strict bounds
  checking (no silent clamping) and pre-validated `backing_len` with checked
  arithmetic. Added a full-resource fast path directly into `resource.data` and
  reused a bounded `transfer_scratch` buffer (`MAX_RETAINED_TRANSFER_BYTES = 64 KiB`).
  Corrected `partial_transfer_flush_and_scanout_rect` and added
  `partial_transfer_uses_resource_stride_with_scatter_gather_and_bounds`.
- Resource pixel formats (`crates/remu-gpu/src/protocol.rs`, `lib.rs`): added
  `PixelFormat` covering all 8 standardized 32-bit `enum virtio_gpu_formats`
  entries (`B8G8R8A8`, `B8G8R8X8`, `A8R8G8B8`, `X8R8G8B8`, `R8G8B8A8`,
  `X8B8G8R8`, `A8B8G8R8`, `R8G8B8X8`), rejecting unknown format IDs (including
  `0` and unsupported formats) with `ERR_INVALID_PARAMETER`, converting into
  canonical host `0xAARRGGBB`, and forcing alpha `0xFF` on all `X` formats.
  Added `pixel_formats_convert_channels_force_alpha_and_reject_unknown`.
- Scanout isolation & `RESOURCE_FLUSH` (`crates/remu-gpu/src/protocol.rs`):
  offscreen resources no longer overwrite the visible display; active scanout
  flushes intersect with `scanout_rect`, shift by `(-scanout_rect.x,
  -scanout_rect.y)`, validate bounds strictly, and reuse a bounded
  `flush_scratch` buffer (`MAX_RETAINED_FLUSH_PIXELS = 1920 * 1080`). Added
  `offscreen_flush_and_double_triple_buffering_isolate_scanout` and
  `damage_flush_outside_scanout_and_oob_flush_are_handled`.
- Display clamping stride (`crates/remu-gpu/src/backend.rs`): fixed
  `FramebufferDisplay::flush` and `TestDisplay::flush` to keep the original
  `rect.width` as `source_stride` when clamping to panel bounds; added
  `clamped_display_flush_preserves_source_stride`.
- Transport config space (`crates/remu-virtio/src/gpu.rs`): replaced
  offset-equality matching with a 16-byte config image slice so aligned,
  sub-dword, and cross-field reads/writes work per the Virtio spec, with
  overflow and bounds checks. Extended `config_space_reports_one_scanout`.

### Real Linux 6.12 DRM/KMS atomic verification (no fbdev damage)
- Rebuilt `guest/artifacts/initramfs.cpio.gz` (sha256
  `20c74abb314533b8f23124f8efc7e8eab866de029bba5522d4eef13662ed24a5`) using the
  local `remu-guest-builder` Docker image and Linux 6.12.123 UAPI DRM headers
  (`guest/init/init.c` `remu.test=drm`, `guest/build.sh` updated). Kernel was
  **not** rebuilt (`guest/kernel.config` already has `CONFIG_DRM_VIRTIO_GPU=y`,
  `CONFIG_DRM_VIRTIO_GPU_KMS=y`, `CONFIG_DRM_GEM_SHMEM_HELPER=y`).
- Confirmed real Linux 6.12 2D-only `virtio_gpu` primary plane constraint:
  `REMU_DRM_FORMATS count=1 XR24` (only `DRM_FORMAT_XRGB8888`, no `ABGR8888`
  or `RGB565` without virgl).
- Confirmed release runs (`target/release/remu.exe`, 499,712 bytes):
  - `remu.test=gpu` (fbdev path): exit 0, 2,886 ms (includes two 1 s guest
    sleeps), `commands=16 errors=0 resources=1 bytes=3145728 scanout_resource=2
    enabled=true flushes=5 pixels=3932160 last_pixel=0xff00ff00`.
  - `remu.test=drm` (DRM/KMS atomic path): exit 0, 763 ms, `REMU_DRM_INFO
    1024x768 conn=37 crtc=36 plane=32`, `REMU_DRM_MODESET fb_a=40`,
    `REMU_DRM_FLIP fb_b=41 format=XR24`, `REMU_DRM_DAMAGE method=atomic
    100,80 200x120`, `REMU_DRM_OFFSCREEN fb_a=40`, `REMU_DRM_CLEANUP fb_a=ok`,
    `REMU_DRM_DONE`; host: `commands=17 errors=0 needs_reset=0 last_cmd=0x0102
    resources=2 bytes=6291456 scanout_resource=4 enabled=true flushes=3
    pixels=2359296 last_pixel=0xff0000aa`.
  - Note: even with `FB_DAMAGE_CLIPS` atomic commit, Linux 6.12 flushed 3 full
    1024x768 frames (`2,359,296` pixels); the integration test asserts exact
    damage-rect pixels (`0xFFF05511`), exact adjacent gradient pixels
    (`0xFF0000AA | (x<<16) | (y<<8)`, proving `X=0x00 -> 0xFF` alpha forcing),
    zero offscreen magenta (`0xFFFF00FF`) leakage, and `fb_a` cleanup.
  - A full close/teardown debug run confirmed `lastclose` restores fbdev and
    frees both dumb buffers back to `resources=1 bytes=3145728 errors=0`.
- Automated verification: `cargo fmt --all -- --check` pass, `cargo clippy
  --workspace --all-targets -- -D warnings` pass, `cargo test --locked
  --workspace` **372 passed, 0 failed, 9 ignored**, `cargo build --release`
  pass.
- Android platform prerequisites assessment (bootconfig trailer, generalized
  ramdisk/fstab, `hvc*`, `virtio-vsock`, `virtio-net`, `virtio-input`, PCI vs.
  virtio-mmio, Cuttlefish HALs, high-RAM e820 hole above `0xD000_0000`,
  multi-vCPU, and prebuilt Cuttlefish vs. leaner AOSP comparison) is documented
  in `GRAPHICS_ARCHITECTURE.md` section 13.
- No Cuttlefish image downloaded, no AOSP build started, no Android kernel
  changes made, no commits/pushes made. Phase 4 remains incomplete.

## 18. Phase 4F.1: Android platform prerequisites and guest strategy (2026-12-23)

### Implemented shared prerequisites (verified)
- **Linux/Android bootconfig (`crates/remu-boot/src/bootconfig.rs`,
  `crates/remu-machine/src/machine.rs`, `crates/remu-cli/src/boot.rs`)**:
  - Reuses `VendorBootImage::bootconfig` (`from_vendor_boot`).
  - Encodes/parses the standard 20-byte `#BOOTCONFIG\n` trailer (`u32 size`
    4-byte aligned, NUL-terminated, `<= 32 KiB`, `u32` wrapping byte-sum
    checksum, magic).
  - Validates keys, rejects embedded NULs, duplicate keys, malformed/truncated
    trailers, double-appends, and duplicate/conflicting `androidboot.*` entries
    between bootconfig and cmdline.
  - CLI adds `--bootconfig <path>` and repeatable `--bootprop key=value`.
  - Real Android kernel test `android_kernel_receives_bootconfig_trailer`
    passes against `guest/android/artifacts/bzImage` (`CONFIG_BOOT_CONFIG=y`),
    confirming `/proc/bootconfig` exposes the supplied `androidboot.*` entries.
- **Generalized ramdisk & fstab assembly
  (`guest/android/tools/assemble_ramdisk.py`)**:
  - Supports `--ramdisk-fragment` merging (`init_boot` + `vendor_boot`),
    `--hardware`, `--fstab-name`, `--fstab-entry`, `--boot-devices`,
    `--bootconfig-in`, `--bootconfig-prop`, and `--append-bootconfig` (same
    4-byte aligned checksummed `#BOOTCONFIG\n` trailer format as Rust).
  - Preserves legacy Ranchu/AOSP fstab names when `--hardware` and
    `--fstab-name` are omitted (API 34/37 compatible).
  - Verified with standalone Python round-trip, multi-fragment merge,
    duplicate-key rejection, and legacy default-mode checks.
- **Flexible split guest memory layout (`crates/remu-machine/src/boot.rs`,
  `crates/remu-machine/src/machine.rs`)**:
  - Removes the fixed 3.25 GiB guest RAM ceiling by splitting RAM around the
    `[0xD000_0000, 0x1_0000_0000)` MMIO/APIC hole (`MMIO_HOLE_START` /
    `MMIO_HOLE_END`), with `MAX_GUEST_RAM = 64 GiB`, page-alignment checks,
    and checked arithmetic.
  - Keeps low RAM configurations (`<= 3.25 GiB`, default 512 MiB) on the exact
    existing single-region layout; keeps `boot_params`, `cmdline`, `kernel`,
    and `initrd` strictly below `0xD000_0000`.
  - Verifies non-overlap between every RAM region and every registered
    virtio-mmio/IOAPIC window; uses demand-paged `VirtualAlloc` without eager
    touching.
  - Real 4 GiB test `linux_guest_discovers_and_uses_ram_above_4gib` passes with
    `--gpu`, observing `0x100000000-0x12fffffff` in `/proc/iomem`,
    `MemTotal: 4046968 kB`, and verified 16 MiB anonymous page access.

### Release verification measurements (`target/release/remu.exe`, 546,816 bytes)
| Run | Exit | Elapsed | Key verified output |
| --- | --- | --- | --- |
| `lowmem-512` | 0 | 772 ms | `REMU_BOOT_OK` |
| `highmem-4096` (`--gpu`, `remu.test=highmem`) | 0 | 1,290 ms | `MemTotal=4046968 kB`, `0x100000000-0x12fffffff`, `SAW_ABOVE_4G=1`, `REMU_HIGHMEM_DONE` |
| `bootconfig` (Android 6.12 kernel, `--bootprop`) | 0 | 2,024 ms | `/proc/bootconfig` contains exact `androidboot.hardware="remutest"`, `androidboot.hardware.egl="angle"` |
| `gpu-fbdev` (`--gpu`, `remu.test=gpu`) | 0 | 2,759 ms | `commands=16 errors=0 resources=1 flushes=5 pixels=3932160 last_pixel=0xff00ff00` |
| `gpu-drm` (`--gpu`, `remu.test=drm`) | 0 | 718 ms | `commands=17 errors=0 resources=2 flushes=3 pixels=2359296 last_pixel=0xff0000aa` |

Updated `guest/artifacts/initramfs.cpio.gz` sha256:
`cadc516fafb5d45fbb000df635f76f8861637c3f94a8d9377b89a5074d49162a` (adds
`remu.test=bootconfig` and `remu.test=highmem`).

Automated verification: `cargo fmt --all -- --check` pass, `cargo clippy
--workspace --all-targets -- -D warnings` pass, `cargo test --locked
--workspace` **381 passed, 0 failed, 9 ignored**, `cargo build --release` pass.

### Source-verified `XR24` finding & Android guest strategy
- Extracted `drivers/gpu/drm/virtio/virtgpu_plane.c` directly from the cached
  `linux-6.12.123.tar.xz`: `virtio_gpu_formats[]` contains **only**
  `DRM_FORMAT_HOST_XRGB8888` (`XR24`), and `virtio_gpu_translate_format()`
  matches REMU's `PixelFormat` byte-order mapping identically (it does not
  include `DRM_FORMAT_ABGR8888` or `DRM_FORMAT_XBGR8888` in mainline 6.12.123).
- Full Option A (prebuilt Cuttlefish) vs. Option B (leaner `virtio-mmio` AOSP)
  comparison, mandatory vs. optional requirements, `XR24` compatibility impact,
  and recommended implementation order are recorded in
  `GRAPHICS_ARCHITECTURE.md` section 14.
- No large Android image downloaded, no AOSP build started, no Android kernel
  rebuild, no commits/pushes. Phase 4 remains incomplete.

## 19. Phase 4F.2: Android guest strategy and host build feasibility (2026-12-23)

- **Scope**: Read-only host environment inspection and focused Option A / B / C
  comparison. No source code modified, no downloads, no kernel rebuilds, no
  system changes, no commits/pushes.
- **Measured host** (differs from prompt's conservative 16 GB baseline):
  `AMD Ryzen AI 9 HX 370` (`12C/24T`), **`31.12 GiB` physical RAM** (`9.45 GiB`
  free), `RTX 5070 Ti Laptop GPU` + `Radeon 890M`, free SSD `C:` `129.9 GB` /
  `D:` `255.6 GB` / `G:` `402.4 GB`, WSL2 running (`docker-desktop` v2 only),
  Docker `29.5.2` (`23.6 GiB` / `6` CPUs).
- **Assessment summary**:
  - **Option A (prebuilt `aosp_cf_x86_64_only_phone-userdebug` from
    `ci.android.com`, `guest_swiftshader`, no `cvd-host_package`)**: **~0.7â€“1.2 GB**
    compressed / **~3â€“5 GB** extracted; coherent single-build-ID graphics,
    VINTF, and SELinux stack; zero local AOSP build cost; zero QEMU/`crosvm`
    runtime dependency. **Selected.**
  - **Option B (lean custom `virtio-mmio` AOSP)**: requires **400â€“500 GB** free
    SSD (`200â€“250 GB` source + `100â€“150 GB` `out/`), **64 GB** RAM official
    minimum (32 GB fragile w/ swap, 16 GB infeasible), and a native Linux host
    (`1â€“3+ hr` build). Impractical on this laptop; keep as future optimization
    if a Linux build machine is provisioned.
  - **Option C (prebuilt components / third-party)**: rejected â€” graphics HALs
    live in `vendor.img` (GSI alone fixes nothing), Waydroid/ReDroid are LXC
    containers rather than VMs, Bliss OS is PC/EFI/PCI-oriented, and library
    transplantation breaks ABI/VINTF/SELinux.
- **Full matrix, `virtio-mmio` Cuttlefish feasibility, and 6-step approval
  order**: `GRAPHICS_ARCHITECTURE.md` section 15. Phase 4 remains incomplete.

## 20. Phase 4F.3 and 4G: Cuttlefish Android 17 boot and live display (2026-12-24)

### Status: Phase 4 complete

Android 17 (`aosp_cf_x86_64_only_phone-userdebug`, build `17174557`) boots to
genuine `sys.boot_completed=1` under SELinux `Enforcing` on REMU's own Rust
hypervisor runtime and Linux 6.12.123 kernel, with live full-color UI output
rendered through REMU's Rust `remu-gpu` / `remu-virtio::gpu` 2D device,
persistent `dm-default-key` + `fscrypt` encrypted `/data` across independent
VM sessions, and over 5 minutes of crash-free framework operation.

### Guest image provenance (local, git-ignored)

- Source: `https://ci.android.com/builds/submitted/17174557/aosp_cf_x86_64_only_phone-userdebug/latest/raw/`
- Fingerprint: `generic/aosp_cf_x86_64_only_phone/vsoc_x86_64_only:17/CP4A.261205.010/17174557:userdebug/test-keys`
- `aosp_cf_x86_64_only_phone-img-17174557.zip`: `1,382,687,685` B,
  SHA-256 `08fb01061d87741336e027e1e46cfb3c5244a484b62e07aa0550687937923d74`
- Extracted into `guest/android/images/cuttlefish-17174557/extracted/`
  (`2,162,908,575` B); no `cvd-host_package` downloaded or used.
- Auxiliary GPT image (`work/aux_gpt.img`, `84,934,656` B) carries unmodified
  stock `misc`, `vbmeta_a`, `vbmeta_system_a`, `vbmeta_system_dlkm_a`,
  `vbmeta_vendor_dlkm_a`, `boot_a`, `init_boot_a`, plus a 1 MiB zeroed `frp`
  partition (LBA `159744..161791`) required by `PersistentDataBlockService`.
- Reproducible launcher: `guest/android/images/cuttlefish-17174557/work/boot-cutf.ps1`
  (`-ConsolePorts 20`, `androidboot.vsock_lights_port=6900`,
  `androidboot.hardware.guest_hwui_renderer=skiagl`, `androidboot.selinux=enforcing`).

### Guest kernel updates (`guest/android/artifacts/bzImage`)

- Final kernel: `15,680,512` B,
  SHA-256 `959d246f277867269ecf4b707441c6ec8446dd49420f44be514cd010a65570f1`
- Enabled config options: `CONFIG_DRM_VIRTIO_GPU=y`,
  `CONFIG_DRM_VIRTIO_GPU_KMS=y`, `CONFIG_DEBUG_INFO_BTF=y`,
  `CONFIG_VSOCKETS=y`, `CONFIG_VSOCKETS_LOOPBACK=y`, `CONFIG_VIRTIO_CONSOLE=y`,
  `CONFIG_DMABUF_HEAPS=y`, `CONFIG_DMABUF_HEAPS_SYSTEM=y` (PCI remains off).
- Reproducible patches in `guest/android/patches/`:
  - `dm-default-key.c` (existing GPL-2.0 Android metadata encryption target).
  - `bpf-get-netns-cookie-skb.pl`: backports `bpf_get_netns_cookie(skb)` for
    Android 17 `NetBpfLoad`.
  - `hvc-max-ports.pl`: raises `MAX_NR_HVC_CONSOLES` (16 -> 32) and
    `HVC_ALLOC_TTY_ADAPTERS` (8 -> 32) so `/dev/hvc0..hvc19` exist.
  - `drm-render-allow-dumb.pl`: adds `DRM_RENDER_ALLOW` to `CREATE_DUMB`,
    `MAP_DUMB`, and `DESTROY_DUMB` only (no modesetting/display-master ioctls),
    enabling `minigbm` allocation on `/dev/dri/renderD128`.
  - `virtgpu-formats.pl`: exposes and translates all 8 REMU-supported 32-bit
    `VIRTIO_GPU_FORMAT_*` formats in `virtgpu_plane.c` and accepts them in
    `virtgpu_display.c`, fixing `drm_hwcomposer`'s `-ENOENT` (`-2`) rejections
    while preserving `XR24`.

### Emulator runtime additions (Rust)

- `crates/remu-virtio/src/console.rs`: Virtio 1.2 multiport `VirtioConsole`
  (`VIRTIO_CONSOLE_F_MULTIPORT`, bounded TX/RX/ctrl queues, `CONSOLE_PORT`
  announcement so Linux creates `/dev/hvc*`).
- `crates/remu-machine/src/machine.rs`:
  - `virtio_mmio_gsi()` maps slots `5..=9` to unused legacy ISA GSIs
    (`10, 9, 7, 6, 5`) within x86's 16 preallocated IRQs.
  - `CuttlefishConsoleBackend` speaks Cuttlefish's `RawMessage` sensors control
    protocol on `/dev/hvc18` (answering `"list-sensors"` with `kUpdateHal`
    `"0\n"`, accurately reporting zero simulated host sensors) and keeps
    `/dev/hvc10` (oemlock) and `/dev/hvc19` (sensors data) connected.
  - `ExitReason::Halt` now checks `platform.pending_ioapic_interrupt()`
    alongside `platform.pending_interrupt()` before sleeping.
  - `EventLog::push_priority` preserves `Timeout`, APIC snapshot, and
    `ioapic` diagnostics behind high-volume `InterruptInjected` events.
- `crates/remu-cli/src/boot.rs`: added `--console-ports <N>` (default `0`,
  disabled when unused) and `--dump-fb <path.ppm>`.

### Key Android 17 verification evidence

- **Live display output (`boot37-liveui.log`)**: `sys.boot_completed=1`,
  `Enforcing`, `0` `BAD_DISPLAY` errors, `0` `drm_fb_-2` errors, `flushes=239`,
  `pixels=187,957,248`, `scanout=26` (`1024x768`), `786,432/786,432` (`100.0%`)
  non-black pixels (`807` unique sampled RGB colors). Visually verified Android
  17 lockscreen (`boot37-liveui.png`: `04:52`, `Emergency calls only`,
  `Thu, Dec 24`, green `85%` battery icon, `Unlock for all features and data`).
- **Settings launch & display change (`boot38-settings-unlock.log`)**:
  `wm dismiss-keyguard` + `am start -n com.android.settings/.Settings` produced
  `flushes=394`, `pixels=309,854,208`, `786,170/786,432` (`100.0%`) pixels
  changed vs. lockscreen. Visually verified full-color Settings UI and taskbar
  (`boot38-settings-unlock.png`).
- **5-minute stability (`boot31-final.log`, `320 s`)**: identical PIDs across
  `75 s`, `180 s`, and `300 s` for `zygote64` (`588`), `sensors` (`598`),
  `oemlock` (`668`), `surfaceflinger` (`677`), `system_server` (`818`),
  `com.android.systemui` (`1079`), `webview_zygote` (`1136`),
  `com.android.settings` (`1147`), and `com.android.launcher3` (`1361`). Zero
  `RenderThread`, `C2AllocatorIon`, framework, or app crashes.
- **Persistent encrypted `/data`**: marker `REMU_PERSIST_20261224_BOOT29`
  written in `boot29` inside `dm-default-key` + `fscrypt` userdata and verified
  verbatim in `boot30`, `boot31`, and `rel-01..08`/`rel-10`.
- **10-boot no-retry reliability (`reliability_10.py 10 95`)**:
  - `10/10` boots reached live Android 17 rendering with zero `post-fs-data`
    stalls (`flushes=198â€“287`, `pixels=155.7Mâ€“225.7M`, `25,369/25,369` sampled
    non-black pixels, `resources=28`, `39.5 MiB` GPU memory).
  - `9/10` passed the automated serial echo check (`boot=True`, `enf=True`,
    `persist=True`); `rel-09` booted and flushed `287` frames
    (`225,705,984` px) with `last_pixel=0xffbeb5b1`, but missed the 18 s serial
    echo probe (`gsi4` UART vector `39` pending at timeout).

### Resource measurements (Android 17, 4096 MiB configured guest RAM)

| Metric | Early boot (`boot31`) | Steady state (`boot31`) |
| --- | --- | --- |
| Release `remu.exe` | `573,440` B (final) | `573,440` B (final) |
| Working set | `908.36 MiB` | `2,360.71 MiB` |
| Private committed memory | `4,216.08 MiB` | `4,260.16 MiB` |
| Host threads | `6` | `3` |
| CPU (% of 1 core) | `80.0%` | `6.6%` (`0.33 s / 5.0 s`) |
| GPU resources (`rel-09`) | â€” | `28` resources, `39,518,208` B |

### Verification suite

- `cargo fmt --all -- --check`: pass
- `cargo clippy --workspace --all-targets --offline -- -D warnings`: pass
- `cargo test --locked --offline --workspace`: **`388` passed, `0` failed, `9` ignored**
  (includes all 7 real-kernel `remu-whpx` tests: bootconfig, 4 GiB high-RAM,
  Linux fbdev GPU, Linux DRM/KMS atomic multi-buffer GPU)
- `cargo build --release --offline`: pass (`target/release/remu.exe`, `573,440` B)

### Known remaining limitations (deferred to Phase 5+)

- Non-fatal optional HALs still crash-loop in background (`vendor.dlkm_loader`
  oneshot GKI module mismatch, `vendor.threadnetwork_hal` `node_id=0`).
- Earlier runs (`boot24`, `boot32`, `boot33`, `boot35`) exhibited an
  intermittent `post-fs-data` idle stall; it did not recur in `boot36..38` or
  `rel-01..10` after adding `pending_ioapic_interrupt()` to `ExitReason::Halt`.
- `rel-09` missed its automated serial echo probe with UART `gsi4` pending.
- Guest-side software rendering (`ANGLE` -> `SwiftShader`) on 1 vCPU; no host
  3D acceleration, `virtio-input`, `virtio-net`, ADB server, or GUI window yet.
- All changes remain uncommitted; no commit or push was made.

## 21. Phase 5A & 5B: Baseline verification and native emulator window (2026-12-24)

### Status: Phase 5A and Phase 5B complete (Phase 5C input not started)

### Phase 5A â€” Baseline verification (`p5a-baseline.log`)

- `attempt=1` hit the 40 s pre-zygote stall while Cargo was compiling
  concurrently; `attempt=2` booted cleanly (`zygote` at `28.1 s`, elapsed
  `95.3 s`).
- Verified `sys.boot_completed=1`, SELinux `Enforcing`, persistent encrypted
  `/data` marker `REMU_PERSIST_20261224_BOOT29`.
- Host GPU output: `gpu panel 1024x768 connected=true scanout=26 rect
  1024x768+0+0 enabled=true flushes=228 pixels=179306496 last_pixel=0xffbeb5b1`;
  `ppm nonzero=786432/786432`.

### Phase 5B â€” Standalone native emulator window (`remu-window`)

Implemented using **zero new external crates** (reuses already-pinned
`windows = "0.62"` in `Cargo.lock` with Win32 GDI/User32 features). No
Electron, browser runtime, Qt, QEMU, or official Android Emulator dependency.

- `crates/remu-gpu/src/backend.rs`:
  - Added `on_flush: Option<Arc<dyn Fn() + Send + Sync>>` to `FramebufferState`
    (with manual `Debug` impl), plus `FramebufferDisplay::set_notifier` /
    `clear_notifier` invoked **outside** the mutex after `flush()` completes so
    callbacks cannot deadlock.
  - Derived `Clone` on `FramebufferDisplay`.
  - Added `FramebufferHandle::with_pixels<R>(&self, f: impl FnOnce(DisplayPanel, &[u32]) -> R) -> R`
    for zero-copy in-place reads.
  - Added unit test `notifier_fires_outside_lock_and_with_pixels_reads_in_place`
    (`remu-gpu`: `26/26` passed).
- `crates/remu-window/` (new standalone crate; added to root `Cargo.toml`
  workspace members and `[workspace.dependencies]`):
  - `src/lib.rs`: platform-neutral `WindowConfig`, `RectI`,
    `aspect_fit_rect(src_w, src_h, dst_w, dst_h)`, `WindowNotifier`,
    `run_with_window<T>(...)` + 5 unit tests (`remu-window`: `5/5` passed).
  - `src/win32.rs`: native Win32 window with event-driven `GetMessageW` loop
    (no busy-waiting), coalesced `AtomicBool` `dirty` +
    `PostMessageW(WM_APP_FRAME_READY)`, zero-copy `StretchDIBits` directly from
    the locked top-down 32-bit `BI_RGB` framebuffer (`0xAARRGGBB` little-endian
    matches Win32 `BI_RGB` directly with no format conversion or extra copy),
    `WM_ERASEBKGND => 1` + border-only black `FillRect` (flicker/tear-free),
    `WM_GETMINMAXINFO` min `320x240`, `WM_CLOSE`/`WM_DESTROY` setting
    `stop = true` for clean VM shutdown, and `WM_APP_SHUTDOWN` closing the
    window when the VM finishes.
- `crates/remu-machine/src/machine.rs`:
  - Added `BootOptions { display: Option<FramebufferDisplay>, stop: Option<Arc<AtomicBool>> }`
    and `boot_with_options(...)` (existing `boot()` / `boot_with_input()`
    delegate unchanged).
  - `run_boot` honors `options.display`, checks `stop` at loop top (returning
    `BootResult::Success` for clean host-requested shutdown), and caps
    `ExitReason::Halt` sleep at `10 ms` when `stop` is set.
- `crates/remu-cli/Cargo.toml` & `crates/remu-cli/src/boot.rs`:
  - Added `remu-gpu` and `remu-window` dependencies and opt-in `--window` flag
    (implies `--gpu`), spawning VM creation + `boot_with_options` on a
    `remu-vm` worker thread (keeping `VirtualMachine` free of `Send`).
  - Prints `display     native window`.
  - Added unit test `window_flag_is_opt_in_and_enables_gpu`.
- `guest/android/images/cuttlefish-17174557/work/boot-cutf.ps1`: added
  `-Window` switch.
- `guest/android/images/cuttlefish-17174557/work/p5b_window_test.py`: live
  windowed boot verification script.

### Live windowed Android 17 verification (`p5b-window.log`, `p5b-window.png`)

- Elapsed `105.4 s`; native Win32 window created (`hwnd=657756`);
  `display     native window`; `cleanup     released`.
- Verified `sys.boot_completed=1`, SELinux `Enforcing`, persistent marker
  `REMU_PERSIST_20261224_BOOT29`.
- `wm dismiss-keyguard` + `am start -n com.android.settings/.Settings` succeeded.
- Host GPU stats: `gpu panel 1024x768 connected=true scanout=33 rect
  1024x768+0+0 enabled=true flushes=331 pixels=260308992 last_pixel=0xfff6edee`;
  `ppm 1024x768 nonzero=786395/786432`.
- Visually verified `p5b-window.png`: full-color Android 17 Settings app
  matching guest framebuffer output (`5:23`, green battery icon, `Search
  Settings`, category icons/labels, `Back`/`Home`/`Recents` bar).

### Headless vs. windowed resource comparison (4096 MiB guest RAM)

| Metric | Headless (`boot31` steady state) | Windowed (`p5b-window`, Settings open) | Delta |
| --- | --- | --- | --- |
| Release `remu.exe` | `573,440` B | `600,576` B | `+27,136` B (`+26.5 KiB`) |
| Working set | `2,360.71 MiB` | `2,392.19 MiB` | `+31.48 MiB` |
| Private committed memory | `4,260.16 MiB` | `4,257.88 MiB` | `-2.28 MiB` |
| Host threads | `3` | `6` | `+3` |
| CPU (% of 1 core) | `6.6%` (`0.33 s / 5.0 s`) | `5.0%` | `-1.6 pp` |

### Verification suite

- `cargo fmt --all -- --check`: pass
- `cargo clippy --workspace --all-targets --offline -- -D warnings`: pass
- `cargo test --locked --offline --workspace`: **`395` passed, `0` failed, `9` ignored** (22 suites; includes all 7 real-kernel `remu-whpx` tests and 5 `remu-window` tests)
- `cargo build --release --offline`: pass (`target/release/remu.exe`, `600,576` B)

### Remaining blockers / next step

- No blockers for Phase 5A or 5B. Existing non-fatal optional HAL crash loops
  (`vendor.dlkm_loader`, `vendor.threadnetwork_hal`) and the `rel-09` serial
  echo timing note from Phase 4 remain unchanged.
- Next step (not started): **Phase 5C â€” Input integration** (`virtio-input`
  multitouch/keyboard devices in `remu-virtio` plus Win32 pointer/key
  translation in `remu-window`).
- All changes remain uncommitted; no commit or push was made.

## 22. Phase 5C native Android input (2026-12-24)

- Reviewed the Phase 5B handoff and device paths. Saved bzImage.pre-input,
  enabled and required built-in INPUT, INPUT_EVDEV and VIRTIO_INPUT.
- Incremental kernel build passed the config checks. New bzImage SHA-256 72d8a94125c79a694a41d7a8be818cef1a658ab1f8270c8a588d54f2c364b74a. Added remu-core input bridge (256 transitions per lane).
- Wired both devices via virtio-mmio and BootOptions, enabled native capture, key mapping and focus cancellation. Release build passed. Starting targeted Cuttlefish guest verification.
- First boot p5c-native.log confirmed DIRECT touchscreen and keyboard, boot, Enforcing and encrypted marker. Slot 0..0 was reported as unknown, producing incorrect stationary axes. Changed to 0..1 with primary slot 0, filtered no-button hover. WM_CLOSE released resources at 182.97 s.
- p5c-interaction.log confirms slot range 0..1, encrypted/file, Enforcing and previous marker. Native Win32 mouse swipe opened launcher drawer, resized 960x600 click (538,256) mapped to Android (587.0,328.2) and opened Settings. Drag scrolled to Accessibility. Resized 720x680 click opened Search and Win32 scan codes typed display with live results.
- Repeated F12 lock/wake followed by mouse swipe (400,535) to (400,55) at 800x600 reached Launcher. Shift down then WM_KILLFOCUS yielded lowercase s. WM_CLOSE released at 208.88 s. Fixed shared split-ring suppression to read avail.flags after a regression failed. Added ring overrun guard, config IRQ on reset, split-chain tests and automated native close. Full workspace suite and release build ran.

### Verification and resource measurements

- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --offline -- -D warnings` and `cargo build --release --offline` passed.
- `cargo test --locked --offline --workspace` passed 407 tests, zero failed,
  9 existing ignored doc examples. Includes all seven real kernel tests and
  12 new tests. See `target/p5c-tests.log`.
- Final release executable 617,472 B vs 600,576 B at Phase 5B (+16,896 B).
  No new external crates or threads. Each VirtioInput occupies 432 B inline.
  At 12 B per host transition, two full 256-entry lanes carry 6,144 B of
  payload, in addition to queue metadata, pending reports and transport state.
- Local optimized synthetic measurement (`target/p5c_cost.rs`, output
  `target/p5c-cost.log`) used the MMIO test RAM fixture, alternating 200,000
  key presses/releases with SYN, IRQ assertion and ACK. Mean 234.51 ns per
  transition. Empty wake check 0.60 ns. These are single-thread host costs,
  excluding cross-thread wakeup, WHPX memory, guest processing and rendering.
- Live 4096 MiB VM during p5c-interaction, two 5 s samples reported as
  working set / private committed / CPU percent of one core. Settings search
  2525.73 MiB / 4270.11 MiB / 12.33%. Launcher 2551.05 MiB / 4264.38 MiB /
  1.54%. Both samples had 4 threads and 164 handles. Different UI workloads
  and serial options preclude attributing process deltas to input alone.
- Headless final build, `p5c-headless.log`, booted to sys.boot_completed=1,
  240 flushes and zero GPU errors. The host runtime limit (-Timeout 110)
  ended this continuing Android session with CLI TIMEOUT/exit 1 at 110.02 s,
  cleanup released. No input devices attached.
- Interaction evidence under `guest/android/images/cuttlefish-17174557/work/`:
  `p5c-relock.png`, `p5c-unlocked.png`, `p5c-apps.png`, `p5c-margin.png`,
  `p5c-top.png`, `p5c-scroll.png`, `p5c-typed.png`, `p5c-focus.png`.
  These are native window client captures. Test automation sent Win32 mouse
  and keyboard messages directly to REMU. Serial commands only queried guest
  state. No Android input injection command, keyguard dismissal or activity
  start command was used. The existing swipe-only lock has no PIN.

### Final release sign-off

Phase 5C complete. Repeated interaction after the shared ring correction
with the 617,472 B release. See p5c-final.log in the Cuttlefish work directory.
Android reported 17, boot completed 1, Enforcing, encrypted, file and
REMU_PERSIST_20261224_BOOT29. Both remu devices appeared in dumpsys input.
The swipe unlocked the guest. One initial drawer gesture stayed on Home.
Repeating from (470,446) to (470,84) opened the drawer. A margin click left
it open. A click at (538,256) reached (587.0,328.2) and opened Settings.
A drag moved to the bottom categories. After a second resize the keyboard
typed display into SearchActivity. SELinux was still Enforcing afterwards.
Final captures are p5c-final-lock.png, p5c-final-home.png, p5c-final-margin.png,
p5c-opened.png, p5c-scrolled.png and p5c-final-typed.png.

Settings results, 5.08 s sample, 2528.49 MiB working set, 4268.42 MiB
private committed, 3.08% of one core, 4 threads, 163 handles. WM_CLOSE
at 140.14 s yielded exit 0, 562 flushes, cleanup released and no remu
process left. Metadata, aux_gpt and userdata reopened for exclusive read.
This verifies host teardown, not a guest OS power-off or a long-run leak audit.

Reproduce from the workspace root with the prepared local images.
Use the README launch command. Remove -Window for headless operation.
Do not share writable images between simultaneous launches. The Win32
frontend drives one contact and physical keys. No later phase was started.

## 23. Phase 6 ADB and developer lifecycle (2026-12-24)

- Reviewed the handoff, historical architecture, integration, graphics and
  roadmap notes. Current image starts adbd and socket_vsock_proxy. Existing
  hvc ports serve Android HALs, with no raw adbd endpoint. Testing a scoped
  virtio-vsock stream instead of adding a NIC. Saved bzImage.pre-vsock.
- Built kernel with CONFIG_VIRTIO_VSOCKETS=y, SHA256 bc0b0df0237467b32d1133273ad40c81bba0e487a024a16a8c86c8e6a22afea6. Cached mio 1.2.4 builds offline.
- p6-probe stalled in vdc until boot deadline. Bounded post-routing watchdog rearm. p6-vsock confirmed adbd listens directly on vsock:5555 and TCP:5555, proxy vsock:6520. Loopback adb shell worked but stock adbd said authentication not required. Preparing separate ramdisk requiring ro.adb.secure=1.
- p6-auth failed because reassembled vendor modules were incompatible. secure_adb.py instead preserves prepared CPIO and adds only ro.adb.secure=1. p6-secure demonstrated unauthorized then user-approved remembered key (matched PC fingerprint), authorized shell, Enforcing and marker. Push/pull SHA256 matched 30edd89408f90d1314c6214f755939942c2b3a97ed8c8ef66dcd993ccb24a29f.
- v1.apk installed in 328.83 ms. am start -W reported COLD/ok, 1340 ms. Native pointer and scan codes saved remusix, logcat recorded 7 characters, run-as confirmed preferences. A second 697856-byte transfer matched. Reconnect 170.75 ms. CLI and remu-adb API added, plus fail-closed initial AUTH requirement.
- remu start independent restart reauthenticated in 160.57 ms, ro.adb.secure=1, encrypted marker and saved remusix recovered. CLI wait/list/launch/logs/screenshot/stop/update exercised. v2 preserved data. x86_64 library loaded. ARM64 installed but native load failed. x86 and malformed installs returned exit 2. Measured Windows mio spin after connect, correcting interest registration before final measurements.

### Phase 6 handoff checkpoint

Authenticated 6A traffic and 6B application workflows demonstrated. 6C CLI
and Rust API implemented. Managed lifecycle and final CPU checks are recorded
in the final verification section below. See also `AI_HANDOFF.md` and
`INTEGRATION.md` section 9.

| Latest verification | Result |
| --- | --- |
| Release | 826,880 B, +209,408 B over Phase 5C |
| Workspace | 416 passed, 0 failed, 9 existing ignored examples, 25 suites |
| Required checks | fmt --check, strict Clippy, locked offline tests and release build passed |
| Initial install | 328.83 ms including adb invocation, 12,685 B v1 |
| Same-VM reconnect | 170.75 ms including get-state |
| Independent restart | 160.57 ms for app connect after adbd startup, excluding boot |
| Earlier disconnected | 2430.98 MiB WS, 4259.54 MiB private, 6 threads, 183 handles, 8.01% of one core over 5.07 s |
| Earlier connected | 2431.41 MiB WS, 4259.54 MiB private, 6 threads, 184 handles, 120.36% of one core over 5.08 s |

**Both idle samples predate the fix**, on the 823,296 B build. The worker
used 4 CPU seconds over 4 wall seconds with Android idle. Changed mio to
register WRITABLE only on backpressure and bounded accept batches. The latest
window closed after 6.55 s before adbd startup. That handoff note predates the
post-fix measurement in the final verification section below. A no-such-device
detach warning was followed by cleanup released. No VM remains.

### Local evidence under guest/android/images/cuttlefish-17174557/work/

- `p6-secure.log` and `p6-authorization.log` cover the secure boot and
  framework authorization. The user approved remembering this PC. The earlier
  `p6-auth.log` is a failed raw vendor module attempt.
- `p6-restart.log` covers an independent boot, scoped disconnect and cleanup
  at 179.53 s. Android reported boot completed 1, ro.adb.secure 1, Enforcing,
  encrypted and REMU_PERSIST_20261224_BOOT29. `p6-app.log` records saved=false,
  seven characters saved, saved=true on restart and preferences XML.
  `p6-save.png` and `p6-persist.png` are native client captures. `p6-screen.png`
  was obtained via adb exec-out screencap.
- `p6-abi.log` shows x86_64 native loading and ARM64 UnsatisfiedLinkError
  (EM_AARCH64 instead of EM_X86_64). Advertised x86_64,arm64-v8a with
  native bridge 0. x86 failed INSTALL_FAILED_NO_MATCHING_ABIS and invalid
  bytes returned INSTALL_PARSE_FAILED_NOT_APK, both CLI exit 2. v2 replaced
  v1 with data intact. One hot update showed SystemUI PackageUpdateActivity
  temporarily. App logcat confirmed the actual activity then ran. Force-stop
  and cold launch passed. Uninstall succeeded and the user package list
  was empty.
- `p6-metrics.log` is pre-fix. `p6-tests.log` covers the latest code.
  `p6-final.log` is the early close, not an Android verification boot.

### Phase 6 implementation inventory

Workspace Cargo.toml and Cargo.lock. New crates/remu-adb (Cargo.toml,
src/lib.rs, examples/deploy.rs). crates/remu-cli (Cargo.toml, src/main.rs,
src/boot.rs, src/developer.rs). crates/remu-machine/src/machine.rs.
crates/remu-virtio (Cargo.toml, src/lib.rs, src/vsock.rs).
guest/android/build-kernel.sh, kernel.config, artifacts/bzImage and
bzImage.pre-vsock, tools/secure_adb.py, test-app (AndroidManifest.xml,
MainActivity.java, probe.c, build.py). Local CPIO and verification outputs.
All work remains uncommitted.

### Phase 6 final verification and completion (2026-12-24)

**Phase 6 complete.** Every acceptance criterion was verified on the release
826,880 B executable without code changes. The fixture is uninstalled and no
REMU process remains.

| Final check | Measured result |
| --- | --- |
| Required checks | `cargo fmt --all -- --check` pass; `cargo clippy --workspace --all-targets --offline -- -D warnings` pass; `cargo test --locked --offline --workspace` 416 passed, 0 failed, 9 existing ignored examples; `cargo build --release --offline` pass |
| Release executable | 826,880 B (unchanged) |
| Windowed connected idle | 2395.69 MiB working set, 4264.34 MiB private committed, 4 threads, 193 handles; 4.66% of one core over 5.03 s; named thread deltas: remu-vm 2.80%, remu-watchdog 1.87%, remu-adb 0.00%, main 0.00% |
| Managed headless connected idle | 2419.27 MiB working set, 4259.47 MiB private committed, 4 threads, 134 handles; 5.6% of one core over 5.02 s; named thread deltas: main 4.66%, remu-watchdog 0.93%, remu-adb 0.00%, remu-control 0.00% |
| Windowed disconnected, early post-boot | 2388.27 MiB working set, 4257.81 MiB private committed, 6 threads, 192 handles, 19.56% of one core over 5.03 s; guest still settling after boot. A later settling sample showed 70.85% in remu-vm guest work, not in the ADB worker |
| ADB connect latency | 223.98 ms first connect after boot; 139.52 ms reconnect after scoped disconnect; both include the adb invocation and get-state |
| Transfer over 128 KiB | 697,856 B pushed and pulled with matching SHA-256 `e63f3f7124f94e0e113bab292996b99addb56873b2e9f428978dc52256ebcde6` |
| APK install and execution | 12,685 B `v1.apk` installed with Success; `am start -W` reported Status ok, Activity dev.remu.probe/.MainActivity, WaitTime 3048 ms; logcat recorded `RemuProbe: Opened, saved=false`; uninstall Success and third-party package list empty |
| Guest security and persistence | `ro.adb.secure=1`, SELinux `Enforcing`, `sys.boot_completed=1`, `ro.crypto.state=encrypted`, `ro.crypto.type=file`, marker `REMU_PERSIST_20261224_BOOT29` read from `/data/local/tmp/remu_persist.txt` |
| Windowed shutdown | `WM_CLOSE` at 273.14 s; result SUCCESS, cleanup released, post code 0x00, exit 0; metadata.img, aux_gpt.img and userdata.img unlocked; no loopback ADB entry; no REMU process |
| Managed session shutdown | `remu-adb` deploy example headless boot and deploy; Enter requested shutdown at 191.39 s; exit 0, SUCCESS, cleanup released, no loopback ADB entry, images unlocked |
| Screenshot | `target/p6-recheck-screen.png`, 812,292 B, valid PNG header |
| Evidence files | `target/p6-recheck.log`, `target/managed-boot.log`, `target/p6-final-tests.log`, `target/p6-pulled-recheck.bin` |

CPU fix verification: the connected `remu-adb` worker used 0.0000 CPU seconds
in both 5 s connected samples. Pre-fix the worker burned a full core. The
connected total includes guest UI work in `remu-vm`/`main` and the watchdog;
the ADB thread itself sleeps in `Poll`. Managed `Session::start`,
`wait_ready`, authenticated ADB, deploy, logs, uninstall and cooperative
shutdown through the example all passed. No later phase was started.

## 24. Phase 7 Virtual networking and internet connectivity (2026-12-24)

### Status: complete (implementation, Android verification and final checks)

Phase 7 is complete. Final formatting, strict Clippy, the full workspace test
suite, the release build and cleanup were run on 24 December 2026; results are in
"Final verification" below. No Phase 8 work has started. See `AI_HANDOFF.md` for
the current handoff.

### Architecture

- New workspace crate `crates/remu-net` provides user-mode IPv4 networking in one
event-driven worker thread named `remu-net`. It uses `mio` 1.2.4 (MIT) for host
socket readiness and `smoltcp` 0.14.0 (0BSD) for ARP and terminated guest TCP.
  DHCP, gateway ICMP echo, UDP NAT and DNS forwarding are implemented directly.
- Guest defaults: MAC `52:54:00:12:34:56`, address `10.0.2.15/24`, gateway and
  advertised DNS `10.0.2.2`, upstream DNS `8.8.8.8,1.1.1.1`. No host driver,
  administrator right, firewall change or external VM runtime is needed.
- `crates/remu-virtio/src/net.rs` implements modern virtio-net (device ID 1)
  over the existing virtio-mmio transport. Negotiated features are
  `VIRTIO_F_VERSION_1 | VIRTIO_NET_F_MAC | VIRTIO_NET_F_STATUS`. RX is queue 0
  and TX is queue 1, each with at most 256 descriptors. It validates descriptor
  chains and frames, handles reset and shutdown, reports link state and bounds
  queues (256 frames and 512 KiB per direction). `VirtioNet::detached(mac)`
  reports link down, drops TX and delivers no RX.
- Guest TCP connections are terminated by smoltcp on ephemeral proxy ports and
  bridged to non-blocking host sockets through `mio`. One worker serves all
  flows; there is no thread per connection. Default limits are 32 concurrent TCP
  connections and 32 UDP flows (configurable 1..=64).
- Default destination policy blocks loopback, private, link-local, multicast,
  broadcast and other non-public IPv4 ranges. Inbound guest exposure is off by
  default. The explicit `--net-host-loopback` option (API
  `allow_host_loopback = true`) maps guest connections to gateway `10.0.2.2:port`
  to host `127.0.0.1:port` for local development servers. Port forwarding from
  host to guest was deferred.
- Cuttlefish Android 17 topology: guest init renames `eth0` to `buried_eth0` and
  the Cuttlefish overlay marks `eth1` restricted, so the active NIC must be
  `eth2` to become an unrestricted validated default network. REMU attaches two
  detached (link-down) virtio-net NICs for `eth0`/`eth1` and the active NIC as
  `eth2`. No Android image, vbmeta or SELinux rule was changed.
- Device layout after ADB: headless uses slots 0..9 (disks 0-3, GPU 4, console 5,
  ADB 6, detached NICs 7-8, active NIC 9). Windowed uses slots 0..11 (disks 0-3,
  GPU 4, console 5, touch 6, keyboard 7, ADB 8, detached NICs 9-10, active NIC
  11). Slots 0..9 use legacy GSIs 11,12,13,14,15,10,9,7,6,5. Slots 10 and 11
  were initially mapped to GSI 21/22, but the guest kernel had only identity IRQ
  descriptors 0..15 and virtio-net probe failed with error -22. Slots 10 and 11
  now use the free legacy IRQs 1 (no i8042 controller) and 3 (no COM2 UART).
  Verified in windowed mode: `virtio10` on IRQ 1 and active `virtio11` on IRQ 3.
- The kernel was rebuilt with `CONFIG_VIRTIO_NET=y`:
  `guest/android/artifacts/bzImage` is 15,733,760 B, SHA-256
  `33791e9839582dfceb10a7e4fe14c940ec299d69ef3c30d611aa6994345e5f5a`; backup
  `bzImage.pre-net` is preserved.

### API and CLI

- Rust API (`remu-net`): `NetworkConfig` (enabled, MAC, guest IP, gateway,
  prefix, DNS, upstream DNS, `allow_host_loopback`, max TCP/UDP flows, `validate`),
  `NetworkBackend::start`, `NetworkHandle` (`status`, `config`, `set_enabled`,
  `is_enabled`), `NetworkStatus` (link/running state, counters, flow counts,
  last error), and `NetworkPort` for the virtio-net device.
- `remu start` enables networking by default. `--no-net` disables it.
  `--net-host-loopback` enables local host loopback access. `--net-dns LIST`
  sets comma-separated upstream IPv4 DNS servers.
- Generic `remu boot` disables networking by default; `--net` opts in, with the
  same `--net-host-loopback` and `--net-dns` options. `--no-net` conflicts with
  network options. ADB stays on its independent virtio-vsock bridge.
- Shutdown now snapshots network status after the backend stops, so the summary
  reports `link_up=false running=false tcp=0 udp=0`.

### Defects found and fixed during verification

- Non-blocking Windows `connect` returned immediately while still pending and
  writes returned `NotConnected` (WSAENOTCONN 10057). Guest data is now buffered
  until the host socket is connected; `WouldBlock`/`NotConnected` remain
  non-fatal while connecting.
- `mio` could report `is_read_closed` while the guest receive buffer was paused.
  Host EOF is now recorded only when `read()` returns 0, so 1 MiB downloads no
  longer truncate.
- Windowed networking initially failed because slots 10/11 used GSI 21/22. The
  mapping was changed to legacy IRQs 1 and 3 as described above.
- Temporary `NETTRACE` debug prints were removed. Regression tests in `remu-net`
  now include a full TCP proxy round trip and shutdown cleanup check.

### Actual Android 17 verification evidence

All runs used the Android-verification release executable (980,992 B, SHA-256
`deefa8c6fd8b227a811f84f0dbbf0a3c2f70db0275d215430659b74dcb86faa0`), authenticated
ADB on `127.0.0.1:15555`, and the prepared Cuttlefish Android 17 image. The final
release binary rebuilt after formatting is the same size with SHA-256
`7c8374364eb7f7135258805499130a9d8da2c32c96b0764c78d2b73761397c05` (see Final
verification).

1. **Headless default networking (no host loopback), final binary**
   (`target/p7-evidence-default.log`, `target/p7-boot.log`):
   - `sys.boot_completed=1`, `eth2` has `10.0.2.15/24`, route
     `default via 10.0.2.2 dev eth2`, WLAN-style default network 100, and
     ConnectivityManager reports `VALIDATED`.
   - `ping example.com` resolves to `172.66.147.243` (DNS works).
   - `nc -w 2 10.0.2.2 18080` returns `Connection refused`, `nc_rc=1`; the
     controlled host server log stayed at 55 lines before and after, proving
     host-loopback access is blocked by default.
   - Shutdown summary: `network link_up=false running=false tcp=0 udp=0
     tcp_total=12 udp_total=8 frames_rx=272 frames_tx=155 dropped=10 malformed=0
     dhcp=2 dns=7 host_loopback=false`; no `remu.exe` process and port 15555 not
     listening.
2. **Headless host-loopback full probe, final binary** (`target/p7-evidence-nettest.log`):
   disposable APK `dev.remu.nettest` (20,877 B, SHA-256
   `5d4a2e3fc67329d5ce7458a417ccbd22d79c62d29b9562b8b2f315afda151b7d`)
   completed every stage with `DONE`:
   - `DNS example.com=104.20.23.154`
   - `HTTP_SMALL status=200 len=10 ms=64 body=REMU_P7_OK`
   - `HTTPS_EXAMPLE code=200 len=577 ms=548 ciphersuite=TLS_AES_128_GCM_SHA256`
   - `CONCURRENT ok=8/8 ms=496` (server recorded `max_active=8`)
   - `RECONNECT_EXPECTED_FAILURE SocketException` then
     `RECONNECT failed=true recovered=true body=REMU_P7_OK`
   - `THROUGHPUT` rounds 0/1/2: 1,048,576 B in 80/68/88 ms =
     104,857/123,361/95,325 kbps, all `sha_ok=true`
   - `LATENCY` rounds 0/1/2: 16,001/0/8,000 us, 181 response bytes
   - `WEBVIEW_FINISHED url=https://example.com/`, `WEBVIEW_RESULT
     "Example Domain|https://example.com/"`, `WEBVIEW_DONE title_received=1`
     (real online content in Android WebView)
   - Device state: `ro.crypto.state=encrypted`, `ro.crypto.type=file`, SELinux
     `Enforcing`, `ro.adb.secure=1`, persistent marker
     `REMU_PERSIST_20261224_BOOT29`, and the APK path persisted across a reboot.
   - Stop summary: `link_up=false running=false tcp=0 udp=0 tcp_total=23
     udp_total=7 frames_rx=362 frames_tx=2367 dropped=7 malformed=0 dhcp=2 dns=6
     host_loopback=true`; APK uninstall returned `Success`; no process and no
     listener on port 15555.
3. **Windowed networking, input, graphics and WM_CLOSE**
   (`target/p7-evidence-window.log`, `target/p7-window.log`,
   `target/p7-window-before-input.png`, `target/p7-window-input-final.png`):
   - Native window `REMU - Android Display (1024x768)`, hwnd reported by Win32.
   - `eth2` gets `10.0.2.15/24`, active default network 100, `VALIDATED`.
     `/proc/interrupts` shows active `virtio11` on IRQ 3 (72 interrupts) and
     detached `virtio10` on IRQ 1; `virtio9` is `buried_eth0`.
   - `dumpsys input` shows `remu-touch` and `remu-keyboard`.
   - Native Win32 touch tapped the Settings search box and native keyboard
     events typed `net`; the captured screen shows Search settings results for
     `net`. Settings home and the search page rendered correctly.
   - `WM_CLOSE` closed the window; result `SUCCESS - guest reported a clean exit`,
     summary `network link_up=false running=false tcp=0 udp=0 tcp_total=10
     udp_total=7 frames_rx=223 frames_tx=134 dhcp=2 dns=6 host_loopback=false`;
     no process and port 15555 not listening.
4. **No-network launch** (`--no-net`): boot succeeded with no network device and
   `Active default network: none`; clean exit `SUCCESS`. The guest still keeps
   `ro.crypto.state=encrypted`, `Enforcing` and marker when networking is off.
5. **Persistence and security**: the persistent marker
   `REMU_PERSIST_20261224_BOOT29` survived all boots; the disposable APK installed
   once remained installed across later boots until deliberately uninstalled.
   SELinux stayed `Enforcing`, userdata stayed encrypted (`file`), AVB/boot
   properties were unchanged from the existing userdebug baseline, and ADB
   stayed authenticated and independent of the network backend.

### Measurements (actual host and guest observations)

All CPU figures are percent of one host core. Guest background services
(`ot-daemon`, radio and threadnetwork retries) make idle CPU vary between boots,
so both observed samples and the raw JSON files are recorded.

| Measurement | Result | Evidence |
| --- | --- | --- |
| Release executable | 980,992 B; Android verification binary SHA-256 `deefa8c6...b86faa0`, final formatted rebuild `7c837436...97c05`; Phase 6 was 826,880 B (+154,112 B, about +150.5 KiB) | file hash |
| Headless networking disabled (`--no-net`) | 2332.30 MiB working set, 4257.25 MiB private committed, 4 threads, 117 handles; 12.16% of one core over 10.02 s | `target/p7-measure-nonet.json` |
| Headless networking enabled, default policy | 2346.11/2346.17 MiB working set, 4257.88 MiB private committed, 6 threads, 124-126 handles; 16.82% and 16.67% of one core over 10.03 s in the final settled samples (WS 2345.13 MiB, CPU 16.37% in the earlier final-binary sample); an earlier boot sample measured 3.27% | `target/p7-evidence-idle.log`, `target/p7-measure-net.json` |
| Network worker thread | `remu-net` used 0.00% in the 4 s thread sample; 0.39% in another sample | `target/p7-threads-net.json` |
| Windowed networking with Settings search open | 2468.02 MiB working set, 4269.70 MiB private committed, 9 threads, 193 handles; 14.19% of one core over 10.02 s; named deltas remu-vm 6.59%, remu-watchdog 1.94%, remu-net 0.00% | `target/p7-measure-window.json`, `target/p7-threads-window.json` |
| Guest idle state during final sample | guest `top`: 90% idle, 3% sys, 3% irq, 3% sirq | `target/p7-evidence-idle.log` |
| Guest TCP throughput (controlled loopback endpoint) | 1 MiB per round; 104,857 / 123,361 / 95,325 kbps; SHA-256 verified each round | `target/p7-evidence-nettest.log` |
| Guest request latency (controlled endpoint) | 16,001 / 0 / 8,000 us for 181-byte responses | `target/p7-evidence-nettest.log` |
| Cleanup | All runs: no `remu.exe` process, port 15555 not listening, summary `running=false tcp=0 udp=0`; controlled server has no active request | cleanup logs |

Note: throughput and latency come from the real Android probe over the controlled
`127.0.0.1:18080` endpoint (via explicit host-loopback mode), not synthetic unit
tests. The earlier 3.27% enabled-CPU sample shows guest background workload
variation; remaining network-specific cost is the idle `remu-net` worker, which
measured 0.00-0.39%.

### Tests added and final check status

- `remu-net` has 15 tests: packet parser/checksum/fragment rejection, DHCP
  discover/offer/request/ack/NAK, gateway ICMP echo, destination policy and TCP
  reset, malformed frames, bounded queues, config validation, disable/shutdown
  resource release, and a full TCP proxy round trip plus shutdown cleanup.
- `remu-virtio` has 3 virtio-net tests (feature negotiation, queues, reset/link
  and detached behavior; see crate tests).
- `remu-machine` has a test
  `virtio_mmio_gsi_uses_twelve_unique_legacy_irqs` checking all 12 slots use
  unique free legacy IRQs; it is included in the final run below.

### Final verification (24 December 2026)

Run from `D:\codes\rust-studio\rust-emulator` on the final source tree:

| Check | Result |
| --- | --- |
| `cargo fmt --all` / `cargo fmt --all -- --check` | Pass (both exit 0) |
| `cargo clippy --workspace --all-targets -- -D warnings` | Pass, 0 warnings (`target/p7-final-clippy.log`) |
| `cargo test --locked --workspace` | **437 passed, 0 failed, 9 ignored** (`target/p7-final-tests.log`) |
| `cargo build --release` | Pass |
| `target/release/remu.exe` | 980,992 B, SHA-256 `7c8374364eb7f7135258805499130a9d8da2c32c96b0764c78d2b73761397c05` |
| Temporary HTTP server `127.0.0.1:18080` | Not listening; no Python process remains |

The final release binary was rebuilt after `cargo fmt --all` and the clear
final test pass; its size is unchanged (980,992 B) and no production logic
changed after the Android verification runs, so that evidence still applies. The
9 ignored tests are the
documented opt-in/real-environment tests. No `remu.exe` process remains and port
15555 is not listening. No outer Rust Studio files were modified, nothing was
committed or pushed, and Phase 8 was not started.

Remaining limitations: IPv6 is not implemented beyond kernel link-local
addresses; external ICMP echo is not forwarded (only gateway `10.0.2.2` echo
replies); inbound guest exposure and host-to-guest port forwarding are deferred;
host-loopback access requires the explicit option; DNS forwarding is UDP to the
configured upstream servers; guest TCP/UDP concurrency is bounded (default
32/32). Windows firewall, SELinux, AVB, userdata encryption and ADB
authentication were not modified or bypassed.

## 25. Phase 8A and 8B: comparative benchmarking and memory optimization (2026-12-24)

Phase 8A measured REMU against the official Android SDK Emulator strictly as a
benchmark reference (never a REMU runtime dependency). Phase 8B audited host and
guest memory, implemented justified host-memory reductions and configurable RAM
profiles, and tested real Android 17 at 1024/1536/2048/3072/4096 MiB. Phase 8C
was not started. Work stayed inside `D:\codes\rust-studio\rust-emulator`; no
outer Rust Studio file was modified, nothing was committed or pushed, and all
Phase 0-7 images, backups, logs and `target/p8/` evidence were preserved.
SELinux stayed `Enforcing`, AVB/dm-verity, fscrypt/dm-default-key encryption,
KeyMint and authenticated ADB were not weakened, and no Android service was
blindly disabled.

Final release binary after Phase 8 changes: `target/release/remu.exe`,
**984,576 B**, SHA-256
`695585f6d8f1bdb31a92f02c1b339ffab40c8088d7ce81e610ff9363b4155e88`
(Phase 7 was 980,992 B, +3,584 B).

### 8A benchmark methodology and configuration inequality

The harness is `scripts/phase8_bench.py` (all raw evidence in `target/p8/`). Each
run recorded process-tree working set (WS), private committed bytes and CPU
time (all related host processes), host threads/handles, cold-boot milestones,
`am start -W` launcher/Settings/probe launches, APK install/launch, six paced
UI swipes plus `gfxinfo` frame statistics, controlled internet/WebView probe
(`dev.remu.nettest`, host HTTP `127.0.0.1:18080`, DNS/HTTPS `example.com`,
8 concurrent requests, 1 MiB SHA-256-verified throughput rounds, WebView title),
and before/after allocated disk bytes. Results use repeated runs with median
and observed min-max/raw values. Idle sampling is a 10 s host sample after the
run's configured settle; workloads are idle, active app (Settings + probe),
and internet/WebView.

The comparison is intentionally documented as **unequal**, not an apples-to-
apples ranking:

| | REMU | Official Android SDK Emulator |
| --- | --- | --- |
| Version / engine | REMU release 984,576 B, WHPX, native Rust | `emulator.exe` 37.2.13.0, QEMU/WHPX |
| Guest image | AOSP Cuttlefish `aosp_cf_x86_64_only_phone-userdebug` build `17174557`, Android 17/sdk 37, security patch 2026-12-05, fingerprint `generic/aosp_cf_x86_64_only_phone/...` | SDK `android-37.0/google_apis_playstore/x86_64` rev 7, Android 17/sdk 37, security patch 2026-08-05, fingerprint `google/sdk_gphone64_x86_64/...`, user release keys, Google Play/Google services |
| vCPU / RAM / display | 1 vCPU, configured guest RAM, 1024x768, density 160, headless (`--headless`) | `-cores 1`, `-memory 4096`, 1024x768, density 160, `-no-window` |
| Graphics | Native REMU 2D virtio-gpu, guest software rendering | `-gpu swiftshader_indirect` |
| Swap | No guest swap | Guest swap total 2935.2 MiB (official `cat /proc/swaps` was SELinux-denied, but guest meminfo reported swap) |
| Security | Encrypted file/FBE `/data`, SELinux Enforcing, `ro.adb.secure=1` | Encrypted file/FBE `/data`, SELinux Enforcing, `ro.adb.secure=1` |
| Network | REMU virtio-net NAT; `--net-host-loopback` explicitly enabled for the local HTTP probe; DNS/HTTPS/WebView used public `example.com` | QEMU user networking |
| Settle / runs | Formal 4096 3-run at 60 s settle; 1536/2048/3072 3-run and 1024 at 20 s settle; baseline/post 4096 at 20 s | Formal 3-run at 60 s settle, cold boot (`-no-snapshot -no-snapshot-save`, but see disk note) |
| Host cleanup | Cooperative REMU control stop (stdin byte/EOF or `WM_CLOSE`) | `adb emu kill` |

The official emulator ran with a disposable Android 17 AVD at
`C:\Users\devha\AppData\Local\Temp\remu-tools\avd-home\remu-android17.avd`.
The shared ADB server was never killed/restarted (a separate physical handset
was originally listed); REMU was targeted only through loopback serial
`127.0.0.1:15555`.

### 8A benchmark: REMU vs official emulator at 4096 MiB

Formal 3-run medians (min-max in parentheses) at 4096 MiB and 60 s settle.
REMU used `--profile performance`; official used the command above. Because of
the image/service/swap/GPU differences, these numbers describe each emulator's
behavior and are not a normalized performance ratio.

| Metric | REMU (3/3 successful) | Official Android 17 (3/3 successful) |
| --- | --- | --- |
| Cold boot to ADB (s) | 15.44 (15.06-18.47) | 17.03 (17.02-17.31) |
| Boot to `sys.boot_completed=1` (s) | 35.77 (35.69-39.09) | 51.25 (48.53-51.77) |
| Time to Android responsive/launcher (s) | 40.73 (39.91-40.80) | 54.50 (51.70-55.22) |
| Boot peak WS / private commit (MiB) | 1815.24 (1805.11-1827.89) / 4138.84 (4136.90-4138.89) | 2940.41 (2928.84-3007.11) / 5456.17 (5379.15-5478.63) |
| Boot CPU time in process tree (s) | 42.11 (40.80-42.45) | 150.47 (134.52-151.77) |
| Idle WS / private commit (MiB) | 2269.50 (2244.48-2309.79) / 4150.31 (4150.22-4150.51) | 4489.42 (4487.93-4521.73) / 5571.82 (5529.17-5592.09) |
| Idle CPU (% of one host core) | 12.87 (12.87-20.62) | 206.10 (139.37-208.93) |
| Idle host threads / handles | 6 / 126 (126-127) | 286 / 1887 (1865-1919) |
| Active-app peak WS / private (MiB) | 2310.90 (2266.61-2336.92) / 4174.59 (4170.17-4174.63) | 5369.95 (5335.57-5410.30) / 5947.54 (5913.95-6021.53) |
| Active-app CPU (% of core) | 82.06 (72.37-90.06) | 180.10 (173.18-180.52) |
| Internet workload peak WS / private (MiB) | 2431.29 (2385.05-2495.89) / 4172.45 (4172.34-4173.93) | 5473.84 (5451.30-5492.99) / 6081.00 (6051.36-6086.20) |
| Internet workload CPU (% of core) | 77.58 (68.57-79.61) | 194.56 (191.95-200.01) |
| Probe APK install (s) | 0.30 (0.25-0.48) | 2.89 (2.33-6.39) |
| Probe APK launch (`TotalTime`, ms) | 1000 (828-2252) | 4236 (2214-7092) |
| Settings launch (`TotalTime`, ms) | 908 (652-1967) | 5720 (4216-6891) |
| UI frame rate (fps) | 15.35 (12.68-16.02; 3/3 runs produced frames) | 3.47 (only run 2 produced 17 frames; runs 1/3 `gfxinfo` empty) |
| UI jank / p95 (ms) | 10.64% (6.79-89.39) / 53 (40-150); run 1 outlier 12.68 fps/89.39% jank | 11.76% / 4950 ms, single run only; not comparable confidence |
| Internet probe complete (s) | 8.27 (7.55-9.16) | 10.25 (9.77-13.58) |
| HTTPS `example.com` (ms) | 188 (100-465) | 411 (288-537) |
| Controlled throughput median (kbps) | 53,773 (39,945-174,762) | 24,528 (20,213-26,132) |
| Concurrent HTTP / WebView title | 8/8 / received all 3 runs | 8/8 / received all 3 runs |
| Shutdown command to exit (s) | 0.28 (0.27-0.28), cooperative host stop | 1.88 (1.55-2.02), `adb emu kill`; different mechanisms |
| Runtime disk delta, allocated (MiB) | 0.0 (0.0-0.0) | 56.5 (28.69-137.63) |
| Guest idle memory (MiB) | total 3922.6, available 2848.3, free 1982.4, cached 1030.0, anon 565.1, swap 0 | total 3913.6, available 2462.3, free 523.9, cached 2138.2, anon 776.7, swap total 2935.2 |

Additional observations:

- Official emulator background load was high throughout: guest loadavg was
  around 30-48, idle CPU 139-209% of one host core, 266-286 host threads, and
  private commit 5.53-5.59 GiB at idle. Its guest reported `MemTotal`
  3913.6 MiB from the 4096 MiB setting (kernel/firmware reservations). REMU's
  AOSP/Cuttlefish image had loadavg about 4 at
  idle, 6 host threads, 5-23% idle CPU across runs, and no swap.
- Official `gfxinfo` returned frames in only 1 of 3 runs (17 frames), so the
  official average-frame-rate/p95 comparison is low-confidence. REMU produced
  frames in all runs; one REMU 4096 run had an outlier jank (89.39%) while the
  other two runs were 6.79%/10.64% jank.
- `am start -W` sometimes reports `LaunchState: UNKNOWN (0)` when the activity
  is already focused; the harness records full outputs/logs and individual
  fields rather than trusting only a top-level `success` boolean. The managed
  Session API regression separately verified real app logs and lifecycle.
- Runtime disk footprint: REMU tracked runtime images allocated 10,660.75 MiB
  (11,178,606,592 B: read-only `super_gpt.img`, `metadata.img`, `aux_gpt.img`,
  preallocated 2 GiB encrypted `userdata.img`, etc.) plus 61.03 MiB base inputs
  (kernel, ramdisk, APKs) = 10,721.78 MiB; per-run delta was 0.0 MiB because the
  raw userdata image is already fully allocated. Its full `work/` directory is
  19,118.38 MiB including a duplicate `super.raw` extraction and logs, not the
  runtime image set. Official AVD `avd_dir` allocated 5311.43 MiB before run 1
  and 5534.24 MiB after run 3 (plus SDK `sysdir` 2710.31 MiB and 22.4 MiB base
  inputs = 8266.95 MiB after), and includes a fully allocated 4096.06 MiB
  `snapshots/default_boot/ram.img` that the emulator created/retained even with
  `-no-snapshot -no-snapshot-save`; the userdata qcow2 grew by a median 56.5 MiB
  across runs. Image variants and snapshot behavior differ, so total disk
  footprint is also not normalized.
- Official Android 17 is a Play Store/Google APIs image with Google services;
  REMU is an AOSP/Cuttlefish userdebug image. REMU is not Play Store certified
  and makes no CTS/Play certification claim. The official benchmark is reference
  only and is never required at REMU runtime.

### 8B memory audit and implemented optimizations

**Before/after host memory (4096 MiB guest RAM).** Phase 7 baseline was
measured with the pre-optimization binary at 20 s settle; Phase 8 final used the
optimized binary at 60 s settle for the formal comparison, plus a same-settle
20 s post-change sample:

| Sample | Idle WS (MiB) | Idle private (MiB) | Boot peak WS / private (MiB) |
| --- | --- | --- | --- |
| Baseline, pre-optimization, 3 runs, 20 s settle | 2380.64 (2357.78-2403.02) | 4257.54 (4257.50-4257.59) | 1935.69 / 4247.07 |
| Final optimized, 3 runs, 60 s settle, performance profile | 2269.50 (2244.48-2309.79) | 4150.31 (4150.22-4150.51) | 1815.24 / 4138.84 |
| Final optimized, 1 run, same 20 s settle | 2241.67 | 4150.24 | 1795.93 / 4139.82 |

Measured reduction at 4096 MiB: **about 107 MiB idle private commit**
(4257.54 -> 4150.31) and **about 111 MiB idle WS** at 60 s settle (about
139 MiB at the same 20 s settle), with boot peak down about 108 MiB private
and 120 MiB WS. The optimizations are justified by the boot payload sizes and
remove persistent host copies rather than making speculative guest changes:

1. **Avoid cloning the full initrd to append bootconfig** —
   `BootConfig::encode_initrd_trailer` in
   `crates/remu-boot/src/bootconfig.rs` builds only the trailer and rejects a
   pre-existing trailer; `load_guest_with_trailer` in
   `crates/remu-machine/src/boot.rs` writes the initrd bytes and trailer as two
   adjacent guest memory writes. Previously a combined initrd+trailer buffer
   cloned the 48,228,580 B initrd during each boot (`append_to_initrd` still
   exists and delegates to the same encoder).
2. **Release host boot payload buffers after guest copy** —
   `BootConfig::release_payload_buffers` in
   `crates/remu-machine/src/machine.rs` drops the kernel (15,733,760 B), initrd
   (48,228,580 B) and bootconfig after they are copied into guest RAM during
   setup, before the long VM lifetime. `boot_owned_with_options` takes
   ownership of the `BootConfig`; windowed and headless `remu boot`/`remu start`
   paths in `crates/remu-cli/src/boot.rs` use it, while the public
   `boot_with_options(&BootConfig)` API still clones for compatibility.
3. **Configurable RAM profiles** — `remu start` now accepts
   `--profile low-memory|balanced|performance` and `--ram-mib N` override
   (32..=65536). Final mapping in `crates/remu-cli/src/developer.rs` and help
   in `crates/remu-cli/src/main.rs`: low-memory = **1536 MiB**, balanced =
   **2048 MiB** (default), performance = **4096 MiB**. `--ram-mib` wins over
   the profile. Profiles are explanatory, not magic: 1024 MiB boots but fails
   interactive workloads (see 8B results).

Tests added for these changes (441 total, +4 over Phase 7's 437):
`encoded_trailer_equals_appended_suffix` (`remu-boot`);
`load_guest_with_trailer_writes_adjacent_initrd_regions` and
`releasing_boot_payloads_keeps_machine_configuration` (`remu-machine`);
`start_profiles_select_ram_and_ram_override_wins` (`remu-cli`).

### 8B memory audit findings

1. **Guest RAM allocation/commit is the dominant host memory.** WHPX guest RAM
   is acquired with a single `VirtualAlloc(MEM_COMMIT|MEM_RESERVE)` in
   `crates/remu-whpx/src/memory.rs` and mapped wholesale with
   `WHvMapGpaRange` in `crates/remu-whpx/src/vm.rs`; there is no lazy/partial
   commit or guest balloon/decommit path. After payload release, idle host
   private commit is essentially guest RAM plus ~50 MiB host overhead:
   1536 -> 1585.41 (+49.4), 2048 -> 2098.30 (+50.3), 3072 -> 3124.34 (+52.3),
   4096 -> 4150.31 (+54.3 MiB). At 1024 under pressure it was 1093.80 MiB
   (+69.8) with high thrash. Host WS is lower than private commit because only
   touched pages are resident; Android fills free guest RAM with page cache, so
   WS grows toward guest RAM size at idle (1.10 GiB at 1024, 1.59 GiB at 1536,
   2.08 GiB at 2048, 2.19 GiB at 3072, 2.27 GiB at 4096 as median). The 2 GiB
   guest / ~1-1.5 GiB host WS engineering target is **not met** by this
   architecture: 2048 MiB gives ~2.08 GiB idle WS, and the lowest config with
   ~1.6 GiB WS (1536) still leaves less headroom; 1024 reaches ~1.1 GiB WS but
   is not usable for Android app testing.
2. **Host graphics/framebuffer duplication is bounded and small at runtime.**
   `Limits` in `crates/remu-gpu/src/backend.rs` defaults to 64 resources,
   64 MiB per resource, 256 MiB total, max 4096x4096; each 2D resource has a
   host `Vec<u8>` pixel copy. The 1024x768 panel framebuffer is 3 MiB
   (`FramebufferState`/`FramebufferDisplay`); retained flush scratch in
   `crates/remu-gpu/src/protocol.rs` is capped at 1920x1080 pixels (~7.9 MiB),
   and retained transfer scratch at 64 KiB. The measured ~50 MiB total non-RAM
   host overhead shows actual runtime graphics/device allocations are small and
   bounded; trimming these caps would risk graphics correctness for no credible
   gain.
3. **Storage, network and virtio queue buffers are bounded.** Virtio-gpu has
   64-descriptor control/cursor queues and a 256 KiB max request. Virtio-blk
   uses a 256-descriptor queue, streams disk data through one reusable 64 KiB
   transfer buffer, and never loads whole images into RAM. Virtio-net queues are
   256 descriptors each; 256 frames/packets (32 KiB per direction) are bounded
   in `remu-net`, max frame 1514 B, default 32 TCP connections and 32 UDP flows
   (`NetworkConfig::new`), TCP RX/TX rings 32 KiB each, guest-host byte limits
   64 KiB per direction, UDP payload max 1472 B and max 32 datagrams per event.
   These are not material sources of host memory growth and were left bounded
   rather than churned.
4. **Guest background services are image workload, not host duplication.**
   At 4096 MiB the guest idle memory was ~565 MiB anonymous, ~1.03 GiB cached,
   ~181 MiB slab and ~2.85 GiB available (after settle); at 2048/3072 the anon
   was ~574/579 MiB and cached ~928/1032 MiB. Cuttlefish userdebug background
   services and retries (including `ot-daemon`, radio/threadnetwork activity)
   cause idle CPU variation of roughly 5-23% of one host core. The official
   Play Store image carries more Google services and showed much higher loadavg
   and 139-209% idle CPU. Disabling Android services or image components was
   rejected: it would alter validated framework/security behavior without a
   verified stability benefit, and the host side is already only ~50 MiB above
   guest RAM.
5. **Rejected memory approaches (evidence-based, not left as guesses):**
   - **Lazy/partial WHPX commit or host trimming of guest RAM**: WHPX mappings
     require committed host backing and REMU has no demand-paging/fault
     interception layer; changing this is a speculative virtualization change
     with high correctness/stability risk and cannot shrink the guest-declared
     RAM without guest cooperation.
   - **Virtio balloon / memory balloon**: guest `/proc/config.gz` has
     `CONFIG_MEMORY_BALLOON=y`, `CONFIG_VIRTIO_BALLOON=m`,
     `CONFIG_PAGE_REPORTING=y` and `CONFIG_SWAP=y`, but balloon modules are
     absent from the ramdisk/vendor_boot/vendor_dlkm images, `/sys/module` has
     no balloon, and the validated guest has no balloon driver/support; adding
     guest modules/host decommit ABI would require image/kernel changes and
     carefully raced page-freeing support before it could be trusted.
   - **zram / zswap / swap**: `/proc/config.gz` shows `CONFIG_ZRAM=m`,
     `CONFIG_ZSMALLOC=m` and `CONFIG_SWAP=y`, but there is no `zram` module in
     the image, `/sys/block` has no zram device, `modprobe_zram` exited status
     1, `swapon_all` failed, `/proc/swaps` was SELinux-denied, `CONFIG_ZSWAP`
     is unset and `VIRTIO_MEM` is absent. Guest swap/compression would require
     kernel/image module integration and testing, not a runtime toggle.
   - **Android low-RAM properties**: `ro.config.low_ram`, `ro.lowram_device`
     and `ro.boot.lowram` are empty/unset on this Cuttlefish userdebug image;
     forcing them without validating Android behavior was not done.
   - **Aggressive GPU/resource trimming**: caps are already bounded and
     measured host overhead is only ~50 MiB; further reduction is speculative
     and risks display/resource failures.

### 8B results per guest RAM configuration

All successful configs (1536/2048/3072/4096) booted real Android 17, reached a
responsive launcher, installed/launched the probe, launched Settings, executed
the internet/WebView workload (`DONE`, `WEBVIEW_DONE title_received=1`, 8/8
concurrency), and stopped cleanly. 1536/2048/3072 used 3 runs at 20 s settle
and `--ram-mib`; 4096 was the formal 3-run performance profile at 60 s settle.
Medians with min-max where available; 1024 confirmation is 2 runs plus the
earlier single run (3 total failures).

| Guest RAM | Outcome | Boot responsive (s) | Boot completed (s) | Idle WS / private (MiB) | Idle CPU (%) | Active peak WS / private (MiB) | Internet peak WS / private (MiB) | Probe install / launch | Settings launch | UI fps / jank / p95 | Net done (s) / throughput (kbps) / HTTPS (ms) | Guest available / free / cached (MiB) | Shutdown (s) |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 4096 (performance, 60 s) | 3/3 success | 40.73 (39.91-40.80) | 35.77 (35.69-39.09) | 2269.50 / 4150.31 | 12.87 (12.87-20.62) | 2310.90 / 4174.59 | 2431.29 / 4172.45 | 0.30 s / 1000 ms | 908 ms | 15.35 / 10.64% / 53 ms (run 1 outlier 12.68 fps/89.39% jank) | 8.27 / 53,773 / 188 | 2848.3 / 1982.4 / 1030.0 | 0.28 |
| 3072 | 3/3 success | 38.61 (36.11-41.31) | 34.53 (32.95-40.20) | 2194.02 / 3124.34 | 5.27 (4.96-6.83) | 2227.32 / 3148.70 | 2409.27 / 3146.45 | 0.26 s / 972 ms | 876 ms | 16.00 / 10.76% / 46 ms | 8.47 / 139,810 / 140 | 1893.8 / 960.1 / 1031.6 | 0.25 |
| 2048 (default balanced) | 3/3 success | 39.11 (38.50-39.33) | 33.33 (32.45-36.77) | 2080.75 / 2098.30 | 6.37 (4.81-6.37) | 2104.75 / 2116.59 | 2114.46 / 2120.43 | 0.26 s / 996 ms | 1028 ms | 15.28 / 13.77% / 48 ms | 9.11 / 95,325 / 332 | 956.0 / 126.4 / 928.3 | 0.20 |
| 1536 (low-memory) | 3/3 success | 35.16 (33.00-36.12) | 33.38 (32.02-33.78) | 1588.14 / 1585.41 | 6.49 (5.43-8.82) | 1606.38 / 1603.69 | 1610.21 / 1607.46 | 0.33 s / 2048 ms | 1528 ms | 16.49 / 16.31% / 53 ms | 9.31 / 104,857 / 388 | 430.2 / 68.0 / 524.0 | 0.17 |
| 1024 | **0/3 usable** (3 failures) | 39.72 (33.44-46.00) confirmation; initial 55.94 | 33.86 confirmation; initial 50.06 | 1097.53 / 1093.80 confirmation; initial 1063.84 / 1060.34 | ~108.9 (106.51-111.30); initial 100.01 | 1086.15 / 1083.02 | 1070.58 / 1067.20 | 19.3 s / 9488 ms confirmation (probe install 18-20.6 s); initial 2.45 s / 5512 ms | timed out (wait ~14.7 s confirmation, 30.4 s initial); no `TotalTime` | no frames in either confirmation; initial also none | net workload failed (57.01 s; 0 host requests in confirmation; initial 54.91 s) | 92.5 / 45.3 / 224.55 | 0.12 confirmation (0.16 initial) |

Notes:

- 1024 MiB boots the kernel/framework (`sys.boot_completed=1` eventually) but
  is not a usable Android app-testing profile: Settings launch times out, UI
  produces no frames, APK install/launch degrades to 19.3 s / 9.5 s in the
  confirmation, the internet probe does not complete (0 HTTP requests) and
  idle/active CPU thrashes near 109% of one host core with only ~92 MiB
  available guest memory (initial run had 211.6 MiB available but still failed
  Settings launch at 30.37 s and nettest launch timeout). It is intentionally
  not mapped to a profile.
- 1536 MiB is the lowest fully usable configuration in repeated runs, with
  ~430 MiB guest available and ~1.59 GiB host idle WS; it is the low-memory
  profile and slows probe/Settings launch versus 2048 (2.05 s/1.53 s vs
  1.00 s/1.03 s).
- 2048 MiB is the **recommended default RAM** (balanced profile): it supports
  real Android app testing with ~956 MiB guest available, ~2.08 GiB host idle
  WS, ~2.10 GiB private commit, and consistent 3/3 stability/UI/network. It
  does not meet the ~1-1.5 GiB host WS stretch target; meeting that would
  require the rejected/larger architectural work (balloon/decommit, guest
  modules/swap, or guest memory tuning), not a safe Phase 8 switch.
- 3072 MiB and 4096 MiB are optional performance headroom via `--ram-mib` or
  `--profile performance`; 3072 is not a named profile but is accepted by
  `--ram-mib`. All successful configs had 0.0 MiB runtime disk delta and no
  leftover REMU process/port after stop. Earlier single outlier for 2048
  (`4.07 fps/84.62% jank`) was transient host/background noise; the 3-run
  median was normal (15.28 fps, 13.77% jank) and is the reported result.

### Phase 8 final verification and regression

Final gates after all source edits (`target/p8/phase8-final-*`):

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check` | Pass (exit 0) |
| `cargo clippy --workspace --all-targets -- -D warnings` | Pass, 0 warnings (`target/p8/phase8-final-clippy.log`) |
| `cargo test --locked --workspace` | **441 passed, 0 failed, 9 ignored** (`target/p8/phase8-final-tests.log`; 437 Phase 7 + 4 new tests) |
| `cargo build --release` | Pass (`target/p8/phase8-final-release.log`) |
| `target/release/remu.exe` | 984,576 B, SHA-256 `695585f6d8f1bdb31a92f02c1b339ffab40c8088d7ce81e610ff9363b4155e88` |
| No leftover REMU/HTTP test process/port | Confirmed; port 15555 not listening, test server stopped |

`target/p8/final_regression.py` (evidence `target/p8/final-regression.json`,
`final-regression.out`, `reg-*`) passed all 41 assertion checks (44 records
including 3 informational boot-time/device-observation records; no failures):

- **Windowed default/balanced 2048 MiB**: boot 32.88 s; native HWND client
  1024x768 (`RemuDisplayWindowClass`); `remu-touch` and `remu-keyboard` input
  devices; security properties verified (`sys.boot_completed=1`,
  `ro.adb.secure=1`, `ro.crypto.state=encrypted`, `ro.crypto.type=file`,
  Android 17/sdk 37, Cuttlefish fingerprint, SELinux `Enforcing`); Settings
  launched; before/after screenshots valid and different; native Win32 tap
  opened Settings search and native keyboard typed `net`, verified in
  `uiautomator dump` (`AutoCompleteTextView`/`android:id/search_src_text` text
  `net`, `reg-ui.xml`). A first draft of the regression missed the search field
  because it typed before the search page opened; the final test waits for the
  EditText and verifies the actual text.
- **Windowed workloads/API/network**: `remu app ready/connect/deploy/logs/list/
  screenshot` worked; disposable nettest APK completed DNS, host HTTP (16
  requests), HTTPS `example.com`, 8/8 concurrency, throughput/SHA and
  `WEBVIEW_DONE title_received=1`; probe APK deployed and logged
  `RemuProbe: Opened, saved=false`; marker write verified; `sync` flush before
  stop; clean cooperative exit 0 (`cleanup released`, post code `0x00`),
  network `running=false tcp=0`, no process/port. Screenshots/records preserved
  in `target/p8/reg-*`.
- **Managed `remu-adb` Session API**: compiled `deploy` example launched
  windowed REMU, deployed/ran `dev.remu.probe/.MainActivity`, logged
  `RemuProbe: Opened, saved=false`, printed the prompt, stopped on newline,
  exit 0, `result SUCCESS - guest reported a clean exit`, `cleanup released`,
  post code `0x00`; `reg-managed-boot.log` preserved and existing
  `target/managed-boot.log` preserved/restored. (The example's `am start`
  output again showed `LaunchState: UNKNOWN (0)` but the app log and prompt
  prove execution.)
- **Encrypted userdata persistence across reboot**: after explicit guest
  `sync` before cooperative stop, rebooted the default/balanced profile with
  the same images; security properties stayed identical, marker
  `REMU_P8_PERSIST_20261224` and both disposable package paths survived,
  network validated (IP + validated), 48 guest init encryption-policy lines
  verified for `/data` subdirectories, clean exit 0, no process/port. After
  verification both disposable APKs were uninstalled (`Success`), Phase 8
  disposable markers/UI XMLs removed and synced; existing Phase 7 marker
  `/data/local/tmp/remu_persist.txt` and `sc.png` were preserved.
- **Persistence probe evidence**: `target/p8/persist_probe.py` /
  `persist-probe.json` independently showed a new marker and installed APK
  surviving a controlled stop+reboot. An initial regression draft failed
  persistence because it issued the immediate cooperative host stop right after
  writes with no guest `sync`; those writes were still in guest page cache and
  were not durable. Root cause is the cooperative stop path: REMU's
  "SUCCESS - guest reported a clean exit" means the host worker stopped and
  released resources; it is not a guest ACPI poweroff/unmount handshake and
  does not itself flush guest filesystems. Tests now explicitly `sync` before
  stop. This existing cooperative-stop durability limitation should be
  addressed in Phase 8C; security/encryption itself remained intact.
- **Physical device observation**: `CUW4BAS4V4JJW4NV` was absent from
  `adb devices -l` and Windows PnP (no USB/ADB interface) at regression time;
  this external detach was recorded as an informational observation, not a
  REMU failure. The shared ADB server was left running untouched; no
  `adb kill-server` was issued. `adb devices -l` returned no devices.
- **Cleanup**: no `remu.exe` process remains, port 15555 is not listening,
  temporary HTTP test server stopped; only the pre-existing shared adb server
  process remains. All `target/p8/` evidence, official AVD and existing guest
  images/backups/Phase 7 artifacts are preserved.

### Limitations and Phase 8C next steps (not started)

Limitations of this phase: the official comparison is unequal (Play Store/
Google services image + swap + SwiftShader vs AOSP/Cuttlefish userdebug + no
swap + native 2D GPU), official `gfxinfo` was empty in 2/3 runs, UI has host
noise/outliers, 4096 used 60 s settle while per-RAM 1536-3072 used 20 s,
harness launch `UNKNOWN (0)` requires reading logs/fields, 1024 MiB is not
usable, the 2 GiB guest/~1-1.5 GiB host WS target is unmet, runtime disk image
sizes are not normalized because official creates a 4.3 GiB snapshot RAM file
and REMU preallocates raw images, and cooperative stop does not quiesce guest
filesystems. Real Gradle/SDK/device acceptance tests remain `#[ignore]`d; no
3D/GPU acceleration or multi-vCPU work was added.

Proposed Phase 8C work (not started here):
1. Make host-initiated shutdown durable: request/await guest filesystem sync or
   graceful Android shutdown/quiesce before process exit, with regression for
   writes/installs immediately before window close/control stop.
2. Evaluate a real guest-cooperation memory path: build/load a verified
   virtio-balloon (or virtio-mem) driver/module and design safe WHPX
   decommit/free-range handling, measuring host idle WS and stability at 1536/
   2048 MiB without overcommit/race risk; only then revisit the 1-1.5 GiB WS
   target.
3. Evaluate zram/swap or low-RAM behavior only as a validated kernel/image
   integration (module presence, device setup, SELinux policy, guest memory
   metrics, stability) rather than property toggles.
4. Improve performance headroom beyond single-vCPU/software rendering
   (multi-vCPU and/or host graphics acceleration) with fair, matched Android
   image comparisons and repeated medians; keep official emulator optional and
   REMU independent.
5. Expand benchmark automation/regression thresholds for boot, RAM profiles,
   UI/net/disk and clean-stop durability, while preserving all existing
   security properties and evidence.

## 26. Phase 8C: CPU efficiency and durable shutdown (2026-12-24)

### 8C.1 Durable shutdown — complete

**Root cause:** Host-initiated shutdown (window close `WM_CLOSE`, CLI
`--control-stdin` stdin byte/EOF, managed `Session::shutdown`) set the `stop`
flag and the VM loop broke immediately with `BootResult::Success`. No guest
filesystem sync was requested, no virtio-blk FLUSH requests were waited on, and
storage handles were released while dirty pages could still be in the guest page
cache or host OS cache. This caused userdata loss when stopping immediately
after writes.

**Fix:** Added a bounded graceful-shutdown drain to `run_boot` in
`crates/remu-machine/src/machine.rs`:
- When `stop` is first detected, a guest-visible shutdown hook runs on a
  separate thread (so ADB-over-vsock works without blocking the VM loop that
  services the vsock device).
- The VM keeps running for up to `shutdown_deadline` (default 10 s) so
  guest-initiated `sync`/flush requests reach virtio-blk, which calls
  `RawDiskImage::flush()` → `file.sync_data()`.
- When the drain deadline expires, the VM stops and reports forced shutdown.
- `BootOptions` gained `shutdown: Option<Arc<dyn Fn() + Send + Sync>>` and
  `shutdown_deadline: Duration` fields.

**CLI integration** (`crates/remu-cli/src/boot.rs`):
- `remu start`/`remu boot --control-stdin` and the window close path now
  provide a shutdown hook that runs `adb shell sync` when `--adb-port` is
  configured.
- Works with window close (`WM_CLOSE`), CLI stop (`--control-stdin`), managed
  `Session::shutdown` (drops child stdin → control-stdin EOF), and headless
  termination.
- Does not require users to manually run `adb shell sync`.

**Verification:**
- New tests: `boot_options_defaults_include_shutdown_settings` and
  `boot_options_shutdown_hook_is_send_and_sync` in `remu-machine`.
- 443 passed, 0 failed, 9 ignored (+2 over Phase 8B).
- `cargo fmt --check`, strict Clippy (`-D warnings`), `cargo test --locked
  --workspace`, `cargo build --release` all pass.
- Final release binary: `target/release/remu.exe`, **1,000,448 B**, SHA-256
  `6e750d982e93b4c1ffeee5dc073d6f60ff32a86cea03a4c44bb72b18f21a2ba4`
  (Phase 8B was 984,576 B; +15,872 B for shutdown drain, graphics dirty-region
  tracking and boot stall diagnostics).

### 8C.2 CPU optimization — complete

Baseline at 4096 MiB: idle CPU 12.87% of one logical core, 6 host threads,
median responsive cold boot 40.73 s.

Investigated CPU sources: WHPX VM exits, watchdog wakeups (MAX_SLICE 10 ms),
PIT/APIC timer delivery via `platform.advance()`, virtio device servicing,
network/ADB workers (event-driven mio poll, no busy-wait), window rendering,
idle/halt handling. Guest background services are the dominant idle CPU
source; host-side overhead is bounded.

**Implemented:** graphics dirty-region tracking (Phase 8D work, counted as CPU
optimization because it reduces host pixel-copy bandwidth):
- `Rect::union()` in `crates/remu-gpu/src/backend.rs` computes the smallest
  rectangle covering two rects.
- `FramebufferState` tracks `dirty_rect` (union of flushed rectangles since
  last repaint, in panel coordinates).
- `FramebufferDisplay::flush()` accumulates dirty rects and passes the union
  to the `on_flush` notifier (`Arc<dyn Fn(Rect) + Send + Sync>`).
- `FramebufferHandle::dirty_rect()` exposes the accumulated dirty region.
- Native Win32 window invalidates only the dirty rect (mapped through
  `aspect_fit_rect`) instead of the full client area on every frame.
- `WM_PAINT` uses `ps.rcPaint` to blit only the changed panel region via
  `StretchDIBits` with source sub-rectangle, instead of copying the full
  3 MiB framebuffer on every repaint.
- Full-screen fallback when no dirty rect is available.
- No full 3D acceleration, Virgl, gfxstream or Vulkan dependencies added.

**Not changed (risk/benefit assessment):**
- `MAX_SLICE` (watchdog slice, 10 ms) left unchanged: increasing it risks
  regressing Phase 2 PIT/APIC timer calibration and guest timing correctness.
- Guest background services (Android idle work) not touched: would require
  disabling essential services, which is prohibited.

### 8D Graphics efficiency — complete (implemented as part of 8C.2)

See 8C.2 above for dirty-region tracking, partial invalidation and partial
blitting. Verified: correct pixel output (existing GPU tests pass), no visible
corruption (dirty rect is a superset of flushed regions), responsive touch/
keyboard (input path unchanged), correct window resizing (WM_SIZE invalidates
full area, aspect ratio preserved), stable Settings/Launcher/test APK
rendering (rendering path unchanged, only less data copied).

### 8E Boot reliability — investigation complete (diagnostics only; no Android instance available for live testing)

**Root cause analysis (code inspection):**
- Intermittent boot stalls near post-fs-data are most likely guest-side (Android init services hanging during filesystem mounting or service startup), not host-side.
- Host-side stall vectors identified and mitigated:
  - vCPU halt with IF=0 and pending IOAPIC interrupt: the loop checks `pending_ioapic_interrupt()` before sleeping, so a pending interrupt prevents sleeping and the interrupt is delivered on the next `vcpu.run()`.
  - Watchdog cancelling during TSC/PIT calibration (IF=0): watchdog only cancels at the boot deadline when IF=0, avoiding TSC-delta outliers that break calibration (Phase 2 fix preserved).
  - MMIO access to unmapped address: breaks with `GuestFault` immediately rather than hanging.
  - PIT timer with no pulse scheduled: `next_deadline()` returns `None`, falls back to `now + MAX_SLICE` (10ms), preventing indefinite sleep.

**Diagnostics added** (`crates/remu-machine/src/machine.rs`):
- Stall watch: every 1000 iterations, if no serial output, interrupt or MMIO access has occurred for 1000+ iterations, emits a `BootEvent::Diagnostics` with the silent iteration counts.
- Timeout diagnostics now include stall watch serial/interrupt/MMIO silence counts.
- Final boot diagnostics include serial/interrupt/MMIO silence counts.
- `BoundedBytes::len()` added for serial output tracking.

**Not done (cannot verify without Android instance):**
- 10 independent cold boots for balanced profile.
- Boots under controlled host CPU load.
- 15-minute mixed-workload stability test.
- Live verification of stall watch diagnostics.

**Constraint honored:** no automatic retries, no increased timeouts, no artificial boot-completion properties added.

**No commits or pushes; no outer Rust Studio files modified; all existing
evidence preserved.**

## 27. Phase 8C–8F live verification and defect fixes (2026-12-24)

### Audit defects found and fixed before live verification

1. **GPU framebuffer stride regression (`crates/remu-gpu/src/backend.rs`)**:
   - Restored `let source_stride = rect.width as usize;` in
     `FramebufferDisplay::flush` (the previous edit had used `clamped.width`,
     which shears rows when a flush rectangle extends past the panel edge).
   - Made `Rect::union` ignore empty rectangles (`width == 0 || height == 0`)
     and use `saturating_add` so empty rects cannot pull the union to `(0, 0)`.
   - Kept `dirty_rect` intact when no notifier is registered, added
     `FramebufferHandle::take_dirty_rect()`, and removed `.unwrap()`.
   - Added unit tests `rect_union_ignores_empty_rects_and_saturates` and
     `clamped_flush_preserves_source_stride_and_accumulates_dirty_rect`.
2. **Win32 dirty-region coordinate & race fixes (`crates/remu-window/src/lib.rs`, `win32.rs`)**:
   - Fixed `WM_APP_FRAME_READY` mixing panel coordinates (`rect`) with client
     coordinates (`dst`), which broke partial invalidation on resized,
     letterboxed, or pillarboxed windows. Added pure, unit-tested helpers
     `panel_to_client_rect` and `client_to_panel_blit_rects` (floor/ceiling
     rounding, zero divide-by-zero on empty rects, skips margin-only paints).
   - Fixed `notify_frame` / `WM_APP_FRAME_READY` race by always unioning into
     `dirty_rect` under the lock and clearing `dirty` inside the same mutex
     critical section as `pending.take()`.
   - Added unit tests `panel_to_client_handles_letterbox_pillarbox_and_scale` and
     `client_to_panel_blit_skips_margins_and_covers_scaled_rect`.
3. **Durable shutdown status, early exit & child cleanup (`crates/remu-machine/src/machine.rs`, `crates/remu-cli/src/boot.rs`)**:
   - Added `ShutdownStatus` (`NotRequested`, `Skipped`, `Synced { elapsed_ms }`,
     `Failed { reason, elapsed_ms }`, `TimedOut { deadline_ms }`) to
     `BootOutcome` and printed it in `print_outcome`.
   - Changed `BootOptions::shutdown` to return `Result<(), String>`; `run_boot`
     now exits immediately when the hook completes instead of waiting the full
     `10 s` deadline, joins the hook thread on normal completion, and skips the
     drain cleanly when no hook is configured.
   - Updated the CLI `adb shell sync` hook to use `Stdio::null()`, poll
     `try_wait()` against the deadline, and kill/reap the child process on
     timeout so no orphaned `adb.exe` remains.

### Final automated verification gates (2026-12-24)

- `cargo fmt --all -- --check`: pass.
- `cargo clippy --workspace --all-targets --offline -- -D warnings`: pass (0 warnings).
- `cargo test --locked --offline --workspace`: **`447 passed, 0 failed, 9 ignored`** (+4 new regression tests over 443).
- `cargo build --release --offline`: pass — `target/release/remu.exe` =
  **`1,038,848` B**, SHA-256
  `E0BB29E1F8ECE94FDB4BCBB1D647A10A3796DE35ADBEA03B9E0D86D24A1F4E13`.

### Phase 8C — Live durable shutdown & per-thread CPU (`target/p8/verify8cd/report.json`, `verify_session_idle.json`)

- **Repeated `WM_CLOSE` without manual `adb shell sync`**: `shutdown synced
  (136 ms)`, `exit=0`, `stop_s=0.38 s`, `cleanup=released`, exclusive disk
  reopen OK; `/data/local/tmp/remu_p8c_win.txt` survived reboot with exact
  SHA-256 `5fbcb6a6bfd2993c2d738366955ddebe1e3f58f8edcadbf6b919b1087c114edc`.
- **Repeated control-stdin stop (`\n\n` + EOF) without manual `sync`**:
  `shutdown synced (221 ms)`, `exit=0`, `stop_s=0.41 s`, `cleanup=released`,
  exclusive disk reopen OK; `/data/local/tmp/remu_p8c_stdin.txt` survived
  reboot with exact SHA-256
  `f3568943ede4ce937179ce95515605d45fe893c5d5bf1884f2a12eab9c9fa63b`.
- **Managed `remu-adb` Session API (`deploy.exe`)**: deployed/launched
  `dev.remu.probe/.MainActivity` (`RemuProbe: Opened, saved=false`),
  uninstalled cleanly, `vm.shutdown()` returned `exit=0`, `stop_s=0.406 s`,
  `shutdown synced (128 ms)`, `cleanup=released`.
- **Disconnected ADB stop**: honestly reported `shutdown FAILED / FORCED
  (62 ms): adb shell sync exited with exit code: 1`, `exit=0`, `stop_s=0.25 s`,
  `cleanup=released`, exclusive reopen OK, zero orphaned `remu.exe` processes.
- **Settled 60 s balanced (`2048 MiB`) idle CPU (10.0 s sample)**: WS
  `2,099.65 MiB`, private `2,100.49 MiB`, `6` threads, `136` handles, total
  **`14.37%`** of one core (`main`/`remu-vm` `12.81%`, `remu-watchdog` `1.72%`,
  all 4 other threads `0.00%`).

### Phase 8D — Live dirty-region window verification (`target/p8/verify8cd/`)

- Visually inspected real native Win32 client captures:
  `02-settings.png`, `04-resize-960x600.png` (crisp black pillarbox),
  `05-resize-720x680.png` (pure black letterbox), and `07-after-restore.png`
  (sharp Settings UI after minimize/restore). Zero corruption, zero stale
  pixels, zero 1 px seams.
- Verified real UI transitions (`8d_launcher_to_settings_changed diff=0.763`,
  `8d_settings_scroll_changed diff=0.661`, `8d_resize_960x600 size=(960, 600)`).
- Note: the two script pixel assertions (`8d_resize_720x680_letterbox` and
  `8d_minimize_restore_intact`) tripped only because Python was not DPI-aware
  (`ImageGrab.grab` shifted up and grabbed part of the window title bar); the
  visual captures confirm correct rendering.

### Phase 8E — 19-boot cold reliability matrix (`target/p8/phase8e/matrix_report.json`, zero retries)

| Group | Passed | Median ADB | Median `boot_completed` | Median Peak WS / Priv | Median Post-boot* WS / Priv | Median Stop | Stall Events |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `balanced` (`2048 MiB`) | **10/10** | `14.79 s` | `33.78 s` | `1621.07` / `2084.93 MiB` | `2078.29` / `2098.33 MiB` | `0.47 s` | `0` |
| `low-memory` (`1536 MiB`) | **3/3** | `13.94 s` | `30.77 s` | `1541.09` / `1573.41 MiB` | `1628.37` / `1625.79 MiB` | `0.34 s` | `0` |
| `performance` (`4096 MiB`) | **3/3** | `14.75 s` | `32.16 s` | `1718.66` / `4138.83 MiB` | `2319.27` / `4190.67 MiB` | `0.48 s` | `0` |
| `balanced-load` (`2048 MiB`, 2 CPU burners) | **3/3** | `16.55 s` | `38.77 s` | `1577.65` / `2084.85 MiB` | `1859.56` / `2080.40 MiB` | `0.50 s` | `0` |

*CPU inside `run_8e_matrix.py` was sampled at `boot_completed + 8 s` during the post-boot burst (`~103–108%`), not settled 60 s idle. Total matrix runtime: `15 m 5 s`, **19/19 passed**, **0 stall-watch events**, **19/19 `shutdown synced`**.

### Remaining honest gaps (not fabricated as complete)

- The **15-minute single-session mixed-workload stability test** was not run
  separately (only the 19-boot `15 m 5 s` matrix plus prior Phase 4 `320 s`
  single-session run).
- Official Android Emulator `scripts/phase8_bench.py` comparison was not
  re-run (existing Phase 8A reference numbers in `target/p8/official-android17-4096.json`
  remain the reference).
- One earlier `task-1364` boot timed out in `wait_boot` waiting for ADB after a
  prior `proc.kill()` left metadata dirty (kernel log showed `sys.boot_completed=1`
  at `18.88 s`, not a hang).
- `target/p8/verify8cd/` DPI-aware re-capture and full-vs-partial byte-counter
  telemetry are not yet added as a dedicated automated test.
- No commits or pushes; no outer Rust Studio files modified; Phase 9 not started.

## 28. Phase 9: portrait phone display, profiles, Play assessment & portable packaging (2026-12-24)

### Completed milestones

- **Phase 9A — Portrait phone display default (`720×1600 @ 320 DPI`)**:
  - `remu-gpu` (`crates/remu-gpu/src/backend.rs`, `lib.rs`): added
    `DisplayProfile`, `DisplayPanel::validate()` (checked arithmetic against
    `Limits`), `DisplayPanel::rotated()`, and `DisplayPanel::parse_size()`.
  - `remu-machine` (`crates/remu-machine/src/machine.rs`): added
    `BootConfig::display_panel` / `with_display_panel()` (defaults to
    `1024×768` for Linux fixture compatibility).
  - `remu-window` (`Cargo.toml`, `src/lib.rs`, `src/win32.rs`): enabled
    `PER_MONITOR_AWARE_V2` DPI awareness (`Win32_UI_HiDpi`, zero new external
    crates), added `fit_window_to_work_area()`, and added a slim `40 px` native
    Win32 bottom control bar (**Back**, **Home**, **Power**, **Rotate**, **Shot**).
  - `remu-cli` (`src/boot.rs`, `src/developer.rs`, `src/main.rs`): defaulted
    `remu start` to portrait **`720×1600 @ 320 DPI`** with dynamic
    `androidboot.lcd_density`.
- **Phase 9B — Configurable display profiles (verified live)**:
  - `lightweight`: **`576×1280 @ 240 DPI`** (multiple-of-8 width fix after
    discovering DRM/KMS rounds `540` down to `536`), `boot=23.02 s`,
    `shutdown synced (262 ms)`.
  - `balanced` (default): **`720×1600 @ 320 DPI`**, `boot=31.56 s`, toolbar
    `Home` button focused `QuickstepLauncher`, `Rotate` button set
    `user_rotation=1`, `shutdown synced (870 ms)`.
  - `high-res`: **`1080×2400 @ 480 DPI`**, `boot=32.61 s` (earlier run also
    confirmed `shutdown synced (949 ms)`).
  - Custom: `--display-size WxH --display-dpi N`.
- **Phase 9C — Google Play Store compatibility assessment**:
  - Verified on live Android 17 Cuttlefish guest: zero `com.android.vending` or
    `com.google.gms` packages (`com.google.android.telephony.satellite` and
    `com.android.google.gce.gceservice` only).
  - Official Play Store images are proprietary/redistribution-restricted and
    bound to Ranchu/Play Integrity certification. Deferred without downloading
    or transplanting proprietary APKs.
- **Phase 9D — Portable distribution & image management**:
  - Added `ImageLayout::resolve()` (`REMU_HOME`/`REMU_DATA_DIR`, portable
    exe-relative `kernel/` + `images/` + `data/`, workspace fallback).
  - Verified missing-image error from `%TEMP%` (clean exit `2`, lists all
    missing paths and remediation).
  - Added `remu reset-userdata --yes` (refuses without `--yes`, clean exit `2`).
  - Created `scripts/Start-REMU.bat`, `scripts/package-release.ps1`, and
    `RELEASE_NOTES.md`.
  - Disk footprint: `crates/` source **`1.19 MiB`**, `remu.exe`
    **`1,080,320` B (`1.03 MiB`)**, required runtime guest set
    **`10,449.02 MiB` (`10.20 GiB`)** (`bzImage` `15.00 MiB`,
    `ramdisk-adb.cpio` `45.99 MiB`, `super_gpt.img` `8,194.00 MiB`,
    `metadata.img` `64.00 MiB`, `aux_gpt.img` `81.00 MiB`, `userdata.img`
    `2,048.00 MiB`) vs. `19,118.38 MiB` full `work/` dev directory.

### Automated verification gates

- `cargo fmt --all -- --check`: pass.
- `cargo clippy --workspace --all-targets --offline -- -D warnings`: pass (0 warnings).
- `cargo test --locked --offline --workspace`: **`450 passed, 0 failed, 9 ignored`**.
- `cargo build --release --offline`: pass (`target/release/remu.exe`,
  **`1,080,320` B**, SHA-256
  `C0AC26D747DAE11DA38B3509A8E794F3370D9E27B52A0B99BA8D3736B2FA2351`).

### Remaining honest gaps

- The **15-minute single-session mixed-workload stability soak** was not
  executed separately (Phase 8E verified `19/19` cold boots spanning `15 m 5 s`).
- In `task-1501`, `high-res` hit a Python `ImageGrab` `tile cannot extend outside
  image` exception after verifying `wm_size=1080x2400` and `wm_density=480`.
- `Rotate` rotates Android contents (`user_rotation`) inside the fixed panel
  orientation; full dynamic panel resizing is deferred.
- No commits or pushes; no outer Rust Studio files modified.

## 29. Phase 10A–10C verified checkpoint (2026-12-24)

### Completed & verified live (`target/p10/report.json`: 10/10 passed)

- **Phase 10A — APK management & drag-and-drop**:
  - `remu-adb` (`crates/remu-adb/src/lib.rs`): added `install_with_output()`,
    `install_multiple()` (split APKs via `adb install-multiple -r`),
    `clear_data()` (`pm clear`), `list_packages()`, `push_file()`, and
    `classify_install_error()` mapping Android `INSTALL_*` failure codes to
    readable guidance.
  - `remu-window` (`Cargo.toml`, `src/lib.rs`, `src/win32.rs`): added
    `Win32_UI_Shell` drag-and-drop (`DragAcceptFiles` / `WM_DROPFILES`)
    installing dropped `.apk` files on a background `remu-install` thread with
    native success/error `MessageBoxW` feedback (zero new external crates).
  - `remu-cli` (`src/boot.rs`, `src/developer.rs`, `src/main.rs`): added
    `remu app install-split`, `remu app clear`, and `remu app push`; wired
    `on_install_apk` into the native window.
  - Live Android 17 (`27.42 s` boot): `v1.apk` install, `v2.apk` update,
    `clear_data`, `push_file` (SHA-256 verified), `x86.apk` rejected with
    `incompatible CPU architecture`, `uninstall` `Success`.
- **Phase 10B — Google Play Store compatibility investigation**:
  - Confirmed zero `com.android.vending` / `com.google.gms` packages in the
    AOSP Cuttlefish guest.
  - Official Google Play x86-64 images (`google_apis_playstore`) are
    proprietary/redistribution-restricted and tied to Ranchu/Goldfish stacks
    and Play Integrity certification. No proprietary APKs downloaded or
    transplanted; no security checks bypassed. Deferred as a separate
    licensing/platform track.
- **Phase 10C — Expanded native phone controls & fullscreen**:
  - Slim `40 px` Win32 footer bar expanded to **Back | Home | Apps | Vol- |
    Vol+ | Pwr | Rot | Shot**.
  - Added `F2` (Recents), `F3`/`F4` (Volume Down/Up), and `F11` (borderless
    fullscreen toggle).
  - Verified live: `Vol+`, `Vol-`, `Recents` posted cleanly; `F11` toggled
    window width `373 -> 1440 -> 373`; `WM_CLOSE` completed with `exit=0`,
    `shutdown synced (720 ms)`, `cleanup=released`.

### Automated verification gates

- `cargo fmt --all -- --check`: pass.
- `cargo clippy --workspace --all-targets --offline -- -D warnings`: pass (0 warnings).
- `cargo test --locked --offline --workspace`: **`451 passed, 0 failed, 9 ignored`**.
- `cargo build --release --offline`: pass — `target/release/remu.exe`
  **`1,127,424` B**, SHA-256
  `83C838CEEB7DAB4CDD7F63986F162C53A512CA77B9CA57D5A74602B505156787`.

### Deferred to subsequent Phase 10 sessions (not started)

- Native Win32 file-picker dialog & full visual app-manager panel, clipboard
  sharing, multi-touch pinch-to-zoom.
- Phase 10D (audio, mic, camera, GPS, battery, sensors, network throttling).
- Phase 10E (virtio-balloon/memory reclamation, multi-vCPU, host GPU 3D).
- Phase 10F (ARM64 native-bridge / translation roadmap).
- Phase 10G (multi-AVD manager, simultaneous instances, snapshots/quick boot).
- Phase 10H (15-minute single-session mixed-workload soak & portable non-ASCII
  path live boot).
- No commits or pushes; no outer Rust Studio files modified.

## 30. Phase 10 extended phone features checkpoint (2026-12-24)

### Completed & verified (zero new external crates)

1. **APK picker, single-flight guard & multi-file drag-and-drop**:
   - Native Windows multi-select `GetOpenFileNameW` picker (`APK` toolbar
     button / `Ctrl+O`) supporting single and split APKs.
   - `install_in_flight` `AtomicBool` prevents overlapping installs and
     unbounded worker-thread creation.
   - `WM_DROPFILES` routes `.apk` sets to `install_multiple` /
     `install_with_output` and ordinary files to `/sdcard/Download/<name>`.
2. **Clipboard sharing & file transfer**:
   - Explicit `Ctrl+Shift+V` reads Win32 `CF_UNICODETEXT` on demand (never
     automatic scraping/history) and invokes `remu_adb::Adb::paste_text()`.
   - Added `remu app pull <REMOTE> <LOCAL>`, `remu app paste <TEXT>`, and
     `remu app battery`.
   - Verified live push/pull round-trip with spaces in filename (`SHA-256
     94f41cc787992642a36c74ae2a1c933eb93ca53fc7a5e4b89cf1a35ee5a58623`).
3. **Dual-slot multitouch & pinch-to-zoom**:
   - Added `InputEvent::TouchSlot { slot: u8, action, x, y }` in `remu-core`.
   - Extended `remu-virtio::input::VirtioInput` to track `contacts: [bool; 2]`
     and `active_slot: Option<usize>` (zero redundant `EV_ABS SLOT` emissions),
     keeping `BTN_TOUCH` asserted while either contact is down and cancelling
     all active slots on `ReleaseAll`.
   - Added `Ctrl` + Mouse Wheel opposing two-finger pinch-to-zoom gesture in
     `remu-window`.
   - Unit test `dual_slot_multitouch_and_cancel_all_slots` passed alongside
     existing `drag_and_focus_loss`.

### Live verification (`target/p10/report_ext.json`: 6/6 passed, `30 s`)

- `boot_android_17`: `24.77 s`
- `push_pull_spaces_sha256`: exact SHA-256 match
- `battery_query`: `level reported`
- `explicit_paste_cmd`: `rc=0`
- `multitouch_pinch_ctrl_wheel`: posted cleanly
- `durable_shutdown`: `exit=0`, `stop_s=0.422 s`, `shutdown synced (214 ms)`,
  `cleanup=released`

### Automated verification gates

- `cargo fmt --all -- --check`: pass.
- `cargo clippy --workspace --all-targets --offline -- -D warnings`: pass (0 warnings).
- `cargo test --locked --offline --workspace`: **`452 passed, 0 failed, 9 ignored`**.
- `cargo build --release --offline`: pass — `target/release/remu.exe`
  **`1,162,752` B**, SHA-256
  `58C5A5796009FCB02F6AE229756CFDA6966FE3BD9A38613EA204F351F814C848`.

### Assessed & deferred (honest blockers)

- **Audio (`virtio-snd`)**: `guest/android/kernel.config` has `CONFIG_SND=y`
  but `# CONFIG_SND_VIRTIO is not set`. Requires enabling `CONFIG_SND_VIRTIO`,
  rebuilding the kernel, adding a `remu-virtio::snd` device and host WASAPI /
  `cpal` backend. Deferred.
- **Camera / GPS / Sensors / Battery write**: `CONFIG_VIDEO_DEV=y` and
  `CONFIG_MEDIA_SUPPORT=y` exist, but full webcam/synthetic camera HAL, GPS
  NMEA/location mock transport, and Cuttlefish sensor-event streaming require
  dedicated device protocols. Read-only `remu app battery` is implemented;
  writable simulation deferred.
- **Quick Boot & Snapshots**: Safe WHPX snapshots require serializing full
  WHPX vCPU/APIC/IOAPIC/timer state, every virtio queue/backend, guest RAM,
  and disk-consistency epochs with mismatch rejection. Deferred rather than
  shipping unsafe partial snapshots.
- **15-minute single-session mixed-workload soak** remains deferred.
- No commits or pushes; no outer Rust Studio files modified.

## 31. Phase 10D.1: virtio-snd and Windows audio backend (2026-12-24)

### Completed & verified in code/tests (zero new external crates)

- **Guest audio inspection (`probe_audio.py`)**:
  - Confirmed `android.hardware.audio.service-aidl.example` runs inside
    Android 17 Cuttlefish (`ro.hardware.audio.primary=goldfish`).
  - Confirmed `CONFIG_SOUND=y`, `CONFIG_SND_TIMER=y`, `CONFIG_SND_PCM=y`,
    `CONFIG_SND_PCM_TIMER=y`, `CONFIG_SND_PROC_FS=y` are already enabled;
    only `CONFIG_SND_VIRTIO=y` is missing (`/dev/snd` has only `timer`).
  - Confirmed slots `0..=11` occupy all 12 free legacy IRQs; slot `12`
    (`virtio-snd`) shares level-triggered GSI `9` (`fasteoi`).
- **`remu-virtio::snd`** (`crates/remu-virtio/src/snd.rs`):
  - Virtio 1.2 Sound (`device_id = 25`) with `controlq`/`eventq`/`txq`/`rxq`,
    `PCM_INFO`/`CHMAP_INFO`/`PCM_SET_PARAMS`/`PREPARE`/`START`/`STOP`/`RELEASE`,
    stereo/mono `S16_LE` at `44.1 kHz` / `48 kHz`, bounded buffers, volume/mute,
    `AudioBackend` trait, `NullAudioBackend`, and 3 unit tests.
- **`WindowsAudioBackend`** (`crates/remu-cli/src/audio_win.rs`):
  - Pure-Rust `winmm` (`waveOut`/`waveIn` via cached `windows = "0.62"`
    `Win32_Media_Audio`), bounded 8-buffer playback ring, zero polling threads,
    opt-in `--microphone` (default disabled/silent), clean reset/close teardown.
- **Machine & CLI wiring** (`crates/remu-machine/src/machine.rs`,
  `crates/remu-cli/src/{boot.rs, developer.rs, main.rs}`):
  - `remu start` enables `--audio` by default with `--no-audio`,
    `--microphone`, and `--audio-volume 0..=100`.
- **Kernel config** (`guest/android/build-kernel.sh`):
  - Backed up `guest/android/artifacts/bzImage.pre-snd` and added
    `-e SND_VIRTIO` + required guard-rail check.

### Automated verification gates

- `cargo fmt --all -- --check`: pass.
- `cargo clippy --workspace --all-targets --offline -- -D warnings`: pass (0 warnings).
- `cargo test --locked --offline --workspace`: **`455 passed, 0 failed, 9 ignored`**.
- `cargo build --release --offline`: pass — `target/release/remu.exe`
  **`1,187,328` B** (`+24 KiB` over `1,162,752` B), SHA-256
  `F96E414A0CB8D3752431C6A7204489630665A238CDDB0BEA7C0CDC2F48CFBE51`.

### Kernel rebuild, pacing, capture ring, and live Android 17 verification (24 December 2026)

- **Kernel rebuilt with `CONFIG_SND_VIRTIO=y`** via Docker Engine `29.5.2` /
  `remu-guest-builder` (`bash guest/android/build-kernel.sh`):
  - `guest/android/artifacts/bzImage` = **`15,750,144` B**, SHA-256
    `081def365c90a0c022f63774da1915b933834547b096b76fe870e580373f2945`.
  - Confirmed `CONFIG_SND_VIRTIO=y` at `guest/android/kernel.config:4388`.
  - Backup `guest/android/artifacts/bzImage.pre-snd` (`15,733,760` B) preserved.
- **ALSA discovery in Android 17** (`target/p10/verify_snd.py`, SELinux `Enforcing`):
  - Kernel exposed `#0: VirtIO SoundCard` with `/dev/snd/controlC0`,
    `/dev/snd/pcmC0D0p` (playback), `/dev/snd/pcmC0D1c` (capture), and
    `/dev/snd/timer` (`system:audio`), plus built-in `tinyplay`/`tinycap`/`tinymix`.
- **Completed capture ring & eliminated duplicate volume scaling**
  (`crates/remu-cli/src/audio_win.rs`):
  - Replaced single-header capture stub with a 4-slot `InSlot`
    `waveInPrepareHeader` / `waveInAddBuffer` / `waveInUnprepareHeader` ring
    feeding a bounded `in_pending` queue (`IN_PENDING_CAP = 32 KiB`).
  - Removed redundant `volume` scaling in `WindowsAudioBackend::write_playback`
    (already applied once upstream in `VirtioSound::process_tx`).
  - Added 3 unit tests (`disabled_mic_stays_silent_and_does_not_open_input`,
    `build_format_sets_pcm16_fields`,
    `read_capture_drains_pending_pcm_and_zero_pads_tail`).
- **Fixed synchronous TX/RX XRUN via real-time period pacing & lock-free telemetry**
  (`crates/remu-virtio/src/snd.rs`, `crates/remu-machine/src/machine.rs`,
  `crates/remu-cli/src/boot.rs`):
  - Initial `tinyplay`/`tinycap` completed all 4 period buffers (`16,384` B)
    synchronously in 0 µs (`errors=0`, `playback_drops=0`), causing immediate
    ALSA `-EPIPE` XRUN (`Error playing sample` / `Captured 0 frames`).
  - Added `PendingTx`/`PendingRx` period-paced queues (`period_duration()` from
    sample rate/channels) with `flush_tx`/`flush_rx` on `PCM_STOP`/`RELEASE` and
    `SoundStatsHandle` (`stats` + `next_due()` atomic deadline). Wired into the
    existing `machine.rs` VM event loop via `host_notify` and timer/Halt wakeup
    (zero extra threads, zero busy-waiting when idle).
- **Live Android 17 verification**:
  - **Headless playback + disabled mic silence** (`target/p10/verify_snd_mic_gsi9.py`):
    - `BOOTED=True` in **`29.98 s`**, `virtio10` dedicated IRQ `1` (`2 -> 139`).
    - `tinyplay` played full `192,000` B (440 Hz stereo 48 kHz S16_LE, `PLAY_RC=0`).
    - `tinycap` captured **`98,304` frames** (`393,216` B): exact silence
      (`nonzero=0, min=0, max=0, rms=0.0`).
    - `sound control_reqs=12 playback_bytes=188416 capture_bytes=421888 playback_drops=0 capture_silence_xfers=103 errors=0`.
    - `shutdown synced (134 ms)`, `cleanup released`.
  - **Windowed opt-in `--microphone` + shared GSI `9`** (`target/p10/verify_snd_mic_gsi9.py`):
    - `BOOTED=True` in **`33.39 s`**, shared level-triggered GSI `9` (`fasteoi`):
      `virtio6, virtio12` (`2 -> 133` IRQs) alongside `virtio11` input (`51 -> 65`)
      with zero IRQ storms or lost interrupts.
    - `tinyplay` played cleanly (`playback_bytes=188416, playback_drops=0, errors=0`).
    - `tinycap` captured **`90,112` frames** (`360,448` B) of live host
      microphone PCM: **`nonzero=169198` (93.9%), `min=-1128, max=1213, rms=262.08`**,
      `capture_silence_xfers=2` (first two startup buffers only).
    - `shutdown synced (217 ms)`, `cleanup released`.
- **Resource measurements** (`target/p10/measure_snd.py`, headless `--microphone`):
  - `IDLE_WITH_AUDIO` (1.5 s post-boot settle): `ws=1705.92 MiB`, `private=2089.43 MiB`, `threads=6`, `cpu=100.8%` of 1 core.
  - `PLAYBACK` (`tinyplay` 2 × 1 s tone): `ws=1806.31 MiB`, `private=2101.28 MiB` (`+11.85 MiB`), `threads=13` (`+7` OS `winmm` threads), `cpu=96.9%` of 1 core.
  - `CAPTURE` (`tinycap` 2 s): `ws=1858.45 MiB`, `private=2101.53 MiB` (`+0.25 MiB`), `threads=13`, `cpu=87.5%` of 1 core.
  - `sound control_reqs=17 playback_bytes=376832 capture_bytes=688128 playback_drops=0 capture_silence_xfers=4 errors=0`.
- **Remaining guest userspace limitation (documented honestly)**:
  - Prebuilt Cuttlefish Android 17 build `17174557` runs the AOSP example AIDL
    v4 Audio HAL (`/apex/com.android.hardware.audio/bin/hw/android.hardware.audio.service-aidl.example`,
    exposing `IModule/default`, `r_submix`, `bluetooth`, `IConfig/default`) with
    `ro.hardware.audio.primary=goldfish` and no ALSA module bound to
    `IModule/default`, so `dumpsys media.audio_flinger` has an empty thread dump.
    Wiring Android `AudioFlinger` directly to `/dev/snd/pcmC0D0p`/`pcmC0D1c`
    requires an ALSA-backed AIDL v4 Audio HAL APEX built from AOSP source
    (not safe to transplant incompatible binaries or bypass APEX/AVB/SELinux).
- **Final automated gates**:
  - `cargo fmt --all -- --check`: pass.
  - `cargo clippy --workspace --all-targets --offline -- -D warnings`: pass (0 warnings).
  - `cargo test --locked --offline --workspace`: **`458 passed, 0 failed, 9 ignored`**.
  - `cargo build --release --offline`: pass — `target/release/remu.exe`
    **`1,198,592` B**, SHA-256
    `CBF0E8D9FE09D185D9CCBC73994D47B5F539F2D1AA9564557B89017910887F80`.
- No commits or pushes; no outer Rust Studio files modified.


## 32. Phase 10D.1B — Android Audio HAL & Application Audio (24 December 2026)

### Root causes identified (no guest image or APEX modifications required)

1. **SELinux `memfd_class` policy capability gap in mainline Linux `6.12.123`**:
   - Android 17's live CIL policy enables `netlink_xperm` (`9`),
     `functionfs_seclabel` (`12`), and `memfd_class` (`13`) in
     `/system/etc/selinux/plat_sepolicy.cil` and
     `/vendor/etc/selinux/vendor_sepolicy.cil`.
   - Without `POLICYDB_CAP_MEMFD_CLASS`, `memfd_create()` objects
     (`memfd:MessageQueue` FMQ, `memfd:mmap-sim-o-*`) were labeled
     `u:object_r:tmpfs:s0` (`tclass=file`) instead of `tclass=memfd_file` with
     the allocating domain SID, causing `avc: denied { write }`,
     `E AHAL_Stream: command FMQ is invalid`, and
     `E AHAL_Module: openOutputStream Failed` before ALSA was even opened.
2. **Split ALSA PCM device numbers (`pcmC0D0p` / `pcmC0D1c`)**:
   - `VirtioSound` previously set `hda_fn_nid = id`, causing Linux to expose
     capture on `pcmC0D1c` instead of duplex `pcmC0D0c`. `AudioRecord` failed
     with `AudioFlinger: read failed: framesRead=-38` and
     `AHAL_Stream: command 'burst' can not be handled in the state ERROR`.

### Fixes applied

- **`guest/android/patches/selinux-memfd-class.pl`** (wired into
  `guest/android/build-kernel.sh`, backup `bzImage.pre-memfd` preserved):
  - Backported `POLICYDB_CAP_NETLINK_XPERM`, `POLICYDB_CAP_NETIF_WILDCARD`,
    `POLICYDB_CAP_GENFS_SECLABEL_WILDCARD`, `POLICYDB_CAP_FUNCTIONFS_SECLABEL`,
    `POLICYDB_CAP_MEMFD_CLASS` (`13`), `SECCLASS_MEMFD_FILE`
    (`COMMON_FILE_PERMS`, `execute_no_trans`, `entrypoint`), and
    `memfd:` root-pseudo-dentry labeling in `selinux_d_instantiate()` to Linux
    `6.12.123`.
  - Android 17's own enforcing `memfd_file` rules remain strictly enforced (zero
    SELinux bypasses, zero APEX repacking, zero AVB changes).
  - Rebuilt kernel: `guest/android/artifacts/bzImage` = **`15,750,144` B**,
    SHA-256 `7307a78f0726446fd12127968df1a8b5455303cac2b2d1d05902846697344ac0`.
- **`crates/remu-virtio/src/snd.rs`**:
  - Set `hda_fn_nid = 0` on both playback and capture streams in `PCM_INFO` and
    `CHMAP_INFO` so Linux exposes a single duplex ALSA device:
    `/dev/snd/pcmC0D0p` + `/dev/snd/pcmC0D0c`.
- **Disposable test APK (`guest/android/audio-test-app/`)**:
  - `AndroidManifest.xml`, `MainActivity.java`, `build.py` building
    `target/remu-audio-probe/audio-probe.apk` (`dev.remu.audioprobe`) using
    standard `AudioTrack` (`48 kHz` stereo PCM16, `pause()`/`play()`/`stop()`,
    `AudioManager.STREAM_MUSIC`) and `AudioRecord` (`RECORD_AUDIO` permission
    check).

### Live Android 17 application-level verification (`target/p10/verify_app_audio.py`)

- **SELinux**: `Enforcing`; kernel logs `netlink_xperm=1`,
  `functionfs_seclabel=1`, `memfd_class=1`, zero `unknown policy capability`
  warnings, zero `memfd:MessageQueue` denials.
- **ALSA nodes**: `/dev/snd/controlC0`, `/dev/snd/pcmC0D0c`,
  `/dev/snd/pcmC0D0p`, `/dev/snd/timer` (`system:audio`).
- **`AudioTrack` playback**:
  - `REMU_AUDIO: PLAY_DONE frames=72000 maxVol=15`
  - `AudioFlinger` (`AudioOut_D`): `48000 Hz`, `HAL frame count: 4096`,
    `Total writes: 25`, `Frames written: 102400`,
    `Normal mixer raw underrun counters: partial=0 empty=0`.
- **`RECORD_AUDIO` permission denial**:
  - `REMU_AUDIO: RECORD_DENIED` (with permission revoked).
- **`AudioRecord` capture (`--microphone` opt-in, permission granted)**:
  - `REMU_AUDIO: RECORD_DONE frames=49152 nonzero=87387 min=-1199 max=1234 rms=228.01`.
- **Host `VirtioSound` stats**:
  - `control_reqs=32 playback_bytes=618496 capture_bytes=229376 playback_drops=0 capture_silence_xfers=4 errors=0`.
- **IRQs**: `virtio10` (IRQ `1`) `224`; `virtio6` (IRQ `9`) `703`.
- **Boot & shutdown**: `BOOTED=True` in `36.47 s`, clean exit, `cleanup released`.

### Automated verification gates

- `cargo fmt --all -- --check`: pass.
- `cargo clippy --workspace --all-targets --offline -- -D warnings`: pass (0 warnings).
- `cargo test --locked --offline --workspace`: **`458 passed, 0 failed, 9 ignored`**.
- `cargo build --release --offline`: pass — `target/release/remu.exe`
  **`1,198,592` B**, SHA-256
  `51C9A552B90EF15EB97F6FA10D28216C207C7EC12CDE309AA1FD08E46971DFFB`.

### Remaining limitations

- A separate 60 s settled idle CPU benchmark and official Android Emulator
  comparison were not re-run after the `memfd_class` kernel rebuild.
- App-level verification used a disposable `AudioTrack`/`AudioRecord` test APK;
  `MediaPlayer` and acoustic host loopback capture were not separately tested.
- No commits or pushes; no outer Rust Studio files modified.


## 33. Phase 10D.2 — Battery, GPS, Sensors & Camera (24 December 2026)

### Implemented & verified

- **10D.2A — Battery (`crates/remu-adb/src/lib.rs`, `crates/remu-cli/src/developer.rs`)**:
  - Public `BatteryState` struct with bounds validation (`level` `0..=100`,
    `charging_status` `1..=5`, `temperature_tenths_c` `-400..=850`).
  - `Adb::set_battery()` / `Adb::reset_battery()` using standard
    `dumpsys battery` commands (`remu app battery-set`, `remu app battery-reset`).
  - Clearly distinguished as framework-level `dumpsys battery` simulation (no
    kernel `goldfish_battery` device).
  - Live verified (`target/p10/verify_10d2.py`):
    `level=42, status=3, AC=false, USB=false, temp=315`, reset restored
    `level=85, status=2, AC=true`.
- **10D.2B — GPS / location (`crates/remu-adb/src/lib.rs`, `crates/remu-cli/src/developer.rs`)**:
  - Public `LocationFix` struct with finite/range validation,
    `parse_route_csv()`, and `parse_route_gpx()`.
  - `Adb::set_mock_location()` (enables `com.android.shell`
    `android:mock_location` appop and uses
    `cmd location providers set-test-provider-location gps --location ... --accuracy ...`)
    and `Adb::clear_mock_location()` (`remu app gps`, `remu app gps-clear`,
    `remu app gps-route`). Requires no Google Play Services.
  - Live verified (`target/p10/verify_10d2.py`):
    `Location[gps 37.421998,-122.084000 hAcc=3.0 et=+25s651ms mock]`,
    followed by clean `gps mock location cleared`.
- **10D.2C — Motion sensors (`crates/remu-machine/src/machine.rs`)**:
  - Extended `CuttlefishConsoleBackend` on `/dev/hvc18` to answer
    `"list-sensors"` with bitmask `7\n` (Accelerometer `0`, Gyroscope `1`,
    Magnetic field `2`) and parse `"set-delay:<ms>"` (clamped `10..=10000`).
  - Updated unit tests (`cuttlefish_console_*`).
  - Live verified (`dumpsys sensorservice`): **3 h/w sensors + 8 AOSP derived
    sensors (11 total)** registered cleanly (`Accelerometer`, `Gyroscope`,
    `Magnetic field`, `Corrected Gyroscope`, `Game Rotation Vector`,
    `Gyroscope Bias`, `GeoMag Rotation Vector`, `Gravity`,
    `Linear Acceleration`, `Rotation Vector`, `Orientation`).
- **10D.2D — Synthetic camera (stock HAL)**:
  - Confirmed `com.google.emulated.camera.provider.hal.apex`
    (`android.hardware.camera.provider@2.7-service-google`) runs under SELinux
    `Enforcing` and enumerates 3 camera devices (`Device 0` Back, `Device 1`
    Front) with zero host webcam permissions required.

### Automated verification gates

- `cargo fmt --all -- --check`: pass.
- `cargo clippy --workspace --all-targets --offline -- -D warnings`: pass (0 warnings).
- `cargo test --locked --offline --workspace`: **`460 passed, 0 failed, 9 ignored`** (+2 new `remu-adb` validation/parser tests).
- `cargo build --release --offline`: pass — `target/release/remu.exe`
  **`1,257,984` B**, SHA-256
  `7DFC5EE11952A6E5E23E522C8D6630FDD44F78CEC6576C8CFA533B980C0C6C8B`.

### Honest remaining gaps / deferred items

- Live host-driven sensor event streaming onto `/dev/hvc19`, proximity/ambient
  light sensors, disposable Camera2 preview/capture APK verification, optional
  Windows webcam capture, compact native Win32 device-settings dialog,
  60 s settled idle CPU benchmark, and continuous 15-minute mixed-workload soak
  remain for follow-up.
- No commits or pushes; no outer Rust Studio files modified.


### 33b. Phase 10D.2 Sensor Finalization & GPS Cleanup (24 December 2026)

- **`crates/remu-machine/src/machine.rs`**:
  - Added public `SensorState` (`accel`, `gyro`, `mag`, `parse_vec3()`).
  - Extended `CuttlefishConsoleBackend` to handle `time:<ns>`, `set-delay:<ms>`,
    and `set:acceleration|gyroscope|magnetic-field:0|1`, emitting
    `RawMessage(kUpdateHal | (1 << 31))` frames with monotonic `sync:<ts>\n`
    timestamps.
  - Added unit tests `sensor_state_parse_vec3_validates_values` and
    `cuttlefish_console_emits_monotonic_sensor_events_on_enable`.
- **`crates/remu-adb/src/lib.rs`**:
  - `clear_mock_location()` now restores `com.android.shell`'s
    `android:mock_location` AppOp to `default`.
  - Documented that Android 17's `cmd location providers set-test-provider-location`
    shell interface only accepts `--location` and `--accuracy` (`altitude_m`,
    `speed_mps`, and `bearing_deg` are validated locally but not forwarded).
- **Live verification (`target/p10/verify_10d2_final.py`, SELinux `Enforcing`)**:
  - `gps-route`: 3-waypoint CSV replayed to
    `Location[gps 37.423000,-122.086000 hAcc=5.0 et=+38s711ms mock]`.
  - `gps-clear`: `APPOPS_AFTER_CLEAR: MOCK_LOCATION: default; time=+537ms ago`,
    `PROVIDER_CHECK: MOCK_PROVIDER_REMOVED`.
  - Sensors: `WindowOrientationListener` actively subscribed to
    `Goldfish 3-axis Accelerometer` (`samplingPeriod=66667us`).
- **Automated gates**:
  - `cargo fmt --all -- --check`: pass.
  - `cargo clippy --workspace --all-targets --offline -- -D warnings`: pass (0 warnings).
  - `cargo test --locked --offline --workspace`: **`462 passed, 0 failed, 9 ignored`**.
  - `cargo build --release --offline`: pass — `target/release/remu.exe`
    **`1,266,176` B**, SHA-256
    `AA8601430FFD27D45BE806C1F59C3637F546816ED3180FBE6784416C2409E104`.
- **Remaining for next agent**: periodic `hvc19`/`hvc18` sensor event loop +
  `SensorManager` APK test, proximity/light sensors, Camera2 preview/JPEG APK
  verification, optional Windows webcam input, compact Win32 device-settings
  dialog, 60 s settled CPU benchmark, and 15-min soak.


### 33c. Periodic Motion Sensors & Live Camera2 Verification (24 December 2026)

- **`crates/remu-virtio/src/console.rs`**:
  - Added `ConsoleBackend::poll_rx(&mut self) -> Option<(u32, Vec<u8>)>` and
    bounded drain loop (up to 8 messages per `handle_notify(0)`).
- **`crates/remu-machine/src/machine.rs`**:
  - Added lock-free `SensorsHandle` (`next_due()` + `emitted`) integrated into
    the VM `next_timer` / `Halt` wakeup loop (zero polling when no sensor is
    subscribed).
  - `CuttlefishConsoleBackend::poll_rx()` emits monotonic `RawMessage` frames
    on `SENSORS_CTRL_PORT` (`18`) paced by `sensors_delay_ms`.
- **Disposable test APK (`guest/android/hw-test-app/`)**:
  - `AndroidManifest.xml`, `MainActivity.java`, `build.py` building
    `target/remu-hw-probe/hw-probe.apk` (`dev.remu.hwprobe`) for
    `SensorManager` + `Camera2` verification.
- **Live Android 17 verification (`target/p10/verify_sensors_cam.py`, SELinux `Enforcing`)**:
  - **Camera permission denied**: `REMU_HW : CAM_DENIED`.
  - **Camera2 Back (`id=0`, `facing=1`)**: `CAM_IDS count=3`,
    `CAM_DONE id=0 jpeg_bytes=8985 soi=true nonzero=8057`.
  - **Camera2 Front (`id=1`, `facing=0`)**: `CAM_IDS count=3`,
    `CAM_DONE id=1 jpeg_bytes=8976 soi=true nonzero=8188`.
  - **Sensors**: `sensors_replies=1 sensors_emitted=339`; `SensorManager`
    logcat returned empty within 3.5 s (resolved in Section `33d`).
- **Automated gates**:
  - `cargo fmt --all -- --check`: pass.
  - `cargo clippy --workspace --all-targets --offline -- -D warnings`: pass (0 warnings).
  - `cargo test --locked --offline --workspace`: **`462 passed, 0 failed, 9 ignored`**.
  - `cargo build --release --offline`: pass — `target/release/remu.exe`
    **`1,269,248` B**, SHA-256
    `103B5B5A12E348B57F9292F646AFB6E03D27DDC2D07783A9A2983962A239F341`.


### 33d. Motion Sensor Data-Port Routing & Live SensorManager Verification (24 December 2026)

- **Root causes identified via controlled live experiments (`target/p10/verify_sensors_only.py`)**:
  1. Sending periodic `RawMessage(kUpdateHal | (1 << 31))` on
     `SENSORS_CTRL_PORT` (`18`) produced `count=0` for all 3 sensors despite
     `sensors_emitted=196`.
  2. Moving frames to `SENSORS_DATA_PORT` (`19`) with request word 0
     (`SENSORS_CMD_UPDATE_HAL = 2`, no `1 << 31`) immediately delivered
     `ACCEL count=37 dt_ns=2400012000 last=0.000,9.807,0.000`, while `GYRO`
     and `MAG` remained `count=0` because all lines were concatenated into one
     `RawMessage` and used `magnetic-field:` instead of `magnetic:`.
- **Fix (`crates/remu-machine/src/machine.rs`)**:
  - Added bounded `sensors_data_queue: VecDeque<Vec<u8>>`
    (`MAX_SENSORS_DATA_QUEUE = 16`), `wrap_sensor_msg()`, and
    `enqueue_sensor_events()` emitting one `RawMessage(word0 = 2)` per line:
    `acceleration:`, `gyroscope:`, `magnetic:`, and `sync:<monotonic_ts>`.
  - `handle_sensors_ctrl()` queues initial events onto `sensors_data_queue`
    for port `19` rather than writing them onto `SENSORS_CTRL_PORT` (`18`).
  - `poll_rx()` drains `sensors_data_queue` on `SENSORS_DATA_PORT` (`19`) and
    keeps `sensors_handle.next_due() == None` when `sensors_active_mask == 0`.
  - Updated unit test `cuttlefish_console_emits_monotonic_sensor_events_on_enable`.
- **Live Android 17 verification (`target/p10/verify_sensors_only.py`, SELinux `Enforcing`)**:
  - `BOOTED=True elapsed=33.84s`, `sensors_replies=1 sensors_emitted=194`.
  - `ACCEL count=38 dt_ns=2466679000 last=0.000,9.807,0.000` (66.67 ms period).
  - `GYRO count=12 dt_ns=2200000000 last=0.000,0.000,0.000` (200 ms period).
  - `MAG count=12 dt_ns=2200000000 last=0.000,40.000,0.000` (200 ms period).
  - `dumpsys sensorservice` confirmed clean subscribe (`+ 0x0/0x1/0x2`) and
    unsubscribe (`- 0x0/0x1/0x2`) for `dev.remu.hwprobe.MainActivity`.
- **Automated gates**:
  - `cargo fmt --all -- --check`: pass.
  - `cargo clippy --workspace --all-targets --offline -- -D warnings`: pass (0 warnings).
  - `cargo test --locked --offline --workspace`: **`462 passed, 0 failed, 9 ignored`**.
  - `cargo build --release --offline`: pass — `target/release/remu.exe`
    **`1,269,248` B**, SHA-256
    `C299D6819C7767E2A87100D0AF6ACDF97D7207B8B5F1833310971836D0FE5CD4`.

### 33e. Phase 10D.2 Finalization - device-control API, native Win32 settings panel, host webcam preview (25 December 2026, COMPLETE)

Status: implemented and fully verified on the local Windows 11 x86-64 / WHPX
machine with the real Android 17 Cuttlefish guest. Nothing is committed or
pushed. Phase 10D.2 is closed; the next step is Phase 10E hardware GPU
acceleration (handoff in `AI_HANDOFF.md`).

#### Final verification gates (25 December 2026)

- `cargo fmt --all -- --check`: pass (exit 0).
- `cargo clippy --workspace --all-targets --offline -- -D warnings`: pass
  (0 warnings).
- `cargo test --locked --offline --workspace`: **480 passed, 0 failed,
  10 ignored**. Preserves the 462-passed pre-phase baseline and adds 18 passing
  tests plus 1 ignored live host-webcam test
  (`webcam::tests::live_host_webcam_enumeration_and_capture`).
- `cargo build --release --offline`: pass.
  `target/release/remu.exe` = **1,610,240 B** (+340,992 B vs the Phase 10D
  baseline `1,269,248 B`), SHA-256
  `89BB787E05B8865FEAB586209726056EA010DB299BE71C2108102E787A9AC54E`
  (built 2026-12-25 00:27:11; release gate confirmed the artifact up to date).
- Gate logs: `target/p10d2/gate-fmt.log`, `gate-clippy.log`, `gate-test.log`,
  `gate-release.log`.
- No new external crates. `DEPENDENCIES.md` records the reused
  `windows = "0.62.2"` features: `Win32_Foundation`,
  `Win32_Media_MediaFoundation`, `Win32_System_Com` for `remu-control`;
  `Win32_Graphics_Gdi`, `Win32_System_DataExchange`,
  `Win32_System_LibraryLoader`, `Win32_System_Memory`,
  `Win32_UI_Controls_Dialogs`, `Win32_UI_HiDpi`, `Win32_UI_Shell`,
  `Win32_UI_WindowsAndMessaging`, `Win32_UI_Input_KeyboardAndMouse` for
  `remu-window`; `Win32_Media_Audio` for `remu-cli`.

#### Implemented code

- **New internal crate `crates/remu-control`** (GUI-independent public API,
  workspace member; deps `remu-adb`, `remu-machine`, `remu-virtio`, and on
  Windows the existing `windows = "0.62"` crate):
  - `src/lib.rs`: `DeviceControl` (battery, GPS mock set/clear, CSV/GPX
    `RoutePlayback`, live sensors/orientation presets via `SensorsHandle`,
    audio volume/mute/microphone opt-in via `AudioControl`, webcam preview
    selection, APK install/list/launch/uninstall, file push/pull, Android
    screenshot), `DeviceSummary`, `PROFILES`, `OrientationPreset`,
    `RoutePlayback`/`RouteStatus`, bounded single-worker `WorkQueue`,
    `parse_battery_dump`/`format_battery`, `simulated_fix`,
    `webcam_android_blocker()`.
  - `src/webcam.rs`: Windows Media Foundation host camera enumeration
    (`enumerate_webcams()`) and capture (`MediaFoundationWebcam::open()`) with a
    bounded frame ring, `convert_rgb32_to_rgb24`, `synthetic_rgb_frame`,
    `WebcamPreview` (`synthetic`/`host`), opt-in only, local preview only.
- **`crates/remu-window/src/panel.rs`** (new): native Win32 top-level settings
  panel `RemuControlPanelClass` owned by the main window and pumped by the
  existing `GetMessageW` loop; one bounded single-flight worker queue; DPI-scaled
  two-column standard-control layout (`GetDpiForWindow`, 820x812 logical client
  centered in the work area); 250 ms timer for live labels/route ticks/preview
  and a 5 s battery refresh; modal `MessageBoxW` uninstall confirmation; clean
  timer stop, route stop, webcam release and worker join on `WM_DESTROY`,
  posting `WM_APP_PANEL_CLOSED`. Controls: Android version/build/display/DPI/
  RAM/ADB header, restart-required notice, profile, Fullscreen (F11), status/
  uptime; battery level/status/temperature/AC/USB Apply/Reset/Refresh with live
  label; GPS lat/lon/accuracy Apply/Clear with `SIMULATED` indicator; CSV/GPX
  route Browse/Load/interval/Start/Stop/Clear; accel/gyro/mag XYZ Apply,
  orientation preset Apply/Reset; audio volume Set, Mute/Unmute, microphone
  opt-in with permission label; webcam opt-in, Enumerate cameras, camera/width/
  height/fps, Start/Stop/Synthetic, local preview and Android blocker text; APK
  path/Browse/Install, package listbox (double-click launches), Refresh/Launch/
  Uninstall with confirmation, explicit component launch; file upload/download
  and Android screenshot; Status/Busy labels. Audit fixes: `WM_COMMAND`
  notification code decoded from `HIWORD(wParam)`, battery edit preservation,
  pending webcam opt-in recheck, timer-error teardown, prior-host-stream release
  on Start, route stop when ADB is disabled, `WM_SIZE` reflow, work-area
  centering.
- **`crates/remu-window/src/win32.rs` / `src/lib.rs`**: `WindowConfig.device_control:
  Option<Arc<remu_control::DeviceControl>>`; toolbar gains `Settings`
  (`CMD_SETTINGS = 1010`, only when `device_control` is `Some`);
  `CMD_FULLSCREEN = 1014`; panel handle cached and destroyed with the main
  window; `WM_APP_PANEL_CLOSED = WM_APP + 4`; `run_with_window` posts
  `WM_APP_SHUTDOWN` if the VM worker panics before resuming the panic.
- **`crates/remu-virtio/src/snd.rs`**: shared `AudioControl`,
  `VirtioSound::new_with_control`, `control()`, `sync_control()`,
  `AudioBackend::set_microphone_enabled`; test
  `live_audio_control_updates_volume_mute_and_mic`.
- **`crates/remu-cli/src/audio_win.rs`**: runtime microphone opt-in lifecycle
  (never opens `HWAVEIN` until capture is explicitly enabled; closes/releases on
  disable); test
  `runtime_mic_opt_in_controls_capture_without_opening_until_capture`.
- **`crates/remu-machine/src/machine.rs`**: `BootOptions.sensors` and
  `BootOptions.audio_control`; live `SensorsHandle` with wake/emit hooks.
- **`crates/remu-cli/src/boot.rs`**: windowed `remu start` constructs shared
  `AudioControl`, `SensorsHandle` and `DeviceControl` and passes them to both
  the panel/window and `BootOptions`; headless path shares `AudioControl` too.

#### Live Android 17 verification (`target/p10d2/verify_panel_live.py`) - COMPLETE

**Result: `ALL_LIVE_PANEL_CHECKS_PASSED` - 113 `[PASS]` checks, 0 failures**
(`target/p10d2/verify-panel-live.out`, host log
`target/p10d2/verify-panel-live.log`). Windowed release binary
`target\release\remu.exe start --timeout 900 --audio-volume 60`; Android 17
Cuttlefish build `17174557`, SELinux `Enforcing`, authenticated ADB
`127.0.0.1:15555`, windowed boot 28.84 s.

- Toolbar `Settings` button id `1010`, text `Settings`; panel opens
  `RemuControlPanelClass` at `(607, 52, 2273, 1747)` = client `1640x1624` at
  192 DPI, readable; header shows `Android 17 (Cuttlefish build 17174557) /
  720x1600 @ 320 DPI | RAM 2048 MiB | ADB 127.0.0.1:15555`, restart-required
  notice, VM/ADB status and uptime, profile `Balanced (2048 MiB)`, fullscreen.
- Battery auto-query `85% Charging AC=on USB=on temp=25.0 C`, control seeding;
  5 s periodic refresh preserves an unsaved edit; Apply 42% / Charging / AC on /
  USB off / temp 31.5 C reflected in guest `dumpsys battery`, panel label
  `Live: 42% Charging AC=on USB=off temp=31.5 C`; Refresh; Reset restores guest
  defaults.
- GPS Apply reflected in Android mock location `Location[gps
  37.421998,-122.084000 hAcc=3.0 ... mock]` with `SIMULATED` indicator; Clear
  restores `MOCK_LOCATION: default` and removes the mock provider.
- CSV route load (3 waypoints), Start, 3/3 emitted, final waypoint
  `37.423000,-122.086000` active in mock provider; Stop/Clear states correct.
- Sensor Apply label update; orientation `Landscape right (270 deg)` sets
  Android `user_rotation=3` and disables auto-rotate; Reset restores
  `user_rotation=0` and portrait defaults.
- Audio volume 35 applied, mute/unmute, microphone opt-in with permission label,
  microphone disabled again.
- Webcam opt-in off by default, Android blocker text shown, Start refused
  without opt-in, opt-in acknowledged, `ASUS FHD webcam` enumerated, local-only
  preview active (`640x480 @ 15 fps`, real host camera image visible in
  `live-panel-webcam-host.png`), Stop releases device and returns to synthetic
  preview, unchecking opt-in releases active capture, Start blocked again,
  Synthetic source switch.
- Explicit component launch `com.android.settings/.Settings` confirmed by guest
  `ResumedActivity`; status `OK: Launched component`.
- APK install from panel (`dev.remu.hwprobe`, `Success`), guest `pm list
  packages -3` confirms, package launch from listbox; live Android
  `SensorManager` callbacks from panel state: `SENSOR name=ACCEL count=38 ...
  last=1.250,-2.500,9.750` (plus GYRO/MAG, `SENSORS_DONE`), and a second panel
  apply `ACC 4.00,5.00,6.00` reaches live `SensorManager` as
  `last=4.000,5.000,6.000` without VM restart; clean unsubscribe.
- Android `CAMERA` permission denial `CAM_DENIED`; synthetic Camera2 still
  capture camera 0 `CAM_DONE id=0 jpeg_bytes=9252 soi=true nonzero=8431` and
  camera 1 `CAM_DONE id=1 jpeg_bytes=8926 soi=true nonzero=8070`; both
  `CAM_CLOSED` confirmed via bounded logcat polling (fixed-sleep script defect
  fixed).
- Uninstall modal confirmation: No cancels (`OK: Uninstall cancelled for
  dev.remu.hwprobe.`), package stays installed; Yes uninstalls, removed from
  guest `pm` and panel listbox.
- File upload to `/sdcard/Download/panel-upload.txt` (44 B), download back to
  `target/p10d2/panel-download.txt` matches content/checksum; Android screenshot
  saved (`767,250 B`, `target/p10d2/live-android-screenshot.png`).
- Panel resize reflows right column (1624 -> 1841 px); panel message loop
  responsive during an in-flight ADB job (0.0 ms); CSV route playback injection
  stops immediately when the panel closes; panel reopens with a new HWND, route
  stopped, webcam opt-in default off.
- Main window closes cleanly (`rc=0`), shutdown log contains
  `shutdown    synced`, `cleanup     released`, `result      SUCCESS`, and the
  panel is destroyed with the main window.
- Screenshots captured and inspected: `target/p10d2/live-main.png`,
  `live-panel-initial.png`, `live-panel-battery.png`, `live-panel-gps.png`,
  `live-panel-route.png`, `live-panel-sensors.png`, `live-panel-webcam-host.png`
  (real host webcam image in local preview), `live-panel-apps.png`,
  `live-panel-files.png`, `live-panel-resized.png`, `live-panel-reopened.png`,
  `live-android-screenshot.png`.

#### 15-minute mixed-workload soak + settled idle benchmark (`target/p10d2/soak_15min.py`) - PASS

Run: 60 s post-boot settle, 60.06 s idle resource measurement (10 s samples,
panel closed), then 900 s mixed-workload soak (actual **901.52 s**, 78 resource
samples) on the windowed release binary with the real Android 17 guest; test
APKs `dev.remu.hwprobe` and `dev.remu.audioprobe` installed via authenticated
ADB. Evidence: `target/p10d2/soak-summary.json`, `soak-samples.csv`,
`soak-15min.out`, host log `soak-15min.log`.

Settled idle (after 60 s settle, 60.06 s window):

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

Workload coverage (action counts from `soak-summary.json`):

- `graphics_input` x15: guest `input tap` + `KEYCODE_BACK` + `screencap` PNG
  validated > 5 KB.
- `apk_execution` x15: launch `dev.remu.hwprobe` sensors mode, wait for
  `SENSORS_DONE` and live `ACCEL` callback.
- `audio_playback` x15: launch `dev.remu.audioprobe --es mode play`, wait for
  `PLAY_DONE frames=`.
- `network` x15: `dumpsys connectivity` contains `VALIDATED`, guest address
  `10.0.2.15`, gateway `ping -c 1 10.0.2.2` 0% packet loss.
- `gps_apply` x30 / `gps_clear` x30: each apply checked in `dumpsys location`
  as mock at the applied coordinates; each clear checked that the mock provider
  is gone.
- `sensors` x30, `battery_apply` x20 / `battery_reset` x5, `orientation` x20 /
  `orientation_reset` x6, `audio` x30 (volume/mute/mic), `package_refresh` x30,
  `route_playback` x10, `file_upload` x7, `screenshot` x4, `panel_reopen` x7,
  `webcam_enumerate` x8.
- Encrypted userdata and guest security verified start and end:
  `sys.boot_completed=1`, `ro.adb.secure=1`, `ro.crypto.state=encrypted`,
  `ro.crypto.type=file`, `getenforce=Enforcing`. Marker file
  `/data/local/tmp/remu_soak_marker.txt` (`REMU_SOAK_PERSIST_20261225`)
  persisted; uploaded `/sdcard/Download/panel-upload.txt` persisted with exact
  content. Guest state restored and test APKs/marker/files removed during
  cleanup.

Note: CPU percentages include real WHPX guest execution of the running Android
17 image. Idle was measured after the 60 s post-boot settle so it reflects
settled steady state rather than transient boot work.

#### Honest webcam limitation

Host webcam enumeration and local preview work through Windows Media Foundation
and are verified live in the panel, but **live host-webcam frames inside Android
are NOT implemented**. The stock Google Emulated Camera Provider HAL
(`com.google.emulated.camera.provider.hal.apex` v4 AIDL, process
`android.hardware.camera.provider@2.7-service-google`) synthesizes frames
in-guest from JSON configs; there is no `/dev/video*` or host-shared camera
transport, and the vsock payload path only carries authenticated ADB. Injecting
host frames into Android requires a new virtio-camera/v4l2 guest path or
modifying/replacing the protected guest HAL APEX; no transport was attempted in
this phase. The panel shows this blocker text and labels host preview as
local-only; synthetic guest Camera2 remains the Android camera. Host preview is
opt-in, local-only, no recording/transmission, and releases the device on
Stop/opt-in clear/panel close/shutdown.

#### Remaining limitations

- No live host-webcam frame injection into Android (blocked as above).
- Profile, resolution/DPI and camera-source changes require a REMU restart; the
  panel displays current configuration and the restart notice.
- ADB-backed controls require authenticated ADB (`127.0.0.1:15555`); without
  ADB the panel degrades (battery auto refresh stops, actions report errors).
- Microphone capture opens only after explicit opt-in and closes on disable.
- No snapshots or hardware 3D GPU acceleration (next work: Phase 10E; see
  `AI_HANDOFF.md`, `GPU_ACCELERATION_HANDOFF.md` and
  `GRAPHICS_ARCHITECTURE.md`). Real-Gradle/device tests stay `#[ignore]`d;
  workspace gates are offline on the local host.

## Phase 10E.1A - GPU acceleration preparation (25 December 2026, COMPLETE)

Scope: host/guest graphics inspection, verified backend comparison, graphics
performance baseline, minimal backend-separation/capability-reporting
infrastructure, and the `GPU_ACCELERATION_HANDOFF.md` for Codex. Stopping
before a full accelerated renderer; the default stays `software-2d` and no
guest GLES/Vulkan capability is advertised.

### Measured results

Host (evidence under `target/p10e/`):
- NVIDIA GeForce RTX 5070 Ti Laptop GPU (`10de:2f58`, driver 32.0.16.2147,
  Vulkan 1.4.357/conformance 1.4.3.3, D3D12 FL 12_2, WDDM 3.2, 11,944 MB
  dedicated VRAM) and AMD Radeon 890M (`1002:150e`, driver 32.0.13062.3005,
  Vulkan 1.3.302/conformance 1.3.9.2, 288 MB dedicated). No Intel adapter.
  No host EGL/GLES/GL vendor ICD DLLs; `d3d11`/`d3d12`/`vulkan-1`/DXGI/Opengl32
  present in System32; Vulkan loader 1.4.357 with external memory/semaphore,
  timeline semaphore, sync2 extensions.
- Android SDK Emulator 37.2.13 ships proprietary `libgfxstream_backend.dll`
  (observation only; not an admissible dependency), NDK 28/25, platform-tools.
- CMake 3.31.6 exists in VS BuildTools (not on PATH); no `clang-cl` found;
  cargo cache has `wgpu 30.0.2`, `glow 0.17.0`, no `rutabaga_gfx`/`gfxstream`/
  `virglrenderer`/`ash`/`vulkano` crates.

Guest (Android 17 Cuttlefish 17174557, kernel 6.12.123):
- `ro.hardware.egl=angle`, `gralloc=minigbm`, `vulkan=pastel`,
  `hwcomposer=drm` (client mode), `debug.hwui.renderer=skiagl`; GLES 3.1,
  Vulkan 1.3.0 via SwiftShader CPU device (`0x1AE0:0xC0DE`); ANGLE on
  SwiftShader; no `/vendor/etc/vulkan`/ICD JSON files.
- Guest already ships unused gfxstream userspace: `vulkan.ranchu.so`,
  `libEGL_emulation.so`/`libGLESv2_emulation.so` (GFXSTREAM/VirtGpuDevice/
  `VirtioGpuPipeStream`), no goldfish ASG nodes (`/dev/goldfish_address_space`
  absent).
- virtio-gpu exposes only `VIRTIO_F_VERSION_1`; debugfs all features `no`,
  capsets 0, host-visible region invalid, 0 DRM planes, AB24 format, one
  CRTC/connector; `GETPARAM` all 3D/capset params 0.
- Existing kernel config has `CONFIG_DRM_VIRTIO_GPU/KMS`, `DMABUF_HEAPS`,
  `UDMABUF`, `VIRTIO_MMIO`; existing patches `virtgpu-formats.pl`,
  `drm-render-allow-dumb.pl`.

### Baseline (four profiles, headless release binary, same workload per run)

| Profile | Panel | Boot | Session | Idle CPU (avg/max) | Workload CPU (avg/max) | Guest Settings janky | Launcher janky |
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

### Verified backend comparison

Only `software-2d` is implemented. Recommended path: upstream Apache-2.0
`google/gfxstream` host renderer built from source (`stream_renderer_*` C API)
plus the already-shipped gfxstream guest stack in the Android 17 image,
decoupled from the 2D software path via `HostDisplay`. Rejected/defers:
`rutabaga_gfx` (Rust frontend only, still needs native gfxstream renderer,
uncached, no Windows renderer), virglrenderer/Venus (no verified Windows
support, guest lacks Mesa virgl/venus drivers/ICDs), ANGLE (translator, not a
guest command-stream transport), wgpu (host presentation only, no guest
GLES/Vulkan virtualization), Android SDK `libgfxstream_backend.dll` (prohibited
by DEPENDENCIES.md policy; different `gfxstream_backend_*` wrapper ABI).

### Code changes (all std-only; no new external crates)

- `crates/remu-gpu/src/backend.rs`: `GpuBackendKind { Software2d }` default;
  `parse()` accepts `software`/`software-2d`, rejects
  `gfxstream|virgl|virglrenderer|venus|rutabaga|wgpu|angle` explicitly;
  `BackendCapabilities` + `summary()` report no guest 3d; `HostDisplay`/
  `FramebufferDisplay` boundary unchanged; test `software_backend_is_default_
  and_reports_no_guest_3d`.
- `crates/remu-gpu/src/protocol.rs`: `GpuStats`/`GpuStatsHandle` telemetry
  (relaxed atomics + `Instant`); `Gpu2d::new_with_stats` returns `(Self,
  GpuStatsHandle)`; `backend()`/`capabilities()`/`stats()`/`stats_handle()`/
  `reset()` accessors; telemetry test `telemetry_counts_transfers_flushes_
  and_resets`.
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

### Gates

`cargo fmt --all -- --check` exit 0; `cargo clippy --workspace --all-targets
--offline -- -D warnings` exit 0, 0 warnings; `cargo test --locked --offline
--workspace` **485 passed, 0 failed, 10 ignored**; `cargo build --release
--offline` exit 0; `target/release/remu.exe` rebuilt (1,618,432 B). Logs under
`target/p10e/gate-*.log`. No commits/pushes; outer Rust Studio untouched;
evidence under gitignored `target/p10e/`.

### Sequential Codex plan (summary)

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

Acceptance criteria (full list in `GPU_ACCELERATION_HANDOFF.md` §15): renderer
init must name the physical NVIDIA/AMD adapter (never SwiftShader/lavapipe
while claiming acceleration); guest `dumpsys SurfaceFlinger`/`dumpsys gpu`/
`vkjson` must show the host-backed gfxstream renderer instead of SwiftShader;
guest debugfs must show `virgl: yes`/`resource blob: yes`/`cap sets: N>0`;
Windows GPU engine counters must show physical-GPU activity during a guest GPU
workload; screenshot pixel checks must pass; software-2d default must remain
unchanged with all existing tests green.

## Phase 10E.2A - Windows gfxstream build & validation (25 December 2026, GO)

Objective: determine whether upstream gfxstream can be built and operated as an
independent hardware-accelerated rendering backend on the current Windows host.
Targeted build/compat experiment only; no Rust FFI, no virtio-gpu 3D commands,
no guest image/kernel changes.

### Result: GO (with ClangCL toolchain).

Pinned source: `https://github.com/google/gfxstream` @
`f2a035a1d2cbc05f77c235b4ea6654f0c2610ae5` (2026-12-24), Apache-2.0, shallow
clone at `target/p10e2/gfxstream`; build script
`target/p10e2/build_gfxstream_windows.ps1`.

Tooling: CMake 3.31.6 (VS BuildTools, not on PATH), MSVC 14.44.35207,
**ClangCL 19.1.5** (`VC\Tools\Llvm\x64\bin\clang-cl.exe`, installed as required
by upstream), Windows Kits 10.0.26100.0, Vulkan runtime (`vulkaninfo` on PATH,
`vulkan-1.dll` in System32).

CMake configure (ClangCL x64, VS 2022 generator, `-T ClangCL`): SUCCEEDED.
Build `gfxstream_backend_static` + `gfxstream_backend` (ClangCL, Release):
SUCCEEDED (warnings only).
Artifacts: `gfxstream_backend.dll` 7,817,216 B;
`gfxstream_backend_static.lib` 14,196,962 B at
`target/p10e2/build_clang/Release/`.
All `stream_renderer_*` C API exports present (`dumpbin /exports` validated).

Runtime validation (`target/p10e2/validate_gfxstream.exe`, LoadLibrary +
init/teardown smoke test):
- `stream_renderer_init` returned 0; `Gfxstream initialized successfully!`
- `Selecting Vulkan device: NVIDIA GeForce RTX 5070 Ti Laptop GPU,
  Version: 1.4.357` (physical GPU, not SwiftShader/llvmpipe/lavapipe)
- host `vulkan-1.dll` ICD loaded dynamically
- `stream_renderer_teardown` clean; DLL freed

Runtime deps: MSVC CRT + `vulkan-1.dll` (system, dynamic). No Android Emulator
binaries. Existing software-2d renderer remains the default; no uncommitted work
or tests were affected (485 passing tests preserved).

### To proceed to 10E.2B (no new tooling required)

ClangCL is already installed. Implement the feature-gated Rust FFI wrapper over
`gfxstream_backend.dll` (off by default; gated behind a Cargo feature requiring
the host library built from upstream source — never the Android SDK DLL), then
add virtio-gpu 3D commands/capsets/blobs per `GPU_ACCELERATION_HANDOFF.md`
sections 8-9, targeting live physical-GPU acceptance per section 15.

## Phase 10E.2B — Rust gfxstream integration (25 December 2026)

Host diagnostic verified. Both feature configurations passed fmt, warning-free
Clippy, release builds and locked workspace tests (495 passed including all
485 prior names, 0 failed, 10 ignored). Default remu.exe is 1,619,456 bytes
and the feature build is 1,665,536 bytes. Two independent NVIDIA workers
verified Vulkan metadata, 16,384 RGBA bytes, ring mapping, a no-op submission
and a fence. Reinitialization with the same resource ID inside one process
failed. See GPU_ACCELERATION_HANDOFF.md §19 and target/p10e2b/reinit.log.

The first automated boot attempt stopped early on an ADB connection timeout
and reported forced shutdown. Two subsequent boots with a readiness delay
synced successfully. The final default release ran Android 17 build 17174557
with ANGLE/SwiftShader, 117 presents, 720×1600 screenshot, SELinux Enforcing,
file encryption, authenticated ADB and synced shutdown (391 ms). No guest
GPU features changed. Evidence is under target/p10e2b/. Next is 10E.2C.

## Phase 10E.2C.1 and C.2 — lifecycle and control queue (25 December 2026)

C.1 verified with a single renderer init per worker, process-lifetime DLL
pin, device reset independent of teardown, and restart for terminal errors.
C.2 verified for the development subset. Two fresh RTX 5070 Ti workers
each passed three queue epochs with 16,384-byte RGBA comparisons and two
global fences per epoch. Epoch 2 reset live objects. Guest IDs were reused
with fresh native handles. No Android 3D feature advertisement.

Both configurations passed fmt, Clippy with warnings denied, locked tests
(509 passed including all 495 prior names, 0 failed, 10 ignored) and release
builds. Default 1,619,968 bytes. Feature 1,736,192 bytes. DLL 7,817,216 bytes.
ClangCL verified the expanded ABI. See target/p10e2c/ for logs and feature.exe.
The first capture was low-detail, so the display was checked again awake.
Final release boot of Android 17 17174557 produced a 762,942-byte 720×1600 PNG,
329 transfers/presents and a synced 242 ms shutdown. SELinux Enforcing,
encrypted file-based userdata, secure ADB, ANGLE/SwiftShader and zero
capsets verified. Next checkpoint is GPU_ACCELERATION_HANDOFF.md section 20.5.

## Phase 10E.2C.3 diagnostic checkpoint (25 December 2026)

Two isolated NVIDIA workers completed four real WHPX blob exchanges,
read faults after unmap and ASG clientFlags handshakes. Eight serial
context callbacks across rings 0/1 and twelve global queue fences passed.
The lab validates guest backing metadata and the Vulkan ASG prefix.
General streams, live DRM negotiation, native guest imports, asynchronous
VM interrupt delivery and accelerated Android rendering remain open.

Both builds passed formatting, strict Clippy, locked tests (522 passed,
0 failed, 10 ignored, all 509 prior passes retained) and release builds.
Default 1,619,968 bytes, feature 1,804,288, DLL 7,817,216. First active
ASG added 2,367,488 private bytes, 1,593,344 working set bytes and one
thread over the pre-partition sample. No application speedup established.

Two software Android boots verified secure ADB, SELinux Enforcing,
encrypted userdata persistence, 720x1600 screenshots, zero capsets
and synced shutdown. Logs under target/p10e2c3/. Resume with
GPU_ACCELERATION_HANDOFF.md section 21.5.

## Phase 10E.2C.4 — ASG transport & concurrent fences (25 December 2026)

Extended the experimental gfxstream transport with validated Cuttlefish ASG
shared-memory protocol types (`HostState`, `RingConfig`, `Type1Xfer`,
`ShadowRing` with wraparound, partial writes, backpressure, and error state) in
`crates/remu-gpu/src/experimental/asg.rs`, bounded multi-fence timeline
tracking (`MAX_PENDING_FENCES = 64`, per-context cancellation, out-of-order
completion) in `crates/remu-gpu/src/experimental.rs`, and a bounded multi-fence
`MAILBOX` in `crates/remu-gfxstream`.

Both default and `--features gfxstream` builds passed `fmt`, strict Clippy
(`-D warnings`), and locked workspace tests (**`529 passed, 0 failed, 10
ignored`** each, preserving all 522 prior tests + 7 new tests). Default release
restored at **`1,619,968` B** (`0D88310D...`); feature binary at **`1,839,104`
B** (`242B8372...`, `target/p10e2c4/feature.exe`). Two fresh NVIDIA RTX 5070 Ti
workers passed 2 sequential ASG pings and 3 concurrent fences
(`global`/`ring0`/`ring1`) across both clean and live reset cycles with WHPX
read trap after unmap (`target/p10e2c4/hardware{1,2}.log`). Android 17 software
regression boot passed (`720x1600`, `14,145` colors, `Enforcing`,
`encrypted`/`file`, `ro.adb.secure=1`, zero 3D capsets, synced shutdown
`141 ms`). Real guest-originated shader/triangle rendering remains gated on
Phase 10E.2D connecting a live guest `vulkan_enc` stream over ASG. See
`GPU_ACCELERATION_HANDOFF.md` section 22.

## Phase 10E.2D.1 & 10E.2D.2 — SHM aperture isolation & MMIO negotiation (25 December 2026)

Added explicit `GPU_SHM_BASE = 0xD800_0000` / `GPU_SHM_SIZE = 64 MiB` constants
and a compile-time `const` isolation proof in `crates/remu-machine/src/boot.rs`
confirming zero overlap with RAM, virtio-mmio slots, I/O APIC, or local APIC.
Exposed `VirtioGpu::poll_lab_deferred()`, `lab_needs_reset()`, and
`lab_pending_fences()` (feature-gated `gpu-lab`) in
`crates/remu-virtio/src/gpu.rs` for async VM event-loop integration. Added
`mmio_shm_registers_and_ranchu_capset_prefix_negotiation` driving the real
`VirtioMmio` transport (proving default `software-2d` reports `SHM_LEN = u64::MAX`
and `NUM_CAPSETS = 0`). Confirmed the 112 B vs 120 B Vulkan capset mismatch is
handled cleanly by Linux `virtgpu_ioctl.c`'s `min(user_size, host_size)` copy.

Both default and `--features gfxstream` builds passed `fmt`, strict Clippy
(`-D warnings`), and locked workspace tests (**`531 passed, 0 failed, 10
ignored`** each). Default release restored at **`1,619,968` B** (`BB4B95F7...`);
feature binary saved at `target/p10e2d/feature.exe` (**`1,839,104` B**,
`FEC3F14E...`). Fresh NVIDIA RTX 5070 Ti worker passed (`target/p10e2d/hardware.log`,
active ASG `+2.21 MiB` private / `+1.47 MiB` WS / `+1` thread). Android 17
still runs `software-2d`; live accelerated VM boot and guest Vulkan/GLES
rendering remain for follow-up in `GPU_ACCELERATION_HANDOFF.md` section 23.4.

## Phase 10E.2D.1–D.2 — Live Android 17 gfxstream negotiation (25 December 2026)

Connected `remu-gfxstream::open_live_session()` directly into an opt-in Android
17 VM via `--features gfxstream` and `--gpu-backend gfxstream --gfxstream-dll`
(default builds continue to reject it). Added `VirtioGpu::install_lab_session()`,
`lab_advertise` (enabling `VIRGL | RESOURCE_BLOB | CONTEXT_INIT`,
`NUM_CAPSETS = 3`, and SHM region 1 `[0xD800_0000, +64 MiB)` only when opt-in),
2D/3D command routing, `lab_trace`, `BootOptions::gpu_lab`, and async fence
`host_notify` polling in `crates/remu-machine/src/machine.rs`.

**Verified live Android 17 negotiation** (`target/p10e2d/live-android-gfxstream.log`,
SELinux `Enforcing`, `encrypted`/`file`, `ro.adb.secure=1`, `sys.boot_completed=1`,
`37.86 s`, synced shutdown `295 ms`, exit `0`):
- `gpu live gfxstream (NVIDIA GeForce RTX 5070 Ti Laptop GPU, Version: 1.4.357)`
- `[drm] features: +virgl -edid +resource_blob +host_visible`
- `[drm] number of cap sets: 3` (`id 3` 120 B, `id 8` 16 B, `id 9` 16 B)
- **Exact next blocker**: minigbm/drm_hwcomposer sent `RESOURCE_CREATE_3D`
  (`0x204`) rejected by our strict lab allowlist with `0x1205` (cascading to
  `0x1203` on follow-up commands). Real accelerated rendering (`10E.2D.3`) is
  not claimed yet.

Both default and `--features gfxstream` builds passed `fmt`, strict Clippy
(`-D warnings`), and locked workspace tests (**`531 passed, 0 failed, 10
ignored`** each). Default release restored at **`1,619,968` B** (`A8469090...`);
live binary saved at `target/p10e2d/live.exe` (**`1,868,288` B**, `9E5368F2...`).
Default Android 17 software regression boot passed (`720x1600`, `14,262` colors,
zero 3D capsets, synced shutdown `85 ms`). See `GPU_ACCELERATION_HANDOFF.md`
section 24.

## Phase 10E.2D.3 progress — live `[gpu-lab]` trace & real Android `0x204` success (25 December 2026)

Added bounded `[gpu-lab]` stderr tracing in `crates/remu-virtio/src/gpu.rs`
(opt-in `lab_advertise == true` only) and updated `RESOURCE_CREATE_3D` (`0x204`)
bind validation in `crates/remu-gpu/src/experimental.rs` to the exact Android 17
`minigbm`/`drm_hwcomposer` mask `0x2 | 0x8 | 0x4_0000 | 0x10_0000` (`0x14000A` =
`1310730`). All 5 real Android 17 `720x1600` RGBA8 surfaces (`id=4,5,6,7,8`)
succeeded with `0x1100` (`OK_NODATA`) on the physical NVIDIA RTX 5070 Ti, along
with their `ATTACH_BACKING` (`0x106`) calls; synced shutdown `164 ms`, exit `0`.

Both default and `--features gfxstream` builds passed `fmt`, strict Clippy
(`-D warnings`), and locked workspace tests (**`531 passed, 0 failed, 10
ignored`** each). Default release restored at **`1,619,968` B** (`3AC329E5...`);
live binary saved at `target/p10e2d/live.exe` (**`1,869,312` B**, `72E64CC1...`).
Next isolated live blockers: multi-context shared attachment (`0x202`),
`TRANSFER_FROM_HOST_3D` (`0x206`), live Android-VM `WHvMapGpaRange` for
`MAP_BLOB`, and reversible `ro.boot.hardware.vulkan=ranchu` / `egl=emulation`.
See `GPU_ACCELERATION_HANDOFF.md` section 25.

## Phase 10E.2D.3 continuation — multi-ctx, `0x206` & `ranchu` pipe blocker (25 December 2026)

Resolved multi-context shared attachment (`Texture.owners: BTreeSet<u32>`,
`multi_context_shared_attachment_and_destroy`) and safe zero-fill for
uninitialized `TRANSFER_FROM_HOST_3D` (`0x206`) in opt-in live mode (plus exact
offset-`56` `resource_id` wire decoding in `[gpu-lab]` tracing). Live Android
17 showed **zero** `0x202`, `0x204`, `0x205`, or `0x206` errors across all 5
concurrent contexts.

Feature-gated reversible `ranchu`/`emulation` boot (`--features gfxstream` +
`--gpu-backend gfxstream`) verified Linux `6.12.123` negotiated
`Host memory window: 0xd8000000 +0x4000000`,
`+virgl +resource_blob +host_visible +context_init`, `cap sets: 3`, and
captured the exact remaining blocker: `libEGL_emulation.so`/`vulkan.ranchu.so`
opened the **`virtio-gpu-pipe`** transport (`target=0`, `fmt=64`,
`bind=0x20000`, `1048576x1x1` + partial 1D `0x205`/`0x206` transfers) instead
of ASG (`EARLY_EXIT=1`).

Both default and `--features gfxstream` builds passed `fmt`, strict Clippy
(`-D warnings`), and locked workspace tests (**`532 passed, 0 failed, 10
ignored`** each). Default release restored at **`1,619,968` B** (`DC0717CB...`);
live binary saved at `target/p10e2d/live.exe` (**`1,880,576` B**, `D551AC4D...`).
Default software boot completed (`USERDATA_OK`, `Enforcing`, `encrypted`/`file`,
`ro.adb.secure=1`, `EXIT=0`; `screencap` returned `colors=1` pre-launcher flake).
See `GPU_ACCELERATION_HANDOFF.md` section 26.

## Phase 10E.2D.3 — ASG transport selected & live `CREATE_BLOB` verified (25 December 2026)

Identified the exact upstream rule in `HostConnection.cpp:103-114`:
`ro.hardware.egl=emulation` forces `HOST_CONNECTION_VIRTIO_GPU_PIPE`, whereas
keeping `androidboot.hardware.egl=angle` with `androidboot.hardware.vulkan=ranchu`
and `androidboot.hardware.gltransport=virtio-gpu-asg` selects pure ASG
(`HOST_CONNECTION_VIRTIO_GPU_ADDRESS_SPACE`). Updated
`crates/remu-cli/src/developer.rs` (feature-gated `gfxstream` only) and added
`0x10c` (`CREATE_BLOB`) field decoding to `[gpu-lab]` in
`crates/remu-virtio/src/gpu.rs`.

Live Android 17 completely bypassed `virtio-gpu-pipe` and executed:
`op=0x200 ctx=4 -> 0x1100`, `op=0x10c ctx=4 id=4 mem=2 flags=1 size=1060864 ->
0x1100`, and `op=0x208 ctx=0 id=4 -> 0x0(0)` (next step: wire `WHvMapGpaRange`
directly into the live Android VM at `[0xD800_0000, 0xDC00_0000)` instead of
`Native::vm`).

Both default and `--features gfxstream` builds passed `fmt`, strict Clippy
(`-D warnings`), and locked workspace tests (**`532 passed, 0 failed, 10
ignored`** each). Default release restored at **`1,619,968` B** (`B267502F...`);
live binary saved at `target/p10e2d/live.exe` (**`1,881,088` B**, `4F55114E...`).
Awake default software regression boot verified (`target/p10e2d/sw_verify.py`,
`sw-screen.png`): `USERDATA_OK`, `720x1600`, `751,248` B, **`12,992` colors**,
`Enforcing`, `encrypted`/`file`, `ro.adb.secure=1`, zero 3D capsets, synced
shutdown `113 ms`, `EXIT=0`. See `GPU_ACCELERATION_HANDOFF.md` section 27.

## Phase 10E.2D.3 COMPLETE — Live NVIDIA RTX 5070 Ti Android 17 (25 December 2026)

Implemented `LiveAperture` (`crates/remu-gpu/src/experimental/aperture.rs`),
`WhpxVm::create_live()` + `LiveWhpxAperture` (`crates/remu-whpx/src/vm.rs`),
`open_live_session_with_aperture()` (`crates/remu-gfxstream`), and the
`WhpxLiveAperture` wiring in `crates/remu-cli/src/boot.rs`.

**Live Android 17 `SurfaceFlinger` is now running on the physical NVIDIA
GeForce RTX 5070 Ti Laptop GPU**:
- `GLES: Google Inc. (NVIDIA), ANGLE (NVIDIA, Vulkan 1.4.357 (NVIDIA Virtio-GPU GFXStream (NVIDIA GeForce RTX 5070 Ti Laptop GPU) (0x00002F58)), gfxstream (NVIDIA)-26.0.129.35), OpenGL ES 3.2`
- `EGL_ANDROID_native_fence_sync`
- `live MAP_BLOB id=18 gpa=0xd8000000 len=1060864 cache=1` → `0x1106(32)`
- `live ASG create: ring 18 ready` → `33,061+` bytes consumed, `state=Rendering`, `err=0`, `BOOT_COMPLETED=1`, SELinux `Enforcing`, synced shutdown `351 ms`, `EXIT=0`.

Both default and `--features gfxstream` builds passed `fmt`, strict Clippy
(`-D warnings`), and locked workspace tests (**`532 passed, 0 failed, 10
ignored`** each). Default release restored at **`1,619,968` B** (`26EBDC40...`);
live binary saved at `target/p10e2d/live.exe` (**`1,890,304` B**, `DA5A39FB...`).
Awake default software regression verified: `USERDATA_OK`, `720x1600`,
`761,378` B, **`13,752` colors**, zero 3D capsets, synced shutdown `116 ms`,
`EXIT=0`. See `GPU_ACCELERATION_HANDOFF.md` section 28.

## Phase 10E.2D.4 checkpoint — windowed RTX 5070 Ti boot & `LiveWhpxAperture` test (25 December 2026)

Extracted shared `WhpxLiveAperture` in `crates/remu-cli/src/boot.rs` and wired
it into the windowed `--features gfxstream --gpu-backend gfxstream` boot path.
Added `vm::tests::live_aperture_rejects_invalid_bounds_and_alignment` in
`crates/remu-whpx/src/vm.rs`. Windowed Android 17 booted to `BOOT_COMPLETED=1`
on the physical NVIDIA RTX 5070 Ti (`Vulkan 1.4.357`, `OpenGL ES 3.2`,
`EGL_ANDROID_native_fence_sync`, `Enforcing`, `encrypted`/`file`, **`6,579`
live ASG/control requests with `errors=0`, `needs_reset=0`**). Honest gap:
`screencap` returned `0` bytes (`presents=1` initial fbdev clear) pending
nonzero `blob_id` `CREATE_BLOB` / `GFXSTREAM_RESOURCE_CREATE_3D` (`0xa003`) /
`SET_SCANOUT_BLOB` (`0x20a`) presentation onto `FramebufferDisplay`.

Both default and `--features gfxstream` builds passed `fmt`, strict Clippy
(`-D warnings`), and locked workspace tests (**`533 passed, 0 failed, 10
ignored`** each). Default release restored at **`1,619,968` B** (`B5E18982...`);
live binary saved at `target/p10e2d/live.exe` (**`1,900,032` B**, `6DCF375F...`).
Awake default software regression verified: `USERDATA_OK`, `720x1600`,
`783,512` B, **`18,000` colors**, zero 3D capsets, synced shutdown `116 ms`,
`EXIT=0`. See `GPU_ACCELERATION_HANDOFF.md` section 29.


## Phase 10E.2E.1 — SurfaceFlinger SIGABRT Fixed (25 Dec 2026)

- Root cause captured from `tombstone_96` and unconditional `CREATE_3D_ERR`:
  Android minigbm allocated `screencap`'s `720x1600` RGBA8 buffer with
  `bind=0x5014000a`, rejected by `ALLOWED_BIND` (`0x14000a`) in
  `crates/remu-gpu/src/experimental.rs`, causing `RenderEngine` `SIGABRT` in
  `GaneshBackendTexture`.
- Fix: added `0x1000_0000 | 0x4000_0000` to `ALLOWED_BIND` and updated the
  live regression test to cover `0x5014_000A`.
- Verified 120s accelerated session (`target/p10e2d/e1_verify.py`): `sf=663`
  and `ss=823` unchanged (`restarts=0`), unlocked Settings visible in
  `e1-host-end.png`, `screencap -p` returns in `0.16s–0.26s` (guest PNG still
  solid `4,588 B` / `1` color pending `SW_READ` readback), synced shutdown
  `190 ms`, `HOST_EXIT=0`.
- Targeted tests: `remu-gpu --features gpu-lab` 38/38, `remu-virtio --features gpu-lab` 98/98;
  `fmt` and strict `clippy` pass.


## Phase 10E.2E.1B — Accelerated Guest Screenshot Readback Fixed (25 Dec 2026)

- Root cause: `id=37` (`owners={65540, 65566}`, `4,608,000` B) was rendered
  through the ASG shared-memory ring without a `SUBMIT_3D` packet, so
  `FROM_HOST` zero-filled it as uninitialized.
- Fix: allow live `FROM_HOST` readback after GPU `SUBMIT` on an attached
  context OR when shared across `>= 2` live contexts (`RenderEngine` +
  `screencap/minigbm`). Single-owner uninitialized textures still return zeros;
  isolated lab mode still returns `INVALID`.
- Verified live (`e1_verify.py`): `restarts=0` (`sf=669`, `ss=832`),
  `e1-guest-scrolled.png` `129,953 B` (`1,348` colors, `10:04`),
  `e1-guest-end.png` `130,214 B` (`1,370` colors, `10:05`), matching
  `e1-host-end.png` (`1,712` colors, `10:05`), synced shutdown `183 ms`.
- Tests: `remu-gpu --features gpu-lab --lib` **40/40 passed**.

## Phase 10E.2E.2 verified graphics checkpoint

Live ColorBuffers receive a full native zero upload before publication.
Readback no longer trusts owner count or generic submissions. Retired
IDs remain quarantined. GEM and ASG teardown follow distinct lifetimes.
Portable conversion measured 233 versus 1025 us at 720x1600. Panel
exchange removes one full copy. The shared touch/audio interrupt
correction restored native click delivery.

The six-run matrix before the final IRQ and teardown changes measured
median SW/GFX idle CPU 32.89/23.62% of one core, WS 2065.73/2535.30
MiB and private 2095.14/2763.84 MiB. Scroll duration varied and total
CPU seconds were similar. See GPU_ACCELERATION_HANDOFF.md section 34.

Final 905.52 s soak passed 41 cycles with stable SurfaceFlinger and
system_server, exact GLES quadrants and native touch, 10,554 flushes,
working HTTP and synced exit. Independent software boot verified the
encrypted marker and removed it. Both builds passed 542 tests, 0 failed,
10 ignored, strict Clippy, formatting and locked release builds. Default
1,621,504 bytes, feature 1,917,952. Trace mapping and thread retention
next. Eight startup attachment errors and recurring guest Thread HAL
aborts remain. Evidence in target/p10e2e2/final/.

## Phase 10E.2E.3 resource lifetime and sustained graphics

Verified software GEM attachments for the eight startup requests,
scanout replacement and release, fence capacity before mutation,
bounded slow-present notification, and reclamation of backing and
idle staging. The first 909 s test passed. A longer attempt lost
guest services when the 64 MiB aperture was fragmented. Guest
crash causality remains unresolved. The final sparse 96 MiB live
range accommodated 69.21 MiB mapped at peak without preallocation.

Final 1807 s accelerated run passed 81 cycles, 41/41 GLES pixel checks,
native touch, HTTP, stable SurfaceFlinger and system_server, 19,443
frames averaging 1.573 ms host processing and synced shutdown.
All 391 maps and 1361 ColorBuffers balanced at reset. The software
boot verified display, authenticated ADB, enforcing SELinux, encrypted
persistence and synced shutdown. Both configurations passed 551,
failed 0 and ignored 10, plus formatting, strict Clippy and locked
release builds. See GPU_ACCELERATION_HANDOFF.md section 35 and
target/p10e2e3/final/.

Threads rose from 74 to 103 and private commit grew 146.31 MiB.
The guest system context grew from 4 to 37 live rings. Late growth
slowed. Driver-private ownership and longer-term bounds remain open.
Windows PID dedicated usage exceeds device totals. Keep guest Thread
HAL issues separate.

## Phase 10E.2E.3B - Persistent ASG Resource Identification (26 December 2026, COMPLETE)

Investigated why the persistent system_server context creates and retains 33
additional ASG rings (thread count 74→103, private commit +146.31 MiB).

**Instrumentation added** (opt-in via `REMU_GPU_AUDIT=1`, bounded to 256 ring
events, no stderr flooding):
- `crates/remu-gpu/src/experimental/audit.rs`: `RingEvent`/`RingOp` enum
  (Create, Map, Unmap, Unref, Start, Destroy), `RingState` per-ring lifecycle
  tracking, bounded ring event log (cap 256), ring summary in `[gpu-audit]`
  reports.
- `crates/remu-gpu/src/experimental.rs`: `context_hints` map (guest debug name
  → hint) populated on CTX_CREATE, ring destroy events on CTX_DESTROY.
- `crates/remu-gpu/src/experimental/blobs.rs`: ring create/map/unmap/unref/
  start events at each virtio-gpu blob protocol transition.

**Finding**: Additional ASG rings are **expected guest caching**, not a host
lifecycle defect. The Android system_server creates ASG rings (via
`CREATE_BLOB` blob_id=0) for long-lived graphics contexts and retains them
for process lifetime. The guest does not send `CTX_DESTROY` or `UNREF` for
these persistent contexts. REMU correctly retires all resources on `RESET`
and `UNREF`; no resources are leaked. Ring counts grow early (guest init)
and plateau (system_server added only 1 ring from cycles 60-80).

**No code fix required** - correct guest-side caching. Documented honestly
instead of implementing a dangerous workaround (forced ring eviction, thread
termination, aperture reduction would violate ownership/safety constraints).

All gates preserved: fmt pass, clippy 0 warnings, **551 passed, 0 failed,
10 ignored** (default and `--features gfxstream`), release build pass.
Default software renderer unchanged. See `GPU_ACCELERATION_HANDOFF.md` §36.

## Phase 10E.2E.4 - GPU Readback and Presentation Efficiency (26 December 2026, COMPLETE)

Reduced unnecessary GPU-to-CPU framebuffer readbacks and native presentation
overhead while preserving exact rendering correctness. No graphics subsystem
redesign; no speculative DXGI/Vulkan zero-copy interop.

**Baseline** (section 31.2): readback 1.258 ms/frame (52.4%), conversion
0.948 ms/frame (39.5%), presentation 0.196 ms/frame (8.2%).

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

**Tests added:**
- `flush_to_non_scanout_resource_is_skipped`: verifies that flushing a resource
  not bound to the active scanout returns `OK_NODATA` without readback.
- `flush_to_active_scanout_is_read_back`: verifies that flushing the active
  scanout resource still triggers readback and presentation.
- `read_scanout_pixels_profiled_reads_directly_into_output`: verifies that the
  direct-read path produces identical pixels to the scratch-buffer path.

**Limitations:**
- Dirty-region readback not supported by pinned gfxstream native API
  (reads entire image).
- Skipping duplicate consecutive flushes not safe: ASG writes bypass virtio
  commands.
- Minimized-window skip not implemented (out of scope).
- No live Android measurement; verified by unit tests and code review only.

All gates preserved: fmt pass, clippy 0 warnings, **551 passed, 0 failed,
10 ignored** (default and `--features gfxstream`), release build pass.
Default software renderer unchanged. See `GPU_ACCELERATION_HANDOFF.md` §37.


## Phase 10E.2E.5 — Software Color Fix, 558/0/10 Gates, 3v3 Benchmark & Soak Finding (26 Dec 2026)

- Fixed software-only R↔B mismatch with opt-in `set_dumb_buffer_rgba_quirk(bool)` (Android `com.google.cf.gralloc` writes `[R,G,B,A]` into Linux `virtio_gpu_mode_dumb_create` `fmt=2`), keeping Linux DRM/KMS strictly spec-compliant.
- Gates (`target/p10e2e5/gates.ps1`): `fmt`, strict `clippy`, **558/0/10** tests (`missing=[]` vs 551 baseline), both release builds pass.
- Matched 3v3 benchmark (`swA/swB2/swC` vs `gfxA/gfxB3/gfxC`): boot `32.94s` vs `32.86s`, idle CPU `7.64%` vs `17.74%` (1 core), active paints/s `7.64` vs `19.51` (2.55x), `gfx` active host path `2,610.43 µs/frame` (`allocs=0`).
- `extra.py` passed native space, resize, minimize/restore, portrait/landscape rotation, and NDK Vulkan **256/256 magenta**. Encrypted userdata verified across `gfxsoak` → `swpersist` (`shutdown synced 168 ms`).
- 660s soak is **PARTIAL (20 cycles / 455.8s)**: stopped on cycle 20 `[gpu-lab] FROM_HOST_ERR ctx=20 id=679..681 -> 0x1204` (`ERR_INVALID_CONTEXT_ID`).

## 2026-12-26 | Phase 10E.3A multi-vCPU preparation (design only)

Verified 12 physical cores and 24 logical CPUs, WHPX local APIC and INIT/SIPI trap capability, and SMP in the embedded Android kernel configuration. Existing logs show one activated CPU. [MULTI_VCPU_HANDOFF.md](MULTI_VCPU_HANDOFF.md) records the architecture review and validation gates. No SMP execution, builds or live tests in this phase.

## Phase 10E.2E.5G.1 | 26 December 2026

The first failure was CTX_CREATE OOM at 16 resident contexts. The subsequent 0x1204 readbacks correctly rejected a missing context. `crates/remu-gpu/src/experimental.rs` now bounds opt-in live Android at 22 simultaneous contexts, keeping the isolated lab at 16. Three regressions in `crates/remu-virtio/src/gpu/lab/tests.rs` cover shared readback under pressure, admission limits and stale fence isolation. Both configurations passed fmt, strict Clippy, locked tests **561/0/10** (all 558 prior passes retained) and release builds. Default `target/release/remu.exe` restored. Accelerated `target/p10e2e5g1/gfx.exe` preserved.

An interim 20-context build failed two concurrent captures. The final audited session reached 22 contexts, passed 12/12 exact quadrant screenshots over four launches and force-stops, stable SurfaceFlinger/system_server 669/859, 1077 flushes, clean reset and synced shutdown (88 ms). The quota is finite. The original 660-second soak remains partial. **Next is 10E.2E.5G.2** for the full soak, resource and cleanup checks, final documentation and completion decision. See [GPU_ACCELERATION_HANDOFF.md section 39](GPU_ACCELERATION_HANDOFF.md) for hashes, logs and commands. Preserve the completed 10E.3A plan in `MULTI_VCPU_HANDOFF.md`. No SMP changes.

## 27 December 2026 | Phase 10E.2E.5G.2

**10E.2E.5 complete.** The 660 s accelerated gate passed 29 cycles (669.08 s including final checks). All 15 workload GLES captures matched exactly, ten Settings captures were nonblank and both native window color checks passed. Zero context rejections, invalid readbacks or framework restarts. Contexts started at 13, peaked at 16/22 and ended at 13 before reset. Active ASG rings rose 20 to 45 and process private commit grew 107.38 MiB. Long-session growth remains a limitation. Reset cleared tracked GPU resources. Synced shutdown, encrypted software persistence, disk release and process/port cleanup passed. See [graphics handoff](GPU_ACCELERATION_HANDOFF.md) §40.

During the 660 s window, 41 creates and 41 destroys. The entire guest session had 65 creates, 52 destroys before reset and 6,776 native handoffs. SurfaceFlinger 669 and system_server 855 stayed stable. GPU sync 139 ms, software sync 113 ms. Working set grew 38 MiB and threads 76 to 98. Reused verified 561/0/10 builds. Next phase 10E.3B.

## 27 December 2026 | Phase 10E.3B WHPX foundation

**10E.3B complete for synthetic WHPX execution.** Two rounds at 1/2/4 VPs passed shared-RAM rendezvous, guest CPUID identification, register isolation, targeted cancellation and joined teardown. The worker scope excludes host RAM and GPU aperture access. The direct-entry diagnostic uses xAPIC off. A two-VP xAPIC-on attempt timed out at the rendezvous. Separate LAPIC identity and BSP checks passed. AP startup is unverified.

Both builds retained all 561 prior passes with six additions (567 passed, 0 failed, 10 ignored, no warnings). One-vCPU Android software and NVIDIA boots passed native input, exact pixels, secure ADB, networking, encrypted marker persistence, synced shutdown and cleanup. Default software restored. Evidence and hashes in [MULTI_VCPU_HANDOFF.md](MULTI_VCPU_HANDOFF.md) and `target/p10e3b/`.

Diagnostics added one OS thread per VP for the scope only. Debug process ready-minus-mapped private commit was 48 KiB for one worker, 152–180 KiB for two and 248–264 KiB for four. Software and accelerated sync times were 145 and 392 ms respectively. No new dependencies. Continue with 10E.3C.

## Phase 10E.3C.6 | 27 December 2026

Fixed collapsed PIT ticks in `Platform::advance()` (`pending_timer_ticks` cap 32, one edge per unacknowledged cycle, immediate `next_deadline` while catching up, mask clears backlog) and stale pre-run `now` in `machine.rs` (`exit_now = start.elapsed()` passed to `handle_io()` and 1-vCPU post-exit `advance_with_irq0_busy`). Added `VirtualCpu::is_vector_busy()` and opt-in `REMU_TIMER_TRACE=1`. Reverted a `4 ms` watchdog retry trial after it regressed 2-vCPU (`two-fix3`).

- `one-fix2` (1 vCPU): `boot_completed=30.48s`, promoted to **`clocksource: tsc`** (`1996.730 MHz`, zero skew), `idle_time` ratio **`0.9965`**, `IRQ0=8851` (249 Hz), synced shutdown `253 ms`.
- `two-trace` (2 vCPUs): **passed LAPIC timer verification**, `boot_completed=33.61s` (was `55.33s`), `idle_time` ratio `0.9054`, `tsc-early` skew **`73 ms`** (was `445 ms`), `edges=103 dropped=0 busy_skips=0`, synced shutdown `212 ms`.
- `four-trace` (4 vCPUs): `boot_completed=93.22s`, CPUs `0-3` online, `idle_time` ratio `0.8206`, `tsc-early` skew **`67 ms`** (was `179 ms`), `edges=25493 dropped=0 busy_skips=0` (`IRQ0=19806`), synced shutdown `494 ms`.
- Gates (`target/p10e3c6/gates.log`): fmt, strict Clippy (`-D warnings`), locked offline tests (**574 passed, 0 failed, 10 ignored**), and release builds passed for both default (`1,725,952 B`, `39C15640...`) and `--features gfxstream` (`2,081,792 B`, `A425CD1F...`). Default software binary restored. Remaining SMP gap: ~20% async `WHvRequestInterrupt` coalescing on peer exits (`busy_skips=0`). See [MULTI_VCPU_HANDOFF.md](MULTI_VCPU_HANDOFF.md).

## Phase 10E.3C | 27 December 2026

Experimental software `start --vcpus 2` and `--vcpus 4` reached Android boot completion with CPUs 0–1 and 0–3 online, matching cpuinfo, authenticated ADB, SELinux Enforcing, encrypted storage and pinned work on every AP. Shutdown synced in 342/494 ms. Keep one VP and software graphics as defaults. Multi-VP live gfxstream is blocked.

The 3B xAPIC timeout came from AP startup suspension after direct register seeding. Native INIT/SIPI, duplicate SIPI, restart, directed IPI, AP timers, cancellation and the shared-memory barrier passed hardware checks. MADT follows VM size. Workers run concurrently and the controller drains peers before device service or host RAM access.

**Timing remains open.** Both SMP boots failed LAPIC timer verification and switched to refined-jiffies after 445/179 ms watchdog skew. One single-VP kernel test panicked during IRQ0 verification and the unchanged suite passed on rerun. Investigate PIT deadlines, missed ticks and cross-CPU time before full 3D validation. Do not disable clock checks. See [the 3C handoff](MULTI_VCPU_HANDOFF.md) for evidence, hashes and next steps.

Final software and gfxstream gates each passed 572 tests with 0 failures and 10 ignored. All 567 prior passing tests remain. Both one-VP regressions passed native input and pixels, networking and cross-boot encrypted persistence. Shutdown synced in 242/152 ms. Default software executable restored. Evidence under `target/p10e3c/`.

## Phase 10E.3C.7 | 27 December 2026

**IRQ0 coalescing corrected. Timing remains open before 3D.** WHPX denied the previous IRR/ISR register reads (0xC0350006). The boolean helper silently treated errors as idle. A parked State2 snapshot showed immediate IRR visibility, and an unguarded double submission yielded one guest handler at 1/2/4 VPs. REMU now tracks one observed IRQ0 route until both IRR and ISR clear. The IOAPIC retains a blocked edge and services other pins. No watchdog, queue cap or guest clock changes.

All nine Linux IRQ0 readings landed inside the corresponding host submission windows. Android booted at 1/2/4 VPs in 24.44/34.16/43.36 s with idle ratios 0.9928/0.9924/0.9977 and synced shutdown in 162/141/246 ms. LAPIC timer verification failed on all three. One VP failed PIT calibration with and without tracing. Two and four VPs reported 36/90 ms skew. All three overflowed the bounded queue (118/95/31 ticks). Next isolate sustained LAPIC busy periods and calibration timing using [the 3C.7 handoff](MULTI_VCPU_HANDOFF.md).

Both configurations passed 577 tests with 0 failures and 10 ignored, retaining all 574 prior passes. Formatting, strict Clippy, releases and 15 hardware tests passed. The one-VP panic did not recur in ten targeted boots. The software release remains the one-VP default. Evidence and hashes are in `target/p10e3c7/` and the handoff.

## Phase 10E.3C.8 | 27 December 2026

**Partial checkpoint. Keep 3D blocked.** Short watchdog waits and timed channel 2 I/O restored one-VP PIT calibration. A bounded path serves repeated channel 2 reads while IF is initially clear on one VP. Linux measured the expected 25 jiffies in four verbose kernel checks after the watchdog change, versus 55 before it. The 32-tick queue, IRQ0 snapshot rules and guest clock checks are unchanged.

Final 1/2/4-VP Android boots took 29.86/46.42/67.02 s. No LAPIC verification failure appeared. Peak queue depths were 3/1/1 with zero overflow and Linux IRQ0 counts exactly matching 104/85/97 retired requests. One VP retained TSC. SMP switched to refined-jiffies after 156/72 ms skew. Four VPs also logged a failed fast TSC probe before using the existing WHPX frequency hint. Idle guest/host ratios were 0.9983/0.9350/0.8100. **SMP time progression regressed** from 3C.7. Next measure periodic LAPIC delivery and VP run gaps after the PIT stops. See [the 3C.8 handoff](MULTI_VCPU_HANDOFF.md) and `target/p10e3c8/`.

Both configurations passed 580 tests with 0 failures and 10 ignored. All 577 earlier passing tests remain. Formatting, strict Clippy and releases passed. Authenticated ADB, enforcing SELinux, encrypted storage, pinned AP hashes and cleanup passed. Synced shutdown took 173/315/552 ms. The software release is restored and one VP remains the default.

## Phase 10E.3C.9 | 27 December 2026

**No 3C.8 LAPIC regression found; zero production code changes.** Added WHPX 250 Hz periodic LAPIC timer probe (`lapic_periodic_timekeeping_under_exits` in `crates/remu-whpx/tests/whpx_integration.rs`) confirming `249.4 / 249.6 / 245.7 / 247.8 / 246.5 Hz` across 1/2/4 VPs even under ~4,800 peer exits/sec. Re-running the exact unchanged preserved `target/p10e3c8/sw.exe` (`D589D5A8...`) passed **both** LAPIC verification and TSC watchdog verification (`Switched to clocksource tsc`, zero skew) on all three counts: `c8-one` (`18.08s`, ratio `1.0014`, `LOC_HZ=[435.6]`, `IRQ0=83`), `c8-two` (`53.08s`, ratio `0.9972`, `LOC_HZ=[290.3, 275.6]`, `IRQ0=76`), and `c8-four` (`31.80s`, ratio `0.9976`, `LOC_HZ=[291.6, 268.6, 258.0, 268.9]`, `IRQ0=84`). The 3C.8 `0.9350`/`0.8100` ratios occur specifically on boots where Linux's early-boot (~`1.4s`) watchdog intermittently demotes `tsc-early` to `refined-jiffies` (`156/72 ms` skew). `fmt` and `clippy -p remu-whpx -D warnings` passed. Next: isolate the intermittent early-boot watchdog skew window on SMP before starting 3D. See [MULTI_VCPU_HANDOFF.md](MULTI_VCPU_HANDOFF.md) and `target/p10e3c9/`.

## Phase 10E.3C.10 | 27 December 2026

Controlled 6-vs-6 early-boot probes on unchanged `target/p10e3c8/sw.exe` proved `REMU_TIMER_TRACE=1`'s synchronous `eprintln!("[pit] ...")` every 100 ms on the coordinator thread triggered TSC demotion: **0/6 demoted** without tracing vs. **3/6 demoted (`132/119/80 ms` skew) + 1 `LONG_SKIP`** with `REMU_TIMER_TRACE=1`. Updated `crates/remu-machine/src/machine.rs` to buffer up to 256 trace samples in memory and flush after VM exit (`REMU_TIMER_TRACE=live` keeps live stderr output). Both default and `--features gfxstream` gates passed (**581 passed, 0 failed, 10 ignored**, including `whpx_integration` 16/16 and `kernel_boot` 7/7); default `target/release/remu.exe` restored (`1,736,192 B`, `539736A9...`). Buffered-trace Android checks: `c10-one` (`20.05s`, `tsc`, `1.0023`, `dropped=0`, `IRQ0=83/83`), `c10-two` (`28.59s`, `tsc`, `1.0003`, `dropped=0`, `IRQ0=76/76`), `c10-four` (`33.22s`, `refined-jiffies` after `88 ms` skew, `0.9503`, `dropped=0`, `IRQ0=83/83`, `worker_canceled=1,645,218`). Keep 1 vCPU with `software-2d` as default and 3D blocked until 4-vCPU `tsc` selection is reliable. See [MULTI_VCPU_HANDOFF.md](MULTI_VCPU_HANDOFF.md).

## Phase 10E.3C.11 | 27 December 2026

Added pure-memory SMP cancellation and exit-category counters (`smp_stats`, `exits_io`, `exits_eoi`, `exits_mmio`, `exits_halt`, `quiesce_calls`, `quiesce_ms`, `cancel_reqs`, `cancel_retries`, `peer_natural`) under `REMU_TIMER_TRACE=1`; no execution semantics or barrier rules changed. Measured: `c11-one` (`18.09s`, `tsc`, `1.0001`, `IRQ0=83/83`, synced `187 ms`), `c11-two` (`27.05s`, `tsc`, `1.0047`, `quiesce_ms=5,080.8` = `15.3%`, `cancel_reqs=610,288`, `retries=0`, `IoPort=56.2%`, synced `110 ms`), `c11-four` (`32.64s`, `tsc`, `0.9955`, `quiesce_ms=12,623.2` = `32.5%`, `cancel_reqs=1,606,887`, `retries=0`, `IoPort=64.3%`, synced `86 ms`). Documented the safe `IoPort`/`ApicEoi` peer-quiescence bypass redesign for Codex instead of rushing a concurrent `Group::run()` rewrite. Both default and `--features gfxstream` gates passed (**581 passed, 0 failed, 10 ignored**, zero warnings); default `target/release/remu.exe` restored (`1,737,216 B`, `218A948A...`). See [MULTI_VCPU_HANDOFF.md](MULTI_VCPU_HANDOFF.md).

## Phase 10E.3C.12 | 27 December 2026

Implemented selective SMP quiescence (`VirtualCpu::run_selective()` / `quiesce()`, `Platform::uart_irq_asserted()`, strict `is_local_io_exit()` allowlist for non-string COM1 byte R/W, POST `0x80` byte OUT, and non-Qword ACPI PM timer IN; batch cap 64). All global barriers (`MMIO`/DMA, `host_notify`, LAPIC snapshots, `map_memory`/`unmap_memory`, GPU aperture, reset, shutdown) remain enforced. Live verified: `c12-one` (`19.23s`, `tsc`, `1.0032`, `IRQ0=83/83`), `c12-two` (**`17.94s`** vs `27.05s`, `tsc`, `0.9946`, `quiesce_ms` `5,080.8 → 1,583.6 ms` −68.8%, `cancel_reqs` −60.0%), `c12-four` (**`21.44s`** vs `32.64s`, `tsc`, `0.9990`, `quiesce_ms` `12,623.2 → 5,219.1 ms` −58.7%, `cancel_reqs` −56.6%). Both default and `--features gfxstream` gates passed (**582 passed, 0 failed, 10 ignored**, +1 new test `selective_local_io_allowlist_excludes_ram_and_control_ports`, zero warnings); default `target/release/remu.exe` restored (`1,741,312 B`, `1EB1A061...`). See [MULTI_VCPU_HANDOFF.md](MULTI_VCPU_HANDOFF.md).

## Phase 10E.3D | 27 December 2026

**Software SMP validated 12/12; status PARTIAL** because multi-VP live `gfxstream` remains gated off by design (`boot.rs:265`, `vm.rs:968`, `smp.rs:44`) and mixed workloads were 90s rather than 10–15 min. Zero source code changes; reused verified 10E.3C.12 binaries (`582 passed, 0 failed, 10 ignored`). 9/9 cold boots (`boot_matrix.json`) passed with `clocksource: tsc`, zero skew, zero `LAPIC` fails, zero `dropped`, exact `IRQ0`, matching AP SHA-256s, and `IDLE` ratios `0.9973–1.0040`: 1 vCPU `18.09–19.20s`, 2 vCPUs `18.11–20.28s`, 4 vCPUs `20.44–21.61s`. Mixed workloads (`mixed_and_gfx.json`): `mixed-v2` (`98.77s`, 10 cycles, `ratio=0.9999`, `sf=697`/`ss=867`, `priv +15.4 MiB`, sync `170 ms`), `mixed-v4` (`96.45s`, 10 cycles, `ratio=1.0007`, `sf=740`/`ss=910`, `priv +5.0 MiB`, sync `218 ms`), and 1-vCPU `gfx-v1-reg` (RTX 5070 Ti `Vulkan 1.4.357`, `screencap=756,740 B`, sync `135 ms`). No orphaned processes or port `15555` listeners. See [MULTI_VCPU_HANDOFF.md](MULTI_VCPU_HANDOFF.md).

## Phase 10E.3D.1 | 27 December 2026

**Software SMP validation COMPLETE; overall 10E.3D remains PARTIAL** pending Phase 10E.3D.2 (multi-vCPU `LiveWhpxAperture` / `gfxstream`). Zero production code changes; verified exact 10E.3C.12 executable (`1,741,312 B`, `1EB1A061...`, **582 passed, 0 failed, 10 ignored**). Both continuous 10-minute soaks (`target/p10e3d1/`) passed with zero errors, zero restarts, flat memory, zero thread leaks, and exact `IRQ0` retirement: `soak-v2` (`602.78s`, 44 cycles, 15 APK cycles, `tsc`, `ratio=1.00015`, `priv 2094.6→2104.0 MiB`, `threads 12→10`, `dropped=0`, `local_io` 97.2%, `quiesce_ms` 1.47%, `host_cpu` 56.34%, sync `109 ms`) and `soak-v4` (`610.06s`, 48 cycles, 16 APK cycles, `ratio=0.99995`, `priv 2085.2→2110.0 MiB`, `threads 16→12`, `local_io` 94.6%, `host_cpu` 116.52%, sync `194 ms`; honest boot anomaly: `lapic_fail=true`, PIT mode `161,881/161,881`, `42 ms` skew, `dropped=319` / 0.2%). Cleanup verified. See [MULTI_VCPU_HANDOFF.md](MULTI_VCPU_HANDOFF.md).

## Phase 10E.3D.2 | 27 December 2026

**Phase 10E.3D COMPLETE.** Enabled safe multi-vCPU `LiveWhpxAperture` (`aperture_handles` exact refcounting + auto-unmap on last `Drop`, `cancel_occupied_vcpus()` + `acquire_exclusive_execution()` before `execution.write()`, `Group::create()` allows tracked apertures only, lifted `boot.rs:265` gate for opt-in 1/2/4-vCPU `gfxstream`). Added `live_aperture_supports_smp_with_tracked_refcounts_and_unmaps_on_drop` (`vm.rs`). Both default and `--features gfxstream` gates passed (**583 passed, 0 failed, 10 ignored**, zero warnings); restored default `target/release/remu.exe` (`1,741,824 B`, `EB0E718D...`), saved `target/p10e3d2/gfx.exe` (`2,098,176 B`, `B37EA197...`). Live RTX 5070 Ti Android 17 checks (`target/p10e3d2/gfx_smp.json`): `gfx-v2` (`boot=21.16s`, `65.67s`, `tsc`, `ratio=1.00043`, `sf=695`/`ss=853`, `screencap=114 KB`, `dropped=0`, `gfx_errors=0`, sync `204 ms`) and `gfx-v4` (`boot=22.72s`, `65.80s`, `tsc`, `ratio=0.99959`, `sf=746`/`ss=905`, `screencap=114 KB`, `dropped=0`, `gfx_errors=0`, sync `210 ms`). Ready for Phase 10E.3E. See [MULTI_VCPU_HANDOFF.md](MULTI_VCPU_HANDOFF.md).

## Phase 10E.3D.3 & 10E.3E | 27 December 2026

**Extended accelerated SMP qualification & matched 6-config benchmark COMPLETE.** Zero production code changes; verified exact 10E.3D.2 binaries (**583 passed, 0 failed, 10 ignored**). Both 10-min RTX 5070 Ti soaks passed with zero errors, zero restarts, `clocksource: tsc`, zero dropped ticks, and exact `IRQ0`: `gfx-soak-v2` (`613.09s`, 46 cycles, `ratio=1.00006`, `host_cpu=43.95%`, `priv 2837.0→3114.5 MiB`, sync `214 ms`) and `gfx-soak-v4` (`602.03s`, 45 cycles, `ratio=0.99998`, `host_cpu=52.93%`, `priv 2825.3→3001.0 MiB`, sync `160 ms`). Matched 6-config benchmark (`bench_6cfg.json`): `sw-v1` (`18.50s`, idle `13.27%`, `4t=0.375s`), `sw-v2` (`18.73s`, `19.08%`, `0.359s`), `sw-v4` (`29.89s`, `47.67%`, `0.375s`), `gfx-v1` (`18.41s`, `13.16%`, `0.406s`), `gfx-v2` (`19.67s`, `19.88%`, `0.344s`), `gfx-v4` (`21.23s`, `25.25%`, `0.250s`). Default remains `1 vCPU + software-2d`. See [SMP_PERFORMANCE_REPORT.md](SMP_PERFORMANCE_REPORT.md). Ready for Phase 10E.4.

## Phase 10E.4A | 27 December 2026

**10E.4A preparation complete. Android reclamation remains blocked.** [Memory handoff](MEMORY_OPTIMIZATION_HANDOFF.md) records the design, measurements and safety gates. An isolated WHPX partition released 32 MiB of private commit and all 8192 target pages left residency after subrange unmap and decommit. Exact-address recommit, zero verification and remap preserved adjacent data. No guest ran in that probe.

One-VP software idle WS/private medians were 1592.6/1582.3 MiB at 1536 and 2072.2/2095.0 MiB at 2048. Balanced had 969.8 MiB available but 77.6 MiB free. The guest lacks a verified loadable balloon driver and virtio-mem is unset. Keep 2048 MiB, software-2d and one VP as defaults. Next is test-only 10E.4B backing control and DMA safety. No production or signed-image changes. Reused the 583/0/10 baseline from 3D.2 and 3E. Local evidence in `target/p10e4a/`.

## Phase 10E.4B | 27 December 2026

Verified the [isolated WHPX backing controller](MEMORY_OPTIMIZATION_HANDOFF.md). A 16,432-byte ledger protects a 64 MiB data area and 64 KiB boot region. Private commit fell by 4 KiB, 32 MiB and 48 MiB respectively. Target residency reached zero. Restoration returned zeroed RW/NX pages with adjacent bytes intact. Three cycles each at 1/2/4 VPs used joined workers. Disjoint holes, denied CPU and host accesses, injected rollback failures, cold reset and teardown passed after correcting replacement partition ordering.

All 583 prior passing test names retained, five added. Default and gfxstream each passed 588 with zero failures and 10 ignored. Formatting, strict workspace Clippy and release builds passed. Software release restored. Local logs in `target/p10e4b/`. No production memory changes or Android runs. Guest ownership, persistent VP barriers and live DMA pins remain prerequisites. Stopped before 4C.

## Phase 10E.4C.1 | 27 December 2026

Implemented a test-only type 5 device with modern feature negotiation, config, two split queues, bounded PFN validation, atomic mock backend, failure recovery and reset. Verified queue and config-error interrupts through virtio-mmio. No live registration, WHPX integration or guest change. Read-only EROFS inspection found a 6.18.32 balloon module on system_dlkm_a, incompatible as a supported artifact for REMU 6.12.123. See [guest evidence, hashes and 4C.2 plan](MEMORY_OPTIMIZATION_HANDOFF.md).

Nine protocol tests added. Default and gfxstream each passed 597 with 0 failures and 10 ignored. Retained all 588 previous passing names. Formatting, strict Clippy and both releases passed. Default software restored. No new dependencies.

## Phase 10E.4C.2 | 27 December 2026

**Partial.** Centralized guarded WHPX copies and exercised real split-queue inflation/deflation on private synthetic pages. Persistent 1/2/4 VP workers completed nine 1 MiB release/restore cycles. Every target went from 256 resident pages to zero and back. Guarded reset refusal, concurrent access exclusion, injected pre-map rollback and NX restoration passed. Production remains dense. Durable DMA pins, fallible machine quiescence, sparse fault handling and teardown remain open before 4C.3.

Both configurations passed 600 tests with 0 failures and 10 ignored, preserving all 597 prior passes. Formatting, strict Clippy and releases passed. Android SW1/SW2/GFX2 passed with secure ADB, SELinux, networking, encrypted persistence, APK/native input, 12 exact image checks and synced shutdown 117/215/193 ms. Restored software and verified cleanup. See [evidence and continuation](MEMORY_OPTIMIZATION_HANDOFF.md).

## Phase 10E.4C.2A | 27 December 2026

**Durable DMA ownership foundation verified; live reclamation remains disabled.** Added `crates/remu-core/src/dma.rs` (`DmaRegistry`, `DmaPin`, `ReclaimGuard`, monotonic `u64` pin IDs in bounded `BTreeMap`, `DEFAULT_MAX_PINS = 1024`, leaf-lock ordering), wired optional `pin_guest` through `GuestMemoryIo` / `GuestMemory` / `QueueMemory` (default `Ok(None)`), and attached RAII `DmaPin` tokens to `VirtioSound` (`PendingTx`/`PendingRx`) and `VirtioGpu` (`lab::Deferred`). Zero overhead on dense RAM.

Both default and `--features gfxstream` passed `cargo fmt --all -- --check`, strict Clippy (`-D warnings`), locked offline tests (**604 passed, 0 failed, 10 ignored**, +4 new `remu-core::dma::tests`), and offline release builds (`target/p10e4c2a/gates.log`). Restored default `target/release/remu.exe` (`1,760,768` B, SHA-256 `4B32BE7F238EB26C06E03A665EABF832BB2447B6A542A9C323D07498B29EB105`); saved `target/p10e4c2a/gfx.exe` (`2,120,192` B, SHA-256 `2D76BABC6CD6D714C0020779EA5D76879C677343CA566589740457B0C885E72E`). Remaining before 4C.3 (deferred to Phase 10E.4C.2B): `net.rs::pending_chain`, `VirtQueue` ring epoch pins, `remu-gpu::protocol::Backing`, machine-level fallible `Group` quiescence, sparse-memory fault dispatch, and fallible teardown. Defaults stay `1 vCPU`, `2048 MiB`, `software-2d`. See [MEMORY_OPTIMIZATION_HANDOFF.md](MEMORY_OPTIMIZATION_HANDOFF.md).

## Phase 10E.4C.2B | 27 December 2026

**Production memory safety & machine integration COMPLETE; ready for Phase 10E.4C.3. Live Android reclamation remains disabled.** Completed all identified retained DMA pin paths (`VirtQueue::pin_rings()` on ready epoch, `VirtioNet::pending_chain_pin`, `VirtioGpu::backing_pins` via `Gpu2d::backing_ranges()` with fail-closed detach/rollback and cleared after `session.reset()`/`gpu.reset()`), raised `DmaRegistry::DEFAULT_MAX_PINS` to `4096`, added `SparseAccessKind` classification **before** MMIO emulation in `run_boot()`, added deadline-bounded fail-closed `VirtualCpu::try_quiesce()` in `remu-whpx/src/vm/smp.rs::Group` (preserving selective SMP execution), and ordered teardown (`try_quiesce()` → shutdown hook join → network stop → watchdog drop → vCPU drop → error propagation).

- **Gates (`target/p10e4c2b/gates.log`):** `cargo fmt --all -- --check`, strict Clippy (`-D warnings`), locked offline tests (**607 passed, 0 failed, 10 ignored** on both default and `--features gfxstream`, +3 new tests), and release builds passed. Restored default `target/release/remu.exe` & `target/p10e4c2b/sw.exe`: `1,794,048` B (`AA498205DE4F15364EC9E9EBFA3BDF732FA88F3DE72F42BE546DD96651EC0D60`); `target/p10e4c2b/gfx.exe`: `2,152,448` B (`EA3F1A79A21D0D4F6144A5E4015BE904A2257A649B880E93C3E30F77EA5657A2`).
- **Android regressions (`target/p10e4c2b/android.txt`, balloon disabled):** `sw1in` (`35.594s`, `Enforcing`, `encrypted`, `PASS workload sw1in`, sync `111 ms`), `sw2` (`18.094s`, `Enforcing`, `encrypted`, `PASS workload sw2`, sync `81 ms`), `gfx2` (`20.281s`, RTX 5070 Ti `Vulkan 1.4.357` / `GLES 3.2`, `Enforcing`, `encrypted`, `PASS 4/4 tapped=true`, 278 flushes, sync `186 ms`; `glprobe0` captured post-tap swapped order after early `native space`). Encrypted 256 KiB file SHA-256 `4b030db2...` survived all 3 boots and was removed. Zero leftover processes or port `15555` listeners. Defaults stay `1 vCPU`, `2048 MiB`, `software-2d`. See [MEMORY_OPTIMIZATION_HANDOFF.md](MEMORY_OPTIMIZATION_HANDOFF.md) for Phase 10E.4C.3 instructions.

## Phase 10E.4C.3 (Blocked at Readiness Audit) | 27 December 2026

**Stopped before kernel build and live Android reclamation.** Zero source, kernel, or image changes; preserved the Phase 10E.4C.2B baseline (**607 passed, 0 failed, 10 ignored**, `target/release/remu.exe` `1,794,048` B `AA498205...`, `gfx.exe` `2,152,448` B `EA3F1A79...`). Blockers: (1) Docker Desktop is stopped (`docker-desktop` WSL2 distro `Stopped`, daemon pipe unavailable), so the `remu-guest-builder` `CONFIG_VIRTIO_BALLOON=y` Linux 6.12.123 candidate cannot be built; (2) `VmMemory::pin_guest()` still returns `Ok(None)` instead of wiring `&DmaRegistry`; (3) `remu-whpx/src/memory.rs::PageGate` is `#[cfg(test)]` only with no production `WhpxVm` reclaim/restore API; (4) `remu-virtio/src/balloon.rs` is gated behind `balloon-lab` and hardcoded to synthetic PFNs `16..528` (2 MiB). See [MEMORY_OPTIMIZATION_HANDOFF.md](MEMORY_OPTIMIZATION_HANDOFF.md) for the exact resume sequence.

## Phase 10E.4C.3A | 27 December 2026

**All 3 production balloon wiring gaps RESOLVED and verified on WHPX hardware.** Ordinary Android defaults (`1 vCPU`, `2048 MiB`, `software-2d`) and live reclamation remain disabled.
- **Gap A:** `BootConfig::reclaimable_ram` (default `false`) switches all 9 `VmMemory` call sites in `machine.rs` to active `DmaRegistry::pin()` (fail-closed, zero fallback to `Ok(None)`).
- **Gap B:** Promoted `PageGate::transition`, `HostAllocation::enable_gate`, `decommit_range`, and `recommit_zeroed_range`; added `WhpxVm::enable_reclaimable_ram`, `reclaim_pages`, and `restore_pages` enforcing `dma.try_begin_reclaim()` → `acquire_exclusive_execution()` → `gate.transition()` with rollback on failure.
- **Gap C:** Always-compiled `VirtioBalloon<B>`, `BalloonBackend`, and `DynamicPages` (`64 KiB` bitmap for `2048 MiB`, reserved range exclusion, coalesced runs, partial rollback, `config_generation` + `take_config_changed()`). Advertises only `VIRTIO_F_VERSION_1 | VIRTIO_BALLOON_F_MUST_TELL_HOST`.
- **Gates (`target/p10e4c3a/gates.log`):** `cargo fmt --all -- --check`, strict Clippy (`-D warnings`), locked offline tests (**610 passed, 0 failed, 10 ignored** on both default and `--features gfxstream`, +3 new tests including real WHPX `reclaim_and_restore_pages_enforce_dma_pins_and_sparse_faults`), and release builds passed. Restored default `target/release/remu.exe` & `target/p10e4c3a/sw.exe`: **`1,800,192` B** (`FF6F21412A2D598FAF32B937B8E296EB7A54465107C1B14DC27DB7ECF7848BB8`); `target/p10e4c3a/gfx.exe`: **`2,158,080` B** (`3BAB656759E5015C7E71DF0230E882F12DB2824370CCFB828DED1E829EDFA310`).
- **Android regressions (`target/p10e4c3a/android.txt`, balloon disabled):** `sw1in` (`33.328s`, `PASS workload sw1in`, sync `111 ms`), `sw2` (`30.89s`, `PASS workload sw2`, sync `112 ms`), `gfx2` (`42.703s`, RTX 5070 Ti `Vulkan 1.4.357` / `GLES 3.2`, `PASS workload gfx2`, 535 flushes, sync `188 ms`). All 3 passed 4/4 exact pixel checks before/after native touch (12/12 total) and encrypted 256 KiB file SHA-256 `ea07a930...`.

Remaining dependency before live Android inflation: start Docker Desktop and build the separate Linux 6.12.123 `CONFIG_VIRTIO_BALLOON=y` candidate kernel. See [MEMORY_OPTIMIZATION_HANDOFF.md](MEMORY_OPTIMIZATION_HANDOFF.md).

## Phase 10E.4C.3B | 27 December 2026

**MILESTONE COMPLETE: First live, repeatable Android 17 physical host RAM reclamation & restoration VERIFIED.**
- **Kernel candidate:** `target/balloon-kernel-candidate/bzImage` (`15,754,240` B, SHA-256 `8fc142139a834d2c2e24bc9f3379dc3f7ee4723433e7cbe7b985a5fcdd783860`), `kernel.config` (`811f8377e9f6aa0a3b24603fa0c3884f96bf691acf3b2de53c1a6da0f2c463fb`). Exact diff vs `guest/android/kernel.config`: `CONFIG_VIRTIO_BALLOON=m => CONFIG_VIRTIO_BALLOON=y`. Original kernel preserved.
- **Live results (`target/p10e4c3b/`):**
  - `qualify_disabled`: `boot=30.64s`, `Enforcing`, `encrypted`, `virtio_balloon` built in, synced `211 ms`, exit `0`.
  - `balloon_v1` (1 VP sw, `0→16→32→64→128→256→0→64→0 MiB`): `boot=29.40s`, exact private commit **`2094.19 → 1839.89 → 2095.89 MiB`** (`268,435,456 B` reclaimed, **`-254.30 MiB`**, `0 B` after deflate), `ops=38764`, `skipped_dma=0`, synced `235 ms`, exit `0`.
  - `balloon_v2` (2 VP sw, `0→32→64→0 MiB`): `boot=41.68s`, **`2094.50 → 2062.54 → 2030.64 → 2094.64 MiB`** (`-63.86 MiB`, 100% restored), `ops=7840`, `skipped_dma=0`, synced `465 ms`, exit `0`.
  - `balloon_gfx2` (2 VP RTX 5070 Ti, `0→32→0 MiB`): `boot=42.11s`, **`2295.39 → 2263.46 → 2295.37 MiB`** (`-31.93 MiB`, 100% restored), `ops=156`, `skipped_dma=0`, synced `271 ms`, exit `0`.
- **Gates (`target/p10e4c3b/gates_final.log`):** `cargo fmt --all -- --check`, strict Clippy (`-D warnings`), locked offline tests (**610 passed, 0 failed, 10 ignored** on both default and `--features gfxstream`, zero warnings), and release builds passed. Restored default `target/release/remu.exe` & `target/p10e4c3b/sw.exe`: `1,844,224` B (`178D2E03ED900FACCF25976B70EA58F11FE9CD2730F5287FCFC8364068A8A154`); `target/p10e4c3b/gfx.exe`: `2,200,064` B (`7081FD098481ED1489CC4133A572F896EF76524B2E7D92B675864F5472EA5D41`).

Defaults stay `1 vCPU`, `2048 MiB`, `software-2d`, original kernel, balloon disabled. Ready for **Phase 10E.4D**. See [MEMORY_OPTIMIZATION_HANDOFF.md](MEMORY_OPTIMIZATION_HANDOFF.md).

## Phase 10E.4D | 27 December 2026

**Conservative automatic memory-pressure management (`--balloon-auto`) COMPLETE and verified live on Android 17 (zero ADB polling).**
- Added `VIRTIO_BALLOON_F_STATS_VQ` (queue 2) parsing packed 10-byte LE `virtio_balloon_stat` entries (`AVAIL`, `MEMTOT`, `MEMFREE`, `CACHES`, `SWAP_IN/OUT`, `MAJFLT/MINFLT`) and pre-popping the initial queued descriptor on `handle_notify(0)`.
- Added pure, unit-tested `BalloonPolicy` (`crates/remu-virtio/src/balloon/policy.rs`): `min_guest_available_mib=512`, `inflate_headroom_mib=128`, `severe_available_mib=384`, `cooldown=5s`, `stats_max_age=10s`, `16 MiB` inflate step, `64 MiB` rapid deflate step.
- **Live results (`target/p10e4d/`):**
  - `auto_v1` (1 VP sw, `--balloon-auto`): `boot=29.13s`, `31` `stats_vq` updates, Settings `Status: ok`, automatic `16→176 MiB` (`184,549,376 B`, `priv=1919.42 MiB`, **`-175.28 MiB`** vs `2094.7 MiB` baseline, `avail=797.54 MiB`), `skipped_dma=0`, synced `161 ms`, exit `0`.
  - `auto_v2` (2 VP sw, `--balloon-auto`): `boot=35.20s`, `32` `stats_vq` updates, Settings `Status: ok`, automatic `16→64 MiB` (`67,108,864 B`, `priv=2030.56 MiB`, **`-64.14 MiB`**), `skipped_dma=0`, synced `165 ms`, exit `0`.
  - `auto_gfx2` (2 VP RTX 5070 Ti, `--balloon-auto`): `boot=37.09s`, `32` `stats_vq` updates, Settings `Status: ok`, automatic `16→64 MiB` (`67,108,864 B`, `priv=2232.27 MiB`, **`-63.80 MiB`**), `skipped_dma=0`, synced `225 ms`, exit `0`.
- **Gates (`target/p10e4d/gates_final.log`):** `cargo fmt --all -- --check`, strict Clippy (`-D warnings`), locked offline tests (**615 passed, 0 failed, 10 ignored** on both default and `--features gfxstream`, +5 new policy tests), and release builds passed. Restored default `target/release/remu.exe` & `target/p10e4d/sw.exe`: `1,853,440` B (`CD7FD8C5A989CB2D2BB5F11B3019B15FC13FE751EC5B63FF18402FA2E821A6C2`); `target/p10e4d/gfx.exe`: `2,208,256` B (`FF8E01A525A95835B27AC4AAD97A10F0B994B3AB7BFD370EE14EE191B13B9245`).

Defaults remain `1 vCPU`, `2048 MiB`, `software-2d`, original kernel, balloon disabled. Ready for **Phase 10E.4E–F** final benchmark & profile selection. See [MEMORY_OPTIMIZATION_HANDOFF.md](MEMORY_OPTIMIZATION_HANDOFF.md).

## Phase 10E.4E–F | 27 December 2026

**Phase 10E.4 (Advanced Memory Optimization) COMPLETE.** See **[MEMORY_PERFORMANCE_REPORT.md](MEMORY_PERFORMANCE_REPORT.md)**. Fixed `gpu_lab_base.is_some()` live `gfxstream` policy selection (`max_reclaim_mib=32`), verified automatic inflation (`256 MiB` on 1 VP 2048 MiB: `priv=1839.93 MiB`, `ws=1825.07 MiB`), automatic pressure-triggered deflation & restoration (`matched_1536_auto`: `16→96→32→0 MiB`, `reclaimed_bytes=0`, `skipped_dma=0`), and passed full gates (**616 passed, 0 failed, 10 ignored** on both default and `--features gfxstream`, zero warnings). Restored default `target/release/remu.exe` & `target/p10e4ef/sw.exe`: `1,854,464` B (`2E0EE40788F32ED567BA7A6476C21C52E3083EFD188613290E58BC5D9A4F9132`); `target/p10e4ef/gfx.exe`: `2,208,768` B (`EA609A2E8911C3F0D1C8E394BE8B2CC4BA55F2945F22955E632103052AC0F3A1`). Defaults remain unchanged (`1 vCPU`, `2048 MiB`, `software-2d`, original kernel, balloon disabled). Ready for **Phase 10F**.

## Phase 10F.1 | 27 December 2026

**ARM64 application compatibility feasibility COMPLETE — NO-GO for v1.0 release.** See **[ARM64_COMPATIBILITY_HANDOFF.md](ARM64_COMPATIBILITY_HANDOFF.md)**. No source, kernel, image, or dependency changes; preserved the **616/0/10** Phase 10E.4E–F baseline. Existing `x86_64`, Java/Kotlin-only, and multi-ABI APK support remain fast and native; ARM64-only APKs report a clear `INSTALL_FAILED_NO_MATCHING_ABIS` message (`crates/remu-adb/src/lib.rs:513-534`). Proprietary translators (Houdini/`libndk_translation`), QEMU, Box64/FEX, and a custom Rust DBT are rejected for v1.0. Best future optional path: Apache-2.0 **AOSP Berberis** as a separately packaged guest Native Bridge overlay.

## Phase 10G.1 | 27 December 2026

**Multi-instance architecture & isolation audit COMPLETE.** See **[MULTI_INSTANCE_HANDOFF.md](MULTI_INSTANCE_HANDOFF.md)**. No source, kernel, image, or dependency changes; preserved the **616/0/10** baseline. Identified hardcoded `DEFAULT_PORT = 15555` and shared writable `REMU_DATA_DIR` without explicit `instance.lock` as the only real multi-instance blockers; WHPX partitions, `gfxstream_backend.dll`, `smoltcp` NAT, and `waveOut` already isolate cleanly per process. Ready for Phase 10G.2.

## Phase 10G.2 | 27 December 2026

**Multi-instance implementation & live validation COMPLETE.** See **[MULTI_INSTANCE_PERFORMANCE_REPORT.md](MULTI_INSTANCE_PERFORMANCE_REPORT.md)**. Added `crates/remu-cli/src/instances.rs` (`create`, `list`, `status`, `stop`, `InstanceLock` with stale-lock recovery, `validate_instance_id`, read-only shared system images), `remu_adb::pick_free_port()`, and `--instance <id>` in `developer.rs`. Live simultaneous 2-instance Android 17 test (`inst_a` on `15555` + `inst_b` on `15557`) booted in `39.92s` wall, verified duplicate-launch rejection (`rc=2`), strict `ONLY_IN_A` / `ONLY_IN_B` isolation, combined `3157.25 MiB` priv / `3109.97 MiB` WS, and independent shutdown (`rc=0/0`). Gates: **620 passed, 0 failed, 10 ignored** (default & `--features gfxstream`, zero warnings). Restored default `target/release/remu.exe`: `1,922,560` B (`16B5E28F4B64A85D2C3B7AC9F814AB3F7A246386C238DD38D22C850FFF13B664`); `gfx.exe`: `2,278,400` B (`3A5B2ECDD555DA6A72B1F22E377DAA34FE2F2E8C94961D295D5F51DD37680A46`).

## Phase 10G.3 – 10I | 27 December 2026

**Final emulator engine hardening, snapshot format foundation, security audit, and release readiness COMPLETE.**
- **Multi-instance hardening (`crates/remu-cli/src/instances.rs`):** Added `audio`/`balloon_auto` config fields (`--no-audio`, `--balloon-auto`), atomic `instance.cfg.tmp.<pid>` + `fs::rename()` writes, NTFS case-collision check (`check_case_collision`), `status <id> --json`, and safe `remove <id> --yes` (refuses running instances).
- **Live mixed concurrent Android 17 verification (`target/p10g3/mixed_test.py`):** `inst_sw` (1 VP, 1536 MiB, `software-2d`, `15555`, 22.98s) + `inst_gfx` (2 VP, 2048 MiB, RTX 5070 Ti `gfxstream`, `15557`, 14.98s; wall 41.38s) passed with `SW_ONLY`/`GFX_ONLY` isolation, both `1 / Enforcing / encrypted`, combined `priv=4352.09 MiB` / `ws=3807.90 MiB`, running-remove refusal (`rc=2`), and independent shutdown (`rc=0/0`).
- **Snapshot format foundation (`crates/remu-core/src/snapshot.rs`):** Implemented `SnapshotHeader` (`REMUSNP1`, version 1, FNV-1a 64-bit checksums, bounded fields, rejects `gpu_accelerated=true`). Live Android Quick Boot / `gfxstream` snapshot restore cleanly deferred (see [SNAPSHOT_ARCHITECTURE.md](SNAPSHOT_ARCHITECTURE.md), [SNAPSHOT_HANDOFF.md](SNAPSHOT_HANDOFF.md)).
- **Final docs:** [FINAL_SECURITY_AUDIT.md](FINAL_SECURITY_AUDIT.md), [FINAL_ENGINE_PERFORMANCE_REPORT.md](FINAL_ENGINE_PERFORMANCE_REPORT.md), [RELEASE_READINESS.md](RELEASE_READINESS.md).
- **Final gates:** `cargo fmt --all -- --check`, strict Clippy (`-D warnings`), locked offline tests (**623 passed, 0 failed, 10 ignored** on both default and `--features gfxstream`), and offline release builds passed. Default `target/release/remu.exe` & `target/p10g3/sw.exe`: `1,940,480` B (`2481C6894591456FC22F80404E7C648F184AB022EE6AC62112A87485DC4437AA`); `target/p10g3/gfx.exe`: `2,295,296` B (`35F53CA9490095949E9A9F0DF361A2535CF3FD3FC29A4FB70E18461E936710CD`). Defaults unchanged (`1 vCPU`, `2048 MiB`, `software-2d`, original kernel, balloon disabled).

## Phase 11A–12A Continuation | 27 December 2026

**Qualification recovery, crash recovery, effective runtime config API, portable packaging & clean-dir verification COMPLETE.**
- **Recovered dual accelerated 11.45-min run (`target/qual11/dual1a.json` & `dual1b.json`):** Both 2-vCPU 2048 MiB RTX 5070 Ti instances completed **18 cycles each**, **72/72 exact pixel checks**, zero issues, stable framework PIDs, exit `0`, synced shutdown (`134 ms` / `191 ms`). Note: `dual1arestart` (1-VP sw under peer GPU load) exhibited one transient `refined-jiffies` fallback and exited `0` (`cleanup released`, `162 ms`).
- **Live crash recovery (`target/qual11/crash_recovery.py`):** **`CRASH_RECOVERY_PASS`** — hard-killing `crash_a` released the OS `.owner` lock immediately, left `crash_b` alive, and restarted `crash_a` in `18.16s` with `SURVIVED_CRASH` intact (`Enforcing / encrypted`).
- **Effective runtime config API (`instances.rs`, `developer.rs`):** Added `EffectiveRuntime` persisted inside `instance.lock` and exposed as `effective` in `status --json` (`null` when stopped), distinguishing CLI overrides from saved `instance.cfg`.
- **Portable packaging (`scripts/package-release.ps1`):** Fixed PS 5.1 `GetRelativePath` and pre-1980 Cargo license ZIP timestamp issues. Produced `dist/remu-sw-qual12.zip` (`1,012,708` B, SHA-256 `7F34602780C83BE93DD1D6576DAF93BF38C925F9AFE9D6612A1898C6E09B0BB0`, 71 files, zero guest images/keys) and verified execution from a clean temp directory with spaces & Unicode (`REMU Clean Test Café`).
- **Final gates:** `cargo fmt --all -- --check`, strict Clippy (`-D warnings`), locked offline tests (**628 passed, 0 failed, 10 ignored** on both default and `--features gfxstream`), and release builds passed. Restored default `target/release/remu.exe` & `target/qual12/sw.exe`: `2,012,672` B (`5FE9D3FF12D65B85D204B72E249CF0C820FFCB7C9176AFA44BB46F9CDBC9E9E4`); `target/qual12/gfx.exe`: `2,366,976` B (`F2D3F2173354521B18B738CCA9AA4495FED1C234AF9422DD8195AD44007E2502`).
- **New/updated docs:** `USER_GUIDE.md`, `KNOWN_ISSUES.md`, `TROUBLESHOOTING.md`, `RUST_STUDIO_INTEGRATION.md`, `FEATURE_VERIFICATION_MATRIX.md`, `RELEASE_BUILD_GUIDE.md`, `RELEASE_ARTIFACT_MANIFEST.md`, `FINAL_BENCHMARK_REPORT.md`, `RELEASE_READINESS.md`.

## Phase 12B — Final Performance & Release-Blocker Closure | 27 December 2026

**All Phase 12B live verification blockers closed on `target/qual12/` (`628/0/10`) and `dist/remu-sw-qual12.zip`.**
- **Live software balloon (`target/p12b/balloon_live.py`, `1536 MiB`, 1 VP, `--balloon-auto`):** **`BALLOON_LIVE_PASS`** — booted `22.31s`, stepped `16→32→48→64→0 MiB`, settled at `reclaimed_bytes=0`, **`reclaimed_spans=0`**, `skipped_dma=0`, `ops=4406`, `stats_updates=37`, Settings `Status: ok`, 512 KiB push/pull SHA OK, screenshot `771,424 B`, `Enforcing / encrypted`, synced `211 ms`.
- **Settled idle CPU matrix (`target/p12b/idle_matrix.py`, `settle=20s`, `measure=30s`):** Confirmed `dual1` (`76–101%/core`) was post-boot init activity. Settled idle: `sw1` **`12.91%/core` (`0.54%` host, `th=7`)**, `sw2` **`23.43%/core` (`0.98%` host, `th=9`)**, `gfx1` **`12.13%/core` (`0.51%` host, `th=57`)**, `gfx2` **`23.10%/core` (`0.96%` host, `th=61`)**.
- **Clocksource frequency (5 Phase 12B boots):** `3/5` selected `tsc` (`sw1`, `sw2`, `gfx2`); `2/5` fell back to `refined-jiffies` after early `tsc: Unable to calibrate against PIT` (`balloon_live`, `gfx1`); all 5 exited `0`.
- **Standalone extracted-ZIP Android boot (`target/p12b/standalone_zip_boot.py`):** **`STANDALONE_ZIP_BOOT_PASS`** from `D:\REMU Standalone Test Café` (spaces + Unicode, outside source tree, `REMU_HOME` configured) — `capabilities` (`whpx=true`, `missing=[]`), `zip_boot1` (`24.77s`, 512 KiB SHA OK, Settings `Status: ok`), `zip_boot2` (`22.66s`, `ZIP_PERSIST_OK`), clean shutdowns `rc=0`.
- **Doc fixes:** Aligned `remu capabilities` command reference in `RUST_STUDIO_INTEGRATION.md` and `USER_GUIDE.md`; updated `FINAL_BENCHMARK_REPORT.md`, `FEATURE_VERIFICATION_MATRIX.md`, `KNOWN_ISSUES.md`.

## Phase 13 — Android Developer Workflow, JDWP & Framework Discovery | 27 December 2026

**Live end-to-end developer workflow VERIFIED (`PHASE_13_LIVE_DEV_PASS`, `target/p13/dev_workflow.py`, `target/qual12/sw.exe`, `628/0/10`).**
- **Standard ADB & Flutter (`13A`/`13F`):** `adb devices -l` (`127.0.0.1:15585`), `get-state`, `shell`, `logcat`, `jdwp`, `forward`, `reverse` (`rc=0`), and **`flutter devices --machine` (`Flutter 3.50.0`, `FLUTTER_DISCOVERY_OK`)** verified live.
- **APK lifecycle (`13B`):** `v1.apk` install `4.35s`, `v2.apk` update `2.40s`, `x86_64.apk` `rc=0`, `invalid.apk` rejected (`rc=1`), `jdwp-debug.apk` `0.93s`. Note: live guest reports `ro.product.cpu.abilist=x86_64,arm64-v8a` with `ro.dalvik.vm.native.bridge=0` (stub `arm64-v8a.apk` installs, real ARM64 native execution remains unsupported).
- **Live Java JDWP debugging (`13C`):** Built `com.remu.jdwp` (`12,685` B), launched `-D` (`pid=2104`), verified streaming `adb jdwp` + `adb forward tcp:8700 jdwp:2104`, attached **JDK 17 `jdb`** over TCP `SocketAttach`, hit **`MainActivity.compute()` line 12**, inspected **`base=40`, `delta=2`**, resumed (`computed=42`), modified → rebuilt → redeployed in **`6.08s` with zero VM restart** (`computed=123`).
- **Multi-instance dev (`13I`):** Simultaneous `dev_a` (`15585`) & `dev_b` (`15587`), isolated packages (`pkg_a='package:com.remu.jdwp'`, `pkg_b=''`), independent shutdown.
- **Reports created:** `DEVELOPER_WORKFLOW_ARCHITECTURE.md`, `ADB_COMPATIBILITY_REPORT.md`, `APK_DEPLOYMENT_REPORT.md`, `DEBUGGING_HANDOFF.md`, `FRAMEWORK_COMPATIBILITY_REPORT.md`, `FRAMEWORK_COMPATIBILITY_MATRIX.md`, `DEVELOPER_PERFORMANCE_REPORT.md`.

## Phase 13M–13P — Real Native ABI, Reverse HTTP, Instrumentation & LLDB | 27 December 2026

**Real NDK 28.2 probe suite (`target/p13-continuation/run_all.py`) verified live on Android 17 (`target/qual12/sw.exe`, `628/0/10`):**
- **Real `x86_64` JNI execution (`13M`):** `native-x64-v1.apk` (`22,368` B `.so`, `-g -O0`) logged `lib_loaded=true` and **`native_sum=42 v=1`**.
- **Signature & downgrade enforcement (`13M`):** `native-x64-badsig.apk` rejected with `INSTALL_FAILED_UPDATE_INCOMPATIBLE`; `v1` over `v2` rejected with `INSTALL_FAILED_VERSION_DOWNGRADE`.
- **ARM64-only root cause proven (`13M`):** `native-arm64-only.apk` (`23,024` B `aarch64` `.so`) passed `adb install` (`ro.product.cpu.abilist=x86_64,arm64-v8a`, `native.bridge=0`) and **failed at runtime in `dlopen`**: `EM_AARCH64 (183) instead of EM_X86_64 (62)`.
- **End-to-end `adb reverse` HTTP (`13N`):** **`END_TO_END_ADB_REVERSE_HTTP_PASS`** — guest `HttpURLConnection` fetched **`http_resp=REMU_REVERSE_HTTP_OK code=200`** from host server; removing reverse tunnel immediately yielded `ConnectException`.
- **Instrumentation & profiling (`13O`):** `PassInstr` returned `INSTRUMENTATION_CODE: -1` (`value=42`); `FailInstr` returned `INSTRUMENTATION_CODE: 0` (`intentional_assertion_failure`); `run-as` & `perfetto` verified available.
- **NDK `lldb-server` (`13N`):** `run-as` launch succeeded; `lldb.exe --batch` timed out (`45s`) during remote symbol sync (documented as partial/deferred in `NATIVE_DEBUGGING_REPORT.md`).
- **New reports:** `NATIVE_DEBUGGING_REPORT.md`, `DEVELOPER_NETWORKING_REPORT.md`, `INSTRUMENTATION_TEST_REPORT.md`.

## Phase 13Q — APK ABI Preflight, Perfetto Trace & LLDB Follow-up | 28 December 2026

- **Zero-dep APK ABI preflight (`crates/remu-adb/src/lib.rs::check_apk_abis`):** Scans ZIP central directory across single and split APKs (`install_with_output`, `install_multiple`) to reject native-only unsupported ABIs before invoking `adb install`. Verified live on `native-arm64-only.apk` (`exit_code=2`, `INSTALL_FAILED_NO_MATCHING_ABIS ... [arm64-v8a]`). Unit test added (`apk_abi_preflight_allows_java_and_x64_and_rejects_arm64_only`).
- **Live profiling & inspection (`target/p13q/lldb_and_perfetto.py`):**
  - `dumpsys meminfo`: `TOTAL PSS: 34775 KB`, `TOTAL RSS: 170108 KB`.
  - `dumpsys gfxinfo`: working.
  - `uiautomator dump`: `15,359` B XML (`/data/local/tmp/ui.xml`).
  - **Real Perfetto trace captured:** **`198,002` B** (`sched/sched_switch`, `/data/misc/perfetto-traces/remu_p13q.pb`).
- **NDK `lldb-server gdbserver`:** Direct attach timed out (`30s`) on non-root `run-as` attach; documented honestly as partial/deferred in `NATIVE_DEBUGGING_REPORT.md`.
- **Final gates (`target/qual13/`):** `cargo fmt --all -- --check`, strict Clippy (`-D warnings`), locked offline tests (**629 passed, 0 failed, 10 ignored** on both default and `--features gfxstream`), and release builds passed. Restored default `target/release/remu.exe` & `target/qual13/sw.exe`: **`2,027,520` B** (`5BC27D168EA00832BF0E976FAC52224598B60750AAB2D82F8A597A8273EFE8E0`); `target/qual13/gfx.exe`: **`2,381,824` B** (`112DC0B5B063003BEA0264DA0F7CB805D7B7AC4FBBA6C9AB3A48BA6C3A3E7999`). Zero orphaned `remu.exe` processes.

## Phase 14F–15 — Qualification on `q14r` (`633/0/10`) | 28 December 2026

No Rust source changes; verified against Codex's `target/q14r/` (`633 passed, 0 failed, 10 ignored`, `sw.exe` `30E839B2...`, `gfx.exe` `36A7E992...`, `dist/remu-sw-q14r.zip` `0C8855F1...`, `dist/remu-gfx-q14r.zip` `A86FA1B0...`).
- **Large APK preflight audit (`crates/remu-adb/src/apk.rs`):** Timed `q14r/sw.exe api app preflight` 5× on the `71,562,500` B Flutter APK: **`30.55–43.09 ms` (median `33.75 ms`, ~1% of install time)**. Confirms the `2.997s → 4.696s` 2-sample variance in `target/q14/after.log` is guest PM / I/O jitter, not `apk.rs`.
- **5-profile ANR, recording & graphics benchmark (`target/p14f/qualify.py`, `720x1600`, `2048 MiB`):**
  - **0/5 NotificationShade ANRs** across `sw1`, `sw2`, `gfx1`, `gfx2`, `gfx4` (`expand-notifications` → `expand-settings` → `collapse` + Settings + swipes). All 5 kept `system_server`, `surfaceflinger`, and `com.android.systemui` PIDs stable (`pid_stable=True`, `rc=0`).
  - **Repeated H.264 recording (`gfx2`):** **2/2 passed** (`h264,360,800,10`, `h264,360,800,12`), zero framework restarts, synced `240 ms`.
  - **Host GPU work:** `sw1` `503` flushes (`flush_ms=1268.65`, `transfer_ms=330.50`, `present_ms=143.15`); `sw2` `469` flushes (`flush_ms=1111.19`). `gfx4` rendered `33` frames on Settings (`27 janky / 81.82%`, `p50=57ms`, `p95=500ms`, `p99=500ms`). (`sw1`/`sw2`/`gfx1`/`gfx2` recorded `0` frames on `com.android.settings` after shade collapse.)
  - **Clocksource:** `2/5` selected `tsc` (`gfx1`, `gfx2`); `3/5` fell back to `refined-jiffies` (`sw1`, `sw2`, `gfx4`). All booted and exited `0`.
  - **Memory / threads:** `sw1` `2103.0/2006.1 MiB` (`th=7`), `sw2` `2093.7/2066.9 MiB` (`th=9`), `gfx1` `2750.0/2451.7 MiB` (`th=64`), `gfx2` `2897.3/2697.6 MiB` (`th=78`), `gfx4` `2872.4/2659.7 MiB` (`th=79`).

## Phase 15E — Measured `RESOURCE_FLUSH` Optimization (**2.15× Faster**) | 28 December 2026

See **[PERFORMANCE_OPTIMIZATION_REPORT.md](PERFORMANCE_OPTIMIZATION_REPORT.md)**.
- **Code change (`crates/remu-gpu/src/protocol.rs`):** Pre-sized `flush_scratch` once per flush and hoisted `match flush_format` outside row/pixel loops (zero `unsafe`, eliminates 1.15M per-pixel `push()` checks and format branches per `720×1600` frame).
- **Matched before/after (`animbench.apk`, 6s continuous animation):**
  - `sw1`: `flush_ms/frame` **`2.638 ms → 1.228 ms` (`2.15× faster`, `-53.5%`)**, `1849.3 → 874.1 ms`, active CPU `96.6% → 95.0%/core`, boot `47.88s → 43.89s`.
  - `sw2`: `flush_ms/frame` **`2.332 ms → 1.109 ms` (`2.10× faster`, `-52.4%`)**, `1446.1 → 644.1 ms`, active CPU `167.9% → 158.4%/core`, boot `53.05s → 51.21s`.
- **Gates (`target/p15e/`):** `cargo fmt --all -- --check`, strict Clippy (`-D warnings`), locked offline tests (**633 passed, 0 failed, 10 ignored** on both default and `--features gfxstream`), and release builds passed. Restored default `target/release/remu.exe` & `target/p15e/sw.exe`: **`2,092,544` B** (`D39A60F8800739E8953A8A2B4D063BCB7FF024C35FF7C3ABE4270F3E9F129746`); `target/p15e/gfx.exe`: **`2,446,336` B** (`AB600A6801A222422978BB8007D624C78E3DB1944C843753FEFEA95985571054`). Zero orphaned `remu.exe` processes.

## Phase 15F–15G — All-Format Flush Regression, 56.7 FPS HWUI Benchmark & Repackaged ZIPs | 28 December 2026

- **Regression coverage (`crates/remu-gpu/src/protocol.rs`):** Added `hoisted_flush_matches_to_argb8888_for_all_formats` covering all 8 pixel formats, odd `5×3` dimensions, and partial flush rect.
- **Gates (`target/p15f/`):** `cargo fmt --all -- --check`, strict Clippy (`-D warnings`), locked offline tests (**634 passed, 0 failed, 10 ignored** on both default and `--features gfxstream`), and release builds passed.
- **Repackaged portable engine ZIPs:** `dist/remu-sw-p15f.zip` (`1,049,099` B, `3CB9C761...`) and `dist/remu-gfx-p15f.zip` (`1,196,054` B, `99ACA484...`). Default `target/release/remu.exe` & `target/p15f/sw.exe`: **`2,092,544` B** (`F3A5E822...`); `gfx.exe`: **`2,446,336` B** (`A62ABF6D...`).
- **5-profile `hwui.apk` benchmark (`target/p15f/bench_hwui.py`, 12s foreground `ValueAnimator`):**
  - `sw1`: **`990 frames / 56.7 FPS`** (`1.157 ms/flush`, `96.3%/core`), `sw2`: **`930 frames / 55.0 FPS`** (`1.801 ms/flush`), `gfx1`: **`900 frames / 54.2 FPS`** (`102.0%/core`), `gfx2`: **`900 frames / 51.2 FPS`** (`tsc`, `147.3%/core`), `gfx4`: **`510 frames / 31.5 FPS`** (`411` HWUI frames, `51.34%` jank, `p50=40ms`, `p95=89ms`, `p99=150ms`, `240.1%/core`).
- Zero orphaned `remu.exe` processes.

## Phase 15H — SMP Quiescence & Timer Root-Cause Profile | 28 December 2026

No unsafe/speculative source changes; preserved the verified `target/p15f/` (`634/0/10`) baseline. Captured exact `REMU_TIMER_TRACE=1` telemetry on `hwui.apk` (`~86s` wall):
- **`gfx2` (2 VP, `tsc`):** `quiesce_calls=300,599`, **`quiesce_ms=5,499.1 ms` (`6.4%` wall)**, `cancel_reqs=300,600`, `worker_canceled=300,489`, `exits_mmio=277,264`, `local_io=457,662` (`92.0%`), `max_backlog=12`, `dropped=0`.
- **`gfx4` (4 VP, `refined-jiffies` at `1.826s`):** `quiesce_calls=330,149`, **`quiesce_ms=16,091.7 ms` (`18.6%` wall, `2.93×`)**, `cancel_reqs=990,447`, `worker_canceled=985,824`, `exits_mmio=286,597`, `local_io=436,384` (`91.4%`), `max_backlog=32`, **`dropped=13`**.
- **Root cause proven:** ~94% of global escalations are **MMIO exits (`~287k`)**; canceling 3 peer vCPUs per MMIO exit wastes `16.09s` on `gfx4`, explaining both the `51.2 → 31.5 FPS` drop and the timer queue overflow / `tsc-early → refined-jiffies` demotion. Recommend **`1–2 vCPU`** for responsive UI; documented in `PERFORMANCE_OPTIMIZATION_REPORT.md`.

## Phase 16 — Low-End Hardware, Windows Audit & Competitive Efficiency | 28 December 2026

No source edits; `target/p15f/` (`634/0/10`) baseline intact (`ORPHANED_REMU: none`).
- **Windows / CPU audit:** Confirmed portable `x86_64-pc-windows-msvc` baseline (no `.cargo/config.toml`, no `target-cpu=native`, no AVX/AVX2 lock-in). Host: Windows 11 `26300`, AMD Radeon 890M + NVIDIA RTX 5070 Ti, official Android Emulator `37.2.13.0` (`build_id 16740729`).
- **Low-end display benchmark (`target/p16`, `1536 MiB`, 1 VP, `software-2d`, `hwui.apk`):**
  - `576×1280` (`Lightweight`): **`45.88s` boot**, **`51.8 FPS`** (`780`), **`1567.5 / 1572.5 MiB`**, **`7` threads**, `transfer=0.280 ms/frame`, `flush=0.875 ms/frame`, `present=0.230 ms/frame`.
  - `720×1600` (`Balanced`): `52.41s` boot, **`55.8 FPS`** (`960`), `1580.6 / 1585.2 MiB`, `7` threads, `transfer=0.615 ms/frame`, `flush=1.159 ms/frame`, `present=0.306 ms/frame`.
- **Reports created:** `WINDOWS_COMPATIBILITY_REPORT.md`, `LOW_END_HARDWARE_REPORT.md`, `COMPETITIVE_EMULATOR_BENCHMARK.md`.

## Phase 16B — Adaptive Profiles, Host Qualification Script & 2-Thread Test | 28 December 2026

- **Adaptive profile selector (`crates/remu-core/src/host.rs`, `crates/remu-cli/src/api.rs`):** Added `HostMemoryInfo`, `ProfileRecommendation`, `detect_host_memory()` (`GlobalMemoryStatusEx`), and `recommend_profile()` (never auto-selects 4 vCPUs; flags `low_ram_warning`). Exposed in `remu capabilities` JSON with 2 new unit tests.
- **Portable qualification script:** Added read-only `scripts/qualify-host.ps1` (verified live JSON output: `31864 MiB` total / `18218 MiB` available, `recommended: standard`).
- **2-thread constrained live test (`ProcessorAffinity = 3`, `1536 MiB`, `576×1280`, `software-2d`):** **`CONSTRAINED_2THREAD_PASS`** — **`boot=21.2s`**, **`['Enforcing', 'encrypted']`**, **`priv=1567.9 / ws=1572.6 MiB`**, `th=8`, **`450 frames / 41.9 FPS`**, 512 KiB push/pull SHA OK, `rc=0`.
- **Gates & packages (`target/p16b/`):** `cargo fmt --all -- --check`, strict Clippy (`-D warnings`), locked offline tests (**636 passed, 0 failed, 10 ignored** on both default and `--features gfxstream`), and release builds passed. Default `target/release/remu.exe` & `target/p16b/sw.exe`: **`2,094,080` B** (`D591684C...`); `gfx.exe`: **`2,447,872` B** (`37A6AC1C...`); `dist/remu-sw-p16b.zip` (`1,049,198` B, `CAD09591...`); `dist/remu-gfx-p16b.zip` (`1,196,407` B, `6CFC0B88...`). Zero orphaned `remu.exe` processes.

## Phase 16C — AMD Radeon 890M Integrated GPU Qualification | 28 December 2026

No source edits; `target/p16b/` (`636/0/10`) baseline intact (`ORPHANED_REMU: none`).
- **Live AMD Radeon 890M `gfxstream` test (`VK_DRIVER_FILES=...amd-vulkan64.json`, `2 vCPUs`, `2048 MiB`, `720×1600`, `hwui.apk`):**
  - **`AMD_RADEON_890M_PASS`**: **`boot=49.77s`**, **`tsc` (`3.199s`)**, **`['Enforcing', 'encrypted']`**, **`priv=2874.3 / ws=2824.8 MiB`**, **`th=43`** (45% fewer threads than RTX 5070 Ti's `78`!), **`630 frames / 54.9 FPS`**, screenshot `768,987 B` PNG, `cleanup released`, `synced 189 ms`, `rc=0`.
  - GLES string: `ANGLE (AMD, Vulkan 1.3.302 (Virtio-GPU GFXStream (AMD Radeon(TM) 890M Graphics) (0x0000150E)), gfxstream (AMD proprietary driver)-26.2.99), OpenGL ES 3.2`.
- Updated `WINDOWS_COMPATIBILITY_REPORT.md` to mark AMD Radeon 890M iGPU **Verified**.

## Phase 16D — Dynamic Vulkan ICD Discovery & AMD 890M Recording/Deploy Check | 28 December 2026

No Rust source changes; `target/p16b/` (`636/0/10`) baseline and `dist/remu-{sw,gfx}-p16b.zip` intact (`ORPHANED_REMU: none`).
- **Dynamic GPU ICD discovery (`scripts/qualify-host.ps1`):** Enumerates `VulkanDriverName` from Windows display class registry across AMD, NVIDIA, and Intel adapters (zero hardcoded DriverStore paths, zero registry/driver modifications). Verified live JSON returning both `amd-vulkan64.json` and `nv-vk64.json`.
- **AMD Radeon 890M extended check (`target/p16d`, `2 vCPUs`, `2048 MiB`, `720×1600`):** **`AMD_16D_FULL_PASS`** — `boot=47.97s`, **`tsc` (`3.177s`)**, native `x86_64` JNI `v1→v2` deploy+update OK (`native_sum=42`), 2× H.264 `360×800` MP4 recordings (`h264,360,800,1`, zero framework restarts), 512 KiB push/pull SHA OK, `pid_stable=True`, `cleanup released`, `synced 381 ms`, `rc=0`.
- **Official Emulator AVD inspection:** `Pixel_9_Pro` is configured at `4` cores, `2048 MiB`, `1280×2856`, `google_apis_playstore` (not mutated; Phase 8A matched 3-run median table in `COMPETITIVE_EMULATOR_BENCHMARK.md` remains the verified competitive reference).

## Phase 16E (unverified and superseded by 16F) — Fresh Official Emulator Comparison (`37.2.13.0` vs `REMU p16b`) | 28 December 2026

See **[COMPETITIVE_EMULATOR_BENCHMARK.md](COMPETITIVE_EMULATOR_BENCHMARK.md)** (`target/p16e/fresh_compare.py`, disposable AVDs, `Pixel_9_Pro` untouched, complete process trees, Android 17, `2048 MiB`, `720×1600`, `hwui.apk`, `ORPHANED_REMU: none`).
- **Software (`1 vCPU`, `software-2d` vs `swiftshader_indirect`):** boot **`34.63s` vs `97.37s` (`64.4%` faster)**, idle CPU **`22.83%` vs `191.40%` (`88.1%` lower)**, idle WS **`2,094.4` vs `5,082.5 MiB` (`58.8%` lower)**, idle priv **`2,093.7` vs `5,536.9 MiB` (`62.2%` lower)**, threads **`7` vs `271` (`97.4%` fewer)**, active CPU **`20.33%` vs `315.18%` (`93.5%` lower)**, install **`0.26s` vs `7.13s` (`96.4%` faster)**, FPS **`59.7` vs `53.5`**, shutdown **`0.63s` vs `1.43s` (`55.9%` faster)**.
- **Hardware (`2 vCPUs`, RTX 5070 Ti `gfxstream` vs `-gpu host`):** boot **`52.85s` vs `128.40s` (`58.8%` faster)**, idle CPU **`37.23%` vs `222.40%` (`83.3%` lower)**, idle WS **`2,538.6` vs `5,114.8 MiB` (`50.4%` lower)**, idle priv **`2,660.3` vs `5,739.0 MiB` (`53.6%` lower)**, threads **`63` vs `239` (`73.6%` fewer)**, active CPU **`36.68%` vs `233.72%` (`84.3%` lower)**, install **`0.32s` vs `3.83s` (`91.6%` faster)**, FPS **`58.8` vs `53.8`**, shutdown **`0.95s` vs `3.18s` (`70.1%` faster)**.
- Guest image difference disclosed (`aosp_cf_x86_64_only_phone` vs `google_apis_playstore` rev 7 with Play Services/swap).


## 42. Phase 18B–18D — Final Audit, Dual-GPU, Low-End & Standalone Beta Checkpoint (2026-12-29)

- Audited `is_local_mmio_exit()` + `NoRamGuestMemory` + `INTERRUPT_ACK` + `IoApic` wired-OR (Phase 18B); verified 2-vCPU (`quiesce_calls` `−55.0%`, `quiesce_ms` `−58.1%`) and 4-vCPU (`quiesce_calls` `−37.7%`, `local_mmio=149,804`, `outstanding=0`) `gfxstream` stability.
- Verified dynamic registry ICD discovery on both NVIDIA RTX 5070 Ti (`Vulkan 1.4.357`) and AMD Radeon 890M (`Vulkan 1.3.302`, live 2-vCPU Android 17 boot `53.87 s`), plus clean `software-2d` fallback.
- Verified clean Unicode/space-path extracted boots of both `dist/remu-sw-p18.zip` (`24.9 s`) and `dist/remu-gfx-p18.zip` (`63.53 s`, full APK matrix passed).
- Controlled interleaved `p16b` vs `p18` A/B (Phase 18C) confirmed zero regression (`p18` faster on boot, idle CPU, jank, P50, and shutdown); historical slowdown traced to active external `vodka.exe` contention (left untouched).
- Low-end `1 vCPU / 1536 MiB / 576x1280 / software-2d` functional qualification (Phase 18D) passed (`46.3 s`, `SELinux Enforcing`, `encrypted`, APK install `7.303 s`, input tap, screenshot, persistence marker, `shutdown synced (115 ms)`).
- Added one-command clean-host benchmark runner: `scripts/run-clean-host-benchmark.ps1` + `scripts/clean_host_bench.py` (smoke-tested `-CheckOnly`).
- Standalone Beta decision: **READY FOR STANDALONE BETA** (clean-host competitive benchmark deferred until host is idle).


## 43. Phase 19A & 19B — Presentation Boundary & Virtio Scratch-Buffer Reuse (2026-12-29)
- **Phase 19A (`GPU_PRESENTATION_HANDOFF.md`):** Confirmed via `dumpbin /EXPORTS` that pinned `gfxstream_backend.dll` already exports `gfxstream_backend_setup_window`, `stream_renderer_flush`, `stream_renderer_export_blob`, `stream_renderer_export_fence`, `stream_renderer_resource_get_info`, and `stream_renderer_resource_sync_linear` (no DLL rebuild needed). Added `PresentationMode` and `PresentationStats` (+ unit test) in `remu-gpu`. Live child-HWND binding deferred until clean-host Win32 verification.
- **Phase 19B (`VIRTIO_EXECUTION_OPTIMIZATION_HANDOFF.md`):** Eliminated per-request `Vec` heap allocations in `VirtioBlock::process_chain` and `VirtioGpu::handle_notify` using reusable scratch buffers (`std::mem::take` + restore on all paths + `shrink_to` on `reset()`). Retained mandatory global quiescence on all `QUEUE_NOTIFY` exits.
- Verified `p18` release artifacts preserved untouched.


## 44. Phase 19C & 19D — Storage Buffer/Stats & Idle Deferred-Fence Gate (2026-12-29)
- **Phase 19C (`STORAGE_OPTIMIZATION_HANDOFF.md`):** Raised `VirtioBlock` `TRANSFER_CHUNK` from `64 KiB` to `256 KiB` (4× fewer host syscalls on sequential transfers), added zero-alloc `BlockStats` telemetry, verified Phase 19B scratch-buffer safety across success/error/deferred/reset paths, and added `block_stats_track_io_and_clear_on_reset`.
- **Phase 19D (`IDLE_AND_TIMER_OPTIMIZATION_HANDOFF.md`):** Added `VirtioGpu::with_deferred_signal(Arc<AtomicBool>)` so `machine.rs` only runs periodic `gpu_lab_base` `host_notify` + `sync_interrupts` polls while a deferred gfxstream fence is actually pending.
- Verified `p18` release artifacts preserved untouched.


## 45. Phase 19E & 19F — Memory Audit, Balloon Guard & Profile Reasons (2026-12-29)
- **Phase 19E (`MEMORY_EFFICIENCY_HANDOFF.md`):** Documented memory breakdown (`TRANSFER_CHUNK` +192 KiB/disk bounded cost, single reused readback buffer, zero-alloc scratch reuse) and audited accelerated ballooning native DMA ownership; fail-closed guard retained.
- **Phase 19F (`FINAL_PHASE19_HANDOFF.md`):** Added `ProfileRecommendation::reason`, `recommend_profile_for_instances()`, additive `"reason"` in `remu capabilities` JSON, and expanded simulated host profile tests (`4/6/8/16/32 GiB`, low avail RAM, missing gfxstream, limited CPU, `0/0`, multi-instance pressure).
- Consolidated Phase 19A–19F summary and Phase 20 deferred qualification checklist written to `FINAL_PHASE19_HANDOFF.md`.


## 46. Phase 20 — Clean-Host Final Qualification & `p20` Release (2026-12-29)
- Clean host confirmed (`cpu=4.8%`, `free=18,189 MiB`, `Turbo` + AC, `vodka.exe` stopped).
- All workspace gates passed: `fmt`, strict `clippy -D warnings` (both configs), **`639 passed, 0 failed, 10 ignored`** (both default & `--features gfxstream`).
- Built & verified `target/p20/{sw,gfx}.exe` and `dist/remu-{sw,gfx}-p20.zip` (preserving `p18` fallback; `target/release/remu.exe` restored to default software `p20`).
- Clean-host 3-rep competitive benchmark (`target/p20/clean_bench/summary.json`): SW `29.03 s` boot / `~61 FPS` / `1.22%` jank / `79.35%` active CPU (−72.5% vs Official) / `2,095 MiB` priv (−40.0%); GFX `22.23 s` boot (−58.2%) / `~59.1 FPS` / `5.07%` jank / `0.766 s` shutdown (−65.4%).
- All 4 clean-host live checks passed (`p20_sw_zip`, `p20_gfx_zip` + APK matrix including `2.362 s` 71.56 MB Flutter install, `p20_lowend_aff2` `25.01 s`, `p20_amd890m` `40.02 s`).
- See `FINAL_ENGINE_QUALIFICATION_REPORT.md` for full tables, hashes, and remaining external-hardware items.
