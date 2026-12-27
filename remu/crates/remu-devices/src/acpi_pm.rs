//! ACPI power-management registers: PM1 status/enable/control and the 24-bit
//! ACPI PM timer.
//!
//! The PM timer is a free-running 3.579545 MHz counter (ACPI specification,
//! section 4.8.3). Linux uses it as a reference clock for TSC calibration and
//! optionally as a clocksource, so the counter must:
//!
//! - advance monotonically at exactly [`PM_TIMER_FREQUENCY`] modulo the 24-bit
//!   counter width,
//! - wrap at 2^24 without losing phase,
//! - return the reserved high byte as zero.
//!
//! The count is derived from the monotonic `now` supplied by the machine, so
//! the device is deterministic and unit-testable.

use std::time::Duration;

use remu_core::{
    error::{Error, Result},
    exit::AccessSize,
};

/// Frequency of the ACPI PM timer in Hz.
pub const PM_TIMER_FREQUENCY: u64 = 3_579_545;
/// Mask of the implemented 24 bits.
pub const PM_TIMER_MASK: u32 = 0x00FF_FFFF;
/// PM1 status register (16-bit, write-1-to-clear).
pub const PM1_STATUS_PORT: u16 = 0x0600;
/// PM1 enable register (16-bit).
pub const PM1_ENABLE_PORT: u16 = 0x0602;
/// PM1 control register (16-bit; bit 13 is SLP_EN).
pub const PM1_CONTROL_PORT: u16 = 0x0604;
/// PM timer register (32-bit read, 24 bits implemented).
pub const PM_TIMER_PORT: u16 = 0x0608;
/// First port handled by this device.
pub const PORT_START: u16 = 0x0600;
/// Last port handled by this device.
pub const PORT_END: u16 = 0x060B;

/// Bit 13 of the PM1 control register: sleep enable.
pub const PM1_CONTROL_SLEEP_ENABLE: u16 = 1 << 13;

/// The ACPI PM block of the virtual platform.
#[derive(Clone, Debug, Default)]
pub struct AcpiPm {
    status: u16,
    enable: u16,
    control: u16,
}

impl AcpiPm {
    /// Creates the device in power-on state.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns `true` if `port` is handled by this device.
    pub fn contains_port(port: u16) -> bool {
        (PORT_START..=PORT_END).contains(&port)
    }

    /// Reads one of the PM registers.
    pub fn read(&mut self, port: u16, size: AccessSize, now: Duration) -> Result<u64> {
        let lanes = if size == AccessSize::Qword {
            return Err(wide_access(size));
        } else {
            usize::from(size.bytes())
        };
        let mut value = 0u64;
        for offset in 0..lanes {
            let lane_port = port
                .checked_add(offset as u16)
                .ok_or_else(|| unexpected_port(u16::MAX))?;
            value |= u64::from(self.read_byte(lane_port, now)) << (8 * offset);
        }
        Ok(value)
    }

    /// Writes one of the PM registers.
    pub fn write(&mut self, port: u16, size: AccessSize, value: u64, _now: Duration) -> Result<()> {
        if size == AccessSize::Qword {
            return Err(wide_access(size));
        }
        for offset in 0..usize::from(size.bytes()) {
            let lane_port = port
                .checked_add(offset as u16)
                .ok_or_else(|| unexpected_port(u16::MAX))?;
            self.write_byte(lane_port, (value >> (8 * offset)) as u8);
        }
        Ok(())
    }

    /// The 24-bit PM timer count at `now`.
    pub fn timer_count(now: Duration) -> u32 {
        let nanos = now.as_nanos();
        let ticks = nanos * u128::from(PM_TIMER_FREQUENCY) / 1_000_000_000;
        (ticks & u128::from(PM_TIMER_MASK)) as u32
    }

    /// Current PM1 control register.
    pub fn control(&self) -> u16 {
        self.control
    }

    /// Current PM1 status register.
    pub fn status(&self) -> u16 {
        self.status
    }

    /// Whether the guest set SLP_EN in the PM1 control register.
    pub fn sleep_requested(&self) -> bool {
        self.control & PM1_CONTROL_SLEEP_ENABLE != 0
    }

    fn read_byte(&self, port: u16, now: Duration) -> u8 {
        match port {
            0x0600 => self.status as u8,
            0x0601 => (self.status >> 8) as u8,
            0x0602 => self.enable as u8,
            0x0603 => (self.enable >> 8) as u8,
            0x0604 => self.control as u8,
            0x0605 => (self.control >> 8) as u8,
            0x0606 | 0x0607 => 0,
            0x0608..=0x060B => {
                let shift = u32::from(port - PM_TIMER_PORT) * 8;
                (Self::timer_count(now) >> shift) as u8
            }
            _ => 0,
        }
    }

    fn write_byte(&mut self, port: u16, value: u8) {
        match port {
            // Status bits are write-1-to-clear.
            0x0600 => self.status &= !u16::from(value),
            0x0601 => self.status &= !(u16::from(value) << 8),
            0x0602 => self.enable = (self.enable & 0xFF00) | u16::from(value),
            0x0603 => self.enable = (self.enable & 0x00FF) | (u16::from(value) << 8),
            0x0604 => self.control = (self.control & 0xFF00) | u16::from(value),
            0x0605 => self.control = (self.control & 0x00FF) | (u16::from(value) << 8),
            _ => {}
        }
    }
}

fn wide_access(size: AccessSize) -> Error {
    Error::Device {
        device: "acpi-pm",
        details: format!("{size} accesses are not supported"),
    }
}

fn unexpected_port(port: u16) -> Error {
    Error::Device {
        device: "acpi-pm",
        details: format!("unexpected port {port:#x}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_dword(device: &mut AcpiPm, port: u16, now: Duration) -> u32 {
        device.read(port, AccessSize::Dword, now).unwrap() as u32
    }

    #[test]
    fn timer_advances_at_the_documented_frequency() {
        let mut device = AcpiPm::new();
        assert_eq!(read_dword(&mut device, PM_TIMER_PORT, Duration::ZERO), 0);
        assert_eq!(
            read_dword(&mut device, PM_TIMER_PORT, Duration::from_secs(1)),
            (PM_TIMER_FREQUENCY as u32) & PM_TIMER_MASK
        );
        assert_eq!(
            read_dword(&mut device, PM_TIMER_PORT, Duration::from_millis(100)),
            ((PM_TIMER_FREQUENCY / 10) as u32) & PM_TIMER_MASK
        );
    }

    #[test]
    fn timer_is_monotonic_within_a_wrap() {
        let base = Duration::from_secs(1);
        let a = AcpiPm::timer_count(base);
        let b = AcpiPm::timer_count(base + Duration::from_millis(100));
        let c = AcpiPm::timer_count(base + Duration::from_millis(200));
        assert!(a < b && b < c);
    }

    #[test]
    fn timer_wraps_at_24_bits() {
        // 2^24 / 3579545 Hz ~= 4.686 s
        let before = AcpiPm::timer_count(Duration::from_millis(4_600));
        let after = AcpiPm::timer_count(Duration::from_millis(4_800));
        assert!(before > after, "counter must wrap: {before} -> {after}");
        assert!(after < PM_TIMER_MASK);
        // The high byte is reserved and reads as zero.
        let raw = AcpiPm::timer_count(Duration::from_millis(4_800));
        assert_eq!(raw & 0xFF00_0000, 0);
    }

    #[test]
    fn timer_lanes_are_little_endian() {
        let now = Duration::from_millis(1234);
        let count = AcpiPm::timer_count(now);
        let mut device = AcpiPm::new();
        assert_eq!(read_dword(&mut device, PM_TIMER_PORT, now), count);
        for lane in 0..4u16 {
            let byte = device
                .read(PM_TIMER_PORT + lane, AccessSize::Byte, now)
                .unwrap() as u8;
            assert_eq!(byte, (count >> (8 * lane)) as u8);
        }
        let low_word = device.read(PM_TIMER_PORT, AccessSize::Word, now).unwrap();
        assert_eq!(low_word, u64::from(count & 0xFFFF));
    }

    #[test]
    fn status_is_write_one_to_clear() {
        let mut device = AcpiPm::new();
        device.status = 0xFFFF;
        device
            .write(PM1_STATUS_PORT, AccessSize::Word, 0x0005, Duration::ZERO)
            .unwrap();
        assert_eq!(device.status(), 0xFFFA);
    }

    #[test]
    fn enable_and_control_round_trip() {
        let mut device = AcpiPm::new();
        device
            .write(PM1_ENABLE_PORT, AccessSize::Word, 0x1234, Duration::ZERO)
            .unwrap();
        device
            .write(PM1_CONTROL_PORT, AccessSize::Word, 0x2001, Duration::ZERO)
            .unwrap();
        assert_eq!(
            device
                .read(PM1_ENABLE_PORT, AccessSize::Word, Duration::ZERO)
                .unwrap(),
            0x1234
        );
        assert_eq!(
            device
                .read(PM1_CONTROL_PORT, AccessSize::Word, Duration::ZERO)
                .unwrap(),
            0x2001
        );
        assert!(device.sleep_requested());
        assert_eq!(device.control(), 0x2001);
    }

    #[test]
    fn wide_access_is_rejected() {
        let mut device = AcpiPm::new();
        assert!(device
            .read(PM_TIMER_PORT, AccessSize::Qword, Duration::ZERO)
            .is_err());
        assert!(device
            .write(PM_TIMER_PORT, AccessSize::Qword, 0, Duration::ZERO)
            .is_err());
    }

    #[test]
    fn only_the_pm_window_is_claimed() {
        assert!(AcpiPm::contains_port(0x600));
        assert!(AcpiPm::contains_port(0x60B));
        assert!(!AcpiPm::contains_port(0x5FF));
        assert!(!AcpiPm::contains_port(0x60C));
    }
}
