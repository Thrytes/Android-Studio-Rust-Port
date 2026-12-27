# Architecture

`remu` is a native Android emulator written in Rust. This document describes the
architecture of the Phase 0/1 foundation: the layers, the public API boundary,
the ownership model and the platform-specific details that are confined to the
WHPX backend.

The project is independent of any IDE. It has no code or build dependency on the
Rust Studio IDE or any other Thrytes project.

## 1. Goals and constraints

Primary goals:

- Low RAM and CPU overhead, fast startup.
- Hardware-assisted virtualization (WHPX today, KVM/HVF later).
- A stable, platform-neutral public Rust API and a versioned IPC protocol.
- Production-quality modularity with clear ownership and error handling.

Phase 1 constraints:

- Windows 10/11 on x86-64 with WHPX.
- No cross-architecture CPU translation.
- One virtual CPU, single-threaded execution.
- No 3D GPU, audio or networking yet. A 2D virtio-gpu device and headless
  framebuffer are implemented and verified with the Linux guest; Android system
  bring-up is in progress (second-stage init and encrypted `/data` reached,
  framework not started).

## 2. Layers

```text
+---------------------------------------------------------------+
| Front-ends                                                    |
|   remu-cli (diagnostic CLI)                                    |
|   future: JSON IPC service, IDE adapter, headless daemon       |
+------------------------------+--------------------------------+
                               | depends on
+------------------------------v--------------------------------+
| remu-core                                                     |
|   public value types (address, exit, register, error)         |
|   hypervisor abstraction (Hypervisor / VirtualMachine / VCpu) |
|   host CPU detection                                          |
|   x86-64 smoke guest + runner                                 |
+------------------------------+--------------------------------+
                               | implemented by
+------------------------------v--------------------------------+
| Platform backends                                             |
|   remu-whpx  (Windows Hypervisor Platform)  <- current        |
|   future: remu-kvm (Linux), remu-hvf (macOS)                   |
+---------------------------------------------------------------+
```

Dependency rules:

- `remu-core` contains no Windows/Linux/macOS API calls. The only
  architecture-specific code is CPUID detection, which is `cfg`-gated to
  x86-64.
- `remu-whpx` depends on `remu-core` and on the `windows` crate. All HRESULTs,
  partition handles, register names and `VirtualAlloc` calls live here.
- `remu-cli` is a front-end: it depends on `remu-core` and, on Windows, on
  `remu-whpx`. IDE integrations will be separate crates that depend on the same
  public API, never on each other.
- No crate depends on any Thrytes IDE crate.

## 3. Public API boundary

The public surface of `remu-core` is what backends and front-ends may rely on:

| Module | Stable types |
| --- | --- |
| `address` | `GuestAddress`, `MemoryFlags`, `MemoryRegion` |
| `exit` | `ExitReason`, `IoPortAccess`, `MemoryAccess`, `CpuidAccess`, `MsrAccess`, `ExceptionInfo`, `AccessSize`, `IoDirection`, `MemoryAccessType`, `InstructionBytes`, `CpuidResult` |
| `register` | `RegisterName`, `RegisterValue`, `RegisterAssignment`, `SegmentRegister`, `TableRegister`, `RegisterKind` |
| `hypervisor` | `Hypervisor`, `VirtualMachine`, `VirtualCpu`, `HypervisorInfo`, `VmConfig` |
| `error` | `Error`, `Result` |
| `host` | `CpuInfo`, `CpuFeatures`, `HardwareVirtualization`, `detect_cpu_info` |
| `smoke` | `SmokeOptions`, `SmokeReport`, `ExitRecord`, `ExitAction`, `MemoryCheck`, `run_smoke_test` |
| `guest_x86_64` | Smoke-guest constants, `build_guest_ram`, `initial_registers`, `guest_memory_region` |

The most common types are re-exported at the crate root.

Backend-specific types (`WhpxHypervisor`, `WhpxInfo`, `ProcessorVendor`,
`WhpxVm`, `WhpxVcpu`) live in `remu-whpx`. Front-ends may use them for
diagnostics, but the engine only consumes the traits. Platform details such as
HRESULTs and WHPX register names never appear in `remu-core`.

Versioning policy for the public API will start with the first published
release; until then the workspace is version `0.1.0` and interfaces may change.
See [INTEGRATION.md](INTEGRATION.md).

## 4. Hypervisor abstraction

`remu-core::hypervisor` defines three object-safe traits:

```rust
pub trait Hypervisor {
    fn name(&self) -> &'static str;
    fn probe(&self) -> HypervisorInfo;
    fn create_vm(&self, config: &VmConfig) -> Result<Box<dyn VirtualMachine>>;
}

pub trait VirtualMachine {
    fn map_memory(&mut self, region: MemoryRegion) -> Result<()>;
    fn unmap_memory(&mut self, gpa: GuestAddress, size: u64) -> Result<()>;
    fn read_memory(&self, gpa: GuestAddress, buffer: &mut [u8]) -> Result<()>;
    fn write_memory(&self, gpa: GuestAddress, buffer: &[u8]) -> Result<()>;
    fn memory_regions(&self) -> Vec<MemoryRegion>;
    fn create_vcpu(&mut self, index: u32) -> Result<Box<dyn VirtualCpu>>;
    fn shutdown(&mut self) -> Result<()>;
}

pub trait VirtualCpu {
    fn index(&self) -> u32;
    fn set_registers(&mut self, assignments: &[RegisterAssignment]) -> Result<()>;
    fn get_registers(&mut self, names: &[RegisterName]) -> Result<Vec<RegisterValue>>;
    fn run(&mut self) -> Result<ExitReason>;
}
```

Design notes:

- Trait objects (`Box<dyn ...>`) are used instead of associated types. The
  dynamic dispatch cost is irrelevant next to a hypercall, and the object-safe
  surface keeps backends and front-ends decoupled.
- `probe` returns a value, not an error: an unavailable hypervisor is a normal
  host state. `create_vm` returns `Error::HypervisorUnavailable` when the
  backend cannot be used.
- vCPU handles are independent of the VM object (`'static` boxes). A backend
  keeps its platform resources alive internally. This is what allows the engine
  to map memory in response to a VM exit while a vCPU handle exists.

## 5. Ownership and RAII (WHPX)

```text
WhpxVm
 â”œâ”€â”€ partition: Option<Arc<WhpxPartition>>   (handle + deleted flag)
 â””â”€â”€ mappings: Vec<WhpxMapping>
        â”œâ”€â”€ region: MemoryRegion
        â””â”€â”€ allocation: HostAllocation       (VirtualAlloc / VirtualFree)

WhpxVcpu
 â”œâ”€â”€ partition: Arc<WhpxPartition>            (keeps the partition alive)
 â”œâ”€â”€ index: u32
 â””â”€â”€ deleted: bool
```

Lifecycle guarantees:

- `WhpxPartition::delete` runs at most once (atomic compare-exchange) and is
  retried by `Drop` if the explicit call fails.
- A `WhpxVcpu` keeps the partition alive through its `Arc`, so a vCPU handle can
  outlive the `WhpxVm` object without a use-after-free.
- `WhpxVcpu::drop` calls `WHvDeleteVirtualProcessor`.
- `WhpxVm::shutdown` refuses to delete the partition while vCPU handles exist
  (`Error::ResourceBusy`) and reports unmap/delete failures instead of hiding
  them. It is idempotent.
- `WhpxVm::drop` performs best-effort cleanup for callers that forget to call
  `shutdown`; errors cannot be reported from `Drop`, which is why the explicit
  path exists.
- Guest memory is released only after `WHvUnmapGpaRange` returns.

This ordering was verified by integration tests
(`shutdown_refuses_to_run_with_live_vcpu_handles`, `smoke_guest_runs_on_real_hardware`).

## 6. Guest memory model

Guest RAM is described by `MemoryRegion`:

- non-zero size,
- no 64-bit address wrap-around,
- exclusive end address,
- overlap and containment queries.

The invariants are enforced by the constructor (fields are private).

The WHPX backend additionally requires:

- GPA and size aligned to the 4 KiB guest page size,
- no overlap with an existing mapping.

Each mapping is backed by a page-aligned `VirtualAlloc` allocation owned by the
VM. `read_memory` and `write_memory` resolve the containing region, bounds-check
the access, and copy through the owned allocation. No host pointer is exposed by
the public API, which keeps future backends (KVM, HVF) free to choose a different
host memory strategy.

Threading caveat: in Phase 1 the engine is single-threaded. Host memory access
while a vCPU runs concurrently would be a data race in Rust terms; the backend
documents this invariant and multi-threaded execution is a later phase with a
shared-memory protocol.

## 7. Register model

`RegisterName` covers the x86-64 state needed by the foundation:

- 16 general-purpose registers, `RIP`, `RFLAGS`,
- `CR0`, `CR2`, `CR3`, `CR4`, `CR8`, `EFER`, `PAT`,
- `CS/DS/ES/FS/GS/SS`, `TR`, `LDTR`,
- `GDTR`, `IDTR`.

`RegisterValue` is `Scalar64(u64)`, `Segment(SegmentRegister)` or
`Table(TableRegister)`. `RegisterAssignment::validate` rejects kind mismatches
before any platform call.

`SegmentRegister` stores semantic descriptor fields (type, S, DPL, present,
available, long, default, granularity) instead of a packed word. The WHPX
backend packs them into the architectural attribute layout; a future KVM
backend maps them directly onto `kvm_segment`. Round-trip conversion is unit
tested (`segment_attributes_round_trip`).

## 8. VM exit model

`ExitReason` is the platform-neutral description of why a vCPU stopped:

- `Halt`, `IoPort`, `MemoryAccess`, `Cpuid`, `MsrAccess`, `Exception`,
  `InterruptWindow`, `Canceled`,
- `UnsupportedFeature`, `InvalidVpRegisterValue`, `UnrecoverableException`,
- `Unknown { reason }` for forward compatibility.

Instruction bytes are bounded: `InstructionBytes` keeps at most 16 bytes in a
fixed array, so exit handling never allocates for instruction data.

`ExitReason` is `#[non_exhaustive]`: backends and the engine can add variants
without breaking downstream matches.

## 9. Error model

`remu_core::Error` is a structured, `#[non_exhaustive]` enum:

- `InvalidConfig`, `InvalidState`,
- `HypervisorUnavailable`, `UnsupportedHost`,
- `HypervisorCall` (operation, HRESULT, platform message),
- `UnmappedGuestMemory`, `MemoryOverlap`, `GuestMemoryAccess`,
- `VirtualCpu`, `UnexpectedExit`, `StepLimitExceeded`,
- `ResourceBusy`, `Backend`.

There are no panics on guest-controlled or host-environment input. Platform
errors keep their raw HRESULT so diagnostics stay actionable. The CLI prints the
full chain.

## 10. WHPX backend details

Partition setup sequence (`remu-whpx/src/vm.rs`):

1. `WHvCreatePartition`
2. `WHvSetPartitionProperty(WHvPartitionPropertyCodeProcessorCount, n)`
3. `WHvSetupPartition`
4. `WHvMapGpaRange` for each memory region
5. `WHvCreateVirtualProcessor(index, 0)`
6. `WHvSetVirtualProcessorRegisters` (one batch)
7. `WHvRunVirtualProcessor` loop
8. `WHvDeleteVirtualProcessor`
9. `WHvUnmapGpaRange`
10. `WHvDeletePartition`

`WHvSetupPartition` is only exposed by the `windows` crate when its
`Win32_System_Power` feature is enabled; this is a binding quirk, not a runtime
dependency on power management.

### 10.1 Register state for the smoke guest

The guest enters 64-bit long mode with:

| Register | Value | Meaning |
| --- | --- | --- |
| `CR0` | `0x8000_0001` | protected mode + paging |
| `CR3` | `0x3000` | PML4 physical address |
| `CR4` | `0x20` | PAE |
| `EFER` | `0x100` | long mode enable |
| `RIP` | `0x1000` | entry point |
| `RSP` | `0x8000` | stack top |
| `RFLAGS` | `0x2` | architectural reset value |
| `CS` | selector `0x8`, attributes `type=0xB, S=1, P=1, L=1, G=1` | 64-bit code |
| `DS/ES/SS/FS/GS` | selector `0x10`, `type=0x3, S=1, P=1, DB=1, G=1` | data |
| `TR` | selector `0x18`, limit `0x67`, `type=0xB` busy TSS | required by the processor |
| `LDTR` | selector `0`, limit `0xFFFF`, `type=0x2` LDT | required by the processor |
| `GDTR`/`IDTR` | base 0, limit 0 | unused by the smoke guest |
| `PAT` | `0x0007_0406_0007_0406` | architectural reset value |

Paging uses a three-level identity map: PML4[0] -> PDPT, PDPT[0] -> PD,
PD[0] = 2 MiB page (`present | writable | page size`).

### 10.2 Exit context translation

- I/O port: `IsWrite` is bit 0 and `AccessSize` bits 1..4 of the access-info word.
  WHPX reports the access width **in bytes** (1/2/4); the 1-byte case is verified
  by the smoke test and the 1/2/4 interpretation matches QEMU's WHPX backend.
  The 8-byte encoding is not representable in the 3-bit field and is rejected
  rather than guessed.
- Memory: `AccessType` bits 0..2 (`0=read, 1=write, 2=execute`), `GpaUnmapped`
  bit 2, `GvaValid` bit 3.
- The instruction length comes from `VpContext.InstructionLength`; the handler
  advances `RIP` by that amount after emulating an I/O instruction.
- Union reads are guarded by the exit reason that selects the active member and
  every such read has a `SAFETY` comment.

### 10.3 Capability probe

`WhpxHypervisor::probe_detailed` queries `WHvGetCapability` for:

- `HypervisorPresent` (the authoritative availability check),
- `ProcessorVendor`,
- `ProcessorFeatures` (raw bitfield),
- `ExtendedVmExits` (which optional exits are supported),
- `ProcessorClFlushSize` (raw value as reported by WHPX; it is displayed
  without unit conversion).

No host setting is modified, no privilege is requested and no DLL is loaded
manually: `WinHvPlatform.dll` is a normal system import.

## 11. Host CPU detection

`remu_core::host::detect_cpu_info` uses CPUID on x86-64:

- vendor and brand strings,
- family/model/stepping with the extended-family/model rules,
- hypervisor-present bit (leaf 1, ECX bit 31),
- VMX (leaf 1, ECX bit 5) and SVM (leaf `0x8000_0001`, ECX bit 2),
- long mode, SSE2, AVX, AVX2,
- SLAT: AMD NPT bit only when the SVM leaf is actually visible; under a running
  hypervisor the SVM bit is masked and SLAT is reported as unknown instead of
  falsely "unsupported". Intel EPT is exposed through an MSR that user mode
  cannot read, so it is also reported as unknown.

When a hypervisor is already running and VMX/SVM are masked, the result is
`HardwareVirtualization::HiddenByHypervisor` - the correct interpretation, since
WHPX can still be usable through the hypervisor platform API.

## 12. The smoke test

`remu-core::smoke::run_smoke_test` drives a real guest through the
`VirtualMachine` trait:

1. Map 32 KiB of RWX guest RAM at GPA 0.
2. Load the guest image (code, data area, page tables).
3. Create vCPU 0 and load the long-mode register state.
4. Run until halt while handling exits:
   - `out dx, al` on port `0xE9`: record the byte, write `IO_MARKER` into `RAX`,
     advance `RIP` by the instruction length.
   - write to the unmapped page at `0x10000`: map a 4 KiB RW page, retry the
     instruction (no `RIP` change).
   - halt: stop.
5. Read guest memory back and verify:
   - `0x2000` = magic value,
   - `0x2008` = magic + addend,
   - `0x2010` = marker written by the exit handler (proves register write-back),
   - `0x10000` = value written after the on-demand mapping (proves the retried
     instruction really executed).
6. Drop the vCPU, then the caller shuts the VM down.

`SmokeReport::passed` requires a halt, at least one handled I/O exit, at least
one on-demand mapping and all memory checks passing. A guest that merely halts
does not pass.

The guest program is hand-encoded with commented instruction helpers in
`remu-core/src/guest_x86_64.rs`; page-table invariants and arithmetic
expectations are unit tested.

## 13. `unsafe` inventory and policy

Every `unsafe` block is small, documented with a `SAFETY` comment, and kept in
the WHPX backend:

| Location | Reason |
| --- | --- |
| `remu-whpx/src/vm.rs` | WHv platform calls; union reads selected by exit reason/register name; `copy_nonoverlapping` into bounds-checked host allocations |
| `remu-whpx/src/memory.rs` | `VirtualAlloc` / `VirtualFree` ownership |
| `remu-whpx/src/convert.rs` | Reading WHPX register-value and exit-context unions after the matching name/reason was requested |
| `remu-whpx/src/error.rs` | `GetLastError` immediately after a failed Win32 call |

Host CPUID needs no `unsafe` on current Rust: the intrinsic is safe on x86-64.

Rules:

- `unsafe_op_in_unsafe_fn` is denied workspace-wide.
- No `unsafe` is added without a safety comment and a reviewable invariant.
- Guest-controlled lengths are clamped (`InstructionByteCount` is capped at 16).
- No `unwrap`/`expect` on guest or platform input in library code.

## 14. Testing strategy

| Layer | Tests |
| --- | --- |
| Unit (pure logic) | address invariants, register kinds, segment attribute packing, instruction byte bounds, access-size decoding, guest image/page tables, map flags, host detection |
| Engine control flow | `crates/remu-core/tests/scripted_backend.rs` drives the smoke runner against a scripted in-memory backend (step limit, unexpected exit, on-demand mapping, early halt) |
| Real WHPX integration | `crates/remu-whpx/tests/whpx_integration.rs`: smoke guest, memory map/read/write/unmap, register round-trip, shutdown ordering, invalid configuration |
| Real guest kernel/graphics | `crates/remu-whpx/tests/kernel_boot.rs`: userspace boot, timeout cleanup, invalid kernel, and real Linux virtio-gpu pixel-pattern verification |
| Manual diagnostics | `remu info`, `remu check`, `remu smoke` |

WHPX integration tests serialize partition creation with a process-wide mutex.
Creating several partitions from parallel test threads trips a WHPX error about
a duplicate partition name; production uses one partition per emulator process.

Tests that need WHPX print a `SKIPPED` reason when the platform is unavailable.
On a configured host they run for real.

## 15. Threading model

Phase 1 is single-threaded:

- one vCPU per VM, driven by the caller's thread,
- no background threads in the engine or backends,
- memory access and vCPU execution must not overlap.

WHPX itself supports multi-vCPU partitions. Moving each vCPU to its own thread
requires a shared-memory protocol, exit routing and an interrupt controller
model; that is a later phase and will not change the public trait shape
fundamentally.

## 16. Extension points

- New backends implement the three traits; the engine and CLI do not change.
- New devices consume `ExitReason` and the memory access API.
- The IPC service and IDE adapter will be front-end crates over `remu-core`.
- Android boot adds loaders, a device tree/ACPI model, virtio devices and an
  interrupt controller; none of it belongs in `remu-core`'s public types.

## 17. Phase 2 - Linux boot stack

Phase 2 adds three platform-neutral crates between the core and the CLI:

```text
remu-core            traits and value types
  â”œâ”€â”€ remu-devices   UART 16550, 8259A PIC, 8254 PIT, CMOS RTC, legacy ports
  â”œâ”€â”€ remu-boot      Linux bzImage + boot params + e820; Android boot images
  â””â”€â”€ remu-machine   platform assembly + boot runtime + MMU walker
        â””â”€â”€ remu-cli (with remu-whpx)  `remu boot`
```

### 17.1 Boot chain and flexible memory layout (updated Phase 4F.1)

1. `remu-boot::linux::BzImage` validates the image (`HdrS`, boot flag,
   protocol >= 2.02, setup size, non-empty payload) and exposes the setup
   header, protected payload and kernel version.
2. `remu-boot::bootconfig::BootConfig` validates and encodes Linux/Android
   bootconfig payloads with the 20-byte `#BOOTCONFIG\n` trailer (4-byte aligned,
   NUL-terminated, `<= 32 KiB`, 32-bit wrapping byte-sum checksum), reuses
   `VendorBootImage::bootconfig`, and rejects duplicate or conflicting
   `androidboot.*` properties between bootconfig and cmdline. When attached via
   `BootConfig::with_bootconfig` (CLI `--bootconfig`/`--bootprop`), the machine
   appends the trailer to the initrd and adds the `bootconfig` cmdline flag.
3. `remu-machine::boot::BootLayout` splits guest RAM around the
   `[0xD000_0000, 0x1_0000_0000)` MMIO/APIC hole (`MMIO_HOLE_START` /
   `MMIO_HOLE_END`): RAM up to 3.25 GiB maps at GPA `0`, and any remainder up
   to `MAX_GUEST_RAM` (64 GiB) maps at `0x1_0000_0000+` with matching e820
   entries and demand-paged `VirtualAlloc` allocations. Low-memory configs
   (`<= 3.25 GiB`, default 512 MiB) stay single-region. Boot structures remain
   below `0xD000_0000`: zero page at `0x10000`, command line at `0x20000`
   (32 KiB capacity), setup block at `0x90000` (bounded by `0x9F000`), kernel at
   `0x100000`, initrd high in low RAM below `initrd_addr_max`, stack top at
   `0x80000`, flat GDT at `0x9000`.
3. `build_boot_params` mirrors the kernel's setup header into the 4 KiB zero
   page, sets the loader ID, clears the quiet flag, and fills `code32_start`,
   `ramdisk_image/size`, `cmd_line_ptr`, `alt_mem_k` and the e820 table
   (entries at 0x2D0, count at 0x1E8).
4. `entry_registers` produces the 32-bit protocol state: protected mode with
   paging off (`CR0=0x11`), `CS=0x10` (flat 32-bit code), `DS/ES/SS=0x18`,
   `ESI=boot_params`, `EBP/EDI/EBX=0`, interrupts disabled, `EIP=0x100000`.
5. The kernel's own decompressor switches to long mode, decompresses the
   kernel and starts it; `remu` does not implement the 16-bit setup path.
6. The boot runtime dispatches port I/O exits to the platform, streams serial
   output, and stops on the test-exit port (0xF4), a reset request, a fault or
   the timeout.

### 17.2 Local APIC emulation is opt-in

`VmConfig::local_apic` enables WHPX xAPIC emulation. The Linux guest needs it
for timer interrupts. The smoke tests do not: with APIC emulation enabled, a
guest `hlt` may block inside `WHvRunVirtualProcessor` until an interrupt
arrives (observed during development), so the smoke guest would hang without a
run handle. `remu boot` enables it; everything else leaves it off.

### 17.3 Watchdog

- `RunHandle` lets the machine cancel a blocking vCPU run. WHPX implements it
  with `WHvCancelRunVirtualProcessor`.
- The watchdog is armed for the next timer transition, the boot deadline or a
  bounded slice. While the guest has `IF=0` and **no device interrupt is
  routed**, it is woken only at the boot deadline: cancelling an `IF=0` guest
  during TSC-vs-PIT calibration was measured to break its timing (each cancel is
  a large TSC-delta outlier), causing intermittent boot hangs. Once an I/O APIC
  entry is unmasked with a real vector, timer transitions are serviced even
  with `IF=0`, because the guest can enable interrupts mid-run and then spin
  waiting for the tick (the kernel's IO-APIC timer check does exactly that).
  The policy is covered by `watchdog_only_wakes_interruptible_guests_for_timers`
  and `watchdog_wakeup` unit tests.
- The earlier time-critical thread priority hint was removed in Phase 2.2: with
  the ACPI PM timer as the calibration reference it is no longer needed, and
  the boot must not depend on host scheduling.

### 17.4 Interrupt delivery status

Two paths now deliver interrupts into the Linux guest:

- **I/O APIC** (`remu-devices::ioapic`, `remu-machine::platform`): the MADT
  describes the local APIC and the 24-pin 82093AA-compatible I/O APIC; the
  machine injects acknowledged vectors with `WHvRequestInterrupt` and the guest
  acknowledges them through its local APIC. The kernel's IO-APIC timer check,
  the serial IRQ and the virtio-blk completion interrupt all run through it.
- **WHPX-emulated local APIC timer**: still used for the local APIC clock
  event.

Legacy 8259-only delivery into the guest is not wired; the experiments
(pending interruption, ext-int event, fixed-vector request, hand-built frame)
and their outcomes are recorded in `EMULATOR_PROGRESS.md` section 7. The PIC
model is the groundwork for completing it (needed for ExtINT/virtual-wire mode).

## 18. Phase 2.2 - ACPI PM timer and clock reference

Linux calibrates the TSC during early boot and is sensitive to host jitter
because the PIT-based loop compares the maximum and minimum TSC deltas around
VM exits. The kernel's own fallback is the ACPI PM timer
(`struct acpi_table_fadt.xpm_timer_block`): it measures the TSC frequency as a
ratio over a fixed window, so a host preemption shifts both counters and does
not corrupt the result.

The virtual platform now provides:

- **PM timer** (`remu-devices::acpi_pm::AcpiPm`): a 3.579545 MHz, 24-bit
  free-running counter at I/O port 0x608. The count is derived from the
  machine's monotonic clock, the reserved high byte reads as zero, and reads are
  available as byte/word/dword lanes. The device also models the PM1 status
  (write-1-to-clear), enable and control registers at 0x600/0x602/0x604.
- **ACPI tables** (`remu-machine::acpi`): RSDP at 0xF0000 (revision 2, both
  checksums), RSDT and XSDT referencing the FADT at 0xF00C0, a 244-byte FADT
  revision 2 (PM1 event/control blocks, PM timer at 0x608 in both the legacy
  and the generic-address fields, FACS and DSDT pointers), a 64-byte FACS and an
  empty DSDT at 0xF0280. The MADT (section 19) describes the local and I/O
  APICs.
- **Zero page**: `boot_params.acpi_rsdp_addr` (offset 0x70) points at the RSDP,
  so the kernel does not need to scan the firmware area.

Table addresses are non-overlapping by construction and covered by a unit test;
an earlier layout placed the FACS inside the 244-byte FADT, which corrupted its
extended fields (regression test added).

Guest requirement: the kernel must be built with `CONFIG_ACPI=y` (the fixture
is). Linux logs `ACPI: PM-Timer IO Port: 0x608` and then
`tsc: PIT calibration matches PMTIMER` or, when the PIT loop fails,
`using PMTIMER reference calibration`.

Measured with this design: 100/100 idle and 100/100 loaded cold boots
(`EMULATOR_PROGRESS.md` section 9).

## 19. Phase 3 - storage, virtio and the I/O APIC

Three additions make the guest boot a full interrupt-driven device stack:

```text
remu-storage   DiskImage trait + RawDiskImage (positional file I/O)
remu-virtio    split virtqueue + virtio-mmio transport + virtio-blk
remu-devices   I/O APIC (82093AA-compatible, 24 redirection entries)
```

### 19.1 I/O APIC and interrupt injection

- `IoApic` lives at `0xFEC00000` (4 KiB), with `IOREGSEL` at 0x00, `IOWIN` at
  0x10 and the EOI register at 0x40. Redirection entries start at indirect
  register `0x10` (two registers per pin, low half first).
- The MADT describes the BSP local APIC and one I/O APIC with GSI base 0.
  ISA IRQs are identity-mapped (`IRQ n -> GSI n`), so the timer is pin 0 and
  the serial port pin 4.
- Delivery model: an edge-triggered pin latches a request and is deliverable
  once; `acknowledge` consumes the latch. A level-triggered pin stays in
  service (remote IRR) until an EOI, either from the I/O APIC's EOI register or
  the kernel's mask/edge/restore sequence. The delivery-status bit is transient
  and reads as zero.
- `Platform::take_ioapic_interrupt` returns the vector to inject and marks the
  entry in service; the machine calls `WHvRequestInterrupt` with a fixed
  vector, and the guest's local APIC acknowledges it. This is the path the
  kernel's IO-APIC timer check, the serial IRQ and virtio-blk completions use.

### 19.2 virtio-mmio and virtio-blk

- `VirtioMmio` implements the modern (version 2) MMIO transport: feature
  negotiation, per-queue descriptor/driver/device ring configuration,
  queue-ready, notifications, interrupt status and the device status state
  machine. Windows are registered at `0xD0000000 + n*0x1000` with GSI `11+n`.
- Linux discovers them through `virtio_mmio.device=4K@0xd0000000:11`, which the
  machine appends to the command line for every configured disk (the fixture
  kernel has `CONFIG_VIRTIO_MMIO_CMDLINE_DEVICES=y`).
- `VirtioBlock` serves one request queue: a 16-byte header, data descriptors
  and a writable status byte. `IN`, `OUT`, `FLUSH` and `GET_ID` are supported;
  malformed chains are rejected as protocol errors, out-of-bounds sectors and
  direction mismatches complete with `IOERR`, unknown types with `UNSUPP`.
- The interrupt line is level-style: it is asserted exactly while
  `InterruptStatus` has bits the driver has not acknowledged, so the driver's
  `InterruptACK` deasserts it and the next I/O-APIC edge can be delivered.

### 19.3 Storage backends

`DiskImage` is the storage boundary: `size`, positional `read_at`/`write_at`,
`flush` and `is_read_only`. `RawDiskImage` is the file backend; it opens
read/write or read-only, bounds-checks every access against the file size and
rejects writes to a read-only image. The block device never loads the image:
transfers stream through one reusable 64 KiB buffer.

Three Android image formats sit on the same trait, all treated as untrusted
input:

- `SparseImage` decodes the Android sparse format (raw, fill, don't-care and
  CRC32 chunks) without expanding the file, validates every chunk header and
  payload against the file length and rejects writes.
- `gpt` parses a GPT partition table (protective MBR, header and entry-array
  CRC32, UTF-16LE partition names) and exposes named extents over a
  `DiskImage`.
- `SuperPartition` parses liblp `super` metadata - both the modern 10.0 layout
  (SHA-256 checksums) and the legacy layout (CRC32) - validates geometry,
  primary/backup metadata and every extent against the backing image, and maps
  logical partition names to extents. `sha256` is a small dependency-free
  implementation used by the liblp checksums.

### 19.4 Boot diagnostics

`Platform` keeps a bounded (128-entry) trace of I/O APIC register writes,
timer edges with the pin state at that instant, MMIO accesses, PIT writes and
watchdog wakes. It is only formatted when a boot fails, so it costs a few
pushes per event in normal operation. `MmioDevice::diagnostics` lets the
virtio transport report queue indices and interrupt status the same way.

## 20. Android system bring-up path

The Android bring-up boots a real SDK system image on the same platform.
The chain, as verified on the serial console (`EMULATOR_PROGRESS.md` section
9), is:

1. The kernel starts `/init` from the ramdisk. First-stage init mounts
   devtmpfs-backed block devices and creates `/dev/block/by-name` links; the
   link names come from GPT labels and `androidboot.boot_devices` (sysfs names
   relative to `/sys/devices`, e.g. `virtio-mmio-cmdline/virtio-mmio.0`).
2. `super` (liblp) metadata is parsed by liblp in the guest and dm-linear
   devices are created for the logical partitions; EROFS and ext4
   filesystems are mounted and init switches root onto `/system`
   (`MS_MOVE`).
3. `/system/bin/init` re-executes itself for the SELinux setup and the second
   stage: policy load, property service, ueventd, logd, servicemanager.
4. `apexd --bootstrap` mounts every APEX from `/system/apex` on loop devices;
   vold, keystore2 and the HAL services start from there.
5. `/data` is metadata-encrypted: vold generates the key through keystore2 and
   the KeyMint HAL and maps it with the dm-default-key target
   (`guest/android/patches/dm-default-key.c`, an Android common kernel driver
   that upstream Linux does not have). The encrypted ext4 is mounted and the
   key persists in `/metadata` across boots.
6. `zygote` starts but is restarted: SurfaceFlinger aborts with
   `no suitable EGLConfig found, giving up`, and stopping SurfaceFlinger keeps
   zygote running. `system_server` and `sys.boot_completed` are not reached yet.

The bring-up helper `guest/android/tools/first_stage_trace.c` (built by
`guest/android/build-tools.sh`) is a temporary diagnostic, not part of the
production boot path. As `/init` it can inspect an image and then `exec` the
real init (keeping PID 1 semantics), or fork init under ptrace and log
syscalls, return values and `write()` payloads. It logs straight to the 8250
UART port because the kernel is built with
`CONFIG_SERIAL_8250_RUNTIME_UARTS=0` (no `/dev/ttyS0`), and it adopts the
tracee's root via `/proc/<pid>/root` for inspection. The final boot never
depends on it: every milestone above was measured with stock init as PID 1.

`guest/android/tools/assemble_ramdisk.py` is the reproducible image
preparation step (ramdisk repack with `guest/android/fstab.ranchu`, optional
blank userdata image); the fstab is a file in `guest/android/` instead of being
embedded in an ad-hoc script.

## 21. 2D virtio-gpu (Phase 4, brought forward from Phase 6)

`remu-gpu` implements the host-facing 2D virtio-gpu control protocol in safe
Rust, and `remu-virtio::gpu::VirtioGpu` connects it to the existing modern
virtio-mmio transport (control and cursor queues, bounded request assembly,
response write-back, config space, reset). `remu boot --gpu` wires it into the
platform.

- `DisplayPanel` is the configured virtual panel (1024x768 connected by
  default), independent of guest resources. `GET_DISPLAY_INFO` returns the
  408-byte Linux 6.12 response from the panel, so DRM sees a connected
  connector with a mode before the guest creates a framebuffer.
- `Scanout` stores the active scanout resource, rectangle and enabled flag.
  SET_SCANOUT and TRANSFER_TO_HOST_2D use the corrected field order; partial
  transfers and offset scanout rectangles are covered by tests.
- `HostDisplay` is the backend boundary: `FramebufferDisplay`/`FramebufferHandle`
  retain exact pixels for verification and live display (`set_notifier` /
  `clear_notifier` invoked outside the mutex, `with_pixels` for zero-copy
  in-place reads), `RecordingDisplay` keeps only statistics, and `TestDisplay`
  is the simple headless backend.
- `remu-window` is a standalone front-end crate that renders
  `FramebufferDisplay` in an event-driven native Win32 window (`GetMessageW`,
  coalesced frame notifications, zero-copy top-down 32-bit `BI_RGB`
  `StretchDIBits`, aspect-ratio-preserving resize, graceful close via
  `BootOptions::stop`). It adds zero new external crates and stays separate from
  the engine crates.
- `Limits` bounds per-resource size, count, dimensions and the aggregate
  graphics budget (256 MiB default). Accounting is checked, released on resource
  destruction and reset, and failed allocations do not leak it.
- Malformed or unsupported guest commands return protocol errors or mark the
  device for reset instead of terminating the VM.

Verified Linux guest path: the fixture kernel initializes DRM/fbdev
(`virtio_gpudrmfb`), sets 1024x768, restores fbdev scanout (open/close
`/dev/dri/card0` once), writes two pixel-pattern passes and commits them through
`pwrite`. The host sees 16 control commands, 0 errors, 1 resource (3,145,728
bytes), scanout resource 2 enabled at 1024x768+0+0, 5 flushes and 3,932,160
pixels. The integration test `linux_gpu_boot_renders_guest_pattern` asserts
exact pixels, e.g. `(0,0)=0xff00ff00`, `(1,0)=0xff00ff01`, `(0,1)=0xff01ff00`,
`(500,300)=0xff2cfff4`, `(1023,767)=0xffffffff`. This is Linux 2D output only;
Android EGL/GLES/gralloc and a 3D backend are not implemented. See
`GRAPHICS_ARCHITECTURE.md`.

## 22. Native input (Phase 5C)

The native window and VM worker share a `remu_core::input::InputQueue`.
Win32 maps signed client coordinates through the same aspect-fit rectangle
as the blit. A press outside it is ignored. Capture clamps drags to the panel
until release. Capture loss ends the contact. Focus loss releases keys too.
Physical set-1 scan codes and the extended bit distinguish e.g. keypad and
navigation keys. The guest controls text layout and repeat.

Each device has a bounded host lane. A producer sets a wake flag and unparks
the VM worker on the first transition. The run loop checks the flag at exits,
services input on the VM thread and synchronizes I/O APIC lines. HLT uses
park_timeout when input is attached. The existing watchdog and timer policy
govern running vCPUs. No input thread or periodic input timer is required.

The two modern virtio-mmio devices (ID 18) follow disks, GPU and console.
For Cuttlefish they use slots 6/7 and GSIs 9/7. Each exposes two 64-entry
split queues. Event buffers receive one little-endian 8-byte record each.
Status buffers are read and retired with zero bytes written. A pending report
survives starvation until the next driver kick. Descriptor walks are bounded
and checked before transfer. A malformed chain triggers NEEDS_RESET and the
configuration interrupt. Driver suppression uses avail.flags bit 0.
The direct screen advertises slots 0..1 because Android ignores a zero-width
axis. The mouse uses slot 0 only. The keyboard reports physical transitions.

## 23. Local ADB and process supervision (Phase 6)

`BootOptions.adb_port` adds virtio device 19 after the existing devices.
The windowed four-disk profile uses slot 8, GSI 6. RX, TX and event queues
have 128 entries each. Guest CID 3 and host CID 2 support one host-initiated
stream to adbd port 5555. Unrelated requests get a reset. The guest advertises
direct vsock and TCP listeners plus a proxy on 6520. Direct vsock avoids
the proxy, a virtual NIC and repurposing HAL console ports.

`remu-virtio/src/vsock.rs` uses one mio worker for local TCP readiness.
Each stream direction has a 128 KiB limit. The VM thread handles descriptors,
credit and IRQs. A flag and unpark signal host work. The worker blocks in
Poll and subscribes to writability only while output is blocked. The connected
worker was verified idle at 0% CPU on Windows (EMULATOR_PROGRESS.md section 23).
The VM watchdog bounds cancellation after interrupt routing and retries a
missed cancellation after 100 ms. The optional control pipe adds a blocking
stdin reader. Normal native window operation does not require that pipe.

ADB authentication and shell, sync, install and logcat protocols remain in
adbd and platform-tools. `remu-adb` supervises the executable with std
process APIs. The CLI profile selects the separately prepared secure CPIO.
See INTEGRATION.md section 9 for the API and lifecycle.

## 24. Virtual networking (Phase 7)

`crates/remu-net` is a separate, platform-agnostic worker crate. One
`remu-net` thread is started per VM when `BootOptions.network` is `Some`. It
owns a non-blocking `mio` event loop, one `smoltcp` interface and the bounded
device frame queues. It never touches WHPX directly: `VirtioNet` exchanges
frames through `NetworkPort`, and a pending flag wakes the VM thread through
`host_notify` when the worker has new RX frames or link changes.

Guest defaults are MAC `52:54:00:12:34:56`, address `10.0.2.15/24`, gateway and
advertised DNS `10.0.2.2`, upstream DNS `8.8.8.8,1.1.1.1`. DHCP, gateway ICMP
echo, UDP NAT and DNS forwarding are implemented in `remu-net`. `smoltcp`
handles ARP and terminates guest TCP; each guest flow maps to an ephemeral
proxy port and a non-blocking host socket. `mio` reports readiness for all
host sockets on the single worker thread. There is no thread per connection and
no busy polling. Defaults allow 32 concurrent TCP connections and 32 UDP flows
(range `1..=64`), with at most 256 frames and 512 KiB queued per direction.

Default destination policy blocks loopback, private, link-local, multicast,
broadcast and other non-public IPv4 ranges. Inbound guest exposure is off.
Host loopback access is available only with the explicit
`allow_host_loopback` / `--net-host-loopback` option, which maps gateway
`10.0.2.2:port` to host `127.0.0.1:port`. Host-to-guest port forwarding is
deferred. No Windows driver, administrator privilege, firewall change or
external networking runtime is used.

Virtio-net (`crates/remu-virtio/src/net.rs`) is modern virtio device ID 1 on
existing virtio-mmio. It advertises only
`VIRTIO_F_VERSION_1 | VIRTIO_NET_F_MAC | VIRTIO_NET_F_STATUS`. RX is queue 0 and
TX queue 1, each with at most 256 descriptors. Modern 12-byte headers are used
and RX frames report `num_buffers=1`. Descriptor chains, packet lengths and
malformed frames are checked; reset, shutdown, link state and backpressure are
handled. `VirtioNet::detached(mac)` reports link down, drops TX and delivers no
RX and is used for Cuttlefish NIC naming.

Cuttlefish Android 17 topology workaround: guest init renames `eth0` to
`buried_eth0` and the Cuttlefish connectivity overlay restricts `eth1`. The only
unrestricted default-network NIC is therefore `eth2`. REMU attaches two detached
NICs (slots after ADB) for `eth0`/`eth1` and the active NIC last, so Android
sees `eth2`, runs DHCP and validates the default network without modifying the
Android image, vbmeta or SELinux policy.

Device placement: headless has 10 devices (slots 0..9: disks 0-3, GPU 4, console
5, ADB 6, detached NICs 7-8, active NIC 9). Windowed has 12 devices (slots
0..11: disks 0-3, GPU 4, console 5, touch 6, keyboard 7, ADB 8, detached NICs
9-10, active NIC 11). `virtio_mmio_gsi` maps slots 0..9 to legacy GSIs
11,12,13,14,15,10,9,7,6,5, and slots 10/11 to legacy IRQs 1 and 3. Slots 10/11
were initially mapped to GSI 21/22, but this guest kernel only provides IRQ
descriptors 0..15, causing virtio-net probe error -22 in windowed mode. IRQ 1
is free because there is no i8042 controller and IRQ 3 because there is no COM2
UART. The net layout guard is `device_count + 3 > 12`.

`remu start` enables networking by default; `--no-net` disables it,
`--net-host-loopback` enables local host loopback and `--net-dns LIST` changes
upstream DNS. Generic `remu boot` is off by default and requires `--net`.
ADB stays on its independent virtio-vsock bridge. On shutdown the backend is
stopped before the status snapshot is taken, so summaries report
`link_up=false running=false tcp=0 udp=0`.

Known limitations: IPv6 service is deferred (only kernel link-local addresses),
external ICMP echo is not forwarded (gateway echo replies work), inbound guest
exposure and host-to-guest port forwarding are not implemented, and DNS is
forwarded as UDP to configured upstream servers. Verification and measurements
are in `EMULATOR_PROGRESS.md` section 24.

## Phase 8C–8E updates (2026-12-24)

- `remu-machine::machine::ShutdownStatus` (`NotRequested`, `Skipped`, `Synced`,
  `Failed`, `TimedOut`) reports the outcome of `BootOptions::shutdown` inside
  `BootOutcome::shutdown`. The boot loop exits immediately when the hook
  completes and kills any hung `adb shell sync` child process on timeout.
- `remu-gpu::backend::FramebufferDisplay` accumulates `dirty_rect` with
  empty-safe saturating `Rect::union`, preserves `source_stride = rect.width`
  on clipped flushes, and retains `dirty_rect` when no notifier is registered.
- `remu-window` maps dirty rects via pure, unit-tested `panel_to_client_rect`
  and `client_to_panel_blit_rects` helpers with floor/ceiling rounding and
  coalesces `dirty_rect` + `dirty` under the same mutex.

## Phase 9 portrait display & portable layout (2026-12-24)

- `remu-gpu::DisplayProfile` defines `Lightweight` (`576×1280@240`), `Balanced`
  (`720×1600@320`), `HighRes` (`1080×2400@480`), and `Landscape`
  (`1024×768@160`). `BootConfig::display_panel` configures the virtual panel.
- `remu-window` enables `PER_MONITOR_AWARE_V2`, scales the initial client area
  via `fit_window_to_work_area()`, and provides a `40 px` native control bar.
- `remu-cli` resolves guest paths via `ImageLayout::resolve()` (`REMU_HOME` /
  `REMU_DATA_DIR`, exe-relative portable bundle, or workspace fallback).

## Phase 10E.2B host renderer boundary

The optional dependency runs along `remu-cli → remu-gfxstream → windows-sys`.
The renderer diagnostic uses the existing GpuBackendKind parser and default
for software. Gfxstream is a separate host choice. Making it a guest enum
variant now would let MachineConfig describe a renderer the device cannot run.
Boot/start, Gpu2d, HostDisplay, virtqueues and WHPX have no native dependency.

The CLI starts a fresh worker with a 30 s deadline and waits for its exit.
The unsafe inventory adds remu-gfxstream/src/ffi.rs (typed symbol conversion),
host.rs (CNG hash, DLL policy, handles and process counters) and lib.rs
(native calls, mapped memory and callbacks). The non-Send/non-Sync function
table stays private. One gate per process protects the native singleton.
Renderer, context, resource and mapping guards enforce reverse cleanup.
The worker owns its DLL reference until after renderer teardown. Callbacks
only copy borrowed data into process-lifetime synchronized state. No callback
receives a VM pointer. Tests use local C stubs. See GPU_ACCELERATION_HANDOFF.md
section 19 for reset limitations and the required WHPX ownership changes.

## 10E.2C.1 and C.2 renderer lifetime and control queue

The CLI gfxstream feature enables the gpu-lab features on remu-virtio and
remu-gpu. remu-gfxstream uses the remu-gpu backend trait. Dependency direction
keeps native code outside the transport. Only gpu/lab.rs installs Gpu3d on
a private VirtioGpu. Its synthetic memory implements the existing queue
GuestMemory API. Production constructors never install that session.
HostDisplay and Gpu2d are unchanged. No VM-facing graphics worker was added.

The unmanaged upstream frontend is global. One guarded worker init owns
a resident library through process exit, including failed initialization.
The renderer drops after the session releases resources and contexts.
Device reset runs inside the session and does not restart the global
renderer. A native timeout poisons the worker. The parent enforces 30 s
and waits for process exit. The additional unsafe boundary in
remu-gfxstream/src/backend.rs calls the pinned C table on its owner thread.
A temporary iovec aliases one bounded Rust staging slice only during a
synchronous transfer and is detached on success or transfer failure.

For 10E.2C.3 the existing WHPX map_memory path allocates its own pages.
It must support a separate externally owned, page-aligned mapping with a
lifetime token. WHvUnmapGpaRange must succeed before releasing pages.
A renderer-worker address cannot be passed to another process. See section
20 of GPU_ACCELERATION_HANDOFF.md for mapping, reset and completion ordering.

## 10E.2C.3 diagnostic memory ownership

The optional remu-whpx gpu-lab feature adds GpuPartition. It seals a
WhpxVm, 32 KiB test RAM, slot records and a fixed x86-64 probe behind a
separate API. Only the worker maps a native blob in its own address space.
The owner keeps the allocation live while WHPX can reach it. No vCPU
survives the probe call. Region 1 spans [0xd8000000, 0xdc000000), with
4 KiB slots mapped RW and NX on demand. Normal RAM and boot tables are
unchanged. The native adapter drops its partition before the renderer.

VirtioDevice defaults to absent shared memory. VirtioMmio selects a region
and exposes split 64-bit base/length. Only the private queue supplies GPU
region 1. It retains at most one fenced chain. A generation-tagged worker
mailbox feeds the owner poll without an extra thread. A live VM event
source and cross-process memory sharing remain outside this diagnostic.
