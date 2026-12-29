//! Small legacy port devices.
//!
//! - diagnostic port `0x80`,
//! - fast A20 gate `0x92`,
//! - i8042 keyboard-controller stub (`0x60`/`0x64`),
//! - PCI configuration-space stub (`0xCF8`-`0xCFB`/`0xCFC`-`0xCFF`),
//! - reset control `0xCF9`,
//! - test-exit device at `0xF4` used by the initramfs init program.
//!
//! Each device exposes `contains_port`/`read`/`write` like the larger chips. The
//! PCI stub reports "no devices" (all ones) rather than pretending a host bridge
//! exists; the keyboard stub reports empty buffers and never fabricates input.

use remu_core::{
    error::{Error, Result},
    exit::AccessSize,
};

fn require_byte(device: &'static str, size: AccessSize) -> Result<()> {
    if size == AccessSize::Byte {
        Ok(())
    } else {
        Err(Error::Device {
            device,
            details: format!("only byte accesses are supported, got {size}"),
        })
    }
}

/// Diagnostic port `0x80` (POST code latch).
#[derive(Clone, Debug, Default)]
pub struct Port80 {
    last: u8,
}

impl Port80 {
    /// The port number.
    pub const PORT: u16 = 0x80;

    /// Creates the device.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns `true` if `port` is handled by this device.
    pub fn contains_port(port: u16) -> bool {
        port == Self::PORT
    }

    /// Reads the last written POST code.
    pub fn read(&mut self, size: AccessSize) -> Result<u64> {
        require_byte("port80", size)?;
        Ok(u64::from(self.last))
    }

    /// Latches a POST code.
    pub fn write(&mut self, size: AccessSize, value: u64) -> Result<()> {
        require_byte("port80", size)?;
        self.last = value as u8;
        Ok(())
    }

    /// Last latched POST code.
    pub fn last(&self) -> u8 {
        self.last
    }
}

/// Fast A20 gate at port `0x92`.
#[derive(Clone, Debug, Default)]
pub struct A20Gate {
    enabled: bool,
}

impl A20Gate {
    /// The port number.
    pub const PORT: u16 = 0x92;

    /// Creates the device with the gate enabled (the state after a modern
    /// bootloader has already entered protected mode).
    pub fn new() -> Self {
        Self { enabled: true }
    }

    /// Returns `true` if `port` is handled by this device.
    pub fn contains_port(port: u16) -> bool {
        port == Self::PORT
    }

    /// Reads the gate state (bit 1).
    pub fn read(&mut self, size: AccessSize) -> Result<u64> {
        require_byte("a20", size)?;
        Ok(if self.enabled { 0x02 } else { 0x00 })
    }

    /// Writes the gate state (bit 1); bit 0 requests a fast reset and is
    /// ignored here (reset control is a separate device).
    pub fn write(&mut self, size: AccessSize, value: u64) -> Result<()> {
        require_byte("a20", size)?;
        self.enabled = value & 0x02 != 0;
        Ok(())
    }

    /// Whether address line 20 is enabled.
    pub fn enabled(&self) -> bool {
        self.enabled
    }
}

/// Minimal i8042 keyboard-controller stub.
///
/// No keyboard is attached: the output buffer is always empty and the status
/// register reports an empty input/output buffer with the system flag set. The
/// controller command byte can still be read and written, and a `0xFE` reset
/// pulse is recorded so the machine can report it.
#[derive(Clone, Debug)]
pub struct KeyboardController {
    command: u8,
    pending_output: Option<u8>,
    reset_requested: bool,
}

impl KeyboardController {
    /// Data port.
    pub const DATA_PORT: u16 = 0x60;
    /// Status/command port.
    pub const STATUS_PORT: u16 = 0x64;
    /// Status value with empty input and output buffers and the system flag set.
    pub const STATUS_EMPTY: u8 = 0x14;

    /// Creates the stub.
    pub fn new() -> Self {
        Self {
            command: 0x45,
            pending_output: None,
            reset_requested: false,
        }
    }

    /// Returns `true` if `port` is handled by this device.
    pub fn contains_port(port: u16) -> bool {
        port == Self::DATA_PORT || port == Self::STATUS_PORT
    }

    /// Reads the data or status port.
    pub fn read(&mut self, port: u16, size: AccessSize) -> Result<u64> {
        require_byte("i8042", size)?;
        match port {
            Self::STATUS_PORT => Ok(u64::from(Self::STATUS_EMPTY)),
            Self::DATA_PORT => Ok(u64::from(self.pending_output.take().unwrap_or(0))),
            other => Err(Error::Device {
                device: "i8042",
                details: format!("unexpected port {other:#x}"),
            }),
        }
    }

    /// Writes the data or command port.
    pub fn write(&mut self, port: u16, size: AccessSize, value: u64) -> Result<()> {
        require_byte("i8042", size)?;
        let value = value as u8;
        match port {
            Self::STATUS_PORT => match value {
                0x20 => self.pending_output = Some(self.command),
                0x60 => self.command = value,
                0xFE => self.reset_requested = true,
                _ => {}
            },
            Self::DATA_PORT => self.command = value,
            other => {
                return Err(Error::Device {
                    device: "i8042",
                    details: format!("unexpected port {other:#x}"),
                });
            }
        }
        Ok(())
    }

    /// Takes a pending reset request (`0xFE` command).
    pub fn take_reset_request(&mut self) -> bool {
        std::mem::take(&mut self.reset_requested)
    }
}

impl Default for KeyboardController {
    fn default() -> Self {
        Self::new()
    }
}

/// PCI configuration-space stub for a platform without a PCI host bridge.
///
/// Reads of the data window return all ones ("no such device") and writes are
/// discarded. The address register is kept so diagnostics can show what the
/// guest probed.
#[derive(Clone, Debug, Default)]
pub struct PciConfigStub {
    address: u32,
}

impl PciConfigStub {
    /// First address-register port.
    pub const ADDRESS_BASE: u16 = 0xCF8;
    /// First data-register port.
    pub const DATA_BASE: u16 = 0xCFC;

    /// Creates the stub.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns `true` if `port` is handled by this device.
    pub fn contains_port(port: u16) -> bool {
        (Self::ADDRESS_BASE..Self::ADDRESS_BASE + 8).contains(&port)
            || (Self::DATA_BASE..Self::DATA_BASE + 4).contains(&port)
    }

    /// Reads the address or data register.
    pub fn read(&mut self, port: u16, size: AccessSize) -> Result<u64> {
        if size != AccessSize::Dword {
            return Err(Error::Device {
                device: "pci-config",
                details: format!("only dword accesses are supported, got {size}"),
            });
        }
        match port {
            Self::ADDRESS_BASE..=0xCFB => Ok(u64::from(self.address)),
            Self::DATA_BASE..=0xCFF => Ok(u64::from(u32::MAX)),
            other => Err(Error::Device {
                device: "pci-config",
                details: format!("unexpected port {other:#x}"),
            }),
        }
    }

    /// Writes the address register; data writes are discarded.
    pub fn write(&mut self, port: u16, size: AccessSize, value: u64) -> Result<()> {
        if size != AccessSize::Dword {
            return Err(Error::Device {
                device: "pci-config",
                details: format!("only dword accesses are supported, got {size}"),
            });
        }
        match port {
            Self::ADDRESS_BASE..=0xCFB => {
                self.address = value as u32;
                Ok(())
            }
            Self::DATA_BASE..=0xCFF => Ok(()),
            other => Err(Error::Device {
                device: "pci-config",
                details: format!("unexpected port {other:#x}"),
            }),
        }
    }

    /// Last value written to the address register.
    pub fn address(&self) -> u32 {
        self.address
    }
}

/// Reset-control register at port `0xCF9`.
#[derive(Clone, Debug, Default)]
pub struct ResetControl {
    last_value: u8,
}

impl ResetControl {
    /// The port number.
    pub const PORT: u16 = 0xCF9;

    /// Creates the device.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns `true` if `port` is handled by this device.
    pub fn contains_port(port: u16) -> bool {
        port == Self::PORT
    }

    /// Writes the reset register; bit 2 requests a reset in the Intel chipset
    /// programming model.
    pub fn write(&mut self, size: AccessSize, value: u64) -> Result<()> {
        require_byte("reset-control", size)?;
        self.last_value = value as u8;
        Ok(())
    }

    /// Last written value.
    pub fn last_value(&self) -> u8 {
        self.last_value
    }
    /// Takes the last written value, clearing the reset request state.
    pub fn take_reset_request(&mut self) -> bool {
        let value = std::mem::take(&mut self.last_value);
        value & 0x04 != 0
    }
}

/// Test-exit device at port `0xF4`.
///
/// Writing a byte records the exit code and asks the machine to stop. This is
/// the deterministic shutdown path used by the initramfs init program; it is
/// modelled after QEMU's `isa-debug-exit` device but has its own simple ABI:
/// the written byte is the process exit code (0 = success).
#[derive(Clone, Debug, Default)]
pub struct TestExit {
    request: Option<u8>,
}

impl TestExit {
    /// The port number.
    pub const PORT: u16 = 0xF4;

    /// Creates the device.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns `true` if `port` is handled by this device.
    pub fn contains_port(port: u16) -> bool {
        port == Self::PORT
    }

    /// Records an exit request.
    pub fn write(&mut self, size: AccessSize, value: u64) -> Result<()> {
        require_byte("test-exit", size)?;
        self.request = Some(value as u8);
        Ok(())
    }

    /// Takes the pending exit code.
    pub fn take_request(&mut self) -> Option<u8> {
        self.request.take()
    }

    /// Pending exit code, if any.
    pub fn request(&self) -> Option<u8> {
        self.request
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn port80_latches_values() {
        let mut port = Port80::new();
        assert!(Port80::contains_port(0x80));
        assert!(!Port80::contains_port(0x81));
        port.write(AccessSize::Byte, 0x42).unwrap();
        assert_eq!(port.last(), 0x42);
        assert_eq!(port.read(AccessSize::Byte).unwrap(), 0x42);
        assert!(port.write(AccessSize::Word, 0).is_err());
    }

    #[test]
    fn a20_gate_tracks_bit_one() {
        let mut gate = A20Gate::new();
        assert!(gate.enabled());
        gate.write(AccessSize::Byte, 0).unwrap();
        assert!(!gate.enabled());
        assert_eq!(gate.read(AccessSize::Byte).unwrap(), 0);
        gate.write(AccessSize::Byte, 0x02).unwrap();
        assert!(gate.enabled());
    }

    #[test]
    fn keyboard_status_is_empty_and_command_byte_round_trips() {
        let mut controller = KeyboardController::new();
        assert_eq!(controller.read(0x64, AccessSize::Byte).unwrap(), 0x14);
        controller.write(0x64, AccessSize::Byte, 0x20).unwrap();
        let command = controller.read(0x60, AccessSize::Byte).unwrap();
        assert_eq!(command, 0x45);
        assert_eq!(controller.read(0x60, AccessSize::Byte).unwrap(), 0);
    }

    #[test]
    fn keyboard_records_reset_pulse() {
        let mut controller = KeyboardController::new();
        controller.write(0x64, AccessSize::Byte, 0xFE).unwrap();
        assert!(controller.take_reset_request());
        assert!(!controller.take_reset_request());
    }

    #[test]
    fn pci_stub_reports_no_devices() {
        let mut pci = PciConfigStub::new();
        pci.write(0xCF8, AccessSize::Dword, 0x8000_0000).unwrap();
        assert_eq!(pci.address(), 0x8000_0000);
        assert_eq!(pci.read(0xCF8, AccessSize::Dword).unwrap(), 0x8000_0000);
        assert_eq!(pci.read(0xCFC, AccessSize::Dword).unwrap(), 0xFFFF_FFFF);
        assert!(pci.read(0xCFC, AccessSize::Byte).is_err());
    }

    #[test]
    fn reset_control_detects_reset_bit() {
        let mut reset = ResetControl::new();
        reset.write(AccessSize::Byte, 0x02).unwrap();
        assert!(!reset.take_reset_request());
        reset.write(AccessSize::Byte, 0x06).unwrap();
        assert!(reset.take_reset_request());
        assert!(!reset.take_reset_request());
    }

    #[test]
    fn test_exit_records_and_takes_request() {
        let mut exit = TestExit::new();
        assert!(TestExit::contains_port(0xF4));
        exit.write(AccessSize::Byte, 7).unwrap();
        assert_eq!(exit.request(), Some(7));
        assert_eq!(exit.take_request(), Some(7));
        assert_eq!(exit.take_request(), None);
    }
}
