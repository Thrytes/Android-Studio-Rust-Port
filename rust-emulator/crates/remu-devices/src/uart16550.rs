//! 16550-compatible UART (COM1).
//!
//! # Interface contract
//!
//! ```ignore
//! pub const COM1_BASE: u16 = 0x3F8;
//! pub const COM1_IRQ: u8 = 4;
//!
//! impl Uart16550 {
//!     pub fn new(base_port: u16, irq: u8) -> Self;
//!     pub fn contains_port(&self, port: u16) -> bool;          // base..base+8
//!     pub fn read(&mut self, port: u16, size: AccessSize) -> Result<u64>;
//!     pub fn write(&mut self, port: u16, size: AccessSize, value: u64) -> Result<()>;
//!     pub fn irq(&self) -> (u8, bool);                          // line, asserted
//!     pub fn take_output(&mut self) -> Vec<u8>;                 // drained TX bytes
//!     pub fn push_input(&mut self, bytes: &[u8]) -> usize;      // accepted bytes
//!     pub fn reset(&mut self);
//! }
//! ```
//!
//! Behaviour required by the Linux 8250 driver and the early serial console:
//! divisor latch (DLAB), IIR priority (RX line status > RX data/timeout >
//! THRE > MSR), THRE/TEMT status, FIFO enable/clear bits, MCR/loopback where
//! cheap, scratch register, bounded RX FIFO, and level-style IRQ assertion while
//! an enabled interrupt source is pending. TX is instantaneous: bytes are
//! queued in a bounded buffer that the machine drains after every port access.
//!
//! # Model choices
//!
//! - Only byte accesses are supported; wider accesses are rejected with
//!   [`Error::Device`].
//! - The receiver buffer holds at most 16 bytes regardless of the FCR enable
//!   bit. A byte arriving while it is full is dropped and sets the LSR overrun
//!   bit. The FIFO enable bit only changes the IIR FIFO bits, the RX trigger
//!   level and character-timeout reporting.
//! - TX is instantaneous, so LSR THRE/TEMT always read as set. The THRE
//!   *interrupt* is tracked separately: it is pending after reset and after
//!   every THR write, and is cleared by reading IIR while THRE is the
//!   highest-priority source.
//! - The transmitter output queue is bounded to 64 KiB; further bytes are
//!   dropped until the machine drains it with [`Uart16550::take_output`].
//! - No modem is attached: MSR reports CTS, DSR and DCD asserted and RI clear
//!   (a null-modem console). Delta bits are set on input transitions and
//!   cleared by reading MSR. MCR loopback is implemented.
//! - The divisor latch is stored and read back, but transfers are
//!   instantaneous, so the programmed baud rate has no observable effect.

use std::collections::VecDeque;

use remu_core::{
    error::{Error, Result},
    exit::AccessSize,
};

/// Default I/O base port of the first PC serial port (COM1).
pub const COM1_BASE: u16 = 0x3F8;

/// Default IRQ line of the first PC serial port (COM1).
pub const COM1_IRQ: u8 = 4;

/// Device name used in [`Error::Device`].
const DEVICE: &str = "uart16550";

/// Number of consecutive I/O ports occupied by the UART.
const REGISTER_COUNT: u16 = 8;

// Register offsets, relative to the configured base port.
const REG_DATA: usize = 0; // RBR read / THR write / DLL when DLAB=1
const REG_IER: usize = 1; // IER, or DLM when DLAB=1
const REG_IIR_FCR: usize = 2; // IIR read / FCR write
const REG_LCR: usize = 3;
const REG_MCR: usize = 4;
const REG_LSR: usize = 5;
const REG_MSR: usize = 6;
const REG_SCR: usize = 7;

// LCR
const LCR_DLAB: u8 = 0x80;

// IER
const IER_RX_DATA: u8 = 0x01;
const IER_THRE: u8 = 0x02;
const IER_RX_LINE_STATUS: u8 = 0x04;
const IER_MODEM_STATUS: u8 = 0x08;
const IER_ALL: u8 = 0x0F;

// IIR (bits 3-1 identify the pending source; bits 7-6 mirror FIFO enable)
const IIR_MODEM_STATUS: u8 = 0x00;
const IIR_NO_PENDING: u8 = 0x01;
const IIR_THRE: u8 = 0x02;
const IIR_RX_DATA: u8 = 0x04;
const IIR_RX_LINE_STATUS: u8 = 0x06;
const IIR_RX_TIMEOUT: u8 = 0x0C;
const IIR_FIFO_BITS: u8 = 0xC0;

// FCR
const FCR_ENABLE: u8 = 0x01;
const FCR_CLEAR_RX: u8 = 0x02;
const FCR_CLEAR_TX: u8 = 0x04;
const FCR_TRIGGER_MASK: u8 = 0xC0;

// LSR
const LSR_DR: u8 = 0x01;
const LSR_OE: u8 = 0x02;
const LSR_THRE: u8 = 0x20;
const LSR_TEMT: u8 = 0x40;

// MCR
const MCR_DTR: u8 = 0x01;
const MCR_RTS: u8 = 0x02;
const MCR_OUT1: u8 = 0x04;
const MCR_OUT2: u8 = 0x08;
const MCR_LOOPBACK: u8 = 0x10;
const MCR_MASK: u8 = 0x1F;

// MSR
const MSR_DCTS: u8 = 0x01;
const MSR_DDSR: u8 = 0x02;
const MSR_DRI: u8 = 0x04;
const MSR_DDCD: u8 = 0x08;
const MSR_CTS: u8 = 0x10;
const MSR_DSR: u8 = 0x20;
const MSR_RI: u8 = 0x40;
const MSR_DCD: u8 = 0x80;
const MSR_NULL_MODEM: u8 = MSR_CTS | MSR_DSR | MSR_DCD;

/// Capacity of the receiver buffer, in bytes.
const RX_CAPACITY: usize = 16;

/// Maximum number of transmitted bytes retained before the machine drains them.
const TX_OUTPUT_CAPACITY: usize = 64 * 1024;

/// Interrupt sources ordered by the priority the 16550 gives them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InterruptSource {
    RxLineStatus,
    RxData,
    Thre,
    ModemStatus,
}

/// Fixed-capacity byte ring used for the receiver buffer.
///
/// The capacity is a power of two, so the index arithmetic wraps with a mask
/// and can never go out of bounds.
#[derive(Debug)]
struct RxFifo {
    bytes: [u8; RX_CAPACITY],
    head: usize,
    len: usize,
}

impl RxFifo {
    const fn new() -> Self {
        Self {
            bytes: [0; RX_CAPACITY],
            head: 0,
            len: 0,
        }
    }

    const fn len(&self) -> usize {
        self.len
    }

    const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Appends `byte`; returns `false` when the ring is full.
    fn push(&mut self, byte: u8) -> bool {
        if self.len == RX_CAPACITY {
            return false;
        }
        let index = (self.head + self.len) & (RX_CAPACITY - 1);
        self.bytes[index] = byte;
        self.len += 1;
        true
    }

    /// Removes and returns the oldest byte.
    fn pop(&mut self) -> Option<u8> {
        if self.len == 0 {
            return None;
        }
        let byte = self.bytes[self.head];
        self.head = (self.head + 1) & (RX_CAPACITY - 1);
        self.len -= 1;
        Some(byte)
    }

    fn clear(&mut self) {
        self.head = 0;
        self.len = 0;
    }
}

/// 16550-compatible UART controller.
#[derive(Debug)]
pub struct Uart16550 {
    base: u16,
    irq: u8,
    dll: u8,
    dlm: u8,
    ier: u8,
    fcr: u8,
    lcr: u8,
    mcr: u8,
    scr: u8,
    /// Sticky receiver error bits (currently only overrun) shown in LSR.
    lsr_errors: u8,
    /// Current modem input levels (the upper nibble of MSR).
    msr_inputs: u8,
    /// Pending modem status changes (the lower nibble of MSR).
    msr_delta: u8,
    /// THRE interrupt pending; separate from the always-set LSR THRE bit.
    thre_pending: bool,
    /// A character-timeout interrupt is pending because RX data is below the
    /// FIFO trigger level.
    rx_timeout: bool,
    rx: RxFifo,
    tx: VecDeque<u8>,
}

impl Uart16550 {
    /// Creates a UART at `base_port` (eight consecutive ports) wired to `irq`.
    pub fn new(base_port: u16, irq: u8) -> Self {
        let mut uart = Self {
            base: base_port,
            irq,
            dll: 0,
            dlm: 0,
            ier: 0,
            fcr: 0,
            lcr: 0,
            mcr: 0,
            scr: 0,
            lsr_errors: 0,
            msr_inputs: 0,
            msr_delta: 0,
            thre_pending: false,
            rx_timeout: false,
            rx: RxFifo::new(),
            tx: VecDeque::new(),
        };
        uart.reset();
        uart
    }

    /// Returns `true` when `port` is one of the eight registers at `base..base+8`.
    ///
    /// The range wraps at the end of the 16-bit port space, matching the
    /// hardware address decoder.
    pub fn contains_port(&self, port: u16) -> bool {
        port.wrapping_sub(self.base) < REGISTER_COUNT
    }

    /// Reads one byte from a UART register.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Device`] when `port` is not owned by this device or
    /// `size` is wider than a byte.
    pub fn read(&mut self, port: u16, size: AccessSize) -> Result<u64> {
        let offset = self.access_offset(port, size)?;
        let value = match offset {
            REG_DATA if self.divisor_latch() => self.dll,
            REG_DATA => self.read_rbr(),
            REG_IER if self.divisor_latch() => self.dlm,
            REG_IER => self.ier,
            REG_IIR_FCR => self.read_iir(),
            REG_LCR => self.lcr,
            REG_MCR => self.mcr,
            REG_LSR => self.read_lsr(),
            REG_MSR => self.read_msr(),
            REG_SCR => self.scr,
            _ => 0,
        };
        Ok(u64::from(value))
    }

    /// Writes one byte to a UART register.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Device`] when `port` is not owned by this device or
    /// `size` is wider than a byte.
    pub fn write(&mut self, port: u16, size: AccessSize, value: u64) -> Result<()> {
        let offset = self.access_offset(port, size)?;
        let byte = value as u8; // only byte accesses reach this point
        match offset {
            REG_DATA if self.divisor_latch() => self.dll = byte,
            REG_DATA => self.write_thr(byte),
            REG_IER if self.divisor_latch() => self.dlm = byte,
            REG_IER => self.ier = byte & IER_ALL,
            REG_IIR_FCR => self.write_fcr(byte),
            REG_LCR => self.lcr = byte,
            REG_MCR => self.write_mcr(byte),
            REG_LSR | REG_MSR => {}
            REG_SCR => self.scr = byte,
            _ => {}
        }
        Ok(())
    }

    /// Returns the configured IRQ line and whether it is currently asserted.
    ///
    /// The line is level-asserted while an IER-enabled source is pending and
    /// MCR OUT2 is set, as on a PC.
    pub fn irq(&self) -> (u8, bool) {
        (self.irq, self.irq_asserted())
    }

    /// Drains and returns the bytes queued for the console since the last call.
    pub fn take_output(&mut self) -> Vec<u8> {
        self.tx.drain(..).collect()
    }

    /// Queues bytes received from the host console and returns how many were
    /// accepted.
    ///
    /// Bytes that do not fit in the receiver buffer are dropped and set the
    /// LSR overrun bit.
    pub fn push_input(&mut self, bytes: &[u8]) -> usize {
        let mut accepted = 0;
        for &byte in bytes {
            if !self.rx.push(byte) {
                self.lsr_errors |= LSR_OE;
                break;
            }
            accepted += 1;
            self.note_rx_arrival();
        }
        accepted
    }

    /// Restores the power-on register state.
    ///
    /// The base port and IRQ line configured at construction are kept.
    pub fn reset(&mut self) {
        self.dll = 0;
        self.dlm = 0;
        self.ier = 0;
        self.fcr = 0;
        self.lcr = 0;
        self.mcr = 0;
        self.scr = 0;
        self.lsr_errors = 0;
        self.msr_inputs = MSR_NULL_MODEM;
        self.msr_delta = 0;
        self.thre_pending = true;
        self.rx_timeout = false;
        self.rx.clear();
        self.tx.clear();
    }

    fn divisor_latch(&self) -> bool {
        self.lcr & LCR_DLAB != 0
    }

    fn fifo_enabled(&self) -> bool {
        self.fcr & FCR_ENABLE != 0
    }

    /// RX trigger level selected by FCR bits 7-6 (1, 4, 8 or 14 bytes).
    fn rx_trigger(&self) -> usize {
        if !self.fifo_enabled() {
            return 1;
        }
        match self.fcr & FCR_TRIGGER_MASK {
            0x00 => 1,
            0x40 => 4,
            0x80 => 8,
            _ => 14,
        }
    }

    /// `true` when a byte is available to the guest or a character timeout
    /// interrupt should be raised.
    fn rx_data_pending(&self) -> bool {
        !self.rx.is_empty() && (self.rx.len() >= self.rx_trigger() || self.rx_timeout)
    }

    fn pending_source(&self) -> Option<InterruptSource> {
        if self.lsr_errors != 0 && self.ier & IER_RX_LINE_STATUS != 0 {
            Some(InterruptSource::RxLineStatus)
        } else if self.rx_data_pending() && self.ier & IER_RX_DATA != 0 {
            Some(InterruptSource::RxData)
        } else if self.thre_pending && self.ier & IER_THRE != 0 {
            Some(InterruptSource::Thre)
        } else if self.msr_delta != 0 && self.ier & IER_MODEM_STATUS != 0 {
            Some(InterruptSource::ModemStatus)
        } else {
            None
        }
    }

    fn irq_asserted(&self) -> bool {
        self.mcr & MCR_OUT2 != 0 && self.pending_source().is_some()
    }

    fn access_offset(&self, port: u16, size: AccessSize) -> Result<usize> {
        if size != AccessSize::Byte {
            return Err(Error::Device {
                device: DEVICE,
                details: format!(
                    "unsupported {size} access at port {port:#06x}: only byte accesses are supported"
                ),
            });
        }
        let offset = port.wrapping_sub(self.base);
        if offset >= REGISTER_COUNT {
            return Err(Error::Device {
                device: DEVICE,
                details: format!(
                    "port {port:#06x} is outside {:#06x}..{:#06x}",
                    self.base,
                    self.base.wrapping_add(REGISTER_COUNT)
                ),
            });
        }
        Ok(usize::from(offset))
    }

    fn read_rbr(&mut self) -> u8 {
        let byte = self.rx.pop().unwrap_or(0);
        // A remaining partial FIFO keeps the character-timeout interrupt
        // pending, mirroring how real hardware retries it after four
        // character times.
        self.rx_timeout =
            self.fifo_enabled() && !self.rx.is_empty() && self.rx.len() < self.rx_trigger();
        byte
    }

    fn read_iir(&mut self) -> u8 {
        let source = self.pending_source();
        let mut value = if self.fifo_enabled() {
            IIR_FIFO_BITS
        } else {
            0
        };
        value |= match source {
            Some(InterruptSource::RxLineStatus) => IIR_RX_LINE_STATUS,
            Some(InterruptSource::RxData) => {
                if self.rx_timeout && self.fifo_enabled() {
                    IIR_RX_TIMEOUT
                } else {
                    IIR_RX_DATA
                }
            }
            Some(InterruptSource::Thre) => IIR_THRE,
            Some(InterruptSource::ModemStatus) => IIR_MODEM_STATUS,
            None => IIR_NO_PENDING,
        };
        if source == Some(InterruptSource::Thre) {
            self.thre_pending = false;
        }
        value
    }

    fn read_lsr(&mut self) -> u8 {
        let mut value = LSR_THRE | LSR_TEMT; // TX is instantaneous
        if !self.rx.is_empty() {
            value |= LSR_DR;
        }
        value |= self.lsr_errors;
        self.lsr_errors = 0;
        value
    }

    fn read_msr(&mut self) -> u8 {
        let value = self.msr_inputs | self.msr_delta;
        self.msr_delta = 0;
        value
    }

    fn write_thr(&mut self, byte: u8) {
        if self.mcr & MCR_LOOPBACK != 0 {
            if self.rx.push(byte) {
                self.note_rx_arrival();
            } else {
                self.lsr_errors |= LSR_OE;
            }
        } else if self.tx.len() < TX_OUTPUT_CAPACITY {
            self.tx.push_back(byte);
        }
        self.thre_pending = true;
    }

    fn write_fcr(&mut self, value: u8) {
        self.fcr = value & (FCR_ENABLE | FCR_TRIGGER_MASK);
        if value & FCR_CLEAR_RX != 0 {
            self.rx.clear();
        }
        if value & FCR_CLEAR_TX != 0 {
            self.tx.clear();
        }
        self.rx_timeout =
            self.fifo_enabled() && !self.rx.is_empty() && self.rx.len() < self.rx_trigger();
    }

    fn write_mcr(&mut self, value: u8) {
        self.mcr = value & MCR_MASK;
        self.refresh_modem_inputs();
    }

    /// Recomputes the MSR input levels after MCR changed and records deltas.
    ///
    /// In loopback, DTR/RTS/OUT1/OUT2 drive DSR/CTS/RI/DCD respectively; with
    /// no modem attached, CTS, DSR and DCD are tied asserted.
    fn refresh_modem_inputs(&mut self) {
        let inputs = if self.mcr & MCR_LOOPBACK != 0 {
            let mut inputs = 0;
            if self.mcr & MCR_RTS != 0 {
                inputs |= MSR_CTS;
            }
            if self.mcr & MCR_DTR != 0 {
                inputs |= MSR_DSR;
            }
            if self.mcr & MCR_OUT1 != 0 {
                inputs |= MSR_RI;
            }
            if self.mcr & MCR_OUT2 != 0 {
                inputs |= MSR_DCD;
            }
            inputs
        } else {
            MSR_NULL_MODEM
        };
        let changed = self.msr_inputs ^ inputs;
        self.msr_inputs = inputs;
        if changed & MSR_CTS != 0 {
            self.msr_delta |= MSR_DCTS;
        }
        if changed & MSR_DSR != 0 {
            self.msr_delta |= MSR_DDSR;
        }
        if changed & MSR_RI != 0 {
            self.msr_delta |= MSR_DRI;
        }
        if changed & MSR_DCD != 0 {
            self.msr_delta |= MSR_DDCD;
        }
    }

    /// Updates timeout state after a byte entered the RX buffer.
    fn note_rx_arrival(&mut self) {
        self.rx_timeout =
            self.fifo_enabled() && !self.rx.is_empty() && self.rx.len() < self.rx_trigger();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uart() -> Uart16550 {
        Uart16550::new(COM1_BASE, COM1_IRQ)
    }

    fn write_reg(uart: &mut Uart16550, offset: u16, value: u8) {
        uart.write(COM1_BASE + offset, AccessSize::Byte, u64::from(value))
            .expect("byte write should be accepted");
    }

    fn read_reg(uart: &mut Uart16550, offset: u16) -> u8 {
        uart.read(COM1_BASE + offset, AccessSize::Byte)
            .expect("byte read should be accepted") as u8
    }

    #[test]
    fn contains_port_covers_eight_registers() {
        let uart = uart();
        assert!(uart.contains_port(COM1_BASE));
        assert!(uart.contains_port(COM1_BASE + 7));
        assert!(!uart.contains_port(COM1_BASE + 8));
        assert!(!uart.contains_port(COM1_BASE.wrapping_sub(1)));
        assert!(!uart.contains_port(0));

        // The range wraps at the top of the 16-bit port space.
        let wrapped = Uart16550::new(u16::MAX - 3, COM1_IRQ);
        assert!(wrapped.contains_port(u16::MAX));
        assert!(wrapped.contains_port(0));
        assert!(wrapped.contains_port(3));
        assert!(!wrapped.contains_port(4));
    }

    #[test]
    fn divisor_latch_switches_register_bank() {
        let mut uart = uart();
        write_reg(&mut uart, 3, LCR_DLAB);
        write_reg(&mut uart, 0, 0x0C); // DLL
        write_reg(&mut uart, 1, 0x00); // DLM
        assert_eq!(read_reg(&mut uart, 0), 0x0C);
        assert_eq!(read_reg(&mut uart, 1), 0x00);

        write_reg(&mut uart, 3, 0x03); // 8N1, DLAB cleared
        assert_eq!(read_reg(&mut uart, 3), 0x03);
        write_reg(&mut uart, 0, b'X'); // THR, not DLL
        assert_eq!(uart.take_output(), b"X");
        assert_eq!(read_reg(&mut uart, 0), 0); // RBR is empty

        write_reg(&mut uart, 3, LCR_DLAB);
        assert_eq!(read_reg(&mut uart, 0), 0x0C); // DLL unchanged
    }

    #[test]
    fn thre_interrupt_lifecycle() {
        let mut uart = uart();
        assert_eq!(uart.irq(), (COM1_IRQ, false));

        write_reg(&mut uart, 1, IER_THRE);
        assert!(!uart.irq().1, "OUT2 is required to drive the IRQ line");

        write_reg(&mut uart, 4, MCR_OUT2);
        assert!(uart.irq().1, "THRE is pending after reset");
        assert_eq!(read_reg(&mut uart, 2) & 0x0F, IIR_THRE);
        assert!(!uart.irq().1, "reading IIR cleared the THRE interrupt");

        write_reg(&mut uart, 0, b'A');
        assert!(uart.irq().1, "a THR write re-arms THRE");
        assert_eq!(uart.take_output(), b"A");
        assert_eq!(read_reg(&mut uart, 2) & 0x0F, IIR_THRE);
        assert!(!uart.irq().1);
    }

    #[test]
    fn iir_priority_orders_line_status_rx_thre_modem() {
        let mut uart = uart();
        write_reg(&mut uart, 1, IER_ALL);
        write_reg(&mut uart, 4, MCR_OUT2 | MCR_LOOPBACK | MCR_RTS);
        // Entering loopback changes DSR/DCD inputs, so modem status is pending.
        assert_eq!(uart.push_input(b"x"), 1);

        assert_eq!(read_reg(&mut uart, 2) & 0x0F, IIR_RX_DATA);
        assert_eq!(read_reg(&mut uart, 0), b'x');
        assert_eq!(read_reg(&mut uart, 2) & 0x0F, IIR_THRE);
        assert_eq!(
            read_reg(&mut uart, 2) & 0x0F,
            IIR_MODEM_STATUS,
            "reading IIR for THRE must not clear modem status"
        );
        let _ = read_reg(&mut uart, 6);
        assert_eq!(read_reg(&mut uart, 2), IIR_NO_PENDING);

        // An overrun is reported as RX line status, ahead of RX data.
        assert_eq!(uart.push_input(&[0x55; RX_CAPACITY + 1]), RX_CAPACITY);
        assert_eq!(read_reg(&mut uart, 2) & 0x0F, IIR_RX_LINE_STATUS);
        assert_eq!(read_reg(&mut uart, 5) & LSR_OE, LSR_OE);
        assert_eq!(read_reg(&mut uart, 2) & 0x0F, IIR_RX_DATA);
    }

    #[test]
    fn rx_fifo_preserves_order_and_drives_irq() {
        let mut uart = uart();
        write_reg(&mut uart, 1, IER_RX_DATA);
        write_reg(&mut uart, 4, MCR_OUT2);
        assert_eq!(uart.push_input(b"abc"), 3);
        assert!(uart.irq().1);

        assert_eq!(read_reg(&mut uart, 5) & LSR_DR, LSR_DR);
        assert_eq!(read_reg(&mut uart, 0), b'a');
        assert_eq!(read_reg(&mut uart, 0), b'b');
        assert!(uart.irq().1);
        assert_eq!(read_reg(&mut uart, 0), b'c');
        assert!(!uart.irq().1);
        assert_eq!(read_reg(&mut uart, 0), 0, "empty RBR reads as zero");
    }

    #[test]
    fn fifo_enable_and_clear_bits() {
        let mut uart = uart();
        assert_eq!(read_reg(&mut uart, 2), IIR_NO_PENDING);

        write_reg(&mut uart, 2, FCR_ENABLE);
        assert_eq!(read_reg(&mut uart, 2), IIR_FIFO_BITS | IIR_NO_PENDING);

        assert_eq!(uart.push_input(b"hello"), 5);
        write_reg(&mut uart, 2, FCR_ENABLE | FCR_CLEAR_RX);
        assert_eq!(read_reg(&mut uart, 0), 0, "RX FIFO was cleared");

        write_reg(&mut uart, 0, b'T');
        assert_eq!(uart.take_output(), b"T");
        write_reg(&mut uart, 0, b'U');
        write_reg(&mut uart, 2, FCR_ENABLE | FCR_CLEAR_TX);
        assert!(uart.take_output().is_empty(), "TX FIFO was cleared");

        write_reg(&mut uart, 2, 0); // disable FIFOs
        assert_eq!(read_reg(&mut uart, 2), IIR_NO_PENDING);
    }

    #[test]
    fn lsr_reports_data_thre_temt_and_overrun() {
        let mut uart = uart();
        let lsr = read_reg(&mut uart, 5);
        assert_eq!(lsr & (LSR_THRE | LSR_TEMT), LSR_THRE | LSR_TEMT);
        assert_eq!(lsr & (LSR_DR | LSR_OE), 0);

        write_reg(&mut uart, 0, b'x');
        let lsr = read_reg(&mut uart, 5);
        assert_eq!(
            lsr & (LSR_THRE | LSR_TEMT),
            LSR_THRE | LSR_TEMT,
            "TX is instantaneous"
        );

        uart.push_input(b"y");
        assert_eq!(read_reg(&mut uart, 5) & LSR_DR, LSR_DR);
        assert_eq!(read_reg(&mut uart, 5) & LSR_DR, LSR_DR, "stays until read");
        read_reg(&mut uart, 0);
        assert_eq!(read_reg(&mut uart, 5) & LSR_DR, 0);

        assert_eq!(uart.push_input(&[0xAA; RX_CAPACITY + 1]), RX_CAPACITY);
        let lsr = read_reg(&mut uart, 5);
        assert_eq!(lsr & LSR_OE, LSR_OE);
        assert_eq!(read_reg(&mut uart, 5) & LSR_OE, 0, "read clears overrun");
    }

    #[test]
    fn tx_output_is_captured_and_drained() {
        let mut uart = uart();
        for &byte in b"Hi!" {
            write_reg(&mut uart, 0, byte);
        }
        assert_eq!(uart.take_output(), b"Hi!");
        assert!(uart.take_output().is_empty());
    }

    #[test]
    fn rx_and_tx_buffers_are_bounded() {
        let mut uart = uart();
        assert_eq!(uart.push_input(&[]), 0);
        assert_eq!(uart.push_input(&[0x5A; 100]), RX_CAPACITY);
        for _ in 0..RX_CAPACITY {
            assert_eq!(read_reg(&mut uart, 0), 0x5A);
        }
        assert_eq!(read_reg(&mut uart, 0), 0);
        assert_eq!(read_reg(&mut uart, 5) & LSR_OE, LSR_OE, "drops set overrun");

        let mut tx_uart = Uart16550::new(COM1_BASE, COM1_IRQ);
        for value in 0..=TX_OUTPUT_CAPACITY {
            write_reg(&mut tx_uart, 0, value as u8);
        }
        let output = tx_uart.take_output();
        assert_eq!(output.len(), TX_OUTPUT_CAPACITY);
        assert_eq!(output[0], 0);
        assert_eq!(
            output[TX_OUTPUT_CAPACITY - 1],
            (TX_OUTPUT_CAPACITY - 1) as u8
        );
    }

    #[test]
    fn scratch_register_round_trips() {
        let mut uart = uart();
        write_reg(&mut uart, 7, 0xA5);
        assert_eq!(read_reg(&mut uart, 7), 0xA5);
        write_reg(&mut uart, 3, LCR_DLAB);
        assert_eq!(read_reg(&mut uart, 7), 0xA5, "DLAB does not affect SCR");
        uart.reset();
        assert_eq!(read_reg(&mut uart, 7), 0);
    }

    #[test]
    fn irq_is_gated_by_mcr_out2() {
        let mut uart = uart();
        write_reg(&mut uart, 1, IER_ALL);
        assert!(!uart.irq().1);

        write_reg(&mut uart, 4, MCR_OUT2);
        assert!(uart.irq().1, "THRE is pending from reset");
        assert_eq!(read_reg(&mut uart, 4) & MCR_OUT2, MCR_OUT2, "MCR readable");

        write_reg(&mut uart, 4, 0);
        assert!(!uart.irq().1);

        write_reg(&mut uart, 4, MCR_OUT2);
        assert!(uart.irq().1);
    }

    #[test]
    fn wide_accesses_are_rejected() {
        let mut uart = uart();
        for size in [AccessSize::Word, AccessSize::Dword, AccessSize::Qword] {
            assert!(matches!(
                uart.read(COM1_BASE, size),
                Err(Error::Device { .. })
            ));
            assert!(matches!(
                uart.write(COM1_BASE, size, 0),
                Err(Error::Device { .. })
            ));
        }
        assert!(matches!(
            uart.read(COM1_BASE + 8, AccessSize::Byte),
            Err(Error::Device { .. })
        ));
        assert!(matches!(
            uart.write(COM1_BASE.wrapping_sub(1), AccessSize::Byte, 0),
            Err(Error::Device { .. })
        ));
    }

    #[test]
    fn loopback_connects_modem_outputs_and_receiver() {
        let mut uart = uart();
        write_reg(&mut uart, 1, IER_RX_DATA | IER_MODEM_STATUS);
        assert_eq!(read_reg(&mut uart, 6) & 0xF0, MSR_NULL_MODEM);
        assert_eq!(read_reg(&mut uart, 6) & 0x0F, 0);

        write_reg(&mut uart, 4, MCR_OUT2 | MCR_LOOPBACK);
        let msr = read_reg(&mut uart, 6);
        assert_eq!(msr & 0xF0, MSR_DCD, "only OUT2 is set, so only DCD loops");
        assert_eq!(msr & 0x03, MSR_DCTS | MSR_DDSR, "CTS and DSR dropped");
        assert_eq!(read_reg(&mut uart, 6) & 0x0F, 0, "deltas clear on read");

        write_reg(&mut uart, 4, MCR_OUT2 | MCR_LOOPBACK | MCR_DTR | MCR_RTS);
        let msr = read_reg(&mut uart, 6);
        assert_eq!(msr & (MSR_CTS | MSR_DSR), MSR_CTS | MSR_DSR);
        assert_eq!(msr & (MSR_DCTS | MSR_DDSR), MSR_DCTS | MSR_DDSR);

        write_reg(&mut uart, 0, b'L');
        assert!(uart.irq().1, "the looped byte is pending RX data");
        assert_eq!(read_reg(&mut uart, 0), b'L', "TX loops back into RX");
        assert!(uart.take_output().is_empty(), "loopback does not reach TX");

        write_reg(
            &mut uart,
            4,
            MCR_OUT2 | MCR_LOOPBACK | MCR_DTR | MCR_RTS | MCR_OUT1,
        );
        let msr = read_reg(&mut uart, 6);
        assert_eq!(msr & MSR_RI, MSR_RI);
        assert_eq!(msr & MSR_DRI, MSR_DRI);

        write_reg(&mut uart, 4, MCR_OUT2);
        assert_eq!(read_reg(&mut uart, 6) & 0xF0, MSR_NULL_MODEM);
    }

    #[test]
    fn reset_restores_power_on_state() {
        let mut uart = uart();
        write_reg(&mut uart, 3, LCR_DLAB);
        write_reg(&mut uart, 0, 0x11);
        write_reg(&mut uart, 1, 0x22);
        write_reg(&mut uart, 3, 0x03);
        write_reg(&mut uart, 1, IER_ALL);
        write_reg(&mut uart, 2, FCR_ENABLE | FCR_CLEAR_RX);
        write_reg(&mut uart, 4, MCR_MASK);
        write_reg(&mut uart, 7, 0x77);
        uart.push_input(b"data");
        write_reg(&mut uart, 0, b'Z');

        uart.reset();

        assert_eq!(read_reg(&mut uart, 1), 0);
        assert_eq!(read_reg(&mut uart, 3), 0);
        assert_eq!(read_reg(&mut uart, 7), 0);
        assert_eq!(read_reg(&mut uart, 5) & (LSR_DR | LSR_OE), 0);
        assert_eq!(
            read_reg(&mut uart, 5) & (LSR_THRE | LSR_TEMT),
            LSR_THRE | LSR_TEMT
        );
        assert_eq!(read_reg(&mut uart, 6) & 0xF0, MSR_NULL_MODEM);
        assert_eq!(read_reg(&mut uart, 6) & 0x0F, 0);
        assert!(uart.take_output().is_empty());
        assert_eq!(read_reg(&mut uart, 0), 0);

        write_reg(&mut uart, 3, LCR_DLAB);
        assert_eq!(read_reg(&mut uart, 0), 0);
        assert_eq!(read_reg(&mut uart, 1), 0);
        write_reg(&mut uart, 3, 0);

        write_reg(&mut uart, 1, IER_THRE);
        write_reg(&mut uart, 4, MCR_OUT2);
        assert!(uart.irq().1, "THRE is pending again after reset");
    }

    #[test]
    fn ier_stores_only_implemented_bits() {
        let mut uart = uart();
        write_reg(&mut uart, 1, 0xFF);
        assert_eq!(read_reg(&mut uart, 1), IER_ALL);
    }

    #[test]
    fn fifo_trigger_level_controls_timeout_iir() {
        let mut uart = uart();
        write_reg(&mut uart, 1, IER_RX_DATA);
        write_reg(&mut uart, 4, MCR_OUT2);
        write_reg(&mut uart, 2, FCR_ENABLE | 0x40); // trigger level 4

        assert_eq!(uart.push_input(b"a"), 1);
        assert_eq!(read_reg(&mut uart, 2) & 0x0F, IIR_RX_TIMEOUT);
        assert!(uart.irq().1);
        assert_eq!(read_reg(&mut uart, 0), b'a');
        assert!(!uart.irq().1);

        assert_eq!(uart.push_input(b"abcd"), 4);
        assert_eq!(read_reg(&mut uart, 2) & 0x0F, IIR_RX_DATA);

        // Dropping below the trigger level re-arms the timeout interrupt.
        assert_eq!(read_reg(&mut uart, 0), b'a');
        assert_eq!(read_reg(&mut uart, 2) & 0x0F, IIR_RX_TIMEOUT);
    }
}
