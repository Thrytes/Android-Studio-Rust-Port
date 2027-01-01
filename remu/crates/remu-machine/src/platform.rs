//! Assembly of the virtual x86-64 platform: device set, port dispatch and
//! interrupt routing.
//!
//! The platform owns the legacy PC chipset used by the Linux kernel during
//! early boot: 16550 UART, 8259A PIC pair, 8254 PIT, CMOS RTC and the small
//! legacy port devices. Port I/O arrives from VM exits; timer ticks are derived
//! from the host clock passed in by the machine runtime.

use std::{collections::HashMap, collections::VecDeque, time::Duration};

use remu_core::{
    address::GuestAddress,
    error::{Error, Result},
    exit::AccessSize,
    hypervisor::{InterruptRequest, MmioDispatcher, VirtualCpu},
    mmio::{GuestMemoryIo, MmioDevice, MmioWindow},
};
use remu_devices::{
    acpi_pm::AcpiPm,
    cmos::CmosRtc,
    ioapic::{EntryState, IoApic},
    misc::{A20Gate, KeyboardController, PciConfigStub, Port80, ResetControl, TestExit},
    pic8259::Pic8259,
    pit8254::Pit8254,
    uart16550::Uart16550,
};

/// Capacity of the bounded interrupt-routing trace.
const TRACE_CAPACITY: usize = 128;

/// Maximum queued PIT catch-up ticks before older excess ticks are dropped.
/// Caps backlog at ~128 ms (at 250 Hz) to avoid IRQ storms after host stalls.
const MAX_PENDING_TIMER_TICKS: u32 = 32;

/// One recorded interrupt-routing event (diagnostics only).
#[derive(Clone, Copy, Debug)]
enum TraceEvent {
    /// A write to an I/O APIC redirection register: selector, value and the
    /// entry state right after the write.
    RedirectionWrite {
        register: u32,
        value: u32,
        entry: Option<EntryState>,
    },
    /// A write to the I/O APIC selector register.
    Selector { value: u32 },
    /// A write to the I/O APIC EOI register.
    Eoi { vector: u32 },
    /// Channel-0 timer pulses with the pin-0 state observed before them.
    Edge {
        pulses: u32,
        entry: Option<EntryState>,
    },
    /// A vector handed to the local APIC.
    Inject { vector: u8 },
    /// A write to a PIT port.
    PitWrite { port: u16, value: u8 },
    /// A watchdog wake of the vCPU, with whether a timer transition was armed.
    Wake { timer: bool },
    /// An access to a memory-mapped device window.
    MmioAccess {
        offset: u32,
        write: bool,
        value: u64,
    },
}

/// A trace event with the host time observed when it happened.
#[derive(Clone, Copy, Debug)]
struct TraceEntry {
    micros: u64,
    event: TraceEvent,
}

/// Result of an I/O port read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PortRead {
    /// Value returned to the guest.
    pub value: u64,
    /// `true` when no device claimed the port (the value is all ones).
    pub unhandled: bool,
}

/// The virtual platform of one machine.
pub struct Platform {
    uart: Uart16550,
    acpi_pm: AcpiPm,
    pic: Pic8259,
    ioapic: IoApic,
    pit: Pit8254,
    cmos: CmosRtc,
    port80: Port80,
    a20: A20Gate,
    keyboard: KeyboardController,
    pci: PciConfigStub,
    reset: ResetControl,
    test_exit: TestExit,
    /// PIT channel 2 gate (port 0x61 bit 0).
    timer2_gate: bool,
    /// PC speaker data (port 0x61 bit 1).
    speaker_data: bool,
    /// Refresh toggle returned on port 0x61 bit 4.
    refresh_toggle: bool,
    /// Ports nobody claimed, with access counts (bounded by the port space).
    unhandled_ports: HashMap<u16, u32>,
    /// Registered memory-mapped devices.
    mmio_regions: Vec<MmioRegion>,
    /// Timer edges fed to the I/O APIC (diagnostics).
    ioapic_timer_edges: u32,
    /// Vectors acknowledged from the I/O APIC (diagnostics).
    ioapic_acknowledged: u32,
    /// PIT channel-0 ticks queued for catch-up delivery (bounded).
    pending_timer_ticks: u32,
    timer_generated: u64,
    timer_submitted: u64,
    timer_retired: u64,
    timer_inflight: Option<InterruptRequest>,
    timer_blocked: bool,
    /// Excess PIT ticks dropped when `pending_timer_ticks` hit the cap.
    timer_dropped: u32,
    /// Total ticks returned by `pit.tick(now)` while pin 0 was unmasked.
    timer_unmasked_ticks: u32,
    /// Delivery attempts deferred by a busy LAPIC, not a count of lost edges.
    timer_busy_skips: u32,
    /// Peak `pending_timer_ticks` observed.
    timer_max_backlog: u32,
    /// Bounded interrupt-routing trace (diagnostics).
    trace: VecDeque<TraceEntry>,
    /// Most recent host time observed, used to timestamp the trace.
    last_now: Duration,
}

/// One memory-mapped device window.
struct MmioRegion {
    window: MmioWindow,
    device: Box<dyn MmioDevice>,
}

impl Default for Platform {
    fn default() -> Self {
        Self::new()
    }
}

impl Platform {
    /// Creates the platform in power-on state.
    pub fn new() -> Self {
        Self {
            uart: Uart16550::new(
                remu_devices::uart16550::COM1_BASE,
                remu_devices::uart16550::COM1_IRQ,
            ),
            acpi_pm: AcpiPm::new(),
            pic: Pic8259::new(),
            ioapic: IoApic::new(),
            pit: Pit8254::new(),
            cmos: CmosRtc::new(),
            port80: Port80::new(),
            a20: A20Gate::new(),
            keyboard: KeyboardController::new(),
            pci: PciConfigStub::new(),
            reset: ResetControl::new(),
            test_exit: TestExit::new(),
            timer2_gate: false,
            speaker_data: false,
            refresh_toggle: false,
            unhandled_ports: HashMap::new(),
            mmio_regions: Vec::new(),
            ioapic_timer_edges: 0,
            ioapic_acknowledged: 0,
            pending_timer_ticks: 0,
            timer_generated: 0,
            timer_submitted: 0,
            timer_retired: 0,
            timer_inflight: None,
            timer_blocked: false,
            timer_dropped: 0,
            timer_unmasked_ticks: 0,
            timer_busy_skips: 0,
            timer_max_backlog: 0,
            trace: VecDeque::new(),
            last_now: Duration::ZERO,
        }
    }

    /// Programs the PIT to the PC-compatible state firmware leaves behind.
    ///
    /// Channel 0 runs in mode 3 at 18.2 Hz (count 0). The kernel reprograms it
    /// for its own clock event before it probes the interrupt routing, so this
    /// only has to look like a running PC timer.
    pub fn initialize_firmware_state(&mut self) -> Result<()> {
        let now = Duration::ZERO;
        for (port, value) in [(0x43u16, 0x36u64), (0x40, 0x00), (0x40, 0x00)] {
            self.pit.write(port, AccessSize::Byte, value, now)?;
        }
        Ok(())
    }

    /// Registers a memory-mapped device.
    ///
    /// Windows must not overlap the I/O APIC window or another device.
    pub fn register_mmio(&mut self, window: MmioWindow, device: Box<dyn MmioDevice>) -> Result<()> {
        let ioapic = MmioWindow {
            base: GuestAddress::new(IoApic::MMIO_BASE),
            size: IoApic::MMIO_SIZE,
        };
        let overlaps = |other: &MmioWindow| {
            window.base.raw() < other.base.raw() + other.size
                && other.base.raw() < window.base.raw() + window.size
        };
        if overlaps(&ioapic)
            || self
                .mmio_regions
                .iter()
                .any(|region| overlaps(&region.window))
        {
            return Err(Error::invalid_config(format!(
                "MMIO window {} (+{:#x}) overlaps an existing device",
                window.base, window.size
            )));
        }
        self.mmio_regions.push(MmioRegion { window, device });
        Ok(())
    }

    /// Diagnostic summary of every registered MMIO device.
    pub fn mmio_diagnostics(&self) -> Vec<String> {
        self.mmio_regions
            .iter()
            .filter_map(|region| {
                region
                    .device
                    .diagnostics()
                    .map(|device| format!("mmio {:#x}: {device}", region.window.base.raw()))
            })
            .collect()
    }

    /// Returns `true` if `gpa` belongs to an MMIO device window.
    pub fn is_mmio(&self, gpa: GuestAddress) -> bool {
        self.mmio_regions
            .iter()
            .any(|region| region.window.contains(gpa))
            || MmioWindow {
                base: GuestAddress::new(IoApic::MMIO_BASE),
                size: IoApic::MMIO_SIZE,
            }
            .contains(gpa)
    }

    /// Returns the next vector the I/O APIC wants delivered, marking it in service.
    pub fn take_ioapic_interrupt(&mut self) -> Option<u8> {
        let vector = self.ioapic.acknowledge();
        if let Some(vector) = vector {
            self.ioapic_acknowledged = self.ioapic_acknowledged.saturating_add(1);
            self.record(TraceEvent::Inject { vector });
        }
        vector
    }

    // Physical IDs identify one LAPIC. For logical, broadcast or lowest
    // priority routes observe all possible recipients, not the exiting VP.
    fn vector_active(
        count: u32,
        cpu: &mut dyn VirtualCpu,
        route: InterruptRequest,
    ) -> Result<bool> {
        if !route.logical && route.destination != 255 {
            return cpu.is_vector_busy(route.destination, route.vector);
        }
        for id in 0..count {
            if cpu.is_vector_busy(id, route.vector)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(crate) fn retire_timer(&mut self, count: u32, cpu: &mut dyn VirtualCpu) -> Result<()> {
        if let Some(previous) = self.timer_inflight {
            if !Self::vector_active(count, cpu, previous)? {
                self.timer_retired += 1;
                self.timer_inflight = None;
            }
        }
        Ok(())
    }

    fn select_route(&self, count: u32, blocked: bool) -> Result<Option<(usize, InterruptRequest)>> {
        if count == 1 {
            return Ok(self
                .ioapic
                .single_route(blocked)
                .map(|(pin, vector)| (pin, InterruptRequest::fixed(vector))));
        }
        self.ioapic.route_excluding_timer(count, blocked)
    }

    pub(crate) fn inject_routed(
        &mut self,
        count: u32,
        cpu: &mut dyn VirtualCpu,
    ) -> Result<Option<u8>> {
        self.timer_blocked = false;
        let Some((mut pin, mut route)) = self.select_route(count, false)? else {
            return Ok(None);
        };
        if pin == 0 {
            // Only parked snapshots can retire a submission. An exit, cancel,
            // stale EOI or route rewrite is not evidence of consumption.
            let previous = self.timer_inflight;
            self.retire_timer(count, cpu)?;
            if self.timer_inflight.is_some()
                || (previous != Some(route) && Self::vector_active(count, cpu, route)?)
            {
                self.timer_blocked = true;
                self.timer_busy_skips = self.timer_busy_skips.saturating_add(1);
                let Some(other) = self.select_route(count, true)? else {
                    return Ok(None);
                };
                (pin, route) = other;
            }
        }
        cpu.request_interrupt(route)?;
        self.ioapic.commit_route(pin);
        if pin == 0 {
            self.timer_submitted += 1;
            // No VP can service this vector until the next run window.
            // Refuse to infer completion from an unobserved request.
            if !Self::vector_active(count, cpu, route)? {
                return Err(Error::InvalidState(format!(
                    "IRQ0 missing after submission {route:?}"
                )));
            }
            self.timer_inflight = Some(route);
        }
        self.ioapic_acknowledged = self.ioapic_acknowledged.saturating_add(1);
        self.record(TraceEvent::Inject {
            vector: route.vector,
        });
        Ok(Some(route.vector))
    }

    pub(crate) fn ioapic_eoi(&mut self, vector: u8) {
        self.ioapic.eoi(vector);
    }

    /// Human-readable interrupt-routing state for boot diagnostics.
    pub fn diagnostics(&self) -> String {
        let mut message = format!(
            "ioapic: timer_edges={} timer_pending={} timer_dropped={} acknowledged={} pending={:?} gsi0={:?} gsi4={:?}",
            self.ioapic_timer_edges,
            self.pending_timer_ticks,
            self.timer_dropped,
            self.ioapic_acknowledged,
            self.ioapic.pending_vector(),
            self.ioapic.entry_state(0),
            self.ioapic.entry_state(4)
        );
        for entry in &self.trace {
            let event = match entry.event {
                TraceEvent::RedirectionWrite {
                    register,
                    value,
                    entry,
                } => {
                    let state = entry.map_or_else(
                        || "none".to_owned(),
                        |entry| {
                            format!("vec={:#04x} mask={}", entry.vector, u8::from(entry.masked))
                        },
                    );
                    format!("wr reg={register:#04x} val={value:#010x} -> {state}")
                }
                TraceEvent::Selector { value } => format!("sel={value:#04x}"),
                TraceEvent::Eoi { vector } => format!("eoi vec={vector:#04x}"),
                TraceEvent::Edge { pulses, entry } => match entry {
                    Some(entry) => format!(
                        "edge pulses={pulses} vec={:#04x} mask={} irr={} latch={} lvl={} trig={}",
                        entry.vector,
                        u8::from(entry.masked),
                        u8::from(entry.remote_irr),
                        u8::from(entry.latched),
                        u8::from(entry.level),
                        u8::from(entry.trigger_level)
                    ),
                    None => format!("edge pulses={pulses} no-entry"),
                },
                TraceEvent::Inject { vector } => format!("inject vec={vector:#04x}"),
                TraceEvent::PitWrite { port, value } => {
                    format!("pit port={port:#04x} val={value:#04x}")
                }
                TraceEvent::Wake { timer } => format!("wake timer={}", u8::from(timer)),
                TraceEvent::MmioAccess {
                    offset,
                    write,
                    value,
                } => format!(
                    "mmio{} off={offset:#05x} val={value:#x}",
                    if write { "w" } else { "r" }
                ),
            };
            message.push_str(&format!(
                "\ntrace {:>10.3}ms {event}",
                entry.micros as f64 / 1000.0
            ));
        }
        for region in &self.mmio_regions {
            if let Some(device) = region.device.diagnostics() {
                message.push_str(&format!("\nmmio {:#x}: {device}", region.window.base.raw()));
            }
        }
        message
    }

    /// Records a watchdog wake of the vCPU for diagnostics.
    pub fn record_wake(&mut self, timer: bool) {
        self.record(TraceEvent::Wake { timer });
    }

    /// Records one trace event at the most recent time observed.
    fn record(&mut self, event: TraceEvent) {
        if self.trace.len() == TRACE_CAPACITY {
            self.trace.pop_front();
        }
        self.trace.push_back(TraceEntry {
            micros: u64::try_from(self.last_now.as_micros()).unwrap_or(u64::MAX),
            event,
        });
    }

    /// Whether a device interrupt is currently routed to the CPU.
    ///
    /// While this holds, the machine must keep servicing emulated timer
    /// transitions even if the guest runs with interrupts disabled, because
    /// the guest can enable them mid-run and then wait for the interrupt.
    pub fn expects_interrupts(&self) -> bool {
        self.ioapic.has_unmasked_entry()
    }

    pub(crate) fn host_notify(&mut self, base: u64, memory: &dyn GuestMemoryIo) -> Result<()> {
        if let Some(region) = self
            .mmio_regions
            .iter_mut()
            .find(|r| r.window.base.raw() == base)
        {
            region.device.host_notify(memory)?;
        }
        Ok(())
    }

    /// Propagates device interrupt lines to the PIC and I/O APIC.
    pub fn sync_interrupts(&mut self) {
        let (line, asserted) = self.uart.irq();
        self.pic.set_irq_level(line, asserted);
        // Wired OR: an idle sound device must not lower touch's shared
        // level-triggered GSI 9. Drive each pin only once, including when
        // the last source drops. Leave unrelated pins (e.g. PIT) alone.
        // The I/O APIC implements 24 pins. Ignore out-of-range GSIs.
        let mut driven = 1u32 << line;
        let mut high = if asserted { driven } else { 0 };
        for region in &self.mmio_regions {
            if let Some((gsi, asserted)) = region.device.irq() {
                if let Some(pin) = 1u32.checked_shl(gsi) {
                    driven |= pin;
                    if asserted {
                        high |= pin;
                    }
                }
            }
        }
        while driven != 0 {
            let pin = driven.trailing_zeros();
            self.ioapic.set_line_level(pin, high & (1 << pin) != 0);
            driven &= driven - 1;
        }
    }

    /// Handles a guest read from an I/O port.
    pub fn read(&mut self, port: u16, size: AccessSize, now: Duration) -> Result<PortRead> {
        let value = match port {
            _ if self.uart.contains_port(port) => self.uart.read(port, size)?,
            _ if AcpiPm::contains_port(port) => self.acpi_pm.read(port, size, now)?,
            _ if Pic8259::contains_port(port) => self.pic.read(port, size)?,
            _ if Pit8254::contains_port(port) => self.pit.read(port, size, now)?,
            _ if CmosRtc::contains_port(port) => self.cmos.read(port, size)?,
            0x61 => self.read_port_61(size, now)?,
            _ if Port80::contains_port(port) => self.port80.read(size)?,
            _ if A20Gate::contains_port(port) => self.a20.read(size)?,
            _ if KeyboardController::contains_port(port) => self.keyboard.read(port, size)?,
            _ if PciConfigStub::contains_port(port) => self.pci.read(port, size)?,
            // Math-coprocessor error clear and SMI command: write-only on real
            // hardware; reads return zero.
            0xF0 | 0xB2 => masked(0, size),
            _ => {
                let count = self.unhandled_ports.entry(port).or_insert(0);
                *count = count.saturating_add(1);
                return Ok(PortRead {
                    value: masked(u64::MAX, size),
                    unhandled: true,
                });
            }
        };
        self.sync_interrupts();
        Ok(PortRead {
            value: masked(value, size),
            unhandled: false,
        })
    }

    /// Handles a guest write to an I/O port. Returns `true` when no device
    /// claimed the port.
    pub fn write(
        &mut self,
        port: u16,
        size: AccessSize,
        value: u64,
        now: Duration,
    ) -> Result<bool> {
        match port {
            _ if self.uart.contains_port(port) => self.uart.write(port, size, value)?,
            _ if AcpiPm::contains_port(port) => self.acpi_pm.write(port, size, value, now)?,
            _ if Pic8259::contains_port(port) => self.pic.write(port, size, value)?,
            _ if Pit8254::contains_port(port) => {
                self.pit.write(port, size, value, now)?;
                self.record(TraceEvent::PitWrite {
                    port,
                    value: value as u8,
                });
            }
            _ if CmosRtc::contains_port(port) => self.cmos.write(port, size, value)?,
            0x61 => self.write_port_61(size, value, now)?,
            _ if Port80::contains_port(port) => self.port80.write(size, value)?,
            _ if A20Gate::contains_port(port) => self.a20.write(size, value)?,
            _ if KeyboardController::contains_port(port) => {
                self.keyboard.write(port, size, value)?
            }
            _ if PciConfigStub::contains_port(port) => self.pci.write(port, size, value)?,
            _ if ResetControl::contains_port(port) => self.reset.write(size, value)?,
            _ if TestExit::contains_port(port) => self.test_exit.write(size, value)?,
            // Write-only legacy ports: accept and forget.
            0xF0 | 0xB2 => {}
            _ => {
                let count = self.unhandled_ports.entry(port).or_insert(0);
                *count = count.saturating_add(1);
                return Ok(true);
            }
        }
        self.sync_interrupts();
        Ok(false)
    }

    fn read_port_61(&mut self, size: AccessSize, now: Duration) -> Result<u64> {
        if size != AccessSize::Byte {
            return Err(unsupported_size("port61", size));
        }
        self.refresh_toggle = !self.refresh_toggle;
        let mut value = 0u64;
        if self.timer2_gate {
            value |= 0x01;
        }
        if self.speaker_data {
            value |= 0x02;
        }
        if self.refresh_toggle {
            value |= 0x10;
        }
        if self.pit.channel2_output_at(now) {
            value |= 0x20;
        }
        Ok(value)
    }

    fn write_port_61(&mut self, size: AccessSize, value: u64, now: Duration) -> Result<()> {
        if size != AccessSize::Byte {
            return Err(unsupported_size("port61", size));
        }
        self.timer2_gate = value & 0x01 != 0;
        self.speaker_data = value & 0x02 != 0;
        self.pit.set_channel2_gate_at(self.timer2_gate, now);
        Ok(())
    }

    /// Advances time-driven devices and pulses the timer IRQ line for every
    /// elapsed PIT output transition (one edge per unacknowledged cycle, with
    /// bounded catch-up so late host wakeups do not permanently drop jiffies).
    pub fn advance(&mut self, now: Duration) {
        self.advance_with_irq0_busy(now, false);
    }

    /// Like [`Self::advance`], but skips emitting a catch-up IRQ0 edge while
    /// `irq0_busy` is true so queued edge ticks do not coalesce into the same
    /// destination APIC IRR/ISR vector bit.
    pub fn advance_with_irq0_busy(&mut self, now: Duration, irq0_busy: bool) {
        if now > self.last_now {
            self.last_now = now;
        }
        let ticks = self.pit.tick(now);
        self.timer_generated += u64::from(ticks);
        let pin0_unmasked = self.ioapic.entry_state(0).is_some_and(|e| !e.masked);
        if ticks > 0 {
            let entry = self.ioapic.entry_state(0);
            self.record(TraceEvent::Edge {
                pulses: ticks,
                entry,
            });
            if pin0_unmasked {
                self.timer_unmasked_ticks = self.timer_unmasked_ticks.saturating_add(ticks);
                let total = self.pending_timer_ticks.saturating_add(ticks);
                if total > MAX_PENDING_TIMER_TICKS {
                    self.timer_dropped = self
                        .timer_dropped
                        .saturating_add(total - MAX_PENDING_TIMER_TICKS);
                    self.pending_timer_ticks = MAX_PENDING_TIMER_TICKS;
                } else {
                    self.pending_timer_ticks = total;
                }
                if self.pending_timer_ticks > self.timer_max_backlog {
                    self.timer_max_backlog = self.pending_timer_ticks;
                }
            } else {
                // Pin 0 is masked: keep single-edge behavior without building a
                // backlog that would storm the guest when unmasked later.
                self.pending_timer_ticks = 0;
                self.pulse_timer_irq0();
            }
        }
        if !irq0_busy {
            self.flush_pending_timer_tick();
        } else if self.pending_timer_ticks > 0 {
            self.timer_busy_skips = self.timer_busy_skips.saturating_add(1);
        }
        self.sync_interrupts();
    }

    /// Returns whether PIT catch-up ticks are queued for an unmasked pin 0.
    pub fn has_pending_timer_ticks(&self) -> bool {
        self.pending_timer_ticks > 0 && self.ioapic.entry_state(0).is_some_and(|e| !e.masked)
    }

    /// Returns the vector currently programmed on IO-APIC pin 0 (PIT IRQ0).
    pub fn timer_irq0_vector(&self) -> Option<u8> {
        self.ioapic
            .entry_state(0)
            .filter(|e| !e.masked && e.vector >= 16)
            .map(|e| e.vector)
    }

    /// Compact timer telemetry line for boot outcome diagnostics.
    pub fn timer_summary(&self) -> String {
        format!(
            "timer generated={} submitted={} retired={} outstanding={} edges={} unmasked_ticks={} pending={} max_backlog={} dropped={} busy_skips={} all_pins={}",
            self.timer_generated,self.timer_submitted,self.timer_retired,u8::from(self.timer_inflight.is_some()),self.ioapic_timer_edges,
            self.timer_unmasked_ticks,
            self.pending_timer_ticks,
            self.timer_max_backlog,
            self.timer_dropped,
            self.timer_busy_skips,
            self.ioapic_acknowledged
        )
    }

    fn pulse_timer_irq0(&mut self) {
        // Edge-triggered controllers: a rising edge latches one request.
        // Drop the line again so the next tick produces a new edge.
        self.pic.set_irq_level(0, true);
        self.pic.set_irq_level(0, false);
        self.ioapic.set_line_level(0, true);
        self.ioapic.set_line_level(0, false);
        self.ioapic_timer_edges = self.ioapic_timer_edges.saturating_add(1);
    }

    fn flush_pending_timer_tick(&mut self) {
        if self.pending_timer_ticks == 0 {
            return;
        }
        let Some(entry) = self.ioapic.entry_state(0) else {
            return;
        };
        if entry.masked {
            self.pending_timer_ticks = 0;
            return;
        }
        if !entry.latched {
            self.pending_timer_ticks -= 1;
            self.pulse_timer_irq0();
        }
    }

    /// Returns the next vector the PIC wants delivered, marking it in service.
    pub fn take_interrupt(&mut self) -> Option<u8> {
        self.pic.acknowledge()
    }

    /// Returns the next vector the PIC would deliver, without acknowledging it.
    pub fn pending_interrupt(&self) -> Option<u8> {
        self.pic.pending_vector()
    }

    /// Returns the next vector the I/O APIC would deliver, without acknowledging it.
    pub fn pending_ioapic_interrupt(&self) -> Option<u8> {
        self.ioapic.pending_vector()
    }

    /// Absolute time of the next event that needs host attention.
    pub fn next_deadline(&self, now: Duration) -> Option<Duration> {
        if !self.timer_blocked
            && self.pending_timer_ticks > 0
            && self.ioapic.entry_state(0).is_some_and(|e| !e.masked)
        {
            return Some(now);
        }
        self.pit.next_transition(now)
    }

    /// Drains serial output produced by the guest.
    pub fn take_serial_output(&mut self) -> Vec<u8> {
        self.uart.take_output()
    }

    /// Queues host-to-guest serial input.
    pub fn push_serial_input(&mut self, bytes: &[u8]) -> usize {
        let accepted = self.uart.push_input(bytes);
        self.sync_interrupts();
        accepted
    }

    /// Takes a pending test-exit request (port 0xF4).
    pub fn take_test_exit(&mut self) -> Option<u8> {
        self.test_exit.take_request()
    }

    /// Returns and clears a pending reset request (port 0xCF9 or i8042).
    pub fn take_reset_request(&mut self) -> bool {
        let i8042 = self.keyboard.take_reset_request();
        let chipset = self.reset.take_reset_request();
        i8042 || chipset
    }

    /// Ports that were accessed without a backing device, with counts.
    pub fn unhandled_ports(&self) -> Vec<(u16, u32)> {
        let mut ports: Vec<_> = self
            .unhandled_ports
            .iter()
            .map(|(port, count)| (*port, *count))
            .collect();
        ports.sort_unstable();
        ports
    }

    /// Returns `true` when the COM1 16550 UART interrupt line is asserted.
    pub fn uart_irq_asserted(&self) -> bool {
        self.uart.irq().1
    }

    /// Last POST code written to port 0x80.
    pub fn post_code(&self) -> u8 {
        self.port80.last()
    }
}

impl MmioDispatcher for Platform {
    fn mmio_read(
        &mut self,
        gpa: GuestAddress,
        size: AccessSize,
        memory: &dyn GuestMemoryIo,
    ) -> Result<u64> {
        let ioapic_window = MmioWindow {
            base: GuestAddress::new(IoApic::MMIO_BASE),
            size: IoApic::MMIO_SIZE,
        };
        if let Some(offset) = ioapic_window.offset(gpa) {
            return self.ioapic.read(offset as u32, size);
        }

        let (offset, value) = {
            let region = self
                .mmio_regions
                .iter_mut()
                .find(|region| region.window.contains(gpa))
                .ok_or_else(|| Error::Backend {
                    backend: "platform",
                    details: format!("MMIO read from unregistered address {gpa}"),
                })?;
            let offset = gpa.raw() - region.window.base.raw();
            (offset as u32, region.device.read(offset, size, memory)?)
        };
        self.record(TraceEvent::MmioAccess {
            offset,
            write: false,
            value,
        });
        self.sync_interrupts();
        Ok(value)
    }

    fn mmio_write(
        &mut self,
        gpa: GuestAddress,
        size: AccessSize,
        value: u64,
        memory: &dyn GuestMemoryIo,
    ) -> Result<()> {
        let ioapic_window = MmioWindow {
            base: GuestAddress::new(IoApic::MMIO_BASE),
            size: IoApic::MMIO_SIZE,
        };
        if let Some(offset) = ioapic_window.offset(gpa) {
            self.ioapic.write(offset as u32, size, value)?;
            if self.ioapic.entry_state(0).is_some_and(|e| e.masked) {
                // Keep the hardware edge latch and any previous delivery,
                // but do not replay a software backlog across a mask.
                self.pending_timer_ticks = 0;
                self.timer_blocked = false;
            }
            match offset {
                0x00 => self.record(TraceEvent::Selector {
                    value: value as u32,
                }),
                0x10 => {
                    let register = self.ioapic.selected_register();
                    let slot = register.saturating_sub(0x10) / 2;
                    self.record(TraceEvent::RedirectionWrite {
                        register,
                        value: value as u32,
                        entry: self.ioapic.entry_state(slot),
                    });
                }
                0x40 => self.record(TraceEvent::Eoi {
                    vector: value as u32 & 0xFF,
                }),
                _ => {}
            }
            return Ok(());
        }

        let offset = {
            let region = self
                .mmio_regions
                .iter_mut()
                .find(|region| region.window.contains(gpa))
                .ok_or_else(|| Error::Backend {
                    backend: "platform",
                    details: format!("MMIO write to unregistered address {gpa}"),
                })?;
            let offset = gpa.raw() - region.window.base.raw();
            region.device.write(offset, size, value, memory)?;
            offset as u32
        };
        self.record(TraceEvent::MmioAccess {
            offset,
            write: true,
            value,
        });
        self.sync_interrupts();
        Ok(())
    }
}

fn masked(value: u64, size: AccessSize) -> u64 {
    match size {
        AccessSize::Byte => value & 0xFF,
        AccessSize::Word => value & 0xFFFF,
        AccessSize::Dword => value & 0xFFFF_FFFF,
        AccessSize::Qword => value,
    }
}

fn unsupported_size(device: &'static str, size: AccessSize) -> remu_core::Error {
    remu_core::Error::Device {
        device,
        details: format!("only byte accesses are supported, got {size}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_touch_and_audio_irq_stays_high_until_both_acknowledge() {
        use std::{cell::Cell, rc::Rc};
        struct Source(Rc<Cell<bool>>);
        impl MmioDevice for Source {
            fn read(&mut self, _: u64, _: AccessSize, _: &dyn GuestMemoryIo) -> Result<u64> {
                unreachable!()
            }
            fn write(
                &mut self,
                _: u64,
                _: AccessSize,
                _: u64,
                _: &dyn GuestMemoryIo,
            ) -> Result<()> {
                unreachable!()
            }
            fn irq(&self) -> Option<(u32, bool)> {
                Some((9, self.0.get()))
            }
        }
        let mut platform = Platform::new();
        let touch = Rc::new(Cell::new(false));
        let audio = Rc::new(Cell::new(false));
        for (base, source) in [(0xd0006000, touch.clone()), (0xd000c000, audio.clone())] {
            platform
                .register_mmio(
                    MmioWindow {
                        base: GuestAddress::new(base),
                        size: 4096,
                    },
                    Box::new(Source(source)),
                )
                .unwrap();
        }
        platform
            .ioapic
            .write(0, AccessSize::Dword, 0x10 + 9 * 2)
            .unwrap();
        platform
            .ioapic
            .write(0x10, AccessSize::Dword, 0x8000 | 0x39)
            .unwrap();
        for (t, a) in [
            (false, false),
            (true, false),
            (true, true),
            (false, true),
            (false, false),
        ] {
            touch.set(t);
            audio.set(a);
            platform.sync_interrupts();
            assert_eq!(platform.ioapic.pending_vector(), (t || a).then_some(0x39));
        }
    }

    #[test]
    fn masks_values_to_the_access_size() {
        assert_eq!(masked(0x1234_5678_9ABC_DEF0, AccessSize::Byte), 0xF0);
        assert_eq!(masked(0x1234_5678_9ABC_DEF0, AccessSize::Word), 0xDEF0);
        assert_eq!(
            masked(0x1234_5678_9ABC_DEF0, AccessSize::Dword),
            0x9ABC_DEF0
        );
        assert_eq!(
            masked(0x1234_5678_9ABC_DEF0, AccessSize::Qword),
            0x1234_5678_9ABC_DEF0
        );
    }

    #[test]
    fn unhandled_ports_are_counted_and_read_as_all_ones() {
        let mut platform = Platform::new();
        let read = platform
            .read(0x2F8, AccessSize::Byte, Duration::ZERO)
            .unwrap();
        assert!(read.unhandled);
        assert_eq!(read.value, 0xFF);
        assert!(platform
            .write(0x2F8, AccessSize::Byte, 0, Duration::ZERO)
            .unwrap());
        assert_eq!(platform.unhandled_ports(), vec![(0x2F8, 2)]);
    }

    #[test]
    fn test_exit_and_post_code_are_recorded() {
        let mut platform = Platform::new();
        platform
            .write(0x80, AccessSize::Byte, 0x5A, Duration::ZERO)
            .unwrap();
        assert_eq!(platform.post_code(), 0x5A);
        platform
            .write(0xF4, AccessSize::Byte, 3, Duration::ZERO)
            .unwrap();
        assert_eq!(platform.take_test_exit(), Some(3));
    }

    #[test]
    fn port61_observes_terminal_count_without_intervening_advance() {
        let mut p = Platform::new();
        for (port, value) in [(0x61, 1), (0x43, 0xb0), (0x42, 0xa9), (0x42, 0x04)] {
            p.write(port, AccessSize::Byte, value, Duration::ZERO)
                .unwrap();
        }
        // 1193 PIT input clocks span just under a millisecond.
        for (us, out) in [(999, 0), (1000, 0x20)] {
            assert_eq!(
                p.read(0x61, AccessSize::Byte, Duration::from_micros(us))
                    .unwrap()
                    .value
                    & 0x20,
                out
            );
        }
    }

    #[test]
    fn port61_controls_timer2_gate() {
        let mut platform = Platform::new();
        platform
            .write(0x61, AccessSize::Byte, 0x01, Duration::ZERO)
            .unwrap();
        let value = platform
            .read(0x61, AccessSize::Byte, Duration::ZERO)
            .unwrap();
        assert_eq!(value.value & 0x01, 0x01);
    }

    #[derive(Default)]
    struct ParkedLapics {
        active: Vec<(u32, u8)>,
        deny: bool,
    }
    impl VirtualCpu for ParkedLapics {
        fn index(&self) -> u32 {
            0
        }
        fn is_vector_busy(&mut self, id: u32, vector: u8) -> Result<bool> {
            if self.deny {
                return Err(Error::invalid_config("snapshot denied"));
            }
            Ok(self.active.contains(&(id, vector)))
        }
        fn request_interrupt(&mut self, request: InterruptRequest) -> Result<()> {
            self.active.push((request.destination, request.vector));
            Ok(())
        }
        fn set_registers(&mut self, _: &[remu_core::register::RegisterAssignment]) -> Result<()> {
            unreachable!()
        }
        fn get_registers(
            &mut self,
            _: &[remu_core::register::RegisterName],
        ) -> Result<Vec<remu_core::register::RegisterValue>> {
            unreachable!()
        }
        fn run(&mut self) -> Result<remu_core::exit::ExitReason> {
            unreachable!()
        }
        fn emulate_mmio(
            &mut self,
            _: &mut dyn MmioDispatcher,
            _: &dyn GuestMemoryIo,
        ) -> Result<bool> {
            unreachable!()
        }
        fn run_handle(&self) -> Option<Box<dyn remu_core::hypervisor::RunHandle>> {
            None
        }
    }

    #[test]
    fn irq0_parked_route_survives_mask_retarget_and_stale_eoi() {
        let mut p = Platform::new();
        let mut cpu = ParkedLapics::default();
        let write = |p: &mut Platform, reg, val| {
            p.ioapic.write(0, AccessSize::Dword, reg).unwrap();
            p.ioapic.write(16, AccessSize::Dword, val).unwrap();
        };
        write(&mut p, 0x10, 0x40);
        p.pulse_timer_irq0();
        assert_eq!(p.inject_routed(2, &mut cpu).unwrap(), Some(0x40));
        p.pulse_timer_irq0();
        write(&mut p, 0x10, 0x10040);
        p.ioapic_eoi(0x40);
        assert_eq!(p.inject_routed(2, &mut cpu).unwrap(), None);
        write(&mut p, 0x11, 1 << 24);
        write(&mut p, 0x10, 0x41);
        write(&mut p, 0x12, 0x30);
        p.ioapic.set_line_level(1, true);
        assert_eq!(p.inject_routed(2, &mut cpu).unwrap(), Some(0x30));
        assert_eq!(p.inject_routed(2, &mut cpu).unwrap(), None);
        assert_eq!(p.timer_submitted, 1);
        cpu.active.clear();
        assert_eq!(p.inject_routed(2, &mut cpu).unwrap(), Some(0x41));
        assert_eq!(cpu.active, [(1, 0x41)]);
        assert_eq!((p.timer_submitted, p.timer_retired), (2, 1));
    }

    #[test]
    fn irq0_snapshot_failure_preserves_pending_edge() {
        let mut p = Platform::new();
        let mut cpu = ParkedLapics {
            deny: true,
            ..Default::default()
        };
        p.ioapic.write(0, AccessSize::Dword, 0x10).unwrap();
        p.ioapic.write(16, AccessSize::Dword, 0x30).unwrap();
        p.pulse_timer_irq0();
        assert!(p.inject_routed(1, &mut cpu).is_err());
        assert_eq!(p.pending_ioapic_interrupt(), Some(0x30));
        assert_eq!(p.timer_submitted, 0);
        cpu.deny = false;
        assert_eq!(p.inject_routed(1, &mut cpu).unwrap(), Some(0x30));
        p.pulse_timer_irq0();
        assert_eq!(p.inject_routed(1, &mut cpu).unwrap(), None);
        cpu.active.clear();
        assert_eq!(p.inject_routed(1, &mut cpu).unwrap(), Some(0x30));
    }

    #[test]
    fn pit_catchup_respects_irq0_busy_without_coalescing() {
        let mut platform = Platform::new();
        platform.initialize_firmware_state().unwrap();
        for (port, val) in [(0x43u16, 0x34u64), (0x40, 11932 & 0xFF), (0x40, 11932 >> 8)] {
            platform
                .write(port, AccessSize::Byte, val, Duration::ZERO)
                .unwrap();
        }
        platform.ioapic.write(0, AccessSize::Dword, 0x10).unwrap();
        platform
            .ioapic
            .write(0x10, AccessSize::Dword, 0x30)
            .unwrap();

        // While VP0 still has vector 0x30 busy (IRR/ISR), ticks stay queued.
        platform.advance_with_irq0_busy(Duration::from_millis(25), true);
        assert_eq!(platform.ioapic_timer_edges, 0);
        assert_eq!(platform.pending_timer_ticks, 2);
        assert!(platform.has_pending_timer_ticks());
        assert_eq!(platform.timer_irq0_vector(), Some(0x30));

        // Once VP0 retires 0x30, edges drain one at a time.
        platform.advance_with_irq0_busy(Duration::from_millis(25), false);
        assert_eq!(platform.ioapic_timer_edges, 1);
        assert_eq!(platform.pending_timer_ticks, 1);
        assert_eq!(platform.take_ioapic_interrupt(), Some(0x30));

        platform.advance_with_irq0_busy(Duration::from_millis(25), false);
        assert_eq!(platform.ioapic_timer_edges, 2);
        assert_eq!(platform.pending_timer_ticks, 0);
    }

    #[test]
    fn pit_catchup_preserves_missed_ticks_up_to_cap_and_drops_when_masked() {
        let mut platform = Platform::new();
        platform.initialize_firmware_state().unwrap();
        // Program channel 0 in mode 2 at 100 Hz (10 ms period: 11932 ticks).
        for (port, val) in [(0x43u16, 0x34u64), (0x40, 11932 & 0xFF), (0x40, 11932 >> 8)] {
            platform
                .write(port, AccessSize::Byte, val, Duration::ZERO)
                .unwrap();
        }
        // Unmask IO-APIC pin 0 with vector 0x30.
        platform.ioapic.write(0, AccessSize::Dword, 0x10).unwrap();
        platform
            .ioapic
            .write(0x10, AccessSize::Dword, 0x30)
            .unwrap();

        // Advance 35 ms -> 3 PIT ticks elapsed at once.
        platform.advance(Duration::from_millis(35));
        assert_eq!(platform.ioapic_timer_edges, 1);
        assert_eq!(platform.pending_timer_ticks, 2);
        assert_eq!(
            platform.next_deadline(Duration::from_millis(35)),
            Some(Duration::from_millis(35))
        );

        // Drain the 3 edges one by one as the guest acknowledges each.
        for expected_remaining in [1u32, 0] {
            assert_eq!(platform.take_ioapic_interrupt(), Some(0x30));
            platform.advance(Duration::from_millis(35));
            assert_eq!(platform.pending_timer_ticks, expected_remaining);
        }
        assert_eq!(platform.take_ioapic_interrupt(), Some(0x30));
        assert_eq!(platform.ioapic_timer_edges, 3);
        assert_eq!(platform.timer_dropped, 0);

        // Advance 1000 ms (100 ticks) -> capped at MAX_PENDING_TIMER_TICKS (32).
        platform.advance(Duration::from_millis(1035));
        assert_eq!(platform.pending_timer_ticks, MAX_PENDING_TIMER_TICKS - 1);
        assert!(platform.timer_dropped > 0);

        // Masking pin 0 clears backlog instead of storming on unmask.
        platform
            .ioapic
            .write(0x10, AccessSize::Dword, 0x1_0030)
            .unwrap();
        platform.advance(Duration::from_millis(1045));
        assert_eq!(platform.pending_timer_ticks, 0);
    }

    #[test]
    fn serial_output_is_drained_through_the_platform() {
        let mut platform = Platform::new();
        platform
            .write(0x3F8, AccessSize::Byte, u64::from(b'X'), Duration::ZERO)
            .unwrap();
        assert_eq!(platform.take_serial_output(), vec![b'X']);
        assert!(platform.take_serial_output().is_empty());
    }
}
