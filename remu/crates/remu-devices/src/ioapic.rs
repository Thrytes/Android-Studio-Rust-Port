//! 82093AA I/O Advanced Programmable Interrupt Controller.
//!
//! # Memory-mapped interface
//!
//! The device lives at [`IoApic::MMIO_BASE`] (`0xFEC00000`, one 4 KiB page):
//!
//! | Offset | Register |
//! | --- | --- |
//! | `0x00` | `IOREGSEL` (indirect register index, 32-bit) |
//! | `0x10` | `IOWIN` (indirect register data, 32-bit) |
//! | `0x40` | `EOI` (32-bit write of the vector to retire) |
//!
//! Indirect registers: `0x00` ID, `0x01` version, `0x02..=0x31` the 24
//! redirection table entries (two 32-bit halves each).
//!
//! # Interface contract
//!
//! ```ignore
//! impl IoApic {
//!     pub const MMIO_BASE: u64 = 0xFEC0_0000;
//!     pub const MMIO_SIZE: u64 = 0x1000;
//!     pub fn new() -> Self;
//!     pub fn read(&mut self, offset: u32, size: AccessSize) -> Result<u64>;
//!     pub fn write(&mut self, offset: u32, size: AccessSize, value: u64) -> Result<()>;
//!     pub fn set_line_level(&mut self, gsi: u32, asserted: bool);
//!     pub fn acknowledge(&mut self) -> Option<u8>;   // vector; marks in service
//!     pub fn eoi(&mut self, vector: u8);
//!     pub fn reset(&mut self);
//! }
//! ```
//!
//! Redirection entry layout (64-bit): vector[0:8], delivery mode[8:11],
//! destination mode[11], delivery status[12], polarity[13], remote IRR[14],
//! trigger mode[15], mask[16], destination[56:64].
//!
//! Delivery model: `set_line_level` latches an edge (rising) for
//! edge-triggered entries and tracks the level for level-triggered ones. An
//! unmasked entry with a pending request is deliverable; `acknowledge` returns
//! the lowest vector among deliverable entries for the legacy path,
//! consumes an edge request, and marks a level-triggered entry in service. `eoi`
//! clears the in-service state for that vector and re-arms a level-triggered
//! entry whose line is still asserted. The single-VP path uses fixed physical delivery. The SMP path selects
//! a fixed or lowest-priority route and commits it after injection.
//!
//! # Model choices
//!
//! - Only 32-bit accesses are accepted; byte, word and qword accesses are
//!   rejected with [`Error::Device`]. The registers are 32 bits wide and
//!   Linux uses `readl`/`writel`.
//! - Offsets inside the 4 KiB page that are not `IOREGSEL`, `IOWIN` or `EOI`
//!   read as zero and ignore writes, like unimplemented registers on the
//!   chip. Offsets outside the page are rejected with [`Error::Device`].
//!   Indirect register indices outside the implemented ranges behave the
//!   same way.
//! - The ID register holds an 8-bit APIC ID in bits 24..32 (the 82093AA
//!   implemented four bits; xAPIC IDs are eight bits wide). `IOREGSEL` only
//!   implements the low eight bits; the version register is read-only.
//! - `set_line_level` takes the logical assertion state of the line: the
//!   polarity bit is stored and reported to the guest, but the platform, not
//!   this device, decides how an electrical level maps to assertion.
//! - Because there is no local APIC in this device, the remote IRR bit is the
//!   in-service marker for level-triggered entries: it is set by
//!   `acknowledge` and cleared by `eoi`. The delivery status bit is transient
//!   on hardware and always reads as zero here, since delivery is synchronous.
//! - The destination field is stored and read back; routing to a specific
//!   local APIC is the machine's job and is not modelled here.

use remu_core::{
    error::{Error, Result},
    exit::AccessSize,
};

/// Name used in [`Error::Device`] values.
const DEVICE: &str = "ioapic";

/// Number of redirection entries implemented (the 82093AA has 24).
const REDIRECTION_ENTRIES: usize = 24;

// MMIO offsets inside the 4 KiB page.
const IOREGSEL_OFFSET: u32 = 0x00;
const IOWIN_OFFSET: u32 = 0x10;
const EOI_OFFSET: u32 = 0x40;

/// Only the low eight bits of `IOREGSEL` select a register.
const IOREGSEL_MASK: u32 = 0xFF;

// Indirect register indices.
const REG_ID: u32 = 0x00;
const REG_VERSION: u32 = 0x01;
const REG_REDIRECTION_START: u32 = 0x10;

/// Version register: version `0x20` and `entries - 1` in bits 16..24.
const VERSION_REGISTER: u32 = 0x20 | ((REDIRECTION_ENTRIES as u32 - 1) << 16);

/// Position and width of the APIC ID field in the ID register.
const ID_SHIFT: u32 = 24;
const ID_MASK: u32 = 0xFF;

// Redirection entry fields (low half unless noted).
const VECTOR_MASK: u32 = 0xFF;
const DELIVERY_MODE_SHIFT: u32 = 8;
const DELIVERY_MODE_MASK: u32 = 0x7;
const DESTINATION_MODE_LOGICAL: u32 = 1 << 11;
const POLARITY_ACTIVE_LOW: u32 = 1 << 13;
const REMOTE_IRR: u32 = 1 << 14;
const TRIGGER_LEVEL: u32 = 1 << 15;
const MASK: u32 = 1 << 16;
/// The destination field lives in the high half.
const DESTINATION_SHIFT: u32 = 24;

/// Fixed delivery mode: the only mode this model delivers.
const DELIVERY_MODE_FIXED: u8 = 0;

/// Read-only snapshot of one redirection entry, for diagnostics.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EntryState {
    /// Interrupt vector delivered for this pin.
    pub vector: u8,
    /// Mask bit.
    pub masked: bool,
    /// Remote IRR of a level-triggered entry.
    pub remote_irr: bool,
    /// Latched edge request.
    pub latched: bool,
    /// Current input line level.
    pub level: bool,
    /// Trigger mode: `true` means level-triggered.
    pub trigger_level: bool,
    /// Destination mode: `true` selects logical addressing.
    pub destination_logical: bool,
    /// Delivery mode field.
    pub delivery_mode: u8,
}

/// The I/O APIC: 24 redirection entries behind a two-register indirect
/// window, plus an end-of-interrupt register.
#[derive(Clone, Debug)]
pub struct IoApic {
    /// APIC ID reported by indirect register `0x00`.
    id: u8,
    /// Currently selected indirect register (`IOREGSEL`).
    ioregsel: u32,
    /// Redirection table.
    entries: [RedirectionEntry; REDIRECTION_ENTRIES],
}

impl IoApic {
    /// Base address of the 4 KiB memory-mapped register window.
    pub const MMIO_BASE: u64 = 0xFEC0_0000;
    /// Size of the memory-mapped register window.
    pub const MMIO_SIZE: u64 = 0x1000;

    /// Creates the I/O APIC in its power-on state: ID 0, `IOREGSEL` 0 and all
    /// 24 redirection entries masked with vector 0.
    pub const fn new() -> Self {
        Self {
            id: 0,
            ioregsel: 0,
            entries: [RedirectionEntry::power_on(); REDIRECTION_ENTRIES],
        }
    }

    /// Reads a 32-bit MMIO register.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Device`] for a non-dword access or an offset outside
    /// [`Self::MMIO_SIZE`].
    pub fn read(&mut self, offset: u32, size: AccessSize) -> Result<u64> {
        require_dword(size)?;
        let offset = checked_offset(offset)?;
        let value = match offset {
            IOREGSEL_OFFSET => self.ioregsel,
            IOWIN_OFFSET => self.read_indirect(),
            // The EOI register is write-only; unimplemented offsets read 0.
            _ => 0,
        };
        Ok(u64::from(value))
    }

    /// Writes a 32-bit MMIO register.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Device`] for a non-dword access or an offset outside
    /// [`Self::MMIO_SIZE`].
    pub fn write(&mut self, offset: u32, size: AccessSize, value: u64) -> Result<()> {
        require_dword(size)?;
        let offset = checked_offset(offset)?;
        // A dword access only carries the low 32 bits.
        let value = value as u32;
        match offset {
            IOREGSEL_OFFSET => self.ioregsel = value & IOREGSEL_MASK,
            IOWIN_OFFSET => self.write_indirect(value),
            EOI_OFFSET => self.eoi((value & VECTOR_MASK) as u8),
            _ => {}
        }
        Ok(())
    }

    /// Drives one interrupt input line.
    ///
    /// Edge-triggered entries latch a request on a rising edge; level-triggered
    /// entries follow the level. GSIs outside the 24 implemented entries are
    /// ignored. `asserted` is the logical assertion state, so the polarity bit
    /// does not invert it (see the module documentation).
    pub fn set_line_level(&mut self, gsi: u32, asserted: bool) {
        let Some(entry) = self.entries.get_mut(gsi as usize) else {
            return;
        };
        let was_asserted = entry.level;
        entry.level = asserted;
        if !entry.trigger_level && asserted && !was_asserted {
            entry.latched = true;
        }
    }

    /// Diagnostic: the indirect register currently selected by `IOREGSEL`.
    pub fn selected_register(&self) -> u32 {
        self.ioregsel
    }

    /// Diagnostic snapshot of one redirection entry.
    pub fn entry_state(&self, gsi: u32) -> Option<EntryState> {
        self.entries.get(gsi as usize).map(|entry| EntryState {
            vector: entry.vector,
            masked: entry.masked,
            remote_irr: entry.remote_irr,
            latched: entry.latched,
            level: entry.level,
            trigger_level: entry.trigger_level,
            destination_logical: entry.destination_logical,
            delivery_mode: entry.delivery_mode,
        })
    }

    /// Select an SMP route without consuming it until WHPX accepts it.
    pub fn route(
        &self,
        count: u32,
    ) -> Result<Option<(usize, remu_core::hypervisor::InterruptRequest)>> {
        self.route_excluding_timer(count, false)
    }

    /// Leave a blocked PIT edge latched while other pins remain deliverable.
    pub fn route_excluding_timer(
        &self,
        count: u32,
        blocked: bool,
    ) -> Result<Option<(usize, remu_core::hypervisor::InterruptRequest)>> {
        let Some((pin, e)) = self
            .entries
            .iter()
            .enumerate()
            .filter(|(pin, e)| (!blocked || *pin != 0) && !e.masked && e.requested())
            .max_by_key(|(_, e)| e.vector)
        else {
            return Ok(None);
        };
        let dest = u32::from(e.destination);
        if !(1..=4).contains(&count)
            || e.vector < 16
            || e.delivery_mode > 1
            || (dest != 255
                && if e.destination_logical {
                    dest == 0 || dest >= (1 << count)
                } else {
                    dest >= count
                })
        {
            return Err(Error::InvalidState(format!("invalid IOAPIC route GSI {pin} vector {} destination {dest} logical={} delivery={}",e.vector,e.destination_logical,e.delivery_mode)));
        }
        Ok(Some((
            pin,
            remu_core::hypervisor::InterruptRequest {
                vector: e.vector,
                destination: dest,
                level_triggered: e.trigger_level,
                logical: e.destination_logical,
                lowest_priority: e.delivery_mode == 1,
            },
        )))
    }

    /// Consume the selected pin after successful injection.
    pub fn commit_route(&mut self, pin: usize) {
        if let Some(e) = self.entries.get_mut(pin) {
            if e.trigger_level {
                e.remote_irr = true;
            } else {
                e.latched = false;
            }
        }
    }

    /// Diagnostic: the vector that [`IoApic::acknowledge`] would return now.
    pub fn pending_vector(&self) -> Option<u8> {
        self.entries
            .iter()
            .filter(|entry| entry.is_deliverable())
            .map(|entry| entry.vector)
            .min()
    }

    /// Whether any entry is unmasked with a real vector assigned.
    ///
    /// This is the machine's signal that a device interrupt is routed to the
    /// CPU and its timer transitions must be serviced.
    pub fn has_unmasked_entry(&self) -> bool {
        self.entries
            .iter()
            .any(|entry| !entry.masked && entry.vector != 0)
    }

    /// Acknowledges the highest-priority deliverable interrupt.
    ///
    /// Returns the vector of the entry with the lowest vector among unmasked,
    /// requested, not-in-service entries using fixed delivery to a physical
    /// destination. An edge request is consumed; a level-triggered entry stays
    /// in service (remote IRR) until [`IoApic::eoi`].
    pub fn acknowledge(&mut self) -> Option<u8> {
        let (pin, vector) = self.single_route(false)?;
        self.commit_route(pin);
        Some(vector)
    }

    /// Preserve the legacy single-CPU priority order without consuming an edge.
    pub fn single_route(&self, blocked: bool) -> Option<(usize, u8)> {
        let mut best: Option<(usize, u8)> = None;
        for (index, entry) in self.entries.iter().enumerate() {
            if (blocked && index == 0) || !entry.is_deliverable() {
                continue;
            }
            match best {
                Some((_, vector)) if entry.vector >= vector => {}
                _ => best = Some((index, entry.vector)),
            }
        }
        best
    }

    /// Retires an in-service level-triggered interrupt.
    ///
    /// Every entry programmed with `vector` has its remote IRR cleared, which
    /// re-arms a level-triggered entry whose input is still asserted.
    pub fn eoi(&mut self, vector: u8) {
        for entry in &mut self.entries {
            if entry.vector != vector {
                continue;
            }
            entry.remote_irr = false;
        }
    }

    /// Restores the power-on state (see [`Self::new`]).
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// Value of the currently selected indirect register.
    fn read_indirect(&self) -> u32 {
        if self.ioregsel == REG_ID {
            return u32::from(self.id) << ID_SHIFT;
        }
        if self.ioregsel == REG_VERSION {
            return VERSION_REGISTER;
        }
        let Some((slot, high)) = redirection_register(self.ioregsel) else {
            return 0;
        };
        let Some(entry) = self.entries.get(slot) else {
            return 0;
        };
        if high {
            entry.read_high()
        } else {
            entry.read_low()
        }
    }

    /// Writes the currently selected indirect register.
    fn write_indirect(&mut self, value: u32) {
        if self.ioregsel == REG_ID {
            self.id = ((value >> ID_SHIFT) & ID_MASK) as u8;
            return;
        }
        if self.ioregsel == REG_VERSION {
            // Read-only.
            return;
        }
        let Some((slot, high)) = redirection_register(self.ioregsel) else {
            return;
        };
        let Some(entry) = self.entries.get_mut(slot) else {
            return;
        };
        if high {
            entry.write_high(value);
        } else {
            entry.write_low(value);
        }
    }
}

impl Default for IoApic {
    fn default() -> Self {
        Self::new()
    }
}

/// One redirection table entry: configuration plus per-entry request state.
#[derive(Clone, Copy, Debug)]
struct RedirectionEntry {
    /// Interrupt vector delivered for this pin.
    vector: u8,
    /// Delivery mode field (bits 8..11); only [`DELIVERY_MODE_FIXED`] delivers.
    delivery_mode: u8,
    /// Destination mode: `true` selects logical addressing.
    destination_logical: bool,
    /// Polarity: `true` means active low.
    polarity_active_low: bool,
    /// Trigger mode: `true` means level-triggered.
    trigger_level: bool,
    /// Mask bit: `true` blocks delivery.
    masked: bool,
    /// Destination APIC ID or logical destination.
    destination: u8,
    /// Remote IRR bit, set for level-triggered entries in service until EOI.
    remote_irr: bool,
    /// Latched request of an edge-triggered entry.
    latched: bool,
    /// Current logical level of the input line.
    level: bool,
}

impl RedirectionEntry {
    /// Power-on state: masked, vector 0, fixed delivery, edge, physical.
    const fn power_on() -> Self {
        Self {
            vector: 0,
            delivery_mode: DELIVERY_MODE_FIXED,
            destination_logical: false,
            polarity_active_low: false,
            trigger_level: false,
            masked: true,
            destination: 0,
            remote_irr: false,
            latched: false,
            level: false,
        }
    }

    /// Whether this pin currently has a pending request.
    fn requested(&self) -> bool {
        if self.trigger_level {
            self.level && !self.remote_irr
        } else {
            self.latched
        }
    }

    /// Whether [`IoApic::acknowledge`] may deliver this entry.
    fn is_deliverable(&self) -> bool {
        !self.masked
            && self.requested()
            && self.delivery_mode == DELIVERY_MODE_FIXED
            && !self.destination_logical
    }

    /// Low 32 bits as the guest reads them.
    fn read_low(&self) -> u32 {
        u32::from(self.vector)
            | (u32::from(self.delivery_mode) << DELIVERY_MODE_SHIFT)
            | bit(self.destination_logical, DESTINATION_MODE_LOGICAL)
            | bit(self.polarity_active_low, POLARITY_ACTIVE_LOW)
            | bit(self.remote_irr, REMOTE_IRR)
            | bit(self.trigger_level, TRIGGER_LEVEL)
            | bit(self.masked, MASK)
    }

    /// High 32 bits as the guest reads them.
    fn read_high(&self) -> u32 {
        u32::from(self.destination) << DESTINATION_SHIFT
    }

    /// Updates the writable low-half fields; status bits are read-only.
    fn write_low(&mut self, value: u32) {
        self.vector = (value & VECTOR_MASK) as u8;
        self.delivery_mode = ((value >> DELIVERY_MODE_SHIFT) & DELIVERY_MODE_MASK) as u8;
        self.destination_logical = value & DESTINATION_MODE_LOGICAL != 0;
        self.polarity_active_low = value & POLARITY_ACTIVE_LOW != 0;
        self.trigger_level = value & TRIGGER_LEVEL != 0;
        self.masked = value & MASK != 0;
    }

    /// Updates the destination field; reserved bits are discarded.
    fn write_high(&mut self, value: u32) {
        self.destination = (value >> DESTINATION_SHIFT) as u8;
    }
}

/// `mask` when `condition` holds, zero otherwise (readback of one-bit fields).
const fn bit(condition: bool, mask: u32) -> u32 {
    if condition {
        mask
    } else {
        0
    }
}

/// Rejects accesses that are not one dword wide.
fn require_dword(size: AccessSize) -> Result<()> {
    if size == AccessSize::Dword {
        Ok(())
    } else {
        Err(Error::Device {
            device: DEVICE,
            details: format!("{size} access rejected: the I/O APIC registers are 32-bit"),
        })
    }
}

/// Validates an MMIO offset against the decoded page.
fn checked_offset(offset: u32) -> Result<u32> {
    if u64::from(offset) < IoApic::MMIO_SIZE {
        Ok(offset)
    } else {
        Err(Error::Device {
            device: DEVICE,
            details: format!(
                "offset {offset:#x} is outside the {:#x}-byte MMIO window",
                IoApic::MMIO_SIZE
            ),
        })
    }
}

/// Decodes an indirect register index into `(entry slot, high half)`.
fn redirection_register(index: u32) -> Option<(usize, bool)> {
    let relative = index.checked_sub(REG_REDIRECTION_START)?;
    if relative >= (REDIRECTION_ENTRIES as u32) * 2 {
        return None;
    }
    Some(((relative / 2) as usize, relative % 2 == 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Selects an indirect register through `IOREGSEL`.
    fn select(apic: &mut IoApic, index: u32) {
        apic.write(IOREGSEL_OFFSET, AccessSize::Dword, u64::from(index))
            .expect("IOREGSEL is a dword register");
    }

    /// Reads an indirect register through `IOWIN`.
    fn read_reg(apic: &mut IoApic, index: u32) -> u32 {
        select(apic, index);
        let value = apic
            .read(IOWIN_OFFSET, AccessSize::Dword)
            .expect("IOWIN is a dword register");
        u32::try_from(value).expect("registers are 32 bits wide")
    }

    /// Writes an indirect register through `IOWIN`.
    fn write_reg(apic: &mut IoApic, index: u32, value: u32) {
        select(apic, index);
        apic.write(IOWIN_OFFSET, AccessSize::Dword, u64::from(value))
            .expect("IOWIN is a dword register");
    }

    /// Programs the low half of a redirection entry, leaving the destination 0.
    fn program(apic: &mut IoApic, gsi: u32, low: u32) {
        write_reg(apic, REG_REDIRECTION_START + 2 * gsi, low);
        write_reg(apic, REG_REDIRECTION_START + 2 * gsi + 1, 0);
    }

    #[test]
    fn smp_route_checks_destinations_and_rearms_after_eoi() {
        let mut a = IoApic::new();
        program(&mut a, 0, 0x8041);
        a.set_line_level(0, true);
        write_reg(&mut a, 0x11, 2 << 24);
        assert!(a.route(2).is_err());
        let (pin, r) = a.route(4).unwrap().unwrap();
        assert_eq!(r.destination, 2);
        assert!(r.level_triggered);
        assert_eq!(a.route(4).unwrap().unwrap().0, pin);
        a.commit_route(pin);
        assert!(a.route(4).unwrap().is_none());
        a.eoi(0x41);
        write_reg(&mut a, 0x10, 0x8941);
        let (_, r) = a.route(2).unwrap().unwrap();
        assert!(r.logical && r.lowest_priority);
        write_reg(&mut a, 0x11, 0);
        assert!(a.route(2).is_err());
    }
    /// Low half of a redirection entry as the guest sees it.
    fn entry_low(apic: &mut IoApic, gsi: u32) -> u32 {
        read_reg(apic, REG_REDIRECTION_START + 2 * gsi)
    }

    /// High half of a redirection entry as the guest sees it.
    fn entry_high(apic: &mut IoApic, gsi: u32) -> u32 {
        read_reg(apic, REG_REDIRECTION_START + 2 * gsi + 1)
    }

    #[test]
    fn id_and_version_registers_read_back() {
        let mut apic = IoApic::new();
        assert_eq!(read_reg(&mut apic, REG_ID), 0);
        assert_eq!(read_reg(&mut apic, REG_VERSION), 0x0017_0020);
        assert_eq!(read_reg(&mut apic, REG_VERSION) >> 16 & 0xFF, 23);
        assert_eq!(read_reg(&mut apic, REG_VERSION) & 0xFF, 0x20);

        write_reg(&mut apic, REG_ID, 0x5A00_0000);
        assert_eq!(read_reg(&mut apic, REG_ID), 0x5A00_0000);

        // The version register ignores writes.
        write_reg(&mut apic, REG_VERSION, 0xFFFF_FFFF);
        assert_eq!(read_reg(&mut apic, REG_VERSION), 0x0017_0020);
    }

    #[test]
    fn ioregsel_selects_the_indirect_register() {
        let mut apic = IoApic::new();
        select(&mut apic, REG_VERSION);
        assert_eq!(
            apic.read(IOREGSEL_OFFSET, AccessSize::Dword).unwrap(),
            u64::from(REG_VERSION)
        );
        assert_eq!(
            apic.read(IOWIN_OFFSET, AccessSize::Dword).unwrap(),
            u64::from(VERSION_REGISTER)
        );

        // Only the low byte of IOREGSEL is implemented; 0 selects the ID.
        apic.write(IOREGSEL_OFFSET, AccessSize::Dword, 0xFFFF_FF00)
            .unwrap();
        assert_eq!(apic.read(IOREGSEL_OFFSET, AccessSize::Dword).unwrap(), 0);
        assert_eq!(apic.read(IOWIN_OFFSET, AccessSize::Dword).unwrap(), 0);
    }

    #[test]
    fn redirection_entry_round_trips() {
        let mut apic = IoApic::new();
        let low = u32::from(0x31u8)
            | (2 << DELIVERY_MODE_SHIFT)
            | DESTINATION_MODE_LOGICAL
            | POLARITY_ACTIVE_LOW
            | TRIGGER_LEVEL
            | MASK;
        write_reg(&mut apic, REG_REDIRECTION_START + 4, low);
        write_reg(&mut apic, REG_REDIRECTION_START + 5, 0xAB00_0000);
        assert_eq!(entry_low(&mut apic, 2), low);
        assert_eq!(entry_high(&mut apic, 2), 0xAB00_0000);

        // Reserved bits read as zero after writing all ones.
        write_reg(&mut apic, REG_REDIRECTION_START + 4, 0xFFFF_FFFF);
        let readback = entry_low(&mut apic, 2);
        assert_eq!(readback & REMOTE_IRR, 0);
        assert_eq!(readback & 0xFFFE_0000, 0);
        assert_eq!(readback & 0xFF, 0xFF);
    }

    #[test]
    fn remote_irr_is_read_only() {
        let mut apic = IoApic::new();
        program(&mut apic, 0, 0x20 | TRIGGER_LEVEL);
        apic.set_line_level(0, true);
        assert_eq!(apic.acknowledge(), Some(0x20));

        // Writing zeros to the status bit does not clear it.
        write_reg(&mut apic, REG_REDIRECTION_START, 0x20 | TRIGGER_LEVEL);
        assert_ne!(entry_low(&mut apic, 0) & REMOTE_IRR, 0);

        // Writing ones does not set it on an edge-triggered entry.
        apic.eoi(0x20);
        write_reg(&mut apic, REG_REDIRECTION_START, 0x20 | REMOTE_IRR);
        assert_eq!(entry_low(&mut apic, 0) & REMOTE_IRR, 0);
    }

    #[test]
    fn mask_blocks_delivery_until_cleared() {
        let mut apic = IoApic::new();
        program(&mut apic, 5, MASK | 0x45);
        apic.set_line_level(5, true);
        assert_eq!(apic.acknowledge(), None);

        // The edge stays latched behind the mask.
        write_reg(&mut apic, REG_REDIRECTION_START + 10, 0x45);
        assert_eq!(apic.acknowledge(), Some(0x45));
    }

    #[test]
    fn acknowledge_consumes_an_edge_and_holds_a_level() {
        let mut apic = IoApic::new();

        // Edge: the request is consumed, so it is not delivered twice.
        program(&mut apic, 3, 0x33);
        apic.set_line_level(3, true);
        assert_eq!(apic.acknowledge(), Some(0x33));
        assert_eq!(apic.acknowledge(), None);
        // A new rising edge is delivered without an EOI.
        apic.set_line_level(3, false);
        apic.set_line_level(3, true);
        assert_eq!(apic.acknowledge(), Some(0x33));

        // Level: the entry stays in service (remote IRR) until EOI.
        program(&mut apic, 4, 0x44 | TRIGGER_LEVEL);
        apic.set_line_level(4, true);
        assert_eq!(apic.acknowledge(), Some(0x44));
        assert_ne!(entry_low(&mut apic, 4) & REMOTE_IRR, 0);
        assert_eq!(apic.acknowledge(), None);
        apic.eoi(0x44);
        assert_eq!(entry_low(&mut apic, 4) & REMOTE_IRR, 0);
        assert_eq!(apic.acknowledge(), Some(0x44));
    }

    #[test]
    fn edge_entries_latch_once_per_rising_edge() {
        let mut apic = IoApic::new();
        program(&mut apic, 0, 0x20);
        apic.set_line_level(0, true);
        apic.set_line_level(0, true);
        assert_eq!(apic.acknowledge(), Some(0x20));
        assert_eq!(apic.acknowledge(), None);

        // Still asserted after EOI: no new edge.
        apic.eoi(0x20);
        apic.set_line_level(0, true);
        assert_eq!(apic.acknowledge(), None);

        // A pulse that dropped before acknowledge stays latched.
        apic.set_line_level(0, false);
        apic.set_line_level(0, true);
        apic.set_line_level(0, false);
        assert_eq!(apic.acknowledge(), Some(0x20));
    }

    #[test]
    fn level_entries_rearm_after_eoi_while_asserted() {
        let mut apic = IoApic::new();
        program(&mut apic, 2, 0x22 | TRIGGER_LEVEL);
        apic.set_line_level(2, true);
        assert_eq!(apic.acknowledge(), Some(0x22));
        assert_ne!(entry_low(&mut apic, 2) & REMOTE_IRR, 0);
        assert_eq!(apic.acknowledge(), None);

        apic.eoi(0x22);
        assert_eq!(entry_low(&mut apic, 2) & REMOTE_IRR, 0);
        assert_eq!(apic.acknowledge(), Some(0x22));

        // Dropping the line before EOI prevents the re-arm.
        apic.set_line_level(2, false);
        apic.eoi(0x22);
        assert_eq!(apic.acknowledge(), None);
    }

    #[test]
    fn acknowledge_picks_the_lowest_vector() {
        let mut apic = IoApic::new();
        program(&mut apic, 1, 0x50);
        program(&mut apic, 4, 0x42);
        apic.set_line_level(1, true);
        apic.set_line_level(4, true);
        assert_eq!(apic.acknowledge(), Some(0x42));
        assert_eq!(apic.acknowledge(), Some(0x50));
        assert_eq!(apic.acknowledge(), None);
    }

    #[test]
    fn eoi_register_retires_the_vector() {
        let mut apic = IoApic::new();
        program(&mut apic, 6, 0x66 | TRIGGER_LEVEL);
        apic.set_line_level(6, true);
        assert_eq!(apic.acknowledge(), Some(0x66));
        assert_eq!(apic.acknowledge(), None);

        assert_eq!(apic.read(EOI_OFFSET, AccessSize::Dword).unwrap(), 0);
        // The wrong vector does not retire the interrupt.
        apic.write(EOI_OFFSET, AccessSize::Dword, 0x67).unwrap();
        assert_eq!(apic.acknowledge(), None);
        apic.write(EOI_OFFSET, AccessSize::Dword, 0x66).unwrap();
        assert_eq!(apic.acknowledge(), Some(0x66));
    }

    #[test]
    fn offsets_outside_the_page_are_rejected() {
        let mut apic = IoApic::new();
        assert!(matches!(
            apic.read(0x1000, AccessSize::Dword),
            Err(Error::Device { .. })
        ));
        assert!(matches!(
            apic.write(u32::MAX, AccessSize::Dword, 0),
            Err(Error::Device { .. })
        ));
        // The last dword of the page is still decoded, as an unimplemented
        // register.
        assert_eq!(apic.read(0xFFC, AccessSize::Dword).unwrap(), 0);
    }

    #[test]
    fn unimplemented_offsets_read_zero_and_ignore_writes() {
        let mut apic = IoApic::new();
        for offset in [0x04, 0x08, 0x0C, 0x14, 0x3C, 0x44, 0xFFC] {
            assert_eq!(
                apic.read(offset, AccessSize::Dword).unwrap(),
                0,
                "offset {offset:#x}"
            );
            apic.write(offset, AccessSize::Dword, 0xFFFF_FFFF).unwrap();
            assert_eq!(
                apic.read(offset, AccessSize::Dword).unwrap(),
                0,
                "offset {offset:#x}"
            );
        }
    }

    #[test]
    fn only_dword_accesses_are_accepted() {
        let mut apic = IoApic::new();
        for size in [AccessSize::Byte, AccessSize::Word, AccessSize::Qword] {
            assert!(
                matches!(apic.read(IOREGSEL_OFFSET, size), Err(Error::Device { .. })),
                "{size} read"
            );
            assert!(
                matches!(apic.write(IOWIN_OFFSET, size, 0), Err(Error::Device { .. })),
                "{size} write"
            );
        }
        assert!(apic.read(IOREGSEL_OFFSET, AccessSize::Dword).is_ok());
    }

    #[test]
    fn reset_restores_the_power_on_state() {
        let mut apic = IoApic::new();
        write_reg(&mut apic, REG_ID, 0x1200_0000);
        program(&mut apic, 7, 0x77 | TRIGGER_LEVEL);
        apic.set_line_level(7, true);
        assert_eq!(apic.acknowledge(), Some(0x77));

        apic.reset();
        assert_eq!(apic.read(IOREGSEL_OFFSET, AccessSize::Dword).unwrap(), 0);
        assert_eq!(read_reg(&mut apic, REG_ID), 0);
        assert_eq!(read_reg(&mut apic, REG_VERSION), VERSION_REGISTER);
        for gsi in 0..REDIRECTION_ENTRIES as u32 {
            assert_eq!(entry_low(&mut apic, gsi), MASK, "gsi {gsi}");
            assert_eq!(entry_high(&mut apic, gsi), 0, "gsi {gsi}");
        }
        assert_eq!(apic.acknowledge(), None);
    }

    #[test]
    fn only_fixed_physical_deliveries_are_reported() {
        let mut apic = IoApic::new();
        // NMI delivery mode (0b100) on GSI 0: stored but not delivered.
        program(&mut apic, 0, 0x20 | (0b100 << DELIVERY_MODE_SHIFT));
        apic.set_line_level(0, true);
        assert_eq!(apic.acknowledge(), None);
        assert_eq!(
            (entry_low(&mut apic, 0) >> DELIVERY_MODE_SHIFT) & DELIVERY_MODE_MASK,
            0b100
        );

        // Logical destination mode on GSI 1: not delivered either.
        program(&mut apic, 1, 0x21 | DESTINATION_MODE_LOGICAL);
        apic.set_line_level(1, true);
        assert_eq!(apic.acknowledge(), None);

        // Fixed delivery to a physical destination is delivered.
        program(&mut apic, 2, 0x22);
        apic.set_line_level(2, true);
        assert_eq!(apic.acknowledge(), Some(0x22));
    }

    #[test]
    fn out_of_range_gsi_lines_are_ignored() {
        let mut apic = IoApic::new();
        apic.set_line_level(REDIRECTION_ENTRIES as u32, true);
        apic.set_line_level(u32::MAX, true);
        assert_eq!(apic.acknowledge(), None);
    }

    #[test]
    fn eoi_retires_every_level_entry_with_the_same_vector() {
        let mut apic = IoApic::new();
        program(&mut apic, 0, 0x30 | TRIGGER_LEVEL);
        program(&mut apic, 1, 0x30 | TRIGGER_LEVEL);
        apic.set_line_level(0, true);
        apic.set_line_level(1, true);
        assert_eq!(apic.acknowledge(), Some(0x30));
        assert_eq!(apic.acknowledge(), Some(0x30));
        assert_ne!(entry_low(&mut apic, 0) & REMOTE_IRR, 0);
        assert_ne!(entry_low(&mut apic, 1) & REMOTE_IRR, 0);
        apic.eoi(0x30);
        assert_eq!(entry_low(&mut apic, 0) & REMOTE_IRR, 0);
        assert_eq!(entry_low(&mut apic, 1) & REMOTE_IRR, 0);
    }

    #[test]
    fn polarity_is_reported_but_levels_are_logical() {
        let mut apic = IoApic::new();
        program(&mut apic, 3, 0x23 | POLARITY_ACTIVE_LOW);
        assert_ne!(entry_low(&mut apic, 3) & POLARITY_ACTIVE_LOW, 0);

        // The platform reports logical assertion, so the active-low
        // configuration does not invert the asserted level.
        apic.set_line_level(3, true);
        assert_eq!(apic.acknowledge(), Some(0x23));
    }
}
