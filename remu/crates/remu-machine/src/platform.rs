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
    hypervisor::MmioDispatcher,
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

    /// Human-readable interrupt-routing state for boot diagnostics.
    pub fn diagnostics(&self) -> String {
        let mut message = format!(
            "ioapic: timer_edges={} acknowledged={} pending={:?} gsi0={:?} gsi4={:?}",
            self.ioapic_timer_edges,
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
        self.ioapic.set_line_level(u32::from(line), asserted);

        for region in &self.mmio_regions {
            if let Some((gsi, asserted)) = region.device.irq() {
                self.ioapic.set_line_level(gsi, asserted);
            }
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
            0x61 => self.read_port_61(size)?,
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
            0x61 => self.write_port_61(size, value)?,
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

    fn read_port_61(&mut self, size: AccessSize) -> Result<u64> {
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
        if self.pit.channel2_output() {
            value |= 0x20;
        }
        Ok(value)
    }

    fn write_port_61(&mut self, size: AccessSize, value: u64) -> Result<()> {
        if size != AccessSize::Byte {
            return Err(unsupported_size("port61", size));
        }
        self.timer2_gate = value & 0x01 != 0;
        self.speaker_data = value & 0x02 != 0;
        self.pit.set_gate(2, self.timer2_gate);
        Ok(())
    }

    /// Advances time-driven devices and pulses the timer IRQ line for every
    /// elapsed PIT output transition.
    pub fn advance(&mut self, now: Duration) {
        if now > self.last_now {
            self.last_now = now;
        }
        let ticks = self.pit.tick(now);
        if ticks > 0 {
            let entry = self.ioapic.entry_state(0);
            self.record(TraceEvent::Edge {
                pulses: ticks,
                entry,
            });
            // Edge-triggered controllers: a rising edge latches one request.
            // Drop the line again so the next tick produces a new edge.
            self.pic.set_irq_level(0, true);
            self.pic.set_irq_level(0, false);
            self.ioapic.set_line_level(0, true);
            self.ioapic.set_line_level(0, false);
            self.ioapic_timer_edges = self.ioapic_timer_edges.saturating_add(1);
        }
        self.sync_interrupts();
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
