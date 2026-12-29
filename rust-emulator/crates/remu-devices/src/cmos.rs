//! MC146818-compatible CMOS real-time clock (ports 0x70/0x71).
//!
//! The RTC keeps wall-clock time from a base [`SystemTime`] advanced by a
//! monotonic [`Instant`], so it keeps ticking even if the host clock jumps.
//! [`CmosRtc::set_time`] exists for tests and future snapshot restore.
//!
//! Register model: 0x00-0x09 time/date, 0x0A status A, 0x0B status B, 0x0C
//! status C (read clears), 0x0D status D, 0x32 century, everything else is
//! spare storage. Port 0x70 bit 7 masks NMIs; no NMI source exists yet.
//!
//! IRQ8 (update/periodic/alarm interrupts) is **not** wired in Phase 2:
//! status B interrupt-enable bits are accepted but never raise an interrupt,
//! and status C reads as zero. This is documented rather than silently
//! pretended.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use remu_core::{
    error::{Error, Result},
    exit::AccessSize,
};

const REG_SECONDS: u8 = 0x00;
const REG_MINUTES: u8 = 0x02;
const REG_HOURS: u8 = 0x04;
const REG_WEEKDAY: u8 = 0x06;
const REG_DAY: u8 = 0x07;
const REG_MONTH: u8 = 0x08;
const REG_YEAR: u8 = 0x09;
const REG_STATUS_A: u8 = 0x0A;
const REG_STATUS_B: u8 = 0x0B;
const REG_STATUS_C: u8 = 0x0C;
const REG_STATUS_D: u8 = 0x0D;
const REG_CENTURY: u8 = 0x32;

const STATUS_A_DEFAULT: u8 = 0x26;
const STATUS_B_24H: u8 = 0x02;
/// Status B data-mode bit: set means binary, clear means BCD.
const STATUS_B_BINARY: u8 = 0x04;
const STATUS_D_VALID: u8 = 0x80;

/// Port 0x70/0x71 CMOS RTC.
#[derive(Clone, Debug)]
pub struct CmosRtc {
    index: u8,
    nmi_mask: bool,
    base_time: SystemTime,
    base_instant: Instant,
    storage: [u8; 128],
    status_b: u8,
}

impl Default for CmosRtc {
    fn default() -> Self {
        Self::new()
    }
}

impl CmosRtc {
    /// Creates the RTC set to the current host time in 24-hour BCD mode.
    pub fn new() -> Self {
        Self::with_time(SystemTime::now())
    }

    /// Creates the RTC set to a given time.
    pub fn with_time(time: SystemTime) -> Self {
        let mut storage = [0u8; 128];
        storage[REG_STATUS_A as usize] = STATUS_A_DEFAULT;
        storage[REG_STATUS_D as usize] = STATUS_D_VALID;
        Self {
            index: 0,
            nmi_mask: false,
            base_time: time,
            base_instant: Instant::now(),
            storage,
            status_b: STATUS_B_24H,
        }
    }

    /// Re-sets the RTC to `time`.
    pub fn set_time(&mut self, time: SystemTime) {
        self.base_time = time;
        self.base_instant = Instant::now();
    }

    /// Returns `true` if `port` is handled by this device.
    pub fn contains_port(port: u16) -> bool {
        port == 0x70 || port == 0x71
    }

    /// Reads the index register (0x70) or the selected data register (0x71).
    pub fn read(&mut self, port: u16, size: AccessSize) -> Result<u64> {
        require_byte("cmos", size)?;
        match port {
            0x70 => Ok(u64::from(self.index)),
            0x71 => {
                let value = self.read_register(self.index & 0x7F);
                if self.index & 0x7F == REG_STATUS_C {
                    self.storage[REG_STATUS_C as usize] = 0;
                }
                Ok(u64::from(value))
            }
            other => Err(unexpected_port(other)),
        }
    }

    /// Writes the index register (0x70) or the selected data register (0x71).
    pub fn write(&mut self, port: u16, size: AccessSize, value: u64) -> Result<()> {
        require_byte("cmos", size)?;
        let value = value as u8;
        match port {
            0x70 => {
                self.nmi_mask = value & 0x80 != 0;
                self.index = value & 0x7F;
                Ok(())
            }
            0x71 => {
                let index = self.index & 0x7F;
                if index == REG_STATUS_B {
                    self.status_b = value;
                } else if index == REG_STATUS_A {
                    // Rate select / divider are accepted verbatim; the update
                    // cycle model does not depend on them yet.
                    self.storage[index as usize] = value;
                } else if index != REG_STATUS_C && index != REG_STATUS_D {
                    self.storage[index as usize] = value;
                }
                Ok(())
            }
            other => Err(unexpected_port(other)),
        }
    }

    /// Restores the power-on state (host time, BCD, 24-hour mode).
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// Current NMI mask (port 0x70 bit 7, `true` = masked).
    pub fn nmi_mask(&self) -> bool {
        self.nmi_mask
    }

    fn read_register(&self, index: u8) -> u8 {
        match index {
            REG_SECONDS | REG_MINUTES | REG_HOURS | REG_WEEKDAY | REG_DAY | REG_MONTH
            | REG_YEAR | REG_CENTURY => self.read_time_register(index),
            REG_STATUS_A => {
                // Update-in-progress for the last two milliseconds of a second.
                let subsecond_ms = self
                    .now()
                    .duration_since(UNIX_EPOCH)
                    .map(|duration| duration.subsec_millis())
                    .unwrap_or(0);
                let uip = if subsecond_ms >= 998 { 0x80 } else { 0x00 };
                uip | self.storage[REG_STATUS_A as usize]
            }
            REG_STATUS_B => self.status_b,
            REG_STATUS_C => self.storage[REG_STATUS_C as usize],
            REG_STATUS_D => self.storage[REG_STATUS_D as usize],
            _ => self.storage[index as usize],
        }
    }

    fn read_time_register(&self, index: u8) -> u8 {
        let duration = self
            .now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or(Duration::ZERO);
        let total_seconds = duration.as_secs();
        let days = (total_seconds / 86_400) as i64;
        let seconds_of_day = total_seconds % 86_400;
        let hours = (seconds_of_day / 3600) as u32;
        let minutes = ((seconds_of_day % 3600) / 60) as u32;
        let seconds = (seconds_of_day % 60) as u32;
        let (year, month, day) = civil_from_days(days);
        // 1970-01-01 was a Thursday (4 with Sunday = 0).
        let weekday = ((days + 4).rem_euclid(7)) as u32;

        let bcd = self.status_b & STATUS_B_BINARY == 0;
        let hour_register = if self.status_b & STATUS_B_24H != 0 {
            encode(hours, bcd)
        } else {
            let (hour12, pm) = match hours {
                0 => (12, false),
                1..=12 => (hours, false),
                _ => (hours - 12, true),
            };
            encode(hour12, bcd) | if pm { 0x80 } else { 0 }
        };

        match index {
            REG_SECONDS => encode(seconds, bcd),
            REG_MINUTES => encode(minutes, bcd),
            REG_HOURS => hour_register,
            REG_WEEKDAY => encode(weekday + 1, bcd),
            REG_DAY => encode(day, bcd),
            REG_MONTH => encode(month, bcd),
            REG_YEAR => encode((year % 100) as u32, bcd),
            REG_CENTURY => encode((year / 100) as u32, bcd),
            _ => 0,
        }
    }

    fn now(&self) -> SystemTime {
        self.base_time + self.base_instant.elapsed()
    }
}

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

fn unexpected_port(port: u16) -> Error {
    Error::Device {
        device: "cmos",
        details: format!("unexpected port {port:#x}"),
    }
}

/// Encodes a binary value as BCD when requested.
fn encode(value: u32, bcd: bool) -> u8 {
    if bcd {
        let tens = (value / 10) % 10;
        let units = value % 10;
        ((tens << 4) | units) as u8
    } else {
        value as u8
    }
}

/// Converts days since 1970-01-01 into a civil date (Howard Hinnant's algorithm).
fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let day = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let month = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    let year = if month <= 2 { y + 1 } else { y };
    (year as i32, month as u32, day as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unix(seconds: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(seconds)
    }

    #[test]
    fn civil_conversion_matches_known_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(19_723), (2024, 1, 1)); // 2024-01-01
        assert_eq!(civil_from_days(20_454), (2026, 1, 1)); // 2026-01-01
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
    }

    #[test]
    fn index_register_and_nmi_mask() {
        let mut rtc = CmosRtc::new();
        rtc.write(0x70, AccessSize::Byte, 0x80 | 0x0B).unwrap();
        assert!(rtc.nmi_mask());
        assert_eq!(rtc.read(0x70, AccessSize::Byte).unwrap(), 0x0B);
    }

    #[test]
    fn time_registers_encode_known_bcd_date() {
        // 2024-02-29 13:05:09 UTC
        let time = unix(1_709_211_909);
        let mut rtc = CmosRtc::with_time(time);
        let read = |rtc: &mut CmosRtc, index: u8| {
            rtc.write(0x70, AccessSize::Byte, u64::from(index)).unwrap();
            rtc.read(0x71, AccessSize::Byte).unwrap() as u8
        };
        assert_eq!(read(&mut rtc, REG_SECONDS), 0x09);
        assert_eq!(read(&mut rtc, REG_MINUTES), 0x05);
        assert_eq!(read(&mut rtc, REG_HOURS), 0x13);
        assert_eq!(read(&mut rtc, REG_DAY), 0x29);
        assert_eq!(read(&mut rtc, REG_MONTH), 0x02);
        assert_eq!(read(&mut rtc, REG_YEAR), 0x24);
        assert_eq!(read(&mut rtc, REG_CENTURY), 0x20);
    }

    #[test]
    fn binary_mode_is_honoured() {
        let time = unix(1_709_211_909);
        let mut rtc = CmosRtc::with_time(time);
        rtc.write(0x70, AccessSize::Byte, u64::from(REG_STATUS_B))
            .unwrap();
        rtc.write(
            0x71,
            AccessSize::Byte,
            u64::from(STATUS_B_24H | STATUS_B_BINARY),
        )
        .unwrap();
        rtc.write(0x70, AccessSize::Byte, u64::from(REG_HOURS))
            .unwrap();
        assert_eq!(rtc.read(0x71, AccessSize::Byte).unwrap(), 13);
    }

    #[test]
    fn status_d_reports_valid_time() {
        let mut rtc = CmosRtc::new();
        rtc.write(0x70, AccessSize::Byte, u64::from(REG_STATUS_D))
            .unwrap();
        assert_eq!(rtc.read(0x71, AccessSize::Byte).unwrap() & 0x80, 0x80);
    }

    #[test]
    fn status_c_read_clears_flags() {
        let mut rtc = CmosRtc::new();
        rtc.storage[REG_STATUS_C as usize] = 0x40;
        rtc.write(0x70, AccessSize::Byte, u64::from(REG_STATUS_C))
            .unwrap();
        assert_eq!(rtc.read(0x71, AccessSize::Byte).unwrap(), 0x40);
        rtc.write(0x70, AccessSize::Byte, u64::from(REG_STATUS_C))
            .unwrap();
        assert_eq!(rtc.read(0x71, AccessSize::Byte).unwrap(), 0);
    }

    #[test]
    fn set_time_changes_the_read_date() {
        let mut rtc = CmosRtc::with_time(unix(0));
        rtc.write(0x70, AccessSize::Byte, u64::from(REG_YEAR))
            .unwrap();
        assert_eq!(rtc.read(0x71, AccessSize::Byte).unwrap(), 0x70);
        rtc.set_time(unix(1_709_211_909));
        rtc.write(0x70, AccessSize::Byte, u64::from(REG_YEAR))
            .unwrap();
        assert_eq!(rtc.read(0x71, AccessSize::Byte).unwrap(), 0x24);
    }

    #[test]
    fn wide_access_is_rejected() {
        let mut rtc = CmosRtc::new();
        assert!(rtc.read(0x71, AccessSize::Word).is_err());
        assert!(rtc.write(0x70, AccessSize::Dword, 0).is_err());
    }
}
