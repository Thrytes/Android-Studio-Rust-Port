//! 8254 programmable interval timer.
//!
//! # Interface contract
//!
//! ```ignore
//! impl Pit8254 {
//!     pub fn new() -> Self;
//!     pub fn contains_port(port: u16) -> bool;                  // 0x40..=0x43
//!     pub fn read(&mut self, port: u16, size: AccessSize, now: Duration) -> Result<u64>;
//!     pub fn write(&mut self, port: u16, size: AccessSize, value: u64, now: Duration) -> Result<()>;
//!     /// Number of channel-0 output pulses (IRQ0 edges) since the previous call.
//!     pub fn tick(&mut self, now: Duration) -> u32;
//!     /// Absolute time of the next channel-0 output pulse.
//!     pub fn next_transition(&self, now: Duration) -> Option<Duration>;
//!     /// Channel 2 output level, used by the PC speaker path and calibration.
//!     pub fn channel2_output(&self) -> bool;
//!     /// GATE input of one channel, driven by port 0x61 bits 0/1.
//!     pub fn set_gate(&mut self, channel: u8, enabled: bool);
//!     pub fn reset(&mut self);
//! }
//! ```
//!
//! `now` is a monotonic host duration supplied by the machine, which keeps the
//! device deterministic and unit-testable. Modes 0-5, latch commands, channel 2
//! gate control (port 0x61 is handled by the machine) and the 1.193182 MHz
//! input clock must be modelled closely enough for Linux's TSC/PIT
//! calibration.
//!
//! # Model
//!
//! The timer is clocked at 1.193182 MHz and evaluated lazily: every method
//! derives the counter value and output level from the monotonic `now`
//! duration, so there is no background thread, no sleeping and no wall clock.
//!
//! - A *pulse* is the event that raises IRQ0: the period wrap of modes 2 and 3
//!   and the terminal count of modes 0, 1, 4 and 5. The one-clock OUT low time
//!   of mode 2 is reported as the wrap itself, and the strobe of modes 4 and 5
//!   is reported at terminal count; the exact sub-clock shape of OUT is only
//!   modelled for mode 3, where it is a square wave.
//! - GATE follows the 8254: it enables counting in modes 0, 2, 3 and 4, pauses
//!   counting in modes 0 and 4, forces OUT high and restarts the period in
//!   modes 2 and 3, and triggers the one-shot of modes 1 and 5 on a rising
//!   edge. [`Pit8254::set_gate`] carries no timestamp, so a gate change is
//!   applied at the most recent `now` the device has observed.
//! - Reading a counter returns the live count, in BCD when the channel counts
//!   in BCD. After terminal count the counter wraps like the hardware. Latch
//!   and read-back snapshots stay stable across the byte reads of a lo/hi
//!   sequence.
//! - The control port is write-only; reads return the floating bus value
//!   `0xFF`.
//! - Only byte accesses are accepted; wider accesses return [`Error::Device`].

use std::time::Duration;

use remu_core::{
    error::{Error, Result},
    exit::AccessSize,
};

/// Input clock of the PC's 8254 in hertz (1.193182 MHz).
const CLOCK_HZ: u64 = 1_193_182;

/// Nanoseconds in one second.
const NANOS_PER_SECOND: u64 = 1_000_000_000;

/// Number of counters in the 8254.
const CHANNEL_COUNT: usize = 3;

/// First I/O port of the data registers (channel 0).
const DATA_PORT_BASE: u16 = 0x40;

/// I/O port of the control word register.
const CONTROL_PORT: u16 = 0x43;

/// Device name used in [`Error::Device`] messages.
const DEVICE: &str = "pit8254";

/// Value returned when reading the write-only control port.
const FLOATING_BUS: u8 = 0xFF;

/// Number of ticks elapsed between `from` and `to`, rounded down.
///
/// `Duration` counts nanoseconds while the 8254 counts 1.193182 MHz periods,
/// so one tick is about 838 ns and the conversion necessarily truncates.
fn ticks_between(from: Duration, to: Duration) -> u64 {
    let nanos = to.saturating_sub(from).as_nanos();
    let ticks = nanos * u128::from(CLOCK_HZ) / u128::from(NANOS_PER_SECOND);
    ticks.min(u128::from(u64::MAX)) as u64
}

/// Duration of `ticks` 8254 clock periods in nanoseconds, rounded up.
///
/// Rounding up guarantees that the returned duration is never earlier than
/// the tick it describes: feeding it back through [`ticks_between`] yields at
/// least `ticks`.
fn ticks_to_nanos(ticks: u64) -> Option<u64> {
    let nanos = u128::from(ticks)
        .checked_mul(u128::from(NANOS_PER_SECOND))?
        .div_ceil(u128::from(CLOCK_HZ));
    u64::try_from(nanos).ok()
}

/// Decodes a 4-digit BCD value into its decimal value.
///
/// Invalid digits (nibbles above 9) are treated as digits, which keeps the
/// conversion total for any guest-written value.
fn bcd_to_binary(value: u16) -> u32 {
    let mut result = 0;
    for shift in (0..4).rev() {
        result = result * 10 + u32::from((value >> (shift * 4)) & 0x000F);
    }
    result
}

/// Encodes a decimal value as 4-digit BCD.
///
/// Values of 10000 or more are not representable in four decades and encode
/// as zero, matching the hardware's 0000 representation of 10000.
fn binary_to_bcd(value: u32) -> u16 {
    if value >= 10_000 {
        return 0;
    }
    let mut remaining = value as u16;
    let mut result = 0;
    for shift in 0..4 {
        result |= (remaining % 10) << (shift * 4);
        remaining /= 10;
    }
    result
}

/// How a 16-bit count is split across byte accesses (`RW1 RW0`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AccessMode {
    /// Least significant byte only.
    Lobyte,
    /// Most significant byte only.
    Hibyte,
    /// Least significant byte first, then most significant byte.
    LoHi,
}

impl AccessMode {
    /// Decodes the `RW1 RW0` field; the caller handles `0` (latch) first.
    fn from_bits(bits: u8) -> Self {
        match bits {
            1 => Self::Lobyte,
            2 => Self::Hibyte,
            _ => Self::LoHi,
        }
    }

    /// Encodes the mode for the read-back status byte.
    fn status_bits(self) -> u8 {
        match self {
            Self::Lobyte => 1,
            Self::Hibyte => 2,
            Self::LoHi => 3,
        }
    }
}

/// Position inside a two-byte lo/hi sequence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BytePhase {
    /// The next byte is the least significant one.
    Low,
    /// The next byte is the most significant one.
    High,
}

/// Programmed state and lazy timing state of one 8254 counter.
///
/// Time is never advanced in a loop: `origin` anchors the current counting
/// segment and everything else is derived from `now - origin`.
#[derive(Clone, Copy, Debug)]
struct Channel {
    /// Operating mode, 0-5 (modes 6 and 7 are folded into 2 and 3).
    mode: u8,
    /// How the count register is split across byte accesses.
    access: AccessMode,
    /// `true` when the counter counts in BCD.
    bcd: bool,
    /// GATE input level.
    gate: bool,
    /// Count register as last written by the guest.
    count_register: u16,
    /// Count currently loaded into the counting element.
    loaded: u16,
    /// `true` until a count is loaded after a control word write.
    null_count: bool,
    /// Next byte to accept for a lo/hi write.
    write_phase: BytePhase,
    /// Low byte held between the two writes of a lo/hi sequence.
    write_latch: u8,
    /// Next byte to return for a lo/hi read of the running counter.
    read_phase: BytePhase,
    /// Count snapshot taken by a latch or read-back command.
    latched_count: Option<u16>,
    /// Access mode in effect when the count was latched.
    latched_access: AccessMode,
    /// Next byte of the latched count to return.
    latched_phase: BytePhase,
    /// Status byte latched by the read-back command.
    latched_status: Option<u8>,
    /// `true` once a count has been programmed.
    armed: bool,
    /// Modes 1 and 5 start on a GATE rising edge.
    triggered: bool,
    /// Start of the current counting segment.
    origin: Duration,
    /// Ticks consumed at `origin` in the current cycle.
    phase: u64,
    /// Pulses produced before `origin`.
    pulse_base: u64,
    /// Whether the single pulse of a one-shot was folded into `pulse_base`.
    pulse_folded: bool,
    /// Channel-0 pulses already returned by `tick`.
    reported: u64,
}

impl Channel {
    /// Power-on state: mode 0, no count loaded, gate low.
    fn new() -> Self {
        Self {
            mode: 0,
            access: AccessMode::LoHi,
            bcd: false,
            gate: false,
            count_register: 0,
            loaded: 0,
            null_count: true,
            write_phase: BytePhase::Low,
            write_latch: 0,
            read_phase: BytePhase::Low,
            latched_count: None,
            latched_access: AccessMode::LoHi,
            latched_phase: BytePhase::Low,
            latched_status: None,
            armed: false,
            triggered: false,
            origin: Duration::ZERO,
            phase: 0,
            pulse_base: 0,
            pulse_folded: false,
            reported: 0,
        }
    }

    /// Effective period of the loaded count, in clock ticks.
    ///
    /// A count of zero means 65536 (or 10000 in BCD), and BCD counts are
    /// decoded to their decimal value.
    fn period(&self) -> u64 {
        if self.bcd {
            match bcd_to_binary(self.loaded) {
                0 => 10_000,
                value => u64::from(value),
            }
        } else if self.loaded == 0 {
            65_536
        } else {
            u64::from(self.loaded)
        }
    }

    /// `true` when the counter currently advances with the clock.
    fn counting(&self) -> bool {
        if !self.armed {
            return false;
        }
        match self.mode {
            // Once triggered, modes 1 and 5 run to completion regardless of GATE.
            1 | 5 => self.triggered,
            // Modes 0, 2, 3 and 4 count only while GATE is high.
            _ => self.gate,
        }
    }

    /// Ticks consumed since the count became active.
    fn consumed(&self, now: Duration) -> u64 {
        if !self.armed {
            return 0;
        }
        if self.counting() {
            self.phase.saturating_add(ticks_between(self.origin, now))
        } else {
            self.phase
        }
    }

    /// Total pulses produced by the channel since power-on.
    fn pulses_total(&self, now: Duration) -> u64 {
        let consumed = self.consumed(now);
        let period = self.period();
        let extra = match self.mode {
            2 | 3 => consumed / period,
            0 | 1 | 4 | 5 => u64::from(!self.pulse_folded && self.armed && consumed >= period),
            _ => 0,
        };
        self.pulse_base.saturating_add(extra)
    }

    /// Folds the elapsed ticks into `phase`/`pulse_base` and re-anchors at `now`.
    ///
    /// Called on discrete events (count load, trigger, gate change, control
    /// word) so that a paused or restarted counter keeps its pulse history.
    /// The sub-tick remainder at the event is dropped, which is below the
    /// resolution of the device.
    fn rebase(&mut self, now: Duration) {
        let consumed = self.consumed(now);
        let period = self.period();
        match self.mode {
            2 | 3 => {
                self.pulse_base = self.pulse_base.saturating_add(consumed / period);
                self.phase = consumed % period;
            }
            0 | 1 | 4 | 5 => {
                if !self.pulse_folded && self.armed && consumed >= period {
                    self.pulse_base = self.pulse_base.saturating_add(1);
                    self.pulse_folded = true;
                }
                self.phase = consumed;
            }
            _ => self.phase = consumed,
        }
        self.origin = now;
    }

    /// Loads the count register into the counting element at `now`.
    fn load(&mut self, now: Duration) {
        self.rebase(now);
        self.loaded = self.count_register;
        self.null_count = false;
        self.armed = true;
        self.origin = now;
        self.phase = 0;
        self.pulse_folded = false;
        self.triggered = false;
        if matches!(self.mode, 1 | 5) && self.gate {
            self.trigger(now);
        }
    }

    /// Starts a modes 1/5 one-shot.
    fn trigger(&mut self, now: Duration) {
        self.rebase(now);
        self.origin = now;
        self.phase = 0;
        self.pulse_folded = false;
        self.triggered = true;
    }

    /// Applies a GATE change at `now`.
    fn set_gate(&mut self, enabled: bool, now: Duration) {
        if self.gate == enabled {
            return;
        }
        self.rebase(now);
        self.gate = enabled;
        match self.mode {
            1 | 5 => {
                if enabled && self.armed {
                    self.trigger(now);
                }
            }
            2 | 3 => {
                // GATE low forces OUT high and resets the counter; a high
                // GATE restarts the period from the beginning.
                self.phase = 0;
                self.origin = now;
            }
            _ => {}
        }
    }

    /// Accepts one byte of a count write.
    fn write_count(&mut self, byte: u8, now: Duration) {
        match self.access {
            AccessMode::Lobyte => {
                self.count_register = u16::from(byte);
                self.load(now);
            }
            AccessMode::Hibyte => {
                self.count_register = u16::from(byte) << 8;
                self.load(now);
            }
            AccessMode::LoHi => {
                if self.write_phase == BytePhase::Low {
                    self.write_latch = byte;
                    self.write_phase = BytePhase::High;
                } else {
                    self.count_register = u16::from(self.write_latch) | (u16::from(byte) << 8);
                    self.write_phase = BytePhase::Low;
                    self.load(now);
                }
            }
        }
    }

    /// Snapshots the running count for a latch or read-back command.
    ///
    /// A second latch is ignored until the first snapshot has been read, as
    /// on the hardware.
    fn latch_count(&mut self, now: Duration) {
        if self.latched_count.is_none() {
            self.latched_count = Some(self.counter_value(now));
            self.latched_access = self.access;
            self.latched_phase = BytePhase::Low;
        }
    }

    /// Snapshots the status byte for the read-back command.
    fn latch_status(&mut self, now: Duration) {
        if self.latched_status.is_none() {
            self.latched_status = Some(self.status_byte(now));
        }
    }

    /// Current value of the 16-bit counting element.
    fn counter_value(&self, now: Duration) -> u16 {
        let period = self.period();
        let consumed = self.consumed(now);
        let remaining = match self.mode {
            // The rate generator reloads after reaching zero.
            2 => period - consumed % period,
            // Square wave: the counter decrements by two and reloads at zero.
            3 => {
                let half = period.div_ceil(2);
                period - 2 * (consumed % period % half)
            }
            // One-shots keep counting after terminal count; like the hardware
            // the 16-bit (or 4-decade) register wraps around.
            0 | 1 | 4 | 5 => {
                if self.bcd {
                    let modulo = 10_000;
                    let count = period % modulo;
                    (count + modulo - consumed % modulo) % modulo
                } else {
                    let modulo = 65_536;
                    let count = period % modulo;
                    (count + modulo - consumed % modulo) & 0xFFFF
                }
            }
            _ => 0,
        };
        if self.bcd {
            binary_to_bcd(u32::try_from(remaining).unwrap_or(0))
        } else {
            remaining as u16
        }
    }

    /// Level of the OUT pin at `now`.
    fn out_at(&self, now: Duration) -> bool {
        if !self.armed {
            return self.mode != 0;
        }
        let period = self.period();
        let consumed = self.consumed(now);
        match self.mode {
            0 => consumed >= period,
            1 => !self.triggered || consumed >= period,
            2 => true,
            3 => {
                if !self.gate {
                    true
                } else {
                    let half = period.div_ceil(2);
                    consumed % period < half
                }
            }
            4 => consumed != period,
            5 => !self.triggered || consumed != period,
            _ => true,
        }
    }

    /// Absolute time of the next pulse, if the channel is generating one.
    fn next_pulse(&self, now: Duration) -> Option<Duration> {
        if !self.armed {
            return None;
        }
        if matches!(self.mode, 1 | 5) {
            if !self.triggered {
                return None;
            }
        } else if !self.gate {
            return None;
        }
        let period = self.period();
        let consumed = self.consumed(now);
        let target = match self.mode {
            2 | 3 => {
                let cycles = consumed / period;
                cycles.checked_add(1)?.checked_mul(period)?
            }
            0 | 1 | 4 | 5 => {
                if consumed >= period {
                    return None;
                }
                period
            }
            _ => return None,
        };
        self.origin
            .checked_add(Duration::from_nanos(ticks_to_nanos(target)?))
    }

    /// Current status byte (`OUT NULL RW1 RW0 M2 M1 M0 BCD`).
    fn status_byte(&self, now: Duration) -> u8 {
        (u8::from(self.out_at(now)) << 7)
            | (u8::from(self.null_count) << 6)
            | (self.access.status_bits() << 4)
            | ((self.mode & 0b111) << 1)
            | u8::from(self.bcd)
    }

    /// Reads one byte from the channel's data port.
    fn read(&mut self, now: Duration) -> u8 {
        // A latched status byte is returned before a latched count.
        if let Some(status) = self.latched_status.take() {
            return status;
        }
        if let Some(count) = self.latched_count {
            return match self.latched_access {
                AccessMode::Lobyte => {
                    self.latched_count = None;
                    count as u8
                }
                AccessMode::Hibyte => {
                    self.latched_count = None;
                    (count >> 8) as u8
                }
                AccessMode::LoHi => {
                    if self.latched_phase == BytePhase::Low {
                        self.latched_phase = BytePhase::High;
                        count as u8
                    } else {
                        self.latched_count = None;
                        (count >> 8) as u8
                    }
                }
            };
        }
        let value = self.counter_value(now);
        match self.access {
            AccessMode::Lobyte => value as u8,
            AccessMode::Hibyte => (value >> 8) as u8,
            AccessMode::LoHi => {
                if self.read_phase == BytePhase::Low {
                    self.read_phase = BytePhase::High;
                    value as u8
                } else {
                    self.read_phase = BytePhase::Low;
                    (value >> 8) as u8
                }
            }
        }
    }
}

/// The 8254 programmable interval timer (channels 0-2).
///
/// See the [module documentation](self) for the timing model.
#[derive(Clone, Debug)]
pub struct Pit8254 {
    /// One counter per channel (0, 1, 2).
    channels: [Channel; CHANNEL_COUNT],
    /// Most recent timestamp supplied by the machine.
    last_now: Duration,
}

impl Default for Pit8254 {
    fn default() -> Self {
        Self::new()
    }
}

impl Pit8254 {
    /// Creates the timer in its power-on state.
    ///
    /// Channel 0 and 1 gates are enabled (they are tied high on a PC), channel
    /// 2 is disabled (port 0x61 bit 0 resets to zero), no count is programmed
    /// and the control register is in its reset state.
    pub fn new() -> Self {
        let mut timer = Self {
            channels: [Channel::new(); CHANNEL_COUNT],
            last_now: Duration::ZERO,
        };
        timer.reset();
        timer
    }

    /// Returns `true` for the four I/O ports of the timer (`0x40..=0x43`).
    pub fn contains_port(port: u16) -> bool {
        (DATA_PORT_BASE..=CONTROL_PORT).contains(&port)
    }

    /// Reads one byte from `port`.
    ///
    /// Data ports `0x40..=0x42` return the channel's status or count byte
    /// according to the programmed access mode. The control port `0x43` is
    /// write-only and returns the floating bus value `0xFF`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Device`] for ports outside `0x40..=0x43` and for
    /// accesses wider than a byte.
    pub fn read(&mut self, port: u16, size: AccessSize, now: Duration) -> Result<u64> {
        Self::check_access(port, size)?;
        self.observe(now);
        if port == CONTROL_PORT {
            return Ok(u64::from(FLOATING_BUS));
        }
        let index = usize::from(port - DATA_PORT_BASE);
        Ok(u64::from(self.channels[index].read(now)))
    }

    /// Writes the low byte of `value` to `port`.
    ///
    /// A write to `0x43` is a control word: it programs a channel, latches a
    /// count, or is a read-back command. Writes to `0x40..=0x42` feed the
    /// selected channel's count register one byte at a time.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Device`] for ports outside `0x40..=0x43` and for
    /// accesses wider than a byte.
    pub fn write(&mut self, port: u16, size: AccessSize, value: u64, now: Duration) -> Result<()> {
        Self::check_access(port, size)?;
        self.observe(now);
        let byte = (value & 0xFF) as u8;
        if port == CONTROL_PORT {
            self.write_control(byte, now);
        } else {
            let index = usize::from(port - DATA_PORT_BASE);
            self.channels[index].write_count(byte, now);
        }
        Ok(())
    }

    /// Returns the number of channel-0 output pulses since the previous call.
    ///
    /// Pulses are derived from `now`, so calling this twice at the same
    /// instant returns zero the second time. The result saturates at
    /// [`u32::MAX`] if the machine skipped a very large interval.
    pub fn tick(&mut self, now: Duration) -> u32 {
        self.observe(now);
        let channel = &mut self.channels[0];
        let total = channel.pulses_total(now);
        let delta = total.saturating_sub(channel.reported);
        channel.reported = total;
        delta.min(u64::from(u32::MAX)) as u32
    }

    /// Absolute time of the next channel-0 output pulse.
    ///
    /// Returns `None` when channel 0 is not generating interrupts: not
    /// programmed, gated off, waiting for a GATE trigger, or already finished
    /// its one-shot.
    pub fn next_transition(&self, now: Duration) -> Option<Duration> {
        self.channels[0].next_pulse(now)
    }

    /// Sample the speaker timer at the port I/O exit time without
    /// acknowledging or advancing channel zero's reported pulse count.
    pub fn channel2_output_at(&mut self, now: Duration) -> bool {
        self.observe(now);
        self.channel2_output()
    }

    /// Set the speaker gate at the actual port write time.
    pub fn set_channel2_gate_at(&mut self, enabled: bool, now: Duration) {
        self.observe(now);
        self.set_gate(2, enabled);
    }

    /// Level of channel 2's OUT pin at the most recent observed timestamp.
    ///
    /// On a PC this is port 0x61 bit 5, used by the speaker and by Linux's
    /// TSC/PIT calibration.
    pub fn channel2_output(&self) -> bool {
        self.channels[2].out_at(self.last_now)
    }

    /// Sets the GATE input of `channel` (0-2, other values are ignored).
    ///
    /// On a PC channel 2's gate is port 0x61 bit 0. Because this method has no
    /// timestamp, the change takes effect at the most recent `now` the device
    /// has observed.
    pub fn set_gate(&mut self, channel: u8, enabled: bool) {
        let now = self.last_now;
        if let Some(channel) = self.channels.get_mut(usize::from(channel)) {
            channel.set_gate(enabled, now);
        }
    }

    /// Restores the power-on state, including gates and pulse accounting.
    pub fn reset(&mut self) {
        self.channels = [Channel::new(); CHANNEL_COUNT];
        self.channels[0].gate = true;
        self.channels[1].gate = true;
        self.last_now = Duration::ZERO;
    }

    /// Keeps `last_now` monotonic.
    fn observe(&mut self, now: Duration) {
        if now > self.last_now {
            self.last_now = now;
        }
    }

    /// Rejects ports outside the device and non-byte accesses.
    fn check_access(port: u16, size: AccessSize) -> Result<()> {
        if !Self::contains_port(port) {
            return Err(Error::Device {
                device: DEVICE,
                details: format!("port {port:#06x} is not part of the 8254"),
            });
        }
        if size != AccessSize::Byte {
            return Err(Error::Device {
                device: DEVICE,
                details: format!("only byte accesses are supported, got {size}"),
            });
        }
        Ok(())
    }

    /// Handles a write to the control port.
    fn write_control(&mut self, value: u8, now: Duration) {
        let select = value >> 6;
        if select == 3 {
            self.read_back(value, now);
            return;
        }
        let channel = &mut self.channels[usize::from(select)];
        channel.rebase(now);
        let access_bits = (value >> 4) & 0b11;
        if access_bits == 0 {
            channel.latch_count(now);
            return;
        }
        channel.access = AccessMode::from_bits(access_bits);
        channel.read_phase = BytePhase::Low;
        channel.write_phase = BytePhase::Low;
        channel.mode = match (value >> 1) & 0b111 {
            6 => 2,
            7 => 3,
            mode => mode,
        };
        channel.bcd = value & 1 != 0;
        channel.null_count = true;
        channel.armed = false;
        channel.triggered = false;
        channel.pulse_folded = false;
    }

    /// Handles the 8254 read-back command.
    ///
    /// Bits 5 and 4 are active low: a zero latches the count and/or the status
    /// of every counter selected by bits 3-1.
    fn read_back(&mut self, value: u8, now: Duration) {
        let latch_count = value & 0x20 == 0;
        let latch_status = value & 0x10 == 0;
        for (index, channel) in self.channels.iter_mut().enumerate() {
            if value & (1 << (index + 1)) == 0 {
                continue;
            }
            if latch_count {
                channel.latch_count(now);
            }
            if latch_status {
                channel.latch_status(now);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CTRL: u16 = CONTROL_PORT;
    const CH0: u16 = 0x40;

    /// Duration of `count` clock ticks, rounded up.
    fn ticks(count: u64) -> Duration {
        Duration::from_nanos((count * NANOS_PER_SECOND).div_ceil(CLOCK_HZ))
    }

    fn write(pit: &mut Pit8254, port: u16, value: u8, now: Duration) {
        pit.write(port, AccessSize::Byte, u64::from(value), now)
            .expect("byte write should succeed");
    }

    fn read(pit: &mut Pit8254, port: u16, now: Duration) -> u8 {
        pit.read(port, AccessSize::Byte, now)
            .expect("byte read should succeed") as u8
    }

    fn read_word(pit: &mut Pit8254, port: u16, now: Duration) -> u16 {
        let low = read(pit, port, now);
        let high = read(pit, port, now);
        u16::from(low) | (u16::from(high) << 8)
    }

    /// Programs a channel with a lo/hi count.
    fn program(pit: &mut Pit8254, channel: u16, control: u8, count: u16, now: Duration) {
        write(pit, CTRL, control, now);
        write(pit, DATA_PORT_BASE + channel, count as u8, now);
        write(pit, DATA_PORT_BASE + channel, (count >> 8) as u8, now);
    }

    #[test]
    fn mode2_pulses_once_per_period() {
        let mut pit = Pit8254::new();
        program(&mut pit, 0, 0x34, 1000, Duration::ZERO);

        assert_eq!(pit.tick(ticks(999)), 0);
        assert_eq!(pit.tick(ticks(1000)), 1);
        // The same instant must not report the pulse twice.
        assert_eq!(pit.tick(ticks(1000)), 0);
        assert_eq!(pit.tick(ticks(1999)), 0);
        assert_eq!(pit.tick(ticks(2000)), 1);
        assert_eq!(pit.tick(ticks(5000)), 3);
    }

    #[test]
    fn mode2_at_linux_hz_yields_one_pulse_per_period() {
        let mut pit = Pit8254::new();
        let divisor = 11_932u16; // 1193182 Hz / 100 Hz, rounded up.
        program(&mut pit, 0, 0x34, divisor, Duration::ZERO);
        for period in 1..=8 {
            assert_eq!(
                pit.tick(ticks(u64::from(divisor) * period)),
                1,
                "period {period}"
            );
        }
    }

    #[test]
    fn latch_returns_a_consistent_count() {
        let mut pit = Pit8254::new();
        program(&mut pit, 0, 0x34, 0x1234, Duration::ZERO);

        // Latch channel 0, then let the clock keep running between reads.
        write(&mut pit, CTRL, 0x00, ticks(10));
        let low = read(&mut pit, CH0, ticks(20));
        let high = read(&mut pit, CH0, ticks(30));
        assert_eq!(u16::from(low) | (u16::from(high) << 8), 0x1234 - 10);

        // Once the latch is consumed, reads return the live count again.
        assert_eq!(read_word(&mut pit, CH0, ticks(40)), 0x1234 - 40);
    }

    #[test]
    fn reading_a_running_counter_counts_down() {
        let mut pit = Pit8254::new();
        program(&mut pit, 0, 0x34, 1000, Duration::ZERO);
        assert_eq!(read_word(&mut pit, CH0, ticks(100)), 900);
        assert_eq!(read_word(&mut pit, CH0, ticks(250)), 750);
        // Reading does not disturb the counting element.
        assert_eq!(read_word(&mut pit, CH0, ticks(250)), 750);
    }

    #[test]
    fn mode0_fires_once_at_terminal_count() {
        let mut pit = Pit8254::new();
        program(&mut pit, 0, 0x30, 100, Duration::ZERO);
        assert_eq!(pit.tick(ticks(99)), 0);
        assert_eq!(pit.tick(ticks(100)), 1);
        assert_eq!(pit.tick(ticks(101)), 0);
        assert_eq!(pit.tick(ticks(10_000)), 0);
    }

    #[test]
    fn bcd_mode_counts_in_decimal() {
        let mut pit = Pit8254::new();
        program(&mut pit, 0, 0x35, 0x0099, Duration::ZERO); // mode 2, BCD, 99
        assert_eq!(pit.tick(ticks(98)), 0);
        assert_eq!(pit.tick(ticks(99)), 1);
        assert_eq!(pit.tick(ticks(198)), 1);
        // 10 ticks into the third period the counter shows 89.
        assert_eq!(read_word(&mut pit, CH0, ticks(208)), 0x0089);

        // A BCD count of zero means 10000 and displays as 0000.
        program(&mut pit, 0, 0x35, 0x0000, ticks(208));
        assert_eq!(read_word(&mut pit, CH0, ticks(208) + ticks(1)), 0x9999);
    }

    #[test]
    fn speaker_exit_time_preserves_irq0_accounting() {
        let mut pit = Pit8254::new();
        program(&mut pit, 0, 0x34, 100, Duration::ZERO);
        program(&mut pit, 2, 0xb0, 100, Duration::ZERO);
        pit.set_channel2_gate_at(false, Duration::ZERO);
        pit.set_channel2_gate_at(true, ticks(200));
        assert!(!pit.channel2_output_at(ticks(200) + ticks(99)));
        assert!(pit.channel2_output_at(ticks(200) + ticks(100)));
        assert_eq!(pit.tick(ticks(200) + ticks(100)), 3);
    }

    #[test]
    fn channel2_gate_controls_the_output() {
        let mut pit = Pit8254::new();
        program(&mut pit, 2, 0xB0, 100, Duration::ZERO); // mode 0
        assert!(!pit.channel2_output());

        pit.set_gate(2, true);
        assert_eq!(pit.tick(ticks(60)), 0);
        assert!(!pit.channel2_output());

        // GATE low pauses counting at 60 ticks.
        pit.set_gate(2, false);
        assert_eq!(pit.tick(ticks(1000)), 0);
        assert!(!pit.channel2_output());

        // Resuming at 1000, 40 more ticks reach terminal count.
        pit.set_gate(2, true);
        assert_eq!(pit.tick(ticks(1000) + ticks(39)), 0);
        assert!(!pit.channel2_output());
        assert_eq!(pit.tick(ticks(1000) + ticks(40)), 0);
        assert!(pit.channel2_output());
    }

    #[test]
    fn mode2_gate_restarts_the_period() {
        let mut pit = Pit8254::new();
        program(&mut pit, 0, 0x34, 100, Duration::ZERO);
        assert_eq!(pit.tick(ticks(50)), 0);
        // Both changes are applied at the last observed time (50 ticks).
        pit.set_gate(0, false);
        pit.set_gate(0, true);
        assert_eq!(pit.next_transition(ticks(50)), Some(ticks(50) + ticks(100)));
        assert_eq!(pit.tick(ticks(50) + ticks(99)), 0);
        assert_eq!(pit.tick(ticks(50) + ticks(100)), 1);
    }

    #[test]
    fn lo_hi_access_sequences_bytes() {
        let mut pit = Pit8254::new();

        // Two-byte writes alternate low, high, low, ...
        write(&mut pit, CTRL, 0x34, Duration::ZERO);
        write(&mut pit, CH0, 0x34, Duration::ZERO);
        write(&mut pit, CH0, 0x12, Duration::ZERO);
        write(&mut pit, CH0, 0x78, Duration::ZERO);
        write(&mut pit, CH0, 0x56, Duration::ZERO);
        write(&mut pit, CTRL, 0x00, Duration::ZERO);
        assert_eq!(read(&mut pit, CH0, Duration::ZERO), 0x78);
        assert_eq!(read(&mut pit, CH0, Duration::ZERO), 0x56);

        // High-byte-only programming.
        write(&mut pit, CTRL, 0x20, Duration::ZERO);
        write(&mut pit, CH0, 0xCD, Duration::ZERO);
        write(&mut pit, CTRL, 0x00, Duration::ZERO);
        assert_eq!(read(&mut pit, CH0, Duration::ZERO), 0xCD);

        // Reading a two-byte counter without latching alternates low, high.
        write(&mut pit, CTRL, 0x34, Duration::ZERO);
        write(&mut pit, CH0, 0x11, Duration::ZERO);
        write(&mut pit, CH0, 0x22, Duration::ZERO);
        assert_eq!(read(&mut pit, CH0, Duration::ZERO), 0x11);
        assert_eq!(read(&mut pit, CH0, Duration::ZERO), 0x22);
    }

    #[test]
    fn read_back_command_latches_status_then_count() {
        let mut pit = Pit8254::new();
        program(&mut pit, 0, 0x34, 0x0100, Duration::ZERO);

        // 11 0 0 0 0 0 1 0: latch status and count of channel 0.
        write(&mut pit, CTRL, 0xC2, ticks(10));
        let status = read(&mut pit, CH0, ticks(20));
        assert_eq!(status & 0x80, 0x80); // OUT high in mode 2
        assert_eq!(status & 0x40, 0x00); // count is loaded
        assert_eq!((status >> 4) & 0b11, 0b11); // lo/hi access
        assert_eq!((status >> 1) & 0b111, 0b010); // mode 2
        assert_eq!(status & 0x01, 0x00); // binary
        assert_eq!(read_word(&mut pit, CH0, ticks(20)), 0x0100 - 10);

        // 11 1 0 0 0 0 1 0: status only.
        write(&mut pit, CTRL, 0xE2, ticks(30));
        assert_eq!(read(&mut pit, CH0, ticks(30)) >> 1 & 0b111, 0b010);
    }

    #[test]
    fn next_transition_tracks_channel0() {
        let mut pit = Pit8254::new();
        assert_eq!(pit.next_transition(Duration::ZERO), None);

        let start = Duration::from_secs(1);
        program(&mut pit, 0, 0x34, 1000, start);
        let first = start + ticks(1000);
        assert_eq!(pit.next_transition(start), Some(first));
        assert_eq!(pit.next_transition(start + ticks(500)), Some(first));

        assert_eq!(pit.tick(first), 1);
        assert_eq!(pit.next_transition(first), Some(start + ticks(2000)));

        pit.set_gate(0, false);
        assert_eq!(pit.next_transition(first), None);
    }

    #[test]
    fn next_transition_stops_after_mode0_pulse() {
        let mut pit = Pit8254::new();
        program(&mut pit, 0, 0x30, 100, Duration::ZERO);
        assert_eq!(pit.next_transition(Duration::ZERO), Some(ticks(100)));
        assert_eq!(pit.tick(ticks(100)), 1);
        assert_eq!(pit.next_transition(ticks(100)), None);
    }

    #[test]
    fn mode3_square_wave() {
        let mut pit = Pit8254::new();
        program(&mut pit, 0, 0x36, 10, Duration::ZERO);
        assert_eq!(pit.tick(ticks(10)), 1);
        assert_eq!(pit.tick(ticks(20)), 1);
        assert_eq!(pit.tick(ticks(35)), 1);

        // Channel 2 OUT is high for the first half and low for the second.
        let mut pit = Pit8254::new();
        program(&mut pit, 2, 0xB6, 10, Duration::ZERO);
        pit.set_gate(2, true);
        assert!(pit.channel2_output());
        assert_eq!(pit.tick(ticks(4)), 0);
        assert!(pit.channel2_output());
        assert_eq!(pit.tick(ticks(6)), 0);
        assert!(!pit.channel2_output());
        assert_eq!(pit.tick(ticks(10)), 0);
        assert!(pit.channel2_output());
    }

    #[test]
    fn mode6_aliases_mode2() {
        let mut pit = Pit8254::new();
        program(&mut pit, 0, 0x3C, 100, Duration::ZERO); // mode bits 110
        assert_eq!(pit.tick(ticks(100)), 1);
    }

    #[test]
    fn reset_restores_power_on_state() {
        let mut pit = Pit8254::new();
        program(&mut pit, 0, 0x34, 100, Duration::ZERO);
        assert_eq!(pit.tick(ticks(100)), 1);

        pit.reset();
        assert_eq!(pit.tick(Duration::ZERO), 0);
        assert_eq!(pit.next_transition(Duration::ZERO), None);

        // Channel 0 is gated on by default, channel 2 is gated off.
        program(&mut pit, 0, 0x30, 10, Duration::ZERO);
        assert_eq!(pit.tick(ticks(10)), 1);

        program(&mut pit, 2, 0xB0, 10, ticks(10));
        assert!(!pit.channel2_output());
        pit.set_gate(2, true);
        assert_eq!(pit.tick(ticks(10) + ticks(10)), 0);
        assert!(pit.channel2_output());
    }

    #[test]
    fn rejects_wide_and_foreign_accesses() {
        let mut pit = Pit8254::new();
        assert!(matches!(
            pit.read(CH0, AccessSize::Word, Duration::ZERO),
            Err(Error::Device { .. })
        ));
        assert!(matches!(
            pit.write(CTRL, AccessSize::Dword, 0, Duration::ZERO),
            Err(Error::Device { .. })
        ));
        assert!(matches!(
            pit.read(0x50, AccessSize::Byte, Duration::ZERO),
            Err(Error::Device { .. })
        ));
        assert!(matches!(
            pit.write(0x3F, AccessSize::Byte, 0, Duration::ZERO),
            Err(Error::Device { .. })
        ));
        assert_eq!(
            pit.read(CTRL, AccessSize::Byte, Duration::ZERO)
                .expect("control port read"),
            u64::from(FLOATING_BUS)
        );
        assert!(Pit8254::contains_port(0x40));
        assert!(Pit8254::contains_port(0x43));
        assert!(!Pit8254::contains_port(0x44));
        assert!(!Pit8254::contains_port(0x20));
    }
}
