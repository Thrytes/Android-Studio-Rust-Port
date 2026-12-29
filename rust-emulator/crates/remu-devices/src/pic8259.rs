//! 8259A programmable interrupt controller pair (master + slave).
//!
//! # Interface contract
//!
//! ```ignore
//! impl Pic8259 {
//!     pub fn new() -> Self;
//!     pub fn contains_port(port: u16) -> bool;                  // 0x20,0x21,0xA0,0xA1
//!     pub fn read(&mut self, port: u16, size: AccessSize) -> Result<u64>;
//!     pub fn write(&mut self, port: u16, size: AccessSize, value: u64) -> Result<()>;
//!     pub fn set_irq_level(&mut self, line: u8, asserted: bool); // 0..=15
//!     pub fn acknowledge(&mut self) -> Option<u8>;              // vector, marks ISR
//!     pub fn has_pending(&self) -> bool;
//!     pub fn pending_vector(&self) -> Option<u8>;
//!     pub fn reset(&mut self);
//! }
//! ```
//!
//! The model must implement the architectural subset Linux actually uses:
//! ICW1-ICW4 initialization, OCW1 masks, OCW2 EOI (non-specific, specific,
//! rotate) and OCW3 read-IRR/ISR, edge-triggered IRQ latching, priority
//! resolution, slave cascade through IRQ2, and spurious IRQ7/IRQ15 behaviour.
//!
//! # Model
//!
//! The pair is modelled as two independent [`Controller`] state machines plus
//! the wiring between them: the slave's `INT` output is the master's `IRQ2`
//! input, so a slave request appears as a master request on line 2 and an
//! acknowledge cycle walks the cascade down to the slave. Each controller
//! keeps the architectural registers (IRR, ISR, IMR), the initialization state
//! (ICW1-ICW4), the operation words (OCW1-OCW3) and the rotating-priority
//! base. Priority resolution is fully nested by default; OCW2 can rotate the
//! base, and OCW3 special mask mode disables the in-service blocking.
//!
//! An acknowledge cycle marks the winning line in service unless automatic
//! EOI is programmed. An EOI written to the master for the cascade line is
//! forwarded to the slave, so a driver that only unmasks once still unwinds
//! the nested slave state.
//!
//! # Limitations
//!
//! - Ports are byte-wide; wider accesses are rejected with [`Error::Device`].
//! - ICW4 buffered mode, MCS-80/85 mode and special fully nested mode are
//!   accepted but not modelled: the pair always behaves as an 8086-mode
//!   master/slave pair wired through IRQ2.
//! - Poll mode acknowledges only the polled controller; polling the master
//!   does not acknowledge the slave.

use remu_core::{
    error::{Error, Result},
    exit::AccessSize,
};

/// Name used in [`Error::Device`] values.
const DEVICE: &str = "pic8259";

/// Master input driven by the slave's `INT` output.
const CASCADE_LINE: u8 = 2;

/// A pair of cascaded 8259A programmable interrupt controllers.
///
/// The master decodes ports `0x20`/`0x21`, the slave `0xA0`/`0xA1`, and the
/// slave's `INT` output drives the master's `IRQ2` input. Interrupt lines
/// `0..=7` belong to the master, `8..=15` to the slave.
#[derive(Clone, Debug)]
pub struct Pic8259 {
    master: Controller,
    slave: Controller,
}

impl Pic8259 {
    /// Creates a pair in the power-on state: every line masked, no requests,
    /// edge-triggered, no initialization in progress.
    pub const fn new() -> Self {
        Self {
            master: Controller::power_on(),
            slave: Controller::power_on(),
        }
    }

    /// Returns `true` if `port` is one of `0x20`, `0x21`, `0xA0`, `0xA1`.
    pub fn contains_port(port: u16) -> bool {
        matches!(port, 0x20 | 0x21 | 0xA0 | 0xA1)
    }

    /// Reads one byte from a controller register.
    ///
    /// `0x20`/`0xA0` return the poll byte in poll mode and otherwise the
    /// register selected by OCW3 (the IRR by default, the ISR when selected);
    /// `0x21`/`0xA1` return the interrupt mask register.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Device`] for a non-byte access or a port outside
    /// [`Self::contains_port`].
    pub fn read(&mut self, port: u16, size: AccessSize) -> Result<u64> {
        require_byte(size, port)?;
        let cascade_pending = self.cascade_pending();
        let value = match port {
            0x20 => self.master.read_command(cascade_pending),
            0x21 => self.master.read_data(),
            0xA0 => self.slave.read_command(false),
            0xA1 => self.slave.read_data(),
            _ => return Err(unknown_port(port)),
        };
        Ok(u64::from(value))
    }

    /// Writes one byte to a controller register.
    ///
    /// The meaning depends on the controller state: ICW1-ICW4 while an
    /// initialization sequence is in progress, OCW1 (the IMR) on the data port
    /// afterwards, and OCW2/OCW3 on the command port.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Device`] for a non-byte access or a port outside
    /// [`Self::contains_port`].
    pub fn write(&mut self, port: u16, size: AccessSize, value: u64) -> Result<()> {
        require_byte(size, port)?;
        // Byte-wide ports only look at the low eight bits of the written value.
        let value = value as u8;
        match port {
            0x20 => {
                if let Some(line) = self.master.write_command(value) {
                    if line == CASCADE_LINE && self.cascade_enabled() {
                        self.slave.eoi(None, false);
                    }
                }
            }
            0x21 => self.master.write_data(value, Role::Master),
            0xA0 => {
                self.slave.write_command(value);
            }
            0xA1 => self.slave.write_data(value, Role::Slave),
            _ => return Err(unknown_port(port)),
        }
        Ok(())
    }

    /// Drives one interrupt input.
    ///
    /// Lines `0..=7` target the master and `8..=15` the slave; other values
    /// are ignored. In edge-triggered mode only a rising edge latches a
    /// request; in level-triggered mode the request follows the level.
    pub fn set_irq_level(&mut self, line: u8, asserted: bool) {
        match line {
            0..=7 => self.master.set_input(line, asserted),
            8..=15 => self.slave.set_input(line - 8, asserted),
            _ => {}
        }
    }

    /// Performs an interrupt acknowledge cycle (the processor's INTA).
    ///
    /// Returns the vector of the highest-priority request and marks it in
    /// service (unless automatic EOI is programmed). A request on the cascade
    /// line acknowledges the slave and returns the slave's vector. Returns
    /// `None` when no request is pending.
    ///
    /// A latched edge-triggered IRQ7 whose input has already dropped is
    /// reported as the spurious vector (vector base `| 7`) without setting an
    /// ISR bit. The same happens for IRQ15 when the master's cascade is
    /// acknowledged but the slave has no request: the master's ISR bit 2 is
    /// still set, so only the master needs an EOI.
    pub fn acknowledge(&mut self) -> Option<u8> {
        let cascade_pending = self.cascade_pending();
        let line = self.master.eligible(cascade_pending)?;

        if line == CASCADE_LINE && self.cascade_enabled() {
            self.master.acknowledge(CASCADE_LINE);
            return Some(match self.slave.eligible(false) {
                Some(slave_line) if self.slave.is_spurious(slave_line) => {
                    self.slave.irr &= !(1 << slave_line);
                    self.slave.spurious_vector()
                }
                Some(slave_line) => self.slave.acknowledge(slave_line),
                None => self.slave.spurious_vector(),
            });
        }

        if self.master.is_spurious(line) {
            self.master.irr &= !(1 << line);
            return Some(self.master.spurious_vector());
        }
        Some(self.master.acknowledge(line))
    }

    /// Returns `true` while the pair asserts `INT` to the processor, i.e. an
    /// unmasked request is pending and not blocked by a higher-priority
    /// in-service line.
    pub fn has_pending(&self) -> bool {
        self.master.eligible(self.cascade_pending()).is_some()
    }

    /// Vector that [`Self::acknowledge`] would return, without changing state.
    pub fn pending_vector(&self) -> Option<u8> {
        let line = self.master.eligible(self.cascade_pending())?;
        if line == CASCADE_LINE && self.cascade_enabled() {
            if let Some(slave_line) = self.slave.eligible(false) {
                return Some(self.slave.vector(slave_line));
            }
        }
        Some(self.master.vector(line))
    }

    /// Restores the power-on state of both controllers.
    pub fn reset(&mut self) {
        self.master.reset();
        self.slave.reset();
    }

    /// `true` when the master is configured with a slave on IRQ2.
    fn cascade_enabled(&self) -> bool {
        !self.master.single && (self.master.cascade_mask & (1 << CASCADE_LINE)) != 0
    }

    /// `true` when the slave is asserting its `INT` output into the master.
    fn cascade_pending(&self) -> bool {
        self.cascade_enabled() && self.slave.int_asserted(false)
    }
}

impl Default for Pic8259 {
    fn default() -> Self {
        Self::new()
    }
}

/// Rejects accesses that are not one byte wide.
fn require_byte(size: AccessSize, port: u16) -> Result<()> {
    if size == AccessSize::Byte {
        Ok(())
    } else {
        Err(Error::Device {
            device: DEVICE,
            details: format!("port {port:#06x} is byte-wide, {size} access rejected"),
        })
    }
}

/// Error for a port that no controller of the pair decodes.
fn unknown_port(port: u16) -> Error {
    Error::Device {
        device: DEVICE,
        details: format!("port {port:#06x} is not decoded by the 8259A pair"),
    }
}

/// Which controller of the pair a register write targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    /// The master controller at `0x20`/`0x21`.
    Master,
    /// The slave controller at `0xA0`/`0xA1`.
    Slave,
}

/// Position of the initialization sequence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InitState {
    /// Normal operation: the data port is OCW1, the interrupt mask register.
    Ready,
    /// Waiting for ICW2, the vector base.
    Icw2,
    /// Waiting for ICW3, the cascade configuration.
    Icw3,
    /// Waiting for ICW4, the mode configuration.
    Icw4,
}

/// State of one 8259A controller.
#[derive(Clone, Debug)]
struct Controller {
    /// Interrupt request register: latched (edge) or live (level) requests.
    irr: u8,
    /// In-service register: acknowledged interrupts awaiting an EOI.
    isr: u8,
    /// Interrupt mask register: a `1` masks the line.
    imr: u8,
    /// Current position of the initialization sequence.
    init: InitState,
    /// ICW1 bit 0: an ICW4 follows.
    icw4_needed: bool,
    /// ICW1 bit 1: single controller, no cascade.
    single: bool,
    /// ICW1 bit 3: level-triggered instead of edge-triggered.
    level_mode: bool,
    /// ICW2 bits 7..3: vector base of this controller.
    vector_base: u8,
    /// ICW3 on the master: one bit per input that has a slave attached.
    cascade_mask: u8,
    /// ICW4 bit 1: automatic EOI at the end of the acknowledge cycle.
    auto_eoi: bool,
    /// Rotating priority base: the line with the lowest priority.
    lowest_priority: u8,
    /// OCW3: read the ISR instead of the IRR on the command port.
    read_isr: bool,
    /// OCW3: the next command-port read is a poll read.
    poll: bool,
    /// OCW3: special mask mode (the ISR is ignored by the priority resolver).
    special_mask: bool,
    /// OCW2: rotate priority after every automatic EOI.
    rotate_on_auto_eoi: bool,
    /// Current levels of the eight interrupt inputs.
    input_levels: u8,
}

impl Controller {
    /// Architectural power-on state: all lines masked, no requests, edge mode.
    const fn power_on() -> Self {
        Self {
            irr: 0,
            isr: 0,
            imr: 0xFF,
            init: InitState::Ready,
            icw4_needed: false,
            single: false,
            level_mode: false,
            vector_base: 0,
            cascade_mask: 0,
            auto_eoi: false,
            lowest_priority: 7,
            read_isr: false,
            poll: false,
            special_mask: false,
            rotate_on_auto_eoi: false,
            input_levels: 0,
        }
    }

    /// Restores the power-on state.
    fn reset(&mut self) {
        *self = Self::power_on();
    }

    /// Priority rank of `line`: `0` is the highest priority.
    fn rank(&self, line: u8) -> u8 {
        (line + 8 - self.lowest_priority - 1) & 7
    }

    /// Highest-priority line set in `bits`, honouring the rotation base.
    fn highest_priority(&self, bits: u8) -> Option<u8> {
        let mut best: Option<u8> = None;
        for line in 0..8u8 {
            if bits & (1 << line) == 0 {
                continue;
            }
            match best {
                Some(current) if self.rank(line) >= self.rank(current) => {}
                _ => best = Some(line),
            }
        }
        best
    }

    /// Request bits as seen by the priority resolver.
    ///
    /// `cascade_pending` adds the slave's `INT` level on the cascade input:
    /// it is a live level, not an edge-latched bit.
    fn request_bits(&self, cascade_pending: bool) -> u8 {
        if cascade_pending {
            self.irr | (1 << CASCADE_LINE)
        } else {
            self.irr
        }
    }

    /// Highest-priority request that may be delivered right now.
    fn eligible(&self, cascade_pending: bool) -> Option<u8> {
        let candidates = self.request_bits(cascade_pending) & !self.imr;
        if candidates == 0 {
            return None;
        }
        if self.special_mask {
            return self.highest_priority(candidates);
        }
        let in_service = match self.highest_priority(self.isr) {
            Some(line) => line,
            None => return self.highest_priority(candidates),
        };
        // Fully nested mode: only requests above the in-service line pass.
        let threshold = self.rank(in_service);
        let mut allowed = 0u8;
        for line in 0..8u8 {
            if candidates & (1 << line) != 0 && self.rank(line) < threshold {
                allowed |= 1 << line;
            }
        }
        self.highest_priority(allowed)
    }

    /// `true` if the controller is asserting its `INT` output.
    fn int_asserted(&self, cascade_pending: bool) -> bool {
        self.eligible(cascade_pending).is_some()
    }

    /// Interrupt vector for `line`.
    fn vector(&self, line: u8) -> u8 {
        self.vector_base | (line & 7)
    }

    /// Vector returned for a spurious acknowledge: the IRQ7 vector.
    fn spurious_vector(&self) -> u8 {
        self.vector(7)
    }

    /// `true` if acknowledging `line` is a spurious IRQ7/IRQ15.
    ///
    /// In edge-triggered mode the 8259A samples the IRQ7 (IRQ15) input during
    /// INTA; if the pulse is already gone the request is spurious and no ISR
    /// bit is set.
    fn is_spurious(&self, line: u8) -> bool {
        line == 7 && !self.level_mode && self.input_levels & (1 << line) == 0
    }

    /// Acknowledges `line`: returns its vector and marks it in service.
    fn acknowledge(&mut self, line: u8) -> u8 {
        let bit = 1 << line;
        if !self.level_mode {
            // In level mode the IRR keeps following the input, and the ISR
            // blocks a re-service until the EOI.
            self.irr &= !bit;
        }
        if self.auto_eoi {
            if self.rotate_on_auto_eoi {
                self.lowest_priority = line;
            }
        } else {
            self.isr |= bit;
        }
        self.vector(line)
    }

    /// Processes an EOI.
    ///
    /// `line` selects a specific level (`None` is a non-specific EOI, which
    /// clears the highest-priority in-service bit); `rotate` re-bases the
    /// priority so the acknowledged line becomes the lowest. Returns the line
    /// whose ISR bit was cleared.
    fn eoi(&mut self, line: Option<u8>, rotate: bool) -> Option<u8> {
        let cleared = match line {
            Some(line) => {
                let line = line & 7;
                let bit = 1 << line;
                if self.isr & bit == 0 {
                    return None;
                }
                self.isr &= !bit;
                line
            }
            None => {
                let line = self.highest_priority(self.isr)?;
                self.isr &= !(1 << line);
                line
            }
        };
        if rotate {
            self.lowest_priority = cleared;
        }
        Some(cleared)
    }

    /// Drives one interrupt input.
    fn set_input(&mut self, line: u8, asserted: bool) {
        let bit = 1 << line;
        let was_asserted = self.input_levels & bit != 0;
        if asserted {
            self.input_levels |= bit;
        } else {
            self.input_levels &= !bit;
        }
        if self.level_mode {
            if asserted {
                self.irr |= bit;
            } else {
                self.irr &= !bit;
            }
        } else if asserted && !was_asserted {
            self.irr |= bit;
        }
    }

    /// Reads the command port (`0x20`/`0xA0`).
    fn read_command(&mut self, cascade_pending: bool) -> u8 {
        if self.poll {
            self.poll = false;
            return match self.eligible(cascade_pending) {
                Some(line) => {
                    // A poll read is an acknowledge cycle that returns the
                    // priority level instead of the vector.
                    self.acknowledge(line);
                    0x80 | line
                }
                None => 0,
            };
        }
        if self.read_isr {
            return self.isr;
        }
        self.request_bits(cascade_pending)
    }

    /// Reads the data port (`0x21`/`0xA1`): the interrupt mask register.
    fn read_data(&self) -> u8 {
        self.imr
    }

    /// Writes the command port (`0x20`/`0xA0`): ICW1, OCW2 or OCW3.
    ///
    /// Returns the line EOI'd by an OCW2 command, if any.
    fn write_command(&mut self, value: u8) -> Option<u8> {
        if value & 0x10 != 0 {
            self.initialize(value);
            None
        } else if value & 0x08 != 0 {
            self.write_ocw3(value);
            None
        } else {
            self.write_ocw2(value)
        }
    }

    /// Writes the data port (`0x21`/`0xA1`): ICW2-ICW4 or OCW1.
    fn write_data(&mut self, value: u8, role: Role) {
        match self.init {
            InitState::Ready => self.imr = value,
            InitState::Icw2 => {
                self.vector_base = value & 0xF8;
                self.init = if self.single {
                    self.after_icw2_without_cascade()
                } else {
                    InitState::Icw3
                };
            }
            InitState::Icw3 => {
                if role == Role::Master {
                    self.cascade_mask = value;
                }
                // The slave's cascade identity is not needed: the pair is
                // wired to the master's IRQ2 by construction.
                self.init = if self.icw4_needed {
                    InitState::Icw4
                } else {
                    InitState::Ready
                };
            }
            InitState::Icw4 => {
                // Only AEOI is modelled; buffered/MCS/SFNM bits are accepted
                // but ignored (documented in the module header).
                self.auto_eoi = value & 0x02 != 0;
                self.init = InitState::Ready;
            }
        }
    }

    /// State after ICW2 when there is no ICW3: ICW4 or normal operation.
    fn after_icw2_without_cascade(&self) -> InitState {
        if self.icw4_needed {
            InitState::Icw4
        } else {
            InitState::Ready
        }
    }

    /// ICW1: starts the initialization sequence.
    fn initialize(&mut self, value: u8) {
        self.icw4_needed = value & 0x01 != 0;
        self.single = value & 0x02 != 0;
        self.level_mode = value & 0x08 != 0;
        // INIT clears the registers; in level mode the inputs re-assert
        // immediately.
        self.irr = if self.level_mode {
            self.input_levels
        } else {
            0
        };
        self.isr = 0;
        self.imr = 0;
        self.lowest_priority = 7;
        self.read_isr = false;
        self.poll = false;
        self.special_mask = false;
        self.auto_eoi = false;
        self.rotate_on_auto_eoi = false;
        self.cascade_mask = 0;
        self.init = InitState::Icw2;
    }

    /// OCW2: EOI and priority rotation commands. Returns the line EOI'd.
    fn write_ocw2(&mut self, value: u8) -> Option<u8> {
        let level = value & 0x07;
        let specific = value & 0x40 != 0;
        let rotate = value & 0x80 != 0;
        let eoi = value & 0x20 != 0;
        match (rotate, specific, eoi) {
            (false, false, true) => self.eoi(None, false),
            (false, true, true) => self.eoi(Some(level), false),
            (true, false, true) => self.eoi(None, true),
            (true, true, true) => {
                let cleared = self.eoi(Some(level), false);
                self.lowest_priority = level;
                cleared
            }
            (true, true, false) => {
                // Set priority: `level` becomes the lowest priority.
                self.lowest_priority = level;
                None
            }
            (true, false, false) => {
                // Rotate in automatic EOI mode (SET).
                self.rotate_on_auto_eoi = true;
                None
            }
            (false, false, false) => {
                // Rotate in automatic EOI mode (CLEAR).
                self.rotate_on_auto_eoi = false;
                None
            }
            (false, true, false) => None,
        }
    }

    /// OCW3: read-register selection, poll command and special mask mode.
    fn write_ocw3(&mut self, value: u8) {
        if value & 0x02 != 0 {
            self.read_isr = value & 0x01 != 0;
        }
        if value & 0x04 != 0 {
            self.poll = true;
        }
        if value & 0x40 != 0 {
            self.special_mask = value & 0x20 != 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes a byte to `port`.
    fn write(pic: &mut Pic8259, port: u16, value: u8) {
        pic.write(port, AccessSize::Byte, u64::from(value))
            .expect("byte write to a decoded port");
    }

    /// Reads a byte from `port`.
    fn read(pic: &mut Pic8259, port: u16) -> u8 {
        let value = pic
            .read(port, AccessSize::Byte)
            .expect("byte read from a decoded port");
        u8::try_from(value).expect("the 8259A returns one byte")
    }

    /// Initializes the pair exactly like Linux's `init_8259A`.
    fn init_pair() -> Pic8259 {
        let mut pic = Pic8259::new();
        for (port, value) in [
            (0x20, 0x11), // ICW1 master: edge, cascade, ICW4 needed
            (0xA0, 0x11), // ICW1 slave
            (0x21, 0x20), // ICW2 master: vectors 0x20..=0x27
            (0xA1, 0x28), // ICW2 slave: vectors 0x28..=0x2F
            (0x21, 0x04), // ICW3 master: slave on IRQ2
            (0xA1, 0x02), // ICW3 slave: cascade identity 2
            (0x21, 0x01), // ICW4 master: 8086 mode
            (0xA1, 0x01), // ICW4 slave: 8086 mode
        ] {
            write(&mut pic, port, value);
        }
        pic
    }

    #[test]
    fn contains_port_matches_the_four_decoded_ports() {
        for port in [0x20, 0x21, 0xA0, 0xA1] {
            assert!(Pic8259::contains_port(port), "port {port:#06x}");
        }
        for port in [0x00, 0x1F, 0x22, 0x9F, 0xA2, 0x30] {
            assert!(!Pic8259::contains_port(port), "port {port:#06x}");
        }
    }

    #[test]
    fn reset_restores_power_on_state() {
        let mut pic = init_pair();
        write(&mut pic, 0x21, 0x00);
        pic.set_irq_level(3, true);
        assert!(pic.has_pending());

        pic.reset();
        assert_eq!(read(&mut pic, 0x21), 0xFF);
        assert_eq!(read(&mut pic, 0xA1), 0xFF);
        assert_eq!(read(&mut pic, 0x20), 0x00); // IRR
        assert!(!pic.has_pending());

        // Edge-triggered is the power-on default: a pulse is latched even
        // after the line drops.
        write(&mut pic, 0x21, 0xFE); // unmask IRQ0
        pic.set_irq_level(0, true);
        pic.set_irq_level(0, false);
        assert_eq!(pic.pending_vector(), Some(0x00));
    }

    #[test]
    fn linux_init_sequence_programs_vectors_and_cascade() {
        let mut pic = init_pair();
        // ICW1 clears the IMR; Linux writes its masks right afterwards.
        assert_eq!(read(&mut pic, 0x21), 0x00);
        assert_eq!(read(&mut pic, 0xA1), 0x00);

        write(&mut pic, 0x21, 0xFE); // unmask IRQ0
        pic.set_irq_level(0, true);
        assert_eq!(pic.pending_vector(), Some(0x20));
        assert_eq!(pic.acknowledge(), Some(0x20));

        write(&mut pic, 0x20, 0x20); // EOI IRQ0
        write(&mut pic, 0x21, 0xEF); // unmask IRQ4
        pic.set_irq_level(4, true);
        assert_eq!(pic.acknowledge(), Some(0x24));
    }

    #[test]
    fn imr_round_trips_through_the_data_ports() {
        let mut pic = init_pair();
        write(&mut pic, 0x21, 0xA5);
        write(&mut pic, 0xA1, 0x5A);
        assert_eq!(read(&mut pic, 0x21), 0xA5);
        assert_eq!(read(&mut pic, 0xA1), 0x5A);
    }

    #[test]
    fn irq0_raise_acknowledge_eoi() {
        let mut pic = init_pair();
        write(&mut pic, 0x21, 0xFE); // unmask IRQ0
        pic.set_irq_level(0, true);
        assert!(pic.has_pending());
        assert_eq!(pic.acknowledge(), Some(0x20));

        // In service: no longer pending, ISR0 visible through OCW3.
        assert!(!pic.has_pending());
        write(&mut pic, 0x20, 0x0B); // read ISR
        assert_eq!(read(&mut pic, 0x20), 0x01);

        write(&mut pic, 0x20, 0x20); // non-specific EOI
        assert_eq!(read(&mut pic, 0x20), 0x00);
    }

    #[test]
    fn priority_resolution_is_fully_nested() {
        let mut pic = init_pair();
        write(&mut pic, 0x21, 0x00);
        pic.set_irq_level(3, true);
        pic.set_irq_level(5, true);
        assert_eq!(pic.pending_vector(), Some(0x23));
        assert_eq!(pic.acknowledge(), Some(0x23));

        // IRQ5 is below the in-service IRQ3.
        assert_eq!(pic.pending_vector(), None);
        assert!(!pic.has_pending());

        write(&mut pic, 0x20, 0x20); // EOI IRQ3
        assert_eq!(pic.pending_vector(), Some(0x25));
    }

    #[test]
    fn specific_eoi_clears_only_the_named_line() {
        let mut pic = init_pair();
        write(&mut pic, 0x21, 0x00);
        pic.set_irq_level(1, true);
        assert_eq!(pic.acknowledge(), Some(0x21));

        write(&mut pic, 0x20, 0x63); // specific EOI IRQ3: not in service
        write(&mut pic, 0x20, 0x0B);
        assert_eq!(read(&mut pic, 0x20), 0x02);

        write(&mut pic, 0x20, 0x61); // specific EOI IRQ1
        assert_eq!(read(&mut pic, 0x20), 0x00);
    }

    #[test]
    fn rotate_set_priority_changes_the_order() {
        let mut pic = init_pair();
        write(&mut pic, 0x21, 0x00);
        write(&mut pic, 0x20, 0xC3); // rotate: IRQ3 becomes the lowest
        pic.set_irq_level(0, true);
        pic.set_irq_level(4, true);
        assert_eq!(pic.pending_vector(), Some(0x24));
    }

    #[test]
    fn rotate_on_eoi_moves_the_serviced_line_to_lowest() {
        let mut pic = init_pair();
        write(&mut pic, 0x21, 0x00);
        pic.set_irq_level(0, true);
        assert_eq!(pic.acknowledge(), Some(0x20));
        write(&mut pic, 0x20, 0xA0); // rotate on non-specific EOI

        pic.set_irq_level(0, true);
        pic.set_irq_level(1, true);
        // IRQ1 is now the highest priority, IRQ0 the lowest.
        assert_eq!(pic.pending_vector(), Some(0x21));
    }

    #[test]
    fn slave_cascade_returns_the_slave_vector() {
        let mut pic = init_pair();
        write(&mut pic, 0x21, 0x00);
        write(&mut pic, 0xA1, 0x00);

        pic.set_irq_level(12, true); // slave IRQ4
        assert_eq!(pic.pending_vector(), Some(0x2C));
        assert_eq!(pic.acknowledge(), Some(0x2C));

        // Both the master cascade line and the slave line are in service.
        write(&mut pic, 0x20, 0x0B);
        assert_eq!(read(&mut pic, 0x20), 0x04);
        write(&mut pic, 0xA0, 0x0B);
        assert_eq!(read(&mut pic, 0xA0), 0x10);
    }

    #[test]
    fn master_eoi_on_the_cascade_line_also_eois_the_slave() {
        let mut pic = init_pair();
        write(&mut pic, 0x21, 0x00);
        write(&mut pic, 0xA1, 0x00);
        pic.set_irq_level(12, true);
        assert_eq!(pic.acknowledge(), Some(0x2C));

        // Only the master receives the EOI.
        write(&mut pic, 0x20, 0x20);
        write(&mut pic, 0x20, 0x0B);
        assert_eq!(read(&mut pic, 0x20), 0x00);
        write(&mut pic, 0xA0, 0x0B);
        assert_eq!(read(&mut pic, 0xA0), 0x00);
    }

    #[test]
    fn imr_masking_blocks_a_request() {
        let mut pic = init_pair();
        write(&mut pic, 0x21, 0xFF);
        pic.set_irq_level(3, true);
        assert!(!pic.has_pending());
        assert_eq!(pic.pending_vector(), None);

        // The request stays latched in the IRR behind the mask.
        write(&mut pic, 0x21, 0xF7);
        assert_eq!(pic.pending_vector(), Some(0x23));
    }

    #[test]
    fn masking_the_cascade_line_hides_slave_requests() {
        let mut pic = init_pair();
        write(&mut pic, 0x21, 0x00);
        write(&mut pic, 0xA1, 0x00);
        pic.set_irq_level(12, true);
        assert!(pic.has_pending());

        write(&mut pic, 0x21, 0x04); // mask IRQ2 (bit 2 set in the IMR)
        assert!(!pic.has_pending());
        assert_eq!(pic.pending_vector(), None);
    }

    #[test]
    fn edge_mode_latches_a_short_pulse() {
        let mut pic = init_pair();
        write(&mut pic, 0x21, 0xFD); // unmask IRQ1
        pic.set_irq_level(1, true);
        pic.set_irq_level(1, false);
        assert_eq!(pic.pending_vector(), Some(0x21));
        assert_eq!(pic.acknowledge(), Some(0x21));

        // A new rising edge is latched even while the previous one is in
        // service; it waits for the EOI.
        pic.set_irq_level(1, true);
        pic.set_irq_level(1, false);
        assert_eq!(pic.pending_vector(), None);
        write(&mut pic, 0x20, 0x20);
        assert_eq!(pic.pending_vector(), Some(0x21));
    }

    #[test]
    fn level_mode_tracks_the_input_level() {
        let mut pic = Pic8259::new();
        // ICW1 with LTIM (bit 3), ICW4 needed, cascade.
        write(&mut pic, 0x20, 0x19);
        write(&mut pic, 0xA0, 0x19);
        write(&mut pic, 0x21, 0x20);
        write(&mut pic, 0xA1, 0x28);
        write(&mut pic, 0x21, 0x04);
        write(&mut pic, 0xA1, 0x02);
        write(&mut pic, 0x21, 0x01);
        write(&mut pic, 0xA1, 0x01);
        write(&mut pic, 0x21, 0xFD); // unmask IRQ1

        pic.set_irq_level(1, true);
        assert_eq!(pic.pending_vector(), Some(0x21));
        assert_eq!(pic.acknowledge(), Some(0x21));

        // The level is still asserted: the request stays in the IRR but is
        // blocked by the in-service bit until the EOI.
        assert_eq!(pic.pending_vector(), None);
        write(&mut pic, 0x20, 0x20);
        assert_eq!(pic.pending_vector(), Some(0x21));

        pic.set_irq_level(1, false);
        assert_eq!(pic.pending_vector(), None);
    }

    #[test]
    fn ocw3_selects_irr_or_isr_reads() {
        let mut pic = init_pair();
        write(&mut pic, 0x21, 0x00);
        pic.set_irq_level(5, true);

        assert_eq!(read(&mut pic, 0x20), 0x20); // default: IRR
        write(&mut pic, 0x20, 0x0A); // read IRR explicitly
        assert_eq!(read(&mut pic, 0x20), 0x20);

        assert_eq!(pic.acknowledge(), Some(0x25));
        write(&mut pic, 0x20, 0x0B); // read ISR
        assert_eq!(read(&mut pic, 0x20), 0x20);
        write(&mut pic, 0x20, 0x0A);
        assert_eq!(read(&mut pic, 0x20), 0x00);
    }

    #[test]
    fn spurious_irq7_sets_no_in_service_bit() {
        let mut pic = init_pair();
        write(&mut pic, 0x21, 0x7F); // unmask IRQ7

        // A pulse that disappeared before INTA is spurious: the vector is
        // returned but no ISR bit is set.
        pic.set_irq_level(7, true);
        pic.set_irq_level(7, false);
        assert_eq!(pic.pending_vector(), Some(0x27));
        assert_eq!(pic.acknowledge(), Some(0x27));
        write(&mut pic, 0x20, 0x0B);
        assert_eq!(read(&mut pic, 0x20), 0x00);
        assert_eq!(pic.acknowledge(), None);

        // While the input is still asserted the interrupt is real.
        pic.set_irq_level(7, true);
        assert_eq!(pic.acknowledge(), Some(0x27));
        assert_eq!(read(&mut pic, 0x20), 0x80);
    }

    #[test]
    fn spurious_irq15_acknowledges_only_the_master() {
        let mut pic = init_pair();
        write(&mut pic, 0x21, 0x00);
        write(&mut pic, 0xA1, 0x00);
        pic.set_irq_level(2, true); // cascade input without a slave request

        assert_eq!(pic.acknowledge(), Some(0x2F));
        write(&mut pic, 0x20, 0x0B);
        assert_eq!(read(&mut pic, 0x20), 0x04); // master ISR2
        write(&mut pic, 0xA0, 0x0B);
        assert_eq!(read(&mut pic, 0xA0), 0x00); // slave has no ISR
    }

    #[test]
    fn poll_mode_reports_and_acknowledges_the_request() {
        let mut pic = init_pair();
        write(&mut pic, 0x21, 0xFE); // unmask IRQ0
        pic.set_irq_level(0, true);
        write(&mut pic, 0x20, 0x0C); // OCW3 poll
        assert_eq!(read(&mut pic, 0x20), 0x80);

        // The poll read behaved like INTA: IRQ0 is in service.
        write(&mut pic, 0x20, 0x0B);
        assert_eq!(read(&mut pic, 0x20), 0x01);

        // Nothing deliverable: the poll byte is zero.
        write(&mut pic, 0x20, 0x0C);
        assert_eq!(read(&mut pic, 0x20), 0x00);
    }

    #[test]
    fn auto_eoi_does_not_set_the_in_service_bit() {
        let mut pic = Pic8259::new();
        write(&mut pic, 0x20, 0x13); // ICW1: single, ICW4 needed
        write(&mut pic, 0x21, 0x20); // ICW2
        write(&mut pic, 0x21, 0x03); // ICW4: automatic EOI, 8086 mode
        write(&mut pic, 0x21, 0xFE); // unmask IRQ0

        pic.set_irq_level(0, true);
        assert_eq!(pic.acknowledge(), Some(0x20));
        write(&mut pic, 0x20, 0x0B);
        assert_eq!(read(&mut pic, 0x20), 0x00); // no ISR bit blocks the next one

        pic.set_irq_level(0, false);
        pic.set_irq_level(0, true);
        assert_eq!(pic.acknowledge(), Some(0x20));
    }

    #[test]
    fn out_of_range_irq_lines_are_ignored() {
        let mut pic = init_pair();
        write(&mut pic, 0x21, 0x00);
        write(&mut pic, 0xA1, 0x00);
        pic.set_irq_level(16, true);
        pic.set_irq_level(255, true);
        assert!(!pic.has_pending());
    }

    #[test]
    fn wide_accesses_are_rejected() {
        let mut pic = Pic8259::new();
        assert!(matches!(
            pic.read(0x20, AccessSize::Word),
            Err(Error::Device { .. })
        ));
        assert!(matches!(
            pic.write(0x21, AccessSize::Dword, 0),
            Err(Error::Device { .. })
        ));
        assert!(matches!(
            pic.read(0xA0, AccessSize::Qword),
            Err(Error::Device { .. })
        ));
    }

    #[test]
    fn unknown_ports_are_rejected() {
        let mut pic = Pic8259::new();
        assert!(!Pic8259::contains_port(0x30));
        assert!(matches!(
            pic.read(0x30, AccessSize::Byte),
            Err(Error::Device { .. })
        ));
        assert!(matches!(
            pic.write(0x22, AccessSize::Byte, 0),
            Err(Error::Device { .. })
        ));
    }
}
