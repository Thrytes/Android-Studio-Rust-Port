//! Boot runtime: loads a Linux kernel into a VM, runs it and reports structured
//! results.
//!
//! The runtime is backend-agnostic: it only uses the traits in
//! [`remu_core::hypervisor`]. A watchdog thread cancels a blocking vCPU run at
//! the next timer transition, at the boot deadline, or after a short slice, so
//! timer interrupts and timeouts work even while the guest sits in `hlt`.
//! Exactly one bounded helper thread is used per boot.

use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex, MutexGuard,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use remu_boot::linux::BzImage;
use remu_core::{
    address::GuestAddress,
    error::{Error, Result},
    exit::{AccessSize, ExitReason, IoDirection, IoPortAccess, MemoryAccessType},
    hypervisor::{RunHandle, VirtualCpu, VirtualMachine},
    mmio::{GuestMemoryIo, MmioWindow},
    register::{RegisterAssignment, RegisterName},
};
use remu_net::{NetworkBackend, NetworkConfig, NetworkStatus};
use remu_storage::RawDiskImage;
use remu_virtio::{
    block::VirtioBlock,
    console::{ConsoleBackend, VirtioConsole},
    gpu::VirtioGpu,
    mmio::VirtioMmio,
    net::VirtioNet,
};

use crate::{
    boot::{self, BootLayout},
    platform::{Platform, PortRead},
};

/// Maximum time the guest runs between two host wakeups.
const MAX_SLICE: Duration = Duration::from_millis(10);
// A 250 Hz PIT interval rounded up to milliseconds (4773 input clocks).
// Limit any uninterruptible sleep to one such short interval.
const SHORT_WAIT: Duration = Duration::from_millis(5);
/// Base of the virtio-mmio windows.
pub const VIRTIO_MMIO_BASE: u64 = 0xD000_0000;
/// Stride between virtio-mmio windows.
pub const VIRTIO_MMIO_STRIDE: u64 = 0x1000;
/// First global system interrupt used by virtio-mmio devices (ISA IRQ 11).
pub const VIRTIO_MMIO_IRQ: u32 = 11;

/// Maps a virtio-mmio slot index to a free GSI within x86's 16 preallocated legacy IRQs.
///
/// Indices `0..=4` keep GSIs `11..=15` for backward compatibility; higher slots
/// reuse unused ISA GSIs (`10, 9, 7, 6, 5`, then `1` and `3`, which are free on
/// this platform because there is no i8042 controller and no COM2 UART). All
/// twelve possible slots therefore stay inside Linux's identity-mapped legacy
/// IRQ descriptors `0..=15`; the guest kernel has no descriptors for GSI 16+.
pub const fn virtio_mmio_gsi(index: usize) -> u32 {
    match index {
        0 => 11,
        1 => 12,
        2 => 13,
        3 => 14,
        4 => 15,
        5 => 10,
        6 => 9,
        7 => 7,
        8 => 6,
        9 => 5,
        10 => 1,
        11 => 3,
        n => VIRTIO_MMIO_IRQ + n as u32,
    }
}
/// Capacity of the serial log kept in the outcome (the console still receives
/// every byte).
const SERIAL_LOG_CAPACITY: usize = 1024 * 1024;
/// Maximum number of structured events kept in the outcome.
const EVENT_CAPACITY: usize = 256;

/// Receives guest serial output while the machine runs.
pub trait ConsoleSink {
    /// Writes bytes produced by the guest UART.
    fn write(&mut self, bytes: &[u8]);
}

impl ConsoleSink for Vec<u8> {
    fn write(&mut self, bytes: &[u8]) {
        self.extend_from_slice(bytes);
    }
}

/// Configuration for one kernel boot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BootConfig {
    /// Raw bzImage bytes.
    pub kernel: Vec<u8>,
    /// Optional initramfs (or initrd) bytes.
    pub initrd: Option<Vec<u8>>,
    /// Kernel command line.
    pub cmdline: String,
    /// Guest RAM in bytes.
    pub ram_size: u64,
    /// Boot timeout.
    pub timeout: Duration,
    /// Block devices attached to the guest.
    pub disks: Vec<DiskConfig>,
    /// Attach the virtio-gpu device (headless display backend).
    pub gpu: bool,
    /// Graphics backend selected for virtio-gpu (default: software 2D).
    pub gpu_backend: remu_gpu::GpuBackendKind,
    /// Optional virtual display panel configuration (defaults to 1024x768).
    pub display_panel: Option<remu_gpu::DisplayPanel>,
    /// Optional multiport virtio-console port count (`0` disables the device).
    pub console_ports: u32,
    /// Optional Linux/Android bootconfig appended as an initrd trailer.
    pub bootconfig: Option<remu_boot::bootconfig::BootConfig>,
    /// Enable guarded reclaimable RAM and active durable DMA pinning.
    /// Disabled by default so ordinary Android launches use dense RAM.
    pub reclaimable_ram: bool,
    /// Attach the opt-in virtio-balloon device (implies `reclaimable_ram`).
    /// Disabled by default for ordinary Android launches.
    pub balloon: bool,
    /// Enable the conservative automatic memory-pressure policy (implies `balloon`).
    /// Disabled by default.
    pub balloon_auto: bool,
}

/// One virtual block device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiskConfig {
    /// Host image path.
    pub path: std::path::PathBuf,
    /// Whether the guest may write to the image.
    pub read_only: bool,
}

impl BootConfig {
    /// Drops host-side boot payloads after they have been copied into guest
    /// memory. The boot loop only needs the remaining machine configuration.
    fn release_payload_buffers(&mut self) {
        self.kernel = Vec::new();
        self.initrd = None;
        self.bootconfig = None;
    }

    /// Creates a configuration with 512 MiB of RAM, a 30 s timeout and a serial
    /// console command line.
    pub fn new(kernel: Vec<u8>) -> Self {
        Self {
            kernel,
            initrd: None,
            cmdline: "console=ttyS0 earlyprintk=serial,ttyS0,115200".to_owned(),
            ram_size: 512 * 1024 * 1024,
            timeout: Duration::from_secs(30),
            disks: Vec::new(),
            gpu: false,
            gpu_backend: remu_gpu::GpuBackendKind::default(),
            display_panel: None,
            console_ports: 0,
            bootconfig: None,
            reclaimable_ram: false,
            balloon: false,
            balloon_auto: false,
        }
    }

    /// Enables or disables conservative automatic balloon management (implies `balloon`).
    pub fn with_balloon_auto(mut self, enabled: bool) -> Self {
        self.balloon_auto = enabled;
        if enabled {
            self.balloon = true;
            self.reclaimable_ram = true;
        }
        self
    }

    /// Enables or disables the opt-in virtio-balloon device (implies `reclaimable_ram`).
    pub fn with_balloon(mut self, enabled: bool) -> Self {
        self.balloon = enabled;
        if enabled {
            self.reclaimable_ram = true;
        }
        self
    }

    /// Enables or disables guarded reclaimable RAM and active DMA pinning.
    pub fn with_reclaimable_ram(mut self, enabled: bool) -> Self {
        self.reclaimable_ram = enabled;
        self
    }

    /// Attaches a block device backed by `path`.
    pub fn with_disk(mut self, path: impl Into<std::path::PathBuf>, read_only: bool) -> Self {
        self.disks.push(DiskConfig {
            path: path.into(),
            read_only,
        });
        self
    }

    /// Sets the initramfs image.
    pub fn with_initrd(mut self, initrd: Vec<u8>) -> Self {
        self.initrd = Some(initrd);
        self
    }

    /// Sets the kernel command line.
    pub fn with_cmdline(mut self, cmdline: impl Into<String>) -> Self {
        self.cmdline = cmdline.into();
        self
    }

    /// Sets the virtual display panel dimensions used when `gpu` is enabled.
    pub fn with_display_panel(mut self, panel: remu_gpu::DisplayPanel) -> Self {
        self.display_panel = Some(panel);
        self
    }

    /// Selects the graphics backend used when `gpu` is enabled.
    pub fn with_gpu_backend(mut self, backend: remu_gpu::GpuBackendKind) -> Self {
        self.gpu_backend = backend;
        self
    }

    /// Sets the guest RAM size in bytes.
    pub fn with_ram_size(mut self, ram_size: u64) -> Self {
        self.ram_size = ram_size;
        self
    }

    /// Sets the boot timeout.
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Attaches the virtio-gpu device.
    pub fn with_gpu(mut self, gpu: bool) -> Self {
        self.gpu = gpu;
        self
    }

    /// Attaches a multiport virtio-console device exposing `ports` `/dev/hvc*` nodes.
    pub fn with_console_ports(mut self, ports: u32) -> Self {
        self.console_ports = ports;
        self
    }

    /// Attaches a validated bootconfig payload (appended to the initrd trailer
    /// and enabled with the `bootconfig` kernel parameter).
    pub fn with_bootconfig(mut self, bootconfig: remu_boot::bootconfig::BootConfig) -> Self {
        self.bootconfig = Some(bootconfig);
        self
    }
}

/// How a boot ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BootResult {
    /// The guest requested shutdown with exit code 0.
    Success,
    /// The guest requested shutdown with a non-zero exit code.
    GuestExit(u32),
    /// The boot deadline expired.
    Timeout {
        /// Instruction pointer when the deadline expired.
        rip: u64,
        /// Flags register when the deadline expired.
        rflags: u64,
    },
    /// The guest executed `hlt` with interrupts disabled, so nothing could wake it.
    HaltedWithInterruptsDisabled {
        /// Instruction pointer after the halt instruction.
        rip: u64,
    },
    /// The guest hit an unhandled fault or exit.
    GuestFault(String),
}

impl BootResult {
    /// Returns `true` for [`BootResult::Success`].
    pub fn is_success(&self) -> bool {
        matches!(self, Self::Success)
    }
}

/// State of the VM resources after the boot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CleanupStatus {
    /// The VM was released (vCPU deleted, memory unmapped, partition deleted).
    Released,
    /// The VM could not be released.
    Failed(String),
    /// The run failed before cleanup ran.
    NotAttempted,
}

/// Outcome of a host-initiated durable shutdown request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShutdownStatus {
    /// No host-initiated shutdown was requested.
    NotRequested,
    /// Host requested shutdown, with no guest sync hook configured.
    Skipped,
    /// The guest sync hook completed successfully before the deadline.
    Synced {
        /// Elapsed milliseconds from stop request to sync completion.
        elapsed_ms: u64,
    },
    /// The guest sync hook returned an error or exited abnormally.
    Failed {
        /// Error detail reported by the hook.
        reason: String,
        /// Elapsed milliseconds from stop request to hook failure.
        elapsed_ms: u64,
    },
    /// The shutdown deadline expired before the hook finished (forced stop).
    TimedOut {
        /// Configured shutdown deadline in milliseconds.
        deadline_ms: u64,
    },
}

/// Structured event emitted during boot.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum BootEvent {
    /// The bzImage was parsed.
    KernelParsed {
        /// Kernel version string.
        version: String,
        /// Protected-mode payload size.
        payload_bytes: u64,
    },
    /// The guest memory layout was planned and loaded.
    MemoryLayout {
        /// Guest RAM size.
        ram_size: u64,
        /// Zero page address.
        boot_params: GuestAddress,
        /// Kernel entry address.
        kernel: GuestAddress,
        /// Initramfs address when one was loaded.
        initrd: Option<GuestAddress>,
    },
    /// The virtual CPU was created and configured.
    VcpuReady {
        /// Processor index.
        index: u32,
    },
    /// An interrupt was injected into the guest.
    InterruptInjected {
        /// Delivered vector.
        vector: u8,
    },
    /// The guest halted waiting for an interrupt.
    GuestHalt,
    /// The guest wrote to the test-exit port.
    TestExit {
        /// Requested exit code.
        code: u8,
    },
    /// The guest requested a platform reset.
    ResetRequested,
    /// The boot timed out.
    Timeout {
        /// Elapsed milliseconds.
        elapsed_ms: u64,
        /// Instruction pointer at the deadline.
        rip: u64,
        /// Flags register at the deadline.
        rflags: u64,
    },
    /// The guest faulted.
    GuestFault {
        /// Diagnostic details.
        details: String,
    },
    /// Additional diagnostic state captured by the machine.
    Diagnostics {
        /// Human-readable diagnostic line.
        message: String,
    },
}

/// Host-side graphics result of a boot with the virtio-gpu device attached.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GpuOutcome {
    /// Selected graphics backend.
    pub backend: remu_gpu::GpuBackendKind,
    /// Capabilities reported by the selected backend.
    pub capabilities: remu_gpu::BackendCapabilities,
    /// Virtio-gpu command/transfer/flush telemetry at the end of the boot.
    pub stats: remu_gpu::GpuStats,
    /// Virtual panel configuration.
    pub panel: remu_gpu::DisplayPanel,
    /// Active guest scanout at the end of the boot.
    pub scanout: remu_gpu::Scanout,
    /// Number of flushed rectangles received.
    pub flushes: u32,
    /// Total number of flushed pixels.
    pub pixels_flushed: u64,
    /// First pixel of the last flush.
    pub last_pixel: u32,
    /// Host framebuffer contents, row-major, `panel.width` pixels per row.
    pub pixels: Vec<u32>,
}

/// Outcome of one boot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BootOutcome {
    /// How the boot ended.
    pub result: BootResult,
    /// Wall-clock duration of the boot.
    pub elapsed: Duration,
    /// Serial output, truncated to the log capacity.
    pub serial: Vec<u8>,
    /// Whether serial output was dropped from [`BootOutcome::serial`].
    pub serial_truncated: bool,
    /// Structured events, capped at the event capacity.
    pub events: Vec<BootEvent>,
    /// Number of events dropped after the cap.
    pub dropped_events: u32,
    /// Ports accessed without a backing device, with counts.
    pub unhandled_ports: Vec<(u16, u32)>,
    /// Last POST code written to port 0x80.
    pub post_code: u8,
    /// Resource cleanup state.
    pub cleanup: CleanupStatus,
    /// Host-initiated durable shutdown status.
    pub shutdown: ShutdownStatus,
    /// Host-side graphics result when the virtio-gpu device was attached.
    pub gpu: Option<GpuOutcome>,
    /// Optional virtio-console diagnostics summary when attached.
    pub console: Option<String>,
    /// Final snapshot of the user-mode network backend when attached.
    pub network: Option<NetworkStatus>,
    /// Final virtio-snd statistics when an audio backend was attached.
    pub sound: Option<remu_virtio::snd::SoundStats>,
}

impl BootOutcome {
    /// Returns `true` only when the guest reported success *and* all resources
    /// were released.
    pub fn succeeded(&self) -> bool {
        self.result.is_success() && self.cleanup == CleanupStatus::Released
    }

    /// Serial output as a lossy string, for diagnostics.
    pub fn serial_text(&self) -> String {
        String::from_utf8_lossy(&self.serial).into_owned()
    }
}

/// Paced host input for the guest serial port.
///
/// The 16550 receiver FIFO holds only 16 bytes, so terminal input is kept in a
/// bounded host-side queue and pushed into the guest only as fast as it
/// accepts it. Input beyond [`SerialPump::CAPACITY`] is dropped and counted;
/// the queue never grows without bound.
pub struct SerialPump {
    input: std::sync::mpsc::Receiver<Vec<u8>>,
    pending: std::collections::VecDeque<u8>,
    dropped: u64,
    accepted: u64,
}

impl SerialPump {
    /// Maximum number of bytes buffered on the host side.
    pub const CAPACITY: usize = 64 * 1024;

    /// Creates a pump reading chunks from `input`.
    pub fn new(input: std::sync::mpsc::Receiver<Vec<u8>>) -> Self {
        Self {
            input,
            pending: std::collections::VecDeque::new(),
            dropped: 0,
            accepted: 0,
        }
    }

    /// Moves queued host input into the guest UART as far as it accepts it.
    pub fn pump(&mut self, platform: &mut Platform) {
        while let Ok(bytes) = self.input.try_recv() {
            for byte in bytes {
                if self.pending.len() >= Self::CAPACITY {
                    self.dropped = self.dropped.saturating_add(1);
                } else {
                    self.pending.push_back(byte);
                }
            }
        }
        if self.pending.is_empty() {
            return;
        }
        let (front, _) = self.pending.as_slices();
        let accepted = platform.push_serial_input(front);
        self.pending.drain(..accepted);
        self.accepted = self.accepted.saturating_add(accepted as u64);
    }

    /// Bytes still waiting for the guest to read them.
    pub fn pending(&self) -> usize {
        self.pending.len()
    }

    /// Bytes dropped because the host-side queue was full.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Bytes handed to the guest UART so far.
    pub fn accepted(&self) -> u64 {
        self.accepted
    }
}

/// Optional runtime attachments for [`boot_with_options`].
///
/// Keeps [`BootConfig`] `Clone + PartialEq + Eq` while allowing front-ends to
/// supply a shared display backend (for example, to wake a native window on
/// each flush) and a cooperative host stop signal (for graceful window close).
pub struct BootOptions {
    /// Local TCP port bridged to guest vsock adbd. Disabled by default.
    pub adb_port: Option<u16>,
    /// Optional pre-bound loopback listener retained from instance startup.
    pub adb_listener: Option<std::net::TcpListener>,
    /// Attach direct touch and keyboard devices to this host queue.
    pub input: Option<remu_core::input::InputQueue>,
    /// Optional live motion-sensor control handle. When `config.console_ports`
    /// is greater than zero, the Cuttlefish sensors backend publishes guest
    /// sensor events from this handle so a front-end can update sensor values
    /// while the VM runs. When `None`, a private default handle is created.
    pub sensors: Option<SensorsHandle>,
    /// Pre-created display backend attached to virtio-gpu when `config.gpu` is `true`.
    pub display: Option<remu_gpu::FramebufferDisplay>,
    /// Opt-in live gfxstream 3D session attached to virtio-gpu (feature-gated).
    #[cfg(feature = "gpu-lab")]
    pub gpu_lab: Option<remu_gpu::experimental::Gpu3d>,
    /// Cooperative stop signal checked by the boot loop; when set to `true`,
    /// the VM exits cleanly and releases all hypervisor/disk resources.
    pub stop: Option<Arc<AtomicBool>>,
    /// User-mode IPv4 network backend configuration; no virtio-net device is
    /// attached when `None`.
    pub network: Option<NetworkConfig>,
    /// Optional guest audio backend attached via `virtio-snd`.
    pub audio: Option<Box<dyn remu_virtio::snd::AudioBackend>>,
    /// Optional live host audio control handle shared with `virtio-snd`.
    /// When `None`, a private handle is created from `audio_volume` with the
    /// microphone disabled.
    pub audio_control: Option<remu_virtio::snd::AudioControl>,
    /// Initial playback volume (`0..=100`).
    pub audio_volume: u8,
    /// Optional guest-visible shutdown action invoked when host-initiated
    /// shutdown is requested, before stopping the VM. For example, run
    /// `adb shell sync` to flush guest filesystem caches. The returned
    /// `Result` is recorded in [`BootOutcome::shutdown`] so callers can
    /// distinguish verified sync from failure or timeout.
    pub shutdown: Option<Arc<dyn Fn() -> std::result::Result<(), String> + Send + Sync>>,
    /// Maximum time to wait for the guest to flush filesystems after a
    /// shutdown request before forcing stop.
    pub shutdown_deadline: Duration,
    /// Optional host file polled (when `config.balloon` is true) for manual
    /// balloon target updates in MiB (e.g. `16`, `32`, `64`, `128`, `256`, `0`).
    pub balloon_control_file: Option<std::path::PathBuf>,
}

impl Default for BootOptions {
    fn default() -> Self {
        Self {
            adb_port: None,
            adb_listener: None,
            input: None,
            sensors: None,
            display: None,
            #[cfg(feature = "gpu-lab")]
            gpu_lab: None,
            stop: None,
            network: None,
            audio: None,
            audio_control: None,
            audio_volume: 100,
            shutdown: None,
            shutdown_deadline: Duration::from_secs(10),
            balloon_control_file: None,
        }
    }
}

/// Boots `vm` with the kernel described by `config` and releases the VM
/// afterwards.
///
/// Returns `Ok(outcome)` for guest-level failures (fault, timeout, non-zero
/// exit code) so the caller can inspect the serial log; `Err` is reserved for
/// engine or hypervisor failures.
pub fn boot(
    vm: Box<dyn VirtualMachine>,
    config: &BootConfig,
    console: &mut dyn ConsoleSink,
) -> Result<BootOutcome> {
    boot_with_options(vm, config, console, None, BootOptions::default())
}

/// Like [`boot`], but feeds host terminal input into the guest serial port.
pub fn boot_with_input(
    vm: Box<dyn VirtualMachine>,
    config: &BootConfig,
    console: &mut dyn ConsoleSink,
    input: Option<&mut SerialPump>,
) -> Result<BootOutcome> {
    boot_with_options(vm, config, console, input, BootOptions::default())
}

/// Like [`boot_with_input`], but accepts a shared [`remu_gpu::FramebufferDisplay`]
/// and cooperative host stop signal via [`BootOptions`].
pub fn boot_with_options(
    vm: Box<dyn VirtualMachine>,
    config: &BootConfig,
    console: &mut dyn ConsoleSink,
    input: Option<&mut SerialPump>,
    options: BootOptions,
) -> Result<BootOutcome> {
    boot_owned_with_options(vm, config.clone(), console, input, options)
}

/// Like [`boot_with_options`], but consumes `config` and releases its kernel,
/// initrd and bootconfig host buffers once they have been copied into guest
/// memory.
pub fn boot_owned_with_options(
    mut vm: Box<dyn VirtualMachine>,
    mut config: BootConfig,
    console: &mut dyn ConsoleSink,
    input: Option<&mut SerialPump>,
    options: BootOptions,
) -> Result<BootOutcome> {
    let outcome = run_boot(&mut *vm, &mut config, console, input, options);
    let cleanup = match vm.shutdown() {
        Ok(()) => CleanupStatus::Released,
        Err(error) => CleanupStatus::Failed(error.to_string()),
    };
    match outcome {
        Ok(mut outcome) => {
            outcome.cleanup = cleanup;
            Ok(outcome)
        }
        Err(error) => match cleanup {
            CleanupStatus::Released => Err(error),
            CleanupStatus::Failed(cleanup_error) => Err(Error::Backend {
                backend: "machine",
                details: format!("{error}; cleanup also failed: {cleanup_error}"),
            }),
            CleanupStatus::NotAttempted => Err(error),
        },
    }
}

fn run_boot(
    vm: &mut dyn VirtualMachine,
    config: &mut BootConfig,
    console: &mut dyn ConsoleSink,
    mut input: Option<&mut SerialPump>,
    options: BootOptions,
) -> Result<BootOutcome> {
    let start = Instant::now();
    let image = BzImage::parse(&config.kernel)?;
    let kernel_version = image.kernel_version().to_owned();
    let payload_len = image.protected_mode_payload().len() as u64;

    let setup_size = (u64::from(image.setup_sects()) + 1) * 512;
    let setup_block = config
        .kernel
        .get(..setup_size as usize)
        .ok_or_else(|| Error::invalid_config("setup block extends beyond the kernel image"))?;

    // Assemble the platform first: disks are virtio-mmio devices and their
    // command-line declarations become part of the kernel command line.
    let mut platform = Platform::new();
    platform.initialize_firmware_state()?;
    let mut cmdline = config.cmdline.clone();
    for (index, disk) in config.disks.iter().enumerate() {
        let image = RawDiskImage::open_for_vm(&disk.path, disk.read_only)?;
        let block = VirtioBlock::new(Box::new(image));
        let base = VIRTIO_MMIO_BASE + index as u64 * VIRTIO_MMIO_STRIDE;
        let gsi = virtio_mmio_gsi(index);
        let transport = VirtioMmio::new(Box::new(block), gsi);
        platform.register_mmio(
            MmioWindow {
                base: GuestAddress::new(base),
                size: VIRTIO_MMIO_STRIDE,
            },
            Box::new(transport),
        )?;
        cmdline.push_str(&format!(" virtio_mmio.device=4K@{base:#x}:{gsi}"));
    }

    // Optional virtio-gpu device on the next virtio-mmio window, with a
    // headless framebuffer so the boot outcome can verify what the guest
    // presented. The virtual panel (1024x768 by default) is host
    // configuration and exists before the guest creates any resource.
    let mut gpu_handle = None;
    let mut gpu_stats = None;
    #[cfg(feature = "gpu-lab")]
    let mut gpu_lab_base = None;
    #[cfg(feature = "gpu-lab")]
    let gpu_deferred_signal = Arc::new(AtomicBool::new(false));
    let stop_flag = options.stop;
    if config.gpu {
        let display = options.display.unwrap_or_else(|| {
            remu_gpu::FramebufferDisplay::new(config.display_panel.unwrap_or_default())
        });
        gpu_handle = Some(display.handle());
        let index = config.disks.len();
        let base = VIRTIO_MMIO_BASE + index as u64 * VIRTIO_MMIO_STRIDE;
        let gsi = virtio_mmio_gsi(index);
        #[cfg_attr(not(feature = "gpu-lab"), allow(unused_mut))]
        let mut device = {
            let (mut dev, stats) = VirtioGpu::new_with_stats(Box::new(display), config.gpu_backend);
            // Cuttlefish Android 17 (com.google.cf.gralloc) writes RGBA_8888
            // [R, G, B, A] into Linux virtio_gpu_mode_dumb_create's hardcoded
            // B8G8R8X8_UNORM (2) 2D resources. Keep PixelFormat strictly
            // spec-compliant for Linux DRM/KMS and non-Android guests.
            if config.console_ports > 0
                && config.gpu_backend == remu_gpu::GpuBackendKind::Software2d
            {
                dev.set_dumb_buffer_rgba_quirk(true);
            }
            gpu_stats = Some(stats);
            dev
        };
        #[cfg(feature = "gpu-lab")]
        if let Some(session) = options.gpu_lab {
            device.install_lab_session(session, true);
            device = device.with_deferred_signal(Arc::clone(&gpu_deferred_signal));
            gpu_lab_base = Some(base);
        }
        let transport = VirtioMmio::new(Box::new(device), gsi);
        platform.register_mmio(
            MmioWindow {
                base: GuestAddress::new(base),
                size: VIRTIO_MMIO_STRIDE,
            },
            Box::new(transport),
        )?;
        cmdline.push_str(&format!(" virtio_mmio.device=4K@{base:#x}:{gsi}"));
    }

    // Optional multiport virtio-console device on the next virtio-mmio window.
    let (console_base, sensors_handle) = if config.console_ports > 0 {
        let index = config.disks.len() + usize::from(config.gpu);
        let base = VIRTIO_MMIO_BASE + index as u64 * VIRTIO_MMIO_STRIDE;
        let gsi = virtio_mmio_gsi(index);
        let handle = options.sensors.clone().unwrap_or_default();
        let backend = CuttlefishConsoleBackend::new(handle.clone());
        let transport = VirtioMmio::new(
            Box::new(VirtioConsole::new(config.console_ports, Box::new(backend))),
            gsi,
        );
        platform.register_mmio(
            MmioWindow {
                base: GuestAddress::new(base),
                size: VIRTIO_MMIO_STRIDE,
            },
            Box::new(transport),
        )?;
        cmdline.push_str(&format!(" virtio_mmio.device=4K@{base:#x}:{gsi}"));
        (Some(base), Some(handle))
    } else {
        (None, None)
    };

    let mut device_count =
        config.disks.len() + usize::from(config.gpu) + usize::from(config.console_ports > 0);
    let input_base = VIRTIO_MMIO_BASE + device_count as u64 * VIRTIO_MMIO_STRIDE;
    if let Some(queue) = &options.input {
        use remu_core::input::InputKind;
        if device_count > 8 {
            return Err(Error::invalid_config("not enough legacy IRQs for input"));
        }
        queue.bind_worker();
        for kind in [InputKind::Touch, InputKind::Keyboard] {
            let base = VIRTIO_MMIO_BASE + device_count as u64 * VIRTIO_MMIO_STRIDE;
            let gsi = virtio_mmio_gsi(device_count);
            let device = remu_virtio::input::VirtioInput::new(kind, queue.clone());
            platform.register_mmio(
                MmioWindow {
                    base: GuestAddress::new(base),
                    size: VIRTIO_MMIO_STRIDE,
                },
                Box::new(VirtioMmio::new(Box::new(device), gsi)),
            )?;
            cmdline.push_str(&format!(" virtio_mmio.device=4K@{base:#x}:{gsi}"));
            device_count += 1;
        }
    }

    let adb = if let Some(port) = options.adb_port {
        if port == 0 || device_count >= 10 {
            return Err(Error::invalid_config(
                "invalid ADB port or no free legacy GSI",
            ));
        }
        let base = VIRTIO_MMIO_BASE + device_count as u64 * VIRTIO_MMIO_STRIDE;
        let gsi = virtio_mmio_gsi(device_count);
        let pending = Arc::new(AtomicBool::new(false));
        let device = if let Some(listener) = options.adb_listener {
            remu_virtio::vsock::VirtioVsock::from_listener(listener, port, pending.clone())
        } else {
            remu_virtio::vsock::VirtioVsock::bind(port, pending.clone())
        }
        .map_err(|e| Error::invalid_config(format!("ADB 127.0.0.1:{port}: {e}")))?;
        platform.register_mmio(
            MmioWindow {
                base: GuestAddress::new(base),
                size: VIRTIO_MMIO_STRIDE,
            },
            Box::new(VirtioMmio::new(Box::new(device), gsi)),
        )?;
        cmdline.push_str(&format!(" virtio_mmio.device=4K@{base:#x}:{gsi}"));
        device_count += 1;
        Some((base, pending))
    } else {
        None
    };

    let network = if let Some(network_config) = options.network.clone() {
        if device_count + 3 > 12 {
            return Err(Error::invalid_config("no free GSI for virtio-net"));
        }
        // Cuttlefish's guest names NICs eth0 (buried management NIC), eth1
        // (Ethernet NIC, configured as restricted) and eth2 (Wi-Fi). It expects
        // all three to exist for stable naming. Two detached devices (link
        // down) take eth0 and eth1, so our active device is auto-tracked as
        // eth2 by Android's EthernetManager with unrestricted default
        // capabilities and obtains its address through DHCP.
        for dummy_mac in [
            [0x52, 0x54, 0x00, 0x12, 0x34, 0x55],
            [0x52, 0x54, 0x00, 0x12, 0x34, 0x57],
        ] {
            let dummy_base = VIRTIO_MMIO_BASE + device_count as u64 * VIRTIO_MMIO_STRIDE;
            let dummy_gsi = virtio_mmio_gsi(device_count);
            platform.register_mmio(
                MmioWindow {
                    base: GuestAddress::new(dummy_base),
                    size: VIRTIO_MMIO_STRIDE,
                },
                Box::new(VirtioMmio::new(
                    Box::new(VirtioNet::detached(dummy_mac)),
                    dummy_gsi,
                )),
            )?;
            cmdline.push_str(&format!(
                " virtio_mmio.device=4K@{dummy_base:#x}:{dummy_gsi}"
            ));
            device_count += 1;
        }
        let base = VIRTIO_MMIO_BASE + device_count as u64 * VIRTIO_MMIO_STRIDE;
        let gsi = virtio_mmio_gsi(device_count);
        let pending = Arc::new(AtomicBool::new(false));
        let backend = NetworkBackend::start(network_config, pending.clone())
            .map_err(|e| Error::invalid_config(format!("network backend: {e}")))?;
        let port = backend.port();
        let device = VirtioNet::new(port);
        platform.register_mmio(
            MmioWindow {
                base: GuestAddress::new(base),
                size: VIRTIO_MMIO_STRIDE,
            },
            Box::new(VirtioMmio::new(Box::new(device), gsi)),
        )?;
        cmdline.push_str(&format!(" virtio_mmio.device=4K@{base:#x}:{gsi}"));
        device_count += 1;
        Some((base, pending, backend))
    } else {
        None
    };

    let sound = if let Some(audio_backend) = options.audio {
        let base = VIRTIO_MMIO_BASE + device_count as u64 * VIRTIO_MMIO_STRIDE;
        // Slots 0..=11 consume all 12 free legacy IRQs; share level-triggered
        // GSI 9 (fasteoi) when all 12 slots are already occupied.
        let gsi = if device_count < 12 {
            virtio_mmio_gsi(device_count)
        } else {
            9
        };
        let control = options.audio_control.clone().unwrap_or_else(|| {
            remu_virtio::snd::AudioControl::new(options.audio_volume, false, false)
        });
        control.set_volume(options.audio_volume);
        let snd = remu_virtio::snd::VirtioSound::new_with_control(audio_backend, control.clone());
        let handle = snd.stats_handle();
        platform.register_mmio(
            MmioWindow {
                base: GuestAddress::new(base),
                size: VIRTIO_MMIO_STRIDE,
            },
            Box::new(VirtioMmio::new(Box::new(snd), gsi)),
        )?;
        cmdline.push_str(&format!(" virtio_mmio.device=4K@{base:#x}:{gsi}"));
        device_count += 1;
        Some((base, handle, control))
    } else {
        None
    };

    // Apply optional bootconfig: reject conflicts with cmdline, keep the
    // initrd and its trailer as two adjacent writes into guest memory, and
    // ensure the `bootconfig` flag is present on cmdline. Keeping the trailer
    // separate avoids a second multi-megabyte initrd copy on the host.
    let initrd_trailer: Vec<u8>;
    let (initrd_bytes, initrd_trailer): (Option<&[u8]>, &[u8]) =
        if let Some(bootconfig) = &config.bootconfig {
            bootconfig.check_cmdline_conflicts(&cmdline)?;
            let base_initrd = config.initrd.as_deref().ok_or_else(|| {
                Error::invalid_config("bootconfig requires an initrd image to attach its trailer")
            })?;
            initrd_trailer = bootconfig.encode_initrd_trailer(base_initrd)?;
            cmdline = remu_boot::bootconfig::ensure_cmdline_flag(&cmdline);
            (Some(base_initrd), &initrd_trailer)
        } else {
            (config.initrd.as_deref(), &[])
        };

    let initrd_size =
        initrd_bytes.map_or(0, |initrd| initrd.len() as u64) + initrd_trailer.len() as u64;
    let layout = BootLayout::plan(
        config.ram_size,
        setup_size,
        image.protected_mode_payload().len() as u64,
        initrd_size,
        cmdline.len(),
        initrd_addr_max(&image),
    )?;
    let ram_regions = BootLayout::memory_regions(config.ram_size)?;
    // Verify no RAM region overlaps any virtio-mmio or APIC window.
    let device_count = device_count as u64;
    let mmio_windows = (0..device_count)
        .map(|i| {
            (
                VIRTIO_MMIO_BASE + i * VIRTIO_MMIO_STRIDE,
                VIRTIO_MMIO_STRIDE,
            )
        })
        .chain(core::iter::once((
            remu_devices::ioapic::IoApic::MMIO_BASE,
            remu_devices::ioapic::IoApic::MMIO_SIZE,
        )));
    for (base, size) in mmio_windows {
        let end = base
            .checked_add(size)
            .ok_or_else(|| Error::invalid_config("MMIO window address overflow"))?;
        if ram_regions
            .iter()
            .any(|region| region.gpa().raw() < end && base < region.end().raw())
        {
            return Err(Error::invalid_config(format!(
                "MMIO window {base:#x} (+{size:#x}) overlaps guest RAM"
            )));
        }
    }
    let e820 = boot::standard_e820(config.ram_size)?;
    let params = boot::build_boot_params(&image, &e820, &layout, &cmdline, config.ram_size)?;

    if config.balloon {
        #[cfg(feature = "gpu-lab")]
        if gpu_lab_base.is_some() {
            return Err(Error::invalid_config(
                "accelerated ballooning requires durable GPU pins",
            ));
        }
        if config.ram_size > boot::MMIO_HOLE_START
            || config.gpu_backend != remu_gpu::GpuBackendKind::default()
            || (config.balloon_auto && options.balloon_control_file.is_some())
        {
            return Err(Error::invalid_config(
                "balloon requires software low RAM and one control mode",
            ));
        }
    }
    let reclaimable = config.reclaimable_ram || config.balloon;
    let dma_registry = remu_core::DmaRegistry::default();
    let active_dma = reclaimable.then_some(&dma_registry);
    let mut balloon_reclaimed_bytes: u64 = 0;
    let mut balloon_skipped_dma: u64 = 0;
    let mut balloon_ops_count: u64 = 0;
    let mut balloon_last_poll = Instant::now();
    let mut balloon_last_mib: u32 = 0;
    let balloon_ops: Arc<Mutex<std::collections::VecDeque<(bool, u64, u64)>>> =
        Arc::new(Mutex::new(std::collections::VecDeque::new()));
    let balloon_target_signal = Arc::new(std::sync::atomic::AtomicU32::new(u32::MAX));
    let balloon_stats_sink: Arc<Mutex<Option<remu_virtio::balloon::BalloonStatsSnapshot>>> =
        Arc::new(Mutex::new(None));
    let balloon_stats_request = Arc::new(AtomicBool::new(false));
    let mut balloon_stats_last_poll = Instant::now();
    let mut balloon_policy = config.balloon_auto.then(|| {
        #[cfg(feature = "gpu-lab")]
        let gpu_accel =
            gpu_lab_base.is_some() || config.gpu_backend != remu_gpu::GpuBackendKind::default();
        #[cfg(not(feature = "gpu-lab"))]
        let gpu_accel = config.gpu_backend != remu_gpu::GpuBackendKind::default();
        let cfg =
            remu_virtio::balloon::BalloonPolicyConfig::for_profile(vm.processor_count(), gpu_accel);
        eprintln!(
            "[balloon-auto] policy vcpus={} gpu_accel={gpu_accel} max_reclaim_mib={} min_avail_mib={} headroom_mib={}",
            vm.processor_count(),
            cfg.max_reclaim_mib,
            cfg.min_guest_available_mib,
            cfg.inflate_headroom_mib
        );
        remu_virtio::balloon::BalloonPolicy::new(cfg)
    });
    let mut balloon_stats_updates: u64 = 0;
    let mut last_sample = None;
    let balloon_base: Option<u64> = if config.balloon {
        struct QueuedBalloonBackend {
            ops: Arc<Mutex<std::collections::VecDeque<(bool, u64, u64)>>>,
        }
        impl remu_virtio::balloon::BalloonBackend for QueuedBalloonBackend {
            fn apply_inflate(&mut self, gpa: u64, len: u64) -> Result<()> {
                self.ops
                    .lock()
                    .map_err(|_| Error::InvalidState("balloon queue poisoned".to_owned()))?
                    .push_back((true, gpa, len));
                Ok(())
            }
            fn apply_deflate(&mut self, gpa: u64, len: u64) -> Result<()> {
                self.ops
                    .lock()
                    .map_err(|_| Error::InvalidState("balloon queue poisoned".to_owned()))?
                    .push_back((false, gpa, len));
                Ok(())
            }
            fn reset(&mut self) -> Result<()> {
                let mut q = self
                    .ops
                    .lock()
                    .map_err(|_| Error::InvalidState("balloon reset queue poisoned".into()))?;
                q.clear();
                // Zero length is impossible in a validated PFN run.
                q.push_back((false, 0, 0));
                Ok(())
            }
        }
        let base = VIRTIO_MMIO_BASE + device_count * VIRTIO_MMIO_STRIDE;
        let gsi = if device_count < 12 {
            virtio_mmio_gsi(device_count as usize)
        } else {
            9
        };
        let low_end = config.ram_size.min(boot::MMIO_HOLE_START);
        let page_count = (low_end / 4096) as u32;
        // Reserve low 1 MiB (BIOS/boot_params/tables). Linux frees bzImage
        // .init pages and initrd back to the allocator after boot, so only
        // low memory is statically excluded; DmaRegistry pins all active DMA.
        let reserved = vec![(0u32, 0x100u32)];
        let pages = remu_virtio::balloon::DynamicPages::new(0, page_count, reserved)?;
        let balloon = remu_virtio::balloon::VirtioBalloon::new(
            pages,
            QueuedBalloonBackend {
                ops: Arc::clone(&balloon_ops),
            },
        )
        .with_target_signal(Arc::clone(&balloon_target_signal))
        .with_stats_sink(
            Arc::clone(&balloon_stats_sink),
            Arc::clone(&balloon_stats_request),
        );
        platform.register_mmio(
            MmioWindow {
                base: GuestAddress::new(base),
                size: VIRTIO_MMIO_STRIDE,
            },
            Box::new(VirtioMmio::new(Box::new(balloon), gsi)),
        )?;
        cmdline.push_str(&format!(" virtio_mmio.device=4K@{base:#x}:{gsi}"));
        eprintln!(
            "[balloon] registered at slot {device_count} gpa={base:#x} gsi={gsi} low_pages={page_count}"
        );
        Some(base)
    } else {
        None
    };
    let virtio_mmio_end =
        VIRTIO_MMIO_BASE + (device_count + u64::from(balloon_base.is_some())) * VIRTIO_MMIO_STRIDE;

    for region in &ram_regions {
        vm.map_memory(*region)?;
        if reclaimable {
            vm.enable_reclaimable_ram(region.gpa(), region.size())?;
        }
    }
    boot::load_guest_with_trailer(
        vm,
        &layout,
        &params,
        &cmdline,
        setup_block,
        initrd_bytes,
        initrd_trailer,
    )?;
    vm.write_memory(layout.kernel, image.protected_mode_payload())?;
    // The guest now owns its copy of the boot payloads. Release the host
    // vectors so they do not stay resident for the whole VM lifetime.
    config.release_payload_buffers();

    let processors = vm.processor_count();
    let mut vcpu = vm.create_boot_cpu()?;
    vcpu.set_registers(&boot::entry_registers(&layout))?;

    let watchdog = match vcpu.run_handle() {
        Some(handle) => Some(Watchdog::spawn(handle)?),
        None => None,
    };
    let mut serial = BoundedBytes::new(SERIAL_LOG_CAPACITY);
    let mut events = EventLog::new(EVENT_CAPACITY);
    events.push(BootEvent::KernelParsed {
        version: kernel_version,
        payload_bytes: payload_len,
    });
    events.push(BootEvent::MemoryLayout {
        ram_size: config.ram_size,
        boot_params: layout.boot_params,
        kernel: layout.kernel,
        initrd: layout.initrd,
    });
    for index in 0..processors {
        events.push(BootEvent::VcpuReady { index });
    }

    let deadline = start + config.timeout;
    // Initially arm for the boot deadline only. Cancelling the
    // vCPU more often perturbs the guest's TSC-vs-PIT calibration, which was
    // measured to make boot fail.
    if let Some(watchdog) = &watchdog {
        watchdog.arm(deadline);
    }
    let trace_mode = std::env::var("REMU_TIMER_TRACE").ok();
    let trace_timer = trace_mode.is_some();
    let trace_live = trace_mode.as_deref() == Some("live");
    let mut trace_samples: Vec<(u128, String)> = Vec::new();
    let mut next_sample = Duration::ZERO;
    let mut iterations = 0u64;
    let mut canceled_exits = 0u64;
    let mut wake_timer = 0u64;
    let mut wake_other = 0u64;
    let mut exits_io = 0u64;
    let mut exits_eoi = 0u64;
    let mut exits_mmio = 0u64;
    let mut exits_halt = 0u64;
    let mut local_io_exits = 0u64;
    let mut local_mmio_exits = 0u64;
    let mut global_escalations = 0u64;
    // Bounded MMIO histogram collected only when REMU_TIMER_TRACE is set.
    let mut mmio_hist: std::collections::BTreeMap<(u64, u8), u64> =
        std::collections::BTreeMap::new();
    let mut mmio_hist_overflow = 0u64;
    // Iteration at which serial output was last produced (stall diagnostic).
    let mut last_serial_iter = 0u64;
    // Iteration at which an interrupt was last injected (stall diagnostic).
    let mut last_interrupt_iter = 0u64;
    // Iteration at which an MMIO access was last handled (stall diagnostic).
    let mut last_mmio_iter = 0u64;
    // Once host-initiated shutdown is first detected, we stay in the loop for
    // a bounded drain period so guest-initiated `sync`/flush requests can
    // reach virtio-blk and the host filesystem before resources are released.
    // As soon as the hook completes (Ok or Err), we exit immediately instead
    // of waiting out the full deadline.
    let mut draining = false;
    let mut drain_start = Instant::now();
    let mut drain_deadline = drain_start;
    let mut shutdown_rx: Option<std::sync::mpsc::Receiver<std::result::Result<(), String>>> = None;
    let mut shutdown_thread: Option<JoinHandle<()>> = None;
    let mut shutdown_status = ShutdownStatus::NotRequested;
    let result = 'boot: loop {
        iterations = iterations.saturating_add(1);
        let now = start.elapsed();
        if options.input.as_ref().is_some_and(|q| q.take_wake()) {
            let memory = VmMemory::new(&*vm, active_dma);
            platform.host_notify(input_base, &memory)?;
            platform.host_notify(input_base + VIRTIO_MMIO_STRIDE, &memory)?;
            platform.sync_interrupts();
        }
        if let Some((base, pending)) = &adb {
            if pending.load(Ordering::Acquire) && pending.swap(false, Ordering::AcqRel) {
                platform.host_notify(*base, &VmMemory::new(&*vm, active_dma))?;
                platform.sync_interrupts();
            }
        }
        if let Some((base, pending, _)) = &network {
            if pending.load(Ordering::Acquire) && pending.swap(false, Ordering::AcqRel) {
                platform.host_notify(*base, &VmMemory::new(&*vm, active_dma))?;
                platform.sync_interrupts();
            }
        }
        if let Some((base, handle, control)) = &sound {
            if control.take_wake() {
                platform.host_notify(*base, &VmMemory::new(&*vm, active_dma))?;
                platform.sync_interrupts();
            }
            if let Some(due) = handle.next_due() {
                if Instant::now() >= due {
                    platform.host_notify(*base, &VmMemory::new(&*vm, active_dma))?;
                    platform.sync_interrupts();
                }
            }
        }
        if let (Some(base), Some(handle)) = (console_base, &sensors_handle) {
            if handle.take_wake() {
                platform.host_notify(base, &VmMemory::new(&*vm, active_dma))?;
                platform.sync_interrupts();
            }
            if let Some(due) = handle.next_due() {
                if Instant::now() >= due {
                    platform.host_notify(base, &VmMemory::new(&*vm, active_dma))?;
                    platform.sync_interrupts();
                }
            }
        }
        #[cfg(feature = "gpu-lab")]
        if let Some(base) = gpu_lab_base {
            // Only poll deferred gfxstream fence completions when a fence is
            // actually pending, avoiding idle `host_notify` + `sync_interrupts` scans.
            if gpu_deferred_signal.load(Ordering::Acquire) && iterations.is_multiple_of(8) {
                platform.host_notify(base, &VmMemory::new(&*vm, active_dma))?;
                platform.sync_interrupts();
            }
        }
        if let Some(base) = balloon_base {
            // Request guest stats every 2s when automatic policy is enabled.
            if balloon_policy.is_some()
                && balloon_stats_last_poll.elapsed() >= Duration::from_secs(2)
            {
                balloon_stats_last_poll = Instant::now();
                balloon_stats_request.store(true, Ordering::Release);
                platform.host_notify(base, &VmMemory::new(&*vm, active_dma))?;
                platform.sync_interrupts();
                let snap = balloon_stats_sink.lock().ok().and_then(|g| *g);
                if snap.is_some_and(|s| Some(s.updated_at) != last_sample) {
                    last_sample = snap.map(|s| s.updated_at);
                    balloon_stats_updates = balloon_stats_updates.saturating_add(1);
                }
                if let Some(policy) = balloon_policy.as_mut() {
                    let decision = policy.decide(Instant::now(), snap.as_ref(), balloon_last_mib);
                    match decision {
                        remu_virtio::balloon::PolicyDecision::InflateTo(mib)
                        | remu_virtio::balloon::PolicyDecision::DeflateTo(mib) => {
                            balloon_last_mib = mib;
                            let target_pages = mib.saturating_mul(256);
                            balloon_target_signal.store(target_pages, Ordering::Release);
                            platform.host_notify(base, &VmMemory::new(&*vm, active_dma))?;
                            platform.sync_interrupts();
                            let avail_str = snap
                                .and_then(|s| s.available_mib())
                                .map_or_else(|| "none".to_owned(), |v| format!("{v}MiB"));
                            eprintln!(
                                "[balloon-auto] target_mib={mib} avail={avail_str} reclaimed_bytes={balloon_reclaimed_bytes} skipped_dma={balloon_skipped_dma}"
                            );
                        }
                        remu_virtio::balloon::PolicyDecision::Hold => {}
                    }
                }
            } else if let Some(ctrl_path) = options.balloon_control_file.as_ref() {
                if balloon_last_poll.elapsed() >= Duration::from_millis(250) {
                    balloon_last_poll = Instant::now();
                    let mut text = String::new();
                    use std::io::Read;
                    if std::fs::File::open(ctrl_path)
                        .and_then(|file| file.take(33).read_to_string(&mut text))
                        .is_ok()
                        && text.len() <= 32
                    {
                        if let Ok(mib) = text.trim().parse::<u32>() {
                            if mib != balloon_last_mib
                                && mib <= 256
                                && u64::from(mib) <= config.ram_size / (1024 * 1024)
                            {
                                balloon_last_mib = mib;
                                let target_pages = mib.saturating_mul(256);
                                balloon_target_signal.store(target_pages, Ordering::Release);
                                platform.host_notify(base, &VmMemory::new(&*vm, active_dma))?;
                                platform.sync_interrupts();
                                eprintln!(
                                    "[balloon] target_mib={mib} target_pages={target_pages} reclaimed_bytes={balloon_reclaimed_bytes} skipped_dma={balloon_skipped_dma}"
                                );
                            }
                        }
                    }
                }
            }
        }
        platform.advance(now);
        if trace_timer && now >= next_sample {
            if trace_live {
                eprintln!("[pit] ms={} {}", now.as_millis(), platform.timer_summary());
            } else if trace_samples.len() < 256 {
                trace_samples.push((now.as_millis(), platform.timer_summary()));
            }
            next_sample = now + Duration::from_millis(100);
        }
        let serial_before = serial.len();
        drain_serial(&mut platform, console, &mut serial);
        if serial.len() > serial_before {
            last_serial_iter = iterations;
        }
        if let Some(input) = input.as_deref_mut() {
            input.pump(&mut platform);
        }

        // Stall diagnostic: if the guest has made no forward progress (no
        // serial output, no interrupt, no MMIO access) for a large number of
        // iterations, record the gap. This helps diagnose intermittent boot
        // stalls near post-fs-data without hiding them behind retries.
        if iterations.is_multiple_of(1000)
            && iterations - last_serial_iter > 1000
            && iterations - last_interrupt_iter > 1000
            && iterations - last_mmio_iter > 1000
        {
            events.push_priority(BootEvent::Diagnostics {
                message: format!(
                    "stall watch at iteration {iterations}: serial silent for {} iters, interrupts silent for {} iters, MMIO silent for {} iters",
                    iterations - last_serial_iter,
                    iterations - last_interrupt_iter,
                    iterations - last_mmio_iter
                ),
            });
        }

        if stop_flag
            .as_deref()
            .is_some_and(|flag| flag.load(Ordering::Acquire))
        {
            if !draining {
                draining = true;
                drain_start = Instant::now();
                drain_deadline = drain_start + options.shutdown_deadline;
                if let Some(hook) = &options.shutdown {
                    let hook = Arc::clone(hook);
                    let (tx, rx) = std::sync::mpsc::sync_channel(1);
                    match std::thread::Builder::new()
                        .name("remu-shutdown".into())
                        .spawn(move || {
                            let _ = tx.send(hook());
                        }) {
                        Ok(handle) => {
                            shutdown_rx = Some(rx);
                            shutdown_thread = Some(handle);
                        }
                        Err(error) => {
                            shutdown_status = ShutdownStatus::Failed {
                                reason: format!("failed to spawn shutdown hook: {error}"),
                                elapsed_ms: 0,
                            };
                            break BootResult::Success;
                        }
                    }
                } else {
                    shutdown_status = ShutdownStatus::Skipped;
                    break BootResult::Success;
                }
            } else if let Some(rx) = &shutdown_rx {
                match rx.try_recv() {
                    Ok(Ok(())) => {
                        let elapsed_ms =
                            u64::try_from(drain_start.elapsed().as_millis()).unwrap_or(u64::MAX);
                        shutdown_status = ShutdownStatus::Synced { elapsed_ms };
                        events.push_priority(BootEvent::Diagnostics {
                            message: format!("shutdown sync succeeded in {elapsed_ms} ms"),
                        });
                        break BootResult::Success;
                    }
                    Ok(Err(reason)) => {
                        let elapsed_ms =
                            u64::try_from(drain_start.elapsed().as_millis()).unwrap_or(u64::MAX);
                        shutdown_status = ShutdownStatus::Failed {
                            reason: reason.clone(),
                            elapsed_ms,
                        };
                        events.push_priority(BootEvent::Diagnostics {
                            message: format!("shutdown sync failed in {elapsed_ms} ms: {reason}"),
                        });
                        break BootResult::Success;
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        let elapsed_ms =
                            u64::try_from(drain_start.elapsed().as_millis()).unwrap_or(u64::MAX);
                        shutdown_status = ShutdownStatus::Failed {
                            reason: "shutdown hook terminated without reporting status".to_owned(),
                            elapsed_ms,
                        };
                        events.push_priority(BootEvent::Diagnostics {
                            message: format!(
                                "shutdown hook disconnected after {elapsed_ms} ms (forced stop)"
                            ),
                        });
                        break BootResult::Success;
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        if Instant::now() >= drain_deadline {
                            let deadline_ms = u64::try_from(options.shutdown_deadline.as_millis())
                                .unwrap_or(u64::MAX);
                            shutdown_status = ShutdownStatus::TimedOut { deadline_ms };
                            events.push_priority(BootEvent::Diagnostics {
                                message: format!(
                                    "shutdown sync timed out after {deadline_ms} ms (forced stop)"
                                ),
                            });
                            break BootResult::Success;
                        }
                    }
                }
            }
        }
        if let Some(code) = platform.take_test_exit() {
            events.push(BootEvent::TestExit { code });
            break if code == 0 {
                BootResult::Success
            } else {
                BootResult::GuestExit(u32::from(code))
            };
        }
        if platform.take_reset_request() {
            events.push(BootEvent::ResetRequested);
            break BootResult::GuestFault("guest requested a platform reset".to_owned());
        }
        if Instant::now() >= deadline {
            let rip = read_register(&mut *vcpu, RegisterName::Rip)?;
            let rflags = read_register(&mut *vcpu, RegisterName::Rflags)?;
            match apic_snapshot(&mut *vcpu) {
                Ok(snapshot) => events.push_priority(BootEvent::Diagnostics { message: snapshot }),
                Err(error) => events.push_priority(BootEvent::Diagnostics {
                    message: format!("local APIC state unavailable: {error}"),
                }),
            }
            events.push_priority(BootEvent::Diagnostics {
                message: format!("iterations={iterations}"),
            });
            events.push_priority(BootEvent::Diagnostics {
                message: format!(
                    "stall watch: serial silent for {} iters, interrupts silent for {} iters, MMIO silent for {} iters",
                    iterations - last_serial_iter,
                    iterations - last_interrupt_iter,
                    iterations - last_mmio_iter
                ),
            });
            events.push_priority(BootEvent::Diagnostics {
                message: platform.diagnostics(),
            });
            events.push_priority(BootEvent::Timeout {
                elapsed_ms: u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX),
                rip,
                rflags,
            });
            break BootResult::Timeout { rip, rflags };
        }

        // A watchdog wake can make a PIT edge due. Deliver it before
        // re-entry, not one exit later. With all VPs parked each pin can
        // contribute at most once until a new edge or a guest EOI.
        if processors > 1 {
            while let Some(vector) = platform.inject_routed(processors, &mut *vcpu)? {
                events.push(BootEvent::InterruptInjected { vector });
                last_interrupt_iter = iterations;
            }
        }

        // Arm the watchdog for the next wakeup. A guest with interrupts
        // disabled cannot take a timer interrupt, so only the boot deadline
        // matters then: cancelling it more often perturbs the guest's
        // TSC-vs-PIT calibration loops, which run with IF=0.
        let rflags = read_register(&mut *vcpu, RegisterName::Rflags)?;
        let interrupts_enabled = rflags & 0x200 != 0;

        // Timer transitions are serviced even while the guest runs with
        // interrupts disabled, but only once a device interrupt is actually
        // routed: during TSC/PIT calibration no entry is unmasked, and extra
        // cancels would perturb the guest's timing measurements.
        let next_timer = platform
            .next_deadline(now)
            .filter(|_| interrupts_enabled || platform.expects_interrupts())
            .map(|duration| start + duration);
        let next_audio = sound.as_ref().and_then(|(_, handle, _)| handle.next_due());
        let next_sensor = sensors_handle.as_ref().and_then(|h| h.next_due());
        let next_timer = [next_timer, next_audio, next_sensor]
            .into_iter()
            .flatten()
            .min();
        if next_timer.is_some() {
            wake_timer = wake_timer.saturating_add(1);
        } else {
            wake_other = wake_other.saturating_add(1);
        }
        let timer_armed = next_timer.is_some();
        let wake = watchdog_wakeup(
            interrupts_enabled,
            Instant::now(),
            next_timer,
            deadline,
            MAX_SLICE,
        );
        if let Some(watchdog) = &watchdog {
            // Once the guest routes IRQs, bound cancellation latency even
            // when WHPX entered with IF clear and the guest enables it later.
            let wake = if processors > 1 || platform.expects_interrupts() {
                wake.min(Instant::now() + Duration::from_millis(100))
            } else {
                wake
            };
            watchdog.arm(wake);
        }
        // Linux rejects PIT calibration samples with large inter-read
        // jitter. With one VP and IF initially clear, service only the
        // channel-2 polling reads inline. Other exits, the armed wake or
        // a short time bound return us to normal device and stop handling.
        let (exit, exit_now) = if processors > 1 {
            // Selective SMP quiescence: keep unrelated peers running while
            // servicing strictly local, RAM-free IoPort exits (COM1 UART, POST
            // code 0x80, ACPI PM timer reads) and virtio-mmio interrupt status
            // / ack exits (`0x60` R, `0x64` W with `NoRamGuestMemory` and
            // `sync_interrupts()`). Always call `vcpu.try_quiesce()` before
            // returning to the global loop for QUEUE_NOTIFY, DMA, host_notify,
            // LAPIC snapshots, mapping changes, EOI, or shutdown.
            let mut local_batch = 0u32;
            const LOCAL_BATCH_MAX: u32 = 64;
            loop {
                let Some(next) = vcpu.run_selective()? else {
                    let exit = vcpu.run()?;
                    let exit_now = Instant::now().duration_since(start);
                    break (exit, exit_now);
                };
                let at = Instant::now();
                let exit_now = at.duration_since(start);
                if local_batch < LOCAL_BATCH_MAX
                    && at < deadline
                    && !stop_flag
                        .as_deref()
                        .is_some_and(|flag| flag.load(Ordering::Acquire))
                    && !platform.has_pending_timer_ticks()
                {
                    if let ExitReason::IoPort(ref io) = next {
                        if is_local_io_exit(io) {
                            handle_io(&mut platform, &mut *vcpu, io, exit_now)?;
                            local_io_exits = local_io_exits.saturating_add(1);
                            exits_io = exits_io.saturating_add(1);
                            local_batch += 1;
                            if platform.uart_irq_asserted() {
                                global_escalations = global_escalations.saturating_add(1);
                                vcpu.try_quiesce()?;
                                break (ExitReason::Canceled, exit_now);
                            }
                            continue;
                        }
                    } else if let ExitReason::MemoryAccess(ref memory) = next {
                        if is_local_mmio_exit(memory, virtio_mmio_end, &platform, &dma_registry) {
                            let emulated = vcpu.emulate_mmio(&mut platform, &NoRamGuestMemory)?;
                            if emulated {
                                if memory.access == MemoryAccessType::Write {
                                    platform.sync_interrupts();
                                }
                                if trace_timer {
                                    let kind = if memory.access == MemoryAccessType::Read {
                                        0u8
                                    } else {
                                        1u8
                                    };
                                    let key = (memory.gpa.raw(), kind);
                                    if let Some(count) = mmio_hist.get_mut(&key) {
                                        *count = count.saturating_add(1);
                                    } else if mmio_hist.len() < 256 {
                                        mmio_hist.insert(key, 1);
                                    } else {
                                        mmio_hist_overflow = mmio_hist_overflow.saturating_add(1);
                                    }
                                }
                                local_mmio_exits = local_mmio_exits.saturating_add(1);
                                exits_mmio = exits_mmio.saturating_add(1);
                                last_mmio_iter = iterations;
                                local_batch += 1;
                                continue;
                            }
                        }
                    }
                }
                if !matches!(next, ExitReason::Canceled) {
                    global_escalations = global_escalations.saturating_add(1);
                }
                vcpu.try_quiesce()?;
                break (next, exit_now);
            }
        } else {
            let poll_until = wake.min(start + now + SHORT_WAIT);
            loop {
                let exit = vcpu.run()?;
                let at = Instant::now();
                let exit_now = at.duration_since(start);
                if let ExitReason::IoPort(ref io) = exit {
                    if !interrupts_enabled
                        && at < poll_until
                        && matches!(io.port, 0x61 | 0x42)
                        && io.direction == IoDirection::In
                        && io.size == AccessSize::Byte
                    {
                        handle_io(&mut platform, &mut *vcpu, io, exit_now)?;
                        if Instant::now() >= poll_until {
                            continue 'boot;
                        }
                        continue;
                    }
                }
                break (exit, exit_now);
            }
        };
        if matches!(&exit, ExitReason::Canceled) {
            canceled_exits = canceled_exits.saturating_add(1);
            platform.record_wake(timer_armed);
        }
        match exit {
            ExitReason::IoPort(access) => {
                exits_io = exits_io.saturating_add(1);
                handle_io(&mut platform, &mut *vcpu, &access, exit_now)?;
            }
            ExitReason::ApicEoi(vector) => {
                exits_eoi = exits_eoi.saturating_add(1);
                platform.ioapic_eoi(vector);
            }
            // WHPX normally suspends HLT internally in xAPIC mode. Never
            // treat an individual AP halt as whole-machine shutdown.
            ExitReason::Halt if processors > 1 => {
                exits_halt = exits_halt.saturating_add(1);
            }
            ExitReason::Halt => {
                let rflags = read_register(&mut *vcpu, RegisterName::Rflags)?;
                events.push(BootEvent::GuestHalt);
                if rflags & 0x200 == 0 {
                    let rip = read_register(&mut *vcpu, RegisterName::Rip)?;
                    break BootResult::HaltedWithInterruptsDisabled { rip };
                }
                if platform.pending_interrupt().is_none()
                    && platform.pending_ioapic_interrupt().is_none()
                {
                    let now = start.elapsed();
                    let until = platform
                        .next_deadline(now)
                        .map(|duration| start + duration)
                        .unwrap_or_else(|| Instant::now() + MAX_SLICE)
                        .min(deadline);
                    let until = match sound.as_ref().and_then(|(_, handle, _)| handle.next_due()) {
                        Some(due) => until.min(due),
                        None => until,
                    };
                    let until = match sensors_handle.as_ref().and_then(|h| h.next_due()) {
                        Some(due) => until.min(due),
                        None => until,
                    };
                    let until = if stop_flag.is_some() {
                        until.min(Instant::now() + MAX_SLICE)
                    } else {
                        until
                    };
                    let sleep = until.saturating_duration_since(Instant::now());
                    if !sleep.is_zero() {
                        if options.input.is_some() || adb.is_some() || network.is_some() {
                            std::thread::park_timeout(sleep);
                        } else {
                            std::thread::sleep(sleep);
                        }
                    }
                }
            }
            ExitReason::InterruptWindow => {
                // No window is registered in the current design; the event is
                // reported for completeness if a backend produces one.
            }
            ExitReason::Canceled => {}
            ExitReason::MemoryAccess(memory) => {
                exits_mmio = exits_mmio.saturating_add(1);
                if trace_timer {
                    let kind = match memory.access {
                        MemoryAccessType::Read => 0u8,
                        MemoryAccessType::Write => 1u8,
                        MemoryAccessType::Execute => 2u8,
                    };
                    let key = (memory.gpa.raw(), kind);
                    if let Some(count) = mmio_hist.get_mut(&key) {
                        *count = count.saturating_add(1);
                    } else if mmio_hist.len() < 256 {
                        mmio_hist.insert(key, 1);
                    } else {
                        mmio_hist_overflow = mmio_hist_overflow.saturating_add(1);
                    }
                }
                let access_kind =
                    dma_registry.classify_fault(memory.gpa, platform.is_mmio(memory.gpa));
                if memory.access == MemoryAccessType::Execute
                    || access_kind != remu_core::SparseAccessKind::Mmio
                {
                    let reason = match access_kind {
                        remu_core::SparseAccessKind::ReclaimedRam => "is reclaimed guest RAM",
                        remu_core::SparseAccessKind::TransitionalRam => {
                            "is undergoing a memory reclamation transition"
                        }
                        _ => "is not backed by a device",
                    };
                    let details = format!(
                        "guest {} access at gpa {} (gva {:?}) {reason}; instruction {:?}",
                        memory.access, memory.gpa, memory.gva, memory.instruction
                    );
                    events.push(BootEvent::GuestFault {
                        details: details.clone(),
                    });
                    break BootResult::GuestFault(details);
                }
                let memory_adapter = VmMemory::new(&*vm, active_dma);
                let memory_view: &dyn GuestMemoryIo = &memory_adapter;
                if !vcpu.emulate_mmio(&mut platform, memory_view)? {
                    let details = format!(
                        "MMIO instruction at gpa {} could not be emulated; instruction {:?}",
                        memory.gpa, memory.instruction
                    );
                    events.push(BootEvent::GuestFault {
                        details: details.clone(),
                    });
                    break BootResult::GuestFault(details);
                }
                last_mmio_iter = iterations;
                if balloon_base.is_some() {
                    let pending = {
                        let mut q = balloon_ops
                            .lock()
                            .map_err(|_| Error::InvalidState("balloon queue poisoned".into()))?;
                        std::mem::take(&mut *q)
                    };
                    for (inflate, gpa, len) in pending {
                        balloon_ops_count = balloon_ops_count.saturating_add(1);
                        if len == 0 {
                            for (address, size) in dma_registry.holes()? {
                                vm.restore_pages(address, size, &dma_registry)?;
                            }
                            balloon_reclaimed_bytes = 0;
                            balloon_last_mib = 0;
                            balloon_target_signal.store(u32::MAX, Ordering::Release);
                            *balloon_stats_sink
                                .lock()
                                .map_err(|_| Error::InvalidState("stats poisoned".into()))? = None;
                        } else if inflate {
                            let base = GuestAddress::new(gpa);
                            if !dma_registry.is_pinned(base, len)? {
                                vm.reclaim_pages(base, len, &dma_registry)?;
                                balloon_reclaimed_bytes += len;
                            } else {
                                for off in (0..len).step_by(4096) {
                                    let pg = GuestAddress::new(gpa + off);
                                    if dma_registry.is_pinned(pg, 4096)? {
                                        balloon_skipped_dma += 1;
                                    } else {
                                        vm.reclaim_pages(pg, 4096, &dma_registry)?;
                                        balloon_reclaimed_bytes += 4096;
                                    }
                                }
                            }
                        } else {
                            // Restore every actually-reclaimed page before returning to guest.
                            let mut off = 0u64;
                            while off < len {
                                let pg = GuestAddress::new(gpa + off);
                                if dma_registry.is_reclaimed(pg, 4096) {
                                    vm.restore_pages(pg, 4096, &dma_registry)?;
                                    balloon_reclaimed_bytes =
                                        balloon_reclaimed_bytes.saturating_sub(4096);
                                }
                                off += 4096;
                            }
                        }
                    }
                }
            }
            ExitReason::Exception(exception) => {
                let details = format!(
                    "guest exception vector {:#04x} at rip {:#x} (error code {:?})",
                    exception.vector, exception.rip, exception.error_code
                );
                events.push(BootEvent::GuestFault {
                    details: details.clone(),
                });
                break BootResult::GuestFault(details);
            }
            ExitReason::UnrecoverableException => {
                let details = "guest hit an unrecoverable exception (triple fault)".to_owned();
                events.push(BootEvent::GuestFault {
                    details: details.clone(),
                });
                break BootResult::GuestFault(details);
            }
            ExitReason::UnsupportedFeature { code } => {
                let details = format!("guest used an unsupported feature ({code:#x})");
                events.push(BootEvent::GuestFault {
                    details: details.clone(),
                });
                break BootResult::GuestFault(details);
            }
            ExitReason::InvalidVpRegisterValue => {
                return Err(Error::VirtualCpu {
                    index: vcpu.index(),
                    details: "WHPX reported an invalid virtual processor register value".to_owned(),
                });
            }
            other => {
                let details = format!("unhandled VM exit on VP {}: {other}", vcpu.index());
                events.push(BootEvent::GuestFault {
                    details: details.clone(),
                });
                break BootResult::GuestFault(details);
            }
        }

        if processors == 1 {
            platform.advance(exit_now);
            if let Some(vector) = platform.inject_routed(1, &mut *vcpu)? {
                events.push(BootEvent::InterruptInjected { vector });
                last_interrupt_iter = iterations;
            }
        }
    };

    platform.retire_timer(processors, &mut *vcpu)?;
    let timer_diag = platform.timer_summary();
    if trace_timer {
        for (ms, summary) in &trace_samples {
            eprintln!("[pit] ms={ms} {summary}");
        }
        eprintln!(
            "[timer] vcpus={processors} elapsed_ms={} {timer_diag} iters={iterations} exits_io={exits_io} local_io={local_io_exits} local_mmio={local_mmio_exits} global_esc={global_escalations} exits_eoi={exits_eoi} exits_mmio={exits_mmio} exits_halt={exits_halt} canceled={canceled_exits} worker_canceled={} timer_wakes={wake_timer} other_wakes={wake_other}",
            start.elapsed().as_millis(),
            vcpu.worker_cancellations()
        );
        let smp = vcpu.smp_stats();
        if !smp.is_empty() {
            eprintln!("[smp] {smp}");
        }
        if !mmio_hist.is_empty() {
            let mut entries: Vec<_> = mmio_hist.into_iter().collect();
            entries.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
            let gpu_base = config
                .gpu
                .then(|| VIRTIO_MMIO_BASE + config.disks.len() as u64 * VIRTIO_MMIO_STRIDE);
            let classify = |gpa: u64| -> String {
                if (0xFEC0_0000..0xFEC0_1000).contains(&gpa) {
                    return format!("ioapic+{:#x}", gpa - 0xFEC0_0000);
                }
                if (VIRTIO_MMIO_BASE..VIRTIO_MMIO_BASE + 16 * VIRTIO_MMIO_STRIDE).contains(&gpa) {
                    let slot = (gpa - VIRTIO_MMIO_BASE) / VIRTIO_MMIO_STRIDE;
                    let off = (gpa - VIRTIO_MMIO_BASE) % VIRTIO_MMIO_STRIDE;
                    let tag = if (slot as usize) < config.disks.len() {
                        format!("blk{slot}")
                    } else if gpu_base == Some(VIRTIO_MMIO_BASE + slot * VIRTIO_MMIO_STRIDE) {
                        "gpu".to_owned()
                    } else if console_base == Some(VIRTIO_MMIO_BASE + slot * VIRTIO_MMIO_STRIDE) {
                        "console".to_owned()
                    } else {
                        format!("mmio{slot}")
                    };
                    return format!("{tag}+{off:#x}");
                }
                format!("{gpa:#x}")
            };
            eprintln!(
                "[mmio-top] distinct={} overflow={mmio_hist_overflow}",
                entries.len()
            );
            for ((gpa, kind), count) in entries.into_iter().take(25) {
                let rw = match kind {
                    0 => "R",
                    1 => "W",
                    _ => "X",
                };
                eprintln!("[mmio] {rw} {} ({gpa:#x}) count={count}", classify(gpa));
            }
        }
    }
    events.push(BootEvent::Diagnostics {
        message: timer_diag,
    });
    events.push(BootEvent::Diagnostics {
        message: format!(
            "iterations={iterations} canceled={canceled_exits} timer_wakes={wake_timer} other_wakes={wake_other} draining={draining} serial_silent_for={} iters interrupt_silent_for={} iters mmio_silent_for={} iters",
            iterations - last_serial_iter,
            iterations - last_interrupt_iter,
            iterations - last_mmio_iter
        ),
    });
    drain_serial(&mut platform, console, &mut serial);
    let mut console_diag = None;
    if config.gpu || config.console_ports > 0 {
        for message in platform.mmio_diagnostics() {
            if message.contains(" | console ") {
                console_diag = Some(message.clone());
            }
            events.push(BootEvent::Diagnostics { message });
        }
    }
    let gpu = gpu_handle.map(|handle| {
        let stats = gpu_stats
            .map(|handle| handle.snapshot())
            .unwrap_or_default();
        #[cfg(feature = "gpu-lab")]
        let capabilities = if gpu_lab_base.is_some() {
            remu_gpu::BackendCapabilities::live_gfxstream()
        } else {
            config.gpu_backend.capabilities()
        };
        #[cfg(not(feature = "gpu-lab"))]
        let capabilities = config.gpu_backend.capabilities();
        let outcome = GpuOutcome {
            backend: config.gpu_backend,
            capabilities,
            stats,
            panel: handle.panel(),
            scanout: handle.scanout(),
            flushes: handle.flushes(),
            pixels_flushed: handle.pixels_flushed(),
            last_pixel: handle.last_pixel(),
            pixels: handle.framebuffer(),
        };
        events.push(BootEvent::Diagnostics {
            message: format!(
                "gpu {} panel={}x{} connected={} scanout_resource={} scanout_rect={}x{}+{}+{} enabled={} flushes={} pixels={} last_pixel={:#010x} commands={} transfers={} transfer_bytes={} transfer_us={} flush_cmds={} flush_pixels={} flush_us={} presents={} present_us={}",
                outcome.capabilities.summary(),
                outcome.panel.width,
                outcome.panel.height,
                outcome.panel.connected,
                outcome.scanout.resource_id,
                outcome.scanout.rect.width,
                outcome.scanout.rect.height,
                outcome.scanout.rect.x,
                outcome.scanout.rect.y,
                outcome.scanout.enabled,
                outcome.flushes,
                outcome.pixels_flushed,
                outcome.last_pixel,
                outcome.stats.commands,
                outcome.stats.transfers,
                outcome.stats.transfer_bytes,
                outcome.stats.transfer_nanos / 1_000,
                outcome.stats.flushes,
                outcome.stats.flush_pixels,
                outcome.stats.flush_nanos / 1_000,
                outcome.stats.presents,
                outcome.stats.present_nanos / 1_000
            ),
        });
        outcome
    });
    // Ordered fallible teardown: stop new execution via quiescence barrier,
    // join completed shutdown hook, stop network worker, drop watchdog, then
    // drop vCPU owners (which join SMP worker threads) before VM shutdown.
    if balloon_base.is_some() {
        eprintln!(
            "[balloon] summary ops={balloon_ops_count} reclaimed_bytes={balloon_reclaimed_bytes} skipped_dma={balloon_skipped_dma} reclaimed_spans={} stats_updates={balloon_stats_updates}",
            dma_registry.reclaimed_span_count()
        );
    }
    let quiesce_result = vcpu.try_quiesce();
    if let Some(handle) = shutdown_thread {
        // Only join synchronously when the hook already finished; if it timed
        // out we must not block teardown indefinitely.
        if !matches!(shutdown_status, ShutdownStatus::TimedOut { .. }) {
            let _ = handle.join();
        }
    }
    let network_status = network.map(|(_, _, backend)| {
        let handle = backend.handle();
        backend.shutdown();
        handle.status()
    });
    drop(watchdog);
    drop(vcpu);
    quiesce_result?;

    let serial_truncated = serial.truncated;
    Ok(BootOutcome {
        result,
        elapsed: start.elapsed(),
        serial: serial.into_vec(),
        serial_truncated,
        events: events.events,
        dropped_events: events.dropped,
        unhandled_ports: platform.unhandled_ports(),
        post_code: platform.post_code(),
        cleanup: CleanupStatus::NotAttempted,
        shutdown: shutdown_status,
        gpu,
        console: console_diag,
        network: network_status,
        sound: sound.map(|(_, h, _)| h.snapshot()),
    })
}

/// Zero-sized guest-memory guard used by selective local MMIO exits.
///
/// `INTERRUPT_STATUS` (0x60) and `INTERRUPT_ACK` (0x64) never access guest RAM
/// or DMA; returning an error here guarantees that invariant at runtime.
struct NoRamGuestMemory;

impl GuestMemoryIo for NoRamGuestMemory {
    fn read_guest(&self, _address: GuestAddress, _buffer: &mut [u8]) -> Result<()> {
        Err(Error::InvalidState(
            "local MMIO exit attempted guest RAM read".to_owned(),
        ))
    }

    fn write_guest(&self, _address: GuestAddress, _data: &[u8]) -> Result<()> {
        Err(Error::InvalidState(
            "local MMIO exit attempted guest RAM write".to_owned(),
        ))
    }
}

/// Explicit allowlist of strictly local, RAM-free virtio-mmio register exits
/// that may be serviced while peer SMP workers remain running inside
/// `WHvRunVirtualProcessor`.
///
/// Only `INTERRUPT_STATUS` (`0x60` read) and `INTERRUPT_ACK` (`0x64` write) on
/// registered virtio-mmio windows qualify. Every other MMIO access (including
/// `QUEUE_NOTIFY`, device setup, reset, `SHM_*`, config space, and IOAPIC)
/// escalates to the full global quiesce barrier.
fn is_local_mmio_exit(
    memory: &remu_core::exit::MemoryAccess,
    virtio_mmio_end: u64,
    platform: &Platform,
    dma_registry: &remu_core::DmaRegistry,
) -> bool {
    if memory.access == MemoryAccessType::Execute {
        return false;
    }
    let gpa = memory.gpa.raw();
    if !(VIRTIO_MMIO_BASE..virtio_mmio_end).contains(&gpa) {
        return false;
    }
    let offset = (gpa - VIRTIO_MMIO_BASE) % VIRTIO_MMIO_STRIDE;
    let allowed = matches!(
        (memory.access, offset),
        (MemoryAccessType::Read, 0x60) | (MemoryAccessType::Write, 0x64)
    );
    allowed
        && dma_registry.classify_fault(memory.gpa, platform.is_mmio(memory.gpa))
            == remu_core::SparseAccessKind::Mmio
}

/// Explicit allowlist of strictly local, RAM-free I/O port exits that may be
/// serviced while peer SMP workers remain running inside `WHvRunVirtualProcessor`.
fn is_local_io_exit(access: &IoPortAccess) -> bool {
    if access.string_op || access.rep_prefix {
        return false;
    }
    match (access.direction, access.port, access.size) {
        // COM1 16550 UART byte reads/writes (pure host ring/regs, never guest RAM).
        (_, 0x03F8..=0x03FF, AccessSize::Byte) => true,
        // POST code register (write-only byte latch).
        (IoDirection::Out, 0x0080, AccessSize::Byte) => true,
        // ACPI PM timer read (pure monotonic timestamp; never Qword).
        (IoDirection::In, 0x0608..=0x060B, size) if size != AccessSize::Qword => true,
        _ => false,
    }
}

fn handle_io(
    platform: &mut Platform,
    vcpu: &mut dyn VirtualCpu,
    access: &IoPortAccess,
    now: Duration,
) -> Result<()> {
    if access.string_op || access.rep_prefix {
        return Err(Error::unexpected_exit(format!(
            "string I/O is not supported yet (port {:#x}, {})",
            access.port, access.direction
        )));
    }
    let length = access.effective_instruction_length().ok_or_else(|| {
        Error::unexpected_exit(format!(
            "cannot decode I/O instruction bytes {:02x?}",
            access.instruction.as_slice()
        ))
    })?;
    let rip = access
        .rip
        .checked_add(u64::from(length))
        .ok_or_else(|| Error::unexpected_exit("I/O instruction pointer overflow"))?;

    match access.direction {
        IoDirection::In => {
            let PortRead { value, .. } = platform.read(access.port, access.size, now)?;
            vcpu.set_registers(&[
                RegisterAssignment::scalar64(RegisterName::Rax, value),
                RegisterAssignment::scalar64(RegisterName::Rip, rip),
            ])?;
        }
        IoDirection::Out => {
            platform.write(access.port, access.size, mask(access.rax, access.size), now)?;
            vcpu.set_registers(&[RegisterAssignment::scalar64(RegisterName::Rip, rip)])?;
        }
    }
    Ok(())
}

fn drain_serial(platform: &mut Platform, console: &mut dyn ConsoleSink, serial: &mut BoundedBytes) {
    let output = platform.take_serial_output();
    if !output.is_empty() {
        console.write(&output);
        serial.append(&output);
    }
}

/// Decides when the watchdog should cancel the running vCPU.
///
/// A routed timer transition is always serviced, even with interrupts
/// disabled: the guest may enable them mid-run and then spin waiting for the
/// tick, and the emulated timer only advances when the host regains control.
/// An interrupt-disabled guest without a routed timer (TSC/PIT calibration) is
/// only woken at the boot deadline, because cancelling it more often creates
/// TSC-delta outliers that break its calibration. An interruptible guest is
/// woken for the next timer transition, the boot deadline, or a bounded slice,
/// whichever comes first.
fn watchdog_wakeup(
    interrupts_enabled: bool,
    now: Instant,
    next_timer: Option<Instant>,
    deadline: Instant,
    max_slice: Duration,
) -> Instant {
    match next_timer {
        Some(timer) if !interrupts_enabled => timer.min(deadline),
        Some(timer) => timer.min(deadline).min(now + max_slice),
        None if !interrupts_enabled => deadline,
        None => deadline.min(now + max_slice),
    }
}

fn read_register(vcpu: &mut dyn VirtualCpu, name: RegisterName) -> Result<u64> {
    let values = vcpu.get_registers(&[name])?;
    values
        .first()
        .and_then(|value| value.as_scalar64())
        .ok_or_else(|| Error::VirtualCpu {
            index: vcpu.index(),
            details: format!("register {name} did not return a 64-bit value"),
        })
}

/// Captures the local-APIC state for failure diagnostics.
fn apic_snapshot(vcpu: &mut dyn VirtualCpu) -> Result<String> {
    use std::fmt::Write;

    use RegisterName::*;

    let names = [
        ApicBase,
        ApicTpr,
        ApicIsr0,
        ApicIsr1,
        ApicIsr2,
        ApicIsr3,
        ApicIsr4,
        ApicIsr5,
        ApicIsr6,
        ApicIsr7,
        ApicIrr0,
        ApicIrr1,
        ApicIrr2,
        ApicIrr3,
        ApicIrr4,
        ApicIrr5,
        ApicIrr6,
        ApicIrr7,
        ApicInitCount,
        ApicCurrentCount,
        ApicDivide,
    ];
    let values = vcpu.get_registers(&names)?;
    let mut text = String::from("local APIC:");
    for (name, value) in names.iter().zip(&values) {
        if let Some(value) = value.as_scalar64() {
            let _ = write!(text, " {}={value:#x}", name.mnemonic());
        }
    }
    Ok(text)
}

/// Adapter that exposes a virtual machine as guest physical memory.
///
/// When `dma` is `Some`, durable pin requests are enforced by the machine's
/// [`remu_core::DmaRegistry`] and fail closed on conflict or capacity exhaustion.
/// When `dma` is `None` (default dense RAM), pinning is a zero-cost `Ok(None)`.
struct VmMemory<'a> {
    vm: &'a dyn VirtualMachine,
    dma: Option<&'a remu_core::DmaRegistry>,
}

impl<'a> VmMemory<'a> {
    fn new(vm: &'a dyn VirtualMachine, dma: Option<&'a remu_core::DmaRegistry>) -> Self {
        Self { vm, dma }
    }
}

impl GuestMemoryIo for VmMemory<'_> {
    fn read_guest(&self, gpa: GuestAddress, buffer: &mut [u8]) -> Result<()> {
        self.vm.read_memory(gpa, buffer)
    }

    fn write_guest(&self, gpa: GuestAddress, buffer: &[u8]) -> Result<()> {
        self.vm.write_memory(gpa, buffer)
    }

    fn pin_guest(&self, gpa: GuestAddress, len: usize) -> Result<Option<remu_core::DmaPin>> {
        match self.dma {
            Some(registry) => registry.pin(gpa, len).map(Some),
            None => Ok(None),
        }
    }
}

fn mask(value: u64, size: AccessSize) -> u64 {
    match size {
        AccessSize::Byte => value & 0xFF,
        AccessSize::Word => value & 0xFFFF,
        AccessSize::Dword => value & 0xFFFF_FFFF,
        AccessSize::Qword => value,
    }
}

/// Highest legal initrd address from the setup header (`0x22C`, 32-bit).
fn initrd_addr_max(image: &BzImage<'_>) -> u32 {
    const HEADER_OFFSET: usize = 0x22C - 0x1F1;
    image
        .setup_header()
        .get(HEADER_OFFSET..HEADER_OFFSET + 4)
        .and_then(|bytes| <[u8; 4]>::try_from(bytes).ok())
        .map(u32::from_le_bytes)
        .unwrap_or(0x37FF_FFFF)
}

/// Fixed-capacity byte log.
struct BoundedBytes {
    data: Vec<u8>,
    capacity: usize,
    truncated: bool,
}

impl BoundedBytes {
    fn new(capacity: usize) -> Self {
        Self {
            data: Vec::new(),
            capacity,
            truncated: false,
        }
    }

    fn append(&mut self, bytes: &[u8]) {
        let remaining = self.capacity.saturating_sub(self.data.len());
        if bytes.len() > remaining {
            self.truncated = true;
        }
        let take = bytes.len().min(remaining);
        self.data.extend_from_slice(&bytes[..take]);
    }

    fn into_vec(self) -> Vec<u8> {
        self.data
    }

    /// Number of bytes currently stored.
    fn len(&self) -> usize {
        self.data.len()
    }
}

/// Fixed-capacity event log.
struct EventLog {
    events: Vec<BootEvent>,
    capacity: usize,
    dropped: u32,
}

impl EventLog {
    fn new(capacity: usize) -> Self {
        Self {
            events: Vec::new(),
            capacity,
            dropped: 0,
        }
    }

    fn push(&mut self, event: BootEvent) {
        if self.events.len() < self.capacity {
            self.events.push(event);
        } else {
            self.dropped = self.dropped.saturating_add(1);
        }
    }

    /// Always records critical events (diagnostics, timeouts) even if noisy
    /// interrupt-injection events already filled the ring.
    fn push_priority(&mut self, event: BootEvent) {
        if self.events.len() >= self.capacity {
            if let Some(pos) = self
                .events
                .iter()
                .position(|existing| matches!(existing, BootEvent::InterruptInjected { .. }))
            {
                self.events.remove(pos);
            } else {
                self.events.remove(0);
            }
            self.dropped = self.dropped.saturating_add(1);
        }
        self.events.push(event);
    }
}

/// One helper thread that cancels a blocking vCPU run when its deadline expires.
struct Watchdog {
    shared: Arc<WatchdogShared>,
    thread: Option<JoinHandle<()>>,
}

struct WatchdogShared {
    state: Mutex<WatchdogState>,
    changed: Condvar,
}

#[derive(Default)]
struct WatchdogState {
    deadline: Option<Instant>,
    stop: bool,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn wait<'a, T>(condvar: &Condvar, guard: MutexGuard<'a, T>) -> MutexGuard<'a, T> {
    condvar
        .wait(guard)
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn wait_timeout<'a, T>(
    condvar: &Condvar,
    guard: MutexGuard<'a, T>,
    timeout: Duration,
) -> MutexGuard<'a, T> {
    condvar
        .wait_timeout(guard, timeout)
        .map(|(guard, _)| guard)
        .unwrap_or_else(|poisoned| poisoned.into_inner().0)
}

impl Watchdog {
    fn spawn(handle: Box<dyn RunHandle>) -> Result<Self> {
        let shared = Arc::new(WatchdogShared {
            state: Mutex::new(WatchdogState::default()),
            changed: Condvar::new(),
        });
        let thread_shared = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("remu-watchdog".to_owned())
            .spawn(move || watchdog_loop(&thread_shared, handle))
            .map_err(|error| Error::Backend {
                backend: "machine",
                details: format!("failed to spawn the watchdog thread: {error}"),
            })?;
        Ok(Self {
            shared,
            thread: Some(thread),
        })
    }

    fn arm(&self, deadline: Instant) {
        let mut state = lock(&self.shared.state);
        // A later deadline is observed when the existing wait ends. Waking
        // the thread for every IN/OUT perturbs PIT calibration.
        let earlier = state.deadline.is_none_or(|previous| deadline < previous);
        state.deadline = Some(deadline);
        if earlier {
            self.shared.changed.notify_one();
        }
    }
}

impl Drop for Watchdog {
    fn drop(&mut self) {
        {
            let mut state = lock(&self.shared.state);
            state.stop = true;
            state.deadline = None;
            self.shared.changed.notify_all();
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn watchdog_loop(shared: &WatchdogShared, handle: Box<dyn RunHandle>) {
    let mut state = lock(&shared.state);
    loop {
        if state.stop {
            return;
        }
        match state.deadline {
            None => state = wait(&shared.changed, state),
            Some(deadline) => {
                let now = Instant::now();
                if now >= deadline {
                    // A cancellation just before run() can miss the blocking call.
                    // Retry only if the VM has not rearmed us in the meantime.
                    state.deadline = Some(now + Duration::from_millis(100));
                    drop(state);
                    let _ = handle.cancel();
                    state = lock(&shared.state);
                } else if deadline - now <= SHORT_WAIT {
                    // Windows condvar timeouts can round a 4 ms PIT wake to
                    // ~16 ms. Rust's short sleep uses a high resolution timer.
                    // Recheck stop and the current deadline before any kick.
                    drop(state);
                    std::thread::sleep(deadline - now);
                    state = lock(&shared.state);
                } else {
                    state = wait_timeout(&shared.changed, state, deadline - now);
                }
            }
        }
    }
}

/// Host-controlled motion sensor state exposed via Cuttlefish `sensors_hal_proxy`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SensorState {
    /// Linear acceleration including gravity in m/s² (`[x, y, z]`).
    pub accel: [f32; 3],
    /// Angular velocity in rad/s (`[x, y, z]`).
    pub gyro: [f32; 3],
    /// Ambient magnetic field in µT (`[x, y, z]`).
    pub mag: [f32; 3],
}

impl Default for SensorState {
    fn default() -> Self {
        Self {
            accel: [0.0, 9.806_65, 0.0],
            gyro: [0.0, 0.0, 0.0],
            mag: [0.0, 40.0, 0.0],
        }
    }
}

impl SensorState {
    /// Parses a comma-separated `x,y,z` vector and rejects non-finite values.
    pub fn parse_vec3(spec: &str) -> Result<[f32; 3]> {
        let parts: Vec<&str> = spec.split(',').map(str::trim).collect();
        if parts.len() != 3 {
            return Err(Error::invalid_config(format!(
                "expected x,y,z sensor vector, got `{spec}`"
            )));
        }
        let mut out = [0.0f32; 3];
        for (i, part) in parts.iter().enumerate() {
            let v = part.parse::<f32>().map_err(|_| {
                Error::invalid_config(format!("invalid float `{part}` in sensor vector"))
            })?;
            if !v.is_finite() {
                return Err(Error::invalid_config("sensor value must be finite"));
            }
            out[i] = v;
        }
        Ok(out)
    }

    /// Rejects non-finite accelerometer, gyroscope or magnetic-field values.
    pub fn validate(&self) -> Result<()> {
        if self
            .accel
            .iter()
            .chain(self.gyro.iter())
            .chain(self.mag.iter())
            .any(|v| !v.is_finite())
        {
            return Err(Error::invalid_config(
                "sensor values must be finite numbers",
            ));
        }
        Ok(())
    }
}

/// Cloneable live control handle for the emulated motion sensors.
///
/// The Cuttlefish sensors backend reads [`SensorState`] from this handle when
/// the guest enables accelerometer, gyroscope or magnetic-field subscriptions.
/// Updating the state wakes the VM device so subscribed guests receive a fresh
/// event promptly; the handle also exposes the cumulative emitted frame count
/// for status displays and tests.
#[derive(Clone, Debug)]
pub struct SensorsHandle {
    epoch: Instant,
    next_due_ns: Arc<std::sync::atomic::AtomicU64>,
    emitted: Arc<std::sync::atomic::AtomicU64>,
    state: Arc<Mutex<SensorState>>,
    wake: Arc<AtomicBool>,
    emit_now: Arc<AtomicBool>,
}

impl Default for SensorsHandle {
    fn default() -> Self {
        Self {
            epoch: Instant::now(),
            next_due_ns: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            emitted: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            state: Arc::new(Mutex::new(SensorState::default())),
            wake: Arc::new(AtomicBool::new(false)),
            emit_now: Arc::new(AtomicBool::new(false)),
        }
    }
}

impl SensorsHandle {
    /// Creates a handle initialised with the given sensor values.
    pub fn with_state(state: SensorState) -> Result<Self> {
        state.validate()?;
        let handle = Self::default();
        *handle.state.lock().unwrap_or_else(|p| p.into_inner()) = state;
        Ok(handle)
    }

    /// Returns a copy of the current sensor values.
    pub fn state(&self) -> SensorState {
        *self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Replaces the sensor values after validating that all components are
    /// finite, then wakes the VM device.
    pub fn set_state(&self, state: SensorState) -> Result<()> {
        state.validate()?;
        *self.state.lock().unwrap_or_else(|p| p.into_inner()) = state;
        self.poke();
        Ok(())
    }

    /// Restores the default portrait gravity and magnetic-field values.
    pub fn reset(&self) -> Result<()> {
        self.set_state(SensorState::default())
    }

    /// Requests an immediate sensor emission and VM wakeup.
    pub fn poke(&self) {
        self.emit_now.store(true, Ordering::Release);
        self.wake.store(true, Ordering::Release);
    }

    /// Returns the number of sensor frames emitted to the guest so far.
    pub fn emitted(&self) -> u64 {
        self.emitted.load(Ordering::Relaxed)
    }

    /// Returns the next subscription-driven sensor event deadline, if any.
    pub fn next_due(&self) -> Option<Instant> {
        let ns = self.next_due_ns.load(Ordering::Relaxed);
        if ns == 0 {
            None
        } else {
            Some(self.epoch + Duration::from_nanos(ns))
        }
    }

    fn set_next_due(&self, due: Option<Instant>) {
        let ns = match due {
            Some(t) => t
                .saturating_duration_since(self.epoch)
                .as_nanos()
                .min(u64::MAX as u128) as u64,
            None => 0,
        };
        let encoded = if due.is_some() && ns == 0 { 1 } else { ns };
        self.next_due_ns.store(encoded, Ordering::Relaxed);
    }

    fn inc_emitted(&self) {
        self.emitted.fetch_add(1, Ordering::Relaxed);
    }

    fn take_wake(&self) -> bool {
        self.wake.swap(false, Ordering::AcqRel)
    }

    fn take_emit_now(&self) -> bool {
        self.emit_now.swap(false, Ordering::AcqRel)
    }
}

/// Cuttlefish multiport virtio-console backend.
///
/// Speaks the legitimate Cuttlefish `sensors_hal_proxy` `RawMessage` control
/// protocol on `/dev/hvc18` (answering `"list-sensors"` with `kUpdateHal` and
/// advertising the core motion sensors: accelerometer, gyroscope, magnetic
/// field = mask `7`), tracks guest `set-delay:<ms>` / `set:<name>:0|1` /
/// `time:<ns>` commands, and emits periodic `RawMessage` sensor event frames
/// with monotonic timestamps only while at least one sensor is subscribed.
#[derive(Debug, Default)]
struct CuttlefishConsoleBackend {
    opened: Vec<u32>,
    tx_log: Vec<(u32, Vec<u8>)>,
    hvc2_bytes: u64,
    sensors_ctrl_buf: Vec<u8>,
    sensors_list_replies: u32,
    sensors_delay_ms: u32,
    sensors_active_mask: u32,
    sensors_guest_time_ns: u64,
    sensors_last_ts_ns: u64,
    sensors_next_due: Option<Instant>,
    sensors_data_queue: std::collections::VecDeque<Vec<u8>>,
    sensors_handle: SensorsHandle,
}

impl CuttlefishConsoleBackend {
    const OEMLOCK_PORT: u32 = 10;
    const SENSORS_CTRL_PORT: u32 = 18;
    const SENSORS_DATA_PORT: u32 = 19;
    const SENSORS_CMD_UPDATE_HAL: u32 = 2;
    const MAX_SENSORS_BUF: usize = 4096;
    const MAX_SENSORS_DATA_QUEUE: usize = 16;
    /// Bitmask enabling Accelerometer (0), Gyroscope (1), and Magnetic field (2).
    const SENSORS_ENABLED_MASK: u32 = 0b111;

    fn new(sensors_handle: SensorsHandle) -> Self {
        Self {
            sensors_handle,
            ..Self::default()
        }
    }

    fn schedule_next_sensor_emit(&mut self, now: Instant) {
        let due = if self.sensors_active_mask != 0 {
            let delay = Duration::from_millis(u64::from(self.sensors_delay_ms.max(10)));
            Some(now + delay)
        } else {
            None
        };
        self.sensors_next_due = due;
        self.sensors_handle.set_next_due(due);
    }

    fn next_monotonic_ts(&mut self, guest_ns: u64) -> u64 {
        let candidate = guest_ns.max(self.sensors_guest_time_ns);
        let ts = if candidate > self.sensors_last_ts_ns {
            candidate
        } else {
            self.sensors_last_ts_ns
                .saturating_add(u64::from(self.sensors_delay_ms.max(10)).saturating_mul(1_000_000))
        };
        self.sensors_last_ts_ns = ts;
        ts
    }

    fn wrap_sensor_msg(payload: &str) -> Vec<u8> {
        let bytes = payload.as_bytes();
        let mut frame = Vec::with_capacity(8 + bytes.len());
        // Sensor data messages use RawMessage command word 0 (request, not response).
        let word0 = Self::SENSORS_CMD_UPDATE_HAL;
        frame.extend_from_slice(&word0.to_le_bytes());
        frame.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        frame.extend_from_slice(bytes);
        frame
    }

    fn enqueue_sensor_events(&mut self, guest_ns: u64) {
        if self.sensors_active_mask == 0 {
            return;
        }
        // Keep queue strictly bounded even if the guest stops draining hvc19.
        if self.sensors_data_queue.len() >= Self::MAX_SENSORS_DATA_QUEUE {
            return;
        }
        let st = self.sensors_handle.state();
        let mut pushed = false;
        if self.sensors_active_mask & (1 << 0) != 0 {
            let msg = format!(
                "acceleration:{:.4}:{:.4}:{:.4}\n",
                st.accel[0], st.accel[1], st.accel[2]
            );
            self.sensors_data_queue
                .push_back(Self::wrap_sensor_msg(&msg));
            pushed = true;
        }
        if self.sensors_active_mask & (1 << 1) != 0 {
            let msg = format!(
                "gyroscope:{:.4}:{:.4}:{:.4}\n",
                st.gyro[0], st.gyro[1], st.gyro[2]
            );
            self.sensors_data_queue
                .push_back(Self::wrap_sensor_msg(&msg));
            pushed = true;
        }
        if self.sensors_active_mask & (1 << 2) != 0 {
            let msg = format!(
                "magnetic:{:.4}:{:.4}:{:.4}\n",
                st.mag[0], st.mag[1], st.mag[2]
            );
            self.sensors_data_queue
                .push_back(Self::wrap_sensor_msg(&msg));
            pushed = true;
        }
        if pushed {
            let ts = self.next_monotonic_ts(guest_ns);
            self.sensors_data_queue
                .push_back(Self::wrap_sensor_msg(&format!("sync:{ts}\n")));
            self.sensors_handle.inc_emitted();
        }
    }

    fn handle_sensors_ctrl(&mut self, data: &[u8], out: &mut Vec<u8>) {
        let available = Self::MAX_SENSORS_BUF.saturating_sub(self.sensors_ctrl_buf.len());
        let take = data.len().min(available);
        self.sensors_ctrl_buf.extend_from_slice(&data[..take]);

        while self.sensors_ctrl_buf.len() >= 8 {
            let word0 = u32::from_le_bytes([
                self.sensors_ctrl_buf[0],
                self.sensors_ctrl_buf[1],
                self.sensors_ctrl_buf[2],
                self.sensors_ctrl_buf[3],
            ]);
            let payload_len = u32::from_le_bytes([
                self.sensors_ctrl_buf[4],
                self.sensors_ctrl_buf[5],
                self.sensors_ctrl_buf[6],
                self.sensors_ctrl_buf[7],
            ]) as usize;
            if payload_len > Self::MAX_SENSORS_BUF - 8 {
                self.sensors_ctrl_buf.clear();
                return;
            }
            let frame_len = 8 + payload_len;
            if self.sensors_ctrl_buf.len() < frame_len {
                return;
            }
            let is_response = (word0 >> 31) != 0;
            let payload = &self.sensors_ctrl_buf[8..frame_len];
            if !is_response && payload.starts_with(b"list-sensors") {
                let msg = format!("{}\n", Self::SENSORS_ENABLED_MASK);
                let resp_word0 = Self::SENSORS_CMD_UPDATE_HAL | (1 << 31);
                out.extend_from_slice(&resp_word0.to_le_bytes());
                out.extend_from_slice(&(msg.len() as u32).to_le_bytes());
                out.extend_from_slice(msg.as_bytes());
                self.sensors_list_replies = self.sensors_list_replies.saturating_add(1);
            } else if !is_response && payload.starts_with(b"set-delay:") {
                if let Ok(s) = std::str::from_utf8(&payload[10..]) {
                    if let Ok(ms) = s.trim().parse::<u32>() {
                        self.sensors_delay_ms = ms.clamp(10, 10_000);
                    }
                }
            } else if !is_response && payload.starts_with(b"time:") {
                if let Ok(s) = std::str::from_utf8(&payload[5..]) {
                    if let Ok(ns) = s.trim().parse::<u64>() {
                        self.sensors_guest_time_ns = ns;
                    }
                }
            } else if !is_response && payload.starts_with(b"set:") {
                if let Ok(s) = std::str::from_utf8(&payload[4..]) {
                    let s = s.trim();
                    let (name, enabled) = match s.rsplit_once(':') {
                        Some((n, v)) => (n, v == "1"),
                        None => (s, false),
                    };
                    let bit = match name {
                        "acceleration" => Some(1 << 0),
                        "gyroscope" => Some(1 << 1),
                        "magnetic-field" => Some(1 << 2),
                        _ => None,
                    };
                    if let Some(bit) = bit {
                        if enabled {
                            self.sensors_active_mask |= bit;
                            self.enqueue_sensor_events(self.sensors_guest_time_ns);
                        } else {
                            self.sensors_active_mask &= !bit;
                        }
                        self.schedule_next_sensor_emit(Instant::now());
                    }
                }
            }
            self.sensors_ctrl_buf.drain(..frame_len);
        }
    }
}

impl ConsoleBackend for CuttlefishConsoleBackend {
    fn port_connected(&self, port: u32) -> bool {
        matches!(
            port,
            Self::OEMLOCK_PORT | Self::SENSORS_CTRL_PORT | Self::SENSORS_DATA_PORT
        )
    }

    fn on_port_open(&mut self, port: u32, open: bool) {
        if open && self.opened.len() < 32 && !self.opened.contains(&port) {
            self.opened.push(port);
        }
    }

    fn on_tx(&mut self, port: u32, data: &[u8], out: &mut Vec<u8>) {
        if port == 2 {
            self.hvc2_bytes = self.hvc2_bytes.saturating_add(data.len() as u64);
            return;
        }
        if self.tx_log.len() < 32 {
            let take = data.len().min(128);
            self.tx_log.push((port, data[..take].to_vec()));
        }
        if port == Self::SENSORS_CTRL_PORT {
            self.handle_sensors_ctrl(data, out);
        }
    }

    fn poll_rx(&mut self) -> Option<(u32, Vec<u8>)> {
        let emit_now = self.sensors_handle.take_emit_now();
        if emit_now && self.sensors_active_mask != 0 {
            self.enqueue_sensor_events(self.sensors_guest_time_ns);
            self.schedule_next_sensor_emit(Instant::now());
        }
        if let Some(frame) = self.sensors_data_queue.pop_front() {
            return Some((Self::SENSORS_DATA_PORT, frame));
        }
        let due = self.sensors_next_due?;
        let now = Instant::now();
        if self.sensors_active_mask == 0 {
            self.schedule_next_sensor_emit(now);
            return None;
        }
        if now < due {
            return None;
        }
        self.enqueue_sensor_events(self.sensors_guest_time_ns);
        self.schedule_next_sensor_emit(now);
        self.sensors_data_queue
            .pop_front()
            .map(|frame| (Self::SENSORS_DATA_PORT, frame))
    }

    fn diagnostics(&self) -> Option<String> {
        let mut s = format!(
            "opened={:?} hvc2_bytes={} sensors_replies={} sensors_emitted={}",
            self.opened,
            self.hvc2_bytes,
            self.sensors_list_replies,
            self.sensors_handle.emitted.load(Ordering::Relaxed)
        );
        for (port, bytes) in &self.tx_log {
            let hex: Vec<String> = bytes.iter().map(|b| format!("{b:02x}")).collect();
            let ascii: String = bytes
                .iter()
                .map(|&b| {
                    if (32..127).contains(&b) {
                        b as char
                    } else {
                        '.'
                    }
                })
                .collect();
            s.push_str(&format!(
                " tx[hvc{port}:{}]={}[{ascii}]",
                bytes.len(),
                hex.join("")
            ));
        }
        Some(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn bounded_bytes_truncates_at_capacity() {
        let mut log = BoundedBytes::new(4);
        log.append(b"abc");
        assert!(!log.truncated);
        log.append(b"def");
        assert!(log.truncated);
        assert_eq!(log.into_vec(), b"abcd");
    }

    #[test]
    fn event_log_drops_after_capacity() {
        let mut log = EventLog::new(2);
        log.push(BootEvent::GuestHalt);
        log.push(BootEvent::GuestHalt);
        log.push(BootEvent::GuestHalt);
        assert_eq!(log.events.len(), 2);
        assert_eq!(log.dropped, 1);
    }

    #[test]
    fn virtio_mmio_gsi_uses_twelve_unique_legacy_irqs() {
        let mut seen = [false; 16];
        for index in 0..12 {
            let gsi = virtio_mmio_gsi(index) as usize;
            assert!(gsi < 16, "slot {index} uses non-legacy GSI {gsi}");
            assert!(!seen[gsi], "slot {index} reuses GSI {gsi}");
            assert!(
                !matches!(gsi, 0 | 2 | 4 | 8),
                "slot {index} uses reserved GSI {gsi}"
            );
            seen[gsi] = true;
        }
    }

    #[test]
    fn boot_config_builders_apply_values() {
        let config = BootConfig::new(vec![1, 2, 3])
            .with_initrd(vec![4, 5])
            .with_cmdline("console=ttyS0")
            .with_ram_size(256 * 1024 * 1024)
            .with_timeout(Duration::from_secs(5));
        assert_eq!(config.kernel, vec![1, 2, 3]);
        assert_eq!(config.initrd, Some(vec![4, 5]));
        assert_eq!(config.cmdline, "console=ttyS0");
        assert_eq!(config.ram_size, 256 * 1024 * 1024);
        assert_eq!(config.timeout, Duration::from_secs(5));
    }

    #[test]
    fn releasing_boot_payloads_keeps_machine_configuration() {
        let mut config = BootConfig::new(vec![1, 2, 3])
            .with_initrd(vec![4, 5])
            .with_cmdline("console=ttyS0")
            .with_ram_size(256 * 1024 * 1024)
            .with_timeout(Duration::from_secs(5));
        config.release_payload_buffers();
        assert!(config.kernel.is_empty());
        assert_eq!(config.initrd, None);
        assert_eq!(config.bootconfig, None);
        assert_eq!(config.cmdline, "console=ttyS0");
        assert_eq!(config.ram_size, 256 * 1024 * 1024);
        assert_eq!(config.timeout, Duration::from_secs(5));
    }

    #[test]
    fn masks_follow_access_size() {
        assert_eq!(mask(0x1234_5678_9ABC_DEF0, AccessSize::Byte), 0xF0);
        assert_eq!(mask(0x1234_5678_9ABC_DEF0, AccessSize::Word), 0xDEF0);
        assert_eq!(mask(0x1234_5678_9ABC_DEF0, AccessSize::Dword), 0x9ABC_DEF0);
        assert_eq!(
            mask(0x1234_5678_9ABC_DEF0, AccessSize::Qword),
            0x1234_5678_9ABC_DEF0
        );
    }

    struct CountingHandle(Arc<AtomicUsize>);

    impl RunHandle for CountingHandle {
        fn cancel(&self) -> Result<()> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    #[test]
    fn serial_pump_paces_input_through_the_uart_fifo() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let mut pump = SerialPump::new(receiver);
        let mut platform = Platform::new();

        sender.send(b"0123456789abcdefXYZ".to_vec()).unwrap();
        pump.pump(&mut platform);
        // The 16-byte receiver FIFO takes 16 bytes; the rest stays queued.
        assert_eq!(pump.accepted(), 16);
        assert_eq!(pump.pending(), 3);
        assert_eq!(pump.dropped(), 0);

        // Nothing is lost while the guest has not drained the FIFO.
        pump.pump(&mut platform);
        assert_eq!(pump.pending(), 3);
        assert_eq!(pump.accepted(), 16);
    }

    #[test]
    fn serial_pump_drops_input_beyond_capacity() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let mut pump = SerialPump::new(receiver);
        let mut platform = Platform::new();

        let total = SerialPump::CAPACITY + 1000;
        sender.send(vec![b'x'; total]).unwrap();
        pump.pump(&mut platform);
        assert_eq!(pump.accepted(), 16);
        assert_eq!(pump.pending(), SerialPump::CAPACITY - 16);
        assert_eq!(pump.dropped(), 1000);
    }

    #[test]
    fn watchdog_only_wakes_interruptible_guests_for_timers() {
        let now = Instant::now();
        let deadline = now + Duration::from_secs(30);
        let timer = now + Duration::from_millis(5);
        let far_timer = deadline + Duration::from_secs(5);

        // Regression test for the intermittent boot hang: cancelling a guest
        // that has interrupts disabled and nothing routed (TSC calibration
        // runs with IF=0 before any I/O APIC entry is unmasked) creates
        // TSC-delta outliers that break its calibration, so such a guest is
        // only woken at the boot deadline.
        assert_eq!(
            watchdog_wakeup(false, now, None, deadline, MAX_SLICE),
            deadline
        );
        // Once a device interrupt is routed, its transitions are serviced
        // even with interrupts disabled: the guest can enable them mid-run
        // and then spin waiting for the tick (the IO-APIC timer check does).
        assert_eq!(
            watchdog_wakeup(false, now, Some(timer), deadline, MAX_SLICE),
            timer
        );
        assert_eq!(
            watchdog_wakeup(true, now, Some(timer), deadline, MAX_SLICE),
            timer
        );
        assert_eq!(
            watchdog_wakeup(true, now, None, deadline, MAX_SLICE),
            now + MAX_SLICE
        );
        assert_eq!(
            watchdog_wakeup(
                true,
                now,
                Some(far_timer),
                deadline,
                Duration::from_secs(60)
            ),
            deadline
        );
    }

    #[test]
    fn watchdog_pulls_forward_a_long_wait() {
        let count = Arc::new(AtomicUsize::new(0));
        let watchdog = Watchdog::spawn(Box::new(CountingHandle(Arc::clone(&count)))).unwrap();
        watchdog.arm(Instant::now() + Duration::from_secs(30));
        watchdog.arm(Instant::now() + Duration::from_secs(60));
        watchdog.arm(Instant::now() + Duration::from_millis(4));
        let limit = Instant::now() + Duration::from_secs(2);
        while count.load(Ordering::SeqCst) == 0 && Instant::now() < limit {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(count.load(Ordering::SeqCst) > 0);
    }

    #[test]
    fn selective_local_mmio_allowlist_restricts_to_irq_status_and_ack() {
        struct DummyMmio;
        impl remu_core::mmio::MmioDevice for DummyMmio {
            fn read(&mut self, _: u64, _: AccessSize, _: &dyn GuestMemoryIo) -> Result<u64> {
                Ok(0)
            }
            fn write(
                &mut self,
                _: u64,
                _: AccessSize,
                _: u64,
                _: &dyn GuestMemoryIo,
            ) -> Result<()> {
                Ok(())
            }
        }
        let mut platform = Platform::new();
        platform
            .register_mmio(
                MmioWindow {
                    base: GuestAddress::new(VIRTIO_MMIO_BASE),
                    size: VIRTIO_MMIO_STRIDE,
                },
                Box::new(DummyMmio),
            )
            .unwrap();
        let end = VIRTIO_MMIO_BASE + VIRTIO_MMIO_STRIDE;
        let dma = remu_core::DmaRegistry::new(16);
        let make = |gpa, access| remu_core::exit::MemoryAccess {
            gpa: GuestAddress::new(gpa),
            gva: None,
            access,
            instruction: remu_core::exit::InstructionBytes::default(),
        };
        // Allowed: INTERRUPT_STATUS (0x60 read) and INTERRUPT_ACK (0x64 write) on registered slot.
        assert!(is_local_mmio_exit(
            &make(VIRTIO_MMIO_BASE + 0x60, MemoryAccessType::Read),
            end,
            &platform,
            &dma
        ));
        assert!(is_local_mmio_exit(
            &make(VIRTIO_MMIO_BASE + 0x64, MemoryAccessType::Write),
            end,
            &platform,
            &dma
        ));
        // Rejected: wrong direction, Execute, QUEUE_NOTIFY, STATUS, SHM, config, unregistered, IOAPIC.
        assert!(!is_local_mmio_exit(
            &make(VIRTIO_MMIO_BASE + 0x60, MemoryAccessType::Write),
            end,
            &platform,
            &dma
        ));
        assert!(!is_local_mmio_exit(
            &make(VIRTIO_MMIO_BASE + 0x64, MemoryAccessType::Read),
            end,
            &platform,
            &dma
        ));
        assert!(!is_local_mmio_exit(
            &make(VIRTIO_MMIO_BASE + 0x60, MemoryAccessType::Execute),
            end,
            &platform,
            &dma
        ));
        assert!(!is_local_mmio_exit(
            &make(VIRTIO_MMIO_BASE + 0x50, MemoryAccessType::Write),
            end,
            &platform,
            &dma
        ));
        assert!(!is_local_mmio_exit(
            &make(VIRTIO_MMIO_BASE + 0x70, MemoryAccessType::Write),
            end,
            &platform,
            &dma
        ));
        assert!(!is_local_mmio_exit(
            &make(VIRTIO_MMIO_BASE + 0x100, MemoryAccessType::Read),
            end,
            &platform,
            &dma
        ));
        assert!(!is_local_mmio_exit(
            &make(end + 0x60, MemoryAccessType::Read),
            end,
            &platform,
            &dma
        ));
        assert!(!is_local_mmio_exit(
            &make(0xFEC0_0000, MemoryAccessType::Write),
            end,
            &platform,
            &dma
        ));
        // Runtime guard rejects any RAM access.
        let mut buf = [0u8; 4];
        assert!(NoRamGuestMemory
            .read_guest(GuestAddress::new(0x1000), &mut buf)
            .is_err());
        assert!(NoRamGuestMemory
            .write_guest(GuestAddress::new(0x1000), &buf)
            .is_err());
    }

    #[test]
    fn selective_local_io_allowlist_excludes_ram_and_control_ports() {
        let make = |port, dir, size, string_op, rep_prefix| IoPortAccess {
            port,
            direction: dir,
            size,
            rax: 0,
            rip: 0,
            instruction_length: Some(1),
            instruction: remu_core::exit::InstructionBytes::default(),
            string_op,
            rep_prefix,
        };
        assert!(is_local_io_exit(&make(
            0x3F8,
            IoDirection::Out,
            AccessSize::Byte,
            false,
            false
        )));
        assert!(is_local_io_exit(&make(
            0x3FD,
            IoDirection::In,
            AccessSize::Byte,
            false,
            false
        )));
        assert!(is_local_io_exit(&make(
            0x080,
            IoDirection::Out,
            AccessSize::Byte,
            false,
            false
        )));
        assert!(is_local_io_exit(&make(
            0x608,
            IoDirection::In,
            AccessSize::Dword,
            false,
            false
        )));
        // Reject string/REP, non-byte UART, Qword PM timer, PIT, PIC, reset, test exit.
        assert!(!is_local_io_exit(&make(
            0x3F8,
            IoDirection::Out,
            AccessSize::Byte,
            true,
            false
        )));
        assert!(!is_local_io_exit(&make(
            0x3F8,
            IoDirection::Out,
            AccessSize::Byte,
            false,
            true
        )));
        assert!(!is_local_io_exit(&make(
            0x3F8,
            IoDirection::Out,
            AccessSize::Word,
            false,
            false
        )));
        assert!(!is_local_io_exit(&make(
            0x608,
            IoDirection::In,
            AccessSize::Qword,
            false,
            false
        )));
        assert!(!is_local_io_exit(&make(
            0x608,
            IoDirection::Out,
            AccessSize::Dword,
            false,
            false
        )));
        assert!(!is_local_io_exit(&make(
            0x040,
            IoDirection::In,
            AccessSize::Byte,
            false,
            false
        )));
        assert!(!is_local_io_exit(&make(
            0x061,
            IoDirection::In,
            AccessSize::Byte,
            false,
            false
        )));
        assert!(!is_local_io_exit(&make(
            0xCF9,
            IoDirection::Out,
            AccessSize::Byte,
            false,
            false
        )));
        assert!(!is_local_io_exit(&make(
            0x0F4,
            IoDirection::Out,
            AccessSize::Byte,
            false,
            false
        )));
    }

    #[test]
    fn watchdog_cancels_once_at_the_deadline() {
        let count = Arc::new(AtomicUsize::new(0));
        let watchdog = Watchdog::spawn(Box::new(CountingHandle(Arc::clone(&count)))).unwrap();
        watchdog.arm(Instant::now());

        let limit = Instant::now() + Duration::from_secs(2);
        while count.load(Ordering::SeqCst) == 0 && Instant::now() < limit {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn cuttlefish_console_answers_list_sensors_request() {
        let mut backend = CuttlefishConsoleBackend::default();
        assert!(backend.port_connected(18));
        assert!(backend.port_connected(19));
        assert!(!backend.port_connected(2));

        let mut req = Vec::new();
        req.extend_from_slice(&0u32.to_le_bytes());
        req.extend_from_slice(&12u32.to_le_bytes());
        req.extend_from_slice(b"list-sensors");

        let mut out = Vec::new();
        backend.on_tx(18, &req, &mut out);
        assert_eq!(backend.sensors_list_replies, 1);
        assert_eq!(out.len(), 10);
        assert_eq!(&out[0..4], &(0x8000_0002u32).to_le_bytes());
        assert_eq!(&out[4..8], &(2u32).to_le_bytes());
        assert_eq!(&out[8..10], b"7\n");
    }

    #[test]
    fn cuttlefish_console_reassembles_fragmented_sensors_request() {
        let mut backend = CuttlefishConsoleBackend::default();
        let mut req = Vec::new();
        req.extend_from_slice(&0u32.to_le_bytes());
        req.extend_from_slice(&12u32.to_le_bytes());
        req.extend_from_slice(b"list-sensors");

        let mut out = Vec::new();
        backend.on_tx(18, &req[..5], &mut out);
        assert!(out.is_empty());
        backend.on_tx(18, &req[5..12], &mut out);
        assert!(out.is_empty());
        backend.on_tx(18, &req[12..], &mut out);
        assert_eq!(backend.sensors_list_replies, 1);
        assert_eq!(&out[8..10], b"7\n");
        let mut delay_req = Vec::new();
        delay_req.extend_from_slice(&0u32.to_le_bytes());
        delay_req.extend_from_slice(&13u32.to_le_bytes());
        delay_req.extend_from_slice(b"set-delay:250");
        backend.on_tx(18, &delay_req, &mut out);
        assert_eq!(backend.sensors_delay_ms, 250);
    }

    #[test]
    fn cuttlefish_console_drops_oversized_sensors_frame_and_skips_hvc2_log() {
        let mut backend = CuttlefishConsoleBackend::default();
        let mut bad = Vec::new();
        bad.extend_from_slice(&0u32.to_le_bytes());
        bad.extend_from_slice(&(u32::MAX).to_le_bytes());
        let mut out = Vec::new();
        backend.on_tx(18, &bad, &mut out);
        assert!(out.is_empty());
        assert!(backend.sensors_ctrl_buf.is_empty());

        backend.on_tx(2, b"logcat line", &mut out);
        assert_eq!(backend.hvc2_bytes, 11);
        assert_eq!(backend.tx_log.len(), 1); // only port 18 frame was logged
    }

    #[test]
    fn sensor_state_parse_vec3_validates_values() {
        let v = SensorState::parse_vec3("0.0, 9.81, -1.5").unwrap();
        assert!((v[1] - 9.81).abs() < 1e-4);
        assert!(SensorState::parse_vec3("1.0, 2.0").is_err());
        assert!(SensorState::parse_vec3("NaN, 0, 0").is_err());
        assert!(SensorState::parse_vec3("0, inf, 0").is_err());
    }

    #[test]
    fn cuttlefish_console_emits_monotonic_sensor_events_on_enable() {
        let mut backend = CuttlefishConsoleBackend::default();
        let send_ctrl = |b: &mut CuttlefishConsoleBackend, msg: &[u8]| -> Vec<u8> {
            let mut req = Vec::with_capacity(8 + msg.len());
            req.extend_from_slice(&0u32.to_le_bytes());
            req.extend_from_slice(&(msg.len() as u32).to_le_bytes());
            req.extend_from_slice(msg);
            let mut out = Vec::new();
            b.on_tx(18, &req, &mut out);
            out
        };
        let drain_data = |b: &mut CuttlefishConsoleBackend| -> Vec<String> {
            let mut msgs = Vec::new();
            while let Some((port, frame)) = b.poll_rx() {
                assert_eq!(port, 19);
                assert_eq!(&frame[0..4], &2u32.to_le_bytes());
                msgs.push(std::str::from_utf8(&frame[8..]).unwrap().to_string());
            }
            msgs
        };

        assert!(send_ctrl(&mut backend, b"time:1000000000").is_empty());
        assert!(send_ctrl(&mut backend, b"set-delay:50").is_empty());
        assert!(send_ctrl(&mut backend, b"set:acceleration:1").is_empty());
        assert_eq!(
            drain_data(&mut backend),
            vec![
                "acceleration:0.0000:9.8067:0.0000\n".to_string(),
                "sync:1000000000\n".to_string(),
            ]
        );

        let mut live = backend.sensors_handle.state();
        live.gyro = [0.1, -0.2, 0.3];
        live.mag = [10.0, 20.0, -30.0];
        backend.sensors_handle.set_state(live).unwrap();
        assert!(send_ctrl(&mut backend, b"set:gyroscope:1").is_empty());
        assert!(send_ctrl(&mut backend, b"set:magnetic-field:1").is_empty());
        let batch = drain_data(&mut backend);
        assert!(batch.contains(&"gyroscope:0.1000:-0.2000:0.3000\n".to_string()));
        assert!(batch.contains(&"magnetic:10.0000:20.0000:-30.0000\n".to_string()));
        assert!(batch.contains(&"sync:1050000000\n".to_string()));
        assert!(batch.contains(&"sync:1100000000\n".to_string()));

        assert!(send_ctrl(&mut backend, b"set:acceleration:0").is_empty());
        assert_eq!(backend.sensors_active_mask, 0b110);
        assert!(send_ctrl(&mut backend, b"set:gyroscope:0").is_empty());
        assert!(send_ctrl(&mut backend, b"set:magnetic-field:0").is_empty());
        assert_eq!(backend.sensors_active_mask, 0);
        assert!(backend.sensors_handle.next_due().is_none());
    }

    #[test]
    fn boot_options_defaults_include_shutdown_settings() {
        let options = BootOptions::default();
        assert!(options.adb_port.is_none());
        assert!(options.input.is_none());
        assert!(options.sensors.is_none());
        assert!(options.display.is_none());
        assert!(options.stop.is_none());
        assert!(options.network.is_none());
        assert!(options.audio_control.is_none());
        assert!(options.shutdown.is_none());
        assert_eq!(options.shutdown_deadline, Duration::from_secs(10));
    }

    #[test]
    fn sensors_handle_live_updates_emit_on_next_poll() {
        let handle = SensorsHandle::default();
        let mut backend = CuttlefishConsoleBackend::new(handle.clone());
        let send_ctrl = |b: &mut CuttlefishConsoleBackend, msg: &[u8]| {
            let mut req = Vec::with_capacity(8 + msg.len());
            req.extend_from_slice(&0u32.to_le_bytes());
            req.extend_from_slice(&(msg.len() as u32).to_le_bytes());
            req.extend_from_slice(msg);
            let mut out = Vec::new();
            b.on_tx(18, &req, &mut out);
        };
        send_ctrl(&mut backend, b"time:1000000000");
        send_ctrl(&mut backend, b"set-delay:250");
        send_ctrl(&mut backend, b"set:acceleration:1");
        while backend.poll_rx().is_some() {}
        let emitted_before = handle.emitted();

        let updated = SensorState {
            accel: [1.5, 9.0, -2.25],
            ..SensorState::default()
        };
        handle.set_state(updated).unwrap();
        assert!(handle.take_wake(), "update must wake the VM loop");
        assert!(!handle.take_wake());
        let mut frames = Vec::new();
        while let Some((port, frame)) = backend.poll_rx() {
            assert_eq!(port, 19);
            frames.push(String::from_utf8(frame[8..].to_vec()).unwrap());
        }
        assert!(
            frames
                .iter()
                .any(|f| f == "acceleration:1.5000:9.0000:-2.2500\n"),
            "missing updated acceleration frame: {frames:?}"
        );
        assert!(handle.emitted() > emitted_before);

        let mut bad = updated;
        bad.accel[0] = f32::NAN;
        assert!(handle.set_state(bad).is_err());
        assert_eq!(handle.state(), updated);
        handle.reset().unwrap();
        assert_eq!(handle.state(), SensorState::default());
    }

    #[test]
    fn boot_options_shutdown_hook_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        let hook: Option<Arc<dyn Fn() -> std::result::Result<(), String> + Send + Sync>> =
            Some(Arc::new(|| Ok(())));
        assert_send_sync::<Option<Arc<dyn Fn() -> std::result::Result<(), String> + Send + Sync>>>(
        );
        let _ = hook;
    }
}
